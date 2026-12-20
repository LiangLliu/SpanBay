//! Unified List route: sync bar, filter bar, one table (catalog or unlisted), pagination.

use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::llm::price_book::UnlistedModel;
use spanbay_desktop::core::model::model_catalog::{CatalogSource, ModelCatalogRow};
use spanbay_desktop::state::models_settings::{
    ModelsScope, PriceBadgeTone, format_effective_price, format_effective_source,
    format_row_price_summary, format_tokens_compact,
};

use crate::ui::{
    DEFAULT_PAGE_SIZES, Disableable as _, PaginationBar, StatusShape, Tone, btn_ghost,
    btn_secondary, card, h_row, inline_tag, mono_font_family, pagination_bar, palette,
    status_indicator, to_hsla, v_col,
};

use super::CatalogSettingsView;
use super::filters::render_scope_and_filter_bar;
use super::sync_section::{format_sync_error, render_sync_bar, render_transient_error};

fn map_tone(tone: PriceBadgeTone) -> Tone {
    match tone {
        PriceBadgeTone::Neutral => Tone::Neutral,
        PriceBadgeTone::Accent => Tone::Accent,
        PriceBadgeTone::Success => Tone::Success,
        PriceBadgeTone::Warning => Tone::Warning,
    }
}

fn th_bar(cx: &gpui_kit::App) -> Div {
    let p = palette(cx);
    h_row()
        .px(px(14.0))
        .py(px(8.0))
        .gap(px(10.0))
        .bg(to_hsla(p.pane))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
}

fn th_col(
    text: impl Into<SharedString>,
    width: Option<f32>,
    right: bool,
    cx: &gpui_kit::App,
) -> Div {
    let p = palette(cx);
    let mut el = div()
        .text_size(px(11.0))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(to_hsla(p.muted))
        .child(text.into());
    if let Some(w) = width {
        el = el.w(px(w)).flex_shrink_0();
    } else {
        el = el.flex_1().min_w_0();
    }
    if right {
        el = el.flex().justify_end();
    }
    el
}

pub fn render_list_route(view: &CatalogSettingsView, cx: &mut Context<CatalogSettingsView>) -> Div {
    let s = crate::ui::tr(cx).settings();
    let table = if view.state.scope == ModelsScope::NeedsPricing {
        render_unlisted_table(view, cx)
    } else {
        render_catalog_table(view, cx)
    };

    v_col()
        .w_full()
        .gap(px(14.0))
        .child(render_sync_bar(view, cx))
        .child(render_scope_and_filter_bar(view, cx))
        .child(table)
        .child(
            div()
                .px(px(4.0))
                .text_xs()
                .text_color(to_hsla(palette(cx).faint))
                .child(s.models_table_prices_are_per_1m_tokens()),
        )
}

fn render_catalog_table(view: &CatalogSettingsView, cx: &mut Context<CatalogSettingsView>) -> Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let total = view.page.as_ref().map(|pg| pg.total).unwrap_or(0);
    let rows: &[ModelCatalogRow] = view
        .page
        .as_ref()
        .map(|pg| pg.rows.as_slice())
        .unwrap_or(&[]);

    let thead = th_bar(cx)
        .child(th_col(s.catalog_col_model(), None, false, cx))
        .child(th_col(s.catalog_th_ctx_out(), Some(112.0), true, cx))
        .child(th_col(s.catalog_th_input_1m(), Some(88.0), true, cx))
        .child(th_col(s.catalog_th_output_1m(), Some(88.0), true, cx))
        .child(th_col(s.catalog_th_cache_rw(), Some(110.0), true, cx))
        .child(th_col(s.catalog_th_pricing(), Some(96.0), true, cx));

    let mut card_el = card(cx).w_full().overflow_hidden().child(thead);

    if view.loading_page && view.page.is_none() {
        return card_el.child(
            v_col()
                .w_full()
                .items_center()
                .py(px(36.0))
                .gap(px(8.0))
                .child(status_indicator(StatusShape::Live, cx))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(s.models_table_loading_model_catalog()),
                ),
        );
    }

    if rows.is_empty() {
        let has_filters = !view.state.catalog_search.raw_query.is_empty()
            || view.state.publisher.is_some()
            || view.state.kind.is_some()
            || view.state.pricing_filter.is_some()
            || view.state.distributor_entries;
        let catalog_empty = view.status.as_ref().is_some_and(|st| st.entry_count == 0);

        let (title, sub, action) = if has_filters {
            (
                s.models_table_no_models_match_these_filters(),
                SharedString::from(s.models_table_try_clearing_filters_or_broadening()),
                Some(
                    btn_secondary("cat-empty-clear", s.catalog_clear_filters())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_all_filters(window, cx);
                        }))
                        .into_any_element(),
                ),
            )
        } else if catalog_empty {
            let lang = crate::ui::active_language(cx);
            let err_msg = view
                .sync_error
                .as_ref()
                .map(|e| render_transient_error(e, lang))
                .or_else(|| {
                    view.status
                        .as_ref()
                        .filter(|st| st.last_error_kind.is_some() || st.last_error.is_some())
                        .map(|st| {
                            format_sync_error(
                                st.last_error_kind,
                                st.last_error_http_status,
                                st.last_error.as_deref(),
                                lang,
                            )
                        })
                });
            let sub: SharedString = match err_msg {
                Some(err) => {
                    format!("{err} — {}", s.models_table_click_sync_now_to_download()).into()
                }
                None => s.models_table_click_sync_now_to_download().into(),
            };
            (
                s.catalog_empty_title(),
                sub,
                Some(
                    btn_secondary("cat-empty-sync", s.catalog_sync_now())
                        .disabled(view.syncing)
                        .on_click(cx.listener(|this, _, _, cx| this.start_sync(cx)))
                        .into_any_element(),
                ),
            )
        } else if view.state.scope == ModelsScope::InUse {
            (
                s.catalog_in_use_empty_title(),
                SharedString::from(s.catalog_in_use_empty_desc()),
                Some(
                    btn_secondary("cat-empty-browse-all", s.catalog_open_full_catalog())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.select_scope(ModelsScope::FullCatalog, window, cx);
                        }))
                        .into_any_element(),
                ),
            )
        } else {
            (
                s.models_table_no_models_match_these_filters(),
                SharedString::from(s.models_table_try_clearing_filters_or_broadening()),
                None,
            )
        };

        return card_el.child(
            v_col()
                .w_full()
                .items_center()
                .py(px(36.0))
                .px(px(20.0))
                .gap(px(8.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .child(title),
                )
                .child(div().text_xs().text_color(to_hsla(p.muted)).child(sub))
                .children(action),
        );
    }

    let len = rows.len();
    let mut rows_col = v_col().w_full();
    for (idx, row) in rows.iter().enumerate() {
        rows_col = rows_col.child(render_catalog_row(idx, row, idx + 1 < len, cx));
    }
    card_el = card_el.child(rows_col);

    if total > 0 {
        card_el = card_el.child(
            div()
                .px(px(14.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)))
                .child(pagination_bar(
                    PaginationBar {
                        id_prefix: "cat-table",
                        page: view.state.page_index,
                        page_size: view.state.page_size as usize,
                        total: total as usize,
                        page_sizes: DEFAULT_PAGE_SIZES,
                        loading: view.loading_page,
                        compact: false,
                    },
                    |this: &mut CatalogSettingsView, next, cx| {
                        this.state.page_index = next;
                        this.load_page(cx);
                    },
                    Some(|this: &mut CatalogSettingsView, size, cx| {
                        this.state.page_size = u32::try_from(size).unwrap_or(50);
                        this.state.page_index = 0;
                        this.load_page(cx);
                    }),
                    cx,
                )),
        );
    }

    card_el
}

fn render_catalog_row(
    idx: usize,
    row: &ModelCatalogRow,
    has_border: bool,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let p = palette(cx);
    let lang = crate::ui::active_language(cx);
    let s = crate::ui::tr(cx).settings();
    let summary = format_row_price_summary(row, lang);
    let ctx = format!(
        "{} / {}",
        format_tokens_compact(row.context_tokens),
        format_tokens_compact(row.max_output_tokens)
    );
    let publisher = if row.publisher_name.is_empty() {
        row.family_name.clone()
    } else {
        row.publisher_name.clone()
    };
    let row_clone = row.clone();
    let mono = mono_font_family(cx);
    let num_cell = |w: f32, val: String, color| {
        div()
            .w(px(w))
            .flex()
            .justify_end()
            .font_family(mono.clone())
            .text_xs()
            .text_color(to_hsla(color))
            .child(SharedString::from(val))
    };

    let mut tags = h_row().gap(px(4.0)).flex_wrap();
    if row.source == CatalogSource::User {
        tags = tags.child(inline_tag(s.catalog_source_user(), Tone::Accent, cx));
    }
    if row.in_use.unwrap_or(0) > 0 {
        tags = tags.child(inline_tag(s.models_table_in_use(), Tone::Success, cx));
    }
    if row.provider_overrides > 0 {
        tags = tags.child(inline_tag(
            s.models_table_ovr(row.provider_overrides),
            Tone::Accent,
            cx,
        ));
    }
    if row.reasoning {
        tags = tags.child(inline_tag(s.models_table_reason(), Tone::Neutral, cx));
    }
    if row.vision {
        tags = tags.child(inline_tag(
            crate::ui::tr(cx).common().cap_vision(),
            Tone::Neutral,
            cx,
        ));
    }
    if row.tools {
        tags = tags.child(inline_tag(
            crate::ui::tr(cx).common().cap_tools(),
            Tone::Neutral,
            cx,
        ));
    }

    let display_name = if row.name.trim().is_empty() {
        row.model_id.clone()
    } else {
        row.name.clone()
    };

    let mut el = h_row()
        .id(SharedString::from(format!("cat-row-{idx}")))
        .w_full()
        .px(px(14.0))
        .py(px(10.0))
        .gap(px(10.0))
        .cursor_pointer()
        .hover(|st| st.bg(to_hsla(p.hover.composite_over(p.surface))))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_catalog_model_detail(&row_clone, window, cx);
        }))
        .child(
            v_col()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    h_row()
                        .gap(px(6.0))
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.ink))
                                .child(SharedString::from(display_name)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.muted))
                                .child(SharedString::from(publisher)),
                        ),
                )
                .child(
                    h_row()
                        .gap(px(8.0))
                        .flex_wrap()
                        .child(
                            div()
                                .font_family(mono.clone())
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.muted))
                                .child(SharedString::from(row.model_id.clone())),
                        )
                        .child(tags),
                ),
        )
        .child(num_cell(112.0, ctx, p.ink_2))
        .child(num_cell(88.0, summary.input, p.ink))
        .child(num_cell(88.0, summary.output, p.ink))
        .child(num_cell(110.0, summary.cache, p.muted))
        .child(div().w(px(96.0)).flex().justify_end().child(inline_tag(
            summary.source_label,
            map_tone(summary.tone),
            cx,
        )));

    if has_border {
        el = el
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)));
    }
    el
}

fn render_unlisted_table(view: &CatalogSettingsView, cx: &mut Context<CatalogSettingsView>) -> Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let cache = &view.state.unlisted_cache;
    let total = cache.filtered_len();
    let (items, clamped, _) =
        cache.page_items(view.state.unlisted_page, view.state.unlisted_page_size);

    let thead = th_bar(cx)
        .child(th_col(s.catalog_col_model(), None, false, cx))
        .child(th_col(s.catalog_th_provider(), Some(170.0), false, cx))
        .child(th_col(s.catalog_th_price(), Some(150.0), true, cx))
        .child(th_col(s.catalog_th_pricing(), Some(150.0), true, cx))
        .child(th_col(s.catalog_unlisted_action(), Some(110.0), true, cx));

    let mut card_el = card(cx).w_full().overflow_hidden().child(thead);

    if items.is_empty() {
        let all_empty = cache.total_count() == 0;
        return card_el.child(
            v_col()
                .w_full()
                .items_center()
                .py(px(36.0))
                .px(px(20.0))
                .gap(px(6.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .child(if all_empty {
                            s.catalog_unlisted_empty_all_title()
                        } else {
                            s.catalog_unlisted_empty_filtered()
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(if all_empty {
                            s.catalog_unlisted_empty_all_desc()
                        } else {
                            s.models_table_models_your_providers_serve_that()
                        }),
                ),
        );
    }

    let len = items.len();
    let mut rows_col = v_col().w_full();
    for (idx, item) in items.into_iter().enumerate() {
        rows_col = rows_col.child(render_unlisted_row(idx, item, idx + 1 < len, cx));
    }
    card_el = card_el.child(rows_col);

    if total > 0 {
        card_el = card_el.child(
            div()
                .px(px(14.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)))
                .child(pagination_bar(
                    PaginationBar {
                        id_prefix: "cat-unlisted",
                        page: clamped,
                        page_size: view.state.unlisted_page_size,
                        total,
                        page_sizes: DEFAULT_PAGE_SIZES,
                        loading: false,
                        compact: false,
                    },
                    |this: &mut CatalogSettingsView, next, cx| {
                        this.state.unlisted_page = next;
                        cx.notify();
                    },
                    Some(|this: &mut CatalogSettingsView, size, cx| {
                        this.state.unlisted_page_size = size;
                        this.state.unlisted_page = 0;
                        cx.notify();
                    }),
                    cx,
                )),
        );
    }

    card_el
}

fn render_unlisted_row(
    idx: usize,
    item: &UnlistedModel,
    has_border: bool,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let p = palette(cx);
    let lang = crate::ui::active_language(cx);
    let s = crate::ui::tr(cx).settings();
    let mono = mono_font_family(cx);

    let (price, basis) = match &item.effective {
        Some(eff) => (
            format_effective_price(eff, lang),
            inline_tag(format_effective_source(&eff.basis, lang), Tone::Accent, cx),
        ),
        None => (
            "—".to_owned(),
            inline_tag(s.catalog_unlisted_status_unpriced(), Tone::Warning, cx),
        ),
    };

    let open_item = item.clone();
    let open_btn = item.clone();

    let mut el = h_row()
        .id(SharedString::from(format!("cat-unlisted-row-{idx}")))
        .w_full()
        .px(px(14.0))
        .py(px(10.0))
        .gap(px(10.0))
        .cursor_pointer()
        .hover(|st| st.bg(to_hsla(p.hover.composite_over(p.surface))))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_unlisted_model_detail(&open_item, window, cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(mono.clone())
                .text_xs()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(SharedString::from(item.model_id.clone())),
        )
        .child(
            div()
                .w(px(170.0))
                .text_xs()
                .text_color(to_hsla(p.ink_2))
                .truncate()
                .child(SharedString::from(item.provider_name.clone())),
        )
        .child(
            div()
                .w(px(150.0))
                .flex()
                .justify_end()
                .font_family(mono)
                .text_xs()
                .text_color(to_hsla(p.ink))
                .child(SharedString::from(price)),
        )
        .child(div().w(px(150.0)).flex().justify_end().child(basis))
        .child(
            div().w(px(110.0)).flex().justify_end().child(
                btn_ghost(
                    SharedString::from(format!("cat-unlisted-act-{idx}")),
                    s.models_table_price_match(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_unlisted_model_detail(&open_btn, window, cx);
                })),
            ),
        );

    if has_border {
        el = el
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)));
    }
    el
}
