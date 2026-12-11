//! Provider effective pricing/overrides and catalog distributor offers cards.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::llm::price_book::ProviderModelPrice;
use spanbay_desktop::core::model::model_catalog::{DefaultBasis, ModelCatalogRow, PricingMode};
use spanbay_desktop::state::models_settings::{
    format_effective_price, format_effective_source, format_money,
};

use crate::ui::{
    Disableable as _, Tone, btn_ghost, btn_primary, btn_secondary, card, h_row, inline_tag,
    mono_font_family, number_field, palette, section_heading, tab_bar_segmented, tab_item, to_hsla,
    v_col,
};

use super::CatalogSettingsView;
use super::detail::labeled_input;

use super::detail_pricing::render_currency_picker;

pub fn render_providers_override_card(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let lang = crate::ui::active_language(cx);
    let s = crate::ui::tr(cx).settings();
    let providers: &[ProviderModelPrice] = view
        .detail
        .as_ref()
        .map(|d| d.providers.as_slice())
        .unwrap_or(&[]);

    let mut box_el = card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(10.0))
        .child(section_heading(s.catalog_drawer_yours(providers.len()), cx));

    if providers.is_empty() {
        return box_el.child(
            div()
                .text_xs()
                .text_color(to_hsla(palette(cx).muted))
                .child(s.drawer_forms_none_of_your_configured_providers()),
        );
    }

    let len = providers.len();
    for (idx, pm) in providers.iter().enumerate() {
        let pid = pm.provider_id.clone();
        let mid = pm.model_id.clone();
        let pname = pm.provider_name.clone();
        let editing = view
            .editing_provider_override
            .as_ref()
            .is_some_and(|(p, m)| p == &pid && m == &mid);
        let has_override = pm.pricing.is_some();
        let mono = mono_font_family(cx);

        let (eff_text, basis_text) = match &pm.effective {
            Some(eff) => (
                format_effective_price(eff, lang),
                format_effective_source(&eff.basis, lang),
            ),
            None => ("—".to_owned(), s.catalog_mode_none().to_owned()),
        };

        let (pid_ed, mid_ed) = (pid.clone(), mid.clone());
        let (pid_rst, mid_rst) = (pid.clone(), mid.clone());
        let (pid_un, mid_un) = (pid.clone(), mid.clone());

        let header = h_row()
            .w_full()
            .justify_between()
            .gap(px(10.0))
            .flex_wrap()
            .child(
                h_row()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(palette(cx).ink))
                            .child(SharedString::from(pname.clone())),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_size(px(11.0))
                            .text_color(to_hsla(palette(cx).muted))
                            .child(SharedString::from(mid.clone())),
                    )
                    .children(pm.aliased.then(|| {
                        btn_ghost(
                            SharedString::from(format!("cat-pm-unlink-{idx}")),
                            s.drawer_unlink_alias(),
                        )
                        .disabled(view.saving_detail)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.unlink_provider_alias(pid_un.clone(), mid_un.clone(), cx);
                        }))
                    })),
            )
            .child(
                h_row()
                    .gap(px(8.0))
                    .flex_wrap()
                    .child(
                        div()
                            .font_family(mono)
                            .text_xs()
                            .text_color(to_hsla(palette(cx).ink))
                            .child(SharedString::from(eff_text)),
                    )
                    .child(inline_tag(
                        basis_text,
                        if has_override {
                            Tone::Accent
                        } else {
                            Tone::Neutral
                        },
                        cx,
                    ))
                    .child(
                        btn_ghost(
                            SharedString::from(format!("cat-pm-ovr-{idx}")),
                            if has_override {
                                s.drawer_forms_edit()
                            } else {
                                s.drawer_forms_override()
                            },
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_provider_override_editor(
                                    pid_ed.clone(),
                                    mid_ed.clone(),
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                    .children(has_override.then(|| {
                        btn_ghost(
                            SharedString::from(format!("cat-pm-rst-{idx}")),
                            s.drawer_forms_reset(),
                        )
                        .disabled(view.saving_detail)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reset_provider_override(pid_rst.clone(), mid_rst.clone(), cx);
                        }))
                    })),
            );

        let mut col = v_col().w_full().py(px(8.0)).gap(px(8.0)).child(header);
        if editing {
            col = col.child(render_inline_override_editor(
                view, idx, &pid, &mid, &pname, cx,
            ));
        }
        if idx + 1 < len {
            col = col.border_b_1().border_color(to_hsla(
                palette(cx).line.composite_over(palette(cx).surface),
            ));
        }
        box_el = box_el.child(col);
    }

    box_el
}

fn render_inline_override_editor(
    view: &CatalogSettingsView,
    idx: usize,
    provider_id: &str,
    model_id: &str,
    provider_name: &str,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let cm = crate::ui::tr(cx).common();
    let mode = view.provider_override_draft.mode;
    let ent_m = cx.entity().clone();
    let mode_seg = tab_bar_segmented(SharedString::from(format!("cat-ov-mode-{idx}")))
        .selected_index(usize::from(mode == PricingMode::Fixed))
        .child(tab_item(s.network_mode_custom()))
        .child(tab_item(s.catalog_mode_fixed()))
        .on_click(move |idx, _, cx| {
            ent_m.update(cx, |this, cx| {
                this.provider_override_draft.mode = if *idx == 1 {
                    PricingMode::Fixed
                } else {
                    PricingMode::Custom
                };
                cx.notify();
            });
        });

    let fields = if mode == PricingMode::Fixed {
        h_row()
            .gap(px(8.0))
            .flex_wrap()
            .child(render_currency_picker(
                SharedString::from(format!("cat-ov-curr-fix-{idx}")),
                &view.provider_override_draft.currency,
                |this, code, cx| {
                    this.provider_override_draft.currency = code;
                    cx.notify();
                },
                cx,
            ))
            .child(number_field(&view.inp_ov_per_call, None, 130.0, cx))
    } else {
        h_row()
            .gap(px(8.0))
            .flex_wrap()
            .child(render_currency_picker(
                SharedString::from(format!("cat-ov-curr-{idx}")),
                &view.provider_override_draft.currency,
                |this, code, cx| {
                    this.provider_override_draft.currency = code;
                    cx.notify();
                },
                cx,
            ))
            .child(labeled_input(s.drawer_forms_input(), &view.inp_ov_in, cx))
            .child(labeled_input(s.drawer_forms_output(), &view.inp_ov_out, cx))
            .child(labeled_input(
                s.drawer_forms_reasoning(),
                &view.inp_ov_reasoning,
                cx,
            ))
            .child(labeled_input(
                s.catalog_offers_cache_read(),
                &view.inp_ov_cr,
                cx,
            ))
            .child(labeled_input(
                s.catalog_field_cache_write(),
                &view.inp_ov_cw,
                cx,
            ))
    };

    let (pid, mid, pname) = (
        provider_id.to_owned(),
        model_id.to_owned(),
        provider_name.to_owned(),
    );

    v_col()
        .w_full()
        .p(px(12.0))
        .gap(px(10.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.pane)))
        .child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(8.0))
                .flex_wrap()
                .child(
                    v_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.ink))
                                .child(SharedString::from(
                                    s.drawer_provider_override(provider_name),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.muted))
                                .child(SharedString::from(
                                    s.drawer_editing_per_provider_override_for(provider_name),
                                )),
                        ),
                )
                .child(mode_seg),
        )
        .child(fields)
        .child(
            h_row()
                .w_full()
                .justify_end()
                .gap(px(8.0))
                .child(
                    btn_ghost(
                        SharedString::from(format!("cat-ov-cancel-{idx}")),
                        cm.cancel(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing_provider_override = None;
                        cx.notify();
                    })),
                )
                .child(
                    btn_primary(SharedString::from(format!("cat-ov-save-{idx}")), cm.save())
                        .disabled(view.saving_detail)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_provider_override(
                                pid.clone(),
                                mid.clone(),
                                pname.clone(),
                                cx,
                            );
                        })),
                ),
        )
}

pub fn render_offers_card(
    view: &CatalogSettingsView,
    offers: &[ModelCatalogRow],
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    let mono = mono_font_family(cx);
    let active = view.pricing_draft.catalog_family.clone();
    let dynamic = view.pricing_draft.mode == PricingMode::Dynamic;

    let mut box_el = card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(8.0))
        .child(section_heading(
            s.drawer_forms_extra_catalog_offers(offers.len()),
            cx,
        ));

    let len = offers.len();
    for (idx, offer) in offers.iter().enumerate() {
        let selected = dynamic && active.as_deref() == Some(offer.family.as_str());
        let fam = offer.family.clone();
        let inp = offer
            .input_per_mtok
            .map_or_else(|| "—".to_owned(), |v| format_money(v, &offer.currency));
        let out = offer
            .output_per_mtok
            .map_or_else(|| "—".to_owned(), |v| format_money(v, &offer.currency));

        let mut row = h_row()
            .w_full()
            .justify_between()
            .py(px(6.0))
            .gap(px(10.0))
            .child(
                h_row()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(to_hsla(palette(cx).ink))
                            .child(SharedString::from(offer.family_name.clone())),
                    )
                    .children(
                        (offer.price_basis == Some(DefaultBasis::Official)
                            || (!offer.publisher.is_empty() && offer.family == offer.publisher))
                            .then(|| inline_tag(s.catalog_offers_official(), Tone::Neutral, cx)),
                    ),
            )
            .child(
                h_row()
                    .gap(px(12.0))
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(to_hsla(palette(cx).ink_2))
                            .child(SharedString::from(format!("{inp} / {out}"))),
                    )
                    .child(if selected {
                        inline_tag(s.drawer_forms_extra_active(), Tone::Accent, cx)
                            .into_any_element()
                    } else {
                        btn_secondary(
                            SharedString::from(format!("cat-use-offer-{idx}")),
                            s.drawer_forms_extra_use(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_distributor_offer(fam.clone(), cx);
                        }))
                        .into_any_element()
                    }),
            );
        if idx + 1 < len {
            row = row.border_b_1().border_color(to_hsla(
                palette(cx).line.composite_over(palette(cx).surface),
            ));
        }
        box_el = box_el.child(row);
    }

    box_el
}
