//! The one cost estimate of a bench run.
//!
//! Single responsibility: price the plan a [`ProbeRunInput`] would run. The bench header, the
//! Models selection bar, the cost dialog and the run's own confirmation rule all call this, so
//! they show the same string and the same decision.

use std::sync::Arc;

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::probe::estimate::{ProbeEstimate, estimate_run};
use spanbay_llm::llm::router::RoutingSnapshot;

use super::plan::{Planned, plan_input};
use super::types::{ProbeEstimateDto, ProbeRunInput};

/// Estimates an already planned run; prices come from the overrides, then the catalogue.
pub(super) async fn estimate_planned(
    state: &AppState,
    planned: &Planned,
) -> Result<ProbeEstimate, AppError> {
    let book = if let Some(book) = state.llm.cached_price_book() {
        book
    } else {
        let llm = Arc::clone(&state.llm);
        state
            .db_blocking(move |connection| llm.price_book_with(connection))
            .await?
    };
    Ok(estimate_run(
        &planned.plan,
        &planned.items,
        &|provider, model| book.effective_price(provider, model),
    ))
}

/// [`estimate_planned`] with the numbers the dialog needs, for a snapshot already in hand.
pub(super) async fn estimate_input(
    state: &AppState,
    snapshot: &RoutingSnapshot,
    input: &ProbeRunInput,
) -> Result<(Planned, ProbeEstimateDto), AppError> {
    let planned = plan_input(state, snapshot, input).await?;
    let estimate = estimate_planned(state, &planned).await?;
    let dto = ProbeEstimateDto::new(&estimate, planned.checks(), planned.plan.runnable_cells());
    Ok((planned, dto))
}

/// The estimate of the run `input` would start: tokens, cost, whether the cost dialog is due
/// and the string every surface shows. Writes and sends nothing.
///
/// # Errors
/// As [`super::llm_probe_run_impl`] before it starts a run: [`AppError::Validation`] for a bad
/// input, [`AppError::NotFound`] for a key, run or alias that does not exist.
pub async fn llm_probe_estimate_impl(
    state: &AppState,
    input: ProbeRunInput,
) -> Result<ProbeEstimateDto, AppError> {
    let snapshot = state.llm.snapshot().await?;
    estimate_input(state, &snapshot, &input)
        .await
        .map(|(_, estimate)| estimate)
}
