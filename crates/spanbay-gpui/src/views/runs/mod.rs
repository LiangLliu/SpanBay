//! The Runs module (`NavModule::Runs`, D-394): one card per chat that has a run board, in four
//! groups, and the shared 90% board modal (`WorkflowMonitorModal`) a card or the chat header
//! opens. Boards have no history; calls stay in Usage & logs.

pub mod board;
pub mod cards;
pub mod modal;
pub mod modal_io;
pub mod node_inspector;
pub mod node_payloads;
pub mod node_payloads_tools;
pub mod status;
pub mod types;

use std::cell::Cell;

use gpui_kit::{Context, IntoElement, Render, Task, Window};
use spanbay_desktop::core::app::agent_board_cards_impl;
use spanbay_desktop::state::BoardViewState;

use crate::bridge::spawn_blocking_into;

pub use modal::WorkflowMonitorModal;
pub use types::{RunsHandoff, WorkflowModalHandoff};

/// The Runs module page.
pub struct RunsView {
    pub boards: BoardViewState,
    pub pending_handoff: Cell<Option<RunsHandoff>>,
    pub(crate) cards_task: Option<Task<()>>,
    /// A board change arrived while `cards_task` ran: reload once more when it lands.
    cards_dirty: bool,
}

impl RunsView {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            boards: BoardViewState::default(),
            pending_handoff: Cell::new(None),
            cards_task: None,
            cards_dirty: false,
        };
        view.reload_all(cx);
        view
    }

    pub fn take_pending_handoff(&self) -> Option<RunsHandoff> {
        self.pending_handoff.take()
    }

    /// Reloads the cards (on open and on every board change).
    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        // One read at a time: dropping a running read would not stop its blocking work.
        if self.cards_task.is_some() {
            self.cards_dirty = true;
            return;
        }
        self.cards_task = Some(spawn_blocking_into(
            cx,
            agent_board_cards_impl,
            |this, res, cx| {
                this.cards_task = None;
                if let Ok(cards) = res {
                    this.boards.set_cards(cards);
                    cx.notify();
                }
                if std::mem::take(&mut this.cards_dirty) {
                    this.reload_all(cx);
                }
            },
        ));
    }

    pub fn open_board(&mut self, session_id: String, title: String, cx: &mut Context<Self>) {
        self.pending_handoff
            .set(Some(RunsHandoff::OpenBoardModal { session_id, title }));
        cx.notify();
    }

    pub fn open_chat_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.pending_handoff
            .set(Some(RunsHandoff::OpenChatSession(session_id)));
        cx.notify();
    }
}

impl Render for RunsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cards::render_runs_page(self, cx)
    }
}
