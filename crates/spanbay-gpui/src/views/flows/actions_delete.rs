//! Flow delete with Undo for `FlowsView`: the flow and its run summaries stay restorable for 60 s.
//! A running flow cannot be deleted until it is stopped; unsaved changes ask first.

use std::time::Duration;

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement as _, ParentElement as _, Styled as _,
    Window, div,
};

use spanbay_desktop::core::app::{flow_delete_with_undo_impl, restore_deleted_impl};
use spanbay_desktop::i18n::Tr;

use super::state::{FlowModal, FlowsView};
use crate::ui::{
    DialogFocus, Tone, btn_danger, btn_secondary, h_row, palette, to_hsla, toned_modal_dialog,
};

/// How long a deleted flow stays restorable (the app-side hold).
const UNDO_HOLD: Duration = Duration::from_secs(60);

impl FlowsView {
    /// Delete button: a running flow must be stopped first (its sends can't be taken back);
    /// unsaved changes ask (Danger); otherwise delete straight away with Undo.
    pub fn request_delete_flow(&mut self, flow_id: String, name: String, cx: &mut Context<Self>) {
        let selected = self.selected_flow_id.as_deref() == Some(flow_id.as_str());
        if selected && self.is_selected_flow_running() {
            let msg = Tr(self.lang).flows().actions_stop_before_delete(&name);
            self.status_msg = Some((Tone::Warning, msg));
            cx.notify();
        } else if selected && self.dirty {
            self.active_modal = Some(FlowModal::ConfirmDelete { id: flow_id, name });
            cx.notify();
        } else {
            self.delete_flow(flow_id, name, cx);
        }
    }

    /// Deletes without a confirmation: the flow and its run summaries stay restorable from the
    /// Undo banner (60 s).
    pub fn delete_flow(&mut self, flow_id: String, name: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let deleted_id = flow_id.clone();
        self.run_blocking(
            cx,
            move |state| flow_delete_with_undo_impl(state, ws_id, flow_id),
            move |this, res, cx| {
                match res {
                    Ok(token) => {
                        if this.selected_flow_id.as_deref() == Some(deleted_id.as_str()) {
                            this.selected_flow_id = None;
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

    pub fn undo_delete_flow(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some((token, name))) =
            (self.workspace_id.clone(), self.delete_undo.take())
        else {
            return;
        };
        self.delete_undo_timer = None;
        let ws_reload = ws_id.clone();
        self.run_blocking(
            cx,
            move |state| restore_deleted_impl(state, ws_id, token),
            move |this, res, cx| {
                match res {
                    Ok(report) if report.failed.is_empty() => {
                        this.selected_flow_id = report.restored.first().cloned();
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang).flows().actions_restored_flow(&name),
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
}

/// Danger confirmation for deleting a flow with unsaved changes; Cancel first.
pub(super) fn render_confirm_delete(
    view: &FlowsView,
    id: String,
    name: String,
    window: &Window,
    cx: &mut Context<FlowsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let fl = Tr(view.lang).flows();
    let p = palette(cx);
    let body = div()
        .text_sm()
        .text_color(to_hsla(p.ink))
        .child(fl.modals_delete_discards_draft(&name))
        .into_any_element();
    let footer = h_row()
        .gap_2()
        .child(
            btn_secondary("flow-del-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            btn_danger("flow-del-confirm", fl.modals_delete_flow_btn()).on_click(
                cx.listener(move |this, _, _, cx| this.delete_flow(id.clone(), name.clone(), cx)),
            ),
        )
        .into_any_element();
    toned_modal_dialog(
        "flow-delete-modal",
        fl.modals_delete_flow_title(),
        Some(Tone::Danger),
        DialogFocus::Cancel,
        430.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}
