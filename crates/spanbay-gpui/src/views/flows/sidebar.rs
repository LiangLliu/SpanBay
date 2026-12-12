//! Master sidebar pane listing workspace Flows with step counts, last-run status badges, and search.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use spanbay_desktop::i18n::Tr;

use crate::ui::{
    ScrollableElement as _, StatusShape, Tone, UiIcon, alert_banner, badge, btn_icon, btn_primary,
    btn_secondary, empty_inline, empty_state_with_actions, h_row, icon_xs, list_row, master_pane,
    meta_pill, palette, pane_footer, pane_header, search_input, status_indicator, to_hsla, v_col,
};
use crate::views::load_state::{load_error_panel, stale_banner};

use super::state::FlowsView;

pub fn render_sidebar(view: &FlowsView, cx: &mut Context<FlowsView>) -> AnyElement {
    let p = palette(cx);
    let search = view.search_input.read(cx);
    let raw_q = search.value();
    let q = raw_q.trim();

    let filtered: Vec<_> = view
        .entries
        .iter()
        .filter(|e| {
            q.is_empty()
                || spanbay_desktop::state::palette::contains_case_insensitive(&e.flow.name, q)
                || spanbay_desktop::state::palette::contains_case_insensitive(
                    &e.flow.description,
                    q,
                )
        })
        .collect();

    let header = pane_header(
        Tr(view.lang).flows().pane_title(),
        Some(
            btn_secondary("flow-new-btn", Tr(view.lang).flows().sidebar_new())
                .icon(icon_xs(UiIcon::Plus))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_create_flow_modal(window, cx);
                }))
                .into_any_element(),
        ),
        Some(search_input(&view.search_input, cx).into_any_element()),
        cx,
    );

    let mut list = v_col().w_full().p(px(8.0)).gap(px(4.0));
    if let Some(err) = view.load.stale_error() {
        list = list.child(stale_banner("flow-stale-retry", err, retry(cx), cx));
    }
    if filtered.is_empty() && !view.load.is_loaded() {
        // First read running or failed: the detail pane shows the error, never "no flows".
    } else if filtered.is_empty() {
        list = list.child(empty_inline(
            if view.entries.is_empty() {
                Tr(view.lang).flows().sidebar_no_flows_yet()
            } else {
                Tr(view.lang).flows().sidebar_no_matching_flows()
            },
            Some(SharedString::from(
                Tr(view.lang).flows().sidebar_chain_api_requests_step_by(),
            )),
            None,
            cx,
        ));
    } else {
        for entry in filtered {
            let fid = entry.flow.id.clone();
            let active = view.selected_flow_id.as_deref() == Some(entry.flow.id.as_str());
            let is_running_row = view.running_flow_key.as_ref().is_some_and(|(ws, flow)| {
                view.running && view.workspace_id.as_deref() == Some(ws.as_str()) && flow == &fid
            });
            let shape = if is_running_row {
                StatusShape::Run
            } else {
                match &entry.last_run {
                    Some(r) if r.cancelled => StatusShape::Warn,
                    Some(r) if r.passed => StatusShape::Ok,
                    Some(_) => StatusShape::Bad,
                    None => StatusShape::Idle,
                }
            };
            let steps_text = crate::ui::tr(cx)
                .flows()
                .sidebar_steps(entry.flow.steps.len());

            let mut row = list_row(
                SharedString::from(format!("flow-item-{}", entry.flow.id)),
                active,
                cx,
                cx.listener(move |this, _, _, cx| {
                    this.select_flow(fid.clone(), cx);
                }),
            )
            .items_start()
            .py(px(7.0))
            .child(div().pt(px(3.0)).child(status_indicator(shape, cx)))
            .child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(entry.flow.name.clone()),
                    )
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .child(meta_pill(steps_text, cx))
                            .children(is_running_row.then(|| {
                                badge(Tr(view.lang).flows().sidebar_running(), Tone::Accent, cx)
                            }))
                            .children(
                                (!is_running_row)
                                    .then_some(entry.last_run.as_ref())
                                    .flatten()
                                    .map(|r| {
                                        if r.cancelled {
                                            badge(
                                                Tr(view.lang).flows().row_cancelled(),
                                                Tone::Warning,
                                                cx,
                                            )
                                        } else if r.passed {
                                            badge(format!("{} ms", r.elapsed_ms), Tone::Success, cx)
                                        } else {
                                            badge(
                                                format!("{}/{}", r.steps_passed, r.steps_total),
                                                Tone::Danger,
                                                cx,
                                            )
                                        }
                                    }),
                            ),
                    ),
            );
            if active && view.dirty {
                row = row.child(
                    div()
                        .size(px(6.0))
                        .mt(px(5.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(p.accent))
                        .flex_shrink_0(),
                );
            }
            list = list.child(row);
        }
    }

    let footer = pane_footer(
        div()
            .text_size(px(11.0))
            .text_color(to_hsla(p.muted))
            .child(crate::ui::tr(cx).flows().sidebar_flows(view.entries.len())),
        Some(
            btn_icon("flow-refresh-btn", UiIcon::Refresh)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(ws) = this.workspace_id.clone() {
                        this.reload(ws, cx);
                    }
                }))
                .into_any_element(),
        ),
        cx,
    );

    master_pane(
        header,
        div()
            .id("flow-sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(list),
        Some(footer.into_any_element()),
        cx,
    )
    .into_any_element()
}

fn retry(
    cx: &mut Context<FlowsView>,
) -> impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    cx.listener(|this, _, _, cx| {
        if let Some(ws) = this.workspace_id.clone() {
            this.reload(ws, cx);
        }
    })
}

/// Detail pane without a selected flow: nothing during the first read, the read error with
/// Retry, or the first-use empty state.
pub fn render_no_selection(view: &FlowsView, cx: &mut Context<FlowsView>) -> AnyElement {
    let fl = Tr(view.lang).flows();
    if let Some(err) = view.load.first_load_error() {
        return load_error_panel("flow-load-error", fl.load_failed(), err, retry(cx), cx);
    }
    if !view.load.is_loaded() {
        return div().into_any_element();
    }
    empty_state_with_actions(
        UiIcon::Workflow,
        fl.flows_no_flow_selected(),
        fl.flows_create_multi_step_api_flows(),
        Some(
            btn_primary("flow-empty-new", fl.flows_new_flow())
                .icon(icon_xs(UiIcon::Plus))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_create_flow_modal(window, cx);
                }))
                .into_any_element(),
        ),
        cx,
    )
    .into_any_element()
}

/// Puts the Undo banner of the last deleted flow above the detail pane.
pub fn with_undo_banner(
    view: &FlowsView,
    detail: gpui_kit::Div,
    cx: &mut Context<FlowsView>,
) -> gpui_kit::Div {
    let Some((_, name)) = &view.delete_undo else {
        return detail;
    };
    v_col()
        .size_full()
        .child(
            div().px(px(12.0)).pt(px(8.0)).child(alert_banner(
                Tone::Warning,
                crate::ui::tr(cx).flows().actions_deleted_flow_undo(name),
                Some(
                    btn_secondary("flow-undo-del", Tr(view.lang).common().undo())
                        .icon(icon_xs(UiIcon::RotateCcw))
                        .on_click(cx.listener(|this, _, _, cx| this.undo_delete_flow(cx)))
                        .into_any_element(),
                ),
                cx,
            )),
        )
        .child(div().flex_1().min_h_0().child(detail))
}
