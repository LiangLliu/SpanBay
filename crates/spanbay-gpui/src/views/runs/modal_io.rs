//! Loaders, live updates and the board and node controls of [`WorkflowMonitorModal`].

use std::time::Duration;

use gpui_kit::{Context, Task, WeakEntity, Window};
use spanbay_desktop::core::agent::dto::{BoardEvent, BoardEventKind};
use spanbay_desktop::core::app::{
    agent_board_get, agent_board_node_changes, agent_board_node_confirm, agent_board_node_retry,
    agent_board_node_skip, agent_board_node_stop, agent_board_pause, agent_board_resume,
    agent_board_stop, agent_change_diff, agent_run_steer, agent_run_topology,
    agent_tool_output_read,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::model::agent::board::{BoardStatus, BoardTaskStatus};
use spanbay_desktop::state::clean_tool_output_for_modal;

use crate::bridge::{TaskBag, spawn_blocking_into};
use crate::ui::Tone;

use super::modal::WorkflowMonitorModal;

/// Single-slot loaders and the bag of fire-and-forget actions.
#[derive(Default)]
pub(super) struct ModalTaskState {
    pub board_task: Option<Task<()>>,
    pub detail_task: Option<Task<()>>,
    pub pending_tasks: TaskBag,
}

impl WorkflowMonitorModal {
    /// Loads the chat's board (and the board concurrency setting).
    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        if self.session_id.is_empty() {
            return;
        }
        let sid = self.session_id.clone();
        let sid_check = sid.clone();
        self.tasks.board_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                (
                    agent_board_get(state, &sid),
                    state.settings().ai.agent.board_concurrency,
                )
            },
            move |this, (res, max_nodes), cx| {
                this.tasks.board_task = None;
                if this.session_id != sid_check {
                    return;
                }
                this.board_loaded = true;
                this.max_nodes = max_nodes;
                match res {
                    Ok(Some(view)) => {
                        this.load_error = None;
                        this.node_runs = view.node_runs;
                        let opened = this
                            .boards
                            .open_board()
                            .is_some_and(|open| open.session_id == view.board.session_id);
                        if opened {
                            this.boards.apply_snapshot(view.board);
                        } else {
                            this.boards.open(&sid_check, |_| Some(view.board));
                        }
                        this.load_node_detail(cx);
                    }
                    Ok(None) => {
                        this.load_error = None;
                        this.boards.close();
                        this.node_runs.clear();
                    }
                    Err(err) => this.load_error = Some(err.message().to_owned()),
                }
                cx.notify();
            },
        ));
    }

    /// Follows a batch of board changes: any event about the open chat reloads its board once (a
    /// replaced board's late events are dropped by the snapshot's board id and time).
    pub fn on_board_events(&mut self, events: &[BoardEvent], cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let shown = self.boards.open_board().map(|open| open.board.id.as_str());
        let relevant = events.iter().any(|event| {
            event.session_id == self.session_id
                && !(event.kind == BoardEventKind::Updated
                    && shown.is_some_and(|id| id != event.board_id))
        });
        if relevant {
            self.reload_all(cx);
        }
    }

    /// Loads the selected node's latest run and the pending changes of all its runs (what undo
    /// and retry reverts); repeats every second while it runs.
    pub(super) fn load_node_detail(&mut self, cx: &mut Context<Self>) {
        let task_id = self
            .boards
            .open_board()
            .and_then(|open| open.selected_task_id.clone());
        let (Some(task_id), Some(run_id)) = (task_id, self.selected_run_id().map(str::to_owned))
        else {
            self.node_detail = None;
            self.node_pending_changes.clear();
            self.tick_task = None;
            return;
        };
        let sid = self.session_id.clone();
        let rid_check = run_id.clone();
        self.tasks.detail_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let detail = agent_run_topology(state, &run_id);
                let changes = agent_board_node_changes(state, &sid, &task_id);
                (detail, changes)
            },
            move |this, (detail, changes), cx| {
                if this.selected_run_id() != Some(rid_check.as_str()) {
                    return;
                }
                let running = detail.as_ref().is_ok_and(|d| d.run.status.is_active());
                this.node_detail = detail.ok();
                this.node_pending_changes = changes.unwrap_or_default();
                if running && this.open {
                    this.start_detail_ticker(cx);
                } else {
                    this.tick_task = None;
                }
                cx.notify();
            },
        ));
    }

    fn start_detail_ticker(&mut self, cx: &mut Context<Self>) {
        if self.tick_task.is_some() {
            return;
        }
        self.tick_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep = this
                    .update(cx, |m, cx| {
                        if !m.open {
                            return false;
                        }
                        m.load_node_detail(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
            let _ = this.update(cx, |m, _| m.tick_task = None);
        }));
    }

    pub fn pause_board(&mut self, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_board_pause(&state, &sid).await },
            move |this, res, cx| this.after_action(&sid_cb, res.map(|_| None), cx),
        );
    }

    pub fn resume_board(&mut self, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_board_resume(&state, &sid).await },
            move |this, res, cx| this.after_action(&sid_cb, res.map(|_| None), cx),
        );
    }

    /// Stops the whole board: unfinished nodes are cancelled, done ones stay; resume restarts them.
    pub fn stop_board(&mut self, cx: &mut Context<Self>) {
        self.stop_confirm = false;
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_board_stop(&state, &sid).await },
            move |this, res, cx| this.after_action(&sid_cb, res.map(|_| None), cx),
        );
    }

    /// Stops the selected node's run alone.
    pub fn stop_node(&mut self, task_id: String, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_board_node_stop(state, &sid, &task_id),
            move |this, stopped, cx| {
                let msg = stopped.then(|| crate::ui::tr(cx).chat().board_node_stopped().to_owned());
                this.after_action(&sid_cb, Ok(msg), cx);
            },
        );
    }

    /// Confirms (`confirm`) or rejects waiting gate node `task_id`.
    pub fn confirm_node(&mut self, task_id: String, confirm: bool, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_board_node_confirm(state, &sid, &task_id, confirm),
            move |this, answered, cx| {
                let ch = crate::ui::tr(cx).chat();
                let msg = answered.then(|| {
                    if confirm {
                        ch.board_node_confirmed()
                    } else {
                        ch.board_node_rejected()
                    }
                    .to_owned()
                });
                this.after_action(&sid_cb, Ok(msg), cx);
            },
        );
    }

    /// Sends the steer input to the node's run; waiting for an approval, it is queued.
    pub fn steer_node(&mut self, task_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.steer_input.read(cx).value().trim().to_owned();
        let Some(run_id) = self.node_runs.get(task_id).cloned() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.steer_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let sid_cb = self.session_id.clone();
        let waiting = self
            .node_detail
            .as_ref()
            .is_some_and(|d| d.pending_approval.is_some());
        self.tasks.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_run_steer(state, &run_id, &text, &[], Vec::new(), &[]),
            move |this, res, cx| {
                let ch = crate::ui::tr(cx).chat();
                let msg = if waiting {
                    ch.board_node_steer_queued()
                } else {
                    ch.board_node_steer_sent()
                };
                this.after_action(&sid_cb, res.map(|_| Some(msg.to_owned())), cx);
            },
        );
    }

    /// Runs node `task_id` again with the retry input as guidance, after undoing its file changes
    /// when `undo`.
    pub fn retry_node(
        &mut self,
        task_id: String,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let guidance = Some(self.retry_input.read(cx).value().trim().to_owned())
            .filter(|text| !text.is_empty());
        self.retry_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        // Retrying on a paused or interrupted board resumes the whole board (D-398).
        let resumes = self.boards.open_board().is_some_and(|open| {
            matches!(
                open.board.status,
                BoardStatus::Paused | BoardStatus::Interrupted
            )
        });
        self.tasks.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                agent_board_node_retry(&state, &sid, &task_id, guidance, undo).await
            },
            move |this, res, cx| {
                let ch = crate::ui::tr(cx).chat();
                let msg = if resumes {
                    ch.board_node_retrying_resumed()
                } else {
                    ch.board_node_retrying()
                }
                .to_owned();
                this.after_action(&sid_cb, res.map(|()| Some(msg)), cx);
            },
        );
    }

    pub fn skip_node(&mut self, task_id: String, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_async(
            cx,
            move |state| async move { agent_board_node_skip(&state, &sid, &task_id).await },
            move |this, res, cx| {
                let msg = crate::ui::tr(cx).chat().board_node_skipped().to_owned();
                this.after_action(&sid_cb, res.map(|()| Some(msg)), cx);
            },
        );
    }

    /// Shows an action's outcome and reloads, unless the modal moved to another chat meanwhile.
    fn after_action(
        &mut self,
        session_id: &str,
        res: Result<Option<String>, AppError>,
        cx: &mut Context<Self>,
    ) {
        if self.session_id != session_id {
            return;
        }
        self.status_msg = match res {
            Ok(msg) => msg.map(|m| (Tone::Success, m)),
            Err(err) => Some((Tone::Danger, err.message().to_owned())),
        };
        self.reload_all(cx);
        cx.notify();
    }

    pub fn open_full_tool_output(&mut self, call_id: String, name: String, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let sid_cb = sid.clone();
        self.tasks.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_tool_output_read(state, &sid, &call_id, 0, 32_768),
            move |this, res, cx| match res {
                _ if this.session_id != sid_cb => {}
                Ok(page) => {
                    let cleaned = clean_tool_output_for_modal(&name, &page.text);
                    this.open_text_dialog(name.clone(), cleaned, cx);
                }
                Err(err) => {
                    this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    /// Opens a file change's diff in the text dialog.
    pub fn open_change_diff(&mut self, change_id: String, path: String, cx: &mut Context<Self>) {
        let sid_cb = self.session_id.clone();
        self.tasks.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_change_diff(state, &change_id),
            move |this, res, cx| match res {
                _ if this.session_id != sid_cb => {}
                Ok(dto) => this.open_text_dialog(path.clone(), dto.unified_diff, cx),
                Err(err) => {
                    this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }
}

/// Whether a node in `status` may run again (the retry and undo-and-retry controls).
#[must_use]
pub const fn can_retry(status: BoardTaskStatus) -> bool {
    matches!(
        status,
        BoardTaskStatus::Failed
            | BoardTaskStatus::Paused
            | BoardTaskStatus::Cancelled
            | BoardTaskStatus::Done
            | BoardTaskStatus::Skipped
    )
}

/// Whether a node in `status` may be skipped.
#[must_use]
pub const fn can_skip(status: BoardTaskStatus) -> bool {
    matches!(
        status,
        BoardTaskStatus::Failed
            | BoardTaskStatus::Blocked
            | BoardTaskStatus::Pending
            | BoardTaskStatus::Paused
    )
}
