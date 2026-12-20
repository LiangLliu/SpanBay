#![forbid(unsafe_code)]

//! LLM use-cases: providers, keys, models, aliases, model tests, the catalog, the gateway, its
//! client tokens and the copyable client settings.
//!
//! The UI-agnostic entry points the shell calls. Data lives in the app
//! database (`llm::store`); every write bumps the runtime version so the gateway and the chat
//! client see it on their next request. Nothing here holds a connection across an `.await`.

mod balance;
mod client_snippets;
mod clients;
mod diagnostics;
mod gateway;
mod impact;
pub mod import_policy;
mod logs;
mod model_catalog;
mod models;
mod models_drift;
mod overview;
mod probe;
mod provider_draft;
mod provider_view;
mod providers;
mod routing;
mod sniff;
mod sniff_create;
pub mod sniff_runner;
mod start;
mod status;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod uc_support;
mod usage;

pub use balance::{
    KeyBalanceResultDto, llm_balance_refresh_if_due, llm_provider_balance, start_balance_scheduler,
    stop_balance_scheduler,
};
pub use client_snippets::{
    MODEL_PLACEHOLDER, SnippetBlockView, SnippetClient, SnippetNote, SnippetSet, SnippetTone,
    TOKEN_PLACEHOLDER, llm_client_snippets,
};
pub use clients::{
    FirstRequest, llm_client_first_request, llm_gateway_client_create,
    llm_gateway_client_create_for_setup, llm_gateway_client_delete, llm_gateway_client_list,
    llm_gateway_client_revoke, llm_gateway_client_rotate, llm_gateway_client_set_policy,
    llm_gateway_client_update,
};
pub use diagnostics::llm_diagnostics_bundle;
pub use gateway::{
    llm_gateway_autostart, llm_gateway_overview, llm_gateway_reset_circuits, llm_gateway_restart,
    llm_gateway_start, llm_gateway_status, llm_gateway_stop, llm_health_reset, llm_subscribe,
    llm_unsubscribe,
};
pub use impact::{
    GatewayRule, Impact, ImpactClient, RoutePreview, RoutePreviewItem, llm_gateway_rules,
    llm_provider_impact, llm_provider_mark_reviewed, llm_route_preview,
};
pub use logs::{
    Availability, DiagnosticsBundleInput, LogDetailDto, ReplayStarted, llm_log_capture_stats,
    llm_log_clear, llm_log_count, llm_log_curl, llm_log_delete_capture, llm_log_delete_captures,
    llm_log_get, llm_log_id_for_request_id, llm_log_list, llm_log_open_in_api_client, llm_log_page,
    llm_log_replay, llm_log_replay_cancel, llm_log_search_bodies,
};
pub use model_catalog::{
    llm_catalog_families, llm_model_alias_delete, llm_model_alias_save,
    llm_model_catalog_config_save, llm_model_catalog_list, llm_model_catalog_status,
    llm_model_catalog_sync, llm_model_catalog_user_delete, llm_model_catalog_user_save,
    llm_model_catalog_user_save_with_pricing, llm_model_price_detail, llm_model_pricing_delete,
    llm_model_pricing_save, llm_model_unlisted, llm_provider_pricing_list,
    llm_provider_pricing_save,
};
pub use models::{
    llm_models_drift_ack, llm_models_refresh, llm_models_set_enabled, llm_models_undo,
    llm_provider_discover_models,
};
pub use models_drift::{DriftApplyReport, llm_models_drift_apply};
pub use overview::{BaseUrlRow, ClientRow, EndpointRow, GatewayOverviewDto, HostNames};
pub use probe::{
    ApplyReportDto, ProbeApplyPreviewDto, ProbeCellDto, ProbeEstimateDto, ProbeEvent,
    ProbeExportFilter, ProbeExportFormat, ProbeItem, ProbeRunInput, ProbeSummary, RecoveredRun,
    llm_probe_apply, llm_probe_apply_preview, llm_probe_apply_undo, llm_probe_estimate,
    llm_probe_export, llm_probe_recover, llm_probe_results, llm_probe_run,
};
pub use provider_view::{ProviderView, llm_provider_list_view, llm_provider_save_view};
pub use providers::{
    InputModality, ModelInput, ProviderFromPresetInput, ProviderModelView, SaveProviderKeyInput,
    llm_key_clear_cooldown, llm_key_delete, llm_key_list, llm_key_reveal, llm_key_save_guarded,
    llm_model_delete, llm_model_list, llm_model_list_view, llm_model_save, llm_presets,
    llm_provider_create_from_preset, llm_provider_delete, llm_provider_list, llm_provider_save,
};
pub use routing::{
    FallbackCandidate, FallbackCapability, FallbackWarning, FallbacksSaveResult,
    llm_model_fallback_candidates, llm_model_fallbacks_set,
};
pub use sniff::{ExtraInput, NormalizedUrlDto, llm_provider_sniff, llm_url_normalize};
pub use sniff_create::{
    DuplicateInfo, DuplicateRef, SniffSelection, UnverifiedExtras, llm_provider_add_key_from_sniff,
    llm_provider_apply_resniff, llm_provider_create_from_sniff, llm_provider_create_unverified,
    llm_provider_duplicate_check,
};
pub use start::{GatewayStart, StartOptions, StartReport, llm_start_routine};
pub use status::{
    OpenCircuitDto, ProviderHealthDto, TypicalRequestDto, llm_provider_health,
    llm_provider_status_list, llm_status_recompute,
};
pub use usage::{
    UsageRetentionPreview, llm_usage_failures, llm_usage_latency, llm_usage_latency_modes,
    llm_usage_prune_now, llm_usage_retention_preview, llm_usage_set_tz_offset, llm_usage_summary,
};

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::providers::Provider;
use spanbay_llm::llm::safe_http::client::ReqwestSafeHttp;
const MAX_SLUG_LEN: usize = 48;
const MAX_ID_LEN: usize = 64;

fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.truncate(MAX_SLUG_LEN);
    let out = out.trim_matches('-').to_owned();
    if out.is_empty() {
        "provider".to_owned()
    } else {
        out
    }
}

fn check_id(kind: &str, id: &str) -> Result<(), AppError> {
    let valid = (1..=MAX_ID_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(format!(
            "a {kind} id may only use letters, digits, '.', '_' and '-' (1 to {MAX_ID_LEN} characters)"
        )))
    }
}

/// `base` as a slug, numbered (`-2`, `-3`…) past the ids and names of `taken` and the ids of
/// deleted providers (`buried`, lower case): a new provider never inherits an old id.
fn unique_provider_id(base: &str, taken: &[Provider], buried: &[String]) -> String {
    let base = slug(base);
    let mut candidate = base.clone();
    let mut counter = 2;
    while taken.iter().any(|provider| {
        provider.id == candidate || provider.name.trim().to_lowercase() == candidate
    }) || buried.contains(&candidate.to_lowercase())
    {
        candidate = format!("{base}-{counter}");
        counter += 1;
    }
    candidate
}

fn next_provider_position(taken: &[Provider]) -> i64 {
    taken
        .iter()
        .map(|provider| provider.position)
        .max()
        .map_or(0, |last| last.saturating_add(1))
}

pub(crate) fn safe_http_for(
    state: &AppState,
    origin: &str,
    provider_proxy: &str,
) -> Result<ReqwestSafeHttp, AppError> {
    // One proxy rule for every outbound client (Global Profile > Settings.network > System; TLS always on).
    ReqwestSafeHttp::for_network(&state.effective_llm_network(), origin, provider_proxy)
}

pub(crate) const SAVED_PROVIDER_ALLOW_PRIVATE: bool = true;
