//! Settings pages, their validation and drafts, MCP servers and the language default.

use super::support::{wait_for_refresh as wait_for, *};

#[gpui_kit::test]
fn settings_every_page_and_mutations_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::settings::{
        Language, LanguagePreference, SettingsSection as CoreSection,
    };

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

    // 3. Edit Request Defaults, Mock, Routing, and Advanced fields and verify persistence.
    visual.update(|_window, cx| {
        view.update(cx, |v, cx| {
            let timeout_id = v.inputs.req_timeout_ms.entity_id();
            let latency_id = v.inputs.mock_latency_ms.entity_id();
            let retries_id = v.inputs.gw_max_retries.entity_id();
            let recursion_id = v.inputs.adv_recursion_limit.entity_id();
            v.commit_u64(
                timeout_id,
                "45000",
                1,
                3_600_000,
                CoreSection::Network,
                |n| serde_json::json!({ "timeout_ms": n }),
                cx,
            );
            v.patch_section(
                CoreSection::Editor,
                serde_json::json!({ "tab_size": 4 }),
                cx,
            );
            v.commit_u64(
                latency_id,
                "125",
                0,
                60_000,
                CoreSection::Mock,
                |n| serde_json::json!({ "default_latency_ms": n }),
                cx,
            );
            v.commit_u64(
                retries_id,
                "6",
                0,
                10,
                CoreSection::Ai,
                |n| serde_json::json!({ "gateway": { "max_retries": n } }),
                cx,
            );
            v.commit_u64(
                recursion_id,
                "512",
                16,
                4_096,
                CoreSection::Advanced,
                |n| serde_json::json!({ "script_recursion_limit": n }),
                cx,
            );
        });
    });
    let synced = wait_for(visual, |cx| {
        let s = &view.read(cx).settings;
        s.network.timeout_ms == 45_000
            && s.editor.tab_size == 4
            && s.mock.default_latency_ms == 125
            && s.ai.gateway.max_retries == 6
            && s.advanced.script_recursion_limit == 512
    });
    if !synced {
        let (view_s, flash) =
            visual.update(|_, cx| (view.read(cx).settings.clone(), view.read(cx).flash.clone()));
        let core_s = settings_get_impl(rt.state());
        panic!(
            "settings patches must persist and sync back into SettingsView\n\
             view: timeout={} tab={} mock={} retries={} rec={} flash={flash:?}\n\
             core: timeout={} tab={} mock={} retries={} rec={}",
            view_s.network.timeout_ms,
            view_s.editor.tab_size,
            view_s.mock.default_latency_ms,
            view_s.ai.gateway.max_retries,
            view_s.advanced.script_recursion_limit,
            core_s.network.timeout_ms,
            core_s.editor.tab_size,
            core_s.mock.default_latency_ms,
            core_s.ai.gateway.max_retries,
            core_s.advanced.script_recursion_limit,
        );
    }

    // 4. Invalid numeric input stays inline under its field (no page banner), keeps the
    //    draft, and leaving the page reverts it.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            let id = v.inputs.req_timeout_ms.entity_id();
            v.commit_u64(
                id,
                "not-a-number",
                1,
                100,
                CoreSection::Network,
                |n| serde_json::json!({ "timeout_ms": n }),
                cx,
            );
        });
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
    let sec = |rest: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{rest}")
        } else {
            format!("ctrl-{rest}")
        }
    };
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Shortcuts, cx);
            v.start_edit_shortcut("app.palette", window, cx);
        });
        redraw(window, cx);
    });
    // Conflict with app.sidebar (`secondary-b`) must be rejected.
    visual.simulate_keystrokes(&sec("b"));
    visual.update(|_, cx| {
        let saved = view.update(cx, |v, cx| v.save_shortcut_recorder(cx));
        assert!(!saved, "conflicting shortcut must not save");
        assert_eq!(view.read(cx).recording_shortcut_id(), Some("app.palette"));
    });
    // OS-reserved key (`secondary-c` Copy) must also be hard-blocked.
    visual.simulate_keystrokes(&sec("c"));
    visual.update(|_, cx| {
        let saved = view.update(cx, |v, cx| v.save_shortcut_recorder(cx));
        assert!(!saved, "OS-reserved shortcut must not save");
        assert_eq!(view.read(cx).recording_shortcut_id(), Some("app.palette"));
    });
    // Unique key (`secondary-shift-k`) is accepted and persisted.
    visual.simulate_keystrokes(&sec("shift-k"));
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
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_section(SettingsSection::Routing, cx);
            v.commit_routing_u64(
                "gateway.circuit_open_s",
                "999",
                5,
                3_600,
                |n| serde_json::json!({ "gateway": { "circuit_open_s": n } }),
                cx,
            );
        });
        window.refresh();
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

    // 8. Switch language to English and render key pages cleanly.
    visual.update(|_window, cx| {
        view.update(cx, |v, cx| {
            v.patch_section(
                CoreSection::General,
                serde_json::json!({ "language": "en" }),
                cx,
            );
        });
    });
    assert!(
        wait_for(visual, |cx| {
            view.read(cx).settings.general.language == LanguagePreference::En
        }),
        "language switch to English must persist"
    );
    visual.update(|_, cx| apply_language(Language::En, cx));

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
    assert_eq!(
        settings_get_impl(rt.state()).ai.agent.compact_threshold_pct,
        85
    );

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
            a.settings.ai.agent.blocked_commands.len() == 2
                && !a.is_loading()
                && a.pending_task_count() == 0
        })
    });
    assert!(settled, "back-to-back list edits and reloads should settle");
    visual.read(|cx| {
        let stored = settings_get_impl(rt.state());
        assert_eq!(
            stored.ai.agent.blocked_commands,
            vec!["cmd-one *".to_owned(), "cmd-two *".to_owned()]
        );
        assert_eq!(
            agent.read(cx).settings.ai.agent.blocked_commands,
            vec!["cmd-one *".to_owned(), "cmd-two *".to_owned()]
        );
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_json_import_confirms_enabled_stdio_transport_change_and_resets_trust(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{agent_mcp_server_list_impl, agent_mcp_server_save_impl};
    use spanbay_desktop::core::model::agent::AgentMcpServer;
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::state::{McpEditMode, McpModal};

    use crate::views::settings::agent::AgentSettingsView;
    use std::collections::BTreeMap;

    let rt = open_runtime(cx);
    let srv = AgentMcpServer {
        id: "mcp-json-test".to_owned(),
        name: "fs".to_owned(),
        transport: McpTransportConfig::Stdio {
            command: "npx".to_owned(),
            args: vec!["-y".to_owned(), "srv".to_owned()],
            env: BTreeMap::new(),
            env_allow: vec!["AWS_REGION".to_owned()],
            cwd: None,
        },
        enabled: true,
        trusted: true,
        updated_at_ms: 0,
    };
    let _ = agent_mcp_server_save_impl(rt.state(), srv, true).expect("seed mcp server");

    let mut agent_slot = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
        agent_slot = Some(agent.clone());
        Root::new(agent, window, cx)
    });
    let agent = agent_slot.expect("agent view");
    let mcp = visual.read(|cx| agent.read(cx).mcp_view.clone());

    expect_soon(visual, |visual| {
        visual.read(|cx| mcp.read(cx).servers.len() == 1 && mcp.read(cx).pending_task_count() == 0)
    });
    assert_eq!(visual.read(|cx| mcp.read(cx).servers.len()), 1);

    // Editing an enabled stdio server's command in JSON requires centered modal confirmation.
    let edited_json = r#"{"mcpServers":{"fs":{"command":"uvx","args":["-y","srv"],"env_allow":["AWS_REGION"],"enabled":true,"trusted":true}}}"#;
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

    // Confirming completes save and resets `trusted` to false on transport change.
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |_| {
        agent_mcp_server_list_impl(rt.state())
            .expect("list servers")
            .first()
            .is_some_and(|server| {
                matches!(&server.server.transport, McpTransportConfig::Stdio { command, .. } if command == "uvx")
            })
    });
    let servers = agent_mcp_server_list_impl(rt.state()).expect("list servers");
    assert_eq!(servers.len(), 1);
    assert!(!servers[0].server.trusted);
    assert!(servers[0].server.enabled);
    assert!(matches!(
        &servers[0].server.transport,
        McpTransportConfig::Stdio { command, env_allow, .. }
            if command == "uvx" && *env_allow == ["AWS_REGION"]
    ));

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_redesign_command_split_sse_stdio_confirm_delete_and_review(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_mcp_server_list_impl;
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::state::{McpModal, McpPageRoute, McpTransportKind};

    use crate::views::settings::agent::AgentSettingsView;

    let rt = open_runtime(cx);

    let mut agent_slot = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
        agent_slot = Some(agent.clone());
        Root::new(agent, window, cx)
    });
    let agent = agent_slot.expect("agent view");
    let mcp = visual.read(|cx| agent.read(cx).mcp_view.clone());
    visual.run_until_parked();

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
    assert!(
        agent_mcp_server_list_impl(rt.state())
            .expect("list")
            .is_empty()
    );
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
    assert!(
        agent_mcp_server_list_impl(rt.state())
            .expect("list")
            .is_empty()
    );
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
    });
    expect_soon(visual, |visual| {
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 1
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });
    assert_eq!(
        agent_mcp_server_list_impl(rt.state()).expect("list").len(),
        1
    );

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
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 2
    });
    let servers = agent_mcp_server_list_impl(rt.state()).expect("list");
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
        agent_mcp_server_list_impl(rt.state())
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
    assert_eq!(
        agent_mcp_server_list_impl(rt.state()).expect("list").len(),
        2
    );
    visual.update(|_w, cx| {
        mcp.update(cx, |v, cx| v.confirm_delete(sse_id.clone(), cx));
    });
    expect_soon(visual, |_| {
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 1
    });
    assert_eq!(
        agent_mcp_server_list_impl(rt.state()).expect("list").len(),
        1
    );
    assert_eq!(
        visual.read(|cx| mcp.read(cx).route.clone()),
        McpPageRoute::List
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_batch_stale_cache_reprompts_per_entry_and_new_imports_default_disabled(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{agent_mcp_server_list_impl, agent_mcp_server_save_impl};
    use spanbay_desktop::core::model::agent::AgentMcpServer;
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::state::{McpModal, McpPageRoute};

    use crate::views::settings::agent::AgentSettingsView;
    use std::collections::BTreeMap;

    let rt = open_runtime(cx);

    let s1 = AgentMcpServer {
        id: "mcp-s1".to_owned(),
        name: "alpha".to_owned(),
        transport: McpTransportConfig::Stdio {
            command: "npx".to_owned(),
            args: vec!["-y".to_owned(), "a-old".to_owned()],
            env: BTreeMap::new(),
            env_allow: vec![],
            cwd: None,
        },
        enabled: true,
        trusted: true,
        updated_at_ms: 0,
    };
    let s2 = AgentMcpServer {
        id: "mcp-s2".to_owned(),
        name: "beta".to_owned(),
        transport: McpTransportConfig::Stdio {
            command: "npx".to_owned(),
            args: vec!["-y".to_owned(), "b-old".to_owned()],
            env: BTreeMap::new(),
            env_allow: vec![],
            cwd: None,
        },
        enabled: true,
        trusted: true,
        updated_at_ms: 0,
    };
    let _ = agent_mcp_server_save_impl(rt.state(), s1.clone(), true).expect("seed s1");
    let _ = agent_mcp_server_save_impl(rt.state(), s2.clone(), true).expect("seed s2");

    let mut agent_slot = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
        agent_slot = Some(agent.clone());
        Root::new(agent, window, cx)
    });
    let mcp = visual.read(|cx| agent_slot.expect("agent").read(cx).mcp_view.clone());
    expect_soon(visual, |visual| {
        visual.read(|cx| mcp.read(cx).servers.len() == 2 && mcp.read(cx).pending_task_count() == 0)
    });
    assert_eq!(visual.read(|cx| mcp.read(cx).servers.len()), 2);

    // Out-of-band update to `s1` in core makes UI's cached `s1` stale: UI believes `a-old`
    // is unchanged, while core has `a-core` and MUST still require confirmation.
    let mut s1_core = s1.clone();
    s1_core.transport = McpTransportConfig::Stdio {
        command: "npx".to_owned(),
        args: vec!["-y".to_owned(), "a-core".to_owned()],
        env: BTreeMap::new(),
        env_allow: vec![],
        cwd: None,
    };
    let _ = agent_mcp_server_save_impl(rt.state(), s1_core, true).expect("out-of-band update");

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
    let mid = agent_mcp_server_list_impl(rt.state()).expect("mid list");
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
    let after = agent_mcp_server_list_impl(rt.state()).expect("after list");
    assert!(after.iter().any(|v| v.server.name == "beta"
        && matches!(&v.server.transport, McpTransportConfig::Stdio { command, .. } if command == "uvx")));

    // Single HTTP/SSE JSON imports and multi JSON imports are saved disabled with no modal,
    // even when pasted JSON includes `"enabled": true`.
    let single_http =
        r#"{"remote-http":{"type":"http","url":"https://mcp.example.com/mcp","enabled":true}}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new_json(window, cx);
            v.json_input
                .update(cx, |i, cx| i.set_value(single_http, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 3
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });
    let list3 = agent_mcp_server_list_impl(rt.state()).expect("list3");
    let http_srv = list3
        .iter()
        .find(|v| v.server.name == "remote-http")
        .expect("http imported");
    assert!(
        !http_srv.server.enabled,
        "single HTTP JSON import must be saved disabled"
    );
    assert!(visual.read(|cx| mcp.read(cx).modal.is_none()));

    let single_sse =
        r#"{"remote-sse":{"type":"sse","url":"https://legacy.example.com/sse","enabled":true}}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new_json(window, cx);
            v.json_input
                .update(cx, |i, cx| i.set_value(single_sse, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 4
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });
    let list4 = agent_mcp_server_list_impl(rt.state()).expect("list4");
    let sse_srv = list4
        .iter()
        .find(|v| v.server.name == "remote-sse")
        .expect("sse imported");
    assert!(
        !sse_srv.server.enabled,
        "single SSE JSON import must be saved disabled"
    );
    assert!(visual.read(|cx| mcp.read(cx).modal.is_none()));

    let multi_new = r#"{"mcpServers":{
        "multi-sse":{"type":"sse","url":"https://legacy.example.com/sse","enabled":true},
        "multi-stdio":{"type":"stdio","command":"npx","args":["-y","srv"],"enabled":true}
    }}"#;
    visual.update(|window, cx| {
        mcp.update(cx, |v, cx| {
            v.open_new_json(window, cx);
            v.json_input
                .update(cx, |i, cx| i.set_value(multi_new, window, cx));
            v.submit_save(window, cx);
        });
    });
    expect_soon(visual, |visual| {
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 6
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });
    let list6 = agent_mcp_server_list_impl(rt.state()).expect("list6");
    for name in ["multi-sse", "multi-stdio"] {
        let srv = list6
            .iter()
            .find(|v| v.server.name == name)
            .expect("multi entry");
        assert!(
            !srv.server.enabled,
            "multi JSON import entry `{name}` must be saved disabled"
        );
    }
    assert!(visual.read(|cx| mcp.read(cx).modal.is_none()));
    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn mcp_detail_json_isolation_secret_masks_timeout_clear_and_quoted_command(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{
        agent_mcp_server_list_impl, agent_mcp_server_save_impl, settings_update_impl,
    };
    use spanbay_desktop::core::model::agent::AgentMcpServer;
    use spanbay_desktop::core::model::agent::mcp::McpTransportConfig;
    use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
    use spanbay_desktop::state::{McpEditMode, McpModal, McpPageRoute};

    use crate::views::settings::agent::AgentSettingsView;
    use std::collections::BTreeMap;

    let rt = open_runtime(cx);

    let mut env_a = BTreeMap::new();
    env_a.insert("API_KEY".to_owned(), "super-secret-4b9e".to_owned());
    let saved_a = agent_mcp_server_save_impl(
        rt.state(),
        AgentMcpServer {
            id: String::new(),
            name: "alpha".to_owned(),
            transport: McpTransportConfig::Stdio {
                command: "npx".to_owned(),
                args: vec!["-y".to_owned(), "srv".to_owned()],
                env: env_a,
                env_allow: vec![],
                cwd: None,
            },
            enabled: true,
            trusted: false,
            updated_at_ms: 0,
        },
        true,
    )
    .expect("seed alpha");
    let id_a = saved_a.id.clone();
    let _ = settings_update_impl(
        rt.state(),
        CoreSection::Ai,
        &serde_json::json!({ "agent": { "mcp_call_timeout_s": { &id_a: 300 } } }),
    )
    .expect("seed timeout");
    let _ = agent_mcp_server_save_impl(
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

    let mut agent_slot = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
        agent_slot = Some(agent.clone());
        Root::new(agent, window, cx)
    });
    let mcp = visual.read(|cx| agent_slot.expect("agent").read(cx).mcp_view.clone());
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
    let servers_after_conflict = agent_mcp_server_list_impl(rt.state()).expect("list");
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
        !settings_get_impl(rt.state())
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
    let list_a = agent_mcp_server_list_impl(rt.state()).expect("list");
    let view_a = list_a.iter().find(|v| v.server.id == id_a).expect("alpha");
    assert!(!view_a.server.trusted, "Detail JSON must never grant trust");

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
    assert_eq!(
        rt.state()
            .secrets()
            .get(&secret_ref)
            .expect("get rotated")
            .as_deref(),
        Some("rotated-secret-9999")
    );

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
        agent_mcp_server_list_impl(rt.state()).expect("list").len() == 3
            && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
    });
    let list_spaced = agent_mcp_server_list_impl(rt.state()).expect("list");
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
    let list_after = agent_mcp_server_list_impl(rt.state()).expect("list");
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
fn fresh_data_dir_defaults_language_to_system_and_renders_follow_system(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::settings::{
        Language, LanguagePreference, SettingsSection as CoreSection,
    };

    use crate::ui::apply_language;
    use crate::views::settings::SettingsView;
    use crate::views::settings::page_general::language_dropdown_label;

    cx.background_executor.allow_parking();
    let temp = tempfile::tempdir().expect("isolated fresh data dir");
    let db_path = temp.path().join("spanbay.sqlite3");
    let rt = Arc::new(DesktopRuntime::open_at(&db_path).expect("fresh on-disk runtime"));

    let initial = settings_get_impl(rt.state());

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, false, &initial.appearance, cx);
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

    // Patching an unrelated General setting on a fresh DB persists `"language": "system"`,
    // and resetting after choosing `"zh-CN"` returns to `"system"`.
    visual.update(|_window, cx| {
        view.update(cx, |v, cx| {
            v.patch_section(
                CoreSection::General,
                serde_json::json!({ "restore_session": false }),
                cx,
            );
        });
    });
    let persisted_unrelated = poll_until(visual, |visual| {
        !visual.read(|cx| view.read(cx).settings.general.restore_session)
    });
    assert!(persisted_unrelated, "restore_session patch must commit");
    assert_eq!(
        visual.read(|cx| view.read(cx).settings.general.language),
        LanguagePreference::System
    );

    visual.update(|_window, cx| {
        view.update(cx, |v, cx| {
            v.patch_section(
                CoreSection::General,
                serde_json::json!({ "language": "zh-CN" }),
                cx,
            );
        });
    });
    let switched_zh = poll_until(visual, |visual| {
        visual.read(|cx| view.read(cx).settings.general.language) == LanguagePreference::ZhCn
    });
    assert!(switched_zh, "explicit zh-CN switch must commit");

    visual.update(|_window, cx| {
        view.update(cx, |v, cx| {
            v.reset_keys(
                CoreSection::General,
                Some(vec!["language".into(), "restore_session".into()]),
                cx,
            );
        });
    });
    let reset_to_system = poll_until(visual, |visual| {
        visual.read(|cx| view.read(cx).settings.general.language) == LanguagePreference::System
    });
    assert!(
        reset_to_system,
        "reset_keys must restore language to system"
    );

    rt.shutdown_blocking();

    // Reopening the persisted fresh SQLite DB must load `"language": "system"`.
    let reopened = DesktopRuntime::open_at(&db_path).expect("reopen fresh on-disk runtime");
    assert_eq!(
        settings_get_impl(reopened.state()).general.language,
        LanguagePreference::System
    );
    reopened.shutdown_blocking();
}
