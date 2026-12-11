//! Async data loading, live `LlmEvent` subscription, and centered Connect Client modal launcher
//! for `GatewayView`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, Task, WeakEntity, Window};

use spanbay_desktop::core::app::{
    ClientInspectDto, GatewayOverviewDto, GatewayRule, LogDetailDto, ManagedTool,
    ProviderModelView, ProviderView, llm_client_detect_impl, llm_client_inspect_impl,
    llm_client_managed_list_impl, llm_gateway_client_list_impl, llm_gateway_overview_impl,
    llm_gateway_rules_impl, llm_model_list_view_impl, llm_provider_list_view_impl,
    llm_subscribe_impl, settings_get_impl, storage_usage_impl,
};
use spanbay_desktop::core::client_config::{DetectedClient, DetectedSnippetClient};
use spanbay_desktop::core::llm::events::LlmEvent;
use spanbay_desktop::core::llm::records::ClientApp;
use spanbay_desktop::core::llm::records::GatewayClient;
use spanbay_desktop::core::model::events::Sequenced;
use spanbay_desktop::core::model::settings::AiGatewaySettings;
use spanbay_desktop::streams::channel_sink;

use super::GatewayView;
use super::connect_sheet::{ConnectClientSheet, ConnectToolKind};
use crate::bridge::{TaskBag, runtime, spawn_blocking_into, subscribe_stream_into};
use crate::ui::ModelPickerItem;

/// Throttle interval for live gateway overview/traffic refreshes driven by `GatewayLogBatch`.
const LIVE_REFRESH_INTERVAL: Duration = Duration::from_millis(1_500);

/// Task slots and live-refresh throttling state for [`GatewayView`].
pub(super) struct GatewayTaskState {
    pub pending_open_detail: Option<LogDetailDto>,
    pub rendered_since_live_refresh: bool,
    pub live_dirty_while_hidden: bool,
    pub live_needs_traffic: bool,
    pub traffic_search_epoch: u64,
    pub reload_all_task: Option<Task<()>>,
    pub live_refresh_task: Option<Task<()>>,
    pub traffic_page_task: Option<Task<()>>,
    pub traffic_search_task: Option<Task<()>>,
    pub drawer_load_task: Option<Task<()>>,
    pub pending_tasks: TaskBag,
}

impl Default for GatewayTaskState {
    fn default() -> Self {
        Self {
            pending_open_detail: None,
            rendered_since_live_refresh: true,
            live_dirty_while_hidden: false,
            live_needs_traffic: false,
            traffic_search_epoch: 0,
            reload_all_task: None,
            live_refresh_task: None,
            traffic_page_task: None,
            traffic_search_task: None,
            drawer_load_task: None,
            pending_tasks: TaskBag::default(),
        }
    }
}

struct GatewaySnapshot {
    providers: Vec<ProviderView>,
    models: Vec<ProviderModelView>,
    overview: Option<GatewayOverviewDto>,
    gw_settings: AiGatewaySettings,
    detected_clients: Vec<DetectedClient>,
    snippet_clients: Vec<DetectedSnippetClient>,
    inspections: HashMap<ClientApp, ClientInspectDto>,
    managed_tools: Vec<ManagedTool>,
    gateway_clients: Vec<GatewayClient>,
    gateway_rules: Vec<GatewayRule>,
    captured_bodies: (u64, u64),
}

impl GatewayView {
    pub(super) fn track_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        on_done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.tasks.pending_tasks.spawn_blocking(cx, work, on_done);
    }

    pub(super) fn track_async<F, T, Build, Done>(
        &mut self,
        cx: &mut Context<Self>,
        build: Build,
        on_done: Done,
    ) where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
        Build: FnOnce(spanbay_desktop::core::app::AppState) -> F,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.tasks.pending_tasks.spawn_async(cx, build, on_done);
    }

    pub fn ensure_llm_subscribed(&mut self, cx: &mut Context<Self>) {
        if self.llm_stream_task.is_some() {
            return;
        }
        let (sink, rx) = channel_sink::<Sequenced<LlmEvent>>();
        if llm_subscribe_impl(runtime(cx).state(), sink, None).is_ok() {
            self.llm_stream_task = Some(subscribe_stream_into(cx, rx, 16, |this, batch, cx| {
                let mut need_full_reload = false;
                let mut incoming_gw_logs = 0u64;
                for ev in batch {
                    match ev.event {
                        LlmEvent::GatewayLogBatch { entries } => {
                            let gw_cnt =
                                entries.iter().filter(|e| e.source == "gateway").count() as u64;
                            if gw_cnt > 0 {
                                incoming_gw_logs = incoming_gw_logs.saturating_add(gw_cnt);
                            }
                        }
                        LlmEvent::GatewayStatus { .. }
                        | LlmEvent::ProvidersChanged
                        | LlmEvent::ModelsChanged { .. }
                        | LlmEvent::ClientsChanged
                        | LlmEvent::Gap { .. } => {
                            need_full_reload = true;
                        }
                        _ => {}
                    }
                }
                if need_full_reload {
                    this.reload_all(cx);
                }
                if incoming_gw_logs > 0 {
                    if this.traffic_page == 0 && !this.traffic_body_searching {
                        this.tasks.live_needs_traffic = true;
                    } else {
                        this.traffic_pending_live =
                            this.traffic_pending_live.saturating_add(incoming_gw_logs);
                        cx.notify();
                    }
                    this.schedule_live_refresh(true, cx);
                }
            }));
        }
    }

    /// Schedules a throttled lightweight refresh (overview + page-0 traffic only, skipping
    /// filesystem client detection/inspection and storage usage scans). Suppressed while hidden
    /// and re-armed as soon as the module renders again.
    pub(super) fn schedule_live_refresh(&mut self, from_log_batch: bool, cx: &mut Context<Self>) {
        if from_log_batch && !self.tasks.rendered_since_live_refresh {
            self.tasks.live_dirty_while_hidden = true;
            return;
        }
        if self.tasks.live_refresh_task.is_some() {
            return;
        }
        let delay = if from_log_batch {
            LIVE_REFRESH_INTERVAL
        } else {
            Duration::ZERO
        };
        self.tasks.live_refresh_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let rt = this.update(cx, |_, cx| runtime(cx)).ok();
            let Some(rt) = rt else {
                return;
            };
            let overview = rt
                .run_state(|state| llm_gateway_overview_impl(state).ok())
                .await
                .ok()
                .flatten();
            let _ = this.update(cx, |this, cx| {
                this.tasks.live_refresh_task = None;
                if let Some(ov) = overview {
                    this.overview = Some(ov);
                }
                this.tasks.rendered_since_live_refresh = false;
                let refresh_traffic = std::mem::take(&mut this.tasks.live_needs_traffic);
                if refresh_traffic && this.traffic_page == 0 && !this.traffic_body_searching {
                    this.reload_traffic_page(false, cx);
                } else {
                    cx.notify();
                }
            });
        }));
    }

    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        self.tasks.live_dirty_while_hidden = false;
        self.tasks.reload_all_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let det = llm_client_detect_impl().ok();
                let (detected_clients, snippet_clients) = det
                    .map(|d| (d.clients, d.snippet_clients))
                    .unwrap_or_default();
                let mut inspections = HashMap::new();
                for app in ClientApp::ALL {
                    if let Ok(ins) = llm_client_inspect_impl(state, app) {
                        inspections.insert(app, ins);
                    }
                }
                GatewaySnapshot {
                    providers: llm_provider_list_view_impl(state).unwrap_or_default(),
                    models: llm_model_list_view_impl(state, None).unwrap_or_default(),
                    overview: llm_gateway_overview_impl(state).ok(),
                    gw_settings: settings_get_impl(state).ai.gateway,
                    detected_clients,
                    snippet_clients,
                    inspections,
                    managed_tools: llm_client_managed_list_impl(state).unwrap_or_default(),
                    gateway_clients: llm_gateway_client_list_impl(state).unwrap_or_default(),
                    gateway_rules: llm_gateway_rules_impl(state).unwrap_or_default(),
                    captured_bodies: storage_usage_impl(state)
                        .ok()
                        .map(|u| (u.captured_bodies_count, u.captured_bodies_bytes))
                        .unwrap_or((0, 0)),
                }
            },
            |this, snap, cx| {
                this.tasks.reload_all_task = None;
                this.providers = snap.providers;
                this.models = snap.models;
                this.overview = snap.overview;
                let gw_changed = this.gateway_settings.port != snap.gw_settings.port
                    || this.gateway_settings.extra_allowed_hosts
                        != snap.gw_settings.extra_allowed_hosts;
                if gw_changed {
                    this.pending_gw_inputs_sync = Some((
                        snap.gw_settings.port.to_string(),
                        snap.gw_settings.extra_allowed_hosts.join(", "),
                    ));
                }
                this.gateway_settings = snap.gw_settings;
                this.detected_clients = snap.detected_clients;
                this.snippet_clients = snap.snippet_clients;
                this.inspections = snap.inspections;
                this.managed_tools = snap.managed_tools;
                this.gateway_clients = snap.gateway_clients;
                this.gateway_rules = snap.gateway_rules;
                this.captured_bodies = snap.captured_bodies;
                cx.notify();
            },
        ));
    }

    pub fn open_connect_sheet(
        &mut self,
        initial_app: Option<ClientApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pick = initial_app
            .or_else(|| {
                self.detected_clients
                    .iter()
                    .find(|d| d.installed)
                    .map(|d| d.app)
            })
            .unwrap_or(ClientApp::ClaudeCode);
        self.open_connect_sheet_kind(ConnectToolKind::File(pick), window, cx);
    }

    pub fn open_connect_sheet_kind(
        &mut self,
        initial_tool: ConnectToolKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = cx.entity().clone();
        let gw_url = self
            .overview
            .as_ref()
            .map(|o| o.status.base_url.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", self.gateway_settings.port));
        let available_models: Vec<ModelPickerItem> = self
            .models
            .iter()
            .filter(|m| m.model.enabled)
            .map(|m| {
                let pname = self.provider_name(&m.model.provider_id);
                ModelPickerItem::from_provider_model_view(&pname, m)
            })
            .collect();
        let installed_apps: HashSet<ClientApp> = self
            .detected_clients
            .iter()
            .filter(|d| d.installed)
            .map(|d| d.app)
            .collect();
        let installed_snippets: HashSet<_> = self
            .snippet_clients
            .iter()
            .filter(|s| s.installed)
            .map(|s| s.client)
            .collect();
        let modal_ent = cx.new(|cx| {
            ConnectClientSheet::new(
                parent,
                initial_tool,
                gw_url,
                available_models,
                installed_apps,
                installed_snippets,
                window,
                cx,
            )
        });
        self.connect_modal = Some(modal_ent);
        cx.notify();
    }
}
