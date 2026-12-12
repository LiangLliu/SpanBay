//! Master sidebar pane for `HistoryView` with server-side source/status/env filters and keyset pagination.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use spanbay_desktop::core::app::HISTORY_PAGE_SIZE;
use spanbay_desktop::core::model::HistorySource;
use spanbay_desktop::core::time;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::time::{date_bucket, format_local_time};

use super::state::{HistoryModal, HistoryView};
use crate::ui::{
    Anchor, CursorPaginationBar, ScrollableElement as _, Tone, UiIcon, badge, btn_ghost, btn_icon,
    choice_chip, cursor_pagination_bar, empty_inline, h_row, icon_xs, list_row, master_pane,
    menu_option, meta_pill, method_badge, palette, pane_footer, pane_header, popover, search_input,
    section_heading, select_pill_with_dot, to_hsla, v_col,
};
use crate::views::global_ref_picker::env_color_hsla;
use crate::views::load_state::{load_error_panel, stale_banner};

pub fn render_sidebar(view: &HistoryView, cx: &mut Context<HistoryView>) -> AnyElement {
    let p = palette(cx);
    let h = Tr(view.lang).history();
    let total_shown = view.total.unwrap_or(view.entries.len() as u64);

    let sources = [
        (HistorySource::Request, "req", h.src_req_short()),
        (HistorySource::Flow, "flow", h.src_flow()),
        (HistorySource::Runner, "runner", h.src_runner()),
        (HistorySource::Mock, "mock", "Mock"),
        (HistorySource::Agent, "agent", h.src_agent()),
    ];
    let mut src_row = h_row().gap(px(4.0)).flex_wrap();
    for (src, id_tag, lbl) in sources {
        let on = view.filter.sources.contains(&src);
        src_row = src_row.child(
            choice_chip(
                SharedString::from(format!("hist-src-{id_tag}")),
                lbl,
                on,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_source(src, cx))),
        );
    }

    let mut st_row = h_row().gap(px(4.0)).flex_wrap();
    for class in 2_u8..=5 {
        let on = view.filter.status_classes.contains(&class);
        st_row = st_row.child(
            choice_chip(
                SharedString::from(format!("hist-st-{class}")),
                format!("{class}xx"),
                on,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_status_class(class, cx))),
        );
    }
    st_row = st_row.child(
        choice_chip(
            "hist-st-fail",
            Tr(view.lang).history().sidebar_failed(),
            view.filter.include_failed,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_failed(cx))),
    );
    if !view.filter.is_empty() {
        st_row = st_row.child(
            btn_ghost("hist-filter-reset", Tr(view.lang).history().sidebar_reset())
                .on_click(cx.listener(|this, _, window, cx| this.reset_filters(window, cx))),
        );
    }

    let mut filter_box = v_col()
        .w_full()
        .gap(px(6.0))
        .child(search_input(&view.search_input, cx))
        .child(src_row)
        .child(st_row);

    if !view.environments.is_empty() {
        let selected_envs: Vec<_> = view
            .environments
            .iter()
            .filter(|e| view.filter.environment_ids.contains(&e.id))
            .collect();
        let (trigger_dot, trigger_label) = match selected_envs.as_slice() {
            [] => (
                None,
                SharedString::from(Tr(view.lang).shell().nav_environments()),
            ),
            [only] => (
                Some(env_color_hsla(only.color, cx)),
                SharedString::from(only.name.clone()),
            ),
            many => (
                Some(env_color_hsla(many[0].color, cx)),
                SharedString::from(format!("{} (+{})", many[0].name, many.len() - 1)),
            ),
        };
        let envs_owned: Vec<_> = view
            .environments
            .iter()
            .map(|e| (e.id.clone(), e.name.clone(), e.color))
            .collect();
        let active_ids = view.filter.environment_ids.clone();
        let ent = cx.entity().clone();
        let env_picker = popover("hist-env-pop")
            .anchor(Anchor::TopLeft)
            .trigger(select_pill_with_dot(
                "hist-env-btn",
                trigger_dot,
                trigger_label,
                !active_ids.is_empty(),
                cx,
            ))
            .content(move |_, _, pop_cx| {
                let pop_p = palette(pop_cx);
                let mut col = v_col()
                    .w(px(210.0))
                    .max_h(px(240.0))
                    .gap(px(2.0))
                    .overflow_y_scrollbar();
                for (i, (eid, ename, color)) in envs_owned.iter().enumerate() {
                    let on = active_ids.contains(eid);
                    let e_id = eid.clone();
                    let ent_c = ent.clone();
                    let dot_col = env_color_hsla(*color, pop_cx);
                    col = col.child(
                        menu_option(
                            SharedString::from(format!("hist-env-opt-{i}")),
                            on,
                            pop_cx,
                            move |_, _, cx| {
                                ent_c.update(cx, |this, cx| {
                                    this.toggle_env_filter(e_id.clone(), cx)
                                });
                            },
                        )
                        .justify_between()
                        .child(
                            h_row()
                                .gap(px(6.0))
                                .flex_1()
                                .min_w_0()
                                .child(div().size(px(7.0)).rounded(px(999.0)).bg(dot_col))
                                .child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .child(SharedString::from(ename.clone())),
                                ),
                        )
                        .children(on.then(|| {
                            div()
                                .text_color(to_hsla(pop_p.accent_ink))
                                .child(icon_xs(UiIcon::Check))
                        })),
                    );
                }
                col
            });
        filter_box = filter_box.child(h_row().child(env_picker));
    }

    let right_actions = h_row()
        .gap(px(2.0))
        .child(
            btn_icon("hist-export-har", UiIcon::Download)
                .tooltip(
                    Tr(view.lang)
                        .history()
                        .sidebar_export_filtered_entries_as_har(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.export_har(None, cx))),
        )
        .child(
            btn_icon("hist-clear-filtered", UiIcon::Trash)
                .tooltip(Tr(view.lang).history().sidebar_clear_filtered_history())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if total_shown == 0 {
                        return;
                    }
                    this.active_modal = Some(HistoryModal::ClearFiltered {
                        count: total_shown,
                        clearing: false,
                        error: None,
                    });
                    cx.notify();
                })),
        )
        .child(
            btn_icon("hist-refresh-top", UiIcon::Refresh)
                .tooltip(Tr(view.lang).history().sidebar_refresh_history())
                .on_click(cx.listener(|this, _, _, cx| this.reload_page(true, cx))),
        )
        .into_any_element();

    let header = pane_header(
        Tr(view.lang).history().sidebar_history(),
        Some(right_actions),
        Some(filter_box.into_any_element()),
        cx,
    );

    let mut list = v_col().w_full().p(px(8.0)).gap(px(4.0));
    if let Some(err) = view.load.stale_error() {
        list = list.child(stale_banner(
            "hist-stale-retry",
            err,
            cx.listener(|this, _, _, cx| this.reload_page(true, cx)),
            cx,
        ));
    }
    if view.entries.is_empty() {
        if let Some(err) = view.load.first_load_error() {
            list = list.child(load_error_panel(
                "hist-load-error",
                h.load_failed(),
                err,
                cx.listener(|this, _, _, cx| this.reload_page_with_envs(true, true, cx)),
                cx,
            ));
        } else if !view.load.is_loaded() {
            // First read still running: nothing rather than a false "no history".
            list = list.child(div());
        } else if view.filter.is_empty() {
            list = list.child(empty_inline(
                h.sidebar_no_requests_recorded_yet(),
                Some(SharedString::from(
                    h.sidebar_requests_flows_runner_mock_and(),
                )),
                None,
                cx,
            ));
        } else {
            list = list.child(empty_inline(
                h.sidebar_no_entries_match_this_filter(),
                None,
                Some(
                    btn_ghost(
                        "hist-empty-clear-filter",
                        crate::ui::tr(cx).common().list_clear_filter(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.reset_filters(window, cx)))
                    .into_any_element(),
                ),
                cx,
            ));
        }
    } else {
        let now_ms = time::now_ms() as i64;
        let mut last_bucket: Option<u8> = None;
        for entry in &view.entries {
            let parsed_ms = entry.executed_at.trim().parse::<i64>().ok();
            let bucket = parsed_ms.map_or(2, |ms| date_bucket(ms, now_ms));
            if last_bucket != Some(bucket) {
                last_bucket = Some(bucket);
                let grp_lbl = match bucket {
                    0 => h.bucket_today(),
                    1 => h.bucket_yesterday(),
                    _ => h.bucket_earlier(),
                };
                list = list.child(
                    div()
                        .px(px(6.0))
                        .pt(px(6.0))
                        .pb(px(2.0))
                        .child(section_heading(grp_lbl, cx)),
                );
            }
            let eid = entry.id.as_str().to_owned();
            let active = view.selected_id.as_deref() == Some(entry.id.as_str());
            let checks_failed = entry.check_summary.as_ref().is_some_and(|c| c.failed > 0);
            let (st_text, st_tone) = if entry.status_code == 0 || entry.error_kind.is_some() {
                ("ERR".to_owned(), Tone::Danger)
            } else if checks_failed || entry.status_code >= 500 {
                (entry.status_code.to_string(), Tone::Danger)
            } else if entry.status_code >= 400 {
                (entry.status_code.to_string(), Tone::Warning)
            } else {
                (entry.status_code.to_string(), Tone::Success)
            };
            let title = if entry.request_name.trim().is_empty() {
                entry.request_url.clone()
            } else {
                entry.request_name.clone()
            };
            let time_s = parsed_ms.map(format_local_time);

            list = list.child(
                list_row(
                    SharedString::from(format!("hist-row-{}", entry.id.as_str())),
                    active,
                    cx,
                    cx.listener(move |this, _, _, cx| {
                        this.select_entry(eid.clone(), cx);
                    }),
                )
                .items_start()
                .py(px(7.0))
                .child(
                    v_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.0))
                        .child(
                            h_row()
                                .w_full()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    h_row()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(5.0))
                                        .child(method_badge(entry.method, cx))
                                        .child(badge(st_text, st_tone, cx))
                                        .children(checks_failed.then(|| {
                                            badge(
                                                Tr(view.lang).history().sidebar_checks(),
                                                Tone::Danger,
                                                cx,
                                            )
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                .text_color(to_hsla(p.ink))
                                                .truncate()
                                                .child(title),
                                        ),
                                )
                                .child(meta_pill(format!("{}ms", entry.elapsed_ms), cx)),
                        )
                        .child(
                            h_row()
                                .w_full()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(11.0))
                                        .text_color(to_hsla(p.muted))
                                        .truncate()
                                        .child(entry.request_url.clone()),
                                )
                                .child(
                                    h_row()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .children(time_s.map(|t| {
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(to_hsla(p.faint))
                                                .child(t)
                                        }))
                                        .child(meta_pill(
                                            source_label(entry.source, view.lang),
                                            cx,
                                        )),
                                ),
                        ),
                ),
            );
        }
    }

    let cap = view.history_retention;
    let footer = pane_footer(
        v_col()
            .w_full()
            .gap(px(4.0))
            .child(cursor_pagination_bar(
                CursorPaginationBar {
                    id_prefix: "hist-pg",
                    page: view.page_index,
                    page_size: HISTORY_PAGE_SIZE as usize,
                    shown: view.entries.len(),
                    total: view.total,
                    has_next: view.next_cursor.is_some(),
                    loading: view.loading,
                    compact: true,
                },
                |this, cx| this.go_first_page(cx),
                |this, cx| this.go_prev_page(cx),
                |this, cx| this.go_next_page(cx),
                cx,
            ))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(to_hsla(p.faint))
                    .child(crate::ui::tr(cx).history().sidebar_cap(cap)),
            ),
        None,
        cx,
    );

    master_pane(
        header,
        div()
            .id("hist-sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(list),
        Some(footer.into_any_element()),
        cx,
    )
    .into_any_element()
}

pub fn source_label(
    src: HistorySource,
    lang: spanbay_desktop::core::model::settings::Language,
) -> &'static str {
    let h = Tr(lang).history();
    match src {
        HistorySource::Request => h.src_req(),
        HistorySource::Runner => h.src_runner(),
        HistorySource::Flow => h.src_flow(),
        HistorySource::Mock => "Mock",
        HistorySource::Agent => h.src_agent(),
    }
}
