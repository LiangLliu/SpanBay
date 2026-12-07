//! HTTP Method/URL/Environment/Send bar, environment selector popover, and variables inspector.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::HttpMethod;

use crate::ui::{
    Anchor, Popover, StatusShape, Tone, UiIcon, badge, btn_danger, btn_icon, btn_primary, h_row,
    icon_xs, menu_option, method_badge, method_pill, palette, popover, popover_header,
    select_pill_with_dot, status_indicator, text_input, to_hsla, toolbar_strip, v_col,
};
use crate::views::global_ref_picker::{env_color_dot, env_color_hsla};

use super::RequestsView;
use super::model::{ALL_METHODS, RequestsHandoff, method_str};
pub use super::vars_popover::render_variables_popover;

pub fn render_http_url_strip(view: &RequestsView, cx: &mut Context<RequestsView>) -> gpui_kit::Div {
    let Some(tab) = view.active_req() else {
        return div();
    };
    let cur_method = tab.draft.method;
    let sending = tab.sending;
    let view_ref_m = cx.entity().clone();

    let method_desc = |m: HttpMethod, pop_cx: &gpui_kit::App| -> &'static str {
        let r = crate::ui::tr(pop_cx).requests();
        match m {
            HttpMethod::Get => r.method_get_desc(),
            HttpMethod::Post => r.method_post_desc(),
            HttpMethod::Put => r.method_put_desc(),
            HttpMethod::Patch => r.method_patch_desc(),
            HttpMethod::Delete => r.method_delete_desc(),
            HttpMethod::Head => r.method_head_desc(),
            HttpMethod::Options => r.method_options_desc(),
        }
    };

    let method_picker = popover("req-method-pop")
        .p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopLeft)
        .trigger(method_pill(
            "req-method-trigger",
            method_str(cur_method),
            cx,
        ))
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let mut list = v_col().w(px(196.0)).gap(px(2.0));
            for m in ALL_METHODS {
                let sel = m == cur_method;
                let ent = view_ref_m.clone();
                let pop_h = pop_cx.entity().clone();
                list = list.child(
                    menu_option(
                        SharedString::from(format!("m-pick-{m:?}")),
                        sel,
                        pop_cx,
                        move |_, window, cx| {
                            ent.update(cx, |this, cx| {
                                if let Some(t) = this.active_req_mut() {
                                    t.draft.method = m;
                                    t.recompute_dirty();
                                }
                                cx.notify();
                            });
                            pop_h.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .child(method_badge(method_str(m), pop_cx))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(to_hsla(pop_p.muted))
                            .child(method_desc(m, pop_cx)),
                    ),
                );
            }
            list
        });

    let send_btn: gpui_kit::AnyElement = if sending {
        let stop_lbl = crate::ui::tr(cx).requests().send_stop();
        btn_danger("req-stop-btn", stop_lbl)
            .icon(icon_xs(UiIcon::Stop))
            .tooltip(crate::app::actions::label_with_shortcut(
                stop_lbl, "run.stop", cx,
            ))
            .on_click(cx.listener(|this, _, _, cx| this.stop_active_request(cx)))
            .into_any_element()
    } else {
        let send_lbl = crate::ui::tr(cx).requests().send_send();
        btn_primary("req-send-btn", send_lbl)
            .icon(icon_xs(UiIcon::Send))
            .tooltip(crate::app::actions::label_with_shortcut(
                send_lbl,
                "run.primary",
                cx,
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                this.send_active_request(None, None, window, cx);
            }))
            .into_any_element()
    };

    toolbar_strip(cx)
        .py(px(9.0))
        .child(method_picker)
        .child(div().flex_1().min_w_0().child(text_input(&view.url_input)))
        .child(render_env_picker(view, cx))
        .child(send_btn)
        .child(
            btn_icon("req-send-save-file", UiIcon::Download)
                .tooltip(
                    crate::ui::tr(cx)
                        .requests()
                        .toolbar_url_send_and_save_response_to(),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.send_and_save_to_file(window, cx);
                })),
        )
}

pub fn render_env_picker(view: &RequestsView, cx: &mut Context<RequestsView>) -> Popover {
    let view_ref_e = cx.entity().clone();
    let active_env = view.active_env_id.clone();
    let active_dto = active_env
        .as_deref()
        .and_then(|id| view.environments.iter().find(|e| e.id == id));
    let env_label = active_dto
        .map(|e| {
            if e.confirm_before_send {
                crate::ui::tr(cx).requests().env_guarded_label(&e.name)
            } else {
                e.name.clone()
            }
        })
        .unwrap_or_else(|| crate::ui::tr(cx).requests().toolbar_url_no_env().into());

    let active_dot = active_dto.map(|e| env_color_hsla(e.color, cx));

    popover("req-env-pop")
        .p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopRight)
        .trigger(select_pill_with_dot(
            "req-env-trigger",
            active_dot,
            SharedString::from(env_label),
            active_env.is_some(),
            cx,
        ))
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let mut list = v_col().w(px(244.0)).gap(px(2.0));
            let ent_m = view_ref_e.clone();
            let ph_m = pop_cx.entity().clone();
            list = list.child(popover_header(
                crate::ui::tr(pop_cx).requests().toolbar_url_environment(),
                Some((
                    "req-env-manage".into(),
                    SharedString::from(crate::ui::tr(pop_cx).requests().toolbar_url_manage()),
                    Box::new(move |_, window, cx| {
                        ent_m.update(cx, |this, cx| {
                            this.emit_handoff(RequestsHandoff::OpenEnvironments, cx);
                        });
                        ph_m.update(cx, |s, cx| s.dismiss(window, cx));
                    }),
                )),
                pop_cx,
            ));

            let ent0 = view_ref_e.clone();
            let ph0 = pop_cx.entity().clone();
            list = list.child(
                menu_option(
                    "env-pick-none",
                    active_env.is_none(),
                    pop_cx,
                    move |_, window, cx| {
                        ent0.update(cx, |this, cx| {
                            this.active_env_id = None;
                            this.reload_resolved_vars(cx);
                            this.emit_handoff(RequestsHandoff::SetActiveEnvironment(None), cx);
                            cx.notify();
                        });
                        ph0.update(cx, |st, cx| st.dismiss(window, cx));
                    },
                )
                .gap(px(6.0))
                .child(status_indicator(StatusShape::Idle, pop_cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(pop_p.muted))
                        .child(crate::ui::tr(pop_cx).requests().code_no_environment()),
                ),
            );
            let envs = view_ref_e.read(pop_cx).environments.clone();
            for env in &envs {
                let eid = env.id.clone();
                let sel = active_env.as_deref() == Some(env.id.as_str());
                let ent = view_ref_e.clone();
                let ph = pop_cx.entity().clone();
                list = list.child(
                    menu_option(
                        SharedString::from(format!("env-pick-{eid}")),
                        sel,
                        pop_cx,
                        move |_, window, cx| {
                            ent.update(cx, |this, cx| {
                                this.active_env_id = Some(eid.clone());
                                this.reload_resolved_vars(cx);
                                this.emit_handoff(
                                    RequestsHandoff::SetActiveEnvironment(Some(eid.clone())),
                                    cx,
                                );
                                cx.notify();
                            });
                            ph.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .min_w_0()
                            .child(env_color_dot(env.color, 7.0, pop_cx))
                            .child(
                                v_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .child(SharedString::from(env.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(to_hsla(pop_p.muted))
                                            .child(SharedString::from(
                                                crate::ui::tr(pop_cx)
                                                    .requests()
                                                    .toolbar_url_vars(env.variables.len()),
                                            )),
                                    ),
                            ),
                    )
                    .children(env.confirm_before_send.then(|| {
                        badge(
                            crate::ui::tr(pop_cx).requests().toolbar_url_guard(),
                            Tone::Warning,
                            pop_cx,
                        )
                    })),
                );
            }
            list
        })
}
