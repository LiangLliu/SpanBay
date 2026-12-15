//! Resuming a run after the app restarted (D-407..D-410): the stored facts a resume reads.
//!
//! What survives a restart and what a resume decides from: the replay class of a tool call (may
//! it run again), the persisted human gates (an answer is bound to its gate id), the counters a
//! run carries across a resume and the resume state of an interrupted run. Storage lives in
//! `spanbay-store`; the decisions in `spanbay-agent` and the app layer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::tools::{ToolClass, ToolSource, ToolSpec};

/// The meaning of the stored resume facts (replay classes, counters, rewritten results). A run
/// written under another format is not resumed: dev builds may change what they mean without a
/// schema change.
pub const RESUME_FORMAT: u32 = 1;

/// Whether a tool call may run again after the app stopped while it ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayClass {
    /// Reads only: running it again changes nothing.
    Pure,
    /// Changes workspace files through the file-change journal, which tells afterwards whether it
    /// took effect.
    Journaled,
    /// May have changed something no record guarantees (a command, a request, a board mutation, an
    /// MCP tool).
    SideEffect,
    /// Hands work to a sub-agent whose own chat survives (`task`).
    Delegated,
    /// Waits for the user without a post-gate side effect (`ask_user`, `submit_plan`).
    Gate,
}

impl ReplayClass {
    /// The stable storage string (`agent_tool_calls.replay_class`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pure => "pure",
            Self::Journaled => "journaled",
            Self::SideEffect => "side_effect",
            Self::Delegated => "delegated",
            Self::Gate => "gate",
        }
    }

    /// The class a storage string names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Pure,
            Self::Journaled,
            Self::SideEffect,
            Self::Delegated,
            Self::Gate,
        ]
        .into_iter()
        .find(|class| class.as_str() == text)
    }

    /// The class of a call of `spec`. An MCP tool counts as pure only when its read-only hint is
    /// in force (a trusted, reviewed server); anything that runs, sends or changes outside the
    /// journal is a side effect.
    #[must_use]
    pub fn of(spec: &ToolSpec) -> Self {
        match spec.name.as_str() {
            "task" => return Self::Delegated,
            "ask_user" | "submit_plan" => return Self::Gate,
            "write_file" | "edit_file" | "delete_file" | "move_file" => {
                return Self::Journaled;
            }
            // Board actions mutate after their confirmation gate; `create_request` may write
            // unjournaled when the blob store fails.
            "board_create" | "board_propose_change" | "create_request" => {
                return Self::SideEffect;
            }
            // Reads a background process; after a restart it reports that the process is gone.
            "shell_output" => return Self::Pure,
            _ => {}
        }
        if matches!(spec.source, ToolSource::Mcp { .. }) {
            return if spec.read_only {
                Self::Pure
            } else {
                Self::SideEffect
            };
        }
        match spec.class {
            ToolClass::Read | ToolClass::SpanBayRead | ToolClass::Network | ToolClass::Internal => {
                Self::Pure
            }
            ToolClass::Edit | ToolClass::Exec | ToolClass::SpanBayWrite => Self::SideEffect,
        }
    }
}

/// Where an interrupted run stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeState {
    /// Not interrupted, or never judged.
    #[default]
    None,
    /// The user may resume it.
    Resumable,
    /// A later run took it up.
    Resumed,
    /// The user chose not to resume it.
    Dismissed,
    /// It cannot be resumed ([`RunResume::note`] says why).
    Unresumable,
}

impl ResumeState {
    /// The stable storage string (`agent_runs.resume_state`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Resumable => "resumable",
            Self::Resumed => "resumed",
            Self::Dismissed => "dismissed",
            Self::Unresumable => "unresumable",
        }
    }

    /// The state a storage string names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::None,
            Self::Resumable,
            Self::Resumed,
            Self::Dismissed,
            Self::Unresumable,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
    }
}

/// Why an interrupted run cannot be resumed (`agent_runs.resume_note`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnresumableReason {
    /// Written under another [`RESUME_FORMAT`].
    Format,
    /// The chat was deleted.
    Deleted,
    /// The chat has no model.
    Model,
    /// The chat's folder is gone.
    Workspace,
    /// It was resumed `MAX_RESUMES` times already.
    Limit,
    /// It used all its steps.
    Steps,
    /// Its kind is resumed through its parent or its board.
    Kind,
}

impl UnresumableReason {
    /// The stable storage string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Format => "format",
            Self::Deleted => "deleted",
            Self::Model => "model",
            Self::Workspace => "workspace",
            Self::Limit => "limit",
            Self::Steps => "steps",
            Self::Kind => "kind",
        }
    }
}

/// An interrupted run's resume facts, on its summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResume {
    pub state: ResumeState,
    /// Why it cannot be resumed ([`UnresumableReason::as_str`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What a run has used that a resumed run goes on counting from (`agent_runs.counters_json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCounters {
    /// Model steps the runs this one resumes made before it.
    #[serde(default)]
    pub steps_before: u32,
    /// Times this logical run was resumed.
    #[serde(default)]
    pub resumes: u32,
    /// `task` calls made.
    #[serde(default)]
    pub subagents: u32,
    /// Tokens the run tree used.
    #[serde(default)]
    pub tokens: u64,
    /// Calls of the tools with a per-run allowance, by tool name.
    #[serde(default)]
    pub uses: BTreeMap<String, u32>,
    /// Cost cap passes, by cap (a currency, or `tokens`).
    #[serde(default)]
    pub cap_passes: BTreeMap<String, i64>,
    /// What the run tree spent, by currency, in millionths.
    #[serde(default)]
    pub spend: BTreeMap<String, i64>,
}

/// What a stored gate waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingGateKind {
    Approval,
    Question,
    Plan,
    Cost,
    /// A run board's gate node.
    BoardNode,
}

impl PendingGateKind {
    /// The stable storage string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Plan => "plan",
            Self::Cost => "cost",
            Self::BoardNode => "board_node",
        }
    }

    /// The kind a storage string names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Approval,
            Self::Question,
            Self::Plan,
            Self::Cost,
            Self::BoardNode,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
    }
}

/// Where a live stored gate stands. Closed gates are deleted rather than kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingGateStatus {
    Open,
    /// The user answered; the answer waits to be used (by the live run or a resume).
    Answered,
}

impl PendingGateStatus {
    /// The stable storage string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
        }
    }

    /// The status a storage string names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Open, Self::Answered]
            .into_iter()
            .find(|status| status.as_str() == text)
    }
}

/// One stored human gate (`agent_pending_gates`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingGate {
    /// The run that waits on it.
    pub run_id: String,
    /// Approvals, plans and questions: the call id; cost: `cost:<cap>:<n>`; board: the node's task id.
    pub gate_id: String,
    pub session_id: String,
    /// The tool call it belongs to; `None` for a cost pause or a board node.
    pub call_id: Option<String>,
    pub kind: PendingGateKind,
    /// The card as it was shown.
    pub payload: serde_json::Value,
    /// SHA-256 of the call it asks about (tool name and arguments), checked when a stored
    /// answer is used after a restart.
    pub card_digest: String,
    pub status: PendingGateStatus,
    /// The answer, once given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<serde_json::Value>,
    pub opened_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_ms: Option<i64>,
}

#[cfg(test)]
mod tests;
