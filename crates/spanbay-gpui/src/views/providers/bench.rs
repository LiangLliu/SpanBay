//! Model Test Bench (`BenchView` entity):
//! State management, streaming `ChannelSink<ProbeEvent>` runner, live cost estimation,
//! stop/retry, and Apply Results + Undo. Rendering lives in `bench_table.rs`.

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, Subscription, Task, Window};
use spanbay_desktop::core::app::{
    ProbeApplyPreviewDto, ProbeCellDto, ProbeEstimateDto, ProbeExportFilter, ProbeExportFormat,
    ProbeItem, ProbeRunInput, ProbeSummary, llm_key_list, llm_model_list, llm_probe_apply,
    llm_probe_apply_preview, llm_probe_apply_undo, llm_probe_export, llm_probe_results,
    llm_provider_list, settings_get,
};
use spanbay_desktop::core::llm::probe::plan::{CheckSelection, CheckSet};
use spanbay_desktop::core::llm::probe::{ProbeStatus, ProbeTest};
use spanbay_desktop::core::llm::{
    probe::ProbeResult,
    providers::Provider,
    records::{ProviderKey, ProviderModel},
};
use spanbay_desktop::services::SaveFileSpec;

use crate::bridge::{runtime, spawn_blocking_into};
use crate::ui::{InputEvent, InputState, Tone};

use super::ProvidersView;
use super::bench_table::render_bench;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum BenchFilter {
    #[default]
    All,
    Failed,
    Slow,
}

pub struct BenchView {
    pub(super) parent: Entity<ProvidersView>,
    pub(super) providers: Vec<Provider>,
    pub(super) keys: Vec<ProviderKey>,
    pub(super) models: Vec<ProviderModel>,
    pub(super) selected_provider_id: Option<String>,
    pub(super) selected_key_id: Option<String>,
    pub(super) check_set: CheckSet,
    pub(crate) concurrency: u8,
    pub(super) include_disabled: bool,
    pub(super) filter: BenchFilter,
    pub(super) bench_page: usize,
    pub(super) bench_page_size: usize,
    pub(super) search_input: Entity<InputState>,
    pub(crate) probe_timeout_input: Entity<InputState>,
    pub(crate) probe_prompt_input: Entity<InputState>,
    pub(super) probe_options_error: Option<String>,
    pub(super) selected_models: BTreeSet<String>,
    /// `(model_id, test_name) -> ProbeCellDto` for the active or loaded run.
    pub(crate) cells: BTreeMap<(String, String), ProbeCellDto>,
    pub(super) estimate: Option<ProbeEstimateDto>,
    pub(crate) estimate_task: Option<Task<()>>,
    pub(crate) reload_task: Option<Task<()>>,
    pub(super) estimate_generation: u64,
    pub(crate) run_generation: u64,
    pub(super) pending_cost_confirm: Option<Option<String>>,
    pub(super) pending_apply_preview: Option<ProbeApplyPreviewDto>,
    pub(crate) running: bool,
    pub(crate) cancel_token: Option<String>,
    pub(crate) run_id: Option<String>,
    pub(crate) progress_done: u32,
    pub(crate) progress_total: u32,
    pub(super) last_summary: Option<ProbeSummary>,
    pub(super) last_apply_id: Option<String>,
    pub(super) selected_cell: Option<(String, String)>,
    pub(super) flash: Option<(Tone, String)>,
    _subscriptions: Vec<Subscription>,
    pub(super) _stream_task: Option<Task<()>>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}

impl BenchView {
    pub fn new(
        parent: Entity<ProvidersView>,
        initial_provider: Option<String>,
        initial_models: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prov_cfg = settings_get(runtime(cx).state()).ai.providers;
        let init_conc = prov_cfg.probe_concurrency.clamp(1, 2);
        let probe_timeout_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(prov_cfg.probe_timeout_s.to_string())
                .placeholder("30")
        });
        let probe_prompt_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(prov_cfg.default_test_prompt.clone())
                .placeholder("Reply with the single word: pong")
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::ui::tr(cx).providers().prov_bench_search_models())
        });
        let sub = cx.subscribe(&search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.bench_page = 0;
                cx.notify();
            }
        });
        let mut view = Self {
            parent,
            providers: Vec::new(),
            keys: Vec::new(),
            models: Vec::new(),
            selected_provider_id: initial_provider,
            selected_key_id: None,
            check_set: CheckSet::Quick,
            concurrency: init_conc,
            include_disabled: false,
            filter: BenchFilter::All,
            bench_page: 0,
            bench_page_size: 50,
            search_input,
            probe_timeout_input,
            probe_prompt_input,
            probe_options_error: None,
            selected_models: initial_models.into_iter().collect(),
            cells: BTreeMap::new(),
            estimate: None,
            estimate_task: None,
            reload_task: None,
            estimate_generation: 0,
            run_generation: 0,
            pending_cost_confirm: None,
            pending_apply_preview: None,
            running: false,
            cancel_token: None,
            run_id: None,
            progress_done: 0,
            progress_total: 0,
            last_summary: None,
            last_apply_id: None,
            selected_cell: None,
            flash: None,
            _subscriptions: vec![sub],
            _stream_task: None,
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        view.reload(cx);
        view
    }

    pub(super) fn reset_provider_run_state(&mut self, cx: &mut Context<Self>) {
        self.run_generation = self.run_generation.wrapping_add(1);
        if self.running {
            self.stop_run(cx);
            self.running = false;
            self.cancel_token = None;
            self._stream_task = None;
        }
        self.cells.clear();
        self.selected_cell = None;
        self.run_id = None;
        self.progress_done = 0;
        self.progress_total = 0;
        self.last_summary = None;
        self.pending_apply_preview = None;
    }

    pub fn focus_provider(
        &mut self,
        provider_id: Option<String>,
        models: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(pid) = provider_id {
            if self.selected_provider_id.as_deref() != Some(pid.as_str()) {
                self.reset_provider_run_state(cx);
            }
            self.selected_provider_id = Some(pid);
            self.selected_key_id = None;
            self.bench_page = 0;
        }
        if !models.is_empty() {
            self.selected_models = models.into_iter().collect();
        }
        self.reload(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.estimate_generation = self.estimate_generation.wrapping_add(1);
        self.estimate_task = None;
        self.estimate = None;
        self.pending_cost_confirm = None;
        let task = spawn_blocking_into(
            cx,
            |state| {
                let providers = llm_provider_list(state).unwrap_or_default();
                let keys = llm_key_list(state, None).unwrap_or_default();
                let models = llm_model_list(state, None).unwrap_or_default();
                let results = llm_probe_results(state, None).unwrap_or_default();
                (providers, keys, models, results)
            },
            |this, (providers, keys, models, results), cx| {
                this.reload_task = None;
                if this.selected_provider_id.is_none() {
                    this.selected_provider_id = providers.first().map(|p| p.id.clone());
                }
                this.providers = providers;
                this.keys = keys;
                this.models = models;
                this.hydrate_stored_results(&results);
                this.recompute_estimate(cx);
                cx.notify();
            },
        );
        self.reload_task = Some(task);
    }

    fn hydrate_stored_results(&mut self, results: &[ProbeResult]) {
        let Some(pid) = &self.selected_provider_id else {
            return;
        };
        let key_ids: BTreeSet<&str> = self
            .keys
            .iter()
            .filter(|k| &k.provider_id == pid)
            .map(|k| k.id.as_str())
            .collect();
        if self.running {
            return;
        }
        self.cells.clear();
        for res in results {
            if !key_ids.contains(res.key_id.as_str()) {
                continue;
            }
            let Some(test) = parse_probe_test(&res.test) else {
                continue;
            };
            let status = if res.ok {
                ProbeStatus::Ready
            } else {
                match res.status_word.as_str() {
                    "rejected" => ProbeStatus::Rejected,
                    "rate_limited" => ProbeStatus::RateLimited,
                    "unreachable" => ProbeStatus::Unreachable,
                    "unsupported" => ProbeStatus::Unsupported,
                    "not_observed" => ProbeStatus::NotObserved,
                    "skipped" => ProbeStatus::Skipped,
                    "timed_out" => ProbeStatus::TimedOut,
                    _ => ProbeStatus::InvalidResponse,
                }
            };
            let entry_key = (res.model_id.clone(), res.test.clone());
            let should_replace = self
                .cells
                .get(&entry_key)
                .and_then(|c| c.result.as_ref())
                .is_none_or(|old| res.checked_at_ms >= old.checked_at_ms);
            if should_replace {
                self.cells.insert(
                    entry_key,
                    ProbeCellDto {
                        provider_id: pid.clone(),
                        key_id: res.key_id.clone(),
                        model_id: res.model_id.clone(),
                        test,
                        status,
                        reason: res.message.clone(),
                        skip: None,
                        result: Some(res.clone()),
                    },
                );
            }
        }
    }

    pub(super) fn build_run_input(
        &self,
        retry_of: Option<String>,
        confirmed_cost: bool,
    ) -> Option<ProbeRunInput> {
        let pid = self.selected_provider_id.as_ref()?;
        let active_keys: Vec<&ProviderKey> = self
            .keys
            .iter()
            .filter(|k| {
                &k.provider_id == pid
                    && k.enabled
                    && self
                        .selected_key_id
                        .as_deref()
                        .is_none_or(|sel| sel == k.id)
            })
            .collect();
        let first_key = active_keys.first()?;
        let target_models: Vec<String> = if !self.selected_models.is_empty() {
            self.selected_models.iter().cloned().collect()
        } else {
            self.models
                .iter()
                .filter(|m| &m.provider_id == pid && (self.include_disabled || m.enabled))
                .map(|m| m.model_id.clone())
                .collect()
        };
        let items: Vec<ProbeItem> = if retry_of.is_some() {
            Vec::new()
        } else {
            target_models
                .into_iter()
                .take(100)
                .map(|model_id| ProbeItem {
                    key_id: first_key.id.clone(),
                    model_id,
                })
                .collect()
        };
        if retry_of.is_none() && items.is_empty() {
            return None;
        }
        Some(ProbeRunInput {
            items,
            checks: CheckSelection::Set {
                set: self.check_set,
            },
            protocol: None,
            concurrency: Some(self.concurrency),
            retry_of,
            remaining_of: None,
            confirmed_cost,
        })
    }

    pub(super) fn open_apply_preview(&mut self, cx: &mut Context<Self>) {
        let Some(rid) = self.run_id.clone() else {
            return;
        };
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_probe_apply_preview(state, &rid),
            |this, res, cx| {
                match res {
                    Ok(preview) => this.pending_apply_preview = Some(preview),
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn confirm_apply_results(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.pending_apply_preview.take() else {
            return;
        };
        let rid = preview.run_id;
        let sel = preview.default_selection;
        let parent = self.parent.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_probe_apply(state, &rid, &sel),
            move |this, res, cx| {
                match res {
                    Ok(rep) => {
                        this.last_apply_id = rep.apply_id;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_applied_enabled_disabled_created(
                                    rep.enabled.len(),
                                    rep.disabled.len(),
                                    rep.created.len(),
                                ),
                            cx,
                        );
                        parent.update(cx, |p, cx| p.reload_all(cx));
                    }
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn export_probe_results(
        &mut self,
        format: ProbeExportFormat,
        cx: &mut Context<Self>,
    ) {
        let Some(rid) = self.run_id.clone() else {
            return;
        };
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_probe_export(state, &rid, &ProbeExportFilter::default(), format),
            move |this, res, cx| match res {
                Ok(file) => {
                    let spec = SaveFileSpec {
                        file_name: Some(file.file_name),
                        ..Default::default()
                    };
                    let bytes = file.bytes;
                    crate::ui::prompt_save_file(cx, spec, move |this, dest, cx| {
                        this.write_export(dest, bytes, cx);
                    });
                }
                Err(e) => {
                    this.flash = Some((Tone::Danger, e.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    fn write_export(&mut self, dest: std::path::PathBuf, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |_| {
                std::fs::write(&dest, bytes).map_err(|e| {
                    spanbay_desktop::core::error::AppError::io(format!("export write failed: {e}"))
                })?;
                Ok::<_, spanbay_desktop::core::error::AppError>(dest.display().to_string())
            },
            move |this, res, cx| {
                match res {
                    Ok(path) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_exported_report_to(path),
                            cx,
                        );
                    }
                    Err(e) => this.flash = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn undo_apply(&mut self, cx: &mut Context<Self>) {
        let Some(aid) = self.last_apply_id.clone() else {
            return;
        };
        let parent = self.parent.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_probe_apply_undo(state, &aid),
            move |this, res, cx| {
                match res {
                    Ok(u) => {
                        this.last_apply_id = None;
                        this.flash = Some((
                            Tone::Neutral,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_undone_models_restored(u.restored.len()),
                        ));
                        parent.update(cx, |p, cx| p.reload_all(cx));
                    }
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}

impl Render for BenchView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_bench(self, cx)
    }
}

fn parse_probe_test(s: &str) -> Option<ProbeTest> {
    match s {
        "connectivity" => Some(ProbeTest::Connectivity),
        "auth" => Some(ProbeTest::Auth),
        "models" => Some(ProbeTest::Models),
        "chat" => Some(ProbeTest::Chat),
        "stream" => Some(ProbeTest::Stream),
        "tools" => Some(ProbeTest::Tools),
        "json_schema" => Some(ProbeTest::JsonSchema),
        "vision" => Some(ProbeTest::Vision),
        "reasoning" => Some(ProbeTest::Reasoning),
        "cache" => Some(ProbeTest::Cache),
        "embeddings" => Some(ProbeTest::Embeddings),
        "search" => Some(ProbeTest::Search),
        "pdf" => Some(ProbeTest::Pdf),
        "decision" => Some(ProbeTest::Decision),
        "context" => Some(ProbeTest::Context),
        _ => None,
    }
}

pub(super) const fn test_key_name(t: ProbeTest) -> &'static str {
    match t {
        ProbeTest::Connectivity => "connectivity",
        ProbeTest::Auth => "auth",
        ProbeTest::Models => "models",
        ProbeTest::Chat => "chat",
        ProbeTest::Stream => "stream",
        ProbeTest::Tools => "tools",
        ProbeTest::JsonSchema => "json_schema",
        ProbeTest::Vision => "vision",
        ProbeTest::Reasoning => "reasoning",
        ProbeTest::Cache => "cache",
        ProbeTest::Embeddings => "embeddings",
        ProbeTest::Search => "search",
        ProbeTest::Pdf => "pdf",
        ProbeTest::Decision => "decision",
        ProbeTest::Context => "context",
    }
}
