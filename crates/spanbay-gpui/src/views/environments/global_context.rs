//! App-Global Profiles and Global Vault CRUD actions for `EnvironmentsView`.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    SaveAppGlobalsInput, SaveGlobalProfileInput, app_global_secret_copy_impl,
    app_globals_save_impl, global_context_get_impl, global_profile_activate_impl,
    global_profile_delete_impl, global_profile_save_impl,
};
use spanbay_desktop::core::error::ErrorCode;
use spanbay_desktop::core::model::{EnvColor, ProfileProxyMode};
use spanbay_desktop::services::clipboard;

use crate::bridge::spawn_blocking_into;
use crate::ui::Tone;

use super::actions::row_to_input;
pub use super::global_panels::{
    render_color_picker, render_global_profiles_panel, render_global_vault_panel,
};
use super::state::{EditableVarRow, EnvModal, EnvResourceTab, EnvironmentsView};

impl EnvironmentsView {
    pub fn reload_global_context(&mut self, cx: &mut Context<Self>) {
        let task = spawn_blocking_into(cx, global_context_get_impl, |this, res, cx| {
            if let Ok(snap) = res {
                this.global_profiles = snap.profiles;
                let sel_valid = this
                    .selected_profile_id
                    .as_deref()
                    .is_some_and(|id| this.global_profiles.iter().any(|p| p.id == id));
                if !sel_valid {
                    if let Some(pick) = this
                        .global_profiles
                        .iter()
                        .find(|p| p.is_active)
                        .or_else(|| this.global_profiles.first())
                        .cloned()
                    {
                        this.load_profile_into_draft(&pick);
                    } else {
                        this.selected_profile_id = None;
                        this.profile_draft_vars.clear();
                        this.profile_dirty = false;
                    }
                } else if !this.profile_dirty
                    && let Some(id) = this.selected_profile_id.as_deref()
                    && let Some(cur) = this.global_profiles.iter().find(|p| p.id == id).cloned()
                {
                    this.load_profile_into_draft(&cur);
                }
                if !this.app_globals_dirty {
                    this.app_globals_draft = snap
                        .app_globals
                        .variables
                        .iter()
                        .map(EditableVarRow::from)
                        .collect();
                }
                this.app_globals_dto = Some(snap.app_globals);
                cx.notify();
            }
        });
        self._tasks.push(task);
    }

    pub fn select_profile(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(prof) = self.global_profiles.iter().find(|p| p.id == id).cloned() {
            self.load_profile_into_draft(&prof);
            cx.notify();
        }
    }

    pub fn open_create_profile_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.global_profiles.len() + 1;
        self.new_profile_name_input.update(cx, |s, cx| {
            s.set_value(format!("Profile {n}"), window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.active_modal = Some(EnvModal::CreateProfile);
        cx.notify();
    }

    pub fn create_profile_from_modal(&mut self, cx: &mut Context<Self>) {
        let name = self
            .new_profile_name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if name.is_empty() {
            self.status_msg = Some((
                Tone::Warning,
                crate::ui::Tr(self.lang)
                    .environments()
                    .global_profile_name_blank()
                    .to_owned(),
            ));
            cx.notify();
            return;
        }
        self.active_modal = None;
        let pos = i64::try_from(self.global_profiles.len()).unwrap_or(0);
        let input = SaveGlobalProfileInput {
            id: String::new(),
            name,
            color: EnvColor::Blue,
            is_active: false,
            proxy_mode: ProfileProxyMode::Inherit,
            proxy_url: String::new(),
            no_proxy: None,
            ca_bundle_path: None,
            verify_tls: None,
            variables: Vec::new(),
            position: pos,
            base_revision: None,
            confirm_host_change: false,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| global_profile_save_impl(state, input),
            |this, res, cx| {
                match res {
                    Ok(saved) => {
                        this.resource_tab = EnvResourceTab::GlobalProfiles;
                        this.load_profile_into_draft(&saved);
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::Tr(this.lang)
                                .environments()
                                .global_profile_saved()
                                .to_owned(),
                        ));
                        this.reload_global_context(cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn save_profile(&mut self, confirm_host_change: bool, cx: &mut Context<Self>) {
        let Some(pid) = self.selected_profile_id.clone() else {
            return;
        };
        let name = self.profile_name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.status_msg = Some((
                Tone::Warning,
                crate::ui::Tr(self.lang)
                    .environments()
                    .global_profile_name_blank()
                    .to_owned(),
            ));
            cx.notify();
            return;
        }
        self.profile_draft_name = name.clone();
        let proxy_url = self.profile_proxy_input.read(cx).value().trim().to_owned();
        let no_proxy_raw = self
            .profile_no_proxy_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let no_proxy = if no_proxy_raw.is_empty() {
            None
        } else {
            Some(
                no_proxy_raw
                    .split([',', '\n'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        };
        let ca_raw = self.profile_ca_input.read(cx).value().trim().to_owned();
        let ca_bundle_path = (!ca_raw.is_empty()).then_some(ca_raw);
        let position = self
            .global_profiles
            .iter()
            .find(|p| p.id == pid)
            .map_or(0, |p| p.position);
        let input = SaveGlobalProfileInput {
            id: pid,
            name,
            color: self.profile_draft_color,
            is_active: self.profile_draft_active,
            proxy_mode: self.profile_draft_proxy_mode,
            proxy_url,
            no_proxy,
            ca_bundle_path,
            verify_tls: self.profile_draft_verify_tls,
            variables: self.profile_draft_vars.iter().map(row_to_input).collect(),
            position,
            base_revision: self.profile_draft_revision.clone(),
            confirm_host_change,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| global_profile_save_impl(state, input),
            |this, res, cx| {
                match res {
                    Ok(saved) => {
                        this.active_modal = None;
                        this.load_profile_into_draft(&saved);
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::Tr(this.lang)
                                .environments()
                                .global_profile_saved()
                                .to_owned(),
                        ));
                        this.reload_global_context(cx);
                    }
                    Err(e) if e.code() == Some(ErrorCode::HostChangeNeedsConfirm) => {
                        this.active_modal =
                            Some(EnvModal::ConfirmGlobalHostChange { for_profile: true });
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn activate_profile(&mut self, profile_id: Option<String>, cx: &mut Context<Self>) {
        let activating = profile_id.is_some();
        let task = spawn_blocking_into(
            cx,
            move |state| global_profile_activate_impl(state, profile_id, false),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.status_msg = Some((
                            Tone::Success,
                            if activating {
                                crate::ui::Tr(this.lang)
                                    .environments()
                                    .global_profile_activated()
                            } else {
                                crate::ui::Tr(this.lang)
                                    .environments()
                                    .global_profile_deactivated()
                            }
                            .to_owned(),
                        ));
                        this.reload_global_context(cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn delete_profile(&mut self, id: String, cx: &mut Context<Self>) {
        let task = spawn_blocking_into(
            cx,
            move |state| global_profile_delete_impl(state, id, false),
            |this, res, cx| {
                this.active_modal = None;
                match res {
                    Ok(()) => {
                        this.selected_profile_id = None;
                        this.profile_dirty = false;
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::Tr(this.lang)
                                .environments()
                                .global_profile_deleted()
                                .to_owned(),
                        ));
                        this.reload_global_context(cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn save_app_globals(&mut self, confirm_host_change: bool, cx: &mut Context<Self>) {
        let base_revision = self.app_globals_dto.as_ref().map(|g| g.revision.clone());
        let input = SaveAppGlobalsInput {
            variables: self.app_globals_draft.iter().map(row_to_input).collect(),
            base_revision,
            confirm_host_change,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| app_globals_save_impl(state, input),
            |this, res, cx| {
                match res {
                    Ok(dto) => {
                        this.active_modal = None;
                        this.app_globals_draft =
                            dto.variables.iter().map(EditableVarRow::from).collect();
                        this.app_globals_dto = Some(dto);
                        this.app_globals_dirty = false;
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::Tr(this.lang)
                                .environments()
                                .global_vault_saved()
                                .to_owned(),
                        ));
                        this.refresh_env_analysis(cx);
                    }
                    Err(e) if e.code() == Some(ErrorCode::HostChangeNeedsConfirm) => {
                        this.active_modal =
                            Some(EnvModal::ConfirmGlobalHostChange { for_profile: false });
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    pub fn copy_global_secret_variable(
        &mut self,
        profile_id: Option<String>,
        var_id: String,
        cx: &mut Context<Self>,
    ) {
        let task = spawn_blocking_into(
            cx,
            move |state| {
                app_global_secret_copy_impl(state, profile_id.as_deref(), &var_id, |secret| {
                    clipboard::set_secret_text(secret)
                })
            },
            |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::Tr(this.lang)
                                .environments()
                                .actions_copied_secret_directly_to_clipboard()
                                .to_owned(),
                        ));
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
    }

    /// Saves whichever draft is currently focused (called by `⌘S`).
    pub fn save_active_draft(&mut self, cx: &mut Context<Self>) -> bool {
        match self.resource_tab {
            EnvResourceTab::Environments if self.selected_env_id.is_some() => {
                self.save_env(cx);
                true
            }
            EnvResourceTab::Globals if self.workspace_id.is_some() => {
                self.save_globals(cx);
                true
            }
            EnvResourceTab::GlobalProfiles if self.selected_profile_id.is_some() => {
                self.save_profile(false, cx);
                true
            }
            EnvResourceTab::GlobalVault => {
                self.save_app_globals(false, cx);
                true
            }
            _ => false,
        }
    }

    pub fn handle_new_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.resource_tab == EnvResourceTab::GlobalProfiles {
            self.open_create_profile_modal(window, cx);
            return true;
        }
        if self.workspace_id.is_some() {
            self.open_create_env_modal(window, cx);
            return true;
        }
        false
    }

    pub fn handle_duplicate_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        if self.resource_tab == EnvResourceTab::Environments && self.selected_env_id.is_some() {
            self.duplicate_selected_env(cx);
            true
        } else {
            false
        }
    }

    pub fn handle_find_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let target = match self.resource_tab {
            EnvResourceTab::Cookies => &self.cookie_search_input,
            EnvResourceTab::Globals | EnvResourceTab::GlobalVault => &self.var_filter_input,
            _ => &self.env_search_input,
        };
        target.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        cx.notify();
        true
    }

    pub fn handle_rename_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.resource_tab {
            EnvResourceTab::Environments if self.selected_env_id.is_some() => {
                self.env_name_input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
                cx.notify();
                true
            }
            EnvResourceTab::GlobalProfiles if self.selected_profile_id.is_some() => {
                self.profile_name_input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
                cx.notify();
                true
            }
            _ => false,
        }
    }
}
