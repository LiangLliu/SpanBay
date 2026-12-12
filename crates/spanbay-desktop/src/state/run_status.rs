//! Normalized lifecycle states for chat run rows, tool calls and status pills, and the mappings
//! from the stored and live states the core reports.

use spanbay_core::model::agent::{
    AgentRunStatus, AgentTodoStatus, AgentToolCallRecord, ToolCallStatus,
};

/// Normalized visual lifecycle state for any Execution Graph node or group member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphNodeStatus {
    Pending,
    Queued,
    Running,
    Waiting,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
    Skipped,
    /// The user said no.
    Denied,
    /// A rule or the mode refused the call.
    Blocked,
    /// The approval timed out; the call did not run.
    TimedOut,
    /// The approval became moot before an answer.
    Expired,
    /// A newer instruction replaced the call.
    Superseded,
}

impl GraphNodeStatus {
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Waiting)
    }

    /// Only a real failure; the "N failed" counts read this.
    #[must_use]
    pub const fn is_terminal_error(self) -> bool {
        matches!(self, Self::Failed)
    }

    /// Ended in a failure or a warning state (interrupted, blocked, timed out).
    #[must_use]
    pub const fn is_warning_or_error(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Interrupted | Self::Blocked | Self::TimedOut
        )
    }
}

/// Maps a persisted [`AgentTodoStatus`] to [`GraphNodeStatus`].
#[must_use]
pub const fn map_todo_status(status: AgentTodoStatus) -> GraphNodeStatus {
    match status {
        AgentTodoStatus::Pending => GraphNodeStatus::Pending,
        AgentTodoStatus::InProgress => GraphNodeStatus::Running,
        AgentTodoStatus::Completed => GraphNodeStatus::Completed,
        AgentTodoStatus::Cancelled => GraphNodeStatus::Cancelled,
    }
}

#[must_use]
pub const fn map_run_status(status: AgentRunStatus) -> GraphNodeStatus {
    match status {
        AgentRunStatus::Queued => GraphNodeStatus::Queued,
        AgentRunStatus::Running => GraphNodeStatus::Running,
        AgentRunStatus::WaitingApproval => GraphNodeStatus::Waiting,
        AgentRunStatus::Completed => GraphNodeStatus::Completed,
        AgentRunStatus::Failed => GraphNodeStatus::Failed,
        AgentRunStatus::Cancelled => GraphNodeStatus::Cancelled,
        AgentRunStatus::Interrupted => GraphNodeStatus::Interrupted,
    }
}

/// Maps a topology tool status string (`spanbay-app-agent` `topology.rs`).
#[must_use]
pub fn map_tool_status(status: &str) -> GraphNodeStatus {
    match status {
        "ok" => GraphNodeStatus::Completed,
        "running" => GraphNodeStatus::Running,
        "waiting_approval" => GraphNodeStatus::Waiting,
        "denied" => GraphNodeStatus::Denied,
        "blocked" => GraphNodeStatus::Blocked,
        "timed_out" => GraphNodeStatus::TimedOut,
        "error" => GraphNodeStatus::Failed,
        "interrupted" => GraphNodeStatus::Interrupted,
        "cancelled" => GraphNodeStatus::Cancelled,
        "expired" => GraphNodeStatus::Expired,
        "superseded" => GraphNodeStatus::Superseded,
        _ => GraphNodeStatus::Pending,
    }
}

/// Maps how a live tool call ended.
#[must_use]
pub const fn map_tool_call_status(status: ToolCallStatus) -> GraphNodeStatus {
    match status {
        ToolCallStatus::Ok => GraphNodeStatus::Completed,
        ToolCallStatus::Error => GraphNodeStatus::Failed,
        ToolCallStatus::Interrupted => GraphNodeStatus::Interrupted,
        ToolCallStatus::Denied => GraphNodeStatus::Denied,
        ToolCallStatus::Blocked => GraphNodeStatus::Blocked,
        ToolCallStatus::Cancelled => GraphNodeStatus::Cancelled,
        ToolCallStatus::ApprovalTimedOut => GraphNodeStatus::TimedOut,
        ToolCallStatus::Expired => GraphNodeStatus::Expired,
        ToolCallStatus::Superseded => GraphNodeStatus::Superseded,
    }
}

/// Whether `decided_by` names a policy/rule/mode block rather than a user denial.
#[must_use]
pub fn is_blocked_decider(decided_by: Option<&str>) -> bool {
    matches!(decided_by, Some("mode" | "plan"))
        || decided_by.is_some_and(|by| by.starts_with("hard_block:") || by.starts_with("block:"))
}

/// Maps a stored audit row. The table keeps Interrupted as `output-error` (or an unfinished state
/// when the process crashed) and Blocked as `output-denied`; `placeholder` (the result is the
/// crash-recovery marker) and `decided_by` tell them apart.
#[must_use]
pub fn map_audit_tool_state(record: &AgentToolCallRecord, placeholder: bool) -> GraphNodeStatus {
    match record.state.as_str() {
        "output-available" => GraphNodeStatus::Completed,
        "output-error" if placeholder => GraphNodeStatus::Interrupted,
        "output-error" => GraphNodeStatus::Failed,
        "output-denied" if is_blocked_decider(record.decided_by.as_deref()) => {
            GraphNodeStatus::Blocked
        }
        "output-denied" => GraphNodeStatus::Denied,
        "output-cancelled" => GraphNodeStatus::Cancelled,
        "approval-timed-out" => GraphNodeStatus::TimedOut,
        "approval-expired" => GraphNodeStatus::Expired,
        "output-superseded" => GraphNodeStatus::Superseded,
        _ if placeholder => GraphNodeStatus::Interrupted,
        "approval-requested" => GraphNodeStatus::Waiting,
        _ => GraphNodeStatus::Running,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_rows_and_topology_strings_keep_every_tool_outcome_apart() {
        let row = |state: &str, decided_by: Option<&str>| AgentToolCallRecord {
            session_id: "s".into(),
            call_id: "c".into(),
            run_id: "r".into(),
            message_id: None,
            name: "shell".into(),
            class: "exec".into(),
            state: state.into(),
            args_json: "{}".into(),
            risk: "low".into(),
            decided_by: decided_by.map(str::to_owned),
            decision: None,
            decided_ms: None,
            started_ms: None,
            ended_ms: None,
            exit_code: None,
            truncated: false,
            output_bytes: 0,
            spill_ref: None,
            requested_ms: None,
        };
        let cases = [
            ("output-available", None, false, GraphNodeStatus::Completed),
            ("output-error", None, false, GraphNodeStatus::Failed),
            ("output-error", None, true, GraphNodeStatus::Interrupted),
            (
                "output-denied",
                Some("user"),
                false,
                GraphNodeStatus::Denied,
            ),
            (
                "output-denied",
                Some("hard_block:sudo"),
                false,
                GraphNodeStatus::Blocked,
            ),
            (
                "output-denied",
                Some("block:tool"),
                false,
                GraphNodeStatus::Blocked,
            ),
            (
                "output-denied",
                Some("block:rule:r1"),
                false,
                GraphNodeStatus::Blocked,
            ),
            (
                "output-denied",
                Some("plan"),
                false,
                GraphNodeStatus::Blocked,
            ),
            (
                "output-denied",
                Some("mode"),
                false,
                GraphNodeStatus::Blocked,
            ),
            ("output-cancelled", None, false, GraphNodeStatus::Cancelled),
            ("approval-timed-out", None, false, GraphNodeStatus::TimedOut),
            ("approval-expired", None, false, GraphNodeStatus::Expired),
            (
                "output-superseded",
                None,
                false,
                GraphNodeStatus::Superseded,
            ),
            ("approval-requested", None, false, GraphNodeStatus::Waiting),
            (
                "approval-requested",
                None,
                true,
                GraphNodeStatus::Interrupted,
            ),
            ("input-available", None, true, GraphNodeStatus::Interrupted),
            ("input-streaming", None, false, GraphNodeStatus::Running),
        ];
        for (state, by, placeholder, want) in cases {
            assert_eq!(
                map_audit_tool_state(&row(state, by), placeholder),
                want,
                "{state} {by:?} placeholder={placeholder}"
            );
        }
        for (s, want) in [
            ("denied", GraphNodeStatus::Denied),
            ("blocked", GraphNodeStatus::Blocked),
            ("timed_out", GraphNodeStatus::TimedOut),
            ("expired", GraphNodeStatus::Expired),
            ("superseded", GraphNodeStatus::Superseded),
            ("interrupted", GraphNodeStatus::Interrupted),
        ] {
            assert_eq!(map_tool_status(s), want);
        }
    }
}
