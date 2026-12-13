//! The shell: modules, palettes, theme toggle, overlays, appearance and the quit guard.

use super::support::*;

#[gpui_kit::test]
fn the_shell_renders_every_module_and_palette(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::settings::Language;

    let rt = open_runtime(cx);
    workspace_create_impl(
        rt.state(),
        "ws-gpui-test".into(),
        "GPUI Test Workspace".into(),
    )
    .expect("workspace");
    let settings = settings_get_impl(rt.state());

    let (shell, visual) = mount_shell(cx);

    // Render every module, palette variant, Settings page and shell overlay without a panic.
    for module in NavModule::ALL {
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(module, cx));
            window.refresh();
        });
        visual.run_until_parked();
    }

    for pid in PaletteId::ALL {
        for is_dark in [false, true] {
            visual.update(|window, cx| {
                apply_palette(pid, is_dark, &settings.appearance, cx);
                redraw(window, cx);
            });
        }
    }
    for language in [Language::ZhCn, Language::En] {
        visual.update(|_, cx| crate::ui::apply_language(language, cx));
        for section in SettingsSection::ALL {
            visual.update(|window, cx| {
                shell.update(cx, |s, cx| s.open_settings_section(section, cx));
                redraw(window, cx);
            });
            visual.run_until_parked();
        }
    }

    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.open_utility(UtilityDialog::ImportExport, window, cx);
        });
        window.refresh();
    });
    visual.run_until_parked();

    // Command Palette (⌘K) opens and closes.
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
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, true, &settings.appearance, cx);
    });

    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();
    let custom_prefs = ThemePreferences {
        palette: PaletteId::Amber,
        accent: AccentChoice::Preset(AccentPreset::Teal),
        syntax_theme: SyntaxThemeId::RosePine,
    };
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| s.set_theme_prefs(custom_prefs, cx));
        apply_palette(PaletteId::Amber, true, &settings.appearance, cx);
        redraw(window, cx);
    });
    let button = test_bounds(visual, "tb-theme")
        .expect("theme button bounds")
        .center();
    let wait_for = |visual: &mut gpui_kit::VisualTestContext, mode| {
        poll_until(visual, |visual| {
            visual.read(|cx| shell.read(cx).state.settings.appearance.theme == mode)
        })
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

    let rt = open_runtime(cx);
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

    let (shell, visual) = mount_shell(cx);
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
fn window_close_guard_checks_unsaved_edits_and_running_services_before_quitting(
    cx: &mut TestAppContext,
) {
    use std::sync::atomic::Ordering;

    use spanbay_desktop::core::app::mock_server_new;
    use spanbay_desktop::core::app::{mock_server_save_impl, mock_server_start_impl};
    use spanbay_desktop::core::model::settings::Language;

    use crate::ui::apply_language;

    let rt = open_runtime(cx);
    workspace_create_impl(
        rt.state(),
        "ws-quit-guard".into(),
        "Quit Guard Workspace".into(),
    )
    .expect("workspace");
    let (host, rx) = GpuiHostWindow::pair();
    let host_for_test = Arc::clone(&host);

    cx.update(|cx| {
        apply_language(Language::ZhCn, cx);
    });

    let (shell, visual) = mount_shell_with(cx, (host, rx));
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
        redraw(window, cx);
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
        redraw(window, cx);

        apply_language(Language::En, cx);
        redraw(window, cx);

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
    mock_server_start_impl(rt.state(), "ws-quit-guard".into(), srv_id).expect("start mock server");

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
        redraw(window, cx);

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
    expect_soon(visual, |visual| {
        visual.update(|_, cx| shell.read(cx).allow_close_flag().load(Ordering::SeqCst))
    });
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
        for syntax_theme in SyntaxThemeId::ALL {
            for dark in [false, true] {
                let prefs = ThemePreferences {
                    palette: PaletteId::Slate,
                    accent: AccentChoice::Preset(AccentPreset::Emerald),
                    syntax_theme,
                };
                apply_theme(prefs, dark, &settings.appearance, &settings.editor, cx);
                assert_eq!(syntax_palette(cx).id, syntax_theme);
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
        redraw(window, cx);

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
        redraw(window, cx);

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
        redraw(window, cx);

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
        redraw(window, cx);
    });

    rt.shutdown_blocking();
}
