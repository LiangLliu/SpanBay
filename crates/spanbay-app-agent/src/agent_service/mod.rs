//! Agent harness use-cases: chat sessions, the tool-calling run lifecycle, approvals, the queue,
//! MCP servers, skills, tools.
//!
//! Connect the pure pieces in `crate::agent` (runner, registry, MCP client,
//! search, skills) to the store, the LLM client and the settings. A shell calls only the
//! use-case functions re-exported from `app`.

mod approval;
mod attachments;
mod board;
mod board_controls;
mod board_scheduler;
mod catalog;
mod change_diff;
mod changes;
mod config;
mod context_breakdown;
mod context_payload;
pub(crate) mod host;
mod lifecycle;
mod model_info;
pub(crate) mod node_facts;
mod open;
mod plan;
mod policies;
mod processes;
mod queue;
pub(crate) mod request_changes;
mod resolve;
mod resume;
mod roles;
mod run;
mod search_check;
mod sessions;
mod skill_delivery;
mod subagent;
#[cfg(test)]
mod tests;
mod title;
mod tool_output;
mod tools;
mod topology;
mod transcribe;
mod trust;
mod untracked;
mod work;
mod workspace_info;

pub use approval::{agent_approval_answer, agent_question_answer};
pub(crate) use attachments::store_for;
pub use attachments::{
    PickedFile, PickedKind, agent_attachment_describe_path, agent_attachment_gc,
    agent_attachment_get, agent_attachment_get_bytes, agent_attachment_put_bytes,
    agent_attachment_put_path, agent_attachment_read_image, agent_blob_put, agent_blob_read,
};
pub use board::agent_board;
pub use board_controls::{
    BoardView, agent_board_cards, agent_board_get, agent_board_node_changes,
    agent_board_node_confirm, agent_board_node_retry, agent_board_node_skip, agent_board_node_stop,
    agent_board_pause, agent_board_resume, agent_board_stop, agent_board_subscribe,
    agent_board_unsubscribe,
};
pub use catalog::tool_entries;
pub use catalog::{
    AgentSkillEntry, AgentToolEntry, PermissionRuleView, RuleInactive,
    agent_permission_rule_views_all, agent_skill_entries, agent_tool_entries,
};
pub use change_diff::{ChangeDiff, agent_change_diff, agent_change_net_diff};
pub use changes::{
    agent_change_keep, agent_change_revert_hunk, agent_change_undo, agent_changes_list,
};
pub use config::{
    agent_mcp_last_seq, agent_mcp_server_delete, agent_mcp_server_list, agent_mcp_server_log,
    agent_mcp_server_restart, agent_mcp_server_save, agent_mcp_server_save_from_sync,
    agent_mcp_server_test, agent_mcp_subscribe, agent_mcp_tool_review, agent_mcp_unsubscribe,
    agent_skill_import, agent_skill_list, agent_skill_refs_discover, agent_skill_remove,
    agent_skill_set_enabled, agent_tool_list,
};
pub use context_breakdown::{ContextBreakdown, agent_context_breakdown};
pub use context_payload::{
    FILE_INLINE_MAX_BYTES, MAX_CONTEXTS_PER_MESSAGE, MESSAGE_FILE_INLINE_BUDGET,
};
pub use open::{agent_attachment_open, agent_image_open};
pub use plan::{agent_plan_approve, agent_plan_set};
pub use policies::{
    BlockedRule, agent_blocked_rules, agent_permission_rule_delete, agent_permission_rule_list,
    agent_tool_policy_list, agent_tool_policy_set,
};
pub use processes::{agent_process_kill, agent_process_list};
pub use queue::{
    agent_queue_add, agent_queue_clear, agent_queue_list, agent_queue_remove, agent_queue_steer,
    agent_queue_update,
};
pub use resume::{
    RestoredAnswer, agent_gate_answer, agent_gates_restored, agent_run_dismiss, agent_run_resume,
};
pub use roles::{AgentRoleStatus, RoleWarning, agent_roles_get};
pub use run::{
    agent_attention_subscribe, agent_context_compact, agent_message_edit, agent_message_retry,
    agent_queue_resume, agent_run_continue, agent_run_start, agent_run_steer, agent_run_stop,
    agent_run_stop_all, agent_run_subscribe, agent_run_unsubscribe, agent_turn_changes,
    queue_changed,
};
pub use search_check::{SearchTestResultDto, ai_search_test};
#[cfg(test)]
pub(crate) use sessions::agent_session_delete_message_preview;
pub use sessions::{
    AgentPageRequest, agent_message_prepare_edit, agent_message_prepare_retry,
    agent_session_bind_spanbay, agent_session_create, agent_session_delete,
    agent_session_delete_message, agent_session_dismiss_notice, agent_session_export_redacted,
    agent_session_get, agent_session_list, agent_session_restore, agent_session_search,
    agent_session_update,
};
pub(crate) use subagent::{interrupted_child, run_subagent};
pub use title::agent_session_generate_title;
pub use tool_output::agent_tool_output_read;
pub(crate) use tool_output::agent_tool_output_read_all;
pub use topology::agent_run_topology;
pub use trust::{agent_folder_trust_list, agent_folder_trust_revoke, agent_folder_trust_set};
pub use work::{RunningWork, agent_work_stop, app_running_work};
pub use workspace_info::{
    WorkspaceEntryKind, WorkspaceInfo, WorkspaceSearchEntry, WorkspaceSkillDir,
    agent_workspace_info, workspace_search_files,
};
