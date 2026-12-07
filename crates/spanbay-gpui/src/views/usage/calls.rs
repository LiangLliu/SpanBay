//! Usage Call Log (`调用`) view matching `docs/design/prototype/index.html:1493-1521`.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::model::settings::limits::{
    CAPTURE_MAX_BYTES, CAPTURE_MAX_DAYS, LOG_MAX_DAYS, LOG_MAX_ROWS,
};
use spanbay_desktop::time::format_local_time;

use crate::ui::{
    DEFAULT_PAGE_SIZES, PaginationBar, ScrollableElement as _, Tone, UiIcon, badge, btn_ghost,
    btn_secondary, card, data_row, empty_state, h_row, icon_xs, inline_tag, pagination_bar,
    palette, search_input, segmented_toggle, table_header, to_hsla, v_col,
};

use super::state::{
    CallsQuickFilter, RangePreset, UsageHandoff, UsageModal, UsageView, fmt_compact,
    fmt_cost_micro, fmt_latency, is_failed_over, source_label,
};

pub fn render_calls(view: &UsageView, cx: &mut Context<UsageView>) -> AnyElement {
    let p = palette(cx);
    let rows = &view.logs;

    let cq_labels: Vec<&str> = CallsQuickFilter::ALL
        .iter()
        .map(|q| q.label(view.lang))
        .collect();
    let cq_active = CallsQuickFilter::ALL
        .iter()
        .position(|q| *q == view.calls_quick)
        .unwrap_or(0);
    let ent_cq = cx.entity().clone();
    let pills = div().flex_shrink_0().child(segmented_toggle(
        "u-cq",
        &cq_labels,
        cq_active,
        move |idx, _, cx| {
            let q = CallsQuickFilter::ALL
                .get(idx)
                .copied()
                .unwrap_or(CallsQuickFilter::All);
            ent_cq.update(cx, |this, cx| {
                this.calls_quick = q;
                this.reload_logs_page(true, cx);
            });
        },
        cx,
    ));

    let filter_bar = h_row()
        .w_full()
        .gap(px(8.0))
        .flex_wrap()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .child(search_input(&view.calls_search_input, cx)),
        )
        .child(pills)
        .children(view.capture_stats.filter(|s| s.count > 0).map(|st| {
            btn_ghost(
                "usage-clr-cap",
                crate::ui::tr(cx)
                    .usage()
                    .usage_calls_clear_captures_kb(st.bytes / 1024),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_modal = Some(UsageModal::ClearCaptures { stats: st });
                cx.notify();
            }))
        }))
        .child(
            btn_ghost(
                "usage-clr-logs",
                crate::ui::Tr(view.lang).usage().usage_calls_clear_logs(),
            )
            .icon(icon_xs(UiIcon::Trash))
            .on_click(cx.listener(|this, _, _, cx| this.open_clear_logs_modal(cx))),
        );

    let mut table = v_col().w_full().gap(px(4.0)).child(table_header(
        &[
            (crate::ui::Tr(view.lang).usage().log_col_time(), Some(74.0)),
            (
                crate::ui::Tr(view.lang).usage().usage_calls_source_client(),
                Some(150.0),
            ),
            (
                crate::ui::Tr(view.lang).usage().usage_calls_model_route(),
                None,
            ),
            (
                crate::ui::Tr(view.lang).usage().log_status_group(),
                Some(110.0),
            ),
            (
                crate::ui::Tr(view.lang).usage().usage_calls_ttft_total(),
                Some(110.0),
            ),
            (
                crate::ui::Tr(view.lang).usage().usage_calls_in_out(),
                Some(108.0),
            ),
            (
                crate::ui::Tr(view.lang).usage().usage_kpi_cost(),
                Some(78.0),
            ),
        ],
        cx,
    ));

    if rows.is_empty() {
        table = table.child(empty_state(
            UiIcon::Usage,
            crate::ui::Tr(view.lang)
                .usage()
                .usage_calls_no_matching_call_logs(),
            crate::ui::Tr(view.lang)
                .usage()
                .usage_calls_adjust_filters_above_or_send(),
            cx,
        ));
    } else {
        for row in rows {
            let rid = row.id;
            let src_text = match &row.client_name {
                Some(c) if !c.is_empty() => {
                    format!("{} · {c}", source_label(&row.source, view.lang))
                }
                _ => source_label(&row.source, view.lang).to_owned(),
            };
            let route_text = match &row.upstream_model {
                Some(up) if up != &row.requested_model => {
                    format!("{} → {up}", row.requested_model)
                }
                _ => row.requested_model.clone(),
            };
            let failover = is_failed_over(row);
            let (st_label, st_tone) = if row.outcome == "canceled" {
                (
                    crate::ui::Tr(view.lang)
                        .usage()
                        .log_flag_canceled()
                        .to_owned(),
                    Tone::Neutral,
                )
            } else if failover && row.status >= 200 && row.status < 300 {
                (
                    format!(
                        "{} · {}",
                        row.status,
                        crate::ui::Tr(view.lang).usage().usage_calls_failover()
                    ),
                    Tone::Warning,
                )
            } else if row.status >= 200 && row.status < 300 {
                let extra = if row.finish_reason.as_deref() == Some("tool_calls") {
                    format!(
                        "{} · {}",
                        row.status,
                        crate::ui::Tr(view.lang).common().cap_tools()
                    )
                } else {
                    row.status.to_string()
                };
                (extra, Tone::Success)
            } else if row.status >= 400 {
                (row.status.to_string(), Tone::Danger)
            } else {
                (
                    crate::ui::Tr(view.lang)
                        .common()
                        .banner_tone_bad()
                        .to_owned(),
                    Tone::Danger,
                )
            };
            let lat_text = match row.ttft_ms {
                Some(ttft) => format!("{} / {}", fmt_latency(ttft), fmt_latency(row.latency_ms)),
                None => format!("— / {}", fmt_latency(row.latency_ms)),
            };
            let tok_text = format!(
                "{} / {}",
                fmt_compact(row.input_tokens.unwrap_or(0)),
                fmt_compact(row.output_tokens.unwrap_or(0))
            );
            let cost_text = row
                .cost_micro_usd
                .map(|m| fmt_cost_micro(m, &row.cost_currency))
                .unwrap_or_else(|| "—".to_owned());

            table = table.child(
                div()
                    .id(SharedString::from(format!("u-call-row-{rid}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_call_drawer(rid, window, cx);
                    }))
                    .child(
                        data_row(cx)
                            .child(
                                div()
                                    .w(px(74.0))
                                    .text_xs()
                                    .text_color(to_hsla(p.muted))
                                    .child(format_local_time(row.ts_ms)),
                            )
                            .child(
                                div()
                                    .w(px(150.0))
                                    .text_xs()
                                    .text_color(to_hsla(p.ink_2))
                                    .truncate()
                                    .child(src_text),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.ink))
                                    .truncate()
                                    .child(route_text),
                            )
                            .child(div().w(px(110.0)).child(badge(st_label, st_tone, cx)))
                            .child(
                                div()
                                    .w(px(110.0))
                                    .text_xs()
                                    .text_color(to_hsla(p.ink_2))
                                    .truncate()
                                    .child(lat_text),
                            )
                            .child(
                                div()
                                    .w(px(108.0))
                                    .text_xs()
                                    .text_color(to_hsla(p.ink_2))
                                    .truncate()
                                    .child(tok_text),
                            )
                            .child(
                                div()
                                    .w(px(78.0))
                                    .text_xs()
                                    .text_color(to_hsla(p.ink))
                                    .truncate()
                                    .child(cost_text),
                            ),
                    ),
            );
        }
    }

    let new_logs_banner = (view.pending_live_logs > 0).then(|| {
        h_row().w_full().justify_center().child(
            btn_secondary(
                "usage-new-logs-jump",
                crate::ui::tr(cx)
                    .usage()
                    .usage_calls_new_logs_jump(view.pending_live_logs),
            )
            .icon(icon_xs(UiIcon::Refresh))
            .on_click(cx.listener(|this, _, _, cx| this.set_calls_page(0, cx))),
        )
    });

    let pager = (view.calls_total > 0).then(|| {
        div()
            .w_full()
            .pt(px(8.0))
            .border_t_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)))
            .child(pagination_bar(
                PaginationBar {
                    id_prefix: "usage-calls-pg",
                    page: view.calls_page,
                    page_size: view.calls_page_size,
                    total: view.calls_total as usize,
                    page_sizes: DEFAULT_PAGE_SIZES,
                    loading: view.calls_loading || view.body_searching,
                    compact: false,
                },
                |this, next_page, cx| this.set_calls_page(next_page, cx),
                Some(
                    |this: &mut UsageView, next_size, cx: &mut Context<UsageView>| {
                        this.set_calls_page_size(next_size, cx);
                    },
                ),
                cx,
            ))
    });

    let u_tr = crate::ui::Tr(view.lang).usage();
    let mut active_filter_tags: Vec<String> = Vec::new();
    if view.range != RangePreset::Day7 {
        active_filter_tags.push(view.range.short_label(view.lang).to_owned());
    }
    if let Some(src) = view.filter_source {
        active_filter_tags.push(source_label(src.as_str(), view.lang).to_owned());
    }
    if let Some(cid) = &view.filter_client_id {
        active_filter_tags.push(format!(
            "{}: {}",
            u_tr.usage_dim_client(),
            view.client_name(cid)
        ));
    }
    if let Some(kid) = &view.filter_key_id {
        active_filter_tags.push(format!("{}: {}", u_tr.usage_dim_key(), view.key_name(kid)));
    }
    if let Some(mid) = &view.filter_model {
        active_filter_tags.push(format!("{}: {mid}", u_tr.usage_dim_model()));
    }
    let inherited_filters_bar = (!active_filter_tags.is_empty()).then(|| {
        let mut row = h_row().w_full().gap(px(6.0)).flex_wrap().child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(u_tr.usage_calls_active_filters()),
        );
        for tag in active_filter_tags {
            row = row.child(inline_tag(tag, Tone::Accent, cx));
        }
        row.child(
            btn_ghost("usage-calls-clear-flt", u_tr.usage_calls_clear_filters()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.range = RangePreset::Day7;
                    this.filter_source = None;
                    this.filter_client_id = None;
                    this.filter_key_id = None;
                    this.filter_model = None;
                    this.reload_all(cx);
                }),
            ),
        )
    });

    let footer_bar = h_row()
        .w_full()
        .justify_between()
        .gap(px(8.0))
        .pt(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(
                    u_tr.usage_calls_call_logs_keep_every_request(
                        LOG_MAX_DAYS,
                        LOG_MAX_ROWS,
                        CAPTURE_MAX_DAYS,
                        CAPTURE_MAX_BYTES / (1024 * 1024),
                    ),
                )),
        )
        .child(
            btn_ghost(
                "usage-go-retention",
                u_tr.usage_calls_capture_settings_link(),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.pending_handoff
                    .set(Some(UsageHandoff::OpenGatewayAccess));
                cx.notify();
            })),
        );

    let table_card = card(cx)
        .p(px(12.0))
        .gap(px(6.0))
        .child(table)
        .children(pager);

    let body = v_col()
        .w_full()
        .p(px(18.0))
        .gap(px(12.0))
        .child(filter_bar)
        .children(inherited_filters_bar)
        .children(new_logs_banner)
        .child(table_card)
        .child(footer_bar);

    div()
        .id("usage-calls-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(body)
        .into_any_element()
}
