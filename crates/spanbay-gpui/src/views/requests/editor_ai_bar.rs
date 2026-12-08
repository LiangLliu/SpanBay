//! AI API Request URL/Protocol/Provider-Model/Custom-URL/Compare/Send top bar.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::ai_request::{AI_PROTOCOLS, AiTarget};

use crate::ui::{
    Anchor, Disableable as _, ModelPickerChoice, ModelPickerConfig, ModelPickerItem, Popover,
    UiIcon, btn_danger, btn_primary, btn_secondary, h_row, icon_xs, menu_option,
    model_picker_popover, palette, popover, segmented_toggle, select_pill, text_input, to_hsla,
    toolbar_strip, v_col,
};

use super::RequestsView;
use super::model::ai_protocol_label;

pub fn render_ai_url_strip(view: &RequestsView, cx: &mut Context<RequestsView>) -> gpui_kit::Div {
    let p = palette(cx);
    let Some(tab) = view.active_req() else {
        return div();
    };
    let ai = tab.draft.ai.as_ref();
    let cur_proto = ai
        .map(|a| a.protocol)
        .unwrap_or(spanbay_desktop::core::llm::wire::Protocol::OpenaiChat);
    let is_provider = matches!(ai.map(|a| &a.target), Some(AiTarget::Provider { .. }));
    let sending = tab.sending || tab.ai_compare_running;

    let ent_p = cx.entity().clone();
    let proto_picker = popover("ai-proto-pop")
        .anchor(Anchor::TopLeft)
        .trigger(select_pill(
            "ai-proto-trigger",
            ai_protocol_label(cur_proto),
            false,
            cx,
        ))
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let mut col = v_col().w(px(190.0)).gap(px(2.0));
            for proto in AI_PROTOCOLS {
                let sel = proto == cur_proto;
                let ent = ent_p.clone();
                let ph = pop_cx.entity().clone();
                col = col.child(
                    menu_option(
                        SharedString::from(format!("ai-proto-{proto:?}")),
                        sel,
                        pop_cx,
                        move |_, window, cx| {
                            ent.update(cx, |this, cx| this.set_ai_protocol(proto, window, cx));
                            ph.update(cx, |s, cx| s.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(div().text_xs().child(ai_protocol_label(proto)))
                    .children(sel.then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent_ink))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            col
        });

    let ent_tgt = cx.entity().clone();
    let target_labels = [
        crate::ui::tr(cx).requests().ai_url_provider_menu(),
        crate::ui::tr(cx).requests().ai_url_custom(),
    ];
    let target_seg = segmented_toggle(
        "ai-target-kind-seg",
        &target_labels,
        usize::from(!is_provider),
        move |idx, window, cx| {
            ent_tgt.update(cx, |this, cx| {
                if idx == 0 {
                    if let Some((pid, pname, base, mid)) = this.first_enabled_model_tuple() {
                        this.set_ai_target_provider(pid, pname, base, mid, window, cx);
                    }
                } else {
                    this.set_ai_target_custom(window, cx);
                }
            });
        },
        cx,
    );

    let target_control: gpui_kit::AnyElement = if is_provider {
        render_provider_model_picker(view, cx).into_any_element()
    } else {
        h_row()
            .flex_1()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text_input(&view.ai_custom_url_input)),
            )
            .child(
                div()
                    .w(px(180.0))
                    .child(text_input(&view.ai_custom_model_input)),
            )
            .into_any_element()
    };

    let send_btn: gpui_kit::AnyElement = if sending {
        btn_danger(
            "ai-stop-btn",
            crate::ui::tr(cx).requests().editor_ai_bar_stop_ai_run(),
        )
        .icon(icon_xs(UiIcon::Stop))
        .on_click(cx.listener(|this, _, _, cx| this.stop_active_request(cx)))
        .into_any_element()
    } else {
        btn_primary("ai-send-btn", crate::ui::tr(cx).requests().send_send())
            .icon(icon_xs(UiIcon::Send))
            .on_click(cx.listener(|this, _, window, cx| {
                this.send_active_ai_request(None, window, cx);
            }))
            .into_any_element()
    };

    let _ = p;
    toolbar_strip(cx)
        .py(px(9.0))
        .child(proto_picker)
        .child(target_control)
        .child(target_seg)
        .child(
            btn_secondary(
                "ai-compare-btn",
                crate::ui::tr(cx).requests().editor_ai_bar_compare(),
            )
            .disabled(sending)
            .on_click(cx.listener(|this, _, _, cx| this.open_compare_models_modal(cx))),
        )
        .child(send_btn)
}

fn render_provider_model_picker(view: &RequestsView, cx: &mut Context<RequestsView>) -> Popover {
    let cur_label = view
        .active_req()
        .and_then(|t| t.draft.ai.as_ref())
        .map(|a| match &a.target {
            AiTarget::Provider {
                provider_name,
                model,
                ..
            } => {
                if model.is_empty() {
                    crate::ui::tr(cx)
                        .requests()
                        .editor_ai_bar_choose_model()
                        .into()
                } else {
                    format!("{provider_name} / {model}")
                }
            }
            AiTarget::Custom { model } => model.clone(),
        })
        .unwrap_or_else(|| {
            crate::ui::tr(cx)
                .requests()
                .editor_ai_bar_choose_model_2()
                .into()
        });

    let active_id: Option<String> = view
        .active_req()
        .and_then(|t| t.draft.ai.as_ref())
        .and_then(|a| match &a.target {
            AiTarget::Provider {
                provider_id, model, ..
            } if !model.is_empty() => Some(format!("{provider_id}/{model}")),
            _ => None,
        });

    let ent_items = cx.entity().clone();
    let mut cfg = ModelPickerConfig::new_lazy("ai-model-pop", move |cx| {
        let this = ent_items.read(cx);
        let mut items: Vec<ModelPickerItem> = Vec::new();
        for pv in &this.providers {
            if !pv.provider.enabled {
                continue;
            }
            let mut p_models: Vec<_> = this
                .models
                .iter()
                .filter(|m| m.provider_id == pv.provider.id && m.enabled)
                .collect();
            p_models.sort_by(|a, b| a.model_id.cmp(&b.model_id));
            for m in p_models {
                items.push(ModelPickerItem::from_provider_model(&pv.provider.name, m));
            }
        }
        items
    });
    cfg.active_id = active_id;
    cfg.empty_message = Some(SharedString::from(
        crate::ui::tr(cx)
            .requests()
            .editor_ai_bar_no_enabled_models_add_a(),
    ));

    let trigger = select_pill(
        "ai-model-trigger",
        SharedString::from(format!(
            "{cur_label}  ·  {}",
            crate::ui::tr(cx).requests().editor_ai_bar_core_key()
        )),
        false,
        cx,
    );
    let ent = cx.entity().clone();
    model_picker_popover(
        cfg,
        trigger,
        &view.ai_model_picker,
        move |choice, window, cx| {
            if let ModelPickerChoice::Model(item) = choice {
                ent.update(cx, |this, cx| {
                    let base = this
                        .providers
                        .iter()
                        .find(|p| p.provider.id == item.provider_id)
                        .map(|p| p.provider.base_url.clone())
                        .unwrap_or_default();
                    this.set_ai_target_provider(
                        item.provider_id,
                        item.provider_name,
                        base,
                        item.model_id,
                        window,
                        cx,
                    );
                });
            }
        },
        cx,
    )
}
