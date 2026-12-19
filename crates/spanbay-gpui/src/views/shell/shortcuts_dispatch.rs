//! Cross-module keyboard shortcut dispatchers on [`ModuleHost`].

use gpui_kit::{App, Context, Window};
use spanbay_desktop::state::NavModule;

use super::module_host::{ModuleHost, dispatch_module};
use crate::ui::WindowExt as _;

impl ModuleHost {
    /// Returns `true` when `window` has an active slide-over sheet or `module` currently displays
    /// a modal dialog.
    #[must_use]
    pub fn has_open_modal(&self, module: NavModule, window: &mut Window, cx: &mut App) -> bool {
        if window.has_active_sheet(cx) {
            return true;
        }
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::Mock => self
                .mock
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::History => self
                .history
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::Environments => self
                .environments
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::Chat => self
                .chat
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::Providers => self
                .providers
                .as_ref()
                .is_some_and(|v| v.read(cx).sniff_modal.is_some()),
            NavModule::Usage => self
                .usage
                .as_ref()
                .is_some_and(|v| v.read(cx).active_modal.is_some()),
            NavModule::Settings => self.settings.as_ref().is_some_and(|v| {
                let s = v.read(cx);
                s.modal.is_some()
                    || s.shortcut_recorder.is_some()
                    || s.agent_view
                        .as_ref()
                        .is_some_and(|a| a.read(cx).mcp_view.read(cx).modal.is_some())
                    || s.catalog_view
                        .as_ref()
                        .is_some_and(|c| c.read(cx).confirm_delete_user_model)
            }),
            NavModule::Runs | NavModule::Gateway => false,
        }
    }

    pub fn dispatch_new_item<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_new_shortcut(window, cx),
            Chat.chat => |c, cx| { c.handle_new_session_shortcut(window, cx); true },
            Flows.flows => |f, cx| f.handle_new_shortcut(window, cx),
            Mock.mock => |m, cx| m.handle_new_shortcut(window, cx),
            Environments.environments => |e, cx| e.handle_new_shortcut(window, cx),
            Gateway.gateway => |g, cx| g.handle_new_shortcut(window, cx),
            Providers.providers => |p, cx| p.handle_new_shortcut(window, cx),
        )
    }

    pub fn dispatch_save<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_save_shortcut(window, cx),
            Flows.flows => |f, cx| f.handle_save_shortcut(cx),
            Mock.mock => |m, cx| m.handle_save_shortcut(cx),
            Environments.environments => |e, cx| e.save_active_draft(cx),
            Gateway.gateway => |g, cx| g.handle_save_shortcut(cx),
            Providers.providers => |p, cx| p.handle_save_shortcut(window, cx),
        )
    }

    pub fn dispatch_find<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_find_shortcut(window, cx),
            Chat.chat => |c, cx| { c.handle_find_shortcut(window, cx); true },
            Flows.flows => |f, cx| f.handle_find_shortcut(window, cx),
            Mock.mock => |m, cx| m.handle_find_shortcut(window, cx),
            Environments.environments => |e, cx| e.handle_find_shortcut(window, cx),
            Gateway.gateway => |g, cx| g.handle_find_shortcut(window, cx),
            Providers.providers => |p, cx| p.handle_find_shortcut(window, cx),
            History.history => |h, cx| h.handle_find_shortcut(window, cx),
            Usage.usage => |u, cx| u.handle_find_shortcut(window, cx),
        )
    }

    pub fn dispatch_duplicate<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_duplicate_shortcut(window, cx),
            Flows.flows => |f, cx| f.handle_duplicate_shortcut(cx),
            Mock.mock => |m, cx| m.handle_duplicate_shortcut(cx),
            Environments.environments => |e, cx| e.handle_duplicate_shortcut(cx),
        )
    }

    pub fn dispatch_rename<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_rename_shortcut(window, cx),
            Chat.chat => |c, cx| c.handle_rename_shortcut(window, cx),
            Flows.flows => |f, cx| f.handle_rename_shortcut(window, cx),
            Mock.mock => |m, cx| m.handle_rename_shortcut(window, cx),
            Environments.environments => |e, cx| e.handle_rename_shortcut(window, cx),
        )
    }

    pub fn dispatch_run_primary<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        // Mock and Gateway intentionally never bind RunPrimary (no accidental listener start/stop).
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_send_shortcut(window, cx),
            Flows.flows => |f, cx| f.handle_run_shortcut(cx),
        )
    }

    pub fn dispatch_stop<V: 'static>(&mut self, module: NavModule, cx: &mut Context<V>) -> bool {
        // Mock and Gateway intentionally never bind StopActive.
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_stop_shortcut(cx),
            Flows.flows => |f, cx| f.handle_stop_shortcut(cx),
            Chat.chat => |c, cx| c.handle_stop_shortcut(cx),
        )
    }

    pub fn dispatch_cycle_tab<V: 'static>(
        &mut self,
        module: NavModule,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        dispatch_module!(
            self,
            module,
            cx,
            Requests.requests => |r, cx| r.handle_cycle_tab_shortcut(delta, window, cx),
            Chat.chat => |c, cx| c.handle_cycle_session_shortcut(delta, cx),
        )
    }
}
