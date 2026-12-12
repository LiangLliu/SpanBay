//! Tests for patching, validation and stored rows.

use serde_json::json;

use super::*;
use crate::agent_target::AgentTarget;
use crate::stored_setting::StoredSetting;

fn message(error: AppError) -> String {
    assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
    error.message().to_owned()
}

#[test]
fn default_sections_round_trip_through_validation() {
    for section in SettingsSection::ALL {
        Settings::default()
            .with_section_value(*section, &Settings::default().section_value(*section))
            .expect("defaults validate");
    }
}

#[test]
fn a_patch_changes_only_the_named_fields() {
    let settings = Settings::default()
        .patched(
            SettingsSection::Network,
            &json!({"timeout_ms": 5000, "verify_tls": false}),
        )
        .expect("valid patch");
    assert_eq!(settings.network.timeout_ms, 5000);
    assert!(!settings.network.verify_tls);
    assert_eq!(settings.network.max_redirects, 10);
    assert_eq!(settings.data, DataSettings::default());
}

#[test]
fn nested_maps_merge_and_null_removes_a_key() {
    let with_two = Settings::default()
        .patched(
            SettingsSection::Shortcuts,
            &json!({"overrides": {"send": "Mod+Enter", "save": "Mod+S"}}),
        )
        .expect("valid");
    let with_one = with_two
        .patched(
            SettingsSection::Shortcuts,
            &json!({"overrides": {"send": null}}),
        )
        .expect("valid");
    assert_eq!(with_one.shortcuts.overrides.len(), 1);
    assert_eq!(with_one.shortcuts.overrides["save"], "Mod+S");

    let named = json!({"agent": {"default_target": {"kind": "named", "name": "fast"}}});
    let with_target = Settings::default()
        .patched(SettingsSection::Ai, &named)
        .expect("valid");
    assert_eq!(
        with_target.ai.agent.default_target,
        Some(AgentTarget::Named {
            name: "fast".to_owned()
        })
    );
    // A nested patch leaves its siblings alone; `null` puts the default back.
    assert_eq!(with_target.ai.gateway, AiGatewaySettings::default());
    let cleared = with_target
        .patched(
            SettingsSection::Ai,
            &json!({"agent": {"default_target": null}}),
        )
        .expect("valid");
    assert_eq!(cleared.ai.agent.default_target, None);
}

#[test]
fn validation_names_the_field() {
    let rejected =
        |section, patch| message(Settings::default().patched(section, &patch).unwrap_err());
    assert!(
        rejected(SettingsSection::Network, json!({"timeout_ms": 0})).contains("network.timeout_ms")
    );
    assert!(
        rejected(SettingsSection::Network, json!({"proxy_url": "ftp://x"}))
            .contains("network.proxy_url")
    );
    assert!(rejected(SettingsSection::Mock, json!({"first_port": 80})).contains("mock.first_port"));
    assert!(
        rejected(SettingsSection::Ai, json!({"gateway": {"port": 80}})).contains("ai.gateway.port")
    );
    assert!(
        rejected(
            SettingsSection::Data,
            json!({"response_body_cap_bytes": 65 * 1024 * 1024})
        )
        .contains("data.response_body_cap_bytes")
    );
    assert!(
        rejected(SettingsSection::Sync, json!({"directory": "relative"}))
            .contains("sync.directory")
    );
    assert!(
        rejected(
            SettingsSection::Ai,
            json!({"agent": {"max_tool_iterations": 0}})
        )
        .contains("ai.agent.max_tool_iterations")
    );
}

#[test]
fn unknown_fields_and_wrong_types_are_rejected_by_name() {
    let rejected =
        |section, patch| message(Settings::default().patched(section, &patch).unwrap_err());
    assert!(rejected(SettingsSection::General, json!({"colour": 1})).contains("general.colour"));
    assert!(
        rejected(SettingsSection::Appearance, json!({"theme": "blue"}))
            .contains("appearance.theme")
    );
    assert!(
        rejected(SettingsSection::Editor, json!({"tab_size": "wide"})).contains("editor.tab_size")
    );
    assert!(rejected(SettingsSection::Editor, json!(5)).contains("JSON object"));
    assert!(
        rejected(
            SettingsSection::Ai,
            json!({"agent": {"tool_approval": "ask"}})
        )
        .contains("unknown setting ai.agent.tool_approval")
    );
    // Nested keys are checked too, and the removed v1 fields are gone.
    assert!(
        rejected(SettingsSection::Ai, json!({"gateway": {"bogus": 1}}))
            .contains("unknown setting ai.gateway.bogus")
    );
    for removed in [
        json!({"gateway": {"token": "x"}}),
        json!({"gateway": {"master_token_hint": "x"}}),
        json!({"agent": {"custom_instructions": "x"}}),
        json!({"agent": {"default_system_prompt": "x"}}),
        json!({"search": {"tavily_api_key": "x"}}),
    ] {
        assert!(
            rejected(SettingsSection::Ai, removed.clone()).contains("unknown setting ai."),
            "{removed}"
        );
    }
    assert!(rejected(SettingsSection::Ai, json!({"gateway": 5})).contains("ai.gateway"));
    assert!(
        rejected(SettingsSection::Ai, json!({"gateway": {"port": "x"}}))
            .contains("ai.gateway.port")
    );
    assert!(
        rejected(
            SettingsSection::Ai,
            json!({"gateway": {"capture_mode": "most"}})
        )
        .contains("ai.gateway.capture_mode")
    );
    assert!(
        rejected(
            SettingsSection::Ai,
            json!({"agent": {"default_target": {"kind": "x"}}})
        )
        .contains("ai.agent.default_target")
    );
}

#[test]
fn reset_restores_one_section_only() {
    let changed = Settings::default()
        .patched(SettingsSection::Network, &json!({"timeout_ms": 1000}))
        .and_then(|s| s.patched(SettingsSection::Mock, &json!({"first_port": 4000})))
        .expect("valid");
    let reset = changed.reset(SettingsSection::Network).expect("valid");
    assert_eq!(reset.network, NetworkSettings::default());
    assert_eq!(reset.mock.first_port, 4000);
}

#[test]
fn gateway_port_and_first_mock_port_must_differ_whichever_section_changes() {
    let rejected = |settings: &Settings, section, patch| {
        message(settings.patched(section, &patch).unwrap_err())
    };
    let defaults = Settings::default();
    let error = rejected(
        &defaults,
        SettingsSection::Ai,
        json!({"gateway": {"port": 3001}}),
    );
    assert_eq!(error, "ai.gateway.port must differ from mock.first_port");
    let error = rejected(
        &defaults,
        SettingsSection::Mock,
        json!({"first_port": 4141}),
    );
    assert_eq!(error, "ai.gateway.port must differ from mock.first_port");
    let replaced = defaults
        .with_section_value(SettingsSection::Mock, &json!({"first_port": 4141}))
        .unwrap_err();
    assert_eq!(
        message(replaced),
        "ai.gateway.port must differ from mock.first_port"
    );

    // Resetting a section back onto the other one's port is refused too.
    let moved = defaults
        .patched(SettingsSection::Ai, &json!({"gateway": {"port": 5000}}))
        .and_then(|s| s.patched(SettingsSection::Mock, &json!({"first_port": 4141})))
        .expect("distinct ports");
    let error = message(moved.reset(SettingsSection::Ai).unwrap_err());
    assert_eq!(error, "ai.gateway.port must differ from mock.first_port");

    // An unrelated section is not blocked by an existing clash.
    let mut clashing = Settings::default();
    clashing.ai.gateway.port = clashing.mock.first_port;
    clashing
        .patched(SettingsSection::Network, &json!({"timeout_ms": 1000}))
        .expect("unrelated update");
}

#[test]
fn skill_dirs_must_be_anchored_clean_paths() {
    let patch = |dirs: serde_json::Value| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"agent": { "skill_dirs": dirs }}),
        )
    };
    for ok in ["/opt/skills", "~/skills", "~", "/a/b..c/d"] {
        patch(json!([ok])).unwrap_or_else(|e| panic!("{ok}: {e:?}"));
    }
    for bad in [
        "relative/skills",
        "~foo/skills",
        "",
        "  ",
        "/a/../b",
        "~/../etc",
        "..",
        "/a\\..\\b",
        "/a\0b",
        "/a\nb",
    ] {
        let error = message(patch(json!([bad])).unwrap_err());
        assert!(error.contains("ai.agent.skill_dirs"), "{bad:?}: {error}");
    }
    let long = format!("/{}", "a".repeat(1024));
    assert!(patch(json!([long])).is_err());
    let longest = format!("/{}", "a".repeat(1023));
    assert!(patch(json!([longest])).is_ok());
    let many: Vec<String> = (0..33).map(|i| format!("/s{i}")).collect();
    assert!(patch(json!(many)).is_err());
}

#[test]
fn default_target_is_a_short_clean_name_or_pinned_model() {
    let patch = |target: serde_json::Value| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"agent": {"default_target": target}}),
        )
    };
    let named = |name: serde_json::Value| json!({"kind": "named", "name": name});
    for ok in [
        named(json!("fast")),
        named(json!("openai/gpt-4o")),
        json!(null),
        named(json!("é".repeat(200))),
        json!({"kind": "pinned", "provider_id": "p", "key_id": null, "model": "m"}),
        json!({"kind": "pinned", "provider_id": "p", "key_id": "k", "model": "m"}),
    ] {
        patch(ok.clone()).unwrap_or_else(|e| panic!("{ok}: {e:?}"));
    }
    for bad in [
        named(json!("")),
        named(json!("   ")),
        named(json!("a\nb")),
        named(json!("a\0b")),
        named(json!("x".repeat(201))),
        json!({"kind": "pinned", "provider_id": "", "key_id": null, "model": "m"}),
        json!({"kind": "pinned", "provider_id": "p", "key_id": "", "model": "m"}),
        json!({"kind": "pinned", "provider_id": "p", "key_id": null, "model": "a\nb"}),
    ] {
        let error = message(patch(bad.clone()).unwrap_err());
        assert!(error.contains("ai.agent.default_target"), "{bad}: {error}");
    }
}

#[test]
fn serve_lan_requires_a_token_and_the_other_ai_rules_hold() {
    let defaults = Settings::default();
    let error = message(
        defaults
            .patched(
                SettingsSection::Ai,
                &json!({"gateway": {"serve_lan": true, "require_token": false}}),
            )
            .unwrap_err(),
    );
    assert_eq!(
        error,
        "ai.gateway.serve_lan requires ai.gateway.require_token"
    );
    // Either alone is fine; turning the token off while on the LAN is refused too.
    let lan = defaults
        .patched(
            SettingsSection::Ai,
            &json!({"gateway": {"serve_lan": true}}),
        )
        .expect("token still required");
    let error = message(
        lan.patched(
            SettingsSection::Ai,
            &json!({"gateway": {"require_token": false}}),
        )
        .unwrap_err(),
    );
    assert!(error.contains("serve_lan"), "{error}");
    defaults
        .patched(
            SettingsSection::Ai,
            &json!({"gateway": {"require_token": false}}),
        )
        .expect("loopback only may run open");

    for (patch, field) in [
        (
            json!({"providers": {"default_test_prompt": "  "}}),
            "ai.providers.default_test_prompt",
        ),
        (
            json!({"search": {"searxng_base_url": "ftp://x"}}),
            "ai.search.searxng_base_url",
        ),
    ] {
        assert!(
            message(defaults.patched(SettingsSection::Ai, &patch).unwrap_err()).contains(field)
        );
    }
    for backend in ["auto", "duckduckgo", "brave", "tavily", "searxng"] {
        defaults
            .patched(
                SettingsSection::Ai,
                &json!({"search": {"backend": backend}}),
            )
            .unwrap_or_else(|e| panic!("{backend}: {e:?}"));
    }
    for mode in ["off", "errors_only", "all"] {
        defaults
            .patched(
                SettingsSection::Ai,
                &json!({"gateway": {"capture_mode": mode}}),
            )
            .unwrap_or_else(|e| panic!("{mode}: {e:?}"));
    }
}

#[test]
fn secret_hints_are_read_only_for_patches_and_replacements() {
    let mut settings = Settings::default();
    settings.ai.search.tavily_key_hint = "tvl…mnop".to_owned();
    for (patch, field) in [
        (
            json!({"search": {"tavily_key_hint": "forged"}}),
            "ai.search.tavily_key_hint",
        ),
        (
            json!({"search": {"brave_key_hint": "forged"}}),
            "ai.search.brave_key_hint",
        ),
        (
            json!({"search": {"tavily_key_hint": null}}),
            "ai.search.tavily_key_hint",
        ),
    ] {
        let error = message(settings.patched(SettingsSection::Ai, &patch).unwrap_err());
        assert_eq!(error, format!("{field} is read-only"), "{patch}");
    }
    // Restating the current value is no change; the section is otherwise editable.
    let same = settings
        .patched(
            SettingsSection::Ai,
            &json!({"search": {"tavily_key_hint": "tvl…mnop", "backend": "tavily"}}),
        )
        .expect("unchanged hint");
    assert_eq!(same.ai.search.tavily_key_hint, "tvl…mnop");
    // A whole-section replacement that drops or changes a hint is refused as well.
    let error = message(
        settings
            .with_section_value(
                SettingsSection::Ai,
                &json!({"search": {"backend": "brave"}}),
            )
            .unwrap_err(),
    );
    assert!(error.contains("ai.search.tavily_key_hint"), "{error}");
}

#[test]
fn reset_of_the_ai_section_keeps_the_key_hints() {
    let mut settings = Settings::default();
    settings.ai.search.tavily_key_hint = "tvl…mnop".to_owned();
    settings.ai.search.brave_key_hint = "••••".to_owned();
    settings.ai.agent.max_tool_iterations = 7;
    let reset = settings.reset(SettingsSection::Ai).expect("valid");
    assert_eq!(reset.ai.agent, AiAgentSettings::default());
    assert_eq!(reset.ai.search.tavily_key_hint, "tvl…mnop");
    assert_eq!(reset.ai.search.brave_key_hint, "••••");
}

#[test]
fn stored_rows_load_and_bad_rows_fall_back_to_defaults() {
    let row = |section: &str, version: u32, value: &str| StoredSetting {
        section: section.to_owned(),
        version,
        value_json: value.to_owned(),
    };
    let settings = Settings::from_rows(&[
        row(
            "network",
            1,
            r#"{"timeout_ms": 1234, "future_field": true}"#,
        ),
        row("mock", 1, r#"{"first_port": 1}"#),
        row("data", 1, "not json"),
        row("general", SETTINGS_VERSION + 1, r#"{"ui_font_size": 20}"#),
        row("unknown_section", SETTINGS_VERSION, "{}"),
        row("gateway", SETTINGS_VERSION, r#"{"port": 4999}"#),
        row(
            "ai",
            SETTINGS_VERSION,
            r#"{"gateway": {"port": 4999}, "future": 1}"#,
        ),
    ]);
    assert_eq!(settings.network.timeout_ms, 1234);
    assert_eq!(settings.mock, MockSettings::default());
    assert_eq!(settings.data, DataSettings::default());
    assert_eq!(settings.general, GeneralSettings::default());
    assert_eq!(settings.ai.gateway.port, 4999);
    let invalid = Settings::from_rows(&[row(
        "ai",
        SETTINGS_VERSION,
        r#"{"gateway": {"serve_lan": true, "require_token": false}}"#,
    )]);
    assert_eq!(invalid.ai, AiSettings::default());
}

#[test]
fn appearance_has_its_own_section_and_ranges() {
    assert_eq!(
        SettingsSection::ALL
            .iter()
            .map(|section| section.as_str())
            .collect::<Vec<_>>()[..2],
        ["general", "appearance"]
    );
    let general = Settings::default().section_value(SettingsSection::General);
    for moved in ["theme", "ui_font_size", "mono_font_size"] {
        assert!(general.get(moved).is_none(), "{moved} left general");
    }
    let appearance = Settings::default().section_value(SettingsSection::Appearance);
    assert_eq!(
        appearance,
        json!({
            "theme": "system", "ui_font_size": 15, "mono_font_size": 12,
            "density": "comfortable", "sidebar": "auto"
        })
    );
    for (field, low, high) in [("ui_font_size", 10, 26), ("mono_font_size", 10, 24)] {
        for ok in [low, high] {
            Settings::default()
                .patched(SettingsSection::Appearance, &json!({field: ok}))
                .unwrap_or_else(|e| panic!("{field}={ok}: {e:?}"));
        }
        for bad in [low - 1, high + 1] {
            let error = Settings::default()
                .patched(SettingsSection::Appearance, &json!({field: bad}))
                .unwrap_err();
            assert!(message(error).contains(&format!("appearance.{field}")));
        }
    }
    let patched = Settings::default()
        .patched(
            SettingsSection::Appearance,
            &json!({"density": "compact", "sidebar": "rail", "theme": "dark"}),
        )
        .expect("valid");
    assert_eq!(patched.appearance.density, Density::Compact);
    assert_eq!(patched.appearance.sidebar, SidebarMode::Rail);
    assert_eq!(patched.appearance.theme, Theme::Dark);
}

#[test]
fn network_sync_and_new_ai_lists_are_validated() {
    let rejected = |section, patch| {
        message(
            Settings::default()
                .patched(section, &patch)
                .expect_err("rejected"),
        )
    };
    let many = |n: usize| (0..n).map(|i| format!("h{i}")).collect::<Vec<_>>();
    assert!(
        rejected(SettingsSection::Network, json!({"no_proxy": many(65)}))
            .contains("network.no_proxy")
    );
    assert!(
        rejected(
            SettingsSection::Network,
            json!({"ca_bundle_path": "rel.pem"})
        )
        .contains("network.ca_bundle_path")
    );
    assert!(
        rejected(
            SettingsSection::Ai,
            json!({"gateway": {"extra_allowed_hosts": many(17)}})
        )
        .contains("ai.gateway.extra_allowed_hosts")
    );
    assert!(
        rejected(
            SettingsSection::Ai,
            json!({"agent": {"shell_env_passthrough": ["A=b"]}})
        )
        .contains("ai.agent.shell_env_passthrough")
    );
    let ok = Settings::default()
        .patched(
            SettingsSection::Network,
            &json!({"no_proxy": many(64), "ca_bundle_path": "/etc/ssl/ca.pem"}),
        )
        .and_then(|s| s.patched(SettingsSection::Sync, &json!({"auto_export": true})))
        .and_then(|s| {
            s.patched(
                SettingsSection::Ai,
                &json!({"gateway": {"extra_allowed_hosts": many(16)},
                        "agent": {"default_effort": "high", "default_workspace": "/ws1", "auto_title": false}}),
            )
        })
        .expect("valid");
    assert!(ok.sync.auto_export);
    assert_eq!(ok.ai.agent.default_effort, ReasoningEffortOrAuto::High);
    // The extra safety patterns start empty (the pinned rules are not a setting), at most 64.
    assert!(Settings::default().ai.agent.blocked_commands.is_empty());
    assert!(
        Settings::default()
            .patched(
                SettingsSection::Ai,
                &json!({"agent": {"blocked_commands": vec!["x *"; 65]}})
            )
            .is_err()
    );
}

#[test]
fn reset_with_keys_resets_only_those_keys() {
    let changed = Settings::default()
        .patched(
            SettingsSection::Ai,
            &json!({"gateway": {"port": 5000, "max_retries": 7}, "agent": {"max_tool_iterations": 9}}),
        )
        .and_then(|s| s.patched(SettingsSection::Shortcuts, &json!({"overrides": {"a": "b"}})))
        .expect("valid");
    let reset = changed
        .reset_keys(SettingsSection::Ai, &["gateway.port".to_owned()])
        .expect("valid");
    assert_eq!(reset.ai.gateway.port, 4141);
    assert_eq!(reset.ai.gateway.max_retries, 7);
    assert_eq!(reset.ai.agent.max_tool_iterations, 9);
    // A key naming an object resets everything inside it.
    let reset = changed
        .reset_keys(SettingsSection::Ai, &["gateway".to_owned()])
        .expect("valid");
    assert_eq!(reset.ai.gateway, AiGatewaySettings::default());
    assert_eq!(reset.ai.agent.max_tool_iterations, 9);
    // Free-form maps and optional values reset as well.
    let reset = changed
        .reset_keys(SettingsSection::Shortcuts, &["overrides".to_owned()])
        .expect("valid");
    assert!(reset.shortcuts.overrides.is_empty());
    // Unknown keys, empty lists and read-only hints are refused.
    for (section, keys) in [
        (SettingsSection::Ai, vec!["gateway.bogus".to_owned()]),
        (SettingsSection::Ai, vec![]),
        (
            SettingsSection::Ai,
            vec!["search.tavily_key_hint".to_owned()],
        ),
    ] {
        let mut with_hint = changed.clone();
        with_hint.ai.search.tavily_key_hint = "tvl…mnop".to_owned();
        message(with_hint.reset_keys(section, &keys).unwrap_err());
    }
}

#[test]
fn reset_keys_resets_skip_serializing_if_fields_and_agent_sections() {
    let changed = Settings::default()
        .patched(
            SettingsSection::Ai,
            &json!({
                "agent": {
                    "default_target": {"kind": "named", "name": "fast"},
                    "fallbacks": {"main": ["p1/a"], "deep": ["p1/d"]},
                    "role_models": {"fast": "p1/f"},
                    "default_effort": "high",
                    "default_workspace": "/work/proj",
                    "auto_title": false,
                    "prompt_cache": "off",
                    "max_tool_iterations": 40,
                    "max_concurrent_runs": 5,
                    "cost_cap_usd": 2.5,
                    "cost_cap_cny": 10.0,
                    "max_run_tokens": 50_000,
                    "wrap_up_last_step": false,
                    "max_image_mb": 5,
                    "max_file_mb": 30,
                    "default_permission_mode": "ask",
                    "approval_timeout_s": 120,
                    "shell_timeout_s": 60,
                    "blocked_commands": ["rm *"],
                    "shell_env_passthrough": ["NODE_ENV"],
                    "global_instructions": "Be brief.",
                    "mcp_call_timeout_s": {"srv-1": 300}
                }
            }),
        )
        .and_then(|s| {
            s.patched(
                SettingsSection::General,
                &json!({"notify_when_away": "off"}),
            )
        })
        .and_then(|s| {
            s.patched(
                SettingsSection::Mock,
                &json!({"extra_allowed_hosts": ["10.0.2.2"]}),
            )
        })
        .expect("valid");

    // New chat defaults reset (leaves deep fallback and other groups intact).
    let after_defaults = changed
        .reset_keys(
            SettingsSection::Ai,
            &[
                "agent.default_target",
                "agent.fallbacks.main",
                "agent.default_effort",
                "agent.default_workspace",
                "agent.auto_title",
                "agent.prompt_cache",
            ]
            .map(str::to_owned),
        )
        .expect("resets defaults group");
    assert_eq!(after_defaults.ai.agent.default_target, None);
    assert!(after_defaults.ai.agent.fallbacks.main.is_empty());
    assert_eq!(after_defaults.ai.agent.fallbacks.deep, ["p1/d"]);
    assert_eq!(after_defaults.ai.agent.prompt_cache, PromptCacheMode::Auto);

    // Run limits reset (includes skip_serializing_if max_run_tokens & wrap_up_last_step).
    let after_limits = changed
        .reset_keys(
            SettingsSection::Ai,
            &[
                "agent.max_tool_iterations",
                "agent.max_concurrent_runs",
                "agent.cost_cap_usd",
                "agent.cost_cap_cny",
                "agent.max_run_tokens",
                "agent.wrap_up_last_step",
                "agent.max_image_mb",
                "agent.max_file_mb",
            ]
            .map(str::to_owned),
        )
        .expect("resets limits group");
    assert_eq!(after_limits.ai.agent.max_run_tokens, None);
    assert!(after_limits.ai.agent.wrap_up_last_step);
    assert_eq!(after_limits.ai.agent.max_tool_iterations, 20);

    // Permissions reset (includes skip_serializing_if default_permission_mode).
    let after_perm = changed
        .reset_keys(
            SettingsSection::Ai,
            &[
                "agent.default_permission_mode",
                "agent.approval_timeout_s",
                "agent.shell_timeout_s",
                "agent.blocked_commands",
                "agent.shell_env_passthrough",
            ]
            .map(str::to_owned),
        )
        .expect("resets permissions group");
    assert_eq!(
        after_perm.ai.agent.default_permission_mode,
        ToolApproval::AutoReadOnly
    );
    assert!(after_perm.ai.agent.blocked_commands.is_empty());

    // Remaining skip_serializing_if fields across sections reset cleanly too.
    let after_rest = changed
        .reset_keys(
            SettingsSection::Ai,
            &[
                "agent.role_models",
                "agent.global_instructions",
                "agent.mcp_call_timeout_s",
            ]
            .map(str::to_owned),
        )
        .and_then(|s| s.reset_keys(SettingsSection::General, &["notify_when_away".to_owned()]))
        .and_then(|s| s.reset_keys(SettingsSection::Mock, &["extra_allowed_hosts".to_owned()]))
        .expect("resets remaining omitted-default keys");
    assert!(after_rest.ai.agent.role_models.is_empty());
    assert!(after_rest.ai.agent.global_instructions.is_empty());
    assert!(after_rest.ai.agent.mcp_call_timeout_s.is_empty());
    assert_eq!(after_rest.general.notify_when_away, NotifyWhenAway::Gates);
    assert!(after_rest.mock.extra_allowed_hosts.is_empty());
}

#[test]
fn stored_rows_load_with_unknown_keys_ignored_and_appearance_independent() {
    let row = |section: &str, value: &str| StoredSetting {
        section: section.to_owned(),
        version: SETTINGS_VERSION,
        value_json: value.to_owned(),
    };
    let settings = Settings::from_rows(&[
        row(
            "ai",
            r#"{"gateway": {"serve_lan": true, "port": 4999, "circuit_failure_threshold": 5},
                "providers": {"probe_concurrency": 4, "unknown_future_flag": true},
                "agent": {"max_tool_iterations": 25, "max_concurrent_runs": 4},
                "search": {"backend": "auto", "searxng_base_url": "https://s.test"}}"#,
        ),
        row("general", r#"{"language": "en"}"#),
        row(
            "appearance",
            r#"{"theme": "dark", "ui_font_size": 18, "mono_font_size": 11}"#,
        ),
    ]);
    let gateway = &settings.ai.gateway;
    assert!(gateway.serve_lan && gateway.require_token);
    assert_eq!((gateway.port, gateway.circuit_failure_threshold), (4999, 5));
    assert_eq!(settings.ai.providers.probe_concurrency, 4);
    assert_eq!(settings.ai.providers.balance_refresh_min, 0);
    assert_eq!(settings.ai.agent.max_tool_iterations, 25);
    assert_eq!(settings.ai.agent.max_subagents, 3);
    assert_eq!(settings.ai.search.backend, SearchBackend::Auto);
    assert_eq!(settings.ai.search.searxng_base_url, "https://s.test");
    assert_eq!(settings.general.language, LanguagePreference::En);
    assert_eq!(settings.appearance.theme, Theme::Dark);
    assert_eq!(
        (
            settings.appearance.ui_font_size,
            settings.appearance.mono_font_size
        ),
        (18, 11)
    );
}

#[test]
fn a_stored_mock_log_capacity_is_clamped_not_dropped() {
    let row = |value: &str| StoredSetting {
        section: "mock".to_owned(),
        version: SETTINGS_VERSION,
        value_json: value.to_owned(),
    };
    let high = Settings::from_rows(&[row(r#"{"first_port": 3500, "log_capacity": 50000}"#)]);
    assert_eq!(
        (high.mock.first_port, high.mock.log_capacity),
        (3500, 5_000)
    );
    let low = Settings::from_rows(&[row(r#"{"log_capacity": 1}"#)]);
    assert_eq!(low.mock.log_capacity, 10);
    // Updates are not clamped: out of range is an error.
    let error = Settings::default()
        .patched(SettingsSection::Mock, &json!({"log_capacity": 5_001}))
        .unwrap_err();
    assert!(message(error).contains("mock.log_capacity"));
}

#[test]
fn unknown_gateway_and_agent_keys_are_rejected_on_patch_and_ignored_on_load() {
    for removed in [
        json!({"gateway": {"allowed_origins": []}}),
        json!({"gateway": {"log_max_rows": 100}}),
        json!({"gateway": {"log_max_days": 7}}),
        json!({"gateway": {"capture_max_mb": 200}}),
        json!({"gateway": {"capture_body_cap_kb": 256}}),
        json!({"gateway": {"log_retention_days": 30}}),
        json!({"agent": {"shell_block_network": true}}),
    ] {
        let error = message(
            Settings::default()
                .patched(SettingsSection::Ai, &removed)
                .unwrap_err(),
        );
        assert!(error.contains("unknown setting ai."), "{removed}: {error}");
    }
    let row = StoredSetting {
        section: "ai".to_owned(),
        version: SETTINGS_VERSION,
        value_json: r#"{"gateway": {"port": 4999, "log_max_rows": 100, "allowed_origins": ["x"]},
                        "agent": {"shell_block_network": true, "max_tool_iterations": 9}}"#
            .to_owned(),
    };
    let loaded = Settings::from_rows(&[row]);
    assert_eq!(loaded.ai.gateway.port, 4999);
    assert_eq!(loaded.ai.agent.max_tool_iterations, 9);
}

#[test]
fn a_stored_approval_timeout_of_zero_reads_as_600_and_out_of_range_values_are_clamped() {
    let load = |value: &str| {
        Settings::from_rows(&[StoredSetting {
            section: "ai".to_owned(),
            version: SETTINGS_VERSION,
            value_json: format!(
                r#"{{"agent": {{"approval_timeout_s": {value}, "max_tool_iterations": 9}}}}"#
            ),
        }])
    };
    for (stored, read) in [(0, 600), (30, 60), (86_400, 3600), (120, 120)] {
        let settings = load(&stored.to_string());
        assert_eq!(settings.ai.agent.approval_timeout_s, read, "{stored}");
        assert_eq!(
            settings.ai.agent.max_tool_iterations, 9,
            "{stored} keeps the row"
        );
    }
    // Updates are not normalised: 0 and out-of-range are errors.
    for bad in [0, 59, 3601] {
        let error = Settings::default()
            .patched(
                SettingsSection::Ai,
                &json!({"agent": {"approval_timeout_s": bad}}),
            )
            .unwrap_err();
        assert!(message(error).contains("ai.agent.approval_timeout_s"));
    }
}

#[test]
fn stored_sub_agent_values_above_the_prd_range_are_clamped() {
    let settings = Settings::from_rows(&[StoredSetting {
        section: "ai".to_owned(),
        version: SETTINGS_VERSION,
        value_json: r#"{"agent": {"max_subagents": 16}}"#.to_owned(),
    }]);
    assert_eq!(settings.ai.agent.max_subagents, 8);
    assert!(
        Settings::default()
            .patched(
                SettingsSection::Ai,
                &json!({ "agent": {"max_subagents": 9} })
            )
            .is_err()
    );
}

#[test]
fn extra_allowed_hosts_are_host_or_host_port_even_with_lan_off() {
    let patch = |hosts: serde_json::Value| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"gateway": {"extra_allowed_hosts": hosts}}),
        )
    };
    let ok = patch(json!([
        "gw.example",
        "gw.example:4141",
        "192.168.1.9:80",
        "[::1]:4141",
        "mac.local"
    ]))
    .expect("valid with serve_lan off");
    assert!(!ok.ai.gateway.serve_lan);
    for bad in [
        "",
        " ",
        "https://gw.example",
        "gw.example/x",
        "a b",
        "gw:0",
        "gw:99999",
        "user@gw",
        "[::1",
        "[::1]evil",
        "[::1]:",
        "[::1]:notaport",
        "[not-ipv6]",
        "a:b:c",
    ] {
        let error = patch(json!([bad])).expect_err(bad);
        assert!(
            message(error).contains("ai.gateway.extra_allowed_hosts"),
            "{bad:?}"
        );
    }
}

#[test]
fn cost_caps_are_off_or_positive_numbers() {
    let patch = |value: serde_json::Value| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"agent": {"cost_cap_usd": value, "cost_cap_cny": value}}),
        )
    };
    let on = patch(json!(2.5)).expect("positive");
    assert_eq!(on.ai.agent.cost_cap_usd, Some(2.5));
    assert_eq!(on.ai.agent.cost_cap_cny, Some(2.5));
    // `null` removes the key, which reads as the default: off.
    let off = on
        .patched(
            SettingsSection::Ai,
            &json!({"agent": {"cost_cap_usd": null, "cost_cap_cny": null}}),
        )
        .expect("valid");
    assert_eq!(
        (off.ai.agent.cost_cap_usd, off.ai.agent.cost_cap_cny),
        (None, None)
    );
    for bad in [json!(0), json!(-1.0)] {
        let error = message(patch(bad.clone()).unwrap_err());
        assert!(error.contains("ai.agent.cost_cap_"), "{bad}: {error}");
    }
    assert!(patch(json!("x")).is_err());
}

#[test]
fn global_instructions_and_default_permission_mode_patch_persist_and_validate() {
    let settings = Settings::default()
        .patched(
            SettingsSection::Ai,
            &json!({"agent": {"global_instructions": "Be brief."}}),
        )
        .and_then(|s| {
            s.patched(
                SettingsSection::Ai,
                &json!({"agent": {"default_permission_mode": "ask"}}),
            )
        })
        .unwrap();
    assert_eq!(settings.ai.agent.global_instructions, "Be brief.");
    assert_eq!(settings.ai.agent.default_permission_mode, ToolApproval::Ask);
    // The stored row round-trips.
    let row = StoredSetting {
        section: "ai".to_owned(),
        version: SETTINGS_VERSION,
        value_json: settings.section_value(SettingsSection::Ai).to_string(),
    };
    assert_eq!(Settings::from_rows(&[row]).ai, settings.ai);
    // `null` and the empty string read as the defaults again.
    let cleared = settings
        .patched(
            SettingsSection::Ai,
            &json!({"agent": {"global_instructions": "", "default_permission_mode": null}}),
        )
        .unwrap();
    assert_eq!(cleared.ai.agent, AiAgentSettings::default());

    // 4,000 characters (not bytes) fit once trimmed; 4,001 do not.
    let patch = |text: String| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"agent": {"global_instructions": text}}),
        )
    };
    assert!(patch(format!("  {}\n", "é".repeat(4000))).is_ok());
    let error = message(patch("é".repeat(4001)).unwrap_err());
    assert!(error.contains("ai.agent.global_instructions"), "{error}");
    let error = message(
        Settings::default()
            .patched(
                SettingsSection::Ai,
                &json!({"agent": {"default_permission_mode": "sometimes"}}),
            )
            .unwrap_err(),
    );
    assert!(
        error.contains("ai.agent.default_permission_mode"),
        "{error}"
    );
}

#[test]
fn default_permission_mode_forbids_auto_all_and_normalizes_legacy_rows() {
    let err = message(
        Settings::default()
            .patched(
                SettingsSection::Ai,
                &json!({"agent": {"default_permission_mode": "auto_all"}}),
            )
            .unwrap_err(),
    );
    assert!(err.contains("ai.agent.default_permission_mode"), "{err}");
    let loaded = Settings::from_rows(&[StoredSetting {
        section: "ai".to_owned(),
        version: SETTINGS_VERSION,
        value_json: r#"{"agent": {"default_permission_mode": "auto_all", "max_subagents": 4}}"#
            .to_owned(),
    }]);
    assert_eq!(
        loaded.ai.agent.default_permission_mode,
        ToolApproval::AutoReadOnly
    );
    assert_eq!(loaded.ai.agent.max_subagents, 4);
}

#[test]
fn unregistered_agent_bounds_and_workspace_paths_are_validated() {
    let patch = |agent: serde_json::Value| {
        Settings::default().patched(SettingsSection::Ai, &json!({"agent": agent}))
    };
    // max_run_tokens: 1_000..=1_000_000_000 or null
    for ok in [json!(1_000), json!(1_000_000_000), json!(null)] {
        patch(json!({"max_run_tokens": ok})).unwrap_or_else(|e| panic!("{ok}: {e:?}"));
    }
    for bad in [json!(0), json!(999), json!(1_000_000_001)] {
        let err = message(patch(json!({"max_run_tokens": bad})).unwrap_err());
        assert!(err.contains("ai.agent.max_run_tokens"), "{bad}: {err}");
    }
    // mcp_call_timeout_s: 5..=3600, max 128 keys, non-empty clean server ids
    patch(json!({"mcp_call_timeout_s": {"srv-1": 5, "srv-2": 3600}})).expect("valid");
    for bad in [
        json!({"srv-1": 4}),
        json!({"srv-1": 3601}),
        json!({"": 60}),
        json!({"bad\nkey": 60}),
    ] {
        let err = message(patch(json!({"mcp_call_timeout_s": bad})).unwrap_err());
        assert!(err.contains("ai.agent.mcp_call_timeout_s"), "{bad}: {err}");
    }
    let too_many: serde_json::Map<String, serde_json::Value> =
        (0..129).map(|i| (format!("srv-{i}"), json!(60))).collect();
    assert!(patch(json!({"mcp_call_timeout_s": too_many})).is_err());
    // default_workspace: absolute, up to 1024 bytes, no `..`
    let deep = format!("/{}", "a".repeat(300));
    patch(json!({"default_workspace": deep})).expect("deep absolute path fits");
    for bad in [
        "relative/path",
        "/a/../b",
        "/a\nb",
        &format!("/{}", "a".repeat(1024)),
    ] {
        let err = message(patch(json!({"default_workspace": bad})).unwrap_err());
        assert!(err.contains("ai.agent.default_workspace"), "{bad}: {err}");
    }
    // role_models & fallbacks require non-empty provider and model around `/`
    for bad in ["/", "p/", "/m", " / "] {
        assert!(
            patch(json!({"role_models": {"fast": bad}})).is_err(),
            "{bad}"
        );
        assert!(
            patch(json!({"fallbacks": {"main": [bad]}})).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn notify_when_away_patches_persist_and_the_default_is_left_out() {
    assert!(
        Settings::default()
            .section_value(SettingsSection::General)
            .get("notify_when_away")
            .is_none()
    );
    let off = Settings::default()
        .patched(
            SettingsSection::General,
            &json!({"notify_when_away": "off"}),
        )
        .unwrap();
    assert_eq!(off.general.notify_when_away, NotifyWhenAway::Off);
    let row = StoredSetting {
        section: "general".to_owned(),
        version: SETTINGS_VERSION,
        value_json: off.section_value(SettingsSection::General).to_string(),
    };
    assert_eq!(Settings::from_rows(&[row]).general, off.general);
    let error = message(
        Settings::default()
            .patched(
                SettingsSection::General,
                &json!({"notify_when_away": "always"}),
            )
            .unwrap_err(),
    );
    assert!(error.contains("general.notify_when_away"), "{error}");
}

#[test]
fn agent_fallbacks_patch_persist_and_validate() {
    let patch = |chains: serde_json::Value| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"agent": {"fallbacks": chains}}),
        )
    };
    let settings = patch(json!({"main": ["p1/a", "p2/b"], "deep": ["p1/d"]})).unwrap();
    let chains = &settings.ai.agent.fallbacks;
    assert_eq!(chains.for_role(None), ["p1/a", "p2/b"]);
    assert_eq!(
        chains.for_role(Some(crate::agent::SubagentRole::Deep)),
        ["p1/d"]
    );
    assert!(
        chains
            .for_role(Some(crate::agent::SubagentRole::Fast))
            .is_empty()
    );
    let row = StoredSetting {
        section: "ai".to_owned(),
        version: SETTINGS_VERSION,
        value_json: settings.section_value(SettingsSection::Ai).to_string(),
    };
    assert_eq!(Settings::from_rows(&[row]).ai, settings.ai);

    let six: Vec<String> = (0..6).map(|i| format!("p/m{i}")).collect();
    let error = message(patch(json!({"fast": six})).unwrap_err());
    assert!(error.contains("ai.agent.fallbacks.fast"), "{error}");
    let error = message(patch(json!({"vision": ["p/a", "p/a"]})).unwrap_err());
    assert!(error.contains("ai.agent.fallbacks.vision"), "{error}");
    let error = message(patch(json!({"main": ["no-slash"]})).unwrap_err());
    assert!(error.contains("ai.agent.fallbacks.main"), "{error}");
}

#[test]
fn role_models_follow_base_roles_and_refuse_unknown_keys() {
    use crate::agent::AgentModelRole;
    let patch = |roles: serde_json::Value| {
        Settings::default().patched(
            SettingsSection::Ai,
            &json!({"agent": {"role_models": roles}}),
        )
    };
    let settings = patch(json!({"fast": "p/f", "pdf": "p/scan"})).unwrap();
    let roles = &settings.ai.agent.role_models;
    assert_eq!(
        roles.resolve(AgentModelRole::Task),
        Some((AgentModelRole::Fast, "p/f"))
    );
    assert_eq!(
        roles.resolve(AgentModelRole::Pdf),
        Some((AgentModelRole::Pdf, "p/scan"))
    );
    // No vision model: an image falls to the chat's model.
    assert_eq!(roles.resolve(AgentModelRole::Image), None);
    let cleared = settings
        .patched(
            SettingsSection::Ai,
            &json!({"agent": {"role_models": {"pdf": null}}}),
        )
        .unwrap();
    assert_eq!(cleared.ai.agent.role_models.get(AgentModelRole::Pdf), None);
    assert!(patch(json!({"tiny": "p/m"})).is_err());
    let error = message(patch(json!({"small": "nope"})).unwrap_err());
    assert!(error.contains("ai.agent.role_models.small"), "{error}");
    // A stored key a newer build wrote, or a null, is dropped instead of failing the section.
    let row = StoredSetting {
        section: "ai".to_owned(),
        version: SETTINGS_VERSION,
        value_json: r#"{"agent": {"role_models": {"fast": "p/f", "later": "p/x", "deep": null}}}"#
            .to_owned(),
    };
    let loaded = Settings::from_rows(&[row]).ai.agent.role_models;
    assert_eq!(loaded.configured(), [(AgentModelRole::Fast, "p/f")]);
}

#[test]
fn gwy3_extra_hosts_and_tokens_off_cannot_be_patched_together() {
    let code = |error: AppError| error.code();
    let open = Settings::default()
        .patched(
            SettingsSection::Ai,
            &json!({"gateway": {"require_token": false}}),
        )
        .expect("loopback only may run open");
    let hosts = json!({"gateway": {"extra_allowed_hosts": ["abc.ngrok.app"]}});
    assert_eq!(
        code(open.patched(SettingsSection::Ai, &hosts).unwrap_err()),
        Some(spanbay_base::error::ErrorCode::GatewayTokenRequired)
    );
    let tunnel = Settings::default()
        .patched(SettingsSection::Ai, &hosts)
        .expect("tokens on");
    assert_eq!(
        code(
            tunnel
                .patched(
                    SettingsSection::Ai,
                    &json!({"gateway": {"require_token": false}}),
                )
                .unwrap_err()
        ),
        Some(spanbay_base::error::ErrorCode::GatewayTokenRequired)
    );
}

#[test]
fn mock_extra_allowed_hosts_are_patchable_validated_and_omitted_while_empty() {
    let defaults = Settings::default();
    assert!(
        defaults
            .section_value(SettingsSection::Mock)
            .get("extra_allowed_hosts")
            .is_none()
    );
    let patched = defaults
        .patched(
            SettingsSection::Mock,
            &json!({"extra_allowed_hosts": ["10.0.2.2", "host.docker.internal:3001"]}),
        )
        .unwrap();
    assert_eq!(
        patched.mock.extra_allowed_hosts,
        ["10.0.2.2", "host.docker.internal:3001"]
    );
    for bad in [json!(["a b"]), json!(["host:0"]), json!(["evil.example/x"])] {
        let error = message(
            Settings::default()
                .patched(SettingsSection::Mock, &json!({"extra_allowed_hosts": bad}))
                .unwrap_err(),
        );
        assert!(error.contains("mock.extra_allowed_hosts"), "{error}");
    }
}

#[test]
fn persisted_rows_ignore_removed_settings_keys() {
    let settings = Settings::from_rows(&[
        StoredSetting {
            section: "general".to_owned(),
            version: SETTINGS_VERSION,
            value_json: r#"{"language": "en", "check_updates_on_launch": true}"#.to_owned(),
        },
        StoredSetting {
            section: "appearance".to_owned(),
            version: SETTINGS_VERSION,
            value_json: r#"{"density": "compact", "reduce_motion": "on"}"#.to_owned(),
        },
        StoredSetting {
            section: "editor".to_owned(),
            version: SETTINGS_VERSION,
            value_json: r#"{"tab_size": 4, "word_wrap": true, "editor_highlight_limit_bytes": 1024, "viewer_highlight_limit_bytes": 2048}"#.to_owned(),
        },
        StoredSetting {
            section: "ai".to_owned(),
            version: SETTINGS_VERSION,
            value_json: r#"{"agent": {"max_subagents": 5, "image_max_edge_px": 1024, "sandbox_writes_to_workspace": false, "sandbox_auto_run": true}}"#.to_owned(),
        },
    ]);
    assert_eq!(settings.general.language, LanguagePreference::En);
    assert_eq!(settings.appearance.density, Density::Compact);
    assert_eq!(settings.editor.tab_size, 4);
    assert_eq!(settings.ai.agent.max_subagents, 5);
}

#[test]
fn general_language_defaults_to_system_and_loads_legacy_values() {
    assert_eq!(
        Settings::default().general.language,
        LanguagePreference::System
    );
    let load = |raw: &str| {
        Settings::from_rows(&[StoredSetting {
            section: "general".to_owned(),
            version: SETTINGS_VERSION,
            value_json: raw.to_owned(),
        }])
        .general
        .language
    };
    assert_eq!(load(r#"{}"#), LanguagePreference::System);
    assert_eq!(
        load(r#"{"language": "system"}"#),
        LanguagePreference::System
    );
    assert_eq!(load(r#"{"language": "zh-CN"}"#), LanguagePreference::ZhCn);
    assert_eq!(load(r#"{"language": "en"}"#), LanguagePreference::En);
    assert_eq!(load(r#"{"language": "fr-FR"}"#), LanguagePreference::System);
}

#[test]
fn disconnected_settings_subscribers_release_slots_without_a_change() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Sink(AtomicBool);
    impl EventSink<SettingsEvent> for Sink {
        fn emit(&self, _: SettingsEvent) -> bool {
            true
        }
        fn is_gone(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
    }
    let hub = SettingsHub::new(Settings::default());
    let sink = Arc::new(Sink(AtomicBool::new(false)));
    for _ in 0..MAX_SUBSCRIBERS {
        hub.subscribe(sink.clone()).unwrap();
    }
    assert!(
        hub.subscribe(Arc::new(Sink(AtomicBool::new(false))))
            .is_err()
    );
    sink.0.store(true, Ordering::SeqCst);
    assert!(
        hub.subscribe(Arc::new(Sink(AtomicBool::new(false))))
            .is_ok()
    );
}

#[test]
fn invalid_stored_extra_allowed_hosts_are_dropped_without_resetting_other_fields() {
    let settings = Settings::from_rows(&[
        StoredSetting {
            section: "mock".to_owned(),
            version: SETTINGS_VERSION,
            value_json: r#"{
                "first_port": 9123,
                "default_latency_ms": 42,
                "extra_allowed_hosts": ["[10.0.2.2]", "host.docker.internal", "[not-ipv6]"]
            }"#
            .to_owned(),
        },
        StoredSetting {
            section: "ai".to_owned(),
            version: SETTINGS_VERSION,
            value_json: r#"{
                "gateway": {
                    "port": 14567,
                    "require_token": false,
                    "extra_allowed_hosts": ["[10.0.2.2]", "gateway.local:8443", "[not-ipv6]"]
                },
                "agent": {
                    "max_subagents": 6,
                    "cost_cap_usd": 2.5
                }
            }"#
            .to_owned(),
        },
    ]);
    assert_eq!(settings.mock.first_port, 9123);
    assert_eq!(settings.mock.default_latency_ms, 42);
    assert_eq!(
        settings.mock.extra_allowed_hosts,
        vec!["host.docker.internal".to_owned()]
    );
    assert_eq!(settings.ai.gateway.port, 14567);
    assert!(settings.ai.gateway.require_token);
    assert_eq!(
        settings.ai.gateway.extra_allowed_hosts,
        vec!["gateway.local:8443".to_owned()]
    );
    assert_eq!(settings.ai.agent.max_subagents, 6);
    assert_eq!(settings.ai.agent.cost_cap_usd, Some(2.5));

    // New patches still strictly reject malformed IPv6 bracket entries.
    assert!(
        Settings::default()
            .patched(
                SettingsSection::Mock,
                &serde_json::json!({"extra_allowed_hosts": ["[10.0.2.2]"]}),
            )
            .is_err()
    );
    assert!(
        Settings::default()
            .patched(
                SettingsSection::Ai,
                &serde_json::json!({"gateway": {"extra_allowed_hosts": ["[not-ipv6]"]}}),
            )
            .is_err()
    );
}
