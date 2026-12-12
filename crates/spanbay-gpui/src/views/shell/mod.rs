//! Main SpanBay desktop application shell: orchestrates navigation, core subscriptions,
//! workspace switching, overlays, and persistent local UI state.

pub mod actions;
pub mod chrome;
pub mod global_context;
pub mod handoffs;
pub mod module_host;
pub mod palette;
pub mod quit_guard;
mod running_work;
pub mod shortcuts;
pub mod shortcuts_dispatch;
pub mod shortcuts_overlay;
pub mod sidebar;
pub mod sidebar_popovers;
pub mod titlebar;

use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Task, Window, div, px,
};
use spanbay_desktop::core::app::{
    GlobalContextSnapshotDto, ProxyTestDto, agent_attention_subscribe_impl, llm_subscribe_impl,
    set_window_focused, settings_get_impl, settings_subscribe_impl, workspace_list_impl,
};
use spanbay_desktop::core::llm::events::LlmEvent;
use spanbay_desktop::core::model::events::Sequenced;
use spanbay_desktop::core::model::settings::{Language, SidebarMode};
use spanbay_desktop::core::proxy_url;
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::persistence::UiLocalState;
use spanbay_desktop::state::{NavModule, SettingsSection, ShellState};
use spanbay_desktop::streams::{StreamReceiver, channel_sink};
use spanbay_desktop::theme::ThemePreferences;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::app::actions::bind_keys_and_menus;
use crate::bridge::{TaskBag, runtime, subscribe_stream_into};
use crate::platform::{GpuiHostWindow, HostCommand};
use crate::ui::{
    InputState, apply_language, apply_theme, h_row, palette as active_palette, resolve_is_dark,
    sync_window_scale, to_hsla, v_col,
};
use crate::views::runs::WorkflowMonitorModal;
use crate::views::utility::ImportExportModal;

use chrome::{
    render_palette_overlay, render_shortcuts_overlay, render_startup_banner, render_toast_stack,
    render_utility_overlay,
};
use module_host::ModuleHost;
use palette::CommandPaletteView;
use shortcuts_overlay::ShortcutsOverlayView;
use sidebar::render_sidebar;
use titlebar::render_title_bar;
/// Top-level SpanBay window view managing navigation, overlays, and live core subscriptions.
pub struct AppShell {
    pub state: ShellState,
    pub(crate) local_ui: UiLocalState,
    system_is_dark: bool,
    focus_handle: FocusHandle,
    pub(super) pending_refocus_shell: bool,
    pub(crate) modules: ModuleHost,
    pub(crate) palette_view: Entity<CommandPaletteView>,
    pub(crate) shortcuts_overlay: Entity<ShortcutsOverlayView>,
    pub(crate) import_export_view: Entity<ImportExportModal>,
    pub(crate) workflow_modal: Entity<WorkflowMonitorModal>,
    pub(crate) new_workspace_input: Option<Entity<InputState>>,
    pub(crate) new_workspace_sub: Option<Subscription>,
    pub(crate) proxy_url_input: Entity<InputState>,
    pub(crate) proxy_testing: bool,
    pub(crate) proxy_test_result: Option<ProxyTestDto>,
    pub(crate) global_context: Option<GlobalContextSnapshotDto>,
    pub(crate) provider_attention_count: usize,
    pub(crate) running_mock_summary: Vec<(String, String, u16)>,
    pub(crate) workspace_counts: HashMap<String, (usize, usize)>,
    pub(crate) window_handle: AnyWindowHandle,
    pub(crate) allow_close: Arc<AtomicBool>,
    pub(crate) quit_confirm: Option<quit_guard::QuitConfirmState>,
    last_ui_font_size: u8,
    _subscriptions: Vec<Subscription>,
    pub(crate) _stream_tasks: Vec<Task<()>>,
    pub(crate) prov_status_task: Option<Task<()>>,
    pub(crate) running_work_task: Option<Task<()>>,
    pub(crate) global_context_task: Option<Task<()>>,
    pub(crate) palette_load_task: Option<Task<()>>,
    pub(crate) pending_tasks: TaskBag,
}

impl AppShell {
    pub fn new(
        host_commands: StreamReceiver<HostCommand>,
        host_window: Arc<GpuiHostWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_initial_ui(host_commands, host_window, None, window, cx)
    }

    pub fn with_initial_ui(
        host_commands: StreamReceiver<HostCommand>,
        host_window: Arc<GpuiHostWindow>,
        initial_ui: Option<UiLocalState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rt = runtime(cx);
        let settings = settings_get_impl(rt.state());
        let workspaces = workspace_list_impl(rt.state()).unwrap_or_default();
        let local_ui = initial_ui.unwrap_or_else(|| rt.load_ui_state());
        apply_language(resolve_language(settings.general.language), cx);
        let state = ShellState::new(&local_ui, settings, workspaces);
        let initial_custom_proxy = {
            let raw = state.settings.network.proxy_url.trim();
            if raw.is_empty() || raw.eq_ignore_ascii_case(proxy_url::DIRECT) {
                String::new()
            } else {
                raw.to_owned()
            }
        };
        let proxy_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://127.0.0.1:7890")
                .default_value(initial_custom_proxy)
        });
        let palette_view = cx.new(|cx| CommandPaletteView::new(window, cx));
        let shortcuts_overlay = cx.new(|cx| ShortcutsOverlayView::new(window, cx));
        let import_export_view = cx.new(|cx| ImportExportModal::new(window, cx));
        let workflow_modal = cx.new(|cx| WorkflowMonitorModal::new(window, cx));
        let mut tasks = Vec::new();

        // 1. Background post-paint startup (bootstrap_ai + chat retention).
        let (notice_sink, notice_rx) = channel_sink::<Vec<String>>();
        rt.start_background_services(move |notices| {
            let _ = notice_sink.emit(notices);
        });
        tasks.push(subscribe_stream_into(
            cx,
            notice_rx,
            4,
            |this, batches, cx| {
                for notices in batches {
                    if !notices.is_empty() {
                        this.state.startup_notices = notices;
                    }
                }
                this.refresh_running_work(cx);
                cx.notify();
            },
        ));

        // 2. Host OS commands (tray, OS notification clicks, Dock reopen).
        tasks.push(subscribe_stream_into(
            cx,
            host_commands,
            16,
            |this, cmds, cx| {
                for cmd in cmds {
                    match cmd {
                        HostCommand::ShowAndFocus => this.show_and_focus_from_host(cx),
                        HostCommand::Hide => cx.hide(),
                        HostCommand::OpenChat(session_id) => {
                            this.show_and_focus_from_host(cx);
                            this.navigate(NavModule::Chat, cx);
                            this.modules.open_chat_session(session_id, cx);
                        }
                        HostCommand::Quit => this.request_quit_from_host(cx),
                        HostCommand::Terminate => this.terminate_from_host(cx),
                    }
                }
                cx.notify();
            },
        ));

        // 3. Core AgentAttention stream.
        let (attn_sink, attn_rx) =
            channel_sink::<Sequenced<spanbay_desktop::core::agent::attention::AgentAttention>>();
        let _ = agent_attention_subscribe_impl(rt.state(), None, attn_sink);
        tasks.push(subscribe_stream_into(
            cx,
            attn_rx,
            16,
            |this, batches, cx| {
                if let Some(last) = batches.into_iter().last() {
                    this.state.attention = last.event;
                    let approvals = this.state.attention.approvals.clone();
                    this.workflow_modal
                        .update(cx, |m, cx| m.set_approvals(approvals, cx));
                    this.refresh_running_work(cx);
                    cx.notify();
                }
            },
        ));

        // 3b. Run board changes: the Runs cards, the open board modal and the chat header.
        tasks.push(Self::subscribe_board_events(cx));

        // 4. Core LlmEvent stream so Gateway port, Providers health dot, and Running Work stay live.
        let (llm_sink, llm_rx) = channel_sink::<Sequenced<LlmEvent>>();
        let _ = llm_subscribe_impl(rt.state(), llm_sink, None);
        tasks.push(subscribe_stream_into(
            cx,
            llm_rx,
            16,
            |this, batches, cx| {
                let relevant = batches.iter().any(|seq| {
                    matches!(
                        seq.event,
                        LlmEvent::GatewayStatus { .. }
                            | LlmEvent::ProviderStatusChanged { .. }
                            | LlmEvent::ProvidersChanged
                            | LlmEvent::ClientsChanged
                            | LlmEvent::Gap { .. }
                    )
                });
                let envs_changed = batches.iter().any(|seq| {
                    matches!(
                        seq.event,
                        LlmEvent::EnvironmentsChanged { .. } | LlmEvent::Gap { .. }
                    )
                });
                let global_changed = batches.iter().any(|seq| {
                    matches!(
                        seq.event,
                        LlmEvent::GlobalContextChanged { .. } | LlmEvent::Gap { .. }
                    )
                });
                if relevant {
                    this.refresh_running_work(cx);
                    cx.notify();
                }
                if envs_changed || global_changed {
                    this.on_live_context_event(envs_changed, global_changed, cx);
                }
            },
        ));

        // 5. Core SettingsEvent stream.
        let (set_sink, set_rx) =
            channel_sink::<spanbay_desktop::core::model::settings::SettingsEvent>();
        let _ = settings_subscribe_impl(rt.state(), set_sink);
        tasks.push(subscribe_stream_into(cx, set_rx, 8, |this, _, cx| {
            let next = settings_get_impl(runtime(cx).state());
            let prev_sidebar = this.state.settings.appearance.sidebar;
            let prev_shortcuts = this.state.settings.shortcuts.overrides.clone();
            let prev_lang = resolve_language(this.state.settings.general.language);
            this.state.settings = next;
            let next_lang = resolve_language(this.state.settings.general.language);
            if next_lang != prev_lang {
                apply_language(next_lang, cx);
                cx.refresh_windows();
            }
            if this.state.settings.appearance.sidebar != prev_sidebar {
                match this.state.settings.appearance.sidebar {
                    SidebarMode::Expanded => {
                        this.state.sidebar_collapsed = false;
                        this.persist_local(cx);
                    }
                    SidebarMode::Rail => {
                        this.state.sidebar_collapsed = true;
                        this.persist_local(cx);
                    }
                    SidebarMode::Auto => {}
                }
            }
            if this.state.settings.shortcuts.overrides != prev_shortcuts {
                let overrides = this.state.settings.shortcuts.overrides.clone();
                bind_keys_and_menus(&overrides, cx);
                this.shortcuts_overlay
                    .update(cx, |v, cx| v.sync_overrides(overrides, cx));
                cx.refresh_windows();
            }
            this.sync_mounted_views_settings(cx);
            this.reapply_theme(cx);
            cx.notify();
        }));

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let system_is_dark = matches!(
            window.appearance(),
            gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
        );

        let act_sub = cx.observe_window_activation(window, move |_this, window, cx| {
            let active = window.is_window_active();
            host_window.set_focused(active);
            set_window_focused(runtime(cx).state(), active);
        });
        let app_sub = cx.observe_window_appearance(window, |this, window, cx| {
            this.system_is_dark = matches!(
                window.appearance(),
                gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
            );
            this.reapply_theme(cx);
            cx.notify();
        });

        let pal_sub = cx.observe(&palette_view, |_, view, cx| {
            if view.read(cx).has_pending_signal() {
                cx.notify();
            }
        });
        let sc_ov_sub = cx.observe(&shortcuts_overlay, |_, view, cx| {
            if view.read(cx).has_pending_signal() {
                cx.notify();
            }
        });
        let io_sub = cx.observe(&import_export_view, |_, view, cx| {
            if view.read(cx).has_pending_signal() {
                cx.notify();
            }
        });
        let wf_sub = cx.observe(&workflow_modal, |_, view, cx| {
            if view.read(cx).has_pending_signal() {
                cx.notify();
            }
        });

        let initial_ui_font_size = state.settings.appearance.ui_font_size;
        let modules = ModuleHost::with_active_binding(
            state.active_workspace_id.clone(),
            state.active_environment_id.clone(),
        );
        let mut shell = Self {
            state,
            local_ui,
            system_is_dark,
            focus_handle,
            pending_refocus_shell: false,
            modules,
            palette_view,
            shortcuts_overlay,
            import_export_view,
            workflow_modal,
            new_workspace_input: None,
            new_workspace_sub: None,
            proxy_url_input,
            proxy_testing: false,
            proxy_test_result: None,
            global_context: None,
            provider_attention_count: 0,
            running_mock_summary: Vec::new(),
            workspace_counts: HashMap::new(),
            window_handle: window.window_handle(),
            allow_close: Arc::new(AtomicBool::new(false)),
            quit_confirm: None,
            last_ui_font_size: initial_ui_font_size,
            _subscriptions: vec![act_sub, app_sub, pal_sub, sc_ov_sub, io_sub, wf_sub],
            _stream_tasks: tasks,
            prov_status_task: None,
            running_work_task: None,
            global_context_task: None,
            palette_load_task: None,
            pending_tasks: TaskBag::default(),
        };
        shell.refresh_running_work(cx);
        shell.refresh_global_context(cx);
        shell
    }

    pub fn language(&self) -> Language {
        resolve_language(self.state.settings.general.language)
    }

    pub(super) fn persist_local(&mut self, cx: &App) {
        self.state.sync_to_local(&mut self.local_ui);
        runtime(cx).save_ui_state(&self.local_ui);
    }

    pub(super) fn reapply_theme(&self, cx: &mut Context<Self>) {
        let is_dark = resolve_is_dark(self.state.settings.appearance.theme, self.system_is_dark);
        apply_theme(
            self.state.theme_prefs(),
            is_dark,
            &self.state.settings.appearance,
            &self.state.settings.editor,
            cx,
        );
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.toggle_sidebar();
        self.persist_local(cx);
        cx.notify();
    }

    pub(super) fn close_module_popovers(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(req) = &self.modules.requests {
            return req.update(cx, |r, cx| {
                let was_open = r.new_menu_open;
                r.close_new_menu(cx);
                was_open
            });
        }
        false
    }

    pub(super) fn close_inactive_module_popovers(
        &mut self,
        active: NavModule,
        cx: &mut Context<Self>,
    ) {
        if active != NavModule::Requests && self.close_module_popovers(cx) {
            self.pending_refocus_shell = true;
        }
    }

    pub fn navigate(&mut self, module: NavModule, cx: &mut Context<Self>) {
        self.close_inactive_module_popovers(module, cx);
        if module != NavModule::Chat {
            self.modules.clear_pending_chat_session();
        }
        self.state.navigate(module);
        self.modules.on_enter_module(module, cx);
        self.refresh_running_work(cx);
        self.new_workspace_input = None;
        self.new_workspace_sub = None;
        self.persist_local(cx);
        cx.notify();
    }

    pub fn open_settings_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.close_inactive_module_popovers(NavModule::Settings, cx);
        self.modules.clear_pending_chat_session();
        self.state.active_settings_section = section;
        self.modules.set_settings_section(section, cx);
        self.state.navigate(NavModule::Settings);
        self.persist_local(cx);
        cx.notify();
    }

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

    pub fn set_theme_prefs(&mut self, prefs: ThemePreferences, cx: &mut Context<Self>) {
        self.state.palette = prefs.palette;
        self.state.accent = prefs.accent;
        self.state.syntax_theme = prefs.syntax_theme;
        self.persist_local(cx);
        self.reapply_theme(cx);
        cx.refresh_windows();
        cx.notify();
    }

    fn render_main_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.modules.render_active(
            self.state.active_module,
            self.state.active_workspace_id.clone(),
            self.state.active_environment_id.clone(),
            self.state.active_settings_section,
            self.state.theme_prefs(),
            window,
            cx,
        )
    }
}

impl Focusable for AppShell {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_refocus_shell {
            self.pending_refocus_shell = false;
            let cur = window.focused(cx);
            let on_req_menu = self.modules.requests.as_ref().is_some_and(|r| {
                let menu_fh = r.read(cx).new_menu_focus.clone();
                cur.as_ref() == Some(&menu_fh)
            });
            if cur.is_none() || on_req_menu {
                self.focus_handle.focus(window, cx);
            }
        }
        let pending = self
            .palette_view
            .update(cx, |view, _| view.take_pending_action());
        if let Some((id, action)) = pending {
            self.execute_palette_action(id, action, window, cx);
        }
        if self.palette_view.read(cx).take_dismissed_flag() {
            self.state.palette_open = false;
            self.focus_handle.focus(window, cx);
        }
        if self.shortcuts_overlay.read(cx).take_dismissed() {
            self.state.shortcuts_overlay_open = false;
            self.focus_handle.focus(window, cx);
        }
        if self
            .shortcuts_overlay
            .read(cx)
            .take_open_settings_shortcuts()
        {
            self.state.shortcuts_overlay_open = false;
            self.focus_handle.focus(window, cx);
            self.open_settings_section(SettingsSection::Shortcuts, cx);
        }
        if self.import_export_view.read(cx).take_dismissed_flag() {
            self.state.active_utility = None;
        }
        if let Some(outcome) = self.import_export_view.read(cx).take_pending_outcome() {
            self.handle_import_export_outcome(outcome, window, cx);
        }
        self.poll_all_handoffs(window, cx);

        let p = active_palette(cx);
        let font_sz = self.state.settings.appearance.ui_font_size;
        if self.last_ui_font_size != font_sz {
            self.last_ui_font_size = font_sz;
            sync_window_scale(&self.state.settings.appearance, window);
        }
        let main_view = self.render_main_content(window, cx);

        let mut right_col = v_col().flex_1().min_w_0().h_full().pr(px(8.0)).pb(px(8.0));

        if let Some(banner) = render_startup_banner(self, cx) {
            right_col = right_col.child(banner);
        }

        right_col = right_col.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .key_context(self.state.active_module.key_context())
                .rounded(px(10.0))
                .overflow_hidden()
                .bg(to_hsla(p.surface))
                .border_1()
                .border_color(to_hsla(p.page_edge.composite_over(p.canvas)))
                .child(main_view),
        );
        let root = div()
            .id("spanbay-app-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(to_hsla(p.canvas))
            .text_color(to_hsla(p.ink))
            .track_focus(&self.focus_handle);
        let mut root = self
            .attach_shell_shortcuts(root, cx)
            .child(render_title_bar(self, cx))
            .child(
                h_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    .child(render_sidebar(self, cx))
                    .child(right_col),
            );

        if let Some(overlay) = render_palette_overlay(self, cx) {
            root = root.child(overlay);
        }
        if let Some(overlay) = render_shortcuts_overlay(self, cx) {
            root = root.child(overlay);
        }
        if let Some(overlay) = render_utility_overlay(self, window, cx) {
            root = root.child(overlay);
        }
        if self.workflow_modal.read(cx).is_open() {
            root = root.child(self.workflow_modal.clone());
        }
        if let Some(quit_modal) = quit_guard::render_quit_confirm_modal(self, window, cx) {
            root = root.child(quit_modal);
        }
        if let Some(toasts) = render_toast_stack(self, cx) {
            root = root.child(toasts);
        }
        root
    }
}
