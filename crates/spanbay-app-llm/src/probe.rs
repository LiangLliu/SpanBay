//! Test bench use cases: estimate and run (new, retry, remaining, alias), stored runs and
//! history, apply and undo, request preview, export and the context-test warning.
//!
//! The UI-agnostic entry points of the bench over the engine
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

pub use apply::{llm_probe_apply, llm_probe_apply_preview, llm_probe_apply_undo};
pub use estimate::llm_probe_estimate;
pub use history::{llm_probe_recover, llm_probe_results};
pub use inspect::llm_probe_export;
pub use run::llm_probe_run;
pub use types::{
    ApplyReportDto, ProbeApplyPreviewDto, ProbeCellDto, ProbeEstimateDto, ProbeEvent,
    ProbeExportFilter, ProbeExportFormat, ProbeItem, ProbeRunInput, ProbeSummary, RecoveredRun,
};
