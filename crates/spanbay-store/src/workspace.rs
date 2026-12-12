//! Workspace data as free functions: reads take a [`Connection`](rusqlite::Connection), writes a
//! [`crate::Tx`] and never open a transaction themselves, so a caller composes several writes
//! into one unit with [`crate::write`].
//!
//! Tests: a module's own suite lives in `<module>/tests.rs`, suites spanning several modules in
//! `tests/`, shared fixtures in a `#[cfg(test)]` `test_support.rs`.

mod cookies;
mod data_usage;
mod environments;
mod global_profiles;
mod hierarchy;
mod history;
mod items;
mod process_ledger;
mod requests;
mod runs;
mod settings;
mod sync_stamps;
mod system;
mod tab_sessions;
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
pub use cookies::save_cookie_jar_entry;
pub use cookies::{
    delete_cookie_jar_entries, delete_expired_cookie_jar_entries, import_cookie_jar_entries,
    list_cookie_jar, restore_cookie_jar_entries, save_cookie_jar_entries,
    update_cookie_jar_entry_flags, update_cookie_jar_entry_value,
};
pub use data_usage::{
    CaptureUsage, ChatUsage, ClearableAttachment, attachment_count, capture_usage, chat_usage,
    chats_with_attachments, clearable_attachments, database_page_bytes, forget_attachment_previews,
    retention_candidates,
};
pub use environments::{
    collection_revision, delete_environment, environment_id_occupied, environment_name_taken,
    environment_revision, get_environment, globals_revision, list_environments,
    list_global_variables, save_environment, save_global_variables,
};
pub use global_profiles::{
    active_global_profile, app_globals_revision, delete_global_profile, get_global_profile,
    global_profile_name_taken, global_profile_revision, list_app_global_variables,
    list_global_profiles, resolve_global_scopes, save_app_global_variables, save_global_profile,
    set_active_global_profile, sync_global_profile_stamps, sync_stamp_global_profile,
};
pub(crate) use hierarchy::row_id_exists;
#[cfg(any(test, feature = "test-support"))]
pub use hierarchy::workspace_tree;
pub use hierarchy::{
    collection_workspace_id, delete_collection, delete_folder, delete_workspace,
    folder_request_links, get_collection, get_folder, get_workspace, import_ids_occupied,
    list_collections, list_folders, list_request_sidebar_rows, list_workspace_folders,
    list_workspaces, relink_request_folder, rename_workspace, save_collection, save_folder,
    save_imported_collection, save_script_state, save_workspace, touch_workspace, workspace_count,
};
#[cfg(any(test, feature = "test-support"))]
pub use history::list_execution_history;
pub use history::{
    HISTORY_MOCK_RETENTION, HISTORY_RETENTION_PER_WORKSPACE, HistoryRows,
    delete_filtered_execution_history, get_execution_history,
    get_execution_history_for_export_by_ids, history_capacity, query_execution_history,
    query_execution_history_for_export, query_run_children, restore_execution_history_entries,
    save_execution_history, save_execution_history_batch, scrub_history_value,
    take_execution_history_entries,
};
pub use items::{
    delete_flow, delete_mock_server, delete_tls_certificate, get_flow, get_mock_server, list_flows,
    list_mock_server_ports, list_mock_servers, list_tls_certificates, save_flow, save_mock_server,
    save_tls_certificate,
};
pub use process_ledger::{ledger_record, ledger_remove, ledger_take_all};
pub(crate) use requests::http_method_from_storage;
pub use requests::{
    agent_touched_request_ids, clear_request_agent_touched, delete_request, get_request,
    get_requests_by_ids, list_request_urls, list_requests, list_requests_by_collection,
    list_requests_by_folders, mark_request_agent_touched, move_request, request_workspace,
    save_request,
};
#[cfg(any(test, feature = "test-support"))]
pub use runs::get_collection_run;
pub use runs::{last_flow_runs, list_flow_runs, save_collection_run, save_flow_run};
#[cfg(any(test, feature = "test-support"))]
pub use settings::save_app_setting;
pub use settings::{
    ProxyPasswordWrite, list_app_settings, raw_app_setting_json, save_app_settings,
};
pub use sync_stamps::{
    WorkspaceSyncStamps, list_sync_export_files, sync_section_times, sync_stamp_collection,
    sync_stamp_environment, sync_stamp_mcp_server, sync_workspace_stamps, update_sync_export_files,
};
pub use system::{agent_session_folders, count_workspace_items};
pub use tab_sessions::{MAX_TAB_SESSION_BYTES, load_tab_session, save_tab_session};
