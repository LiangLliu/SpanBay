//! CSV and JSON export of bench run rows.

use serde_json::Value;

use spanbay_llm::llm::probe::ProbeStatus;
use spanbay_llm::llm::probe::export::CSV_COLUMNS;

use super::support::{empty_input, failing, open_state, run_ok, standard, upstream};
use crate::{ProbeExportFilter, ProbeExportFormat, llm_probe_export_impl};
#[tokio::test(flavor = "multi_thread")]
async fn csv_and_json_exports_respect_filters_and_never_leak_secrets() {
    let (_dir, state) = open_state();
    let a = upstream(&state, "a", failing("a2", 403)).await;
    let (summary, events) = run_ok(&state, standard(a.items(&["a1", "a2"]))).await;

    let csv = llm_probe_export_impl(
        &state,
        &summary.run_id,
        &ProbeExportFilter::default(),
        ProbeExportFormat::Csv,
    )
    .unwrap();
    let text = String::from_utf8(csv.bytes).unwrap();
    assert!(text.starts_with(&CSV_COLUMNS.join(",")));
    assert_eq!(text.split("\r\n").count(), 1 + events.cells().len() + 1);
    assert!(!text.contains(&a.secret));

    let filtered = llm_probe_export_impl(
        &state,
        &summary.run_id,
        &ProbeExportFilter {
            statuses: Some(vec![ProbeStatus::Rejected]),
            ..ProbeExportFilter::default()
        },
        ProbeExportFormat::Csv,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(filtered.bytes)
            .unwrap()
            .split("\r\n")
            .count()
            - 2,
        1
    );

    let json_file = llm_probe_export_impl(
        &state,
        &summary.run_id,
        &ProbeExportFilter::default(),
        ProbeExportFormat::Json,
    )
    .unwrap();
    let doc: Value = serde_json::from_slice(&json_file.bytes).unwrap();
    assert_eq!(doc["run"]["run_id"], summary.run_id.as_str());
    assert_eq!(doc["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn empty_probe_run_input_deserializes_with_defaults() {
    let input: crate::ProbeRunInput = serde_json::from_str(r#"{"items": []}"#).unwrap();
    assert_eq!(input, empty_input());
}
