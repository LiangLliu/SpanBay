//! The run board (D-394..D-396): one per chat, serial stages, a dependency graph of nodes inside
//! each stage.
//!
//! The board's data and its pure rules (structure validation, stage
//! status, which node statuses count as finished). Storage lives in `spanbay-store`; the caps are
//! the run limits table's and come in as [`BoardCaps`].

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::roles::{AgentModelRole, NodeFunction};
use super::{FileChangeKind, FileChangeStatus, TaskNodeKind, validate_dependency_graph};

/// The composer's board switch: whether this turn may, must or must not build a run board.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardMode {
    /// The agent decides by the task's complexity.
    #[default]
    Auto,
    /// Build a board this turn.
    Build,
    /// No board this turn: the board tools are not offered.
    None,
}

/// How a board came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardOrigin {
    /// The main run built it for a complex task.
    Auto,
    /// An approved plan built it.
    Plan,
}

/// The state of a whole board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardStatus {
    Running,
    Paused,
    /// A node waits for the user (approval, question, change card).
    Attention,
    Error,
    Done,
    /// It was running when the app quit; continues only when the user resumes it.
    Interrupted,
}

impl BoardStatus {
    /// The Runs module group of a board in this state.
    #[must_use]
    pub const fn card_group(self) -> BoardCardGroup {
        match self {
            Self::Running => BoardCardGroup::Running,
            Self::Attention | Self::Error => BoardCardGroup::Attention,
            Self::Paused | Self::Interrupted => BoardCardGroup::Paused,
            Self::Done => BoardCardGroup::Done,
        }
    }
}

/// The four groups of the Runs module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardCardGroup {
    Running,
    /// Needs the user or ended in an error.
    Attention,
    Paused,
    Done,
}

/// The eight states of a node (D-395).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardTaskStatus {
    Pending,
    Running,
    Done,
    Paused,
    /// An upstream node failed, was cancelled or is blocked itself.
    Blocked,
    Failed,
    Skipped,
    Cancelled,
}

impl BoardTaskStatus {
    /// Done or skipped: counts toward progress ("done") and never runs again unless reworked.
    #[must_use]
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Skipped)
    }

    /// Whether a node downstream of one in this state is blocked.
    #[must_use]
    pub const fn blocks_downstream(self) -> bool {
        matches!(self, Self::Failed | Self::Blocked | Self::Cancelled)
    }
}

/// The state of a stage, derived from its nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardStageStatus {
    Pending,
    Running,
    Paused,
    Error,
    Done,
}

impl BoardStageStatus {
    /// The status of a stage whose nodes are in `statuses`.
    #[must_use]
    pub fn of(statuses: &[BoardTaskStatus]) -> Self {
        let any = |wanted: &[BoardTaskStatus]| statuses.iter().any(|s| wanted.contains(s));
        if statuses.iter().all(|s| s.is_finished()) {
            Self::Done
        } else if any(&[BoardTaskStatus::Failed, BoardTaskStatus::Blocked]) {
            Self::Error
        } else if any(&[BoardTaskStatus::Running]) {
            Self::Running
        } else if any(&[BoardTaskStatus::Paused, BoardTaskStatus::Cancelled]) {
            Self::Paused
        } else if statuses.iter().any(|&s| s != BoardTaskStatus::Pending) {
            Self::Running
        } else {
            Self::Pending
        }
    }
}

/// A chat's board as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub session_id: String,
    /// New on every replacement.
    pub id: String,
    pub title: String,
    pub goal: String,
    pub origin: BoardOrigin,
    pub status: BoardStatus,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    /// In execution order.
    pub stages: Vec<BoardStage>,
}

/// One serial stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardStage {
    pub id: String,
    /// Position, from 0.
    pub ord: u32,
    pub title: String,
    /// Derived from [`Self::tasks`].
    pub status: BoardStageStatus,
    /// Earliest start of its nodes.
    pub started_at_ms: Option<i64>,
    /// Latest end of its nodes once the stage is done.
    pub finished_at_ms: Option<i64>,
    /// In display order.
    pub tasks: Vec<BoardTask>,
}

/// One node: the work one sub-agent run does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardTask {
    pub id: String,
    pub stage_id: String,
    /// The model's name for the node, unique in the board; dependencies name it.
    pub key: String,
    pub title: String,
    /// What the node is asked to do.
    pub brief: String,
    pub function: NodeFunction,
    /// `None`: the function's default role.
    pub model_role: Option<AgentModelRole>,
    pub kind: Option<TaskNodeKind>,
    pub status: BoardTaskStatus,
    /// Times the node was started.
    pub attempt: u32,
    /// Percent, 0 to 100.
    pub progress: u8,
    pub output_summary: Option<String>,
    /// Structured output as JSON text.
    pub output_json: Option<String>,
    pub error: Option<String>,
    /// User guidance waiting for or given to the node's run.
    pub guidance: Option<String>,
    pub started_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
    /// Position in its stage, from 0.
    pub ord: u32,
    /// Keys of upstream nodes of the same stage.
    pub depends_on: Vec<String>,
    /// Workspace-relative paths the node declares it writes; nodes sharing one run one at a time.
    #[serde(default)]
    pub writes: Vec<String>,
}

/// A whole board to create or to replace the chat's board with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardDraft {
    pub title: String,
    #[serde(default)]
    pub goal: String,
    pub origin: BoardOrigin,
    pub stages: Vec<BoardStageDraft>,
}

/// A stage of a [`BoardDraft`] or a [`BoardChangePatch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardStageDraft {
    pub title: String,
    pub tasks: Vec<BoardTaskDraft>,
}

/// A node of a [`BoardStageDraft`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardTaskDraft {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub brief: String,
    pub function: NodeFunction,
    #[serde(default)]
    pub model_role: Option<AgentModelRole>,
    #[serde(default)]
    pub kind: Option<TaskNodeKind>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Workspace-relative paths the node will write (normalized at the tool boundary).
    #[serde(default)]
    pub writes: Vec<String>,
}

/// A change to a running board (D-396): the whole board as it should be afterwards.
///
/// Stages match the current ones by position and nodes by key. A finished node must stay as it
/// is, in the same stage, unless it is listed in [`Self::rework`]; an unfinished node may change,
/// move or go; an unknown key is a new node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardChangePatch {
    pub title: String,
    #[serde(default)]
    pub goal: String,
    pub stages: Vec<BoardStageDraft>,
    /// Keys of finished nodes to do again: they may change and go back to pending.
    #[serde(default)]
    pub rework: Vec<String>,
}

impl BoardTask {
    /// Whether `draft` describes this node unchanged: title, brief, function, role, kind, files
    /// and dependencies (in any order).
    #[must_use]
    pub fn matches_draft(&self, draft: &BoardTaskDraft) -> bool {
        let mut before: Vec<&str> = self.depends_on.iter().map(String::as_str).collect();
        let mut after: Vec<&str> = draft.depends_on.iter().map(String::as_str).collect();
        before.sort_unstable();
        after.sort_unstable();
        before.dedup();
        after.dedup();
        self.title == draft.title.trim()
            && self.brief == draft.brief.trim()
            && self.function == draft.function
            && self.model_role == draft.model_role
            && self.kind == draft.kind
            && self.writes == draft.writes
            && before == after
    }
}

/// Longest node key.
pub const MAX_KEY_CHARS: usize = 64;

/// Whether `key` is a usable node key: 1 to [`MAX_KEY_CHARS`] characters, no control
/// characters, no spaces at either end (keys are compared as written).
fn is_node_key(key: &str) -> bool {
    !key.is_empty()
        && key.trim() == key
        && key.chars().count() <= MAX_KEY_CHARS
        && !key.chars().any(char::is_control)
}

/// Checks a change (D-396) against chat's current board `current` before it is shown or
/// applied: the structure rules, and that it keeps every finished (done or skipped) node as it
/// is in its stage and every done stage unchanged unless they are listed in `rework`; reworked
/// keys must be finished nodes the change keeps. Cancelled and other unfinished nodes may change,
/// move or go.
///
/// # Errors
/// The first broken rule, in English.
pub fn check_board_change(
    current: &Board,
    patch: &BoardChangePatch,
    caps: BoardCaps,
) -> Result<(), String> {
    if patch.title.trim().is_empty() {
        return Err("a board needs a title".to_owned());
    }
    validate_board_stages(&patch.stages, caps)?;
    if patch.rework.len() > caps.nodes {
        return Err("the change reworks more nodes than the board holds".to_owned());
    }
    let rework: Vec<&str> = patch.rework.iter().map(String::as_str).collect();
    let mut wanted: HashMap<&str, (usize, &BoardTaskDraft)> = HashMap::new();
    for (index, stage) in patch.stages.iter().enumerate() {
        for task in &stage.tasks {
            wanted.insert(task.key.as_str(), (index, task));
        }
    }
    for (index, stage) in current.stages.iter().enumerate() {
        let reworks_stage = stage
            .tasks
            .iter()
            .any(|task| rework.contains(&task.key.as_str()));
        if stage.status == BoardStageStatus::Done && !reworks_stage {
            let same = patch.stages.get(index).is_some_and(|next| {
                next.title.trim() == stage.title && next.tasks.len() == stage.tasks.len()
            });
            if !same {
                return Err(format!("stage '{}' is done and cannot change", stage.title));
            }
        }
        for task in &stage.tasks {
            let reworked = rework.contains(&task.key.as_str());
            if reworked && !task.status.is_finished() {
                return Err(format!(
                    "node '{}' is not finished; only finished nodes are reworked",
                    task.key
                ));
            }
            if !task.status.is_finished() || reworked {
                if reworked && !wanted.contains_key(task.key.as_str()) {
                    return Err(format!("reworked node '{}' is missing", task.key));
                }
                continue;
            }
            let unchanged = wanted
                .get(task.key.as_str())
                .is_some_and(|&(next_stage, next)| next_stage == index && task.matches_draft(next));
            if !unchanged {
                return Err(format!(
                    "node '{}' is finished and cannot change, move or go",
                    task.key
                ));
            }
        }
    }
    let on_board = |key: &str| {
        current
            .stages
            .iter()
            .flat_map(|stage| &stage.tasks)
            .any(|task| task.key == key)
    };
    if let Some(key) = patch.rework.iter().find(|key| !on_board(key)) {
        return Err(format!("reworked node '{key}' is not on the board"));
    }
    Ok(())
}

/// What a board confirmation card shows (the `board` of a `Question` gate): replacing the
/// chat's board, or a change to it. Node lists hold node titles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BoardGate {
    /// `board_create` while the chat has a board: it goes, with `done` of `total` nodes finished.
    Replace { done: u32, total: u32 },
    /// `board_propose_change`.
    Change {
        /// Done stages the change keeps as they are.
        kept_done_stages: u32,
        /// New nodes with the stage they join.
        added: Vec<BoardGateNode>,
        /// Unfinished nodes whose title, brief, function, role, dependencies or files change.
        edited: Vec<String>,
        /// Finished nodes done again.
        rework: Vec<String>,
        /// Nodes the change removes.
        dropped: Vec<String>,
    },
}

/// A new node on a change card: its stage (numbered from 1) and title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardGateNode {
    pub stage: u32,
    pub title: String,
}

/// A board on the Runs module: one card per chat that has one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSessionCard {
    pub session_id: String,
    pub session_title: String,
    pub board_id: String,
    pub board_title: String,
    pub status: BoardStatus,
    pub group: BoardCardGroup,
    /// Finished nodes ([`BoardTaskStatus::is_finished`]).
    pub done: u32,
    pub total: u32,
    pub stage_count: u32,
    /// Position of the first unfinished stage; `None` when every stage is done.
    pub current_stage_ord: Option<u32>,
    pub current_stage_title: Option<String>,
    pub updated_at_ms: i64,
    /// Node statuses per stage, stages and nodes in order (the card's dot rows).
    pub stages: Vec<Vec<BoardTaskStatus>>,
    /// The chat's project folder.
    pub workspace_dir: Option<String>,
    /// Nodes running now.
    pub running: u32,
    /// Nodes the board may run at once (`ai.agent.board_concurrency`).
    pub concurrency: u32,
    /// Nodes whose run waits for the user (approval, question or cost pause).
    pub waiting: u32,
}

/// The size caps of one board (the run limits table's `BOARD_STAGES` and `BOARD_NODES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardCaps {
    pub stages: usize,
    /// All stages together.
    pub nodes: usize,
}

/// Checks the structure of `stages`: 1 to `caps.stages` stages, none empty, at most `caps.nodes`
/// nodes, non-empty unique keys and titles, no planner node, dependencies only on nodes of the same
/// stage and no cycle.
///
/// # Errors
/// The first rule broken, in English.
pub fn validate_board_stages(stages: &[BoardStageDraft], caps: BoardCaps) -> Result<(), String> {
    if stages.is_empty() || stages.len() > caps.stages {
        return Err(format!(
            "a board has 1 to {} stages; this one has {}",
            caps.stages,
            stages.len()
        ));
    }
    let nodes: usize = stages.iter().map(|stage| stage.tasks.len()).sum();
    if nodes > caps.nodes {
        return Err(format!(
            "a board has at most {} nodes; this one has {nodes}",
            caps.nodes
        ));
    }
    let mut stage_of: HashMap<&str, usize> = HashMap::with_capacity(nodes);
    for (index, stage) in stages.iter().enumerate() {
        if stage.title.trim().is_empty() {
            return Err(format!("stage {index} has no title"));
        }
        if stage.tasks.is_empty() {
            return Err(format!("stage '{}' has no node", stage.title));
        }
        for task in &stage.tasks {
            if task.key.trim().is_empty() || task.title.trim().is_empty() {
                return Err(format!(
                    "every node of stage '{}' needs a key and a title",
                    stage.title
                ));
            }
            for key in std::iter::once(&task.key).chain(&task.depends_on) {
                if !is_node_key(key) {
                    return Err(format!(
                        "node key '{key}' must be 1 to {MAX_KEY_CHARS} characters without \
                         spaces at its ends or control characters"
                    ));
                }
            }
            if task.depends_on.len() > caps.nodes {
                return Err(format!("node '{}' has too many dependencies", task.key));
            }
            if task.function == NodeFunction::Planner {
                return Err(format!("node '{}' cannot be a planner", task.key));
            }
            if stage_of.insert(task.key.as_str(), index).is_some() {
                return Err(format!("node key '{}' is used twice", task.key));
            }
        }
    }
    for (index, stage) in stages.iter().enumerate() {
        for task in &stage.tasks {
            for dep in &task.depends_on {
                if stage_of
                    .get(dep.as_str())
                    .is_some_and(|&other| other != index)
                {
                    return Err(format!(
                        "node '{}' depends on '{dep}' of another stage; stages run in order",
                        task.key
                    ));
                }
            }
        }
        let graph: Vec<(&str, &[String])> = stage
            .tasks
            .iter()
            .map(|task| (task.key.as_str(), task.depends_on.as_slice()))
            .collect();
        validate_dependency_graph(&graph)?;
    }
    Ok(())
}

/// Why a child or board node run ended (`agent_board_tasks.output_json.end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeEndReason {
    Completed,
    StepLimit,
    CostLimit,
    ContextFull,
    Failed,
    Cancelled,
    Suspended,
}

impl NodeEndReason {
    /// The stable wire name (`snake_case`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::StepLimit => "step_limit",
            Self::CostLimit => "cost_limit",
            Self::ContextFull => "context_full",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Suspended => "suspended",
        }
    }

    /// Whether the run stopped short of a clean completion.
    #[must_use]
    pub const fn is_partial(self) -> bool {
        !matches!(self, Self::Completed)
    }
}

/// What a file change recorded in the journal did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedFileKind {
    Create,
    Edit,
    Delete,
}

impl ChangedFileKind {
    /// The stable wire name (`snake_case`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Edit => "edit",
            Self::Delete => "delete",
        }
    }
}

/// One journaled file change left by a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFileFact {
    pub path: String,
    pub kind: ChangedFileKind,
    pub added: u32,
    pub removed: u32,
    pub status: FileChangeStatus,
}

/// One saved-request change (`create_request`) left by a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedRequestFact {
    /// Stored reference (`spanbay-request://<workspace>/<request>`), or display path if absent.
    #[serde(rename = "ref")]
    pub request_ref: String,
    /// Human-readable request placement (`SpanBay: Collection/Folder/Name`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub kind: FileChangeKind,
    pub status: FileChangeStatus,
}

/// Summary of `shell` calls executed by a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandFacts {
    pub count: u32,
    pub failed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_command: Option<String>,
}

/// Summary of folder changes detected outside the file-change journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntrackedFacts {
    pub count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sample: Vec<String>,
}

/// One HTTP request (`send_request`) summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestSummaryFact {
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

/// Summary of HTTP requests (`send_request`) executed by a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestFacts {
    pub count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last: Vec<RequestSummaryFact>,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// Host-computed facts of one child or board node run (never model claims).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunFacts {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<ChangedFileFact>,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub changed_files_more: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_requests: Vec<ChangedRequestFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<CommandFacts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untracked: Option<UntrackedFacts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requests: Option<RequestFacts>,
}

impl RunFacts {
    /// Whether the run left no recorded file, request, command, untracked or HTTP facts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed_files.is_empty()
            && self.changed_files_more == 0
            && self.changed_requests.is_empty()
            && self.commands.is_none()
            && self.untracked.is_none()
            && self.requests.is_none()
    }
}

/// Structured output of a board node run stored in `agent_board_tasks.output_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeOutput {
    pub end: NodeEndReason,
    pub attempt: u32,

    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub report: String,
    #[serde(flatten)]
    pub facts: RunFacts,
}

#[cfg(test)]
mod tests {
    use super::{BoardStageStatus, BoardTaskStatus};

    #[test]
    fn a_cancelled_node_is_not_progress_and_its_stage_is_paused_not_done() {
        let cancelled = BoardTaskStatus::Cancelled;
        assert!(!cancelled.is_finished());
        assert_eq!(
            BoardStageStatus::of(&[BoardTaskStatus::Done, cancelled]),
            BoardStageStatus::Paused
        );
        assert_eq!(
            BoardStageStatus::of(&[BoardTaskStatus::Done, BoardTaskStatus::Skipped]),
            BoardStageStatus::Done
        );
    }
}
