//! Cross-module handoff orchestration, Command Palette dynamic indexing, and timed toasts for `AppShell`.

use std::time::Duration;

use gpui_kit::{Context, Task, WeakEntity, Window};
use spanbay_desktop::core::agent::dto::BoardEvent;
use spanbay_desktop::core::app::agent_board_subscribe_impl;
use spanbay_desktop::core::model::events::Sequenced;
use spanbay_desktop::streams::channel_sink;

use spanbay_desktop::state::{EnvironmentResourceTarget, NavModule, PaletteAction, ToastKind};

use super::AppShell;
use super::module_host::ModuleHost;
use crate::bridge::{runtime, subscribe_stream_into};
use crate::views::{
    chat::ChatHandoff,
    environments::state::EnvResourceTab,
    flows::FlowsHandoff,
    gateway::GatewayHandoff,
    history::HistoryHandoff,
    mock::MockHandoff,
    providers::ProvidersHandoff,
    requests::RequestsHandoff,
    runs::{RunsHandoff, WorkflowModalHandoff},
    usage::UsageHandoff,
    utility::IoTab,
};

fn poll_entity<T: 'static, H>(
    slot: &Option<gpui_kit::Entity<T>>,
    cx: &gpui_kit::App,
    f: impl FnOnce(&T) -> Option<H>,
) -> Option<H> {
    slot.as_ref().and_then(|v| f(v.read(cx)))
}

impl ModuleHost {
    pub fn poll_requests_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<RequestsHandoff> {
        poll_entity(&self.requests, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_mock_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<MockHandoff> {
        poll_entity(&self.mock, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_flows_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<FlowsHandoff> {
        poll_entity(&self.flows, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_history_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<HistoryHandoff> {
        poll_entity(&self.history, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_usage_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<UsageHandoff> {
        poll_entity(&self.usage, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_providers_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<ProvidersHandoff> {
        poll_entity(&self.providers, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_gateway_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<GatewayHandoff> {
        poll_entity(&self.gateway, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_chat_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<ChatHandoff> {
        poll_entity(&self.chat, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_runs_handoff<V: 'static>(&self, cx: &Context<V>) -> Option<RunsHandoff> {
        poll_entity(&self.runs, cx, |v| v.take_pending_handoff())
    }
    pub fn poll_env_active_change<V: 'static>(&self, cx: &Context<V>) -> Option<Option<String>> {
        poll_entity(&self.environments, cx, |v| v.take_pending_active_env())
    }
    /// Reloads mounted workspace-scoped views after an Import/Export modal commits changes.
    pub fn refresh_workspace_after_import<V: 'static>(&mut self, cx: &mut Context<V>) {
        if let Some(v) = &self.requests {
            v.update(cx, |r, cx| r.refresh_catalog(cx));
        }
        if let Some(v) = &self.environments {
            v.update(cx, |e, cx| e.refresh_catalog(cx));
        }
        if let Some(v) = &self.mock {
            v.update(cx, |m, cx| m.refresh_catalog(cx));
        }
    }

    /// Deep-links into Environments › Globals / Cookies / TLS Certificates.
    pub fn open_environment_resource<V: 'static>(
        &mut self,
        workspace_id: Option<String>,
        active_env_id: Option<String>,
        target: EnvironmentResourceTarget,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_environments(workspace_id, active_env_id, window, cx);
        let tab = match target {
            EnvironmentResourceTarget::GlobalProfiles => EnvResourceTab::GlobalProfiles,
            EnvironmentResourceTarget::GlobalVault => EnvResourceTab::GlobalVault,
            EnvironmentResourceTarget::Cookies => EnvResourceTab::Cookies,
            EnvironmentResourceTarget::Certificates => EnvResourceTab::Certificates,
        };
        view.update(cx, |e, cx| e.open_resource_tab(tab, cx));
    }

    /// Deep-links into Requests › Collection Runner for the first workspace collection.
    pub fn open_first_collection_runner<V: 'static>(
        &mut self,
        workspace_id: Option<String>,
        active_env_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_requests(workspace_id, active_env_id, window, cx);
        view.update(cx, |r, cx| r.open_first_collection_runner(window, cx));
    }

    pub fn open_provider_by_id<V: 'static>(
        &mut self,
        provider_id: String,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_providers(window, cx);
        view.update(cx, |p, cx| p.select_provider(provider_id, window, cx));
    }

    pub fn open_sniff_wizard<V: 'static>(&mut self, window: &mut Window, cx: &mut Context<V>) {
        let view = self.ensure_providers(window, cx);
        view.update(cx, |p, cx| {
            p.open_sniff_sheet(None, None, None, window, cx);
        });
    }

    pub fn open_usage_provider<V: 'static>(
        &mut self,
        provider_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_usage(window, cx);
        view.update(cx, |u, cx| u.select_provider_scope(provider_id, false, cx));
    }

    pub fn open_usage_gateway<V: 'static>(
        &mut self,
        open_calls: bool,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_usage(window, cx);
        view.update(cx, |u, cx| u.select_gateway_scope(open_calls, cx));
    }

    pub fn open_usage_call_id<V: 'static>(
        &mut self,
        call_id: i64,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_usage(window, cx);
        view.update(cx, |u, cx| u.open_call_by_id(call_id, cx));
    }

    pub fn open_usage_call_request_id<V: 'static>(
        &mut self,
        request_id: String,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_usage(window, cx);
        view.update(cx, |u, cx| u.open_call_by_request_id(request_id, cx));
    }

    pub fn open_usage_run_id<V: 'static>(
        &mut self,
        run_id: String,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        let view = self.ensure_usage(window, cx);
        view.update(cx, |u, cx| u.open_calls_for_run(run_id, window, cx));
    }
}

impl AppShell {
    pub fn execute_palette_action(
        &mut self,
        item_id: String,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = self
            .local_ui
            .palette_frecency
            .entry(item_id)
            .or_insert((0, 0));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = spanbay_desktop::core::time::now_ms();
        self.state.palette_open = false;
        let ws_id = self.state.active_workspace_id.clone();
        let active_env_id = self.state.active_environment_id.clone();
        match action {
            PaletteAction::Navigate(m) => self.navigate(m, cx),
            PaletteAction::OpenSettings(s) => self.open_settings_section(s, cx),
            PaletteAction::OpenUtility(u) => self.open_utility(u, window, cx),
            PaletteAction::OpenEnvironmentResource(target) => {
                self.navigate(NavModule::Environments, cx);
                self.modules
                    .open_environment_resource(ws_id, active_env_id, target, window, cx);
            }
            PaletteAction::OpenCollectionRunner => {
                self.navigate(NavModule::Requests, cx);
                self.modules
                    .open_first_collection_runner(ws_id, active_env_id, window, cx);
            }
            PaletteAction::SwitchWorkspace(id) => self.switch_workspace(id, cx),
            PaletteAction::OpenChatSession(sid) => {
                self.navigate(NavModule::Chat, cx);
                self.modules.open_chat_session_mounted(sid, window, cx);
            }
            PaletteAction::OpenRequestById(rid) => {
                self.navigate(NavModule::Requests, cx);
                self.modules
                    .open_saved_request_by_id(ws_id, rid, window, cx);
            }
            PaletteAction::OpenMockServer(mid) => {
                self.navigate(NavModule::Mock, cx);
                self.modules.open_mock_server(ws_id, mid, window, cx);
            }
            PaletteAction::OpenFlow(fid) => {
                self.navigate(NavModule::Flows, cx);
                self.modules.open_flow(ws_id, fid, window, cx);
            }
            PaletteAction::OpenProvider(pid) => {
                self.navigate(NavModule::Providers, cx);
                self.modules.open_provider_by_id(pid, window, cx);
            }
            PaletteAction::OpenGateway => self.navigate(NavModule::Gateway, cx),
            PaletteAction::OpenSniffWizard => {
                self.navigate(NavModule::Providers, cx);
                self.modules.open_sniff_wizard(window, cx);
            }
            PaletteAction::OpenGatewaySetup => {
                self.open_gateway_tab(crate::views::gateway::GatewayTab::Setup, window, cx);
            }
            PaletteAction::ToggleSidebar => self.toggle_sidebar(cx),
            PaletteAction::ToggleShortcutsOverlay => self.toggle_shortcuts_overlay(window, cx),
            PaletteAction::CycleThemeMode => self.toggle_theme_mode(cx),
            PaletteAction::ToggleLanguage => self.toggle_language(cx),
        }
    }

    /// Pushes a toast notification with automatic dismissal (`3.5s` info/success, `7s` warning;
    /// errors remain visible until dismissed by the user).
    pub fn push_toast_auto(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        detail: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = self.state.push_toast(kind, title, detail);
        let delay = match kind {
            ToastKind::Info | ToastKind::Success => Some(Duration::from_millis(3_500)),
            ToastKind::Warning => Some(Duration::from_millis(7_000)),
            ToastKind::Error => None,
        };
        if let Some(wait) = delay {
            let tid = self.pending_tasks.alloc_id();
            let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |shell, cx| {
                    shell.pending_tasks.complete(tid);
                    shell.state.dismiss_toast(id);
                    cx.notify();
                });
            });
            self.pending_tasks.insert(tid, task);
        }
        cx.notify();
    }

    /// Polls all mounted modules for cross-module navigation, handoffs, and shared environment changes.
    pub fn poll_all_handoffs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 1. Settings signals
        let (pending_theme, pending_back) = self.modules.poll_settings_signals(cx);
        if let Some(prefs) = pending_theme {
            self.set_theme_prefs(prefs, cx);
        }
        if pending_back {
            self.state.leave_settings();
            self.persist_local(cx);
        }

        // 2. Active environment sync from EnvironmentsView
        if let Some(next_env) = self.modules.poll_env_active_change(cx) {
            self.set_active_environment(next_env, cx);
        }

        // 3. Requests handoffs
        if let Some(handoff) = self.modules.poll_requests_handoff(cx) {
            match handoff {
                RequestsHandoff::SetActiveEnvironment(env_id) => {
                    self.set_active_environment(env_id, cx);
                }
                RequestsHandoff::OpenSettings(sec) => self.open_settings_section(sec, cx),
                RequestsHandoff::OpenEnvironments => self.navigate(NavModule::Environments, cx),
                RequestsHandoff::OpenHistory => self.navigate(NavModule::History, cx),
                RequestsHandoff::OpenUsageCall(req_id) => {
                    self.navigate(NavModule::Usage, cx);
                    self.modules.open_usage_call_request_id(req_id, window, cx);
                }
                RequestsHandoff::OpenImportExport {
                    export_collection_id,
                } => {
                    let tab = if export_collection_id.is_some() {
                        IoTab::SanitizedExport
                    } else {
                        IoTab::Import
                    };
                    self.open_import_export(tab, export_collection_id, window, cx);
                }
                RequestsHandoff::AskAgent {
                    title,
                    context_markdown,
                } => {
                    self.navigate(NavModule::Chat, cx);
                    self.modules
                        .handoff_to_chat(title, context_markdown, window, cx);
                }
            }
        }

        // 4. Mock handoffs
        if let Some(MockHandoff::OpenTestRequest { name, method, url }) =
            self.modules.poll_mock_handoff(cx)
            && let Some(ws_id) = self.state.active_workspace_id.clone()
            && let Ok(mut req) = spanbay_desktop::core::model::Request::new(
                spanbay_desktop::core::id::prefixed_uuid("req"),
                &ws_id,
                name,
                url,
            )
        {
            req.network_options = spanbay_desktop::core::model::NetworkOptions::from(
                &spanbay_desktop::core::app::settings_get_impl(crate::bridge::runtime(cx).state())
                    .network,
            );
            req.method = method;
            self.navigate(NavModule::Requests, cx);
            self.modules
                .open_request_in_requests(Some(ws_id), req, window, cx);
        }

        // 5. Flows handoffs
        if let Some(FlowsHandoff::OpenRequest(req_id)) = self.modules.poll_flows_handoff(cx) {
            let ws_id = self.state.active_workspace_id.clone();
            self.navigate(NavModule::Requests, cx);
            self.modules
                .open_saved_request_by_id(ws_id, req_id, window, cx);
        }

        // 6. History handoffs
        if let Some(handoff) = self.modules.poll_history_handoff(cx) {
            match handoff {
                HistoryHandoff::OpenInRequests(req) => {
                    let ws_id = self.state.active_workspace_id.clone();
                    self.navigate(NavModule::Requests, cx);
                    self.modules
                        .open_request_in_requests(ws_id, *req, window, cx);
                }
                HistoryHandoff::AskAgent {
                    title,
                    context_markdown,
                } => {
                    self.navigate(NavModule::Chat, cx);
                    self.modules
                        .handoff_to_chat(title, context_markdown, window, cx);
                }
            }
        }

        // 7. Usage handoffs
        if let Some(handoff) = self.modules.poll_usage_handoff(cx) {
            match handoff {
                UsageHandoff::OpenGatewayAccess => {
                    self.open_gateway_tab(crate::views::gateway::GatewayTab::Access, window, cx);
                }
                UsageHandoff::OpenCatalog { tab, query } => {
                    self.open_settings_catalog(tab, query, window, cx);
                }
                UsageHandoff::OpenAiRequest(draft) => {
                    let ws_id = self.state.active_workspace_id.clone();
                    self.navigate(NavModule::Requests, cx);
                    self.modules.open_ai_client_draft(ws_id, *draft, window, cx);
                }
                UsageHandoff::AskAgent {
                    title,
                    context_markdown,
                } => {
                    self.navigate(NavModule::Chat, cx);
                    self.modules
                        .handoff_to_chat(title, context_markdown, window, cx);
                }
            }
        }

        // 8. Providers handoffs
        if let Some(handoff) = self.modules.poll_providers_handoff(cx) {
            match handoff {
                ProvidersHandoff::OpenUsageProvider(pid) => {
                    self.navigate(NavModule::Usage, cx);
                    self.modules.open_usage_provider(pid, window, cx);
                }
                ProvidersHandoff::OpenUsageCall(call_id) => {
                    self.navigate(NavModule::Usage, cx);
                    self.modules.open_usage_call_id(call_id, window, cx);
                }
                ProvidersHandoff::OpenSettings(sec) => self.open_settings_section(sec, cx),
                ProvidersHandoff::OpenCatalog { tab, query } => {
                    self.open_settings_catalog(tab, query, window, cx);
                }
            }
        }

        // 9. Local Gateway handoffs
        if let Some(handoff) = self.modules.poll_gateway_handoff(cx) {
            match handoff {
                GatewayHandoff::OpenProviders => self.navigate(NavModule::Providers, cx),
                GatewayHandoff::OpenUsageGateway => {
                    self.navigate(NavModule::Usage, cx);
                    self.modules.open_usage_gateway(false, window, cx);
                }
                GatewayHandoff::OpenSettings(sec) => self.open_settings_section(sec, cx),
                GatewayHandoff::OpenAiRequest(draft) => {
                    let ws_id = self.state.active_workspace_id.clone();
                    self.navigate(NavModule::Requests, cx);
                    self.modules.open_ai_client_draft(ws_id, *draft, window, cx);
                }
                GatewayHandoff::AskAgent {
                    title,
                    context_markdown,
                } => {
                    self.navigate(NavModule::Chat, cx);
                    self.modules
                        .handoff_to_chat(title, context_markdown, window, cx);
                }
            }
        }

        // 10. Chat handoffs
        if let Some(handoff) = self.modules.poll_chat_handoff(cx) {
            match handoff {
                ChatHandoff::OpenSettings(sec) => self.open_settings_section(sec, cx),
                ChatHandoff::OpenRequest {
                    workspace_id,
                    request_id,
                } => {
                    // Same target as the palette's "open request": the saved request's tab.
                    if let Some(wid) = &workspace_id
                        && self.state.active_workspace_id.as_deref() != Some(wid.as_str())
                    {
                        self.switch_workspace(wid.clone(), cx);
                    }
                    let ws_id = workspace_id.or_else(|| self.state.active_workspace_id.clone());
                    self.navigate(NavModule::Requests, cx);
                    self.modules
                        .open_saved_request_by_id(ws_id, request_id, window, cx);
                }
                ChatHandoff::OpenBoardModal { session_id, title } => {
                    self.open_board_modal(session_id, title, cx);
                }
            }
        }

        // 11. Standalone Run Monitor handoffs
        if let Some(handoff) = self.modules.poll_runs_handoff(cx) {
            match handoff {
                RunsHandoff::OpenBoardModal { session_id, title } => {
                    self.open_board_modal(session_id, title, cx);
                }
                RunsHandoff::OpenChatSession(session_id) => {
                    self.navigate(NavModule::Chat, cx);
                    self.modules
                        .open_chat_session_mounted(session_id, window, cx);
                }
            }
        }

        // 12. Shared 90% Workflow Monitor Modal handoffs
        if let Some(handoff) = self.workflow_modal.read(cx).take_pending_handoff() {
            match handoff {
                WorkflowModalHandoff::OpenChatSession(session_id) => {
                    self.navigate(NavModule::Chat, cx);
                    self.modules
                        .open_chat_session_mounted(session_id, window, cx);
                }
                WorkflowModalHandoff::OpenUsageRun(run_id) => {
                    self.navigate(NavModule::Usage, cx);
                    self.modules.open_usage_run_id(run_id, window, cx);
                }
            }
        }
    }
}

impl AppShell {
    /// Follows run board changes: the Runs cards, the open board modal and the chat header.
    pub(super) fn subscribe_board_events(cx: &mut Context<Self>) -> Task<()> {
        let (sink, rx) = channel_sink::<Sequenced<BoardEvent>>();
        let _ = agent_board_subscribe_impl(runtime(cx).state(), None, sink);
        subscribe_stream_into(cx, rx, 32, |this, batch, cx| {
            // One reload per batch: a burst of node updates costs one read per view.
            let events: Vec<BoardEvent> = batch.into_iter().map(|e| e.event).collect();
            this.modules.on_board_events(&events, cx);
            this.workflow_modal
                .update(cx, |m, cx| m.on_board_events(&events, cx));
            cx.notify();
        })
    }
}
