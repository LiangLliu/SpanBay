//! Shell actions for theme/language toggling, global outbound proxy control, and New Workspace
//! modal creation.

use gpui_kit::{AppContext as _, Context, Focusable as _, Window};
use spanbay_desktop::core::app::{
    network_proxy_test, settings_update, workspace_create, workspace_touch,
};
use spanbay_desktop::core::model::settings::{
    Language, SettingsSection as CoreSettingsSection, Theme as SettingsTheme,
};
use spanbay_desktop::core::proxy_url;
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::state::{NavModule, SettingsSection, ToastKind};
use spanbay_desktop::theme::ThemePreferences;

use super::AppShell;
use super::module_host::ModuleHost;
use crate::ui::{
    InputEvent, InputState, WindowExt as _, apply_language, palette as active_palette, tr,
};
use crate::views::gateway::GatewayTab;
use crate::views::settings::catalog::CatalogTab;

impl ModuleHost {
    /// Polls settings view for theme-preference, back-button, or sync-import reload signals.
    pub fn poll_settings_signals<V: 'static>(
        &self,
        cx: &Context<V>,
    ) -> (Option<ThemePreferences>, bool, bool) {
        let Some(v) = &self.settings else {
            return (None, false, false);
        };
        let s = v.read(cx);
        (
            s.take_pending_theme_prefs(),
            s.take_pending_back(),
            s.take_pending_sync_imported(),
        )
    }

    pub fn refresh_after_sync_import<V: 'static>(&mut self, cx: &mut Context<V>) {
        self.refresh_after_context_change(true, true, cx);
        if let Some(v) = &self.mock {
            v.update(cx, |m, cx| m.refresh_catalog(cx));
        }
        if let Some(v) = &self.chat {
            v.update(cx, |c, cx| c.refresh_catalog(cx));
        }
    }
    pub fn refresh_after_context_change<V: 'static>(
        &mut self,
        envs_changed: bool,
        global_changed: bool,
        cx: &mut Context<V>,
    ) {
        if let Some(v) = &self.environments {
            v.update(cx, |e, cx| {
                if envs_changed {
                    e.refresh_catalog(cx);
                }
                if global_changed {
                    e.reload_global_context(cx);
                }
            });
        }
        if let Some(v) = &self.requests {
            v.update(cx, |r, cx| r.refresh_catalog(cx));
        }
        if let Some(v) = &self.flows {
            v.update(cx, |f, cx| f.refresh_catalog(cx));
        }
        if global_changed {
            if let Some(v) = &self.providers {
                v.update(cx, |p, cx| p.reload_all(cx));
            }
            if let Some(v) = &self.settings {
                v.update(cx, |s, cx| s.refresh_agent_mcp(cx));
            }
        }
    }
}

impl AppShell {
    pub fn open_gateway_tab(
        &mut self,
        tab: GatewayTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(NavModule::Gateway, cx);
        let gw = self.modules.ensure_gateway(window, cx);
        gw.update(cx, |g, cx| g.set_tab(tab, cx));
    }

    pub fn open_settings_catalog(
        &mut self,
        tab: CatalogTab,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_inactive_module_popovers(NavModule::Settings, cx);
        self.state.active_settings_section = SettingsSection::Catalog;
        let prefs = self.state.theme_prefs();
        if let Some(settings) = &self.modules.settings {
            settings.update(cx, |s, cx| s.open_catalog_target(tab, query, window, cx));
        } else {
            let settings =
                self.modules
                    .ensure_settings(SettingsSection::Catalog, prefs, window, cx);
            settings.update(cx, |s, cx| s.open_catalog_target(tab, query, window, cx));
        }
        self.state.navigate(NavModule::Settings);
        self.persist_local(cx);
        cx.notify();
    }

    pub fn switch_workspace(&mut self, id: String, cx: &mut Context<Self>) {
        let remembered_env = self.local_ui.active_environment_for(&id);
        self.state.active_workspace_id = Some(id.clone());
        self.state.active_environment_id = remembered_env.clone();
        self.modules.set_workspace(Some(id.clone()), cx);
        self.modules.set_active_environment(remembered_env, cx);
        self.new_workspace_input = None;
        self.new_workspace_sub = None;
        self.refresh_running_work(cx);
        self.persist_local(cx);
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| workspace_touch(state, id),
            |_, _, _| {},
        );
        cx.notify();
    }
    pub fn toggle_theme_mode(&mut self, cx: &mut Context<Self>) {
        let next = if active_palette(cx).is_dark {
            SettingsTheme::Light
        } else {
            SettingsTheme::Dark
        };
        self.set_theme_mode(next, cx);
    }

    pub fn set_theme_mode(&mut self, next: SettingsTheme, cx: &mut Context<Self>) {
        let patch = serde_json::json!({
            "theme": match next {
                SettingsTheme::Light => "light",
                SettingsTheme::Dark => "dark",
                SettingsTheme::System => "system",
            }
        });
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, CoreSettingsSection::Appearance, &patch),
            |this, res, cx| match res {
                Ok(settings) => {
                    this.state.settings = settings;
                    this.reapply_theme(cx);
                    cx.refresh_windows();
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
    }

    pub fn toggle_language(&mut self, cx: &mut Context<Self>) {
        let next = match self.language() {
            Language::ZhCn => "en",
            Language::En => "zh-CN",
        };
        let patch = serde_json::json!({ "language": next });
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, CoreSettingsSection::General, &patch),
            |this, res, cx| match res {
                Ok(settings) => {
                    apply_language(resolve_language(settings.general.language), cx);
                    this.state.settings = settings;
                    cx.refresh_windows();
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
    }

    /// Opens the full-window New Workspace modal dialog and focuses its name field.
    pub fn open_new_workspace_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_workspace_name_modal(None, window, cx);
    }

    /// Opens the same dialog to rename workspace `id`, prefilled with its current name.
    pub fn open_rename_workspace_modal(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_workspace_name_modal(Some(id), window, cx);
    }

    fn open_workspace_name_modal(
        &mut self,
        rename: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_module_popovers(cx);
        self.state.palette_open = false;
        self.state.active_utility = None;
        let current = rename.as_deref().and_then(|id| {
            self.state
                .workspaces
                .iter()
                .find(|w| w.id.as_str() == id)
                .map(|w| w.name.clone())
        });
        let placeholder = tr(cx).shell().workspace_new_placeholder();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |s, cx| {
            if let Some(name) = current {
                s.set_value(name, window, cx);
                s.select_all(window, cx);
            }
            s.focus_handle(cx).focus(window, cx);
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, _, ev: &InputEvent, _window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    this.submit_create_workspace(cx);
                }
                _ => {}
            },
        );
        self.new_workspace_input = Some(input);
        self.new_workspace_sub = Some(sub);
        self.workspace_rename_id = rename;
        cx.notify();
    }

    pub fn cancel_create_workspace(&mut self, cx: &mut Context<Self>) {
        if self.new_workspace_input.take().is_some() || self.new_workspace_sub.take().is_some() {
            cx.notify();
        }
    }

    pub fn submit_create_workspace(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(input) = &self.new_workspace_input else {
            return false;
        };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return false;
        }
        self.new_workspace_input = None;
        self.new_workspace_sub = None;
        if let Some(id) = self.workspace_rename_id.take() {
            self.submit_rename_workspace(id, name, cx);
            cx.notify();
            return true;
        }
        let id = format!("ws-{}", spanbay_desktop::core::time::now_ms());
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| workspace_create(state, id, name),
            |this, res, cx| match res {
                Ok(ws) => {
                    let ws_id = ws.id.as_str().to_owned();
                    this.state.workspaces.insert(0, ws);
                    this.state.active_workspace_id = Some(ws_id.clone());
                    this.state.active_environment_id = None;
                    this.workspace_counts.insert(ws_id.clone(), (0, 0));
                    this.modules.set_workspace(Some(ws_id), cx);
                    this.modules.set_active_environment(None, cx);
                    this.refresh_running_work(cx);
                    this.persist_local(cx);
                    this.push_toast_auto(
                        ToastKind::Success,
                        tr(cx).shell().workspace_created(),
                        None,
                        cx,
                    );
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
        cx.notify();
        true
    }

    pub fn set_global_proxy_url(&mut self, url: String, cx: &mut Context<Self>) {
        self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
        self.proxy_testing = false;
        self.proxy_test_result = None;
        let sh = tr(cx).shell();
        let label = if url.trim().is_empty() {
            sh.proxy_toast_system()
        } else if url.trim().eq_ignore_ascii_case(proxy_url::DIRECT) {
            sh.proxy_toast_direct()
        } else {
            sh.proxy_toast_custom()
        };
        let patch = serde_json::json!({ "proxy_url": url });
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, CoreSettingsSection::Network, &patch),
            move |this, res, cx| match res {
                Ok(settings) => {
                    this.state.settings = settings;
                    this.push_toast_auto(ToastKind::Success, label.to_owned(), None, cx);
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
    }

    pub fn apply_custom_global_proxy(&mut self, cx: &mut Context<Self>) {
        let raw = self.proxy_url_input.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            self.push_toast_auto(
                ToastKind::Warning,
                tr(cx).shell().proxy_toast_enter_url().to_owned(),
                None,
                cx,
            );
            return;
        }
        self.set_global_proxy_url(raw, cx);
    }

    pub fn test_global_proxy(&mut self, cx: &mut Context<Self>) {
        if self.proxy_testing {
            return;
        }
        let target_url = self
            .global_context
            .as_ref()
            .map(|s| s.effective_proxy.clone())
            .unwrap_or_else(|| self.state.settings.network.proxy_url.clone());
        self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
        let generation = self.proxy_test_gen;
        self.proxy_testing = true;
        self.proxy_test_result = None;
        cx.notify();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { network_proxy_test(&state, &target_url).await },
            move |this, res, cx| {
                if this.proxy_test_gen != generation {
                    return;
                }
                this.proxy_testing = false;
                match res {
                    Ok(dto) => this.proxy_test_result = Some(dto),
                    Err(err) => {
                        this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                    }
                }
                cx.notify();
            },
        );
    }

    /// Opens the 90% board modal of chat `session_id` on top of the active window.
    pub fn open_board_modal(&mut self, session_id: String, title: String, cx: &mut Context<Self>) {
        self.close_module_popovers(cx);
        let approvals = self.state.attention.approvals.clone();
        self.workflow_modal.update(cx, |m, cx| {
            m.approvals = approvals;
            m.open_for_session(session_id, title, cx);
        });
        cx.notify();
    }

    /// Handles `CloseOverlay` (`Esc`) in strict top-to-bottom peel order:
    /// IME is already consumed by `ime_escape_guarded`; here we peel:
    /// 1. `⌘/` shortcuts overlay,
    /// 2. Command Palette (always BEFORE underlying module modals),
    /// 3. Quit confirmation modal,
    /// 4. Workflow Monitor modal,
    /// 5. Active slide-over Sheet,
    /// 6. Shell utility / new-workspace modal,
    /// 7. Active module modal,
    /// 8. Leave Settings back to the previous module.
    pub fn handle_close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .modules
            .chat
            .as_ref()
            .is_some_and(|c| c.update(cx, |v, cx| v.is_composer_composing(window, cx)))
        {
            cx.propagate();
            return;
        }
        if self.state.shortcuts_overlay_open {
            self.state.shortcuts_overlay_open = false;
            self.focus_handle.focus(window, cx);
            cx.notify();
            return;
        }
        if self.state.palette_open {
            self.state.palette_open = false;
            self.focus_handle.focus(window, cx);
            cx.notify();
            return;
        }
        if self.dismiss_quit_confirm(cx) {
            return;
        }
        if self
            .workflow_modal
            .update(cx, |m, cx| m.dismiss_inner_or_close(cx))
        {
            cx.notify();
            return;
        }
        if window.has_active_sheet(cx) {
            window.close_sheet(cx);
            return;
        }
        if self.new_workspace_input.is_some() {
            self.cancel_create_workspace(cx);
            return;
        }
        if self.dismiss_delete_workspace(cx) {
            return;
        }
        if self.state.active_utility.take().is_some() {
            cx.notify();
            return;
        }
        if self
            .modules
            .dismiss_active_modal(self.state.active_module, cx)
        {
            return;
        }
        if self.state.active_module == NavModule::Settings {
            self.leave_settings(cx);
            return;
        }
        cx.propagate();
    }

    /// Broadcasts updated core settings (HTTP defaults, editor Tab width, language) to every
    /// already-mounted module view so changes take effect live without reloading or restarting.
    pub(super) fn sync_mounted_views_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.state.settings.clone();
        if let Some(v) = &self.modules.requests {
            let s = settings.clone();
            v.update(cx, |r, cx| r.sync_settings(s, cx));
        }
        if let Some(v) = &self.modules.flows {
            v.update(cx, |f, cx| f.sync_settings(&settings, cx));
        }
        if let Some(v) = &self.modules.mock {
            v.update(cx, |m, cx| m.sync_settings(&settings, cx));
        }
        if let Some(v) = &self.modules.environments {
            v.update(cx, |e, cx| e.sync_settings(&settings, cx));
        }
        if let Some(v) = &self.modules.history {
            v.update(cx, |h, cx| h.sync_settings(&settings, cx));
        }
    }
}

impl AppShell {
    #[cfg(any(test, feature = "test-support"))]
    pub fn close_overlays(&mut self, cx: &mut Context<Self>) {
        self.state.palette_open = false;
        self.state.shortcuts_overlay_open = false;
        self.state.active_utility = None;
        self.new_workspace_input = None;
        self.new_workspace_sub = None;
        if self.workflow_modal.read(cx).is_open() {
            self.workflow_modal.update(cx, |m, cx| m.close(cx));
        }
        cx.notify();
    }
}
