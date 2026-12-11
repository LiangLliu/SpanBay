//! Collapsible, paginated redacted stderr/lifecycle logs card for an MCP server.

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div, px,
    relative,
};
use spanbay_desktop::core::agent::mcp::AgentMcpServerView;
use spanbay_desktop::state::contains_ascii_case_insensitive;

use crate::ui::{
    PaginationBar, ScrollableElement as _, disclosure_row_btn, h_row, mono_font_family, page_slice,
    pagination_bar, palette, to_hsla, v_col,
};

use super::McpSettingsView;

pub(super) fn render_logs_card(
    view: &McpSettingsView,
    sv: &AgentMcpServerView,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let lines = view.logs.get(&sv.server.id);
    let count = lines.map_or(0, Vec::len);
    let sid_toggle = sv.server.id.clone();
    let header_content = h_row()
        .w_full()
        .justify_between()
        .gap(px(12.0))
        .child(
            h_row()
                .gap(px(6.0))
                .text_size(px(13.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .child(if view.logs_open { "▾" } else { "›" })
                .child(s.mcp_logs_title()),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(to_hsla(p.muted))
                .child(s.mcp_logs_summary(count)),
        );
    let header = disclosure_row_btn("mcp-logs-header", view.logs_open, header_content, cx)
        .px(px(18.0))
        .py(px(13.0))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_logs(sid_toggle.clone(), cx)));

    let mut card = McpSettingsView::surface_card(cx).child(header);
    if view.logs_open {
        let content = match lines {
            Some(ls) if !ls.is_empty() => {
                const LOGS_PAGE_SIZE: usize = 100;
                let (page_lines, clamped_log_page, _) =
                    page_slice(ls, view.logs_page, LOGS_PAGE_SIZE);
                let mut body = v_col()
                    .id("mcp-logs-body")
                    .w_full()
                    .max_h(px(240.0))
                    .overflow_y_scrollbar()
                    .gap(px(3.0))
                    .px(px(18.0))
                    .pt(px(12.0))
                    .pb(px(16.0))
                    .bg(to_hsla(p.sunken))
                    .border_t_1()
                    .border_color(to_hsla(p.line.composite_over(p.sunken)))
                    .font_family(mono_font_family(cx))
                    .text_size(px(11.5))
                    .line_height(relative(1.55))
                    .text_color(to_hsla(p.ink));
                for line in page_lines {
                    body = body.child(render_log_line(line, cx));
                }
                if ls.len() > LOGS_PAGE_SIZE {
                    let bar = PaginationBar {
                        id_prefix: "mcp-logs-pg",
                        page: clamped_log_page,
                        page_size: LOGS_PAGE_SIZE,
                        total: ls.len(),
                        page_sizes: &[],
                        loading: false,
                        compact: true,
                    };
                    let pg = pagination_bar(
                        bar,
                        |this: &mut McpSettingsView, next_page, cx| {
                            this.logs_page = next_page;
                            cx.notify();
                        },
                        None::<fn(&mut McpSettingsView, usize, &mut Context<McpSettingsView>)>,
                        cx,
                    );
                    v_col()
                        .w_full()
                        .child(body)
                        .child(
                            div()
                                .px(px(18.0))
                                .py(px(6.0))
                                .bg(to_hsla(p.pane))
                                .border_t_1()
                                .border_color(to_hsla(p.line.composite_over(p.surface)))
                                .child(pg),
                        )
                        .into_any_element()
                } else {
                    body.into_any_element()
                }
            }
            _ => div()
                .w_full()
                .px(px(18.0))
                .pt(px(12.0))
                .pb(px(16.0))
                .bg(to_hsla(p.sunken))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.sunken)))
                .font_family(mono_font_family(cx))
                .text_size(px(11.5))
                .line_height(relative(1.55))
                .text_color(to_hsla(p.muted))
                .child(s.mcp_logs_empty())
                .into_any_element(),
        };
        card = card.child(content);
    }
    card
}

fn render_log_line(line: &str, cx: &gpui_kit::App) -> gpui_kit::Div {
    let p = palette(cx);
    let trimmed = line.trim();
    let (ts_opt, after_ts) = if let Some((first, rest)) = trimmed.split_once(' ')
        && first.len() == 8
        && first.as_bytes().get(2) == Some(&b':')
        && first.as_bytes().get(5) == Some(&b':')
    {
        (Some(first), rest.trim_start())
    } else {
        (None, trimmed)
    };
    let (tag_opt, msg_text, tag_col) = if let Some((tag, rest)) = after_ts.split_once(' ')
        && tag.starts_with('[')
        && tag.ends_with(']')
    {
        let col = if tag == "[spanbay]" {
            if ["failed", "error", "enoent"]
                .iter()
                .any(|w| contains_ascii_case_insensitive(rest, w))
            {
                to_hsla(p.bad)
            } else if rest.contains("[REDACTED]") {
                to_hsla(p.warn)
            } else {
                to_hsla(p.accent_ink)
            }
        } else {
            to_hsla(p.warn)
        };
        (Some(tag), rest, col)
    } else if after_ts.starts_with("[stderr]") || after_ts.starts_with("[spanbay]") {
        let col = if after_ts == "[spanbay]" {
            to_hsla(p.accent_ink)
        } else {
            to_hsla(p.warn)
        };
        (Some(after_ts), "", col)
    } else {
        (Some("[stderr]"), after_ts, to_hsla(p.warn))
    };

    let mut row = h_row().w_full().items_start().gap(px(8.0));
    if let Some(ts) = ts_opt {
        row = row.child(
            div()
                .flex_shrink_0()
                .text_color(to_hsla(p.faint))
                .child(ts.to_owned()),
        );
    }
    if let Some(tag) = tag_opt {
        row = row.child(
            div()
                .flex_shrink_0()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(tag_col)
                .child(tag.to_owned()),
        );
    }
    row.child(
        div()
            .flex_1()
            .min_w_0()
            .text_color(to_hsla(p.ink))
            .child(msg_text.to_owned()),
    )
}
