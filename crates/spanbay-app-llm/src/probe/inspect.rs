//! CSV and JSON export of a bench run's visible rows.

use std::collections::BTreeMap;

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::probe;
use spanbay_llm::llm::probe::ExportFile;
use spanbay_llm::llm::probe::export::{ExportRow, ExportRun, file_name, to_csv, to_json};
use spanbay_llm::llm::probe::status::{ReasonContext, reason_line};
use spanbay_llm::llm::probe::{ProbeStatus, ProbeTest};
use spanbay_llm::llm::store;

use super::types::{ProbeExportFilter, ProbeExportFormat};

fn keeps(filter: &ProbeExportFilter, row: &probe::ProbeResult, status: ProbeStatus) -> bool {
    let test = ProbeTest::parse(&row.test);
    filter
        .models
        .as_ref()
        .is_none_or(|models| models.contains(&row.model_id))
        && filter
            .tests
            .as_ref()
            .is_none_or(|tests| test.is_some_and(|test| tests.contains(&test)))
        && filter
            .statuses
            .as_ref()
            .is_none_or(|statuses| statuses.contains(&status))
        && filter
            .key_id
            .as_ref()
            .is_none_or(|key_id| *key_id == row.key_id)
}

/// Exports the rows of a run the grid shows (`filter`) as CSV or JSON, with messages redacted
/// and only the masked key hint. The file name follows
/// `spanbay-bench-<provider>-<YYYYMMDD-HHMMSS>.<csv|json>` in local time; the core's save dialog
/// writes the bytes.
///
/// # Errors
/// [`AppError::NotFound`] for a run that does not exist, [`AppError::Internal`] when the JSON
/// cannot be written.
pub fn llm_probe_export(
    state: &AppState,
    run_id: &str,
    filter: &ProbeExportFilter,
    format: ProbeExportFormat,
) -> Result<ExportFile, AppError> {
    let timeout_s = u64::from(state.settings().ai.providers.probe_timeout_s);
    let (row, results, provider_name, hints) = {
        let connection = &*state.db().conn()?;
        let row = store::get_probe_run(connection, run_id)?
            .ok_or_else(|| AppError::not_found(format!("probe run {run_id} not found")))?;
        let results = store::probe_run_results(connection, run_id)?;
        let provider_name = match &row.provider_id {
            Some(id) => store::get_provider(connection, id)?.map(|provider| provider.name),
            None => None,
        };
        let mut hints: BTreeMap<String, String> =
            store::list_keys(connection, row.provider_id.as_deref())?
                .into_iter()
                .map(|key| (key.id, key.secret_hint))
                .collect();
        for result in &results {
            if !hints.contains_key(&result.key_id) {
                let hint = store::get_key(connection, &result.key_id)?
                    .map(|key| key.secret_hint)
                    .unwrap_or_default();
                hints.insert(result.key_id.clone(), hint);
            }
        }
        (row, results, provider_name, hints)
    };
    let rows: Vec<ExportRow> = results
        .iter()
        .filter_map(|result| {
            let status = ProbeStatus::parse(&result.status_word)?;
            let check = ProbeTest::parse(&result.test)?;
            keeps(filter, result, status).then(|| ExportRow {
                key_hint: hints.get(&result.key_id).cloned().unwrap_or_default(),
                model_id: result.model_id.clone(),
                check,
                status,
                http_status: result.status,
                latency_ms: result.latency_ms,
                ttft_ms: result.ttft_ms,
                tok_per_s: result.tps,
                input_tokens: result.input_tokens,
                output_tokens: result.output_tokens,
                failure_kind: result.failure_kind,
                reason: if status == ProbeStatus::Skipped {
                    result.message.clone()
                } else {
                    reason_line(
                        result,
                        status,
                        &ReasonContext {
                            timeout_s,
                            ..ReasonContext::default()
                        },
                    )
                },
            })
        })
        .collect();
    let provider_id = row
        .provider_id
        .clone()
        .unwrap_or_else(|| "multiple".to_owned());
    let run = ExportRun {
        run_id: row.run_id,
        started_at_ms: row.started_at_ms,
        provider_name: provider_name.unwrap_or_else(|| provider_id.clone()),
        provider_id,
    };
    let (extension, bytes) = match format {
        ProbeExportFormat::Csv => ("csv", to_csv(&run, &rows).into_bytes()),
        ProbeExportFormat::Json => (
            "json",
            serde_json::to_vec_pretty(&to_json(&run, &rows))
                .map_err(|error| AppError::internal(error.to_string()))?,
        ),
    };
    Ok(ExportFile {
        file_name: file_name(
            &run.provider_id,
            run.started_at_ms,
            state.llm.tz_offset_minutes(),
            extension,
        ),
        bytes,
    })
}
