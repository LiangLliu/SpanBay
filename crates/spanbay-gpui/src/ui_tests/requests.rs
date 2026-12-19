//! The Requests workbench: tree, tabs, editors, response pane and the New menu.

use super::support::*;

#[gpui_kit::test]
fn requests_workbench_full_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::ai_request::RequestMode;
    use spanbay_desktop::core::model::{AuthConfig, RequestBody};
    use spanbay_desktop::core::snippets::SnippetLanguage;

    use crate::views::requests::RequestsView;
    use crate::views::requests::model::{AiEdTab, HttpEdTab, NewRequestKind, OpenTab};

    let rt = open_runtime(cx);
    workspace_create(
        rt.state(),
        "ws-req-test".into(),
        "Requests Test Workspace".into(),
    )
    .expect("workspace");

    let (view, visual) =
        cx.add_window_view(|window, cx| RequestsView::new(Some("ws-req-test".into()), window, cx));
    visual.run_until_parked();

    // 1. Create a collection and wait for Tokio blocking save + reload to land in GPUI.
    visual.update(|_window, cx| {
        view.update(cx, |v, cx| v.create_collection("Core API".into(), cx));
    });
    expect_soon(visual, |visual| {
        visual.update(|_window, cx| {
            view.read(cx)
                .collections
                .iter()
                .any(|c| c.name == "Core API")
        })
    });
    visual.update(|window, _| window.refresh());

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

    // 6. The code snippet modal fills its editor (per-language output is pinned by the
    //    snippet service fixture).
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_code_snippets_modal(window, cx);
            v.snippet_editor
                .update(cx, |e, cx| e.set_value("", window, cx));
            v.refresh_snippet(SnippetLanguage::ALL[0], false, window, cx);
        });
        window.refresh();
    });
    expect_soon(visual, |visual| {
        visual.update(|_window, cx| {
            !view
                .read(cx)
                .snippet_editor
                .read(cx)
                .value()
                .trim()
                .is_empty()
        })
    });
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            assert!(v.dismiss_modal_if_open(cx));
        });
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
    expect_soon(visual, |visual| {
        visual.update(|_window, cx| view.read(cx).folders.iter().any(|f| f.name == "Orders"))
    });
    visual.update(|window, cx| {
        assert!(view.read(cx).active_modal.is_none());
        assert!(
            view.read(cx).folders.iter().any(|f| f.name == "Orders"),
            "CreateFolder Enter submit must persist folder"
        );
        window.refresh();
    });

    // 10. Switching to a brand-new empty workspace automatically opens a ready draft tab.
    workspace_create(
        rt.state(),
        "ws-req-empty".into(),
        "Fresh Empty Workspace".into(),
    )
    .expect("workspace");
    visual.update(|_window, cx| {
        view.update(cx, |v, cx| {
            v.set_workspace(Some("ws-req-empty".into()), cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.update(|_window, cx| !view.read(cx).tabs.is_empty())
    });
    visual.update(|window, cx| {
        assert!(view.read(cx).active_req().is_some());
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
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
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

    let rt = open_runtime(cx);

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
        redraw(window, cx);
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

        use crate::ui::{PayloadBlockOptions, PayloadViewer, payload_block};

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

            // Toggle Raw restores the exact compact string; toggle Wrap flips soft-wrap state.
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

/// Verifies that every setting on Settings › Request Defaults is genuinely wired end-to-end:
/// - New requests inherit all 6 HTTP transport defaults with `NetworkField::ALL`.
/// - `editor.tab_size` applies at construction and live-updates mounted editors (`IndentInline`).
/// - Editing a per-request Network input switches that field from Follow Global → Override.
/// - Raw response view renders the full body from `body_handle` rather than a 64 KiB preview.
#[gpui_kit::test]
fn request_defaults_inherit_tab_size_and_raw_body_work_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use spanbay_desktop::core::app::settings_update;
    use spanbay_desktop::core::executor::{CookieReport, ExecutionResult, SuggestedView};
    use spanbay_desktop::core::model::NetworkField;
    use spanbay_desktop::core::model::models::{
        CallChainTrace, HttpVersionPreference, PhaseTiming,
    };
    use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
    use spanbay_desktop::core::response_viewer::ResponseBodyFormat;

    use crate::ui::IndentInline;
    use crate::views::requests::RequestsView;
    use crate::views::requests::model::{HttpEdTab, NewRequestKind};

    let rt = open_runtime(cx);
    workspace_create(
        rt.state(),
        "ws-req-defaults".into(),
        "Request Defaults Workspace".into(),
    )
    .expect("workspace");

    // Configure custom global Request Defaults in Layer 1 before mounting RequestsView.
    settings_update(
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
    settings_update(
        rt.state(),
        CoreSection::Editor,
        &serde_json::json!({ "tab_size": 4 }),
    )
    .expect("update tab_size");
    // The editor globals must reflect the settings before any editor is constructed.
    let settings = settings_get(rt.state());
    cx.update(|cx| apply_palette(PaletteId::Ming, false, &settings.appearance, cx));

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
        redraw(window, cx);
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
    settings_update(
        rt.state(),
        CoreSection::Editor,
        &serde_json::json!({ "tab_size": 6 }),
    )
    .expect("update tab_size to 6");
    settings_update(
        rt.state(),
        CoreSection::Network,
        &serde_json::json!({ "timeout_ms": 54_321 }),
    )
    .expect("update timeout_ms");
    let updated = settings_get(rt.state());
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
        redraw(window, cx);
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
    expect_soon(req_vis, |req_vis| {
        req_vis.update(|_window, cx| {
            req_view.read(cx).response_editor.read(cx).value().len() == 1_200_000
        })
    });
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
fn requests_new_menu_keyboard_nav_and_container_modals(cx: &mut TestAppContext) {
    use std::collections::BTreeMap;

    use gpui_kit::Focusable as _;
    use spanbay_desktop::core::model::ai_request::RequestMode;
    use spanbay_desktop::core::model::{HttpMethod, ProtocolKind};

    use crate::app::actions::bind_keys_and_menus;
    use crate::views::requests::model::{ActiveModal, HttpEdTab, NewMenuEntry};

    let rt = open_runtime(cx);
    workspace_create(
        rt.state(),
        "ws-new-menu".into(),
        "New Menu Workspace".into(),
    )
    .expect("workspace");

    cx.update(|cx| {
        bind_keys_and_menus(&BTreeMap::new(), cx);
    });

    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    let draw = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            redraw(window, cx);
        });
        visual.run_until_parked();
        visual.update(|window, cx| {
            redraw(window, cx);
        });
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
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            shell
                .read(cx)
                .modules
                .requests
                .as_ref()
                .is_some_and(|r| r.read(cx).workspace_id.is_some())
        })
    });
    let req = req_entity(visual);
    focus_shell(visual);

    // 1. Folder item is disabled when workspace has no collections.
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
    draw(visual);
    assert!(
        !visual.update(|_, cx| req.read(cx).new_menu_open),
        "second ⌘N must toggle the anchored + New menu closed"
    );
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
    draw(visual);
    assert!(visual.update(|_, cx| req.read(cx).new_menu_open));
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(
        !visual.update(|_, cx| req.read(cx).new_menu_open),
        "Escape must dismiss the anchored + New menu"
    );
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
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
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            req.read(cx)
                .collections
                .iter()
                .any(|c| c.name == "Payments API")
        })
    });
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
    visual.simulate_keystrokes(&sec_key("n"));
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
    expect_soon(visual, |visual| {
        visual.update(|_, cx| req.read(cx).folders.iter().any(|f| f.name == "Webhooks"))
    });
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
    visual.simulate_keystrokes(&sec_key("n"));
    draw(visual);
    assert!(visual.update(|_, cx| req.read(cx).new_menu_open));
    visual.simulate_keystrokes(&sec_key("k"));
    draw(visual);
    visual.update(|_, cx| {
        assert!(shell.read(cx).state.palette_open);
        assert!(
            !req.read(cx).new_menu_open,
            "opening Command Palette must close the anchored + New menu"
        );
    });
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
    draw(visual);
    visual.simulate_keystrokes("down");
    draw(visual);
    visual.simulate_keystrokes("down");
    draw(visual);
    visual.simulate_keystrokes("enter");
    draw(visual);
    assert!(visual.update(|_, cx| req.read(cx).active_req().is_some_and(|t| t.is_ai())));
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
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
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            req.read(cx)
                .collections
                .iter()
                .any(|c| c.name == "Billing API")
        })
    });
    draw(visual);
    visual.simulate_keystrokes(&sec_key("n"));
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
    visual.simulate_keystrokes(&sec_key("n"));
    draw(visual);
    assert!(visual.update(|_, cx| req.read(cx).new_menu_open));
    visual.simulate_keystrokes(&sec_key("2"));
    draw(visual);
    assert!(
        !visual.update(|_, cx| req.read(cx).new_menu_open),
        "navigating away from Requests must close the + New menu"
    );
    assert_eq!(
        visual.read(|cx| shell.read(cx).state.active_module),
        NavModule::Mock
    );
    visual.simulate_keystrokes(&sec_key("1"));
    draw(visual);
    assert_eq!(
        visual.read(|cx| shell.read(cx).state.active_module),
        NavModule::Requests,
        "switching modules while + New menu was open must restore focus so ⌘1 works immediately"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn requests_sidebar_rename_preserves_clean_and_dirty_tabs_and_oauth2_password_clear(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::request_get_with_revision;
    use spanbay_desktop::core::model::{
        AuthConfig, HttpMethod, KeyValue, OAuth2ClientAuth, OAuth2GrantType, RequestBody,
    };

    use crate::views::requests::RequestsView;
    use crate::views::requests::model::{OpenTab, TreeItemKind};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-ren-8".into(), "Rename WS".into()).expect("create workspace");
    let req_clean = seed_http_request(
        &rt,
        "ws-ren-8",
        "req-clean-8",
        "Original Clean",
        HttpMethod::Get,
        "https://api.example.com/clean",
    );
    let req_dirty = seed_http_request(
        &rt,
        "ws-ren-8",
        "req-dirty-8",
        "Original Dirty",
        HttpMethod::Post,
        "https://api.example.com/dirty",
    );

    let (view, visual) =
        cx.add_window_view(|window, cx| RequestsView::new(Some("ws-ren-8".into()), window, cx));
    expect_soon(visual, |visual| {
        visual.update(|_, cx| view.read(cx).requests.len() == 2)
    });

    // Open both clean and dirty tabs; make `req-dirty-8` active with live edits in URL, body,
    // and OAuth2 Password (`alice:secret-pw`).
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_request_tab(&req_clean, window, cx);
            v.open_request_tab(&req_dirty, window, cx);
            if let Some(tab) = v.active_req_mut() {
                tab.draft.body = RequestBody::Json {
                    content: "{\"v\":1}".into(),
                };
                tab.draft.auth = AuthConfig::OAuth2 {
                    grant_type: OAuth2GrantType::Password,
                    access_token_url: "https://auth.example.com/token".into(),
                    client_id: "cid".into(),
                    client_secret_ref: String::new(),
                    username: "alice".into(),
                    password_ref: "secret-pw".into(),
                    scope: "read".into(),
                    authorization_url: String::new(),
                    redirect_port: None,
                    client_auth: OAuth2ClientAuth::Body,
                    extra_params: Vec::<KeyValue>::new(),
                };
            }
            v.hydrate_active_tab(window, cx);
            v.url_input.update(cx, |i, cx| {
                i.set_value("https://api.example.com/dirty-edited", window, cx);
            });
            v.body_editor
                .update(cx, |e, cx| e.set_value("{\"v\":2}", window, cx));
        });
        redraw(window, cx);
    });

    // 1. Sidebar rename on background clean tab updates its name + revision and keeps it clean.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.rename_tree_item(
                TreeItemKind::Request,
                "req-clean-8".into(),
                "Renamed Clean".into(),
                cx,
            );
        });
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            view.read(cx)
                .requests
                .iter()
                .any(|r| r.id == "req-clean-8" && r.name == "Renamed Clean")
        })
    });
    visual.update(|_, cx| {
        let db_clean = request_get_with_revision(rt.state(), "ws-ren-8", "req-clean-8")
            .expect("get clean")
            .expect("clean exists");
        let clean_tab = view
            .read(cx)
            .tabs
            .iter()
            .find_map(|t| match t {
                OpenTab::Request(r) if r.saved_request_id.as_deref() == Some("req-clean-8") => {
                    Some(r.as_ref())
                }
                _ => None,
            })
            .expect("clean tab open");
        assert_eq!(clean_tab.draft.name, "Renamed Clean");
        assert_eq!(clean_tab.revision, db_clean.revision);
        assert_eq!(clean_tab.draft.url, "https://api.example.com/clean");
        assert!(!clean_tab.dirty, "clean tab must stay clean after rename");
    });

    // 2. Sidebar rename on active dirty tab keeps live edited URL & body, updates name_input and
    //    revision, and saves cleanly without StaleWriteConfirm or reverting the rename.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.rename_tree_item(
                TreeItemKind::Request,
                "req-dirty-8".into(),
                "Renamed Dirty".into(),
                cx,
            );
        });
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            view.read(cx)
                .requests
                .iter()
                .any(|r| r.id == "req-dirty-8" && r.name == "Renamed Dirty")
        })
    });
    visual.update(|window, cx| {
        redraw(window, cx);
        let v = view.read(cx);
        assert_eq!(v.name_input.read(cx).value().as_str(), "Renamed Dirty");
        assert_eq!(
            v.url_input.read(cx).value().as_str(),
            "https://api.example.com/dirty-edited",
            "sidebar rename must never overwrite live edited URL"
        );
        assert_eq!(
            v.body_editor.read(cx).value().as_str(),
            "{\"v\":2}",
            "sidebar rename must never overwrite live edited body"
        );
        let active = v.active_req().expect("active dirty tab");
        assert!(active.dirty, "dirty tab must remain dirty after rename");
        assert_eq!(active.draft.name, "Renamed Dirty");

        // Saving the dirty tab uses the fresh revision from the rename (no Conflict modal).
        view.update(cx, |v, cx| v.save_active_tab(false, window, cx));
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            view.read(cx)
                .active_req()
                .is_some_and(|t| !t.dirty && !t.saving)
        })
    });
    visual.update(|window, cx| {
        assert!(
            view.read(cx).active_modal.is_none(),
            "saving after sidebar rename must not trigger StaleWriteConfirm"
        );
        let saved_dirty = request_get_with_revision(rt.state(), "ws-ren-8", "req-dirty-8")
            .expect("get dirty")
            .expect("dirty exists");
        assert_eq!(saved_dirty.name, "Renamed Dirty");
        assert_eq!(saved_dirty.url, "https://api.example.com/dirty-edited");
        assert_eq!(
            saved_dirty.body,
            RequestBody::Json {
                content: "{\"v\":2}".into()
            }
        );

        // 3. Clearing `:password` or the whole `username:password` in OAuth2 Password clears `password_ref`.
        view.update(cx, |v, cx| {
            v.auth_f1
                .update(cx, |i, cx| i.set_value("alice", window, cx));
            v.snapshot_active_tab(cx);
        });
        match &view.read(cx).active_req().expect("active").draft.auth {
            AuthConfig::OAuth2 {
                username,
                password_ref,
                ..
            } => {
                assert_eq!(username, "alice");
                assert!(
                    password_ref.is_empty(),
                    "removing `:password` must clear password_ref"
                );
            }
            other => panic!("expected OAuth2, got {other:?}"),
        }

        view.update(cx, |v, cx| {
            v.auth_f1
                .update(cx, |i, cx| i.set_value("bob:pw2", window, cx));
            v.snapshot_active_tab(cx);
            v.auth_f1.update(cx, |i, cx| i.set_value("", window, cx));
            v.snapshot_active_tab(cx);
        });
        match &view.read(cx).active_req().expect("active").draft.auth {
            AuthConfig::OAuth2 {
                username,
                password_ref,
                ..
            } => {
                assert!(username.is_empty());
                assert!(
                    password_ref.is_empty(),
                    "clearing username:password must clear password_ref"
                );
            }
            other => panic!("expected OAuth2, got {other:?}"),
        }
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn proxy_mask_isolation_and_container_auth_dirty_save_races(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{collection_list, request_get_with_revision, settings_update};
    use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
    use spanbay_desktop::core::model::{AuthConfig, NetworkField, RequestBody};

    use crate::views::requests::RequestsView;
    use crate::views::requests::model::{ContainerSection, HttpEdTab, NewRequestKind, OpenTab};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-proxy-auth".into(), "Proxy & Auth WS".into())
        .expect("create workspace");
    settings_update(
        rt.state(),
        CoreSection::Network,
        &serde_json::json!({ "proxy_url": "http://alice:secret@proxy:8080" }),
    )
    .expect("set global proxy with credentials");

    let (view, visual) = cx
        .add_window_view(|window, cx| RequestsView::new(Some("ws-proxy-auth".into()), window, cx));
    expect_soon(visual, |visual| {
        visual.update(|_, cx| !view.read(cx).tabs.is_empty())
    });

    // 1. Inherited ProxyUrl keeps net_proxy_input empty; toggling or typing never saves `••••`.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
            if let Some(tab) = v.active_req_mut() {
                tab.http_ed_tab = HttpEdTab::Network;
            }
            cx.notify();
        });
        redraw(window, cx);
        let v = view.read(cx);
        let tab = v.active_req().expect("active request");
        assert!(
            tab.draft
                .network_options
                .inherit
                .contains(&NetworkField::ProxyUrl)
        );
        assert_eq!(
            v.net_proxy_input.read(cx).value().as_str(),
            "",
            "inherited ProxyUrl must not copy masked global proxy into editable net_proxy_input"
        );
    });
    let click_inh_prx = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.toggle_network_inherit(NetworkField::ProxyUrl, window, cx);
            });
            redraw(window, cx);
        });
    };
    click_inh_prx(visual);
    visual.update(|_, cx| {
        let tab = view.read(cx).active_req().expect("active request");
        assert!(
            !tab.draft
                .network_options
                .inherit
                .contains(&NetworkField::ProxyUrl)
        );
        assert!(tab.draft.network_options.proxy_url.is_none());
    });
    click_inh_prx(visual);
    visual.update(|window, cx| {
        let v = view.read(cx);
        assert!(
            v.active_req()
                .expect("active request")
                .draft
                .network_options
                .inherit
                .contains(&NetworkField::ProxyUrl)
        );
        assert_eq!(v.net_proxy_input.read(cx).value().as_str(), "");
        let proxy_inp = v.net_proxy_input.clone();
        proxy_inp.update(cx, |i, cx| {
            i.replace_all("http://bob:pw@proxy:9090", window, cx)
        });
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        let tab = view.read(cx).active_req().expect("active request");
        assert!(
            !tab.draft
                .network_options
                .inherit
                .contains(&NetworkField::ProxyUrl)
        );
        assert_eq!(
            tab.draft.network_options.proxy_url.as_deref(),
            Some("http://bob:pw@proxy:9090")
        );
    });

    // 2. Request input subscriptions mark dirty and concurrent body edits survive in-flight save.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            if let Some(tab) = v.active_req_mut() {
                tab.dirty = false;
                tab.draft.body = RequestBody::Json {
                    content: "{\"a\":1}".into(),
                };
            }
            v.hydrate_active_tab(window, cx);
        });
        assert!(!view.read(cx).active_req().expect("tab").dirty);
        let docs = view.read(cx).docs_input.clone();
        docs.update(cx, |e, cx| e.insert("API docs", window, cx));
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert!(
            view.read(cx).active_req().expect("tab").dirty,
            "editing docs_input must mark active request dirty"
        );
        view.update(cx, |v, cx| {
            v.save_active_tab(false, window, cx);
        });
        let body_ed = view.read(cx).body_editor.clone();
        body_ed.update(cx, |e, cx| e.set_value("{\"a\":2}", window, cx));
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| view.read(cx).active_req().is_some_and(|t| !t.saving))
    });
    visual.update(|_, cx| {
        let tab = view.read(cx).active_req().expect("tab");
        assert!(
            tab.dirty,
            "in-flight body_editor edit must keep tab dirty after save completes"
        );
        assert_eq!(
            tab.draft.body,
            RequestBody::Json {
                content: "{\"a\":2}".into()
            }
        );
        let req_id = tab.saved_request_id.as_deref().expect("saved id");
        let saved = request_get_with_revision(rt.state(), "ws-proxy-auth", req_id)
            .expect("get saved")
            .expect("exists");
        assert_eq!(
            saved.body,
            RequestBody::Json {
                content: "{\"a\":1}".into()
            }
        );
    });

    // 3. Container Auth inputs hydrate, persist across tab switches, and keep concurrent edits.
    visual.update(|_, cx| {
        view.update(cx, |v, cx| v.create_collection("AuthCol".into(), cx));
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            view.read(cx)
                .collections
                .iter()
                .any(|c| c.name == "AuthCol")
        })
    });
    let col_id = visual.update(|_, cx| view.read(cx).collections[0].id.clone());
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.create_folder(col_id.clone(), None, "AuthFld".into(), cx);
        });
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| view.read(cx).folders.iter().any(|f| f.name == "AuthFld"))
    });
    let fld_id = visual.update(|_, cx| view.read(cx).folders[0].id.as_str().to_owned());

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_folder_settings_tab(fld_id, window, cx);
            if let Some(OpenTab::Container(c)) = v.active_tab_mut() {
                c.section = ContainerSection::Scripts;
            }
        });
        redraw(window, cx);
        view.update(cx, |v, cx| {
            v.open_collection_settings_tab(col_id.clone(), window, cx);
            if let Some(OpenTab::Container(c)) = v.active_tab_mut() {
                c.section = ContainerSection::Auth;
                c.auth = AuthConfig::Bearer {
                    token_ref: "{{col_tok}}".into(),
                };
            }
            v.hydrate_auth_inputs(
                &AuthConfig::Bearer {
                    token_ref: "{{col_tok}}".into(),
                },
                window,
                cx,
            );
        });
        let auth_f1 = view.read(cx).auth_f1.clone();
        auth_f1.update(cx, |i, cx| i.replace_all("{{edited_tok}}", window, cx));
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert!(
            matches!(view.read(cx).active_tab(), Some(OpenTab::Container(c)) if c.dirty),
            "editing auth_f1 in Container Auth must mark container dirty"
        );
        let req_tab_id = view
            .read(cx)
            .tabs
            .iter()
            .find_map(|t| matches!(t, OpenTab::Request(_)).then(|| t.tab_id().to_owned()))
            .expect("request tab");
        view.update(cx, |v, cx| {
            v.switch_to_tab(&req_tab_id, window, cx);
            v.switch_to_tab(&format!("col-settings-{col_id}"), window, cx);
            assert_eq!(v.auth_f1.read(cx).value().as_str(), "{{edited_tok}}");
            v.save_container_settings_tab(cx);
        });
        let desc = view.read(cx).container_desc_input.clone();
        desc.update(cx, |t, cx| t.set_value("in-flight note", window, cx));
    });
    expect_soon(visual, |visual| {
        visual.update(|_, cx| {
            matches!(
                view.read(cx).active_tab(),
                Some(OpenTab::Container(c)) if !c.saving
            )
        })
    });
    visual.update(|_, cx| {
        let Some(OpenTab::Container(c)) = view.read(cx).active_tab() else {
            panic!("expected container tab");
        };
        assert!(
            c.dirty,
            "in-flight container_desc_input edit must keep container dirty after save"
        );
        assert_eq!(c.description, "in-flight note");
        let saved_cols = collection_list(rt.state(), "ws-proxy-auth".into()).expect("cols");
        assert_eq!(
            saved_cols[0].auth,
            AuthConfig::Bearer {
                token_ref: "{{edited_tok}}".into()
            }
        );
    });

    rt.shutdown_blocking();
}
