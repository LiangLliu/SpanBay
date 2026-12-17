//! Server delete with Undo, duplicate and counter reset for `MockView`, plus the id-keyed merge of
//! the traffic snapshot with live log batches.

use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement as _, ParentElement as _, Styled as _,
    Window, div, px,
};

use spanbay_desktop::core::app::{
    mock_server_delete_with_undo, mock_server_duplicate, mock_server_state_reset, restore_deleted,
};
use spanbay_desktop::core::model::MockTransactionLog;
use spanbay_desktop::i18n::Tr;

use super::state::{MockModal, MockView};
use crate::ui::{
    DialogFocus, Tone, btn_danger, btn_secondary, h_row, palette, to_hsla, toned_modal_dialog,
    v_col,
};

/// How long a deleted server stays restorable (the app-side hold).
const UNDO_HOLD: Duration = Duration::from_secs(60);

/// Newest traffic rows kept in the view.
const MAX_LOGS: usize = 500;

/// Merges a traffic snapshot into the rows the live stream already delivered, newest first by
/// timestamp, so a slow snapshot never drops live rows; an id already shown is kept once.
pub(super) fn merge_log_snapshot(
    logs: &mut Vec<MockTransactionLog>,
    snapshot: Vec<MockTransactionLog>,
) {
    let shown: HashSet<String> = logs.iter().map(|l| l.id.clone()).collect();
    logs.extend(snapshot.into_iter().filter(|l| !shown.contains(&l.id)));
    logs.sort_by_key(|l| std::cmp::Reverse(l.timestamp_ms));
    logs.truncate(MAX_LOGS);
}

/// Puts live rows (oldest first in the batch) on top, skipping ids already shown.
pub(super) fn merge_live_entries(
    logs: &mut Vec<MockTransactionLog>,
    entries: Vec<MockTransactionLog>,
) {
    let mut seen: HashSet<String> = logs.iter().map(|l| l.id.clone()).collect();
    let fresh: Vec<_> = entries
        .into_iter()
        .rev()
        .filter(|e| seen.insert(e.id.clone()))
        .collect();
    logs.splice(0..0, fresh);
    logs.truncate(MAX_LOGS);
}

impl MockView {
    pub fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(sid)) = (self.workspace_id.clone(), self.selected_id.clone()) else {
            return;
        };
        self.run_blocking(
            cx,
            move |state| mock_server_duplicate(state, ws_id, sid),
            |this, res, cx| {
                match res {
                    Ok(copy) => {
                        let id = copy.id.clone();
                        this.servers.push(copy.clone());
                        this.selected_id = Some(id);
                        this.draft = Some(copy);
                        this.dirty = false;
                        this.pending_sync = true;
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .mock()
                                .actions_duplicated_mock_server()
                                .to_owned(),
                        ));
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    /// Delete button: a running server or an unsaved draft is not restorable, so those ask first
    /// (Danger, naming what stops or is lost); otherwise delete straight away with Undo.
    pub fn request_delete_server(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let running = self.is_running(&id);
        let dirty = self.dirty && self.selected_id.as_deref() == Some(id.as_str());
        if running || dirty {
            self.active_modal = Some(MockModal::ConfirmDelete {
                id,
                name,
                running,
                dirty,
            });
            cx.notify();
        } else {
            self.delete_server(id, name, cx);
        }
    }

    /// Deletes without a confirmation: the server stays restorable from the Undo banner (60 s).
    pub fn delete_server(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let deleted_id = id.clone();
        self.run_blocking(
            cx,
            move |state| mock_server_delete_with_undo(state, ws_id, id),
            move |this, res, cx| {
                match res {
                    Ok(token) => {
                        if this.selected_id.as_deref() == Some(deleted_id.as_str()) {
                            this.selected_id = None;
                            this.draft = None;
                            this.dirty = false;
                        }
                        this.active_modal = None;
                        this.status_msg = None;
                        this.delete_undo = Some((token, name));
                        this.delete_undo_timer = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(UNDO_HOLD).await;
                            let _ = this.update(cx, |this, cx| {
                                this.delete_undo = None;
                                this.delete_undo_timer = None;
                                cx.notify();
                            });
                        }));
                        this.reload(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn undo_delete_server(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some((token, name))) =
            (self.workspace_id.clone(), self.delete_undo.take())
        else {
            return;
        };
        self.delete_undo_timer = None;
        let ws_reload = ws_id.clone();
        self.run_blocking(
            cx,
            move |state| restore_deleted(state, ws_id, token),
            move |this, res, cx| {
                match res {
                    Ok(report) if report.failed.is_empty() => {
                        this.selected_id = report.restored.first().cloned();
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang).mock().actions_restored_server(&name),
                        ));
                        this.reload(ws_reload, cx);
                    }
                    Ok(report) => {
                        let why = report.failed.into_iter().map(|f| f.message);
                        this.status_msg = Some((Tone::Danger, why.collect::<Vec<_>>().join("; ")));
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn reset_runtime_state(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(sid)) = (self.workspace_id.clone(), self.selected_id.clone()) else {
            return;
        };
        self.run_blocking(
            cx,
            move |state| mock_server_state_reset(state, ws_id, sid),
            |this, res, cx| {
                match res {
                    Ok(st) => {
                        this.statuses.insert(st.server_id.clone(), st);
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .mock()
                                .actions_reset_counters_and_sequence_cursors()
                                .to_owned(),
                        ));
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}

/// Danger confirmation for deleting a running server or one with an unsaved draft; Cancel first.
#[expect(
    clippy::too_many_arguments,
    reason = "delete confirmation dialog builder takes view, server id/name, running/dirty flags, window, and close callback"
)]
pub(super) fn render_confirm_delete(
    view: &MockView,
    id: String,
    name: String,
    running: bool,
    dirty: bool,
    window: &Window,
    cx: &mut Context<MockView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let m = Tr(view.lang).mock();
    let p = palette(cx);
    let line = |text: String| div().text_sm().text_color(to_hsla(p.ink)).child(text);
    let body = v_col()
        .gap(px(8.0))
        .children(running.then(|| line(m.modals_delete_stops_server(&name))))
        .children(dirty.then(|| line(m.modals_delete_discards_draft().to_owned())))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(m.modals_delete_saved_restorable()),
        )
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("mock-del-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            btn_danger("mock-del-confirm", m.modals_delete_server_btn()).on_click(
                cx.listener(move |this, _, _, cx| this.delete_server(id.clone(), name.clone(), cx)),
            ),
        )
        .into_any_element();
    toned_modal_dialog(
        "mock-delete-modal",
        m.modals_delete_server_title(),
        Some(Tone::Danger),
        DialogFocus::Cancel,
        440.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

#[cfg(test)]
mod tests {
    use spanbay_desktop::core::model::MockTransactionLog;

    use super::{merge_live_entries, merge_log_snapshot};

    fn row(id: &str, ts: i64) -> MockTransactionLog {
        MockTransactionLog {
            id: id.to_owned(),
            timestamp_ms: ts,
            ..MockTransactionLog::default()
        }
    }

    fn ids(logs: &[MockTransactionLog]) -> Vec<&str> {
        logs.iter().map(|l| l.id.as_str()).collect()
    }

    #[test]
    fn a_late_snapshot_keeps_live_rows_and_drops_duplicates() {
        let mut logs = Vec::new();
        merge_live_entries(&mut logs, vec![row("c", 3), row("d", 4)]);
        assert_eq!(ids(&logs), ["d", "c"]);
        merge_log_snapshot(&mut logs, vec![row("c", 3), row("b", 2), row("a", 1)]);
        assert_eq!(ids(&logs), ["d", "c", "b", "a"]);
        merge_live_entries(&mut logs, vec![row("d", 4), row("e", 5)]);
        assert_eq!(ids(&logs), ["e", "d", "c", "b", "a"]);
    }
}
