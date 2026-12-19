//! Agent harness persistence: sessions and their SpanBay binding, the message list, search, the
//! queue, runs and the run board, the tool-call audit, the file-change journal, tool policies,
//! permission rules, folder trust, MCP servers and their tool pins, skills, attachment rows.
//!
//! One submodule per table family; this file holds the helpers they share. Reads take a
//! `Connection`, writes a [`crate::Tx`].

macro_rules! active_run_statuses {
    () => {
        "('queued', 'running', 'waiting_approval')"
    };
}

macro_rules! boundary_sql {
    () => {
        "(m.role = 'user'
    AND COALESCE(json_extract(m.meta_json, '$.steered'), 0) = 0
    AND COALESCE(json_extract(m.meta_json, '$.system'), 0) = 0)"
    };
}

mod attachments;
mod binding;
mod board;
mod board_graph;
mod calls;
mod edits;
mod mcp;
mod messages;
mod pins;
mod queue;
mod resume;
mod rules;
mod runs;
mod search;
mod sessions;
mod skills;
#[cfg(test)]
pub(crate) mod test_support;
mod trust;

use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;

use crate::StorageError;

pub use attachments::{
    delete_attachment_rows, get_attachment, get_extracted_attachment, insert_attachment,
    insert_extracted_attachment, journal_blob_shas, list_message_attachments,
    list_session_attachments, list_unreferenced_attachments, referenced_shas,
};
#[cfg(any(test, feature = "test-support"))]
pub use attachments::{
    link_message_attachments, set_attachment_created_at_ms, set_attachment_thumb,
};
pub use binding::{
    SpanBayBinding, count_bound_sessions, session_spanbay_binding, set_session_spanbay_binding,
};
pub use board::{
    BoardRunIds, PendingChanges, RunExtras, SessionBoardMeta, SubagentStatusCounts, UnseenRun,
    agent_cost_since, agent_pending_changes, agent_pending_changes_batch, agent_run_extras,
    agent_run_last_answer, agent_run_last_answers, agent_session_board_meta,
    agent_session_cost_by_currency, agent_subagent_status_counts, list_board_run_ids,
    list_unseen_agent_runs, mark_agent_run_seen, mark_agent_runs_seen, set_agent_run_extras,
};
pub use board_graph::{
    apply_change_patch, board_task_status, board_task_writes, list_board_cards, load_board,
    mark_interrupted_boards_on_startup, record_board_task_output, replace_board, set_board_status,
    set_board_task_guidance, set_board_task_progress, set_board_task_status, switch_board_status,
};
pub use calls::{
    delete_file_change, delete_mcp_tool_policies, delete_tool_policy, finish_file_change,
    get_file_changes, get_tool_call, insert_file_change, list_applying_file_changes,
    list_chat_file_changes, list_run_file_changes, list_run_tool_calls, list_runs_file_changes,
    list_runs_tool_calls, list_tool_calls, list_tool_policy, set_file_change_status,
    set_tool_call_spill_ref, set_tool_policy, turn_file_changes, update_file_change_after_revert,
    upsert_tool_call,
};
pub use edits::{delete_message, edit_user_message, prepare_retry, preview_message_deletion};
pub use mcp::{
    MCP_REVIEW_PENDING, delete_agent_mcp_server, list_agent_mcp_servers, mcp_review_baseline,
    save_agent_mcp_server, save_agent_mcp_server_with_review, set_mcp_review_baseline,
};
#[cfg(test)]
pub(crate) use messages::upsert_partial_assistant;
pub use messages::{
    PENDING_RESULT_TEXT, agent_session_has_user_messages, append_agent_message,
    append_assistant_with_pending_results, append_compaction_summary, get_agent_message,
    list_agent_messages, list_messages_after, list_messages_around, list_messages_page,
    list_model_history, list_run_messages_with_prompt, list_runs_messages, set_message_stop_reason,
    update_tool_result_part, update_tool_result_parts, upsert_partial_assistant_fast,
};
pub use pins::{clear_mcp_tool_pins, mcp_tool_pins, pin_mcp_tools};
pub use queue::{
    add_queued_turn, clear_queue, list_queue, pop_queue_front, remove_queued_turn, requeue_front,
    sessions_with_queue, take_queued_turn, update_queued_turn,
};
pub use resume::{
    CallStart, StoredSteer, answer_pending_gate, call_starts, close_pending_gate, close_run_gates,
    delete_steer, drop_steers, drop_trailing_partials, get_pending_gate, list_steers,
    mark_tool_call_started, move_steers, open_pending_gate, push_steer, release_steers,
    restored_gates, run_gates, supersede_session_gates, take_run_gates,
};
pub use rules::{
    delete_permission_rule, list_all_permission_rules, list_permission_rules, save_permission_rule,
};
#[cfg(any(test, feature = "test-support"))]
pub use runs::list_session_main_runs;
pub use runs::{
    agent_runs_by_ids, board_task_run_ids, child_run_of_call, clear_run_board_task,
    dismiss_child_runs, dismiss_task_runs, get_agent_run, has_active_agent_run, insert_agent_run,
    interrupt_unfinished_agent_runs, latest_board_task_runs, list_agent_runs,
    list_child_agent_runs, list_session_chat_runs, resumable_run_of_session, resumable_task_run,
    resume_chain_run_ids, resume_from, run_counters, set_run_board_task, set_run_counters,
    switch_resume_state, unjudged_interrupted_runs, update_agent_run,
};

pub use search::search_agent_messages;
pub use sessions::{
    add_session_usage, add_session_usage_rollup, clear_session_notice, end_full_access,
    get_agent_session, list_agent_sessions, plan_mode_sessions, purge_deleted_sessions,
    restore_session, save_agent_session, save_session_todos, set_session_plan_mode,
    soft_delete_session,
};
pub use skills::{
    delete_agent_skill_flag, list_agent_skill_flags, referenced_skill_snapshots,
    set_agent_skill_enabled,
};
pub use trust::{
    folder_trust_get, folder_trust_list, folder_trust_revoke, folder_trust_set, is_folder_trusted,
};

/// A stored value that parses to nothing known.
fn invalid(column: &'static str, value: impl Into<String>) -> StorageError {
    StorageError::InvalidStoredValue {
        table: "agent",
        column,
        value: value.into(),
    }
}

/// Arguments the store refuses to write.
fn invalid_data(reason: impl Into<String>) -> StorageError {
    StorageError::InvalidAgentData {
        reason: reason.into(),
    }
}

/// Parses the column text [`crate::sql::enum_text`] wrote.
fn parse_enum<T: DeserializeOwned>(column: &'static str, text: &str) -> Result<T, StorageError> {
    crate::sql::enum_from_text(text).ok_or_else(|| invalid(column, text))
}

/// Fails with [`StorageError::InvalidAgentData`] unless chat session `id` exists (tombstoned or
/// not).
fn require_session(connection: &Connection, id: &str) -> Result<(), StorageError> {
    let exists: bool = connection
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM agent_sessions WHERE id = ?1)")?
        .query_row(params![id], |row| row.get(0))?;
    if !exists {
        return Err(invalid_data(format!("chat session {id} not found")));
    }
    Ok(())
}
