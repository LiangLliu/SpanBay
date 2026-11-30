//! Render helpers and JSON/key-value parsers for `McpSheet`.

use std::collections::BTreeMap;

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::agent::mcp::McpTransportConfig;
use spanbay_desktop::core::agent::model::AgentMcpServer;

use crate::ui::{
    Disableable as _, ScrollableElement as _, Tone, UiIcon, WindowExt as _, alert_banner,
    btn_ghost, btn_primary, btn_secondary, h_row, icon_xs, multiline_input, tab_bar_segmented,
    tab_item, text_input, to_hsla, toggle_switch, v_col,
};

use super::mcp_sheet::McpSheet;

pub(super) fn render_form_mode(
    sheet: &McpSheet,
    p: &spanbay_desktop::theme::ResolvedPalette,
    cx: &mut Context<McpSheet>,
) -> gpui_kit::Div {
    let ent = cx.entity().clone();
    let transport_seg = tab_bar_segmented("mcp-sheet-transport-seg")
        .selected_index(usize::from(sheet.is_http))
        .child(tab_item("stdio"))
        .child(tab_item("Streamable HTTP"))
        .on_click(move |idx, _, cx| {
            ent.update(cx, |this, cx| {
                this.is_http = *idx == 1;
                this.test_result = None;
                this.error_msg = None;
                this.needs_stdio_confirm = false;
                cx.notify();
            });
        });

    let mut fields = v_col()
        .flex_1()
        .min_h_0()
        .gap(px(12.0))
        .pr(px(4.0))
        .overflow_y_scrollbar()
        .child(field_block(
            crate::ui::tr(cx).settings().mcp_sheet_render_server_name(),
            text_input(&sheet.name_input),
            p,
        ))
        .child(field_block(
            crate::ui::tr(cx).settings().tools_form_transport(),
            transport_seg,
            p,
        ));

    if sheet.is_http {
        fields = fields
            .child(field_block(
                crate::ui::tr(cx).settings().mcp_sheet_render_endpoint_url(),
                h_row()
                    .gap(px(6.0))
                    .child(div().flex_1().min_w_0().child(text_input(&sheet.url_input)))
                    .child(crate::views::global_ref_picker::global_ref_insert_popover(
                        "mcp-url-glob",
                        sheet.url_input.clone(),
                        false,
                        cx,
                    )),
                p,
            ))
            .child(field_block(
                crate::ui::tr(cx)
                    .settings()
                    .mcp_sheet_render_headers_name_value_per_line(),
                v_col()
                    .gap(px(4.0))
                    .child(multiline_input(&sheet.headers_input).h(px(88.0)))
                    .child(
                        h_row()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.muted))
                                    .child(crate::ui::tr(cx).settings().mcp_global_ref_hint()),
                            )
                            .child(
                                crate::views::global_ref_picker::global_ref_insert_textarea_popover(
                                    "mcp-hdr-glob",
                                    sheet.headers_input.clone(),
                                    true,
                                    cx,
                                ),
                            ),
                    ),
                p,
            ));
    } else {
        fields = fields
            .child(field_block(
                crate::ui::tr(cx).settings().mcp_sheet_render_command(),
                text_input(&sheet.command_input),
                p,
            ))
            .child(field_block(
                crate::ui::tr(cx)
                    .settings()
                    .mcp_sheet_render_arguments_one_per_line(),
                multiline_input(&sheet.args_input).h(px(80.0)),
                p,
            ))
            .child(field_block(
                crate::ui::tr(cx)
                    .settings()
                    .mcp_sheet_render_working_directory_optional(),
                h_row()
                    .gap(px(6.0))
                    .child(div().flex_1().child(text_input(&sheet.cwd_input)))
                    .child(
                        btn_secondary(
                            "mcp-pick-cwd",
                            crate::ui::tr(cx).settings().mcp_sheet_render_browse(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.pick_cwd(window, cx))),
                    ),
                p,
            ))
            .child(field_block(
                crate::ui::tr(cx)
                    .settings()
                    .mcp_sheet_render_environment_key_value_per_line(),
                v_col()
                    .gap(px(4.0))
                    .child(multiline_input(&sheet.env_input).h(px(80.0)))
                    .child(
                        h_row()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.muted))
                                    .child(crate::ui::tr(cx).settings().mcp_global_ref_hint()),
                            )
                            .child(
                                crate::views::global_ref_picker::global_ref_insert_textarea_popover(
                                    "mcp-env-glob",
                                    sheet.env_input.clone(),
                                    false,
                                    cx,
                                ),
                            ),
                    ),
                p,
            ));
    }

    fields = fields
        .child(field_block(
            crate::ui::tr(cx)
                .settings()
                .mcp_sheet_render_call_timeout_seconds_default_120(),
            div().w(px(120.0)).child(text_input(&sheet.timeout_input)),
            p,
        ))
        .children((!sheet.is_new()).then(|| {
            h_row()
                .justify_between()
                .py(px(6.0))
                .child(
                    v_col()
                        .flex_1()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(to_hsla(p.ink))
                                .child(
                                    crate::ui::tr(cx)
                                        .settings()
                                        .mcp_sheet_render_trust_this_server(),
                                ),
                        )
                        .child(
                            div().text_xs().text_color(to_hsla(p.muted)).child(
                                crate::ui::tr(cx)
                                    .settings()
                                    .mcp_sheet_render_may_run_tools_it_marks(),
                            ),
                        ),
                )
                .child(
                    toggle_switch("mcp-sheet-trust", sheet.trusted).on_change(cx.listener(
                        |this, c: &bool, _, cx| {
                            this.trusted = *c;
                            cx.notify();
                        },
                    )),
                )
        }))
        .child(
            h_row()
                .justify_between()
                .py(px(4.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.ink))
                        .child(crate::ui::tr(cx).settings().mcp_sheet_render_enabled()),
                )
                .child(
                    toggle_switch("mcp-sheet-en", sheet.enabled).on_change(cx.listener(
                        |this, c: &bool, _, cx| {
                            this.enabled = *c;
                            this.needs_stdio_confirm = false;
                            cx.notify();
                        },
                    )),
                ),
        );

    if let Some(tr) = &sheet.test_result {
        let (tone, msg) = if tr.ok {
            let srv_name = tr.server.as_deref().unwrap_or("MCP");
            (
                Tone::Success,
                crate::ui::tr(cx)
                    .settings()
                    .mcp_sheet_render_connected_in_ms_tool_s(
                        srv_name,
                        tr.elapsed_ms,
                        tr.tool_names.len(),
                    ),
            )
        } else {
            let err = tr
                .error
                .as_deref()
                .unwrap_or_else(|| crate::ui::tr(cx).settings().mcp_sheet_render_test_failed());
            (Tone::Danger, err.to_owned())
        };
        fields = fields.child(alert_banner(tone, msg, None, cx));
    }

    if sheet.needs_stdio_confirm {
        fields = fields.child(alert_banner(
            Tone::Warning,
            crate::ui::tr(cx)
                .settings()
                .mcp_sheet_render_this_stdio_command_runs_outside(),
            None,
            cx,
        ));
    }

    if let Some(err) = &sheet.error_msg {
        fields = fields.child(alert_banner(Tone::Danger, err.clone(), None, cx));
    }

    let save_label = if sheet.needs_stdio_confirm {
        crate::ui::tr(cx).settings().mcp_sheet_render_confirm_save()
    } else {
        crate::ui::tr(cx).common().save()
    };
    let confirm_flag = sheet.needs_stdio_confirm;

    v_col().size_full().gap(px(12.0)).child(fields).child(
        h_row()
            .justify_between()
            .pt(px(10.0))
            .border_t_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)))
            .child(
                btn_secondary(
                    "mcp-sheet-test",
                    if sheet.testing {
                        crate::ui::tr(cx).settings().mcp_sheet_render_testing()
                    } else {
                        crate::ui::tr(cx).settings().network_test()
                    },
                )
                .icon(icon_xs(UiIcon::Zap))
                .disabled(sheet.testing || sheet.saving)
                .on_click(cx.listener(|this, _, _, cx| this.run_test(cx))),
            )
            .child(
                h_row()
                    .gap(px(8.0))
                    .child(
                        btn_ghost("mcp-sheet-cancel", crate::ui::tr(cx).common().cancel())
                            .on_click(|_, window, cx| window.close_sheet(cx)),
                    )
                    .child(
                        btn_primary("mcp-sheet-save", save_label)
                            .disabled(sheet.saving || sheet.testing)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.save_form(confirm_flag, cx)),
                            ),
                    ),
            ),
    )
}

pub(super) fn render_json_mode(
    sheet: &McpSheet,
    p: &spanbay_desktop::theme::ResolvedPalette,
    cx: &mut Context<McpSheet>,
) -> gpui_kit::Div {
    let mut col = v_col()
        .size_full()
        .gap(px(12.0))
        .child(
            div().text_xs().text_color(to_hsla(p.muted)).child(
                crate::ui::tr(cx)
                    .settings()
                    .mcp_sheet_render_paste_claude_desktop_cursor_mcpservers(),
            ),
        )
        .child(
            v_col()
                .flex_1()
                .min_h(px(260.0))
                .w_full()
                .child(multiline_input(&sheet.json_input).h_full()),
        );

    if sheet.needs_stdio_confirm {
        col = col.child(alert_banner(
            Tone::Warning,
            crate::ui::tr(cx)
                .settings()
                .mcp_sheet_render_this_stdio_command_runs_outside(),
            None,
            cx,
        ));
    }

    if let Some(err) = &sheet.error_msg {
        col = col.child(alert_banner(Tone::Danger, err.clone(), None, cx));
    }

    let import_label = if sheet.needs_stdio_confirm {
        crate::ui::tr(cx).settings().mcp_sheet_render_confirm_save()
    } else {
        crate::ui::tr(cx)
            .settings()
            .mcp_sheet_render_validate_import()
    };
    let confirm_flag = sheet.needs_stdio_confirm;

    col.child(
        h_row()
            .justify_end()
            .gap(px(8.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)))
            .child(
                btn_ghost("mcp-json-cancel", crate::ui::tr(cx).common().cancel())
                    .on_click(|_, window, cx| window.close_sheet(cx)),
            )
            .child(
                btn_primary("mcp-json-import", import_label)
                    .disabled(sheet.saving)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.import_json(confirm_flag, cx)),
                    ),
            ),
    )
}

fn field_block(
    label: &str,
    control: impl IntoElement,
    p: &spanbay_desktop::theme::ResolvedPalette,
) -> gpui_kit::Div {
    v_col()
        .gap(px(4.0))
        .child(
            div()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink_2))
                .child(SharedString::from(label.to_owned())),
        )
        .child(control)
}

pub(super) fn parse_kv_lines(raw: &str, sep: char) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(sep) {
            let key = k.trim();
            if !key.is_empty() {
                map.insert(key.to_owned(), v.trim().to_owned());
            }
        }
    }
    map
}

pub(super) fn serialize_mcp_json(servers: &[AgentMcpServer]) -> String {
    let mut map = serde_json::Map::new();
    for s in servers {
        let mut o = match &s.transport {
            McpTransportConfig::Stdio {
                command,
                args,
                env,
                env_allow,
                cwd,
            } => {
                let mut o = serde_json::Map::new();
                o.insert("command".into(), serde_json::Value::String(command.clone()));
                if !args.is_empty() {
                    o.insert("args".into(), serde_json::json!(args));
                }
                if !env.is_empty() {
                    o.insert("env".into(), serde_json::json!(env));
                }
                if !env_allow.is_empty() {
                    o.insert("env_allow".into(), serde_json::json!(env_allow));
                }
                if let Some(c) = cwd {
                    o.insert("cwd".into(), serde_json::Value::String(c.clone()));
                }
                o
            }
            McpTransportConfig::Http { url, headers } => {
                let mut o = serde_json::Map::new();
                o.insert("url".into(), serde_json::Value::String(url.clone()));
                if !headers.is_empty() {
                    o.insert("headers".into(), serde_json::json!(headers));
                }
                o
            }
        };
        o.insert("enabled".into(), serde_json::Value::Bool(s.enabled));
        o.insert("trusted".into(), serde_json::Value::Bool(s.trusted));
        let entry = serde_json::Value::Object(o);
        map.insert(s.name.clone(), entry);
    }
    serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": map }))
        .unwrap_or_else(|_| "{\n  \"mcpServers\": {}\n}".to_owned())
}

pub(super) fn parse_mcp_servers_json(
    raw: &str,
    existing: &[AgentMcpServer],
    lang: spanbay_desktop::core::model::settings::Language,
) -> Result<(Vec<AgentMcpServer>, usize, usize), String> {
    let s = crate::ui::Tr(lang).settings();
    let root: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| s.agent_mcp_err_json_parse(e))?;
    let Some(servers_obj) = root.get("mcpServers").and_then(|v| v.as_object()) else {
        return Err(s.agent_mcp_err_top_object().to_owned());
    };
    let mut out = Vec::new();
    let mut added = 0usize;
    let mut updated = 0usize;
    for (name, val) in servers_obj {
        let Some(obj) = val.as_object() else {
            return Err(s.agent_mcp_err_entry_object(name));
        };
        let prev = existing.iter().find(|s| s.name == *name);
        if prev.is_some() {
            updated += 1;
        } else {
            added += 1;
        }
        let existing_id = prev.map(|s| s.id.clone()).unwrap_or_default();
        let transport = if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
            let headers = obj
                .get("headers")
                .and_then(|v| v.as_object())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                        .collect()
                })
                .unwrap_or_default();
            McpTransportConfig::Http {
                url: url.to_owned(),
                headers,
            }
        } else if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
            let args = obj
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            let env = obj
                .get("env")
                .and_then(|v| v.as_object())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                        .collect()
                })
                .unwrap_or_default();
            let env_allow = obj
                .get("env_allow")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_else(|| match prev.map(|s| &s.transport) {
                    Some(McpTransportConfig::Stdio { env_allow, .. }) => env_allow.clone(),
                    _ => Vec::new(),
                });
            let cwd = obj.get("cwd").and_then(|v| v.as_str()).map(str::to_owned);
            McpTransportConfig::Stdio {
                command: cmd.to_owned(),
                args,
                env,
                env_allow,
                cwd,
            }
        } else {
            return Err(s.agent_mcp_err_entry_target(name));
        };
        let (enabled, trusted) = match prev {
            Some(old) => (
                obj.get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(old.enabled),
                obj.get("trusted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(old.trusted),
            ),
            None => (false, false),
        };
        out.push(AgentMcpServer {
            id: existing_id,
            name: name.clone(),
            transport,
            enabled,
            trusted,
            updated_at_ms: 0,
        });
    }
    Ok((out, added, updated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use spanbay_desktop::core::model::settings::Language;

    #[test]
    fn mcp_json_round_trip_preserves_env_allow_and_trust_flags() {
        let existing = vec![AgentMcpServer {
            id: "srv-1".to_owned(),
            name: "docs".to_owned(),
            transport: McpTransportConfig::Stdio {
                command: "npx".to_owned(),
                args: vec!["-y".to_owned(), "docs-mcp".to_owned()],
                env: BTreeMap::from([("TOKEN".to_owned(), "secret".to_owned())]),
                env_allow: vec!["AWS_REGION".to_owned()],
                cwd: Some("/tmp/work".to_owned()),
            },
            enabled: true,
            trusted: true,
            updated_at_ms: 42,
        }];

        let serialized = serialize_mcp_json(&existing);
        let (parsed, added, updated) =
            parse_mcp_servers_json(&serialized, &existing, Language::En).expect("valid JSON");
        assert_eq!(added, 0);
        assert_eq!(updated, 1);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "srv-1");
        assert!(parsed[0].enabled);
        assert!(parsed[0].trusted);
        assert_eq!(parsed[0].transport, existing[0].transport);

        // New server entry without command/url must fail validation.
        let bad = r#"{"mcpServers":{"broken":{"args":["--help"]}}}"#;
        assert!(parse_mcp_servers_json(bad, &existing, Language::En).is_err());
    }
}
