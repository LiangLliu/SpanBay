//! View model state and query/filter helpers for `UsageView`.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::{Context, Entity, Subscription, Task, WeakEntity};
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::llm::capture::ApiClientDraft;
use spanbay_desktop::core::llm::status::ProviderStatusDto;
use spanbay_desktop::core::llm::usage::{
    UsageGroup, UsageLatencyMode, UsageQuery, UsageRow, UsageSource, UsageSummary,
};
use spanbay_desktop::core::llm::{
    providers::Provider,
    records::{
        CaptureStats, GatewayClient, LogFilter, ProviderKey, ProviderModel, RequestLogEntry,
        StatusClass,
    },
    store::UsageFailure,
};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::core::{
    app::{AppState, LogDetailDto, llm_log_search_bodies_impl},
    time,
};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::time::local_tz_offset_minutes;

use crate::bridge::{TaskBag, runtime};
use crate::ui::{InputState, Tone};
use crate::views::settings::catalog::CatalogTab;

pub use super::types::{
    BreakdownDim, CallsQuickFilter, ChartMetric, RangePreset, UsageViewTab, fmt_compact,
    fmt_cost_map, fmt_cost_micro, fmt_latency, is_failed_over, latency_totals, source_label,
};

#[derive(Debug, Clone)]
pub enum UsageModal {
    ClearLogs { count: u64 },
    ClearCaptures { stats: CaptureStats },
}

#[derive(Debug, Clone)]
pub enum UsageHandoff {
    OpenGatewayAccess,
    OpenCatalog {
        tab: CatalogTab,
        query: Option<String>,
    },
    OpenAiRequest(Box<ApiClientDraft>),
    /// "Ask agent": open a chat with `prompt` and `context` as a context chip.
    AskAgent {
        title: String,
        prompt: &'static str,
        context: ContextRef,
    },
}

const LIVE_REFRESH_INTERVAL: Duration = Duration::from_millis(1_500);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

/// Task slots and live-refresh throttling state for [`UsageView`].
pub struct UsageTaskState {
    pub pending_open_detail: Option<LogDetailDto>,
    pub rendered_since_live_refresh: bool,
    pub live_dirty_while_hidden: bool,
    pub live_needs_logs: bool,
    pub live_needs_analytics: bool,
    pub search_epoch: u64,
    pub catalog_task: Option<Task<()>>,
    pub analytics_task: Option<Task<()>>,
    pub logs_page_task: Option<Task<()>>,
    pub search_task: Option<Task<()>>,
    pub live_refresh_task: Option<Task<()>>,
    pub drawer_load_task: Option<Task<()>>,
    pub pending_tasks: TaskBag,
}

impl Default for UsageTaskState {
    fn default() -> Self {
        Self {
            pending_open_detail: None,
            rendered_since_live_refresh: true,
            live_dirty_while_hidden: false,
            live_needs_logs: false,
            live_needs_analytics: false,
            search_epoch: 0,
            catalog_task: None,
            analytics_task: None,
            logs_page_task: None,
            search_task: None,
            live_refresh_task: None,
            drawer_load_task: None,
            pending_tasks: TaskBag::default(),
        }
    }
}

pub struct UsageView {
    pub lang: Language,
    pub active_tab: UsageViewTab,
    pub range: RangePreset,
    pub scope_provider_id: Option<String>,
    pub filter_source: Option<UsageSource>,
    pub filter_model: Option<String>,
    pub filter_key_id: Option<String>,
    pub filter_client_id: Option<String>,
    pub chart_metric: ChartMetric,
    pub selected_currency: Option<String>,
    pub breakdown_dim: BreakdownDim,
    pub calls_quick: CallsQuickFilter,
    pub calls_search_input: Entity<InputState>,
    pub body_match_ids: Option<HashSet<i64>>,
    pub body_searching: bool,

    // Loaded catalogs & analytics.
    pub providers: Vec<Provider>,
    pub provider_statuses: HashMap<String, ProviderStatusDto>,
    pub provider_totals: HashMap<String, UsageRow>,
    pub keys: Vec<ProviderKey>,
    pub models: Vec<ProviderModel>,
    pub clients: Vec<GatewayClient>,
    pub summary: Option<UsageSummary>,
    pub latency_modes: Vec<UsageLatencyMode>,
    pub latency_by_day: HashMap<String, (u64, u64)>,
    pub latency_by_model: HashMap<(String, String), (u64, u64)>,
    pub failures: Vec<UsageFailure>,
    pub logs: Vec<RequestLogEntry>,
    pub calls_page: usize,
    pub calls_page_size: usize,
    pub calls_total: u64,
    pub calls_loading: bool,
    pub pending_live_logs: u64,
    pub breakdown_page: usize,
    pub capture_stats: Option<CaptureStats>,
    pub retention_days: u16,
    pub updated_at_ms: i64,

    pub active_modal: Option<UsageModal>,
    pub status_msg: Option<(Tone, String)>,
    pub pending_open_call_id: Option<i64>,
    pub pending_handoff: Cell<Option<UsageHandoff>>,
    pub llm_stream_task: Option<Task<()>>,
    pub tasks: UsageTaskState,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl UsageView {
    pub(super) fn track_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        on_done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&AppState) -> T + Send + 'static,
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
        Build: FnOnce(AppState) -> F,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.tasks.pending_tasks.spawn_async(cx, build, on_done);
    }

    /// Schedules a single-slot 1.5 s throttled refresh for live log batches, suppressed while
    /// the Usage module is hidden and re-armed as soon as it renders again.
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
            let _ = this.update(cx, |this, cx| {
                this.tasks.live_refresh_task = None;
                this.tasks.rendered_since_live_refresh = false;
                if std::mem::take(&mut this.tasks.live_needs_logs)
                    && this.calls_page == 0
                    && !this.body_searching
                {
                    this.reload_logs_page(false, cx);
                }
                if std::mem::take(&mut this.tasks.live_needs_analytics) {
                    this.reload_analytics_only(cx);
                }
            });
        }));
    }

    pub fn handle_calls_search_changed(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let raw = self.calls_search_input.read(cx).value().to_string();
        let body_term = raw
            .split_whitespace()
            .find_map(|tok| tok.strip_prefix("body:"))
            .map(str::to_owned);
        self.tasks.search_epoch = self.tasks.search_epoch.wrapping_add(1);
        let epoch = self.tasks.search_epoch;
        match body_term {
            Some(term) if !term.is_empty() => {
                self.body_searching = true;
                self.calls_page = 0;
                cx.notify();
                self.tasks.search_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                    if !immediate {
                        cx.background_executor().timer(SEARCH_DEBOUNCE).await;
                    }
                    let rt = this
                        .update(cx, |this, cx| {
                            (this.tasks.search_epoch == epoch).then(|| runtime(cx))
                        })
                        .ok()
                        .flatten();
                    let Some(rt) = rt else {
                        return;
                    };
                    let state = rt.state_cloned();
                    let res = rt
                        .spawn_async(async move { llm_log_search_bodies_impl(&state, &term).await })
                        .await
                        .ok();
                    let _ = this.update(cx, |this, cx| {
                        if this.tasks.search_epoch != epoch {
                            return;
                        }
                        this.tasks.search_task = None;
                        this.body_searching = false;
                        if let Some(Ok(ids)) = res {
                            this.body_match_ids = Some(ids.into_iter().collect::<HashSet<_>>());
                        }
                        this.reload_logs_page(true, cx);
                    });
                }));
            }
            _ => {
                self.body_match_ids = None;
                self.body_searching = false;
                if immediate {
                    self.tasks.search_task = None;
                    self.reload_logs_page(true, cx);
                } else {
                    self.tasks.search_task =
                        Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
                            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
                            let _ = this.update(cx, |this, cx| {
                                if this.tasks.search_epoch != epoch {
                                    return;
                                }
                                this.tasks.search_task = None;
                                this.reload_logs_page(true, cx);
                            });
                        }));
                }
            }
        }
    }

    #[must_use]
    pub fn build_usage_query(&self, now_ms: i64, group_by: Vec<UsageGroup>) -> UsageQuery {
        let (from_ms, to_ms, bucket_minutes) = self.range.bounds(now_ms);
        let sources = self.filter_source.map_or_else(Vec::new, |s| vec![s]);
        UsageQuery {
            provider_id: self.scope_provider_id.clone(),
            key_id: self.filter_key_id.clone(),
            client_id: self.filter_client_id.clone(),
            from_ms,
            to_ms,
            group_by,
            sources,
            tz_offset_minutes: local_tz_offset_minutes(),
            bucket_minutes,
        }
    }

    #[must_use]
    pub fn provider_name(&self, id: &str) -> String {
        self.providers
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| id.to_owned())
    }

    #[must_use]
    pub fn client_name(&self, id: &str) -> String {
        self.clients
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| {
                if id.is_empty() {
                    Tr(self.lang).usage().usage_state_direct().to_owned()
                } else {
                    id.to_owned()
                }
            })
    }

    #[must_use]
    pub fn key_name(&self, id: &str) -> String {
        self.keys
            .iter()
            .find(|k| k.id == id)
            .map(|k| k.name.clone())
            .unwrap_or_else(|| id.to_owned())
    }

    #[must_use]
    pub fn active_currency(&self) -> String {
        if let Some(c) = &self.selected_currency {
            return c.clone();
        }
        self.summary
            .as_ref()
            .and_then(|s| s.currencies.first().cloned())
            .unwrap_or_else(|| "USD".to_owned())
    }

    /// Builds a server-side [`LogFilter`] matching every active Calls filter, time range,
    /// quick-filter chip, search token, and asynchronous `body:` match set.
    #[must_use]
    pub fn build_calls_log_filter(&self, search_raw: &str) -> LogFilter {
        let mut filter = LogFilter {
            source: self.filter_source.map(|s| s.as_str().to_owned()),
            provider_id: self.scope_provider_id.clone(),
            client_id: self.filter_client_id.clone(),
            key_id: self.filter_key_id.clone(),
            model: self.filter_model.clone(),
            ..LogFilter::default()
        };

        if self.range != RangePreset::All {
            let (from_ms, to_ms, _) = self.range.bounds(time::now_ms());
            filter.since_ms = Some(from_ms);
            filter.until_ms = Some(to_ms);
        }

        match self.calls_quick {
            CallsQuickFilter::All => {}
            CallsQuickFilter::FailedOnly => filter.failed_only = true,
            CallsQuickFilter::FailedOver => filter.status_class = Some(StatusClass::FailedOver),
            CallsQuickFilter::WithTools => filter.with_tools = true,
        }

        if let Some(ids) = &self.body_match_ids {
            let mut list: Vec<i64> = ids.iter().copied().collect();
            list.sort_unstable();
            filter.ids = Some(list);
        }

        for raw_tok in search_raw.split_whitespace() {
            let tok = raw_tok.to_ascii_lowercase();
            if tok == "is:failed" {
                filter.failed_only = true;
            } else if tok == "is:failover" {
                filter.status_class = Some(StatusClass::FailedOver);
            } else if let Some(v) = tok.strip_prefix("source:") {
                if !v.is_empty() {
                    if let Some(existing) = &filter.source
                        && !existing.eq_ignore_ascii_case(v)
                    {
                        filter.ids = Some(Vec::new());
                    } else {
                        filter.source = Some(v.to_owned());
                    }
                }
            } else if let Some(v) = tok.strip_prefix("model:") {
                if !v.is_empty() {
                    filter.model_contains = Some(v.to_owned());
                }
            } else if let Some(v) = tok.strip_prefix("run:") {
                if !v.is_empty() {
                    filter.run_id_contains = Some(v.to_owned());
                }
            } else if tok.starts_with("body:") {
                // Handled asynchronously via `body_match_ids` -> `filter.ids`.
            } else {
                filter.search_terms.push(tok);
            }
        }

        filter
    }
}
