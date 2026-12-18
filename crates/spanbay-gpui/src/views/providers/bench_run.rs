//! Model Test Bench probe execution: live cost estimation, run/stop, and confirmation gating.
//!
//! Split out of `bench.rs` to keep every view file within the 600 non-test line budget.

use gpui_kit::Context;

use spanbay_desktop::core::app::{ProbeEvent, llm_probe_estimate, llm_probe_run};
use spanbay_desktop::streams::ChannelSink;

use super::bench::{BenchView, test_key_name};
use crate::bridge::{runtime, spawn_async_into, subscribe_stream_into};
use crate::ui::Tone;

impl BenchView {
    pub(super) fn recompute_estimate(&mut self, cx: &mut Context<Self>) {
        self.estimate_generation = self.estimate_generation.wrapping_add(1);
        let generation = self.estimate_generation;
        self.estimate_task = None;
        self.estimate = None;
        self.pending_cost_confirm = None;
        let Some(input) = self.build_run_input(None, false) else {
            cx.notify();
            return;
        };
        self.estimate_task = Some(spawn_async_into(
            cx,
            move |state| async move { llm_probe_estimate(&state, input).await },
            move |this, result, cx| {
                if this.estimate_generation != generation {
                    return;
                }
                this.estimate_task = None;
                match result {
                    Ok(estimate) => this.estimate = Some(estimate),
                    Err(error) => this.flash = Some((Tone::Danger, error.message().to_owned())),
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    pub(super) fn request_start_run(&mut self, retry_of: Option<String>, cx: &mut Context<Self>) {
        if self.running || self.reload_task.is_some() || self.estimate_task.is_some() {
            return;
        }
        if retry_of.is_none() && self.estimate.as_ref().is_some_and(|e| e.needs_confirmation) {
            self.pending_cost_confirm = Some(retry_of);
            cx.notify();
            return;
        }
        self.start_run(retry_of, false, cx);
    }

    pub(super) fn start_run(
        &mut self,
        retry_of: Option<String>,
        confirmed_cost: bool,
        cx: &mut Context<Self>,
    ) {
        if self.running || self.reload_task.is_some() || self.estimate_task.is_some() {
            return;
        }
        self.pending_cost_confirm = None;
        let Some(input) = self.build_run_input(retry_of, confirmed_cost) else {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx)
                    .providers()
                    .prov_bench_need_key_and_model()
                    .into(),
            ));
            cx.notify();
            return;
        };
        let tok = format!("probe-{}", spanbay_desktop::core::time::now_ms());
        self.run_generation = self.run_generation.wrapping_add(1);
        let run_gen = self.run_generation;
        self.running = true;
        self.cancel_token = Some(tok.clone());
        self.progress_done = 0;
        self.progress_total = 0;
        self.last_summary = None;
        self.flash = None;
        cx.notify();

        let Some(provider_check) = self.selected_provider_id.clone() else {
            return;
        };
        let stream_provider = provider_check.clone();
        let (sink, rx) = ChannelSink::<ProbeEvent>::pair();
        self._stream_task = Some(subscribe_stream_into(cx, rx, 24, move |this, batch, cx| {
            if this.run_generation != run_gen
                || this.selected_provider_id.as_deref() != Some(stream_provider.as_str())
            {
                return;
            }
            for ev in batch {
                match ev {
                    ProbeEvent::RunStarted { run_id, total, .. } => {
                        this.run_id = Some(run_id);
                        this.progress_total = total;
                    }
                    ProbeEvent::Cell { cell, .. } => {
                        let key = (cell.model_id.clone(), test_key_name(cell.test).to_owned());
                        this.cells.insert(key, cell);
                    }
                    ProbeEvent::Progress { done, total } => {
                        this.progress_done = done;
                        this.progress_total = total;
                    }
                    ProbeEvent::RunFinished { summary } => {
                        this.run_id = Some(summary.run_id.clone());
                        this.last_summary = Some(summary);
                    }
                }
            }
            cx.notify();
        }));

        let parent = self.parent.clone();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { llm_probe_run(&state, input, Some(tok), &sink).await },
            move |this, res, cx| {
                if this.run_generation != run_gen
                    || this.selected_provider_id.as_deref() != Some(provider_check.as_str())
                {
                    return;
                }
                this.running = false;
                this.cancel_token = None;
                this._stream_task = None;
                match res {
                    Ok(summary) => {
                        this.run_id = Some(summary.run_id.clone());
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_done_passed_failed_rate_limited(
                                    summary.passed,
                                    summary.failed,
                                    summary.rate_limited,
                                ),
                            cx,
                        );
                        this.last_summary = Some(summary);
                        parent.update(cx, |p, cx| p.reload_all(cx));
                    }
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn stop_run(&mut self, cx: &mut Context<Self>) {
        if let Some(tok) = self.cancel_token.clone() {
            runtime(cx).state().cancellations.cancel(&tok);
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
mod bench_confirm_tests {
    use std::sync::Arc;

    use gpui_kit::{AppContext as _, TestAppContext};
    use spanbay_desktop::core::app::settings_get;
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;
    use crate::views::providers::ProvidersView;
    use crate::views::providers::bench::BenchView;

    #[gpui_kit::test]
    fn recompute_and_reload_clear_stale_cost_confirm_and_block_start_while_loading(
        cx: &mut TestAppContext,
    ) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let settings = settings_get(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
        });
        let (bench, visual) = cx.add_window_view(|window, cx| {
            let parent = cx.new(|cx| ProvidersView::new(window, cx));
            BenchView::new(parent, None, Vec::new(), window, cx)
        });
        visual.update(|_, cx| {
            bench.update(cx, |this, cx| {
                // Stale cost-confirm banner must clear on recompute_estimate().
                this.pending_cost_confirm = Some(None);
                this.recompute_estimate(cx);
                assert!(
                    this.pending_cost_confirm.is_none(),
                    "recompute_estimate must clear stale pending_cost_confirm"
                );

                // Stale cost-confirm banner must clear on reload(), and start_run() must refuse
                // to launch while reload_task is in flight.
                this.pending_cost_confirm = Some(None);
                this.reload(cx);
                assert!(
                    this.pending_cost_confirm.is_none(),
                    "reload must clear stale pending_cost_confirm"
                );
                assert!(this.reload_task.is_some());
                this.start_run(None, true, cx);
                assert!(
                    !this.running,
                    "start_run must not start while reload_task is in flight"
                );
            });
        });
    }
}
