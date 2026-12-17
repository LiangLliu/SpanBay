//! Cross-module keyboard shortcut dispatchers on [`ModuleHost`].

use gpui_kit::{Context, Window};
use spanbay_desktop::state::NavModule;

use super::module_host::{ModuleHost, dispatch_module};

impl ModuleHost {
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
