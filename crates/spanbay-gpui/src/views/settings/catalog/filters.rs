//! Scope segmented filter, debounced search, and context-sensitive filter popovers.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::model_catalog::{CatalogKind, PricingFilter};
use spanbay_desktop::state::models_settings::{ModelsScope, UnlistedPriceFilter};

use crate::ui::{
    Tone, UiIcon, btn_ghost, btn_primary, filter_chip, h_row, icon_xs, inline_tag, search_input,
    select_dropdown, tab_bar_segmented, tab_item, v_col,
};

use super::CatalogSettingsView;

pub fn render_scope_and_filter_bar(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let s = crate::ui::tr(cx).settings();
    let in_use_cnt = view.in_use_total.unwrap_or(0);
    let unpriced_cnt = view.state.unlisted_cache.unpriced_count();
    let unlisted_total = view.state.unlisted_cache.total_count();
    let custom_cnt = view.status.as_ref().map_or(0, |st| st.user_count);
    let all_cnt = view.status.as_ref().map_or(0, |st| st.entry_count);

    let ent_scope = cx.entity().clone();
    let scope_seg = tab_bar_segmented("cat-scope-seg")
        .selected_index(view.state.scope.index())
        .child(tab_item(SharedString::from(
            s.catalog_scope_in_use(in_use_cnt),
        )))
        .child(tab_item(SharedString::from(
            s.catalog_scope_needs_pricing(unlisted_total),
        )))
        .child(tab_item(SharedString::from(
            s.catalog_scope_custom(custom_cnt),
        )))
        .child(tab_item(SharedString::from(s.catalog_scope_all(all_cnt))))
        .on_click(move |idx, window, cx| {
            let next = ModelsScope::from_index(*idx);
            ent_scope.update(cx, |this, cx| this.select_scope(next, window, cx));
        });

    let top_row =
        h_row()
            .w_full()
            .justify_between()
            .gap(px(10.0))
            .flex_wrap()
            .child(h_row().gap(px(8.0)).flex_wrap().child(scope_seg).children(
                (unpriced_cnt > 0).then(|| {
                    inline_tag(
                        s.catalog_unlisted_unpriced_badge(u32::try_from(unpriced_cnt).unwrap_or(0)),
                        Tone::Warning,
                        cx,
                    )
                }),
            ))
            .child(
                btn_primary("cat-add-custom", s.models_table_add_custom_model())
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_custom(window, cx))),
            );

    let filter_row = if view.state.scope == ModelsScope::NeedsPricing {
        render_unlisted_filters(view, cx)
    } else {
        render_catalog_filters(view, cx)
    };

    v_col()
        .w_full()
        .gap(px(10.0))
        .child(top_row)
        .child(filter_row)
}

fn render_catalog_filters(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    let scope = view.state.scope;
    let has_filters = !view.state.catalog_search.raw_query.is_empty()
        || view.state.publisher.is_some()
        || view.state.kind.is_some()
        || view.state.pricing_filter.is_some()
        || view.state.distributor_entries;

    let mut right = h_row().gap(px(6.0)).flex_wrap();
    if scope != ModelsScope::Custom {
        right = right.child(render_publisher_filter(view, cx));
    }
    right = right.child(render_kind_filter(view, cx));
    if scope != ModelsScope::Custom {
        right = right.child(render_mode_filter(view, cx));
    }
    if scope == ModelsScope::FullCatalog {
        right = right.child(
            filter_chip(
                "cat-flt-dist",
                s.models_table_distributor_entries(),
                None,
                view.state.distributor_entries,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.distributor_entries = !this.state.distributor_entries;
                this.state.page_index = 0;
                this.load_page(cx);
            })),
        );
    }
    if has_filters {
        right = right.child(
            btn_ghost("cat-clear-filters", s.catalog_clear_filters())
                .icon(icon_xs(UiIcon::Close))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clear_all_filters(window, cx);
                })),
        );
    }

    h_row()
        .w_full()
        .justify_between()
        .gap(px(10.0))
        .flex_wrap()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .max_w(px(360.0))
                .child(search_input(&view.search_input, cx)),
        )
        .child(right)
}

fn render_unlisted_filters(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    let cache = &view.state.unlisted_cache;
    let total = u32::try_from(cache.total_count()).unwrap_or(0);
    let unpriced = u32::try_from(cache.unpriced_count()).unwrap_or(0);
    let priced = u32::try_from(cache.priced_count()).unwrap_or(0);
    let active = cache.price_filter();

    let status_chips = h_row()
        .gap(px(6.0))
        .child(
            filter_chip(
                "cat-unlisted-flt-all",
                s.catalog_unlisted_filter_all(total),
                None,
                active == UnlistedPriceFilter::All,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this
                    .state
                    .unlisted_cache
                    .set_price_filter(UnlistedPriceFilter::All)
                {
                    this.state.unlisted_page = 0;
                    cx.notify();
                }
            })),
        )
        .child(
            filter_chip(
                "cat-unlisted-flt-unpriced",
                s.catalog_unlisted_filter_unpriced(unpriced),
                None,
                active == UnlistedPriceFilter::Unpriced,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this
                    .state
                    .unlisted_cache
                    .set_price_filter(UnlistedPriceFilter::Unpriced)
                {
                    this.state.unlisted_page = 0;
                    cx.notify();
                }
            })),
        )
        .child(
            filter_chip(
                "cat-unlisted-flt-priced",
                s.catalog_unlisted_filter_priced(priced),
                None,
                active == UnlistedPriceFilter::Priced,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this
                    .state
                    .unlisted_cache
                    .set_price_filter(UnlistedPriceFilter::Priced)
                {
                    this.state.unlisted_page = 0;
                    cx.notify();
                }
            })),
        );

    let active_prov = cache.provider_filter().map(str::to_owned);
    let all_lbl = s.catalog_unlisted_all_providers();
    let cur_lbl: SharedString = active_prov
        .as_deref()
        .and_then(|pid| {
            cache
                .provider_facets()
                .iter()
                .find(|f| f.provider_id == pid)
                .map(|f| SharedString::from(format!("{} ({})", f.provider_name, f.count)))
        })
        .unwrap_or_else(|| SharedString::from(all_lbl));

    let mut opts: Vec<(SharedString, Option<String>)> = vec![(SharedString::from(all_lbl), None)];
    for facet in cache.provider_facets() {
        opts.push((
            SharedString::from(format!("{} ({})", facet.provider_name, facet.count)),
            Some(facet.provider_id.clone()),
        ));
    }
    let ent_prov = cx.entity().clone();
    let prov_dropdown = select_dropdown(
        "cat-unlisted-prov",
        cur_lbl,
        active_prov.is_some(),
        200.0,
        opts,
        active_prov,
        move |val, _, cx| {
            ent_prov.update(cx, |this, cx| {
                if this.state.unlisted_cache.set_provider(val) {
                    this.state.unlisted_page = 0;
                    cx.notify();
                }
            });
        },
        cx,
    );

    let mut right = h_row().gap(px(8.0)).flex_wrap().child(status_chips);
    if cache.provider_facets().len() > 1 {
        right = right.child(prov_dropdown);
    }
    if !view.state.unlisted_search.raw_query.is_empty() || cache.has_active_filters() {
        right = right.child(
            btn_ghost("cat-unlisted-clear", s.catalog_clear_filters())
                .icon(icon_xs(UiIcon::Close))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.clear_all_filters(window, cx);
                })),
        );
    }

    h_row()
        .w_full()
        .justify_between()
        .gap(px(10.0))
        .flex_wrap()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .max_w(px(340.0))
                .child(search_input(&view.unlisted_search_input, cx)),
        )
        .child(right)
}

fn render_publisher_filter(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let pubs = view
        .page
        .as_ref()
        .map(|pg| &pg.publishers)
        .cloned()
        .unwrap_or_default();
    let active = view.state.publisher.clone();
    let all = crate::ui::tr(cx).settings().catalog_all_publishers();
    let label: SharedString = active
        .as_deref()
        .and_then(|id| pubs.iter().find(|f| f.id == id).map(|f| f.name.clone()))
        .unwrap_or_else(|| all.into())
        .into();

    let mut opts: Vec<(SharedString, Option<String>)> = vec![(SharedString::from(all), None)];
    for f in &pubs {
        opts.push((
            SharedString::from(format!("{} ({})", f.name, f.models)),
            Some(f.id.clone()),
        ));
    }

    let ent = cx.entity().clone();
    select_dropdown(
        "cat-flt-pub",
        label,
        active.is_some(),
        210.0,
        opts,
        active,
        move |val, _window, cx| {
            ent.update(cx, |this, cx| {
                this.state.publisher = val;
                this.state.page_index = 0;
                this.load_page(cx);
            });
        },
        cx,
    )
}

fn render_kind_filter(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let active = view.state.kind;
    let s = crate::ui::tr(cx).settings();
    let label: SharedString = match active {
        None => s.catalog_filter_all_kinds().into(),
        Some(CatalogKind::Chat) => s.catalog_filter_kind_chat().into(),
        Some(CatalogKind::Embedding) => s.catalog_filter_kind_embedding().into(),
    };
    let opts: Vec<(SharedString, Option<CatalogKind>)> = vec![
        (SharedString::from(s.catalog_filter_all_kinds()), None),
        (
            SharedString::from(s.catalog_filter_kind_chat()),
            Some(CatalogKind::Chat),
        ),
        (
            SharedString::from(s.catalog_filter_kind_embedding()),
            Some(CatalogKind::Embedding),
        ),
    ];
    let ent = cx.entity().clone();
    select_dropdown(
        "cat-flt-kind",
        label,
        active.is_some(),
        140.0,
        opts,
        active,
        move |val, _window, cx| {
            ent.update(cx, |this, cx| {
                this.state.kind = val;
                this.state.page_index = 0;
                this.load_page(cx);
            });
        },
        cx,
    )
}

fn render_mode_filter(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let active = view.state.pricing_filter;
    let s = crate::ui::tr(cx).settings();
    let label: SharedString = match active {
        None => s.catalog_filter_all_pricing().into(),
        Some(PricingFilter::Dynamic) => s.catalog_filter_pricing_dynamic().into(),
        Some(PricingFilter::Custom) => s.catalog_filter_pricing_custom().into(),
        Some(PricingFilter::Fixed) => s.catalog_filter_pricing_fixed().into(),
        Some(PricingFilter::None) => s.catalog_filter_pricing_none().into(),
    };
    let opts: Vec<(SharedString, Option<PricingFilter>)> = vec![
        (SharedString::from(s.catalog_filter_all_pricing()), None),
        (
            SharedString::from(s.catalog_filter_pricing_dynamic()),
            Some(PricingFilter::Dynamic),
        ),
        (
            SharedString::from(s.catalog_filter_pricing_custom()),
            Some(PricingFilter::Custom),
        ),
        (
            SharedString::from(s.catalog_filter_pricing_fixed()),
            Some(PricingFilter::Fixed),
        ),
        (
            SharedString::from(s.catalog_filter_pricing_none()),
            Some(PricingFilter::None),
        ),
    ];
    let ent = cx.entity().clone();
    select_dropdown(
        "cat-flt-mode",
        label,
        active.is_some(),
        150.0,
        opts,
        active,
        move |val, _window, cx| {
            ent.update(cx, |this, cx| {
                this.state.pricing_filter = val;
                this.state.page_index = 0;
                this.load_page(cx);
            });
        },
        cx,
    )
}
