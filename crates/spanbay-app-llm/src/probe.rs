//! Test bench use cases: estimate and run (new, retry, remaining, alias), stored runs and
//! history, apply and undo, request preview, export and the context-test warning.
//!
//! Single responsibility: the UI-agnostic entry points of the bench over the engine
//! (`llm::probe`) and the store (`llm::store`). One run is active at a time; probes never touch
//! the circuit breaker or the health book. Nothing here holds a connection across an `.await`;
//! the submodules split by use case (`run`, `estimate`, `history`, `apply`, `inspect`), `plan`
//! and `spec` are what the run and the estimate share.

mod apply;
mod estimate;
mod history;
mod inspect;
mod plan;
mod run;
mod spec;
#[cfg(test)]
mod tests;
mod types;

pub use apply::{llm_probe_apply_impl, llm_probe_apply_preview_impl, llm_probe_apply_undo_impl};
pub use estimate::llm_probe_estimate_impl;
pub use history::{llm_probe_recover_impl, llm_probe_results_impl};
pub use inspect::llm_probe_export_impl;
pub use run::llm_probe_run_impl;
pub use spanbay_llm::llm::probe::ExportFile;
pub use types::{
    ApplyReportDto, ProbeApplyPreviewDto, ProbeCellDto, ProbeEstimateDto, ProbeEvent,
    ProbeExportFilter, ProbeExportFormat, ProbeItem, ProbeRunInput, ProbeSummary, RecoveredRun,
};
