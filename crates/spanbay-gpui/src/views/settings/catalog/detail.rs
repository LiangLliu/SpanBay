//! Catalog/custom model detail: specs card and default pricing policy card.

use gpui_kit::{App, Context, Entity, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::model_catalog::{CatalogKind, CatalogSource, ModelCatalogRow};
use spanbay_desktop::state::models_settings::format_tokens_compact;
use spanbay_desktop::time::format_local_date;

use crate::ui::{
    Disableable as _, Tone, UiIcon, btn_danger, btn_ghost, btn_primary, card, checkbox, h_row,
    icon_xs, inline_tag, mono_font_family, palette, section_heading, tab_bar_segmented, tab_item,
    text_input, to_hsla, v_col,
};

use super::CatalogSettingsView;
use super::detail_pricing::render_default_pricing_card;
use super::detail_providers::{render_offers_card, render_providers_override_card};

pub fn labeled_input(
    label: &'static str,
    input: &Entity<crate::ui::InputState>,
    cx: &App,
) -> gpui_kit::Div {
    let p = palette(cx);
    v_col()
        .flex_1()
        .min_w(px(120.0))
        .gap(px(4.0))
        .child(div().text_xs().text_color(to_hsla(p.muted)).child(label))
        .child(text_input(input))
}

pub fn render_catalog_detail_route(
    view: &CatalogSettingsView,
    model_key: &str,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    let Some(row) = view.detail.as_ref().and_then(|d| d.row.clone()) else {
        return v_col()
            .w_full()
            .gap(px(12.0))
            .child(
                btn_ghost("cat-detail-back-empty", s.mcp_back_to_list())
                    .icon(icon_xs(UiIcon::ChevronLeft))
                    .on_click(cx.listener(|this, _, _, cx| this.back_to_list(cx))),
            )
            .child(
                card(cx).p(px(24.0)).child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(palette(cx).muted))
                        .child(if view.loading_detail {
                            s.models_table_loading_model_catalog().to_owned()
                        } else {
                            model_key.to_owned()
                        }),
                ),
            );
    };

    let is_user = row.source == CatalogSource::User;
    let display = if row.name.trim().is_empty() {
        row.model_id.clone()
    } else {
        row.name.clone()
    };

    let head = h_row()
        .w_full()
        .justify_between()
        .gap(px(10.0))
        .flex_wrap()
        .child(
            v_col()
                .gap(px(4.0))
                .child(
                    h_row().child(
                        btn_ghost("cat-detail-back", s.mcp_back_to_list())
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
                                .text_size(px(17.0))
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(to_hsla(palette(cx).ink))
                                .child(SharedString::from(display)),
                        )
                        .child(inline_tag(
                            if is_user {
                                s.catalog_source_user()
                            } else {
                                "models.dev"
                            },
                            if is_user { Tone::Accent } else { Tone::Neutral },
                            cx,
                        ))
                        .children(
                            (row.in_use.unwrap_or(0) > 0)
                                .then(|| inline_tag(s.models_table_in_use(), Tone::Success, cx)),
                        ),
                )
                .child(
                    div()
                        .font_family(mono_font_family(cx))
                        .text_xs()
                        .text_color(to_hsla(palette(cx).muted))
                        .child(SharedString::from(model_key.to_owned())),
                ),
        )
        .children(is_user.then(|| {
            btn_danger("cat-detail-del-user", s.catalog_delete_button()).on_click(cx.listener(
                |this, _, _, cx| {
                    this.confirm_delete_user_model = true;
                    cx.notify();
                },
            ))
        }));

    let offers = view
        .detail
        .as_ref()
        .map(|d| d.offers.clone())
        .unwrap_or_default();

    let mut col = v_col()
        .w_full()
        .gap(px(14.0))
        .child(head)
        .child(render_specs_card(view, &row, cx))
        .child(render_default_pricing_card(view, &row, cx))
        .child(render_providers_override_card(view, cx));

    if !offers.is_empty() {
        col = col.child(render_offers_card(view, &offers, cx));
    }
    col
}

fn render_specs_card(
    view: &CatalogSettingsView,
    row: &ModelCatalogRow,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let cm = crate::ui::tr(cx).common();

    if row.source == CatalogSource::User {
        let ent_k = cx.entity().clone();
        let kind_seg = tab_bar_segmented("cat-ed-user-kind")
            .selected_index(usize::from(
                view.custom_draft.kind == CatalogKind::Embedding,
            ))
            .child(tab_item(s.catalog_kind_chat()))
            .child(tab_item(s.catalog_filter_kind_embedding()))
            .on_click(move |idx, _, cx| {
                ent_k.update(cx, |this, cx| {
                    this.custom_draft.kind = if *idx == 1 {
                        CatalogKind::Embedding
                    } else {
                        CatalogKind::Chat
                    };
                    cx.notify();
                });
            });

        return card(cx)
            .w_full()
            .p(px(16.0))
            .gap(px(12.0))
            .child(
                h_row()
                    .w_full()
                    .justify_between()
                    .child(section_heading(s.catalog_sec_specs(), cx))
                    .child(
                        btn_primary("cat-save-user-specs", s.catalog_save_specs())
                            .disabled(view.saving_detail)
                            .on_click(cx.listener(|this, _, _, cx| this.save_custom_specs(cx))),
                    ),
            )
            .child(
                h_row()
                    .gap(px(14.0))
                    .flex_wrap()
                    .child(
                        v_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.muted))
                                    .child(s.catalog_field_publisher()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.ink))
                                    .child(SharedString::from(row.family.clone())),
                            ),
                    )
                    .child(
                        v_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.muted))
                                    .child(s.catalog_user_id()),
                            )
                            .child(
                                div()
                                    .font_family(mono_font_family(cx))
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.ink))
                                    .child(SharedString::from(row.model_id.clone())),
                            ),
                    )
                    .child(labeled_input(
                        s.drawer_forms_extra_display_name(),
                        &view.inp_name,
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
                    )),
            )
            .child(
                h_row()
                    .gap(px(14.0))
                    .flex_wrap()
                    .child(
                        checkbox("cat-ed-cap-reason", view.custom_draft.reasoning).on_click(
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.custom_draft.reasoning = *checked;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        checkbox("cat-ed-cap-tools", view.custom_draft.tools).on_click(
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.custom_draft.tools = *checked;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        checkbox("cat-ed-cap-vision", view.custom_draft.vision).on_click(
                            cx.listener(|this, checked: &bool, _, cx| {
                                this.custom_draft.vision = *checked;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.muted))
                            .child(SharedString::from(format!(
                                "{} · {} · {}",
                                s.models_table_reason(),
                                cm.cap_tools(),
                                cm.cap_vision()
                            ))),
                    ),
            );
    }

    let publisher = if row.publisher_name.is_empty() {
        row.family_name.clone()
    } else {
        row.publisher_name.clone()
    };
    let kind = match row.kind {
        CatalogKind::Chat => s.catalog_kind_chat(),
        CatalogKind::Embedding => s.catalog_filter_kind_embedding(),
    };
    let release = row.release_date.clone().unwrap_or_else(|| {
        if row.synced_at_ms > 0 {
            format_local_date(row.synced_at_ms)
        } else {
            "—".to_owned()
        }
    });

    let mut caps = h_row().gap(px(6.0)).flex_wrap();
    if row.reasoning {
        caps = caps.child(inline_tag(s.models_table_reason(), Tone::Neutral, cx));
    }
    if row.tools {
        caps = caps.child(inline_tag(cm.cap_tools(), Tone::Neutral, cx));
    }
    if row.vision {
        caps = caps.child(inline_tag(cm.cap_vision(), Tone::Neutral, cx));
    }

    let cell = |label: &'static str, value: String, mono: bool| {
        let mut v = div()
            .text_xs()
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(to_hsla(p.ink))
            .child(SharedString::from(value));
        if mono {
            v = v.font_family(mono_font_family(cx));
        }
        v_col()
            .flex_1()
            .min_w(px(130.0))
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(to_hsla(p.muted))
                    .child(label),
            )
            .child(v)
    };

    card(cx)
        .w_full()
        .p(px(16.0))
        .gap(px(12.0))
        .child(section_heading(s.catalog_sec_specs(), cx))
        .child(
            h_row()
                .w_full()
                .gap(px(14.0))
                .flex_wrap()
                .child(cell(s.catalog_field_publisher(), publisher, false))
                .child(cell(s.catalog_user_id(), row.model_id.clone(), true))
                .child(cell(s.mcp_fld_type(), kind.to_owned(), false))
                .child(cell(s.catalog_field_release(), release, true))
                .child(cell(
                    s.catalog_user_context(),
                    format_tokens_compact(row.context_tokens),
                    true,
                ))
                .child(cell(
                    s.drawer_forms_extra_max_out(),
                    format_tokens_compact(row.max_output_tokens),
                    true,
                )),
        )
        .child(
            h_row()
                .gap(px(8.0))
                .flex_wrap()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.muted))
                        .child(s.catalog_field_capabilities()),
                )
                .child(caps),
        )
}
