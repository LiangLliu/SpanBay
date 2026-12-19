//! State container, tabs, modal specs, and handoff types for `HistoryView`.

use std::cell::Cell;

use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::app::{EnvironmentDto, UndoToken};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::core::model::{ExecutionHistoryEntry, HistoryFilter, Request};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::state::models_settings::SearchDebounceState;

use crate::ui::{InputState, PayloadViewer, Tone};
use gpui_kit::{Context, Entity, FocusHandle, Subscription, Task};

/// Detail inspector sub-tabs for a selected history entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryDetailTab {
    Body,
    Headers,
    Sent,
    Snapshot,
    Trace,
    Checks,
}

impl HistoryDetailTab {
    pub const ALL: [Self; 6] = [
        Self::Body,
        Self::Headers,
        Self::Sent,
        Self::Snapshot,
        Self::Trace,
        Self::Checks,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Body => 0,
            Self::Headers => 1,
            Self::Sent => 2,
            Self::Snapshot => 3,
            Self::Trace => 4,
            Self::Checks => 5,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Headers,
            2 => Self::Sent,
            3 => Self::Snapshot,
            4 => Self::Trace,
            5 => Self::Checks,
            _ => Self::Body,
        }
    }

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let h = Tr(lang).history();
        match self {
            Self::Body => h.tab_body(),
            Self::Headers => h.tab_headers(),
            Self::Sent => h.tab_sent(),
            Self::Snapshot => h.tab_snapshot(),
            Self::Trace => h.tab_trace(),
            Self::Checks => h.tab_checks(),
        }
    }
}

/// Modal dialogs owned by `HistoryView`.
#[derive(Debug, Clone)]
pub enum HistoryModal {
    /// `clearing` disables the confirm button while the clear runs; a failure stays in the dialog.
    ClearFiltered {
        count: u64,
        clearing: bool,
        error: Option<String>,
    },
}

/// Cross-module handoff signals emitted by `HistoryView` and polled by `AppShell`.
#[derive(Debug, Clone)]
pub enum HistoryHandoff {
    OpenInRequests(Box<Request>),
    /// "Ask agent": open a chat with `prompt` and `context` as a context chip.
    AskAgent {
        title: String,
        prompt: &'static str,
        context: ContextRef,
    },
}

/// Full stateful Execution History module (`NavModule::History`).
pub struct HistoryView {
    pub workspace_id: Option<String>,
    pub lang: Language,
    pub entries: Vec<ExecutionHistoryEntry>,
    pub page_cursors: Vec<Option<String>>,
    pub page_index: usize,
    pub next_cursor: Option<String>,
    pub total: Option<u64>,
    pub workspace_total: Option<u64>,
    pub mock_dropped: Option<u64>,
    pub environments: Vec<EnvironmentDto>,

    // Active server-side query filter
    pub filter: HistoryFilter,
    /// Cached `data.history_retention`; re-read only when settings change, never per frame.
    pub history_retention: u32,
    pub search_input: Entity<InputState>,
    pub search_debounce: SearchDebounceState,
    pub loading: bool,
    pub load: crate::views::load_state::LoadState,

    // Selection & full record inspection
    pub selected_id: Option<String>,
    pub selected_entry: Option<ExecutionHistoryEntry>,
    pub run_children: Vec<ExecutionHistoryEntry>,
    pub run_children_next_cursor: Option<String>,
    pub run_children_total: Option<u64>,
    pub run_children_loading: bool,
    pub detail_tab: HistoryDetailTab,
    pub body_viewer: Entity<PayloadViewer>,
    /// Id and preview length the body viewer shows; compared without allocating every frame.
    pub body_viewer_sig: Option<(String, usize)>,
    pub(super) pending_search_clear: bool,

    // Undo & overlays
    pub last_undo: Option<(UndoToken, usize)>,
    pub(super) undo_timer: Option<Task<()>>,
    pub active_modal: Option<HistoryModal>,
    pub status_msg: Option<(Tone, String)>,
    pub pending_handoff: Cell<Option<HistoryHandoff>>,
    pub(super) page_seq: u64,
    pub(super) detail_seq: u64,
    pub(super) debounce_task: Option<Task<()>>,
    pub(super) page_task: Option<Task<()>>,
    pub(super) detail_task: Option<Task<()>>,
    pub(super) children_task: Option<Task<()>>,
    pub(super) focus_handle: FocusHandle,
    pub(super) _subscriptions: Vec<Subscription>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}

impl HistoryView {
    #[must_use]
    pub fn active_entry(&self) -> Option<&ExecutionHistoryEntry> {
        self.selected_entry.as_ref().or_else(|| {
            let id = self.selected_id.as_deref()?;
            self.entries.iter().find(|e| e.id.as_str() == id)
        })
    }

    pub(super) fn run_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_blocking(cx, work, done);
    }
}
