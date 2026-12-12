//! The request, workspace, Flow, Mock, history, import/export and system use-cases and DTOs.
//!
//! Single responsibility: the API-workbench use-cases over the `AppState` composition root that
//! `spanbay-app-state` owns. `spanbay-desktop` and `spanbay-gpui` call the `*_impl` use-cases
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

// Every item has one public path: the re-export at this module's root (D-391).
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

// Shell-facing API: DTOs and `*_impl` use-cases the desktop host and UI shell call.
pub use ai_run_service::{
    AiCompareEstimateDto, AiCompareEvent, AiCompareResultDto, AiCompareRow, AiCompareRunInput,
    AiRequestRunInput, ai_compare_estimate_impl, ai_compare_run_impl, ai_request_cancel_impl,
    ai_request_run_impl,
};
pub use app_info_service::{
    AppInfoDto, SecretStoreState, ShellInfo, app_info_impl, secret_store_state,
    settings_registry_get_impl,
};
pub use data_service::{
    ChatRetentionPreviewDto, ClearAttachmentsOptions, DataBackupDto, DataClearReportDto,
    DataCompactDto, StorageUsageDto, chat_retention_apply_impl, chat_retention_preview_impl,
    chat_retention_run_impl, clear_attachments_impl, clear_captured_bodies_impl, data_backup_impl,
    data_compact_impl, start_chat_retention_job, storage_usage_impl,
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
    VariableScope, environment_compare_impl, environment_delete_impl, environment_duplicate_impl,
    environment_list_impl, environment_resolved_list_impl, environment_restore_impl,
    environment_save_impl, environment_secret_copy_impl, environment_variable_define,
    first_free_environment_name, notify_environments_changed,
};
#[cfg(any(test, feature = "test-support"))]
pub use execution_service::request_execute_impl;
pub use execution_service::{
    ExecutionContext, ExecutionMeta, Persistence, SentCredentials, execute_request_pipeline_traced,
    execution_cancel_impl, execution_context_for,
    request_body_validate_file_path_with_context_impl, request_execute_draft_impl,
    request_execute_draft_to_file_impl, response_cookie_entries, run_collection_impl,
    runs_pre_request_scripts,
};
pub use factory_service::{flow_new, mock_server_new};
pub use flow_service::{
    FlowListEntryDto, flow_delete_impl, flow_delete_with_undo_impl, flow_list_impl, flow_run_impl,
    flow_run_list_impl, flow_save_async_impl, flow_save_impl,
};
pub use global_context_service::{
    AppGlobalsDto, GlobalContextSnapshotDto, GlobalKeyUsageDto, GlobalProfileDto, GlobalRefItemDto,
    SaveAppGlobalsInput, SaveGlobalProfileInput, app_global_secret_copy_impl,
    app_globals_save_impl, current_global_scopes, global_context_get_impl,
    global_profile_activate_impl, global_profile_delete_impl, global_profile_save_impl,
    notify_global_context_changed, scan_global_references,
};
#[cfg(test)]
pub(crate) use history_cookies_service::history_export_har_impl;
pub use history_cookies_service::{
    HISTORY_EXPORT_FILE_NAME, HISTORY_MAX_PAGE_SIZE, HISTORY_PAGE_SIZE, HISTORY_UNDO_MAX_ROWS,
    HistoryExportResult, HistoryExportScope, HistoryPageDto, HistoryRemoveResult,
    cookie_jar_delete_expired_impl, cookie_jar_delete_many_impl, cookie_jar_export_impl,
    cookie_jar_export_save_suggested_filename, cookie_jar_export_save_to_path_impl,
    cookie_jar_import_impl, cookie_jar_import_open_file_from_path_impl, cookie_jar_list_impl,
    cookie_jar_restore_many_impl, cookie_jar_update_flags_impl, cookie_jar_update_value_impl,
    history_clear_filtered_impl, history_entries_delete_impl, history_entries_undo_impl,
    history_export_save_to_path_impl, history_get_impl, history_page_impl,
    history_restore_many_impl, history_run_children_impl,
};
#[cfg(test)]
pub(crate) use import_export_service::postman_export_suggested_filename;
pub use import_export_service::{
    MAX_IMPORT_FILE_BYTES, collection_import_text_impl, environment_export_impl,
    environment_import_text_impl, postman_export_filename, postman_export_impl,
    postman_export_save_to_path_impl, postman_import_text_impl, read_capped,
    response_save_bytes_to_path_impl, response_save_handle_to_path_impl,
    response_save_to_path_impl, response_suggested_file_name,
};
pub use import_service::{
    ImportClashDto, ImportClashKind, ImportConflict, ImportPreviewDto, ScriptCompatIssue,
    import_preview_impl, request_curl_import_impl, script_compat_list_impl,
};
pub use items_service::{
    TlsCertificateDto, certificate_delete_impl, certificate_list_impl, certificate_save_impl,
};
pub use mock_service::{
    mock_openapi_import_impl, mock_port_suggest_impl, mock_recording_routes_impl,
    mock_recording_set_impl, mock_route_from_log_impl, mock_runtime_config,
    mock_server_clear_logs_impl, mock_server_data_get_impl, mock_server_data_reset_impl,
    mock_server_delete_impl, mock_server_delete_with_undo_impl, mock_server_duplicate_impl,
    mock_server_export_save_to_path_impl, mock_server_export_suggested_filename,
    mock_server_import_json_impl, mock_server_import_mockoon_impl, mock_server_list_impl,
    mock_server_logs_impl, mock_server_logs_subscribe_impl, mock_server_logs_unsubscribe_impl,
    mock_server_save_impl, mock_server_start_impl, mock_server_state_reset_impl,
    mock_server_status_list_impl, mock_server_stop_impl, validate_mock_server,
};
pub use oauth_service::{
    OAuthTokenInput, TokenInfoDto, oauth_token_clear_impl, oauth_token_fetch_impl,
    oauth_token_refresh_impl, oauth_token_status_impl, oauth_token_store_as_impl,
};
pub use open_service::{launch_confirmed, open_path_impl, open_path_validate};
pub use request_model_service::{
    AuthPreview, AuthPreviewLocation, AuthSource, EffectiveAuth, EffectiveAuthInput,
    draft_normalize, request_effective_auth,
};
pub use response_service::{BodySource, response_filter_jsonpath_impl, response_format_body_impl};
pub use reveal_service::{reveal_path_impl, reveal_path_validate};
pub use secret_hosts::{
    DeclaredHostDto, HostSource, carried_secret, declared_hosts, ensure_secret_hosts_declared,
    environment_declared_hosts_impl, environment_hosts, host_listed, host_of_url,
};
pub use snippet_service::request_code_snippet_impl;
pub use system_checks::{
    CaBundleInfoDto, ProxyTestDto, ProxyTestOutcome, network_ca_test_impl, network_proxy_test_impl,
};
pub use system_service::{open_external_validate, system_open_external_impl};
pub use tab_session_service::{
    DropReason, DroppedTab, EditorTab, RestoredSession, RestoredTab, SessionTab,
    TAB_SESSION_VERSION, TabSession, tab_session_load, tab_session_save,
};
pub use tree_copy_service::{CopyItemInput, CopyItemKind, CopyItemResult, tree_copy_impl};
pub use tree_service::{
    DeletedKind, RestoreFailureDto, RestoreReportDto, collection_delete_impl, delete_discarding,
    folder_delete_impl, request_delete_impl, restore_deleted_impl,
};
pub use unresolved_scan::{
    UnresolvedCollectionDto, UnresolvedRequestDto, UnresolvedVariableDto,
    environment_unresolved_scan_impl, request_tokens,
};
pub use validation_service::{
    ValidationIssue, first_issue_error, mock_server_issues, validate_flow,
};
pub use workspace_read_service::{
    request_get_any_workspace_impl, request_get_impl, request_get_with_revision_impl,
    request_sidebar_rows_impl, workspace_folder_list_impl,
};
#[cfg(test)]
pub(crate) use workspace_service::folder_list_impl;
pub use workspace_service::{
    LAST_WORKSPACE_MESSAGE, collection_list_impl, collection_save_checked_impl,
    collection_save_impl, folder_revision, folder_save_checked_impl, folder_save_impl,
    globals_get_impl, globals_save_impl, request_list_impl, request_move_impl, request_revision,
    request_save_checked_impl, request_save_impl, workspace_bound_chat_count_impl,
    workspace_create_impl, workspace_delete_impl, workspace_delete_synced_impl,
    workspace_item_counts_impl, workspace_list_impl, workspace_rename_impl,
    workspace_seed_default_impl, workspace_touch_impl,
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
