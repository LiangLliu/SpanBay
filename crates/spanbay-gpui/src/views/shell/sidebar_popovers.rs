//! Anchored sidebar popover for `AppShell`: the Workspace Switcher (expanded pill and
//! collapsed-rail colored avatar trigger).

use gpui_kit::{Context, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::state::UtilityDialog;

use crate::ui::{
    Anchor, Popover, ScrollableElement as _, UiIcon, h_row, icon_xs, menu_divider, menu_item,
    menu_item_disabled, menu_option, meta_pill, palette, popover, popover_full_trigger,
    popover_trigger_btn, to_hsla, tr, v_col,
};

use super::AppShell;

fn workspace_avatar_char(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "W".to_owned())
}

fn render_ws_avatar(name: &str, size: f32, active: bool, cx: &gpui_kit::App) -> gpui_kit::Div {
    let p = palette(cx);
    let (bg, fg) = if active {
        (p.accent, p.on_accent)
    } else {
        (p.sunken, p.ink_2)
    };
    let mut avatar = div()
        .size(px(size))
        .rounded(px(6.0))
        .bg(to_hsla(bg))
        .text_color(to_hsla(fg))
        .text_size(px(11.0))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(workspace_avatar_char(name));
    if !active {
        avatar = avatar
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.sunken)));
    }
    avatar
}

pub fn render_workspace_popover(
    shell: &AppShell,
    collapsed: bool,
    active_ws_name: String,
    cx: &mut Context<AppShell>,
) -> Popover {
    let shell_entity = cx.entity().clone();
    let sidebar_w = shell.state.sidebar_width.clamp(196.0, 260.0);
    // Keep expanded popover flush with the sidebar trigger pill (no overhang into adjacent panes).
    let content_w = if collapsed {
        228.0
    } else {
        (sidebar_w - 16.0).max(208.0) - 12.0
    };

    let p = palette(cx);
    let sh = tr(cx).shell();
    let trigger_el = if collapsed {
        popover_trigger_btn(
            "sidebar-workspace-rail",
            render_ws_avatar(&active_ws_name, 22.0, true, cx),
        )
        .size(px(34.0))
        .p(px(0.0))
        .tooltip(SharedString::from(sh.workspace_tooltip(&active_ws_name)))
    } else {
        popover_trigger_btn(
            "sidebar-workspace-trigger",
            h_row()
                .w_full()
                .gap(px(8.0))
                .child(render_ws_avatar(&active_ws_name, 20.0, true, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(SharedString::from(active_ws_name)),
                )
                .child(
                    div()
                        .text_color(to_hsla(p.faint))
                        .flex_shrink_0()
                        .child(icon_xs(UiIcon::ChevronDown)),
                ),
        )
        .w_full()
        .h(px(32.0))
        .px(px(8.0))
    };

    let pop = if collapsed {
        popover("sidebar-workspace-popover-rail")
    } else {
        popover_full_trigger("sidebar-workspace-popover")
    };

    pop.p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopLeft)
        .trigger(trigger_el)
        .content(move |_pop_state, _window, pop_cx| {
            let pop_p = palette(pop_cx);
            let sh = tr(pop_cx).shell();
            let (workspaces_snapshot, active_ws_id, ws_counts) = {
                let s = shell_entity.read(pop_cx);
                (
                    s.state.workspaces.clone(),
                    s.state.active_workspace_id.clone(),
                    s.workspace_counts.clone(),
                )
            };

            let mut ws_list = v_col()
                .w_full()
                .gap(px(2.0))
                .max_h(px(220.0))
                .overflow_y_scrollbar();

            for ws in &workspaces_snapshot {
                let ws_id = ws.id.as_str().to_owned();
                let selected = active_ws_id.as_deref() == Some(ws.id.as_str());
                let name = ws.name.clone();
                let (reqs, mocks) = ws_counts.get(&ws_id).copied().unwrap_or((0, 0));
                let count_sub = sh.workspace_counts(reqs, mocks);
                let shell_ref = shell_entity.clone();
                let pop_handle = pop_cx.entity().clone();
                ws_list = ws_list.child(
                    menu_option(
                        SharedString::from(format!("ws-pick-{ws_id}")),
                        selected,
                        pop_cx,
                        move |_, window, cx| {
                            shell_ref.update(cx, |s, cx| {
                                s.request_switch_workspace(ws_id.clone(), None, window, cx);
                            });
                            pop_handle.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(
                        h_row()
                            .gap(px(8.0))
                            .min_w_0()
                            .flex_1()
                            .child(render_ws_avatar(&name, 22.0, selected, pop_cx))
                            .child(
                                v_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(if selected {
                                                gpui_kit::FontWeight::SEMIBOLD
                                            } else {
                                                gpui_kit::FontWeight::MEDIUM
                                            })
                                            .text_color(to_hsla(if selected {
                                                pop_p.accent_ink
                                            } else {
                                                pop_p.ink
                                            }))
                                            .truncate()
                                            .child(SharedString::from(name)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(gpui_kit::FontWeight::NORMAL)
                                            .text_color(to_hsla(pop_p.muted))
                                            .truncate()
                                            .child(count_sub),
                                    ),
                            ),
                    )
                    .children(selected.then(|| {
                        div()
                            .flex_shrink_0()
                            .text_color(to_hsla(pop_p.accent))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }

            let shell_new = shell_entity.clone();
            let pop_new = pop_cx.entity().clone();
            let shell_imp = shell_entity.clone();
            let pop_imp = pop_cx.entity().clone();
            let (shell_ren, pop_ren) = (shell_entity.clone(), pop_cx.entity().clone());
            let (shell_del, pop_del) = (shell_entity.clone(), pop_cx.entity().clone());
            let rename_item = active_ws_id.clone().map(|id| {
                menu_item(
                    "ws-rename-trigger",
                    UiIcon::Pencil,
                    sh.workspace_rename_menu(),
                    false,
                    pop_cx,
                    move |_, window, cx| {
                        pop_ren.update(cx, |st, cx| st.dismiss(window, cx));
                        shell_ren.update(cx, |s, cx| {
                            s.open_rename_workspace_modal(id.clone(), window, cx);
                        });
                    },
                )
            });
            // The last workspace cannot be deleted (core rejects it too).
            let delete_item = match active_ws_id.clone() {
                Some(_) if workspaces_snapshot.len() <= 1 => Some(menu_item_disabled(
                    "ws-delete-trigger",
                    UiIcon::Trash,
                    sh.workspace_delete_menu(),
                    sh.workspace_keep_one(),
                    pop_cx,
                )),
                Some(id) => Some(menu_item(
                    "ws-delete-trigger",
                    UiIcon::Trash,
                    sh.workspace_delete_menu(),
                    true,
                    pop_cx,
                    move |_, window, cx| {
                        pop_del.update(cx, |st, cx| st.dismiss(window, cx));
                        shell_del.update(cx, |s, cx| s.request_delete_workspace(id.clone(), cx));
                    },
                )),
                None => None,
            };

            v_col()
                .w(px(content_w))
                .gap(px(2.0))
                .child(
                    h_row()
                        .w_full()
                        .justify_between()
                        .px(px(8.0))
                        .pt(px(3.0))
                        .pb(px(5.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(to_hsla(pop_p.muted))
                                .child(sh.workspace_list()),
                        )
                        .child(meta_pill(sh.workspace_local_tag(), pop_cx)),
                )
                .child(ws_list)
                .child(menu_divider(pop_cx))
                .child(menu_item(
                    "ws-new-trigger",
                    UiIcon::Plus,
                    sh.workspace_new_btn(),
                    false,
                    pop_cx,
                    move |_, window, cx| {
                        pop_new.update(cx, |st, cx| st.dismiss(window, cx));
                        shell_new.update(cx, |s, cx| s.open_new_workspace_modal(window, cx));
                    },
                ))
                .children(rename_item)
                .children(delete_item)
                .child(menu_item(
                    "ws-import-export",
                    UiIcon::Upload,
                    sh.workspace_import_export(),
                    false,
                    pop_cx,
                    move |_, window, cx| {
                        pop_imp.update(cx, |st, cx| st.dismiss(window, cx));
                        shell_imp.update(cx, |s, cx| {
                            s.open_utility(UtilityDialog::ImportExport, window, cx);
                        });
                    },
                ))
        })
}
