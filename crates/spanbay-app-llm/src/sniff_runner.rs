//! Shared provider sniff execution helper used by `spanbay-app-llm::sniff`.

use spanbay_app::app::{AppState, current_time_ms};
use spanbay_base::error::AppError;
use spanbay_llm::llm::catalog::CatalogIndex;
use spanbay_llm::llm::safe_http::SafeHttp;
use spanbay_llm::llm::sniff::{
    SniffContext, SniffError, SniffEvent, SniffInput, SniffReport, sniff_provider,
};
use spanbay_model::events::EventSink;
/// Maps a sniffer failure to the use-case error; stable codes stay readable in the message.
pub fn sniff_error(error: SniffError) -> AppError {
    match &error {
        SniffError::InvalidInput { reason } => {
            AppError::validation(format!("{error} (invalid_input: {reason})"))
        }
        SniffError::BlockedAddress { .. } => {
            AppError::validation(format!("{error} (blocked_address)"))
        }
        _ => AppError::from(error),
    }
}

/// Execution parameters for [`run_sniff_scan`].
pub struct SniffScanParams {
    pub input: SniffInput,
    pub is_resniff: bool,
    pub index: CatalogIndex,
    pub uses_proxy: bool,
    pub cancel_token: Option<String>,
}

/// Runs a sniff scan using `http`, loads the bundled/stored catalog, caches the finished report,
/// and returns it.
pub async fn run_sniff_scan(
    state: &AppState,
    http: &dyn SafeHttp,
    params: SniffScanParams,
    sink: &dyn EventSink<SniffEvent>,
) -> Result<SniffReport, AppError> {
    let SniffScanParams {
        input,
        is_resniff,
        index,
        uses_proxy,
        cancel_token,
    } = params;
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    let lookup = |id: &str| index.lookup(id);
    let context = SniffContext {
        now_ms: current_time_ms(),
        app_version: env!("CARGO_PKG_VERSION"),
        auth_memory: &state.llm.services.auth_memory,
        uses_proxy,
        catalog: &lookup,
        is_resniff,
    };
    let report = sniff_provider(http, input, &context, sink, guard.token())
        .await
        .map_err(sniff_error)?;
    state
        .llm
        .services
        .sniff_cache
        .insert(report.clone(), current_time_ms());
    Ok(report)
}
