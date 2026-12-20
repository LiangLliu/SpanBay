//! Tests of the models & pricing use-cases against temp states and a local HTTP server standing
//! in for models.dev: empty fresh state, the manual sync and its failure modes, the automatic
//! sync's schedule, and that a sync never touches the user's own rows or pricing.

use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use spanbay_app_state::settings_update;
use spanbay_model::model_catalog::{
    CatalogKind, CatalogSource, CatalogSyncErrorKind, PricingMode, UserModelInput,
};
use spanbay_model::settings::SettingsSection;
use spanbay_store::write;

use super::super::uc_support::Fx;
use super::*;

const DAY: i64 = 86_400_000;

fn body(count: usize) -> String {
    let models: Vec<String> = (0..count)
        .map(|n| {
            format!(
                "\"relay-m{n}\":{{\"name\":\"Relay {n}\",\"limit\":{{\"context\":8192,\"output\":1024}},\"cost\":{{\"input\":1,\"output\":2}}}}"
            )
        })
        .collect();
    format!(
        "{{\"relayco\":{{\"name\":\"Relay Co\",\"models\":{{{}}}}}}}",
        models.join(",")
    )
}

fn http(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

async fn server(response: Option<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api.json", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let response = response.clone();
            tokio::spawn(async move {
                let mut buf = [0_u8; 4096];
                let _ = stream.read(&mut buf).await;
                match response {
                    Some(bytes) => {
                        let _ = stream.write_all(&bytes).await;
                        let _ = stream.shutdown().await;
                    }
                    None => tokio::time::sleep(Duration::from_secs(60)).await,
                }
            });
        }
    });
    url
}

async fn sync(
    fx: &Fx,
    url: &str,
    cancel: Option<&CancelToken>,
) -> Result<ModelCatalogSyncReport, AppError> {
    let client = fx.state.llm.http_for(url, "").unwrap();
    sync_from(&fx.state, &client, url, cancel).await
}

fn set_auto_sync(fx: &Fx, on: bool) {
    settings_update(
        &fx.state,
        SettingsSection::Ai,
        &json!({"providers": {"catalog_auto_refresh": on}}),
    )
    .unwrap();
}

fn status(fx: &Fx) -> ModelCatalogStatus {
    llm_model_catalog_status(&fx.state).unwrap()
}

fn user_model(family: &str, id: &str) -> UserModelInput {
    UserModelInput {
        family: family.to_owned(),
        model_id: id.to_owned(),
        name: "Mine".to_owned(),
        kind: CatalogKind::Chat,
        context_tokens: Some(4096),
        max_output_tokens: None,
        reasoning: false,
        vision: false,
        tools: true,
        input_per_mtok: Some(0.5),
        output_per_mtok: Some(1.5),
        cache_read_per_mtok: None,
        cache_write_per_mtok: None,
        reasoning_per_mtok: None,
        currency: "usd".to_owned(),
    }
}

#[tokio::test]
async fn catalog_starts_empty_syncs_and_preserves_user_models_and_pricing_on_failure_or_success() {
    let fx = Fx::new();
    let first = status(&fx);
    assert_eq!(first.last_success_ms, None);
    assert_eq!((first.entry_count, first.models_dev_count), (0, 0));
    assert!(first.auto_sync, "catalog_auto_refresh defaults to true");
    assert_eq!((first.auto_interval_days, first.next_due_ms), (7, Some(0)));

    set_auto_sync(&fx, false);
    assert_eq!(status(&fx).next_due_ms, None);
    set_auto_sync(&fx, true);
    let saved = llm_model_catalog_config_save(&fx.state, 30).unwrap();
    assert_eq!((saved.auto_interval_days, saved.next_due_ms), (30, Some(0)));
    assert!(llm_model_catalog_config_save(&fx.state, 2).is_err());

    llm_model_catalog_user_save(&fx.state, user_model("relayco", "relay-m1")).unwrap();
    let wired = fx.provider("Relay", 1, &["relay-m2"]);
    let scoped = ModelPricing {
        mode: PricingMode::Custom,
        input_per_mtok: Some(3.0),
        output_per_mtok: Some(4.0),
        ..ModelPricing::dynamic(&wired.provider_id, "relay-m2")
    };
    llm_model_pricing_save(&fx.state, scoped).unwrap();

    // Failed sync records error and keeps catalog intact.
    let bad_url = server(Some(http("503 Service Unavailable", "down"))).await;
    assert!(sync(&fx, &bad_url, None).await.is_err());
    assert_eq!(
        status(&fx).last_error_kind,
        Some(CatalogSyncErrorKind::Http)
    );

    // Manual sync applies remote rows without overwriting user model or custom pricing.
    let ok_url = server(Some(http("200 OK", &body(60)))).await;
    let report = sync(&fx, &ok_url, None).await.unwrap();
    assert_eq!((report.added, report.unchanged), (59, 1));
    let after = status(&fx);
    assert_eq!(after.last_success_ms, Some(report.finished_at_ms));
    assert_eq!(after.last_error, None);
    assert_eq!(after.next_due_ms, Some(report.finished_at_ms + 30 * DAY));

    let page = llm_model_catalog_list(
        &fx.state,
        ModelCatalogQuery {
            source: Some(CatalogSource::User),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(llm_model_pricing_delete(&fx.state, &wired.provider_id, "relay-m2").unwrap());
    assert!(llm_model_catalog_user_delete(&fx.state, "relayco", "relay-m1").unwrap());
}

#[tokio::test]
async fn automatic_tick_and_start_routine_respect_schedule_and_backoff() {
    let fx = Fx::new();
    let bad_url = server(Some(http("503 Service Unavailable", "down"))).await;
    let cancel = CancelToken::new();
    // Fresh DB with default catalog_auto_refresh=true tries once, records failure, and backs off 24h.
    assert!(auto_sync_tick(&fx.state, &bad_url, &cancel).await);
    assert!(!auto_sync_tick(&fx.state, &bad_url, &cancel).await);
    let failed_st = status(&fx);
    assert!(failed_st.last_error.is_some());
    assert!(failed_st.next_due_ms.unwrap() >= failed_st.last_attempt_ms.unwrap() + DAY);

    // HTTP 200 success path of auto_sync_tick populates the catalog and schedules the next due date.
    let fx_ok = Fx::new();
    let url = server(Some(http("200 OK", &body(55)))).await;
    assert!(auto_sync_tick(&fx_ok.state, &url, &cancel).await);
    assert!(!auto_sync_tick(&fx_ok.state, &url, &cancel).await);
    let ok_st = status(&fx_ok);
    assert_eq!(ok_st.models_dev_count, 55);
    assert!(ok_st.last_success_ms.is_some());
    assert!(ok_st.last_error.is_none());

    // Cancelled manual sync does not wake catalog_wake, whereas completed manual sync does.
    // Drain the initial notification permit stored by Fx::new()'s settings_update.
    let _ = tokio::time::timeout(
        Duration::from_millis(5),
        fx.state.llm.services.catalog_wake.notified(),
    )
    .await;
    let slow_url = server(None).await;
    let state_for_cancel = fx.state.clone();
    tokio::spawn(async move {
        while !state_for_cancel.cancellations.cancel("cancel-manual-sync") {
            tokio::task::yield_now().await;
        }
    });
    let cancelled = sync_manual_from(&fx.state, &slow_url, Some("cancel-manual-sync".into())).await;
    assert!(cancelled.as_ref().is_err_and(AppError::is_cancelled));
    assert!(
        tokio::time::timeout(
            Duration::from_millis(20),
            fx.state.llm.services.catalog_wake.notified(),
        )
        .await
        .is_err(),
        "cancelled manual sync must not notify catalog_wake"
    );

    sync_manual_from(&fx.state, &url, None).await.unwrap();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(20),
            fx.state.llm.services.catalog_wake.notified(),
        )
        .await
        .is_ok(),
        "completed manual sync must notify catalog_wake"
    );
    assert!(!auto_sync_tick(&fx.state, &url, &cancel).await);

    let report = crate::llm_start_routine(
        &fx.state,
        crate::StartOptions {
            gateway_start_delay: None,
            skip_catalog_refresh: false,
        },
    )
    .await;
    assert!(report.catalog_ready && report.catalog_refresh_started);
    crate::stop_balance_scheduler(&fx.state);
}

#[tokio::test]
async fn client_build_failure_records_last_error_and_backs_off_24h() {
    let cancel = CancelToken::new();
    let blocked_url = "http://169.254.169.254/api.json";

    let fx_auto = Fx::new();
    assert!(auto_sync_tick(&fx_auto.state, blocked_url, &cancel).await);
    let auto_st = status(&fx_auto);
    assert!(auto_st.last_error.is_some());
    assert!(auto_st.next_due_ms.unwrap() >= auto_st.last_attempt_ms.unwrap() + DAY);
    assert!(!auto_sync_tick(&fx_auto.state, blocked_url, &cancel).await);

    let fx_manual = Fx::new();
    assert!(
        sync_manual_from(&fx_manual.state, blocked_url, None)
            .await
            .is_err()
    );
    let manual_st = status(&fx_manual);
    assert!(manual_st.last_error.is_some());
    assert!(manual_st.next_due_ms.unwrap() >= manual_st.last_attempt_ms.unwrap() + DAY);
}

#[tokio::test]
async fn manual_sync_refuses_while_another_sync_holds_the_flight() {
    let fx = Fx::new();
    let running = begin_flight(&fx.state, CATALOG_FLIGHT.to_owned()).unwrap();
    let refused = llm_model_catalog_sync(&fx.state, None).await;
    assert!(
        matches!(refused, Err(AppError::Conflict { .. })),
        "{refused:?}"
    );
    drop(running);
    assert!(begin_flight(&fx.state, CATALOG_FLIGHT.to_owned()).is_some());
}

#[tokio::test]
async fn alias_delete_unlinks_provider_model_and_emits_catalog_changed() {
    let fx = Fx::new();
    let saved_model =
        llm_model_catalog_user_save(&fx.state, user_model("openai", "gpt-4o")).unwrap();
    let target_key = saved_model.model_key;
    let wired = fx.provider("Relay", 1, &["custom-aliased-m1"]);

    assert_eq!(llm_model_unlisted(&fx.state).await.unwrap().len(), 1);
    llm_model_alias_save(
        &fx.state,
        ModelAlias {
            provider_id: wired.provider_id.clone(),
            model_id: "custom-aliased-m1".to_owned(),
            model_key: target_key.clone(),
            updated_at_ms: 0,
        },
    )
    .await
    .unwrap();
    assert!(llm_model_unlisted(&fx.state).await.unwrap().is_empty());
    let detail = llm_model_price_detail(&fx.state, target_key).await.unwrap();
    assert!(
        detail
            .providers
            .iter()
            .any(|p| p.provider_id == wired.provider_id
                && p.model_id == "custom-aliased-m1"
                && p.aliased),
        "aliased provider model must report aliased = true in detail view"
    );

    assert!(
        llm_model_alias_delete(
            &fx.state,
            wired.provider_id.clone(),
            "custom-aliased-m1".into()
        )
        .await
        .unwrap()
    );
    assert!(
        !llm_model_alias_delete(&fx.state, wired.provider_id, "custom-aliased-m1".into())
            .await
            .unwrap()
    );
    assert_eq!(llm_model_unlisted(&fx.state).await.unwrap().len(), 1);
}

#[tokio::test]
async fn mapping_unlisted_model_to_catalog_removes_stale_custom_pricing_atomically() {
    use spanbay_model::model_catalog::{ModelRecord, PriceBasisKind};

    let fx = Fx::new();
    {
        let store = fx.state.db().conn().unwrap();
        write(&store, |tx| {
            catalog::apply_sync(
                tx,
                &[ModelRecord {
                    family: "openai".into(),
                    family_name: "OpenAI".into(),
                    model_id: "gpt-4o".into(),
                    name: "GPT-4o".into(),
                    currency: "USD".into(),
                    input_per_mtok: Some(2.5),
                    output_per_mtok: Some(10.0),
                    synced_at_ms: 100,
                    ..ModelRecord::default()
                }],
                100,
                1,
            )
        })
        .unwrap();
    }
    let wired = fx.provider("Relay", 1, &["custom-gpt4o"]);
    llm_model_pricing_save(
        &fx.state,
        ModelPricing {
            mode: PricingMode::Custom,
            input_per_mtok: Some(9.0),
            output_per_mtok: Some(27.0),
            ..ModelPricing::dynamic(&wired.provider_id, "custom-gpt4o")
        },
    )
    .unwrap();

    let before = llm_model_unlisted(&fx.state).await.unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(
        before[0].effective.as_ref().unwrap().price.input_per_mtok,
        9.0
    );

    // A rejected mapping must not drop the existing custom price.
    assert!(
        llm_model_alias_save(
            &fx.state,
            ModelAlias {
                provider_id: wired.provider_id.clone(),
                model_id: "custom-gpt4o".into(),
                model_key: "id:nonexistent".into(),
                updated_at_ms: 0,
            },
        )
        .await
        .is_err()
    );
    assert_eq!(
        llm_model_unlisted(&fx.state).await.unwrap()[0]
            .effective
            .as_ref()
            .unwrap()
            .price
            .input_per_mtok,
        9.0
    );

    // Mapping to the catalog model atomically clears the stale custom row so catalog pricing applies.
    llm_model_alias_save(
        &fx.state,
        ModelAlias {
            provider_id: wired.provider_id.clone(),
            model_id: "custom-gpt4o".into(),
            model_key: "openai/gpt-4o".into(),
            updated_at_ms: 0,
        },
    )
    .await
    .unwrap();

    assert!(llm_model_unlisted(&fx.state).await.unwrap().is_empty());
    let detail = llm_model_price_detail(&fx.state, "openai/gpt-4o".into())
        .await
        .unwrap();
    let mapped = detail
        .providers
        .iter()
        .find(|p| p.provider_id == wired.provider_id && p.model_id == "custom-gpt4o")
        .expect("mapped provider row present");
    assert!(mapped.aliased);
    assert!(
        mapped.pricing.is_none(),
        "stale custom override must be removed"
    );
    let eff = mapped.effective.as_ref().expect("catalog price effective");
    assert_eq!(eff.basis.kind, PriceBasisKind::Official);
    assert_eq!(
        (eff.price.input_per_mtok, eff.price.output_per_mtok),
        (2.5, 10.0)
    );
}

#[tokio::test]
#[ignore = "network: downloads https://models.dev/api.json"]
async fn live_sync_against_models_dev() {
    let fx = Fx::new();
    let report = llm_model_catalog_sync(&fx.state, None).await.unwrap();
    assert!(report.total_remote > 5_000);
}

#[tokio::test]
async fn price_book_cache_reuses_same_version_and_invalidates_after_writes() {
    use spanbay_llm::llm::{catalog::apply_sync, model_catalog::ModelRecord};
    use spanbay_llm::llm::{records::ProviderModel, store::get_provider};
    use spanbay_model::model_catalog::{ModelAlias, ModelPricing, PricingMode, RelayPricing};

    use crate::models::llm_models_set_enabled;
    use crate::providers::{llm_model_save, llm_provider_save};

    let fx = Fx::new();
    fx.state
        .db()
        .write(|tx| {
            apply_sync(
                tx,
                &[
                    ModelRecord {
                        family: "openai".into(),
                        family_name: "OpenAI".into(),
                        model_id: "gpt-4o".into(),
                        name: "GPT-4o".into(),
                        input_per_mtok: Some(2.5),
                        output_per_mtok: Some(10.0),
                        currency: "USD".into(),
                        ..ModelRecord::default()
                    },
                    ModelRecord {
                        family: "openrouter".into(),
                        family_name: "OpenRouter".into(),
                        model_id: "openai/gpt-4o".into(),
                        name: "GPT-4o".into(),
                        canonical_id: "openai/gpt-4o".into(),
                        input_per_mtok: Some(3.0),
                        output_per_mtok: Some(12.0),
                        currency: "USD".into(),
                        ..ModelRecord::default()
                    },
                ],
                1,
                0,
            )
        })
        .map(|_| ())
        .unwrap();
    fx.state.llm.touch();

    let wired = fx.provider("Relay", 1, &["gpt-4o", "mystery-1"]);
    // First read populates cache; second read at the same version reuses the exact Arc.
    assert_eq!(llm_model_unlisted(&fx.state).await.unwrap().len(), 1);
    let book_v1 = fx
        .state
        .llm
        .cached_price_book()
        .expect("price book cached after read");
    let _ = llm_provider_pricing_list(&fx.state).await.unwrap();
    let book_v1_again = fx.state.llm.cached_price_book().unwrap();
    assert!(Arc::ptr_eq(&book_v1, &book_v1_again));

    // 1. model_pricing save/delete invalidates cache.
    llm_model_pricing_save(
        &fx.state,
        ModelPricing {
            mode: PricingMode::Custom,
            input_per_mtok: Some(9.0),
            output_per_mtok: Some(18.0),
            ..ModelPricing::dynamic(&wired.provider_id, "gpt-4o")
        },
    )
    .unwrap();
    assert!(fx.state.llm.cached_price_book().is_none());
    let detail = llm_model_price_detail(&fx.state, "openai/gpt-4o".into())
        .await
        .unwrap();
    assert_eq!(
        detail.providers[0]
            .effective
            .as_ref()
            .unwrap()
            .price
            .input_per_mtok,
        9.0
    );
    assert!(llm_model_pricing_delete(&fx.state, &wired.provider_id, "gpt-4o").unwrap());
    assert!(fx.state.llm.cached_price_book().is_none());

    // 2. provider_pricing save invalidates cache and refreshes provider basis.
    let views = llm_provider_pricing_save(
        &fx.state,
        wired.provider_id.clone(),
        Some("openrouter".into()),
    )
    .await
    .unwrap();
    assert_eq!(views[0].catalog_family.as_deref(), Some("openrouter"));
    let detail = llm_model_price_detail(&fx.state, "openai/gpt-4o".into())
        .await
        .unwrap();
    assert_eq!(
        detail.providers[0]
            .effective
            .as_ref()
            .unwrap()
            .price
            .input_per_mtok,
        3.0
    );

    // 3. provider save (quirks.relay_pricing) invalidates cache.
    let mut provider = get_provider(&fx.state.db().conn().unwrap(), &wired.provider_id)
        .unwrap()
        .unwrap();
    provider.quirks.relay_pricing = Some(RelayPricing {
        multiplier: 2.0,
        currency: Some("CNY".into()),
    });
    llm_provider_save(&fx.state, provider).unwrap();
    assert!(fx.state.llm.cached_price_book().is_none());
    let detail = llm_model_price_detail(&fx.state, "openai/gpt-4o".into())
        .await
        .unwrap();
    let eff = detail.providers[0].effective.as_ref().unwrap();
    assert_eq!(
        (eff.price.input_per_mtok, eff.price.currency.as_str()),
        (6.0, "CNY")
    );

    // 4. model_alias save/delete invalidates cache.
    llm_model_alias_save(
        &fx.state,
        ModelAlias {
            provider_id: wired.provider_id.clone(),
            model_id: "mystery-1".into(),
            model_key: "openai/gpt-4o".into(),
            updated_at_ms: 0,
        },
    )
    .await
    .unwrap();
    assert!(llm_model_unlisted(&fx.state).await.unwrap().is_empty());
    assert!(
        llm_model_alias_delete(&fx.state, wired.provider_id.clone(), "mystery-1".into())
            .await
            .unwrap()
    );
    assert_eq!(llm_model_unlisted(&fx.state).await.unwrap().len(), 1);

    // 5. user catalog model save/delete invalidates cache.
    llm_model_catalog_user_save(&fx.state, user_model("custom", "mystery-1")).unwrap();
    assert!(fx.state.llm.cached_price_book().is_none());
    assert!(llm_model_unlisted(&fx.state).await.unwrap().is_empty());
    assert!(llm_model_catalog_user_delete(&fx.state, "custom", "mystery-1").unwrap());
    assert_eq!(llm_model_unlisted(&fx.state).await.unwrap().len(), 1);

    // 6. provider model enable/save invalidates cache (`in_use` & unlisted).
    llm_models_set_enabled(
        &fx.state,
        &wired.provider_id,
        &[("mystery-1".into(), false)],
    )
    .unwrap();
    assert!(llm_model_unlisted(&fx.state).await.unwrap().is_empty());
    llm_model_save(
        &fx.state,
        ProviderModel {
            provider_id: wired.provider_id.clone(),
            model_id: "mystery-2".into(),
            enabled: true,
            ..ProviderModel::default()
        },
    )
    .unwrap();
    assert_eq!(llm_model_unlisted(&fx.state).await.unwrap().len(), 1);

    // 7. Switching a custom model from Fixed per-call back to Custom token rates atomically deletes
    // the global Fixed model_pricing row so catalog token rates take effect immediately.
    let mut fixed_override = ModelPricing::dynamic("", "mystery-2");
    fixed_override.mode = PricingMode::Fixed;
    fixed_override.per_call = Some(0.05);
    fixed_override.currency = "USD".into();
    let saved_fixed = llm_model_catalog_user_save_with_pricing(
        &fx.state,
        user_model("custom", "mystery-2"),
        Some(fixed_override),
    )
    .unwrap();
    assert_eq!(saved_fixed.pricing.mode, PricingMode::Fixed);
    assert_eq!(saved_fixed.pricing.per_call, Some(0.05));

    let mut token_priced = user_model("custom", "mystery-2");
    token_priced.input_per_mtok = Some(3.0);
    token_priced.output_per_mtok = Some(9.0);
    let saved_custom =
        llm_model_catalog_user_save_with_pricing(&fx.state, token_priced, None).unwrap();
    assert_eq!(saved_custom.pricing.mode, PricingMode::Dynamic);
    assert_eq!(saved_custom.pricing.per_call, None);
    assert_eq!(saved_custom.input_per_mtok, Some(3.0));
    assert_eq!(saved_custom.output_per_mtok, Some(9.0));
    let detail = llm_model_price_detail(&fx.state, saved_custom.model_key)
        .await
        .unwrap();
    assert!(
        detail.global.is_none(),
        "global Fixed override row must be removed when switching back to Custom/Dynamic"
    );
}
