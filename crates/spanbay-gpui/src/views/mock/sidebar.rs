//! Master sidebar pane listing workspace Mock servers with status, port, hit counts, and search.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use spanbay_desktop::i18n::Tr;
use spanbay_desktop::state::contains_case_insensitive;

use crate::ui::{
    ScrollableElement as _, StatusShape, Tone, UiIcon, badge, btn_icon, btn_primary, btn_secondary,
    empty_inline, empty_state_with_actions, h_row, icon_xs, list_row, master_pane, meta_pill,
    palette, pane_footer, pane_header, search_input, status_indicator, to_hsla, v_col,
};
use crate::views::load_state::{load_error_panel, stale_banner};

use super::state::MockView;

pub fn render_sidebar(view: &MockView, cx: &mut Context<MockView>) -> AnyElement {
    let p = palette(cx);
    let raw_q = view.search_input.read(cx).value();
    let trimmed_q = raw_q.trim();
    let q_lower = (!trimmed_q.is_ascii()).then(|| trimmed_q.to_lowercase());
    let query = q_lower.as_deref().unwrap_or(trimmed_q);

    let filtered: Vec<_> = view
        .servers
        .iter()
        .filter(|srv| {
            query.is_empty()
                || contains_case_insensitive(&srv.name, query)
                || contains_case_insensitive(&srv.endpoint_prefix, query)
                || srv.port.to_string().contains(query)
        })
        .collect();

    let running_count = view
        .servers
        .iter()
        .filter(|s| view.is_running(&s.id))
        .count();

    let header_actions = h_row()
        .gap(px(4.0))
        .child(
            btn_icon("mock-import-btn", UiIcon::Upload)
                .tooltip(Tr(view.lang).mock().sidebar_import_mock_openapi_mockoon())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_import_modal(window, cx);
                })),
        )
        .child(
            btn_secondary("mock-new-btn", Tr(view.lang).mock().pane_new())
                .icon(icon_xs(UiIcon::Plus))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_create_server_modal(window, cx);
                })),
        )
        .into_any_element();

    let header = pane_header(
        Tr(view.lang).mock().sidebar_mock_servers(),
        Some(header_actions),
        Some(search_input(&view.search_input, cx).into_any_element()),
        cx,
    );

    let mut list = v_col().w_full().p(px(8.0)).gap(px(4.0));
    if let Some(err) = view.load.stale_error() {
        list = list.child(stale_banner("mock-stale-retry", err, retry(cx), cx));
    }
    if filtered.is_empty() && !view.load.is_loaded() {
        // First read running or failed: the detail pane shows the error, never "no servers".
    } else if filtered.is_empty() {
        list = list.child(empty_inline(
            if view.servers.is_empty() {
                Tr(view.lang).mock().sidebar_no_mock_servers_yet()
            } else {
                Tr(view.lang).mock().sidebar_no_matching_mock_servers()
            },
            Some(SharedString::from(
                Tr(view.lang).mock().sidebar_create_a_local_mock_server(),
            )),
            None,
            cx,
        ));
    } else {
        for srv in filtered {
            let sid = srv.id.clone();
            let active = view.selected_id.as_deref() == Some(srv.id.as_str());
            let st = view.status_of(&srv.id);
            let running = st.is_some_and(|s| s.running);
            let hits = st.map_or(0, |s| s.hit_count);
            let recording = st.is_some_and(|s| s.recording);
            let port_str = format!(":{}", srv.port);
            let m_tr = Tr(view.lang).mock();
            let sub = if running {
                m_tr.sidebar_routes_hits_count(srv.routes.len(), hits)
            } else {
                m_tr.sidebar_routes_count(srv.routes.len())
            };

            let mut row = list_row(
                SharedString::from(format!("mock-srv-{}", srv.id)),
                active,
                cx,
                cx.listener(move |this, _, _, cx| {
                    this.select_server(sid.clone(), cx);
                }),
            )
            .items_start()
            .py(px(7.0))
            .child(div().pt(px(3.0)).child(status_indicator(
                if running {
                    StatusShape::Live
                } else {
                    StatusShape::Idle
                },
                cx,
            )))
            .child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        h_row()
                            .w_full()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.ink))
                                    .truncate()
                                    .child(srv.name.clone()),
                            )
                            .child(meta_pill(port_str, cx)),
                    )
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.muted))
                                    .truncate()
                                    .child(sub),
                            )
                            .children(recording.then(|| {
                                badge(Tr(view.lang).mock().sidebar_rec(), Tone::Danger, cx)
                            })),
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

    let footer_text = crate::ui::tr(cx)
        .mock()
        .sidebar_running_total(running_count, view.servers.len());
    let footer = pane_footer(
        div()
            .text_size(px(11.0))
            .text_color(to_hsla(p.muted))
            .child(footer_text),
        Some(
            btn_icon("mock-refresh-btn", UiIcon::Refresh)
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
            .id("mock-sidebar-scroll")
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
    cx: &mut Context<MockView>,
) -> impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    cx.listener(|this, _, _, cx| {
        if let Some(ws) = this.workspace_id.clone() {
            this.reload(ws, cx);
        }
    })
}

/// Detail pane without a selected server: nothing during the first read, the read error with
/// Retry, or the first-use empty state with New and Import.
pub fn render_no_selection(view: &MockView, cx: &mut Context<MockView>) -> AnyElement {
    let m = Tr(view.lang).mock();
    if let Some(err) = view.load.first_load_error() {
        return load_error_panel("mock-load-error", m.load_failed(), err, retry(cx), cx);
    }
    if !view.load.is_loaded() {
        return div().into_any_element();
    }
    empty_state_with_actions(
        UiIcon::Server,
        m.mock_no_mock_server_selected(),
        m.mock_run_local_loopback_http_crud(),
        Some(
            h_row()
                .gap(px(8.0))
                .child(
                    btn_primary("mock-empty-new", m.mock_new_mock_server())
                        .icon(icon_xs(UiIcon::Plus))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.focus_handle.focus(window, cx);
                            this.open_create_server_modal(window, cx);
                        })),
                )
                .child(
                    btn_secondary("mock-empty-imp", m.empty_import())
                        .icon(icon_xs(UiIcon::Upload))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_import_modal(window, cx);
                        })),
                )
                .into_any_element(),
        ),
        cx,
    )
    .into_any_element()
}
