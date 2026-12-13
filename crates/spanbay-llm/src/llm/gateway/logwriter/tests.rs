use std::sync::Arc;

use spanbay_base::time::now_ms;
use spanbay_store::write;

use super::{LogJob, LogQueue};
use crate::llm::{
    records::{self, RequestLogEntry},
    store,
};

// A full queue costs log rows, never the usage behind them.
#[test]
fn a_full_queue_loses_rows_but_never_their_usage() {
    let h = super::super::tests::Harness::build(|_| {});
    let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 1).unwrap();
    for _ in 0..200 {
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "gateway".into(),
            provider_id: Some("p".into()),
            status: 200,
            outcome: "success".into(),
            requested_model: "m".into(),
            input_tokens: Some(10),
            output_tokens: Some(1),
            ..RequestLogEntry::default()
        }));
    }
    queue.flush();
    assert!(queue.dropped() > 0, "the queue never filled");
    let rows = store::today_gateway_rows(&h.db, now_ms(), h.llm.tz_offset_minutes()).unwrap();
    let requests: u64 = rows.iter().map(|row| row.requests).sum();
    let input: u64 = rows.iter().map(|row| row.input_tokens).sum();
    assert_eq!((requests, input), (200, 2000));
}

#[test]
fn unrouted_rows_are_logged_but_excluded_from_usage_rollups() {
    let h = super::super::tests::Harness::build(|_| {});
    let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 16).unwrap();
    queue.submit(LogJob::from_entry(RequestLogEntry {
        ts_ms: now_ms(),
        source: "gateway".into(),
        provider_id: None,
        status: 401,
        outcome: "failure".into(),
        requested_model: String::new(),
        error: Some("bad token".into()),
        ..RequestLogEntry::default()
    }));
    queue.submit(LogJob::from_entry(RequestLogEntry {
        ts_ms: now_ms(),
        source: "agent".into(),
        provider_id: Some("p".into()),
        key_id: Some("k".into()),
        status: 200,
        outcome: "success".into(),
        requested_model: "p/m".into(),
        upstream_model: Some("m".into()),
        input_tokens: Some(12),
        output_tokens: Some(4),
        ..RequestLogEntry::default()
    }));
    queue.flush();
    let logged = store::list_log(&h.db, &records::LogPage::default()).unwrap();
    assert_eq!(logged.len(), 2, "both rows stay in the call log");
    let daily: i64 =
        h.db.query_row("SELECT COUNT(*) FROM llm_usage_daily", [], |r| r.get(0))
            .unwrap();
    let minute: i64 =
        h.db.query_row("SELECT COUNT(*) FROM llm_usage_minute", [], |r| r.get(0))
            .unwrap();
    let failures: i64 =
        h.db.query_row("SELECT COUNT(*) FROM llm_usage_failures", [], |r| r.get(0))
            .unwrap();
    assert_eq!((daily, minute, failures), (1, 1, 0));
}

#[test]
fn batched_writes_persist_rows_rollups_and_isolate_invalid_rows() {
    let h = super::super::tests::Harness::build(|_| {});
    let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 256).unwrap();
    let ts = now_ms();
    for i in 0..40_i64 {
        // Interleave an invalid source row in the middle of the batch: per-row savepoints
        // must isolate it without rolling back valid neighbours or their rollups.
        if i == 20 {
            queue.submit(LogJob::from_entry(RequestLogEntry {
                ts_ms: ts + i,
                source: "invalid-source".into(),
                provider_id: Some("p".into()),
                status: 200,
                outcome: "success".into(),
                requested_model: "m".into(),
                input_tokens: Some(999),
                output_tokens: Some(999),
                ..RequestLogEntry::default()
            }));
        }
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: ts + i,
            source: "gateway".into(),
            provider_id: Some("p".into()),
            upstream_model: Some("m".into()),
            status: 200,
            outcome: "success".into(),
            requested_model: "m".into(),
            request_id: Some(format!("rq-batch-{i}")),
            input_tokens: Some(10),
            output_tokens: Some(5),
            ..RequestLogEntry::default()
        }));
    }
    queue.flush();
    assert_eq!(queue.dropped(), 1, "only the invalid-source row is dropped");
    let rows = store::today_gateway_rows(&h.db, ts, h.llm.tz_offset_minutes()).unwrap();
    let requests: u64 = rows.iter().map(|r| r.requests).sum();
    let input: u64 = rows.iter().map(|r| r.input_tokens).sum();
    let output: u64 = rows.iter().map(|r| r.output_tokens).sum();
    assert_eq!((requests, input, output), (40, 400, 200));
}

#[test]
fn snapshot_failure_does_not_poison_extra_headers_cache_or_leak_capture() {
    use spanbay_model::settings::Settings;
    use spanbay_store::Db;

    use crate::llm::capture::RawExchange;
    use crate::llm::runtime::LlmRuntime;
    use crate::llm::wire::Protocol;

    let h = super::super::tests::Harness::build(|_| {});
    let broken_llm = Arc::new(
        LlmRuntime::new(
            Db::open_in_memory().unwrap(),
            Arc::new(Settings::default()),
            Arc::clone(h.llm.secrets()),
        )
        .unwrap(),
    );
    let mut writer = super::Writer::new(
        Arc::downgrade(&broken_llm),
        Arc::default(),
        Arc::default(),
        Arc::default(),
        Arc::default(),
        Arc::default(),
    );
    // Give the writer a live SQLite connection while `broken_llm.snapshot_blocking()` fails.
    writer.connection = Some(h.llm.conn().unwrap());
    let mut job = LogJob::from_entry(RequestLogEntry {
        ts_ms: now_ms(),
        source: "api".into(),
        provider_id: Some("p".into()),
        status: 200,
        outcome: "success".into(),
        requested_model: "m".into(),
        ..RequestLogEntry::default()
    });
    job.raw = Some(RawExchange {
        request_log_id: 0,
        ts_ms: now_ms(),
        client_protocol: Protocol::OpenaiChat,
        client_req_headers: Vec::new(),
        client_req_body: None,
        hub_request: None,
        upstream_url: "https://example.test/v1/chat/completions".into(),
        upstream_req_headers: vec![("x-custom-secret".into(), "plain-value".into())],
        upstream_req_body: None,
        upstream_status: Some(200),
        upstream_resp_headers: Vec::new(),
        upstream_resp_body: None,
        client_resp_headers: Vec::new(),
        client_resp_body: None,
        upstream_frames: None,
        client_frames: None,
        translation_notes: Vec::new(),
        timing: Default::default(),
    });
    let mut batch = vec![(job, Arc::clone(&broken_llm))];
    writer.write_batch(&mut batch);

    assert!(
        writer.extra_headers_cache.is_none(),
        "snapshot failure must not poison extra_headers_cache"
    );
    let rows = store::list_log(&h.db, &records::LogPage::default()).unwrap();
    assert_eq!(rows.len(), 1, "log row itself is still persisted");
    assert!(
        !rows[0].has_capture,
        "capture must be dropped rather than written without extra header names"
    );
    let captures: i64 =
        h.db.query_row("SELECT COUNT(*) FROM llm_debug_captures", [], |r| r.get(0))
            .unwrap();
    assert_eq!(captures, 0);

    // Once a healthy runtime answers, the cache populates cleanly for its version.
    let names = writer.cached_extra_header_names(&h.llm, h.llm.version());
    assert!(names.is_some());
    assert!(writer.extra_headers_cache.is_some());
}

#[test]
fn batched_writes_derive_log_reason_and_retry_duplicate_request_ids() {
    use spanbay_model::events::Sequenced;

    use crate::llm::events::LlmEvent;

    let h = super::super::tests::Harness::build(|_| {});
    let (tx, rx) = std::sync::mpsc::channel();
    let _sub = h
        .llm
        .events()
        .subscribe(
            None,
            Arc::new(move |ev: Sequenced<LlmEvent>| {
                if let LlmEvent::GatewayLogBatch { entries } = ev.event {
                    for entry in entries {
                        let _ = tx.send(entry);
                    }
                }
                true
            }),
        )
        .unwrap();
    let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 64).unwrap();
    let ts = now_ms();
    // Failed refusal + rate-limit retry_after_s must carry derived `reason` and `retry_after_s`.
    queue.submit(LogJob::from_entry(RequestLogEntry {
        ts_ms: ts,
        source: "gateway".into(),
        status: 401,
        outcome: "failure".into(),
        error: Some("token_unknown".into()),
        ..RequestLogEntry::default()
    }));
    queue.submit(LogJob::from_entry(RequestLogEntry {
        ts_ms: ts + 1,
        source: "gateway".into(),
        provider_id: Some("p".into()),
        upstream_model: Some("m".into()),
        status: 429,
        outcome: "failure".into(),
        attempts: serde_json::json!([{"outcome": "failure", "retry_after_s": 17}]),
        ..RequestLogEntry::default()
    }));
    // Two rows colliding on the same `request_id`: the second retries with a fresh id.
    for i in 0..2 {
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: ts + 2 + i,
            source: "gateway".into(),
            provider_id: Some("p".into()),
            upstream_model: Some("m".into()),
            status: 200,
            outcome: "success".into(),
            requested_model: "m".into(),
            request_id: Some("rq-dup-collision".into()),
            input_tokens: Some(10),
            output_tokens: Some(5),
            ..RequestLogEntry::default()
        }));
    }
    queue.flush();
    assert_eq!(
        queue.dropped(),
        0,
        "duplicate request_id must be retried, not dropped"
    );

    let mut announced = Vec::new();
    while let Ok(entry) = rx.try_recv() {
        announced.push(entry);
    }
    assert_eq!(announced.len(), 4);
    assert_eq!(announced[0].reason.as_deref(), Some("token unknown"));
    assert_eq!(announced[1].retry_after_s, Some(17));
    assert_eq!(announced[1].reason.as_deref(), Some("retry-after 17"));
    assert_ne!(announced[2].request_id, announced[3].request_id);

    let rows = store::today_gateway_rows(&h.db, ts, h.llm.tz_offset_minutes()).unwrap();
    let input: u64 = rows.iter().map(|r| r.input_tokens).sum();
    assert_eq!(input, 20, "both colliding rows must reach usage rollups");
}

#[test]
fn captures_over_cap_keeps_estimate_unset_when_query_fails() {
    use spanbay_model::settings::Settings;
    use spanbay_model::settings::limits::CAPTURE_MAX_BYTES;
    use spanbay_store::Db;

    use crate::llm::runtime::LlmRuntime;

    let h = super::super::tests::Harness::build(|_| {});
    let broken_llm = Arc::new(
        LlmRuntime::new(
            Db::open_in_memory().unwrap(),
            Arc::new(Settings::default()),
            Arc::clone(h.llm.secrets()),
        )
        .unwrap(),
    );
    let mut writer = super::Writer::new(
        Arc::downgrade(&broken_llm),
        Arc::default(),
        Arc::default(),
        Arc::default(),
        Arc::default(),
        Arc::default(),
    );
    assert!(!writer.captures_over_cap(1024));
    assert!(
        writer.capture_bytes_estimate.is_none(),
        "failed initial total query must not cache Some(0)"
    );

    writer.capture_bytes_estimate = Some(CAPTURE_MAX_BYTES + 1);
    assert!(!writer.captures_over_cap(1));
    assert!(
        writer.capture_bytes_estimate.is_none(),
        "failed confirmation query must clear stale estimate"
    );
}

#[test]
fn an_unreadable_secret_store_drops_captures_and_withholds_free_text() {
    use spanbay_base::error::AppError;
    use spanbay_base::secrets::{SecretHint, SecretStore};
    use spanbay_model::settings::Settings;
    use spanbay_store::Db;

    use crate::llm::capture::RawExchange;
    use crate::llm::runtime::LlmRuntime;

    struct BrokenSecrets;
    impl SecretStore for BrokenSecrets {
        fn get(&self, _: &str) -> Result<Option<String>, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn put(&self, _: &str, _: &str) -> Result<SecretHint, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn delete(&self, _: &str) -> Result<bool, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn hint(&self, _: &str) -> Result<SecretHint, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn active_redaction_needles(&self) -> Vec<String> {
            Vec::new()
        }
        fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
            Err(AppError::database("vault offline"))
        }
    }

    let h = super::super::tests::Harness::build(|_| {});
    let model = "m/sk-secret-echo-12345";
    h.add_provider(
        "p",
        1,
        &[crate::llm::wire::Protocol::OpenaiChat],
        &["k"],
        &[model],
    );
    write(&h.db, |tx| {
        store::save_pricing(
            tx,
            crate::llm::model_catalog::ModelPricing {
                mode: crate::llm::model_catalog::PricingMode::Custom,
                input_per_mtok: Some(1.0),
                output_per_mtok: Some(1.0),
                ..crate::llm::model_catalog::ModelPricing::dynamic("p", model)
            },
            1,
        )
    })
    .unwrap();
    let llm = Arc::new(
        LlmRuntime::new(
            Db::open(h.path.clone()).unwrap(),
            Arc::new(Settings::default()),
            Arc::new(BrokenSecrets),
        )
        .unwrap(),
    );
    let queue = LogQueue::spawn(Arc::clone(&llm), Arc::default(), 16).unwrap();
    let mut job = LogJob::from_entry(RequestLogEntry {
        ts_ms: now_ms(),
        source: "gateway".into(),
        provider_id: Some("p".into()),
        key_id: Some("k".into()),
        provider_name: Some("sk-secret-echo-12345.example.test".into()),
        upstream_model: Some(model.into()),
        alias: Some("alias/sk-secret-echo-12345".into()),
        status: 401,
        outcome: "failure".into(),
        requested_model: model.into(),
        error: Some("Incorrect API key provided: sk-secret-echo-12345".into()),
        attempts: serde_json::json!([{
            "provider": "sk-secret-echo-12345.example.test",
            "key_id": "k",
            "model": model,
            "protocol": "openai_chat",
            "status": 401,
            "outcome": "auth",
            "latency_ms": 42,
            "error": "Incorrect API key provided: sk-secret-echo-12345",
            "detail": {"sk-secret-echo-12345": "unknown free text"}
        }]),
        ..RequestLogEntry::default()
    });
    job.keep_exchange = true;
    job.raw = Some(RawExchange {
        request_log_id: 0,
        ts_ms: now_ms(),
        client_protocol: crate::llm::wire::Protocol::OpenaiChat,
        client_req_headers: Vec::new(),
        client_req_body: None,
        hub_request: None,
        upstream_url: "https://api.example/v1/chat".into(),
        upstream_req_headers: Vec::new(),
        upstream_req_body: None,
        upstream_status: Some(401),
        upstream_resp_headers: Vec::new(),
        upstream_resp_body: None,
        client_resp_headers: Vec::new(),
        client_resp_body: None,
        upstream_frames: None,
        client_frames: None,
        translation_notes: Vec::new(),
        timing: Default::default(),
    });
    queue.submit(job);
    queue.submit(LogJob::from_entry(RequestLogEntry {
        ts_ms: now_ms(),
        source: "gateway".into(),
        provider_id: Some("p".into()),
        key_id: Some("k".into()),
        upstream_model: Some(model.into()),
        requested_model: model.into(),
        alias: Some("alias/sk-secret-echo-12345".into()),
        status: 200,
        outcome: "success".into(),
        input_tokens: Some(1_000_000),
        output_tokens: Some(0),
        ..RequestLogEntry::default()
    }));
    queue.flush();

    assert_eq!(queue.captures_dropped(), 1);
    let rows = store::list_log(&h.db, &records::LogPage::default()).unwrap();
    assert_eq!(rows.len(), 2);
    let row = rows.iter().find(|row| row.status == 401).unwrap();
    assert!(!row.has_capture);
    assert_eq!(
        row.error.as_deref(),
        Some(super::REDACTION_UNAVAILABLE_TEXT)
    );
    assert!(!row.attempts.to_string().contains("sk-secret-echo-12345"));
    assert_eq!(
        row.attempts[0]["error"].as_str(),
        Some(super::REDACTION_UNAVAILABLE_TEXT)
    );
    assert_eq!(row.provider_id.as_deref(), Some("p"));
    assert_eq!(row.key_id.as_deref(), Some("k"));
    assert_eq!(row.requested_model, super::REDACTION_UNAVAILABLE_TEXT);
    assert_eq!(row.attempts[0]["key_id"], "k");
    assert_eq!(row.attempts[0]["status"], 401);
    assert_eq!(row.attempts[0]["latency_ms"], 42);
    assert_eq!(
        row.attempts[0]["provider"].as_str(),
        Some(super::REDACTION_UNAVAILABLE_TEXT)
    );
    assert_eq!(
        row.attempts[0]["model"].as_str(),
        Some(super::REDACTION_UNAVAILABLE_TEXT)
    );
    assert_eq!(row.attempts[0]["outcome"], "auth");
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("sk-secret-echo-12345")
    );
    let billed = rows.iter().find(|row| row.status == 200).unwrap();
    assert_eq!(billed.cost_micro_usd, Some(1_000_000));
    assert_eq!(billed.price_source.as_deref(), Some("override"));
    let leaked_labels: i64 = h.db.query_row(
            "SELECT COUNT(*) FROM llm_usage_daily WHERE model LIKE '%sk-secret-echo-12345%' OR alias LIKE '%sk-secret-echo-12345%'",
            [], |row| row.get(0),
        ).unwrap();
    assert_eq!(leaked_labels, 0);
}

#[test]
fn readable_secret_store_redacts_row_names_and_rollup_labels_after_pricing() {
    let h = super::super::tests::Harness::build(|_| {});
    let secret = "opaque-display-secret-777";
    h.llm.secrets().put("display-secret", secret).unwrap();
    let model = format!("m/{secret}");
    h.add_provider(
        "p",
        1,
        &[crate::llm::wire::Protocol::OpenaiChat],
        &["k"],
        &[&model],
    );
    write(&h.db, |tx| {
        store::save_pricing(
            tx,
            crate::llm::model_catalog::ModelPricing {
                mode: crate::llm::model_catalog::PricingMode::Custom,
                input_per_mtok: Some(1.0),
                output_per_mtok: Some(1.0),
                ..crate::llm::model_catalog::ModelPricing::dynamic("p", &model)
            },
            1,
        )
    })
    .unwrap();
    let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 16).unwrap();
    queue.submit(LogJob::from_entry(RequestLogEntry {
        ts_ms: now_ms(),
        source: "gateway".into(),
        provider_id: Some("p".into()),
        provider_name: Some(format!("host-{secret}.example")),
        key_id: Some("k".into()),
        requested_model: model.clone(),
        upstream_model: Some(model),
        client_name: Some(format!("client-{secret}")),
        alias: Some(format!("alias-{secret}")),
        upstream_request_id: Some(format!("req-{secret}")),
        status: 200,
        outcome: "success".into(),
        input_tokens: Some(1_000_000),
        output_tokens: Some(0),
        ..RequestLogEntry::default()
    }));
    queue.flush();

    let rows = store::list_log(&h.db, &records::LogPage::default()).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.cost_micro_usd, Some(1_000_000));
    assert_eq!(row.price_source.as_deref(), Some("override"));
    assert!(!serde_json::to_string(row).unwrap().contains(secret));
    let leaked_labels: i64 =
        h.db.query_row(
            "SELECT COUNT(*) FROM llm_usage_daily WHERE model LIKE ?1 OR alias LIKE ?1",
            [format!("%{secret}%")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(leaked_labels, 0);
}

#[test]
fn overflow_rollup_redacts_when_readable_and_withholds_when_unreadable() {
    use spanbay_base::error::AppError;
    use spanbay_base::secrets::{SecretHint, SecretStore};
    use spanbay_model::settings::Settings;
    use spanbay_store::Db;

    use crate::llm::runtime::LlmRuntime;

    struct BrokenSecrets;
    impl SecretStore for BrokenSecrets {
        fn get(&self, _: &str) -> Result<Option<String>, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn put(&self, _: &str, _: &str) -> Result<SecretHint, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn delete(&self, _: &str) -> Result<bool, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn hint(&self, _: &str) -> Result<SecretHint, AppError> {
            Err(AppError::database("vault offline"))
        }
        fn active_redaction_needles(&self) -> Vec<String> {
            Vec::new()
        }
        fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
            Err(AppError::database("vault offline"))
        }
    }

    let secret = "opaque-overflow-secret-555";
    for unavailable in [false, true] {
        let h = super::super::tests::Harness::build(|_| {});
        let model = format!("m/{secret}");
        h.add_provider(
            "p",
            1,
            &[crate::llm::wire::Protocol::OpenaiChat],
            &["k"],
            &[&model],
        );
        write(&h.db, |tx| {
            store::save_pricing(
                tx,
                crate::llm::model_catalog::ModelPricing {
                    mode: crate::llm::model_catalog::PricingMode::Custom,
                    input_per_mtok: Some(1.0),
                    output_per_mtok: Some(1.0),
                    ..crate::llm::model_catalog::ModelPricing::dynamic("p", &model)
                },
                1,
            )
        })
        .unwrap();
        let llm = if unavailable {
            Arc::new(
                LlmRuntime::new(
                    Db::open(h.path.clone()).unwrap(),
                    Arc::new(Settings::default()),
                    Arc::new(BrokenSecrets),
                )
                .unwrap(),
            )
        } else {
            h.llm.secrets().put("overflow-secret", secret).unwrap();
            Arc::clone(&h.llm)
        };
        let overflow = Arc::new(std::sync::Mutex::new(vec![LogJob::from_entry(
            RequestLogEntry {
                ts_ms: now_ms(),
                source: "gateway".into(),
                provider_id: Some("p".into()),
                key_id: Some("k".into()),
                requested_model: model.clone(),
                upstream_model: Some(model),
                alias: Some(format!("alias-{secret}")),
                status: 200,
                outcome: "success".into(),
                input_tokens: Some(1_000_000),
                output_tokens: Some(0),
                ..RequestLogEntry::default()
            },
        )]));
        let mut writer = super::Writer::new(
            Arc::downgrade(&llm),
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::clone(&overflow),
        );
        writer.roll_up_overflow();

        let (stored_model, stored_alias, cost): (String, String, i64) =
            h.db.query_row(
                "SELECT model, alias, cost_micro_usd FROM llm_usage_daily LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(cost, 1_000_000);
        assert!(!stored_model.contains(secret), "{stored_model}");
        assert!(!stored_alias.contains(secret), "{stored_alias}");
        if unavailable {
            assert_eq!(stored_model, super::REDACTION_UNAVAILABLE_TEXT);
            assert_eq!(stored_alias, super::REDACTION_UNAVAILABLE_TEXT);
        }
    }
}
