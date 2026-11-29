//! Composer `/` and `@` trigger state machine, selection handlers,
//! and off-UI-thread workspace file & SpanBay object search.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{Bounds, Context, Pixels, ScrollHandle, Task, Window};
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::app::{
    MAX_CONTEXTS_PER_MESSAGE, WorkspaceSearchEntry, workspace_search_files_impl,
};
use spanbay_desktop::core::model::hub::HubPart;
use spanbay_desktop::state::{
    ActiveTrigger, CachedSpanBayObjects, ComposerChipMeta, DismissedTrigger, SlashActionId,
    SpanBayObjectGroup, TriggerKind, context_ref_cache_key, format_at_drill_in_token,
    load_spanbay_objects_snapshot, parse_at_query, parse_trigger_token,
    parse_trigger_token_allowing_trailing_space,
};

use crate::bridge::spawn_blocking_into;
use crate::ui::{
    InlineToken, Tone, textarea_has_selection, textarea_is_composing, textarea_replace_utf8_range,
};

use super::ChatView;
pub use super::composer_triggers_rank::{TriggerDisplayGroup, TriggerDisplayRow, TriggerRowAction};
use super::composer_triggers_tokens::extract_payload_from_content;

/// Anti-flicker delay before showing the workspace file loading strip.
const FILE_LOADING_DELAY: Duration = Duration::from_millis(200);
/// Typing debounce before hitting the disk walker for non-empty `@` queries.
const FILE_SEARCH_DEBOUNCE: Duration = Duration::from_millis(45);
/// Workspace file search result cap per query.
const FILE_SEARCH_LIMIT: u32 = 50;

/// Full composer trigger + inline chip hover state owned by [`ChatView`].
#[derive(Default)]
pub struct ComposerTriggersState {
    pub active: Option<ActiveTrigger>,
    pub dismissed: Option<DismissedTrigger>,
    pub cat_filter: Option<SpanBayObjectGroup>,
    pub groups: Vec<TriggerDisplayGroup>,
    pub flat_actions: Vec<TriggerRowAction>,
    pub flat_row_ids: Vec<String>,
    pub scroll_child_indices: Vec<usize>,
    pub active_idx: Option<usize>,
    pub scroll_handle: ScrollHandle,
    pub composer_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Currently hovered inline chip keyed by `(token_id, byte_range)` to prevent adjacent-chip flicker.
    pub hovered_chip: Option<(String, Range<usize>, ComposerChipMeta, Bounds<Pixels>)>,
    pub file_results: Vec<WorkspaceSearchEntry>,
    /// Folder prefix of the search that produced `file_results`, used to drop stale rows on drill-in.
    pub file_results_dir_prefix: Option<String>,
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
    pub allow_empty_slash_before_space: bool,
    /// `true` once the user moves selection via keyboard/hover so async updates preserve their pick.
    pub selection_pinned_by_user: bool,
    /// Set during `capture_action(Escape)` while IME is composing so bubble `on_action(Escape)`
    /// stops `Escape` after the textarea unmarks text without closing outer sheets/overlays.
    pub ime_escape_consumed: bool,
    pub last_observed: (String, usize, usize, bool),
    /// Non-chip `ContextRef` variants preserved losslessly while editing a queued turn.
    pub editing_queue_preserved_contexts: Vec<ContextRef>,
    /// Non-text `HubPart`s (images/PDFs) preserved losslessly while editing a queued turn.
    pub editing_queue_preserved_parts: Vec<HubPart>,
    pub queue_edit_lookup_epoch: u64,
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

        let (text, cursor, token_ranges, has_selection) = {
            let state = self.composer.read(cx);
            let text = state.value().to_string();
            let cursor = state.cursor();
            let ranges: Vec<Range<usize>> = state.tokens().iter().map(|s| s.range()).collect();
            let has_sel = textarea_has_selection(&self.composer, cx);
            (text, cursor, ranges, has_sel)
        };
        let snapshot = (text.clone(), cursor, token_ranges.len(), has_selection);
        if !text_edited && self.triggers.last_observed == snapshot {
            return;
        }
        self.triggers.last_observed = snapshot;

        // Keep Esc dismissal alive while the exact token at `start` is unchanged (e.g. after
        // appending `)` or moving the caret), and clear it only when the token text edits.
        if text_edited
            && let Some(dismissed) = &self.triggers.dismissed
            && !dismissed.still_present_in(&text)
        {
            self.triggers.dismissed = None;
        }

        // Never open the popup while a non-empty text selection (e.g. Cmd+A) is active.
        if has_selection {
            self.triggers.allow_empty_slash_before_space = false;
            if self.triggers.is_open() {
                self.close_trigger_popup(false, cx);
            }
            return;
        }

        let allow_before_space = self.triggers.allow_empty_slash_before_space;
        let tok_opt = if allow_before_space {
            parse_trigger_token_allowing_trailing_space(&text, cursor, &token_ranges)
        } else {
            parse_trigger_token(&text, cursor, &token_ranges)
        };
        let Some(tok) = tok_opt else {
            self.triggers.allow_empty_slash_before_space = false;
            if self.triggers.is_open() {
                self.close_trigger_popup(false, cx);
            }
            return;
        };
        if tok.kind != TriggerKind::Slash || !tok.query.is_empty() {
            self.triggers.allow_empty_slash_before_space = false;
        }

        if let Some(dismissed) = &self.triggers.dismissed
            && dismissed.matches(&tok)
        {
            if self.triggers.is_open() {
                self.close_trigger_popup(false, cx);
            }
            return;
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
            self.cancel_object_load();
        }

        self.rebuild_trigger_candidates(false, cx);
        cx.notify();
    }

    /// Closes the trigger popup, optionally recording `Esc` dismissal for the active token.
    pub fn close_trigger_popup(&mut self, record_dismiss: bool, cx: &mut Context<Self>) {
        if record_dismiss && let Some(active) = &self.triggers.active {
            self.triggers.dismissed = Some(DismissedTrigger::from_active(active));
        }
        self.triggers.active = None;
        self.triggers.cat_filter = None;
        self.triggers.allow_empty_slash_before_space = false;
        self.triggers.selection_pinned_by_user = false;
        self.triggers.groups.clear();
        self.triggers.flat_actions.clear();
        self.triggers.flat_row_ids.clear();
        self.triggers.scroll_child_indices.clear();
        self.triggers.file_results.clear();
        self.triggers.file_results_dir_prefix = None;
        self.triggers.active_idx = None;
        self.invalidate_trigger_object_cache();
        self.cancel_file_search();
        cx.notify();
    }

    /// Resets transient trigger UI and drops in-flight queries on session or binding changes.
    pub fn reset_trigger_state(&mut self, cx: &mut Context<Self>) {
        self.close_trigger_popup(false, cx);
        self.triggers.dismissed = None;
        self.triggers.hovered_chip = None;
        self.triggers.last_observed = (String::new(), 0, 0, false);
    }

    /// Drops cached SpanBay objects and cancels any in-flight load (e.g. on workspace switch).
    pub fn invalidate_trigger_object_cache(&mut self) {
        self.triggers.object_cache = None;
        self.cancel_object_load();
    }

    fn cancel_object_load(&mut self) {
        self.triggers.objects_task = None;
        self.triggers.objects_epoch = self.triggers.objects_epoch.wrapping_add(1);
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

    /// Exits category drill-in back to the top-level `@` list.
    pub fn exit_category_filter(&mut self, cx: &mut Context<Self>) {
        if self.triggers.cat_filter.take().is_some() {
            self.rebuild_trigger_candidates(false, cx);
            cx.notify();
        }
    }

    /// Footer `/ 技能` button: focuses existing `/` menu if active, else inserts `/` and opens it.
    pub fn insert_slash_from_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .triggers
            .active
            .as_ref()
            .is_some_and(|a| a.kind == TriggerKind::Slash)
        {
            self.composer.update(cx, |c, cx| c.focus(window, cx));
            cx.notify();
            return;
        }
        self.triggers.dismissed = None;
        let insert_str = {
            let state = self.composer.read(cx);
            let text = state.value();
            let cursor = state.cursor().min(text.len());
            let before = if text.is_char_boundary(cursor) {
                &text[..cursor]
            } else {
                ""
            };
            let needs_space = !before.is_empty()
                && !before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'))
                && !state.tokens().iter().any(|t| t.range().end == cursor);
            if needs_space { " /" } else { "/" }
        };
        self.triggers.allow_empty_slash_before_space = true;
        self.composer.update(cx, |c, cx| {
            c.focus(window, cx);
            c.insert(insert_str, window, cx);
        });
        self.sync_composer_trigger(true, window, cx);
    }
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
        self.triggers.selection_pinned_by_user = true;
        if let Some(&child_ix) = self.triggers.scroll_child_indices.get(next) {
            self.triggers.scroll_handle.scroll_to_item(child_ix);
        }
        cx.notify();
    }

    /// Accepts row `idx` (Enter / Tab / Click). `is_tab == true` drills into folders and never
    /// executes destructive/immediate `/` actions.
    pub fn apply_trigger_selection(
        &mut self,
        idx: usize,
        is_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if textarea_is_composing(&self.composer, window, cx) {
            return;
        }
        let Some(action) = self.triggers.flat_actions.get(idx).cloned() else {
            return;
        };
        let Some(active) = self.triggers.active.clone() else {
            return;
        };
        match action {
            TriggerRowAction::OpenCategory(group) => {
                self.triggers.cat_filter = Some(group);
                self.rebuild_trigger_candidates(false, cx);
                cx.notify();
            }
            TriggerRowAction::Folder { path } if is_tab => {
                let next_tok = format_at_drill_in_token(&path);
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
            TriggerRowAction::SlashAction(_) if is_tab => {
                // Tab never executes immediate/destructive `/` actions; Enter or click executes.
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
        if textarea_is_composing(&self.composer, window, cx) {
            return;
        }
        if let Some(ctx_ref) = meta.to_context_ref() {
            let content = self.composer.read(cx).content();
            let (_, _, existing_contexts, _) = extract_payload_from_content(&content);
            if !existing_contexts.contains(&ctx_ref)
                && existing_contexts.len() >= MAX_CONTEXTS_PER_MESSAGE
            {
                self.status_msg = Some((
                    Tone::Warning,
                    crate::ui::tr(cx)
                        .chat()
                        .triggers_context_limit(MAX_CONTEXTS_PER_MESSAGE),
                ));
                self.close_trigger_popup(false, cx);
                return;
            }
        }
        let needs_space = {
            let text = self.composer.read(cx).value();
            if range.start > range.end
                || range.end > text.len()
                || !text.is_char_boundary(range.start)
                || !text.is_char_boundary(range.end)
            {
                return;
            }
            !text[range.end..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        };
        if let Some(key) = meta
            .to_context_ref()
            .and_then(|r| context_ref_cache_key(&r))
        {
            self.triggers.chip_meta_cache.insert(key, meta.clone());
        }
        let token =
            InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
        let inserted = self.composer.update(cx, |c, cx| {
            let ok = c.replace_range_with_token(range, token, window, cx).is_ok();
            if ok && needs_space {
                c.insert(" ", window, cx);
            }
            c.focus(window, cx);
            ok
        });
        if inserted {
            self.recompute_file_chip_disambiguation(cx);
            self.close_trigger_popup(false, cx);
        }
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
            self.triggers.file_results_dir_prefix = None;
            return;
        };
        let parsed = parse_at_query(raw_query);
        let target_dir_prefix = parsed.dir_prefix.clone();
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
                let cb_prefix = target_dir_prefix.clone();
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
                        this.triggers.file_results_dir_prefix = cb_prefix;
                        match res {
                            Ok(rows) => this.triggers.file_results = rows,
                            Err(_) => this.triggers.file_results.clear(),
                        }
                        this.rebuild_trigger_candidates(true, cx);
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
                this.rebuild_trigger_candidates(true, cx);
                cx.notify();
            },
        );
        self.triggers.objects_task = Some(task);
    }
}
