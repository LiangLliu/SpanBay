//! Full-window modal overlay dispatcher and confirmation dialogs for `RequestsView`,
//! backed by SpanBay's unified `ui::modal_dialog` (`deferred(anchored)`).

use gpui_kit::{
    AnyElement, Context, Focusable as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};

use crate::ui::{
    DialogFocus, Tone, alert_banner, btn_danger, btn_primary, btn_secondary, h_row,
    modal_dialog_tracked, palette, section_heading, text_input, to_hsla, v_col,
};

use super::RequestsView;
use super::model::{ActiveModal, NewMenuEntry, NewRequestKind, OpenTab};
use super::overlays_create::{
    render_code_snippets, render_create_collection, render_create_folder, render_move_request,
    render_save_as,
};
use super::overlays_dialogs::{render_compare_modal, render_extract_var};

impl RequestsView {
    /// Opens the anchored sidebar `+ New` menu, resetting highlight to the first entry.
    pub fn open_new_menu(&mut self, cx: &mut Context<Self>) {
        if self.workspace_id.is_none() || self.active_modal.is_some() {
            return;
        }
        self.new_menu_idx = 0;
        self.new_menu_open = true;
        cx.notify();
    }

    /// Closes the anchored sidebar `+ New` menu if currently open.
    pub fn close_new_menu(&mut self, cx: &mut Context<Self>) {
        if self.new_menu_open {
            self.new_menu_open = false;
            cx.notify();
        }
    }

    /// Enabled entries in the anchored `+ New` menu (Folder is disabled when no collections exist).
    #[must_use]
    pub fn new_menu_enabled_entries(&self) -> &'static [NewMenuEntry] {
        if self.collections.is_empty() {
            &NewMenuEntry::WITHOUT_FOLDER
        } else {
            &NewMenuEntry::ALL
        }
    }

    /// Returns the highlighted entry only if it is currently enabled.
    #[must_use]
    pub fn selected_enabled_new_menu_entry(&self) -> Option<NewMenuEntry> {
        self.new_menu_enabled_entries()
            .iter()
            .copied()
            .find(|e| e.index() == self.new_menu_idx)
    }

    /// Moves the keyboard highlight in the anchored `+ New` menu across enabled entries only.
    pub fn step_new_menu_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let enabled = self.new_menu_enabled_entries();
        if enabled.is_empty() {
            return;
        }
        let next = if let Some(cur_pos) =
            enabled.iter().position(|e| e.index() == self.new_menu_idx)
        {
            let next_pos = (cur_pos as isize + delta).rem_euclid(enabled.len() as isize) as usize;
            enabled.get(next_pos).copied()
        } else if delta >= 0 {
            enabled
                .iter()
                .copied()
                .find(|e| e.index() > self.new_menu_idx)
                .or_else(|| enabled.first().copied())
        } else {
            enabled
                .iter()
                .rev()
                .copied()
                .find(|e| e.index() < self.new_menu_idx)
                .or_else(|| enabled.last().copied())
        };
        if let Some(entry) = next {
            self.new_menu_idx = entry.index();
            cx.notify();
        }
    }

    /// Executes a chosen entry from the anchored `+ New` menu.
    pub fn activate_new_menu_entry(
        &mut self,
        entry: NewMenuEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_menu_open = false;
        match entry {
            NewMenuEntry::Http => {
                self.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
            }
            NewMenuEntry::Graphql => {
                self.open_new_request_tab(NewRequestKind::Graphql, None, None, window, cx);
            }
            NewMenuEntry::AiApi => {
                self.open_new_request_tab(NewRequestKind::AiApi, None, None, window, cx);
            }
            NewMenuEntry::Collection => {
                self.open_create_collection_modal(window, cx);
            }
            NewMenuEntry::Folder => {
                if !self.collections.is_empty() {
                    self.open_create_folder_modal(None, None, window, cx);
                }
            }
        }
    }

    /// Resolves `(collection_id, folder_id)` against live workspace collections and folders,
    /// falling back to the first collection and clearing any folder outside the resolved one.
    #[must_use]
    pub(super) fn resolve_folder_target(
        &self,
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
    ) -> (Option<String>, Option<String>) {
        let col_id = target_collection_id
            .filter(|cid| self.collections.iter().any(|c| c.id == *cid))
            .or_else(|| self.collections.first().map(|c| c.id.clone()));
        let fld_id = col_id.as_deref().and_then(|cid| {
            target_folder_id.filter(|fid| {
                self.folders
                    .iter()
                    .any(|f| f.id.as_str() == fid.as_str() && f.collection_id.as_str() == cid)
            })
        });
        (col_id, fld_id)
    }

    /// Opens the compact Create Collection modal and focuses its name input immediately.
    pub fn open_create_collection_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_modal_name_input(String::new(), window, cx);
        self.active_modal = Some(ActiveModal::CreateCollection);
        cx.notify();
    }

    /// Opens the compact Create Folder modal pre-selecting the target collection/folder.
    pub fn open_create_folder_modal(
        &mut self,
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_menu_open = false;
        let (resolved_col, resolved_fld) =
            self.resolve_folder_target(target_collection_id, target_folder_id);
        if resolved_col.is_none() {
            self.status_msg = Some((
                Tone::Warning,
                crate::ui::tr(cx)
                    .requests()
                    .overlays_create_collection_first()
                    .into(),
            ));
            cx.notify();
            return;
        }
        self.focus_modal_name_input(String::new(), window, cx);
        self.active_modal = Some(ActiveModal::CreateFolder {
            target_collection_id: resolved_col,
            target_folder_id: resolved_fld,
        });
        cx.notify();
    }

    /// Focuses `modal_name_input` after prefilling a modal with text (e.g. Rename / Save As).
    pub fn focus_modal_name_input(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_menu_open = false;
        self.modal_submitting = false;
        self.modal_submit_gen = self.modal_submit_gen.wrapping_add(1);
        self.modal_error = None;
        let modal_inp_fh = self.modal_name_input.read(cx).focus_handle(cx);
        if self.active_modal.is_none() {
            let in_modal = self.modal_focus.contains_focused(window, cx);
            self.modal_return_focus = Some(
                window
                    .focused(cx)
                    .filter(|fh| *fh != self.new_menu_focus && *fh != modal_inp_fh && !in_modal)
                    .unwrap_or_else(|| self.focus_handle.clone()),
            );
        }
        self.modal_name_input
            .update(cx, |i, cx| i.set_value(value, window, cx));
        modal_inp_fh.focus(window, cx);
    }

    /// Submits the active modal when pressing Enter in `modal_name_input`.
    pub fn submit_active_modal_on_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_submitting {
            return;
        }
        let Some(modal) = self.active_modal.clone() else {
            return;
        };
        let name = self.modal_name_input.read(cx).value().trim().to_owned();
        match modal {
            ActiveModal::CreateCollection => {
                self.confirm_create_collection(cx);
            }
            ActiveModal::CreateFolder {
                target_collection_id,
                target_folder_id,
            } => {
                self.confirm_create_folder(target_collection_id, target_folder_id, cx);
            }
            ActiveModal::Rename { kind, id } if !name.is_empty() => {
                self.rename_tree_item(kind, id, name, cx);
            }
            ActiveModal::SaveAs {
                target_collection_id,
                target_folder_id,
            } => {
                self.save_active_as(name, target_collection_id, target_folder_id, window, cx);
            }
            ActiveModal::ExtractVariable {
                value,
                is_secret,
                use_globals,
            } if !name.is_empty() => {
                self.commit_extract_variable(name, value, is_secret, use_globals, cx);
            }
            _ => {}
        }
    }

    /// Commits collection creation from `ActiveModal::CreateCollection`.
    pub fn confirm_create_collection(&mut self, cx: &mut Context<Self>) {
        if self.modal_submitting || self.workspace_id.is_none() {
            return;
        }
        self.modal_submitting = true;
        self.modal_submit_gen = self.modal_submit_gen.wrapping_add(1);
        self.modal_error = None;
        let name = self.modal_name_input.read(cx).value().trim().to_owned();
        self.create_collection(
            if name.is_empty() {
                "New Collection".into()
            } else {
                name
            },
            cx,
        );
        cx.notify();
    }

    /// Commits folder creation from `ActiveModal::CreateFolder`.
    pub fn confirm_create_folder(
        &mut self,
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.modal_submitting || self.workspace_id.is_none() {
            return;
        }
        let name = self.modal_name_input.read(cx).value().trim().to_owned();
        let (resolved_col, resolved_fld) =
            self.resolve_folder_target(target_collection_id, target_folder_id);
        if let Some(cid) = resolved_col {
            self.modal_submitting = true;
            self.modal_submit_gen = self.modal_submit_gen.wrapping_add(1);
            self.modal_error = None;
            self.create_folder(
                cid,
                resolved_fld,
                if name.is_empty() {
                    "New Folder".into()
                } else {
                    name
                },
                cx,
            );
            cx.notify();
        } else {
            let msg = crate::ui::tr(cx)
                .requests()
                .overlays_create_collection_first()
                .to_owned();
            self.modal_error = Some(msg.clone());
            self.status_msg = Some((Tone::Warning, msg));
            cx.notify();
        }
    }
}

pub fn render_active_modal(
    view: &RequestsView,
    window: &Window,
    cx: &mut Context<RequestsView>,
) -> Option<AnyElement> {
    let modal = view.active_modal.clone()?;
    let p = palette(cx);
    // Risky confirmations (production send, overwrite a concurrent edit) start on Cancel.
    let initial = if matches!(
        modal,
        ActiveModal::ConfirmGuard { .. } | ActiveModal::StaleWriteConfirm { .. }
    ) {
        DialogFocus::Cancel
    } else {
        DialogFocus::Primary
    };

    let (title, width, body, footer): (String, f32, AnyElement, gpui_kit::Div) = match modal {
        ActiveModal::CreateCollection => render_create_collection(view, cx),
        ActiveModal::CreateFolder {
            target_collection_id,
            target_folder_id,
        } => render_create_folder(view, target_collection_id, target_folder_id, cx),
        ActiveModal::CodeSnippets { values_mode } => render_code_snippets(view, values_mode, cx),
        ActiveModal::SaveAs {
            target_collection_id,
            target_folder_id,
        } => render_save_as(view, target_collection_id, target_folder_id, cx),
        ActiveModal::Rename { kind, id } => {
            let id_c = id.clone();
            (
                crate::ui::tr(cx).requests().tree_action_rename().into(),
                420.0,
                v_col()
                    .gap(px(8.0))
                    .child(section_heading(
                        crate::ui::tr(cx).requests().overlays_new_name(),
                        cx,
                    ))
                    .child(text_input(&view.modal_name_input))
                    .into_any_element(),
                h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
                    btn_primary("modal-rename-ok", crate::ui::tr(cx).common().save()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let nm = this.modal_name_input.read(cx).value().to_string();
                            this.rename_tree_item(kind, id_c.clone(), nm, cx);
                        }),
                    ),
                ),
            )
        }
        ActiveModal::MoveRequest {
            request_id,
            target_collection_id,
            target_folder_id,
        } => render_move_request(view, request_id, target_collection_id, target_folder_id, cx),
        ActiveModal::ExtractVariable {
            value,
            is_secret,
            use_globals,
        } => render_extract_var(view, value, is_secret, use_globals, cx),
        ActiveModal::ConfirmCloseDirty { tab_id, name } => {
            let tid_save = tab_id.clone();
            let tid_disc = tab_id.clone();
            (
                crate::ui::tr(cx).requests().overlays_save_changes().into(),
                440.0,
                div()
                    .text_xs()
                    .text_color(to_hsla(p.ink_2))
                    .child(SharedString::from(
                        crate::ui::tr(cx)
                            .requests()
                            .overlays_has_unsaved_changes_closing_without(name),
                    ))
                    .into_any_element(),
                h_row()
                    .gap(px(8.0))
                    .child(cancel_btn(cx))
                    .child(
                        btn_danger(
                            "dirty-discard",
                            crate::ui::tr(cx).requests().tabs_unsaved_discard(),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.active_modal = None;
                                this.force_close_tab(&tid_disc, window, cx);
                            },
                        )),
                    )
                    .child(
                        btn_primary(
                            "dirty-save",
                            crate::ui::tr(cx).requests().overlays_save_close(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_modal = None;
                            if matches!(
                                this.tabs.iter().find(|t| t.tab_id() == tid_save),
                                Some(OpenTab::Container(_))
                            ) {
                                this.save_container_tab(&tid_save, true, cx);
                            } else {
                                this.save_tab(&tid_save, false, true, cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
        }
        ActiveModal::ConfirmGuard {
            tab_id,
            message,
            is_ai,
            is_runner,
            save_to_file,
        } => (
            crate::ui::tr(cx)
                .requests()
                .overlays_confirm_before_sending()
                .into(),
            480.0,
            v_col()
                .gap(px(10.0))
                .child(alert_banner(
                    Tone::Warning,
                    crate::ui::tr(cx)
                        .requests()
                        .overlays_protected_environment_or_credential_guard(),
                    None,
                    cx,
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.ink))
                        .child(SharedString::from(message)),
                )
                .into_any_element(),
            h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
                btn_danger(
                    "guard-confirm-send",
                    crate::ui::tr(cx).requests().overlays_confirm_send(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.active_modal = None;
                    if is_runner {
                        this.start_collection_run(tab_id.clone(), Some(true), cx);
                    } else if is_ai {
                        this.send_active_ai_request(Some(true), window, cx);
                    } else {
                        this.send_active_request(Some(true), save_to_file.clone(), window, cx);
                    }
                })),
            ),
        ),
        ActiveModal::StaleWriteConfirm {
            tab_id,
            name,
            close_after,
        } => (
            crate::ui::tr(cx)
                .requests()
                .overlays_concurrent_edit_detected()
                .into(),
            460.0,
            alert_banner(
                Tone::Warning,
                crate::ui::tr(cx)
                    .requests()
                    .overlays_was_modified_since_you_opened(name),
                None,
                cx,
            )
            .into_any_element(),
            h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
                btn_danger(
                    "stale-overwrite",
                    crate::ui::tr(cx).requests().overlays_overwrite(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_modal = None;
                    this.save_tab(&tab_id, true, close_after, cx);
                    cx.notify();
                })),
            ),
        ),
        ActiveModal::CompareModels {
            tab_id: _,
            selected,
            concurrency: _,
            estimate,
            error,
        } => render_compare_modal(view, selected, estimate, error, cx),
    };

    let ent = cx.entity().clone();
    Some(modal_dialog_tracked(
        "req-modal",
        title,
        initial,
        width,
        body,
        footer.into_any_element(),
        &view.modal_focus,
        window,
        cx,
        move |_, _, cx| {
            ent.update(cx, |this, cx| {
                this.active_modal = None;
                this.modal_submitting = false;
                this.modal_submit_gen = this.modal_submit_gen.wrapping_add(1);
                this.modal_error = None;
                cx.notify();
            });
        },
    ))
}

pub(super) fn cancel_btn(cx: &mut Context<RequestsView>) -> impl IntoElement {
    crate::ui::track_test_bounds(
        btn_secondary("req-modal-cancel", crate::ui::tr(cx).common().cancel()).on_click(
            cx.listener(|this, _, _, cx| {
                this.active_modal = None;
                this.modal_submitting = false;
                this.modal_submit_gen = this.modal_submit_gen.wrapping_add(1);
                this.modal_error = None;
                cx.notify();
            }),
        ),
        || "req-modal-cancel".to_owned(),
    )
}
