//! Shell-level GPUI action wiring, root key context, navigation history, zoom scaling,
//! and overlay toggles for [`AppShell`].

use gpui_kit::{App, Context, Div, InteractiveElement as _, KeyContext, Stateful, Window};
use spanbay_desktop::core::app::settings_update;
use spanbay_desktop::core::model::settings::{
    AppearanceSettings, SettingsSection as CoreSettingsSection,
};
use spanbay_desktop::shortcuts::contexts;
use spanbay_desktop::state::{NavModule, ToastKind};

use super::AppShell;
use crate::app::actions::{
    CloseOverlay, CloseTab, CopyAsCurl, CycleChatMode, CycleTranscriptDensity, DuplicateItem,
    FindInView, FocusComposer, FocusUrl, HideWindow, Nav1, Nav2, Nav3, Nav4, Nav5, Nav6, Nav7,
    Nav8, Nav9, NavBack, NavForward, NavUsage, NewItem, NewTab, NewWorkspace, NextTab,
    OpenCommandPalette, OpenSettings, PrevTab, QuitApp, RenameItem, RunPrimary, SaveActive, SaveAs,
    StopActive, ToggleConsole, TogglePalette, ToggleReviewPanel, ToggleShortcutsOverlay,
    ToggleSidebar, ToggleWorkflowModal, ZoomIn, ZoomOut, ZoomReset, current_shortcut_os,
};
use crate::ui::sync_window_scale;
const UI_FONT_MIN: u8 = 10;
const UI_FONT_MAX: u8 = 26;
const MONO_FONT_MIN: u8 = 10;
const MONO_FONT_MAX: u8 = 24;

impl AppShell {
    fn has_non_workflow_overlay(&self, window: &mut Window, cx: &mut App) -> bool {
        self.quit_confirm.is_some()
            || self.state.active_utility.is_some()
            || self.new_workspace_input.is_some()
            || self.workspace_delete.is_some()
            || self.state.palette_open
            || self.state.shortcuts_overlay_open
            || self
                .modules
                .has_open_modal(self.state.active_module, window, cx)
    }

    /// Returns `true` when any shell overlay, modal dialog, or sheet blocks background module shortcuts.
    pub(super) fn has_blocking_overlay(&self, window: &mut Window, cx: &mut App) -> bool {
        self.has_non_workflow_overlay(window, cx) || self.workflow_modal.read(cx).is_open()
    }

    /// Attaches the root `SpanBay` key context (including `os=macos|linux|windows` and the active
    /// module context so module shortcuts work even while shell chrome holds focus) and all
    /// shell-level action listeners onto `root`.
    pub(super) fn attach_shell_shortcuts(
        &self,
        root: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut root_ctx = KeyContext::new_with_defaults(cx.platform_info().os);
        root_ctx.add(contexts::ROOT);
        root_ctx.add(self.state.active_module.key_context());

        root.key_context(root_ctx)
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &TogglePalette, window, cx| {
                this.toggle_palette(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_command_palette(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcutsOverlay, window, cx| {
                this.toggle_shortcuts_overlay(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.toggle_settings(cx);
            }))
            .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
                this.handle_close_overlay(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewWorkspace, window, cx| {
                this.open_new_workspace_modal(window, cx);
            }))
            .on_action(cx.listener(|_, _: &HideWindow, _, cx| cx.hide()))
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                this.request_quit_with_window(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.adjust_zoom(1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.adjust_zoom(-1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| {
                this.reset_zoom(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NavBack, _, cx| {
                this.navigate_back(cx);
            }))
            .on_action(cx.listener(|this, _: &NavForward, _, cx| {
                this.navigate_forward(cx);
            }))
            // Sidebar order 1..=9 + optional Usage (#10)
            .on_action(cx.listener(|this, _: &Nav1, _, cx| this.navigate(NavModule::Requests, cx)))
            .on_action(cx.listener(|this, _: &Nav2, _, cx| this.navigate(NavModule::Mock, cx)))
            .on_action(cx.listener(|this, _: &Nav3, _, cx| this.navigate(NavModule::Flows, cx)))
            .on_action(cx.listener(|this, _: &Nav4, _, cx| this.navigate(NavModule::History, cx)))
            .on_action(
                cx.listener(|this, _: &Nav5, _, cx| this.navigate(NavModule::Environments, cx)),
            )
            .on_action(cx.listener(|this, _: &Nav6, _, cx| this.navigate(NavModule::Chat, cx)))
            .on_action(cx.listener(|this, _: &Nav7, _, cx| this.navigate(NavModule::Runs, cx)))
            .on_action(cx.listener(|this, _: &Nav8, _, cx| this.navigate(NavModule::Providers, cx)))
            .on_action(cx.listener(|this, _: &Nav9, _, cx| this.navigate(NavModule::Gateway, cx)))
            .on_action(cx.listener(|this, _: &NavUsage, _, cx| this.navigate(NavModule::Usage, cx)))
            // Common edit & run verbs (propagate when the active module does not handle them)
            .on_action(cx.listener(|this, _: &NewItem, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this
                    .modules
                    .dispatch_new_item(this.state.active_module, w, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &SaveActive, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this.modules.dispatch_save(this.state.active_module, w, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &FindInView, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this.modules.dispatch_find(this.state.active_module, w, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &DuplicateItem, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this
                    .modules
                    .dispatch_duplicate(this.state.active_module, w, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &RenameItem, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this
                    .modules
                    .dispatch_rename(this.state.active_module, w, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &RunPrimary, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this
                    .modules
                    .dispatch_run_primary(this.state.active_module, w, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &StopActive, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this.modules.dispatch_stop(this.state.active_module, cx) {
                    cx.propagate();
                }
            }))
            // Requests & Chat tab/session cycling
            .on_action(cx.listener(|this, _: &NextTab, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this
                    .modules
                    .dispatch_cycle_tab(this.state.active_module, 1, w, cx)
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &PrevTab, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if !this
                    .modules
                    .dispatch_cycle_tab(this.state.active_module, -1, w, cx)
                {
                    cx.propagate();
                }
            }))
            // Requests workbench scoped actions
            .on_action(cx.listener(|this, _: &FocusUrl, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module != NavModule::Requests
                    || !this
                        .modules
                        .requests
                        .as_ref()
                        .is_some_and(|v| v.update(cx, |r, cx| r.handle_focus_url_shortcut(w, cx)))
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleConsole, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module != NavModule::Requests
                    || !this
                        .modules
                        .requests
                        .as_ref()
                        .is_some_and(|v| v.update(cx, |r, cx| r.handle_toggle_console(cx)))
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &NewTab, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module != NavModule::Requests
                    || !this
                        .modules
                        .requests
                        .as_ref()
                        .is_some_and(|v| v.update(cx, |r, cx| r.handle_new_tab_shortcut(w, cx)))
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module != NavModule::Requests
                    || !this
                        .modules
                        .requests
                        .as_ref()
                        .is_some_and(|v| v.update(cx, |r, cx| r.handle_close_tab_shortcut(w, cx)))
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &CopyAsCurl, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module == NavModule::Requests
                    && let Some(msg) = this
                        .modules
                        .requests
                        .as_ref()
                        .and_then(|v| v.update(cx, |r, cx| r.handle_copy_curl_shortcut(cx)))
                {
                    this.push_toast_auto(ToastKind::Success, msg, None, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &SaveAs, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module != NavModule::Requests
                    || !this
                        .modules
                        .requests
                        .as_ref()
                        .is_some_and(|v| v.update(cx, |r, cx| r.handle_save_as_shortcut(w, cx)))
                {
                    cx.propagate();
                }
            }))
            // Chat module actions (fallback when shell chrome holds focus outside ChatView)
            .on_action(cx.listener(|this, _: &FocusComposer, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module == NavModule::Chat
                    && let Some(v) = &this.modules.chat
                {
                    v.update(cx, |c, cx| c.handle_focus_composer_shortcut(w, cx));
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &CycleChatMode, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module == NavModule::Chat
                    && let Some(v) = &this.modules.chat
                {
                    v.update(cx, |c, cx| c.cycle_chat_mode(cx));
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleReviewPanel, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module == NavModule::Chat
                    && let Some(v) = &this.modules.chat
                {
                    v.update(cx, |c, cx| c.toggle_review(cx));
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &CycleTranscriptDensity, w, cx| {
                if this.has_blocking_overlay(w, cx) {
                    return;
                }
                if this.state.active_module == NavModule::Chat
                    && let Some(v) = &this.modules.chat
                {
                    v.update(cx, |c, cx| c.cycle_density(cx));
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleWorkflowModal, w, cx| {
                // Allow closing an already-open workflow modal unless another overlay sits above it.
                if this.has_non_workflow_overlay(w, cx) {
                    return;
                }
                this.handle_toggle_workflow_modal(cx);
            }))
    }

    /// Toggles Settings (`⌘,` / `Ctrl+,`), returning to the previous module on the second press.
    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        let target = self.state.toggle_settings();
        self.after_module_change(target, cx);
    }

    /// Leaves Settings back to the previously visited non-settings module.
    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        if self.state.active_module == NavModule::Settings {
            self.state.leave_settings();
            let target = self.state.active_module;
            self.after_module_change(target, cx);
        }
    }

    /// Steps backward in module navigation history (`⌘[` on macOS / `Alt+Left` on Linux).
    pub fn navigate_back(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.state.navigate_back() {
            self.after_module_change(target, cx);
        }
    }

    /// Steps forward in module navigation history (`⌘]` on macOS / `Alt+Right` on Linux).
    pub fn navigate_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.state.navigate_forward() {
            self.after_module_change(target, cx);
        }
    }

    fn after_module_change(&mut self, target: NavModule, cx: &mut Context<Self>) {
        self.close_inactive_module_popovers(target, cx);
        self.modules.on_enter_module(target, cx);
        self.refresh_running_work(cx);
        self.new_workspace_input = None;
        self.new_workspace_sub = None;
        self.persist_local(cx);
        cx.notify();
    }

    /// Toggles the `⌘/` keyboard shortcuts cheatsheet overlay (`ShortcutsOverlay ModalOverlay`).
    pub fn toggle_shortcuts_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.shortcuts_overlay_open = !self.state.shortcuts_overlay_open;
        if self.state.shortcuts_overlay_open {
            self.close_module_popovers(cx);
            self.state.palette_open = false;
            let active_module = self.state.active_module;
            let overrides = self.state.settings.shortcuts.overrides.clone();
            let os = current_shortcut_os(cx);
            self.shortcuts_overlay.update(cx, |view, cx| {
                view.open(active_module, overrides, os, window, cx);
            });
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Adjusts UI and monospace font sizes by `delta` within the `AppearanceSettings` bounds.
    pub fn adjust_zoom(&mut self, delta: i8, window: &mut Window, cx: &mut Context<Self>) {
        let cur_ui = self.state.settings.appearance.ui_font_size;
        let cur_mono = self.state.settings.appearance.mono_font_size;
        let next_ui = cur_ui
            .saturating_add_signed(delta)
            .clamp(UI_FONT_MIN, UI_FONT_MAX);
        let next_mono = cur_mono
            .saturating_add_signed(delta)
            .clamp(MONO_FONT_MIN, MONO_FONT_MAX);
        if next_ui == cur_ui && next_mono == cur_mono {
            return;
        }
        self.apply_zoom_sizes(next_ui, next_mono, window, cx);
    }

    /// Resets UI and monospace font sizes back to `AppearanceSettings::default()`.
    pub fn reset_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = AppearanceSettings::default();
        self.apply_zoom_sizes(defaults.ui_font_size, defaults.mono_font_size, window, cx);
    }

    fn apply_zoom_sizes(
        &mut self,
        ui_font_size: u8,
        mono_font_size: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.settings.appearance.ui_font_size = ui_font_size;
        self.state.settings.appearance.mono_font_size = mono_font_size;
        sync_window_scale(&self.state.settings.appearance, window);
        self.reapply_theme(cx);
        let patch = serde_json::json!({
            "ui_font_size": ui_font_size,
            "mono_font_size": mono_font_size,
        });
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, CoreSettingsSection::Appearance, &patch),
            move |this, res, cx| {
                if let Ok(settings) = res
                    && this.state.settings.appearance.ui_font_size == ui_font_size
                    && this.state.settings.appearance.mono_font_size == mono_font_size
                {
                    this.state.settings = settings;
                    this.reapply_theme(cx);
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// `⇧⌘A` inside `Chat`: toggles the active chat's 90% Workflow Monitor modal.
    pub fn handle_toggle_workflow_modal(&mut self, cx: &mut Context<Self>) {
        if self.workflow_modal.read(cx).is_open() {
            self.workflow_modal.update(cx, |m, cx| m.close(cx));
            cx.notify();
            return;
        }
        if self.state.active_module == NavModule::Chat
            && let Some((sid, title)) = self.modules.active_chat_board_session(cx)
        {
            self.open_board_modal(sid, title, cx);
            return;
        }
        cx.propagate();
    }
}
