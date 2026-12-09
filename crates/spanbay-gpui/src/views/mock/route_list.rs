//! Rows rendered on demand by the Mock routes viewport.

use gpui_kit::{Context, Div, ParentElement as _, SharedString, Stateful, Styled as _, div, px};
use spanbay_desktop::core::model::items::{MockRoute, MockRouteType};

use crate::ui::{
    Tone, UiIcon, badge, btn_icon, checkbox, h_row, list_row, method_badge_raw, palette, to_hsla,
};

use super::state::MockView;

pub(super) fn render_route_row(
    view: &MockView,
    route: &MockRoute,
    cx: &mut Context<MockView>,
) -> Stateful<Div> {
    let p = palette(cx);
    let rid = route.id.clone();
    let rid_toggle = route.id.clone();
    let rid_dup = route.id.clone();
    let rid_del = route.id.clone();
    let rid_test = route.id.clone();
    let active = view.selected_route_id.as_deref() == Some(route.id.as_str());
    let is_crud = route.route_type == MockRouteType::Crud;

    list_row(
        SharedString::from(format!("mock-route-{}", route.id)),
        active,
        cx,
        cx.listener(move |this, _, _, cx| {
            this.snapshot_inputs(cx);
            this.selected_route_id = Some(rid.clone());
            this.selected_response_id = None;
            this.pending_sync = true;
            cx.notify();
        }),
    )
    .py(px(6.0))
    .child(
        checkbox(
            SharedString::from(format!("mock-rt-en-{}", route.id)),
            route.enabled,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if let Some(srv) = this.draft.as_mut()
                && let Some(r) = srv.routes.iter_mut().find(|x| x.id == rid_toggle)
            {
                r.enabled = !r.enabled;
                this.dirty = true;
                cx.notify();
            }
        })),
    )
    .child(if is_crud {
        badge("CRUD", Tone::Accent, cx)
    } else {
        method_badge_raw(&route.method, cx)
    })
    .child(
        div()
            .flex_1()
            .min_w_0()
            .text_xs()
            .text_color(to_hsla(if route.enabled { p.ink } else { p.muted }))
            .truncate()
            .child(route.path.clone()),
    )
    .child(
        h_row()
            .gap(px(2.0))
            .flex_shrink_0()
            .child(
                btn_icon(
                    SharedString::from(format!("mock-rt-test-{}", route.id)),
                    UiIcon::Send,
                )
                .tooltip(
                    crate::ui::Tr(view.lang)
                        .mock()
                        .tab_routes_test_in_requests(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.test_route_in_requests(&rid_test, cx);
                })),
            )
            .child(
                btn_icon(
                    SharedString::from(format!("mock-rt-dup-{}", route.id)),
                    UiIcon::Copy,
                )
                .tooltip(crate::ui::Tr(view.lang).mock().tab_routes_duplicate_route())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.duplicate_route(rid_dup.clone(), cx);
                })),
            )
            .child(
                btn_icon(
                    SharedString::from(format!("mock-rt-del-{}", route.id)),
                    UiIcon::Trash,
                )
                .tooltip(crate::ui::Tr(view.lang).mock().route_delete())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.delete_route(rid_del.clone(), cx);
                })),
            ),
    )
}
