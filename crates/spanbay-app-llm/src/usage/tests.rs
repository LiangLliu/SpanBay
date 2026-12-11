//! Tests of the usage and price use-cases: the two-currency series, local days at UTC+8 and
//! UTC-8, "Today" against the log, free and unpriced models, and price overrides.

use spanbay_llm::llm::failure::FailureKind;
use spanbay_llm::llm::usage::{
    RequestOutcome, RollupDelta, RollupInput, UsageGroup, UsageSource, delta_for, local_midnight_ms,
};
use spanbay_llm::llm::{
    records::RequestLogEntry,
    store::{LogWrite, insert_log, upsert_rollup_batch},
};

use super::super::test_support::{add_provider, open, provider_template};
use super::*;
use crate::llm_provider_save_impl;

const DAY: i64 = 86_400_000;

fn range(first_day: &str, days: i64, tz: i16) -> UsageQuery {
    let from_ms = local_midnight_ms(first_day, tz).expect("day");
    UsageQuery {
        provider_id: None,
        key_id: None,
        client_id: None,
        from_ms,
        to_ms: from_ms + days * DAY,
        group_by: Vec::new(),
        sources: Vec::new(),
        tz_offset_minutes: tz,
        bucket_minutes: None,
    }
}

fn delta(day: &str, source: &str, provider: &str, currency: &str, micro: i64) -> RollupDelta {
    RollupDelta {
        day: day.to_owned(),
        source: source.to_owned(),
        provider_id: provider.to_owned(),
        key_id: "k".to_owned(),
        model: "m1".to_owned(),
        client_id: String::new(),
        alias: String::new(),
        currency: currency.to_owned(),
        requests: 1,
        ok_requests: 1,
        input_tokens: 100,
        output_tokens: 50,
        cached_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        cost_micro: micro,
        failure_kind: None,
    }
}

fn log_gateway(state: &AppState, ts_ms: i64, tz: i16, source: UsageSource, failed: bool) {
    let status = if failed { 502 } else { 200 };
    let entry = RequestLogEntry {
        ts_ms,
        protocol_in: "openai_chat".to_owned(),
        requested_model: "m".to_owned(),
        provider_id: Some("p".to_owned()),
        key_id: Some("k".to_owned()),
        status,
        outcome: if failed { "failure" } else { "success" }.to_owned(),
        source: source.as_str().to_owned(),
        ..RequestLogEntry::default()
    };
    let delta = delta_for(&RollupInput {
        ts_ms,
        tz_offset_minutes: tz,
        source,
        provider_id: "p",
        key_id: "k",
        model: "m",
        client_id: "",
        alias: "",
        final_status: Some(status),
        outcome: if failed {
            RequestOutcome::Failure
        } else {
            RequestOutcome::Success
        },
        failure_kind: failed.then_some(FailureKind::ProviderError),
        usage: None,
        cost: None,
        price_currency: Some("USD"),
    });
    state
        .db()
        .write(|tx| {
            insert_log(
                tx,
                &LogWrite {
                    entry: &entry,
                    capture: None,
                    rollup: Some(&delta),
                },
            )
        })
        .expect("log");
}

#[tokio::test]
async fn summary_latency_and_failures_aggregate_daily_and_minute_buckets() {
    let state = open();
    let remote = add_provider(&state, "Remote", "https://remote.example.net", None);
    let mut local = provider_template("Ollama", "http://127.0.0.1:11434", None);
    local.auth = spanbay_llm::llm::wire::AuthStyle::None;
    let local = llm_provider_save_impl(&state, local).expect("local");
    state
        .db()
        .write(|tx| {
            upsert_rollup_batch(
                tx,
                &[
                    delta("2026-11-03", "gateway", &remote.id, "", 0),
                    delta("2026-11-03", "gateway", &local.id, "", 0),
                ],
            )
        })
        .unwrap();

    let summary = llm_usage_summary_impl(&state, range("2026-11-03", 1, 0))
        .await
        .expect("summary");
    assert_eq!(summary.models_without_price, ["m1"]);
    assert_eq!(summary.totals.unpriced_requests, 1);

    let tz = 8 * 60;
    let base = local_midnight_ms("2026-11-09", tz).expect("day") + 14 * 3_600_000;
    log_gateway(&state, base + 30_000, tz, UsageSource::Agent, false);
    log_gateway(&state, base + 6 * 60_000, tz, UsageSource::Agent, true);
    let query = UsageQuery {
        from_ms: base,
        to_ms: base + 10 * 60_000,
        group_by: vec![UsageGroup::Day],
        bucket_minutes: Some(5),
        ..range("2026-11-09", 1, tz)
    };
    let bucketed = llm_usage_summary_impl(&state, query.clone())
        .await
        .expect("bucketed");
    assert_eq!((bucketed.totals.requests, bucketed.totals.failed), (2, 1));
    let latency = llm_usage_latency_impl(&state, query.clone())
        .await
        .expect("latency");
    assert_eq!(latency[0].timed_requests, 1);
    let failures = llm_usage_failures_impl(&state, query)
        .await
        .expect("failures");
    assert_eq!(failures[0].kind, "provider_error");
}

#[tokio::test]
async fn usage_prune_now_removes_expired_daily_rows_and_keeps_recent_ones() {
    let state = open();
    let remote = add_provider(&state, "Remote", "https://remote.example.net", None);
    state
        .db()
        .write(|tx| upsert_rollup_batch(tx, &[delta("2020-01-01", "gateway", &remote.id, "", 0)]))
        .unwrap();
    let preview = llm_usage_retention_preview_impl(&state, 365).expect("preview");
    assert!(preview.rows_to_delete >= 1);

    let pruned = llm_usage_prune_now_impl(&state).expect("prune now");
    assert!(pruned >= 1, "expected at least one expired row pruned");

    let after = llm_usage_retention_preview_impl(&state, 365).expect("preview after");
    assert_eq!(after.rows_to_delete, 0);
}
