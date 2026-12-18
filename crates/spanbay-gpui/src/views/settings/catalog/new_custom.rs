//! New custom model route: flat specs form plus default pricing mode.

use gpui_kit::{Context, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::model_catalog::{CatalogKind, PricingMode};

use crate::ui::{
    Disableable as _, UiIcon, btn_ghost, btn_primary, btn_secondary, card, checkbox, h_row,
    icon_xs, palette, section_heading, tab_bar_segmented, tab_item, to_hsla, v_col,
};

use super::CatalogSettingsView;
use super::detail::labeled_input;
use super::detail_pricing::render_currency_picker;

pub fn render_new_custom_route(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();

    let ent_kind = cx.entity().clone();
    let kind_seg = tab_bar_segmented("cat-new-kind")
        .selected_index(usize::from(
            view.custom_draft.kind == CatalogKind::Embedding,
        ))
        .child(tab_item(s.catalog_kind_chat()))
        .child(tab_item(s.catalog_filter_kind_embedding()))
        .on_click(move |idx, _, cx| {
            ent_kind.update(cx, |this, cx| {
                this.custom_draft.kind = if *idx == 1 {
                    CatalogKind::Embedding
                } else {
                    CatalogKind::Chat
                };
                cx.notify();
            });
        });

    let ent_mode = cx.entity().clone();
    let mode_seg = tab_bar_segmented("cat-new-pmode")
        .selected_index(match view.pricing_draft.mode {
            PricingMode::Dynamic => 0,
            PricingMode::Custom => 1,
            PricingMode::Fixed => 2,
        })
        .child(tab_item(s.catalog_mode_none()))
        .child(tab_item(s.network_mode_custom()))
        .child(tab_item(s.catalog_mode_fixed()))
        .on_click(move |idx, _, cx| {
            ent_mode.update(cx, |this, cx| {
                this.pricing_draft.mode = match *idx {
                    1 => PricingMode::Custom,
                    2 => PricingMode::Fixed,
                    _ => PricingMode::Dynamic,
                };
                cx.notify();
            });
        });

    let price_fields = match view.pricing_draft.mode {
        PricingMode::Dynamic => v_col(),
        PricingMode::Custom => h_row()
            .gap(px(8.0))
            .flex_wrap()
            .child(render_currency_picker(
                "cat-new-curr",
                &view.pricing_draft.currency,
                |this, code, cx| {
                    this.pricing_draft.currency = code;
                    cx.notify();
                },
                cx,
            ))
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
            )),
        PricingMode::Fixed => h_row()
            .gap(px(8.0))
            .flex_wrap()
            .child(render_currency_picker(
                "cat-new-curr-fixed",
                &view.pricing_draft.currency,
                |this, code, cx| {
                    this.pricing_draft.currency = code;
                    cx.notify();
                },
                cx,
            ))
            .child(labeled_input(
                s.drawer_forms_price_per_successful_call(),
                &view.inp_price_per_call,
                cx,
            )),
    };

    let basic =
        card(cx)
            .w_full()
            .p(px(16.0))
            .gap(px(12.0))
            .child(section_heading(
                s.drawer_forms_extra_custom_model_parameters(),
                cx,
            ))
            .child(
                h_row()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(labeled_input(
                        s.drawer_forms_extra_family(),
                        &view.inp_family,
                        cx,
                    ))
                    .child(labeled_input(
                        s.drawer_forms_extra_model_id(),
                        &view.inp_model_id,
                        cx,
                    ))
                    .child(labeled_input(
                        s.drawer_forms_extra_name(),
                        &view.inp_name,
                        cx,
                    )),
            )
            .child(
                h_row()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(labeled_input(
                        s.catalog_user_context(),
                        &view.inp_context,
                        cx,
                    ))
                    .child(labeled_input(
                        s.catalog_col_max_output(),
                        &view.inp_max_output,
                        cx,
                    ))
                    .child(
                        v_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(to_hsla(p.muted))
                                    .child(s.mcp_fld_type()),
                            )
                            .child(kind_seg),
                    ),
            )
            .child(
                h_row()
                    .gap(px(14.0))
                    .flex_wrap()
                    .child(
                        checkbox("cat-new-reason", view.custom_draft.reasoning).on_click(
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.custom_draft.reasoning = *checked;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(checkbox("cat-new-tools", view.custom_draft.tools).on_click(
                        cx.listener(|this, checked: &bool, _, cx| {
                            this.custom_draft.tools = *checked;
                            cx.notify();
                        }),
                    ))
                    .child(
                        checkbox("cat-new-vision", view.custom_draft.vision).on_click(cx.listener(
                            |this, checked: &bool, _, cx| {
                                this.custom_draft.vision = *checked;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.muted))
                            .child(SharedString::from(format!(
                                "{} · {} · {}",
                                s.models_table_reason(),
                                crate::ui::tr(cx).common().cap_tools(),
                                crate::ui::tr(cx).common().cap_vision()
                            ))),
                    ),
            );

    let pricing = card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(12.0))
        .child(section_heading(
            s.drawer_default_pricing_all_providers(),
            cx,
        ))
        .child(h_row().child(mode_seg))
        .child(price_fields);

    v_col()
        .w_full()
        .gap(px(14.0))
        .child(
            h_row().child(
                btn_ghost("cat-new-back", s.mcp_back_to_list())
                    .icon(icon_xs(UiIcon::ChevronLeft))
                    .on_click(cx.listener(|this, _, _, cx| this.back_to_list(cx))),
            ),
        )
        .child(
            div()
                .text_size(px(17.0))
                .font_weight(gpui_kit::FontWeight::BOLD)
                .text_color(to_hsla(p.ink))
                .child(s.catalog_add()),
        )
        .child(basic)
        .child(pricing)
        .child(
            h_row()
                .w_full()
                .justify_end()
                .gap(px(8.0))
                .child(
                    btn_secondary("cat-new-cancel", crate::ui::tr(cx).common().cancel())
                        .on_click(cx.listener(|this, _, _, cx| this.back_to_list(cx))),
                )
                .child(
                    btn_primary("cat-new-create", s.models_table_add_custom_model())
                        .disabled(view.saving_detail)
                        .on_click(cx.listener(|this, _, _, cx| this.save_new_custom(cx))),
                ),
        )
}
