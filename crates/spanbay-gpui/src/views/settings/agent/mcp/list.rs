//! List view for Settings › Agent › MCP Servers.

use gpui_kit::{
    Context, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use spanbay_desktop::core::{
    agent::mcp::{AgentMcpServerView, McpServerStatus, McpTrustState},
    model::agent::mcp::McpTransportConfig,
};
use spanbay_desktop::state::{filter_mcp_servers, transport_summary};

use crate::ui::{
    Anchor, BtnSize, ButtonSizeExt as _, Tone, UiIcon, btn_icon, btn_primary, h_row, icon_px,
    inline_tag, palette, pill_search_input, pop_opt, popover, text_tooltip, to_hsla,
    toggle_switch_md, v_col,
};

use super::McpSettingsView;

pub(super) fn render_list(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let c = crate::ui::tr(cx).common();
    let query = view.search_input.read(cx).value().to_string();
    let filtered = filter_mcp_servers(&view.servers, &query);
    let ent = cx.entity().clone();

    let overflow_menu = popover("mcp-list-more-pop")
        .anchor(Anchor::TopRight)
        .trigger(btn_icon("mcp-list-more-btn", UiIcon::Ellipsis).tooltip(s.mcp_more()))
        .content(move |_, _, pop_cx| {
            let pop_s = crate::ui::tr(pop_cx).settings();
            let pop_h1 = pop_cx.entity().clone();
            let pop_h2 = pop_cx.entity().clone();
            let ent1 = ent.clone();
            let ent2 = ent.clone();
            v_col()
                .w(px(196.0))
                .gap(px(2.0))
                .child(pop_opt(
                    "mcp-more-import-json",
                    pop_s.mcp_more_import_json(),
                    pop_cx,
                    move |_, window, cx| {
                        ent1.update(cx, |this, cx| this.open_new_json(window, cx));
                        pop_h1.update(cx, |st, cx| st.dismiss(window, cx));
                    },
                ))
                .child(pop_opt(
                    "mcp-more-export-json",
                    pop_s.mcp_more_export_json(),
                    pop_cx,
                    move |_, window, cx| {
                        ent2.update(cx, |this, cx| this.export_redacted_json(cx));
                        pop_h2.update(cx, |st, cx| st.dismiss(window, cx));
                    },
                ))
        });

    let title_row = h_row().w_full().h(px(27.5)).child(
        div()
            .text_size(px(22.0))
            .line_height(relative(1.25))
            .font_weight(gpui_kit::FontWeight::BOLD)
            .text_color(to_hsla(p.ink))
            .child(s.mcp_title()),
    );

    let top_bar = h_row()
        .w_full()
        .h(px(32.0))
        .justify_between()
        .gap(px(14.0))
        .child(
            h_row()
                .items_baseline()
                .gap(px(7.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .child("MCP"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.muted))
                        .child(view.servers.len().to_string()),
                ),
        )
        .child(
            div()
                .w(px(260.0))
                .child(pill_search_input(&view.search_input, window, cx)),
        );

    let sec_bar = h_row()
        .w_full()
        .h(px(26.0))
        .justify_between()
        .gap(px(12.0))
        .px(px(2.0))
        .mb(px(-10.0))
        .child(
            h_row()
                .items_baseline()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink_2))
                        .child(s.mcp_installed()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.muted))
                        .child(filtered.len().to_string()),
                ),
        )
        .child(
            h_row()
                .gap(px(6.0))
                .child(overflow_menu)
                .child(
                    btn_icon("mcp-list-refresh-btn", UiIcon::Refresh)
                        .tooltip(c.refresh())
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                )
                .child(
                    btn_primary("mcp-new-btn", s.mcp_btn_new())
                        .sized(BtnSize::Sm)
                        .on_click(cx.listener(|this, _, window, cx| this.open_new(window, cx))),
                ),
        );

    let col = v_col()
        .w_full()
        .gap(px(20.0))
        .child(title_row)
        .child(top_bar)
        .child(sec_bar);

    if view.servers.is_empty() {
        if view.loading {
            return col.child(
                McpSettingsView::surface_card(cx).p(px(28.0)).child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(px(12.0))
                        .text_color(to_hsla(p.muted))
                        .child(s.agent_loading()),
                ),
            );
        }
        return col.child(
            McpSettingsView::surface_card(cx).child(
                v_col()
                    .w_full()
                    .items_center()
                    .gap(px(12.0))
                    .px(px(24.0))
                    .py(px(44.0))
                    .child(render_plug_tile(None, cx))
                    .child(
                        div()
                            .max_w(px(380.0))
                            .text_center()
                            .text_size(px(13.0))
                            .line_height(relative(1.5))
                            .text_color(to_hsla(p.muted))
                            .child(s.mcp_empty_text()),
                    )
                    .child(
                        btn_primary("mcp-empty-new", s.mcp_btn_new())
                            .sized(BtnSize::Md)
                            .on_click(cx.listener(|this, _, window, cx| this.open_new(window, cx))),
                    ),
            ),
        );
    }

    if filtered.is_empty() {
        return col.child(
            McpSettingsView::surface_card(cx).child(
                v_col()
                    .w_full()
                    .items_center()
                    .px(px(24.0))
                    .py(px(44.0))
                    .child(
                        div()
                            .text_center()
                            .text_size(px(13.0))
                            .text_color(to_hsla(p.muted))
                            .child(s.mcp_no_match()),
                    ),
            ),
        );
    }

    let mut card = McpSettingsView::surface_card(cx);
    let total = filtered.len();
    for (idx, sv) in filtered.into_iter().enumerate() {
        card = card.child(render_server_row(sv, idx, idx + 1 < total, cx));
    }

    col.child(card)
}

fn render_plug_tile(dot_color: Option<Hsla>, cx: &gpui_kit::App) -> gpui_kit::Div {
    let p = palette(cx);
    div()
        .relative()
        .size(px(38.0))
        .flex_shrink_0()
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.0))
                .bg(to_hsla(p.sunken))
                .border_1()
                .border_color(to_hsla(p.line.composite_over(p.sunken)))
                .text_color(to_hsla(p.ink_2))
                .child(icon_px(UiIcon::Plug, 17.0)),
        )
        .children(dot_color.map(|col| {
            // Borderless nested circles keep the 2px surface halo solid in the native renderer.
            div()
                .absolute()
                .right(px(-4.0))
                .bottom(px(-4.0))
                .size(px(14.0))
                .rounded(px(7.0))
                .bg(to_hsla(p.surface))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(10.0)).rounded(px(5.0)).bg(col))
        }))
}

pub(super) fn review_tool_count(sv: &AgentMcpServerView) -> usize {
    let pending = McpSettingsView::pending_review_tools_for(sv);
    if !pending.is_empty() {
        pending.len()
    } else if sv.trust_state == Some(McpTrustState::Untrusted) && sv.tool_count.unwrap_or(0) > 0 {
        sv.tool_count.unwrap_or(0)
    } else if sv.trust_state == Some(McpTrustState::NeedsReview)
        || matches!(sv.status, McpServerStatus::NeedsReview)
    {
        sv.tool_count.unwrap_or(1).max(1)
    } else {
        0
    }
}

fn row_dot_color(sv: &AgentMcpServerView, cx: &gpui_kit::App) -> Hsla {
    let p = palette(cx);
    if !sv.server.enabled {
        return to_hsla(p.faint);
    }
    match &sv.status {
        McpServerStatus::Error { .. } => to_hsla(p.bad),
        McpServerStatus::NeedsAuth | McpServerStatus::NeedsReview => to_hsla(p.warn),
        McpServerStatus::Starting => to_hsla(p.accent_mark),
        McpServerStatus::Running if review_tool_count(sv) > 0 => to_hsla(p.warn),
        McpServerStatus::Running => to_hsla(p.ok),
        McpServerStatus::Idle | McpServerStatus::Disabled => to_hsla(p.faint),
    }
}

fn first_line_short_error(msg: &str) -> String {
    msg.lines().next().unwrap_or(msg).trim().to_owned()
}

fn render_server_row(
    sv: &AgentMcpServerView,
    idx: usize,
    bottom_border: bool,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let sid = sv.server.id.clone();
    let srv_for_toggle = sv.server.clone();
    let is_enabled = sv.server.enabled;
    let summary = transport_summary(&sv.server.transport);
    let target = match sv.server.transport {
        McpTransportConfig::Stdio { .. } => format!("stdio · {summary}"),
        McpTransportConfig::Http { .. } => format!("HTTP · {summary}"),
        McpTransportConfig::Sse { .. } => summary,
    };
    let review_n = review_tool_count(sv);

    let mut tile = render_plug_tile(Some(row_dot_color(sv, cx)), cx);
    if !is_enabled {
        tile = tile.opacity(0.6);
    }

    let mut name_el = div()
        .text_size(px(14.0))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(to_hsla(p.ink))
        .truncate()
        .child(sv.server.name.clone());
    if !is_enabled {
        name_el = name_el.opacity(0.6);
    }

    let mut title_line = h_row().gap(px(8.0)).min_w_0().child(name_el);
    if sv.needs_restart {
        let tip = s.mcp_needs_restart_tip();
        title_line = title_line.child(
            div()
                .id(SharedString::from(format!("mcp-row-restart-tip-{idx}")))
                .tooltip(text_tooltip(tip))
                .child(inline_tag(s.mcp_needs_restart(), Tone::Warning, cx)),
        );
    }

    let subtitle: gpui_kit::AnyElement =
        if is_enabled && let McpServerStatus::Error { message } = &sv.status {
            let text = if message.trim().is_empty() {
                s.mcp_status_error().to_owned()
            } else {
                first_line_short_error(message)
            };
            div()
                .text_size(px(12.0))
                .text_color(to_hsla(p.bad))
                .truncate()
                .child(text)
                .into_any_element()
        } else if is_enabled && matches!(sv.status, McpServerStatus::Starting) {
            div()
                .text_size(px(12.0))
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(format!("{} · {target}", s.mcp_status_starting()))
                .into_any_element()
        } else if is_enabled && matches!(sv.status, McpServerStatus::NeedsAuth) {
            h_row()
                .min_w_0()
                .gap(px(4.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.warn))
                        .child(s.mcp_status_needs_auth()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(to_hsla(p.muted))
                        .truncate()
                        .child(format!("· {target}")),
                )
                .into_any_element()
        } else if is_enabled && review_n > 0 {
            h_row()
                .min_w_0()
                .gap(px(4.0))
                .text_size(px(12.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.warn))
                        .child(s.mcp_need_review_row(review_n)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(to_hsla(p.muted))
                        .truncate()
                        .child(format!("· {target}")),
                )
                .into_any_element()
        } else {
            div()
                .text_size(px(12.0))
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(target)
                .into_any_element()
        };

    let toggle = div()
        .id(SharedString::from(format!("mcp-row-toggle-wrap-{idx}")))
        .flex_shrink_0()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            toggle_switch_md(
                SharedString::from(format!("mcp-row-toggle-{idx}")),
                is_enabled,
            )
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                this.toggle_server_enabled(srv_for_toggle.clone(), *checked, cx);
            })),
        );

    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let row = div()
        .id(SharedString::from(format!("mcp-server-row-{idx}")))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .px(px(18.0))
        .py(px(14.0))
        .cursor_pointer()
        .hover(move |st| st.bg(hover_bg))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_detail(sid.clone(), window, cx);
        }))
        .child(
            h_row().flex_1().min_w_0().gap(px(14.0)).child(tile).child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(title_line)
                    .child(subtitle),
            ),
        )
        .child(toggle);

    let mut wrapper = div().w_full().child(row);
    if bottom_border {
        wrapper = wrapper
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)));
    }
    wrapper
}
