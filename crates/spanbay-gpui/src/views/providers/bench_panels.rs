//! Confirmation banners and zero-layout-shift bottom status/cell-detail docks for `BenchView`.

use gpui_kit::{
    Context, Div, Entity, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window,
    div, px,
};
use spanbay_desktop::core::app::{settings_reset_section_impl, settings_update_impl};
use spanbay_desktop::core::llm::store::ProviderKey;
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

use crate::bridge::spawn_blocking_into;
use crate::ui::{
    Anchor, Tone, UiIcon, alert_banner, badge, btn_ghost, btn_icon, btn_primary, h_row,
    number_field, palette, popover, progress_bar, section_heading, select_dropdown, select_pill,
    text_input, to_hsla, v_col,
};

use super::bench::BenchView;
use super::format::{format_probe_status, format_probe_test};

pub(super) fn render_key_picker(
    view: &BenchView,
    enabled_keys: &[ProviderKey],
    ent: Entity<BenchView>,
    cx: &mut Context<BenchView>,
) -> impl gpui_kit::IntoElement + use<> {
    let cur_key_name = view
        .selected_key_id
        .as_ref()
        .and_then(|kid| enabled_keys.iter().find(|k| &k.id == kid))
        .map(|k| k.name.clone())
        .unwrap_or_else(|| {
            crate::ui::tr(cx)
                .providers()
                .prov_bench_panels_auto_key()
                .into()
        });
    let mut key_opts: Vec<(SharedString, Option<String>)> = vec![(
        SharedString::from(crate::ui::tr(cx).providers().prov_bench_panels_auto_key_2()),
        None,
    )];
    for k in enabled_keys {
        key_opts.push((SharedString::from(k.name.clone()), Some(k.id.clone())));
    }
    select_dropdown(
        "bench-key",
        cur_key_name,
        view.selected_key_id.is_some(),
        210.0,
        key_opts,
        view.selected_key_id.clone(),
        move |kid, _, cx| {
            ent.update(cx, |this, cx| {
                this.selected_key_id = kid;
                this.recompute_estimate(cx);
                cx.notify();
            });
        },
        cx,
    )
    .anchor(Anchor::TopLeft)
}

impl BenchView {
    /// Updates probe concurrency (capped at `1..=2` matching backend `MAX_PER_PROVIDER`) and
    /// persists it to `ai.providers.probe_concurrency`.
    pub fn set_concurrency(&mut self, c: u8, cx: &mut Context<Self>) {
        let clamped = c.clamp(1, 2);
        self.concurrency = clamped;
        let patch = serde_json::json!({ "providers": { "probe_concurrency": clamped } });
        let task = spawn_blocking_into(
            cx,
            move |state| settings_update_impl(state, CoreSection::Ai, &patch),
            |this, res, cx| {
                if let Err(err) = res {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
        self._tasks.push(task);
        cx.notify();
    }

    pub fn save_probe_options(&mut self, cx: &mut Context<Self>) -> bool {
        let pr = crate::ui::tr(cx).providers();
        let raw_timeout = self.probe_timeout_input.read(cx).value().trim().to_owned();
        let Ok(timeout_s) = raw_timeout.parse::<u16>() else {
            self.probe_options_error = Some(pr.prov_bench_options_err_timeout().into());
            cx.notify();
            return false;
        };
        if !(5..=300).contains(&timeout_s) {
            self.probe_options_error = Some(pr.prov_bench_options_err_timeout().into());
            cx.notify();
            return false;
        }
        let prompt = self.probe_prompt_input.read(cx).value().to_string();
        let trimmed = prompt.trim();
        if trimmed.is_empty() || prompt.len() > 2_000 {
            self.probe_options_error = Some(pr.prov_bench_options_err_prompt().into());
            cx.notify();
            return false;
        }
        self.probe_options_error = None;
        let patch = serde_json::json!({
            "providers": {
                "probe_timeout_s": timeout_s,
                "default_test_prompt": prompt,
            }
        });
        let task = spawn_blocking_into(
            cx,
            move |state| settings_update_impl(state, CoreSection::Ai, &patch),
            |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.flash = Some((
                            Tone::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_options_saved()
                                .into(),
                        ));
                    }
                    Err(err) => {
                        this.probe_options_error = Some(err.message().to_owned());
                    }
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
        cx.notify();
        true
    }

    pub fn reset_probe_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.probe_options_error = None;
        let defaults = spanbay_desktop::core::model::settings::AiProvidersSettings::default();
        self.probe_timeout_input.update(cx, |i, cx| {
            i.set_value(defaults.probe_timeout_s.to_string(), window, cx)
        });
        self.probe_prompt_input.update(cx, |i, cx| {
            i.set_value(defaults.default_test_prompt.clone(), window, cx)
        });
        let task = spawn_blocking_into(
            cx,
            |state| {
                settings_reset_section_impl(
                    state,
                    CoreSection::Ai,
                    Some(vec![
                        "providers.probe_timeout_s".to_owned(),
                        "providers.default_test_prompt".to_owned(),
                    ]),
                )
            },
            |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.flash = Some((
                            Tone::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_options_saved()
                                .into(),
                        ));
                    }
                    Err(err) => this.probe_options_error = Some(err.message().to_owned()),
                }
                cx.notify();
            },
        );
        self._tasks.push(task);
        cx.notify();
    }
}

pub(super) fn render_conc_picker(
    view: &BenchView,
    ent: Entity<BenchView>,
    cx: &mut Context<BenchView>,
) -> impl gpui_kit::IntoElement + use<> {
    let cur_conc = view.concurrency.clamp(1, 2);
    let conc_opts: Vec<(SharedString, u8)> = [1u8, 2]
        .into_iter()
        .map(|c| {
            (
                SharedString::from(
                    crate::ui::tr(cx)
                        .providers()
                        .prov_bench_panels_concurrent(c),
                ),
                c,
            )
        })
        .collect();
    select_dropdown(
        "bench-conc",
        crate::ui::tr(cx)
            .providers()
            .prov_bench_panels_label(cur_conc),
        false,
        130.0,
        conc_opts,
        cur_conc,
        move |c, _, cx| {
            ent.update(cx, |this, cx| this.set_concurrency(c, cx));
        },
        cx,
    )
    .anchor(Anchor::TopLeft)
}

pub(super) fn render_probe_options_popover(
    view: &BenchView,
    ent: Entity<BenchView>,
    cx: &mut Context<BenchView>,
) -> impl gpui_kit::IntoElement + use<> {
    let timeout_in = view.probe_timeout_input.clone();
    let prompt_in = view.probe_prompt_input.clone();
    let err_msg = view.probe_options_error.clone();
    let trigger_lbl = crate::ui::tr(cx).providers().prov_bench_options_btn();

    popover("bench-opts-pop")
        .anchor(Anchor::TopLeft)
        .trigger(select_pill("bench-opts-btn", trigger_lbl, false, cx))
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let pr = crate::ui::tr(pop_cx).providers();
            let cm = crate::ui::tr(pop_cx).common();
            let e_save = ent.clone();
            let e_reset = ent.clone();
            let ph_save = pop_cx.entity().clone();
            v_col()
                .w(px(300.0))
                .gap(px(10.0))
                .p(px(4.0))
                .child(section_heading(pr.prov_bench_options_title(), pop_cx))
                .child(
                    v_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(pop_p.muted))
                                .child(pr.prov_bench_options_timeout()),
                        )
                        .child(number_field(&timeout_in, Some("s"), 120.0, pop_cx)),
                )
                .child(
                    v_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(pop_p.muted))
                                .child(pr.prov_bench_options_prompt()),
                        )
                        .child(text_input(&prompt_in)),
                )
                .children(err_msg.clone().map(|err| {
                    div()
                        .text_xs()
                        .text_color(to_hsla(pop_p.bad))
                        .child(SharedString::from(err))
                }))
                .child(
                    h_row()
                        .justify_between()
                        .pt(px(4.0))
                        .child(
                            btn_ghost("bench-opts-reset", pr.prov_bench_options_reset()).on_click(
                                move |_, window, cx| {
                                    e_reset.update(cx, |this, cx| {
                                        this.reset_probe_options(window, cx)
                                    });
                                },
                            ),
                        )
                        .child(btn_primary("bench-opts-save", cm.save()).on_click(
                            move |_, window, cx| {
                                let ok = e_save.update(cx, |this, cx| this.save_probe_options(cx));
                                if ok {
                                    ph_save.update(cx, |st, cx| st.dismiss(window, cx));
                                }
                            },
                        )),
                )
        })
}

pub(super) fn render_confirm_banners(view: &BenchView, cx: &mut Context<BenchView>) -> Div {
    let mut confirm_banners = v_col().px(px(20.0)).gap(px(6.0));
    if let Some(retry_opt) = view.pending_cost_confirm.clone() {
        let est_summary = view
            .estimate
            .as_ref()
            .map(|e| e.summary.clone())
            .unwrap_or_default();
        confirm_banners = confirm_banners.child(alert_banner(
            Tone::Warning,
            crate::ui::tr(cx)
                .providers()
                .prov_bench_panels_this_benchmark_run_incurs_estimated(est_summary),
            Some(
                h_row()
                    .gap(px(6.0))
                    .child(
                        btn_ghost("bench-cost-cancel", crate::ui::tr(cx).common().cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_cost_confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        btn_primary(
                            "bench-cost-go",
                            crate::ui::tr(cx)
                                .providers()
                                .prov_bench_panels_confirm_run(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_run(retry_opt.clone(), true, cx);
                        })),
                    )
                    .into_any_element(),
            ),
            cx,
        ));
    }
    if let Some(prev) = &view.pending_apply_preview {
        let en = prev.plan.enable.len();
        let dis = prev.plan.disable.len();
        let cr = prev.plan.create.len();
        confirm_banners = confirm_banners.child(alert_banner(
            Tone::Accent,
            crate::ui::tr(cx)
                .providers()
                .prov_bench_panels_apply_probe_results_to_enable(&prev.provider_name, en, dis, cr),
            Some(
                h_row()
                    .gap(px(6.0))
                    .child(
                        btn_ghost("bench-app-cancel", crate::ui::tr(cx).common().cancel())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_apply_preview = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        btn_primary(
                            "bench-app-go",
                            crate::ui::tr(cx).providers().prov_bench_panels_apply(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_apply_results(cx);
                        })),
                    )
                    .into_any_element(),
            ),
            cx,
        ));
    }
    confirm_banners
}

pub(super) fn render_status_bar(view: &BenchView, cx: &mut Context<BenchView>) -> Option<Div> {
    if !(view.running || view.progress_total > 0 || view.flash.is_some()) {
        return None;
    }
    let p = palette(cx);
    let pct = if view.progress_total > 0 {
        (view.progress_done as f32 / view.progress_total as f32) * 100.0
    } else {
        0.0
    };
    let mut status_bar = v_col()
        .flex_shrink_0()
        .gap(px(6.0))
        .px(px(20.0))
        .py(px(9.0))
        .bg(to_hsla(p.pane))
        .border_t_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)));
    status_bar = status_bar.child(
        h_row()
            .justify_between()
            .gap(px(8.0))
            .child(
                h_row()
                    .gap(px(8.0))
                    .children((view.running || view.progress_total > 0).then(|| {
                        div().text_xs().child(SharedString::from(format!(
                            "{} {}/{}",
                            if view.running {
                                crate::ui::tr(cx).providers().prov_bench_panels_progress()
                            } else {
                                crate::ui::tr(cx).providers().prov_bench_panels_last_run()
                            },
                            view.progress_done,
                            view.progress_total
                        )))
                    }))
                    .children(
                        view.flash
                            .as_ref()
                            .map(|(tone, msg)| badge(msg.clone(), *tone, cx)),
                    ),
            )
            .children(view.last_summary.as_ref().map(|s| {
                badge(
                    format!("{} ok · {} err", s.passed, s.failed),
                    if s.failed == 0 {
                        Tone::Success
                    } else {
                        Tone::Warning
                    },
                    cx,
                )
            })),
    );
    if view.running || view.progress_total > 0 {
        status_bar = status_bar.child(progress_bar("bench-prog", pct));
    }
    Some(status_bar)
}

pub(super) fn render_cell_detail_bar(view: &BenchView, cx: &mut Context<BenchView>) -> Option<Div> {
    let (mid, ck) = view.selected_cell.as_ref()?;
    let cell = view.cells.get(&(mid.clone(), ck.clone()))?;
    let p = palette(cx);
    let (lbl, tone) = format_probe_status(cell.status, crate::ui::active_language(cx));
    let detail_line = cell
        .result
        .as_ref()
        .map(|r| {
            let mut parts: Vec<String> = Vec::new();
            if let Some(code) = r.status {
                parts.push(format!("HTTP {code}"));
            }
            if let Some(ms) = r.latency_ms {
                parts.push(format!("{ms}ms"));
            }
            if let Some(ttft) = r.ttft_ms {
                parts.push(format!("TTFT {ttft}ms"));
            }
            let msg = if r.message.is_empty() {
                cell.reason.as_str()
            } else {
                r.message.as_str()
            };
            if !msg.is_empty() {
                parts.push(msg.to_owned());
            }
            parts.join(" · ")
        })
        .unwrap_or_else(|| cell.reason.clone());
    Some(
        h_row()
            .flex_shrink_0()
            .justify_between()
            .gap(px(8.0))
            .px(px(20.0))
            .py(px(9.0))
            .bg(to_hsla(p.pane))
            .border_t_1()
            .border_color(to_hsla(p.line.composite_over(p.pane)))
            .child(
                h_row()
                    .gap(px(8.0))
                    .flex_1()
                    .min_w_0()
                    .child(badge(SharedString::from(mid.clone()), Tone::Accent, cx))
                    .child(badge(
                        format_probe_test(cell.test, crate::ui::active_language(cx)),
                        Tone::Neutral,
                        cx,
                    ))
                    .child(badge(lbl, tone, cx))
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.muted))
                            .truncate()
                            .child(SharedString::from(detail_line)),
                    ),
            )
            .child(
                btn_icon("bc-detail-close", UiIcon::Close).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.selected_cell = None;
                        cx.notify();
                    },
                )),
            ),
    )
}
