//! The run board's use cases for the UI: read a chat's board and the Runs module's cards,
//! follow board changes, pause and resume a board, and stop, retry (with guidance, optionally
//! after undoing its file changes), skip one node, or confirm or reject a waiting gate node.
//! Steering a node is steering its run (`agent_run_steer` with the node's run id from
//! [`BoardView::node_runs`]).
//!
//! Check what the user asked for against the board and hand the rest to
//! the scheduler (`board_scheduler`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use spanbay_agent::agent::dto::{BoardEvent, BoardEventKind};
use spanbay_agent::agent::gate::GateAnswer;
use spanbay_agent::agent::runtime::LiveBoard;
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::time;
use spanbay_model::agent::board::{Board, BoardSessionCard, BoardStatus, BoardTaskStatus};
use spanbay_model::agent::resume::PendingGateKind;
use spanbay_model::agent::{AgentQuestionAnswer, FileChange, FileChangeStatus};
use spanbay_model::events::{EventSink, Sequenced};
use spanbay_store::agent;

use super::board_scheduler::{
    GATE_CONFIRM, GATE_REJECT, detach_cancelled, emit, end_detached, ensure_chat_model_for,
    find_task, kick, live, unfinished_nodes,
};
use super::changes::agent_change_undo;
use super::host::blocking;

/// A chat's board as the board modal shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardView {
    pub board: Board,
    /// The latest run of each node that has run, by board task id: the node detail shows it
    /// (its tool calls, thinking, file changes and errors) and steering targets it.
    pub node_runs: HashMap<String, String>,
}

/// Chat `session_id`'s board, or `None` when it has none.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be read.
pub fn agent_board_get(state: &AppState, session_id: &str) -> Result<Option<BoardView>, AppError> {
    let connection = state.db().conn()?;
    let Some(board) = agent::load_board(&connection, session_id)? else {
        return Ok(None);
    };
    let node_runs = agent::latest_board_task_runs(&connection, &board.id)?;
    Ok(Some(BoardView { board, node_runs }))
}

/// One card per chat that has a board, most recently updated first (the Runs module).
///
/// # Errors
/// [`AppError::Database`] when the store cannot be read.
pub fn agent_board_cards(state: &AppState) -> Result<Vec<BoardSessionCard>, AppError> {
    let concurrency = u32::from(state.settings().ai.agent.board_concurrency);
    Ok(agent::list_board_cards(&*state.db().conn()?, concurrency)?)
}

/// Follows every board change from `from_seq` (replayed when still kept); returns the
/// subscription id.
///
/// # Errors
/// [`AppError::Conflict`] when the hub has too many subscribers.
pub fn agent_board_subscribe(
    state: &AppState,
    from_seq: Option<u64>,
    sink: Arc<dyn EventSink<Sequenced<BoardEvent>>>,
) -> Result<u64, AppError> {
    let hub = &state.agent.board_hub;
    hub.subscribe(Some(from_seq.unwrap_or_else(|| hub.last_seq())), sink)
}

/// Pauses chat `session_id`'s running board: its running nodes stop and go back to pending,
/// finished ones stay. Returns whether the board was running.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub async fn agent_board_pause(state: &AppState, session_id: &str) -> Result<bool, AppError> {
    let sid = session_id.to_owned();
    // Under the live lock like stop: a resume right after cannot run between the write and
    // the cancel and lose its fresh root.
    let paused = blocking(state, move |state| {
        let boards = live(state);
        let paused = state.db().write(|tx| {
            agent::switch_board_status(
                tx,
                &sid,
                &[BoardStatus::Running, BoardStatus::Attention],
                BoardStatus::Paused,
                time::now_ms(),
            )
        })?;
        if paused && let Some(live) = boards.get(&sid) {
            live.root.cancel.cancel();
        }
        Ok::<_, AppError>(paused)
    })
    .await??;
    if paused {
        changed(state, session_id);
        // Ends the root even when no node was running.
        kick(state, session_id);
    }
    Ok(paused)
}

/// Stops chat `session_id`'s board: running nodes stop, every unfinished node (running,
/// pending, blocked or paused) ends `cancelled` and the board is `paused`; finished nodes keep
/// their results. Resume puts the cancelled nodes back to pending. Returns whether there was
/// anything to stop (a done board has nothing).
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub async fn agent_board_stop(state: &AppState, session_id: &str) -> Result<bool, AppError> {
    let sid = session_id.to_owned();
    // Lock order: live boards, then the store; the root is cancelled after the rows say
    // `cancelled`, so the stopping nodes do not put themselves back to pending.
    let stopped = blocking(state, move |state| {
        let boards = live(state);
        let stopped = state.db().write(|tx| -> Result<bool, AppError> {
            let now = time::now_ms();
            let Some(board) = agent::load_board(tx, &sid)? else {
                return Ok(false);
            };
            if board.status == BoardStatus::Done {
                return Ok(false);
            }
            for task in board.stages.iter().flat_map(|stage| &stage.tasks) {
                if !task.status.is_finished() && task.status != BoardTaskStatus::Failed {
                    agent::set_board_task_status(tx, &task.id, BoardTaskStatus::Cancelled, now)?;
                }
            }
            agent::set_board_status(tx, &sid, BoardStatus::Paused, now)?;
            Ok(true)
        })?;
        if let Some(live) = boards.get(&sid) {
            live.root.cancel.cancel();
        }
        Ok::<_, AppError>(stopped)
    })
    .await??;
    if stopped {
        changed(state, session_id);
        // Ends the root even when no node was running.
        kick(state, session_id);
    }
    Ok(stopped)
}

/// Resumes chat `session_id`'s paused, interrupted or failed board from where it stopped:
/// finished nodes stay, stopped and cancelled ones go back to pending and the scheduler
/// dispatches again under a fresh root run (a failed node stays failed until it is retried or
/// skipped). Returns whether it resumed.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub async fn agent_board_resume(state: &AppState, session_id: &str) -> Result<bool, AppError> {
    let sid = session_id.to_owned();
    let (resumed, old) = blocking(state, move |state| {
        let Some(board) = agent::load_board(&*state.db().conn()?, &sid)? else {
            return Ok::<_, AppError>((false, None));
        };
        if !matches!(
            board.status,
            BoardStatus::Paused | BoardStatus::Interrupted | BoardStatus::Error
        ) {
            return Ok((false, None));
        }
        ensure_chat_model_for(state, &sid, unfinished_nodes(&board, None))?;
        let mut boards = live(state);
        let old = detach_cancelled(&mut boards, &sid);
        let resumed = state.db().write(|tx| -> Result<bool, AppError> {
            let Some(current) = agent::load_board(tx, &sid)? else {
                return Ok(false);
            };
            if !matches!(
                current.status,
                BoardStatus::Paused | BoardStatus::Interrupted | BoardStatus::Error
            ) {
                return Ok(false);
            }
            let now = time::now_ms();
            repend_board(
                tx,
                &current,
                &[BoardTaskStatus::Paused, BoardTaskStatus::Cancelled],
                now,
            )?;
            agent::set_board_status(tx, &sid, BoardStatus::Running, now)?;
            Ok(true)
        })?;
        Ok((resumed, old))
    })
    .await??;
    end_detached(state, old);
    if resumed {
        changed(state, session_id);
        kick(state, session_id);
    }
    Ok(resumed)
}

/// Puts back to pending the nodes of chat `session_id`'s board in `statuses`, and every node
/// still `running` without a live run (a detached root's drained or draining nodes).
fn repend(
    tx: &spanbay_store::Tx<'_>,
    session_id: &str,
    statuses: &[BoardTaskStatus],
    now: i64,
) -> Result<(), AppError> {
    let Some(board) = agent::load_board(tx, session_id)? else {
        return Ok(());
    };
    repend_board(tx, &board, statuses, now)
}

fn repend_board(
    tx: &spanbay_store::Tx<'_>,
    board: &Board,
    statuses: &[BoardTaskStatus],
    now: i64,
) -> Result<(), AppError> {
    for task in board.stages.iter().flat_map(|stage| &stage.tasks) {
        if task.status == BoardTaskStatus::Running || statuses.contains(&task.status) {
            agent::set_board_task_progress(tx, &task.id, 0, now)?;
            agent::set_board_task_status(tx, &task.id, BoardTaskStatus::Pending, now)?;
        }
    }
    Ok(())
}

/// Stops the run of node `task_id` alone; the node ends paused and the others go on. Returns
/// whether the node was running.
pub fn agent_board_node_stop(state: &AppState, session_id: &str, task_id: &str) -> bool {
    let mut boards = live(state);
    let Some(live) = boards.get_mut(session_id) else {
        return false;
    };
    match live.nodes.get(task_id) {
        Some(Some(run)) => run.cancel.cancel(),
        // Its run is being created: it is cancelled as soon as it exists. A gate node never has
        // a run: its wait ends here, or right after its gate opens.
        Some(None) => {
            live.stopping.insert(task_id.to_owned());
            state
                .agent
                .gates
                .deliver(&live.root.run_id, task_id, GateAnswer::Skipped);
        }
        None => return false,
    }
    true
}

/// Answers gate node `task_id` of chat `session_id`'s board: `confirm` lets the board go on,
/// otherwise the node fails and its dependents wait for a retry or a skip. Returns whether the
/// node was waiting for the user.
pub fn agent_board_node_confirm(
    state: &AppState,
    session_id: &str,
    task_id: &str,
    confirm: bool,
) -> bool {
    let Some(root) = live(state)
        .get(session_id)
        .map(|live| live.root.run_id.clone())
    else {
        return confirm_kept(state, session_id, task_id, confirm);
    };
    let choice = if confirm { GATE_CONFIRM } else { GATE_REJECT };
    state.agent.gates.deliver(
        &root,
        task_id,
        GateAnswer::Question(AgentQuestionAnswer {
            choices: vec![choice],
            ..AgentQuestionAnswer::default()
        }),
    )
}

/// Answers the checkpoint of gate node `task_id` that chat `session_id`'s board kept from before
/// the restart: the node is done or failed now and the board goes on when the user
/// resumes it. Returns whether such a checkpoint waited.
fn confirm_kept(state: &AppState, session_id: &str, task_id: &str, confirm: bool) -> bool {
    let answered = (|| -> Result<bool, AppError> {
        let store = state.db().conn()?;
        let Some(gate) = agent::restored_gates(&store, Some(session_id))?
            .into_iter()
            .find(|gate| gate.kind == PendingGateKind::BoardNode && gate.gate_id == task_id)
        else {
            return Ok(false);
        };
        let answer = serde_json::json!({ "confirm": confirm });
        let status = if confirm {
            BoardTaskStatus::Done
        } else {
            BoardTaskStatus::Failed
        };
        let answered = spanbay_store::write(&store, |tx| -> Result<bool, AppError> {
            if !agent::answer_pending_gate(tx, &gate.run_id, task_id, gate.kind, &answer)? {
                return Ok(false);
            }
            agent::close_pending_gate(tx, &gate.run_id, task_id)?;
            agent::set_board_task_status(tx, task_id, status, time::now_ms())?;
            Ok(true)
        })?;
        if answered {
            state.agent.refresh_restored_gates(&store);
        }
        Ok(answered)
    })();
    match answered {
        Ok(answered) => {
            if answered {
                changed(state, session_id);
            }
            answered
        }
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.board",
                &format!("could not answer a kept checkpoint: {error}"),
            );
            false
        }
    }
}

/// Runs node `task_id` again with the user's `guidance` (none clears it); with `undo` its runs'
/// pending file changes are undone first (only file-tool changes; commands and requests are
/// not reverted). A paused, interrupted, failed or done board runs again.
///
/// Retrying is rework: whatever consumed the node's output goes back to pending so it is
/// recomputed from the new output. That is every done, failed or cancelled node of its stage
/// that depends on it, directly or through other nodes, and every such node of the later stages
/// (they read the whole stage before them). A node the user skipped stays skipped. Earlier runs
/// stay in the run history (`agent_runs`).
///
/// # Errors
/// [`AppError::Conflict`] while the node, a node depending on it or a node of a later stage
/// runs, [`AppError::Validation`] for a node that cannot run again yet (pending, running or
/// blocked), [`AppError::NotFound`] for an unknown node, the undo's errors.
pub async fn agent_board_node_retry(
    state: &AppState,
    session_id: &str,
    task_id: &str,
    guidance: Option<String>,
    undo: bool,
) -> Result<(), AppError> {
    let (sid, tid) = (session_id.to_owned(), task_id.to_owned());
    let old = blocking(state, move |state| -> Result<_, AppError> {
        // A retry runs the board again: the node itself and every node not finished yet.
        let board = load(state, &sid)?;
        let retried = find_task(&board, &tid).map(|task| (task.model_role, task.function));
        ensure_chat_model_for(
            state,
            &sid,
            retried.into_iter().chain(unfinished_nodes(&board, None)),
        )?;
        // The undo (file and store work) runs outside the live lock; the checks run again
        // under it right before the write, so no node starts in between.
        if undo {
            retry_checks(state, &live(state), &sid, &tid)?;
            undo_node_changes(state, &sid, &tid)?;
        }
        let mut boards = live(state);
        let stale = retry_checks(state, &boards, &sid, &tid)?;
        let old = detach_cancelled(&mut boards, &sid);
        // Without a live board no run owns a `running` row: those go back to pending.
        let orphans = !boards.contains_key(&sid);
        let guidance = guidance.map(|text| text.trim().to_owned());
        state.db().write(|tx| -> Result<(), AppError> {
            let now = time::now_ms();
            agent::set_board_task_guidance(
                tx,
                &tid,
                guidance.as_deref().filter(|text| !text.is_empty()),
                now,
            )?;
            for id in std::iter::once(&tid).chain(&stale) {
                agent::set_board_task_progress(tx, id, 0, now)?;
                agent::set_board_task_status(tx, id, BoardTaskStatus::Pending, now)?;
                // Run afresh: an interrupted run of the node is not taken up.
                agent::dismiss_task_runs(tx, id)?;
            }
            if orphans {
                repend(tx, &sid, &[], now)?;
            }
            agent::switch_board_status(
                tx,
                &sid,
                &[
                    BoardStatus::Done,
                    BoardStatus::Error,
                    BoardStatus::Paused,
                    BoardStatus::Interrupted,
                ],
                BoardStatus::Running,
                now,
            )?;
            Ok(())
        })?;
        Ok(old)
    })
    .await??;
    end_detached(state, old);
    changed(state, session_id);
    kick(state, session_id);
    Ok(())
}

/// Whether node `task_id` may run again now; returns the nodes its rework makes stale. The
/// caller holds the live lock.
fn retry_checks(
    state: &AppState,
    boards: &HashMap<String, LiveBoard>,
    sid: &str,
    tid: &str,
) -> Result<Vec<String>, AppError> {
    let running: HashSet<String> = boards
        .get(sid)
        .filter(|live| !live.root.cancel.is_cancelled())
        .map(|live| live.nodes.keys().cloned().collect())
        .unwrap_or_default();
    if running.contains(tid) {
        return Err(AppError::conflict("stop the node first"));
    }
    let board = load(state, sid)?;
    let status = find_task(&board, tid)
        .map(|task| task.status)
        .ok_or_else(|| AppError::not_found(format!("node {tid} is not on the board")))?;
    if !matches!(
        status,
        BoardTaskStatus::Failed
            | BoardTaskStatus::Paused
            | BoardTaskStatus::Cancelled
            | BoardTaskStatus::Done
            | BoardTaskStatus::Skipped
    ) {
        return Err(AppError::validation("this node cannot run again yet"));
    }
    rework_set(&board, tid, &running)
}

/// The nodes a rework of `task_id` makes stale: its done, failed or cancelled dependents in its
/// stage (transitively) and those of the later stages. `Conflict` when one of those dependents
/// or a later-stage node runs: it would finish on the old output.
fn rework_set(
    board: &Board,
    task_id: &str,
    running: &HashSet<String>,
) -> Result<Vec<String>, AppError> {
    let redo = |status: BoardTaskStatus| {
        matches!(
            status,
            BoardTaskStatus::Done | BoardTaskStatus::Failed | BoardTaskStatus::Cancelled
        )
    };
    let Some(index) = board
        .stages
        .iter()
        .position(|stage| stage.tasks.iter().any(|task| task.id == task_id))
    else {
        return Ok(Vec::new());
    };
    let stage = &board.stages[index];
    let mut reached: HashSet<&str> = stage
        .tasks
        .iter()
        .filter(|task| task.id == task_id)
        .map(|task| task.key.as_str())
        .collect();
    // Grows the set of keys downstream of the node until nothing new depends on it.
    loop {
        let before = reached.len();
        for task in &stage.tasks {
            if task
                .depends_on
                .iter()
                .any(|key| reached.contains(key.as_str()))
            {
                reached.insert(task.key.as_str());
            }
        }
        if reached.len() == before {
            break;
        }
    }
    let downstream = stage
        .tasks
        .iter()
        .filter(|task| task.id != task_id && reached.contains(task.key.as_str()));
    let later = board.stages[index + 1..]
        .iter()
        .flat_map(|stage| &stage.tasks);
    let mut stale = Vec::new();
    for task in downstream.chain(later) {
        if running.contains(&task.id) {
            return Err(AppError::conflict(format!(
                "node '{}' uses this node's output and is running; stop it or pause the board first",
                task.title
            )));
        }
        if redo(task.status) {
            stale.push(task.id.clone());
        }
    }
    Ok(stale)
}

/// Skips node `task_id` (failed, blocked, stopped or not started): its dependents may run as if
/// it were done.
///
/// # Errors
/// [`AppError::Conflict`] while the node runs, [`AppError::Validation`] for a finished node,
/// [`AppError::NotFound`] for an unknown node.
pub async fn agent_board_node_skip(
    state: &AppState,
    session_id: &str,
    task_id: &str,
) -> Result<(), AppError> {
    let (sid, tid) = (session_id.to_owned(), task_id.to_owned());
    // The check and the write happen under the live lock, so the node cannot start in between.
    blocking(state, move |state| -> Result<(), AppError> {
        // Only a failed board runs again on a skip; skipping on a paused board starts nothing.
        let board = load(state, &sid)?;
        if board.status == BoardStatus::Error {
            // The skipped node itself never runs.
            ensure_chat_model_for(state, &sid, unfinished_nodes(&board, Some(&tid)))?;
        }
        let boards = live(state);
        if boards
            .get(&sid)
            .is_some_and(|live| live.nodes.contains_key(&tid))
        {
            return Err(AppError::conflict("stop the node first"));
        }
        state.db().write(|tx| -> Result<(), AppError> {
            let board = agent::load_board(tx, &sid)?
                .ok_or_else(|| AppError::not_found(format!("chat {sid} has no board")))?;
            let status = find_task(&board, &tid)
                .map(|task| task.status)
                .ok_or_else(|| AppError::not_found(format!("node {tid} is not on the board")))?;
            if status.is_finished() || status == BoardTaskStatus::Running {
                return Err(AppError::validation(
                    "this node is already finished or running",
                ));
            }
            let now = time::now_ms();
            agent::set_board_task_status(tx, &tid, BoardTaskStatus::Skipped, now)?;
            agent::dismiss_task_runs(tx, &tid)?;
            agent::switch_board_status(tx, &sid, &[BoardStatus::Error], BoardStatus::Running, now)?;
            Ok(())
        })
    })
    .await??;
    changed(state, session_id);
    kick(state, session_id);
    Ok(())
}

/// Chat `session_id`'s board. Blocking.
fn load(state: &AppState, session_id: &str) -> Result<Board, AppError> {
    agent::load_board(&*state.db().conn()?, session_id)?
        .ok_or_else(|| AppError::not_found(format!("chat {session_id} has no board")))
}

/// The pending (or conflicting) file changes of all of node `task_id`'s runs, oldest first:
/// what undo-and-retry reverts (file-tool changes only).
///
/// # Errors
/// [`AppError::Database`] when the store cannot be read.
pub fn agent_board_node_changes(
    state: &AppState,
    session_id: &str,
    task_id: &str,
) -> Result<Vec<FileChange>, AppError> {
    let connection = state.db().conn()?;
    let runs = agent::board_task_run_ids(&connection, task_id)?;
    // Only the node's own runs are read, not the whole chat's journal.
    Ok(
        agent::list_runs_file_changes(&connection, session_id, &runs)?
            .into_iter()
            .filter(|change| {
                matches!(
                    change.status,
                    FileChangeStatus::Pending | FileChangeStatus::Conflict
                )
            })
            .collect(),
    )
}

/// Undoes the pending file changes of node `task_id`'s runs. Blocking.
fn undo_node_changes(state: &AppState, session_id: &str, task_id: &str) -> Result<(), AppError> {
    let ids: Vec<String> = agent_board_node_changes(state, session_id, task_id)?
        .into_iter()
        .map(|change| change.id)
        .collect();
    if !ids.is_empty() {
        agent_change_undo(state, &ids, false)?;
    }
    Ok(())
}

/// Tells the live views that chat `session_id`'s board changed.
fn changed(state: &AppState, session_id: &str) {
    if let Ok(Some(board)) = agent_board_get(state, session_id) {
        emit(state, session_id, &board.board.id, BoardEventKind::Updated);
    }
}
