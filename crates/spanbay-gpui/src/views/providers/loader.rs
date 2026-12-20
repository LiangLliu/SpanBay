//! Async data loading, view navigation, and Smart Sniff modal launcher for `ProvidersView`.

use gpui_kit::{AppContext as _, Context, Window};
use spanbay_desktop::core::app::{
    ProviderModelView, ProviderView, llm_catalog_families, llm_key_list, llm_log_list,
    llm_model_list_view, llm_presets, llm_probe_results, llm_provider_health,
    llm_provider_list_view, llm_provider_pricing_list, llm_provider_status_list, llm_subscribe,
    settings_get,
};
use spanbay_desktop::core::llm::events::LlmEvent;
use spanbay_desktop::core::llm::presets::ProviderPreset;
use spanbay_desktop::core::llm::{
    probe::ProbeResult,
    records::{LogFilter, ProviderKey, RequestLogEntry},
};
use spanbay_desktop::core::model::events::Sequenced;

use crate::bridge::{spawn_async_into, spawn_blocking_into, subscribe_stream_resilient};

use super::{LeftSelection, ProviderTab, ProvidersView, bench, detail_config, sniff_sheet};

struct ReloadSnapshot {
    providers: Vec<ProviderView>,
    keys: Vec<ProviderKey>,
    models: Vec<ProviderModelView>,
    presets: Vec<ProviderPreset>,
    probe_results: Vec<ProbeResult>,
    recent_logs: Vec<RequestLogEntry>,
    balance_refresh_min: u16,
}

impl ProvidersView {
    pub fn ensure_llm_subscribed(&mut self, cx: &mut Context<Self>) {
        if self.llm_stream_task.is_some() {
            return;
        }
        self.llm_stream_task = Some(subscribe_stream_resilient(
            cx,
            "providers llm",
            16,
            |state, sink| llm_subscribe(state, sink, None),
            |this, batch: Vec<Sequenced<LlmEvent>>, cx| {
                let relevant = batch.iter().any(|ev| {
                    matches!(
                        ev.event,
                        LlmEvent::ProviderStatusChanged { .. }
                            | LlmEvent::ProvidersChanged
                            | LlmEvent::KeysChanged { .. }
                            | LlmEvent::ModelsChanged { .. }
                            | LlmEvent::CatalogChanged
                            | LlmEvent::GatewayLogBatch { .. }
                            | LlmEvent::Gap { .. }
                    )
                });
                if relevant {
                    this.on_live_change(cx);
                }
            },
            |this, cx| this.on_live_change(cx),
        ));
    }

    /// Reloads now when visible, else marks the view stale for its next render.
    fn on_live_change(&mut self, cx: &mut Context<Self>) {
        if !self.rendered_since_live_refresh {
            self.live_dirty_while_hidden = true;
        } else {
            self.rendered_since_live_refresh = false;
            self.reload_all(cx);
        }
    }

    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        self.live_dirty_while_hidden = false;
        self.reload_seq = self.reload_seq.wrapping_add(1);
        let seq = self.reload_seq;
        let selected_pid = match &self.selection {
            LeftSelection::Provider(id) => Some(id.clone()),
            _ => None,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| {
                let providers = llm_provider_list_view(state).unwrap_or_default();
                let effective_pid = selected_pid
                    .filter(|id| providers.iter().any(|p| &p.provider.id == id))
                    .or_else(|| providers.first().map(|p| p.provider.id.clone()));
                let recent_logs = effective_pid
                    .as_deref()
                    .and_then(|pid| {
                        llm_log_list(
                            state,
                            Some(LogFilter {
                                provider_id: Some(pid.to_owned()),
                                ..LogFilter::default()
                            }),
                            Some(8),
                            None,
                        )
                        .ok()
                    })
                    .unwrap_or_default();
                ReloadSnapshot {
                    providers,
                    keys: llm_key_list(state, None).unwrap_or_default(),
                    models: llm_model_list_view(state, None).unwrap_or_default(),
                    presets: llm_presets().map(|c| c.providers).unwrap_or_default(),
                    probe_results: llm_probe_results(state, None).unwrap_or_default(),
                    recent_logs,
                    balance_refresh_min: settings_get(state).ai.providers.balance_refresh_min,
                }
            },
            move |this, snap, cx| {
                if this.reload_seq != seq {
                    return;
                }
                match &this.selection {
                    LeftSelection::Empty => {
                        if let Some(first) = snap.providers.first() {
                            this.selection = LeftSelection::Provider(first.provider.id.clone());
                        }
                    }
                    LeftSelection::Provider(id)
                        if !snap.providers.iter().any(|p| &p.provider.id == id) =>
                    {
                        this.selection = snap.providers.first().map_or(LeftSelection::Empty, |p| {
                            LeftSelection::Provider(p.provider.id.clone())
                        });
                    }
                    _ => {}
                }
                this.providers = snap.providers;
                if this.provider_tab != ProviderTab::Config
                    && let Some(form) = &this.config_form
                {
                    let (form_pid, form_updated) = {
                        let f = form.read(cx);
                        (f.provider_id().to_owned(), f.view.provider.updated_at_ms)
                    };
                    let stale = this
                        .providers
                        .iter()
                        .find(|p| p.provider.id == form_pid)
                        .is_none_or(|p| p.provider.updated_at_ms > form_updated);
                    if stale {
                        this.config_form = None;
                    }
                }
                this.keys = snap.keys;
                this.models = snap.models;
                this.presets = snap.presets;
                this.probe_results = snap.probe_results;
                this.recent_logs = snap.recent_logs;
                this.balance_refresh_min = snap.balance_refresh_min;
                cx.notify();
            },
        );
        self.reload_snapshot_task = Some(task);

        let health_pid = match &self.selection {
            LeftSelection::Provider(id) => Some(id.clone()),
            _ => None,
        };
        let status_task = spawn_async_into(
            cx,
            move |state| async move {
                let statuses = llm_provider_status_list(&state).await.unwrap_or_default();
                let effective_pid =
                    health_pid.or_else(|| statuses.first().map(|s| s.provider_id.clone()));
                let health = match effective_pid {
                    Some(pid) => llm_provider_health(&state, &pid).await.ok(),
                    None => None,
                };
                let pricing = llm_provider_pricing_list(&state).await.unwrap_or_default();
                let families = llm_catalog_families(&state).await.unwrap_or_default();
                (statuses, health, pricing, families)
            },
            move |this, (statuses, health, pricing, families), cx| {
                if this.reload_seq != seq {
                    return;
                }
                this.statuses = statuses
                    .into_iter()
                    .map(|s| (s.provider_id.clone(), s))
                    .collect();
                this.provider_health = health;
                this.provider_pricing = pricing
                    .into_iter()
                    .map(|p| (p.provider_id.clone(), p))
                    .collect();
                if !families.is_empty() {
                    this.catalog_families = families;
                }
                cx.notify();
            },
        );
        self.reload_status_task = Some(status_task);
    }

    pub fn select_provider(&mut self, id: String, _window: &mut Window, cx: &mut Context<Self>) {
        self.selection = LeftSelection::Provider(id);
        self.provider_tab = ProviderTab::Overview;
        self.config_form = None;
        self.selected_models.clear();
        self.status_msg = None;
        self.adding_key_open = false;

        self.adding_model_open = false;
        self.revealed_provider_key = None;
        self.reveal_gen = self.reveal_gen.wrapping_add(1);
        self.balance_gen = self.balance_gen.wrapping_add(1);
        self.models_gen = self.models_gen.wrapping_add(1);
        self.refreshing_balance = false;
        self.refreshing_models = false;
        self.models_page = 0;
        self.reload_all(cx);
    }

    pub fn ensure_config_form(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .config_form
            .as_ref()
            .is_some_and(|f| f.read(cx).provider_id() == id)
        {
            return;
        }
        if let Some(pv) = self.providers.iter().find(|p| p.provider.id == id).cloned() {
            let parent = cx.entity().clone();
            self.config_form =
                Some(cx.new(|cx| detail_config::ProviderConfigForm::new(parent, pv, window, cx)));
        }
    }

    pub fn open_bench(
        &mut self,
        provider_id: Option<String>,
        models: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = LeftSelection::Bench;
        if let Some(b) = &self.bench_view {
            b.update(cx, |bv, cx| bv.focus_provider(provider_id, models, cx));
        } else {
            let parent = cx.entity().clone();
            self.bench_view =
                Some(cx.new(|cx| bench::BenchView::new(parent, provider_id, models, window, cx)));
        }
        cx.notify();
    }

    pub fn open_sniff_sheet(
        &mut self,
        resniff_provider_id: Option<String>,
        initial_url: Option<String>,
        initial_preset: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.sniff_modal.take() {
            prev.update(cx, |s, cx| s.cancel_sniff(cx));
        }
        let parent = cx.entity().clone();
        let presets = self.presets.clone();
        let (resniff_url, resniff_name) = resniff_provider_id
            .as_deref()
            .and_then(|id| self.providers.iter().find(|p| p.provider.id == id))
            .map(|p| {
                (
                    Some(p.provider.base_url.clone()),
                    Some(p.provider.name.clone()),
                )
            })
            .unwrap_or((initial_url, None));
        let modal_ent = cx.new(|cx| {
            sniff_sheet::SniffProviderSheet::new(
                parent,
                presets,
                resniff_provider_id,
                resniff_url,
                resniff_name,
                initial_preset,
                window,
                cx,
            )
        });
        self.sniff_modal = Some(modal_ent);
        cx.notify();
    }
}
