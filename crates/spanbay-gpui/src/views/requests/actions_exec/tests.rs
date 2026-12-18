use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{TestAppContext, VisualTestContext};
use spanbay_desktop::core::app::settings_get;
use spanbay_desktop::core::executor::{CookieReport, ExecutionResult, SuggestedView};
use spanbay_desktop::core::model::Workspace;
use spanbay_desktop::core::response_viewer::ResponseBodyFormat;
use spanbay_desktop::runtime::DesktopRuntime;
use spanbay_desktop::theme::PaletteId;

use super::RequestsView;
use crate::bridge::CoreBridge;
use crate::ui::{apply_palette, editor_line_count};
use crate::views::requests::model::NewRequestKind;

fn mock_json_response(body: &str) -> ExecutionResult {
    ExecutionResult {
        status_code: 200,
        status_text: "OK".into(),
        url: "https://example.test/items".into(),
        elapsed_ms: 8,
        attempt_count: 1,
        headers: Vec::new(),
        cookies: Vec::new(),
        body_text: body.to_owned(),
        body_size_bytes: body.len(),
        raw_body: None,
        body_handle: None,
        suggested_view: SuggestedView::default(),
        body_truncated: false,
        body_total_bytes: None,
        body_incomplete: None,
        saved_body_path: None,
        body_base64: None,
        raw_body_available: false,
        sent_request: None,
        assertion_results: Vec::new(),
        script_tests: Vec::new(),
        console: Vec::new(),
        script_error: None,
        next_request: None,
        stop_run: false,
        timing: Default::default(),
        call_chain: Default::default(),
        history_id: None,
        history_saved: false,
        ai: None,
        cookie_report: CookieReport::default(),
    }
}

#[gpui_kit::test]
fn cached_response_line_count_tracks_format_filter_reset_and_tab_switch(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
    rt.state()
        .db()
        .write(|tx| {
            spanbay_desktop::core::store::workspace::save_workspace(
                tx,
                &Workspace::new("resp-lines-ws", "RespLines").unwrap(),
            )
        })
        .unwrap();
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
    });
    let (view, visual) = cx
        .add_window_view(|window, cx| RequestsView::new(Some("resp-lines-ws".into()), window, cx));
    let wait_for = |visual: &mut VisualTestContext,
                    pred: &dyn Fn(&RequestsView, &gpui_kit::App) -> bool| {
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.update(|_, cx| pred(view.read(cx), cx)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };
    assert!(wait_for(visual, &|v, _| v.active_req().is_some()));

    // 1. Initial placeholder line count matches editor.
    let first_tab = visual.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.response_line_count,
            editor_line_count(&v.response_editor, cx)
        );
        v.active_tab_id.clone().unwrap()
    });

    // 2. Pretty JSON formatting updates cached line count (> 1 line).
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.active_req_mut().unwrap().last_http =
                Some(mock_json_response(r#"{"a":1,"b":[2,3]}"#));
            v.set_http_response_format(ResponseBodyFormat::Json, true, window, cx);
        });
    });
    assert!(wait_for(visual, &|v, cx| {
        v.response_line_count > 1
            && v.response_line_count == editor_line_count(&v.response_editor, cx)
    }));
    let pretty_lines = visual.update(|_, cx| view.read(cx).response_line_count);

    // 3. Raw formatting drops cached line count back to 1.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_http_response_format(ResponseBodyFormat::Json, false, window, cx);
        });
    });
    assert!(wait_for(visual, &|v, cx| {
        v.response_line_count == 1 && editor_line_count(&v.response_editor, cx) == 1
    }));

    // 4. JSONPath filter updates cached line count; clearing filter restores raw body count.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.resp_filter_input
                .update(cx, |i, cx| i.set_value("$.b", window, cx));
            v.apply_jsonpath_filter(window, cx);
        });
    });
    assert!(wait_for(visual, &|v, cx| {
        v.response_line_count == 4 && editor_line_count(&v.response_editor, cx) == 4
    }));
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.resp_filter_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            v.apply_jsonpath_filter(window, cx);
        });
    });
    assert!(wait_for(visual, &|v, cx| {
        v.response_line_count == 1 && editor_line_count(&v.response_editor, cx) == 1
    }));

    // 5. Switching to a fresh tab and back re-hydrates cached line count accurately.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.set_http_response_format(ResponseBodyFormat::Json, true, window, cx);
        });
    });
    assert!(wait_for(visual, &|v, _| v.response_line_count == pretty_lines));
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
            assert_eq!(
                v.response_line_count,
                editor_line_count(&v.response_editor, cx)
            );
            v.switch_to_tab(&first_tab, window, cx);
            assert_eq!(v.response_line_count, pretty_lines);
            assert_eq!(
                v.response_line_count,
                editor_line_count(&v.response_editor, cx)
            );
        });
    });
    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn failed_filter_keeps_the_shown_body_when_the_tab_is_rehydrated(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
    rt.state()
        .db()
        .write(|tx| {
            spanbay_desktop::core::store::workspace::save_workspace(
                tx,
                &Workspace::new("resp-filter-ws", "RespFilter").unwrap(),
            )
        })
        .unwrap();
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
    });
    let (view, visual) = cx
        .add_window_view(|window, cx| RequestsView::new(Some("resp-filter-ws".into()), window, cx));
    for _ in 0..80 {
        visual.run_until_parked();
        if visual.update(|_, cx| view.read(cx).active_req().is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let formatted = "{\n  \"a\": 1\n}";
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            let Some(t) = v.active_req_mut() else {
                panic!("an open request tab");
            };
            t.last_http = Some(mock_json_response(r#"{"a":1}"#));
            t.http_formatted_text = Some(formatted.into());
            t.http_jsonpath_query = "$.a[".into();
            t.http_jsonpath_result = Some((false, Default::default(), "bad path".into()));
            v.hydrate_active_tab(window, cx);
        });
        let v = view.read(cx);
        assert_eq!(
            v.response_editor.read(cx).value().to_string(),
            formatted,
            "a failed filter never replaced the body, so re-hydrating must not blank it"
        );
    });
    rt.shutdown_blocking();
}
