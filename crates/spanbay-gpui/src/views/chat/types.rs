//! Shared chat UI value types: sidebar mode, modals, handoffs, configured model options, and
//! cached provider metadata.

use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, ListState, SharedString, Task, WeakEntity};
use spanbay_desktop::core::agent::tools::process::BackgroundProcess;
use spanbay_desktop::core::app::{
    AppState, EnvironmentDto, WorkspaceInfo, agent_changes_list, agent_process_list,
    agent_queue_list, agent_session_list, agent_session_search, agent_skill_list,
    agent_workspace_info, environment_list,
};
use spanbay_desktop::core::llm::wire::{Protocol, ReasoningStyle};
use spanbay_desktop::core::model::agent::{
    AgentSession, AgentSessionFilter, AgentSkill, AgentTarget, ApprovalDecision, ApprovalScope,
    FileChange, QueuedTurn,
};
use spanbay_desktop::state::TranscriptDensity;
use spanbay_desktop::state::{
    LiveApproval, SettingsSection, context_ref_cache_key, parse_at_query, search_spanbay_objects,
};

use crate::bridge::spawn_blocking_into;

use super::ChatView;

const SIDEBAR_SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// Sidebar mode in Chat (`Chats` list or `Trash`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatSidebarMode {
    #[default]
    Time,
    Trash,
}

/// Scope filter in the right-hand Review Panel (`Turn` vs `All`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReviewScope {
    #[default]
    Turn,
    All,
}

/// Diff presentation mode in the right-hand Review Panel (`Net` vs `PerEdit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReviewDiffMode {
    #[default]
    Net,
    PerEdit,
}

/// Inline diff review comment attached as a chip to the composer (`@path:line`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffCommentChip {
    pub path: String,
    pub line: usize,
    pub comment: String,
}

/// Full tool output or file preview displayed in the right-hand Review Panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewToolOutput {
    pub call_id: String,
    pub name: String,
    pub content: String,
    pub has_more: bool,
    pub next_offset: u64,
}

/// Cross-module navigation handoff requested from Chat.
#[derive(Debug, Clone)]
pub enum ChatHandoff {
    OpenSettings(SettingsSection),
    /// A saved request a tool result points at (`ToolResultView::SavedRequest`).
    OpenRequest {
        workspace_id: Option<String>,
        request_id: String,
    },
    /// Open the board modal of this chat.
    OpenBoardModal {
        session_id: String,
        title: String,
    },
    /// Open the shell's New Workspace dialog (binding menu without any workspace).
    NewWorkspace,
}

/// How the last approval card was answered, shown in the dock until the next gate or turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastApprovalNotice {
    pub call_id: String,
    pub decision: ApprovalDecision,
    pub scope: ApprovalScope,
    pub reason: Option<String>,
}

/// Backing bytes or attachment id for "Open in system app" in the image viewer.
#[derive(Debug, Clone)]
pub enum ImageViewerSource {
    Attachment(String),
    Inline {
        bytes: Arc<[u8]>,
        media_type: String,
    },
}

/// One attachment chip of the edit-message dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditAttachment {
    pub id: String,
    pub name: String,
}

/// Active modal dialog over `ChatView`.
#[derive(Debug, Clone)]
pub enum ChatModal {
    FullAccessConfirm {
        acknowledged: bool,
    },
    DeleteRunningConfirm {
        session_id: String,
        title: String,
    },
    RenameSession {
        session_id: String,
    },
    ChatInstructions,
    ScopeApproval {
        appr: Box<LiveApproval>,
        selected: ApprovalScope,
    },
    EditMessage {
        message_id: String,
        /// Attachments the edited message keeps; removed chips are not sent again.
        attachments: Vec<EditAttachment>,
        /// An edit is on its way to the core; Save is disabled until it answers.
        submitting: bool,
    },
    /// A thumbnail opened full size; `key` names the decoded image in `ChatView::media_cache`.
    ImageViewer {
        key: String,
        title: String,
        meta: String,
        dims: Option<(u32, u32)>,
        actual: bool,
        source: Option<ImageViewerSource>,
    },
}

/// Real configured model entry returned by `llm_provider_list` + `llm_model_list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub enabled: bool,
    pub context_tokens: Option<u64>,
    pub reasoning: bool,
    pub tools: bool,
    pub vision: bool,
}

impl ModelOption {
    #[must_use]
    pub fn display_label(&self) -> String {
        format!("{} / {}", self.provider_name, self.model_id)
    }

    #[must_use]
    pub fn target(&self) -> AgentTarget {
        AgentTarget::Pinned {
            provider_id: self.provider_id.clone(),
            key_id: None,
            model: self.model_id.clone(),
        }
    }
}

/// Cached provider metadata used for display names and reasoning diagnostics in Chat.
#[derive(Debug, Clone)]
pub struct ProviderChatMeta {
    pub name: String,
    pub primary_protocol: Option<Protocol>,
    pub preset_id: Option<String>,
    pub reasoning_request: Option<ReasoningStyle>,
}

impl ProviderChatMeta {
    #[must_use]
    pub fn missing_reasoning_quirk(&self) -> bool {
        let is_chat_compat = self
            .primary_protocol
            .is_none_or(|pr| pr == Protocol::OpenaiChat);
        is_chat_compat && self.preset_id.is_none() && self.reasoning_request.is_none()
    }
}

/// Single-slot reload/debounce task handles and thread remeasure version state for [`ChatView`].
pub(super) struct ChatTaskState {
    pub catalog_task: Option<Task<()>>,
    pub search_task: Option<Task<()>>,
    pub search_debounce_task: Option<Task<()>>,
    pub board_task: Option<Task<()>>,
    /// A board change arrived while `board_task` ran: read the board once more when it lands.
    pub board_dirty: bool,
    /// Session whose run Stop hit before the run existed (`""` while the chat is created).
    pub stop_requested: Option<String>,
    /// The first question card was answered: clear its shared "Other" field on the next render.
    pub question_reset: bool,
    pub review_diff_task: Option<Task<()>>,
    pub toggles_version: u64,
    pub last_measure_sig: (u64, TranscriptDensity),
    pub last_has_live: bool,
    pub last_live_thread_version: u64,
    /// Header reasoning toggle state `(any, all open)` keyed by the versions it was read at.
    pub reasoning_summary: Cell<Option<ReasoningSummaryCache>>,
}

/// `(versions read at, (any reasoning, all open))` for [`ChatTaskState::reasoning_summary`].
pub type ReasoningSummaryCache = ((u64, u64, u64), (bool, bool));

impl Default for ChatTaskState {
    fn default() -> Self {
        Self {
            catalog_task: None,
            search_task: None,
            search_debounce_task: None,
            board_task: None,
            board_dirty: false,
            stop_requested: None,
            question_reset: false,
            review_diff_task: None,
            toggles_version: 0,
            last_measure_sig: (0, TranscriptDensity::default()),
            last_has_live: false,
            last_live_thread_version: u64::MAX,
            reasoning_summary: Cell::new(None),
        }
    }
}

impl ChatTaskState {
    pub(super) fn bump_toggles(&mut self) {
        self.toggles_version = self.toggles_version.wrapping_add(1);
    }
}

impl ChatView {
    /// Debounced lightweight sidebar search: queries ONLY the session list + FTS message hits
    /// (never reloading model catalogs, run board, workspaces, or scanning disk skills).
    pub fn schedule_sidebar_search(&mut self, immediate: bool, cx: &mut Context<Self>) {
        self.catalog_filter_epoch = self.catalog_filter_epoch.wrapping_add(1);
        let epoch = self.catalog_filter_epoch;
        if immediate {
            self.tasks.search_debounce_task = None;
            self.search_sessions_only(epoch, cx);
            return;
        }
        self.tasks.search_debounce_task =
            Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                cx.background_executor()
                    .timer(SIDEBAR_SEARCH_DEBOUNCE)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.catalog_filter_epoch != epoch {
                        return;
                    }
                    this.tasks.search_debounce_task = None;
                    this.search_sessions_only(epoch, cx);
                });
            }));
    }

    fn search_sessions_only(&mut self, filter_epoch: u64, cx: &mut Context<Self>) {
        let include_archived = self.show_archived;
        let query_raw = self.search_input.read(cx).value().trim().to_owned();
        let query_check = query_raw.clone();
        let query = (!query_raw.is_empty()).then_some(query_raw);
        self.tasks.search_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let hits = query
                    .as_deref()
                    .map(|q| agent_session_search(state, q, None).unwrap_or_default())
                    .unwrap_or_default();
                let filter = AgentSessionFilter {
                    include_archived,
                    query,
                    ..AgentSessionFilter::default()
                };
                let page = agent_session_list(state, Some(filter), Some(50), None);
                (page, hits)
            },
            move |this, (res, hits), cx| {
                this.tasks.search_task = None;
                if this.catalog_filter_epoch != filter_epoch
                    || this.search_input.read(cx).value().trim() != query_check
                {
                    return;
                }
                this.search_hits = hits;
                if let Ok(page) = res {
                    this.sessions = page.sessions;
                    this.sessions_next_cursor = page.next_cursor;
                    this.sessions_loading_more = false;
                }
                cx.notify();
            },
        ));
    }

    /// Cancels any pending/in-flight debounced server-side `@` History/Chats search.
    pub(super) fn cancel_object_search(&mut self) {
        self.triggers.object_search_epoch = self.triggers.object_search_epoch.wrapping_add(1);
        self.triggers.object_search_debounce_task = None;
        self.triggers.object_search_task = None;
        self.triggers.last_object_search = None;
        if let Some(cache) = self.triggers.object_cache.as_mut() {
            cache.clear_search_overlay();
        }
    }

    /// Schedules a debounced server-side History / Chats search whenever the first-screen
    /// 100/200 `@` snapshot was truncated and the user typed a non-empty query.
    pub(super) fn schedule_object_search(&mut self, cx: &mut Context<Self>) {
        let raw_query = self
            .triggers
            .active
            .as_ref()
            .filter(|a| a.kind == spanbay_desktop::state::TriggerKind::At)
            .map(|a| parse_at_query(&a.query).search_query)
            .unwrap_or_default();
        let query = raw_query.trim().to_owned();
        let cat_filter = self.triggers.cat_filter;
        let (need_history, need_chats) = self
            .triggers
            .object_cache
            .as_ref()
            .map_or((false, false), |c| {
                c.needs_server_search(cat_filter, &query)
            });
        if query.is_empty() || (!need_history && !need_chats) {
            self.cancel_object_search();
            return;
        }
        let key = (query.clone(), cat_filter);
        if self.triggers.last_object_search.as_ref() == Some(&key) {
            return;
        }
        self.triggers.last_object_search = Some(key);
        self.triggers.object_search_epoch = self.triggers.object_search_epoch.wrapping_add(1);
        let epoch = self.triggers.object_search_epoch;
        let ws_id = self
            .session
            .as_ref()
            .and_then(|s| s.spanbay_workspace_id.clone())
            .or_else(|| self.active_workspace_id.clone());
        let expected_sid = self.thread.session_id.clone();
        let expected_ws = ws_id.clone();
        let lang = crate::ui::active_language(cx);
        self.triggers.object_search_task = None;
        self.triggers.object_search_debounce_task =
            Some(cx.spawn(async move |weak: WeakEntity<Self>, cx| {
                cx.background_executor()
                    .timer(SIDEBAR_SEARCH_DEBOUNCE)
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    if this.triggers.object_search_epoch != epoch
                        || !this.triggers.is_open()
                        || this.thread.session_id != expected_sid
                    {
                        return;
                    }
                    this.triggers.object_search_debounce_task = None;
                    let sid_bg = expected_sid.clone();
                    let ws_bg = ws_id.clone();
                    let q_bg = query.clone();
                    let cb_sid = expected_sid.clone();
                    let cb_ws = expected_ws.clone();
                    this.triggers.object_search_task = Some(spawn_blocking_into(
                        cx,
                        move |state| {
                            search_spanbay_objects(
                                state,
                                ws_bg.as_deref(),
                                &sid_bg,
                                &q_bg,
                                need_history,
                                need_chats,
                                lang,
                            )
                        },
                        move |this, hits, cx| {
                            let current_ws = this
                                .session
                                .as_ref()
                                .and_then(|s| s.spanbay_workspace_id.as_deref())
                                .or(this.active_workspace_id.as_deref());
                            if this.triggers.object_search_epoch != epoch
                                || !this.triggers.is_open()
                                || this.thread.session_id != cb_sid
                                || current_ws != cb_ws.as_deref()
                            {
                                return;
                            }
                            for items in hits.values() {
                                for item in items {
                                    if let Some(k) = item
                                        .meta
                                        .to_context_ref()
                                        .and_then(|r| context_ref_cache_key(&r))
                                    {
                                        this.triggers.chip_meta_cache.insert(k, item.meta.clone());
                                    }
                                }
                            }
                            if let Some(cache) = this.triggers.object_cache.as_mut() {
                                cache.set_search_overlay(hits);
                            }
                            this.rebuild_trigger_candidates(true, cx);
                            cx.notify();
                        },
                    ));
                });
            }));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Add,
    Del,
}

/// Flattened row for virtualized diff rendering (pre-expanded tabs & shared strings).
#[derive(Debug, Clone)]
pub enum ReviewDiffRow {
    HunkHeader {
        hunk_ix: usize,
        header: SharedString,
    },
    Line {
        hunk_ix: usize,
        line_ix: usize,
        kind: DiffLineKind,
        line_no: usize,
        text: SharedString,
    },
    Omitted(usize),
}

#[derive(Clone)]
pub struct CachedReviewDiff {
    pub key: String,
    pub rows: Arc<[ReviewDiffRow]>,
    pub list_state: ListState,
    pub binary: bool,
}

pub(super) struct SessionExtras {
    pub(super) changes: Vec<FileChange>,
    pub(super) processes: Vec<BackgroundProcess>,
    pub(super) queue: Vec<QueuedTurn>,
    pub(super) workspace_info: Option<WorkspaceInfo>,
    pub(super) environments: Vec<EnvironmentDto>,
    pub(super) skills: Vec<AgentSkill>,
}

pub(super) fn load_session_extras(state: &AppState, session: &AgentSession) -> SessionExtras {
    let sid = session.id.as_str();
    let dir = session.workspace_dir.as_deref();
    SessionExtras {
        changes: agent_changes_list(state, sid).unwrap_or_default(),
        processes: agent_process_list(state, Some(sid)).unwrap_or_default(),
        queue: agent_queue_list(state, sid).unwrap_or_default(),
        workspace_info: dir.and_then(|p| agent_workspace_info(state, p).ok()),
        environments: session
            .spanbay_workspace_id
            .clone()
            .and_then(|wid| environment_list(state, wid).ok())
            .unwrap_or_default(),
        skills: agent_skill_list(state, dir).unwrap_or_default(),
    }
}

/// Maximum entries retained in `ChatView::media_cache`.
pub const MAX_MEDIA_CACHE_ENTRIES: usize = 128;

/// Type alias for cached decoded image textures in `ChatView::media_cache`.
pub type CachedMedia = Arc<gpui_kit::Image>;

/// Bounded LRU cache of decoded image textures (`None` while fetching or when bytes do not decode).
#[derive(Default)]
pub struct MediaCache {
    entries: std::collections::HashMap<String, (Option<CachedMedia>, u64)>,
    clock: u64,
}

impl MediaCache {
    pub fn get(&mut self, key: &str) -> Option<Option<CachedMedia>> {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        let (media, last_used) = self.entries.get_mut(key)?;
        *last_used = tick;
        Some(media.clone())
    }

    pub fn insert(&mut self, key: String, media: Option<CachedMedia>) {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some((slot, last_used)) = self.entries.get_mut(&key) {
            *slot = media;
            *last_used = tick;
            return;
        }
        if self.entries.len() >= MAX_MEDIA_CACHE_ENTRIES
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(key, (media, tick));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.clock = 0;
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}
