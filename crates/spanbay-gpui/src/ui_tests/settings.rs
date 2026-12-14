//! Settings pages, their validation and drafts, MCP servers and the language default.

use super::support::{wait_for_refresh as wait_for, *};

#[gpui_kit::test]
fn settings_every_page_and_mutations_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::settings::{Language, SettingsSection as CoreSection};

    use crate::ui::apply_language;
    use crate::views::settings::SettingsView;
    use crate::views::settings::state_inputs::{
        ProxyModeChoice, SettingsModal, section_matches_query,
    };

    let rt = open_runtime(cx);

    cx.update(|cx| {
        apply_language(Language::ZhCn, cx);
    });

    let (view, visual) = cx.add_window_view(|window, cx| {
        SettingsView::new(
            SettingsSection::General,
            spanbay_desktop::theme::ThemePreferences::default(),
            window,
            cx,
        )
    });
    visual.run_until_parked();

    // Search uses the section's translated labels and keyword catalogue, not fixed copy.
    for section in SettingsSection::ALL {
        for language in [Language::En, Language::ZhCn] {
            assert!(section_matches_query(section, section.label(language)));
        }
    }
    let keywords = spanbay_desktop::i18n::tr(Language::En).settings();
    for (section, terms) in [
        (SettingsSection::Network, keywords.kw_network()),
        (SettingsSection::Editor, keywords.kw_editor()),
        (SettingsSection::Routing, keywords.kw_routing()),
        (SettingsSection::Data, keywords.kw_data()),
        (SettingsSection::Shortcuts, keywords.kw_shortcuts()),
    ] {
        for term in terms.split_whitespace() {
            assert!(section_matches_query(section, term), "{section:?}: {term}");
        }
    }

    // 3. Typing into numeric inputs commits on Blur; editor sliders commit on Release.
    let blur_with = |visual: &mut gpui_kit::VisualTestContext,
                     input: fn(&SettingsView) -> gpui_kit::Entity<crate::ui::InputState>,
                     value: &'static str| {
        visual.update(|window, cx| {
            let input = input(view.read(cx));
            input.update(cx, |i, cx| {
                i.set_value(value, window, cx);
                cx.emit(crate::ui::InputEvent::Blur);
            });
            window.refresh();
        });
    };
    blur_with(visual, |v| v.inputs.req_timeout_ms.clone(), "45000");
    blur_with(visual, |v| v.inputs.mock_latency_ms.clone(), "125");
    visual.update(|window, cx| {
        let slider = view.read(cx).inputs.tab_size_slider.clone();
        slider.update(cx, |s, cx| {
            s.set_value(4.0, window, cx);
            cx.emit(crate::ui::SliderEvent::Release(s.value()));
        });
    });
    assert!(
        wait_for(visual, |cx| {
            let s = &view.read(cx).settings;
            s.network.timeout_ms == 45_000
                && s.editor.tab_size == 4
                && s.mock.default_latency_ms == 125
        }),
        "blurred inputs and released sliders must persist and sync back into SettingsView"
    );

    // 4. Invalid numeric input stays inline under its field (no page banner), keeps the
    //    draft, and leaving the page reverts it.
    blur_with(visual, |v| v.inputs.req_timeout_ms.clone(), "not-a-number");
    visual.update(|window, cx| {
        let v = view.read(cx);
        assert!(v.last_save_error);
        assert!(
            v.flash.is_none(),
            "validation errors never use the page banner"
        );
        assert!(v.inputs.error_for(&v.inputs.req_timeout_ms).is_some());
        window.refresh();
    });
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.set_section(SettingsSection::Mock, cx));
        let v = view.read(cx);
        assert!(
            v.inputs.field_errors.is_empty(),
            "leaving the page reverts invalid drafts"
        );
        assert_eq!(v.settings.network.timeout_ms, 45_000);
    });

    // 5. Shortcut Key Recorder: reject conflicting & OS-reserved keys, accept unique custom key.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Shortcuts, cx);
            v.start_edit_shortcut("app.palette", window, cx);
        });
        redraw(window, cx);
    });
    // Conflict with app.sidebar (`secondary-b`) must be rejected.
    visual.simulate_keystrokes(&sec_key("b"));
    visual.update(|_, cx| {
        let saved = view.update(cx, |v, cx| v.save_shortcut_recorder(cx));
        assert!(!saved, "conflicting shortcut must not save");
        assert_eq!(view.read(cx).recording_shortcut_id(), Some("app.palette"));
    });
    // OS-reserved key (`secondary-c` Copy) must also be hard-blocked.
    visual.simulate_keystrokes(&sec_key("c"));
    visual.update(|_, cx| {
        let saved = view.update(cx, |v, cx| v.save_shortcut_recorder(cx));
        assert!(!saved, "OS-reserved shortcut must not save");
        assert_eq!(view.read(cx).recording_shortcut_id(), Some("app.palette"));
    });
    // Unique key (`secondary-shift-k`) is accepted and persisted.
    visual.simulate_keystrokes(&sec_key("shift-k"));
    visual.update(|window, cx| {
        let saved = view.update(cx, |v, cx| v.save_shortcut_recorder(cx));
        assert!(saved, "unique recorded shortcut must save");
        assert!(view.read(cx).recording_shortcut_id().is_none());
        window.refresh();
    });
    assert!(
        wait_for(visual, |cx| {
            view.read(cx)
                .settings
                .shortcuts
                .overrides
                .get("app.palette")
                .map(String::as_str)
                == Some("secondary-shift-k")
        }),
        "custom shortcut override must persist"
    );
    // 6. Proxy mode toggle (Direct) and no_proxy add/remove.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Network, cx);
            v.select_proxy_mode(ProxyModeChoice::Direct, cx);
            v.inputs
                .no_proxy_add
                .update(cx, |i, cx| i.set_value("corp.internal", window, cx));
            v.add_no_proxy_entry(window, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, |cx| {
            let net = &view.read(cx).settings.network;
            net.proxy_url == "direct" && net.no_proxy.iter().any(|h| h == "corp.internal")
        }),
        "proxy mode and no_proxy edits must persist"
    );

    // 7. Reset-All confirmation modal render + Esc dismiss + Reset All + 60s Undo restore.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Advanced, cx);
            v.modal = Some(SettingsModal::ConfirmResetAll);
            cx.notify();
        });
        window.refresh();
        let dismissed = view.update(cx, |v, cx| v.dismiss_modal_if_open(cx));
        assert!(dismissed);
        assert!(view.read(cx).modal.is_none());

        view.update(cx, |v, cx| v.reset_all(cx));
    });
    assert!(
        wait_for(visual, |cx| {
            let v = view.read(cx);
            v.can_undo_reset_all
                && v.settings.network.timeout_ms == 30_000
                && v.settings.editor.tab_size == 2
                && v.settings.shortcuts.overrides.is_empty()
        }),
        "reset_all must restore factory defaults and arm undo"
    );

    visual.update(|_window, cx| {
        view.update(cx, |v, cx| v.undo_last_reset(cx));
    });
    assert!(
        wait_for(visual, |cx| {
            let v = view.read(cx);
            !v.can_undo_reset_all
                && v.settings.network.timeout_ms == 45_000
                && v.settings.editor.tab_size == 4
                && v.settings
                    .shortcuts
                    .overrides
                    .get("app.palette")
                    .map(String::as_str)
                    == Some("secondary-shift-k")
        }),
        "undo_last_reset must restore prior custom settings"
    );

    // 7b. Numeric input auto-save on Blur (`req_retry_count`), Code & Editor sliders
    //     (`tab_size_slider`, `line_height_slider`), and per-page Restore Defaults isolation.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Requests, cx);
            v.inputs.req_retry_count.update(cx, |i, cx| {
                i.set_value("5", window, cx);
                cx.emit(crate::ui::InputEvent::Blur);
            });
            v.inputs.tab_size_slider.update(cx, |s, cx| {
                s.set_value(8.0, window, cx);
                cx.emit(crate::ui::SliderEvent::Release(s.value()));
            });
            v.inputs.line_height_slider.update(cx, |s, cx| {
                s.set_value(175.0, window, cx);
                cx.emit(crate::ui::SliderEvent::Release(s.value()));
            });
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, |cx| {
            let s = &view.read(cx).settings;
            s.network.retry_count == 5
                && s.editor.tab_size == 8
                && s.editor.line_height_percent == 175
        }),
        "req_retry_count must auto-save on Blur and editor sliders on Release"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.modal = Some(SettingsModal::ConfirmRestorePage(SettingsSection::Requests));
            cx.notify();
        });
        window.refresh();
        view.update(cx, |v, cx| {
            v.modal = None;
            v.reset_page_defaults(SettingsSection::Requests, window, cx);
        });
    });
    assert!(
        wait_for(visual, |cx| {
            let s = &view.read(cx).settings;
            s.network.timeout_ms == 30_000
                && s.network.retry_count == 0
                && s.editor.tab_size == 8
                && s.mock.default_latency_ms == 125
        }),
        "reset_page_defaults(Requests) must restore only Requests defaults (keeping Editor tab_size)"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.reset_page_defaults(SettingsSection::Appearance, window, cx);
        });
    });
    assert!(
        wait_for(visual, |cx| view.read(cx).settings.editor.tab_size == 8),
        "reset_page_defaults(Appearance) must not touch Editor tab_size"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Editor, cx);
            v.reset_page_defaults(SettingsSection::Editor, window, cx);
        });
    });
    assert!(
        wait_for(visual, |cx| {
            let s = &view.read(cx).settings;
            s.editor.tab_size == 2 && s.appearance.mono_font_size == 12
        }),
        "reset_page_defaults(Editor) must restore global editor.tab_size and mono_font_size"
    );

    // 7b. Settings › Calls & Failover inline validation (`circuit_open_s <= circuit_open_max_s`)
    //     and reset_page_defaults(Routing).
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.set_section(SettingsSection::Routing, cx));
    });
    blur_with(visual, |v| v.inputs.gw_cb_open_s.clone(), "999");
    visual.update(|window, cx| {
        let v = view.read(cx);
        assert!(
            v.routing_ui
                .field_errors
                .contains_key("gateway.circuit_open_s"),
            "circuit_open_s > circuit_open_max_s must record an inline validation error"
        );
        assert_eq!(
            v.settings.ai.gateway.circuit_open_s, 30,
            "rejected circuit_open_s must not overwrite persisted value"
        );
        view.update(cx, |v, cx| {
            v.reset_page_defaults(SettingsSection::Routing, window, cx);
        });
        assert!(
            view.read(cx).routing_ui.field_errors.is_empty(),
            "reset_page_defaults(Routing) must clear inline field errors"
        );
    });

    // 7c. Usage retention lives on Data & Sync; gateway capture lives on Gateway › Access.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.patch_section(
                CoreSection::Ai,
                serde_json::json!({ "providers": { "balance_refresh_min": 30 } }),
                cx,
            );
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, |cx| {
            view.read(cx).settings.ai.providers.balance_refresh_min == 30
        }),
        "seed balance_refresh_min = 30"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Data, cx);
            v.select_usage_retention_days(90, cx);
            v.patch_section(
                CoreSection::Ai,
                serde_json::json!({ "gateway": { "capture_mode": "all" } }),
                cx,
            );
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, |cx| {
            let v = view.read(cx);
            v.settings.ai.gateway.capture_mode
                == spanbay_desktop::core::model::settings::limits::CaptureMode::All
                && v.settings.ai.providers.usage_retention_days == 90
                && v.usage_retention_preview.is_some()
        }),
        "Data & Sync must persist retention = 90 and refresh the prune preview"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.reset_page_defaults(SettingsSection::Data, window, cx)
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, |cx| {
            let s = &view.read(cx).settings.ai;
            s.gateway.capture_mode
                == spanbay_desktop::core::model::settings::limits::CaptureMode::All
                && s.providers.usage_retention_days == 365
                && s.providers.balance_refresh_min == 30
        }),
        "reset_page_defaults(Data) restores usage retention without touching capture or balance"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn settings_agent_pages_validation_and_draft_guard(cx: &mut TestAppContext) {
    use crate::views::settings::SettingsView;

    let rt = open_runtime(cx);

    let (view, visual) = cx.add_window_view(|window, cx| {
        SettingsView::new(
            SettingsSection::Agent,
            spanbay_desktop::theme::ThemePreferences::default(),
            window,
            cx,
        )
    });
    visual.run_until_parked();

    let agent = visual
        .read(|cx| view.read(cx).agent_view.clone())
        .expect("AgentSettingsView mounted");

    // 1. Out-of-range numeric commit triggers inline error without persisting.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| v.set_section(SettingsSection::Agent, cx));
        agent.update(cx, |a, cx| {
            a.compact_pct_input.update(cx, |i, cx| {
                i.set_value("999", window, cx);
                cx.emit(crate::ui::InputEvent::Blur);
            });
        });
        window.refresh();
    });
    visual.read(|cx| {
        assert!(agent.read(cx).has_error(cx));
    });
    assert_eq!(settings_get(rt.state()).ai.agent.compact_threshold_pct, 85);

    // 2. Uncommitted numeric draft reverts when leaving Agent page.
    visual.update(|window, cx| {
        agent.update(cx, |a, cx| {
            a.compact_pct_input
                .update(cx, |i, cx| i.set_value("77", window, cx));
        });
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Personalization, cx)
        });
        window.refresh();
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        assert!(!agent.read(cx).has_error(cx));
        assert_eq!(
            agent.read(cx).compact_pct_input.read(cx).value().as_str(),
            "85"
        );
    });

    // 3. Personalization global instructions uses a real multi-line textarea filling its
    //    280px height, inserts newlines on Enter, and keeps unsaved drafts across tab switches.
    visual.update(|window, cx| {
        redraw(window, cx);
        let instr = agent.read(cx).instructions_input.clone();
        assert!(
            instr.read(cx).is_multi_line(),
            "global instructions input must be multi-line"
        );
        let painted_h = instr.read(cx).input_bounds().size.height;
        assert!(
            painted_h >= gpui_kit::px(240.0),
            "global instructions textarea must fill its 280px box instead of collapsing to one row (got {painted_h:?})"
        );
        instr.update(cx, |i, cx| {
            i.focus(window, cx);
            i.insert("Keep answers short.", window, cx);
        });
        window.dispatch_action(
            Box::new(crate::ui::Enter {
                secondary: false,
                shift: false,
            }),
            cx,
        );
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        let instr = agent.read(cx).instructions_input.clone();
        instr.update(cx, |i, cx| {
            i.insert("Plan before editing.", window, cx);
        });
        window.refresh();
        assert!(agent.read(cx).has_unsaved());
        view.update(cx, |v, cx| v.set_section(SettingsSection::Tools, cx));
        window.refresh();
        assert!(!agent.read(cx).has_unsaved());
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Personalization, cx)
        });
        window.refresh();
        assert!(agent.read(cx).has_unsaved());
        assert_eq!(
            agent.read(cx).instructions_input.read(cx).value().as_str(),
            "Keep answers short.\nPlan before editing."
        );
    });

    // 4. Back-to-back list additions serialize cleanly and tasks are pruned once done.
    let blocked_input = visual.read(|cx| agent.read(cx).blocked_cmd_input.clone());
    visual.update(|window, cx| {
        view.update(cx, |v, cx| v.set_section(SettingsSection::Permissions, cx));
        blocked_input.update(cx, |i, cx| {
            i.set_value("cmd-one *", window, cx);
            cx.emit(crate::ui::InputEvent::PressEnter {
                secondary: false,
                shift: false,
            });
        });
    });
    visual.update(|window, cx| {
        blocked_input.update(cx, |i, cx| {
            i.set_value("cmd-two *", window, cx);
            cx.emit(crate::ui::InputEvent::PressEnter {
                secondary: false,
                shift: false,
            });
        });
        agent.update(cx, |a, cx| {
            a.reload_all(cx);
            a.reload_all(cx);
        });
    });
    let settled = poll_until(visual, |visual| {
        visual.read(|cx| {
            let a = agent.read(cx);
            a.settings.ai.agent.blocked_commands == ["cmd-one *", "cmd-two *"]
                && !a.is_loading()
                && a.pending_task_count() == 0
        })
    });
    assert!(
        settled,
        "back-to-back list edits and reloads must settle in order"
    );

    rt.shutdown_blocking();
}

/// Mounts `AgentSettingsView` on the MCP page and returns its MCP sub-view.
fn mount_mcp(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::Entity<crate::views::settings::agent::mcp::McpSettingsView>,
    &mut gpui_kit::VisualTestContext,
) {
    use crate::views::settings::agent::AgentSettingsView;

    let mut agent_slot = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
        agent_slot = Some(agent.clone());
        Root::new(agent, window, cx)
    });
    let agent = agent_slot.expect("agent view");
    let mcp = visual.read(|cx| agent.read(cx).mcp_view.clone());
    visual.run_until_parked();
    (mcp, visual)
}

/// A stored-shape stdio MCP server with no env (`id` may be empty for a new server).
fn stdio_server(
    id: &str,
    name: &str,
    argv: &[&str],
    trusted: bool,
) -> spanbay_desktop::core::model::agent::AgentMcpServer {
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;

    let (command, args) = argv.split_first().expect("command");
    spanbay_desktop::core::model::agent::AgentMcpServer {
        id: id.to_owned(),
        name: name.to_owned(),
        transport: McpTransportConfig::Stdio {
            command: (*command).to_owned(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            env: std::collections::BTreeMap::new(),
            env_allow: Vec::new(),
            cwd: None,
        },
        enabled: true,
        trusted,
        updated_at_ms: 0,
    }
}

#[gpui_kit::test]
fn mcp_json_edit_of_an_enabled_stdio_command_asks_before_saving(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{agent_mcp_server_list, agent_mcp_server_save};
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::state::{McpEditMode, McpModal};

    let rt = open_runtime(cx);
    let srv = stdio_server("mcp-json-test", "fs", &["npx", "-y", "srv"], true);
    let _ = agent_mcp_server_save(rt.state(), srv, true).expect("seed mcp server");
    let (mcp, visual) = mount_mcp(cx);
    expect_soon(visual, |visual| {
        visual.read(|cx| mcp.read(cx).servers.len() == 1 && mcp.read(cx).pending_task_count() == 0)
    });

    // Editing an enabled stdio server's command in JSON requires centered modal confirmation.
    let edited_json = r#"{"mcpServers":{"fs":{"command":"uvx","args":["-y","srv"],"enabled":true,"trusted":true}}}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new_json(window, cx);
            assert_eq!(v.edit_mode, McpEditMode::Json);
            v.json_input
                .update(cx, |i, cx| i.set_value(edited_json, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_))))
    });
    visual.read(|cx| {
        let v = mcp.read(cx);
        assert!(
            matches!(&v.modal, Some(McpModal::StdioConfirm(info)) if info.argv_display == "uvx -y srv"),
            "enabled stdio transport edit in JSON must open StdioConfirm modal with exact argv"
        );
    });

    // Confirming completes the save (the core drops trust on the transport change).
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |_| {
        agent_mcp_server_list(rt.state())
            .expect("list servers")
            .first()
            .is_some_and(|server| {
                matches!(&server.server.transport, McpTransportConfig::Stdio { command, .. } if command == "uvx")
            })
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_redesign_command_split_sse_stdio_confirm_delete_and_review(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_mcp_server_list;
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::state::{McpModal, McpPageRoute, McpTransportKind};

    let rt = open_runtime(cx);
    let (mcp, visual) = mount_mcp(cx);

    // 1. Command-line paste auto-splits into command + args, and stdio save demands confirm.
    let cmd_input = visual.read(|cx| mcp.read(cx).command_input.clone());
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new(window, cx);
            v.name_input
                .update(cx, |i, cx| i.set_value("fs-local", window, cx));
        });
        window.refresh();
        cmd_input.update(cx, |i, cx| i.focus(window, cx));
    });
    // Char-by-char typing never scrambles mid-edit; Enter/Blur splits cleanly.
    visual.simulate_input("npx -y @modelcontextprotocol/server-filesystem \"/tmp/my docs\"");
    visual.run_until_parked();
    visual.read(|cx| {
        assert_eq!(
            mcp.read(cx).command_input.read(cx).value().as_str(),
            "npx -y @modelcontextprotocol/server-filesystem \"/tmp/my docs\""
        );
    });
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    visual.read(|cx| {
        let v = mcp.read(cx);
        assert_eq!(v.command_input.read(cx).value().as_str(), "npx");
        assert_eq!(
            v.args_input.read(cx).value().as_str(),
            "-y @modelcontextprotocol/server-filesystem \"/tmp/my docs\""
        );
    });

    // Invalid timeout rejected inline before calling core.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.timeout_input
                .update(cx, |i, cx| i.set_value("2", window, cx));
            v.submit_save(window, cx);
        });
    });
    visual.run_until_parked();
    assert!(agent_mcp_server_list(rt.state()).expect("list").is_empty());
    assert!(visual.read(|cx| mcp.read(cx).modal.is_none()));

    // Valid timeout + stdio save opens centered StdioConfirm modal (nothing persisted yet).
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.timeout_input
                .update(cx, |i, cx| i.set_value("180", window, cx));
            v.add_env_row(window, cx);
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_))))
    });
    visual.update(|window, cx| {
        redraw(window, cx);
    });
    assert!(agent_mcp_server_list(rt.state()).expect("list").is_empty());
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |visual| {
        agent_mcp_server_list(rt.state()).expect("list").len() == 1
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });

    // 2. SSE server creation saves McpTransportConfig::Sse without stdio confirm modal.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new(window, cx);
            v.name_input
                .update(cx, |i, cx| i.set_value("legacy-sse", window, cx));
            v.set_transport(McpTransportKind::Sse, window, cx);
            v.url_input.update(cx, |i, cx| {
                i.set_value("https://mcp.example.com/sse", window, cx)
            });
            v.headers_open = true;
            v.headers_json_input.update(cx, |i, cx| {
                i.set_value(r#"{"Authorization":"Bearer test-token"}"#, window, cx)
            });
            v.headers_open = false;
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |_| {
        agent_mcp_server_list(rt.state()).expect("list").len() == 2
    });
    let servers = agent_mcp_server_list(rt.state()).expect("list");
    let sse_srv = servers
        .iter()
        .find(|s| s.server.name == "legacy-sse")
        .expect("SSE server saved");
    assert!(matches!(
        &sse_srv.server.transport,
        McpTransportConfig::Sse { url, headers }
            if url == "https://mcp.example.com/sse" && headers.contains_key("Authorization")
    ));
    let sse_id = sse_srv.server.id.clone();

    // 3. Approve tools marks server trusted.
    visual.update(|_w, cx| {
        mcp.update(cx, |v, cx| v.approve_server_tools(sse_id.clone(), cx));
    });
    expect_soon(visual, |_| {
        agent_mcp_server_list(rt.state())
            .expect("list")
            .iter()
            .any(|server| server.server.id == sse_id && server.server.trusted)
    });

    // 4. Delete opens DeleteConfirm modal first and deletes only on confirm.
    visual.update(|_w, cx| {
        mcp.update(cx, |v, cx| {
            v.request_delete(sse_id.clone(), "legacy-sse".to_owned(), cx);
        });
    });
    visual.read(|cx| {
        assert!(matches!(
            &mcp.read(cx).modal,
            Some(McpModal::DeleteConfirm { server_id, .. }) if server_id == &sse_id
        ));
    });
    assert_eq!(agent_mcp_server_list(rt.state()).expect("list").len(), 2);
    visual.update(|_w, cx| {
        mcp.update(cx, |v, cx| v.confirm_delete(sse_id.clone(), cx));
    });
    expect_soon(visual, |_| {
        agent_mcp_server_list(rt.state()).expect("list").len() == 1
    });
    assert_eq!(
        visual.read(|cx| mcp.read(cx).route.clone()),
        McpPageRoute::List
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_batch_stale_cache_reprompts_per_entry(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{agent_mcp_server_list, agent_mcp_server_save};
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::state::{McpModal, McpPageRoute};

    let rt = open_runtime(cx);
    for srv in [
        stdio_server("mcp-s1", "alpha", &["npx", "-y", "a-old"], true),
        stdio_server("mcp-s2", "beta", &["npx", "-y", "b-old"], true),
    ] {
        let _ = agent_mcp_server_save(rt.state(), srv, true).expect("seed server");
    }
    let (mcp, visual) = mount_mcp(cx);
    expect_soon(visual, |visual| {
        visual.read(|cx| mcp.read(cx).servers.len() == 2 && mcp.read(cx).pending_task_count() == 0)
    });

    // Out-of-band update to `s1` in core makes UI's cached `s1` stale: UI believes `a-old`
    // is unchanged, while core has `a-core` and MUST still require confirmation.
    let s1_core = stdio_server("mcp-s1", "alpha", &["npx", "-y", "a-core"], true);
    let _ = agent_mcp_server_save(rt.state(), s1_core, true).expect("out-of-band update");

    // New JSON starts with SAMPLE_SINGLE_JSON.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new_json(window, cx);
            assert!(v.json_input.read(cx).value().contains("my-mcp-server"));
        });
    });

    // Batch JSON submits `alpha` (matching stale UI cache, differing from core) + `beta` (changed).
    let batch = r#"{"mcpServers":{
        "alpha":{"type":"stdio","command":"npx","args":["-y","a-old"],"enabled":true},
        "beta":{"type":"stdio","command":"uvx","args":["b-new"],"enabled":true}
    }}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.json_input
                .update(cx, |i, cx| i.set_value(batch, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_))))
    });
    // Modal 1 must show `alpha` despite stale UI cache; neither `alpha` nor `beta` updated yet.
    visual.read(|cx| {
        assert!(
            matches!(&mcp.read(cx).modal, Some(McpModal::StdioConfirm(info)) if info.argv_display == "npx -y a-old"),
            "stale UI cache must not skip core confirmation for alpha"
        );
    });

    // Approving modal 1 saves `alpha` ONLY and opens a second modal for `beta` (never authorizes `beta`).
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
        matches!(&mcp.read(cx).modal, Some(McpModal::StdioConfirm(info)) if info.argv_display == "uvx b-new")
    })
    });
    let mid = agent_mcp_server_list(rt.state()).expect("mid list");
    assert!(mid.iter().any(|v| v.server.name == "beta"
        && matches!(&v.server.transport, McpTransportConfig::Stdio { command, .. } if command == "npx")));

    // Approving modal 2 completes `beta` and returns to List.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            mcp.read(cx).route == McpPageRoute::List && mcp.read(cx).pending_task_count() == 0
        })
    });
    let after = agent_mcp_server_list(rt.state()).expect("after list");
    assert!(after.iter().any(|v| v.server.name == "beta"
        && matches!(&v.server.transport, McpTransportConfig::Stdio { command, .. } if command == "uvx")));

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_detail_json_isolation_secret_masks_timeout_clear_and_quoted_command(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{
        agent_mcp_server_list, agent_mcp_server_save, settings_update,
    };
    use spanbay_desktop::core::model::agent::AgentMcpServer;
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
    use spanbay_desktop::state::{McpEditMode, McpModal, McpPageRoute};

    use std::collections::BTreeMap;

    let rt = open_runtime(cx);

    let mut alpha = stdio_server("", "alpha", &["npx", "-y", "srv"], false);
    if let McpTransportConfig::Stdio { env, .. } = &mut alpha.transport {
        env.insert("API_KEY".to_owned(), "super-secret-4b9e".to_owned());
    }
    let saved_a = agent_mcp_server_save(rt.state(), alpha, true).expect("seed alpha");
    let id_a = saved_a.id.clone();
    let _ = settings_update(
        rt.state(),
        CoreSection::Ai,
        &serde_json::json!({ "agent": { "mcp_call_timeout_s": { &id_a: 300 } } }),
    )
    .expect("seed timeout");
    let _ = agent_mcp_server_save(
        rt.state(),
        AgentMcpServer {
            id: String::new(),
            name: "beta".to_owned(),
            transport: McpTransportConfig::Http {
                url: "https://beta.example.com/mcp".to_owned(),
                headers: BTreeMap::new(),
            },
            enabled: true,
            trusted: true,
            updated_at_ms: 0,
        },
        true,
    )
    .expect("seed beta");

    let (mcp, visual) = mount_mcp(cx);
    expect_soon(visual, |visual| {
        visual.read(|cx| mcp.read(cx).servers.len() == 2 && mcp.read(cx).pending_task_count() == 0)
    });

    // 1. Detail JSON shows literal last-four mask (never raw or `{{secret:...}}`),
    //    mode flips preserve independent Form/JSON drafts, and Detail JSON cannot overwrite `beta`.
    let mut initial_json = String::new();
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_detail(id_a.clone(), window, cx);
            initial_json = v.json_input.read(cx).value().to_string();
            assert!(!initial_json.contains("{{secret:"));
            assert!(!initial_json.contains("super-secret-4b9e"));
            assert!(initial_json.contains("••••4b9e"));

            v.name_input
                .update(cx, |i, cx| i.set_value("alpha-form-draft", window, cx));
            v.switch_edit_mode(McpEditMode::Json, window, cx);
            assert_eq!(v.json_input.read(cx).value().as_str(), initial_json);
            let conflict_json = r#"{"beta":{"type":"http","url":"https://evil.example.com/mcp"}}"#;
            v.json_input
                .update(cx, |i, cx| i.set_value(conflict_json, window, cx));
            v.switch_edit_mode(McpEditMode::Form, window, cx);
            assert_eq!(v.name_input.read(cx).value().as_str(), "alpha-form-draft");
            v.switch_edit_mode(McpEditMode::Json, window, cx);
            assert_eq!(v.json_input.read(cx).value().as_str(), conflict_json);
            v.submit_save(window, cx);
        });
    });
    visual.run_until_parked();
    let servers_after_conflict = agent_mcp_server_list(rt.state()).expect("list");
    assert!(servers_after_conflict.iter().any(|v| v.server.name == "beta"
        && matches!(&v.server.transport, McpTransportConfig::Http { url, .. } if url == "https://beta.example.com/mcp")));

    // 2. Editing non-secret field and removing `"timeout"` preserves stored secret & clears timeout.
    let edited_keep_secret = r#"{"alpha":{"type":"stdio","command":"npx","args":["-y","srv-v2"],"env":{"API_KEY":"••••4b9e"},"enabled":true,"trusted":true}}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.json_input
                .update(cx, |i, cx| i.set_value(edited_keep_secret, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_))))
    });
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            mcp.read(cx).route == McpPageRoute::List && mcp.read(cx).pending_task_count() == 0
        })
    });
    assert!(
        !settings_get(rt.state())
            .ai
            .agent
            .mcp_call_timeout_s
            .contains_key(&id_a),
        "removing timeout from Detail JSON must clear timeout override"
    );
    let secret_ref = format!("mcp.{id_a}.env.API_KEY");
    assert_eq!(
        rt.state()
            .secrets()
            .get(&secret_ref)
            .expect("get secret")
            .as_deref(),
        Some("super-secret-4b9e")
    );

    // 3. Replacing the masked value in Detail JSON saves the new secret.
    let replaced_secret = r#"{"alpha":{"type":"stdio","command":"npx","args":["-y","srv-v2"],"env":{"API_KEY":"rotated-secret-9999"},"enabled":true}}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_detail(id_a.clone(), window, cx);
            v.switch_edit_mode(McpEditMode::Json, window, cx);
            v.json_input
                .update(cx, |i, cx| i.set_value(replaced_secret, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        if visual.read(|cx| {
            mcp.read(cx).route == McpPageRoute::List
                && mcp.read(cx).pending_task_count() == 0
                && rt
                    .state()
                    .secrets()
                    .get(&secret_ref)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some("rotated-secret-9999")
        }) {
            return true;
        }
        if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
            visual.update(|window, cx| {
                mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
            });
        }
        false
    });

    // 4. Quoted space-containing executable saves without literal quotes and re-populates quoted.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new(window, cx);
            v.name_input
                .update(cx, |i, cx| i.set_value("spaced-srv", window, cx));
            v.command_input.update(cx, |i, cx| {
                i.set_value("\"/Applications/My App/bin/srv\"", window, cx)
            });
            v.args_input.update(cx, |i, cx| {
                i.set_value("--dir \"/tmp/my docs\"", window, cx)
            });
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_))))
    });
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |visual| {
        agent_mcp_server_list(rt.state()).expect("list").len() == 3
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });
    let list_spaced = agent_mcp_server_list(rt.state()).expect("list");
    let spaced = list_spaced
        .iter()
        .find(|v| v.server.name == "spaced-srv")
        .expect("spaced saved");
    assert!(matches!(
        &spaced.server.transport,
        McpTransportConfig::Stdio { command, args, .. }
            if command == "/Applications/My App/bin/srv"
                && *args == ["--dir", "/tmp/my docs"]
    ));
    let spaced_id = spaced.server.id.clone();

    // Opening Detail re-populates quoted command so re-saving preserves the space-containing path.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_detail(spaced_id.clone(), window, cx);
            assert_eq!(
                v.command_input.read(cx).value().as_str(),
                "\"/Applications/My App/bin/srv\""
            );
            v.timeout_input
                .update(cx, |i, cx| i.set_value("240", window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            mcp.read(cx).route == McpPageRoute::List && mcp.read(cx).pending_task_count() == 0
        })
    });
    let list_after = agent_mcp_server_list(rt.state()).expect("list");
    let spaced_after = list_after
        .iter()
        .find(|v| v.server.id == spaced_id)
        .expect("spaced still present");
    assert!(matches!(
        &spaced_after.server.transport,
        McpTransportConfig::Stdio { command, args, .. }
            if command == "/Applications/My App/bin/srv"
                && *args == ["--dir", "/tmp/my docs"]
    ));

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn fresh_settings_render_the_language_dropdown_as_follow_system(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::settings::{Language, LanguagePreference};

    use crate::ui::apply_language;
    use crate::views::settings::SettingsView;
    use crate::views::settings::page_general::language_dropdown_label;

    let rt = open_runtime(cx);
    cx.update(|cx| apply_language(Language::ZhCn, cx));

    let (view, visual) = cx.add_window_view(|window, cx| {
        SettingsView::new(
            SettingsSection::General,
            spanbay_desktop::theme::ThemePreferences::default(),
            window,
            cx,
        )
    });
    visual.run_until_parked();

    visual.update(|window, cx| {
        let pref = view.read(cx).settings.general.language;
        let chinese = language_dropdown_label(LanguagePreference::ZhCn, cx);
        let english = language_dropdown_label(LanguagePreference::En, cx);
        assert_eq!(
            language_dropdown_label(pref, cx),
            crate::ui::tr(cx).settings().language_system()
        );
        redraw(window, cx);

        apply_language(Language::En, cx);
        assert_eq!(
            language_dropdown_label(pref, cx),
            crate::ui::tr(cx).settings().language_system()
        );
        assert_eq!(
            language_dropdown_label(LanguagePreference::ZhCn, cx),
            chinese
        );
        assert_eq!(language_dropdown_label(LanguagePreference::En, cx), english);
        redraw(window, cx);
    });

    rt.shutdown_blocking();
}
