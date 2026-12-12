//! Headless run board view-models (D-394..D-398): the Runs module's four card groups and the
//! board modal (serial stages, each a dependency graph of nodes, plus the node inspector).
//!
//! Single responsibility: state and pure derivation over `spanbay-model` board types. Loading is
//! the bridge's job: opening takes a loader closure, and every board change reloads the board and
//! hands it to [`BoardViewState::apply_snapshot`].

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use spanbay_core::model::agent::board::{
    Board, BoardCardGroup, BoardSessionCard, BoardStage, BoardStageStatus, BoardTask,
    BoardTaskStatus,
};
use spanbay_core::model::agent::{AgentModelRole, NODE_FUNCTIONS};

use super::process_graph::longest_path_layers;

/// The Runs module groups, in display order.
const BOARD_CARD_GROUPS: [BoardCardGroup; 4] = [
    BoardCardGroup::Running,
    BoardCardGroup::Attention,
    BoardCardGroup::Paused,
    BoardCardGroup::Done,
];

/// The open board modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenBoard {
    pub session_id: String,
    pub board: Board,
    /// The node the inspector shows.
    pub selected_task_id: Option<String>,
    /// Stages the user opened (`true`) or closed (`false`), by stage id; others follow the
    /// defaults of [`default_stage_open`].
    stage_toggles: HashMap<String, bool>,
}

/// The board state of the desktop: the Runs module cards and the open modal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardViewState {
    cards: Vec<BoardSessionCard>,
    open: Option<OpenBoard>,
}

/// How a stage shows in the modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageDisplay {
    /// Head only (a done stage).
    Collapsed,
    /// Head plus the node titles on one line (a stage not started yet).
    Compact,
    /// Head plus the node graph.
    Open,
}

/// One Runs module group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardCardGroupView<'a> {
    pub group: BoardCardGroup,
    /// Most recently updated first.
    pub cards: Vec<&'a BoardSessionCard>,
}

impl BoardCardGroupView<'_> {
    /// The group shows its empty line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }
}

/// The open board as the modal draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardModalView<'a> {
    pub board: &'a Board,
    pub stages: Vec<BoardStageView<'a>>,
    /// Finished nodes ([`BoardTaskStatus::is_finished`]) and all nodes.
    pub done: usize,
    pub total: usize,
    /// Nodes running now (the concurrency tag).
    pub running: usize,
    /// The inspector's node.
    pub selected: Option<NodeCardView<'a>>,
}

/// One stage of the modal.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardStageView<'a> {
    pub stage: &'a BoardStage,
    pub display: StageDisplay,
    /// Dependency-depth columns, left to right; a column of several nodes is parallel work.
    /// Empty unless [`StageDisplay::Open`].
    pub columns: Vec<Vec<NodeCardView<'a>>>,
}

/// A node card (and the inspector's head).
#[derive(Debug, Clone, PartialEq)]
pub struct NodeCardView<'a> {
    pub task: &'a BoardTask,
    /// The board's role, else the function's default.
    pub model_role: AgentModelRole,
    /// Waits for two or more upstream nodes.
    pub is_join: bool,
    /// Titles of the upstream nodes.
    pub upstream: Vec<&'a str>,
    /// Start to end, or to now while running.
    pub duration_ms: Option<u64>,
    pub selected: bool,
    /// A running node of the board writes a file this pending node also declares.
    pub write_wait: Option<WriteWait<'a>>,
}

/// What a pending node waits for before it may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteWait<'a> {
    pub node_title: &'a str,
    pub path: &'a str,
}

/// A stage opens by default while it runs, is paused or has an error; done and not-started stages
/// stay closed.
#[must_use]
const fn default_stage_open(status: BoardStageStatus) -> bool {
    matches!(
        status,
        BoardStageStatus::Running | BoardStageStatus::Paused | BoardStageStatus::Error
    )
}

impl BoardViewState {
    /// Replaces the Runs module cards.
    pub fn set_cards(&mut self, mut cards: Vec<BoardSessionCard>) {
        cards.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        self.cards = cards;
    }

    /// The four groups in display order, each most recently updated first.
    #[must_use]
    pub fn card_groups(&self) -> [BoardCardGroupView<'_>; 4] {
        BOARD_CARD_GROUPS.map(|group| BoardCardGroupView {
            group,
            cards: self
                .cards
                .iter()
                .filter(|card| card.group == group)
                .collect(),
        })
    }

    /// Number of cards (the module's header count).
    #[must_use]
    pub fn card_count(&self) -> usize {
        self.cards.len()
    }

    /// The open modal.
    #[must_use]
    pub const fn open_board(&self) -> Option<&OpenBoard> {
        self.open.as_ref()
    }

    /// Opens chat `session_id`'s board through `load`; stays closed when it has none. The
    /// inspector starts on the first running or failed node.
    pub fn open(&mut self, session_id: &str, load: impl FnOnce(&str) -> Option<Board>) -> bool {
        let Some(board) = load(session_id) else {
            return false;
        };
        let selected_task_id = default_selection(&board);
        self.open = Some(OpenBoard {
            session_id: session_id.to_owned(),
            board,
            selected_task_id,
            stage_toggles: HashMap::new(),
        });
        true
    }

    /// Closes the modal.
    pub fn close(&mut self) {
        self.open = None;
    }

    /// Opens a closed stage or closes an open one.
    pub fn toggle_stage(&mut self, stage_id: &str) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let Some(stage) = open.board.stages.iter().find(|stage| stage.id == stage_id) else {
            return;
        };
        let now_open = open.stage_open(stage);
        open.stage_toggles.insert(stage_id.to_owned(), !now_open);
    }

    /// Shows node `task_id` in the inspector (`None` closes it); unknown ids are ignored.
    pub fn select_task(&mut self, task_id: Option<&str>) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        match task_id {
            None => open.selected_task_id = None,
            Some(id) if find_task(&open.board, id).is_some() => {
                open.selected_task_id = Some(id.to_owned());
            }
            Some(_) => {}
        }
    }

    /// Replaces the open board with a freshly loaded `board`; returns whether it changed. A
    /// snapshot of the same board replaces it unless older; a snapshot of another board id replaces
    /// it (stage toggles and selection start over) unless it is older than the open one, which a
    /// replacement made stale.
    pub fn apply_snapshot(&mut self, board: Board) -> bool {
        let Some(open) = self.open.as_mut() else {
            return false;
        };
        if board.session_id != open.session_id || board.updated_at_ms < open.board.updated_at_ms {
            return false;
        }
        if board.id != open.board.id {
            open.stage_toggles.clear();
            open.selected_task_id = default_selection(&board);
        } else if open
            .selected_task_id
            .as_deref()
            .is_some_and(|id| find_task(&board, id).is_none())
        {
            open.selected_task_id = None;
        }
        open.board = board;
        true
    }

    /// The open board as the modal draws it, durations measured to `now_ms`.
    #[must_use]
    pub fn modal_view(&self, now_ms: i64) -> Option<BoardModalView<'_>> {
        let open = self.open.as_ref()?;
        let board = &open.board;
        let tasks = || board.stages.iter().flat_map(|stage| &stage.tasks);
        let running: Vec<&BoardTask> = tasks()
            .filter(|task| task.status == BoardTaskStatus::Running)
            .collect();
        let selected_id = open.selected_task_id.as_deref();
        let stages = board
            .stages
            .iter()
            .map(|stage| {
                let display = if open.stage_open(stage) {
                    StageDisplay::Open
                } else if stage.status == BoardStageStatus::Pending {
                    StageDisplay::Compact
                } else {
                    StageDisplay::Collapsed
                };
                let columns = if display == StageDisplay::Open {
                    stage_columns(stage)
                        .into_iter()
                        .map(|column| {
                            column
                                .into_iter()
                                .map(|task| node_card(stage, task, &running, selected_id, now_ms))
                                .collect()
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                BoardStageView {
                    stage,
                    display,
                    columns,
                }
            })
            .collect();
        let selected = selected_id.and_then(|id| {
            board.stages.iter().find_map(|stage| {
                stage
                    .tasks
                    .iter()
                    .find(|task| task.id == id)
                    .map(|task| node_card(stage, task, &running, selected_id, now_ms))
            })
        });
        Some(BoardModalView {
            board,
            stages,
            done: tasks().filter(|task| task.status.is_finished()).count(),
            total: tasks().count(),
            running: running.len(),
            selected,
        })
    }
}

impl OpenBoard {
    /// Whether `stage` shows its graph: the user's toggle, else the default for its status.
    #[must_use]
    pub fn stage_open(&self, stage: &BoardStage) -> bool {
        self.stage_toggles
            .get(&stage.id)
            .copied()
            .unwrap_or_else(|| default_stage_open(stage.status))
    }
}

/// The nodes of `stage` in dependency-depth columns, each column in stage order.
#[must_use]
fn stage_columns(stage: &BoardStage) -> Vec<Vec<&BoardTask>> {
    let index: HashMap<&str, usize> = stage
        .tasks
        .iter()
        .enumerate()
        .map(|(i, task)| (task.key.as_str(), i))
        .collect();
    let links: Vec<(usize, usize)> = stage
        .tasks
        .iter()
        .enumerate()
        .flat_map(|(to, task)| {
            task.depends_on
                .iter()
                .filter_map(|dep| index.get(dep.as_str()).map(|&from| (from, to)))
                .collect::<Vec<_>>()
        })
        .collect();
    let layers = longest_path_layers(vec![0; stage.tasks.len()], &links);
    let mut columns: Vec<Vec<&BoardTask>> =
        vec![Vec::new(); layers.iter().max().map_or(0, |&deepest| deepest + 1)];
    for (task, &layer) in stage.tasks.iter().zip(&layers) {
        columns[layer].push(task);
    }
    columns
}

fn node_card<'a>(
    stage: &'a BoardStage,
    task: &'a BoardTask,
    running: &[&'a BoardTask],
    selected_id: Option<&str>,
    now_ms: i64,
) -> NodeCardView<'a> {
    let upstream: Vec<&str> = task
        .depends_on
        .iter()
        .filter_map(|key| stage.tasks.iter().find(|t| &t.key == key))
        .map(|t| t.title.as_str())
        .collect();
    let write_wait = (task.status == BoardTaskStatus::Pending)
        .then(|| {
            running.iter().find_map(|other| {
                task.writes
                    .iter()
                    .find(|path| other.writes.contains(path))
                    .map(|path| WriteWait {
                        node_title: other.title.as_str(),
                        path: path.as_str(),
                    })
            })
        })
        .flatten();
    NodeCardView {
        task,
        model_role: task.model_role.unwrap_or_else(|| {
            NODE_FUNCTIONS
                .iter()
                .find(|template| template.function == task.function)
                .map_or(AgentModelRole::Task, |template| template.default_role)
        }),
        is_join: upstream.len() > 1,
        upstream,
        duration_ms: task.started_at_ms.map(|start| {
            let end = task.finished_at_ms.unwrap_or(now_ms);
            u64::try_from(end.saturating_sub(start)).unwrap_or(0)
        }),
        selected: selected_id == Some(task.id.as_str()),
        write_wait,
    }
}

fn find_task<'a>(board: &'a Board, id: &str) -> Option<&'a BoardTask> {
    board
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .find(|task| task.id == id)
}

fn default_selection(board: &Board) -> Option<String> {
    board
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .find(|task| {
            matches!(
                task.status,
                BoardTaskStatus::Running | BoardTaskStatus::Failed
            )
        })
        .map(|task| task.id.clone())
}
