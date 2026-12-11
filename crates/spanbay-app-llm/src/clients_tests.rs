//! Tests of the per-client token use cases against a real gateway.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use spanbay_app_state::settings_update_impl;
use spanbay_base::error::AppError;
use spanbay_llm::llm::records::{ClientInput, ClientLimits, ClientPolicyInput};
use spanbay_model::settings::SettingsSection;
use spanbay_store::write;

use super::uc_support::{Fx, chat, post, upstream_saying, watch_rows, watch_status};
use super::{
    llm_client_first_request_impl, llm_gateway_client_create_for_setup_impl,
    llm_gateway_client_create_impl, llm_gateway_client_delete_impl, llm_gateway_client_list_impl,
    llm_gateway_client_revoke_impl, llm_gateway_client_rotate_impl,
    llm_gateway_client_set_policy_impl, llm_gateway_client_update_impl, llm_gateway_status_impl,
};

fn all(name: &str) -> ClientInput {
    ClientInput {
        name: name.to_owned(),
        allow_all: true,
        allowed_aliases: Vec::new(),
        allowed_models: Vec::new(),
    }
}

fn only(name: &str, aliases: &[&str]) -> ClientInput {
    ClientInput {
        name: name.to_owned(),
        allow_all: false,
        allowed_aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        allowed_models: Vec::new(),
    }
}

#[test]
fn create_returns_the_token_once_and_nothing_else_does() {
    let fx = Fx::new();
    let created = llm_gateway_client_create_impl(&fx.state, all("Claude Code")).unwrap();
    assert!(created.token.starts_with("pd_cc_"), "{}", created.token);
    assert_eq!(created.token.len(), "pd_cc_".len() + 32);
    assert_eq!(created.client.token_prefix, "pd_cc_");
    assert_eq!(
        created.client.token_last4,
        created.token[created.token.len() - 4..]
    );
    let listed = llm_gateway_client_list_impl(&fx.state).unwrap();
    assert_eq!(listed, vec![created.client.clone()]);
    let json = serde_json::to_string(&listed).unwrap();
    assert!(!json.contains(&created.token), "{json}");
    assert!(!format!("{created:?}").contains(&created.token));
}

#[test]
fn bad_names_duplicates_and_empty_allow_lists_are_refused() {
    let fx = Fx::new();
    llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    for input in [
        all("codex"),
        all("  "),
        only("Zed", &[]),
        all(&"n".repeat(41)),
    ] {
        let error = llm_gateway_client_create_impl(&fx.state, input).unwrap_err();
        assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
    }
    assert_eq!(llm_gateway_client_list_impl(&fx.state).unwrap().len(), 1);
}

#[test]
fn clients_list_oldest_first_with_their_allow_lists() {
    let fx = Fx::new();
    llm_gateway_client_create_impl(&fx.state, all("First")).unwrap();
    llm_gateway_client_create_impl(&fx.state, only("Second", &["fast"])).unwrap();
    let listed = llm_gateway_client_list_impl(&fx.state).unwrap();
    assert_eq!(
        listed.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["First", "Second"]
    );
    assert!(listed[0].allow_all);
    assert_eq!(listed[1].allowed_aliases, ["fast"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_token_is_401_at_the_real_gateway_at_once() {
    let fx = Fx::new();
    let upstream = upstream_saying("pong").await;
    fx.wire("smart", &upstream, &["m"]);
    let port = fx.start();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    let ok = post(
        port,
        "/v1/chat/completions",
        Some(&created.token),
        &chat("relay/m"),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    llm_gateway_client_revoke_impl(&fx.state, &created.client.id).unwrap();
    let refused = post(
        port,
        "/v1/chat/completions",
        Some(&created.token),
        &chat("relay/m"),
    )
    .await;
    assert_eq!(refused.status, 401, "{}", refused.body);
    assert!(!refused.body.contains(&created.token));
}

#[tokio::test(flavor = "multi_thread")]
async fn rotating_makes_the_old_token_401_and_the_new_one_work() {
    let fx = Fx::new();
    let upstream = upstream_saying("pong").await;
    fx.wire("smart", &upstream, &["m"]);
    let port = fx.start();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    let rotated = llm_gateway_client_rotate_impl(&fx.state, &created.client.id).unwrap();
    assert_ne!(rotated.token, created.token);
    assert_eq!(rotated.client.id, created.client.id);
    assert_ne!(rotated.client.token_last4, created.client.token_last4);
    let old = post(
        port,
        "/v1/chat/completions",
        Some(&created.token),
        &chat("relay/m"),
    )
    .await;
    assert_eq!(old.status, 401, "{}", old.body);
    let new = post(
        port,
        "/v1/chat/completions",
        Some(&rotated.token),
        &chat("relay/m"),
    )
    .await;
    assert_eq!(new.status, 200, "{}", new.body);
    let json = serde_json::to_string(&llm_gateway_client_list_impl(&fx.state).unwrap()).unwrap();
    assert!(!json.contains(&rotated.token));
}

#[test]
fn a_revoked_client_cannot_be_rotated_and_unknown_ids_are_not_found() {
    let fx = Fx::new();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    llm_gateway_client_revoke_impl(&fx.state, &created.client.id).unwrap();
    assert!(matches!(
        llm_gateway_client_rotate_impl(&fx.state, &created.client.id),
        Err(AppError::Validation { .. })
    ));
    assert!(matches!(
        llm_gateway_client_rotate_impl(&fx.state, "cl_missing"),
        Err(AppError::NotFound { .. })
    ));
    assert!(matches!(
        llm_gateway_client_revoke_impl(&fx.state, "cl_missing"),
        Err(AppError::NotFound { .. })
    ));
}

#[test]
fn only_a_revoked_client_can_be_deleted_and_its_record_goes() {
    let fx = Fx::new();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    assert!(matches!(
        llm_gateway_client_delete_impl(&fx.state, &created.client.id),
        Err(AppError::Validation { .. })
    ));
    let revoked = llm_gateway_client_revoke_impl(&fx.state, &created.client.id).unwrap();
    assert!(revoked.revoked_at_ms.is_some());
    // Revoking again keeps the first time.
    let again = llm_gateway_client_revoke_impl(&fx.state, &created.client.id).unwrap();
    assert_eq!(again.revoked_at_ms, revoked.revoked_at_ms);
    llm_gateway_client_delete_impl(&fx.state, &created.client.id).unwrap();
    assert!(llm_gateway_client_list_impl(&fx.state).unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_updated_allow_list_applies_to_the_next_request() {
    let fx = Fx::new();
    let upstream = upstream_saying("pong").await;
    let wired = fx.wire("fast", &upstream, &["m", "big"]);
    fx.alias("deep", &[(&wired.provider_id, Some(&wired.key_id), "big")]);
    let port = fx.start();
    let created = llm_gateway_client_create_impl(&fx.state, only("Zed", &["relay/m"])).unwrap();
    let denied = post(
        port,
        "/v1/chat/completions",
        Some(&created.token),
        &chat("relay/big"),
    )
    .await;
    assert_eq!(denied.status, 403, "{}", denied.body);
    let updated = llm_gateway_client_update_impl(
        &fx.state,
        &created.client.id,
        only("Zed", &["relay/m", "relay/big"]),
    )
    .unwrap();
    assert_eq!(updated.allowed_aliases, ["relay/m", "relay/big"]);
    assert_eq!(updated.token_last4, created.client.token_last4);
    let allowed = post(
        port,
        "/v1/chat/completions",
        Some(&created.token),
        &chat("relay/big"),
    )
    .await;
    assert_eq!(allowed.status, 200, "{}", allowed.body);
}

#[test]
fn updating_to_a_taken_name_or_an_unknown_client_fails() {
    let fx = Fx::new();
    llm_gateway_client_create_impl(&fx.state, all("One")).unwrap();
    let two = llm_gateway_client_create_impl(&fx.state, all("Two")).unwrap();
    assert!(matches!(
        llm_gateway_client_update_impl(&fx.state, &two.client.id, all("one")),
        Err(AppError::Validation { .. })
    ));
    assert!(matches!(
        llm_gateway_client_update_impl(&fx.state, "cl_missing", all("Three")),
        Err(AppError::NotFound { .. })
    ));
}

#[test]
fn every_change_publishes_status_counts_and_clients_changed() {
    use spanbay_llm::llm::events::LlmEvent;
    use spanbay_model::events::Sequenced;
    let fx = Fx::new();
    let seen = watch_status(&fx);
    let (sender, receiver) = std::sync::mpsc::channel();
    super::llm_subscribe_impl(
        &fx.state,
        std::sync::Arc::new(move |event: Sequenced<LlmEvent>| {
            if event.event == LlmEvent::ClientsChanged {
                return sender.send(()).is_ok();
            }
            true
        }),
        None,
    )
    .unwrap();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    llm_gateway_client_update_impl(&fx.state, &created.client.id, all("Codex 2")).unwrap();
    llm_gateway_client_revoke_impl(&fx.state, &created.client.id).unwrap();
    llm_gateway_client_delete_impl(&fx.state, &created.client.id).unwrap();
    let counts: Vec<u32> = seen.try_iter().map(|s| s.clients).collect();
    assert_eq!(counts, [1, 1, 0, 0]);
    assert_eq!(llm_gateway_status_impl(&fx.state).clients, 0);
    assert_eq!(receiver.try_iter().count(), 4);
}

#[test]
fn revoking_the_last_client_turns_the_local_network_off_and_stores_it() {
    let fx = Fx::new();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    settings_update_impl(
        &fx.state,
        SettingsSection::Ai,
        &json!({"gateway": {"serve_lan": true}}),
    )
    .unwrap();
    assert!(fx.state.settings().ai.gateway.serve_lan);
    let seen = watch_status(&fx);
    llm_gateway_client_revoke_impl(&fx.state, &created.client.id).unwrap();
    assert!(!fx.state.settings().ai.gateway.serve_lan, "stored as off");
    assert!(!fx.state.llm().settings().ai.gateway.serve_lan);
    let notices: Vec<Option<String>> = seen.try_iter().map(|s| s.notice).collect();
    assert!(
        notices.iter().any(|n| n
            .as_deref()
            .is_some_and(|n| n.contains("Local network turned off"))),
        "{notices:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_request_of_a_new_client_is_reported_with_its_log_row() {
    let fx = Fx::new();
    let upstream = upstream_saying("pong").await;
    fx.wire("smart", &upstream, &["m"]);
    let port = fx.start();
    let created = llm_gateway_client_create_impl(&fx.state, all("Codex")).unwrap();
    assert_eq!(
        llm_client_first_request_impl(&fx.state, &created.client.id).unwrap(),
        None
    );
    let rows = watch_rows(&fx);
    let ok = post(
        port,
        "/v1/chat/completions",
        Some(&created.token),
        &chat("relay/m"),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    let stored = rows.rows(1);
    let first = llm_client_first_request_impl(&fx.state, &created.client.id)
        .unwrap()
        .expect("seen");
    assert_eq!(Some(first.request_id), stored[0].request_id);
    assert_eq!(first.log_id, Some(stored[0].id));
    // The same request writes `last_used`, off the request path (`auth::touch` does not wait).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while llm_gateway_client_list_impl(&fx.state).unwrap()[0]
        .last_used_ms
        .is_none()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "last_used was never written"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_was_never_armed_is_not_watched() {
    let fx = Fx::new();
    assert_eq!(
        llm_client_first_request_impl(&fx.state, "cl_unknown").unwrap(),
        None
    );
}

#[test]
fn the_setup_token_is_numbered_past_taken_names_and_keeps_the_default_model() {
    let fx = Fx::new();
    let wired = fx.wire_without_upstream();
    let first = llm_gateway_client_create_for_setup_impl(&fx.state, "Claude Code", Some("Relay/m"))
        .unwrap();
    assert_eq!(first.client.name, "Claude Code");
    assert!(first.client.allow_all);
    assert_eq!(
        first.client.default_model.as_deref(),
        Some(format!("{}/m", wired.provider_id).as_str())
    );
    let second = llm_gateway_client_create_for_setup_impl(&fx.state, "claude code", None).unwrap();
    assert_eq!(second.client.name, "claude code 2");
    assert_eq!(second.client.default_model, None);
    assert!(
        llm_gateway_client_create_for_setup_impl(&fx.state, "Codex", Some("Nope/x")).is_err(),
        "an unknown model creates nothing"
    );
    assert_eq!(llm_gateway_client_list_impl(&fx.state).unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn client_limits_refuse_over_the_minute_and_after_expiry() {
    let fx = Fx::new();
    let upstream = upstream_saying("pong").await;
    fx.provider("Relay", upstream.port, &["m1"]);
    let port = fx.start();
    let created = llm_gateway_client_create_impl(&fx.state, all("Zed")).unwrap();
    let limited = ClientPolicyInput {
        limits: ClientLimits {
            rpm: Some(1),
            ..ClientLimits::default()
        },
        unknown_model_to_default: None,
    };
    llm_gateway_client_set_policy_impl(&fx.state, &created.client.id, limited).unwrap();
    let token = Some(created.token.as_str());
    let first = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(first.status, 200, "{}", first.body);
    let second = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(second.status, 429, "{}", second.body);
    assert!(
        second.body.contains("client_rate_limited"),
        "{}",
        second.body
    );
    let expired = ClientPolicyInput {
        limits: ClientLimits {
            expires_at_ms: Some(1),
            ..ClientLimits::default()
        },
        unknown_model_to_default: None,
    };
    llm_gateway_client_set_policy_impl(&fx.state, &created.client.id, expired).unwrap();
    let late = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(late.status, 401, "{}", late.body);
    // An expired token is dead on the routes that spend nothing too.
    let count = post(port, "/v1/messages/count_tokens", token, &chat("Relay/m1")).await;
    assert_eq!(count.status, 401, "{}", count.body);
    let listed = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("http://127.0.0.1:{port}/v1/models"))
        .bearer_auth(&created.token)
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status().as_u16(), 401);
    // Clearing the limits lets the client through again.
    llm_gateway_client_set_policy_impl(&fx.state, &created.client.id, ClientPolicyInput::default())
        .unwrap();
    let again = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(again.status, 200, "{}", again.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_place_in_flight_lasts_until_the_body_ends_and_a_spent_budget_is_402() {
    use spanbay_llm::llm::gateway::tests::{Canned, Fake, Reply, Step, canned_json, canned_sse};
    use spanbay_llm::llm::wire::Protocol;
    let mut steps = canned_sse(Protocol::OpenaiChat, "m", &Canned::text(&["one", "two"]));
    // Every content frame first, then the stream stays open a while before it ends.
    let end = steps.len() - 1;
    steps.insert(end, Step::Pause(std::time::Duration::from_secs(1)));
    let upstream = Fake::start(move |_, request| {
        if request.body["stream"] == json!(true) {
            Reply::Sse(steps.clone())
        } else {
            Reply::Json(
                200,
                canned_json(Protocol::OpenaiChat, "m", &Canned::text(&["ok"])),
            )
        }
    })
    .await;
    let fx = Fx::new();
    fx.provider("Relay", upstream.port, &["m1"]);
    let port = fx.start();
    let created = llm_gateway_client_create_impl(&fx.state, all("Zed")).unwrap();
    let token = Some(created.token.as_str());
    let one_at_a_time = ClientPolicyInput {
        limits: ClientLimits {
            max_concurrent: Some(1),
            ..ClientLimits::default()
        },
        unknown_model_to_default: None,
    };
    llm_gateway_client_set_policy_impl(&fx.state, &created.client.id, one_at_a_time).unwrap();
    let mut streamed = chat("Relay/m1");
    streamed["stream"] = json!(true);
    let open = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .bearer_auth(&created.token)
        .header("content-type", "application/json")
        .body(streamed.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(open.status().as_u16(), 200);
    let busy = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(busy.status, 429, "{}", busy.body);
    assert!(
        busy.body.contains("client_concurrency_limited"),
        "{}",
        busy.body
    );
    let _ = open.text().await.unwrap();
    // The server lets the place go once it has sent the last frame.
    let mut status = 0;
    for _ in 0..50 {
        status = post(port, "/v1/chat/completions", token, &chat("Relay/m1"))
            .await
            .status;
        if status == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(status, 200, "the place was freed when the stream ended");

    // Spend of the client's gateway rows today, priced in the budget's currency, is over it.
    fx.state.llm().set_tz_offset_minutes(0);
    let day = spanbay_llm::llm::usage::local_day(spanbay_base::time::now_ms(), 0);
    let row =
        |client_id: &str, currency: &str, cost_micro: i64| spanbay_llm::llm::usage::RollupDelta {
            day: day.clone(),
            source: "gateway".to_owned(),
            provider_id: "relay".to_owned(),
            key_id: "k".to_owned(),
            model: "m1".to_owned(),
            client_id: client_id.to_owned(),
            alias: String::new(),
            currency: currency.to_owned(),
            requests: 1,
            ok_requests: 1,
            input_tokens: 1,
            output_tokens: 1,
            cached_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            cost_micro,
            failure_kind: None,
        };
    {
        let store = fx.state.db().conn().unwrap();
        let id = created.client.id.as_str();
        let deltas: Vec<_> = [
            (id, "USD", 5_000),
            (id, "EUR", 9_000),
            ("other", "USD", 9_000),
        ]
        .into_iter()
        .map(|(client_id, currency, cost)| row(client_id, currency, cost))
        .collect();
        write(&store, |tx| {
            spanbay_llm::llm::store::upsert_rollup_batch(tx, &deltas)
        })
        .unwrap();
    }
    let budget = |daily_budget_micro| ClientPolicyInput {
        limits: ClientLimits {
            daily_budget_micro: Some(daily_budget_micro),
            ..ClientLimits::default()
        },
        unknown_model_to_default: None,
    };
    // Another client's spend and spend in another currency do not count: 5000 of 6000 used.
    llm_gateway_client_set_policy_impl(&fx.state, &created.client.id, budget(6_000)).unwrap();
    let under = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(under.status, 200, "{}", under.body);
    // At the limit the client is refused (the reading of a moment ago is reused).
    llm_gateway_client_set_policy_impl(&fx.state, &created.client.id, budget(5_000)).unwrap();
    let over = post(port, "/v1/chat/completions", token, &chat("Relay/m1")).await;
    assert_eq!(over.status, 402, "{}", over.body);
    assert!(
        over.body.contains("client_budget_exceeded"),
        "{}",
        over.body
    );
}
