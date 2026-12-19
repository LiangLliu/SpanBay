//! 3-way unsaved changes guard (`Save & Switch / Discard & Switch / Cancel`), provider
//! host-change confirmation modal, and Global Profile create/delete modals for `EnvironmentsView`.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};

use spanbay_desktop::i18n::Tr;

use crate::ui::{
    DialogFocus, Tone, alert_banner, btn_danger, btn_primary, btn_secondary, h_row, modal_dialog,
    palette, setting_row, text_input, to_hsla, toned_modal_dialog, v_col,
};

use super::state::{EnvModal, EnvResourceTab, EnvironmentsView, PendingNavTransition};

impl EnvironmentsView {
    /// Returns a human label of the currently dirty scope if switching away would lose edits.
    #[must_use]
    pub fn dirty_scope_label(&self) -> Option<String> {
        let ev = Tr(self.lang).environments();
        match self.resource_tab {
            EnvResourceTab::Environments if self.env_dirty => {
                Some(if self.env_draft_name.is_empty() {
                    ev.resource_environments().to_owned()
                } else {
                    self.env_draft_name.clone()
                })
            }
            EnvResourceTab::Globals if self.globals_dirty => Some(ev.globals_title().to_owned()),
            EnvResourceTab::GlobalProfiles if self.profile_dirty => {
                Some(if self.profile_draft_name.is_empty() {
                    ev.resource_global_profiles().to_owned()
                } else {
                    self.profile_draft_name.clone()
                })
            }
            EnvResourceTab::GlobalVault if self.app_globals_dirty => {
                Some(ev.global_vault_title().to_owned())
            }
            _ => None,
        }
    }

    /// Switches tab/selection immediately when clean, or opens the 3-way unsaved guard modal.
    pub fn request_transition(&mut self, next: PendingNavTransition, cx: &mut Context<Self>) {
        // Switching to the exact item already open is a no-op.
        let same = match &next {
            PendingNavTransition::ResourceTab(tab) => *tab == self.resource_tab,
            PendingNavTransition::SelectEnv(id) => {
                self.resource_tab == EnvResourceTab::Environments
                    && self.selected_env_id.as_deref() == Some(id.as_str())
            }
            PendingNavTransition::SelectProfile(id) => {
                self.resource_tab == EnvResourceTab::GlobalProfiles
                    && self.selected_profile_id.as_deref() == Some(id.as_str())
            }
        };
        if same {
            return;
        }
        if let Some(target_label) = self.dirty_scope_label() {
            self.active_modal = Some(EnvModal::UnsavedGuard { target_label, next });
            cx.notify();
            return;
        }
        self.apply_transition(next, cx);
    }

    pub fn apply_transition(&mut self, next: PendingNavTransition, cx: &mut Context<Self>) {
        self.pending_transition = None;
        self.inline_edit_row = None;
        self.dotenv_mode = false;
        match next {
            PendingNavTransition::ResourceTab(tab) => self.open_resource_tab(tab, cx),
            PendingNavTransition::SelectEnv(id) => {
                self.resource_tab = EnvResourceTab::Environments;
                self.select_env(id, cx);
            }
            PendingNavTransition::SelectProfile(id) => {
                self.resource_tab = EnvResourceTab::GlobalProfiles;
                self.select_profile(id, cx);
            }
        }
    }

    pub(super) fn complete_pending_transition(
        &mut self,
        still_dirty: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(next) = self.pending_transition.take() {
            if still_dirty {
                self.request_transition(next, cx);
            } else {
                self.apply_transition(next, cx);
            }
        }
    }

    pub fn discard_current_dirty(&mut self) {
        match self.resource_tab {
            EnvResourceTab::Environments => {
                if let Some(id) = self.selected_env_id.clone()
                    && let Some(env) = self.environments.iter().find(|e| e.id == id).cloned()
                {
                    self.load_env_into_draft(&env);
                } else {
                    self.env_dirty = false;
                }
            }
            EnvResourceTab::Globals => {
                if let Some(dto) = &self.globals_dto {
                    self.globals_draft = dto
                        .variables
                        .iter()
                        .map(super::state::EditableVarRow::from)
                        .collect();
                }
                self.globals_dirty = false;
            }
            EnvResourceTab::GlobalProfiles => {
                if let Some(id) = self.selected_profile_id.clone()
                    && let Some(prof) = self.global_profiles.iter().find(|p| p.id == id).cloned()
                {
                    self.load_profile_into_draft(&prof);
                } else {
                    self.profile_dirty = false;
                }
            }
            EnvResourceTab::GlobalVault => {
                if let Some(dto) = &self.app_globals_dto {
                    self.app_globals_draft = dto
                        .variables
                        .iter()
                        .map(super::state::EditableVarRow::from)
                        .collect();
                }
                self.app_globals_dirty = false;
            }
            EnvResourceTab::Cookies | EnvResourceTab::Certificates => {}
        }
    }
}

pub fn render_create_profile_modal(
    view: &EnvironmentsView,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let ev = Tr(view.lang).environments();
    let body = v_col()
        .w_full()
        .gap(px(10.0))
        .child(setting_row(
            ev.global_profile_name(),
            None,
            Some(SharedString::from(ev.global_no_profiles_desc())),
            div()
                .w(px(260.0))
                .child(text_input(&view.new_profile_name_input)),
            cx,
        ))
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("prof-new-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            btn_primary("prof-new-confirm", ev.modals_create())
                .on_click(cx.listener(|this, _, _, cx| this.create_profile_from_modal(cx))),
        )
        .into_any_element();
    modal_dialog(
        "prof-create-modal",
        ev.global_new_profile(),
        460.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

pub fn render_delete_profile_modal(
    view: &EnvironmentsView,
    id: String,
    name: String,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let body = div()
        .text_sm()
        .text_color(to_hsla(p.ink))
        .child(ev.global_delete_profile_desc(name))
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("prof-del-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            btn_danger("prof-del-confirm", ev.modals_delete()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.delete_profile(id.clone(), cx);
                },
            )),
        )
        .into_any_element();
    toned_modal_dialog(
        "prof-delete-modal",
        ev.global_delete_profile_title(),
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

pub fn render_host_change_confirm_modal(
    view: &EnvironmentsView,
    for_profile: bool,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let ev = Tr(view.lang).environments();
    let body =
        alert_banner(Tone::Warning, ev.global_host_confirm_desc(), None, cx).into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(crate::ui::track_test_bounds(
            btn_secondary("glob-host-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    this.pending_transition = None;
                    cx.notify();
                }),
            ),
            || "glob-host-cancel".to_owned(),
        ))
        .child(crate::ui::track_test_bounds(
            btn_danger("glob-host-confirm", ev.global_host_confirm_btn()).on_click(cx.listener(
                move |this, _, _, cx| {
                    if for_profile {
                        this.save_profile(true, cx);
                    } else {
                        this.save_app_globals(true, cx);
                    }
                },
            )),
            || "glob-host-confirm".to_owned(),
        ))
        .into_any_element();
    toned_modal_dialog(
        "glob-host-confirm-modal",
        ev.global_host_confirm_title(),
        Some(Tone::Warning),
        DialogFocus::Cancel,
        480.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

pub fn render_unsaved_guard_modal(
    view: &EnvironmentsView,
    target_label: String,
    next: PendingNavTransition,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let next_save = next.clone();
    let next_discard = next;
    let body = div()
        .text_sm()
        .text_color(to_hsla(p.ink))
        .child(ev.unsaved_desc(target_label))
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("env-unsaved-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    this.pending_transition = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            btn_danger("env-unsaved-discard", ev.unsaved_discard_switch()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.active_modal = None;
                    this.pending_transition = None;
                    this.discard_current_dirty();
                    this.apply_transition(next_discard.clone(), cx);
                },
            )),
        )
        .child(crate::ui::track_test_bounds(
            btn_primary("env-unsaved-save", ev.unsaved_save_switch()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.active_modal = None;
                    this.pending_transition = Some(next_save.clone());
                    if !this.save_active_draft(cx) {
                        this.pending_transition = None;
                        this.apply_transition(next_save.clone(), cx);
                    }
                },
            )),
            || "env-unsaved-save".to_owned(),
        ))
        .into_any_element();
    toned_modal_dialog(
        "env-unsaved-guard-modal",
        ev.unsaved_title(),
        Some(Tone::Warning),
        DialogFocus::Primary,
        460.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}
