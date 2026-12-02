//! Detail page for one installed MCP server: editable Form|JSON config, error card,
//! discovered tools with review banner & per-tool toggles, collapsible redacted logs, and delete.

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use spanbay_desktop::core::agent::mcp::{AgentMcpServerView, McpServerStatus, McpTrustState};
use spanbay_desktop::core::agent::permissions::PermissionAction;
use spanbay_desktop::core::app::AgentToolEntry;

use crate::ui::{
    Disableable as _, ScrollableElement as _, Tone, badge, btn_danger_link, disclosure_row_btn,
    h_row, inline_tag, mcp_btn_primary_sm, mcp_btn_warning_sm, mono_font_family, palette,
    text_tooltip, to_hsla, toggle_switch_md, v_col,
};

use super::McpSettingsView;
use super::form::{render_back_button, render_config_editor, render_mode_toggle};
use super::list::review_tool_count;

pub(super) fn render_detail_page(
    view: &McpSettingsView,
    server_id: String,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let Some(sv) = view
        .servers
        .iter()
        .find(|s| s.server.id == server_id)
        .cloned()
    else {
        return super::list::render_list(view, window, cx);
    };

    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let status_tag = detail_status_tag(&sv, cx);

    let mut title_row = h_row()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(22.0))
                .line_height(relative(1.25))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(sv.server.name.clone()),
        )
        .child(status_tag);
    if sv.needs_restart {
        let tip = s.mcp_needs_restart_tip();
        title_row = title_row.child(
            div()
                .id("mcp-detail-restart-tip")
                .tooltip(text_tooltip(tip))
                .child(badge(s.mcp_needs_restart(), Tone::Warning, cx)),
        );
    }

    let srv_toggle = sv.server.clone();
    let header = h_row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(px(16.0))
        .child(
            v_col()
                .min_w_0()
                .gap(px(4.0))
                .child(h_row().child(render_back_button("mcp-detail-back", cx)))
                .child(title_row)
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(relative(1.5))
                        .text_color(to_hsla(p.muted))
                        .child(s.mcp_sub_detail()),
                ),
        )
        .child(
            h_row()
                .gap(px(10.0))
                .flex_shrink_0()
                .pt(px(2.0))
                .child(render_mode_toggle(view, cx))
                .child(
                    toggle_switch_md("mcp-detail-master-toggle", sv.server.enabled).on_click(
                        cx.listener(move |this, checked: &bool, _, cx| {
                            this.toggle_server_enabled(srv_toggle.clone(), *checked, cx);
                        }),
                    ),
                ),
        );

    let mut page = v_col().w_full().gap(px(20.0)).child(header);

    if let Some(err_card) = render_error_card(view, &sv, cx) {
        page = page.child(err_card);
    }

    page.child(
        McpSettingsView::surface_card(cx)
            .px(px(24.0))
            .py(px(22.0))
            .child(render_config_editor(view, window, cx)),
    )
    .child(render_tools_card(view, &sv, cx))
    .child(render_logs_card(view, &sv, cx))
    .child(render_danger_footer(&sv, cx))
}

fn detail_status_tag(sv: &AgentMcpServerView, cx: &gpui_kit::App) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    if !sv.server.enabled {
        return inline_tag(s.mcp_status_disabled(), Tone::Neutral, cx);
    }
    let review_n = review_tool_count(sv);
    match &sv.status {
        McpServerStatus::Error { .. } => inline_tag(s.mcp_status_error(), Tone::Danger, cx),
        McpServerStatus::NeedsAuth => inline_tag(s.mcp_status_needs_auth(), Tone::Warning, cx),
        McpServerStatus::NeedsReview => {
            inline_tag(s.mcp_status_review_tag(review_n.max(1)), Tone::Warning, cx)
        }
        McpServerStatus::Starting => inline_tag(s.mcp_status_starting(), Tone::Accent, cx),
        McpServerStatus::Running if review_n > 0 => {
            inline_tag(s.mcp_status_review_tag(review_n), Tone::Warning, cx)
        }
        McpServerStatus::Running => inline_tag(s.mcp_status_running(), Tone::Success, cx),
        McpServerStatus::Idle if review_n > 0 => {
            inline_tag(s.mcp_status_review_tag(review_n), Tone::Warning, cx)
        }
        McpServerStatus::Idle => inline_tag(s.mcp_status_running(), Tone::Success, cx),
        McpServerStatus::Disabled => inline_tag(s.mcp_status_disabled(), Tone::Neutral, cx),
    }
}

fn render_error_card(
    view: &McpSettingsView,
    sv: &AgentMcpServerView,
    cx: &mut Context<McpSettingsView>,
) -> Option<gpui_kit::Div> {
    let err_msg = match &sv.status {
        McpServerStatus::Error { message } if !message.is_empty() => Some(message.clone()),
        _ => view.test_error.clone(),
    }?;

    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let sid = sv.server.id.clone();
    let testing = view.testing_id.as_deref() == Some(sv.server.id.as_str());

    Some(
        h_row()
            .w_full()
            .items_start()
            .justify_between()
            .gap(px(14.0))
            .px(px(18.0))
            .py(px(14.0))
            .rounded(px(12.0))
            .bg(to_hsla(p.bad_soft))
            .border_1()
            .border_color(to_hsla(p.bad_line.composite_over(p.bad_soft)))
            .child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.bad))
                            .child(s.mcp_err_card_title()),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(12.0))
                            .line_height(relative(1.55))
                            .font_family(mono_font_family(cx))
                            .text_color(to_hsla(p.ink))
                            .child(err_msg),
                    ),
            )
            .child(
                div().flex_shrink_0().child(
                    mcp_btn_primary_sm("mcp-detail-retry", s.mcp_btn_retry())
                        .disabled(testing)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.test_and_discover_tools(sid.clone(), cx);
                        })),
                ),
            ),
    )
}

fn render_tools_card(
    view: &McpSettingsView,
    sv: &AgentMcpServerView,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let prefix = format!("mcp:{}:", sv.server.id);
    let server_tools: Vec<&AgentToolEntry> = view
        .tools
        .iter()
        .filter(|t| {
            t.info
                .policy_key
                .as_deref()
                .is_some_and(|k| k.starts_with(&prefix))
        })
        .collect();
    let pending = McpSettingsView::pending_review_tools_for(sv);
    let all_untrusted =
        sv.trust_state == Some(McpTrustState::Untrusted) && !server_tools.is_empty();
    let needs_review =
        !pending.is_empty() || sv.trust_state == Some(McpTrustState::NeedsReview) || all_untrusted;

    let enabled_count = server_tools
        .iter()
        .filter(|t| {
            let key = t.info.policy_key.as_deref().unwrap_or("");
            view.tool_policies.get(key).copied() != Some(PermissionAction::Block)
        })
        .count();
    let count_str = if server_tools.is_empty() {
        "0".to_owned()
    } else {
        format!("{enabled_count} / {}", server_tools.len())
    };

    let mut card = McpSettingsView::surface_card(cx).child(
        h_row()
            .w_full()
            .justify_between()
            .gap(px(12.0))
            .px(px(18.0))
            .py(px(13.0))
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)))
            .child(
                h_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .child(s.mcp_tools_title()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(to_hsla(p.muted))
                            .child(count_str),
                    ),
            ),
    );

    if needs_review {
        let sid_approve = sv.server.id.clone();
        let review_names: Vec<String> = if !pending.is_empty() {
            pending.clone()
        } else if all_untrusted {
            server_tools
                .iter()
                .map(|t| {
                    t.info
                        .policy_key
                        .as_deref()
                        .and_then(|k| k.strip_prefix(&prefix))
                        .unwrap_or(&t.info.name)
                        .to_owned()
                })
                .collect()
        } else {
            vec![sv.server.name.clone()]
        };
        let count = review_names.len().max(1);
        let names = review_names.join(", ");
        card = card.child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(14.0))
                .px(px(18.0))
                .py(px(11.0))
                .bg(to_hsla(p.warn_soft))
                .border_b_1()
                .border_color(to_hsla(p.warn_line.composite_over(p.warn_soft)))
                .child(
                    h_row()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .line_height(relative(1.45))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(to_hsla(p.warn))
                                .child(s.mcp_review_banner_title(count)),
                        )
                        .child(
                            div()
                                .font_family(mono_font_family(cx))
                                .text_color(to_hsla(p.ink))
                                .child(names),
                        )
                        .child(
                            div()
                                .text_color(to_hsla(p.muted))
                                .child(format!("— {}", s.mcp_review_banner_hint())),
                        ),
                )
                .child(div().flex_shrink_0().child(
                    mcp_btn_warning_sm("mcp-approve-tools-btn", s.mcp_btn_approve()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.approve_server_tools(sid_approve.clone(), cx);
                        }),
                    ),
                )),
        );
    }

    if server_tools.is_empty() {
        return card.child(
            v_col().w_full().items_center().p(px(24.0)).child(
                div()
                    .max_w(px(380.0))
                    .text_center()
                    .text_size(px(13.0))
                    .line_height(relative(1.5))
                    .text_color(to_hsla(p.muted))
                    .child(s.mcp_tools_empty()),
            ),
        );
    }

    let shared = crate::ui::tr(cx).shared();
    let total = server_tools.len();
    for (idx, tool) in server_tools.into_iter().enumerate() {
        let policy_key = tool.info.policy_key.clone().unwrap_or_default();
        let short_name = policy_key
            .strip_prefix(&prefix)
            .unwrap_or(&tool.info.name)
            .to_owned();
        let is_pending = all_untrusted || pending.iter().any(|n| n == &short_name);
        let enabled = view.tool_policies.get(&policy_key).copied() != Some(PermissionAction::Block);

        let mut tags = h_row().flex_wrap().gap(px(6.0)).child(
            div()
                .text_size(px(12.0))
                .font_family(mono_font_family(cx))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .child(short_name),
        );
        tags = tags.child(if tool.info.read_only {
            inline_tag(shared.read_only(), Tone::Success, cx)
        } else {
            inline_tag(s.mcp_tag_write(), Tone::Warning, cx)
        });
        if is_pending {
            tags = tags.child(inline_tag(s.mcp_tag_pending(), Tone::Warning, cx));
        }

        let mut left = v_col().flex_1().min_w_0().gap(px(3.0)).child(tags);
        if !tool.info.description.trim().is_empty() {
            left = left.child(
                div()
                    .text_size(px(12.0))
                    .text_color(to_hsla(p.muted))
                    .truncate()
                    .child(tool.info.description.clone()),
            );
        }
        let _ = enabled;

        let key_cb = policy_key.clone();
        let hover_bg = to_hsla(p.hover.composite_over(p.surface));
        let mut row = div()
            .id(SharedString::from(format!("mcp-tool-row-{idx}")))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(14.0))
            .px(px(18.0))
            .py(px(12.0))
            .hover(move |st| st.bg(hover_bg))
            .child(left)
            .child(
                toggle_switch_md(
                    SharedString::from(format!("mcp-tool-toggle-{idx}")),
                    enabled,
                )
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    this.toggle_tool_enabled(key_cb.clone(), *checked, cx);
                })),
            );
        if !enabled {
            row = row.opacity(0.58);
        }
        if idx + 1 < total {
            row = row
                .border_b_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)));
        }
        card = card.child(row);
    }

    card
}

fn render_logs_card(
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
                for line in ls {
                    body = body.child(render_log_line(line, cx));
                }
                body.into_any_element()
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
        let lower = rest.to_ascii_lowercase();
        let col = if tag == "[spanbay]" {
            if lower.contains("failed") || lower.contains("error") || lower.contains("enoent") {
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

fn render_danger_footer(
    sv: &AgentMcpServerView,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    let sid = sv.server.id.clone();
    let sname = sv.server.name.clone();
    h_row()
        .w_full()
        .justify_start()
        .pt(px(2.0))
        .px(px(2.0))
        .child(
            btn_danger_link("mcp-detail-delete-btn", s.mcp_btn_delete_server(), cx).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.request_delete(sid.clone(), sname.clone(), cx);
                }),
            ),
        )
}
