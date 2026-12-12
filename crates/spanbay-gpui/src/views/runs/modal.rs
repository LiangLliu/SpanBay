//! The 90% board modal (`WorkflowMonitorModal`) owned by `AppShell`: one chat's run board, its
//! serial stages with the in-stage node graph, and the selected node's sub-agent detail with the
//! node controls. A Runs card, the chat header button and `⇧⌘A` open it.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, IntoElement, ParentElement as _,
    Render, Styled as _, Task, Window, div, px,
};
use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
use spanbay_desktop::core::agent::dto::AgentRunTopology;
use spanbay_desktop::core::model::agent::FileChange;
use spanbay_desktop::state::BoardViewState;

use crate::ui::{
    DialogFocus, InputState, PayloadViewer, Tone, btn_danger, btn_secondary, empty_inline,
    h_resizable, h_row, modal_dialog, palette, resizable_panel, to_hsla, toned_modal_dialog,
    viewport_modal,
};

use super::board::{render_board_body, render_board_footer, render_board_header};
use super::node_inspector::render_node_inspector;
use super::types::WorkflowModalHandoff;

/// The board modal.
pub struct WorkflowMonitorModal {
    pub open: bool,
    pub session_id: String,
    /// The chat's title (the modal's title; the board's own title is the subtitle).
    pub session_title: String,
    /// Approvals waiting anywhere; a node whose run is listed shows an approval row.
    pub approvals: Vec<PendingApprovalSummary>,
    /// The open board, its stage toggles and the selected node.
    pub boards: BoardViewState,
    /// Latest run of each node that has run, by task id.
    pub node_runs: HashMap<String, String>,
    pub board_loaded: bool,
    pub load_error: Option<String>,
    /// Nodes of one board running at once (Settings).
    pub max_nodes: u8,
    /// The selected node's run, as the inspector shows it.
    pub node_detail: Option<AgentRunTopology>,
    /// The selected node's pending (or conflicting) file changes over all its runs: what undo
    /// and retry reverts.
    pub node_pending_changes: Vec<FileChange>,
    pub expanded_sections: HashSet<String>,
    pub steer_input: Entity<InputState>,
    pub retry_input: Entity<InputState>,
    pub full_output_dialog: Option<(String, String)>,
    pub full_output_viewer: Entity<PayloadViewer>,
    pub full_output_sig: Option<(String, usize, usize)>,
    pub status_msg: Option<(Tone, String)>,
    /// The whole-board stop waits for confirmation.
    pub stop_confirm: bool,
    /// The chat and node the steer and retry inputs were typed for; they clear when it changes.
    inputs_owner: Option<(String, String)>,
    pub pending_handoff: Cell<Option<WorkflowModalHandoff>>,
    pub(super) tick_task: Option<Task<()>>,
    pub(super) tasks: super::modal_io::ModalTaskState,
}

impl WorkflowMonitorModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ch = crate::ui::tr(cx).chat();
        let full_output_viewer = cx.new(|cx| PayloadViewer::new("wf-full-out", true, window, cx));
        let steer_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(ch.board_node_steer_ph()));
        let retry_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(ch.board_node_retry_ph()));
        Self {
            open: false,
            session_id: String::new(),
            session_title: String::new(),
            approvals: Vec::new(),
            boards: BoardViewState::default(),
            node_runs: HashMap::new(),
            board_loaded: false,
            load_error: None,
            max_nodes: 0,
            node_detail: None,
            node_pending_changes: Vec::new(),
            expanded_sections: HashSet::new(),
            steer_input,
            retry_input,
            full_output_dialog: None,
            full_output_viewer,
            full_output_sig: None,
            status_msg: None,
            stop_confirm: false,
            inputs_owner: None,
            pending_handoff: Cell::new(None),
            tick_task: None,
            tasks: super::modal_io::ModalTaskState::default(),
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    #[must_use]
    pub fn has_pending_signal(&self) -> bool {
        let val = self.pending_handoff.take();
        let has = val.is_some();
        self.pending_handoff.set(val);
        has
    }

    pub fn take_pending_handoff(&self) -> Option<WorkflowModalHandoff> {
        self.pending_handoff.take()
    }

    /// Opens the board of chat `session_id`.
    pub fn open_for_session(&mut self, session_id: String, title: String, cx: &mut Context<Self>) {
        self.session_title = title;
        if self.session_id != session_id {
            self.boards.close();
            self.node_runs.clear();
            self.node_detail = None;
            self.node_pending_changes.clear();
            self.expanded_sections.clear();
            self.board_loaded = false;
        }
        self.open = true;
        self.session_id = session_id;
        self.load_error = None;
        self.status_msg = None;
        self.stop_confirm = false;
        self.full_output_dialog = None;
        self.full_output_sig = None;
        self.reload_all(cx);
        cx.notify();
    }

    /// Closes the modal and stops its ticker.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.stop_confirm = false;
        self.full_output_dialog = None;
        self.full_output_sig = None;
        self.tick_task = None;
        cx.notify();
    }

    /// Layered `Esc`: the full-output dialog first, then the modal. Returns whether something
    /// closed.
    pub fn dismiss_inner_or_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        if self.full_output_dialog.take().is_some() {
            self.full_output_sig = None;
            cx.notify();
            return true;
        }
        if self.stop_confirm {
            self.stop_confirm = false;
            cx.notify();
            return true;
        }
        self.close(cx);
        true
    }

    /// The waiting approvals from the attention feed.
    pub fn set_approvals(
        &mut self,
        approvals: Vec<PendingApprovalSummary>,
        cx: &mut Context<Self>,
    ) {
        if self.approvals != approvals {
            self.approvals = approvals;
            if self.open {
                cx.notify();
            }
        }
    }

    /// The approval node `task_id`'s run waits for, if any.
    #[must_use]
    pub fn node_approval(&self, task_id: &str) -> Option<&PendingApprovalSummary> {
        let run_id = self.node_runs.get(task_id)?;
        self.approvals.iter().find(|a| &a.run_id == run_id)
    }

    pub fn toggle_stage(&mut self, stage_id: &str, cx: &mut Context<Self>) {
        self.boards.toggle_stage(stage_id);
        cx.notify();
    }

    /// Shows node `task_id` in the inspector (`None` closes it) and loads its run.
    pub fn select_node(&mut self, task_id: Option<String>, cx: &mut Context<Self>) {
        self.boards.select_task(task_id.as_deref());
        self.node_detail = None;
        self.node_pending_changes.clear();
        self.load_node_detail(cx);
        cx.notify();
    }

    pub fn toggle_section(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.expanded_sections.remove(&key) {
            self.expanded_sections.insert(key);
        }
        cx.notify();
    }

    pub fn open_text_dialog(&mut self, title: String, content: String, cx: &mut Context<Self>) {
        self.full_output_dialog = Some((title, content));
        cx.notify();
    }

    pub fn open_chat_and_close(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.close(cx);
        self.pending_handoff
            .set(Some(WorkflowModalHandoff::OpenChatSession(session_id)));
        cx.notify();
    }

    pub fn open_usage_and_close(&mut self, run_id: String, cx: &mut Context<Self>) {
        self.close(cx);
        self.pending_handoff
            .set(Some(WorkflowModalHandoff::OpenUsageRun(run_id)));
        cx.notify();
    }

    /// The run of the selected node, if it has run.
    #[must_use]
    pub fn selected_run_id(&self) -> Option<&str> {
        let task_id = self.boards.open_board()?.selected_task_id.as_deref()?;
        self.node_runs.get(task_id).map(String::as_str)
    }
}

impl Render for WorkflowMonitorModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        // Guidance typed for one node never goes to another node or chat.
        let owner = self
            .boards
            .open_board()
            .and_then(|o| o.selected_task_id.clone())
            .map(|task| (self.session_id.clone(), task));
        if owner != self.inputs_owner {
            self.inputs_owner = owner;
            for input in [&self.steer_input, &self.retry_input] {
                input.update(cx, |i, cx| i.set_value("", window, cx));
            }
        }
        let p = palette(cx);
        let ch = crate::ui::tr(cx).chat();
        let ent_close = cx.entity().clone();
        let on_close = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            ent_close.update(cx, |this, cx| this.close(cx));
        };
        let now = spanbay_desktop::core::time::now_ms();

        let header = render_board_header(self, now, cx);
        let footer = render_board_footer(cx);
        let body: AnyElement = if self.boards.open_board().is_some() {
            let main = render_board_body(self, now, cx);
            let inspector = render_node_inspector(self, now, window, cx);
            h_resizable("wf-board-split")
                .child(resizable_panel().child(main))
                .child(
                    resizable_panel()
                        .size(px(416.0))
                        .size_range(px(336.0)..px(560.0))
                        .child(inspector),
                )
                .into_any_element()
        } else {
            let placeholder = if let Some(err) = &self.load_error {
                let retry = btn_secondary("wf-board-retry", crate::ui::tr(cx).common().retry())
                    .on_click(cx.listener(|this, _, _, cx| this.reload_all(cx)))
                    .into_any_element();
                empty_inline(err.clone(), None, Some(retry), cx)
            } else if self.board_loaded {
                empty_inline(ch.board_head_off(), None, None, cx)
            } else {
                empty_inline(ch.board_loading(), None, None, cx)
            };
            div()
                .size_full()
                .bg(to_hsla(p.surface))
                .flex()
                .items_center()
                .justify_center()
                .child(placeholder)
                .into_any_element()
        };

        let mut root = div().child(viewport_modal(
            "workflow-monitor-modal",
            0.90,
            0.90,
            header,
            body,
            footer,
            window,
            cx,
            on_close,
        ));

        if self.stop_confirm {
            let ent = cx.entity().clone();
            let body = div()
                .text_xs()
                .text_color(to_hsla(p.ink))
                .child(ch.board_stop_confirm())
                .into_any_element();
            let footer = h_row()
                .gap(px(8.0))
                .child(
                    btn_secondary("wf-stop-cancel", crate::ui::tr(cx).common().cancel()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.stop_confirm = false;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    btn_danger("wf-stop-ok", ch.board_stop())
                        .on_click(cx.listener(|this, _, _, cx| this.stop_board(cx))),
                )
                .into_any_element();
            root = root.child(toned_modal_dialog(
                "wf-stop-modal",
                ch.board_stop(),
                Some(Tone::Danger),
                DialogFocus::Cancel,
                420.0,
                body,
                footer,
                window,
                cx,
                move |_, _, cx| {
                    ent.update(cx, |this, cx| {
                        this.stop_confirm = false;
                        cx.notify();
                    });
                },
            ));
        }

        if let Some((title, content)) = self.full_output_dialog.as_ref() {
            let content_ptr = content.as_ptr() as usize;
            let changed = self.full_output_sig.as_ref().is_none_or(|(t, len, ptr)| {
                t != title || *len != content.len() || *ptr != content_ptr
            });
            if changed {
                let content = content.clone();
                self.full_output_sig = Some((title.clone(), content.len(), content_ptr));
                self.full_output_viewer.update(cx, |v, cx| {
                    v.set_text(content, None, window, cx);
                });
            }
            let ent = cx.entity().clone();
            let sub_body = div()
                .w_full()
                .h(px(480.0))
                .child(self.full_output_viewer.clone())
                .into_any_element();
            let sub_foot = btn_secondary("wf-full-out-close", ch.monitor_close())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.full_output_dialog = None;
                    this.full_output_sig = None;
                    cx.notify();
                }))
                .into_any_element();
            root = root.child(modal_dialog(
                "wf-full-out-modal",
                title.as_str(),
                820.0,
                sub_body,
                sub_foot,
                window,
                cx,
                move |_, _, cx| {
                    ent.update(cx, |this, cx| {
                        this.full_output_dialog = None;
                        this.full_output_sig = None;
                        cx.notify();
                    });
                },
            ));
        }

        root.into_any_element()
    }
}
