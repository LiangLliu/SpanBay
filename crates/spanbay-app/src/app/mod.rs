//! The request, workspace, Flow, Mock, history, import/export and system use-cases and DTOs.
//!
//! The API-workbench use-cases over the `AppState` composition root that
//! `spanbay-app-state` owns. `spanbay-desktop` and `spanbay-gpui` call the use-cases
//! re-exported here through `spanbay_core::app`; any other shell (a CLI, a headless test
//! harness) can do the same.
//!
//! Nothing in this module knows about UI toolkits, windows or dialogs: file dialogs
//! are resolved by the shell and passed in as plain paths. Request execution
//! uses `reqwest`, which needs a Tokio reactor, so the caller must poll the
//! async use-cases on a Tokio runtime.

use spanbay_base::error::{AppError, ErrorCode};
use spanbay_model::WorkspaceId;
use spanbay_store::{DbConnection, workspace};

// Every item has one public path: the re-export at this module's root.
pub(crate) mod ai_run_service;
pub(crate) mod app_info_service;
pub(crate) mod data_service;
pub(crate) mod dto;
pub(crate) mod environment_service;
pub(crate) mod execution_service;
pub(crate) mod factory_service;
pub(crate) mod flow_service;
pub(crate) mod global_context_service;
pub(crate) mod history_cookies_service;
pub(crate) mod import_export_service;
pub(crate) mod import_service;
pub(crate) mod items_service;
pub(crate) mod mock_service;
pub(crate) mod oauth_service;
pub(crate) mod open_service;
pub(crate) mod request_model_service;
pub(crate) mod response_service;
pub(crate) mod reveal_service;
pub(crate) mod secret_hosts;
pub(crate) mod snippet_service;
pub(crate) mod system_checks;
pub(crate) mod system_service;
pub(crate) mod tab_session_service;
pub(crate) mod tree_copy_service;
pub(crate) mod tree_service;
pub(crate) mod unresolved_scan;
pub(crate) mod validation_service;
pub(crate) mod workspace_read_service;
pub(crate) mod workspace_service;

#[cfg(test)]
mod tests;

// Shell-facing API: DTOs and use-cases the desktop host and UI shell call.
pub use ai_run_service::{
    AiCompareEstimateDto, AiCompareEvent, AiCompareResultDto, AiCompareRow, AiCompareRunInput,
    AiRequestRunInput, ai_compare_estimate, ai_compare_run, ai_request_cancel, ai_request_run,
};
pub use app_info_service::{
    AppInfoDto, SecretStoreState, ShellInfo, app_info, secret_store_state, settings_registry_get,
};
pub use data_service::{
    ChatRetentionPreviewDto, ClearAttachmentsOptions, DataBackupDto, DataClearReportDto,
    DataCompactDto, StorageUsageDto, chat_retention_apply, chat_retention_preview,
    chat_retention_run, clear_attachments, data_backup, data_clear_captured_bodies, data_compact,
    start_chat_retention_job, storage_usage,
};
#[cfg(any(test, feature = "test-support"))]
pub use dto::ExecuteRequestInput;
pub use dto::{
    EnvironmentVariableInput, ExecuteDraftRequestInput, GlobalsSaveInput, MockExportSaveResult,
    MockImportResultDto, MockLiveDataDto, MockRecordingRoutesDto, MockRecordingStatusDto,
    MockServerStatusDto, MockoonImportResultDto, MoveRequestInput, PostmanExportDto,
    PostmanExportSaveResult, PostmanImportResult, ResponseBodyEncoding, ResponseSaveResult,
    RunCollectionInput, RunnerResult, SaveCollectionInput, SaveEnvironmentInput, SaveFolderInput,
    SaveRequestInput,
};
pub use environment_service::{
    CollectionDto, CompareRowDto, CompareState, DefineVariableInput, DefineVariableResult,
    EnvironmentDto, EnvironmentVariableDto, GlobalsDto, ResolvedLayer, ResolvedVariable,
    VariableScope, environment_compare, environment_delete, environment_duplicate,
    environment_list, environment_resolved_list, environment_restore, environment_save,
    environment_secret_copy, environment_variable_define, first_free_environment_name,
    notify_environments_changed,
};
#[cfg(any(test, feature = "test-support"))]
pub use execution_service::request_execute;
pub use execution_service::{
    ExecutionContext, ExecutionMeta, Persistence, SentCredentials, execute_request_pipeline_traced,
    execution_cancel, execution_context_for, request_body_validate_file_path_with_context,
    request_execute_draft, request_execute_draft_to_file, response_cookie_entries, run_collection,
    runs_pre_request_scripts,
};
pub use factory_service::{flow_new, mock_server_new};
pub use flow_service::{
    FlowListEntryDto, flow_delete, flow_delete_with_undo, flow_list, flow_run, flow_run_list,
    flow_save, flow_save_async,
};
pub use global_context_service::{
    AppGlobalsDto, GlobalContextSnapshotDto, GlobalKeyUsageDto, GlobalProfileDto, GlobalRefItemDto,
    SaveAppGlobalsInput, SaveGlobalProfileInput, affected_provider_hosts, app_global_secret_copy,
    app_globals_save, changed_global_keys, current_global_scopes, global_context_get,
    global_profile_activate, global_profile_delete, global_profile_save,
    notify_global_context_changed, scan_global_references, sync_runtime_after_global_change,
};
#[cfg(test)]
pub(crate) use history_cookies_service::history_export_har;
pub use history_cookies_service::{
    HISTORY_EXPORT_FILE_NAME, HISTORY_MAX_PAGE_SIZE, HISTORY_PAGE_SIZE, HISTORY_UNDO_MAX_ROWS,
    HistoryExportResult, HistoryExportScope, HistoryPageDto, HistoryRemoveResult,
    cookie_jar_delete_expired, cookie_jar_delete_many, cookie_jar_export,
    cookie_jar_export_save_suggested_filename, cookie_jar_export_save_to_path, cookie_jar_import,
    cookie_jar_import_open_file_from_path, cookie_jar_list, cookie_jar_restore_many,
    cookie_jar_update_flags, cookie_jar_update_value, history_clear_filtered,
    history_entries_delete, history_entries_undo, history_export_save_to_path, history_get,
    history_page, history_restore_many, history_run_children,
};
#[cfg(test)]
pub(crate) use import_export_service::postman_export_suggested_filename;
pub use import_export_service::{
    MAX_IMPORT_FILE_BYTES, collection_import_text, environment_export, environment_import_text,
    postman_export, postman_export_filename, postman_export_save_to_path, postman_import_text,
    read_capped, response_save_bytes_to_path, response_save_handle_to_path, response_save_to_path,
    response_suggested_file_name,
};
pub use import_service::{
    ImportClashDto, ImportClashKind, ImportConflict, ImportPreviewDto, ScriptCompatIssue,
    import_preview, request_curl_import, script_compat_list,
};
pub use items_service::{
    TlsCertificateDto, certificate_delete, certificate_list, certificate_save,
};
pub use mock_service::{
    mock_openapi_import, mock_port_suggest, mock_recording_routes, mock_recording_set,
    mock_route_build_from_log, mock_runtime_config, mock_server_clear_logs, mock_server_data_get,
    mock_server_data_reset, mock_server_delete, mock_server_delete_with_undo,
    mock_server_duplicate, mock_server_export_save_to_path, mock_server_export_suggested_filename,
    mock_server_import_json, mock_server_import_mockoon, mock_server_list, mock_server_logs,
    mock_server_logs_subscribe, mock_server_logs_unsubscribe, mock_server_save, mock_server_start,
    mock_server_state_reset, mock_server_status_list, mock_server_stop, validate_mock_server,
};
pub use oauth_service::{
    OAuthTokenInput, TokenInfoDto, oauth_token_clear, oauth_token_fetch, oauth_token_refresh,
    oauth_token_status, oauth_token_store_as,
};
pub use open_service::{launch_confirmed, open_path, open_path_validate};
pub use request_model_service::{
    AuthPreview, AuthPreviewLocation, AuthSource, EffectiveAuth, EffectiveAuthInput,
    draft_normalize, request_effective_auth,
};
pub use response_service::{BodySource, response_filter_jsonpath, response_format_body};
pub use reveal_service::{reveal_path, reveal_path_validate};
pub use secret_hosts::{
    DeclaredHostDto, HostSource, carried_secret, declared_hosts, ensure_secret_hosts_declared,
    environment_declared_hosts, environment_hosts, host_listed, host_of_url,
};
pub use snippet_service::request_code_snippet_render;
pub use system_checks::{
    CaBundleInfoDto, ProxyTestDto, ProxyTestOutcome, network_ca_test, network_proxy_test,
};
pub use system_service::{open_external_validate, system_open_external};
pub use tab_session_service::{
    DropReason, DroppedTab, EditorTab, RestoredSession, RestoredTab, SessionTab,
    TAB_SESSION_VERSION, TabSession, tab_session_load, tab_session_save,
};
pub use tree_copy_service::{CopyItemInput, CopyItemKind, CopyItemResult, tree_copy};
pub use tree_service::{
    DeletedKind, RestoreFailureDto, RestoreReportDto, collection_delete, delete_discarding,
    folder_delete, request_delete, restore_deleted,
};
pub use unresolved_scan::{
    UnresolvedCollectionDto, UnresolvedRequestDto, UnresolvedVariableDto,
    environment_unresolved_scan, request_tokens,
};
pub use validation_service::{
    ValidationIssue, first_issue_error, mock_server_issues, validate_flow,
};
pub use workspace_read_service::{
    request_get, request_get_any_workspace, request_get_with_revision, request_sidebar_rows,
    workspace_folder_list,
};
#[cfg(test)]
pub(crate) use workspace_service::folder_list;
pub use workspace_service::{
    LAST_WORKSPACE_MESSAGE, collection_list, collection_save, collection_save_checked,
    folder_revision, folder_save, folder_save_checked, globals_get, globals_save, request_list,
    request_move, request_revision, request_save, request_save_checked, workspace_bound_chat_count,
    workspace_create, workspace_delete, workspace_delete_synced, workspace_item_counts,
    workspace_list, workspace_rename, workspace_seed_default, workspace_touch,
};

// Cross-module helpers the services share through `super::`.
pub use environment_service::environment_delete_discarding_secrets;
#[cfg(test)]
pub(crate) use execution_service::execute_request_pipeline;
pub(crate) use execution_service::execution_context;
pub(crate) use history_cookies_service::{
    clear_stale_history_refs, cookie_jar_timestamp, execution_history_id,
    execution_history_timestamp, new_run_id,
};
pub(crate) use workspace_service::request_from_input;

/// Fails when `workspace_id` has no row, for use-cases that must not write into
/// a deleted workspace.
pub fn ensure_workspace_exists(store: &DbConnection, workspace_id: &str) -> Result<(), AppError> {
    let workspace_id = WorkspaceId::new(workspace_id)?;
    if workspace::get_workspace(store, &workspace_id)?.is_none() {
        return Err(
            AppError::not_found(format!("workspace {} not found", workspace_id.as_str())).coded(
                ErrorCode::WorkspaceNotFound,
                workspace_id.as_str().to_owned(),
            ),
        );
    }

    Ok(())
}

/// Maps a `false` delete result to a "not found in workspace" error.
pub fn deleted_or_not_found(
    deleted: bool,
    kind: &str,
    id: &str,
    workspace_id: &str,
) -> Result<(), AppError> {
    if deleted {
        Ok(())
    } else {
        Err(AppError::not_found(format!(
            "{kind} {id} not found in workspace {workspace_id}"
        )))
    }
}
