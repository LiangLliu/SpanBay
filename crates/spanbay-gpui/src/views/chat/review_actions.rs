//! Review panel state management, unified diff hunk parser, and density/review actions on
//! [`ChatView`].

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{Context, ListAlignment, ListState, SharedString, px};
use spanbay_desktop::core::app::{
    agent_change_diff, agent_change_net_diff, agent_change_revert_hunk, agent_change_undo,
    agent_changes_list,
};
use spanbay_desktop::core::model::agent::{FileChange, FileChangeKind, FileChangeStatus};
use spanbay_desktop::state::TranscriptDensity;

#[cfg(any(test, feature = "test-support"))]
use crate::bridge::runtime;
use crate::bridge::spawn_blocking_into;
use crate::ui::Tone;

use super::ChatView;
pub use super::types::{CachedReviewDiff, DiffLineKind, ReviewDiffRow};
use super::types::{DiffCommentChip, ReviewDiffMode, ReviewScope};

/// Maximum diff lines rendered in the review panel to keep large files bounded and fast.
pub(super) const MAX_RENDERED_DIFF_LINES: usize = 400;

#[derive(Debug, Clone)]
pub(super) struct GroupedFileChange {
    pub path: String,
    pub kind: FileChangeKind,
    pub status: FileChangeStatus,
    pub added: u32,
    pub removed: u32,
    pub change_ids: Vec<String>,
    pub active_ids: Vec<String>,
    pub is_deleted: bool,
}

fn parse_hunk_coord(header: &str, prefix: char) -> usize {
    header
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix(prefix))
        .and_then(|s| s.split(',').next())
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1)
}

pub(super) fn parse_unified_diff_hunks(diff: &str, tab_size: u8) -> (Vec<ReviewDiffRow>, usize) {
    let tab_spaces = " ".repeat(usize::from(tab_size.max(1)));
    let mut rows: Vec<ReviewDiffRow> = Vec::new();
    let mut hunk_ix = 0usize;
    let mut line_ix = 0usize;
    let mut in_hunk = false;
    let mut old_ln = 1usize;
    let mut new_ln = 1usize;
    let mut total_lines = 0usize;
    for raw in diff.lines() {
        if raw.starts_with("--- ") || raw.starts_with("+++ ") {
            continue;
        }
        if raw.starts_with("@@") {
            old_ln = parse_hunk_coord(raw, '-');
            new_ln = parse_hunk_coord(raw, '+');
            let cur_hunk = if in_hunk {
                hunk_ix += 1;
                hunk_ix
            } else {
                in_hunk = true;
                0
            };
            line_ix = 0;
            rows.push(ReviewDiffRow::HunkHeader {
                hunk_ix: cur_hunk,
                header: SharedString::from(raw.to_owned()),
            });
            continue;
        }
        if !in_hunk {
            continue;
        }
        total_lines += 1;
        if total_lines > MAX_RENDERED_DIFF_LINES {
            continue;
        }
        let (kind, line_no) = if raw.starts_with('+') {
            let n = new_ln;
            new_ln += 1;
            (DiffLineKind::Add, n)
        } else if raw.starts_with('-') {
            let n = old_ln;
            old_ln += 1;
            (DiffLineKind::Del, n)
        } else {
            let n = new_ln;
            old_ln += 1;
            new_ln += 1;
            (DiffLineKind::Context, n)
        };
        let expanded = if raw.contains('\t') {
            raw.replace('\t', &tab_spaces)
        } else {
            raw.to_owned()
        };
        rows.push(ReviewDiffRow::Line {
            hunk_ix,
            line_ix,
            kind,
            line_no,
            text: SharedString::from(expanded),
        });
        line_ix += 1;
    }
    let omitted = total_lines.saturating_sub(MAX_RENDERED_DIFF_LINES);
    if omitted > 0 {
        rows.push(ReviewDiffRow::Omitted(omitted));
    }
    (rows, omitted)
}

pub(super) fn merge_file_status(a: FileChangeStatus, b: FileChangeStatus) -> FileChangeStatus {
    use FileChangeStatus::{Applying, Conflict, Kept, Pending, Undone};
    match (a, b) {
        (Conflict, _) | (_, Conflict) => Conflict,
        (Pending, _) | (_, Pending) => Pending,
        (Applying, _) | (_, Applying) => Applying,
        (Kept, _) | (_, Kept) => Kept,
        _ => Undone,
    }
}

impl ChatView {
    pub fn set_density(&mut self, density: TranscriptDensity, cx: &mut Context<Self>) {
        if self.density != density {
            self.density = density;
            cx.notify();
        }
    }

    pub fn cycle_density(&mut self, cx: &mut Context<Self>) {
        self.density = self.density.next();
        cx.notify();
    }

    pub fn set_view_mode(&mut self, mode: TranscriptDensity, cx: &mut Context<Self>) {
        self.set_density(mode, cx);
    }

    /// Opens the right-hand Review Panel (optionally focused on `file`), auto-collapsing the
    /// session sidebar so the chat thread and diff panel both have generous width.
    pub fn open_review(&mut self, file: Option<String>, cx: &mut Context<Self>) {
        self.review_open = true;
        self.sidebar_collapsed = true;
        self.review_tool_output = None;
        self.review_undo_precheck = false;
        if let Some(path) = file {
            self.review_selected_path = Some(path);
            self.review_selected_change_id = None;
        }
        self.ensure_review_selection_and_load(cx);
        cx.notify();
    }

    pub fn close_review(&mut self, cx: &mut Context<Self>) {
        if self.review_open {
            self.review_open = false;
            self.sidebar_collapsed = false;
            self.review_undo_precheck = false;
            self.review_tool_output = None;
            if self.review_comment_target.take().is_some()
                && let Some(cache) = &self.review_diff_cache
            {
                cache.list_state.remeasure_items(0..cache.rows.len());
            }
            cx.notify();
        }
    }

    pub fn toggle_review(&mut self, cx: &mut Context<Self>) {
        if self.review_open {
            self.close_review(cx);
        } else {
            self.open_review(None, cx);
        }
    }

    pub fn restore_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_review_panel_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let clamped = width.clamp(340.0, 760.0);
        self.review_panel_width = clamped;
        let rt = runtime(cx);
        let mut ui = rt.load_ui_state();
        ui.pane_widths.insert("chat.review_panel".into(), clamped);
        rt.save_ui_state(&ui);
        cx.notify();
    }

    pub fn set_review_scope(&mut self, scope: ReviewScope, cx: &mut Context<Self>) {
        if self.review_scope != scope {
            self.review_scope = scope;
            if self.grouped_review_files().is_empty() {
                self.review_undo_precheck = false;
            }
            self.ensure_review_selection_and_load(cx);
            cx.notify();
        }
    }

    pub fn set_review_diff_mode(&mut self, mode: ReviewDiffMode, cx: &mut Context<Self>) {
        if self.review_diff_mode != mode {
            self.review_diff_mode = mode;
            self.load_review_diff(cx);
            cx.notify();
        }
    }

    pub fn select_review_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.review_selected_path = Some(path);
        self.review_selected_change_id = None;
        self.review_comment_target = None;
        self.load_review_diff(cx);
        cx.notify();
    }

    pub fn open_undo_precheck(&mut self, cx: &mut Context<Self>) {
        if self.grouped_review_files().is_empty() {
            self.review_undo_precheck = false;
            return;
        }
        if !self.review_open {
            self.open_review(None, cx);
        }
        self.review_undo_precheck = true;
        cx.notify();
    }

    pub fn revert_change_hunk(
        &mut self,
        change_id: String,
        hunk_index: usize,
        cx: &mut Context<Self>,
    ) {
        let sid = self.thread.session_id.clone();
        let sid_check = sid.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                agent_change_revert_hunk(state, &change_id, hunk_index)?;
                agent_changes_list(state, &sid)
            },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok(list) => {
                        this.persisted_changes = list;
                        this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                        this.clear_review_diff_cache();
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx).chat().act_reverted_change().into(),
                        ));
                        this.load_review_diff(cx);
                    }
                    Err(e) => {
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                        this.refresh_changes_only(cx);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn undo_changes_with_force(
        &mut self,
        change_ids: Vec<String>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if change_ids.is_empty() {
            return;
        }
        let sid = self.thread.session_id.clone();
        let sid_check = sid.clone();
        self.review_undo_precheck = false;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let touched = agent_change_undo(state, &change_ids, force)?;
                let list = agent_changes_list(state, &sid)?;
                Ok::<_, spanbay_desktop::core::error::AppError>((touched, list))
            },
            move |this, res, cx| {
                if this.thread.session_id != sid_check {
                    return;
                }
                match res {
                    Ok((touched, list)) => {
                        let any_conflict = touched
                            .iter()
                            .any(|c| c.status == FileChangeStatus::Conflict);
                        this.persisted_changes = list;
                        this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                        this.clear_review_diff_cache();
                        if any_conflict && !force {
                            this.review_undo_precheck = true;
                        } else {
                            this.status_msg = Some((
                                Tone::Success,
                                crate::ui::tr(cx).chat().act_reverted_change().into(),
                            ));
                        }
                        this.load_review_diff(cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn refresh_changes_only(&mut self, cx: &mut Context<Self>) {
        let sid = self.thread.session_id.clone();
        if sid.is_empty() {
            return;
        }
        let sid_check = sid.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_changes_list(state, &sid),
            move |this, res, cx| {
                if this.thread.session_id == sid_check
                    && let Ok(list) = res
                {
                    this.persisted_changes = list;
                    this.turn_inputs_version = this.turn_inputs_version.wrapping_add(1);
                    this.load_review_diff(cx);
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn submit_review_comment(&mut self, cx: &mut Context<Self>) {
        let Some((path, line)) = self.review_comment_target.take() else {
            return;
        };
        let comment = self.review_comment_input.read(cx).value().trim().to_owned();
        if !comment.is_empty() {
            self.diff_comments.push(DiffCommentChip {
                path,
                line,
                comment,
            });
        }
        if let Some(cache) = &self.review_diff_cache {
            cache.list_state.remeasure_items(0..cache.rows.len());
        }
        cx.notify();
    }

    pub(super) fn scoped_changes(&self) -> Vec<&FileChange> {
        if self.review_scope == ReviewScope::Turn {
            if (self.is_submitting() || self.pending_user_text.is_some()) && !self.is_run_active() {
                return Vec::new();
            }
            let turn_run_id = self
                .thread
                .active_run
                .as_ref()
                .map(|r| r.run_id.as_str())
                .or(self.latest_session_run_id.as_deref())
                .or_else(|| {
                    self.thread
                        .messages
                        .iter()
                        .rev()
                        .find_map(|m| m.run_id.as_deref())
                })
                .or_else(|| {
                    self.thread
                        .messages
                        .is_empty()
                        .then(|| self.persisted_changes.first().map(|c| c.run_id.as_str()))
                        .flatten()
                });
            let Some(rid) = turn_run_id else {
                return Vec::new();
            };
            return self
                .persisted_changes
                .iter()
                .filter(|c| c.run_id == rid)
                .collect();
        }
        self.persisted_changes.iter().collect()
    }

    pub(super) fn grouped_review_files(&self) -> Vec<GroupedFileChange> {
        let rows = self.scoped_changes();
        let mut groups: Vec<GroupedFileChange> = Vec::with_capacity(rows.len());
        let mut index_by_path: HashMap<&str, usize> = HashMap::with_capacity(rows.len());
        for fc in rows {
            if let Some(&idx) = index_by_path.get(fc.path.as_str()) {
                let g = &mut groups[idx];
                g.kind = fc.kind;
                if fc.status != FileChangeStatus::Undone {
                    g.added = g.added.saturating_add(fc.added);
                    g.removed = g.removed.saturating_add(fc.removed);
                    g.active_ids.push(fc.id.clone());
                }
                g.change_ids.push(fc.id.clone());
                g.status = merge_file_status(g.status, fc.status);
            } else {
                let active = fc.status != FileChangeStatus::Undone;
                index_by_path.insert(fc.path.as_str(), groups.len());
                groups.push(GroupedFileChange {
                    path: fc.path.clone(),
                    kind: fc.kind,
                    status: fc.status,
                    added: if active { fc.added } else { 0 },
                    removed: if active { fc.removed } else { 0 },
                    change_ids: vec![fc.id.clone()],
                    active_ids: if active {
                        vec![fc.id.clone()]
                    } else {
                        Vec::new()
                    },
                    is_deleted: fc.after_sha256.is_none(),
                });
            }
        }
        groups
    }

    #[must_use]
    pub(super) fn can_revert_hunk_for_group(&self, selected: &GroupedFileChange) -> bool {
        let target_id = self
            .review_selected_change_id
            .as_deref()
            .filter(|id| selected.change_ids.iter().any(|c| c == id))
            .or_else(|| selected.active_ids.first().map(String::as_str));
        let is_latest_active =
            target_id.is_some() && target_id == selected.active_ids.first().map(String::as_str);
        let indices_match_core =
            self.review_diff_mode == ReviewDiffMode::PerEdit || selected.active_ids.len() == 1;
        selected.status == FileChangeStatus::Pending
            && !selected.is_deleted
            && is_latest_active
            && indices_match_core
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn can_revert_hunk_in_current_view(&self, path: &str) -> bool {
        self.grouped_review_files()
            .iter()
            .find(|g| g.path == path)
            .is_some_and(|selected| self.can_revert_hunk_for_group(selected))
    }

    pub(super) fn ensure_review_selection_and_load(&mut self, cx: &mut Context<Self>) {
        let groups = self.grouped_review_files();
        let valid = self
            .review_selected_path
            .as_ref()
            .is_some_and(|p| groups.iter().any(|g| &g.path == p));
        if !valid {
            self.review_selected_path = groups.first().map(|g| g.path.clone());
            self.review_selected_change_id = None;
        }
        self.load_review_diff(cx);
    }
    pub(super) fn clear_review_diff_cache(&mut self) {
        self.tasks.review_diff_task = None;
        self.review_diff_cache = None;
        self.review_diff_error = None;
    }

    pub(super) fn expected_review_diff_key(
        &self,
        selected: &GroupedFileChange,
        tab_size: u8,
    ) -> Option<String> {
        let single_id = self
            .review_selected_change_id
            .as_ref()
            .filter(|id| selected.change_ids.contains(id))
            .or_else(|| selected.active_ids.first())
            .or_else(|| selected.change_ids.first())?;
        let use_net = self.review_diff_mode == ReviewDiffMode::Net && selected.active_ids.len() > 1;
        Some(if use_net {
            format!("net:{}:tab={tab_size}", selected.active_ids.join(","))
        } else {
            format!("single:{single_id}:tab={tab_size}")
        })
    }

    pub(super) fn load_review_diff(&mut self, cx: &mut Context<Self>) {
        let groups = self.grouped_review_files();
        let Some(selected) = self
            .review_selected_path
            .as_ref()
            .and_then(|p| groups.iter().find(|g| &g.path == p))
            .or_else(|| groups.first())
        else {
            self.clear_review_diff_cache();
            return;
        };
        let ids_for_net = selected.active_ids.clone();
        let Some(single_id) = self
            .review_selected_change_id
            .clone()
            .filter(|id| selected.change_ids.contains(id))
            .or_else(|| selected.active_ids.first().cloned())
            .or_else(|| selected.change_ids.first().cloned())
        else {
            self.clear_review_diff_cache();
            return;
        };
        let tab_size = crate::ui::code_editor_config(cx).editor.tab_size;
        let use_net = self.review_diff_mode == ReviewDiffMode::Net && ids_for_net.len() > 1;
        let Some(cache_key) = self.expected_review_diff_key(selected, tab_size) else {
            return;
        };
        if self
            .review_diff_cache
            .as_ref()
            .is_some_and(|c| c.key == cache_key)
        {
            return;
        }
        let expected_sid = self.thread.session_id.clone();
        let key_check = cache_key;
        self.tasks.review_diff_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let dto = if use_net {
                    agent_change_net_diff(state, &ids_for_net)
                        .or_else(|_| agent_change_diff(state, &single_id))
                } else {
                    agent_change_diff(state, &single_id)
                }?;
                let rows = if dto.binary {
                    Vec::new()
                } else {
                    parse_unified_diff_hunks(&dto.unified_diff, tab_size).0
                };
                Ok::<_, spanbay_desktop::core::error::AppError>((rows, dto.binary))
            },
            move |this, res, cx| {
                this.tasks.review_diff_task = None;
                if this.thread.session_id != expected_sid {
                    return;
                }
                let groups = this.grouped_review_files();
                let current_key = this
                    .review_selected_path
                    .as_ref()
                    .and_then(|p| groups.iter().find(|g| &g.path == p))
                    .or_else(|| groups.first())
                    .and_then(|sel| this.expected_review_diff_key(sel, tab_size));
                if current_key.as_deref() != Some(key_check.as_str()) {
                    return;
                }
                match res {
                    Ok((rows, binary)) => {
                        let count = rows.len();
                        this.review_diff_cache = Some(CachedReviewDiff {
                            key: key_check,
                            rows: Arc::from(rows),
                            list_state: ListState::new(count, ListAlignment::Top, px(200.0)),
                            binary,
                        });
                        this.review_diff_error = None;
                    }
                    Err(e) => {
                        this.review_diff_error = Some((key_check, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        ));
    }
}
