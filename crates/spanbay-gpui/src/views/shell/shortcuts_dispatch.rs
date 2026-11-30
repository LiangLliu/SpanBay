//! Cross-module keyboard shortcut dispatchers on [`ModuleHost`].

use gpui_kit::{Context, Window};
use spanbay_desktop::state::NavModule;

use super::module_host::ModuleHost;

impl ModuleHost {
    pub fn dispatch_new_item<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_new_shortcut(window, cx))),
            NavModule::Chat => self.chat.as_ref().is_some_and(|v| {
                v.update(cx, |c, cx| c.handle_new_session_shortcut(window, cx));
                true
            }),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_new_shortcut(window, cx))),
            NavModule::Mock => self
                .mock
                .as_ref()
                .is_some_and(|v| v.update(cx, |m, cx| m.handle_new_shortcut(window, cx))),
            NavModule::Environments => self
                .environments
                .as_ref()
                .is_some_and(|v| v.update(cx, |e, cx| e.handle_new_shortcut(window, cx))),
            NavModule::Gateway => self
                .gateway
                .as_ref()
                .is_some_and(|v| v.update(cx, |g, cx| g.handle_new_shortcut(window, cx))),
            NavModule::Providers => self
                .providers
                .as_ref()
                .is_some_and(|v| v.update(cx, |p, cx| p.handle_new_shortcut(window, cx))),
            _ => false,
        }
    }

    pub fn dispatch_save<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_save_shortcut(window, cx))),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_save_shortcut(cx))),
            NavModule::Mock => self
                .mock
                .as_ref()
                .is_some_and(|v| v.update(cx, |m, cx| m.handle_save_shortcut(cx))),
            NavModule::Environments => self
                .environments
                .as_ref()
                .is_some_and(|v| v.update(cx, |e, cx| e.save_active_draft(cx))),
            NavModule::Gateway => self
                .gateway
                .as_ref()
                .is_some_and(|v| v.update(cx, |g, cx| g.handle_save_shortcut(cx))),
            NavModule::Providers => self
                .providers
                .as_ref()
                .is_some_and(|v| v.update(cx, |p, cx| p.handle_save_shortcut(window, cx))),
            _ => false,
        }
    }

    pub fn dispatch_find<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_find_shortcut(window, cx))),
            NavModule::Chat => self.chat.as_ref().is_some_and(|v| {
                v.update(cx, |c, cx| c.handle_find_shortcut(window, cx));
                true
            }),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_find_shortcut(window, cx))),
            NavModule::Mock => self
                .mock
                .as_ref()
                .is_some_and(|v| v.update(cx, |m, cx| m.handle_find_shortcut(window, cx))),
            NavModule::Environments => self
                .environments
                .as_ref()
                .is_some_and(|v| v.update(cx, |e, cx| e.handle_find_shortcut(window, cx))),
            NavModule::Gateway => self
                .gateway
                .as_ref()
                .is_some_and(|v| v.update(cx, |g, cx| g.handle_find_shortcut(window, cx))),
            NavModule::Providers => self
                .providers
                .as_ref()
                .is_some_and(|v| v.update(cx, |p, cx| p.handle_find_shortcut(window, cx))),
            NavModule::History => self
                .history
                .as_ref()
                .is_some_and(|v| v.update(cx, |h, cx| h.handle_find_shortcut(window, cx))),
            NavModule::Runs => self
                .runs
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_find_shortcut(window, cx))),
            NavModule::Usage => self
                .usage
                .as_ref()
                .is_some_and(|v| v.update(cx, |u, cx| u.handle_find_shortcut(window, cx))),
            NavModule::Settings => false,
        }
    }

    pub fn dispatch_duplicate<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_duplicate_shortcut(window, cx))),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_duplicate_shortcut(cx))),
            NavModule::Mock => self
                .mock
                .as_ref()
                .is_some_and(|v| v.update(cx, |m, cx| m.handle_duplicate_shortcut(cx))),
            NavModule::Environments => self
                .environments
                .as_ref()
                .is_some_and(|v| v.update(cx, |e, cx| e.handle_duplicate_shortcut(cx))),
            _ => false,
        }
    }

    pub fn dispatch_rename<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_rename_shortcut(window, cx))),
            NavModule::Chat => self
                .chat
                .as_ref()
                .is_some_and(|v| v.update(cx, |c, cx| c.handle_rename_shortcut(window, cx))),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_rename_shortcut(window, cx))),
            NavModule::Mock => self
                .mock
                .as_ref()
                .is_some_and(|v| v.update(cx, |m, cx| m.handle_rename_shortcut(window, cx))),
            NavModule::Environments => self
                .environments
                .as_ref()
                .is_some_and(|v| v.update(cx, |e, cx| e.handle_rename_shortcut(window, cx))),
            _ => false,
        }
    }

    pub fn dispatch_run_primary<V: 'static>(
        &mut self,
        module: NavModule,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        // Mock and Gateway intentionally never bind RunPrimary (no accidental listener start/stop).
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_send_shortcut(window, cx))),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_run_shortcut(cx))),
            _ => false,
        }
    }

    pub fn dispatch_stop<V: 'static>(&mut self, module: NavModule, cx: &mut Context<V>) -> bool {
        // Mock and Gateway intentionally never bind StopActive.
        match module {
            NavModule::Requests => self
                .requests
                .as_ref()
                .is_some_and(|v| v.update(cx, |r, cx| r.handle_stop_shortcut(cx))),
            NavModule::Flows => self
                .flows
                .as_ref()
                .is_some_and(|v| v.update(cx, |f, cx| f.handle_stop_shortcut(cx))),
            NavModule::Chat => self
                .chat
                .as_ref()
                .is_some_and(|v| v.update(cx, |c, cx| c.handle_stop_shortcut(cx))),
            _ => false,
        }
    }

    pub fn dispatch_cycle_tab<V: 'static>(
        &mut self,
        module: NavModule,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        match module {
            NavModule::Requests => self.requests.as_ref().is_some_and(|v| {
                v.update(cx, |r, cx| r.handle_cycle_tab_shortcut(delta, window, cx))
            }),
            NavModule::Chat => self
                .chat
                .as_ref()
                .is_some_and(|v| v.update(cx, |c, cx| c.handle_cycle_session_shortcut(delta, cx))),
            _ => false,
        }
    }

    pub fn requests_focus_url<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|v| v.update(cx, |r, cx| r.handle_focus_url_shortcut(window, cx)))
    }

    pub fn requests_toggle_console<V: 'static>(&mut self, cx: &mut Context<V>) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|v| v.update(cx, |r, cx| r.handle_toggle_console(cx)))
    }

    pub fn requests_new_tab<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|v| v.update(cx, |r, cx| r.handle_new_tab_shortcut(window, cx)))
    }

    pub fn requests_close_tab<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|v| v.update(cx, |r, cx| r.handle_close_tab_shortcut(window, cx)))
    }

    pub fn requests_copy_curl<V: 'static>(&mut self, cx: &mut Context<V>) -> Option<String> {
        self.requests
            .as_ref()
            .and_then(|v| v.update(cx, |r, cx| r.handle_copy_curl_shortcut(cx)))
    }

    pub fn requests_save_as<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|v| v.update(cx, |r, cx| r.handle_save_as_shortcut(window, cx)))
    }

    pub fn chat_focus_composer<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        self.chat.as_ref().is_some_and(|v| {
            v.update(cx, |c, cx| c.handle_focus_composer_shortcut(window, cx));
            true
        })
    }

    pub fn chat_cycle_mode<V: 'static>(&mut self, cx: &mut Context<V>) -> bool {
        self.chat.as_ref().is_some_and(|v| {
            v.update(cx, |c, cx| c.cycle_chat_mode(cx));
            true
        })
    }

    pub fn chat_toggle_review<V: 'static>(&mut self, cx: &mut Context<V>) -> bool {
        self.chat.as_ref().is_some_and(|v| {
            v.update(cx, |c, cx| c.toggle_review(cx));
            true
        })
    }

    pub fn chat_cycle_density<V: 'static>(&mut self, cx: &mut Context<V>) -> bool {
        self.chat.as_ref().is_some_and(|v| {
            v.update(cx, |c, cx| c.cycle_density(cx));
            true
        })
    }
}
