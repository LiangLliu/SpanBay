//! Composer `/` and `@` trigger state machine, selection handlers,
//! and off-UI-thread workspace file & SpanBay object search.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{Bounds, Context, Pixels, ScrollHandle, Task, Window};
use spanbay_desktop::core::app::{WorkspaceSearchEntry, workspace_search_files_impl};
use spanbay_desktop::state::{
    ActiveTrigger, CachedSpanBayObjects, ComposerChipMeta, DismissedTrigger, SlashActionId,
    SpanBayObjectGroup, TriggerKind, context_ref_cache_key, load_spanbay_objects_snapshot,
    parse_at_query, parse_trigger_token,
};

use crate::bridge::spawn_blocking_into;
use crate::ui::{InlineToken, UiIcon, textarea_is_composing, textarea_replace_utf8_range};

use super::ChatView;

/// Anti-flicker delay before showing the workspace file loading strip.
const FILE_LOADING_DELAY: Duration = Duration::from_millis(200);
/// Typing debounce before hitting the disk walker for non-empty `@` queries.
const FILE_SEARCH_DEBOUNCE: Duration = Duration::from_millis(45);
/// Workspace file search result cap per query.
const FILE_SEARCH_LIMIT: u32 = 50;

/// Actionable item represented by one selectable row in the trigger popup.
#[derive(Debug, Clone)]
pub enum TriggerRowAction {
    SlashAction(SlashActionId),
    InsertChip(ComposerChipMeta),
    OpenCategory(SpanBayObjectGroup),
    Folder { path: String },
}

/// Flat rendered row metadata stored in `ComposerTriggersState` so keyboard navigation is O(1).
#[derive(Debug, Clone)]
pub struct TriggerDisplayRow {
    pub id_key: String,
    pub glyph: UiIcon,
    pub http_method: Option<String>,
    pub name: String,
    pub highlight_indices: Vec<usize>,
    pub name_mono: bool,
    pub range_suffix: Option<String>,
    pub secondary: String,
    pub secondary_mono: bool,
    pub badge: String,
    pub strong: bool,
    pub action: TriggerRowAction,
}

/// One rendered group section in the trigger popup.
#[derive(Debug, Clone)]
pub struct TriggerDisplayGroup {
    pub header: String,
    pub rows: Vec<TriggerDisplayRow>,
}

/// Full composer trigger + inline chip hover state owned by [`ChatView`].
pub struct ComposerTriggersState {
    pub active: Option<ActiveTrigger>,
    pub dismissed: Option<DismissedTrigger>,
    pub cat_filter: Option<SpanBayObjectGroup>,
    pub groups: Vec<TriggerDisplayGroup>,
    pub flat_actions: Vec<TriggerRowAction>,
    pub scroll_child_indices: Vec<usize>,
    pub active_idx: Option<usize>,
    pub scroll_handle: ScrollHandle,
    pub composer_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub hovered_chip: Option<(ComposerChipMeta, Bounds<Pixels>)>,
    pub file_results: Vec<WorkspaceSearchEntry>,
    /// Remembers rich chip display labels/methods/sizes by `ContextRef` key for queued-turn backfill.
    pub chip_meta_cache: HashMap<String, ComposerChipMeta>,
    pub last_file_query: Option<(String, String)>,
    pub search_epoch: u64,
    pub search_in_flight: bool,
    pub loading_shown: bool,
    pub debounce_task: Option<Task<()>>,
    pub loading_timer_task: Option<Task<()>>,
    pub search_task: Option<Task<()>>,
    pub object_cache: Option<CachedSpanBayObjects>,
    pub objects_epoch: u64,
    pub objects_task: Option<Task<()>>,
    pub last_observed: (String, usize, usize),
}

impl Default for ComposerTriggersState {
    fn default() -> Self {
        Self {
            active: None,
            dismissed: None,
            cat_filter: None,
            groups: Vec::new(),
            flat_actions: Vec::new(),
            scroll_child_indices: Vec::new(),
            active_idx: None,
            scroll_handle: ScrollHandle::default(),
            composer_bounds: Rc::new(Cell::new(Bounds::default())),
            hovered_chip: None,
            file_results: Vec::new(),
            chip_meta_cache: HashMap::new(),
            last_file_query: None,
            search_epoch: 0,
            search_in_flight: false,
            loading_shown: false,
            debounce_task: None,
            loading_timer_task: None,
            search_task: None,
            object_cache: None,
            objects_epoch: 0,
            objects_task: None,
            last_observed: (String::new(), 0, 0),
        }
    }
}

impl ComposerTriggersState {
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }
}

impl ChatView {
    /// Returns the active session's non-empty bound workspace folder, if any.
    #[must_use]
    pub fn bound_workspace_dir(&self) -> Option<&str> {
        self.session
            .as_ref()
            .and_then(|s| s.workspace_dir.as_deref())
            .filter(|d| !d.trim().is_empty())
    }

    /// Synchronizes trigger detection from the composer after a text edit or caret move.
    pub fn sync_composer_trigger(
        &mut self,
        text_edited: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if textarea_is_composing(&self.composer, window, cx) {
            return;
        }
        if text_edited {
            self.recompute_file_chip_disambiguation(cx);
        }

        let (text, cursor, token_ranges) = {
            let state = self.composer.read(cx);
            let text = state.value().to_string();
            let cursor = state.cursor();
            let ranges: Vec<Range<usize>> = state.tokens().iter().map(|s| s.range()).collect();
            (text, cursor, ranges)
        };
        let snapshot = (text.clone(), cursor, token_ranges.len());
        if !text_edited && self.triggers.last_observed == snapshot {
            return;
        }
        self.triggers.last_observed = snapshot;

        let Some(tok) = parse_trigger_token(&text, cursor, &token_ranges) else {
            if text_edited {
                self.triggers.dismissed = None;
            }
            if self.triggers.is_open() {
                self.close_trigger_popup(false, cx);
            }
            return;
        };

        if let Some(dismissed) = &self.triggers.dismissed {
            if dismissed.matches(&tok) {
                if self.triggers.is_open() {
                    self.close_trigger_popup(false, cx);
                }
                return;
            }
            if text_edited {
                self.triggers.dismissed = None;
            }
        }

        let was_open = self.triggers.is_open();
        let prev_kind = self.triggers.active.as_ref().map(|a| a.kind);
        if prev_kind != Some(tok.kind) && tok.kind != TriggerKind::At {
            self.triggers.cat_filter = None;
        }
        self.triggers.active = Some(tok.clone());

        if tok.kind == TriggerKind::At {
            if !was_open
                || prev_kind != Some(TriggerKind::At)
                || self.triggers.object_cache.is_none()
            {
                self.load_spanbay_objects_async(cx);
            }
            self.schedule_workspace_file_search(&tok.query, cx);
        } else {
            self.cancel_file_search();
        }

        self.rebuild_trigger_candidates(cx);
        cx.notify();
    }

    /// Closes the trigger popup, optionally recording `Esc` dismissal for the active token.
    pub fn close_trigger_popup(&mut self, record_dismiss: bool, cx: &mut Context<Self>) {
        if record_dismiss && let Some(active) = &self.triggers.active {
            self.triggers.dismissed = Some(DismissedTrigger::from_active(active));
        }
        self.triggers.active = None;
        self.triggers.cat_filter = None;
        self.triggers.groups.clear();
        self.triggers.flat_actions.clear();
        self.triggers.scroll_child_indices.clear();
        self.triggers.file_results.clear();
        self.triggers.active_idx = None;
        self.triggers.object_cache = None;
        self.triggers.objects_task = None;
        self.triggers.objects_epoch = self.triggers.objects_epoch.wrapping_add(1);
        self.cancel_file_search();
        cx.notify();
    }

    /// Resets transient trigger UI and drops in-flight queries on session or binding changes.
    pub fn reset_trigger_state(&mut self, cx: &mut Context<Self>) {
        self.close_trigger_popup(false, cx);
        self.triggers.dismissed = None;
        self.triggers.hovered_chip = None;
        self.triggers.last_observed = (String::new(), 0, 0);
    }

    fn cancel_file_search(&mut self) {
        self.triggers.search_epoch = self.triggers.search_epoch.wrapping_add(1);
        self.triggers.search_in_flight = false;
        self.triggers.loading_shown = false;
        self.triggers.debounce_task = None;
        self.triggers.loading_timer_task = None;
        self.triggers.search_task = None;
        self.triggers.last_file_query = None;
    }

    /// Footer `/ 技能` button: inserts `/` at caret and opens the trigger menu.
    pub fn insert_slash_from_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.triggers.dismissed = None;
        let insert_str = {
            let state = self.composer.read(cx);
            let text = state.value();
            let cursor = state.cursor().min(text.len());
            let before = &text[..cursor];
            let needs_space = !before.is_empty()
                && !before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'))
                && !state.tokens().iter().any(|t| t.range().end == cursor);
            if needs_space { " /" } else { "/" }
        };
        self.composer.update(cx, |c, cx| {
            c.focus(window, cx);
            c.insert(insert_str, window, cx);
        });
        self.sync_composer_trigger(true, window, cx);
    }

    /// Moves the highlighted candidate row up (`delta = -1`) or down (`delta = 1`), wrapping.
    pub fn move_trigger_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.triggers.flat_actions.len();
        if len == 0 {
            return;
        }
        let next = match self.triggers.active_idx {
            None => {
                if delta >= 0 {
                    0
                } else {
                    len - 1
                }
            }
            Some(cur) => {
                if delta >= 0 {
                    (cur + 1) % len
                } else if cur == 0 {
                    len - 1
                } else {
                    cur - 1
                }
            }
        };
        self.triggers.active_idx = Some(next);
        if let Some(&child_ix) = self.triggers.scroll_child_indices.get(next) {
            self.triggers.scroll_handle.scroll_to_item(child_ix);
        }
        cx.notify();
    }

    /// Accepts row `idx` (Enter / Tab / Click). `is_tab == true` drills into folders.
    pub fn apply_trigger_selection(
        &mut self,
        idx: usize,
        is_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = self.triggers.flat_actions.get(idx).cloned() else {
            return;
        };
        let Some(active) = self.triggers.active.clone() else {
            return;
        };
        match action {
            TriggerRowAction::OpenCategory(group) => {
                self.triggers.cat_filter = Some(group);
                self.rebuild_trigger_candidates(cx);
                cx.notify();
            }
            TriggerRowAction::Folder { path } if is_tab => {
                let next_tok = format!("@{}/", path.trim_end_matches('/'));
                textarea_replace_utf8_range(&self.composer, active.range, &next_tok, window, cx);
                self.composer.update(cx, |c, cx| c.focus(window, cx));
                self.sync_composer_trigger(true, window, cx);
            }
            TriggerRowAction::Folder { path } => {
                let meta = ComposerChipMeta::Folder {
                    path: path.trim_end_matches('/').to_owned(),
                };
                self.insert_chip_for_trigger(active.range, meta, window, cx);
            }
            TriggerRowAction::InsertChip(meta) => {
                self.insert_chip_for_trigger(active.range, meta, window, cx);
            }
            TriggerRowAction::SlashAction(act_id) => {
                textarea_replace_utf8_range(&self.composer, active.range, "", window, cx);
                self.close_trigger_popup(false, cx);
                self.composer.update(cx, |c, cx| c.focus(window, cx));
                self.run_slash_action(act_id, cx);
            }
        }
    }

    fn insert_chip_for_trigger(
        &mut self,
        range: Range<usize>,
        meta: ComposerChipMeta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = meta
            .to_context_ref()
            .and_then(|r| context_ref_cache_key(&r))
        {
            self.triggers.chip_meta_cache.insert(key, meta.clone());
        }
        let token =
            InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
        let needs_space = {
            let text = self.composer.read(cx).value();
            let end = range.end.min(text.len());
            !text[end..].chars().next().is_some_and(char::is_whitespace)
        };
        self.composer.update(cx, |c, cx| {
            let _ = c.replace_range_with_token(range, token, window, cx);
            if needs_space {
                c.insert(" ", window, cx);
            }
            c.focus(window, cx);
        });
        self.recompute_file_chip_disambiguation(cx);
        self.close_trigger_popup(false, cx);
    }

    fn run_slash_action(&mut self, action: SlashActionId, cx: &mut Context<Self>) {
        match action {
            SlashActionId::NewChat => {
                let folder = self.session.as_ref().and_then(|s| s.workspace_dir.clone());
                let ws = self
                    .session
                    .as_ref()
                    .and_then(|s| s.spanbay_workspace_id.clone())
                    .or_else(|| self.active_workspace_id.clone());
                let env = self
                    .session
                    .as_ref()
                    .and_then(|s| s.spanbay_environment_id.clone())
                    .or_else(|| self.active_environment_id.clone());
                self.create_session_with_options(None, folder, ws, env, cx);
            }
            SlashActionId::Compact => self.compact_context(cx),
            SlashActionId::PlanMode => self.toggle_plan_mode(cx),
            SlashActionId::OpenReview => self.toggle_review(cx),
            SlashActionId::Density => self.cycle_density(cx),
            SlashActionId::ClearQueue => self.queue_clear(cx),
        }
    }

    fn schedule_workspace_file_search(&mut self, raw_query: &str, cx: &mut Context<Self>) {
        let Some(dir) = self.bound_workspace_dir().map(str::to_owned) else {
            self.cancel_file_search();
            self.triggers.file_results.clear();
            return;
        };
        let parsed = parse_at_query(raw_query);
        let backend_query = if parsed.search_query.is_empty() {
            "/".to_owned()
        } else {
            parsed.search_query.clone()
        };
        let key = (dir.clone(), backend_query.clone());
        if self.triggers.last_file_query.as_ref() == Some(&key) {
            return;
        }
        self.triggers.last_file_query = Some(key);
        self.triggers.search_epoch = self.triggers.search_epoch.wrapping_add(1);
        let epoch = self.triggers.search_epoch;
        let expected_sid = self.thread.session_id.clone();
        let expected_dir = dir.clone();
        self.triggers.search_in_flight = true;
        self.triggers.loading_shown = false;

        let timer_sid = expected_sid.clone();
        let timer_dir = expected_dir.clone();
        self.triggers.loading_timer_task = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(FILE_LOADING_DELAY).await;
            let _ = weak.update(cx, |this, cx| {
                if this.triggers.search_epoch == epoch
                    && this.triggers.search_in_flight
                    && this.thread.session_id == timer_sid
                    && this.bound_workspace_dir() == Some(timer_dir.as_str())
                {
                    this.triggers.loading_shown = true;
                    cx.notify();
                }
            });
        }));

        let immediate = parsed.search_query.is_empty() || parsed.search_query.ends_with('/');
        self.triggers.debounce_task = Some(cx.spawn(async move |weak, cx| {
            if !immediate {
                cx.background_executor().timer(FILE_SEARCH_DEBOUNCE).await;
            }
            let _ = weak.update(cx, |this, cx| {
                if this.triggers.search_epoch != epoch
                    || this.thread.session_id != expected_sid
                    || this.bound_workspace_dir() != Some(expected_dir.as_str())
                {
                    return;
                }
                let dir_bg = dir.clone();
                let query_bg = backend_query.clone();
                let cb_sid = expected_sid.clone();
                let cb_dir = expected_dir.clone();
                let task = spawn_blocking_into(
                    cx,
                    move |state| {
                        workspace_search_files_impl(
                            state,
                            &dir_bg,
                            &query_bg,
                            Some(FILE_SEARCH_LIMIT),
                        )
                    },
                    move |this, res, cx| {
                        if this.triggers.search_epoch != epoch
                            || this.thread.session_id != cb_sid
                            || this.bound_workspace_dir() != Some(cb_dir.as_str())
                        {
                            return;
                        }
                        this.triggers.search_in_flight = false;
                        this.triggers.loading_shown = false;
                        this.triggers.loading_timer_task = None;
                        match res {
                            Ok(rows) => this.triggers.file_results = rows,
                            Err(_) => this.triggers.file_results.clear(),
                        }
                        this.rebuild_trigger_candidates(cx);
                        cx.notify();
                    },
                );
                this.triggers.search_task = Some(task);
            });
        }));
    }

    fn load_spanbay_objects_async(&mut self, cx: &mut Context<Self>) {
        self.triggers.objects_epoch = self.triggers.objects_epoch.wrapping_add(1);
        let epoch = self.triggers.objects_epoch;
        let ws_id = self
            .session
            .as_ref()
            .and_then(|s| s.spanbay_workspace_id.clone())
            .or_else(|| self.active_workspace_id.clone());
        let current_sid = self.thread.session_id.clone();
        let expected_sid = current_sid.clone();
        let expected_ws = ws_id.clone();
        let lang = crate::ui::active_language(cx);

        let task = spawn_blocking_into(
            cx,
            move |state| load_spanbay_objects_snapshot(state, ws_id.as_deref(), &current_sid, lang),
            move |this, cache, cx| {
                let current_ws = this
                    .session
                    .as_ref()
                    .and_then(|s| s.spanbay_workspace_id.as_deref())
                    .or(this.active_workspace_id.as_deref());
                if this.triggers.objects_epoch != epoch
                    || !this.triggers.is_open()
                    || this.thread.session_id != expected_sid
                    || current_ws != expected_ws.as_deref()
                {
                    return;
                }
                for items in cache.by_group.values() {
                    for item in items {
                        if let Some(key) = item
                            .meta
                            .to_context_ref()
                            .and_then(|r| context_ref_cache_key(&r))
                        {
                            this.triggers.chip_meta_cache.insert(key, item.meta.clone());
                        }
                    }
                }
                this.triggers.object_cache = Some(cache);
                this.rebuild_trigger_candidates(cx);
                cx.notify();
            },
        );
        self.triggers.objects_task = Some(task);
    }
}
