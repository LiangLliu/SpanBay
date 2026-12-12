//! Headless GPUI UI integration tests (`cargo test -p spanbay-gpui --features test-support`).
//!
//! Verifies real GPUI window rendering, `CoreBridge` wiring to an in-memory `DesktopRuntime`,
//! navigation across all 10 modules (including dedicated Local Gateway), 16 OKLCH eye-care
//! palette hot-switches, all 21 Settings pages, unified Import/Export modal,
//! and `⌘K` Command Palette deep-links.

#[cfg(all(test, feature = "test-support"))]
mod gpui_integration {
    use std::sync::Arc;

    use gpui_kit::{AppContext as _, TestAppContext};
    use spanbay_desktop::core::app::{settings_get_impl, workspace_create_impl};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::state::{NavModule, SettingsSection, UtilityDialog};
    use spanbay_desktop::theme::PaletteId;

    use crate::bridge::CoreBridge;
    use crate::platform::GpuiHostWindow;
    use crate::ui::{Root, apply_palette, palette};
    use crate::views::shell::AppShell;

    fn test_bounds(
        visual: &mut gpui_kit::VisualTestContext,
        selector: &str,
    ) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        visual.read(|cx| {
            cx.try_global::<crate::ui::TestBoundsRegistry>()?
                .get(selector)
        })
    }

    #[gpui_kit::test]
    fn mounts_app_shell_navigates_all_10_modules_and_switches_8_palettes(cx: &mut TestAppContext) {
        // Real Tokio tasks (`spanbay-core` runtime) wake GPUI foreground futures from Tokio
        // threads, so opt this integration test into non-deterministic parking mode.
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let _ = workspace_create_impl(
            rt.state(),
            "ws-gpui-test".into(),
            "GPUI Test Workspace".into(),
        );
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");

        // 1. Navigate and render every single one of the 11 modules cleanly (including Runs).
        for module in NavModule::ALL {
            visual.update(|window, cx| {
                shell.update(cx, |s, cx| s.navigate(module, cx));
                window.refresh();
            });
            visual.run_until_parked();
        }

        // 2. Hot-switch all 4 curated eye-care palettes across light & dark (8 variants).
        for pid in PaletteId::ALL {
            for is_dark in [false, true] {
                visual.update(|_window, cx| {
                    apply_palette(pid, is_dark, &settings.appearance, cx);
                    let active = palette(cx);
                    assert_eq!(active.palette, pid);
                    assert_eq!(active.is_dark, is_dark);
                });
            }
        }

        // 3. Visit all 20 Settings pages.
        for section in SettingsSection::ALL {
            visual.update(|window, cx| {
                shell.update(cx, |s, cx| s.open_settings_section(section, cx));
                window.refresh();
            });
        }

        // 4. Exercise the focused shell overlay (Import/Export modal).
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.open_utility(UtilityDialog::ImportExport, window, cx);
            });
            window.refresh();
        });
        visual.run_until_parked();

        // 5. Open & close Command Palette (⌘K).
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.toggle_palette(window, cx));
            assert!(shell.read(cx).state.palette_open);
            shell.update(cx, |s, cx| s.close_overlays(cx));
            assert!(!shell.read(cx).state.palette_open);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn titlebar_theme_toggle_persists_opposite_effective_mode(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, MouseButton};
        use spanbay_desktop::core::app::settings_update_impl;
        use spanbay_desktop::core::model::settings::{SettingsSection as CoreSection, Theme};
        use spanbay_desktop::state::PaletteAction;
        use spanbay_desktop::theme::{AccentChoice, AccentPreset, SyntaxThemeId, ThemePreferences};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_update_impl(
            rt.state(),
            CoreSection::Appearance,
            &serde_json::json!({ "theme": "system" }),
        )
        .expect("set system theme");
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, true, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(shell.clone());
            Root::new(shell, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();
        let custom_prefs = ThemePreferences {
            palette: PaletteId::Amber,
            accent: AccentChoice::Preset(AccentPreset::Teal),
            syntax_theme: SyntaxThemeId::RosePine,
        };
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.set_theme_prefs(custom_prefs, cx));
            apply_palette(PaletteId::Amber, true, &settings.appearance, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let button = test_bounds(visual, "tb-theme")
            .expect("theme button bounds")
            .center();
        let wait_for = |visual: &mut gpui_kit::VisualTestContext, mode| {
            for _ in 0..200 {
                visual.run_until_parked();
                if visual.read(|cx| shell.read(cx).state.settings.appearance.theme == mode) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        for (expected, is_dark) in [(Theme::Light, false), (Theme::Dark, true)] {
            visual.simulate_mouse_down(button, MouseButton::Left, Modifiers::none());
            visual.simulate_mouse_up(button, MouseButton::Left, Modifiers::none());
            assert!(wait_for(visual, expected), "theme toggle should apply");
            assert_eq!(settings_get_impl(rt.state()).appearance.theme, expected);
            visual.read(|cx| {
                assert_eq!(palette(cx).is_dark, is_dark);
                assert_eq!(
                    shell.read(cx).state.theme_prefs(),
                    custom_prefs,
                    "theme toggle must preserve palette, accent, and syntax preferences"
                );
            });
        }

        visual.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.execute_palette_action(
                    "cmd:cycle-theme".into(),
                    PaletteAction::CycleThemeMode,
                    window,
                    cx,
                );
            });
        });
        assert!(
            wait_for(visual, Theme::Light),
            "palette action should apply"
        );
        assert_eq!(settings_get_impl(rt.state()).appearance.theme, Theme::Light);
        visual.read(|cx| {
            assert!(!palette(cx).is_dark);
            assert_eq!(shell.read(cx).state.theme_prefs(), custom_prefs);
        });
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn requests_workbench_full_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::core::model::ai_request::RequestMode;
        use spanbay_desktop::core::model::{AuthConfig, RequestBody};
        use spanbay_desktop::core::snippets::SnippetLanguage;

        use crate::views::requests::RequestsView;
        use crate::views::requests::model::{
            AiEdTab, HttpEdTab, NewRequestKind, OpenTab, RequestsHandoff,
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let _ = workspace_create_impl(
            rt.state(),
            "ws-req-test".into(),
            "Requests Test Workspace".into(),
        );
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(|window, cx| {
            RequestsView::new(Some("ws-req-test".into()), window, cx)
        });
        visual.run_until_parked();

        // 1. Create a collection and wait for Tokio blocking save + reload to land in GPUI.
        visual.update(|_window, cx| {
            view.update(cx, |v, cx| v.create_collection("Core API".into(), cx));
        });
        for _ in 0..80 {
            visual.run_until_parked();
            let found = visual.update(|_window, cx| {
                view.read(cx)
                    .collections
                    .iter()
                    .any(|c| c.name == "Core API")
            });
            if found {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            assert!(
                view.read(cx)
                    .collections
                    .iter()
                    .any(|c| c.name == "Core API"),
                "collection should be created and reloaded (status={:?})",
                view.read(cx).status_msg
            );
            window.refresh();
        });

        // 2. Open isolated HTTP, GraphQL (landing on Body tab), and AI API tabs.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
                v.open_new_request_tab(NewRequestKind::Graphql, None, None, window, cx);
            });
            assert_eq!(
                view.read(cx).active_req().map(|t| t.http_ed_tab),
                Some(HttpEdTab::Body),
                "new GraphQL draft tab must land directly on Body tab"
            );
            view.update(cx, |v, cx| {
                v.open_new_request_tab(NewRequestKind::AiApi, None, None, window, cx);
            });
            assert!(view.read(cx).tabs.len() >= 3);
            window.refresh();
        });

        // 3. Cycle all 6 AI editor sub-tabs and add an AI message.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.ai_msg_new_input
                    .update(cx, |t, cx| t.set_value("Hello from GPUI test", window, cx));
                v.ai_add_message(window, cx);
            });
            for idx in 0..6 {
                view.update(cx, |v, cx| {
                    if let Some(tab) = v.active_req_mut() {
                        tab.ai_ed_tab = AiEdTab::from_index(idx);
                    }
                    cx.notify();
                });
                window.refresh();
            }
        });

        // 4. Switch active AI request safely back to HTTP mode & verify URL <-> Params/PathVars sync.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.switch_active_request_mode(RequestMode::Http, window, cx);
                v.url_input.update(cx, |i, cx| {
                    i.set_value(
                        "https://api.example.com/users/:id?page=2&limit=20",
                        window,
                        cx,
                    );
                });
                v.on_url_input_changed(cx);
            });
            let v = view.read(cx);
            let tab = v.active_req().expect("active request tab");
            assert_eq!(tab.draft.mode, RequestMode::Http);
            assert_eq!(tab.draft.path_variables.len(), 1);
            assert_eq!(tab.draft.path_variables[0].key, "id");
            assert_eq!(tab.draft.query_params.len(), 2);
            window.refresh();
        });

        // 5. Cycle all 8 HTTP editor sub-tabs (including Auth schemes & Body modes).
        visual.update(|window, cx| {
            for idx in 0..8 {
                view.update(cx, |v, cx| {
                    if let Some(tab) = v.active_req_mut() {
                        tab.http_ed_tab = HttpEdTab::from_index(idx);
                        if idx == HttpEdTab::Auth.index() {
                            tab.draft.auth = AuthConfig::Bearer {
                                token_ref: "{{api_token}}".into(),
                            };
                        } else if idx == HttpEdTab::Body.index() {
                            tab.draft.body = RequestBody::Json {
                                content: "{\"hello\":\"world\"}".into(),
                            };
                        }
                    }
                    cx.notify();
                });
                window.refresh();
            }
        });

        // 6. Code snippets generation across multiple languages.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_code_snippets_modal(window, cx);
            });
            window.refresh();
        });
        for lang in SnippetLanguage::ALL {
            visual.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.snippet_editor
                        .update(cx, |e, cx| e.set_value("", window, cx));
                    v.refresh_snippet(lang, false, window, cx);
                });
            });
            for _ in 0..80 {
                visual.run_until_parked();
                let ready = visual.update(|_window, cx| {
                    !view
                        .read(cx)
                        .snippet_editor
                        .read(cx)
                        .value()
                        .trim()
                        .is_empty()
                });
                if ready {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            visual.update(|_window, cx| {
                assert!(
                    !view
                        .read(cx)
                        .snippet_editor
                        .read(cx)
                        .value()
                        .trim()
                        .is_empty(),
                    "snippet for {lang:?} should be non-empty"
                );
            });
        }
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert!(v.dismiss_modal_if_open(cx));
            });
            window.refresh();
        });

        // 7. Import / Export delegates cleanly to the unified shell ImportExportModal handoff.
        visual.update(|window, cx| {
            let col_id = view.read(cx).collections[0].id.clone();
            view.update(cx, |v, cx| {
                v.pending_handoff
                    .set(Some(RequestsHandoff::OpenImportExport {
                        export_collection_id: Some(col_id.clone()),
                    }));
                cx.notify();
            });
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(RequestsHandoff::OpenImportExport {
                    export_collection_id: Some(ref id)
                }) if id == &col_id
            ));
            window.refresh();
        });

        // 8. Open Collection Settings & Collection Runner tabs, toggle Console drawer, dirty-close guard.
        visual.update(|window, cx| {
            let col_id = view.read(cx).collections[0].id.clone();
            view.update(cx, |v, cx| {
                v.open_collection_settings_tab(col_id.clone(), window, cx);
            });
            assert!(matches!(
                view.read(cx).active_tab(),
                Some(OpenTab::Container(_))
            ));
            window.refresh();

            view.update(cx, |v, cx| {
                v.open_collection_runner_tab(col_id, None, window, cx);
            });
            assert!(matches!(
                view.read(cx).active_tab(),
                Some(OpenTab::Runner(_))
            ));
            window.refresh();

            view.update(cx, |v, cx| {
                v.handle_toggle_console(cx);
                assert!(v.console_open);
                v.handle_toggle_console(cx);
                assert!(!v.console_open);
            });
            window.refresh();
        });

        // 9. Verify full-window `ui::modal_dialog` rendering + Enter submit for CreateFolder modal.
        visual.update(|window, cx| {
            let col_id = view.read(cx).collections.first().map(|c| c.id.clone());
            view.update(cx, |v, cx| {
                v.open_create_folder_modal(col_id, None, window, cx);
                v.modal_name_input
                    .update(cx, |i, cx| i.set_value("Orders", window, cx));
            });
            window.refresh();
            view.update(cx, |v, cx| {
                v.submit_active_modal_on_enter(window, cx);
            });
            window.refresh();
        });
        for _ in 0..80 {
            visual.run_until_parked();
            let found = visual
                .update(|_window, cx| view.read(cx).folders.iter().any(|f| f.name == "Orders"));
            if found {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            assert!(view.read(cx).active_modal.is_none());
            assert!(
                view.read(cx).folders.iter().any(|f| f.name == "Orders"),
                "CreateFolder Enter submit must persist folder"
            );
            window.refresh();
        });

        // 10. Switching to a brand-new empty workspace automatically opens a ready draft tab.
        let _ = workspace_create_impl(
            rt.state(),
            "ws-req-empty".into(),
            "Fresh Empty Workspace".into(),
        );
        visual.update(|_window, cx| {
            view.update(cx, |v, cx| {
                v.set_workspace(Some("ws-req-empty".into()), cx);
            });
        });
        for _ in 0..80 {
            visual.run_until_parked();
            let has_tab = visual.update(|_window, cx| !view.read(cx).tabs.is_empty());
            if has_tab {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            assert!(
                !view.read(cx).tabs.is_empty(),
                "fresh empty workspace must auto-open a starter draft tab"
            );
            assert!(view.read(cx).active_req().is_some());
            window.refresh();
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn settings_all_20_pages_and_mutations_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::core::model::settings::{
            Language, LanguagePreference, SettingsSection as CoreSection,
        };

        use crate::ui::apply_language;
        use crate::views::settings::SettingsView;
        use crate::views::settings::state_inputs::{
            ProxyModeChoice, SettingsModal, section_matches_query,
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_language(Language::ZhCn, cx);
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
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

        // Helper to wait for async blocking settings commits to land in GPUI.
        fn wait_for(
            visual: &mut gpui_kit::VisualTestContext,
            pred: impl Fn(&gpui_kit::App) -> bool,
        ) -> bool {
            for _ in 0..200 {
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        }

        // 1. Bilingual keyword search finds expected sections.
        assert!(section_matches_query(SettingsSection::Network, "代理"));
        assert!(section_matches_query(SettingsSection::Editor, "缩进"));
        assert!(section_matches_query(SettingsSection::Editor, "syntax"));
        assert!(section_matches_query(SettingsSection::Routing, "circuit"));
        assert!(section_matches_query(SettingsSection::Data, "backup"));
        assert!(section_matches_query(SettingsSection::Shortcuts, "快捷键"));

        // 2. Render all 20 Settings pages cleanly in zh-CN.
        for section in SettingsSection::ALL {
            visual.update(|window, cx| {
                view.update(cx, |v, cx| v.set_section(section, cx));
                window.refresh();
            });
            visual.run_until_parked();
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
            let (view_s, flash) = visual
                .update(|_, cx| (view.read(cx).settings.clone(), view.read(cx).flash.clone()));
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
            window.refresh();
            window.draw(cx).clear(cx);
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
        for section in [
            SettingsSection::General,
            SettingsSection::Appearance,
            SettingsSection::Editor,
            SettingsSection::Shortcuts,
            SettingsSection::Requests,
            SettingsSection::Network,
            SettingsSection::Mock,
            SettingsSection::Data,
            SettingsSection::Routing,
            SettingsSection::Advanced,
        ] {
            visual.update(|window, cx| {
                view.update(cx, |v, cx| v.set_section(section, cx));
                window.refresh();
            });
        }

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn mock_workbench_full_lifecycle(cx: &mut TestAppContext) {
        use crate::views::mock::state::{MockImportFormat, MockModal, MockSubTab};
        use crate::views::mock::{MockHandoff, MockView};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-mock-ui".into(), "Mock WS".into())
            .expect("create workspace");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) =
            cx.add_window_view(|window, cx| MockView::new(Some("ws-mock-ui".into()), window, cx));
        visual.run_until_parked();

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool|
         -> bool {
            for _ in 0..80 {
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // 1. Open CreateServer modal, verify first_port + strict port/name validation + draw +
        //    PressEnter guard + double-submit idempotency, then submit valid name + port.
        let _ = spanbay_desktop::core::app::settings_update_impl(
            rt.state(),
            spanbay_desktop::core::model::settings::SettingsSection::Mock,
            &serde_json::json!({ "first_port": 4120 }),
        )
        .expect("set custom first_port");
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_create_server_modal(window, cx);
                assert!(matches!(v.active_modal, Some(MockModal::CreateServer)));
                assert_eq!(
                    v.new_srv_port_input.read(cx).value().as_ref(),
                    "4120",
                    "empty mock list must honor Settings › Mock › first_port"
                );
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        for bad_port in ["0", "70000", "abc", "+3001"] {
            visual.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.new_srv_port_input
                        .update(cx, |s, cx| s.set_value(bad_port, window, cx));
                });
                window.refresh();
                window.draw(cx).clear(cx);
            });
            visual.simulate_keystrokes("enter");
            visual.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.create_server_from_modal(cx);
                    assert!(
                        matches!(v.active_modal, Some(MockModal::CreateServer)),
                        "invalid port {bad_port:?} must keep CreateServer modal open"
                    );
                });
                window.refresh();
            });
        }
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.new_srv_name_input
                    .update(cx, |s, cx| s.set_value("   ", window, cx));
                v.new_srv_port_input
                    .update(cx, |s, cx| s.set_value("3015", window, cx));
                v.create_server_from_modal(cx);
                assert!(
                    matches!(v.active_modal, Some(MockModal::CreateServer)),
                    "whitespace-only server name must keep CreateServer modal open"
                );
                v.new_srv_name_input
                    .update(cx, |s, cx| s.set_value("Billing Mock", window, cx));
                // Double-submit back-to-back must create only a single server.
                v.create_server_from_modal(cx);
                v.create_server_from_modal(cx);
                assert!(v.active_modal.is_none());
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx)
                    .draft
                    .as_ref()
                    .is_some_and(|d| d.name == "Billing Mock" && d.port == 3015)
            }),
            "created mock server should become active draft with modal name and port"
        );
        visual.read(|cx| {
            assert_eq!(
                view.read(cx).servers.len(),
                1,
                "double-submit on CreateServer modal must persist only one server"
            );
        });

        // 2. Add CRUD route, second response branch, matching rule, data bucket, callback, and save.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.add_route("CRUD", cx);
                v.add_route("POST", cx);
                v.add_response(cx);
                v.rule_mod_input
                    .update(cx, |s, cx| s.set_value("role", window, cx));
                v.rule_val_input
                    .update(cx, |s, cx| s.set_value("admin", window, cx));
                v.add_rule_to_response(window, cx);
                v.add_bucket(cx);
                v.add_callback(cx);
                v.save_draft(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| !view.read(cx).dirty),
            "mock draft save should clear dirty state"
        );

        // 3. Cycle all 7 sub-tabs cleanly and verify test-in-Requests handoff.
        visual.update(|window, cx| {
            let route_id = view
                .read(cx)
                .draft
                .as_ref()
                .and_then(|s| s.routes.first())
                .map(|r| r.id.clone())
                .expect("at least one route");
            view.update(cx, |v, cx| {
                for tab in MockSubTab::ALL {
                    v.active_tab = tab;
                    cx.notify();
                }
                v.test_route_in_requests(&route_id, cx);
            });
            window.refresh();
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(MockHandoff::OpenTestRequest { .. })
            ));
        });

        // 4. Open and dismiss Import & Delete modals, then delete the server.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.active_modal = Some(MockModal::Import {
                    format: MockImportFormat::OpenApi,
                });
                cx.notify();
            });
            window.refresh();
            assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
            let sid = view.read(cx).selected_id.clone().expect("selected server");
            // An unsaved draft can't be restored, so deleting it asks first.
            view.update(cx, |v, cx| {
                v.dirty = true;
                v.request_delete_server(sid.clone(), "Billing stub".into(), cx);
                assert!(matches!(
                    v.active_modal,
                    Some(MockModal::ConfirmDelete { dirty: true, .. })
                ));
                v.active_modal = None;
                v.dirty = false;
            });
            view.update(cx, |v, cx| {
                v.request_delete_server(sid, "Billing stub".into(), cx)
            });
            assert!(
                view.read(cx).active_modal.is_none(),
                "a restorable delete never confirms"
            );
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).servers.is_empty()),
            "deleted mock server should be removed"
        );
        // 5. The Undo banner brings the server back with its id; the list is never "empty".
        visual.update(|window, cx| {
            assert!(
                view.read(cx).delete_undo.is_some(),
                "delete must arm the Undo banner"
            );
            window.refresh();
            view.update(cx, |v, cx| v.undo_delete_server(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).servers.len() == 1),
            "Undo restores the deleted mock server"
        );
        visual.update(|_, cx| assert!(view.read(cx).delete_undo.is_none()));

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn flows_workbench_full_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::core::model::items::{FlowLayoutDirectionPref, FlowStepKind};
        use spanbay_desktop::state::FlowViewMode;

        use crate::views::flows::FlowsView;
        use crate::views::flows::state::{FlowModal, FlowStepTab};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-flow-ui".into(), "Flow WS".into())
            .expect("create workspace");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) =
            cx.add_window_view(|window, cx| FlowsView::new(Some("ws-flow-ui".into()), window, cx));
        visual.run_until_parked();

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool|
         -> bool {
            for _ in 0..80 {
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // 1. Create a flow, add a second step, reorder, add extraction & assertion, save.
        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.create_flow(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).draft.is_some()),
            "created flow should load into draft"
        );

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.add_inline_step(cx);
                v.move_step(1, 0, cx);
                v.ext_var_input
                    .update(cx, |s, cx| s.set_value("auth_token", window, cx));
                v.ext_expr_input
                    .update(cx, |s, cx| s.set_value("$.token", window, cx));
                v.new_ext_secret = true;
                v.add_extraction(window, cx);
                v.assert_val_input
                    .update(cx, |s, cx| s.set_value("200", window, cx));
                v.add_quick_assertion(window, cx);
                v.save_flow(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                !v.dirty && v.draft.as_ref().is_some_and(|f| f.steps.len() == 2)
            }),
            "saved flow should persist 2 steps"
        );

        // 2. Exercise unified ProcessView modes (Graph / Steps / Timeline), DAG Condition & Join
        //    nodes, swimlanes, LR/TB/Wrap layout toggles, hybrid pin/reset, Inspector tabs, and modals.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.add_control_step(FlowStepKind::Condition, cx);
                v.add_control_step(FlowStepKind::Join, cx);
                v.set_layout_direction(FlowLayoutDirectionPref::TopToBottom, cx);
                v.set_layout_direction(FlowLayoutDirectionPref::Serpentine, cx);
                v.toggle_swimlanes(cx);
                v.toggle_center_align(cx);
                v.toggle_data_flow(cx);
                if let Some(sid) = v.selected_step_id.clone()
                    && let Some(flow) = v.draft.as_mut()
                {
                    flow.options.pinned_positions.insert(sid, (380, 140));
                }
                for mode in [
                    FlowViewMode::Graph,
                    FlowViewMode::Steps,
                    FlowViewMode::Timeline,
                ] {
                    v.set_view_mode(mode, cx);
                }
                v.set_view_mode(FlowViewMode::Graph, cx);
                for tab in FlowStepTab::ALL {
                    v.step_tab = tab;
                    cx.notify();
                }
                v.reset_pinned_layout(cx);
                v.active_modal = Some(FlowModal::Variables);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));

            view.update(cx, |v, cx| {
                v.active_modal = Some(FlowModal::Options);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
            let fid = view.read(cx).selected_flow_id.clone().expect("flow id");
            view.update(cx, |v, cx| v.delete_flow(fid, "Flow".into(), cx));
            assert!(
                view.read(cx).active_modal.is_none(),
                "a restorable delete never confirms"
            );
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).entries.is_empty()),
            "deleted flow should be removed"
        );
        visual.update(|window, cx| {
            assert!(
                view.read(cx).delete_undo.is_some(),
                "delete must arm the Undo banner"
            );
            window.refresh();
            view.update(cx, |v, cx| v.undo_delete_flow(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
            "Undo restores the deleted flow"
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn history_workbench_filters_undo_and_handoff(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::history_restore_many_impl;
        use spanbay_desktop::core::model::{ExecutionHistoryEntry, HistorySource, Request};

        use crate::views::history::state::HistoryDetailTab;
        use crate::views::history::{HistoryHandoff, HistoryView};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-hist-ui".into(), "Hist WS".into())
            .expect("create workspace");

        let seed_req = Request::new(
            "req_hist_seed",
            "ws-hist-ui",
            "List Users",
            "https://api.example.com/users",
        )
        .expect("seed request");
        let entry = ExecutionHistoryEntry::from_success(
            "hist_ui_1",
            &seed_req,
            None,
            200,
            "OK",
            "https://api.example.com/users",
            42,
            "{\"users\":[]}",
            12,
            1,
            "1700000000000",
        )
        .expect("build history entry");
        history_restore_many_impl(rt.state(), vec![entry]).expect("seed history row");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx
            .add_window_view(|window, cx| HistoryView::new(Some("ws-hist-ui".into()), window, cx));
        visual.run_until_parked();

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool|
         -> bool {
            for _ in 0..80 {
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        assert!(
            wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
            "seeded history entry should load"
        );

        // 1. Cycle all 6 detail tabs and verify OpenInRequests + AskAgent handoffs.
        visual.update(|window, cx| {
            let active = view.read(cx).active_entry().cloned().expect("active entry");
            view.update(cx, |v, cx| {
                for tab in HistoryDetailTab::ALL {
                    v.detail_tab = tab;
                    cx.notify();
                }
                v.open_in_requests(&active, cx);
            });
            window.refresh();
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(HistoryHandoff::OpenInRequests(_))
            ));
            view.update(cx, |v, cx| v.ask_agent(&active, cx));
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(HistoryHandoff::AskAgent { .. })
            ));
        });

        // 2. Filter by Mock source (0 hits), reset filter (1 hit), then delete & undo restore!
        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.toggle_source(HistorySource::Mock, cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).entries.is_empty()),
            "filtering by Mock source should yield 0 rows"
        );
        visual.update(|window, cx| {
            view.update(cx, |v, cx| v.reset_filters(window, cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
            "resetting filters should bring row back"
        );

        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.delete_entry("hist_ui_1".into(), cx));
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.entries.is_empty() && v.last_undo.is_some()
            }),
            "deleting entry should arm undo token"
        );
        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.undo_delete(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
            "undo should restore deleted history row"
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn environments_globals_cookies_certs_lifecycle(cx: &mut TestAppContext) {
        use crate::views::environments::EnvironmentsView;
        use crate::views::environments::state::{
            EditableVarRow, EnvDetailTab, EnvModal, EnvResourceTab,
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-env-ui".into(), "Env WS".into())
            .expect("create workspace");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(|window, cx| {
            EnvironmentsView::new(Some("ws-env-ui".into()), window, cx)
        });
        visual.run_until_parked();

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool|
         -> bool {
            for _ in 0..80 {
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // 1. Create two environments; add a plain + secret variable and production guard; verify secret stays redacted.
        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.create_env(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).environments.len() == 1),
            "first environment should be created"
        );
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.env_draft_vars.push(EditableVarRow {
                    id: None,
                    key: "baseUrl".into(),
                    value: Some("https://api.example.com".into()),
                    local_value: None,
                    is_secret: false,
                    has_secret: false,
                    secret_hint: None,
                    enabled: true,
                    note: "primary".into(),
                });
                v.env_draft_vars.push(EditableVarRow {
                    id: None,
                    key: "apiSecret".into(),
                    value: Some("super-secret-value-9999".into()),
                    local_value: None,
                    is_secret: true,
                    has_secret: true,
                    secret_hint: None,
                    enabled: true,
                    note: String::new(),
                });
                v.env_draft_confirm = true;
                v.env_draft_hosts.push("api.example.com".into());
                v.save_env(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                !v.env_dirty
                    && v.environments.first().is_some_and(|e| {
                        e.confirm_before_send
                            && e.variables.iter().any(|var| {
                                var.key == "apiSecret"
                                    && var.is_secret
                                    && var.has_secret
                                    && var.value.is_none()
                            })
                    })
            }),
            "saved secret variable must persist with has_secret=true and value=None (never echoed)"
        );

        // 2. Create second environment, cycle all 4 detail tabs & 4 resource tabs.
        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.create_env(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).environments.len() == 2),
            "second environment should be created"
        );
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                for dt in EnvDetailTab::ALL {
                    v.detail_tab = dt;
                    cx.notify();
                }
            });
            window.refresh();
        });

        // 3. Globals save + Cookies add/delete/undo + Certificates modal render.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.resource_tab = EnvResourceTab::Globals;
                v.globals_draft.push(EditableVarRow {
                    id: None,
                    key: "org".into(),
                    value: Some("spanbay".into()),
                    local_value: None,
                    is_secret: false,
                    has_secret: false,
                    secret_hint: None,
                    enabled: true,
                    note: String::new(),
                });
                v.save_globals(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                !view.read(cx).globals_dirty && view.read(cx).globals_draft.len() == 1
            }),
            "global variable should persist"
        );

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.resource_tab = EnvResourceTab::Cookies;
                v.ck_domain_input
                    .update(cx, |s, cx| s.set_value("api.example.com", window, cx));
                v.ck_name_input
                    .update(cx, |s, cx| s.set_value("sid", window, cx));
                v.ck_value_input
                    .update(cx, |s, cx| s.set_value("abc123", window, cx));
                v.add_cookie_from_modal(true, true, window, cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).cookies.len() == 1),
            "added cookie should appear in workspace cookie jar"
        );

        // 4. Delete environment and restore it via 60s Undo.
        visual.update(|window, cx| {
            let first = view.read(cx).environments[0].clone();
            view.update(cx, |v, cx| {
                v.resource_tab = EnvResourceTab::Certificates;
                v.active_modal = Some(EnvModal::ImportEnv);
                assert!(v.dismiss_modal_if_open(cx));
                v.resource_tab = EnvResourceTab::Environments;
                v.delete_env(first.id, first.name, cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx).environments.len() == 1 && view.read(cx).env_undo.is_some()
            }),
            "deleting environment should arm undo token"
        );
        visual.update(|_w, cx| {
            view.update(cx, |v, cx| v.undo_delete_env(cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).environments.len() == 2),
            "undo should restore deleted environment"
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn usage_workbench_presets_dims_and_calls_filter(cx: &mut TestAppContext) {
        use crate::views::usage::state::{
            BreakdownDim, CallsQuickFilter, ChartMetric, RangePreset, UsageModal, UsageViewTab,
        };
        use crate::views::usage::{UsageHandoff, UsageView};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(UsageView::new);
        visual.run_until_parked();

        // 1. Populate multi-day series data so BarChart paints real bars, axes, and tooltips across
        //    all 5 metrics, then cycle 9 time-range presets and 6 breakdown dimensions.
        visual.update(|window, cx| {
            use spanbay_desktop::core::llm::usage::{UsageDay, UsageRow, UsageSummary, UsageToday};
            use std::collections::BTreeMap;

            let mut cost = BTreeMap::new();
            cost.insert("USD".to_owned(), 32_500_i64);
            let active_row = UsageRow {
                requests: 6,
                ok_requests: 5,
                failed: 1,
                canceled: 0,
                input_tokens: 43_900,
                output_tokens: 777,
                cached_tokens: 36_100,
                cost_micro: cost,
                ..UsageRow::default()
            };
            let days = [
                ("2026-11-18", UsageRow::default()),
                ("2026-11-19", UsageRow::default()),
                ("2026-11-20", UsageRow::default()),
                ("2026-11-21", UsageRow::default()),
                ("2026-11-22", UsageRow::default()),
                ("2026-11-23", UsageRow::default()),
                ("2026-11-24", active_row.clone()),
                ("2026-11-25", UsageRow::default()),
            ];
            let summary = UsageSummary {
                totals: active_row,
                currencies: vec!["USD".to_owned()],
                models_without_price: Vec::new(),
                series: days
                    .into_iter()
                    .map(|(d, u)| UsageDay {
                        day: d.to_owned(),
                        usage: u,
                    })
                    .collect(),
                by_model: Vec::new(),
                groups: Vec::new(),
                top_failure: None,
                today: UsageToday {
                    day: "2026-11-25".to_owned(),
                    usage: UsageRow::default(),
                    top_failure: None,
                },
            };
            view.update(cx, |v, cx| {
                v.summary = Some(summary);
                v.latency_by_day
                    .insert("2026-11-24".to_owned(), (25_800, 6));
                cx.notify();
            });
            for metric in ChartMetric::ALL {
                view.update(cx, |v, cx| {
                    v.chart_metric = metric;
                    cx.notify();
                });
                window.refresh();
            }
            for preset in RangePreset::ALL {
                view.update(cx, |v, cx| {
                    v.range = preset;
                    cx.notify();
                });
                window.refresh();
            }
            for dim in BreakdownDim::ALL {
                view.update(cx, |v, cx| {
                    v.breakdown_dim = dim;
                    cx.notify();
                });
                window.refresh();
            }
        });
        visual.run_until_parked();

        // 2. Switch to Calls tab, cycle quick filters & live search, open/dismiss ClearLogs modal, emit handoff.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.active_tab = UsageViewTab::Calls;
                for qf in CallsQuickFilter::ALL {
                    v.calls_quick = qf;
                    cx.notify();
                }
                v.calls_search_input.update(cx, |i, cx| {
                    i.set_value("is:failed model:deepseek", window, cx);
                });
                v.active_modal = Some(UsageModal::ClearLogs { count: 3 });
                cx.notify();
            });
            window.refresh();
            assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
            assert!(view.read(cx).active_modal.is_none());

            view.update(cx, |v, cx| {
                v.pending_handoff.set(Some(UsageHandoff::OpenGatewayAccess));
                cx.notify();
            });
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(UsageHandoff::OpenGatewayAccess)
            ));
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_workbench_modes_gates_and_modals(cx: &mut TestAppContext) {
        use crate::views::chat::{ChatHandoff, ChatModal, ChatSidebarMode, ChatView};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        visual.update(|window, cx| {
            for mode in [ChatSidebarMode::Time, ChatSidebarMode::Trash] {
                view.update(cx, |v, cx| {
                    v.sidebar_mode = mode;
                    cx.notify();
                });
                window.refresh();
            }

            view.update(cx, |v, cx| {
                v.sidebar_mode = ChatSidebarMode::Time;
                v.plan_mode = true;
                cx.notify();
            });
            window.refresh();

            // Exercise FullAccessConfirm and ChatInstructions modals + Esc.
            for modal in [
                ChatModal::FullAccessConfirm {
                    acknowledged: false,
                },
                ChatModal::ChatInstructions,
            ] {
                view.update(cx, |v, cx| {
                    v.active_modal = Some(modal);
                    cx.notify();
                });
                window.refresh();
                assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
                assert!(view.read(cx).active_modal.is_none());
            }

            // The header board button works only once the chat has a board.
            view.update(cx, |v, cx| {
                v.thread.session_id = "s-wf-1".into();
                v.has_board = false;
                v.open_board_modal(cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(view.read(cx).take_pending_handoff().is_none());
            view.update(cx, |v, cx| {
                v.has_board = true;
                v.open_board_modal(cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(ChatHandoff::OpenBoardModal { session_id, .. }) if session_id == "s-wf-1"
            ));

            // Exercise 2-row header, simplified 6-item metrics footer, and stick-to-bottom toggle.
            view.update(cx, |v, cx| {
                use spanbay_desktop::core::model::agent::{AgentMessage, AgentRole};
                use spanbay_desktop::core::model::hub::{HubPart, HubUsage};
                v.thread.title = "修复网关 429 熔断与退避".into();
                v.thread.context_limit_tokens = Some(128_000);
                let mut msg = AgentMessage {
                    id: "m-assist-stats".into(),
                    session_id: "s-1".into(),
                    run_id: Some("r-wf-1".into()),
                    seq: 2,
                    role: AgentRole::Assistant,
                    parts: vec![HubPart::text("已拆分 429 退避策略。")],
                    attachments: Vec::new(),
                    model: Some("deepseek/deepseek-v4-pro".into()),
                    usage: Some(HubUsage {
                        input_tokens: Some(18_400),
                        output_tokens: Some(1_120),
                        cached_input_tokens: Some(12_000),
                        cache_write_tokens: None,
                        reasoning_tokens: Some(420),
                        ..HubUsage::default()
                    }),
                    partial: false,
                    cost_micro_usd: 18_500,
                    cost_currency: Some("USD".into()),
                    meta: Default::default(),
                    error: None,
                    created_at_ms: 1000,
                };
                msg.meta.ttft_ms = Some(620);
                msg.meta.stream_ms = Some(3_680);
                v.thread.messages.push(msg);
                v.turn_inputs_version += 1;
                cx.notify();
            });
        });

        // The thread is a virtual list: it tails new output, leaving the tail keeps the
        // viewport, and Jump to latest follows again.
        visual.run_until_parked();
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                assert!(v.list_state.item_count() >= 1);
                assert!(v.list_state.is_following_tail());
                v.list_state.set_follow_mode(gpui_kit::FollowMode::Normal);
                cx.notify();
            });
        });
        visual.run_until_parked();
        assert!(!visual.read(|cx| view.read(cx).list_state.is_following_tail()));
        visual.update(|_, cx| view.update(cx, |v, cx| v.jump_to_latest(cx)));
        visual.run_until_parked();
        assert!(visual.read(|cx| view.read(cx).list_state.is_following_tail()));

        rt.shutdown_blocking();
    }

    /// Without any usable model the composer does not send: the draft stays, no chat is created
    /// and the localized hint shows where the composer reports status.
    #[gpui_kit::test]
    fn chat_without_a_usable_model_keeps_the_draft_and_shows_the_hint(cx: &mut TestAppContext) {
        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert!(v.available_models.is_empty());
                v.composer
                    .update(cx, |c, cx| c.set_value("hello", window, cx));
                v.send_message(window, cx);
            });
            window.refresh();
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            let hint = crate::ui::tr(cx).chat().composer_no_model_hint();
            let v = view.read(cx);
            assert_eq!(v.composer.read(cx).value().as_ref(), "hello");
            assert!(v.thread.session_id.is_empty() && !v.is_submitting());
            assert_eq!(
                v.status_msg.as_ref().map(|(_, msg)| msg.as_str()),
                Some(hint)
            );
        });
        assert!(
            spanbay_desktop::core::app::agent_session_list_impl(rt.state(), None, None, None)
                .expect("list chats")
                .sessions
                .is_empty()
        );
        rt.shutdown_blocking();
    }

    /// B2 chat surfaces: structured approval card, cancelled run marker (no error banner), todo
    /// panel with a failed task, search hits, and Esc on the focused approval card denying it.
    #[gpui_kit::test]
    fn chat_approval_preview_cancel_marker_todos_and_search(cx: &mut TestAppContext) {
        use spanbay_desktop::core::model::agent::permissions::OperatorHit;
        use spanbay_desktop::core::model::agent::{
            AgentMessage, AgentRole, AgentRunKind, AgentRunStatus, AgentRunSummary, AgentTodoItem,
            AgentTodoStatus, ApprovalCard, ApprovalScope, LiveApprovalRequest, RiskLevel, RiskTag,
            SessionSearchHit, ToolApprovalPreview, ToolClass,
        };
        use spanbay_desktop::core::model::hub::{HubPart, HubUsage};
        use spanbay_desktop::state::LiveApproval;

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::actions::bind_app_shortcuts(&std::collections::BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        let cmd = "echo 你好\n\nrm -rf build && echo 完成\n";
        let request = LiveApprovalRequest {
            arguments: serde_json::json!({ "command": cmd }).to_string(),
            class: ToolClass::Exec,
            read_only: false,
            destructive: true,
            reason: "deletes files".to_owned(),
            preview: Some(ToolApprovalPreview::Command {
                cmd: cmd.to_owned(),
                cwd: "/tmp/work".to_owned(),
            }),
            risk: RiskLevel::High,
            summary: "Run rm -rf build".to_owned(),
            full_text: None,
            card: Some(Box::new(ApprovalCard {
                risk: RiskLevel::High,
                risk_reason: Some("deletes files".to_owned()),
                tags: vec![RiskTag::ChainedCommand],
                operators: vec![
                    OperatorHit {
                        op: "\\n".to_owned(),
                        start: 7,
                    },
                    OperatorHit {
                        op: "\\n".to_owned(),
                        start: 8,
                    },
                    OperatorHit {
                        op: "&&".to_owned(),
                        start: 22,
                    },
                    OperatorHit {
                        op: "\\n".to_owned(),
                        start: 32,
                    },
                ],
                why: None,
                rule_not_used: Some("cargo test *".to_owned()),
                summary: "Run rm -rf build".to_owned(),
                offered_scopes: vec![ApprovalScope::Once, ApprovalScope::Session],
                rule_label: None,
                scope_disabled_reason: None,
                layer: Some("forced_ask".to_owned()),
                why_code: Some("protected_path".to_owned()),
            })),
            requested_at_ms: 1_000,
        };
        let run = AgentRunSummary {
            run_id: "r-cancel".to_owned(),
            session_id: "s-b2".to_owned(),
            kind: AgentRunKind::Main,
            parent_run_id: None,
            parent_call_id: None,
            status: AgentRunStatus::Cancelled,
            model_label: "deepseek/reasoner".to_owned(),
            target: None,
            iterations: 2,
            usage: HubUsage::default(),
            cost_micro_usd: 0,
            started_at_ms: 1_000,
            finished_at_ms: Some(2_000),
            last_event_ms: Some(2_000),
            last_step: None,
            stop_reason: None,
            error_kind: None,
            error: None,
            last_seq: 0,
            role: None,
            status_detail: None,
            cost_currency: None,
            failure: None,
            cap_inapplicable: None,
        };

        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = "s-b2".to_owned();
                v.thread.messages = vec![AgentMessage {
                    id: "m-u1".to_owned(),
                    session_id: "s-b2".to_owned(),
                    run_id: Some("r-cancel".to_owned()),
                    seq: 1,
                    role: AgentRole::User,
                    parts: vec![HubPart::text("clean the build folder")],
                    attachments: Vec::new(),
                    model: None,
                    usage: None,
                    partial: false,
                    cost_micro_usd: 0,
                    cost_currency: None,
                    meta: Default::default(),
                    error: None,
                    created_at_ms: 1_000,
                }];
                v.thread.active_run = Some(run.clone());
                v.thread.pending_approvals = vec![LiveApproval::new(
                    "r-live".to_owned(),
                    "call-rm".to_owned(),
                    "shell".to_owned(),
                    request.clone(),
                )];
                v.turn_inputs_version += 1;
                v.thread.todos = vec![
                    AgentTodoItem {
                        id: "t1".to_owned(),
                        content: "Find build outputs".to_owned(),
                        status: AgentTodoStatus::Completed,
                    },
                    AgentTodoItem {
                        id: "t2".to_owned(),
                        content: "Delete them".to_owned(),
                        status: AgentTodoStatus::Cancelled,
                    },
                ];
                v.todos_open = true;
                v.search_hits = vec![SessionSearchHit {
                    session_id: "s-b2".to_owned(),
                    message_id: "m-u1".to_owned(),
                    title: "Build cleanup".to_owned(),
                    snippet: "clean the [build] folder".to_owned(),
                    ts_ms: 1_000,
                    updated_at_ms: 1_000,
                    in_tool_output: false,
                }];
                cx.notify();
            });
        });
        visual.run_until_parked();

        // A cancelled run ends with a marker row and never with an error banner: the user
        // message plus the marker.
        visual.read(|cx| {
            let v = view.read(cx);
            assert!(v.thread.last_error.is_none());
            assert!(v.list_state.item_count() >= 2);
        });

        // Esc on the focused first approval card denies it without a reason and hands focus back
        // to the composer; the card stays until the core reports the resolution.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                window.focus(&v.approval_focus, cx);
            });
        });
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(!view.read(cx).approval_focus.is_focused(window));
        });

        rt.shutdown_blocking();
    }

    /// Prototype interaction contracts: scope modal radio + save, approval result line,
    /// viewer actual-size toggle, Esc on plan card = keep planning, digit keys on question gate.
    #[gpui_kit::test]
    fn chat_prototype_interactions_scope_viewer_and_gate_keys(cx: &mut TestAppContext) {
        use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::approvals::RuleContext;
        use spanbay_desktop::core::model::agent::{
            AgentSessionInput, ApprovalCard, ApprovalDecision, ApprovalScope, HumanGateBody,
            HumanGateDto, HumanGateKind, LiveApprovalRequest, QuestionOption, RiskLevel, ToolClass,
        };
        use spanbay_desktop::state::LiveApproval;

        use crate::views::chat::{ChatModal, ChatView, ImageViewerSource};
        use gpui_kit::Focusable as _;
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::actions::bind_app_shortcuts(&std::collections::BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        // 1. Scope modal: radio ignores unoffered scope, selects offered scope, confirm records
        //    the approval result banner and closes the modal.
        let appr = LiveApproval::new(
            "r-scope".to_owned(),
            "call-scope".to_owned(),
            "shell".to_owned(),
            LiveApprovalRequest {
                arguments: r#"{"command":"cargo test"}"#.to_owned(),
                class: ToolClass::Exec,
                read_only: false,
                destructive: false,
                reason: "mode".to_owned(),
                preview: None,
                risk: RiskLevel::Medium,
                summary: "Run cargo test".to_owned(),
                full_text: None,
                card: Some(Box::new(ApprovalCard {
                    risk: RiskLevel::Medium,
                    risk_reason: None,
                    tags: Vec::new(),
                    operators: Vec::new(),
                    why: None,
                    rule_not_used: None,
                    summary: "Run cargo test".to_owned(),
                    offered_scopes: vec![ApprovalScope::Once, ApprovalScope::Session],
                    rule_label: Some("cargo test *".to_owned()),
                    scope_disabled_reason: Some("folder rule unavailable".to_owned()),
                    layer: Some("mode_default".to_owned()),
                    why_code: None,
                })),
                requested_at_ms: 1_000,
            },
        );
        // 1a. P1-10a: The ScopeApproval modal opened from the focused approval card takes focus
        //     (design §7), so Esc reaches the modal (AppShell's CloseOverlay closes it) and never
        //     the card underneath: the approval is not denied.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.pending_approvals = vec![appr.clone()];
                v.active_modal = Some(ChatModal::ScopeApproval {
                    appr: Box::new(appr.clone()),
                    selected: ApprovalScope::Once,
                });
                window.focus(&v.approval_focus, cx);
                cx.notify();
            });
            window.refresh();
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(
                !view.read(cx).approval_focus.is_focused(window),
                "the open modal owns focus, not the approval card"
            );
        });
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert!(
                v.last_approval_notice.is_none(),
                "Esc with modal open must not deny the underlying approval card"
            );
            assert_eq!(v.thread.pending_approvals.len(), 1);
        });
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.dismiss_modal_if_open(cx);
            });
        });

        // Register a live approval ticket in the core so `agent_approval_answer_impl` returns
        // `Ok(true)` (P1-10: `last_approval_notice` is only recorded on an accepted answer).
        let scope_session =
            agent_session_create_impl(rt.state(), AgentSessionInput::default()).expect("session");
        let _scope_ticket = rt
            .state()
            .agent
            .approvals
            .register(
                PendingApprovalSummary {
                    run_id: "r-scope".to_owned(),
                    session_id: scope_session.id.clone(),
                    call_id: "call-scope".to_owned(),
                    tool: "shell".to_owned(),
                    reason: "mode".to_owned(),
                    preview: None,
                    requested_ms: 1_000,
                    risk: "medium".to_owned(),
                    summary: "Run cargo test".to_owned(),
                    full_text: None,
                    card: appr.request.card.as_deref().cloned(),
                },
                RuleContext {
                    session_id: scope_session.id.clone(),
                    workspace_dir: None,
                    tool: "shell".to_owned(),
                    pattern: Some("cargo test *".to_owned()),
                    offered: vec![ApprovalScope::Once, ApprovalScope::Session],
                },
            )
            .expect("approval ticket");
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = scope_session.id.clone();
                v.active_modal = Some(ChatModal::ScopeApproval {
                    appr: Box::new(appr.clone()),
                    selected: ApprovalScope::Once,
                });
                cx.notify();
            });
            window.refresh();
            view.update(cx, |v, cx| {
                // Unoffered scope must stay rejected.
                v.select_scope_approval(ApprovalScope::WorkspacePattern, cx);
                assert!(matches!(
                    v.active_modal,
                    Some(ChatModal::ScopeApproval {
                        selected: ApprovalScope::Once,
                        ..
                    })
                ));
                // Offered scope updates selection; Save & allow submits and leaves result line.
                v.select_scope_approval(ApprovalScope::Session, cx);
                assert!(matches!(
                    v.active_modal,
                    Some(ChatModal::ScopeApproval {
                        selected: ApprovalScope::Session,
                        ..
                    })
                ));
                v.confirm_scope_approval(cx);
            });
            window.refresh();
        });
        for _ in 0..50 {
            visual.run_until_parked();
            if visual.read(|cx| view.read(cx).last_approval_notice.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.read(|cx| {
            let v = view.read(cx);
            assert!(v.active_modal.is_none());
            let notice = v
                .last_approval_notice
                .as_ref()
                .expect("approval result banner should be recorded");
            assert_eq!(notice.call_id, "call-scope");
            assert_eq!(notice.decision, ApprovalDecision::Allow);
            assert_eq!(notice.scope, ApprovalScope::Session);
        });
        // 2. Image viewer actual-size toggle renders cleanly in both Fit and Actual modes.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.active_modal = Some(ChatModal::ImageViewer {
                    key: "img-test".to_owned(),
                    title: "shot.png".to_owned(),
                    meta: "1440×900 · 179 KB".to_owned(),
                    dims: Some((1440, 900)),
                    actual: false,
                    source: Some(ImageViewerSource::Attachment("att-1".to_owned())),
                });
                cx.notify();
            });
            window.refresh();
            view.update(cx, |v, cx| v.set_image_viewer_actual(true, cx));
            assert!(matches!(
                view.read(cx).active_modal,
                Some(ChatModal::ImageViewer { actual: true, .. })
            ));
            window.refresh();
            view.update(cx, |v, cx| v.set_image_viewer_actual(false, cx));
            assert!(matches!(
                view.read(cx).active_modal,
                Some(ChatModal::ImageViewer { actual: false, .. })
            ));
            view.update(cx, |v, cx| {
                v.active_modal = None;
                cx.notify();
            });
        });

        // 3. Esc on focused plan gate triggers Keep planning (sets plan_revising + focuses composer).
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.open_gates = vec![(
                    "r-plan".to_owned(),
                    HumanGateDto {
                        id: "g-plan-1".to_owned(),
                        run_id: "r-plan".to_owned(),
                        call_id: "c-plan-1".to_owned(),
                        kind: HumanGateKind::Plan,
                        created_at_ms: 1_000,
                        body: HumanGateBody::Plan {
                            markdown: "## Plan\n1. Fix router".to_owned(),
                            title: Some("Fix 429 backoff".to_owned()),
                            steps: 1,
                            board: None,
                        },
                    },
                )];
                cx.notify();
            });
            window.refresh();
            view.update(cx, |v, cx| window.focus(&v.gate_focus, cx));
        });
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|window, cx| {
            let v = view.read(cx);
            assert!(v.plan_revising, "Esc on plan card must enter Keep planning");
            assert!(!v.gate_focus.is_focused(window));
        });

        // 4. Number keys on focused question gate toggle options (1..=N; out-of-range ignored).
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.plan_revising = false;
                v.thread.open_gates = vec![(
                    "r-q".to_owned(),
                    HumanGateDto {
                        id: "g-q-1".to_owned(),
                        run_id: "r-q".to_owned(),
                        call_id: "c-q-1".to_owned(),
                        kind: HumanGateKind::Question,
                        created_at_ms: 1_000,
                        body: HumanGateBody::Question {
                            question: "Switch to fallback?".to_owned(),
                            options: vec![
                                QuestionOption {
                                    label: "Switch".to_owned(),
                                    detail: None,
                                },
                                QuestionOption {
                                    label: "Retry only".to_owned(),
                                    detail: None,
                                },
                            ],
                            multi: false,
                            board: None,
                        },
                    },
                )];
                cx.notify();
            });
            window.refresh();
            view.update(cx, |v, cx| window.focus(&v.gate_focus, cx));
        });
        visual.simulate_keystrokes("2");
        visual.run_until_parked();
        visual.read(|cx| {
            assert_eq!(
                view.read(cx).question_draft_choices.get("c-q-1"),
                Some(&vec![2])
            );
        });
        visual.simulate_keystrokes("9");
        visual.run_until_parked();
        visual.read(|cx| {
            assert_eq!(
                view.read(cx).question_draft_choices.get("c-q-1"),
                Some(&vec![2]),
                "out-of-range digit must not alter choices"
            );
        });
        // Pressing the selected single-choice digit again deselects it; pressing it again reselects.
        visual.simulate_keystrokes("2");
        visual.run_until_parked();
        visual.read(|cx| {
            assert_eq!(
                view.read(cx).question_draft_choices.get("c-q-1"),
                Some(&Vec::<u8>::new()),
                "clicking/pressing active single-choice option must deselect it"
            );
        });
        visual.simulate_keystrokes("2");
        visual.run_until_parked();
        // 4b. Esc inside the question's "Other" input leaves the field and focuses `gate_focus`
        //     without skipping the question; a second Esc on the card skips the question.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.question_other_input
                    .update(cx, |inp, cx| inp.focus(window, cx));
                assert!(
                    v.question_other_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                );
            });
        });
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        visual.update(|window, cx| {
            let v = view.read(cx);
            assert!(
                !v.question_other_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window),
                "Esc inside question other input must leave the field"
            );
            assert!(
                v.gate_focus.is_focused(window),
                "Esc inside question other input must return focus to the gate card"
            );
            assert_eq!(
                v.thread.open_gates.len(),
                1,
                "Esc inside question other input must not skip the question"
            );
        });

        // 5. Search scroll (3a): a hit pointing at a Tool message maps to the nearest preceding
        //    rendered message, and a missing target id still clears `pending_scroll_message_id`.
        visual.update(|window, cx| {
            use spanbay_desktop::core::model::agent::{AgentMessage, AgentRole};
            use spanbay_desktop::core::model::hub::HubPart;
            view.update(cx, |v, cx| {
                v.thread.open_gates.clear();
                v.thread.messages = vec![
                    AgentMessage {
                        id: "m-u-hit".to_owned(),
                        session_id: "s-hit".to_owned(),
                        run_id: None,
                        seq: 1,
                        role: AgentRole::User,
                        parts: vec![HubPart::text("check logs")],
                        attachments: Vec::new(),
                        model: None,
                        usage: None,
                        partial: false,
                        cost_micro_usd: 0,
                        cost_currency: None,
                        meta: Default::default(),
                        error: None,
                        created_at_ms: 1,
                    },
                    AgentMessage {
                        id: "m-a-hit".to_owned(),
                        session_id: "s-hit".to_owned(),
                        run_id: None,
                        seq: 2,
                        role: AgentRole::Assistant,
                        parts: vec![HubPart::ToolCall {
                            id: "call-1".to_owned(),
                            name: "grep".to_owned(),
                            arguments: r#"{"pattern":"429"}"#.to_owned(),
                            signature: None,
                            origin: None,
                        }],
                        attachments: Vec::new(),
                        model: None,
                        usage: None,
                        partial: false,
                        cost_micro_usd: 0,
                        cost_currency: None,
                        meta: Default::default(),
                        error: None,
                        created_at_ms: 2,
                    },
                    AgentMessage {
                        id: "m-tool-hit".to_owned(),
                        session_id: "s-hit".to_owned(),
                        run_id: None,
                        seq: 3,
                        role: AgentRole::Tool,
                        parts: vec![HubPart::ToolResult {
                            call_id: "call-1".to_owned(),
                            name: Some("grep".to_owned()),
                            content: vec![HubPart::text("retry-after: 2")],
                            is_error: false,
                        }],
                        attachments: Vec::new(),
                        model: None,
                        usage: None,
                        partial: false,
                        cost_micro_usd: 0,
                        cost_currency: None,
                        meta: Default::default(),
                        error: None,
                        created_at_ms: 3,
                    },
                ];
                // Pad with enough later turns so `m-tool-hit` sits above the viewport bottom
                // and jumping to it genuinely pauses tail-following.
                for seq in 4..=30 {
                    v.thread.messages.push(AgentMessage {
                        id: format!("m-pad-{seq}"),
                        session_id: "s-hit".to_owned(),
                        run_id: None,
                        seq,
                        role: AgentRole::User,
                        parts: vec![HubPart::text(format!("follow-up message {seq}"))],
                        attachments: Vec::new(),
                        model: None,
                        usage: None,
                        partial: false,
                        cost_micro_usd: 0,
                        cost_currency: None,
                        meta: Default::default(),
                        error: None,
                        created_at_ms: seq,
                    });
                }
                v.turn_inputs_version += 1;
                v.list_state.set_follow_mode(gpui_kit::FollowMode::Tail);
                v.pending_scroll_message_id = Some("m-tool-hit".to_owned());
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(view.read(cx).pending_scroll_message_id.is_none());
            assert!(
                !view.read(cx).list_state.is_following_tail(),
                "scrolling to a tool-message hit must switch out of tail-follow and reveal its parent assistant row"
            );

            // Missing target id must still clear `pending_scroll_message_id`.
            view.update(cx, |v, cx| {
                v.pending_scroll_message_id = Some("m-nonexistent".to_owned());
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(view.read(cx).pending_scroll_message_id.is_none());
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn providers_gateway_bench_and_handoff(cx: &mut TestAppContext) {
        use crate::views::gateway::{GatewayHandoff, GatewayTab, GatewayView};
        use crate::views::providers::{LeftSelection, ProvidersHandoff, ProvidersView};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, true, &settings.appearance, cx);
        });

        // A. Dedicated Local Gateway cockpit (6 tabs incl. Client setup and Traffic, handoffs).
        let (gw_view, gw_visual) = cx.add_window_view(GatewayView::new);
        gw_visual.run_until_parked();

        gw_visual.update(|window, cx| {
            for tab in [
                GatewayTab::Overview,
                GatewayTab::Setup,
                GatewayTab::Clients,
                GatewayTab::Rules,
                GatewayTab::Traffic,
                GatewayTab::Access,
            ] {
                gw_view.update(cx, |v, cx| v.set_tab(tab, cx));
                window.refresh();
            }

            // The token created on the setup tab is shown only while that tab is open.
            gw_view.update(cx, |v, cx| {
                v.set_tab(GatewayTab::Setup, cx);
                v.setup.revealed = Some(("cl_setup".to_owned(), "pd_cc_token".to_owned()));
            });
            window.refresh();
            gw_view.update(cx, |v, cx| v.set_tab(GatewayTab::Clients, cx));
            assert!(gw_view.read(cx).setup.revealed.is_none());

            gw_view.update(cx, |v, cx| {
                v.confirm_lan_open = true;
                cx.notify();
            });
            assert!(gw_view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
            assert!(!gw_view.read(cx).confirm_lan_open);

            gw_view.update(cx, |v, cx| {
                v.pending_handoff
                    .set(Some(GatewayHandoff::OpenUsageGateway));
                cx.notify();
            });
            assert!(matches!(
                gw_view.read(cx).take_pending_handoff(),
                Some(GatewayHandoff::OpenUsageGateway)
            ));
        });

        // B. Focused Providers view (empty onboarding hero, Model Test Bench, modal dismissal, handoff).
        let (view, visual) = cx.add_window_view(ProvidersView::new);
        visual.run_until_parked();

        visual.update(|window, cx| {
            assert_eq!(view.read(cx).selection, LeftSelection::Empty);
            window.refresh();

            view.update(cx, |v, cx| {
                v.open_bench(None, Vec::new(), window, cx);
            });
            assert_eq!(view.read(cx).selection, LeftSelection::Bench);
            assert!(view.read(cx).bench_view.is_some());
            window.refresh();

            view.update(cx, |v, cx| {
                v.adding_key_open = true;
                cx.notify();
            });
            assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
            assert!(!view.read(cx).adding_key_open);

            view.update(cx, |v, cx| {
                v.pending_handoff
                    .set(Some(ProvidersHandoff::OpenUsageProvider(None)));
                cx.notify();
            });
            assert!(matches!(
                view.read(cx).take_pending_handoff(),
                Some(ProvidersHandoff::OpenUsageProvider(None))
            ));
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn shell_palette_dynamic_entities_handoffs_and_utility_tabs(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{
            SaveRequestInput, flow_save_impl, mock_server_save_impl, request_save_impl,
        };
        use spanbay_desktop::core::app::{flow_new, mock_server_new};
        use spanbay_desktop::core::model::ai_request::RequestMode;
        use spanbay_desktop::core::model::{
            AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody,
        };
        use spanbay_desktop::state::{EnvironmentResourceTarget, PaletteAction, ToastKind};

        use crate::views::utility::import_export::IoTab;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-shell-e2e".into(), "Shell E2E WS".into())
            .expect("create workspace");

        let saved_req = request_save_impl(
            rt.state(),
            SaveRequestInput {
                id: "req-pal-1".into(),
                workspace_id: "ws-shell-e2e".into(),
                collection_id: None,
                folder_id: None,
                name: "Get Invoice".into(),
                protocol: ProtocolKind::HttpRest,
                method: HttpMethod::Get,
                url: "https://api.example.com/invoices".into(),
                query_params: Vec::new(),
                path_variables: Vec::new(),
                headers: Vec::new(),
                auth: AuthConfig::None,
                body: RequestBody::None,
                network_options: NetworkOptions::default(),
                assertions: Vec::new(),
                description: String::new(),
                pre_request_script: String::new(),
                test_script: String::new(),
                position: 0,
                mode: RequestMode::Http,
                ai: None,
                examples: None,
            },
        )
        .expect("seed request");
        let mock_srv = mock_server_save_impl(
            rt.state(),
            mock_server_new(rt.state(), "ws-shell-e2e").expect("new mock"),
        )
        .expect("seed mock");
        let flow = flow_save_impl(
            rt.state(),
            flow_new(rt.state(), "ws-shell-e2e").expect("new flow"),
        )
        .expect("seed flow");

        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            use gpui_kit::AppContext as _;
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            crate::ui::Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        visual.update(|window, cx| {
            // 1. Verify dynamic Command Palette indexing & keyboard selection navigation.
            shell.update(cx, |s, cx| {
                s.switch_workspace("ws-shell-e2e".into(), cx);
                let dyn_items = s.collect_palette_dynamic_items(cx);
                assert!(
                    dyn_items
                        .requests
                        .iter()
                        .any(|(id, _, _)| id == saved_req.id.as_str())
                );
                assert!(dyn_items.mocks.iter().any(|(id, _, _)| id == &mock_srv.id));
                assert!(dyn_items.flows.iter().any(|(id, _)| id == &flow.id));
                s.toggle_palette(window, cx);
            });
            assert!(shell.read(cx).state.palette_open);
            let pal = shell.read(cx).palette_view.clone();
            pal.update(cx, |p, cx| {
                p.move_selection(1, cx);
                p.move_selection(-1, cx);
                p.trigger_selected(cx);
            });
        });
        // Flush observer notification -> AppShell::render() to consume palette action & close overlay.
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(!shell.read(cx).state.palette_open);

            // 2. Execute dynamic entity & wizard palette actions cleanly.
            for (id, action, expected_mod) in [
                (
                    "req:1",
                    PaletteAction::OpenRequestById(saved_req.id.as_str().to_owned()),
                    NavModule::Requests,
                ),
                (
                    "mock:1",
                    PaletteAction::OpenMockServer(mock_srv.id.clone()),
                    NavModule::Mock,
                ),
                (
                    "flow:1",
                    PaletteAction::OpenFlow(flow.id.clone()),
                    NavModule::Flows,
                ),
                ("wiz:gw", PaletteAction::OpenGateway, NavModule::Gateway),
                (
                    "deep:cookies",
                    PaletteAction::OpenEnvironmentResource(EnvironmentResourceTarget::Cookies),
                    NavModule::Environments,
                ),
                (
                    "deep:certificates",
                    PaletteAction::OpenEnvironmentResource(EnvironmentResourceTarget::Certificates),
                    NavModule::Environments,
                ),
                (
                    "deep:runner",
                    PaletteAction::OpenCollectionRunner,
                    NavModule::Requests,
                ),
            ] {
                shell.update(cx, |s, cx| {
                    s.execute_palette_action(id.into(), action, window, cx);
                });
                assert_eq!(shell.read(cx).state.active_module, expected_mod);
                window.refresh();
            }

            // 3. Exercise unified Import/Export modal (3 tabs + cURL draft handoff).
            shell.update(cx, |s, cx| {
                s.navigate(NavModule::Gateway, cx);
                s.open_utility(UtilityDialog::ImportExport, window, cx);
            });
            let io_modal = shell.read(cx).import_export_view.clone();
            for tab in [IoTab::Import, IoTab::SanitizedExport, IoTab::SecretsExport] {
                io_modal.update(cx, |u, cx| {
                    u.io_tab = tab;
                    cx.notify();
                });
                window.refresh();
            }
            io_modal.update(cx, |u, cx| {
                u.io_tab = IoTab::Import;
                u.io_format = "curl".into();
                u.payload_input.update(cx, |t, cx| {
                    t.set_value(
                        "curl -X POST https://httpbin.org/post -H 'X-Test: 1' -d '{\"ok\":true}'",
                        window,
                        cx,
                    );
                });
                u.run_io_import(cx);
            });
        });
        // Flush observer notification -> AppShell::render() to consume cURL draft handoff & close modal.
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(shell.read(cx).state.active_module, NavModule::Requests);
            assert!(shell.read(cx).state.active_utility.is_none());

            // 4. Push auto-dismissing toast & verify sidebar collapse/expand rendering.
            let toasts_before = shell.read(cx).state.toasts.len();
            assert_eq!(toasts_before, 1, "cURL draft handoff should push one toast");
            shell.update(cx, |s, cx| {
                s.push_toast_auto(ToastKind::Success, "Saved", None, cx);
                s.toggle_sidebar(cx);
            });
            assert_eq!(shell.read(cx).state.toasts.len(), toasts_before + 1);
            window.refresh();
            shell.update(cx, |s, cx| s.toggle_sidebar(cx));
            window.refresh();

            // 5. Regression guard: both normal and danger popover menu items must construct
            //    without triggering GPUI's `hover style already set` panic.
            let _normal = crate::ui::menu_item(
                "reg-menu-normal",
                crate::ui::UiIcon::Pencil,
                "Rename",
                false,
                cx,
                |_, _, _| {},
            );
            let _danger = crate::ui::menu_item(
                "reg-menu-danger",
                crate::ui::UiIcon::Trash,
                "Delete",
                true,
                cx,
                |_, _, _| {},
            );

            // 6. Exercise global outbound proxy mode switching from the unified top titlebar.
            shell.update(cx, |s, cx| {
                s.set_global_proxy_url("direct".to_owned(), cx);
            });
            window.refresh();
            shell.update(cx, |s, cx| {
                s.set_global_proxy_url(String::new(), cx);
            });
            window.refresh();
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn catalog_two_tabs_and_provider_pricing_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{llm_model_save_impl, llm_provider_save_impl};
        use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol, ProviderEndpoint};
        use spanbay_desktop::core::llm::{
            providers::Provider,
            records::{ModelSource, ProviderModel},
        };
        use spanbay_desktop::state::models_settings::{ModelsScope, UnlistedPriceFilter};

        use crate::views::providers::{ProviderTab, ProvidersView};
        use crate::views::settings::catalog::CatalogSettingsView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        // Fresh databases start with an empty model catalog (no bundled snapshot); simulate a
        // completed models.dev sync so catalog matching and provider pricing basis can be tested.
        {
            use spanbay_desktop::core::app::llm_model_catalog_status_impl;
            use spanbay_desktop::core::llm::catalog;
            use spanbay_desktop::core::model::model_catalog::ModelRecord;

            let initial = llm_model_catalog_status_impl(rt.state()).expect("initial status");
            assert_eq!(
                (initial.entry_count, initial.last_success_ms),
                (0, None),
                "fresh catalog must start empty without a bundled snapshot"
            );
            let synced_rows = vec![ModelRecord {
                family: "openai".to_owned(),
                family_name: "OpenAI".to_owned(),
                model_id: "gpt-4o".to_owned(),
                name: "GPT-4o".to_owned(),
                currency: "USD".to_owned(),
                context_tokens: Some(128_000),
                max_output_tokens: Some(16_384),
                input_per_mtok: Some(2.5),
                output_per_mtok: Some(10.0),
                synced_at_ms: 1_700_000_000_000,
                ..ModelRecord::default()
            }];
            rt.state()
                .db()
                .write(|tx| catalog::apply_sync(tx, &synced_rows, 1_700_000_000_000, 12))
                .expect("seed synced catalog rows");
        }

        let cloud = llm_provider_save_impl(
            rt.state(),
            Provider {
                name: "MyRelay".to_owned(),
                category: "custom".to_owned(),
                base_url: "https://relay.example.com".to_owned(),
                auth: AuthStyle::Bearer,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".to_owned(),
                    auth: None,
                    url_mode: Default::default(),
                    enabled: true,
                }],
                ..Provider::default()
            },
        )
        .expect("seed cloud provider");
        let local = llm_provider_save_impl(
            rt.state(),
            Provider {
                name: "Local Ollama".to_owned(),
                category: "local".to_owned(),
                base_url: "http://127.0.0.1:11434".to_owned(),
                auth: AuthStyle::None,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".to_owned(),
                    auth: None,
                    url_mode: Default::default(),
                    enabled: true,
                }],
                ..Provider::default()
            },
        )
        .expect("seed local provider");

        for (pid, mid) in [
            (&cloud.id, "gpt-4o"),
            (&cloud.id, "custom/unlisted-alpha"),
            (&cloud.id, "custom/unlisted-beta"),
            (&local.id, "local-free-model"),
        ] {
            llm_model_save_impl(
                rt.state(),
                ProviderModel {
                    provider_id: pid.clone(),
                    model_id: mid.to_owned(),
                    source: ModelSource::Manual,
                    enabled: true,
                    ..ProviderModel::default()
                },
            )
            .expect("seed model");
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        fn wait_for(
            visual: &mut gpui_kit::VisualTestContext,
            pred: impl Fn(&gpui_kit::App) -> bool,
        ) -> bool {
            for _ in 0..200 {
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        }

        // 1. Settings › Models & Pricing: scope filters, live refresh, and detail routes.
        let (cat_view, cat_visual) = cx.add_window_view(CatalogSettingsView::new);
        assert!(
            wait_for(cat_visual, |cx| {
                let v = cat_view.read(cx);
                v.page.is_some() && v.state.unlisted_cache.total_count() == 2
            }),
            "catalog page and 2 paid unlisted models (excluding local free) must load"
        );

        cat_visual.update(|window, cx| {
            cat_view.update(cx, |v, cx| {
                v.select_scope(ModelsScope::NeedsPricing, window, cx)
            });
            window.refresh();
            assert_eq!(cat_view.read(cx).state.scope, ModelsScope::NeedsPricing);
            cat_view.update(cx, |v, cx| {
                v.state
                    .unlisted_cache
                    .set_price_filter(UnlistedPriceFilter::Unpriced);
                v.state.unlisted_cache.set_query("alpha");
                cx.notify();
            });
            window.refresh();
            assert_eq!(cat_view.read(cx).state.unlisted_cache.filtered_len(), 1);
            cat_view.update(cx, |v, cx| v.clear_all_filters(window, cx));
            window.refresh();
            assert!(!cat_view.read(cx).state.unlisted_cache.has_active_filters());
            cat_view.update(cx, |v, cx| v.select_scope(ModelsScope::InUse, window, cx));
            window.refresh();
        });

        // Cross-view live event sync: saving pricing emits CatalogChanged and refreshes the page.
        {
            use spanbay_desktop::core::app::llm_model_pricing_save_impl;
            use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

            let mut direct = ModelPricing::dynamic(&cloud.id, "custom/unlisted-alpha");
            direct.mode = PricingMode::Custom;
            direct.input_per_mtok = Some(1.25);
            direct.output_per_mtok = Some(3.75);
            llm_model_pricing_save_impl(rt.state(), direct).expect("save direct unlisted price");
        }
        assert!(
            wait_for(cat_visual, |cx| {
                cat_view
                    .read(cx)
                    .state
                    .unlisted_cache
                    .find(&cloud.id, "custom/unlisted-alpha")
                    .is_some_and(|u| u.effective.is_some())
            }),
            "CatalogSettingsView must live-refresh on LlmEvent::CatalogChanged"
        );

        // 1b. Detail route: global default pricing and per-provider overrides are independent.
        {
            use spanbay_desktop::core::app::{
                llm_model_price_detail_impl, llm_model_pricing_save_impl,
            };
            use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

            let mut global_p = ModelPricing::dynamic("", "gpt-4o");
            global_p.mode = PricingMode::Custom;
            global_p.input_per_mtok = Some(4.0);
            global_p.output_per_mtok = Some(12.0);
            llm_model_pricing_save_impl(rt.state(), global_p).expect("save global gpt-4o");
            let mut prov_p = ModelPricing::dynamic(&cloud.id, "gpt-4o");
            prov_p.mode = PricingMode::Custom;
            prov_p.input_per_mtok = Some(9.0);
            prov_p.output_per_mtok = Some(27.0);
            llm_model_pricing_save_impl(rt.state(), prov_p).expect("save provider gpt-4o");

            assert!(
                wait_for(cat_visual, |cx| {
                    cat_view.read(cx).page.as_ref().is_some_and(|p| {
                        p.rows.iter().any(|r| {
                            r.model_id == "gpt-4o" && r.pricing.input_per_mtok == Some(4.0)
                        })
                    })
                }),
                "list row must show the global default price"
            );
            let gpt_row = cat_visual.update(|_, cx| {
                cat_view
                    .read(cx)
                    .page
                    .as_ref()
                    .expect("catalog page")
                    .rows
                    .iter()
                    .find(|r| r.model_id == "gpt-4o")
                    .cloned()
                    .expect("gpt-4o row")
            });
            cat_visual.update(|window, cx| {
                cat_view.update(cx, |v, cx| {
                    v.open_catalog_model_detail(&gpt_row, window, cx)
                });
                window.refresh();
            });
            assert!(
                wait_for(cat_visual, |cx| {
                    cat_view
                        .read(cx)
                        .detail
                        .as_ref()
                        .is_some_and(|d| d.global.is_some())
                }),
                "catalog detail must load the global pricing row"
            );
            cat_visual.update(|_, cx| {
                assert_eq!(
                    cat_view.read(cx).inp_price_in.read(cx).value().as_ref(),
                    "4"
                );
            });
            cat_visual.update(|_, cx| cat_view.update(cx, |v, cx| v.restore_default_pricing(cx)));
            assert!(
                wait_for(cat_visual, |cx| {
                    cat_view
                        .read(cx)
                        .detail
                        .as_ref()
                        .is_some_and(|d| d.global.is_none())
                }),
                "restore default pricing must remove only the global row"
            );
            let detail_after = rt
                .tokio_handle()
                .block_on(llm_model_price_detail_impl(
                    rt.state(),
                    gpt_row.model_key.clone(),
                ))
                .expect("detail after reset");
            assert!(
                detail_after
                    .providers
                    .iter()
                    .find(|p| p.provider_id == cloud.id)
                    .is_some_and(|p| p.pricing.is_some()),
                "provider override must survive a global default reset"
            );
            cat_visual.update(|window, cx| {
                cat_view.update(cx, |v, cx| {
                    v.confirm_delete_user_model = true;
                    cx.notify();
                });
                window.refresh();
                assert!(
                    cat_view.update(cx, |v, cx| v.dismiss_modal_or_route(cx)),
                    "first Esc/Back must close delete confirm modal"
                );
                assert!(!cat_view.read(cx).confirm_delete_user_model);
                assert!(
                    cat_view.read(cx).is_sub_route(),
                    "closing delete confirm modal must keep the detail route open"
                );
                cat_view.update(cx, |v, cx| {
                    v.open_provider_override_editor(cloud.id.clone(), "gpt-4o".into(), window, cx);
                });
                assert_eq!(
                    cat_view.read(cx).editing_provider_override,
                    Some((cloud.id.clone(), "gpt-4o".into())),
                    "provider override editor must be keyed by (provider_id, model_id)"
                );
                cat_view.update(cx, |v, cx| {
                    v.open_new_custom(window, cx);
                    v.pricing_draft.mode =
                        spanbay_desktop::core::model::model_catalog::PricingMode::Custom;
                    v.inp_family
                        .update(cx, |s, cx| s.set_value("custom-co", window, cx));
                    v.inp_model_id
                        .update(cx, |s, cx| s.set_value("custom-pro-1", window, cx));
                    v.inp_name
                        .update(cx, |s, cx| s.set_value("Custom Pro 1", window, cx));
                    v.inp_price_in
                        .update(cx, |s, cx| s.set_value("1.25", window, cx));
                    v.inp_price_out
                        .update(cx, |s, cx| s.set_value("5.5", window, cx));
                    v.save_new_custom(cx);
                });
            });
            assert!(
                wait_for(cat_visual, |cx| {
                    cat_view
                        .read(cx)
                        .detail
                        .as_ref()
                        .and_then(|d| d.row.as_ref())
                        .is_some_and(|r| r.model_id == "custom-pro-1")
                }),
                "new custom model must navigate to its detail route"
            );
            cat_visual.update(|window, cx| {
                window.refresh();
                let v = cat_view.read(cx);
                assert_eq!(
                    v.pricing_draft.mode,
                    spanbay_desktop::core::model::model_catalog::PricingMode::Custom
                );
                assert_eq!(v.inp_price_in.read(cx).value().as_ref(), "1.25");
                assert_eq!(v.inp_price_out.read(cx).value().as_ref(), "5.5");
                cat_view.update(cx, |v, cx| {
                    v.inp_name
                        .update(cx, |s, cx| s.set_value("Custom Pro 1 Renamed", window, cx));
                    v.save_custom_specs(cx);
                });
            });
            assert!(
                wait_for(cat_visual, |cx| {
                    cat_view
                        .read(cx)
                        .detail
                        .as_ref()
                        .and_then(|d| d.row.as_ref())
                        .is_some_and(|r| {
                            r.name == "Custom Pro 1 Renamed"
                                && r.input_per_mtok == Some(1.25)
                                && r.output_per_mtok == Some(5.5)
                        })
                }),
                "saving custom model specs must preserve its custom token rates"
            );
            cat_visual.update(|_, cx| cat_view.update(cx, |v, cx| v.delete_user_model(cx)));
            assert!(
                wait_for(cat_visual, |cx| !cat_view.read(cx).is_sub_route()),
                "deleting custom model must return to list route"
            );
        }

        // 2. Providers › Config & Models: catalog pricing basis + relay multiplier persistence.
        let (prov_view, prov_visual) = cx.add_window_view(ProvidersView::new);
        assert!(
            wait_for(prov_visual, |cx| {
                let v = prov_view.read(cx);
                v.providers.len() == 2
                    && !v.catalog_families.is_empty()
                    && v.pricing_of(&cloud.id).is_some()
            }),
            "providers view must load providers, catalog families, and provider pricing"
        );

        let sample_family =
            prov_visual.update(|_window, cx| prov_view.read(cx).catalog_families[0].id.clone());

        prov_visual.update(|window, cx| {
            prov_view.update(cx, |v, cx| {
                v.select_provider(cloud.id.clone(), window, cx);
                v.provider_tab = ProviderTab::Models;
                cx.notify();
            });
            window.refresh();
            prov_view.update(cx, |v, cx| {
                v.provider_tab = ProviderTab::Config;
                cx.notify();
            });
            window.refresh();

            let cfg = prov_view
                .read(cx)
                .config_form
                .clone()
                .expect("config form mounted");
            cfg.update(cx, |f, cx| {
                f.save_catalog_basis(Some(sample_family.clone()), cx);
            });
        });

        assert!(
            wait_for(prov_visual, |cx| {
                prov_view
                    .read(cx)
                    .pricing_of(&cloud.id)
                    .and_then(|pv| pv.catalog_family.as_deref())
                    == Some(sample_family.as_str())
            }),
            "provider catalog pricing basis must persist from Provider › Config"
        );

        prov_visual.update(|window, cx| {
            let cfg = prov_view
                .read(cx)
                .config_form
                .clone()
                .expect("config form mounted");
            cfg.update(cx, |f, cx| {
                // Simulate an unrelated unsaved edit in another Config card: applying relay
                // pricing alone must neither commit it to disk nor wipe it from the open form.
                f.view.provider.balance_off = true;
                f.relay_mult_input
                    .update(cx, |i, cx| i.set_value("0.5", window, cx));
                f.relay_currency = Some("CNY".to_owned());
                f.save_relay_pricing_only(cx);
            });
            window.refresh();
        });

        assert!(
            wait_for(prov_visual, |cx| {
                prov_view
                    .read(cx)
                    .providers
                    .iter()
                    .find(|p| p.provider.id == cloud.id)
                    .and_then(|p| p.provider.quirks.relay_pricing.as_ref())
                    .is_some_and(|rp| {
                        (rp.multiplier - 0.5).abs() < 1e-6 && rp.currency.as_deref() == Some("CNY")
                    })
            }),
            "relay pricing multiplier and currency must persist from Provider › Config"
        );
        prov_visual.update(|_, cx| {
            let saved_prov = prov_view
                .read(cx)
                .providers
                .iter()
                .find(|p| p.provider.id == cloud.id)
                .expect("cloud provider");
            assert!(
                !saved_prov.provider.balance_off,
                "save_relay_pricing_only must NOT leak unrelated unsaved toggles to disk"
            );
            let cfg = prov_view
                .read(cx)
                .config_form
                .clone()
                .expect("config form mounted");
            assert!(
                cfg.read(cx).view.provider.balance_off,
                "save_relay_pricing_only must preserve unsaved in-memory form edits"
            );
        });

        // Equivalent float formatting ("0.50" vs saved 0.5) must not report dirty,
        // and currency-only override with empty multiplier must report dirty cleanly.
        prov_visual.update(|window, cx| {
            let cfg = prov_view
                .read(cx)
                .config_form
                .clone()
                .expect("config form mounted");
            cfg.update(cx, |f, cx| {
                f.relay_mult_input
                    .update(cx, |i, cx| i.set_value("0.50", window, cx));
                assert!(
                    !f.relay_dirty(cx),
                    "0.50 equals saved 0.5 and must not leave Apply/Reset stuck visible"
                );
                f.relay_mult_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                assert!(
                    f.relay_dirty(cx),
                    "empty multiplier with CNY currency (= 1.0 CNY) differs from 0.5 CNY"
                );
            });
        });

        // Cross-view live event sync: saving a per-model override emits CatalogChanged
        // and updates ProvidersView.provider_pricing (which notifies ProviderConfigForm).
        {
            use spanbay_desktop::core::app::llm_model_pricing_save_impl;
            use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

            let mut ovr = ModelPricing::dynamic(&cloud.id, "custom/unlisted-beta");
            ovr.mode = PricingMode::Custom;
            ovr.input_per_mtok = Some(2.0);
            ovr.output_per_mtok = Some(6.0);
            llm_model_pricing_save_impl(rt.state(), ovr).expect("save second unlisted override");
        }
        assert!(
            wait_for(prov_visual, |cx| {
                prov_view
                    .read(cx)
                    .pricing_of(&cloud.id)
                    .is_some_and(|pv| pv.overrides >= 2)
            }),
            "ProvidersView and ProviderConfigForm must live-refresh on LlmEvent::CatalogChanged"
        );

        // 2b. Providers balance auto-refresh + Bench concurrency (1..=2) & probe options persistence.
        prov_visual.update(|window, cx| {
            prov_view.update(cx, |v, cx| {
                v.set_balance_refresh_min(15, cx);
                v.open_bench(Some(cloud.id.clone()), Vec::new(), window, cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(prov_visual, |_| {
                settings_get_impl(rt.state())
                    .ai
                    .providers
                    .balance_refresh_min
                    == 15
            }),
            "ProvidersView::set_balance_refresh_min must persist balance_refresh_min = 15"
        );
        prov_visual.update(|window, cx| {
            let bench = prov_view
                .read(cx)
                .bench_view
                .clone()
                .expect("bench view mounted");
            assert!(
                (1..=2).contains(&bench.read(cx).concurrency),
                "BenchView concurrency must clamp to honest backend cap 1..=2"
            );
            bench.update(cx, |b, cx| {
                b.set_concurrency(1, cx);
                b.probe_timeout_input
                    .update(cx, |i, cx| i.set_value("45", window, cx));
                b.probe_prompt_input
                    .update(cx, |i, cx| i.set_value("ping", window, cx));
                assert!(b.save_probe_options(cx));
            });
        });
        assert!(
            wait_for(prov_visual, |_| {
                let p = settings_get_impl(rt.state()).ai.providers;
                p.probe_concurrency == 1
                    && p.probe_timeout_s == 45
                    && p.default_test_prompt == "ping"
            }),
            "BenchView concurrency and probe options must persist to ai.providers settings"
        );

        // Local free provider renders the Local · Free pricing card cleanly.
        prov_visual.update(|window, cx| {
            prov_view.update(cx, |v, cx| {
                v.select_provider(local.id.clone(), window, cx);
                v.provider_tab = ProviderTab::Config;
                cx.notify();
            });
            window.refresh();
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn code_editor_fills_response_pane_and_usage_gateway_scope_filters(cx: &mut TestAppContext) {
        use spanbay_desktop::core::llm::usage::UsageSource;

        use crate::ui::{EditorState, code_editor, v_col};
        use crate::views::usage::{UsageView, state::RangePreset};
        use gpui_kit::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
            Window, div, px,
        };

        struct ResponsePaneHarness {
            editor: Entity<EditorState>,
        }

        impl Render for ResponsePaneHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                v_col()
                    .w(px(800.0))
                    .h(px(400.0))
                    .child(div().h(px(40.0)).flex_shrink_0())
                    .child(
                        v_col()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .p(px(8.0))
                            .child(code_editor(&self.editor).readonly(true)),
                    )
            }
        }

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        // 1. Verify `code_editor` fills its bounded flex-1 container (regression for 2-line collapse).
        let (harness, visual) = cx.add_window_view(|window, cx| {
            let editor = cx.new(|cx| {
                let mut ed = EditorState::new(window, cx)
                    .soft_wrap(true)
                    .default_value("{\n  \"args\": {},\n  \"headers\": {\n    \"Host\": \"httpbin.org\"\n  },\n  \"origin\": \"127.0.0.1\",\n  \"url\": \"https://httpbin.org/get\"\n}");
                ed.set_highlighter("json", cx);
                ed
            });
            ResponsePaneHarness { editor }
        });
        let editor_ent = harness.read_with(visual, |h, _| h.editor.clone());
        let painted_h = visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            editor_ent.read(cx).input_bounds().size.height
        });
        assert!(
            painted_h > px(250.0),
            "code_editor inside 360px response container must fill height (got {painted_h:?})"
        );

        // 2. Verify UsageView::select_gateway_scope pre-filters strictly to Gateway + Today.
        let (usage_view, usage_visual) = cx.add_window_view(UsageView::new);
        usage_visual.run_until_parked();
        usage_visual.update(|window, cx| {
            usage_view.update(cx, |u, cx| u.select_gateway_scope(false, cx));
            window.refresh();
            let u = usage_view.read(cx);
            assert_eq!(u.filter_source, Some(UsageSource::Gateway));
            assert_eq!(u.range, RangePreset::Today);
            assert!(u.scope_provider_id.is_none());
        });

        // 3. Verify unified `PayloadViewer` (auto-detect, Pretty/Raw, Wrap) & `payload_block`.
        {
            use spanbay_desktop::core::response_viewer::ResponseBodyFormat;

            use crate::ui::{
                PayloadBlockOptions, PayloadViewer, highlighter_for_format, payload_block,
            };

            let (viewer, pv_visual) =
                cx.add_window_view(|window, cx| PayloadViewer::new("test-pv", true, window, cx));
            pv_visual.update(|window, cx| {
                // JSON delivered with generic text/plain header auto-promotes to Pretty JSON.
                viewer.update(cx, |v, cx| {
                    v.set_text(
                        r#"{"data":[{"id":"ord_1"}],"ok":true}"#,
                        Some("text/plain"),
                        window,
                        cx,
                    );
                });
                window.refresh();
                let v = viewer.read(cx);
                assert_eq!(v.format(), ResponseBodyFormat::Json);
                assert!(v.is_pretty());
                assert!(v.displayed_text(cx).contains("\n  \"data\""));

                // Toggle Raw restores exact compact string; toggle Wrap flips soft-wrap state.
                viewer.update(cx, |v, cx| {
                    v.set_format(ResponseBodyFormat::Json, false, window, cx);
                    v.toggle_wrap(window, cx);
                });
                let v = viewer.read(cx);
                assert!(!v.is_pretty());
                assert!(!v.is_soft_wrap());
                assert_eq!(
                    v.displayed_text(cx),
                    r#"{"data":[{"id":"ord_1"}],"ok":true}"#
                );

                // Plain text stays Text; XML detects Xml and maps to compiled HTML highlighter.
                viewer.update(cx, |v, cx| {
                    v.set_text("pong", Some("text/plain"), window, cx)
                });
                assert_eq!(viewer.read(cx).format(), ResponseBodyFormat::Text);
                viewer.update(cx, |v, cx| {
                    v.set_text("<?xml version=\"1.0\"?><root><a/></root>", None, window, cx)
                });
                assert_eq!(viewer.read(cx).format(), ResponseBodyFormat::Xml);
                assert_eq!(highlighter_for_format(ResponseBodyFormat::Xml), "xml");
                assert!(
                    gpui_kit::component::highlighter::LanguageRegistry::singleton()
                        .language("xml")
                        .is_some()
                );

                // Compact `payload_block` handles JSON, Diff, and plain text cleanly.
                let _ = payload_block("pb-json", r#"{"a":1}"#, PayloadBlockOptions::default(), cx);
                let _ = payload_block(
                    "pb-diff",
                    "--- a/foo.rs\n+++ b/foo.rs\n@@ -1 +1 @@\n-old\n+new\n",
                    PayloadBlockOptions::default(),
                    cx,
                );
            });
        }

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn runs_module_cards_and_board_modal_node_controls(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, MouseButton};
        use spanbay_desktop::core::app::{agent_board_get_impl, agent_session_create_impl};
        use spanbay_desktop::core::model::agent::board::{
            BoardCaps, BoardCardGroup, BoardDraft, BoardOrigin, BoardSessionCard, BoardStageDraft,
            BoardStatus, BoardTaskDraft, BoardTaskStatus,
        };
        use spanbay_desktop::core::model::agent::{AgentSessionInput, NodeFunction};
        use spanbay_desktop::core::store;

        use crate::views::runs::{RunsHandoff, RunsView, WorkflowMonitorModal};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        // 1. Runs module: one card per chat in four groups; a click asks for the board modal.
        let card = |sid: &str, status: BoardStatus, updated: i64| BoardSessionCard {
            session_id: sid.to_owned(),
            session_title: format!("Chat {sid}"),
            board_id: format!("b-{sid}"),
            board_title: "Fix".to_owned(),
            status,
            group: status.card_group(),
            done: 1,
            total: 3,
            stage_count: 2,
            current_stage_ord: Some(0),
            current_stage_title: Some("Investigate".to_owned()),
            updated_at_ms: updated,
            stages: vec![
                vec![BoardTaskStatus::Done],
                vec![BoardTaskStatus::Running, BoardTaskStatus::Pending],
            ],
            workspace_dir: Some("~/me/SpanBay".to_owned()),
            running: 1,
            concurrency: 3,
            waiting: 1,
        };
        let (runs, runs_visual) = cx.add_window_view(RunsView::new);
        // Let the initial (empty) card load land first so it cannot replace the sample cards.
        for _ in 0..300 {
            runs_visual.run_until_parked();
            if runs_visual.read(|cx| runs.read(cx).cards_task.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        runs_visual.update(|window, cx| {
            runs.update(cx, |v, cx| {
                v.boards.set_cards(vec![
                    card("run", BoardStatus::Running, 3),
                    card("err", BoardStatus::Error, 2),
                    card("int", BoardStatus::Interrupted, 1),
                ]);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            let groups: Vec<(BoardCardGroup, usize)> = runs
                .read(cx)
                .boards
                .card_groups()
                .iter()
                .map(|g| (g.group, g.cards.len()))
                .collect();
            assert_eq!(
                groups,
                [
                    (BoardCardGroup::Running, 1),
                    (BoardCardGroup::Attention, 1),
                    (BoardCardGroup::Paused, 1),
                    (BoardCardGroup::Done, 0),
                ]
            );
        });
        for sid in ["run", "err", "int"] {
            assert!(
                test_bounds(runs_visual, &format!("runs-card-{sid}")).is_some(),
                "card {sid} is drawn"
            );
        }
        let center = test_bounds(runs_visual, "runs-card-err")
            .expect("err card")
            .center();
        runs_visual.simulate_click(center, Modifiers::none());
        runs_visual.update(|_, cx| {
            assert!(matches!(
                runs.read(cx).take_pending_handoff(),
                Some(RunsHandoff::OpenBoardModal { session_id, title })
                    if session_id == "err" && title == "Chat err"
            ));
        });

        // 2. Board modal over a stored board: stages, a node card, and the skip control.
        let session =
            agent_session_create_impl(rt.state(), AgentSessionInput::default()).expect("session");
        let node = |key: &str, deps: &[&str]| BoardTaskDraft {
            key: key.to_owned(),
            title: format!("Do {key}"),
            brief: String::new(),
            function: NodeFunction::Implementer,
            model_role: None,
            kind: None,
            depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
            writes: Vec::new(),
        };
        let draft = BoardDraft {
            title: "Fix the gateway".to_owned(),
            goal: String::new(),
            origin: BoardOrigin::Auto,
            stages: vec![BoardStageDraft {
                title: "Implement".to_owned(),
                tasks: vec![node("a", &[]), node("b", &["a"])],
            }],
        };
        let caps = BoardCaps {
            stages: 10,
            nodes: 50,
        };
        let sid = session.id.clone();
        let board = rt
            .state()
            .db()
            .write(|tx| {
                let board = store::agent::replace_board(tx, &sid, &draft, caps, 1)?;
                store::agent::set_board_status(tx, &sid, BoardStatus::Paused, 2)?;
                Ok::<_, store::StorageError>(board)
            })
            .expect("board");
        let task_a = board.stages[0].tasks[0].id.clone();

        let (modal, visual) = cx.add_window_view(WorkflowMonitorModal::new);
        visual.update(|_, cx| {
            modal.update(cx, |m, cx| {
                m.open_for_session(session.id.clone(), "Gateway chat".to_owned(), cx)
            });
        });
        for _ in 0..300 {
            visual.run_until_parked();
            if visual.read(|cx| modal.read(cx).boards.open_board().is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            let stage_id = modal
                .read(cx)
                .boards
                .open_board()
                .expect("board loaded")
                .board
                .stages[0]
                .id
                .clone();
            modal.update(cx, |m, cx| m.toggle_stage(&stage_id, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let node_center = test_bounds(visual, &format!("wf-node-{task_a}"))
            .expect("node card")
            .center();
        visual.simulate_click(node_center, Modifiers::none());
        visual.update(|window, cx| {
            assert_eq!(
                modal
                    .read(cx)
                    .boards
                    .open_board()
                    .and_then(|o| o.selected_task_id.as_deref()),
                Some(task_a.as_str())
            );
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let skip = test_bounds(visual, "wf-node-skip")
            .expect("skip control")
            .center();
        visual.simulate_mouse_down(skip, MouseButton::Left, Modifiers::none());
        visual.simulate_mouse_up(skip, MouseButton::Left, Modifiers::none());
        let skipped = |rt: &DesktopRuntime| {
            agent_board_get_impl(rt.state(), &session.id)
                .expect("read")
                .expect("board")
        };
        for _ in 0..300 {
            visual.run_until_parked();
            if skipped(&rt).board.stages[0].tasks[0].status == BoardTaskStatus::Skipped {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let stored = skipped(&rt);
        assert_eq!(
            stored.board.stages[0].tasks[0].status,
            BoardTaskStatus::Skipped,
            "the skip control skips that node"
        );
        assert_eq!(
            stored.board.stages[0].tasks[1].status,
            BoardTaskStatus::Pending
        );
        visual.update(|_, cx| {
            assert!(modal.update(cx, |m, cx| m.dismiss_inner_or_close(cx)));
            assert!(!modal.read(cx).is_open());
        });

        rt.shutdown_blocking();
    }

    /// A `has_board` read that started before a board event and returns late (with the old
    /// "no board") must not disable the header button the event enabled.
    #[gpui_kit::test]
    fn a_late_has_board_read_cannot_undo_a_board_event(cx: &mut TestAppContext) {
        use spanbay_desktop::core::agent::dto::{BoardEvent, BoardEventKind};
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::board::{
            BoardCaps, BoardDraft, BoardOrigin, BoardStageDraft, BoardTaskDraft,
        };
        use spanbay_desktop::core::model::agent::{AgentSessionInput, NodeFunction};
        use spanbay_desktop::core::store;

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = "s-late".into();
                v.load_has_board(cx);
                v.on_board_events(
                    &[BoardEvent {
                        session_id: "s-late".into(),
                        board_id: "b-1".into(),
                        kind: BoardEventKind::Replaced,
                    }],
                    cx,
                );
            });
        });
        for _ in 0..30 {
            visual.run_until_parked();
            assert!(visual.read(|cx| view.read(cx).has_board));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        // A read for a chat that has a board, overtaken by switching to a new (empty) chat, must
        // not light the new chat's button.
        let session =
            agent_session_create_impl(rt.state(), AgentSessionInput::default()).expect("session");
        let draft = BoardDraft {
            title: "Fix".to_owned(),
            goal: String::new(),
            origin: BoardOrigin::Auto,
            stages: vec![BoardStageDraft {
                title: "Do".to_owned(),
                tasks: vec![BoardTaskDraft {
                    key: "a".to_owned(),
                    title: "Do a".to_owned(),
                    brief: String::new(),
                    function: NodeFunction::Implementer,
                    model_role: None,
                    kind: None,
                    depends_on: Vec::new(),
                    writes: Vec::new(),
                }],
            }],
        };
        let sid = session.id.clone();
        rt.state()
            .db()
            .write(|tx| {
                store::agent::replace_board(
                    tx,
                    &sid,
                    &draft,
                    BoardCaps {
                        stages: 10,
                        nodes: 50,
                    },
                    1,
                )
            })
            .expect("board");
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = session.id.clone();
                v.load_has_board(cx);
                v.thread.session_id = String::new();
                v.load_has_board(cx);
            });
        });
        for _ in 0..30 {
            visual.run_until_parked();
            assert!(!visual.read(|cx| view.read(cx).has_board));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        rt.shutdown_blocking();
    }

    /// The run board's replace and change confirm cards answer their question gate in the core:
    /// confirm and treat-as-change on replace cards, keep on the change card.
    #[gpui_kit::test]
    fn board_confirm_cards_answer_their_gates(cx: &mut TestAppContext) {
        use gpui_kit::Modifiers;
        use spanbay_desktop::core::agent::gate::{GateAnswer, GateKind, GatePayload, GateRequest};
        use spanbay_desktop::core::model::agent::board::{BoardGate, BoardGateNode};
        use spanbay_desktop::core::model::agent::{
            AgentQuestionAnswer, HumanGateBody, HumanGateDto, HumanGateKind, QuestionOption,
        };

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        // No stored session on purpose: with none, the chat never auto-opens one and resets the
        // gates under the test; answering a gate does not look the session up.
        let session_id = "s-board-gate".to_owned();
        let gate = |id: &str, board: BoardGate| HumanGateDto {
            id: id.to_owned(),
            run_id: "r-board".to_owned(),
            call_id: id.to_owned(),
            kind: HumanGateKind::Question,
            created_at_ms: 1_000,
            body: HumanGateBody::Question {
                question: "Replace the board?".to_owned(),
                options: ["Confirm", "Keep", "As a change"]
                    .into_iter()
                    .map(|label| QuestionOption {
                        label: label.to_owned(),
                        detail: None,
                    })
                    .collect(),
                multi: false,
                board: Some(board),
            },
        };
        let replace = gate("c-replace", BoardGate::Replace { done: 2, total: 5 });
        let replace_as_change = gate("c-replace-2", BoardGate::Replace { done: 2, total: 5 });
        let change = gate(
            "c-change",
            BoardGate::Change {
                kept_done_stages: 1,
                added: vec![BoardGateNode {
                    stage: 3,
                    title: "Regress the 429 mock".to_owned(),
                }],
                edited: vec!["Cap the backoff".to_owned()],
                rework: vec![],
                dropped: vec!["Summarise changes".to_owned()],
            },
        );
        let mut tickets: Vec<_> = [&replace, &replace_as_change, &change]
            .into_iter()
            .map(|dto| {
                rt.state()
                    .agent
                    .gates
                    .open(GateRequest {
                        gate_id: dto.id.clone(),
                        run_id: dto.run_id.clone(),
                        session_id: session_id.clone(),
                        kind: GateKind::Question,
                        payload: GatePayload::Question(dto.clone()),
                        opened_ms: 1_000,
                    })
                    .expect("gate opens")
            })
            .collect();

        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = session_id.clone();
                v.thread.open_gates = vec![
                    ("r-board".to_owned(), replace.clone()),
                    ("r-board".to_owned(), replace_as_change.clone()),
                    ("r-board".to_owned(), change.clone()),
                ];
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        assert!(
            test_bounds(visual, "board-gate-change-c-change").is_none(),
            "only the replace card offers treat-as-change"
        );
        let mut answer = |key: &str, call_id: &str| {
            let at = test_bounds(visual, key).expect("gate button").center();
            visual.simulate_click(at, Modifiers::none());
            // Generous: under a full parallel test run the blocking answer can take seconds.
            for _ in 0..1_000 {
                visual.run_until_parked();
                let gone = visual.read(|cx| {
                    !view
                        .read(cx)
                        .thread
                        .open_gates
                        .iter()
                        .any(|(_, g)| g.call_id == call_id)
                });
                if gone {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                rt.state()
                    .agent
                    .gates
                    .begin_answer("r-board", call_id)
                    .is_none(),
                "{call_id} was answered in the core"
            );
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        answer("board-gate-confirm-c-replace", "c-replace");
        answer("board-gate-change-c-replace-2", "c-replace-2");
        answer("board-gate-keep-c-change", "c-change");
        assert!(visual.read(|cx| view.read(cx).thread.open_gates.is_empty()));
        // Replace = option 1, treat as a change = option 3, keep = option 2; never "Other" or skip.
        for (ticket, choice) in tickets.iter_mut().zip([1u8, 3, 2]) {
            assert_eq!(
                ticket.try_answer(),
                Some(GateAnswer::Question(AgentQuestionAnswer {
                    choices: vec![choice],
                    other: None,
                    skipped: false,
                }))
            );
        }

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn appearance_studio_accent_and_syntax_highlight_themes(cx: &mut TestAppContext) {
        use std::sync::Arc;

        use spanbay_desktop::core::app::settings_get_impl;
        use spanbay_desktop::runtime::DesktopRuntime;
        use spanbay_desktop::state::SettingsSection;
        use spanbay_desktop::theme::{
            AccentChoice, AccentPreset, PaletteId, SyntaxThemeId, ThemePreferences,
        };

        use crate::bridge::CoreBridge;
        use crate::ui::CodeLanguage;
        use crate::ui::{apply_theme, palette, syntax_palette};
        use crate::views::settings::SettingsView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        let custom_prefs = ThemePreferences {
            palette: PaletteId::Amber,
            accent: AccentChoice::Custom(0xE11D48),
            syntax_theme: SyntaxThemeId::RosePine,
        };

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_theme(
                custom_prefs,
                false,
                &settings.appearance,
                &settings.editor,
                cx,
            );

            let base_amber = spanbay_desktop::theme::resolve_palette(PaletteId::Amber, false);
            let active = palette(cx);
            assert_ne!(
                active.accent, base_amber.accent,
                "custom theme accent must override the base palette accent"
            );
            assert_eq!(syntax_palette(cx).id, SyntaxThemeId::RosePine);

            // Switch through all 6 syntax themes in both light and dark modes.
            for st in SyntaxThemeId::ALL {
                for dark in [false, true] {
                    let prefs = ThemePreferences {
                        palette: PaletteId::Slate,
                        accent: AccentChoice::Preset(AccentPreset::Emerald),
                        syntax_theme: st,
                    };
                    apply_theme(prefs, dark, &settings.appearance, &settings.editor, cx);
                    assert_eq!(syntax_palette(cx).id, st);
                    assert_eq!(syntax_palette(cx).is_dark, dark);
                }
            }
            apply_theme(
                custom_prefs,
                false,
                &settings.appearance,
                &settings.editor,
                cx,
            );
        });

        let (view, visual) = cx.add_window_view(|window, cx| {
            SettingsView::new(SettingsSection::Appearance, custom_prefs, window, cx)
        });
        visual.run_until_parked();

        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);

            // Exercise palette, accent preset, custom hex, syntax theme, and preview sample toggles.
            view.update(cx, |v, cx| {
                v.choose_accent(AccentChoice::Preset(AccentPreset::Violet), window, cx);
                assert_eq!(
                    v.take_pending_theme_prefs().map(|p| p.accent),
                    Some(AccentChoice::Preset(AccentPreset::Violet))
                );
                v.choose_syntax_theme(SyntaxThemeId::TokyoNight, cx);
                assert_eq!(
                    v.take_pending_theme_prefs().map(|p| p.syntax_theme),
                    Some(SyntaxThemeId::TokyoNight)
                );
                // Band-1 reset must reset palette & accent while keeping Band-2 syntax theme.
                v.reset_theme_band(window, cx);
                let after_reset = v.take_pending_theme_prefs().expect("pending theme prefs");
                assert_eq!(after_reset.palette, PaletteId::Slate);
                assert_eq!(after_reset.accent, AccentChoice::FollowPalette);
                assert_eq!(after_reset.syntax_theme, SyntaxThemeId::TokyoNight);
                v.set_section(SettingsSection::Editor, cx);
                v.set_editor_preview_language(CodeLanguage::Xml, window, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);

            // Verify all 14 live preview formats render cleanly through the encapsulated
            // `CodeEditorSurface` and custom GraphQL + XML grammars have active highlight queries.
            let reg = gpui_kit::component::highlighter::LanguageRegistry::singleton();
            assert!(
                !reg.language("graphql")
                    .expect("graphql registered")
                    .highlights
                    .is_empty(),
                "GraphQL must have a registered highlight query"
            );
            assert!(
                reg.language("xml").is_some(),
                "XML alias must be registered in LanguageRegistry"
            );
            for &lang in &CodeLanguage::PREVIEW_ALL {
                view.update(cx, |v, cx| {
                    v.set_editor_preview_language(lang, window, cx);
                    assert!(!v.editor_preview.read(cx).value().is_empty());
                });
            }
            window.refresh();
            window.draw(cx).clear(cx);

            // Verify dark graphite maps status fills to dark fills + white on_status (not dark on_accent).
            apply_theme(
                ThemePreferences {
                    palette: PaletteId::Graphite,
                    ..ThemePreferences::default()
                },
                true,
                &settings.appearance,
                &settings.editor,
                cx,
            );
            let gp = palette(cx);
            let tc = gpui_kit::component::theme::Theme::global(cx).colors;
            // Solid status buttons use dark fills + white on_status; bare status colors stay bright
            // foregrounds paired with dark canvas so outline/alert/TitleBar paths stay >= 4.5.
            assert_eq!(tc.button_danger, crate::ui::to_hsla(gp.bad_fill));
            assert_eq!(
                tc.button_danger_hover,
                crate::ui::to_hsla(gp.bad_fill_hover)
            );
            assert_eq!(
                tc.button_danger_foreground,
                crate::ui::to_hsla(gp.on_status)
            );
            assert_eq!(tc.button_success, crate::ui::to_hsla(gp.ok_fill));
            assert_eq!(tc.button_warning, crate::ui::to_hsla(gp.warn_fill));
            assert_eq!(tc.danger, crate::ui::to_hsla(gp.bad));
            assert_eq!(tc.danger_foreground, crate::ui::to_hsla(gp.canvas));
            assert_eq!(tc.success, crate::ui::to_hsla(gp.ok));
            assert_eq!(tc.warning, crate::ui::to_hsla(gp.warn));
            assert_eq!(tc.info, crate::ui::to_hsla(gp.accent_mark));
            assert_eq!(tc.switch_thumb, crate::ui::to_hsla(gp.surface));
            assert_eq!(tc.ring, crate::ui::to_hsla(gp.accent_mark));

            view.update(cx, |v, cx| {
                v.set_editor_preview_language(CodeLanguage::Diff, window, cx);
                v.editor_preview_readonly = true;
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn workspace_switcher_create_cancel_and_counts_lifecycle(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let _ = workspace_create_impl(rt.state(), "ws-init".into(), "Initial".into());
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        visual.update(|window, cx| {
            // 1. Open New Workspace modal -> renders modal dialog cleanly, blank submit rejected, cancel closes.
            shell.update(cx, |s, cx| s.open_new_workspace_modal(window, cx));
            assert!(shell.read(cx).new_workspace_input.is_some());
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                !shell.update(cx, |s, cx| s.submit_create_workspace(cx)),
                "blank workspace name must not submit"
            );
            assert!(
                shell.read(cx).new_workspace_input.is_some(),
                "modal stays open when submit is rejected"
            );

            shell.update(cx, |s, cx| s.cancel_create_workspace(cx));
            assert!(shell.read(cx).new_workspace_input.is_none());

            // 2. Re-open modal, type a valid name, and submit -> creates, switches, populates counts, closes modal.
            shell.update(cx, |s, cx| s.open_new_workspace_modal(window, cx));
            let input = shell
                .read(cx)
                .new_workspace_input
                .clone()
                .expect("new workspace modal input");
            input.update(cx, |st, cx| st.set_value("Payments API", window, cx));
            assert!(shell.update(cx, |s, cx| s.submit_create_workspace(cx)));
            assert!(shell.read(cx).new_workspace_input.is_none());
            window.refresh();
        });

        // Wait for blocking workspace_create_impl task to land on foreground shell.
        for _ in 0..80 {
            visual.run_until_parked();
            let created = visual.update(|_window, cx| {
                shell
                    .read(cx)
                    .state
                    .workspaces
                    .iter()
                    .any(|w| w.name == "Payments API")
            });
            if created {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        visual.update(|window, cx| {
            let s = shell.read(cx);
            let created = s
                .state
                .workspaces
                .iter()
                .find(|w| w.name == "Payments API")
                .expect("created workspace must appear in shell state");
            assert_eq!(
                s.state.active_workspace_id.as_deref(),
                Some(created.id.as_str()),
                "newly created workspace must become active"
            );
            assert!(
                s.workspace_counts.contains_key(created.id.as_str()),
                "workspace counts must refresh immediately after creation"
            );
            window.refresh();
            window.draw(cx).clear(cx);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn no_workspace_blocks_create_and_empty_state_opens_new_workspace_dialog(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::Modifiers;

        cx.background_executor.allow_parking();
        // In-memory runtimes are not seeded with a default workspace.
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        for module in [NavModule::Mock, NavModule::Flows, NavModule::Environments] {
            visual.update(|window, cx| {
                shell.update(cx, |s, cx| s.navigate(module, cx));
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        visual.run_until_parked();
        visual.update(|window, cx| {
            let modules = &shell.read(cx).modules;
            let (mock, flows, envs) = (
                modules.mock.clone().expect("mock mounted"),
                modules.flows.clone().expect("flows mounted"),
                modules.environments.clone().expect("environments mounted"),
            );
            assert!(!mock.update(cx, |m, cx| m.handle_new_shortcut(window, cx)));
            mock.update(cx, |m, cx| m.open_create_server_modal(window, cx));
            assert!(mock.read(cx).active_modal.is_none());
            assert!(!flows.update(cx, |f, cx| f.handle_new_shortcut(window, cx)));
            flows.update(cx, |f, cx| f.open_create_flow_modal(window, cx));
            assert!(flows.read(cx).active_modal.is_none());
            assert!(!envs.update(cx, |e, cx| e.handle_new_shortcut(window, cx)));
            envs.update(cx, |e, cx| e.open_create_env_modal(window, cx));
            assert!(envs.read(cx).active_modal.is_none());
        });

        // "Create workspace" inside a module bubbles NewWorkspace up to the shell, both from a
        // module with its own focus handle (Mock) and one anchored per frame (Flows).
        for module in [NavModule::Mock, NavModule::Flows] {
            visual.update(|window, cx| {
                shell.update(cx, |s, cx| {
                    s.cancel_create_workspace(cx);
                    s.navigate(module, cx);
                });
                window.refresh();
                window.draw(cx).clear(cx);
            });
            let at = test_bounds(visual, "no-workspace-create")
                .expect("no-workspace state drawn")
                .center();
            visual.simulate_click(at, Modifiers::none());
            visual.run_until_parked();
            visual.update(|_, cx| {
                let s = shell.read(cx);
                assert!(
                    s.new_workspace_input.is_some(),
                    "{module:?} opens New Workspace"
                );
                assert!(s.workspace_rename_id.is_none());
            });
        }

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn workspace_rename_and_delete_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{tab_session_load, workspace_list_impl};
        use spanbay_desktop::state::ToastKind;

        use crate::views::requests::NewRequestKind;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        workspace_create_impl(rt.state(), "ws-a".into(), "Alpha".into()).expect("ws a");
        workspace_create_impl(rt.state(), "ws-b".into(), "Beta".into()).expect("ws b");
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        done: &dyn Fn(&AppShell) -> bool| {
            for _ in 0..200 {
                visual.run_until_parked();
                if visual.update(|_, cx| done(shell.read(cx))) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // Rename the current workspace through the name dialog.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.switch_workspace("ws-a".into(), cx);
                s.open_rename_workspace_modal("ws-a".into(), window, cx);
            });
            let input = shell.read(cx).new_workspace_input.clone().expect("dialog");
            assert_eq!(input.read(cx).value().as_ref(), "Alpha", "prefilled");
            input.update(cx, |st, cx| st.set_value("Payments", window, cx));
            assert!(shell.update(cx, |s, cx| s.submit_create_workspace(cx)));
        });
        assert!(wait_for(visual, &|s| s.state.workspaces.iter().any(|w| w
            .id
            .as_str()
            == "ws-a"
            && w.name == "Payments")));
        assert_eq!(
            workspace_list_impl(rt.state()).expect("list").len(),
            2,
            "rename does not create a workspace"
        );

        // An open request tab in the doomed workspace: switching away queues a background save
        // of its tab session, which must not run against the deleted workspace.
        let session_lock = visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Requests, cx));
            let requests = shell
                .read(cx)
                .modules
                .requests
                .clone()
                .expect("requests mounted");
            requests.update(cx, |r, cx| {
                r.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
            });
            assert!(!requests.read(cx).tabs.is_empty(), "request tab open");
            window.refresh();
            window.draw(cx).clear(cx);
            requests.read(cx).tab_session_write_lock()
        });
        visual.run_until_parked();

        // Deleting the current workspace switches to the other one and removes it.
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| s.request_delete_workspace("ws-a".into(), cx));
        });
        assert!(wait_for(visual, &|s| s.workspace_delete.is_some()));
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                shell
                    .read(cx)
                    .workspace_delete
                    .as_ref()
                    .map(|d| d.name.as_str()),
                Some("Payments")
            );
        });
        // Hold the session write lock so the switch's save is still pending when the delete is
        // issued: the delete must neither overtake it nor let it write to the deleted workspace.
        let held = session_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| s.confirm_delete_workspace(cx));
            assert_eq!(
                shell.read(cx).state.active_workspace_id.as_deref(),
                Some("ws-b")
            );
        });
        for _ in 0..10 {
            visual.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(held);
        assert!(wait_for(visual, &|s| s.state.workspaces.len() == 1));
        let remaining = workspace_list_impl(rt.state()).expect("list");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id.as_str(), "ws-b");
        for _ in 0..20 {
            visual.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|_, cx| {
            let pending = crate::ui::take_toasts(cx);
            let s = shell.read(cx);
            assert!(
                !pending.iter().any(|(kind, _)| *kind == ToastKind::Error)
                    && !s.state.toasts.iter().any(|t| t.kind == ToastKind::Error),
                "deleting a workspace with open tabs raises no error: {pending:?}"
            );
        });
        assert!(
            tab_session_load(rt.state(), "ws-a")
                .expect("load")
                .is_none(),
            "no tab session left for the deleted workspace"
        );

        // The last workspace cannot be deleted.
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| s.request_delete_workspace("ws-b".into(), cx));
        });
        visual.run_until_parked();
        visual.update(|_, cx| assert!(shell.read(cx).workspace_delete.is_none()));

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn add_provider_sniff_modal_dialog_lifecycle(cx: &mut TestAppContext) {
        use crate::views::providers::ProvidersView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ProvidersView::new);
        visual.run_until_parked();

        visual.update(|window, cx| {
            // 1. Open Add Provider modal dialog with URL only (no provider name).
            view.update(cx, |v, cx| {
                v.open_sniff_sheet(
                    None,
                    Some("https://relay.example.com".into()),
                    None,
                    window,
                    cx,
                );
            });
            let modal = view
                .read(cx)
                .sniff_modal
                .clone()
                .expect("Add Provider must open as a centered modal dialog on ProvidersView");
            assert!(
                modal.read(cx).name_input.read(cx).value().trim().is_empty(),
                "provider name starts empty when opened without a preset"
            );

            // Submitting sniff or unverified creation without a provider name must be rejected.
            modal.update(cx, |m, cx| {
                m.start_sniff(window, cx);
            });
            assert_eq!(
                modal.read(cx).step,
                1,
                "must stay on Step 1 when name is empty"
            );
            assert!(
                modal.read(cx).flash.is_some(),
                "missing required name must surface warning flash"
            );

            modal.update(cx, |m, cx| {
                m.flash = None;
                m.create_unverified(cx);
            });
            assert!(
                modal.read(cx).flash.is_some(),
                "unverified creation must also require a non-empty provider name"
            );

            // Entering a custom provider name clears the warning flash.
            let name_input = modal.read(cx).name_input.clone();
            name_input.update(cx, |st, cx| st.set_value("Team Relay", window, cx));
            assert_eq!(name_input.read(cx).value().trim(), "Team Relay");
            window.refresh();
            window.draw(cx).clear(cx);

            // Esc / dismiss closes the modal cleanly.
            let dismissed = view.update(cx, |v, cx| v.dismiss_modal_if_open(cx));
            assert!(dismissed);
            assert!(view.read(cx).sniff_modal.is_none());
            window.refresh();
            window.draw(cx).clear(cx);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_workspace_and_folder_binding_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{
            SaveEnvironmentInput, environment_save_impl, workspace_create_impl,
        };

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        let ws_a =
            workspace_create_impl(rt.state(), "ws_alpha".into(), "test".into()).expect("ws_a");
        let env_a = environment_save_impl(
            rt.state(),
            SaveEnvironmentInput {
                id: "env_dev".into(),
                workspace_id: ws_a.id.as_str().to_owned(),
                name: "Dev".into(),
                color: None,
                proxy_url: None,
                variables: Vec::new(),
                confirm_before_send: Some(false),
                confirm_safe_methods: Some(false),
                declared_hosts: Some(Vec::new()),
                base_revision: None,
            },
        )
        .expect("env_a");
        let ws_b = workspace_create_impl(rt.state(), "ws_beta".into(), "Ops".into()).expect("ws_b");
        let env_b = environment_save_impl(
            rt.state(),
            SaveEnvironmentInput {
                id: "env_prod".into(),
                workspace_id: ws_b.id.as_str().to_owned(),
                name: "Prod".into(),
                color: None,
                proxy_url: None,
                variables: Vec::new(),
                confirm_before_send: Some(false),
                confirm_safe_methods: Some(false),
                declared_hosts: Some(Vec::new()),
                base_revision: None,
            },
        )
        .expect("env_b");

        let folder = std::env::temp_dir().join(format!(
            "spanbay-chat-bind-{}",
            spanbay_desktop::core::time::now_ms()
        ));
        std::fs::create_dir_all(&folder).expect("create temp project dir");
        let canonical_folder = std::fs::canonicalize(&folder)
            .expect("canonical temp dir")
            .to_string_lossy()
            .into_owned();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        // 1. Seed active workspace + environment from Shell, then bind a folder BEFORE any session exists.
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.set_active_binding(
                    Some(ws_a.id.as_str().to_owned()),
                    Some(env_a.id.clone()),
                    cx,
                );
                v.bind_folder_path(folder.to_string_lossy().into_owned(), cx);
            });
        });

        for _ in 0..80 {
            visual.run_until_parked();
            let ready = visual.read(|cx| {
                view.read(cx).session.as_ref().is_some_and(|s| {
                    s.workspace_dir.as_deref() == Some(canonical_folder.as_str())
                        && s.spanbay_workspace_id.as_deref() == Some("ws_alpha")
                })
            });
            if ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let first_session_id = visual.update(|window, cx| {
            let v = view.read(cx);
            let s = v
                .session
                .as_ref()
                .expect("binding folder on empty chat must create a session");
            assert_eq!(s.workspace_dir.as_deref(), Some(canonical_folder.as_str()));
            assert_eq!(s.spanbay_workspace_id.as_deref(), Some("ws_alpha"));
            assert_eq!(s.spanbay_environment_id.as_deref(), Some("env_dev"));
            assert!(
                v.environments.iter().any(|e| e.id == env_a.id),
                "bound workspace environments must load automatically"
            );
            let sid = s.id.clone();
            window.refresh();
            window.draw(cx).clear(cx);
            sid
        });

        // 2. Rebind the idle chat to ws_beta (clearing env_id) and confirm environments refresh.
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.bind_workspace_env(ws_b.id.as_str().to_owned(), None, cx);
            });
        });
        for _ in 0..80 {
            visual.run_until_parked();
            let rebound = visual.read(|cx| {
                let v = view.read(cx);
                v.session
                    .as_ref()
                    .is_some_and(|s| s.spanbay_workspace_id.as_deref() == Some("ws_beta"))
                    && v.environments.iter().any(|e| e.id == env_b.id)
            });
            if rebound {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            let v = view.read(cx);
            let s = v.session.as_ref().expect("session present after rebind");
            assert_eq!(s.id, first_session_id);
            assert_eq!(s.spanbay_workspace_id.as_deref(), Some("ws_beta"));
            assert_eq!(s.spanbay_environment_id, None);
            assert!(v.environments.iter().any(|e| e.id == env_b.id));
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 3. Switching Shell's active workspace keeps the existing bound chat untouched, while a
        //    brand-new chat inherits the newly active workspace.
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.set_active_workspace(Some(ws_a.id.as_str().to_owned()), cx);
            });
            assert_eq!(
                view.read(cx)
                    .session
                    .as_ref()
                    .and_then(|s| s.spanbay_workspace_id.as_deref()),
                Some("ws_beta"),
                "switching shell workspace must not redirect an already-bound chat"
            );
            view.update(cx, |v, cx| v.create_session(cx));
        });
        for _ in 0..80 {
            visual.run_until_parked();
            let switched = visual.read(|cx| {
                view.read(cx).session.as_ref().is_some_and(|s| {
                    s.id != first_session_id
                        && s.spanbay_workspace_id.as_deref() == Some("ws_alpha")
                })
            });
            if switched {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|_, cx| {
            let s = view.read(cx).session.as_ref().expect("new session");
            assert_ne!(s.id, first_session_id);
            assert_eq!(s.spanbay_workspace_id.as_deref(), Some("ws_alpha"));
        });

        let _ = std::fs::remove_dir_all(&folder);
        rt.shutdown_blocking();
    }

    /// Verifies Plan A tool trace presentation in `ChatView`:
    /// - One row per command (`read_file` wrapped in `<external_data>`, plus `shell`),
    /// - Expanding a `read_file` step renders cleanly without leaking `<external_data>` tags,
    /// - Opening full preview on a non-spilled tool call opens `ChatModal::ToolOutput` directly
    ///   with cleaned file contents instead of failing with `NotFound`,
    /// - Attempting to open an out-of-workspace traversal path reports a validation error.
    #[gpui_kit::test]
    fn chat_tool_trace_enveloped_read_file_and_inline_preview_modal(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use spanbay_desktop::core::agent::untrusted::envelope_tags;
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::{AgentMessage, AgentRole, AgentSessionInput};
        use spanbay_desktop::core::model::hub::HubPart;
        use spanbay_desktop::state::format_tool_trace;

        use crate::views::chat::ChatView;

        // `ChatView::new` starts `reload_sessions` on the real `spanbay-core` Tokio runtime, whose
        // completion wakes a GPUI foreground future from a Tokio thread: opt into the parking
        // mode every other real-runtime test here uses, or the scheduler flags that wake.
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = rt.state().settings();
        let folder = std::env::temp_dir().join(format!(
            "spanbay-trace-ui-test-{}",
            spanbay_desktop::core::time::now_ms()
        ));
        std::fs::create_dir_all(&folder).expect("create temp workspace folder");
        std::fs::write(folder.join("Cargo.toml"), "[package]\nname = \"demo\"\n")
            .expect("write Cargo.toml");

        let (open_tag, close_tag) = envelope_tags("read_file");
        let mut numbered = String::new();
        for i in 1..=22 {
            numbered.push_str(&format!("{i:>6}\tfield_{i} = \"val_{i}\"\n"));
        }
        let enveloped_output = format!("{open_tag}\n{numbered}{close_tag}");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Trace test".to_owned()),
                workspace_dir: Some(folder.to_string_lossy().into_owned()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");
        let sid = created.id.clone();

        visual.update(|_, cx| {
            view.update(cx, |chat, cx| {
                chat.thread.session_id = sid.clone();
                chat.session = Some(created.clone());
                chat.thread.messages = vec![
                    AgentMessage {
                        id: "m-assistant-1".to_owned(),
                        session_id: sid.clone(),
                        run_id: Some("r-trace-1".to_owned()),
                        seq: 1,
                        role: AgentRole::Assistant,
                        parts: vec![
                            HubPart::ToolCall {
                                id: "call_read_1".to_owned(),
                                name: "read_file".to_owned(),
                                arguments: r#"{"path":"Cargo.toml"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::ToolCall {
                                id: "call_shell_1".to_owned(),
                                name: "shell".to_owned(),
                                arguments: r#"{"command":"cargo check"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                        ],
                        attachments: Vec::new(),
                        model: Some("test-model".to_owned()),
                        usage: None,
                        partial: false,
                        cost_micro_usd: 0,
                        cost_currency: None,
                        meta: Default::default(),
                        error: None,
                        created_at_ms: 1,
                    },
                    AgentMessage {
                        id: "m-tool-1".to_owned(),
                        session_id: sid.clone(),
                        run_id: Some("r-trace-1".to_owned()),
                        seq: 2,
                        role: AgentRole::Tool,
                        parts: vec![
                            HubPart::ToolResult {
                                call_id: "call_read_1".to_owned(),
                                name: Some("read_file".to_owned()),
                                content: vec![HubPart::text(enveloped_output.clone())],
                                is_error: false,
                            },
                            HubPart::ToolResult {
                                call_id: "call_shell_1".to_owned(),
                                name: Some("shell".to_owned()),
                                content: vec![HubPart::text("Finished dev profile\n")],
                                is_error: false,
                            },
                        ],
                        attachments: Vec::new(),
                        model: None,
                        usage: None,
                        partial: false,
                        cost_micro_usd: 0,
                        cost_currency: None,
                        meta: Default::default(),
                        error: None,
                        created_at_ms: 2,
                    },
                ];
                chat.turn_inputs_version += 1;
                cx.notify();
            });
        });

        // Default state (collapsed) and expanded state both paint cleanly.
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |chat, cx| {
                chat.toggle_trace("call_read_1".to_owned(), cx);
                chat.toggle_trace("call_shell_1".to_owned(), cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // Non-spilled full preview opens cleanly with stripped envelope & plain code.
        let pres = format_tool_trace(
            "read_file",
            r#"{"path":"Cargo.toml"}"#,
            Some(&enveloped_output),
            false,
            false,
            None,
        );
        assert!(pres.can_preview_full);
        assert!(pres.external_isolated);
        visual.update(|window, cx| {
            view.update(cx, |chat, cx| {
                chat.open_tool_output(
                    "call_read_1".to_owned(),
                    "read_file".to_owned(),
                    "Read · Cargo.toml".to_owned(),
                    pres.cleaned_full_output.clone(),
                    false,
                    cx,
                );
            });
            assert!(view.read(cx).review_open);
            assert!(view.read(cx).sidebar_collapsed);
            match view.read(cx).review_tool_output.as_ref() {
                Some(out) => {
                    assert_eq!(out.call_id, "call_read_1");
                    assert!(!out.has_more);
                    assert!(!out.content.contains("<external_data"));
                    assert!(out.content.contains("field_1 = \"val_1\""));
                    assert!(out.content.contains("field_22 = \"val_22\""));
                }
                other => panic!("expected review_tool_output, got {other:?}"),
            }
            assert!(view.read(cx).status_msg.is_none());
            window.refresh();
            window.draw(cx).clear(cx);

            // External open rejects traversal outside workspace without panicking.
            view.update(cx, |chat, cx| {
                chat.open_workspace_file_external("../escape.txt".to_owned(), cx);
            });
        });
        for _ in 0..50 {
            visual.run_until_parked();
            if visual.read(|cx| view.read(cx).status_msg.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|_window, cx| {
            assert!(matches!(
                view.read(cx).status_msg.as_ref(),
                Some((crate::ui::Tone::Danger, _))
            ));
        });
        let _ = std::fs::remove_dir_all(&folder);
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_review_panel_hunk_revert_running_composer_and_density_cycling(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{agent_blob_put_impl, agent_session_create_impl};
        use spanbay_desktop::core::model::agent::{
            AgentRunStatus, AgentSessionInput, FileChange, FileChangeKind, FileChangeStatus,
            QueuedContent,
        };
        use spanbay_desktop::core::model::hub::HubPart;
        use spanbay_desktop::state::TranscriptDensity;
        use spanbay_desktop::state::provisional_run_summary;

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let folder =
            std::env::temp_dir().join(format!("spanbay-rv-ui-test-{}", std::process::id(),));
        let _ = std::fs::remove_dir_all(&folder);
        let ws_dir = folder.join("ws");
        let data_dir = folder.join("data");
        std::fs::create_dir_all(&ws_dir).expect("temp workspace dir");
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        let canonical_ws = ws_dir.canonicalize().unwrap_or_else(|_| ws_dir.clone());
        let before = "line1\nold_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nold_bot\nline12\n";
        let after = "line1\nnew_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nnew_bot\nline12\n";
        std::fs::write(canonical_ws.join("router.rs"), after).expect("write router.rs");
        let rt = Arc::new(
            DesktopRuntime::open_at(&data_dir.join("spanbay.sqlite3")).expect("on-disk runtime"),
        );
        let settings = settings_get_impl(rt.state());
        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Review & Shell Test".into()),
                workspace_dir: Some(canonical_ws.to_string_lossy().into_owned()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");
        let before_sha =
            agent_blob_put_impl(rt.state(), before.as_bytes()).expect("store before blob");
        let after_sha =
            agent_blob_put_impl(rt.state(), after.as_bytes()).expect("compute after sha256");
        let fc = FileChange {
            id: "fc-rv-1".into(),
            session_id: created.id.clone(),
            run_id: "run-rv-1".into(),
            call_id: "call-rv-1".into(),
            path: "router.rs".into(),
            folder: Some(canonical_ws.to_string_lossy().into_owned()),
            kind: FileChangeKind::Edit,
            before_sha256: Some(before_sha),
            after_sha256: Some(after_sha),
            added: 2,
            removed: 2,
            status: FileChangeStatus::Pending,
            created_at_ms: 1000,
        };
        rt.state()
            .db()
            .write(|tx| spanbay_desktop::core::store::agent::insert_file_change(tx, &fc))
            .expect("insert file change");
        let queued = rt
            .state()
            .db()
            .write(|tx| {
                spanbay_desktop::core::store::agent::add_queued_turn(
                    tx,
                    &created.id,
                    &QueuedContent {
                        parts: vec![HubPart::text("initial queued prompt")],
                        skills: Vec::new(),
                        contexts: Vec::new(),
                        board_mode: Default::default(),
                    },
                )
            })
            .expect("add queued turn")
            .expect("queue not full");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        let listed =
            spanbay_desktop::core::app::agent_session_list_impl(rt.state(), None, None, None)
                .expect("list sessions");
        let summary = listed
            .sessions
            .iter()
            .find(|s| s.id == created.id)
            .expect("created session in list");
        assert_eq!((summary.pending_added, summary.pending_removed), (2, 2));
        // 1. Density cycling: Normal -> Verbose -> Compact -> Normal.
        visual.update(|window, cx| {
            assert_eq!(view.read(cx).density, TranscriptDensity::Normal);
            view.update(cx, |v, cx| v.cycle_density(cx));
            assert_eq!(view.read(cx).density, TranscriptDensity::Verbose);
            view.update(cx, |v, cx| v.cycle_density(cx));
            assert_eq!(view.read(cx).density, TranscriptDensity::Compact);
            view.update(cx, |v, cx| v.cycle_density(cx));
            assert_eq!(view.read(cx).density, TranscriptDensity::Normal);
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 2. Review panel open auto-collapses session list and restores on close; width persists.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = created.id.clone();
                v.session = Some(created.clone());
                v.persisted_changes = vec![fc.clone()];
                v.turn_inputs_version += 1;
                v.open_review(Some("router.rs".into()), cx);
            });
            assert!(view.read(cx).review_open);
            assert!(view.read(cx).sidebar_collapsed);
            assert_eq!(
                view.read(cx).review_selected_path.as_deref(),
                Some("router.rs")
            );
            view.update(cx, |v, cx| v.set_review_panel_width(500.0, cx));
            assert_eq!(view.read(cx).review_panel_width, 500.0);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        for _ in 0..30 {
            visual.run_until_parked();
            if visual.read(|cx| view.read(cx).review_diff_cache.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        // 3. Per-hunk revert action reverts hunk 0 while preserving hunk 1.
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.revert_change_hunk("fc-rv-1".into(), 0, cx);
            });
        });
        for _ in 0..40 {
            visual.run_until_parked();
            if visual.read(|cx| {
                view.read(cx)
                    .persisted_changes
                    .first()
                    .is_some_and(|c| c.added == 1 && c.removed == 1)
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let disk_after_hunk =
            std::fs::read_to_string(canonical_ws.join("router.rs")).expect("read router.rs");
        assert!(disk_after_hunk.contains("old_top\n") && disk_after_hunk.contains("new_bot\n"));

        // 3b. Two changes on one file in the same turn: Net diff hides per-hunk revert while
        //     PerEdit enables it for the latest change; deleted files never show per-hunk revert.
        let fc_second = FileChange {
            id: "fc-rv-2".into(),
            created_at_ms: 1001,
            ..fc.clone()
        };
        let fc_deleted = FileChange {
            id: "fc-rv-del".into(),
            path: "removed.rs".into(),
            after_sha256: None,
            added: 0,
            removed: 5,
            created_at_ms: 1002,
            ..fc.clone()
        };
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.persisted_changes = vec![fc_deleted.clone(), fc_second.clone(), fc.clone()];
                v.turn_inputs_version += 1;
                v.set_review_diff_mode(crate::views::chat::ReviewDiffMode::Net, cx);
            });
            assert!(!view.read(cx).can_revert_hunk_in_current_view("router.rs"));
            assert!(!view.read(cx).can_revert_hunk_in_current_view("removed.rs"));
            view.update(cx, |v, cx| {
                v.set_review_diff_mode(crate::views::chat::ReviewDiffMode::PerEdit, cx);
            });
            assert!(view.read(cx).can_revert_hunk_in_current_view("router.rs"));
            assert!(!view.read(cx).can_revert_hunk_in_current_view("removed.rs"));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.update(|window, cx| {
            view.update(cx, |v, cx| v.close_review(cx));
            assert!(!view.read(cx).review_open);
            assert!(!view.read(cx).sidebar_collapsed);
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 4. Running composer shows Stop and queue/steer + editable queue item.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.active_run = Some(provisional_run_summary(
                    "run-rv-1".into(),
                    created.id.clone(),
                    AgentRunStatus::Running,
                    None,
                    None,
                    2,
                ));
                v.thread.queued_turns = vec![queued.clone()];
                v.begin_edit_queued_turn(queued.id.clone(), window, cx);
            });
            assert!(view.read(cx).is_run_active());
            assert_eq!(
                view.read(cx).editing_queue_id.as_deref(),
                Some(queued.id.as_str())
            );
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value("updated queued prompt", window, cx));
                v.save_edited_queued_turn(window, cx);
            });
        });
        for _ in 0..30 {
            visual.run_until_parked();
            if visual.read(|cx| {
                view.read(cx).thread.queued_turns.first().is_some_and(|q| {
                    q.parts.iter().any(|p| {
                        matches!(p, HubPart::Text { text, .. } if text == "updated queued prompt")
                    })
                })
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(visual.read(|cx| view.read(cx).editing_queue_id.is_none()));

        let _ = std::fs::remove_dir_all(&folder);
        rt.shutdown_blocking();
    }

    /// W1 headless verification:
    /// 1. Finished older turns auto-collapse while the latest turn stays expanded, and
    ///    `toggle_turn_fold` toggles collapsed/expanded state cleanly.
    /// 2. Consecutive read-only calls (`read_file` + `grep`) merge into one `ExploreGroup`,
    ///    while `todo_write` is silenced from the stream.
    /// 3. Non-zero exit code / failed tool calls auto-expand (`is_tool_call_expanded`) and
    ///    prevent turn auto-collapse even in `Compact` mode.
    /// 4. Deny-with-feedback on the inline approval card (`Tab` -> type feedback -> `submit_deny`)
    ///    sends `ApprovalDecision::Deny` with the user's feedback reason to the model.
    #[gpui_kit::test]
    fn chat_turn_fold_explore_merge_failure_auto_expand_and_deny_with_feedback(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::approvals::RuleContext;
        use spanbay_desktop::core::model::agent::{
            AgentMessage, AgentRole, AgentSessionInput, ApprovalDecision, ApprovalScope,
            LiveApprovalRequest, RiskLevel, ToolCallStatus, ToolClass,
        };
        use spanbay_desktop::core::model::hub::HubPart;
        use spanbay_desktop::state::TranscriptDensity as Density;
        use spanbay_desktop::state::{
            LiveApproval, LiveToolMeta, ThreadTurnEntry, TurnActivityItem,
        };

        use crate::views::chat::ChatView;
        use crate::views::chat::thread::is_turn_collapsed;
        use crate::views::chat::trace::is_tool_call_expanded;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::app::actions::bind_app_shortcuts(&std::collections::BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        for _ in 0..20 {
            visual.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let session =
            agent_session_create_impl(rt.state(), AgentSessionInput::default()).expect("session");
        let sid = session.id.clone();

        let mk_msg = |id: &str, seq: i64, role: AgentRole, parts: Vec<HubPart>| AgentMessage {
            id: id.to_owned(),
            session_id: sid.clone(),
            run_id: Some("r-w1".to_owned()),
            seq,
            role,
            parts,
            attachments: Vec::new(),
            model: Some("deepseek/deepseek-v4-pro".to_owned()),
            usage: None,
            partial: false,
            cost_micro_usd: 0,
            cost_currency: Some("USD".to_owned()),
            meta: Default::default(),
            error: None,
            created_at_ms: seq * 1_000,
        };

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = sid.clone();
                v.session = Some(session.clone());
                // Turn 1 (older finished turn): 2 consecutive read-only calls + 1 todo_write + answer.
                // Turn 2 (latest turn): 1 successful shell + 1 failed shell (exit 101) + answer.
                v.thread.messages = vec![
                    mk_msg("u-1", 1, AgentRole::User, vec![HubPart::text("Explore repo")]),
                    mk_msg(
                        "a-1",
                        2,
                        AgentRole::Assistant,
                        vec![
                            HubPart::ToolCall {
                                id: "c-todo-1".to_owned(),
                                name: "todo_write".to_owned(),
                                arguments: r#"{"todos":[{"id":"1","content":"Read","status":"completed"}]}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::ToolCall {
                                id: "c-read-1".to_owned(),
                                name: "read_file".to_owned(),
                                arguments: r#"{"path":"src/router.rs"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::ToolCall {
                                id: "c-read-1-dup".to_owned(),
                                name: "read_file".to_owned(),
                                arguments: r#"{"path":"src/router.rs"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::ToolCall {
                                id: "c-read-2".to_owned(),
                                name: "read_file".to_owned(),
                                arguments: r#"{"path":"src/limits.rs"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::ToolCall {
                                id: "c-grep-1".to_owned(),
                                name: "grep".to_owned(),
                                arguments: r#"{"pattern":"429"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::text("Explored router.rs."),
                        ],
                    ),
                    mk_msg(
                        "t-1",
                        3,
                        AgentRole::Tool,
                        vec![
                            HubPart::ToolResult {
                                call_id: "c-todo-1".to_owned(),
                                name: Some("todo_write".to_owned()),
                                content: vec![HubPart::text("ok")],
                                is_error: false,
                            },
                            HubPart::ToolResult {
                                call_id: "c-read-1".to_owned(),
                                name: Some("read_file".to_owned()),
                                content: vec![HubPart::text("1\tfn router() {}")],
                                is_error: false,
                            },
                            HubPart::ToolResult {
                                call_id: "c-read-1-dup".to_owned(),
                                name: Some("read_file".to_owned()),
                                content: vec![HubPart::text("1\tfn router() {}")],
                                is_error: false,
                            },
                            HubPart::ToolResult {
                                call_id: "c-read-2".to_owned(),
                                name: Some("read_file".to_owned()),
                                content: vec![HubPart::text("1\tconst MAX: u32 = 15;")],
                                is_error: false,
                            },
                            HubPart::ToolResult {
                                call_id: "c-grep-1".to_owned(),
                                name: Some("grep".to_owned()),
                                content: vec![HubPart::text("src/router.rs:1: 429")],
                                is_error: false,
                            },
                        ],
                    ),
                    mk_msg("u-2", 4, AgentRole::User, vec![HubPart::text("Run tests")]),
                    mk_msg(
                        "a-2",
                        5,
                        AgentRole::Assistant,
                        vec![
                            HubPart::ToolCall {
                                id: "c-sh-ok".to_owned(),
                                name: "shell".to_owned(),
                                arguments: r#"{"command":"cargo test router"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::ToolCall {
                                id: "c-sh-fail".to_owned(),
                                name: "shell".to_owned(),
                                arguments: r#"{"command":"cargo build --offline"}"#.to_owned(),
                                signature: None,
                                origin: None,
                            },
                            HubPart::text("Offline build failed."),
                        ],
                    ),
                    mk_msg(
                        "t-2",
                        6,
                        AgentRole::Tool,
                        vec![
                            HubPart::ToolResult {
                                call_id: "c-sh-ok".to_owned(),
                                name: Some("shell".to_owned()),
                                content: vec![HubPart::text("test result: ok.")],
                                is_error: false,
                            },
                            HubPart::ToolResult {
                                call_id: "c-sh-fail".to_owned(),
                                name: Some("shell".to_owned()),
                                content: vec![HubPart::text("error: offline")],
                                is_error: true,
                            },
                        ],
                    ),
                ];
                v.thread.live_tool_meta.insert(
                    "c-sh-ok".to_owned(),
                    LiveToolMeta {
                        status: ToolCallStatus::Ok,
                        duration_ms: 800,
                        exit_code: Some(0),
                        link: None,
                    },
                );
                v.thread.live_tool_meta.insert(
                    "c-sh-fail".to_owned(),
                    LiveToolMeta {
                        status: ToolCallStatus::Error,
                        duration_ms: 3400,
                        exit_code: Some(101),
                        link: None,
                    },
                );
                v.turn_inputs_version += 1;
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);

            // Verify Turn 1 (older turn) auto-collapsed, ExploreGroup merged, and todo_write hidden.
            let entries = view.read(cx).cached_turn_entries();
            assert_eq!(entries.len(), 4);
            let ThreadTurnEntry::AssistantTurn(turn1) = &entries[1] else {
                panic!("expected AssistantTurn 1");
            };
            assert!(is_turn_collapsed(view.read(cx), turn1));
            assert_eq!(turn1.totals.hidden_todo_count, 1);
            assert_eq!(turn1.spine.len(), 1, "read_file + grep merged into 1 ExploreGroup and todo_write hidden");
            match &turn1.spine[0] {
                TurnActivityItem::ExploreGroup(eg) => {
                    assert_eq!(eg.files_read, 2, "duplicate read of src/router.rs deduplicated");
                    assert_eq!(eg.searches_run, 1);
                    assert_eq!(eg.items.len(), 2, "consecutive reads merged into 1 sub-row");
                    assert_eq!(eg.items[0].pres.target, "router.rs, limits.rs");
                }
                other => panic!("expected ExploreGroup, got {other:?}"),
            }

            // Toggle Turn 1 expanded -> collapsed.
            let t1_id = turn1.turn_id.clone();
            view.update(cx, |v, cx| v.toggle_turn_fold(t1_id.clone(), cx));
            assert!(!is_turn_collapsed(view.read(cx), turn1));
            window.refresh();
            window.draw(cx).clear(cx);
            view.update(cx, |v, cx| v.toggle_turn_fold(t1_id, cx));
            assert!(is_turn_collapsed(view.read(cx), turn1));

            // Verify Turn 2 (failure auto-expand): exit 0 shell is collapsed, exit 101 shell is auto-expanded,
            // and even in Compact density mode a turn with a failure does not auto-collapse.
            view.update(cx, |v, cx| v.set_density(Density::Compact, cx));
            let entries_compact = view.read(cx).cached_turn_entries();
            let ThreadTurnEntry::AssistantTurn(turn2) = &entries_compact[3] else {
                panic!("expected AssistantTurn 2");
            };
            assert!(!is_turn_collapsed(view.read(cx), turn2));
            match (&turn2.spine[0], &turn2.spine[1]) {
                (TurnActivityItem::ToolCall(sh_ok), TurnActivityItem::ToolCall(sh_fail)) => {
                    assert!(!is_tool_call_expanded(view.read(cx), sh_ok));
                    assert!(is_tool_call_expanded(view.read(cx), sh_fail));
                }
                other => panic!("expected two shell ToolCalls, got {other:?}"),
            }
        });

        // 4. Deny with feedback: Tab on focused approval card opens deny_reason_input, typing
        //    feedback and submitting records ApprovalDecision::Deny with the feedback message.
        let _ticket = rt
            .state()
            .agent
            .approvals
            .register(
                PendingApprovalSummary {
                    run_id: "r-deny-fb".to_owned(),
                    session_id: sid.clone(),
                    call_id: "call-deny-fb".to_owned(),
                    tool: "shell".to_owned(),
                    reason: "mode".to_owned(),
                    preview: None,
                    requested_ms: 1_000,
                    risk: "medium".to_owned(),
                    summary: "Run cargo test".to_owned(),
                    full_text: None,
                    card: None,
                },
                RuleContext {
                    session_id: sid.clone(),
                    workspace_dir: None,
                    tool: "shell".to_owned(),
                    pattern: Some("cargo test *".to_owned()),
                    offered: vec![ApprovalScope::Once, ApprovalScope::Session],
                },
            )
            .expect("register approval ticket");

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.pending_approvals = vec![LiveApproval::new(
                    "r-deny-fb".to_owned(),
                    "call-deny-fb".to_owned(),
                    "shell".to_owned(),
                    LiveApprovalRequest {
                        arguments: r#"{"command":"cargo test"}"#.to_owned(),
                        class: ToolClass::Exec,
                        read_only: false,
                        destructive: false,
                        reason: "mode".to_owned(),
                        preview: None,
                        risk: RiskLevel::Medium,
                        summary: "Run cargo test".to_owned(),
                        full_text: None,
                        card: None,
                        requested_at_ms: 1_000,
                    },
                )];
                window.focus(&v.approval_focus, cx);
                cx.notify();
            });
            window.refresh();
        });
        visual.simulate_keystrokes("tab");
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(
                view.read(cx).active_deny_reason_call(),
                Some("call-deny-fb"),
                "Tab on approval card must open the deny feedback input"
            );
            view.update(cx, |v, cx| {
                v.set_deny_reason_text("Only run router unit tests first", window, cx);
                v.submit_deny(cx);
            });
        });
        for _ in 0..40 {
            visual.run_until_parked();
            if visual.read(|cx| view.read(cx).last_approval_notice.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.read(|cx| {
            let notice = view
                .read(cx)
                .last_approval_notice
                .as_ref()
                .expect("deny-with-feedback notice recorded");
            assert_eq!(notice.decision, ApprovalDecision::Deny);
            assert_eq!(
                notice.reason.as_deref(),
                Some("Only run router unit tests first")
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn flow_graph_step_click_and_drag_discrimination(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::flow_new;
        use spanbay_desktop::core::model::factories::flow_step_new;
        use spanbay_desktop::state::FlowViewMode;

        use crate::views::flows::FlowsView;
        use gpui_kit::{Modifiers, MouseButton, point, px};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-flow-drag".into(), "Flow Drag WS".into())
            .expect("create workspace");
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(|window, cx| FlowsView::new(None, window, cx));
        visual.run_until_parked();

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                let mut flow = flow_new(rt.state(), "ws-flow-drag").expect("create flow");
                let mut s1 = flow_step_new(&flow);
                s1.id = "s1".to_owned();
                s1.name = "Auth".to_owned();
                s1.position = 0;
                let mut s2 = flow_step_new(&flow);
                s2.id = "s2".to_owned();
                s2.name = "Verify".to_owned();
                s2.position = 1;
                flow.steps = vec![s1, s2];
                v.draft = Some(flow);
                // Without a workspace Flows shows only the no-workspace page.
                v.workspace_id = Some("ws-flow-drag".to_owned());
                v.view_mode = FlowViewMode::Graph;
                v.selected_step_id = None;
                v.inspector_open = false;
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 1. Plain click on `s1`: selects step, clears drag_state; subsequent unpressed move
        //    does not pin or reposition `s1`.
        let s1_center = test_bounds(visual, "flow-gnode-s1")
            .expect("flow-gnode-s1 bounds")
            .center();
        visual.simulate_mouse_down(s1_center, MouseButton::Left, Modifiers::none());
        visual.simulate_mouse_up(s1_center, MouseButton::Left, Modifiers::none());

        visual.update(|window, cx| {
            let v = view.read(cx);
            assert_eq!(v.selected_step_id.as_deref(), Some("s1"));
            assert!(v.drag_state.is_none());
            assert!(
                v.draft
                    .as_ref()
                    .is_some_and(|f| f.options.pinned_positions.is_empty())
            );
            window.refresh();
            window.draw(cx).clear(cx);
        });

        visual.simulate_mouse_move(
            s1_center + point(px(64.0), px(40.0)),
            None,
            Modifiers::none(),
        );
        visual.update(|window, cx| {
            let v = view.read(cx);
            assert!(
                v.draft
                    .as_ref()
                    .is_some_and(|f| f.options.pinned_positions.is_empty())
            );
            assert!(v.drag_state.is_none());
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 2. Drag `s2` beyond threshold: pins `s2` without changing selection from `s1`.
        let s2_center = test_bounds(visual, "flow-gnode-s2")
            .expect("flow-gnode-s2 bounds")
            .center();
        let drag_target = s2_center + point(px(52.0), px(36.0));
        visual.simulate_mouse_down(s2_center, MouseButton::Left, Modifiers::none());
        visual.simulate_mouse_move(drag_target, MouseButton::Left, Modifiers::none());
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_mouse_up(drag_target, MouseButton::Left, Modifiers::none());

        visual.read(|cx| {
            let v = view.read(cx);
            assert!(v.drag_state.is_none());
            assert_eq!(v.selected_step_id.as_deref(), Some("s1"));
            assert!(
                v.draft
                    .as_ref()
                    .is_some_and(|f| f.options.pinned_positions.contains_key("s2"))
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn window_close_guard_checks_unsaved_edits_and_running_services_before_quitting(
        cx: &mut TestAppContext,
    ) {
        use std::sync::atomic::Ordering;

        use spanbay_desktop::core::app::mock_server_new;
        use spanbay_desktop::core::app::{mock_server_save_impl, mock_server_start_impl};
        use spanbay_desktop::core::model::settings::Language;

        use crate::ui::apply_language;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let _ = workspace_create_impl(
            rt.state(),
            "ws-quit-guard".into(),
            "Quit Guard Workspace".into(),
        );
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        let host_for_test = Arc::clone(&host);

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
            apply_language(Language::ZhCn, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        // 1. Idle & clean: close check passes immediately and arms allow_close.
        visual.update(|window, cx| {
            let allowed = shell.update(cx, |s, cx| s.handle_window_close_request(window, cx));
            assert!(allowed, "idle close should proceed without confirmation");
            assert!(!shell.read(cx).is_quit_confirm_open());
            assert!(shell.read(cx).allow_close_flag().load(Ordering::SeqCst));
            // Reset allow_close for subsequent blocker scenarios in this same window.
            shell
                .read(cx)
                .allow_close_flag()
                .store(false, Ordering::SeqCst);
        });

        // 2. Unsaved environment edits: close check blocks with destructive modal, Esc/cancel
        //    dismisses without quitting, and rendering succeeds in both zh-CN and en.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Environments, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                let env = s
                    .modules
                    .environments
                    .as_ref()
                    .expect("mounted EnvironmentsView");
                env.update(cx, |e, _| {
                    e.env_dirty = true;
                    e.env_draft_name = "Production".to_owned();
                });
            });
            let allowed = shell.update(cx, |s, cx| s.handle_window_close_request(window, cx));
            assert!(!allowed, "unsaved environment must block silent close");
            assert!(shell.read(cx).is_quit_confirm_open());
            assert!(
                shell
                    .read(cx)
                    .quit_confirm
                    .as_ref()
                    .expect("quit_confirm state")
                    .is_destructive()
            );
            assert!(!shell.read(cx).allow_close_flag().load(Ordering::SeqCst));
            window.refresh();
            window.draw(cx).clear(cx);

            apply_language(Language::En, cx);
            window.refresh();
            window.draw(cx).clear(cx);

            // Canceling dismisses modal and leaves allow_close unarmed.
            assert!(shell.update(cx, |s, cx| s.dismiss_quit_confirm(cx)));
            assert!(!shell.read(cx).is_quit_confirm_open());
            assert!(!shell.read(cx).allow_close_flag().load(Ordering::SeqCst));

            // Clear dirty flag so the next case tests resident services only.
            shell.update(cx, |s, cx| {
                let env = s
                    .modules
                    .environments
                    .as_ref()
                    .expect("mounted EnvironmentsView");
                env.update(cx, |e, _| {
                    e.env_dirty = false;
                });
            });
        });

        // 3. Resident service only (running Mock server): close check blocks with non-destructive
        //    service confirmation; confirming arms allow_close and clears the modal.
        let srv = mock_server_new(rt.state(), "ws-quit-guard").expect("new mock server");
        let srv_id = srv.id.clone();
        mock_server_save_impl(rt.state(), srv).expect("save mock server");
        mock_server_start_impl(rt.state(), "ws-quit-guard".into(), srv_id)
            .expect("start mock server");

        visual.update(|window, cx| {
            let allowed = shell.update(cx, |s, cx| s.handle_window_close_request(window, cx));
            assert!(!allowed, "running mock server must prompt before quitting");
            let state = shell
                .read(cx)
                .quit_confirm
                .as_ref()
                .expect("quit_confirm for running mock");
            assert!(!state.is_destructive());
            assert_eq!(state.running_work.mock_servers, 1);
            window.refresh();
            window.draw(cx).clear(cx);

            shell.update(cx, |s, cx| s.confirm_quit(cx));
            assert!(!shell.read(cx).is_quit_confirm_open());
            assert!(shell.read(cx).allow_close_flag().load(Ordering::SeqCst));

            // 4. OS termination signal (HostWindow::terminate / SIGTERM) clears any open modal,
            //    flushes drafts, and arms allow_close cleanly without prompting again.
            shell
                .read(cx)
                .allow_close_flag()
                .store(false, Ordering::SeqCst);
            let allowed = shell.update(cx, |s, cx| s.handle_window_close_request(window, cx));
            assert!(!allowed);
            assert!(shell.read(cx).is_quit_confirm_open());
        });

        spanbay_desktop::services::HostWindow::terminate(host_for_test.as_ref());
        for _ in 0..100 {
            visual.run_until_parked();
            if visual.update(|_, cx| shell.read(cx).allow_close_flag().load(Ordering::SeqCst)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|_, cx| {
            assert!(!shell.read(cx).is_quit_confirm_open());
            assert!(
                shell.read(cx).allow_close_flag().load(Ordering::SeqCst),
                "HostWindow::terminate must bypass confirmation modal and arm allow_close"
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn global_context_profiles_vault_inline_dotenv_and_unsaved_guard_lifecycle(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::llm_provider_save_impl;
        use spanbay_desktop::core::llm::providers::Provider;
        use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol, ProviderEndpoint};
        use spanbay_desktop::core::model::settings::Language;
        use spanbay_desktop::core::model::{EnvColor, ProfileProxyMode};
        use spanbay_desktop::state::NavModule;

        use crate::ui::apply_language;
        use crate::views::environments::state::{
            EditableVarRow, EnvModal, EnvResourceTab, PendingNavTransition, VarEditTarget,
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-global-ui".into(), "Global UI WS".into())
            .expect("create ws");
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
            apply_language(Language::ZhCn, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // Mount EnvironmentsView inside AppShell.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Environments, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            wait_for(visual, &|cx| shell.read(cx).modules.environments.is_some()),
            "EnvironmentsView should mount"
        );
        let env_view = visual.update(|_, cx| {
            shell
                .read(cx)
                .modules
                .environments
                .clone()
                .expect("mounted EnvironmentsView")
        });

        // 1. Create, configure, save, and activate a Global Profile; verify AppShell titlebar sync.
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.open_create_profile_modal(window, cx);
                v.new_profile_name_input
                    .update(cx, |s, cx| s.set_value("Office VPN", window, cx));
                v.create_profile_from_modal(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                env_view.read(cx).global_profiles.len() == 1
                    && env_view.read(cx).selected_profile_id.is_some()
            }),
            "Global Profile should be created and selected"
        );
        let prof_id = visual.update(|_, cx| {
            env_view
                .read(cx)
                .selected_profile_id
                .clone()
                .expect("selected profile id")
        });
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.profile_draft_color = EnvColor::Teal;
                v.profile_draft_proxy_mode = ProfileProxyMode::Custom;
                v.profile_proxy_input
                    .update(cx, |s, cx| s.set_value("http://127.0.0.1:8888", window, cx));
                v.profile_draft_vars.push(EditableVarRow {
                    id: None,
                    key: "API_HOST".into(),
                    value: Some("https://vpn.internal".into()),
                    local_value: None,
                    is_secret: false,
                    has_secret: false,
                    secret_hint: None,
                    enabled: true,
                    note: "corp".into(),
                });
                v.save_profile(false, cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = env_view.read(cx);
                !v.profile_dirty
                    && v.global_profiles
                        .iter()
                        .any(|p| p.id == prof_id && p.proxy_url == "http://127.0.0.1:8888")
            }),
            "Global Profile edits should persist"
        );
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| v.activate_profile(Some(prof_id.clone()), cx));
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                shell.read(cx).global_context.as_ref().is_some_and(|snap| {
                    snap.active_profile.as_ref().map(|p| p.id.as_str()) == Some(prof_id.as_str())
                        && snap.effective_proxy == "http://127.0.0.1:8888"
                })
            }),
            "Activating a Global Profile must sync AppShell.global_context via GlobalContextChanged"
        );
        // Draw titlebar pill + Global Profiles panel in both zh-CN and en.
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            apply_language(Language::En, cx);
            window.refresh();
            window.draw(cx).clear(cx);
            apply_language(Language::ZhCn, cx);
        });

        // 2. Global Vault: add plain + secret vars, link a Provider via {{global.RELAY_URL}},
        //    verify static reference count & host-change confirmation modal.
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.open_resource_tab(EnvResourceTab::GlobalVault, cx);
                v.app_globals_draft.push(EditableVarRow {
                    id: None,
                    key: "RELAY_URL".into(),
                    value: Some("https://relay-a.example.com".into()),
                    local_value: None,
                    is_secret: false,
                    has_secret: false,
                    secret_hint: None,
                    enabled: true,
                    note: String::new(),
                });
                v.app_globals_draft.push(EditableVarRow {
                    id: None,
                    key: "RELAY_KEY".into(),
                    value: Some("sk-global-secret-1234".into()),
                    local_value: None,
                    is_secret: true,
                    has_secret: true,
                    secret_hint: None,
                    enabled: true,
                    note: String::new(),
                });
                v.save_app_globals(false, cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = env_view.read(cx);
                !v.app_globals_dirty
                    && v.app_globals_dto.as_ref().is_some_and(|dto| {
                        dto.variables.iter().any(|var| {
                            var.key == "RELAY_KEY"
                                && var.is_secret
                                && var.has_secret
                                && var.value.is_none()
                        })
                    })
            }),
            "Global Vault secret must persist redacted (has_secret=true, value=None)"
        );

        llm_provider_save_impl(
            rt.state(),
            Provider {
                name: "GlobalRefRelay".to_owned(),
                category: "custom".to_owned(),
                base_url: "{{global.RELAY_URL}}".to_owned(),
                auth: AuthStyle::Bearer,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".to_owned(),
                    auth: None,
                    url_mode: Default::default(),
                    enabled: true,
                }],
                ..Provider::default()
            },
        )
        .expect("seed provider referencing global var");

        visual.update(|_, cx| {
            env_view.update(cx, |v, cx| v.reload_global_context(cx));
        });
        assert!(
            wait_for(visual, &|cx| {
                env_view
                    .read(cx)
                    .app_globals_dto
                    .as_ref()
                    .and_then(|dto| dto.references.get("RELAY_URL"))
                    .is_some_and(|u| u.total >= 1 && !u.providers.is_empty())
            }),
            "Global Vault must report static Provider reference count for RELAY_URL"
        );

        // Changing RELAY_URL host without confirmation must trigger ConfirmGlobalHostChange modal.
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                if let Some(row) = v
                    .app_globals_draft
                    .iter_mut()
                    .find(|r| r.key == "RELAY_URL")
                {
                    row.value = Some("https://relay-b.example.org".into());
                }
                v.app_globals_dirty = true;
                v.save_app_globals(false, cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| {
                matches!(
                    env_view.read(cx).active_modal,
                    Some(EnvModal::ConfirmGlobalHostChange { for_profile: false })
                )
            }),
            "Changing host of a Provider-referenced global var must require confirmation"
        );
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            env_view.update(cx, |v, cx| v.save_app_globals(true, cx));
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = env_view.read(cx);
                !v.app_globals_dirty && v.active_modal.is_none()
            }),
            "Confirming host change must save Global Vault and close modal"
        );

        // 3. Inline editing, Local Override, Bulk `.env` apply, 3-way unsaved guard & Cmd+S save.
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.open_resource_tab(EnvResourceTab::Environments, cx);
                v.create_env(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| env_view.read(cx).environments.len() == 1),
            "workspace env should be created"
        );
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.env_draft_vars.push(EditableVarRow {
                    id: None,
                    key: "BASE_URL".into(),
                    value: Some("https://dev.example.com".into()),
                    local_value: None,
                    is_secret: false,
                    has_secret: false,
                    secret_hint: None,
                    enabled: true,
                    note: String::new(),
                });
                v.start_inline_edit(VarEditTarget::WorkspaceEnv, 0, window, cx);
                v.inline_val_input.update(cx, |s, cx| {
                    s.set_value("https://dev2.example.com", window, cx)
                });
                v.inline_local_input
                    .update(cx, |s, cx| s.set_value("http://127.0.0.1:4000", window, cx));
                v.commit_inline_edit(cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.update(|_, cx| {
            let v = env_view.read(cx);
            assert!(v.env_dirty);
            assert_eq!(
                v.env_draft_vars[0].value.as_deref(),
                Some("https://dev2.example.com")
            );
            assert_eq!(
                v.env_draft_vars[0].local_value.as_deref(),
                Some("http://127.0.0.1:4000")
            );
        });

        // Bulk `.env` mode with auto-secret marking.
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.enter_dotenv_mode(VarEditTarget::WorkspaceEnv, window, cx);
                v.dotenv_editor.update(cx, |ed, cx| {
                    ed.set_value(
                        "BASE_URL=https://dev2.example.com\nAPI_TOKEN=tok-9999\n",
                        window,
                        cx,
                    );
                });
                v.dotenv_secret_keys.insert("API_TOKEN".to_owned());
                v.apply_dotenv_to_draft(VarEditTarget::WorkspaceEnv, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.update(|_, cx| {
            let v = env_view.read(cx);
            assert!(!v.dotenv_mode);
            let base = v
                .env_draft_vars
                .iter()
                .find(|r| r.key == "BASE_URL")
                .expect("BASE_URL preserved");
            assert_eq!(
                base.local_value.as_deref(),
                Some("http://127.0.0.1:4000"),
                "applying plain .env must preserve existing local_value override"
            );
            let tok = v
                .env_draft_vars
                .iter()
                .find(|r| r.key == "API_TOKEN")
                .expect("API_TOKEN added");
            assert!(tok.is_secret && tok.has_secret);
        });

        // 3-way unsaved guard blocks transition while dirty; save_active_draft persists cleanly.
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.request_transition(
                    PendingNavTransition::ResourceTab(EnvResourceTab::Globals),
                    cx,
                );
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.update(|_, cx| {
            assert!(
                matches!(
                    env_view.read(cx).active_modal,
                    Some(EnvModal::UnsavedGuard { .. })
                ),
                "dirty draft transition must open 3-way UnsavedGuard modal"
            );
        });
        visual.update(|window, cx| {
            env_view.update(cx, |v, cx| {
                v.active_modal = None;
                v.save_active_draft(cx);
            });
            window.refresh();
        });
        assert!(
            wait_for(visual, &|cx| !env_view.read(cx).env_dirty),
            "save_active_draft (Cmd+S path) must persist dirty environment"
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn workspace_switch_with_unsaved_edits_asks_first_and_confirm_switches(
        cx: &mut TestAppContext,
    ) {
        use std::sync::atomic::Ordering;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let ws_a = workspace_create_impl(rt.state(), "ws-guard-a".into(), "Alpha".into())
            .expect("ws alpha");
        let ws_b =
            workspace_create_impl(rt.state(), "ws-guard-b".into(), "Beta".into()).expect("ws beta");
        let (a, b) = (ws_a.id.as_str().to_owned(), ws_b.id.as_str().to_owned());
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");

        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.switch_workspace(a.clone(), cx);
                s.navigate(NavModule::Environments, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        // An unsaved environment draft blocks a silent switch; the draft and workspace stay.
        visual.update(|window, cx| {
            let switched = shell.update(cx, |s, cx| {
                let env = s
                    .modules
                    .environments
                    .clone()
                    .expect("mounted EnvironmentsView");
                env.update(cx, |e, _| {
                    e.env_dirty = true;
                    e.env_draft_name = "Draft".to_owned();
                });
                s.request_switch_workspace(b.clone(), None, window, cx)
            });
            assert!(
                !switched,
                "unsaved edits must not be discarded by a workspace switch"
            );
            let s = shell.read(cx);
            assert_eq!(s.state.active_workspace_id.as_deref(), Some(a.as_str()));
            let guard = s.quit_confirm.as_ref().expect("switch guard dialog");
            assert_eq!(
                guard.switch_to.as_ref().map(|w| w.workspace_id.as_str()),
                Some(b.as_str())
            );
            assert!(guard.is_destructive());
            assert!(
                s.modules
                    .environments
                    .as_ref()
                    .is_some_and(|e| e.read(cx).env_dirty)
            );
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // Cancel changes nothing.
        visual.update(|_, cx| {
            assert!(shell.update(cx, |s, cx| s.dismiss_quit_confirm(cx)));
            assert_eq!(
                shell.read(cx).state.active_workspace_id.as_deref(),
                Some(a.as_str())
            );
        });

        // Confirming performs the switch and never arms quitting.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                assert!(!s.request_switch_workspace(b.clone(), None, window, cx));
                s.confirm_guard_dialog(window, cx);
            });
            let s = shell.read(cx);
            assert!(s.quit_confirm.is_none());
            assert_eq!(s.state.active_workspace_id.as_deref(), Some(b.as_str()));
            assert!(!s.allow_close_flag().load(Ordering::SeqCst));
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn active_environment_single_source_workspace_persistence_flows_and_quick_edit(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::{
            SaveEnvironmentInput, VariableScope, environment_save_impl,
        };
        use spanbay_desktop::core::model::EnvColor;
        use spanbay_desktop::state::NavModule;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        let ws_a = workspace_create_impl(rt.state(), "ws-sync-a".into(), "Alpha".into())
            .expect("ws alpha");
        let ws_b =
            workspace_create_impl(rt.state(), "ws-sync-b".into(), "Beta".into()).expect("ws beta");
        let mk_env = |id: &str, ws: &str, name: &str, color: EnvColor| {
            environment_save_impl(
                rt.state(),
                SaveEnvironmentInput {
                    id: id.into(),
                    workspace_id: ws.into(),
                    name: name.into(),
                    color: Some(color),
                    proxy_url: None,
                    variables: Vec::new(),
                    confirm_before_send: Some(false),
                    confirm_safe_methods: Some(false),
                    declared_hosts: Some(Vec::new()),
                    base_revision: None,
                },
            )
            .expect("seed env")
        };
        let env_a_dev = mk_env("env-a-dev", ws_a.id.as_str(), "Dev", EnvColor::Green);
        let env_a_prod = mk_env("env-a-prod", ws_a.id.as_str(), "Prod", EnvColor::Red);
        let env_b_stg = mk_env("env-b-stg", ws_b.id.as_str(), "Staging", EnvColor::Amber);
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // Mount Requests, Environments, and Flows modules.
        for module in [
            NavModule::Requests,
            NavModule::Environments,
            NavModule::Flows,
        ] {
            visual.update(|window, cx| {
                shell.update(cx, |s, cx| s.navigate(module, cx));
                window.refresh();
                window.draw(cx).clear(cx);
            });
            visual.run_until_parked();
        }

        // Switch to Alpha and set active env to Prod -> all three modules sync immediately.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.switch_workspace(ws_a.id.as_str().to_owned(), cx);
                s.set_active_environment(Some(env_a_prod.id.clone()), cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.update(|_, cx| {
            let s = shell.read(cx);
            assert_eq!(s.state.active_environment_id.as_deref(), Some("env-a-prod"));
            assert_eq!(
                s.local_ui
                    .active_environment_for(ws_a.id.as_str())
                    .as_deref(),
                Some("env-a-prod")
            );
            assert_eq!(
                s.modules
                    .requests
                    .as_ref()
                    .expect("req")
                    .read(cx)
                    .active_env_id
                    .as_deref(),
                Some("env-a-prod")
            );
            assert_eq!(
                s.modules
                    .environments
                    .as_ref()
                    .expect("env")
                    .read(cx)
                    .active_env_id
                    .as_deref(),
                Some("env-a-prod")
            );
            let fl = s.modules.flows.as_ref().expect("flows").read(cx);
            assert!(!fl.env_pinned);
            assert_eq!(fl.selected_env_id.as_deref(), Some("env-a-prod"));
        });

        // Pin Flows to Dev -> switching workspace active env does NOT override pinned Flows.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                let fl = s.modules.flows.as_ref().expect("flows");
                fl.update(cx, |f, cx| {
                    f.env_pinned = true;
                    f.selected_env_id = Some(env_a_dev.id.clone());
                    cx.notify();
                });
                s.set_active_environment(None, cx);
            });
            window.refresh();
        });
        visual.update(|_, cx| {
            let s = shell.read(cx);
            assert_eq!(
                s.modules
                    .requests
                    .as_ref()
                    .expect("req")
                    .read(cx)
                    .active_env_id,
                None
            );
            assert_eq!(
                s.modules
                    .flows
                    .as_ref()
                    .expect("flows")
                    .read(cx)
                    .selected_env_id
                    .as_deref(),
                Some("env-a-dev"),
                "pinned Flow environment must not change when workspace active env changes"
            );
        });

        // Remember Alpha = Prod, switch to Beta = Staging, switch back to Alpha -> restores Prod.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.set_active_environment(Some(env_a_prod.id.clone()), cx);
                s.switch_workspace(ws_b.id.as_str().to_owned(), cx);
                s.set_active_environment(Some(env_b_stg.id.clone()), cx);
                s.switch_workspace(ws_a.id.as_str().to_owned(), cx);
            });
            window.refresh();
        });
        visual.update(|_, cx| {
            let s = shell.read(cx);
            assert_eq!(
                s.state.active_environment_id.as_deref(),
                Some("env-a-prod"),
                "switching back to Alpha must restore Alpha's remembered active environment"
            );
            assert_eq!(
                s.local_ui
                    .active_environment_for(ws_b.id.as_str())
                    .as_deref(),
                Some("env-b-stg")
            );
        });

        // Requests Quick Edit popover: detect unresolved {{MISSING_HOST}} and resolve via quick_save_variable.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Requests, cx));
            let req = shell
                .read(cx)
                .modules
                .requests
                .clone()
                .expect("mounted RequestsView");
            req.update(cx, |r, cx| {
                r.handle_new_tab_shortcut(window, cx);
                if let Some(tab) = r.active_req_mut() {
                    tab.draft.url = "https://{{MISSING_HOST}}/v1/ping".to_owned();
                }
                r.url_input.update(cx, |inp, cx| {
                    inp.set_value("https://{{MISSING_HOST}}/v1/ping", window, cx);
                });
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert_eq!(
                req.read(cx).active_request_unresolved_vars(),
                vec!["MISSING_HOST".to_owned()]
            );
            req.update(cx, |r, cx| {
                r.quick_save_variable(
                    "MISSING_HOST".into(),
                    "api.demo.local".into(),
                    VariableScope::Global,
                    cx,
                );
            });
        });
        assert!(
            wait_for(visual, &|cx| {
                shell
                    .read(cx)
                    .modules
                    .requests
                    .as_ref()
                    .is_some_and(|r| r.read(cx).active_request_unresolved_vars().is_empty())
            }),
            "quick_save_variable must define MISSING_HOST and clear unresolved list"
        );

        rt.shutdown_blocking();
    }
    #[gpui_kit::test]
    fn chat_composer_triggers_slash_at_chips_keys_and_contexts(cx: &mut TestAppContext) {
        use spanbay_desktop::core::agent::dto::ContextRef;
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentSessionInput, AgentSkill};
        use spanbay_desktop::state::TranscriptDensity;
        use spanbay_desktop::state::{TriggerKind, provisional_run_summary};

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        // Create a real workspace folder with a nested file for `@` search & folder drill-in.
        let folder = std::env::temp_dir().join(format!(
            "spanbay-composer-triggers-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("src")).expect("create src dir");
        let router_body: String = (1..=30).map(|i| format!("// line {i}\n")).collect();
        std::fs::write(folder.join("src/router.rs"), router_body).expect("write router.rs");

        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Trigger Test Chat".into()),
                workspace_dir: Some(folder.to_string_lossy().into_owned()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.session.as_ref().is_some_and(|s| s.id == created.id) && v.workspace_info.is_some()
            }),
            "initial ChatView auto-open must settle before trigger assertions"
        );

        // Seed one enabled skill and focus the composer textarea.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.available_skills = vec![AgentSkill {
                    name: "rust-review".into(),
                    description: "Rust safety checklist".into(),
                    path: "/tmp/rust-review".into(),
                    origin: "managed".into(),
                    enabled: true,
                }];
                v.composer.update(cx, |c, cx| c.focus(window, cx));
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // 1. Typing `/` opens the trigger menu.
        visual.simulate_keystrokes("/");
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let v = view.read(cx);
            assert!(v.triggers.is_open(), "typing `/` must open trigger popup");
            assert_eq!(
                v.triggers.active.as_ref().map(|a| a.kind),
                Some(TriggerKind::Slash)
            );
            assert!(
                v.triggers.flat_actions.len() >= 7,
                "expected 6 actions + 1 enabled skill"
            );
        });

        // 2. Typing `density` and pressing Enter runs the action, clears text, and does NOT send.
        visual.simulate_input("density");
        visual.update(|window, cx| {
            window.refresh();
            assert!(view.read(cx).triggers.is_open());
            assert_eq!(view.read(cx).density, TranscriptDensity::Normal);
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let v = view.read(cx);
            assert!(!v.triggers.is_open(), "popup must close after action");
            assert_eq!(
                v.density,
                TranscriptDensity::Verbose,
                "Enter on /density must execute cycle_density"
            );
            assert_eq!(
                v.composer.read(cx).value().as_str(),
                "",
                "action execution must remove typed `/density`"
            );
            assert!(
                !v.is_submitting() && v.pending_user_text.is_none(),
                "Enter while popup is open must NOT send a chat message"
            );
        });

        // 3. Esc dismisses and does NOT reopen on caret movement until token is edited.
        visual.simulate_input("/plan");
        visual.update(|window, cx| {
            window.refresh();
            assert!(view.read(cx).triggers.is_open());
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            window.refresh();
            assert!(!view.read(cx).triggers.is_open(), "Esc must dismiss popup");
            assert!(view.read(cx).triggers.dismissed.is_some());
        });
        visual.simulate_keystrokes("left");
        visual.simulate_keystrokes("right");
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                !view.read(cx).triggers.is_open(),
                "dismissed token must stay closed until edited"
            );
            // Clear composer for next phase.
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value("", window, cx);
                    c.focus(window, cx);
                });
            });
            window.refresh();
        });

        // 4. `@` file search, folder Tab drill-in, file chip with line range, and Backspace atomic removal.
        visual.simulate_keystrokes("@");
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.triggers.is_open()
                    && !v.triggers.search_in_flight
                    && !v.triggers.file_results.is_empty()
            }),
            "bound dir top-level search must return src/"
        );
        // Tab on `src/` folder drills in keeping popup open.
        visual.simulate_keystrokes("tab");
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.triggers.is_open()
                    && v.composer.read(cx).value().as_str() == "@src/"
                    && v.triggers
                        .file_results
                        .iter()
                        .any(|r| r.path == "src/router.rs" && r.size.is_some_and(|s| s > 0))
            }),
            "Tab on src/ must drill into @src/ and list router.rs"
        );
        // Append `:10-20` and press Enter to insert an inline atomic file chip.
        visual.simulate_input("router.rs:10-20");
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.triggers.is_open()
                    && !v.triggers.search_in_flight
                    && v.triggers.active_idx.is_some()
            }),
            "filtered @src/router.rs:10-20 must highlight router.rs"
        );
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                !view.read(cx).triggers.is_open(),
                "selecting file chip must close popup"
            );
            assert!(
                !view.read(cx).is_submitting() && view.read(cx).pending_user_text.is_none(),
                "Enter selecting file chip must NOT send"
            );
            assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
            let (_, _, contexts, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
            assert_eq!(
                contexts,
                vec![ContextRef::File {
                    path: "src/router.rs".into(),
                    line_start: Some(10),
                    line_end: Some(20),
                }]
            );
        });

        // Backspace deletes trailing space, then removes the chip atomically.
        visual.simulate_keystrokes("backspace");
        visual.simulate_keystrokes("backspace");
        visual.update(|window, cx| {
            window.refresh();
            let v = view.read(cx);
            assert!(
                v.composer.read(cx).tokens().is_empty(),
                "Backspace must remove the inline chip atomically"
            );
            assert_eq!(v.composer.read(cx).value().as_str(), "");
        });

        // 5. Re-select file chip + skill chip, send through enqueue_turn, verify ContextRef::File persisted,
        //    and verify queued-turn edit backfill restores the inline tokens.
        visual.simulate_input("@src/router.rs:10-20");
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.triggers.is_open()
                    && !v.triggers.search_in_flight
                    && v.triggers.active_idx.is_some()
            }),
            "file match must be ready before Enter"
        );
        visual.simulate_keystrokes("enter");
        visual.simulate_input("/rust");
        visual.update(|window, cx| {
            window.refresh();
            assert!(view.read(cx).triggers.is_open());
        });
        visual.simulate_keystrokes("enter");
        visual.simulate_input("check retry");

        visual.update(|window, cx| {
            window.refresh();
            view.update(cx, |v, cx| {
                // Mark run active so send_message routes through enqueue_turn and persists ContextRef in SQLite.
                v.thread.active_run = Some(provisional_run_summary(
                    "run-trigger-1".into(),
                    created.id.clone(),
                    AgentRunStatus::Running,
                    None,
                    None,
                    1,
                ));
                v.send_message(window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| !view.read(cx).thread.queued_turns.is_empty()),
            "sending with file + skill chips while active must persist queued turn"
        );
        visual.update(|window, cx| {
            let q = view
                .read(cx)
                .thread
                .queued_turns
                .first()
                .expect("queued turn")
                .clone();
            assert_eq!(q.skills, vec!["rust-review".to_owned()]);
            let decoded: Vec<ContextRef> = q
                .contexts
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect();
            assert_eq!(
                decoded,
                vec![ContextRef::File {
                    path: "src/router.rs".into(),
                    line_start: Some(10),
                    line_end: Some(20),
                }],
                "queued turn must persist ContextRef::File with line range"
            );
            // Backfilling the queued turn for editing must restore both inline tokens.
            view.update(cx, |v, cx| {
                v.begin_edit_queued_turn(q.id.clone(), window, cx);
            });
            let (_, back_skills, back_contexts, _) =
                view.update(cx, |v, cx| v.extract_composer_payload(cx));
            assert_eq!(back_skills, vec!["rust-review".to_owned()]);
            assert_eq!(back_contexts, decoded);
            assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 2);
        });

        let _ = std::fs::remove_dir_all(&folder);
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_trigger_popup_esc_closes_only_popup_not_outer_overlay(cx: &mut TestAppContext) {
        use crate::app::actions::bind_app_shortcuts;
        use crate::ui::WindowExt as _;
        use std::collections::BTreeMap;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            // Bind real application shortcuts (`escape` -> global `CloseOverlay`).
            bind_app_shortcuts(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        let chat = visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.navigate(NavModule::Chat, cx);
            });
            window.open_sheet(cx, |sheet, _, _| sheet.title("Test Sheet"));
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                window.has_active_sheet(cx),
                "outer sheet overlay must be open"
            );
            let chat = shell
                .read(cx)
                .modules
                .chat
                .clone()
                .expect("mounted ChatView");
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.focus(window, cx));
            });
            window.refresh();
            window.draw(cx).clear(cx);
            chat
        });

        // Type `/` -> trigger popup opens while outer sheet is also open.
        visual.simulate_keystrokes("/");
        visual.update(|window, cx| {
            window.refresh();
            assert!(chat.read(cx).triggers.is_open());
            assert!(window.has_active_sheet(cx));
        });

        // First Esc: closes ONLY the trigger popup; outer sheet remains open.
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                !chat.read(cx).triggers.is_open(),
                "first Esc must dismiss trigger popup"
            );
            assert!(
                window.has_active_sheet(cx),
                "first Esc must NOT close outer sheet"
            );
        });

        // Second Esc: trigger popup is closed, so CloseOverlay reaches AppShell and closes sheet.
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                !window.has_active_sheet(cx),
                "second Esc must close outer sheet"
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_queued_turn_request_chip_edit_roundtrip_warm_and_cold_cache(cx: &mut TestAppContext) {
        use spanbay_desktop::core::agent::dto::ContextRef;
        use spanbay_desktop::core::app::{
            SaveRequestInput, agent_session_create_impl, request_save_impl,
        };
        use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentSessionInput};
        use spanbay_desktop::core::model::ai_request::RequestMode;
        use spanbay_desktop::core::model::{
            AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody,
        };
        use spanbay_desktop::state::{ComposerChipMeta, provisional_run_summary};

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-q-req".into(), "Queue Req WS".into())
            .expect("create workspace");
        request_save_impl(
            rt.state(),
            SaveRequestInput {
                id: "req-refunds-1".into(),
                workspace_id: "ws-q-req".into(),
                collection_id: None,
                folder_id: None,
                name: "/refunds".into(),
                protocol: ProtocolKind::HttpRest,
                method: HttpMethod::Post,
                url: "https://api.acme.dev/v1/refunds".into(),
                query_params: Vec::new(),
                path_variables: Vec::new(),
                headers: Vec::new(),
                auth: AuthConfig::None,
                body: RequestBody::None,
                network_options: NetworkOptions::default(),
                assertions: Vec::new(),
                description: String::new(),
                pre_request_script: String::new(),
                test_script: String::new(),
                position: 0,
                mode: RequestMode::Http,
                ai: None,
                examples: None,
            },
        )
        .expect("seed request");

        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Queue Request Chip Chat".into()),
                spanbay_workspace_id: Some("ws-q-req".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx)
                    .session
                    .as_ref()
                    .is_some_and(|s| s.id == created.id)
            }),
            "initial session must open"
        );

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.focus(window, cx));
            });
            window.refresh();
        });

        // Select the Request chip via `@refunds` (no folder bound -> SpanBay objects only).
        visual.simulate_input("@refunds");
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.triggers.is_open()
                    && v.triggers.object_cache.is_some()
                    && v.triggers.active_idx.is_some()
            }),
            "SpanBay request object must match @refunds"
        );
        visual.simulate_keystrokes("enter");
        visual.simulate_input("recheck 429");

        // Send while run active -> persists QueuedTurn with ContextRef::Request.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.active_run = Some(provisional_run_summary(
                    "run-q-req-1".into(),
                    created.id.clone(),
                    AgentRunStatus::Running,
                    None,
                    None,
                    1,
                ));
                v.send_message(window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| !view.read(cx).thread.queued_turns.is_empty()),
            "queued turn with Request chip must persist"
        );

        let expected_ref = ContextRef::Request {
            workspace_id: "ws-q-req".into(),
            request_id: "req-refunds-1".into(),
        };

        // Warm-cache edit backfill: preserves POST /refunds chip with zero duplicate `@<id>` text.
        let q_id = visual.update(|window, cx| {
            let q = view.read(cx).thread.queued_turns[0].clone();
            view.update(cx, |v, cx| {
                v.begin_edit_queued_turn(q.id.clone(), window, cx);
            });
            let text = view.read(cx).composer.read(cx).value().to_string();
            assert_eq!(text, "@POST /refunds recheck 429");
            assert!(
                !text.contains("req-refunds-1"),
                "warm backfill must not leak raw request id"
            );
            let tokens = view.read(cx).composer.read(cx).tokens().to_vec();
            assert_eq!(tokens.len(), 1);
            assert_eq!(tokens[0].token().label().as_str(), "/refunds");
            let (_, _, ctxs, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
            assert_eq!(ctxs, vec![expected_ref.clone()]);
            q.id
        });

        // Cold-cache edit backfill (simulates restart): repeated twice without edits, saved text
        // must remain byte-for-byte identical to the original user text with zero synthetic prefix.
        for round in 1..=2 {
            visual.update(|window, cx| {
                view.update(cx, |v, cx| {
                    v.triggers.chip_meta_cache.clear();
                    v.triggers.object_cache = None;
                    v.begin_edit_queued_turn(q_id.clone(), window, cx);
                });
                let raw_val = view.read(cx).composer.read(cx).value().to_string();
                assert!(
                    !raw_val.contains("req-refu"),
                    "round {round}: cold-cache edit must not inject synthetic placeholder text: {raw_val:?}"
                );
                let tokens = view.read(cx).composer.read(cx).tokens().to_vec();
                assert_eq!(tokens.len(), 1);
                let meta = ComposerChipMeta::from_token_id(tokens[0].token().id())
                    .expect("valid request chip meta");
                assert_eq!(meta.to_context_ref(), Some(expected_ref.clone()));
            });
            // Off-thread backfill upgrades the cold-cache chip label to the real request name.
            assert!(
                wait_for(visual, &|cx| {
                    view.read(cx)
                        .composer
                        .read(cx)
                        .tokens()
                        .first()
                        .is_some_and(|t| t.token().label().as_str() == "/refunds")
                }),
                "round {round}: cold-cache edit must hydrate request display label off-thread"
            );
            visual.update(|window, cx| {
                window.refresh();
                assert_eq!(
                    view.read(cx).composer.read(cx).value().as_str(),
                    "@POST /refunds recheck 429",
                    "round {round}: hydrated cold-cache buffer must match original user text"
                );
                view.update(cx, |v, cx| v.save_edited_queued_turn(window, cx));
            });
            assert!(
                wait_for(visual, &|cx| view.read(cx).editing_queue_id.is_none()),
                "round {round}: saving unchanged cold-edited queued turn must succeed"
            );
            visual.update(|_, cx| {
                let q = &view.read(cx).thread.queued_turns[0];
                let saved_text: String = q
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        spanbay_desktop::core::model::hub::HubPart::Text { text, .. } => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                assert_eq!(
                    saved_text, "@POST /refunds recheck 429",
                    "round {round}: saved text must equal original user text exactly"
                );
                let decoded: Vec<ContextRef> = q
                    .contexts
                    .iter()
                    .filter_map(|v| serde_json::from_value(v.clone()).ok())
                    .collect();
                assert_eq!(decoded, vec![expected_ref.clone()]);
            });
        }

        // Cold-cache edit with an explicit append (`" now"`): saves exact edited text + ContextRef.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.triggers.object_cache = None;
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx)
                    .composer
                    .read(cx)
                    .tokens()
                    .first()
                    .is_some_and(|t| t.token().label().as_str() == "/refunds")
            }),
            "cold-cache edit must hydrate before appending"
        );
        visual.update(|window, cx| {
            window.refresh();
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.insert(" now", window, cx));
                v.save_edited_queued_turn(window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx).editing_queue_id.is_none()
                    && view.read(cx).thread.queued_turns.first().is_some_and(|q| {
                        q.parts.iter().any(|p| {
                            matches!(
                                p,
                                spanbay_desktop::core::model::hub::HubPart::Text { text, .. }
                                    if text == "@POST /refunds recheck 429 now"
                            )
                        })
                    })
            }),
            "edited queued turn must save exact text without synthetic placeholder"
        );
        visual.update(|_, cx| {
            let q = &view.read(cx).thread.queued_turns[0];
            let decoded: Vec<ContextRef> = q
                .contexts
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect();
            assert_eq!(decoded, vec![expected_ref]);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_user_bubble_separates_context_xml_from_user_text_and_edit(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::MAX_CONTEXTS_PER_MESSAGE;
        use spanbay_desktop::core::model::agent::{
            AgentMessage, AgentMessageMeta, AgentRole, MessageContextRef,
        };
        use spanbay_desktop::core::model::hub::HubPart;
        use spanbay_desktop::state::{ComposerChipMeta, split_agent_message_display};

        use crate::views::chat::{ChatModal, ChatView};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        let msg = AgentMessage {
            id: "msg-ctx-1".into(),
            session_id: "sess-ctx-1".into(),
            seq: 1,
            role: AgentRole::User,
            parts: vec![
                HubPart::text("Explain the retry bug"),
                HubPart::text(
                    "<context kind=\"file\" label=\"src/router.rs:10-20\">\nfn retry() { /* 200 KiB */ }\n</context>",
                ),
            ],
            usage: None,
            model: None,
            error: None,
            run_id: None,
            partial: false,
            cost_micro_usd: 0,
            cost_currency: None,
            meta: AgentMessageMeta {
                contexts: vec![MessageContextRef {
                    kind: "file".into(),
                    label: "src/router.rs:10-20".into(),
                    id: None,
                }],
                ..Default::default()
            },
            attachments: Vec::new(),
            created_at_ms: 1,
        };

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.session_id = "sess-ctx-1".into();
                v.thread.messages = vec![msg.clone()];
                v.thread.messages_version = v.thread.messages_version.wrapping_add(1);
                v.turn_inputs_version = v.turn_inputs_version.wrapping_add(1);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);

            let disp = split_agent_message_display(&msg);
            assert_eq!(disp.user_text, "Explain the retry bug");
            assert!(!disp.user_text.contains("<context"));
            assert_eq!(disp.mentions.len(), 1);
            assert_eq!(disp.mentions[0].kind, "file");
            assert_eq!(disp.mentions[0].label, "src/router.rs:10-20");

            // Opening Edit modal for this message populates user text only, never raw XML.
            view.update(cx, |v, cx| {
                let user_only = split_agent_message_display(&v.thread.messages[0]).user_text;
                v.modal_textarea
                    .update(cx, |s, cx| s.set_value(user_only, window, cx));
                v.active_modal = Some(ChatModal::EditMessage {
                    message_id: msg.id.clone(),
                    attachments: Vec::new(),
                    submitting: false,
                });
                cx.notify();
            });
            window.refresh();
            let edit_val = view.read(cx).modal_textarea.read(cx).value().to_string();
            assert_eq!(edit_val, "Explain the retry bug");
            assert!(!edit_val.contains("<context"));

            // Guard against attaching a 21st context chip (`MAX_CONTEXTS_PER_MESSAGE`).
            view.update(cx, |v, cx| {
                let mut text = String::new();
                let mut spans = Vec::new();
                for i in 0..MAX_CONTEXTS_PER_MESSAGE {
                    let meta = ComposerChipMeta::File {
                        path: format!("src/f{i}.rs"),
                        line_start: None,
                        line_end: None,
                        bytes: Some(10),
                    };
                    let start = text.len();
                    let raw = meta.raw_text();
                    text.push_str(&raw);
                    let end = text.len();
                    text.push(' ');
                    spans.push((start..end, meta));
                }
                let trigger_start = text.len();
                text.push_str("@extra");
                let trigger_end = text.len();
                let mut content = crate::ui::InputContent::new(text);
                for (range, meta) in spans {
                    let tok = crate::ui::InlineToken::new(meta.to_token_id(), meta.raw_text())
                        .with_label(meta.base_label());
                    content = content.with_token(range, tok).expect("valid token");
                }
                v.composer
                    .update(cx, |c, cx| c.set_value(content, window, cx));
                v.triggers.active = Some(spanbay_desktop::state::ActiveTrigger {
                    kind: spanbay_desktop::state::TriggerKind::At,
                    query: "extra".into(),
                    range: trigger_start..trigger_end,
                });
                v.triggers.flat_actions = vec![
                    crate::views::chat::composer_triggers::TriggerRowAction::InsertChip(
                        ComposerChipMeta::File {
                            path: "src/f_overflow.rs".into(),
                            line_start: None,
                            line_end: None,
                            bytes: Some(10),
                        },
                    ),
                ];
                v.apply_trigger_selection(0, false, window, cx);
            });
            assert_eq!(
                view.read(cx).composer.read(cx).tokens().len(),
                MAX_CONTEXTS_PER_MESSAGE,
                "21st context chip must be rejected"
            );
            assert!(
                view.read(cx).status_msg.is_some(),
                "exceeding MAX_CONTEXTS_PER_MESSAGE must surface a warning"
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_failed_enqueue_queue_edit_and_gate_steer_restore_input_and_comments(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::agent::dto::ContextRef;
        use spanbay_desktop::core::app::{
            agent_attachment_put_bytes_impl, agent_queue_add_impl, agent_queue_remove_impl,
            agent_session_create_impl,
        };
        use spanbay_desktop::core::model::agent::{
            AgentRunStatus, AgentSessionInput, HumanGateBody, HumanGateDto, HumanGateKind,
            MAX_QUEUED_TURNS,
        };
        use spanbay_desktop::core::model::hub::{HubDocument, HubDocumentSource, HubPart};
        use spanbay_desktop::state::{ComposerChipMeta, provisional_run_summary};

        use crate::ui::InlineToken;
        use crate::views::chat::{ChatView, DiffCommentChip};

        cx.background_executor.allow_parking();
        let data_dir = std::env::temp_dir().join(format!(
            "spanbay-lost-input-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&data_dir);
        let rt = Arc::new(DesktopRuntime::open_at(&data_dir).expect("disk runtime"));
        let settings = settings_get_impl(rt.state());
        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Lost Input Regression Chat".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");

        // Store a real attachment so queued-turn edit preserves non-text HubParts.
        let att = agent_attachment_put_bytes_impl(
            rt.state(),
            "spec.txt",
            "text/plain",
            b"hello spec",
            None,
        )
        .expect("put attachment");

        // Seed 1 queued turn carrying a PDF/text attachment + History & Flow ContextRefs.
        let seed_contexts = vec![
            ContextRef::History {
                workspace_id: "ws-1".into(),
                history_id: "hist-999999".into(),
            },
            ContextRef::Flow {
                workspace_id: "ws-1".into(),
                flow_id: "flow-888888".into(),
            },
        ];
        let seed_parts = vec![
            HubPart::text("inspect flow"),
            HubPart::Document {
                document: HubDocument {
                    media_type: att.media_type.clone(),
                    name: Some(att.name.clone()),
                    source: HubDocumentSource::AttachmentRef {
                        attachment_id: att.id.clone(),
                    },
                },
            },
        ];
        let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
            rt.state(),
            &created.id,
            seed_parts,
            Vec::new(),
            &seed_contexts,
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ));
        // Fill the remaining queue slots so enqueueing another turn fails with queue-full.
        for i in 1..MAX_QUEUED_TURNS {
            let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
                rt.state(),
                &created.id,
                vec![HubPart::text(format!("filler {i}"))],
                Vec::new(),
                &[],
                spanbay_desktop::core::model::agent::board::BoardMode::Auto,
            ));
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.session.as_ref().is_some_and(|s| s.id == created.id)
                    && !v.thread.queued_turns.is_empty()
            }),
            "session and seeded queue must load"
        );

        // 1. Editing queued turn #0 on cold cache preserves History+Flow ContextRefs AND its attachment.
        let q0_id = visual.update(|window, cx| {
            let q0 = view.read(cx).thread.queued_turns[0].clone();
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.begin_edit_queued_turn(q0.id.clone(), window, cx);
            });
            let (_, _, ctxs, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
            assert_eq!(
                ctxs.len(),
                2,
                "cold-cache edit must rebuild both History and Flow chips"
            );
            q0.id
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx)
                    .pending_attachments
                    .iter()
                    .any(|a| a.id == att.id)
            }),
            "queued turn edit must hydrate existing attachment chip"
        );
        visual.update(|window, cx| {
            view.update(cx, |v, cx| v.save_edited_queued_turn(window, cx));
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).editing_queue_id.is_none()),
            "saving edited queued turn must succeed"
        );
        visual.update(|_, cx| {
            let q0 = &view.read(cx).thread.queued_turns[0];
            let has_doc = q0
                .parts
                .iter()
                .any(|p| matches!(p, HubPart::Document { .. }));
            assert!(
                has_doc,
                "saving edited queued turn must preserve existing attachment part"
            );
            let decoded: Vec<ContextRef> = q0
                .contexts
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect();
            assert_eq!(
                decoded, seed_contexts,
                "saving edited queued turn must be lossless"
            );
        });

        // 2. Failed save-edit (item removed/already started running) restores draft + attachments.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.begin_edit_queued_turn(q0_id.clone(), window, cx)
            });
        });
        assert!(wait_for(visual, &|cx| !view
            .read(cx)
            .pending_attachments
            .is_empty()));
        let _ = agent_queue_remove_impl(rt.state(), &created.id, &q0_id);
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.status_msg = None;
                v.composer
                    .update(cx, |c, cx| c.insert(" edited-text", window, cx));
                v.save_edited_queued_turn(window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).status_msg.is_some()),
            "failed queue update must surface error and restore draft backup"
        );
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                view.read(cx)
                    .composer
                    .read(cx)
                    .value()
                    .contains("edited-text"),
                "restored draft must retain user edits"
            );
            assert!(
                !view.read(cx).pending_attachments.is_empty(),
                "restored draft must retain attachments"
            );
        });

        // 3. Re-fill queue to max and verify enqueue failure restores text, tokens, attachments, and diff comments.
        let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text("refill")],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.editing_queue_id = None;
                v.thread.active_run = Some(provisional_run_summary(
                    "run-full-1".into(),
                    created.id.clone(),
                    AgentRunStatus::Running,
                    None,
                    None,
                    1,
                ));
                let meta = ComposerChipMeta::File {
                    path: "src/lib.rs".into(),
                    line_start: None,
                    line_end: None,
                    bytes: Some(100),
                };
                let tok = InlineToken::new(meta.to_token_id(), meta.raw_text())
                    .with_label(meta.base_label());
                let content = crate::ui::InputContent::new("@src/lib.rs keep me")
                    .with_token(0..11, tok)
                    .expect("token");
                v.composer
                    .update(cx, |c, cx| c.set_value(content, window, cx));
                v.pending_attachments = vec![att.clone()];
                v.diff_comments = vec![DiffCommentChip {
                    path: "src/lib.rs".into(),
                    line: 12,
                    comment: "do not lose".into(),
                }];
                v.status_msg = None;
                v.send_message(window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).status_msg.is_some()),
            "queue-full enqueue failure must restore composer backup"
        );
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let v = view.read(cx);
            assert_eq!(v.composer.read(cx).value().as_str(), "@src/lib.rs keep me");
            assert_eq!(v.composer.read(cx).tokens().len(), 1);
            assert_eq!(v.pending_attachments.len(), 1);
            assert_eq!(v.diff_comments.len(), 1);
            assert_eq!(v.diff_comments[0].comment, "do not lose");
        });

        // 4. Open human gate: send_message routes to steer_active_run BEFORE draining diff_comments,
        //    and when steer returns Ok(false) (no live run handle) diff_comments are restored intact.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.thread.open_gates = vec![(
                    "run-gate-1".into(),
                    HumanGateDto {
                        id: "gate-1".into(),
                        run_id: "run-gate-1".into(),
                        call_id: "call-1".into(),
                        kind: HumanGateKind::Plan,
                        created_at_ms: 1_000,
                        body: HumanGateBody::Plan {
                            title: Some("Plan".into()),
                            markdown: "step 1".into(),
                            steps: 1,
                            board: None,
                        },
                    },
                )];
                v.composer.update(cx, |c, cx| c.set_value("", window, cx));
                v.pending_attachments.clear();
                v.diff_comments = vec![DiffCommentChip {
                    path: "src/main.rs".into(),
                    line: 5,
                    comment: "keep on gate steer".into(),
                }];
                v.send_message(window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| !view.read(cx).diff_comments.is_empty()),
            "gate-routed steer must receive and restore diff_comments on failure instead of losing them"
        );
        visual.update(|_, cx| {
            assert_eq!(view.read(cx).diff_comments[0].comment, "keep on gate steer");
        });
        let _ = std::fs::remove_dir_all(&data_dir);

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_composer_ime_guards_selection_slash_button_tab_and_category_back(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::AgentSessionInput;
        use spanbay_desktop::state::SpanBayObjectGroup;

        use crate::app::actions::bind_app_shortcuts;
        use crate::ui::WindowExt as _;
        use gpui_kit::EntityInputHandler as _;
        use std::collections::BTreeMap;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let folder = std::env::temp_dir().join(format!(
            "spanbay-composer-ime-reg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("My Docs")).expect("create dir with space");
        std::fs::write(folder.join("My Docs/notes.md"), "hello").expect("write notes.md");

        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("IME & Trigger Regression".into()),
                workspace_dir: Some(folder.to_string_lossy().into_owned()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");

        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_app_shortcuts(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        let chat = visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.navigate(NavModule::Chat, cx);
            });
            window.open_sheet(cx, |sheet, _, _| sheet.title("Test Sheet"));
            window.refresh();
            window.draw(cx).clear(cx);
            shell
                .read(cx)
                .modules
                .chat
                .clone()
                .expect("mounted ChatView")
        });

        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|cx| {
            chat.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == created.id)
        }));

        // 1. IME composition: Enter must NOT send, Escape cancels IME without closing outer sheet,
        //    and clicking a popup row during composition is safely ignored.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.focus(window, cx);
                    c.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(chat.update(cx, |v, cx| v.is_composer_composing(window, cx)));
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                !chat.read(cx).is_submitting() && chat.read(cx).pending_user_text.is_none(),
                "Enter during IME composition must NOT send"
            );
            // Re-enter IME composition to test clicking a popup row and pressing Escape while composing.
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.focus(window, cx);
                    c.replace_and_mark_text_in_range(None, "pinyin", None, window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                window.has_active_sheet(cx),
                "sheet must still be open before escape"
            );
            assert!(
                chat.update(cx, |v, cx| v.is_composer_composing(window, cx)),
                "composer must be composing before escape"
            );
            // Clicking a popup row during IME composition must safely no-op without slicing mid-char.
            chat.update(cx, |v, cx| v.apply_trigger_selection(0, false, window, cx));
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                !chat.update(cx, |v, cx| v.is_composer_composing(window, cx)),
                "Escape during IME composition must reach textarea and unmark composition"
            );
            assert!(
                window.has_active_sheet(cx),
                "Escape during IME composition must NOT close AppShell sheet overlay"
            );
            // Close sheet before testing trigger UI.
            window.close_sheet(cx);
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value("", window, cx);
                    c.focus(window, cx);
                });
            });
            window.refresh();
        });

        // 2. `/ Skills` button repeated clicks must NOT insert `/ / /`; works before space;
        //    Tab on `/` action must NOT execute it.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value(" foo", window, cx);
                    c.set_selected_range_with_direction(0..0, false, cx);
                });
                v.insert_slash_from_button(window, cx);
                v.insert_slash_from_button(window, cx);
            });
            window.refresh();
            let v = chat.read(cx);
            assert!(v.triggers.is_open(), "/ button before space must open menu");
            assert_eq!(
                v.composer.read(cx).value().as_str(),
                "/ foo",
                "repeated / button clicks must not insert / / /"
            );
        });
        // Tab on first `/` action (`New chat`) must NOT execute or close popup.
        let before_sid = visual.update(|_, cx| chat.read(cx).thread.session_id.clone());
        visual.simulate_keystrokes("tab");
        visual.update(|window, cx| {
            window.refresh();
            assert_eq!(chat.read(cx).thread.session_id, before_sid);
            assert!(
                chat.read(cx).triggers.is_open(),
                "Tab on slash action must not execute or dismiss"
            );
        });
        // Esc dismisses and must survive appending `)` and moving left by one.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value("/plan", window, cx);
                    c.set_selected_range_with_direction(5..5, false, cx);
                    c.focus(window, cx);
                });
                v.sync_composer_trigger(true, window, cx);
            });
            window.refresh();
            assert!(chat.read(cx).triggers.is_open());
        });
        visual.simulate_keystrokes("escape");
        visual.simulate_input(")");
        visual.simulate_keystrokes("left");
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                !chat.read(cx).triggers.is_open(),
                "Esc dismissal must survive appending `)` and moving caret left"
            );
            // Select-all (`0..len`) must close popup and never re-open while selection is non-empty.
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value("/plan", window, cx);
                    let len = c.value().len();
                    c.set_selected_range_with_direction(0..len, false, cx);
                });
                v.sync_composer_trigger(false, window, cx);
            });
            window.refresh();
            assert!(
                !chat.read(cx).triggers.is_open(),
                "non-empty selection must never keep trigger popup open"
            );
        });

        // 3. Dir with spaces (`My Docs/`) Tab drill-in keeps popup open; category Backspace exits.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value("", window, cx);
                    c.focus(window, cx);
                });
            });
            window.refresh();
        });
        visual.simulate_keystrokes("@");
        assert!(wait_for(visual, &|cx| {
            let v = chat.read(cx);
            v.triggers.is_open()
                && !v.triggers.search_in_flight
                && v.triggers.file_results.iter().any(|e| e.path == "My Docs")
        }));
        visual.simulate_keystrokes("tab");
        assert!(
            wait_for(visual, &|cx| {
                let v = chat.read(cx);
                v.triggers.is_open()
                    && v.composer.read(cx).value().as_str() == "@My\\ Docs/"
                    && v.triggers
                        .file_results
                        .iter()
                        .any(|e| e.path == "My Docs/notes.md")
            }),
            "Tab on dir with spaces must insert escaped @My\\ Docs/ and stay open"
        );

        // Category drill-in + Backspace on empty sub-query returns to all categories.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.set_value("@", window, cx);
                    c.set_selected_range_with_direction(1..1, false, cx);
                });
                v.sync_composer_trigger(true, window, cx);
                v.triggers.cat_filter = Some(SpanBayObjectGroup::Flows);
                v.rebuild_trigger_candidates(false, cx);
            });
            window.refresh();
            assert_eq!(
                chat.read(cx).triggers.cat_filter,
                Some(SpanBayObjectGroup::Flows)
            );
        });
        visual.simulate_keystrokes("backspace");
        visual.update(|window, cx| {
            window.refresh();
            assert_eq!(
                chat.read(cx).triggers.cat_filter,
                None,
                "Backspace on empty category query must return to top-level @ list"
            );
            assert!(chat.read(cx).triggers.is_open());
        });

        let _ = std::fs::remove_dir_all(&folder);
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_session_switch_during_pending_submit_and_approve_plan_preserves_draft_and_chips(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::AgentSessionInput;
        use spanbay_desktop::state::ComposerChipMeta;

        use crate::ui::{InlineToken, InputContent};
        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let sess_a = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Session A".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create sess_a");
        let sess_b = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Session B".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create sess_b");

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        // Open Session A.
        visual.update(|_, cx| {
            view.update(cx, |v, cx| v.open_session(sess_a.id.clone(), cx));
        });
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == sess_a.id)
        }));

        let make_chip_content = |suffix: &str| {
            let meta = ComposerChipMeta::File {
                path: "src/lib.rs".into(),
                line_start: None,
                line_end: None,
                bytes: Some(42),
            };
            let tok =
                InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
            InputContent::new(format!("@src/lib.rs {suffix}"))
                .with_token(0..11, tok)
                .expect("valid chip")
        };

        // 1. Submit on Session A (the composer sees a model the store does not have, so the core
        //    refuses the start), immediately switch to Session B before async dispatch completes.
        visual.update(|window, cx| {
            let content = make_chip_content("check timeout");
            view.update(cx, |v, cx| {
                v.available_models = vec![crate::views::chat::ModelOption {
                    provider_id: "ghost".into(),
                    provider_name: "Ghost".into(),
                    model_id: "ghost-1".into(),
                    enabled: true,
                    context_tokens: None,
                    reasoning: false,
                    tools: true,
                    vision: false,
                }];
                v.composer
                    .update(cx, |c, cx| c.set_value(content, window, cx));
                v.send_message(window, cx);
                assert!(v.submitting_sessions.contains(&sess_a.id));
                v.open_session(sess_b.id.clone(), cx);
            });
            let v = view.read(cx);
            assert_eq!(v.thread.session_id, sess_b.id);
            assert!(
                !v.is_submitting() && !v.is_run_active(),
                "switching to Session B while A is submitting must NOT lock B into running state"
            );
        });
        // Let Session B load and type a draft into Session B.
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == sess_b.id)
        }));
        visual.update(|window, cx| {
            window.refresh();
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value("draft for B", window, cx));
            });
        });
        // Wait for Session A's failed dispatch_run callback to clear submitting and save A's draft.
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                !v.submitting_sessions.contains(&sess_a.id) && v.drafts.get(&sess_a.id).is_some()
            }),
            "failed background dispatch_run must clear submitting for A and write A's draft backup"
        );
        visual.update(|window, cx| {
            window.refresh();
            let v = view.read(cx);
            assert!(!v.is_submitting() && !v.is_run_active());
            assert_eq!(
                v.composer.read(cx).value().as_str(),
                "draft for B",
                "Session B composer must NOT be overwritten by Session A's failed submit"
            );
            assert_eq!(v.drafts.get(&sess_a.id), Some("@src/lib.rs check timeout"));
            assert_eq!(v.drafts.get_tokens(&sess_a.id).len(), 1);
        });

        // Switch back to Session A -> draft + inline chip are restored verbatim.
        visual.update(|_, cx| {
            view.update(cx, |v, cx| v.open_session(sess_a.id.clone(), cx));
        });
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == sess_a.id)
        }));
        visual.update(|window, cx| {
            window.refresh();
            let v = view.read(cx);
            assert_eq!(
                v.composer.read(cx).value().as_str(),
                "@src/lib.rs check timeout"
            );
            assert_eq!(v.composer.read(cx).tokens().len(), 1);
        });

        // 2. approve_plan failure restores composer text AND inline chips via ComposerSubmitBackup.
        visual.update(|window, cx| {
            let content = make_chip_content("approve note");
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value(content, window, cx));
                v.status_msg = None;
                v.approve_plan(None, window, cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| view.read(cx).status_msg.is_some()),
            "approve_plan without an open plan gate must fail and trigger rollback"
        );
        visual.update(|window, cx| {
            window.refresh();
            let v = view.read(cx);
            assert_eq!(
                v.composer.read(cx).value().as_str(),
                "@src/lib.rs approve note"
            );
            assert_eq!(
                v.composer.read(cx).tokens().len(),
                1,
                "approve_plan rollback must preserve inline chips"
            );
        });

        rt.shutdown_blocking();
    }

    /// Polls (advancing the clock and redrawing) until `pred` holds.
    fn chat_wait_for(
        visual: &mut gpui_kit::VisualTestContext,
        pred: &dyn Fn(&gpui_kit::App) -> bool,
    ) -> bool {
        for _ in 0..150 {
            visual
                .background_executor
                .advance_clock(std::time::Duration::from_millis(20));
            visual.run_until_parked();
            if visual.update(|window, cx| {
                window.draw(cx).clear(cx);
                pred(cx)
            }) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    #[gpui_kit::test]
    fn chat_new_chat_draft_and_attachments_survive_switching_chats(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::{
            AgentAttachment, AgentSessionInput, AttachmentKind,
        };

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let other = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Other".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        // The view opens the newest chat on load; start from the chat that has no session yet.
        assert!(chat_wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == other.id)
        }));
        visual.update(|_, cx| view.update(cx, |v, cx| v.open_session(String::new(), cx)));
        visual.run_until_parked();
        let attachment = AgentAttachment {
            id: "att-new".into(),
            sha256: String::new(),
            name: "notes.txt".into(),
            media_type: "text/plain".into(),
            size_bytes: 4,
            kind: AttachmentKind::Text,
            width: None,
            height: None,
            thumb_data_url: None,
            lines: Some(1),
            created_at_ms: 1,
            removed: false,
        };

        // Write in the chat that has no session yet, then open another chat.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value("unsent idea", window, cx));
                v.pending_attachments = vec![attachment.clone()];
                v.open_session(other.id.clone(), cx);
            });
        });
        assert!(chat_wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == other.id)
        }));
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.drafts.get("__new__"), Some("unsent idea"));
            assert_eq!(v.composer.read(cx).value().as_str(), "");
            assert!(v.pending_attachments.is_empty());
        });

        // Back in the new chat, the text and the attachment are there again.
        visual.update(|_, cx| view.update(cx, |v, cx| v.open_session(String::new(), cx)));
        assert!(chat_wait_for(visual, &|cx| {
            view.read(cx).composer.read(cx).value().as_str() == "unsent idea"
        }));
        visual.update(|_, cx| {
            assert_eq!(view.read(cx).pending_attachments, vec![attachment.clone()]);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_stop_while_the_new_chat_is_created_starts_no_run(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{
            AgentPageRequest, agent_session_get_impl, llm_model_save_impl, llm_provider_save_impl,
        };
        use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol, ProviderEndpoint};
        use spanbay_desktop::core::llm::{
            providers::Provider,
            records::{ModelSource, ProviderModel},
        };

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        // Creating a chat with a model needs the gateway, which needs the on-disk database.
        let data_dir = std::env::temp_dir().join(format!(
            "spanbay-stop-new-chat-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&data_dir);
        let rt = Arc::new(DesktopRuntime::open_at(&data_dir).expect("disk runtime"));
        let settings = settings_get_impl(rt.state());
        // A usable model that is never reached: the chat can be created, a run would fail.
        let provider = llm_provider_save_impl(
            rt.state(),
            Provider {
                name: "Offline".to_owned(),
                category: "local".to_owned(),
                base_url: "http://127.0.0.1:9".to_owned(),
                auth: AuthStyle::None,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".to_owned(),
                    auth: None,
                    url_mode: Default::default(),
                    enabled: true,
                }],
                ..Provider::default()
            },
        )
        .expect("seed provider");
        llm_model_save_impl(
            rt.state(),
            ProviderModel {
                provider_id: provider.id.clone(),
                model_id: "offline-1".to_owned(),
                source: ModelSource::Manual,
                enabled: true,
                ..ProviderModel::default()
            },
        )
        .expect("seed model");
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        assert!(chat_wait_for(visual, &|cx| {
            view.read(cx).available_models.iter().any(|m| m.enabled)
        }));

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value("do not run", window, cx));
                v.send_message(window, cx);
                assert!(v.is_submitting(), "the chat is being created");
                v.stop_active_run(cx);
                assert!(!v.is_run_active(), "Stop ends the pending turn at once");
                assert!(v.pending_user_text.is_none());
            });
        });
        assert!(
            chat_wait_for(visual, &|cx| {
                let v = view.read(cx);
                !v.thread.session_id.is_empty()
                    && v.composer.read(cx).value().as_str() == "do not run"
            }),
            "the created chat opens with the message back in the composer"
        );
        let sid = visual.update(|_, cx| view.read(cx).thread.session_id.clone());
        let detail = agent_session_get_impl(rt.state(), &sid, AgentPageRequest::default())
            .expect("created chat");
        assert!(detail.messages.is_empty(), "no turn was sent");
        assert!(rt.state().agent.runs.active_for_session(&sid).is_none());

        rt.shutdown_blocking();
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[gpui_kit::test]
    fn chat_refused_edit_keeps_the_dialog_text_and_kept_attachments(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::AgentSessionInput;

        use crate::ui::Tone;
        use crate::views::chat::{ChatModal, ChatView, EditAttachment};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        // No model: the core refuses the edit before touching the chat.
        let sess = agent_session_create_impl(rt.state(), AgentSessionInput::default())
            .expect("create session");
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.update(|_, cx| view.update(cx, |v, cx| v.open_session(sess.id.clone(), cx)));
        assert!(chat_wait_for(visual, &|cx| view.read(cx).session.is_some()));

        let kept = EditAttachment {
            id: "att-1".into(),
            name: "a.png".into(),
        };
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.modal_textarea
                    .update(cx, |s, cx| s.set_value("edited text", window, cx));
                // The user removed the second chip in the dialog.
                v.active_modal = Some(ChatModal::EditMessage {
                    message_id: "msg-1".into(),
                    attachments: vec![kept.clone()],
                    submitting: false,
                });
                let before = v.pending_task_count();
                v.confirm_edit_message_with_undo("msg-1".into(), false, cx);
                assert!(matches!(
                    &v.active_modal,
                    Some(ChatModal::EditMessage {
                        submitting: true,
                        ..
                    })
                ));
                // A second click while the first edit is out sends nothing.
                v.confirm_edit_message_with_undo("msg-1".into(), false, cx);
                assert_eq!(v.pending_task_count(), before + 1, "one edit request");
            });
        });
        assert!(chat_wait_for(visual, &|cx| {
            view.read(cx)
                .status_msg
                .as_ref()
                .is_some_and(|(tone, _)| *tone == Tone::Danger)
        }));
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert!(
                matches!(
                    &v.active_modal,
                    Some(ChatModal::EditMessage { message_id, attachments, submitting: false })
                        if message_id == "msg-1" && *attachments == vec![kept.clone()]
                ),
                "a refused edit keeps the dialog and its chips"
            );
            assert_eq!(v.modal_textarea.read(cx).value().as_str(), "edited text");
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_auto_model_label_names_the_model_a_new_chat_uses(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::settings_update_impl;
        use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

        use crate::views::chat::{ChatView, ModelOption};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_update_impl(
            rt.state(),
            CoreSection::Ai,
            &serde_json::json!({ "agent": { "default_target": {
                "kind": "pinned", "provider_id": "p-b", "key_id": null, "model": "m-b"
            } } }),
        )
        .expect("set default target");
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        let idle = |cx: &gpui_kit::App| view.read(cx).catalog_and_board_idle();
        assert!(chat_wait_for(visual, &idle));
        let option = |provider: &str, model: &str| ModelOption {
            provider_id: provider.into(),
            provider_name: provider.into(),
            model_id: model.into(),
            enabled: true,
            context_tokens: None,
            reasoning: false,
            tools: true,
            vision: false,
        };
        visual.update(|_, cx| {
            view.update(cx, |v, _| {
                v.available_models = vec![option("p-a", "m-a"), option("p-b", "m-b")];
            });
            assert_eq!(
                view.read(cx).auto_model_label(cx).as_deref(),
                Some("p-b / m-b"),
                "the label names the default target, not the first listed model"
            );
            view.update(cx, |v, _| v.available_models.clear());
            assert_eq!(view.read(cx).auto_model_label(cx), None);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_file_chip_disambiguation_caches_by_chip_ids_at_50_chips(cx: &mut TestAppContext) {
        use spanbay_desktop::state::{ComposerChipMeta, disambiguate_file_labels};

        use crate::ui::{InlineToken, InputContent};
        use crate::views::chat::ChatView;
        use std::time::Instant;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        visual.run_until_parked();

        // Build a ~4 KiB buffer with 50 file chips (10 colliding `mod.rs` + 40 unique files).
        let mut text = String::new();
        let mut spans = Vec::new();
        for i in 0..50usize {
            let path = if i < 10 {
                format!("crates/pkg{i}/src/mod.rs")
            } else {
                format!("crates/core/src/module_{i:02}.rs")
            };
            let meta = ComposerChipMeta::File {
                path,
                line_start: None,
                line_end: None,
                bytes: Some(256),
            };
            let start = text.len();
            let raw = meta.raw_text();
            text.push_str(&raw);
            let end = text.len();
            text.push_str(" note ");
            spans.push((start..end, meta));
        }
        text.push_str(&"x".repeat(2048));

        visual.update(|window, cx| {
            let mut content = InputContent::new(text.clone());
            for (range, meta) in &spans {
                let tok = InlineToken::new(meta.to_token_id(), meta.raw_text())
                    .with_label(meta.base_label());
                content = content.with_token(range.clone(), tok).expect("valid token");
            }
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value(content, window, cx));
                v.recompute_file_chip_disambiguation(cx);
            });
            let toks = view.read(cx).composer.read(cx).tokens().to_vec();
            assert_eq!(toks.len(), 50);
            assert_eq!(toks[0].token().label().as_str(), "pkg0/src/mod.rs");
            assert_eq!(toks[10].token().label().as_str(), "module_10.rs");

            // Same-session A/B micro-timing (5 alternating rounds x 40 keystrokes = 200 calls each):
            // "before" simulates the old uncached O(T*N) with_token loop; "after" calls cached recompute.
            let mut before_ns = 0u128;
            let mut after_ns = 0u128;
            for round in 0..5usize {
                let run_before = |cx: &mut gpui_kit::App| -> u128 {
                    let t0 = Instant::now();
                    for _ in 0..40 {
                        let content = view.read(cx).composer.read(cx).content();
                        let spans = content.tokens();
                        let mut file_paths = Vec::with_capacity(spans.len());
                        for (idx, span) in spans.iter().enumerate() {
                            if let Some(ComposerChipMeta::File { path, .. }) =
                                ComposerChipMeta::from_token_id(span.token().id())
                            {
                                file_paths.push((idx, path));
                            }
                        }
                        let borrowed: Vec<(usize, &str)> =
                            file_paths.iter().map(|(i, p)| (*i, p.as_str())).collect();
                        let label_map: std::collections::HashMap<usize, String> =
                            disambiguate_file_labels(&borrowed).into_iter().collect();
                        let mut rebuilt = InputContent::new(content.text().clone());
                        for (idx, span) in spans.iter().enumerate() {
                            let lbl = label_map
                                .get(&idx)
                                .map(String::as_str)
                                .unwrap_or_else(|| span.token().label().as_ref());
                            let tok = InlineToken::new(
                                span.token().id().clone(),
                                span.token().text().clone(),
                            )
                            .with_label(lbl.to_owned());
                            rebuilt = rebuilt.with_token(span.range(), tok).expect("tok");
                        }
                        std::hint::black_box(rebuilt);
                    }
                    t0.elapsed().as_nanos()
                };
                let run_after = |cx: &mut gpui_kit::App| -> u128 {
                    let t0 = Instant::now();
                    for _ in 0..40 {
                        view.update(cx, |v, cx| v.recompute_file_chip_disambiguation(cx));
                    }
                    t0.elapsed().as_nanos()
                };
                if round % 2 == 0 {
                    before_ns += run_before(cx);
                    after_ns += run_after(cx);
                } else {
                    after_ns += run_after(cx);
                    before_ns += run_before(cx);
                }
            }
            println!(
                "PERF_50_CHIPS_200_KEYSTROKES: before_ms={:.3} after_ms={:.3} speedup={:.1}x",
                before_ns as f64 / 1_000_000.0,
                after_ns as f64 / 1_000_000.0,
                before_ns as f64 / (after_ns.max(1) as f64),
            );
            assert!(
                after_ns < before_ns,
                "cached recompute ({after_ns} ns) must beat uncached O(T*N) scan ({before_ns} ns)"
            );

            // Removing collisions invalidates the cache key and collapses the surviving label back to `mod.rs`.
            let meta_only = ComposerChipMeta::File {
                path: "crates/pkg0/src/mod.rs".into(),
                line_start: None,
                line_end: None,
                bytes: Some(256),
            };
            let tok_only = InlineToken::new(meta_only.to_token_id(), meta_only.raw_text())
                .with_label("pkg0/src/mod.rs");
            let single_content = InputContent::new(meta_only.raw_text())
                .with_token(0..meta_only.raw_text().len(), tok_only)
                .expect("single token");
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value(single_content, window, cx));
                v.recompute_file_chip_disambiguation(cx);
            });
            assert_eq!(
                view.read(cx).composer.read(cx).tokens()[0]
                    .token()
                    .label()
                    .as_str(),
                "mod.rs",
                "cache miss after removing colliding chips must collapse label back to basename"
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_popup_scroll_reset_slash_ime_guard_and_dangling_queue_edit_recovery(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::{agent_queue_add_impl, agent_session_create_impl};
        use spanbay_desktop::core::model::agent::{AgentEnvelope, AgentEvent, AgentSessionInput};
        use spanbay_desktop::core::model::hub::HubPart;
        use spanbay_desktop::state::{ComposerChipMeta, SpanBayObjectGroup};

        use crate::ui::{InlineToken, InputContent};
        use crate::views::chat::ChatView;
        use gpui_kit::EntityInputHandler as _;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Scroll IME Queue Recovery".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");
        let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text("queued turn 1")],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ));
        let _ = rt.tokio_handle().block_on(agent_queue_add_impl(
            rt.state(),
            &created.id,
            vec![HubPart::text("queued turn 2")],
            Vec::new(),
            &[],
            spanbay_desktop::core::model::agent::board::BoardMode::Auto,
        ));

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.session.as_ref().is_some_and(|s| s.id == created.id)
                && v.thread.queued_turns.len() == 2
        }));

        // 1. Popup scroll_handle resets to top on query change, close, and category enter/exit.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.focus(window, cx));
            });
        });
        visual.simulate_input("/");
        visual.update(|window, cx| {
            window.refresh();
            assert!(view.read(cx).triggers.is_open());
            view.update(cx, |v, _| {
                v.triggers
                    .scroll_handle
                    .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-120.)));
            });
            assert!(view.read(cx).triggers.scroll_handle.offset().y < gpui_kit::px(0.));
        });
        // Query change resets scroll to top.
        visual.simulate_input("p");
        visual.update(|window, cx| {
            window.refresh();
            assert_eq!(
                view.read(cx).triggers.scroll_handle.offset().y,
                gpui_kit::px(0.),
                "query change must reset popup scroll_handle to top"
            );
            // Close resets scroll to top.
            view.update(cx, |v, cx| {
                v.triggers
                    .scroll_handle
                    .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-90.)));
                v.close_trigger_popup(false, cx);
            });
            assert_eq!(
                view.read(cx).triggers.scroll_handle.offset().y,
                gpui_kit::px(0.),
                "closing popup must reset scroll_handle to top"
            );
        });
        // Category enter and exit reset scroll to top.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.set_value("@", window, cx));
                crate::ui::textarea_move_cursor_to_end(&v.composer, window, cx);
                v.sync_composer_trigger(true, window, cx);
                v.triggers.flat_actions = vec![
                    crate::views::chat::composer_triggers::TriggerRowAction::OpenCategory(
                        SpanBayObjectGroup::Flows,
                    ),
                ];
                v.triggers
                    .scroll_handle
                    .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-80.)));
                v.apply_trigger_selection(0, false, window, cx);
            });
            assert_eq!(
                view.read(cx).triggers.scroll_handle.offset().y,
                gpui_kit::px(0.),
                "entering category must reset popup scroll_handle to top"
            );
            view.update(cx, |v, cx| {
                v.triggers
                    .scroll_handle
                    .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-60.)));
                v.exit_category_filter(cx);
            });
            assert_eq!(
                view.read(cx).triggers.scroll_handle.offset().y,
                gpui_kit::px(0.),
                "exiting category must reset popup scroll_handle to top"
            );
        });

        // 2. insert_slash_from_button is a no-op during active IME composition.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.close_trigger_popup(false, cx);
                v.composer.update(cx, |c, cx| {
                    c.set_value("", window, cx);
                    c.focus(window, cx);
                    c.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
                });
                v.insert_slash_from_button(window, cx);
            });
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "nihao",
                "insert_slash_from_button must not insert `/` during IME composition"
            );
            assert!(!view.read(cx).triggers.is_open());
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.set_value("", window, cx));
            });
        });

        // 3. Dangling editing_queue_id exits edit mode and restores prior draft (text + chips)
        //    on queue_remove, queue_clear, and stream auto-dequeue (QueuedUpdated).
        let make_prior_draft = || {
            let meta = ComposerChipMeta::File {
                path: "src/keep.rs".into(),
                line_start: None,
                line_end: None,
                bytes: Some(12),
            };
            let tok =
                InlineToken::new(meta.to_token_id(), meta.raw_text()).with_label(meta.base_label());
            InputContent::new("@src/keep.rs my unsent draft")
                .with_token(0..12, tok)
                .expect("valid chip")
        };

        // (a) Deleted via queue_remove:
        let q1_id = visual.update(|window, cx| {
            let q1 = view.read(cx).thread.queued_turns[0].id.clone();
            let prior = make_prior_draft();
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value(prior, window, cx));
                v.begin_edit_queued_turn(q1.clone(), window, cx);
                assert_eq!(v.editing_queue_id.as_deref(), Some(q1.as_str()));
                v.queue_remove(q1.clone(), cx);
            });
            q1
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.editing_queue_id.is_none() && !v.thread.queued_turns.iter().any(|q| q.id == q1_id)
            }),
            "queue_remove of edited item must exit edit mode"
        );
        visual.update(|window, cx| {
            window.refresh();
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@src/keep.rs my unsent draft"
            );
            assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
        });

        // (b) Cleared via queue_clear:
        visual.update(|window, cx| {
            let q2 = view.read(cx).thread.queued_turns[0].id.clone();
            view.update(cx, |v, cx| {
                v.begin_edit_queued_turn(q2.clone(), window, cx);
                assert_eq!(v.editing_queue_id.as_deref(), Some(q2.as_str()));
                v.queue_clear(cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.editing_queue_id.is_none() && v.thread.queued_turns.is_empty()
            }),
            "queue_clear while editing must exit edit mode"
        );
        visual.update(|window, cx| {
            window.refresh();
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@src/keep.rs my unsent draft"
            );
            assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
        });

        // (c) Auto-dequeued via AgentEvent::QueuedUpdated:
        let q3_list = rt
            .tokio_handle()
            .block_on(agent_queue_add_impl(
                rt.state(),
                &created.id,
                vec![HubPart::text("queued turn 3")],
                Vec::new(),
                &[],
                spanbay_desktop::core::model::agent::board::BoardMode::Auto,
            ))
            .expect("seed q3");
        visual.update(|window, cx| {
            let q3_id = q3_list[0].id.clone();
            view.update(cx, |v, cx| {
                v.thread.queued_turns = q3_list;
                v.begin_edit_queued_turn(q3_id.clone(), window, cx);
                assert_eq!(v.editing_queue_id.as_deref(), Some(q3_id.as_str()));
                let env = AgentEnvelope {
                    seq: 99,
                    first_seq: 1,
                    ts_ms: 1,
                    run_id: "run-auto-dq".into(),
                    event: AgentEvent::QueuedUpdated {
                        session_id: created.id.clone(),
                        queued: Vec::new(),
                        paused: false,
                    },
                };
                let fx = v.thread.apply_batch(vec![env]);
                v.handle_effects(fx, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                view.read(cx).editing_queue_id.is_none(),
                "auto-dequeue QueuedUpdated must exit edit mode"
            );
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@src/keep.rs my unsent draft"
            );
            assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_queue_remove_and_clear_notify_when_paused_idle_and_not_editing(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::{agent_queue_add_impl, agent_session_create_impl};
        use spanbay_desktop::core::model::agent::AgentSessionInput;
        use spanbay_desktop::core::model::hub::HubPart;

        use crate::views::chat::ChatView;
        use std::cell::Cell;
        use std::rc::Rc;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let created = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Paused Idle Queue Notify".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session");
        let seeded = rt.tokio_handle().block_on(async {
            let _ = agent_queue_add_impl(
                rt.state(),
                &created.id,
                vec![HubPart::text("queued one")],
                Vec::new(),
                &[],
                spanbay_desktop::core::model::agent::board::BoardMode::Auto,
            )
            .await
            .expect("seed q1");
            agent_queue_add_impl(
                rt.state(),
                &created.id,
                vec![HubPart::text("queued two")],
                Vec::new(),
                &[],
                spanbay_desktop::core::model::agent::board::BoardMode::Auto,
            )
            .await
            .expect("seed q2")
        });
        assert_eq!(seeded.len(), 2);

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == created.id)
                && view.read(cx).thread.queued_turns.len() == 2
        }));

        // Put the queue into paused + idle + not-editing state (no active run, no QueuedUpdated).
        let notifies = Rc::new(Cell::new(0usize));
        let notifies_obs = Rc::clone(&notifies);
        let _obs = visual.update(|window, cx| {
            view.update(cx, |v, _| {
                v.thread.active_run = None;
                v.thread.queue_paused = true;
                v.editing_queue_id = None;
            });
            window.refresh();
            cx.observe(&view, move |_, _| {
                notifies_obs.set(notifies_obs.get() + 1);
            })
        });

        // 1. queue_remove must notify ChatView even when not editing and paused/idle.
        notifies.set(0);
        let first_id = visual.update(|_, cx| {
            let id = view.read(cx).thread.queued_turns[0].id.clone();
            view.update(cx, |v, cx| v.queue_remove(id.clone(), cx));
            id
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx).thread.queued_turns.len() == 1
                    && !view
                        .read(cx)
                        .thread
                        .queued_turns
                        .iter()
                        .any(|q| q.id == first_id)
                    && notifies.get() > 0
            }),
            "queue_remove when paused/idle/not-editing must call cx.notify() and refresh UI"
        );

        // 2. queue_clear must notify ChatView even when not editing and paused/idle.
        notifies.set(0);
        visual.update(|_, cx| {
            view.update(cx, |v, cx| v.queue_clear(cx));
        });
        assert!(
            wait_for(visual, &|cx| {
                view.read(cx).thread.queued_turns.is_empty() && notifies.get() > 0
            }),
            "queue_clear when paused/idle/not-editing must call cx.notify() and refresh UI"
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn chat_cold_cache_fold_safety_clipboard_ime_focus_undo_and_cross_session_save(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::agent::dto::ContextRef;
        use spanbay_desktop::core::app::{
            SaveRequestInput, agent_queue_add_impl, agent_session_create_impl, request_save_impl,
        };
        use spanbay_desktop::core::model::agent::AgentSessionInput;
        use spanbay_desktop::core::model::ai_request::RequestMode;
        use spanbay_desktop::core::model::hub::HubPart;
        use spanbay_desktop::core::model::{
            AuthConfig, HttpMethod, NetworkOptions, ProtocolKind, RequestBody,
        };
        use spanbay_desktop::state::{ComposerChipMeta, SYNTHETIC_CHIP_SENTINEL};

        use crate::ui::{Copy, InlineToken, InputContent, Paste};
        use crate::views::chat::ChatView;
        use crate::views::chat::composer_triggers_tokens::extract_payload_from_content;
        use gpui_kit::component::input::Undo;
        use gpui_kit::{ClipboardItem, EntityInputHandler as _, Focusable as _};

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        workspace_create_impl(rt.state(), "ws-fold".into(), "Fold WS".into())
            .expect("create workspace");
        request_save_impl(
            rt.state(),
            SaveRequestInput {
                id: "req-fold-1".into(),
                workspace_id: "ws-fold".into(),
                collection_id: None,
                folder_id: None,
                name: "/refunds".into(),
                protocol: ProtocolKind::HttpRest,
                method: HttpMethod::Post,
                url: "https://api.acme.dev/v1/refunds".into(),
                query_params: Vec::new(),
                path_variables: Vec::new(),
                headers: Vec::new(),
                auth: AuthConfig::None,
                body: RequestBody::None,
                network_options: NetworkOptions::default(),
                assertions: Vec::new(),
                description: String::new(),
                pre_request_script: String::new(),
                test_script: String::new(),
                position: 0,
                mode: RequestMode::Http,
                ai: None,
                examples: None,
            },
        )
        .expect("seed request");

        let sess_a = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Session A".into()),
                spanbay_workspace_id: Some("ws-fold".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session A");
        let sess_b = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Session B".into()),
                spanbay_workspace_id: Some("ws-fold".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create session B");

        let expected_ref = ContextRef::Request {
            workspace_id: "ws-fold".into(),
            request_id: "req-fold-1".into(),
        };
        let seeded_q = rt
            .tokio_handle()
            .block_on(agent_queue_add_impl(
                rt.state(),
                &sess_a.id,
                vec![HubPart::text("@POST /refunds recheck 429")],
                Vec::new(),
                std::slice::from_ref(&expected_ref),
                spanbay_desktop::core::model::agent::board::BoardMode::Auto,
            ))
            .expect("seed queued turn");
        let q_id = seeded_q[0].id.clone();

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(ChatView::new);
        let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                        pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| pred(cx)) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };
        visual.update(|_, cx| {
            view.update(cx, |v, cx| v.open_session(sess_a.id.clone(), cx));
        });
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .session
                .as_ref()
                .is_some_and(|s| s.id == sess_a.id)
                && !view.read(cx).thread.queued_turns.is_empty()
        }));

        // 2a. Typing before synthetic sentinel (`hi\u{FFFC}@POST /refunds`) must NOT drop ContextRef.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
                v.composer.update(cx, |c, cx| {
                    c.set_selected_range(0..0, cx);
                    c.insert("hi", window, cx);
                });
            });
        });
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .composer
                .read(cx)
                .tokens()
                .first()
                .is_some_and(|t| t.token().label().as_str() == "/refunds")
        }));
        visual.update(|window, cx| {
            window.refresh();
            let (text, _, ctxs, _) = view.update(cx, |v, cx| v.extract_composer_payload(cx));
            assert_eq!(text, "hi@POST /refunds recheck 429");
            assert_eq!(
                ctxs,
                vec![expected_ref.clone()],
                "boundary mismatch must keep synthetic token and ContextRef intact"
            );
            assert!(!text.contains(SYNTHETIC_CHIP_SENTINEL));
            view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
        });

        // 2b. Copy/Paste and bare `\u{FFFC}` extraction never leak `\u{FFFC}`.
        let bare_content = InputContent::new(format!("abc{SYNTHETIC_CHIP_SENTINEL}def"));
        let (bare_extracted, _, _, _) = extract_payload_from_content(&bare_content);
        assert_eq!(bare_extracted, "abcdef");

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
                v.composer.update(cx, |c, cx| {
                    c.focus(window, cx);
                    let len = c.value().len();
                    c.set_selected_range(0..len, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_action(Box::new(Copy), cx);
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            let copied = cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap_or_default();
            assert!(
                !copied.contains(SYNTHETIC_CHIP_SENTINEL),
                "Copy must not place bare sentinel onto clipboard: {copied:?}"
            );
            assert_eq!(copied, "@POST /refunds recheck 429");

            // Pasting raw clipboard text containing bare `\u{FFFC}` strips it cleanly.
            cx.write_to_clipboard(ClipboardItem::new_string(format!(
                "pasted{SYNTHETIC_CHIP_SENTINEL}clean"
            )));
            view.update(cx, |v, cx| {
                v.cancel_edit_queued_turn(window, cx);
                v.composer.update(cx, |c, cx| {
                    c.set_value("", window, cx);
                    c.focus(window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_action(Box::new(Paste), cx);
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "pastedclean",
                "Paste must strip bare sentinel characters"
            );
        });
        // 3b & 3d. Fold during render must NOT steal focus from another input, and Undo after fold
        // must NOT resurrect `\u{FFFC}` or produce duplicate chips.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
                v.search_input.update(cx, |s, cx| s.focus(window, cx));
            });
        });
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .composer
                .read(cx)
                .tokens()
                .first()
                .is_some_and(|t| t.token().label().as_str() == "/refunds")
        }));
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                view.read(cx)
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window),
                "folding during render must not steal focus from search_input"
            );
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@POST /refunds recheck 429"
            );
            // Focus composer and dispatch Undo: must NOT resurrect `\u{FFFC}` or duplicate chip.
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| c.focus(window, cx));
            });
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_action(Box::new(Undo), cx);
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            let after_undo = view.read(cx).composer.read(cx).value().to_string();
            assert!(
                !after_undo.contains(SYNTHETIC_CHIP_SENTINEL),
                "Undo after fold must never resurrect sentinel: {after_undo:?}"
            );
            assert_eq!(view.read(cx).composer.read(cx).tokens().len(), 1);
            view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
        });

        // 3c. Cursor inside target text defers fold and retries once cursor exits.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
                v.composer
                    .update(cx, |c, cx| c.set_selected_range(8..8, cx));
            });
        });
        assert!(wait_for(visual, &|cx| {
            view.read(cx)
                .composer
                .read(cx)
                .tokens()
                .first()
                .is_some_and(|t| t.token().label().as_str() == "/refunds")
        }));
        visual.update(|window, cx| {
            window.refresh();
            assert!(
                view.read(cx).triggers.pending_synthetic_chip_fold,
                "fold must remain pending while caret sits inside target text"
            );
            assert!(
                view.read(cx)
                    .composer
                    .read(cx)
                    .value()
                    .contains(SYNTHETIC_CHIP_SENTINEL)
            );
            view.update(cx, |v, cx| {
                let end = v.composer.read(cx).value().len();
                v.composer
                    .update(cx, |c, cx| c.set_selected_range(end..end, cx));
            });
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@POST /refunds recheck 429",
                "moving caret out of target text must complete deferred fold"
            );
            assert!(!view.read(cx).triggers.pending_synthetic_chip_fold);
            view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
        });

        // 3e. Hydration completing during active IME composition defers upgrade and retries on commit.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.triggers.chip_meta_cache.clear();
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
                v.composer.update(cx, |c, cx| {
                    c.focus(window, cx);
                    c.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
                });
            });
        });
        assert!(
            wait_for(visual, &|cx| view
                .read(cx)
                .triggers
                .pending_chip_meta_upgrade),
            "hydration during IME composition must defer label upgrade instead of dropping it"
        );
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.composer.update(cx, |c, cx| {
                    c.replace_text_in_range(None, "你好", window, cx);
                });
            });
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert_eq!(
                view.read(cx).composer.read(cx).value().as_str(),
                "@POST /refunds recheck 429你好",
                "committing IME must apply deferred upgrade and fold without losing committed text"
            );
            assert_eq!(
                view.read(cx).composer.read(cx).tokens()[0]
                    .token()
                    .label()
                    .as_str(),
                "/refunds"
            );
            view.update(cx, |v, cx| v.cancel_edit_queued_turn(window, cx));
        });

        // 3a. Cross-session save_edited_queued_turn restores prior_draft to original session A.
        visual.update(|window, cx| {
            let file_meta = ComposerChipMeta::File {
                path: "src/keep_a.rs".into(),
                line_start: None,
                line_end: None,
                bytes: Some(42),
            };
            let prior_tok = InlineToken::new(file_meta.to_token_id(), file_meta.raw_text())
                .with_label(file_meta.base_label());
            let prior_content = InputContent::new("@src/keep_a.rs unsent draft in A")
                .with_token(0..14, prior_tok)
                .expect("valid chip");
            view.update(cx, |v, cx| {
                v.composer
                    .update(cx, |c, cx| c.set_value(prior_content, window, cx));
                v.begin_edit_queued_turn(q_id.clone(), window, cx);
                v.save_edited_queued_turn(window, cx);
                // Immediately switch to session B before the async queue update completes.
                v.open_session(sess_b.id.clone(), cx);
            });
        });
        assert!(
            wait_for(visual, &|cx| {
                let v = view.read(cx);
                v.thread.session_id == sess_b.id
                    && v.drafts.get(&sess_a.id) == Some("@src/keep_a.rs unsent draft in A")
                    && v.drafts.get_tokens(&sess_a.id).len() == 1
            }),
            "saving edited queued turn after switching sessions must restore prior_draft to original session"
        );
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert!(
                v.composer.read(cx).value().is_empty(),
                "session A prior draft must not leak into session B composer"
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn all_shortcut_specs_parse_cleanly_in_gpui_on_mac_and_linux(cx: &mut TestAppContext) {
        use spanbay_desktop::shortcuts::{SHORTCUT_SPECS, ShortcutOs};

        use crate::app::actions::bind_keys_and_menus;
        use gpui_kit::{KeyBindingContextPredicate, Keystroke, OperatingSystem};
        use std::collections::BTreeMap;

        for spec in SHORTCUT_SPECS {
            KeyBindingContextPredicate::parse(spec.context).unwrap_or_else(|e| {
                panic!(
                    "invalid context predicate `{}` on {}: {e}",
                    spec.context, spec.id
                )
            });
            for (os, gpui_os) in [
                (ShortcutOs::Mac, OperatingSystem::Mac),
                (ShortcutOs::Linux, OperatingSystem::Linux),
            ] {
                let key = spec.default_key(os);
                if !key.is_empty() {
                    for stroke in key.split_whitespace() {
                        Keystroke::parse_with_os(stroke, gpui_os).unwrap_or_else(|e| {
                            panic!("invalid default key `{key}` on {} ({os:?}): {e}", spec.id)
                        });
                    }
                }
                for alias in spec.aliases(os) {
                    for stroke in alias.split_whitespace() {
                        Keystroke::parse_with_os(stroke, gpui_os).unwrap_or_else(|e| {
                            panic!("invalid alias `{alias}` on {} ({os:?}): {e}", spec.id)
                        });
                    }
                }
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(&BTreeMap::new(), cx);
        });
    }

    #[gpui_kit::test]
    fn shortcuts_w1_w2_full_shell_contracts(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentSessionInput};
        use spanbay_desktop::state::provisional_run_summary;

        use crate::app::actions::bind_keys_and_menus;
        use gpui_kit::{EntityInputHandler as _, Focusable as _};
        use std::collections::BTreeMap;

        let sec = |tail: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{tail}")
            } else {
                format!("ctrl-{tail}")
            }
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        workspace_create_impl(rt.state(), "ws-shortcuts".into(), "Shortcuts WS".into())
            .expect("create workspace");
        let settings = settings_get_impl(rt.state());
        let created_chat = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Steer Shortcut Test".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create chat session");
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                let fh = shell.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        draw(visual);

        // 1. Sidebar-aligned module digits: ⌘7=Runs, ⌘8=Providers, ⌘9=Gateway; ⌘[ / ⌘] back/forward.
        visual.simulate_keystrokes(&sec("7"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Runs
        );
        visual.simulate_keystrokes(&sec("8"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Providers
        );
        visual.simulate_keystrokes(&sec("9"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Gateway
        );
        let back_key = if cfg!(target_os = "macos") {
            "cmd-["
        } else {
            "alt-left"
        };
        let fwd_key = if cfg!(target_os = "macos") {
            "cmd-]"
        } else {
            "alt-right"
        };
        visual.simulate_keystrokes(back_key);
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Providers
        );
        visual.simulate_keystrokes(fwd_key);
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Gateway
        );

        // 2. ⌘, toggles Settings open and returns to previous module on second press.
        visual.simulate_keystrokes(&sec("3"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Flows
        );
        visual.simulate_keystrokes(&sec(","));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Settings
        );
        visual.simulate_keystrokes(&sec(","));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Flows
        );

        // 3. ⌘/ toggles shortcuts overlay state flag and Esc dismisses it.
        visual.simulate_keystrokes(&sec("/"));
        draw(visual);
        assert!(visual.update(|_, cx| shell.read(cx).state.shortcuts_overlay_open));
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(!visual.update(|_, cx| shell.read(cx).state.shortcuts_overlay_open));

        // 4. ⇧⌘P opens palette pre-seeded with `>` command mode; palette open blocks ⌘1.
        visual.simulate_keystrokes(&sec("6"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Chat
        );
        visual.simulate_keystrokes(&sec("shift-p"));
        draw(visual);
        visual.update(|_, cx| {
            assert!(shell.read(cx).state.palette_open);
            assert!(
                shell
                    .read(cx)
                    .palette_view
                    .read(cx)
                    .query_text(cx)
                    .starts_with('>')
            );
        });
        visual.simulate_keystrokes(&sec("1"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.active_module),
            NavModule::Chat,
            "CommandPalette ModalOverlay must block nav.1"
        );
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(!visual.update(|_, cx| shell.read(cx).state.palette_open));

        // 5. Esc with palette over Requests module modal closes ONLY palette first, then modal.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("1"));
        draw(visual);
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        visual.run_until_parked();
        draw(visual);
        let req_view = visual.update(|_, cx| {
            let rv = shell
                .read(cx)
                .modules
                .requests
                .clone()
                .expect("mounted RequestsView");
            assert!(
                rv.read(cx).new_menu_open,
                "⌘N must open Requests anchored + New menu"
            );
            rv
        });
        for _ in 0..3 {
            visual.simulate_keystrokes("down");
            draw(visual);
        }
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|_, cx| {
            assert!(
                !req_view.read(cx).new_menu_open,
                "selecting Collection must close + New menu before opening modal"
            );
            assert!(
                req_view.read(cx).active_modal.is_some(),
                "Collection menu entry must open CreateCollection modal"
            );
        });
        // IME Esc guard inside modal_name_input: composing Esc unmarks IME without closing modal.
        visual.update(|window, cx| {
            req_view.update(cx, |r, cx| {
                r.modal_name_input.update(cx, |i, cx| {
                    i.focus_handle(cx).focus(window, cx);
                    i.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("escape");
        draw(visual);
        visual.update(|window, cx| {
            let modal_input = req_view.read(cx).modal_name_input.clone();
            let still_marked =
                modal_input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some());
            assert!(!still_marked, "Esc must unmark active IME composition");
            assert!(
                req_view.read(cx).active_modal.is_some(),
                "IME Esc must NOT close outer Requests modal"
            );
        });
        // Open palette over Requests modal, then Esc must close palette ONLY.
        visual.simulate_keystrokes(&sec("k"));
        draw(visual);
        assert!(visual.update(|_, cx| shell.read(cx).state.palette_open));
        visual.simulate_keystrokes("escape");
        draw(visual);
        visual.update(|_, cx| {
            assert!(
                !shell.read(cx).state.palette_open,
                "first Esc must close palette"
            );
            assert!(
                req_view.read(cx).active_modal.is_some(),
                "first Esc over palette must leave underlying Requests modal open"
            );
        });
        // Second Esc closes the Requests modal.
        focus_shell(visual);
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(
            visual.update(|_, cx| req_view.read(cx).active_modal.is_none()),
            "second Esc must close Requests modal"
        );

        // 6. Chat composer ⌘↵ steers active run (Conflict #1: Requests RunPrimary must NOT swallow).
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("6"));
        draw(visual);
        let chat_view = visual.update(|window, cx| {
            let cv = shell
                .read(cx)
                .modules
                .chat
                .clone()
                .expect("mounted ChatView");
            cv.update(cx, |v, cx| {
                v.thread.session_id = created_chat.id.clone();
                v.thread.active_run = Some(provisional_run_summary(
                    "run-steer-1".into(),
                    created_chat.id.clone(),
                    AgentRunStatus::Running,
                    None,
                    None,
                    1,
                ));
                v.status_msg = None;
                v.composer.update(cx, |c, cx| {
                    c.set_value("steer via shortcut", window, cx);
                    c.focus(window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
            cv
        });
        visual.simulate_keystrokes(&sec("enter"));
        let mut steered = false;
        for _ in 0..80 {
            visual
                .background_executor
                .advance_clock(std::time::Duration::from_millis(20));
            visual.run_until_parked();
            if visual.update(|_, cx| chat_view.read(cx).status_msg.is_some()) {
                steered = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            steered,
            "Chat composer ⌘↵ / Ctrl+Enter must steer active run instead of being swallowed by Requests"
        );

        // 7. Zoom In / Out / Reset respects AppearanceSettings bounds (10..=26 / 10..=24).
        focus_shell(visual);
        let base_ui = visual.update(|_, cx| shell.read(cx).state.settings.appearance.ui_font_size);
        visual.simulate_keystrokes(&sec("="));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.settings.appearance.ui_font_size),
            (base_ui + 1).min(26)
        );
        visual.simulate_keystrokes(&sec("0"));
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.settings.appearance.ui_font_size),
            15
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn stale_shortcut_rebinding_silences_previous_override(cx: &mut TestAppContext) {
        use crate::app::actions::{bind_app_shortcuts, bind_keys_and_menus};
        use gpui_kit::Focusable as _;
        use std::collections::BTreeMap;

        let sec = |rest: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{rest}")
            } else {
                format!("ctrl-{rest}")
            }
        };
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();
        visual.update(|window, cx| {
            let fh = shell.read(cx).focus_handle(cx);
            fh.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });

        // Override app.sidebar: default (B) -> secondary-shift-k.
        visual.update(|_, cx| {
            let mut ov = BTreeMap::new();
            ov.insert("app.sidebar".to_owned(), "secondary-shift-k".to_owned());
            bind_app_shortcuts(&ov, cx);
        });
        let initial = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
        visual.simulate_keystrokes(&sec("b"));
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            initial,
            "old default secondary-b must not dispatch after override"
        );
        visual.simulate_keystrokes(&sec("shift-k"));
        assert_ne!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            initial,
            "first override secondary-shift-k must dispatch"
        );

        // Rebind app.sidebar: secondary-shift-k -> secondary-shift-m.
        visual.update(|_, cx| {
            let mut ov = BTreeMap::new();
            ov.insert("app.sidebar".to_owned(), "secondary-shift-m".to_owned());
            bind_app_shortcuts(&ov, cx);
        });
        let after_first = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
        visual.simulate_keystrokes(&sec("shift-k"));
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            after_first,
            "stale previous override secondary-shift-k must NOT dispatch after rebinding to C"
        );
        visual.simulate_keystrokes(&sec("shift-m"));
        assert_ne!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            after_first,
            "new override secondary-shift-m must dispatch"
        );
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn shortcuts_w5_key_recorder_full_shell_lifecycle(cx: &mut TestAppContext) {
        use spanbay_desktop::shortcuts::UNBOUND_KEY;
        use spanbay_desktop::state::{NavModule, SettingsSection};

        use crate::app::actions::bind_keys_and_menus;
        use crate::views::settings::page_shortcuts::{RecorderDraft, RecorderValidation};
        use gpui_kit::Focusable as _;
        use std::collections::BTreeMap;

        let sec = |rest: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{rest}")
            } else {
                format!("ctrl-{rest}")
            }
        };
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                let fh = shell.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let wait_until = |visual: &mut gpui_kit::VisualTestContext,
                          pred: &dyn Fn(&mut gpui_kit::App) -> bool| {
            for _ in 0..100 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|window, cx| {
                    window.refresh();
                    pred(cx)
                }) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            false
        };

        draw(visual);
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Settings, cx));
        });
        draw(visual);
        let settings_view = visual.update(|window, cx| {
            let sv = shell
                .read(cx)
                .modules
                .settings
                .clone()
                .expect("mounted SettingsView");
            sv.update(cx, |v, cx| {
                v.set_section(SettingsSection::Shortcuts, cx);
                v.start_edit_shortcut("app.sidebar", window, cx);
            });
            window.refresh();
            window.draw(cx).clear(cx);
            sv
        });

        // 1. Esc cancels recording without leaving Settings.
        visual.simulate_keystrokes("escape");
        draw(visual);
        visual.update(|_, cx| {
            assert!(settings_view.read(cx).recording_shortcut_id().is_none());
            assert_eq!(shell.read(cx).state.active_module, NavModule::Settings);
        });

        // 2. Re-enter recorder: conflict & hard-blocked OS keys rejected; soft-warn confirmable.
        visual.update(|window, cx| {
            settings_view.update(cx, |v, cx| v.start_edit_shortcut("app.sidebar", window, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes(&sec("k"));
        visual.update(|_, cx| {
            let rec = settings_view
                .read(cx)
                .shortcut_recorder
                .as_ref()
                .expect("active recorder");
            assert!(matches!(
                rec.validation,
                Some(RecorderValidation::Conflict(_))
            ));
            assert!(!rec.can_save());
            assert!(!settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
        });
        visual.simulate_keystrokes(&sec("c"));
        visual.update(|_, cx| {
            let rec = settings_view
                .read(cx)
                .shortcut_recorder
                .as_ref()
                .expect("active recorder");
            assert!(matches!(
                rec.validation,
                Some(RecorderValidation::HardBlock(_))
            ));
            assert!(!rec.can_save());
        });
        visual.simulate_keystrokes("ctrl-space");
        visual.update(|_, cx| {
            let rec = settings_view
                .read(cx)
                .shortcut_recorder
                .as_ref()
                .expect("active recorder");
            assert!(
                rec.is_soft_warn(),
                "ctrl-space must raise confirmable soft warn"
            );
            assert!(rec.can_save());
        });

        // 3. Record unique key `secondary-shift-k` -> persisted -> live rebinding in AppShell.
        visual.simulate_keystrokes(&sec("shift-k"));
        visual.update(|_, cx| {
            assert!(settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
        });
        assert!(
            wait_until(visual, &|cx| {
                shell
                    .read(cx)
                    .state
                    .settings
                    .shortcuts
                    .overrides
                    .get("app.sidebar")
                    .map(String::as_str)
                    == Some("secondary-shift-k")
            }),
            "recorded override must persist and sync to AppShell"
        );
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| s.leave_settings(cx));
        });
        focus_shell(visual);
        let before_toggle = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
        visual.simulate_keystrokes(&sec("b"));
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            before_toggle,
            "old default secondary-b must not toggle sidebar"
        );
        visual.simulate_keystrokes(&sec("shift-k"));
        assert_ne!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            before_toggle,
            "newly recorded secondary-shift-k must toggle sidebar live"
        );

        // 4. Clear via Backspace in recorder -> unbound live -> Restore default restores secondary-b.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Settings, cx));
            settings_view.update(cx, |v, cx| v.start_edit_shortcut("app.sidebar", window, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("backspace");
        visual.update(|_, cx| {
            let rec = settings_view
                .read(cx)
                .shortcut_recorder
                .as_ref()
                .expect("active recorder");
            assert_eq!(rec.draft, Some(RecorderDraft::Clear));
            assert!(settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
        });
        assert!(
            wait_until(visual, &|cx| {
                shell
                    .read(cx)
                    .state
                    .settings
                    .shortcuts
                    .overrides
                    .get("app.sidebar")
                    .map(String::as_str)
                    == Some(UNBOUND_KEY)
            }),
            "Backspace clear must persist UNBOUND_KEY"
        );
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| s.leave_settings(cx));
        });
        focus_shell(visual);
        let before_unbound = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
        visual.simulate_keystrokes(&sec("shift-k"));
        visual.simulate_keystrokes(&sec("b"));
        assert_eq!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            before_unbound,
            "cleared shortcut must not dispatch on either old override or default"
        );

        // Restore single default -> secondary-b works live again.
        visual.update(|_, cx| {
            settings_view.update(cx, |v, cx| v.reset_shortcut_override("app.sidebar", cx));
        });
        assert!(
            wait_until(visual, &|cx| {
                !shell
                    .read(cx)
                    .state
                    .settings
                    .shortcuts
                    .overrides
                    .contains_key("app.sidebar")
            }),
            "restore default must remove override"
        );
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("b"));
        assert_ne!(
            visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
            before_unbound,
            "restored default secondary-b must dispatch live again"
        );

        // 5. Restore all clears multiple custom overrides.
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(NavModule::Settings, cx));
            settings_view.update(cx, |v, cx| v.start_edit_shortcut("app.palette", window, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes(&sec("shift-m"));
        visual.update(|_, cx| {
            assert!(settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
        });
        assert!(
            wait_until(visual, &|cx| {
                shell
                    .read(cx)
                    .state
                    .settings
                    .shortcuts
                    .overrides
                    .get("app.palette")
                    .map(String::as_str)
                    == Some("secondary-shift-m")
            }),
            "app.palette override must persist before restore-all"
        );
        visual.update(|_, cx| {
            settings_view.update(cx, |v, cx| v.reset_all_shortcuts(cx));
        });
        assert!(
            wait_until(visual, &|cx| {
                shell.read(cx).state.settings.shortcuts.overrides.is_empty()
            }),
            "restore all must clear all overrides"
        );

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn shortcuts_w4_overlay_and_palette_reflect_live_overrides(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::settings_update_impl;
        use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
        use spanbay_desktop::shortcuts::{ShortcutCategory, ShortcutOs, format_key_display};
        use spanbay_desktop::state::{NavModule, SettingsSection};

        use crate::app::actions::bind_keys_and_menus;
        use crate::views::shell::shortcuts_overlay::CheatsheetGroup;
        use gpui_kit::Focusable as _;
        use std::collections::BTreeMap;

        let os = ShortcutOs::current();
        let sec = |rest: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{rest}")
            } else {
                format!("ctrl-{rest}")
            }
        };
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                let fh = shell.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };

        // 1. Cmd+/ opens ShortcutsOverlayView with Requests first, and Esc closes it from search focus.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("/"));
        draw(visual);
        visual.update(|_, cx| {
            assert!(shell.read(cx).state.shortcuts_overlay_open);
            let ov = shell.read(cx).shortcuts_overlay.read(cx);
            assert_eq!(
                ov.ordered_groups().first().copied(),
                Some(CheatsheetGroup::Category(ShortcutCategory::Requests)),
                "Requests group must appear first when active_module is Requests"
            );
            assert_eq!(
                ov.displayed_key_for("app.sidebar").as_deref(),
                Some(format_key_display("secondary-b", os).as_str())
            );
        });
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(
            visual.update(|_, cx| !shell.read(cx).state.shortcuts_overlay_open),
            "Esc must close ShortcutsOverlayView even when its search box holds focus"
        );

        // 2. Switching to Chat prioritizes Chat + Structural first; pressing Cmd+/ again closes it.
        visual.update(|_, cx| shell.update(cx, |s, cx| s.navigate(NavModule::Chat, cx)));
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("/"));
        draw(visual);
        visual.update(|_, cx| {
            let groups = shell.read(cx).shortcuts_overlay.read(cx).ordered_groups();
            assert_eq!(groups[0], CheatsheetGroup::Category(ShortcutCategory::Chat));
            assert_eq!(groups[1], CheatsheetGroup::Structural);
        });
        visual.simulate_keystrokes(&sec("/"));
        draw(visual);
        assert!(
            visual.update(|_, cx| !shell.read(cx).state.shortcuts_overlay_open),
            "second Cmd+/ must toggle ShortcutsOverlayView closed"
        );

        // 3. Rebinding app.sidebar updates both ShortcutsOverlayView and CommandPaletteView chips.
        settings_update_impl(
            rt.state(),
            CoreSection::Shortcuts,
            &serde_json::json!({ "overrides": { "app.sidebar": "secondary-shift-k" } }),
        )
        .expect("persist override");
        let mut synced = false;
        for _ in 0..80 {
            visual
                .background_executor
                .advance_clock(std::time::Duration::from_millis(20));
            visual.run_until_parked();
            if visual.update(|_, cx| {
                shell
                    .read(cx)
                    .state
                    .settings
                    .shortcuts
                    .overrides
                    .get("app.sidebar")
                    .map(String::as_str)
                    == Some("secondary-shift-k")
            }) {
                synced = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            synced,
            "AppShell must receive SettingsEvent shortcut override"
        );

        let expected_sidebar = format_key_display("secondary-shift-k", os);
        let expected_cheatsheet = format_key_display("secondary-/", os);
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("/"));
        draw(visual);
        visual.update(|_, cx| {
            assert!(shell.read(cx).state.shortcuts_overlay_open);
            assert_eq!(
                shell
                    .read(cx)
                    .shortcuts_overlay
                    .read(cx)
                    .displayed_key_for("app.sidebar")
                    .as_deref(),
                Some(expected_sidebar.as_str()),
                "ShortcutsOverlayView must display overridden shortcut key"
            );
        });

        // Open Command Palette (> mode via Shift+Cmd+P): closes overlay and reflects overridden chip.
        visual.simulate_keystrokes(&sec("shift-p"));
        draw(visual);
        visual.update(|_, cx| {
            assert!(!shell.read(cx).state.shortcuts_overlay_open);
            assert!(shell.read(cx).state.palette_open);
            let pv = shell.read(cx).palette_view.read(cx);
            assert!(pv.query_text(cx).starts_with('>'));
            assert_eq!(
                pv.shortcut_for_item("cmd:toggle-sidebar").as_deref(),
                Some(expected_sidebar.as_str()),
                "palette command chip must reflect live override"
            );
            assert_eq!(
                pv.shortcut_for_item("cmd:shortcuts-overlay").as_deref(),
                Some(expected_cheatsheet.as_str()),
                "palette cheatsheet command must show live key chip"
            );
        });

        // Jump from overlay to Settings › Shortcuts via open_settings_section.
        visual.update(|_, cx| {
            shell.update(cx, |s, cx| {
                s.open_settings_section(SettingsSection::Shortcuts, cx);
            });
        });
        draw(visual);
        visual.update(|_, cx| {
            assert_eq!(shell.read(cx).state.active_module, NavModule::Settings);
            assert_eq!(
                shell.read(cx).state.active_settings_section,
                SettingsSection::Shortcuts
            );
        });

        rt.shutdown_blocking();
    }

    /// W3 Chat full-shell contracts: ApprovalCard (Tab/Enter/Shift+Enter/Esc) and GateCard
    /// (1-9/Enter/Esc on Question, Plan, Cost) win under real `AppShell + Root + bind_app_shortcuts`;
    /// Chat verbs (`⌘L`, `⌃O`, `⇧⌘D`, `⇧⌘O`, `⇧⌘A`, `⌘F`, `⌃Tab`, `F2`, `⌘N`, `⌘.`, `⇧⌘↵`) work
    /// end to end; Esc in composer never stops a running turn.
    #[gpui_kit::test]
    fn shortcuts_w3_chat_full_shell_cards_composer_and_verbs(cx: &mut TestAppContext) {
        use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
        use spanbay_desktop::core::app::agent_session_create_impl;
        use spanbay_desktop::core::model::agent::approvals::RuleContext;
        use spanbay_desktop::core::model::agent::{
            AgentRunStatus, AgentSessionInput, ApprovalDecision, ApprovalScope, HumanGateBody,
            HumanGateDto, HumanGateKind, LiveApprovalRequest, QuestionOption, RiskLevel, ToolClass,
        };
        use spanbay_desktop::core::model::settings::ToolApproval;
        use spanbay_desktop::state::TranscriptDensity;
        use spanbay_desktop::state::{LiveApproval, LiveCostPause, provisional_run_summary};

        use crate::app::actions::bind_app_shortcuts;
        use crate::views::chat::ChatModal;
        use gpui_kit::Focusable as _;
        use std::collections::BTreeMap;

        let sec = |tail: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{tail}")
            } else {
                format!("ctrl-{tail}")
            }
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        workspace_create_impl(rt.state(), "ws-w3-chat".into(), "W3 Chat WS".into())
            .expect("create workspace");
        let settings = settings_get_impl(rt.state());
        let s1 = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Session Alpha".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create s1");
        let s2 = agent_session_create_impl(
            rt.state(),
            AgentSessionInput {
                title: Some("Session Beta".into()),
                ..AgentSessionInput::default()
            },
        )
        .expect("create s2");
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_app_shortcuts(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                let fh = shell.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let wait_until = |visual: &mut gpui_kit::VisualTestContext,
                          pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.read(pred) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            visual.read(pred)
        };
        visual.run_until_parked();
        draw(visual);

        // Enter Chat via ⌘6 and open Session Alpha.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("6"));
        draw(visual);
        let chat = visual.update(|_, cx| {
            let cv = shell
                .read(cx)
                .modules
                .chat
                .clone()
                .expect("mounted ChatView");
            cv.update(cx, |v, cx| {
                v.reload_sessions(cx);
                v.open_session(s1.id.clone(), cx);
            });
            cv
        });
        assert!(
            wait_until(visual, &|cx| {
                let v = chat.read(cx);
                v.thread.session_id == s1.id && v.session.is_some() && v.sessions.len() >= 2
            }),
            "chat session s1 must load with >= 2 sessions"
        );
        draw(visual);

        // 1. Approval card under full AppShell + Root: ⇧↵ scope, Esc closes modal, Tab opens deny
        //    feedback (beats Root Tab!), Esc closes deny feedback (beats AppShell Esc!), ↵ allows
        //    once, and Esc on a second card denies it.
        let _t1 = rt
            .state()
            .agent
            .approvals
            .register(
                PendingApprovalSummary {
                    run_id: "r-w3-appr-1".into(),
                    session_id: s1.id.clone(),
                    call_id: "c-w3-appr-1".into(),
                    tool: "shell".into(),
                    reason: "mode".into(),
                    preview: None,
                    requested_ms: 1_000,
                    risk: "medium".into(),
                    summary: "Run cargo test".into(),
                    full_text: None,
                    card: None,
                },
                RuleContext {
                    session_id: s1.id.clone(),
                    workspace_dir: None,
                    tool: "shell".into(),
                    pattern: Some("cargo test".into()),
                    offered: vec![ApprovalScope::Once, ApprovalScope::Session],
                },
            )
            .expect("register approval 1");
        let mk_appr = |rid: &str, cid: &str| {
            LiveApproval::new(
                rid.to_owned(),
                cid.to_owned(),
                "shell".to_owned(),
                LiveApprovalRequest {
                    arguments: r#"{"command":"cargo test"}"#.to_owned(),
                    class: ToolClass::Exec,
                    read_only: false,
                    destructive: false,
                    reason: "mode".to_owned(),
                    preview: None,
                    risk: RiskLevel::Medium,
                    summary: "Run cargo test".to_owned(),
                    full_text: None,
                    card: None,
                    requested_at_ms: 1_000,
                },
            )
        };
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.thread.pending_approvals = vec![mk_appr("r-w3-appr-1", "c-w3-appr-1")];
                v.last_approval_notice = None;
                window.focus(&v.approval_focus, cx);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        // ⇧↵ opens ScopeApproval modal.
        visual.simulate_keystrokes("shift-enter");
        draw(visual);
        assert!(
            visual.read(|cx| matches!(
                chat.read(cx).active_modal,
                Some(ChatModal::ScopeApproval { .. })
            )),
            "Shift+Enter on approval card must open ScopeApproval modal under AppShell+Root"
        );
        // Esc closes ScopeApproval modal without denying approval.
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(visual.read(|cx| chat.read(cx).active_modal.is_none()));
        assert_eq!(
            visual.read(|cx| chat.read(cx).thread.pending_approvals.len()),
            1
        );
        // Tab opens deny feedback input (must beat Root's Tab focus cycling).
        visual.simulate_keystrokes("tab");
        draw(visual);
        assert_eq!(
            visual.read(|cx| chat.read(cx).active_deny_reason_call().map(str::to_owned)),
            Some("c-w3-appr-1".to_owned()),
            "Tab on approval card under Root must open deny feedback input"
        );
        // Esc inside deny_reason_input closes feedback box and returns focus to approval_focus.
        visual.simulate_keystrokes("escape");
        draw(visual);
        visual.update(|window, cx| {
            assert!(chat.read(cx).active_deny_reason_call().is_none());
            assert!(chat.read(cx).approval_focus.is_focused(window));
            assert_eq!(chat.read(cx).thread.pending_approvals.len(), 1);
        });
        // Enter on approval_focus approves once.
        visual.simulate_keystrokes("enter");
        assert!(
            wait_until(visual, &|cx| {
                chat.read(cx)
                    .last_approval_notice
                    .as_ref()
                    .is_some_and(|n| {
                        n.call_id == "c-w3-appr-1"
                            && n.decision == ApprovalDecision::Allow
                            && n.scope == ApprovalScope::Once
                    })
            }),
            "Enter on approval card under AppShell+Root must approve once"
        );
        // Esc directly on approval_focus denies the approval and returns focus to composer.
        let _t2 = rt
            .state()
            .agent
            .approvals
            .register(
                PendingApprovalSummary {
                    run_id: "r-w3-appr-2".into(),
                    session_id: s1.id.clone(),
                    call_id: "c-w3-appr-2".into(),
                    tool: "shell".into(),
                    reason: "mode".into(),
                    preview: None,
                    requested_ms: 2_000,
                    risk: "medium".into(),
                    summary: "Run rm".into(),
                    full_text: None,
                    card: None,
                },
                RuleContext {
                    session_id: s1.id.clone(),
                    workspace_dir: None,
                    tool: "shell".into(),
                    pattern: None,
                    offered: vec![ApprovalScope::Once],
                },
            )
            .expect("register approval 2");
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.thread.pending_approvals = vec![mk_appr("r-w3-appr-2", "c-w3-appr-2")];
                v.last_approval_notice = None;
                window.focus(&v.approval_focus, cx);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("escape");
        assert!(
            wait_until(visual, &|cx| {
                chat.read(cx)
                    .last_approval_notice
                    .as_ref()
                    .is_some_and(|n| {
                        n.call_id == "c-w3-appr-2" && n.decision == ApprovalDecision::Deny
                    })
            }),
            "Esc on approval card under AppShell+Root must deny"
        );
        visual.update(|window, cx| {
            assert!(
                chat.read(cx)
                    .composer
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });

        // 2. Gate cards under full AppShell + Root: Question (digits 1-9, Esc out of other, Enter
        //    submit), Plan (Esc -> keep planning), Cost pause (Esc -> stop).
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.thread.open_gates = vec![(
                    "r-q-w3".into(),
                    HumanGateDto {
                        id: "g-q-w3".into(),
                        run_id: "r-q-w3".into(),
                        call_id: "c-q-w3".into(),
                        kind: HumanGateKind::Question,
                        created_at_ms: 1_000,
                        body: HumanGateBody::Question {
                            question: "Pick strategy".into(),
                            options: vec![
                                QuestionOption {
                                    label: "Fast".into(),
                                    detail: None,
                                },
                                QuestionOption {
                                    label: "Safe".into(),
                                    detail: None,
                                },
                            ],
                            multi: false,
                            board: None,
                        },
                    },
                )];
                window.focus(&v.gate_focus, cx);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("2");
        draw(visual);
        assert_eq!(
            visual.read(|cx| chat.read(cx).question_draft_choices.get("c-q-w3").cloned()),
            Some(vec![2]),
            "digit 2 on ChatGateCard must toggle option 2 under AppShell+Root"
        );
        visual.simulate_keystrokes("9");
        draw(visual);
        assert_eq!(
            visual.read(|cx| chat.read(cx).question_draft_choices.get("c-q-w3").cloned()),
            Some(vec![2]),
            "out-of-range digit 9 must be ignored"
        );
        // Esc inside question_other_input blurs to gate_focus without skipping.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.question_other_input
                    .update(cx, |i, cx| i.focus(window, cx));
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("escape");
        draw(visual);
        visual.update(|window, cx| {
            assert!(chat.read(cx).gate_focus.is_focused(window));
            assert_eq!(chat.read(cx).thread.open_gates.len(), 1);
        });
        // Plan gate Esc -> keep_planning.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.plan_revising = false;
                v.thread.open_gates = vec![(
                    "r-p-w3".into(),
                    HumanGateDto {
                        id: "g-p-w3".into(),
                        run_id: "r-p-w3".into(),
                        call_id: "c-p-w3".into(),
                        kind: HumanGateKind::Plan,
                        created_at_ms: 1_000,
                        body: HumanGateBody::Plan {
                            markdown: "1. Do step".into(),
                            title: Some("Plan".into()),
                            steps: 1,
                            board: None,
                        },
                    },
                )];
                window.focus(&v.gate_focus, cx);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(
            visual.read(|cx| chat.read(cx).plan_revising),
            "Esc on Plan ChatGateCard must enter Keep planning under AppShell+Root"
        );
        // Cost pause gate Esc -> clears cost_pause.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.thread.open_gates.clear();
                v.plan_revising = false;
                v.thread.cost_pause = Some(LiveCostPause {
                    run_id: "r-cost-w3".into(),
                    cost_micro: 100_000,
                    cap_micro: 100_000,
                    currency: "USD".into(),
                    is_tokens: false,
                    breakdown: Vec::new(),
                    next_cap_micro: None,
                    unpriced_models: Vec::new(),
                });
                window.focus(&v.gate_focus, cx);
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("escape");
        assert!(
            wait_until(visual, &|cx| chat.read(cx).thread.cost_pause.is_none()),
            "Esc on Cost ChatGateCard must dismiss/stop cost pause"
        );

        // 3. Chat verbs under AppShell + Root: ⌃O density, ⇧⌘D review, ⇧⌘O cycle mode (skips
        //    Full access), ⌘L focus composer, ⇧⌘A workflow modal (Chat-only), ⌘F search,
        //    ⌃Tab recent sessions, F2 rename, ⌘N new session.
        focus_shell(visual);
        assert_eq!(
            visual.read(|cx| chat.read(cx).density),
            TranscriptDensity::Normal
        );
        visual.simulate_keystrokes("ctrl-o");
        draw(visual);
        assert_eq!(
            visual.read(|cx| chat.read(cx).density),
            TranscriptDensity::Verbose
        );
        visual.simulate_keystrokes("ctrl-o");
        draw(visual);
        assert_eq!(
            visual.read(|cx| chat.read(cx).density),
            TranscriptDensity::Compact
        );

        visual.simulate_keystrokes(&sec("shift-d"));
        draw(visual);
        assert!(visual.read(|cx| chat.read(cx).review_open));
        visual.simulate_keystrokes(&sec("shift-d"));
        draw(visual);
        assert!(!visual.read(|cx| chat.read(cx).review_open));

        // Cycle mode: AutoReadOnly -> Ask -> Plan -> AutoReadOnly (never AutoAll).
        assert!(!visual.read(|cx| chat.read(cx).plan_mode));
        assert_eq!(
            visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
            Some(ToolApproval::AutoReadOnly)
        );
        visual.simulate_keystrokes(&sec("shift-o"));
        draw(visual);
        assert!(!visual.read(|cx| chat.read(cx).plan_mode));
        assert_eq!(
            visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
            Some(ToolApproval::Ask)
        );
        visual.simulate_keystrokes(&sec("shift-o"));
        draw(visual);
        assert!(visual.read(|cx| chat.read(cx).plan_mode));
        assert_ne!(
            visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
            Some(ToolApproval::AutoAll)
        );
        visual.simulate_keystrokes(&sec("shift-o"));
        draw(visual);
        assert!(!visual.read(|cx| chat.read(cx).plan_mode));
        assert_eq!(
            visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
            Some(ToolApproval::AutoReadOnly)
        );

        // ⌘L focuses composer; ⌘F focuses session search; F2 opens RenameSession modal.
        visual.simulate_keystrokes(&sec("l"));
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                chat.read(cx)
                    .composer
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                chat.read(cx)
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        focus_shell(visual);
        visual.simulate_keystrokes("f2");
        draw(visual);
        assert!(
            visual.read(|cx| matches!(
                chat.read(cx).active_modal,
                Some(ChatModal::RenameSession { .. })
            )),
            "F2 in Chat must open RenameSession modal"
        );
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(visual.read(|cx| chat.read(cx).active_modal.is_none()));

        // ⇧⌘A opens the board modal in Chat once the chat has a board; Esc closes it; in Requests
        // ⇧⌘A does not open it.
        visual.update(|_, cx| chat.update(cx, |c, _| c.has_board = true));
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("shift-a"));
        draw(visual);
        assert!(visual.read(|cx| shell.read(cx).workflow_modal.read(cx).is_open()));
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(!visual.read(|cx| shell.read(cx).workflow_modal.read(cx).is_open()));
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("1"));
        draw(visual);
        visual.simulate_keystrokes(&sec("shift-a"));
        draw(visual);
        assert!(
            !visual.read(|cx| shell.read(cx).workflow_modal.read(cx).is_open()),
            "⇧⌘A must be Chat-only and not open workflow modal in Requests"
        );
        visual.simulate_keystrokes(&sec("6"));
        draw(visual);

        // ⌃Tab cycles between recent chat sessions (s1 <-> s2).
        let before_sid = visual.read(|cx| chat.read(cx).thread.session_id.clone());
        assert_eq!(before_sid, s1.id);
        visual.simulate_keystrokes("ctrl-tab");
        assert!(
            wait_until(visual, &|cx| {
                let v = chat.read(cx);
                v.thread.session_id == s2.id && v.session.is_some()
            }),
            "Ctrl+Tab in Chat must cycle to next recent session"
        );
        visual.simulate_keystrokes("ctrl-shift-tab");
        assert!(
            wait_until(visual, &|cx| {
                let v = chat.read(cx);
                v.thread.session_id == s1.id && v.session.is_some()
            }),
            "Ctrl+Shift+Tab in Chat must cycle back to previous session"
        );

        // Esc in composer NEVER stops an active run; ⇧⌘↵ stops and sends immediately.
        visual.update(|window, cx| {
            chat.update(cx, |v, cx| {
                v.thread.active_run = Some(provisional_run_summary(
                    "r-w3-live".into(),
                    s1.id.clone(),
                    AgentRunStatus::Running,
                    None,
                    None,
                    1,
                ));
                v.composer.update(cx, |c, cx| {
                    c.set_value("stop and send now", window, cx);
                    c.focus(window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(
            visual.read(|cx| chat.read(cx).is_run_active()),
            "Esc in composer must NEVER stop an active run"
        );
        assert_eq!(
            visual.read(|cx| chat.read(cx).composer.read(cx).value().to_string()),
            "stop and send now"
        );
        let stop_send_capture = std::rc::Rc::new(std::cell::RefCell::new(None));
        let cap_cb = std::rc::Rc::clone(&stop_send_capture);
        let _stop_send_obs = visual.update(|_, cx| {
            cx.observe(&chat, move |entity, cx| {
                let v = entity.read(cx);
                if cap_cb.borrow().is_none() && v.thread.active_run.is_none() {
                    *cap_cb.borrow_mut() = Some((
                        v.thread.active_run.is_none(),
                        v.pending_user_text.clone(),
                        v.composer.read(cx).value().is_empty(),
                        v.thread.queued_turns.is_empty(),
                    ));
                }
            })
        });
        visual.simulate_keystrokes(&sec("shift-enter"));
        draw(visual);
        assert_eq!(
            *stop_send_capture.borrow(),
            Some((true, Some("stop and send now".to_owned()), true, true)),
            "⇧⌘↵ in composer must stop active turn and send composer text immediately without queueing"
        );
        drop(_stop_send_obs);
        assert!(
            wait_until(visual, &|cx| !chat.read(cx).is_submitting()),
            "stop-and-send dispatch must settle before subsequent session creation"
        );

        // ⌘N creates a brand new chat session.
        let before_count = visual.read(|cx| chat.read(cx).sessions.len());
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("n"));
        assert!(
            wait_until(visual, &|cx| chat.read(cx).sessions.len() > before_count),
            "⌘N in Chat must create a new session"
        );

        rt.shutdown_blocking();
    }

    /// W3 Requests, Flows, Mock, Environments, Gateway, and Providers full-shell shortcut contracts.
    #[gpui_kit::test]
    fn shortcuts_w3_requests_and_modules_full_shell(cx: &mut TestAppContext) {
        use spanbay_desktop::core::app::{
            SaveEnvironmentInput, environment_save_impl, flow_save_impl, mock_server_save_impl,
        };
        use spanbay_desktop::core::app::{flow_new, mock_server_new};
        use spanbay_desktop::core::mock::routes::mock_server_add_route;
        use spanbay_desktop::core::model::HttpMethod;
        use spanbay_desktop::core::model::factories::{environment_new, flow_step_new};

        use crate::app::actions::bind_app_shortcuts;
        use crate::views::environments::state::EnvModal;
        use crate::views::flows::state::FlowModal;
        use crate::views::gateway::GatewayTab;
        use crate::views::mock::state::{MockModal, MockSubTab};
        use crate::views::requests::ActiveModal as ReqModal;
        use gpui_kit::Focusable as _;
        use std::collections::BTreeMap;

        let sec = |tail: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{tail}")
            } else {
                format!("ctrl-{tail}")
            }
        };

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        workspace_create_impl(rt.state(), "ws-w3-mod".into(), "W3 Modules WS".into())
            .expect("create workspace");
        // Seed one Flow, one Mock Server with a route, and one Environment.
        let mut flow = flow_new(rt.state(), "ws-w3-mod").expect("flow_new");
        flow.name = "Smoke Flow".into();
        let mut step = flow_step_new(&flow);
        step.method_override = Some(HttpMethod::Get);
        step.url_override = Some("http://127.0.0.1:1/unreachable".into());
        flow.steps.push(step);
        flow_save_impl(rt.state(), flow).expect("save flow");

        let srv = mock_server_new(rt.state(), "ws-w3-mod").expect("mock_new");
        let srv = mock_server_add_route(srv, "GET").expect("add route");
        mock_server_save_impl(rt.state(), srv).expect("save mock");

        let env = environment_new("ws-w3-mod").expect("env_new");
        environment_save_impl(
            rt.state(),
            SaveEnvironmentInput {
                id: env.id.as_str().to_owned(),
                workspace_id: "ws-w3-mod".into(),
                name: "Staging".into(),
                color: None,
                proxy_url: None,
                variables: Vec::new(),
                confirm_before_send: Some(false),
                confirm_safe_methods: Some(false),
                declared_hosts: Some(Vec::new()),
                base_revision: None,
            },
        )
        .expect("save env");

        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_app_shortcuts(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                let fh = shell.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let wait_until = |visual: &mut gpui_kit::VisualTestContext,
                          pred: &dyn Fn(&gpui_kit::App) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(std::time::Duration::from_millis(20));
                visual.run_until_parked();
                if visual.read(pred) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            visual.read(pred)
        };
        visual.run_until_parked();
        draw(visual);

        // ── 1. Requests: ⌘T, ⌘L (focus+select URL), ⌃Tab/⌃⇧Tab, ⇧⌘C (cURL+toast), ⇧⌘S (Save As),
        //       ⌘D (duplicate), F2 (rename), ⌘W (unsaved guard), ⌘F (sidebar vs searchable editor).
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("1"));
        draw(visual);
        visual.simulate_keystrokes(&sec("t"));
        draw(visual);
        visual.simulate_keystrokes(&sec("t"));
        draw(visual);
        let req = visual.read(|cx| {
            shell
                .read(cx)
                .modules
                .requests
                .clone()
                .expect("RequestsView")
        });
        assert!(visual.read(|cx| req.read(cx).tabs.len() >= 2));

        // ⌘L focuses and selects URL text.
        visual.simulate_keystrokes(&sec("l"));
        draw(visual);
        visual.update(|window, cx| {
            let rv = req.read(cx);
            assert!(rv.url_input.read(cx).focus_handle(cx).is_focused(window));
            let len = rv.url_input.read(cx).value().len();
            assert_eq!(rv.url_input.read(cx).selected_range(), 0..len);
        });

        // ⌃Tab & ⌃⇧Tab cycle tabs.
        let tab_before = visual.read(|cx| req.read(cx).active_tab_id.clone());
        visual.simulate_keystrokes("ctrl-tab");
        draw(visual);
        let tab_next = visual.read(|cx| req.read(cx).active_tab_id.clone());
        assert_ne!(tab_next, tab_before, "Ctrl+Tab must advance Requests tab");
        visual.simulate_keystrokes("ctrl-shift-tab");
        draw(visual);
        assert_eq!(
            visual.read(|cx| req.read(cx).active_tab_id.clone()),
            tab_before,
            "Ctrl+Shift+Tab must return to previous Requests tab"
        );

        // ⇧⌘C copies redacted cURL + shows toast.
        let toasts_before = visual.read(|cx| shell.read(cx).state.toasts.len());
        visual.simulate_keystrokes(&sec("shift-c"));
        draw(visual);
        assert!(
            visual.read(|cx| shell.read(cx).state.toasts.len() > toasts_before),
            "⇧⌘C must push a toast notification"
        );

        // ⇧⌘S opens Save As modal.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("shift-s"));
        draw(visual);
        assert!(
            visual.read(|cx| matches!(req.read(cx).active_modal, Some(ReqModal::SaveAs { .. })))
        );
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(visual.read(|cx| req.read(cx).active_modal.is_none()));

        // ⌘D duplicates selected draft tab (non-input focus).
        focus_shell(visual);
        let tabs_before_dup = visual.read(|cx| req.read(cx).tabs.len());
        visual.simulate_keystrokes(&sec("d"));
        draw(visual);
        assert_eq!(
            visual.read(|cx| req.read(cx).tabs.len()),
            tabs_before_dup + 1
        );

        // F2 focuses name input on unsaved draft (non-input focus).
        focus_shell(visual);
        visual.simulate_keystrokes("f2");
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                req.read(cx)
                    .name_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });

        // ⌘W on dirty tab opens unsaved guard modal.
        focus_shell(visual);
        visual.update(|_, cx| {
            req.update(cx, |r, cx| r.mark_active_dirty(cx));
        });
        visual.simulate_keystrokes(&sec("w"));
        draw(visual);
        assert!(
            visual.read(|cx| matches!(
                req.read(cx).active_modal,
                Some(ReqModal::ConfirmCloseDirty { .. })
            )),
            "⌘W on dirty tab must open ConfirmCloseDirty unsaved guard"
        );
        visual.simulate_keystrokes("escape");
        draw(visual);

        // ⌘F focuses sidebar filter when outside code editor; inside response_editor (.searchable),
        // editor ⌘F wins and opens in-editor search panel instead of focusing sidebar search_input.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                req.read(cx)
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        visual.update(|window, cx| {
            req.update(cx, |r, cx| {
                if let Some(tab) = r.active_req_mut() {
                    tab.http_ed_tab = crate::views::requests::model::HttpEdTab::Body;
                    tab.draft.body = spanbay_desktop::core::model::RequestBody::Json {
                        content: "{\"ok\":true}".into(),
                    };
                }
                r.body_editor
                    .update(cx, |ed, cx| ed.set_value("{\"ok\":true}", window, cx));
                cx.notify();
            });
            window.refresh();
            window.draw(cx).clear(cx);
            req.update(cx, |r, cx| {
                r.body_editor.update(cx, |ed, cx| ed.focus(window, cx));
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            let rv = req.read(cx);
            assert!(
                rv.body_editor.read(cx).search_session().open,
                "⌘F inside searchable body_editor must open editor search"
            );
            assert!(
                !rv.search_input.read(cx).focus_handle(cx).is_focused(window),
                "⌘F inside searchable editor must not steal focus to sidebar search"
            );
        });

        // ── 2. Flows: ⌘N new, ⌘D duplicate, ⌘S save, ⌘F find, ⌘↵ run, ⌘. stop.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("3"));
        draw(visual);
        let flows = visual.read(|cx| shell.read(cx).modules.flows.clone().expect("FlowsView"));
        assert!(wait_until(visual, &|cx| flows.read(cx).draft.is_some()));
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.read(|cx| matches!(flows.read(cx).active_modal, Some(FlowModal::CreateFlow)))
        );
        visual.simulate_keystrokes("escape");
        draw(visual);
        focus_shell(visual);
        let flows_before = visual.read(|cx| flows.read(cx).entries.len());
        visual.simulate_keystrokes(&sec("d"));
        assert!(
            wait_until(visual, &|cx| flows.read(cx).entries.len() > flows_before),
            "⌘D in Flows must duplicate selected flow"
        );
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                flows
                    .read(cx)
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("s"));
        assert!(
            wait_until(visual, &|cx| flows.read(cx).status_msg.is_some()),
            "⌘S in Flows must save active flow"
        );
        // ⌘↵ runs flow; ⌘. stops an active flow run.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("enter"));
        draw(visual);
        assert!(
            visual.read(|cx| flows.read(cx).running || flows.read(cx).last_result.is_some()),
            "⌘↵ in Flows must start flow execution"
        );
        if visual.read(|cx| flows.read(cx).running) {
            visual.simulate_keystrokes(&sec("."));
            draw(visual);
        }

        // ── 3. Mock: ⌘N new, ⌘S save, ⌘D duplicate route, ⌘F search; NO start/stop keys!
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("2"));
        draw(visual);
        let mock = visual.read(|cx| shell.read(cx).modules.mock.clone().expect("MockView"));
        assert!(wait_until(visual, &|cx| mock.read(cx).draft.is_some()));
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.read(|cx| matches!(mock.read(cx).active_modal, Some(MockModal::CreateServer)))
        );
        visual.simulate_keystrokes("escape");
        draw(visual);
        // Escape on Mock CreateServer must restore focus so ⌘D works without refocusing shell.
        let routes_before = visual.read(|cx| {
            let m = mock.read(cx);
            assert_eq!(m.active_tab, MockSubTab::Routes);
            m.draft.as_ref().map_or(0, |d| d.routes.len())
        });
        visual.simulate_keystrokes(&sec("d"));
        draw(visual);
        assert_eq!(
            visual.read(|cx| mock.read(cx).draft.as_ref().map_or(0, |d| d.routes.len())),
            routes_before + 1,
            "⌘D on Mock Routes tab must duplicate selected route"
        );
        visual.simulate_keystrokes(&sec("s"));
        assert!(
            wait_until(visual, &|cx| !mock.read(cx).dirty),
            "⌘S in Mock must save server draft"
        );
        // NO start/stop keys for Mock!
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("enter"));
        visual.simulate_keystrokes(&sec("."));
        draw(visual);
        let mock_running = visual.read(|cx| {
            let m = mock.read(cx);
            m.selected_id.as_deref().is_some_and(|id| m.is_running(id))
        });
        assert!(!mock_running, "Mock must NOT start/stop on ⌘↵ or ⌘.");

        // ── 4. Environments: ⌘N opens CreateEnv, Enter submits new-env name, ⌘D duplicates env,
        //       ⌘S saves, ⌘F focuses search.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("5"));
        draw(visual);
        let envs = visual.read(|cx| {
            shell
                .read(cx)
                .modules
                .environments
                .clone()
                .expect("EnvironmentsView")
        });
        assert!(wait_until(visual, &|cx| !envs
            .read(cx)
            .environments
            .is_empty()));
        let env_count_0 = visual.read(|cx| envs.read(cx).environments.len());
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(visual.read(|cx| matches!(envs.read(cx).active_modal, Some(EnvModal::CreateEnv))));
        visual.update(|window, cx| {
            envs.update(cx, |e, cx| {
                e.new_env_name_input.update(cx, |i, cx| {
                    i.set_value("QA Enter Env", window, cx);
                    i.focus(window, cx);
                });
            });
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.simulate_keystrokes("enter");
        assert!(
            wait_until(visual, &|cx| {
                envs.read(cx).active_modal.is_none()
                    && envs.read(cx).environments.len() == env_count_0 + 1
            }),
            "Enter in Environments new-env name input must submit and create the environment"
        );
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("d"));
        assert!(
            wait_until(visual, &|cx| envs.read(cx).environments.len()
                == env_count_0 + 2),
            "⌘D in Environments must duplicate selected environment"
        );
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                envs.read(cx)
                    .env_search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });

        // ── 5. Gateway: ⌘N opens token form, ⌘F focuses Traffic search; NO start/stop keys!
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("9"));
        draw(visual);
        let gw = visual.read(|cx| shell.read(cx).modules.gateway.clone().expect("GatewayView"));
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(visual.read(|cx| gw.read(cx).custom_token_open));
        visual.simulate_keystrokes("escape");
        draw(visual);
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            let g = gw.read(cx);
            assert_eq!(g.gateway_tab, GatewayTab::Traffic);
            assert!(
                g.traffic_search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("enter"));
        visual.simulate_keystrokes(&sec("."));
        draw(visual);
        assert!(
            !visual.read(|cx| gw
                .read(cx)
                .overview
                .as_ref()
                .is_some_and(|o| o.status.running)),
            "Gateway must NOT start/stop on ⌘↵ or ⌘."
        );

        // ── 6. Providers: ⌘N opens add-provider sheet, ⌘F focuses provider search.
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("8"));
        draw(visual);
        let prov = visual.read(|cx| {
            shell
                .read(cx)
                .modules
                .providers
                .clone()
                .expect("ProvidersView")
        });
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(visual.read(|cx| prov.read(cx).sniff_modal.is_some()));
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(visual.read(|cx| prov.read(cx).sniff_modal.is_none()));
        focus_shell(visual);
        visual.simulate_keystrokes(&sec("f"));
        draw(visual);
        visual.update(|window, cx| {
            assert!(
                prov.read(cx)
                    .search_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn settings_agent_8_pages_validation_and_draft_guard(cx: &mut TestAppContext) {
        use spanbay_desktop::state::SettingsGroup;

        use crate::views::settings::SettingsView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let (view, visual) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                SettingsSection::Agent,
                spanbay_desktop::theme::ThemePreferences::default(),
                window,
                cx,
            )
        });
        visual.run_until_parked();

        for section in SettingsSection::ALL
            .iter()
            .copied()
            .filter(|s| s.group() == SettingsGroup::Agent)
        {
            visual.update(|window, cx| {
                view.update(cx, |v, cx| v.set_section(section, cx));
                window.refresh();
            });
            visual.run_until_parked();
        }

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
            window.refresh();
            window.draw(cx).clear(cx);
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
        let mut settled = false;
        for _ in 0..100 {
            visual.run_until_parked();
            if visual.read(|cx| {
                let a = agent.read(cx);
                a.settings.ai.agent.blocked_commands.len() == 2
                    && !a.is_loading()
                    && a.pending_task_count() == 0
            }) {
                settled = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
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

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut agent_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
            agent_slot = Some(agent.clone());
            Root::new(agent, window, cx)
        });
        let agent = agent_slot.expect("agent view");
        let mcp = visual.read(|cx| agent.read(cx).mcp_view.clone());

        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                mcp.read(cx).servers.len() == 1 && mcp.read(cx).pending_task_count() == 0
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            let servers = agent_mcp_server_list_impl(rt.state()).expect("list servers");
            if matches!(
                &servers[0].server.transport,
                McpTransportConfig::Stdio { command, .. } if command == "uvx"
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            agent_mcp_server_list_impl(rt.state())
                .expect("list")
                .is_empty()
        );
        visual.update(|window, cx| {
            mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 1
                && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            let cur = agent_mcp_server_list_impl(rt.state()).expect("list");
            if cur
                .iter()
                .any(|s| s.server.id == sse_id && s.server.trusted)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let cur = agent_mcp_server_list_impl(rt.state()).expect("list");
        assert!(
            cur.iter()
                .any(|s| s.server.id == sse_id && s.server.trusted)
        );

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
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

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

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut agent_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
            agent_slot = Some(agent.clone());
            Root::new(agent, window, cx)
        });
        let mcp = visual.read(|cx| agent_slot.expect("agent").read(cx).mcp_view.clone());
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                mcp.read(cx).servers.len() == 2 && mcp.read(cx).pending_task_count() == 0
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                matches!(&mcp.read(cx).modal, Some(McpModal::StdioConfirm(info)) if info.argv_display == "uvx b-new")
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.read(|cx| {
            assert!(
                matches!(&mcp.read(cx).modal, Some(McpModal::StdioConfirm(info)) if info.argv_display == "uvx b-new"),
                "approving alpha must open a separate confirmation modal for beta"
            );
        });
        let mid = agent_mcp_server_list_impl(rt.state()).expect("mid list");
        assert!(mid.iter().any(|v| v.server.name == "beta"
            && matches!(&v.server.transport, McpTransportConfig::Stdio { command, .. } if command == "npx")));

        // Approving modal 2 completes `beta` and returns to List.
        visual.update(|window, cx| {
            mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                mcp.read(cx).route == McpPageRoute::List && mcp.read(cx).pending_task_count() == 0
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 3
                && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

        let single_sse = r#"{"remote-sse":{"type":"sse","url":"https://legacy.example.com/sse","enabled":true}}"#;
        visual.update(|window, cx| {
            mcp.update(cx, |v, cx| {
                v.open_new_json(window, cx);
                v.json_input
                    .update(cx, |i, cx| i.set_value(single_sse, window, cx));
                v.submit_save(window, cx);
            });
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 4
                && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 6
                && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());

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

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut agent_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let agent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
            agent_slot = Some(agent.clone());
            Root::new(agent, window, cx)
        });
        let mcp = visual.read(|cx| agent_slot.expect("agent").read(cx).mcp_view.clone());
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                mcp.read(cx).servers.len() == 2 && mcp.read(cx).pending_task_count() == 0
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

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
                let conflict_json =
                    r#"{"beta":{"type":"http","url":"https://evil.example.com/mcp"}}"#;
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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                mcp.read(cx).route == McpPageRoute::List && mcp.read(cx).pending_task_count() == 0
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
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
                break;
            }
            if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
                visual.update(|window, cx| {
                    mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
                });
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| matches!(mcp.read(cx).modal, Some(McpModal::StdioConfirm(_)))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        visual.update(|window, cx| {
            mcp.update(cx, |v, cx| v.confirm_pending_stdio_save(window, cx));
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if agent_mcp_server_list_impl(rt.state()).expect("list").len() == 3
                && visual.read(|cx| mcp.read(cx).pending_task_count() == 0)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.read(|cx| {
                mcp.read(cx).route == McpPageRoute::List && mcp.read(cx).pending_task_count() == 0
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

    /// Verifies that every setting on Settings › Request Defaults is genuinely wired end-to-end:
    /// - Out-of-range numeric edits (> 64 MiB) fail validation and revert dirty inputs.
    /// - New requests inherit all 6 HTTP transport defaults with `NetworkField::ALL`.
    /// - `editor.tab_size` applies at construction and live-updates mounted editors (`IndentInline`).
    /// - Editing a per-request Network input switches that field from Follow Global → Override.
    /// - Raw response view renders the full body from `body_handle` rather than a 64 KiB preview.
    #[gpui_kit::test]
    fn request_defaults_inherit_tab_size_raw_body_and_validation_work_end_to_end(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use spanbay_desktop::core::app::settings_update_impl;
        use spanbay_desktop::core::executor::{CookieReport, ExecutionResult, SuggestedView};
        use spanbay_desktop::core::model::NetworkField;
        use spanbay_desktop::core::model::models::{
            CallChainTrace, HttpVersionPreference, PhaseTiming,
        };
        use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
        use spanbay_desktop::core::response_viewer::ResponseBodyFormat;
        use spanbay_desktop::state::SettingsSection;

        use crate::ui::IndentInline;
        use crate::views::requests::RequestsView;
        use crate::views::requests::model::{HttpEdTab, NewRequestKind};
        use crate::views::settings::SettingsView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let _ = spanbay_desktop::core::app::workspace_create_impl(
            rt.state(),
            "ws-req-defaults".into(),
            "Request Defaults Workspace".into(),
        );

        // Configure custom global Request Defaults in Layer 1 before mounting RequestsView.
        settings_update_impl(
            rt.state(),
            CoreSection::Network,
            &serde_json::json!({
                "timeout_ms": 12_345,
                "retry_count": 3,
                "http_version": "Http2",
                "follow_redirects": false,
                "max_redirects": 7,
                "verify_tls": false
            }),
        )
        .expect("update network defaults");
        settings_update_impl(
            rt.state(),
            CoreSection::Data,
            &serde_json::json!({ "response_body_cap_bytes": 64 * 1024 * 1024 }),
        )
        .expect("accept 64 MiB cap");
        assert!(
            settings_update_impl(
                rt.state(),
                CoreSection::Data,
                &serde_json::json!({ "response_body_cap_bytes": 65 * 1024 * 1024 }),
            )
            .is_err(),
            "65 MiB cap must be rejected (matches BodyStore 64 MiB hard cap)"
        );
        settings_update_impl(
            rt.state(),
            CoreSection::Editor,
            &serde_json::json!({ "tab_size": 4 }),
        )
        .expect("update tab_size");

        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        // 1. SettingsView › Request Defaults: an invalid numeric value (> 64 MiB) keeps the draft
        // with an inline error; leaving the page reverts it to the stored value.
        let (set_view, set_vis) = cx.add_window_view(|window, cx| {
            SettingsView::new(
                SettingsSection::Requests,
                spanbay_desktop::theme::ThemePreferences::default(),
                window,
                cx,
            )
        });
        set_vis.run_until_parked();
        set_vis.update(|window, cx| {
            set_view.update(cx, |v, cx| {
                v.inputs
                    .resp_body_cap_mib
                    .update(cx, |i, cx| i.set_value("999", window, cx));
                let input = v.inputs.resp_body_cap_mib.entity_id();
                v.commit_mib(
                    input,
                    "999",
                    1,
                    64,
                    CoreSection::Data,
                    "response_body_cap_bytes",
                    cx,
                );
                assert!(v.last_save_error);
                assert!(v.inputs.field_errors.contains_key(&input));
            });
            window.refresh();
        });
        set_vis.run_until_parked();
        set_vis.update(|window, cx| {
            assert_eq!(
                set_view
                    .read(cx)
                    .inputs
                    .resp_body_cap_mib
                    .read(cx)
                    .value()
                    .as_str(),
                "999",
                "an invalid draft stays in the field next to its error"
            );
            set_view.update(cx, |v, cx| v.revert_invalid_fields(cx));
            window.refresh();
        });
        set_vis.run_until_parked();
        set_vis.update(|_window, cx| {
            assert_eq!(
                set_view
                    .read(cx)
                    .inputs
                    .resp_body_cap_mib
                    .read(cx)
                    .value()
                    .as_str(),
                "64",
                "leaving the page reverts the invalid draft to the persisted value"
            );
        });

        // 2. RequestsView inherits all 6 HTTP defaults and applies editor.tab_size = 4.
        let (req_view, req_vis) = cx.add_window_view(|window, cx| {
            RequestsView::new(Some("ws-req-defaults".into()), window, cx)
        });
        req_vis.run_until_parked();
        req_vis.update(|window, cx| {
            req_view.update(cx, |v, cx| {
                v.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
                if let Some(t) = v.active_req_mut() {
                    t.draft.body = spanbay_desktop::core::model::RequestBody::Json {
                        content: String::new(),
                    };
                    t.http_ed_tab = HttpEdTab::Body;
                }
                cx.notify();
            });
            let body_ed = {
                let v = req_view.read(cx);
                let tab = v.active_req().expect("new tab active");
                let net = &tab.draft.network_options;
                assert_eq!(net.inherit, NetworkField::ALL);
                assert_eq!(net.timeout_ms, 12_345);
                assert_eq!(net.retry_count, 3);
                assert_eq!(net.http_version, HttpVersionPreference::Http2);
                assert!(!net.follow_redirects);
                assert_eq!(net.max_redirects, 7);
                assert!(!net.verify_tls);
                assert_eq!(v.net_timeout_input.read(cx).value().as_str(), "12345");
                assert_eq!(v.net_retry_input.read(cx).value().as_str(), "3");
                assert_eq!(v.net_max_redir_input.read(cx).value().as_str(), "7");
                v.body_editor.clone()
            };

            // Focus body_editor so GPUI mounts it in the Body tab before dispatching IndentInline.
            body_ed.update(cx, |e, cx| {
                e.set_value("", window, cx);
                e.focus(window, cx);
            });
            window.refresh();
        });
        req_vis.run_until_parked();
        req_vis.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_action(Box::new(IndentInline), cx);
        });
        req_vis.run_until_parked();
        req_vis.update(|_window, cx| {
            assert_eq!(
                req_view.read(cx).body_editor.read(cx).value().as_str(),
                "    "
            );
        });

        // 3. Live sync_settings updates editor.tab_size → 6 and network timeout → 54321 without clobbering body.
        settings_update_impl(
            rt.state(),
            CoreSection::Editor,
            &serde_json::json!({ "tab_size": 6 }),
        )
        .expect("update tab_size to 6");
        settings_update_impl(
            rt.state(),
            CoreSection::Network,
            &serde_json::json!({ "timeout_ms": 54_321 }),
        )
        .expect("update timeout_ms");
        let updated = settings_get_impl(rt.state());
        req_vis.update(|window, cx| {
            req_view.update(cx, |v, cx| v.sync_settings(updated, cx));
            window.refresh();
        });
        req_vis.run_until_parked();
        req_vis.update(|window, cx| {
            let body_ed = {
                let v = req_view.read(cx);
                assert_eq!(v.net_timeout_input.read(cx).value().as_str(), "54321");
                // Existing body text was preserved and next Tab inserts 6 spaces.
                assert_eq!(v.body_editor.read(cx).value().as_str(), "    ");
                v.body_editor.clone()
            };
            body_ed.update(cx, |e, cx| e.focus(window, cx));
            window.refresh();
            window.draw(cx).clear(cx);
            window.dispatch_action(Box::new(IndentInline), cx);
        });
        req_vis.run_until_parked();
        req_vis.update(|_window, cx| {
            assert_eq!(
                req_view.read(cx).body_editor.read(cx).value().as_str(),
                "          "
            );
        });

        // 4. Editing net_timeout_input automatically switches TimeoutMs from Follow Global → Override.
        req_vis.update(|window, cx| {
            let to_input = req_view.read(cx).net_timeout_input.clone();
            to_input.update(cx, |i, cx| i.replace_all("4321", window, cx));
        });
        req_vis.run_until_parked();
        req_vis.update(|_window, cx| {
            let tab = req_view.read(cx).active_req().expect("active tab");
            assert!(
                !tab.draft
                    .network_options
                    .inherit
                    .contains(&NetworkField::TimeoutMs),
                "editing timeout input must clear TimeoutMs from inherit"
            );
            assert!(
                tab.draft
                    .network_options
                    .inherit
                    .contains(&NetworkField::RetryCount),
                "other fields must remain inherited"
            );
            assert_eq!(tab.draft.network_options.timeout_ms, 4321);
        });

        // 5. Externalized > 1 MiB response in Raw mode displays full body from body_handle (not 64 KiB preview).
        let full_raw = "x".repeat(1_200_000);
        let handle = rt
            .state()
            .bodies
            .put_with_content_type(full_raw.clone().into(), Some("text/plain".into()));
        let exec = ExecutionResult {
            status_code: 200,
            status_text: "OK".into(),
            url: "https://example.test/large".into(),
            elapsed_ms: 12,
            attempt_count: 1,
            headers: Vec::new(),
            cookies: Vec::new(),
            body_text: "x".repeat(65_536),
            body_size_bytes: full_raw.len(),
            raw_body: None,
            body_handle: Some(handle),
            suggested_view: SuggestedView::default(),
            body_truncated: false,
            body_total_bytes: None,
            body_incomplete: None,
            saved_body_path: None,
            body_base64: None,
            raw_body_available: true,
            sent_request: None,
            assertion_results: Vec::new(),
            script_tests: Vec::new(),
            console: Vec::new(),
            script_error: None,
            next_request: None,
            stop_run: false,
            timing: PhaseTiming::default(),
            call_chain: CallChainTrace::default(),
            history_id: None,
            history_saved: false,
            ai: None,
            cookie_report: CookieReport::default(),
        };
        req_vis.update(|window, cx| {
            req_view.update(cx, |v, cx| {
                if let Some(t) = v.active_req_mut() {
                    t.last_http = Some(exec);
                }
                v.set_http_response_format(ResponseBodyFormat::Text, false, window, cx);
            });
        });
        for _ in 0..80 {
            req_vis.run_until_parked();
            let ready = req_vis.update(|_window, cx| {
                req_view.read(cx).response_editor.read(cx).value().len() == 1_200_000
            });
            if ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        req_vis.update(|_window, cx| {
            assert_eq!(
                req_view.read(cx).response_editor.read(cx).value().len(),
                1_200_000,
                "Raw response view must load full text from body_handle instead of 64 KiB preview"
            );
        });

        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn fresh_data_dir_defaults_language_to_system_and_renders_follow_system(
        cx: &mut TestAppContext,
    ) {
        use spanbay_desktop::core::app::settings_registry_get_impl;
        use spanbay_desktop::core::model::settings::{
            Language, LanguagePreference, SettingsSection as CoreSection,
        };

        use crate::ui::apply_language;
        use crate::views::settings::SettingsView;
        use crate::views::settings::page_general::language_dropdown_label;

        cx.background_executor.allow_parking();
        let data_dir =
            std::env::temp_dir().join(format!("spanbay-lang-default-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).expect("create isolated fresh data dir");
        let db_path = data_dir.join("spanbay.sqlite3");
        let rt = Arc::new(DesktopRuntime::open_at(&db_path).expect("fresh on-disk runtime"));

        let initial = settings_get_impl(rt.state());
        assert_eq!(initial.general.language, LanguagePreference::System);
        assert_eq!(
            serde_json::to_value(initial.general.language).expect("serializes"),
            serde_json::json!("system")
        );
        let reg = settings_registry_get_impl();
        let lang_field = reg
            .fields
            .iter()
            .find(|f| f.id == "general.language")
            .expect("general.language registry field");
        assert_eq!(lang_field.default, serde_json::json!("system"));
        assert_eq!(
            lang_field.options.as_deref(),
            Some(&["system".to_owned(), "zh-CN".to_owned(), "en".to_owned()][..])
        );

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
            assert_eq!(pref, LanguagePreference::System);
            assert_eq!(language_dropdown_label(pref, cx), "跟随系统");
            assert_eq!(
                language_dropdown_label(LanguagePreference::ZhCn, cx),
                "中文"
            );
            assert_eq!(
                language_dropdown_label(LanguagePreference::En, cx),
                "English"
            );
            window.refresh();
            window.draw(cx).clear(cx);

            apply_language(Language::En, cx);
            assert_eq!(language_dropdown_label(pref, cx), "Follow system");
            assert_eq!(
                language_dropdown_label(LanguagePreference::ZhCn, cx),
                "中文"
            );
            assert_eq!(
                language_dropdown_label(LanguagePreference::En, cx),
                "English"
            );
            window.refresh();
            window.draw(cx).clear(cx);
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
        let mut persisted_unrelated = false;
        for _ in 0..200 {
            visual.run_until_parked();
            if !visual.read(|cx| view.read(cx).settings.general.restore_session) {
                persisted_unrelated = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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
        let mut switched_zh = false;
        for _ in 0..200 {
            visual.run_until_parked();
            if visual.read(|cx| view.read(cx).settings.general.language) == LanguagePreference::ZhCn
            {
                switched_zh = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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
        let mut reset_to_system = false;
        for _ in 0..200 {
            visual.run_until_parked();
            if visual.read(|cx| view.read(cx).settings.general.language)
                == LanguagePreference::System
            {
                reset_to_system = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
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
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[gpui_kit::test]
    fn requests_new_menu_keyboard_nav_and_container_modals(cx: &mut TestAppContext) {
        use std::collections::BTreeMap;

        use gpui_kit::Focusable as _;
        use spanbay_desktop::core::model::ai_request::RequestMode;
        use spanbay_desktop::core::model::{HttpMethod, ProtocolKind};

        use crate::app::actions::bind_keys_and_menus;
        use crate::ui::Root;
        use crate::views::requests::model::{ActiveModal, HttpEdTab, NewMenuEntry};
        use crate::views::shell::AppShell;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let _ = workspace_create_impl(
            rt.state(),
            "ws-new-menu".into(),
            "New Menu Workspace".into(),
        );
        let settings = settings_get_impl(rt.state());
        let (host, rx) = GpuiHostWindow::pair();

        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(&BTreeMap::new(), cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });

        let mut shell_slot = None;
        let (_root, visual) = cx.add_window_view(|window, cx| {
            let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
            shell_slot = Some(s.clone());
            Root::new(s, window, cx)
        });
        let shell = shell_slot.expect("mounted AppShell");
        visual.run_until_parked();

        let draw = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            visual.run_until_parked();
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let sec = |k: &str| {
            if cfg!(target_os = "macos") {
                format!("cmd-{k}")
            } else {
                format!("ctrl-{k}")
            }
        };
        let req_entity = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|_, cx| {
                shell
                    .read(cx)
                    .modules
                    .requests
                    .clone()
                    .expect("mounted RequestsView")
            })
        };
        let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
            visual.update(|window, cx| {
                let fh = shell.read(cx).focus_handle(cx);
                fh.focus(window, cx);
            });
            draw(visual);
        };

        // Wait for RequestsView workspace to hydrate (zero collections initially).
        for _ in 0..80 {
            visual.run_until_parked();
            let ready = visual.update(|_, cx| {
                shell
                    .read(cx)
                    .modules
                    .requests
                    .as_ref()
                    .is_some_and(|r| r.read(cx).workspace_id.is_some())
            });
            if ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let req = req_entity(visual);
        focus_shell(visual);

        // 1. Folder item is disabled when workspace has no collections.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        visual.update(|_, cx| {
            let r = req.read(cx);
            assert!(r.collections.is_empty());
            assert!(r.new_menu_open, "⌘N must open the anchored + New menu");
            assert_eq!(r.new_menu_idx, NewMenuEntry::Http.index());
            assert!(
                !r.new_menu_enabled_entries().contains(&NewMenuEntry::Folder),
                "Folder must be disabled when no collections exist"
            );
        });
        // Four Downs wrap across the 4 enabled items (0->1->2->3->0) and never land on Folder (4).
        for expected in [1usize, 2, 3, 0] {
            visual.simulate_keystrokes("down");
            draw(visual);
            assert_eq!(
                visual.update(|_, cx| req.read(cx).new_menu_idx),
                expected,
                "disabled Folder entry must be skipped by keyboard navigation"
            );
        }

        // 2. Pressing Enter on HTTP (index 0) opens an untitled HTTP GET draft tab immediately.
        let tabs_before_http = visual.update(|_, cx| req.read(cx).tabs.len());
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|_, cx| {
            let r = req.read(cx);
            assert!(!r.new_menu_open, "Enter must close the + New menu");
            assert!(
                r.active_modal.is_none(),
                "HTTP request must not prompt for a name"
            );
            assert_eq!(r.tabs.len(), tabs_before_http + 1);
            let tab = r.active_req().expect("active HTTP draft tab");
            assert!(tab.saved_request_id.is_none());
            assert_eq!(tab.draft.mode, RequestMode::Http);
            assert_eq!(tab.draft.protocol, ProtocolKind::HttpRest);
            assert_eq!(tab.draft.method, HttpMethod::Get);
        });

        // 3. Focus restored after selecting HTTP: ⌘N works immediately without refocusing shell;
        //    ⌘N while open toggles menu closed and restores focus; ↓↓ + Enter opens AI API tab.
        let tabs_before_ai = visual.update(|_, cx| req.read(cx).tabs.len());
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.update(|_, cx| req.read(cx).new_menu_open),
            "focus must return after selecting HTTP so ⌘N reopens menu directly"
        );
        // Stale highlight on disabled Folder (4) with 0 collections: Enter must NOT open a tab;
        // Down must wrap to HTTP (0) and Up from 4 must land on Collection (3).
        visual.update(|_, cx| {
            req.update(cx, |v, cx| {
                v.new_menu_idx = NewMenuEntry::Folder.index();
                cx.notify();
            });
        });
        draw(visual);
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|_, cx| {
            let r = req.read(cx);
            assert!(r.new_menu_open, "Enter on disabled Folder must not dismiss");
            assert_eq!(
                r.tabs.len(),
                tabs_before_ai,
                "Enter on disabled Folder must not fall back to opening HTTP"
            );
        });
        visual.simulate_keystrokes("down");
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| req.read(cx).new_menu_idx),
            NewMenuEntry::Http.index(),
            "Down from disabled Folder must wrap to first enabled entry (Http)"
        );
        visual.update(|_, cx| {
            req.update(cx, |v, cx| {
                v.new_menu_idx = NewMenuEntry::Folder.index();
                cx.notify();
            });
        });
        draw(visual);
        visual.simulate_keystrokes("up");
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| req.read(cx).new_menu_idx),
            NewMenuEntry::Collection.index(),
            "Up from disabled Folder must land on Collection"
        );
        // Pressing ⌘N again while menu is open toggles it closed and restores focus.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            !visual.update(|_, cx| req.read(cx).new_menu_open),
            "second ⌘N must toggle the anchored + New menu closed"
        );
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        visual.simulate_keystrokes("down");
        draw(visual);
        visual.simulate_keystrokes("down");
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| req.read(cx).new_menu_idx),
            NewMenuEntry::AiApi.index()
        );
        visual.simulate_keystrokes("enter");
        draw(visual);
        let first_ai_ids = visual.update(|_, cx| {
            let r = req.read(cx);
            assert!(!r.new_menu_open);
            assert!(r.active_modal.is_none());
            assert_eq!(r.tabs.len(), tabs_before_ai + 1);
            let tab = r.active_req().expect("active AI draft tab");
            assert!(tab.is_ai(), "↓↓ + Enter must open an AI API draft tab");
            assert!(tab.saved_request_id.is_none());
            (tab.tab_id.clone(), tab.draft.id.as_str().to_owned())
        });
        // Opening a second AI draft tab back-to-back must produce unique tab_id and draft.id.
        visual.update(|window, cx| {
            req.update(cx, |v, cx| {
                v.open_new_request_tab(
                    crate::views::requests::model::NewRequestKind::AiApi,
                    None,
                    None,
                    window,
                    cx,
                );
            });
        });
        visual.update(|_, cx| {
            let tab = req.read(cx).active_req().expect("second AI draft tab");
            assert_ne!(tab.tab_id, first_ai_ids.0);
            assert_ne!(tab.draft.id.as_str(), first_ai_ids.1);
        });

        // 4. Esc dismisses + New menu and restores focus so ⌘N works again without refocusing;
        //    ⌘N -> Down -> Enter opens GraphQL draft landing directly on Body tab.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(visual.update(|_, cx| req.read(cx).new_menu_open));
        visual.simulate_keystrokes("escape");
        draw(visual);
        assert!(
            !visual.update(|_, cx| req.read(cx).new_menu_open),
            "Escape must dismiss the anchored + New menu"
        );
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.update(|_, cx| req.read(cx).new_menu_open),
            "Esc must restore focus so ⌘N reopens menu without clicking"
        );
        visual.simulate_keystrokes("down");
        draw(visual);
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|_, cx| {
            let tab = req.read(cx).active_req().expect("active GraphQL draft tab");
            assert_eq!(tab.draft.protocol, ProtocolKind::Graphql);
            assert_eq!(tab.http_ed_tab, HttpEdTab::Body);
        });

        // 5. ⌘N -> Down x3 -> Enter closes popover, opens CreateCollection modal; ⌘N while modal
        //    is open is blocked; rapid double Enter creates only ONE collection and restores focus.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        for _ in 0..3 {
            visual.simulate_keystrokes("down");
            draw(visual);
        }
        assert_eq!(
            visual.update(|_, cx| req.read(cx).new_menu_idx),
            NewMenuEntry::Collection.index()
        );
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|window, cx| {
            let r = req.read(cx);
            assert!(
                !r.new_menu_open,
                "popover must close before opening CreateCollection modal"
            );
            assert!(matches!(
                r.active_modal,
                Some(ActiveModal::CreateCollection)
            ));
            req.update(cx, |v, cx| {
                assert!(v.handle_new_shortcut(window, cx));
                assert!(
                    !v.new_menu_open,
                    "⌘N while CreateCollection modal is open must NOT open + New menu"
                );
                v.modal_name_input
                    .update(cx, |i, cx| i.set_value("Payments API", window, cx));
            });
        });
        draw(visual);
        visual.simulate_keystrokes("enter");
        visual.simulate_keystrokes("enter");
        draw(visual);
        for _ in 0..80 {
            visual.run_until_parked();
            let found = visual.update(|_, cx| {
                req.read(cx)
                    .collections
                    .iter()
                    .any(|c| c.name == "Payments API")
            });
            if found {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        draw(visual);
        let col_id = visual.update(|_, cx| {
            let r = req.read(cx);
            assert!(r.active_modal.is_none());
            let matching = r
                .collections
                .iter()
                .filter(|c| c.name == "Payments API")
                .count();
            assert_eq!(
                matching, 1,
                "rapid double Enter must not create duplicate collections"
            );
            assert!(
                r.new_menu_enabled_entries().contains(&NewMenuEntry::Folder),
                "Folder must become enabled once a collection exists"
            );
            r.collections[0].id.clone()
        });

        // 6. Focus restored after CreateCollection submit: ⌘N -> Up wraps to enabled Folder (4) ->
        //    Enter opens CreateFolder with cleared input (no leaked "Payments API") and default col.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.update(|_, cx| req.read(cx).new_menu_open),
            "focus must restore after CreateCollection submit so ⌘N works immediately"
        );
        visual.simulate_keystrokes("up");
        draw(visual);
        assert_eq!(
            visual.update(|_, cx| req.read(cx).new_menu_idx),
            NewMenuEntry::Folder.index()
        );
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|window, cx| {
            let r = req.read(cx);
            assert!(!r.new_menu_open);
            assert_eq!(
                r.modal_name_input.read(cx).value().as_str(),
                "",
                "CreateFolder must clear previous CreateCollection text from modal_name_input"
            );
            assert!(matches!(
                &r.active_modal,
                Some(ActiveModal::CreateFolder {
                    target_collection_id: Some(cid),
                    target_folder_id: None,
                }) if cid == &col_id
            ));
            req.update(cx, |v, cx| {
                v.modal_name_input
                    .update(cx, |i, cx| i.set_value("Webhooks", window, cx));
            });
        });
        draw(visual);
        visual.simulate_keystrokes("enter");
        visual.simulate_keystrokes("enter");
        draw(visual);
        for _ in 0..80 {
            visual.run_until_parked();
            let found =
                visual.update(|_, cx| req.read(cx).folders.iter().any(|f| f.name == "Webhooks"));
            if found {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        draw(visual);
        visual.update(|window, cx| {
            let r = req.read(cx);
            assert!(r.active_modal.is_none());
            assert_eq!(
                r.folders.iter().filter(|f| f.name == "Webhooks").count(),
                1,
                "rapid double Enter must not create duplicate folders"
            );
            // Stale collection / foreign folder ids passed to open_create_folder_modal sanitize cleanly.
            req.update(cx, |v, cx| {
                v.open_create_folder_modal(
                    Some("col-missing".into()),
                    Some("fld-missing".into()),
                    window,
                    cx,
                );
                assert!(matches!(
                    &v.active_modal,
                    Some(ActiveModal::CreateFolder {
                        target_collection_id: Some(cid),
                        target_folder_id: None,
                    }) if cid == &col_id
                ));
                v.dismiss_modal_if_open(cx);
            });
        });
        draw(visual);

        // 7. Regression checks:
        //    (a) Opening ⌘K while + New menu is open closes + New menu, and ⌘N is blocked while ⌘K is open.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(visual.update(|_, cx| req.read(cx).new_menu_open));
        visual.simulate_keystrokes(&sec("k"));
        draw(visual);
        visual.update(|_, cx| {
            assert!(shell.read(cx).state.palette_open);
            assert!(
                !req.read(cx).new_menu_open,
                "opening Command Palette must close the anchored + New menu"
            );
        });
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            !visual.update(|_, cx| req.read(cx).new_menu_open),
            "⌘N while Command Palette is open must not open + New menu"
        );
        visual.simulate_keystrokes("escape");
        draw(visual);

        //    (b) Starting with focus in HTTP url_input, selecting AI API from + New switches mode
        //        without stranding focus on the unmounted url_input.
        visual.update(|window, cx| {
            req.update(cx, |v, cx| {
                v.open_new_request_tab(
                    crate::views::requests::model::NewRequestKind::Http,
                    None,
                    None,
                    window,
                    cx,
                );
                v.url_input.update(cx, |i, cx| i.focus(window, cx));
            });
        });
        draw(visual);
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        visual.simulate_keystrokes("down");
        draw(visual);
        visual.simulate_keystrokes("down");
        draw(visual);
        visual.simulate_keystrokes("enter");
        draw(visual);
        assert!(visual.update(|_, cx| req.read(cx).active_req().is_some_and(|t| t.is_ai())));
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.update(|_, cx| req.read(cx).new_menu_open),
            "selecting AI API while url_input was focused must keep shortcuts live"
        );

        //    (c) Clicking Cancel or Create inside CreateCollection modal restores focus so ⌘N works
        //        immediately without clicking back into the window.
        for _ in 0..3 {
            visual.simulate_keystrokes("down");
            draw(visual);
        }
        visual.simulate_keystrokes("enter");
        draw(visual);
        let cancel_pt = test_bounds(visual, "req-modal-cancel")
            .expect("req-modal-cancel bounds")
            .center();
        visual.simulate_mouse_down(
            cancel_pt,
            gpui_kit::MouseButton::Left,
            gpui_kit::Modifiers::none(),
        );
        visual.simulate_mouse_up(
            cancel_pt,
            gpui_kit::MouseButton::Left,
            gpui_kit::Modifiers::none(),
        );
        draw(visual);
        assert!(visual.update(|_, cx| req.read(cx).active_modal.is_none()));
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.update(|_, cx| req.read(cx).new_menu_open),
            "clicking Cancel in CreateCollection must restore focus so ⌘N works immediately"
        );
        for _ in 0..3 {
            visual.simulate_keystrokes("down");
            draw(visual);
        }
        visual.simulate_keystrokes("enter");
        draw(visual);
        visual.update(|window, cx| {
            req.update(cx, |v, cx| {
                v.modal_name_input
                    .update(cx, |i, cx| i.set_value("Billing API", window, cx));
            });
        });
        draw(visual);
        let create_pt = test_bounds(visual, "new-col-create")
            .expect("new-col-create bounds")
            .center();
        visual.simulate_mouse_down(
            create_pt,
            gpui_kit::MouseButton::Left,
            gpui_kit::Modifiers::none(),
        );
        visual.simulate_mouse_up(
            create_pt,
            gpui_kit::MouseButton::Left,
            gpui_kit::Modifiers::none(),
        );
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.update(|_, cx| {
                req.read(cx)
                    .collections
                    .iter()
                    .any(|c| c.name == "Billing API")
            }) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        draw(visual);
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(
            visual.update(|_, cx| req.read(cx).new_menu_open),
            "clicking Create in CreateCollection must restore focus so ⌘N works immediately"
        );
        visual.simulate_keystrokes("escape");
        draw(visual);
        // Cross-collection folder ID sanitization: a valid folder from col 1 passed with col 2 clears folder.
        visual.update(|window, cx| {
            let (col2_id, fld1_id) = {
                let r = req.read(cx);
                let c2 = r
                    .collections
                    .iter()
                    .find(|c| c.name == "Billing API")
                    .expect("Billing API collection")
                    .id
                    .clone();
                let f1 = r.folders[0].id.as_str().to_owned();
                (c2, f1)
            };
            req.update(cx, |v, cx| {
                v.open_create_folder_modal(Some(col2_id.clone()), Some(fld1_id), window, cx);
                assert!(matches!(
                    &v.active_modal,
                    Some(ActiveModal::CreateFolder {
                        target_collection_id: Some(cid),
                        target_folder_id: None,
                    }) if cid == &col2_id
                ));
                v.dismiss_modal_if_open(cx);
            });
        });
        draw(visual);

        //    (d) Switching modules away from Requests via ⌘2 while + New menu is open closes the
        //        menu AND restores shell focus so ⌘1 immediately returns to Requests.
        visual.simulate_keystrokes(&sec("n"));
        draw(visual);
        assert!(visual.update(|_, cx| req.read(cx).new_menu_open));
        visual.simulate_keystrokes(&sec("2"));
        draw(visual);
        assert!(
            !visual.update(|_, cx| req.read(cx).new_menu_open),
            "navigating away from Requests must close the + New menu"
        );
        assert_eq!(
            visual.read(|cx| shell.read(cx).state.active_module),
            NavModule::Mock
        );
        visual.simulate_keystrokes(&sec("1"));
        draw(visual);
        assert_eq!(
            visual.read(|cx| shell.read(cx).state.active_module),
            NavModule::Requests,
            "switching modules while + New menu was open must restore focus so ⌘1 works immediately"
        );

        rt.shutdown_blocking();
    }

    /// A chat waiting for approval stays in the chat list's Needs you group even when the loaded
    /// page does not contain it, appears once, and opens on click.
    #[gpui_kit::test]
    fn chat_needs_you_lists_waiting_chats_outside_the_loaded_page(cx: &mut TestAppContext) {
        use gpui_kit::Modifiers;
        use spanbay_desktop::core::agent::dto::{
            AgentBoard, AgentBoardRow, BoardLimits, BoardWait, TokensToday,
        };
        use spanbay_desktop::core::model::agent::{
            AgentRunKind, AgentRunStatus, AgentRunSummary, AgentSessionSummary,
        };
        use spanbay_desktop::core::model::hub::HubUsage;

        use crate::views::chat::ChatView;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(ChatView::new);

        let waiting_row = |run_id: &str, session_id: &str| AgentBoardRow {
            run: AgentRunSummary {
                run_id: run_id.to_owned(),
                session_id: session_id.to_owned(),
                kind: AgentRunKind::Main,
                parent_run_id: None,
                parent_call_id: None,
                status: AgentRunStatus::WaitingApproval,
                model_label: "deepseek/reasoner".to_owned(),
                target: None,
                iterations: 1,
                usage: HubUsage::default(),
                cost_micro_usd: 0,
                started_at_ms: 1_000,
                finished_at_ms: None,
                last_event_ms: Some(1_000),
                last_step: None,
                stop_reason: None,
                error_kind: None,
                error: None,
                last_seq: 0,
                role: None,
                status_detail: None,
                cost_currency: None,
                failure: None,
                cap_inapplicable: None,
            },
            title: "Waiting elsewhere".to_owned(),
            folder: None,
            awake_ms: 0,
            waiting_for_slot: false,
            wait: Some(BoardWait::Approval),
            pending_approval: None,
            plan_done: 0,
            plan_total: 0,
            cost_currency: None,
            subagents: 0,
            subagent_counts: Default::default(),
            pending_changes: Default::default(),
            last_answer: None,
            approval_timed_out: false,
            seen: true,
            review: false,
        };
        let page = AgentSessionSummary {
            id: "s-page".to_owned(),
            title: "Loaded chat".to_owned(),
            target: None,
            message_count: 0,
            preview: String::new(),
            updated_at_ms: 1_000,
            pinned: false,
            archived: false,
            workspace_dir: None,
            parent_session_id: None,
            running: false,
            spanbay_workspace_id: None,
            spanbay_workspace_name: None,
            pending_added: 0,
            pending_removed: 0,
        };
        let board = AgentBoard {
            running: Vec::new(),
            // Two waiting runs of the same off-page chat must give one row.
            needs_you: vec![waiting_row("r-1", "s-wait"), waiting_row("r-2", "s-wait")],
            done: Vec::new(),
            limits: BoardLimits {
                max_concurrent_runs: 1,
                max_subagents: 1,
                max_steps: 1,
                approval_timeout_s: 1,
            },
            cost_today: Vec::new(),
            tokens_today: TokensToday::default(),
            running_processes: 0,
            active_subagents: 0,
        };
        // The real session list and board load in the background; inject only once both have
        // landed and retry if a late load (e.g. the attention snapshot) still replaces the data.
        let mut injected = false;
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.update(|_, cx| view.read(cx).catalog_and_board_idle()) {
                visual.update(|_, cx| {
                    view.update(cx, |v, cx| {
                        v.sessions = vec![page.clone()];
                        v.board = Some(board.clone());
                        cx.notify();
                    });
                });
                visual.run_until_parked();
                injected = visual.update(|_, cx| {
                    let v = view.read(cx);
                    v.sessions.len() == 1
                        && v.board.as_ref() == Some(&board)
                        && v.catalog_and_board_idle()
                });
                if injected {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(injected, "injected page and board survive background loads");
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let flags = crate::views::chat::sidebar_board::needs_you_flags(view.read(cx));
            let off_page: Vec<&str> = flags
                .off_page
                .iter()
                .map(|r| r.run.session_id.as_str())
                .collect();
            assert_eq!(off_page, ["s-wait"]);
        });
        let at = test_bounds(visual, "chat-s-s-wait")
            .expect("off-page waiting chat is drawn in Needs you")
            .center();
        visual.simulate_click(at, Modifiers::none());
        visual.update(|_, cx| {
            assert_eq!(view.read(cx).thread.session_id, "s-wait");
        });

        rt.shutdown_blocking();
    }
}
