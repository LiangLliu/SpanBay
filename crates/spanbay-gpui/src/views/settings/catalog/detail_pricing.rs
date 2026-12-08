use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::model_catalog::{
    CatalogSource, ModelCatalogRow, PricingMode, SUPPORTED_CURRENCIES,
};

use crate::ui::{
    Disableable as _, Tone, btn_ghost, btn_primary, card, h_row, inline_tag, palette,
    section_heading, select_dropdown, tab_bar_segmented, tab_item, to_hsla, v_col,
};

use super::CatalogSettingsView;
use super::detail::labeled_input;

pub(super) fn render_currency_picker(
    id: impl Into<SharedString>,
    current: &str,
    change: impl Fn(&mut CatalogSettingsView, String, &mut Context<CatalogSettingsView>)
    + Clone
    + 'static,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let cur = current.to_owned();
    let ent = cx.entity().clone();
    let opts: Vec<(SharedString, String)> = SUPPORTED_CURRENCIES
        .iter()
        .map(|c| (SharedString::from(*c), (*c).to_owned()))
        .collect();
    select_dropdown(
        id,
        cur.clone(),
        false,
        110.0,
        opts,
        cur,
        move |code, _, cx| {
            let cb = change.clone();
            ent.update(cx, |this, cx| cb(this, code, cx));
        },
        cx,
    )
}

pub(super) fn render_default_pricing_card(
    view: &CatalogSettingsView,
    row: &ModelCatalogRow,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let is_user = row.source == CatalogSource::User;
    let mode = view.pricing_draft.mode;
    let has_global = view.detail.as_ref().is_some_and(|d| d.global.is_some());

    let ent_m = cx.entity().clone();
    let mode_seg = if is_user {
        tab_bar_segmented("cat-def-pmode-user")
            .selected_index(usize::from(mode == PricingMode::Fixed))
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
            })
    } else {
        tab_bar_segmented("cat-def-pmode-sync")
            .selected_index(match mode {
                PricingMode::Dynamic => 0,
                PricingMode::Custom => 1,
                PricingMode::Fixed => 2,
            })
            .child(tab_item(s.drawer_forms_catalog()))
            .child(tab_item(s.network_mode_custom()))
            .child(tab_item(s.catalog_mode_fixed()))
            .on_click(move |idx, _, cx| {
                ent_m.update(cx, |this, cx| {
                    this.pricing_draft.mode = match *idx {
                        1 => PricingMode::Custom,
                        2 => PricingMode::Fixed,
                        _ => PricingMode::Dynamic,
                    };
                    cx.notify();
                });
            })
    };

    let body = match mode {
        PricingMode::Dynamic => {
            let fam = view.pricing_draft.catalog_family.clone();
            v_col()
                .w_full()
                .gap(px(6.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(s.drawer_forms_follows_synced_models_dev_catalog()),
                )
                .child(
                    h_row()
                        .gap(px(8.0))
                        .child(inline_tag(
                            fam.as_ref().map_or_else(
                                || s.drawer_forms_official_reference_default().to_owned(),
                                |f| format!("{}: {f}", s.drawer_forms_follow_catalog_offer()),
                            ),
                            Tone::Neutral,
                            cx,
                        ))
                        .children(fam.is_some().then(|| {
                            btn_ghost(
                                "cat-clear-offer-fam",
                                s.drawer_forms_official_reference_default(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pricing_draft.catalog_family = None;
                                cx.notify();
                            }))
                        })),
                )
        }
        PricingMode::Custom => v_col()
            .w_full()
            .gap(px(10.0))
            .child(
                h_row()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(
                        v_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(to_hsla(p.muted))
                                    .child(s.drawer_forms_currency_per_1m_tokens()),
                            )
                            .child(render_currency_picker(
                                "cat-def-curr",
                                &view.pricing_draft.currency,
                                |this, code, cx| {
                                    this.pricing_draft.currency = code;
                                    cx.notify();
                                },
                                cx,
                            )),
                    )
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
                    )),
            )
            .child(
                h_row()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(labeled_input(
                        s.catalog_offers_cache_read(),
                        &view.inp_price_cr,
                        cx,
                    ))
                    .child(labeled_input(
                        s.catalog_field_cache_write(),
                        &view.inp_price_cw,
                        cx,
                    )),
            ),
        PricingMode::Fixed => v_col()
            .w_full()
            .gap(px(8.0))
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(s.drawer_forms_flat_fee_per_successful_request()),
            )
            .child(
                h_row()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(
                        v_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(to_hsla(p.muted))
                                    .child(s.catalog_field_currency()),
                            )
                            .child(render_currency_picker(
                                "cat-def-curr-fixed",
                                &view.pricing_draft.currency,
                                |this, code, cx| {
                                    this.pricing_draft.currency = code;
                                    cx.notify();
                                },
                                cx,
                            )),
                    )
                    .child(labeled_input(
                        s.drawer_forms_price_per_successful_call(),
                        &view.inp_price_per_call,
                        cx,
                    )),
            ),
    };

    let mut actions = h_row().gap(px(8.0));
    if has_global {
        actions = actions.child(
            btn_ghost("cat-restore-def-price", s.drawer_restore_global_default())
                .disabled(view.saving_detail)
                .on_click(cx.listener(|this, _, _, cx| this.restore_default_pricing(cx))),
        );
    }
    actions = actions.child(
        btn_primary(
            "cat-save-def-price",
            if view.saving_detail {
                s.drawer_forms_extra_saving()
            } else {
                s.drawer_forms_extra_save_changes()
            },
        )
        .disabled(view.saving_detail)
        .on_click(cx.listener(|this, _, _, cx| this.save_default_pricing(cx))),
    );

    card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(12.0))
        .child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(8.0))
                .flex_wrap()
                .child(section_heading(
                    s.drawer_default_pricing_all_providers(),
                    cx,
                ))
                .child(actions),
        )
        .child(h_row().child(mode_seg))
        .child(body)
}
