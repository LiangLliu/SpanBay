//! Cross-platform window close & application quit guard for [`AppShell`].
//!
//! All close/quit entry points across Windows, macOS, and Linux — window close button
//! (`on_window_should_close` and Linux CSD `TitleBar::on_close_window`), `⌘Q` / `Ctrl+Q` /
//! application menu (`QuitApp`), and menu-bar tray Quit (`HostCommand::Quit`) — funnel through
//! [`AppShell::handle_window_close_request`]:
//! - Collects live [`RunningWork`] from core plus unsaved edits across mounted modules.
//! - If idle and clean, flushes active drafts + local UI state and permits closing/quitting.
//! - Otherwise keeps the window open, brings it to front, and displays a localized confirmation
//!   modal (Danger tone when unsaved edits or active runs would be lost; standard confirmation
//!   when only resident local services such as Local Gateway, Mock, or MCP servers are running).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{RunningWork, app_running_work_impl};
use spanbay_desktop::core::logging::{LogLevel, log_line};
use spanbay_desktop::state::ToastKind;

use crate::bridge::runtime;
use crate::ui::{WindowExt as _, tr};
use crate::views::requests::OpenTab;

use super::AppShell;
use super::module_host::ModuleHost;

/// One unsaved edit in a mounted view that does not have automatic draft persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsavedItem {
    Environment(String),
    Globals,
    ContainerSettings(String),
    Flow(String),
    MockServer(String),
    AgentInstructions,
}

/// A workspace switch waiting on the same confirmation as quitting (design §9.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSwitch {
    pub workspace_id: String,
    /// Saved request to open in Requests once the switch has happened.
    pub open_request_id: Option<String>,
}

/// Snapshot of everything currently blocking a silent close/quit or workspace switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuitConfirmState {
    pub unsaved_items: Vec<UnsavedItem>,
    pub running_work: RunningWork,
    pub gateway_port: Option<u16>,
    /// `Some` when the dialog guards a workspace switch instead of quitting.
    pub switch_to: Option<WorkspaceSwitch>,
}

impl QuitConfirmState {
    /// Guards workspace switch `switch` (or a quit, for `None`). Agent instructions are global
    /// settings: switching workspace does not touch them, so they are no blocker of a switch.
    pub(super) fn guarding(mut self, switch: Option<WorkspaceSwitch>) -> Self {
        if switch.is_some() {
            self.unsaved_items
                .retain(|item| !matches!(item, UnsavedItem::AgentInstructions));
        }
        self.switch_to = switch;
        self
    }

    /// Returns `true` if any unsaved document or running task/service needs user confirmation.
    /// A workspace switch only stops workspace-scoped runs; resident services keep running.
    #[must_use]
    pub fn has_blockers(&self) -> bool {
        if self.switch_to.is_some() {
            return !self.unsaved_items.is_empty() || self.has_workspace_runs();
        }
        !self.unsaved_items.is_empty() || self.running_work.any()
    }

    /// Flow and collection runs are stopped by a workspace switch.
    #[must_use]
    pub fn has_workspace_runs(&self) -> bool {
        self.running_work.flow_runs > 0 || self.running_work.collection_runs > 0
    }

    /// Returns `true` if active work (agent/subagent/process/flow/collection/benchmark runs)
    /// would be interrupted on exit.
    #[must_use]
    pub fn has_active_tasks(&self) -> bool {
        self.running_work.agent_runs > 0
            || self.running_work.subagents > 0
            || self.running_work.background_processes > 0
            || self.running_work.flow_runs > 0
            || self.running_work.collection_runs > 0
            || self.running_work.bench_runs > 0
    }

    /// Returns `true` when quitting discards unsaved edits or aborts in-flight work (Danger tone).
    #[must_use]
    pub fn is_destructive(&self) -> bool {
        !self.unsaved_items.is_empty()
            || self.has_active_tasks()
            || (self.switch_to.is_some() && self.has_workspace_runs())
    }
}

impl ModuleHost {
    /// Inspects all lazily-mounted modules for unsaved edits that are not auto-persisted as drafts.
    pub fn collect_unsaved_items<V: 'static>(&self, cx: &Context<V>) -> Vec<UnsavedItem> {
        let mut items = Vec::new();

        if let Some(env_ent) = &self.environments {
            let env = env_ent.read(cx);
            if env.env_dirty {
                let name = if env.env_draft_name.trim().is_empty() {
                    env.selected_env_id.clone().unwrap_or_default()
                } else {
                    env.env_draft_name.clone()
                };
                items.push(UnsavedItem::Environment(name));
            }
            if env.globals_dirty || env.app_globals_dirty {
                items.push(UnsavedItem::Globals);
            }
            if env.profile_dirty {
                let name = if env.profile_draft_name.trim().is_empty() {
                    env.selected_profile_id.clone().unwrap_or_default()
                } else {
                    env.profile_draft_name.clone()
                };
                items.push(UnsavedItem::Environment(name));
            }
        }

        if let Some(req_ent) = &self.requests {
            let req = req_ent.read(cx);
            for tab in &req.tabs {
                if let OpenTab::Container(c) = tab
                    && c.dirty
                {
                    items.push(UnsavedItem::ContainerSettings(c.name.clone()));
                }
            }
        }

        if let Some(flow_ent) = &self.flows {
            let flow = flow_ent.read(cx);
            if flow.dirty {
                let name = flow
                    .draft
                    .as_ref()
                    .map(|f| f.name.clone())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| flow.selected_flow_id.clone())
                    .unwrap_or_default();
                items.push(UnsavedItem::Flow(name));
            }
        }

        if let Some(mock_ent) = &self.mock {
            let mock = mock_ent.read(cx);
            if mock.dirty {
                let name = mock
                    .draft
                    .as_ref()
                    .map(|m| m.name.clone())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| mock.selected_id.clone())
                    .unwrap_or_default();
                items.push(UnsavedItem::MockServer(name));
            }
        }

        if let Some(settings_ent) = &self.settings
            && let Some(agent_ent) = &settings_ent.read(cx).agent_view
            && agent_ent.read(cx).instructions_dirty
        {
            items.push(UnsavedItem::AgentInstructions);
        }

        items
    }

    /// Synchronously flushes auto-persisted drafts (Chat composer draft, Requests tab session)
    /// before the application terminates.
    pub fn flush_drafts_for_quit<V: 'static>(
        &mut self,
        cx: &mut Context<V>,
    ) -> Result<(), spanbay_desktop::core::error::AppError> {
        if let Some(chat_ent) = &self.chat {
            chat_ent.update(cx, |chat, cx| chat.flush_active_draft(cx));
        }
        match &self.requests {
            Some(req_ent) => req_ent.update(cx, |req, cx| req.flush_tab_session_sync(cx)),
            None => Ok(()),
        }
    }
}

impl AppShell {
    /// Shared flag checked by `window.on_window_should_close` once a close/quit has been approved.
    #[must_use]
    pub fn allow_close_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.allow_close)
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Returns whether the close/quit confirmation modal is currently visible.
    #[must_use]
    pub fn is_quit_confirm_open(&self) -> bool {
        self.quit_confirm.is_some()
    }

    /// Collects a fresh snapshot of all running work and unsaved edits across the workspace.
    pub fn collect_quit_state(&mut self, cx: &mut Context<Self>) -> QuitConfirmState {
        let rt = runtime(cx);
        let st = rt.state();
        let running_work = app_running_work_impl(st);
        let gateway_port = running_work
            .gateway_running
            .then(|| st.llm().gateway.status(st.llm()).port);
        self.state.running_work = running_work;
        self.state.gateway_port = gateway_port;
        let unsaved_items = self.modules.collect_unsaved_items(cx);
        QuitConfirmState {
            unsaved_items,
            running_work,
            gateway_port,
            switch_to: None,
        }
    }

    /// Switches workspace after the quit-style check: unsaved documents and running flow/collection
    /// runs open the confirmation dialog instead. Returns `true` when the switch happened now.
    pub fn request_switch_workspace(
        &mut self,
        workspace_id: String,
        open_request_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let switch = WorkspaceSwitch {
            workspace_id,
            open_request_id,
        };
        if self.state.active_workspace_id.as_deref() != Some(switch.workspace_id.as_str()) {
            let state = self.collect_quit_state(cx).guarding(Some(switch.clone()));
            if state.has_blockers() {
                self.close_module_popovers(cx);
                self.state.palette_open = false;
                self.quit_confirm = Some(state);
                cx.notify();
                return false;
            }
        }
        self.apply_workspace_switch(switch, window, cx);
        true
    }

    fn apply_workspace_switch(
        &mut self,
        switch: WorkspaceSwitch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_workspace_id.as_deref() != Some(switch.workspace_id.as_str()) {
            self.switch_workspace(switch.workspace_id.clone(), cx);
        }
        if let Some(request_id) = switch.open_request_id {
            self.navigate(spanbay_desktop::state::NavModule::Requests, cx);
            self.modules.open_saved_request_by_id(
                Some(switch.workspace_id),
                request_id,
                window,
                cx,
            );
        }
    }

    /// Primary action of the confirmation dialog: quits, or performs the guarded workspace switch.
    pub fn confirm_guard_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.quit_confirm.as_ref().and_then(|s| s.switch_to.clone()) {
            Some(switch) => {
                self.quit_confirm = None;
                self.apply_workspace_switch(switch, window, cx);
                cx.notify();
            }
            None => self.confirm_quit(cx),
        }
    }

    /// Flushes persistent drafts and local UI state prior to closing the window / exiting.
    ///
    /// Returns `false` the first time request drafts fail to save: the quit is held back and an
    /// error toast explains that quitting again discards them.
    pub fn flush_before_quit(&mut self, cx: &mut Context<Self>) -> bool {
        let drafts = self.modules.flush_drafts_for_quit(cx);
        self.persist_local(cx);
        runtime(cx).flush_persistence();
        let Err(err) = drafts else {
            return true;
        };
        log_line(
            LogLevel::Error,
            "shell",
            &format!("request drafts not saved before quit: {}", err.message()),
        );
        if self.quit_flush_warned {
            return true;
        }
        self.quit_flush_warned = true;
        let msg = tr(cx).shell().quit_drafts_failed(err.message());
        self.push_toast_auto(ToastKind::Error, msg, None, cx);
        false
    }

    /// Unified close/quit gate called from `on_window_should_close`, Linux CSD `TitleBar` close,
    /// `QuitApp`, and `HostCommand::Quit`.
    ///
    /// Returns `true` when the window is clear to close immediately (drafts flushed and
    /// `allow_close` armed); returns `false` and opens the confirmation modal when active work or
    /// unsaved changes require explicit user confirmation.
    pub fn handle_window_close_request(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.allow_close.load(Ordering::SeqCst) {
            return true;
        }
        // A pending workspace-switch dialog is superseded by the quit check.
        self.quit_confirm = None;
        let state = self.collect_quit_state(cx);
        if !state.has_blockers() {
            self.quit_confirm = None;
            if !self.flush_before_quit(cx) {
                return false;
            }
            self.allow_close.store(true, Ordering::SeqCst);
            return true;
        }

        // Dismiss transient chrome so the quit confirmation dialog sits cleanly above the window.
        self.close_module_popovers(cx);
        self.state.palette_open = false;
        self.new_workspace_input = None;
        self.new_workspace_sub = None;
        if window.has_active_sheet(cx) {
            window.close_sheet(cx);
        }
        self.quit_confirm = Some(state);
        cx.activate(true);
        window.activate_window();
        cx.notify();
        false
    }

    /// Handles `QuitApp` (`⌘Q` / `Ctrl+Q` / application menu Quit) with the unified close check.
    pub fn request_quit_with_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_window_close_request(window, cx) {
            cx.quit();
        }
    }

    /// Handles `HostCommand::Quit` (e.g. macOS menu-bar tray "Quit SpanBay") by activating the
    /// main window and routing through [`Self::request_quit_with_window`] on the next turn.
    pub(crate) fn request_quit_from_host(&mut self, cx: &mut Context<Self>) {
        let win_handle = self.window_handle;
        let weak_shell = cx.entity().downgrade();
        let allow_close = Arc::clone(&self.allow_close);
        cx.defer(move |cx| {
            cx.activate(true);
            let handled = win_handle
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    if let Some(shell) = weak_shell.upgrade() {
                        shell.update(cx, |this, cx| this.request_quit_with_window(window, cx));
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !handled {
                allow_close.store(true, Ordering::SeqCst);
                cx.quit();
            }
        });
    }

    /// Brings the main window to the foreground (including restoring from minimized state).
    pub(crate) fn show_and_focus_from_host(&mut self, cx: &mut Context<Self>) {
        let win_handle = self.window_handle;
        cx.activate(true);
        cx.defer(move |cx| {
            let _ = win_handle.update(cx, |_, window, _| {
                window.activate_window();
            });
        });
    }

    /// Keeps an open quit-confirmation modal synchronized when background work changes state.
    pub(crate) fn sync_open_quit_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(switch_to) = self.quit_confirm.as_ref().map(|s| s.switch_to.clone()) else {
            return;
        };
        let refreshed = self.collect_quit_state(cx).guarding(switch_to);
        // A switch dialog stays open so the user's switch intent is never dropped silently.
        if refreshed.has_blockers() || refreshed.switch_to.is_some() {
            self.quit_confirm = Some(refreshed);
        } else {
            self.quit_confirm = None;
        }
    }

    /// Cancels the close/quit confirmation modal without stopping any task or modifying state.
    pub fn dismiss_quit_confirm(&mut self, cx: &mut Context<Self>) -> bool {
        if self.quit_confirm.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Confirms quitting from the confirmation modal: flushes drafts, arms `allow_close`, and
    /// terminates the GPUI application (triggering `on_app_quit` -> `DesktopRuntime::shutdown_blocking`).
    pub fn confirm_quit(&mut self, cx: &mut Context<Self>) {
        self.quit_confirm = None;
        if !self.flush_before_quit(cx) {
            cx.notify();
            return;
        }
        self.allow_close.store(true, Ordering::SeqCst);
        cx.notify();
        cx.quit();
    }

    /// Handles an OS-level termination signal (`HostCommand::Terminate` from `SIGTERM` / `SIGINT`):
    /// flushes persistent drafts, arms `allow_close`, and quits the GPUI application cleanly
    /// without blocking on an interactive confirmation modal.
    pub(crate) fn terminate_from_host(&mut self, cx: &mut Context<Self>) {
        // Signals must terminate even when drafts cannot be written.
        self.quit_flush_warned = true;
        self.confirm_quit(cx);
    }
}
