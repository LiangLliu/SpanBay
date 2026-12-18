use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{TestAppContext, VisualTestContext};
use spanbay_desktop::core::app::settings_get;
use spanbay_desktop::core::model::{Collection, Folder, Request, RequestBody, Workspace};
use spanbay_desktop::runtime::DesktopRuntime;
use spanbay_desktop::theme::PaletteId;

use super::RequestsView;
use crate::bridge::CoreBridge;
use crate::ui::apply_palette;
use crate::views::requests::model::{RequestsHandoff, TreeItemKind, matches_sidebar_request};

#[gpui_kit::test]
fn sidebar_lazily_opens_full_requests_and_refreshes_after_edits(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
    let workspace = Workspace::new("sidebar-ui", "Sidebar").unwrap();
    let collection =
        Collection::new("sidebar-ui-col", workspace.id.as_str(), "Collection").unwrap();
    let folder = Folder::new("sidebar-ui-folder", collection.id.as_str(), "Folder").unwrap();
    let first = Request::new(
        "sidebar-ui-first",
        workspace.id.as_str(),
        "First",
        "https://example.test/first",
    )
    .unwrap();
    let url = format!("https://example.test/{}needle", "a".repeat(300));
    let mut second = Request::new("sidebar-ui-second", workspace.id.as_str(), "Second", &url)
        .unwrap()
        .with_collection(collection.id.as_str())
        .unwrap()
        .with_folder(folder.id.as_str())
        .unwrap();
    let body = format!("{{\"payload\":\"{}\"}}", "x".repeat(4096));
    second.body = RequestBody::Json {
        content: body.clone(),
    };
    {
        let store = rt.state().db().conn().unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_workspace(tx, &workspace)
        })
        .unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_collection(tx, &collection)
        })
        .unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_folder(tx, &folder)
        })
        .unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_request(tx, &first)
        })
        .unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_request(tx, &second)
        })
        .unwrap();
    }
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
    });
    let (view, visual) =
        cx.add_window_view(|window, cx| RequestsView::new(Some("sidebar-ui".into()), window, cx));
    let wait_for = |visual: &mut VisualTestContext, predicate: &dyn Fn(&RequestsView) -> bool| {
        for _ in 0..80 {
            visual
                .background_executor
                .advance_clock(Duration::from_millis(20));
            visual.run_until_parked();
            if visual.update(|_, cx| predicate(view.read(cx))) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };
    assert!(wait_for(visual, &|v| v.requests.len() == 2
        && v.active_req().is_some()));
    let first_tab = visual.update(|_, cx| {
        let v = view.read(cx);
        assert!(matches_sidebar_request(
            v.requests
                .iter()
                .find(|r| r.id == "sidebar-ui-second")
                .unwrap(),
            "needle",
            false
        ));
        v.active_tab_id.clone().unwrap()
    });

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_saved_request_by_id("sidebar-ui-second".into(), window, cx);
            v.switch_to_tab(&first_tab, window, cx);
        })
    });
    visual.run_until_parked();
    assert_eq!(
        visual.update(|_, cx| view.read(cx).active_tab_id.clone()),
        Some(first_tab)
    );

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_saved_request_by_id("sidebar-ui-second".into(), window, cx);
        })
    });
    assert!(wait_for(visual, &|v| v.active_req().is_some_and(|tab| tab
        .draft
        .id
        .as_str()
        == "sidebar-ui-second")));
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.pre_script_editor.update(cx, |editor, cx| {
                editor.set_value("require('old')", window, cx)
            });
            v.pre_script_editor.update(cx, |editor, cx| {
                editor.set_value("setTimeout(() => {}, 1)", window, cx)
            });
        })
    });
    assert!(wait_for(visual, &|v| v.script_compat_cache[0]
        .as_ref()
        .is_some_and(|issues| {
            issues.iter().any(|issue| issue.api == "setTimeout")
                && !issues.iter().any(|issue| issue.api == "require")
        })));
    visual.update(|_, cx| {
        view.update(cx, |v, _| {
            v.active_req_mut().unwrap().draft.url = "https://{{MISSING}}/".into();
            assert_eq!(v.active_request_unresolved_vars(), ["MISSING"]);
            v.active_req_mut().unwrap().draft.url = "https://example.test/".into();
            assert!(v.active_request_unresolved_vars().is_empty());
        })
    });
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            assert_eq!(
                v.active_req().unwrap().draft.body,
                RequestBody::Json {
                    content: body.clone()
                }
            );
            v.name_input
                .update(cx, |input, cx| input.set_value("Saved", window, cx));
            v.save_active_tab(false, window, cx);
        })
    });
    assert!(wait_for(visual, &|v| {
        v.requests
            .iter()
            .any(|row| row.id == "sidebar-ui-second" && row.name == "Saved")
    }));

    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.rename_tree_item(
                TreeItemKind::Request,
                "sidebar-ui-second".into(),
                "Renamed".into(),
                cx,
            );
        })
    });
    assert!(wait_for(visual, &|v| v.requests.iter().any(|row| row.id
        == "sidebar-ui-second"
        && row.name == "Renamed")));
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.move_request_to("sidebar-ui-second".into(), None, None, cx);
        })
    });
    assert!(wait_for(visual, &|v| v
        .requests
        .iter()
        .any(|row| row.id == "sidebar-ui-second"
            && row.collection_id.is_none()
            && row.folder_id.is_none())));
    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn workspace_reload_no_window_preserves_pending_tab_restoration(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
    let workspace = Workspace::new("ws-restore", "Restore").unwrap();
    let req = Request::new(
        "req-restore",
        workspace.id.as_str(),
        "Restored Request",
        "https://example.test/restored",
    )
    .unwrap();
    {
        let store = rt.state().db().conn().unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_workspace(tx, &workspace)
        })
        .unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_request(tx, &req)
        })
        .unwrap();
    }
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
    });
    let (view, visual) =
        cx.add_window_view(|window, cx| RequestsView::new(Some("ws-restore".into()), window, cx));
    let wait_for = |visual: &mut VisualTestContext, predicate: &dyn Fn(&RequestsView) -> bool| {
        for _ in 0..80 {
            visual
                .background_executor
                .advance_clock(Duration::from_millis(20));
            visual.run_until_parked();
            if visual.update(|_, cx| predicate(view.read(cx))) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };
    assert!(wait_for(visual, &|v| v.requests.len() == 1));
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_saved_request_by_id("req-restore".into(), window, cx);
        })
    });
    assert!(wait_for(visual, &|v| v.tabs.len() == 1));
    visual.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.flush_tab_session_sync(cx).expect("flush tab session");
            v.set_workspace(None, cx);
            assert!(v.tabs.is_empty());
            v.set_workspace(Some("ws-restore".into()), cx);
            v.reload_workspace_no_window("ws-restore".into(), cx);
        })
    });
    assert!(wait_for(visual, &|v| {
        v.reload_task.is_none() && v.tabs.len() == 1
    }));
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert!(matches!(
            v.tabs.first(),
            Some(crate::views::requests::model::OpenTab::Request(t))
                if t.saved_request_id.as_deref() == Some("req-restore")
        ));
    });
    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn opening_a_request_from_another_workspace_hands_off_instead_of_switching(
    cx: &mut TestAppContext,
) {
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
    let here = Workspace::new("ws-here", "Here").unwrap();
    let other = Workspace::new("ws-other", "Other").unwrap();
    let req = Request::new("req-other", "ws-other", "Elsewhere", "https://e.test").unwrap();
    {
        let store = rt.state().db().conn().unwrap();
        spanbay_desktop::core::store::write(&store, |tx| {
            spanbay_desktop::core::store::workspace::save_workspace(tx, &here)?;
            spanbay_desktop::core::store::workspace::save_workspace(tx, &other)?;
            spanbay_desktop::core::store::workspace::save_request(tx, &req)
        })
        .unwrap();
    }
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
    });
    let (view, visual) =
        cx.add_window_view(|window, cx| RequestsView::new(Some("ws-here".into()), window, cx));
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_saved_request_by_id("req-other".into(), window, cx);
        });
    });
    let mut handoff = None;
    for _ in 0..80 {
        visual.run_until_parked();
        handoff = visual.update(|_, cx| view.read(cx).take_pending_handoff());
        if handoff.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches!(
        handoff,
        Some(RequestsHandoff::OpenRequestInWorkspace { workspace_id, request_id })
            if workspace_id == "ws-other" && request_id == "req-other"
    ));
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.workspace_id.as_deref(),
            Some("ws-here"),
            "Requests must not switch workspace behind the shell's back"
        );
        assert!(v.tabs.iter().all(|t| t.tab_id() != "req-other"));
    });
    rt.shutdown_blocking();
}
