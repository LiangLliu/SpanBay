//! SQLite persistence of the LLM data: providers, keys, models with their fallback chains, probe
//! results, the gateway request log.
//!
//! Reads take a [`Connection`], writes the caller's [`crate::Tx`]; the data is app-global (no
//! workspace). The batch deletes (`clear_log`, `delete_captures`) take a connection and commit
//! one batch per transaction. The model catalog lives in `catalog`, the user's pricing in
//! `pricing`, the gateway settings in `app_settings`.
//!
//! Tests: a module's own suite lives in `<module>/tests.rs`, suites spanning several modules in
//! `tests/`, shared fixtures in a `#[cfg(test)]` `test_support.rs`.

use crate::{StorageError, Tx};

mod bulk_enable;
mod captures;
mod clients;
mod facts;
mod health_stats;
mod identity;
mod key_models;
mod key_secrets;
mod keys;
mod ledger;
mod log;
mod model_capabilities;
mod model_listing;
mod models;
mod pricing;
mod probe;
mod probe_runs;
mod provider_secrets;
mod provider_state;
mod providers;
mod routing;
mod sniff_create;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
mod usage;

pub use spanbay_llm_domain::llm::probe::ProbeResult;
pub use spanbay_llm_domain::llm::providers::{
    KeyStrategy, MAX_SNIFF_EVIDENCE, Provider, SaveProviderOptions, SniffPersist, outbound_hosts,
    redact_proxy_url, validate_proxy_url,
};
pub use spanbay_llm_domain::llm::records::{
    BulkEnableReport, CaptureStats, ClearReport, ClientHashEntry, ClientInput, ClientLimits,
    ClientPolicyInput, ClientWithToken, DEFAULT_LOG_PAGE, FactColumns, FactSource, GatewayClient,
    KeyRunState, KeyRuntime, KeyTest, KeyVerdict, LOG_ROWS_PER_SOURCE, LOG_SOURCES, LogDetail,
    LogFilter, LogPage, LogPageResult, MAX_ALLOW_ENTRIES, MAX_CLIENTS, MAX_LOG_PAGE,
    MAX_NAME_CHARS, MintedToken, ModelRef, ModelSource, ModelsListing, ModelsListingState,
    ProbeApplyRecord, ProviderKey, ProviderModel, RequestLogEntry, StatusClass, TOUCH_INTERVAL_MS,
    TokenLookup, UndoReport, book_entry, derive_log_reason, match_token, mint_token, token_tag,
};

pub use bulk_enable::{EnabledChange, set_models_enabled, set_models_enabled_bulk, undo_bulk};
pub use captures::{
    MAX_SEARCH_ROWS, SEARCH_TIME_BUDGET, SearchBudget, capture_bytes_total, capture_stats,
    delete_capture, delete_captures, get_capture, search_log_bodies,
};
#[cfg(any(test, feature = "test-support"))]
pub use clients::seed_client_token;
pub use clients::{
    ModelGrant, client_hashes_snapshot, client_verified_at, commit_rotation, create_client,
    create_client_replacing_revoked, delete_client, get_client, grant_model, list_clients,
    mark_client_verified, revoke_client, rotate_client_token, set_client_policy, touch_client,
    update_client,
};
pub use facts::provider_status_facts;
pub use health_stats::{ProviderLogStats, provider_log_stats};
pub use identity::{
    FormerName, Purged, list_former_names, mark_reviewed, purge_references, tombstone_ids,
    unique_provider_name,
};
pub use key_models::{KeyModel, list_key_models, replace_key_models};
pub use key_secrets::{
    ResolvedKey, get_resolved_key, list_resolved_keys, list_resolved_keys_with_scopes, reveal_key,
    set_key_management_token,
};
#[cfg(feature = "test-support")]
pub use keys::set_key_enabled_at_for_test;
pub use keys::{
    delete_key, get_key, key_last_used, list_keys, save_key, save_key_guarded, set_key_balance,
    unique_key_name,
};
pub use ledger::has_applied_client_config;
pub use ledger::{
    HISTORY_WRITES_KEPT, LedgerEntry, delete_applied_for_app, delete_applied_for_client,
    delete_applied_ids, latest_applied, latest_applied_for_app, prune_history, record_applied,
    referenced_backups,
};
pub use log::{
    LogWrite, PruneLimits, PruneReport, clear_log, count_log, get_log, insert_log,
    insert_log_batch, list_log, log_id_for_request_id, new_request_id, prune_log, query_log_page,
};
#[cfg(any(test, feature = "test-support"))]
pub use model_capabilities::set_model_capabilities_override;
pub use model_capabilities::{record_measured, swap_capability_states};
pub use model_listing::{
    ListedModel, ack_model_drift, apply_model_listing, confirm_listed, insert_models_from_sniff,
};
pub use models::{delete_model, get_model, list_models, save_model};
pub use pricing::{
    KeyedPricing, ModelDetailCatalog, PriceBookSnapshot, clear_pricing_from_sync, delete_alias,
    delete_pricing, list_aliases, list_pricing, list_provider_pricing, load_price_book_snapshot,
    model_detail_catalog, pick_rows, replace_pricing_from_sync, resolve_price,
    save_alias_clearing_pricing, save_pricing, save_provider_pricing,
};
#[cfg(any(test, feature = "test-support"))]
pub use pricing::{effective_priced, save_alias};
#[cfg(test)]
pub(crate) use probe::HISTORY_RUNS_PER_PAIR;
#[cfg(test)]
pub(crate) use probe::list_probe_history;
#[cfg(any(test, feature = "test-support"))]
pub use probe::save_probe_result;
pub use probe::{list_probe_results, persist_cell, probe_run_results};
#[cfg(test)]
pub(crate) use probe_runs::MAX_APPLY_LOG;
#[cfg(feature = "test-support")]
pub use probe_runs::reopen_probe_run;
pub use probe_runs::{
    ProbeRunRow, finish_probe_run, get_probe_apply, get_probe_run, latest_probe_apply_at,
    record_probe_apply, record_probe_request, set_probe_run_summary, start_probe_run,
    unfinished_probe_runs,
};
#[cfg(test)]
pub(crate) use provider_secrets::set_custom_balance;
pub use provider_secrets::{
    HeaderHints, provider_header_hints, resolve_provider_headers,
    resolve_provider_headers_with_scopes, resolved_custom_balance,
};
#[cfg(feature = "test-support")]
pub use provider_state::overwrite_provider_base_url_for_test;
pub use provider_state::{set_gateway_family, set_provider_sniff};
pub use providers::{
    delete_provider, forget_provider_old_host, get_provider, list_providers,
    resolve_provider_for_runtime, resolve_provider_with_scopes, save_provider, save_provider_with,
};
pub use routing::{MAX_FALLBACKS, list_fallbacks, set_model_fallbacks};
pub use sniff_create::{
    KeyCheck, NewKeyFromSniff, NewProviderFromSniff, SniffChecks, create_provider_from_sniff,
};
pub use usage::{
    FailureCount, GatewayTodayOps, UsageFailure, UsageLatency, failure_counts, prune_usage,
    today_gateway_ops, today_gateway_rows, upsert_rollup_batch, usage_failures, usage_latency,
    usage_latency_modes, usage_retention_preview, usage_rows,
};

pub(super) use crate::sql::{
    enum_from_text, enum_text, flag, from_json, json_text, to_i64, to_u64,
};

/// The tables whose imported rows keep their original `created_at_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampTable {
    /// `llm_providers`.
    Providers,
    /// `llm_keys`.
    Keys,
}

/// Stamps `created_at_ms` on an imported provider or key row.
///
/// # Errors
/// [`StorageError::Sqlite`] when the update fails.
pub fn stamp_llm_created_at(
    tx: &Tx<'_>,
    table: StampTable,
    id: &str,
    ms: i64,
) -> Result<(), StorageError> {
    let sql = match table {
        StampTable::Providers => "UPDATE llm_providers SET created_at_ms = ?1 WHERE id = ?2",
        StampTable::Keys => "UPDATE llm_keys SET created_at_ms = ?1 WHERE id = ?2",
    };
    tx.execute(sql, rusqlite::params![ms, id])
        .map(drop)
        .map_err(StorageError::from)
}
