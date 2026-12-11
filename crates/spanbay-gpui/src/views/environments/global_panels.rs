//! App-Global Profiles and Global Vault render panels + shared color-dot picker for `EnvironmentsView`.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::model::{EnvColor, ProfileProxyMode};
use spanbay_desktop::i18n::Tr;

use crate::ui::{
    ScrollableElement as _, UiIcon, btn_icon, btn_primary, btn_secondary, card,
    empty_state_with_actions, h_row, icon_xs, palette, section_header, setting_row,
    tab_bar_segmented, tab_item, text_input, to_hsla, toolbar_strip, v_col,
};
use crate::views::global_ref_picker::env_color_dot;

use super::state::{EnvModal, EnvironmentsView, VarEditTarget};
use super::tab_vars;

/// Renders a compact color-dot palette picker shared by Environments and Global Profiles.
pub fn render_color_picker(
    id_prefix: &'static str,
    current: EnvColor,
    cx: &mut Context<EnvironmentsView>,
    on_pick: impl Fn(&mut EnvironmentsView, EnvColor) + Copy + 'static,
) -> gpui_kit::Div {
    let p = palette(cx);
    let mut row = h_row().gap(px(5.0)).items_center();
    for color in EnvColor::ALL {
        let sel = color == current;
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "{id_prefix}-{}",
                    color.as_str()
                )))
                .size(px(18.0))
                .rounded(px(999.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .border_1()
                .border_color(to_hsla(if sel { p.ink } else { p.surface }))
                .child(env_color_dot(color, 10.0, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_pick(this, color);
                    cx.notify();
                })),
        );
    }
    row
}

pub fn render_global_profiles_panel(
    view: &EnvironmentsView,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let common = Tr(view.lang).common();

    let Some(pid) = view.selected_profile_id.clone() else {
        return v_col()
            .size_full()
            .child(empty_state_with_actions(
                UiIcon::Globe,
                ev.global_no_profiles(),
                ev.global_no_profiles_desc(),
                Some(
                    btn_primary("prof-empty-new", ev.global_new_profile())
                        .icon(icon_xs(UiIcon::Plus))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_create_profile_modal(window, cx);
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
            .into_any_element();
    };

    let pid_act = pid.clone();
    let pname_del = view.profile_draft_name.clone();
    let is_active = view
        .global_profiles
        .iter()
        .find(|pr| pr.id == pid)
        .is_some_and(|pr| pr.is_active);

    let header = toolbar_strip(cx)
        .justify_between()
        .child(
            h_row()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(220.0))
                        .child(text_input(&view.profile_name_input)),
                )
                .child(render_color_picker(
                    "prof-color",
                    view.profile_draft_color,
                    cx,
                    |this, color| {
                        this.profile_draft_color = color;
                        this.profile_dirty = true;
                    },
                )),
        )
        .child(
            h_row()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(
                    btn_secondary("prof-new-btn", ev.global_new_profile())
                        .icon(icon_xs(UiIcon::Plus))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_create_profile_modal(window, cx);
                        })),
                )
                .child(if is_active {
                    btn_secondary("prof-act-btn", ev.environments_active()).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.activate_profile(None, cx);
                        },
                    ))
                } else {
                    btn_secondary("prof-act-btn", ev.environments_set_active()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.activate_profile(Some(pid_act.clone()), cx);
                        }),
                    )
                })
                .child(if view.profile_dirty {
                    btn_primary("prof-save-btn", common.save())
                        .icon(icon_xs(UiIcon::Check))
                        .on_click(cx.listener(|this, _, _, cx| this.save_profile(false, cx)))
                } else {
                    btn_secondary("prof-save-btn", common.save_saved())
                        .on_click(cx.listener(|this, _, _, cx| this.save_profile(false, cx)))
                })
                .child(
                    btn_icon("prof-del-btn", UiIcon::Trash)
                        .tooltip(ev.global_delete_profile_title())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_modal = Some(EnvModal::DeleteProfile {
                                id: pid.clone(),
                                name: pname_del.clone(),
                            });
                            cx.notify();
                        })),
                ),
        );

    let mode_idx = match view.profile_draft_proxy_mode {
        ProfileProxyMode::Inherit => 0,
        ProfileProxyMode::System => 1,
        ProfileProxyMode::Direct => 2,
        ProfileProxyMode::Custom => 3,
    };
    let mode_seg = tab_bar_segmented("prof-proxy-mode")
        .selected_index(mode_idx)
        .child(tab_item(ev.global_proxy_mode_inherit()))
        .child(tab_item(ev.global_proxy_mode_system()))
        .child(tab_item(ev.global_proxy_mode_direct()))
        .child(tab_item(ev.global_proxy_mode_custom()))
        .on_click(cx.listener(|this, idx: &usize, _, cx| {
            this.profile_draft_proxy_mode = match *idx {
                1 => ProfileProxyMode::System,
                2 => ProfileProxyMode::Direct,
                3 => ProfileProxyMode::Custom,
                _ => ProfileProxyMode::Inherit,
            };
            this.profile_dirty = true;
            cx.notify();
        }));

    let mut net_card = card(cx)
        .p(px(14.0))
        .gap(px(8.0))
        .child(section_header(ev.global_network_section(), None, cx))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(ev.global_profiles_desc()),
        )
        .child(setting_row(
            ev.global_proxy_mode(),
            None,
            None,
            mode_seg,
            cx,
        ));

    if view.profile_draft_proxy_mode == ProfileProxyMode::Custom {
        net_card = net_card.child(setting_row(
            ev.global_proxy_url(),
            None,
            None,
            div()
                .w(px(300.0))
                .child(text_input(&view.profile_proxy_input)),
            cx,
        ));
    }

    let tls_idx = match view.profile_draft_verify_tls {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    let tls_seg = tab_bar_segmented("prof-tls-seg")
        .selected_index(tls_idx)
        .child(tab_item(ev.global_proxy_mode_inherit()))
        .child(tab_item(common.kv_enabled()))
        .child(tab_item(common.stopped()))
        .on_click(cx.listener(|this, idx: &usize, _, cx| {
            this.profile_draft_verify_tls = match *idx {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            };
            this.profile_dirty = true;
            cx.notify();
        }));
    net_card = net_card
        .child(setting_row(
            ev.global_no_proxy(),
            None,
            Some(SharedString::from(ev.global_no_proxy_hint())),
            div()
                .w(px(300.0))
                .child(text_input(&view.profile_no_proxy_input)),
            cx,
        ))
        .child(setting_row(
            ev.global_ca_bundle(),
            None,
            Some(SharedString::from(ev.global_ca_bundle_hint())),
            div().w(px(300.0)).child(text_input(&view.profile_ca_input)),
            cx,
        ))
        .child(setting_row(
            ev.global_verify_tls_api(),
            None,
            Some(SharedString::from(ev.global_verify_tls_api_hint())),
            tls_seg,
            cx,
        ));

    let body = v_col()
        .w_full()
        .p(px(16.0))
        .gap(px(14.0))
        .child(net_card)
        .child(
            v_col()
                .gap(px(4.0))
                .child(section_header(ev.global_profile_overrides(), None, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(ev.global_profile_overrides_hint()),
                ),
        )
        .child(tab_vars::render_variables_table_section(
            view,
            VarEditTarget::GlobalProfile,
            cx,
        ));

    v_col()
        .size_full()
        .min_h_0()
        .child(header)
        .child(
            div()
                .id("prof-detail-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(body),
        )
        .into_any_element()
}

pub fn render_global_vault_panel(
    view: &EnvironmentsView,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    tab_vars::render_variables_panel(view, VarEditTarget::AppGlobals, cx)
}
