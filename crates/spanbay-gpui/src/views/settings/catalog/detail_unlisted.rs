//! Unlisted-model governance route and delete confirmation.

use gpui_kit::{
    App, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use spanbay_desktop::core::model::model_catalog::{PricingMode, SUPPORTED_CURRENCIES};
use spanbay_desktop::state::models_settings::{format_effective_price, format_effective_source};

use crate::ui::{
    DialogFocus, Disableable as _, Tone, UiIcon, btn_danger, btn_ghost, btn_primary, btn_secondary,
    card, checkbox, h_row, icon_xs, inline_tag, mono_font_family, palette, search_input,
    section_heading, select_dropdown, tab_bar_segmented, tab_item, to_hsla, toned_modal_dialog,
    v_col,
};

use super::CatalogSettingsView;
use super::UnlistedDirectTab;
use super::detail::labeled_input;

pub fn render_unlisted_detail_route(
    view: &CatalogSettingsView,
    provider_id: &str,
    model_id: &str,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let lang = crate::ui::active_language(cx);
    let s = crate::ui::tr(cx).settings();
    let item = view.state.unlisted_cache.find(provider_id, model_id);

    let (provider_name, price_text, basis_text) = match item {
        Some(u) => (
            u.provider_name.clone(),
            u.effective
                .as_ref()
                .map_or_else(|| "—".to_owned(), |e| format_effective_price(e, lang)),
            u.effective.as_ref().map_or_else(
                || s.catalog_unlisted_status_unpriced().to_owned(),
                |e| format_effective_source(&e.basis, lang),
            ),
        ),
        None => (provider_id.to_owned(), "—".to_owned(), String::new()),
    };

    let head = v_col()
        .gap(px(4.0))
        .child(
            h_row().child(
                btn_ghost("cat-unl-back", s.mcp_back_to_list())
                    .icon(icon_xs(UiIcon::ChevronLeft))
                    .on_click(cx.listener(|this, _, _, cx| this.back_to_list(cx))),
            ),
        )
        .child(
            h_row()
                .gap(px(8.0))
                .flex_wrap()
                .child(
                    div()
                        .font_family(mono_font_family(cx))
                        .text_size(px(17.0))
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_color(to_hsla(p.ink))
                        .child(SharedString::from(model_id.to_owned())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(SharedString::from(provider_name.clone())),
                ),
        )
        .child(
            h_row()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(mono_font_family(cx))
                        .text_xs()
                        .text_color(to_hsla(p.ink))
                        .child(SharedString::from(price_text)),
                )
                .children(
                    (!basis_text.is_empty()).then(|| inline_tag(basis_text, Tone::Neutral, cx)),
                ),
        );

    let mapping_card = render_mapping_card(view, provider_id, model_id, cx);
    let direct_card = render_direct_card(view, cx);

    v_col()
        .w_full()
        .gap(px(14.0))
        .child(head)
        .child(mapping_card)
        .child(direct_card)
}

fn render_mapping_card(
    view: &CatalogSettingsView,
    provider_id: &str,
    model_id: &str,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let draft = &view.unlisted_mapping_draft;

    let mut candidates = v_col().w_full().gap(px(2.0));
    if view.alias_candidates.is_empty() {
        candidates = candidates.child(
            div()
                .py(px(10.0))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(s.drawer_forms_extra_no_matching_catalog_models()),
        );
    } else {
        for (idx, row) in view.alias_candidates.iter().enumerate() {
            let key = row.model_key.clone();
            let selected = draft.target_model_key == key;
            let label = format!("{} · {}", row.family_name, row.model_id);
            candidates = candidates.child(
                h_row()
                    .id(SharedString::from(format!("cat-unl-cand-{idx}")))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .bg(to_hsla(if selected { p.accent_soft } else { p.sunken }))
                    .hover(|st| st.bg(to_hsla(p.hover.composite_over(p.sunken))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.unlisted_mapping_draft.target_model_key = key.clone();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(SharedString::from(label)),
                    )
                    .children(
                        selected
                            .then(|| inline_tag(s.drawer_forms_extra_active(), Tone::Accent, cx)),
                    ),
            );
        }
    }

    let selected_key = if draft.target_model_key.is_empty() {
        s.drawer_forms_extra_which_catalog_model_is_this()
            .to_owned()
    } else {
        draft.target_model_key.clone()
    };

    card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(10.0))
        .child(section_heading(
            s.drawer_forms_extra_which_catalog_model_is_this(),
            cx,
        ))
        .child(search_input(&view.alias_search_input, cx))
        .child(candidates)
        .child(
            h_row()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(mono_font_family(cx))
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(SharedString::from(selected_key)),
                )
                .child(
                    checkbox(
                        "cat-unl-clear-manual",
                        view.unlisted_mapping_draft.clear_manual_price,
                    )
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.unlisted_mapping_draft.clear_manual_price = *checked;
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(s.catalog_clear_manual_on_map()),
                ),
        )
        .child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(8.0))
                .flex_wrap()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.muted))
                        .child(SharedString::from(
                            s.drawer_forms_extra_this_id_will_follow_the(
                                view.state
                                    .unlisted_cache
                                    .find(provider_id, model_id)
                                    .map_or(provider_id, |u| u.provider_name.as_str()),
                            ),
                        )),
                )
                .child(
                    btn_primary("cat-unl-map-save", s.drawer_forms_extra_use())
                        .disabled(view.saving_detail)
                        .on_click(cx.listener(|this, _, _, cx| this.apply_unlisted_mapping(cx))),
                ),
        )
}

fn render_direct_card(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let ent_tab = cx.entity().clone();
    let tab_seg = tab_bar_segmented("cat-unl-direct-tab")
        .selected_index(usize::from(
            view.unlisted_direct_tab == UnlistedDirectTab::PromoteCustom,
        ))
        .child(tab_item(s.drawer_forms_override()))
        .child(tab_item(s.catalog_promote_to_custom()))
        .on_click(move |idx, _, cx| {
            ent_tab.update(cx, |this, cx| {
                this.unlisted_direct_tab = if *idx == 1 {
                    UnlistedDirectTab::PromoteCustom
                } else {
                    UnlistedDirectTab::ProviderPrice
                };
                cx.notify();
            });
        });

    let body = match view.unlisted_direct_tab {
        UnlistedDirectTab::ProviderPrice => {
            let ent_m = cx.entity().clone();
            let mode_seg = tab_bar_segmented("cat-unl-price-mode")
                .selected_index(usize::from(view.pricing_draft.mode == PricingMode::Fixed))
                .child(tab_item(s.network_mode_custom()))
                .child(tab_item(s.catalog_mode_fixed()))
                .on_click(move |idx, _, cx| {
                    ent_m.update(cx, |this, cx| {
                        this.pricing_draft.mode = if *idx == 1 {
                            PricingMode::Fixed
                        } else {
                            PricingMode::Custom
                        };
                        cx.notify();
                    });
                });

            let mut price_fields = h_row()
                .gap(px(8.0))
                .flex_wrap()
                .child(render_currency_dropdown(view, cx));
            if view.pricing_draft.mode == PricingMode::Fixed {
                price_fields = price_fields.child(labeled_input(
                    s.drawer_forms_price_per_successful_call(),
                    &view.inp_price_per_call,
                    cx,
                ));
            } else {
                price_fields = price_fields
                    .child(labeled_input(
                        s.drawer_forms_input(),
                        &view.inp_price_in,
                        cx,
                    ))
                    .child(labeled_input(
                        s.drawer_forms_output(),
                        &view.inp_price_out,
                        cx,
                    ))
                    .child(labeled_input(
                        s.drawer_forms_reasoning(),
                        &view.inp_price_reasoning,
                        cx,
                    ))
                    .child(labeled_input(
                        s.catalog_offers_cache_read(),
                        &view.inp_price_cr,
                        cx,
                    ))
                    .child(labeled_input(
                        s.catalog_field_cache_write(),
                        &view.inp_price_cw,
                        cx,
                    ));
            }
            v_col()
                .w_full()
                .gap(px(10.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(s.drawer_forms_extra_or_set_a_direct_price()),
                )
                .child(h_row().child(mode_seg))
                .child(price_fields)
                .child(
                    h_row().w_full().justify_end().child(
                        btn_primary("cat-unl-price-save", s.drawer_forms_extra_save_changes())
                            .disabled(view.saving_detail)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_unlisted_direct_price(cx);
                            })),
                    ),
                )
        }
        UnlistedDirectTab::PromoteCustom => v_col()
            .w_full()
            .gap(px(10.0))
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(s.catalog_promote_desc()),
            )
            .child(h_row().w_full().justify_end().child(
                btn_secondary("cat-unl-promote", s.catalog_promote_to_custom()).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.promote_unlisted_to_custom(window, cx);
                    }),
                ),
            )),
    };

    card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(12.0))
        .child(tab_seg)
        .child(body)
}

pub(super) fn render_currency_dropdown(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let ent = cx.entity().clone();
    let cur = view.pricing_draft.currency.clone();
    let opts: Vec<(SharedString, String)> = SUPPORTED_CURRENCIES
        .iter()
        .map(|c| (SharedString::from(*c), (*c).to_owned()))
        .collect();
    select_dropdown(
        "cat-unl-curr",
        cur.clone(),
        false,
        110.0,
        opts,
        cur,
        move |code, _, cx| {
            ent.update(cx, |this, cx| {
                this.pricing_draft.currency = code;
                cx.notify();
            });
        },
        cx,
    )
}

pub fn render_delete_modal(
    view: &CatalogSettingsView,
    window: &Window,
    cx: &mut Context<CatalogSettingsView>,
) -> Option<gpui_kit::AnyElement> {
    if !view.confirm_delete_user_model {
        return None;
    }
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let c = crate::ui::tr(cx).common();
    let name = view
        .detail
        .as_ref()
        .and_then(|d| d.row.as_ref())
        .map(|r| {
            if r.name.trim().is_empty() {
                r.model_id.clone()
            } else {
                r.name.clone()
            }
        })
        .unwrap_or_default();

    let entity = cx.entity().clone();
    let on_close = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        entity.update(cx, |this, cx| {
            this.confirm_delete_user_model = false;
            cx.notify();
        });
    };

    let body = div()
        .text_sm()
        .text_color(to_hsla(p.ink_2))
        .child(s.drawer_confirm_delete_user_msg(name))
        .into_any_element();

    let footer = h_row()
        .gap(px(8.0))
        .child(btn_secondary("cat-del-cancel", c.cancel()).on_click(on_close.clone()))
        .child(
            btn_danger("cat-del-confirm", s.drawer_confirm_delete_btn())
                .disabled(view.saving_detail)
                .on_click(cx.listener(|this, _, _, cx| this.delete_user_model(cx))),
        )
        .into_any_element();

    Some(toned_modal_dialog(
        "cat-delete-user-model-modal",
        s.catalog_delete_modal_title(),
        Some(Tone::Danger),
        DialogFocus::Cancel,
        440.0,
        body,
        footer,
        window,
        cx,
        on_close,
    ))
}
