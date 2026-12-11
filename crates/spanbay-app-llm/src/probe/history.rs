//! Stored bench results and launch-time recovery of interrupted runs.

use std::sync::PoisonError;

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::time;
use spanbay_llm::llm::probe::run::mark_interrupted;
use spanbay_llm::llm::{probe::ProbeResult, store};
use spanbay_store::write;

use super::spec::RunDoc;
use super::types::{ProbeSummary, RecoveredRun};

/// The latest stored result of every cell of `key_id` (all keys when `None`), newest first; each
/// row carries its status word and, for a skipped cell, the reason.
///
/// # Errors
/// [`AppError::Database`] on failure.
pub fn llm_probe_results_impl(
    state: &AppState,
    key_id: Option<&str>,
) -> Result<Vec<ProbeResult>, AppError> {
    Ok(store::list_probe_results(&*state.db().conn()?, key_id)?)
}

/// Marks every run that never ended (the app quit under it) Stopped with the note "Interrupted by
/// quit", counting the cells that never ran as Not tested, and returns them so the shell can
/// offer "Run remaining N". The runs stay listed and resumable. The active run, if any, is left
/// alone.
///
/// # Errors
/// [`AppError::Database`] on failure.
pub fn llm_probe_recover_impl(state: &AppState) -> Result<Vec<RecoveredRun>, AppError> {
    let active = state
        .llm
        .services
        .active_probe
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|run| run.run_id.clone());
    let connection = &*state.db().conn()?;
    let mut recovered = Vec::new();
    for row in store::unfinished_probe_runs(connection)? {
        if active.as_deref() == Some(row.run_id.as_str()) {
            continue;
        }
        let spec = RunDoc::of(&row).spec;
        let results = store::probe_run_results(connection, &row.run_id)?;
        let summary = mark_interrupted(&spec.plan(), &spec.recorded_cells(&results));
        let totals = ProbeSummary::new(&row.run_id, &summary);
        write(connection, |tx| {
            store::finish_probe_run(
                tx,
                &row.run_id,
                totals.passed,
                totals.total,
                &RunDoc {
                    spec,
                    totals: Some(totals),
                }
                .to_value(),
                time::now_ms(),
            )
        })?;
        recovered.push(RecoveredRun {
            run_id: row.run_id,
            provider_id: row.provider_id,
            not_tested: summary.not_tested,
        });
    }
    Ok(recovered)
}
