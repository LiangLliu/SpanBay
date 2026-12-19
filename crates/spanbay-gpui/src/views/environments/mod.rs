//! Complete Environments & Global Context module (`NavModule::Environments`).
//!
//! Unifies App-Global context (Global Profiles & Global Vault) alongside workspace resources:
//! - **Global Profiles**: single-active outbound proxy / NO_PROXY / CA / API-TLS + variable overrides
//! - **Global Vault**: app-wide `{{global.KEY}}` variables & secrets with static reference counts
//! - **Workspace Environments**: color tags, env-level proxy override, inline & Bulk `.env` editing,
//!   machine-local overrides, resolved precedence, diff, guards, and declared hosts
//! - **Workspace Globals, Cookies, TLS Certificates**.

pub mod actions;
pub mod actions_resources;
pub mod bulk_dotenv;
pub mod global_context;
pub mod global_panels;
pub mod modals;
pub mod modals_resources;
pub mod sidebar;
pub mod state;
pub mod tab_analysis;
pub mod tab_certs;
pub mod tab_compare;
pub mod tab_cookies;
pub mod tab_vars;
pub mod unsaved_guard;
pub mod var_row;

use std::cell::Cell;
use std::collections::HashSet;

use gpui_kit::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};
use spanbay_desktop::core::app::settings_get;
use spanbay_desktop::core::model::{EnvColor, ProfileProxyMode};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::i18n::resolve_language;

use crate::bridge::runtime;
use crate::ui::{
    InputEvent, InputState, Tone, UiIcon, alert_banner, btn_icon, btn_primary, btn_secondary,
    dismissible_banner, empty_state_with_actions, h_resizable, h_row, icon_xs, no_workspace_state,
    palette, resizable_panel, subtab_strip, tab_bar_underline, tab_item, text_input, to_hsla,
    toolbar_strip, v_col,
};
use crate::views::load_state::load_error_panel;

pub use state::EnvironmentsView;
use state::{EnvDetailTab, EnvModal, EnvResourceTab, VarEditTarget};

impl EnvironmentsView {
    pub fn new(workspace_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = resolve_language(settings_get(runtime(cx).state()).general.language);
        let e_tr = crate::ui::tr(cx).environments();
        let sh = crate::ui::tr(cx).shared();
        let mk_in = |ph: &'static str, w: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(w, cx).placeholder(ph))
        };
        let env_search_input = mk_in(e_tr.ph_filter_env(), window, cx);
        let new_env_name_input = mk_in(e_tr.ph_new_env_name(), window, cx);
        let env_name_input = mk_in(e_tr.ph_env_name(), window, cx);
        let env_proxy_input = mk_in(e_tr.ph_proxy_or_direct(), window, cx);
        let new_profile_name_input = mk_in(e_tr.ph_new_profile_name(), window, cx);
        let profile_name_input = mk_in(e_tr.ph_profile_name(), window, cx);
        let profile_proxy_input = mk_in("http://127.0.0.1:7890", window, cx);
        let profile_no_proxy_input = mk_in("localhost, 127.0.0.1, *.local", window, cx);
        let profile_ca_input = mk_in("/path/to/corp-ca.pem", window, cx);
        let var_filter_input = mk_in(e_tr.ph_filter_vars(), window, cx);
        let new_var_key = mk_in(e_tr.ph_var_key_example(), window, cx);
        let new_var_val = mk_in(e_tr.ph_var_value_secret(), window, cx);
        let new_var_note = mk_in(e_tr.ph_note_optional(), window, cx);
        let edit_var_key = mk_in(sh.key(), window, cx);
        let edit_var_val = mk_in(sh.value(), window, cx);
        let edit_var_local = mk_in(e_tr.vars_local_override_ph(), window, cx);
        let edit_var_note = mk_in(e_tr.ph_note(), window, cx);
        let inline_key_input = mk_in(sh.key(), window, cx);
        let inline_val_input = mk_in(sh.value(), window, cx);
        let inline_local_input = mk_in(e_tr.vars_local_override_ph(), window, cx);
        let inline_note_input = mk_in(e_tr.ph_note(), window, cx);
        let dotenv_editor =
            crate::ui::new_code_editor_state(crate::ui::CodeLanguage::Bash, window, cx);
        dotenv_editor.update(cx, |ed, cx| {
            ed.set_placeholder("KEY=VALUE\nAPI_BASE=https://api.example.com", window, cx);
        });
        let host_input = mk_in(e_tr.ph_host_example(), window, cx);
        let import_editor =
            crate::ui::new_code_editor_state(crate::ui::CodeLanguage::Json, window, cx);
        import_editor.update(cx, |ed, cx| {
            ed.set_placeholder(e_tr.ph_paste_postman_json(), window, cx);
        });
        let cookie_search_input = mk_in(e_tr.ph_filter_cookies(), window, cx);
        let cookie_edit_val = mk_in(e_tr.ph_cookie_value(), window, cx);
        let ck_domain_input = mk_in("api.example.com", window, cx);
        let ck_name_input = mk_in("session_id", window, cx);
        let ck_value_input = mk_in(sh.value(), window, cx);
        let ck_path_input = mk_in("/", window, cx);
        let cert_host_input = mk_in(e_tr.ph_cert_host_pattern(), window, cx);
        let cert_path_input = mk_in("/path/to/cert.pem", window, cx);
        let cert_key_input = mk_in("/path/to/key.pem", window, cx);
        let cert_pass_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(e_tr.ph_passphrase())
                .masked(true)
        });

        let mut subs = Vec::new();
        for inp in [&env_name_input, &env_proxy_input] {
            subs.push(cx.subscribe(inp, |this, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) && !this.syncing {
                    this.on_env_input_changed(&inp, cx);
                }
            }));
        }
        for inp in [
            &profile_name_input,
            &profile_proxy_input,
            &profile_no_proxy_input,
            &profile_ca_input,
        ] {
            subs.push(cx.subscribe(inp, |this, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) && !this.syncing {
                    this.on_profile_input_changed(&inp, cx);
                }
            }));
        }
        subs.push(
            cx.subscribe(&dotenv_editor, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.schedule_dotenv_preview(cx);
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&env_search_input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&var_filter_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.vars_page = 0;
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&cookie_search_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.cookies_page = 0;
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&new_env_name_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && matches!(this.active_modal, Some(EnvModal::CreateEnv))
                {
                    this.create_env_from_modal(cx);
                }
            }),
        );
        subs.push(
            cx.subscribe(&new_profile_name_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && matches!(this.active_modal, Some(EnvModal::CreateProfile))
                {
                    this.create_profile_from_modal(cx);
                }
            }),
        );

        let mut view = Self {
            workspace_id: workspace_id.clone(),
            lang,
            resource_tab: EnvResourceTab::Environments,
            detail_tab: EnvDetailTab::Variables,
            global_profiles: Vec::new(),
            selected_profile_id: None,
            profile_draft_name: String::new(),
            profile_draft_color: EnvColor::Blue,
            profile_draft_active: false,
            profile_draft_proxy_mode: ProfileProxyMode::Inherit,
            profile_draft_proxy_url: String::new(),
            profile_draft_no_proxy: String::new(),
            profile_draft_ca_bundle: String::new(),
            profile_draft_verify_tls: None,
            profile_draft_vars: Vec::new(),
            profile_draft_revision: None,
            profile_dirty: false,
            app_globals_dto: None,
            app_globals_draft: Vec::new(),
            app_globals_dirty: false,
            environments: Vec::new(),
            active_env_id: None,
            pending_active_env: Cell::new(None),
            selected_env_id: None,
            env_draft_name: String::new(),
            env_draft_color: EnvColor::Slate,
            env_draft_proxy_url: String::new(),
            env_draft_vars: Vec::new(),
            env_draft_confirm: false,
            env_draft_confirm_safe: false,
            env_draft_hosts: Vec::new(),
            env_draft_revision: None,
            env_dirty: false,
            env_undo: None,
            env_undo_timer: None,
            pending_transition: None,
            resolved_vars: Vec::new(),
            unresolved_vars: Vec::new(),
            declared_hosts: Vec::new(),
            compare_target_id: None,
            compare_include_globals: false,
            compare_rows: Vec::new(),
            globals_dto: None,
            globals_draft: Vec::new(),
            globals_dirty: false,
            inline_edit_row: None,
            inline_key_input,
            inline_val_input,
            inline_local_input,
            inline_note_input,
            dotenv_mode: false,
            dotenv_target: None,
            dotenv_editor,
            dotenv_secret_keys: HashSet::new(),
            cookies: Vec::new(),
            selected_cookie_id: None,
            deleted_cookies_undo: None,
            cookies_page: 0,
            vars_page: 0,
            certificates: Vec::new(),
            env_search_input,
            new_env_name_input,
            env_name_input,
            env_proxy_input,
            new_profile_name_input,
            profile_name_input,
            profile_proxy_input,
            profile_no_proxy_input,
            profile_ca_input,
            var_filter_input,
            new_var_key,
            new_var_val,
            new_var_note,
            new_var_secret: false,
            edit_var_key,
            edit_var_val,
            edit_var_local,
            edit_var_note,
            host_input,
            import_editor,
            cookie_search_input,
            cookie_edit_val,
            ck_domain_input,
            ck_name_input,
            ck_value_input,
            ck_path_input,
            cert_host_input,
            cert_path_input,
            cert_key_input,
            cert_pass_input,
            active_modal: None,
            status_msg: None,
            load: Default::default(),
            pending_sync: false,
            syncing: false,
            dotenv_preview: None,
            dotenv_generation: 0,
            dotenv_timer: None,
            dotenv_task: None,
            envs_task: None,
            analysis_task: None,
            globals_task: None,
            cookies_task: None,
            certs_task: None,
            global_ctx_task: None,
            _subscriptions: subs,
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        view.reload_global_context(cx);
        if let Some(ws) = workspace_id {
            view.reload_all(ws, cx);
        }
        view
    }

    pub fn set_workspace(&mut self, workspace_id: Option<String>, cx: &mut Context<Self>) {
        if self.workspace_id == workspace_id {
            return;
        }
        self.reset_workspace_state(workspace_id.clone());
        if let Some(ws) = workspace_id {
            self.reload_all(ws, cx);
        }
        cx.notify();
    }

    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.reload_global_context(cx);
        if let Some(ws) = self.workspace_id.clone() {
            self.reload_all(ws, cx);
        }
    }

    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(modal) = self.active_modal.take() {
            if matches!(
                modal,
                EnvModal::ConfirmGlobalHostChange { .. } | EnvModal::UnsavedGuard { .. }
            ) {
                self.pending_transition = None;
            }
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn open_resource_tab(&mut self, tab: EnvResourceTab, cx: &mut Context<Self>) {
        self.resource_tab = tab;
        self.vars_page = 0;
        self.cookies_page = 0;
        self.inline_edit_row = None;
        self.dotenv_mode = false;
        match tab {
            EnvResourceTab::GlobalProfiles | EnvResourceTab::GlobalVault => {
                self.reload_global_context(cx);
            }
            _ => {
                if let Some(ws) = self.workspace_id.clone() {
                    match tab {
                        EnvResourceTab::Globals => self.reload_globals(ws, cx),
                        EnvResourceTab::Cookies => self.reload_cookies(ws, cx),
                        EnvResourceTab::Certificates => self.reload_certificates(ws, cx),
                        EnvResourceTab::Environments => self.refresh_env_analysis(cx),
                        EnvResourceTab::GlobalProfiles | EnvResourceTab::GlobalVault => {}
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn set_active_environment(&mut self, env_id: Option<String>, cx: &mut Context<Self>) {
        if self.active_env_id != env_id {
            self.active_env_id = env_id;
            cx.notify();
        }
    }

    #[must_use]
    pub fn take_pending_active_env(&self) -> Option<Option<String>> {
        self.pending_active_env.take()
    }
}

impl Render for EnvironmentsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.lang = crate::ui::active_language(cx);
        if self.pending_sync {
            self.sync_inputs(window, cx);
        }
        let p = palette(cx);
        let left = sidebar::render_env_sidebar(self, cx);

        let mut banners = v_col().w_full().gap(px(6.0));
        if let Some((_, deleted_name)) = &self.env_undo {
            banners = banners.child(
                div().px(px(12.0)).pt(px(8.0)).child(alert_banner(
                    Tone::Warning,
                    crate::ui::tr(cx)
                        .environments()
                        .environments_deleted_environment_undo_available_for(deleted_name),
                    Some(
                        btn_secondary(
                            "env-undo-del",
                            Tr(self.lang).environments().environments_undo(),
                        )
                        .icon(icon_xs(UiIcon::RotateCcw))
                        .on_click(cx.listener(|this, _, _, cx| this.undo_delete_env(cx)))
                        .into_any_element(),
                    ),
                    cx,
                )),
            );
        }
        if let Some((tone, msg)) = &self.status_msg {
            banners = banners.child(div().px(px(12.0)).pt(px(8.0)).child(dismissible_banner(
                "env-banner-close",
                *tone,
                msg.clone(),
                cx.listener(|this, _, _, cx| {
                    this.status_msg = None;
                    cx.notify();
                }),
                cx,
            )));
        }

        let main_body = match self.resource_tab {
            EnvResourceTab::GlobalProfiles => {
                global_context::render_global_profiles_panel(self, cx)
            }
            EnvResourceTab::GlobalVault => global_context::render_global_vault_panel(self, cx),
            // shortcut: a per-frame handle only anchors the dispatch; store one if Environments needs focus.
            _ if self.workspace_id.is_none() => {
                no_workspace_state(&cx.focus_handle(), cx).into_any_element()
            }
            EnvResourceTab::Environments => self.render_environment_detail(cx),
            EnvResourceTab::Globals => {
                tab_vars::render_variables_panel(self, VarEditTarget::WorkspaceGlobals, cx)
            }
            EnvResourceTab::Cookies => tab_cookies::render_cookies_tab(self, cx),
            EnvResourceTab::Certificates => tab_certs::render_certs_tab(self, cx),
        };

        let right = v_col()
            .size_full()
            .min_h_0()
            .child(banners)
            .child(div().flex_1().min_h_0().w_full().child(main_body));

        let mut root = div().relative().size_full().bg(to_hsla(p.surface)).child(
            h_resizable("env-split")
                .child(
                    resizable_panel()
                        .size(px(254.0))
                        .size_range(px(210.0)..px(360.0))
                        .child(left),
                )
                .child(resizable_panel().child(right)),
        );

        if let Some(modal) = modals::render_modal(self, window, cx) {
            root = root.child(modal);
        }
        root
    }
}

impl EnvironmentsView {
    fn render_environment_detail(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let ev = Tr(self.lang).environments();
        let common = Tr(self.lang).common();
        let right = if let Some(env_id) = self.selected_env_id.clone() {
            let env_name = self.env_draft_name.clone();
            let env_id_exp = env_id.clone();
            let env_name_exp = env_name.clone();
            let env_id_act = env_id.clone();
            let is_active_env = self.active_env_id.as_deref() == Some(env_id.as_str());

            let header = toolbar_strip(cx)
                .justify_between()
                .child(
                    h_row()
                        .gap(px(8.0))
                        .child(div().w(px(220.0)).child(text_input(&self.env_name_input)))
                        .child(global_context::render_color_picker(
                            "env-color",
                            self.env_draft_color,
                            cx,
                            |this, color| {
                                this.env_draft_color = color;
                                this.env_dirty = true;
                            },
                        )),
                )
                .child(
                    h_row()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(if is_active_env {
                            btn_secondary("env-active-btn", ev.environments_active()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.activate_env(None, cx);
                                }),
                            )
                        } else {
                            btn_secondary("env-active-btn", ev.environments_set_active()).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.activate_env(Some(env_id_act.clone()), cx);
                                }),
                            )
                        })
                        .child(if self.env_dirty {
                            btn_primary("env-save-btn", common.save())
                                .icon(icon_xs(UiIcon::Check))
                                .on_click(cx.listener(|this, _, _, cx| this.save_env(cx)))
                        } else {
                            btn_secondary("env-save-btn", common.save_saved())
                                .on_click(cx.listener(|this, _, _, cx| this.save_env(cx)))
                        })
                        .child(
                            btn_icon("env-dup-btn", UiIcon::Copy)
                                .tooltip(ev.environments_duplicate_environment())
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.duplicate_selected_env(cx)),
                                ),
                        )
                        .child(
                            btn_icon("env-exp-btn", UiIcon::Download)
                                .tooltip(ev.environments_export_environment_json())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.active_modal = Some(EnvModal::ExportEnv {
                                        id: env_id_exp.clone(),
                                        name: env_name_exp.clone(),
                                        include_secrets: false,
                                        ack_secrets: false,
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            btn_icon("env-del-btn", UiIcon::Trash)
                                .tooltip(ev.environments_delete_environment())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_env(env_id.clone(), env_name.clone(), cx);
                                })),
                        ),
                );

            let mut dtabs = tab_bar_underline("env-detail-tabs")
                .selected_index(self.detail_tab.index())
                .on_click(cx.listener(|this, idx: &usize, _, cx| {
                    this.detail_tab = EnvDetailTab::from_index(*idx);
                    if this.detail_tab != EnvDetailTab::Variables {
                        this.refresh_env_analysis(cx);
                    }
                    cx.notify();
                }));
            for t in EnvDetailTab::ALL {
                let lbl = if t == EnvDetailTab::Resolved && !self.unresolved_vars.is_empty() {
                    SharedString::from(format!(
                        "{} ({})",
                        t.label(self.lang),
                        self.unresolved_vars.len()
                    ))
                } else {
                    SharedString::from(t.label(self.lang))
                };
                dtabs = dtabs.child(tab_item(lbl));
            }

            let detail_body = match self.detail_tab {
                EnvDetailTab::Variables => {
                    tab_vars::render_variables_panel(self, VarEditTarget::WorkspaceEnv, cx)
                }
                EnvDetailTab::Resolved => tab_analysis::render_resolved_tab(self, cx),
                EnvDetailTab::Compare => tab_analysis::render_compare_tab(self, cx),
                EnvDetailTab::Protection => tab_analysis::render_protection_tab(self, cx),
            };

            v_col()
                .size_full()
                .min_h_0()
                .child(header)
                .child(subtab_strip(dtabs, None, cx))
                .child(div().flex_1().min_h_0().w_full().child(detail_body))
        } else if let Some(err) = self.load.first_load_error() {
            v_col().size_full().child(load_error_panel(
                "env-load-error",
                ev.load_failed(),
                err,
                cx.listener(|this, _, _, cx| {
                    if let Some(ws) = this.workspace_id.clone() {
                        this.reload_environments(ws, cx);
                    }
                }),
                cx,
            ))
        } else if !self.load.is_loaded() {
            v_col().size_full()
        } else {
            v_col().size_full().child(empty_state_with_actions(
                UiIcon::Layers,
                ev.environments_no_environment_selected(),
                ev.environments_create_environments_to_isolate_base(),
                Some(
                    btn_primary("env-empty-new", ev.environments_new_environment())
                        .icon(icon_xs(UiIcon::Plus))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_create_env_modal(window, cx);
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
        };

        right.into_any_element()
    }
}
