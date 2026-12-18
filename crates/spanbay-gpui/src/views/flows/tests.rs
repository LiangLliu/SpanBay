use std::sync::Arc;

use gpui_kit::TestAppContext;
use spanbay_desktop::core::app::{settings_get, workspace_create};
use spanbay_desktop::runtime::DesktopRuntime;
use spanbay_desktop::theme::PaletteId;

use crate::bridge::CoreBridge;
use crate::ui::apply_palette;
use crate::views::flows::FlowsView;

#[gpui_kit::test]
fn switching_workspace_cancels_active_flow_and_unlocks_new_workspace(cx: &mut TestAppContext) {
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
    workspace_create(rt.state(), "ws-a".into(), "A".into()).unwrap();
    workspace_create(rt.state(), "ws-b".into(), "B".into()).unwrap();
    let guard = rt
        .state()
        .cancellations
        .register(Some("flow-run-ws-a"))
        .unwrap();
    let settings = settings_get(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
    });
    let (view, visual) =
        cx.add_window_view(|window, cx| FlowsView::new(Some("ws-a".into()), window, cx));
    visual.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.running = true;
            this.running_flow_key = Some(("ws-a".into(), "flow-1".into()));
            this.cancel_token = Some("flow-run-ws-a".into());
            this.set_workspace(Some("ws-b".into()), cx);
            assert!(
                !this.running,
                "set_workspace must reset running so new workspace is not locked"
            );
            assert!(this.running_flow_key.is_none());
            assert!(this.cancel_token.is_none());
        });
    });
    assert!(
        guard.token().is_cancelled(),
        "set_workspace must cancel the in-flight flow run token"
    );
}
