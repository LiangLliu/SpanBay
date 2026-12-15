//! `board_create` and `board_propose_change`: the main run builds its chat's run board (D-394)
//! or proposes a change to it (D-396).
//!
//! The tools' specs, the arguments (stages of nodes, each with a node
//! function, optional model role, dependencies inside its stage and the workspace-relative files
//! it writes), their checks against the board rules and the run limits, and the confirmation
//! cards. Offered only to a chat's own agent outside Plan mode, never to a sub-agent or a node
//! run. The calls reach the board through the run's [`RunControl`]: replacing an existing board
//! and every change wait on the user's answer to a `Question` gate first; the scheduler then runs
//! the board. A rejection keeps the board as it is. `submit_plan` takes the same `stages`.

use std::sync::{Arc, LazyLock};

use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};

use spanbay_base::error::AppError;
use spanbay_model::agent::board::{
    Board, BoardCaps, BoardChangePatch, BoardDraft, BoardGate, BoardGateNode, BoardOrigin,
    BoardStageDraft, BoardStageStatus, BoardTask, BoardTaskDraft, check_board_change,
    validate_board_stages,
};
use spanbay_model::agent::tools::{CallInspection, ToolClass, ToolSource, ToolSpec};
use spanbay_model::agent::{
    AgentModelRole, NODE_FUNCTIONS, NodeFunction, QuestionOption, TaskNodeKind,
};

use super::ask_user::ask;
use super::{AgentTool, RunControl, ToolContext, ToolOutput, ToolRegistry};
use crate::agent::gate::{GateAnswer, GateOutcome};
use crate::agent::limits::{BOARD_NODES, BOARD_STAGES};

/// The create tool's function name (a persisted identifier: never rename it).
pub const BOARD_CREATE: &str = "board_create";
/// The change tool's function name (a persisted identifier: never rename it).
pub const BOARD_PROPOSE_CHANGE: &str = "board_propose_change";
/// The board size caps of the run limits table.
pub const CAPS: BoardCaps = BoardCaps {
    stages: BOARD_STAGES,
    nodes: BOARD_NODES,
};
/// Longest board or stage title.
const MAX_TITLE_CHARS: usize = 120;
/// Longest goal or node brief.
const MAX_BRIEF_CHARS: usize = 4_000;
/// Files one node may declare.
const MAX_WRITES: usize = 32;
/// Longest declared path.
const MAX_PATH_BYTES: usize = 512;

/// The wire names of the functions a node may have (those with a node prompt), in display order.
fn node_function_names() -> Vec<&'static str> {
    NODE_FUNCTIONS
        .iter()
        .filter(|template| template.prompt.is_some())
        .map(|template| template.function.as_str())
        .collect()
}

/// The rule the main agent's prompt carries while it may build a board.
pub static BOARD_RULE: LazyLock<String> = LazyLock::new(|| {
    let names = node_function_names();
    let functions = match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.join(""),
    };
    format!(
        "Run board: when a task needs at least two stages, or at least three dependent steps, or \
         work that can run in parallel, build a board with board_create instead of a todo list: \
         serial stages, each with nodes (function {functions}) that depend only on nodes of \
         their own stage. Nodes run as separate sub-agents and receive their upstream outputs; \
         list in `writes` the files each node changes so nodes that share files run one at a \
         time. A simple task gets no board. While a board runs, a new request that changes it \
         goes through board_propose_change; only a brand-new task replaces the board with \
         board_create."
    )
});

/// The extra rule when the user asked for a board this turn.
pub const BOARD_FORCED_RULE: &str =
    "The user asked for a run board this turn: start with board_create.";

#[derive(Debug, Deserialize)]
struct TaskArg {
    key: String,
    title: String,
    #[serde(default)]
    brief: String,
    function: NodeFunction,
    #[serde(default)]
    model_role: Option<AgentModelRole>,
    #[serde(default)]
    kind: Option<TaskNodeKind>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    writes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct StageArg {
    title: String,
    tasks: Vec<TaskArg>,
}

#[derive(Debug, Deserialize)]
struct BoardArgs {
    title: String,
    #[serde(default)]
    goal: String,
    stages: Vec<StageArg>,
    #[serde(default)]
    rework: Vec<String>,
}

fn too_long(what: &str, text: &str, max: usize) -> Result<(), AppError> {
    if text.chars().count() > max {
        return Err(AppError::validation(format!(
            "{what} is longer than {max} characters"
        )));
    }
    Ok(())
}

/// `path` as a workspace-relative path with `/` separators, or why it is refused: empty,
/// absolute, a drive or UNC path, a control character, too long, or a `..` that leaves the
/// workspace. `.` parts and repeated separators are dropped.
///
/// # Errors
/// [`AppError::Validation`] naming the path.
pub fn normalize_write_path(path: &str) -> Result<String, AppError> {
    let refuse = |why: &str| AppError::validation(format!("writes entry '{path}' {why}"));
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(refuse("is empty"));
    }
    if trimmed.len() > MAX_PATH_BYTES || trimmed.chars().any(char::is_control) {
        return Err(refuse("is too long or has control characters"));
    }
    let unified = trimmed.replace('\\', "/");
    let bytes = unified.as_bytes();
    if unified.starts_with('/') || unified.starts_with('~') || (bytes.len() > 1 && bytes[1] == b':')
    {
        return Err(refuse("must be relative to the workspace"));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in unified.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(refuse("leaves the workspace"));
                }
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(refuse("names the workspace itself"));
    }
    Ok(parts.join("/"))
}

fn stages_of(stages: Vec<StageArg>) -> Result<Vec<BoardStageDraft>, AppError> {
    stages
        .into_iter()
        .map(|stage| {
            too_long("a stage title", &stage.title, MAX_TITLE_CHARS)?;
            let tasks = stage
                .tasks
                .into_iter()
                .map(|task| {
                    too_long("a node title", &task.title, MAX_TITLE_CHARS)?;
                    too_long("a node brief", &task.brief, MAX_BRIEF_CHARS)?;
                    if task.writes.len() > MAX_WRITES {
                        return Err(AppError::validation(format!(
                            "node '{}' declares more than {MAX_WRITES} files",
                            task.key
                        )));
                    }
                    let mut writes = task
                        .writes
                        .iter()
                        .map(|path| normalize_write_path(path))
                        .collect::<Result<Vec<_>, _>>()?;
                    writes.sort();
                    writes.dedup();
                    Ok(BoardTaskDraft {
                        key: task.key.trim().to_owned(),
                        title: task.title.trim().to_owned(),
                        brief: task.brief.trim().to_owned(),
                        function: task.function,
                        model_role: task.model_role,
                        kind: task.kind,
                        depends_on: task
                            .depends_on
                            .iter()
                            .map(|dep| dep.trim().to_owned())
                            .collect(),
                        writes,
                    })
                })
                .collect::<Result<Vec<_>, AppError>>()?;
            Ok(BoardStageDraft {
                title: stage.title.trim().to_owned(),
                tasks,
            })
        })
        .collect()
}

fn board_args(arguments: &Value) -> Result<BoardArgs, AppError> {
    let args: BoardArgs = serde_json::from_value(arguments.clone())
        .map_err(|error| AppError::validation(format!("Invalid arguments: {error}")))?;
    if args.title.trim().is_empty() {
        return Err(AppError::validation("title is empty"));
    }
    too_long("title", &args.title, MAX_TITLE_CHARS)?;
    too_long("goal", &args.goal, MAX_BRIEF_CHARS)?;
    Ok(args)
}

/// A whole board from `board_create` (or the `board` of `submit_plan`, with `origin` plan),
/// checked against the board rules and the run limits.
///
/// # Errors
/// [`AppError::Validation`] naming the first broken rule.
pub fn parse_draft(arguments: &Value, origin: BoardOrigin) -> Result<BoardDraft, AppError> {
    let args = board_args(arguments)?;
    let stages = stages_of(args.stages)?;
    validate_board_stages(&stages, CAPS).map_err(AppError::validation)?;
    Ok(BoardDraft {
        title: args.title.trim().to_owned(),
        goal: args.goal.trim().to_owned(),
        origin,
        stages,
    })
}

/// A change from `board_propose_change`, checked against the board rules; whether it fits the
/// current board is `check_board_change`'s check, before the card opens and again when it
/// applies.
///
/// # Errors
/// [`AppError::Validation`] naming the first broken rule.
pub fn parse_change(arguments: &Value) -> Result<BoardChangePatch, AppError> {
    let args = board_args(arguments)?;
    if args.rework.len() > BOARD_NODES {
        return Err(AppError::validation(format!(
            "rework lists at most {BOARD_NODES} nodes"
        )));
    }
    let stages = stages_of(args.stages)?;
    validate_board_stages(&stages, CAPS).map_err(AppError::validation)?;
    Ok(BoardChangePatch {
        title: args.title.trim().to_owned(),
        goal: args.goal.trim().to_owned(),
        stages,
        rework: args
            .rework
            .iter()
            .map(|key| key.trim().to_owned())
            .collect(),
    })
}

/// A confirmation question: the text, its options (1 confirms, 2 keeps the board; a replace
/// adds 3, keep it and treat the request as a change), single pick, and what the card shows.
pub type BoardQuestion = ((String, Vec<QuestionOption>, bool), BoardGate);

/// The question that confirms replacing `old` with a new board: "将替换现有看板，已完成 N/M".
/// Option 1 replaces, 2 keeps the board, 3 keeps it and treats the request as a change.
#[must_use]
pub fn replace_question(old: &Board, new_title: &str) -> BoardQuestion {
    let total = old.stages.iter().map(|s| s.tasks.len()).sum::<usize>();
    let done = old
        .stages
        .iter()
        .flat_map(|s| &s.tasks)
        .filter(|t| t.status.is_finished())
        .count();
    let question = (
        format!(
            "Replace the current run board \"{}\" ({done}/{total} done) with \"{new_title}\"? The old board is not kept.",
            old.title
        ),
        vec![
            QuestionOption {
                label: "Replace the board".to_owned(),
                detail: Some(format!("{done}/{total} done on the old board")),
            },
            QuestionOption {
                label: "Keep the current board".to_owned(),
                detail: Some("Nothing changes".to_owned()),
            },
            QuestionOption {
                label: "Treat it as a change".to_owned(),
                detail: Some("Keep the board and change it instead".to_owned()),
            },
        ],
        false,
    );
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    (
        question,
        BoardGate::Replace {
            done: count(done),
            total: count(total),
        },
    )
}

/// The question that confirms `patch` on `old`: what it adds, edits, reworks and removes.
#[must_use]
pub fn change_question(old: &Board, patch: &BoardChangePatch) -> BoardQuestion {
    let rework: Vec<&str> = patch.rework.iter().map(String::as_str).collect();
    let old_tasks: Vec<&BoardTask> = old.stages.iter().flat_map(|s| &s.tasks).collect();
    let mut added = Vec::new();
    let mut edited = Vec::new();
    let mut reworked = Vec::new();
    for (index, stage) in patch.stages.iter().enumerate() {
        for task in &stage.tasks {
            match old_tasks.iter().find(|old| old.key == task.key) {
                None => added.push(BoardGateNode {
                    stage: u32::try_from(index + 1).unwrap_or(u32::MAX),
                    title: task.title.trim().to_owned(),
                }),
                Some(_) if rework.contains(&task.key.as_str()) => {
                    reworked.push(task.title.trim().to_owned());
                }
                Some(old) if !old.matches_draft(task) => edited.push(task.title.trim().to_owned()),
                Some(_) => {}
            }
        }
    }
    let dropped: Vec<String> = old_tasks
        .iter()
        .filter(|old| {
            !patch
                .stages
                .iter()
                .flat_map(|s| &s.tasks)
                .any(|task| task.key == old.key)
        })
        .map(|old| old.title.clone())
        .collect();
    let kept_done_stages = old
        .stages
        .iter()
        .filter(|stage| stage.status == BoardStageStatus::Done)
        .filter(|stage| !stage.tasks.iter().any(|t| rework.contains(&t.key.as_str())))
        .count();
    let list = |items: &[String]| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(", ")
        }
    };
    let added_text: Vec<String> = added
        .iter()
        .map(|node| format!("{} (stage {})", node.title, node.stage))
        .collect();
    let question = (
        format!(
            "Change the run board \"{}\"? Added: {}. Edited: {}. Removed: {}. Rework: {}. Finished nodes and their outputs stay.",
            old.title,
            list(&added_text),
            list(&edited),
            list(&dropped),
            list(&reworked),
        ),
        vec![
            QuestionOption {
                label: "Apply the change".to_owned(),
                detail: None,
            },
            QuestionOption {
                label: "Keep the board as it is".to_owned(),
                detail: None,
            },
        ],
        false,
    );
    (
        question,
        BoardGate::Change {
            kept_done_stages: u32::try_from(kept_done_stages).unwrap_or(u32::MAX),
            added,
            edited,
            rework: reworked,
            dropped,
        },
    )
}

/// The JSON schema of `stages`, shared with `submit_plan`.
#[must_use]
pub fn stages_schema() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "maxItems": BOARD_STAGES,
        "description": "Serial stages; a stage starts when every node of the previous one is done or skipped.",
        "items": {
            "type": "object",
            "properties": {
                "title": {"type": "string", "maxLength": MAX_TITLE_CHARS},
                "tasks": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "key": {"type": "string", "description": "Unique short id; dependencies name it."},
                            "title": {"type": "string", "maxLength": MAX_TITLE_CHARS},
                            "brief": {"type": "string", "maxLength": MAX_BRIEF_CHARS, "description": "Everything the node's sub-agent needs; it sees nothing of this chat."},
                            "function": {"type": "string", "enum": node_function_names()},
                            "model_role": {"type": "string", "enum": ["fast", "deep", "vision", "task", "image", "pdf", "small"]},
                            "kind": {"type": "string", "enum": ["explore", "implement", "verify", "gate"], "description": "`gate`: a checkpoint; no sub-agent runs, the board waits for the user to confirm (a rejection fails the node)."},
                            "depends_on": {"type": "array", "items": {"type": "string"}, "description": "Keys of nodes of the same stage that must finish first."},
                            "writes": {"type": "array", "maxItems": MAX_WRITES, "items": {"type": "string"}, "description": "Workspace-relative files or folders the node changes; its file tools refuse any other path."}
                        },
                        "required": ["key", "title", "function"]
                    }
                }
            },
            "required": ["title", "tasks"]
        }
    })
}

fn board_schema(rework: bool) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": {
            "title": {"type": "string", "maxLength": MAX_TITLE_CHARS},
            "goal": {"type": "string", "maxLength": MAX_BRIEF_CHARS},
            "stages": stages_schema()
        },
        "required": ["title", "stages"]
    });
    if rework {
        schema["properties"]["rework"] = json!({
            "type": "array",
            "items": {"type": "string"},
            "description": "Keys of finished nodes to do again."
        });
    }
    schema
}

/// Whether the user picked option `choice` (numbered from 1) of a board question.
fn picked(outcome: &GateOutcome, choice: u8) -> bool {
    matches!(
        outcome,
        GateOutcome::Answered(GateAnswer::Question(answer))
            if !answer.skipped && answer.choices.as_slice() == [choice]
    )
}

/// Whether the user picked the first option (the confirming one) of a board question.
fn confirmed(outcome: &GateOutcome) -> bool {
    picked(outcome, 1)
}

/// `board_propose_change` (D-396): a change the board refuses goes back to the model before the
/// user sees a card; an accepted one waits for the user's confirmation, then applies.
async fn propose_change(
    ctx: &ToolContext<'_>,
    control: &dyn RunControl,
    current: Option<Board>,
    arguments: &Value,
) -> ToolOutput {
    let Some(current) = current else {
        return ToolOutput::error("This chat has no run board; build one with board_create.");
    };
    let patch = match parse_change(arguments) {
        Ok(patch) => patch,
        Err(error) => return ToolOutput::error(error.message()),
    };
    if let Err(why) = check_board_change(&current, &patch, CAPS) {
        return ToolOutput::error(format!("The change does not fit the board: {why}"));
    }
    let (question, gate) = change_question(&current, &patch);
    match ask(ctx, control, question, Some(gate), BOARD_PROPOSE_CHANGE).await {
        Ok(outcome) if confirmed(&outcome) => {}
        Ok(_) => {
            return ToolOutput::text(
                "The user kept the board as it is; do not change it unless they ask again.",
            );
        }
        Err(output) => return output,
    }
    match control.change_board(patch).await {
        Ok(_) => ToolOutput::text(
            "The user approved the change; the board goes on with it. Finished nodes kept their results.",
        ),
        Err(error) => ToolOutput::error(format!("The change was not applied: {error}")),
    }
}

/// `board_create` (D-394): replacing an existing board waits for the user's confirmation first.
async fn create(
    ctx: &ToolContext<'_>,
    control: &dyn RunControl,
    current: Option<Board>,
    arguments: &Value,
) -> ToolOutput {
    let draft = match parse_draft(arguments, BoardOrigin::Auto) {
        Ok(draft) => draft,
        Err(error) => return ToolOutput::error(error.message()),
    };
    if let Some(current) = current {
        let (question, gate) = replace_question(&current, &draft.title);
        match ask(ctx, control, question, Some(gate), BOARD_CREATE).await {
            Ok(outcome) if confirmed(&outcome) => {}
            Ok(outcome) if picked(&outcome, 3) => {
                return ToolOutput::text(
                    "The user kept the current board and wants this request as a change to it: call board_propose_change with the whole board as it should be (finished nodes stay as they are; list in `rework` any to redo).",
                );
            }
            Ok(_) => {
                return ToolOutput::text(
                    "The user kept the current board as it is; do not replace or change it unless they ask again.",
                );
            }
            Err(output) => return output,
        }
    }
    let (stages, nodes) = (
        draft.stages.len(),
        draft
            .stages
            .iter()
            .map(|stage| stage.tasks.len())
            .sum::<usize>(),
    );
    match control.replace_board(draft).await {
        Ok(board) => ToolOutput::text(format!(
            "The run board \"{}\" is running: {nodes} nodes in {stages} stages run as separate sub-agents and their results appear on the board. Do not do the nodes yourself; reply in one or two sentences that the board is running.",
            board.title
        )),
        Err(error) => ToolOutput::error(format!("The board was not built: {error}")),
    }
}

/// `board_create` or `board_propose_change`, carried out through the run's [`RunControl`].
pub struct BoardTool {
    spec: ToolSpec,
    change: bool,
}

/// Registers both board tools (a chat's own agent outside Plan mode only).
pub fn register(registry: &mut ToolRegistry) {
    for (name, change, description) in [
        (
            BOARD_CREATE,
            false,
            "Build this chat's run board for a complex task: serial stages of nodes that run as sub-agents. Replacing an existing board asks the user first.",
        ),
        (
            BOARD_PROPOSE_CHANGE,
            true,
            "Propose a change to this chat's running board: the whole board as it should be. The user confirms first; finished nodes stay unless listed in `rework`.",
        ),
    ] {
        registry.register(Arc::new(BoardTool {
            spec: ToolSpec {
                name: name.to_owned(),
                description: description.to_owned(),
                input_schema: board_schema(change),
                read_only: true,
                destructive: false,
                source: ToolSource::Builtin,
                class: ToolClass::Internal,
                parallel_safe: false,
            },
            change,
        }));
    }
}

impl AgentTool for BoardTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn inspect(
        &self,
        _ctx: &ToolContext<'_>,
        arguments: &Value,
    ) -> Result<CallInspection, AppError> {
        if self.change {
            parse_change(arguments)?;
        } else {
            parse_draft(arguments, BoardOrigin::Auto)?;
        }
        Ok(CallInspection {
            read_only: true,
            ..CallInspection::default()
        })
    }

    fn call<'a>(&'a self, ctx: &'a ToolContext<'a>, arguments: Value) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move {
            let Some(control) = ctx.control else {
                return ToolOutput::error(
                    "The board tools are only available to the chat's own agent.",
                );
            };
            let current = match control.load_board().await {
                Ok(current) => current,
                Err(error) => {
                    return ToolOutput::error(format!("The board could not be read: {error}"));
                }
            };
            if self.change {
                propose_change(ctx, control, current, &arguments).await
            } else {
                create(ctx, control, current, &arguments).await
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_paths_stay_inside_the_workspace() {
        assert_eq!(normalize_write_path("./src//a.rs").unwrap(), "src/a.rs");
        assert_eq!(
            normalize_write_path("src\\x\\..\\b.rs").unwrap(),
            "src/b.rs"
        );
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "C:\\x", "~/x", "."] {
            assert!(normalize_write_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_draft_with_a_cross_stage_dependency_or_a_planner_node_is_refused() {
        let node = |key: &str, function: &str, deps: Value| json!({"key": key, "title": key, "function": function, "depends_on": deps});
        let ok = json!({"title": "B", "stages": [
            {"title": "s1", "tasks": [node("a", "researcher", json!([])), node("b", "implementer", json!(["a"]))]},
        ]});
        let draft = parse_draft(&ok, BoardOrigin::Auto).unwrap();
        assert_eq!(draft.stages[0].tasks[1].depends_on, ["a"]);
        let cross = json!({"title": "B", "stages": [
            {"title": "s1", "tasks": [node("a", "researcher", json!([]))]},
            {"title": "s2", "tasks": [node("b", "implementer", json!(["a"]))]},
        ]});
        assert!(parse_draft(&cross, BoardOrigin::Auto).is_err());
        let planner = json!({"title": "B", "stages": [
            {"title": "s1", "tasks": [node("a", "planner", json!([]))]},
        ]});
        assert!(parse_draft(&planner, BoardOrigin::Auto).is_err());
    }
}
