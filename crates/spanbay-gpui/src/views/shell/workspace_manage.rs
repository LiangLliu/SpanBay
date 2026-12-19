//! Workspace rename and delete for [`AppShell`]. Rename reuses the New Workspace
//! dialog; delete asks with a danger dialog that names what goes with the workspace. The last
//! workspace cannot be deleted, and deleting the current one first passes the workspace-switch
//! check (unsaved documents, running flow and collection runs).

use std::sync::PoisonError;

use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use spanbay_desktop::core::app::{
    workspace_bound_chat_count, workspace_delete, workspace_item_counts, workspace_list,
    workspace_rename,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::state::ToastKind;

use super::AppShell;
use super::quit_guard::WorkspaceSwitch;
use crate::ui::{
    DialogFocus, Tone, btn_danger, btn_secondary, h_row, palette, to_hsla, toned_modal_dialog, tr,
    v_col,
};

/// The workspace a delete confirmation is open for, with what deleting it removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceDelete {
    pub id: String,
    pub name: String,
    pub requests: usize,
    pub mocks: usize,
    pub chats: usize,
}

impl AppShell {
    /// Renames workspace `id` in core, then in the switcher and Chat's binding menu.
    pub(super) fn submit_rename_workspace(
        &mut self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| workspace_rename(state, id, name),
            |this, res, cx| match res {
                Ok(renamed) => {
                    if let Some(ws) = this
                        .state
                        .workspaces
                        .iter_mut()
                        .find(|w| w.id.as_str() == renamed.id.as_str())
                    {
                        ws.name = renamed.name;
                    }
                    this.refresh_chat_workspaces(cx);
                    let msg = tr(cx).shell().workspace_renamed();
                    this.push_toast_auto(ToastKind::Success, msg, None, cx);
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
    }

    /// Opens the delete confirmation for workspace `id` once its counts have loaded. Does nothing
    /// for the last workspace; for the current one, unsaved documents or running flow/collection
    /// runs hold the delete back with a warning instead.
    pub fn request_delete_workspace(&mut self, id: String, cx: &mut Context<Self>) {
        if self.state.workspaces.len() <= 1 || self.delete_blocked(&id, cx) {
            return;
        }
        let Some(name) = self
            .state
            .workspaces
            .iter()
            .find(|w| w.id.as_str() == id)
            .map(|w| w.name.clone())
        else {
            return;
        };
        self.close_module_popovers(cx);
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| -> Result<WorkspaceDelete, AppError> {
                let (requests, mocks) = workspace_item_counts(state, &id)?;
                let chats = workspace_bound_chat_count(state, &id)?;
                Ok(WorkspaceDelete {
                    id,
                    name,
                    requests,
                    mocks,
                    chats,
                })
            },
            |this, res, cx| match res {
                Ok(confirm) => {
                    this.workspace_delete = Some(confirm);
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
    }

    /// Closes the delete confirmation without deleting anything.
    pub fn dismiss_delete_workspace(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.workspace_delete.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Deletes the confirmed workspace. The current workspace is switched away from first.
    pub fn confirm_delete_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.workspace_delete.take() else {
            return;
        };
        cx.notify();
        if self.delete_blocked(&confirm.id, cx) {
            return;
        }
        if self.state.active_workspace_id.as_deref() == Some(confirm.id.as_str()) {
            let Some(next) = self.other_workspace(&confirm.id) else {
                return;
            };
            self.switch_workspace(next, cx);
        }
        let id = confirm.id.clone();
        // Switching queued a background save of the old tab session; drop it and wait out one
        // already running so it cannot hit the deleted workspace.
        let session_lock = self
            .modules
            .requests
            .as_ref()
            .map(|r| r.update(cx, |r, _| r.retire_tab_session(&id)));
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let _guard = session_lock
                    .as_ref()
                    .map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner));
                workspace_delete(state, id)
            },
            move |this, res, cx| match res {
                Ok(()) => {
                    this.state
                        .workspaces
                        .retain(|w| w.id.as_str() != confirm.id);
                    this.workspace_counts.remove(&confirm.id);
                    this.persist_local(cx);
                    this.refresh_chat_workspaces(cx);
                    let msg = tr(cx).shell().workspace_deleted(&confirm.name);
                    this.push_toast_auto(ToastKind::Success, msg, None, cx);
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                    this.reload_workspaces(cx);
                }
            },
        );
    }

    /// The workspace after `id` in the switcher, else the first other one.
    fn other_workspace(&self, id: &str) -> Option<String> {
        let list = &self.state.workspaces;
        let pos = list.iter().position(|w| w.id.as_str() == id)?;
        list.get(pos + 1)
            .or_else(|| list.iter().find(|w| w.id.as_str() != id))
            .map(|w| w.id.as_str().to_owned())
    }

    /// Whether deleting `id` must wait: it is the current workspace and switching away would drop
    /// unsaved documents or stop runs. Warns when it does.
    fn delete_blocked(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.state.active_workspace_id.as_deref() != Some(id) {
            return false;
        }
        let Some(next) = self.other_workspace(id) else {
            return true;
        };
        let guard = self.collect_quit_state(cx).guarding(Some(WorkspaceSwitch {
            workspace_id: next,
            open_request_id: None,
        }));
        if !guard.has_blockers() {
            return false;
        }
        let msg = tr(cx).shell().workspace_delete_blocked();
        self.push_toast_auto(ToastKind::Warning, msg, None, cx);
        true
    }

    fn refresh_chat_workspaces(&self, cx: &mut Context<Self>) {
        if let Some(chat) = &self.modules.chat {
            chat.update(cx, |c, cx| c.refresh_catalog(cx));
        }
    }

    pub(super) fn reload_workspaces(&mut self, cx: &mut Context<Self>) {
        self.pending_tasks
            .spawn_blocking(cx, workspace_list, |this, res, cx| {
                if let Ok(list) = res {
                    this.state.workspaces = list;
                    cx.notify();
                }
            });
    }
}

/// Danger confirmation for deleting a workspace; focus starts on Cancel.
pub(super) fn render_delete_workspace_dialog(
    confirm: &WorkspaceDelete,
    window: &Window,
    cx: &mut Context<AppShell>,
) -> AnyElement {
    let p = palette(cx);
    let t = tr(cx);
    let sh = t.shell();
    let body = v_col()
        .w_full()
        .gap(px(10.0))
        .text_sm()
        .text_color(to_hsla(p.ink))
        .child(div().child(sh.workspace_delete_body(
            &confirm.name,
            confirm.requests,
            confirm.mocks,
        )))
        .child(div().child(sh.workspace_delete_chats(confirm.chats)))
        .child(
            div()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.bad))
                .child(sh.workspace_delete_irreversible()),
        )
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("ws-delete-cancel", t.common().cancel()).on_click(cx.listener(
                |this, _, _, cx| {
                    this.dismiss_delete_workspace(cx);
                },
            )),
        )
        .child(
            btn_danger("ws-delete-ok", sh.workspace_delete_confirm())
                .on_click(cx.listener(|this, _, _, cx| this.confirm_delete_workspace(cx))),
        )
        .into_any_element();
    let ent = cx.entity().clone();
    toned_modal_dialog(
        "delete-workspace-dialog",
        sh.workspace_delete_title(),
        Some(Tone::Danger),
        DialogFocus::Cancel,
        440.0,
        body,
        footer,
        window,
        cx,
        move |_, _, cx| {
            ent.update(cx, |this, cx| {
                this.dismiss_delete_workspace(cx);
            });
        },
    )
}
