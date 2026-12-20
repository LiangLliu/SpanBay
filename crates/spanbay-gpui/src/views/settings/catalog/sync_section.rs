//! Compact one-line `models.dev` sync status bar with a `⚙` auto-sync schedule popover.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::{
    model_catalog::{CatalogSyncErrorKind, SYNC_INTERVAL_DAYS},
    settings::Language,
};
use spanbay_desktop::core::time;
use spanbay_desktop::state::models_settings::{format_ago, format_next_due};

use crate::ui::{
    Anchor, Disableable as _, StatusShape, Tone, UiIcon, alert_banner, btn_ghost, btn_secondary,
    dismissible_banner, h_row, icon_xs, palette, popover, select_dropdown, status_indicator,
    to_hsla, toggle_switch, v_col,
};

use super::CatalogSettingsView;

pub(super) fn parse_app_sync_error(
    err: &spanbay_desktop::core::error::AppError,
) -> super::TransientSyncError {
    let raw = err.message().to_owned();
    let is_conflict = matches!(err, spanbay_desktop::core::error::AppError::Conflict { .. });
    if is_conflict {
        return super::TransientSyncError {
            kind: None,
            http_status: None,
            raw,
            is_conflict: true,
        };
    }
    let (parsed_kind, http_status) = spanbay_desktop::core::llm::models_dev::error_kind(&raw);
    let kind = match parsed_kind {
        CatalogSyncErrorKind::Other => {
            matches!(err, spanbay_desktop::core::error::AppError::Network { .. })
                .then_some(CatalogSyncErrorKind::Network)
        }
        other => Some(other),
    };
    super::TransientSyncError {
        kind,
        http_status,
        raw,
        is_conflict: false,
    }
}

pub(super) fn render_transient_error(err: &super::TransientSyncError, lang: Language) -> String {
    format_sync_error(err.kind, err.http_status, Some(&err.raw), lang)
}

pub(super) fn format_sync_error(
    kind: Option<CatalogSyncErrorKind>,
    status: Option<u16>,
    raw: Option<&str>,
    lang: Language,
) -> String {
    if kind.is_none() && raw.is_some_and(|r| r.contains("already running")) {
        return spanbay_desktop::i18n::tr(lang)
            .settings()
            .format_catalog_sync_already_running()
            .to_owned();
    }
    spanbay_desktop::state::models_settings::format_sync_error(kind, status, raw, lang)
}

pub fn render_sync_bar(
    view: &CatalogSettingsView,
    cx: &mut Context<CatalogSettingsView>,
) -> impl IntoElement {
    let lang = crate::ui::active_language(cx);
    let s = crate::ui::tr(cx).settings();
    let now = time::now_ms();

    let (headline, summary, next_due, interval_days, err_line) = match &view.status {
        None => (
            s.sync_section_reading_model_catalog().to_owned(),
            None,
            None,
            7,
            None,
        ),
        Some(st) => {
            let head = match st.last_success_ms {
                Some(ts) => s.sync_section_models_dev_synced(format_ago(ts, now, lang)),
                None => s.sync_section_models_dev_not_synced().to_owned(),
            };
            let sum = (st.entry_count > 0).then(|| {
                s.sync_section_models_catalog_offers_custom_local(
                    st.entry_count,
                    st.models_dev_count,
                    st.user_count,
                )
            });
            let due = st.next_due_ms.map(|d| format_next_due(d, now, lang));
            let err = (st.last_error_kind.is_some() || st.last_error.is_some()).then(|| {
                format_sync_error(
                    st.last_error_kind,
                    st.last_error_http_status,
                    st.last_error.as_deref(),
                    lang,
                )
            });
            (head, sum, due, st.auto_interval_days, err)
        }
    };

    let status_shape = if view.syncing {
        StatusShape::Live
    } else if view.sync_error.is_some() || err_line.is_some() {
        StatusShape::Warn
    } else if view
        .status
        .as_ref()
        .is_some_and(|s| s.last_success_ms.is_some())
    {
        StatusShape::Ok
    } else {
        StatusShape::Idle
    };

    let interval_label = match interval_days {
        1 => s.catalog_interval_daily(),
        30 => s.catalog_interval_30d(),
        _ => s.catalog_interval_7d(),
    };
    let ent_interval = cx.entity().clone();

    let auto_on = view.status.as_ref().is_some_and(|s| s.auto_sync);
    let ent_toggle = cx.entity().clone();
    let gear = popover("cat-sync-gear")
        .anchor(Anchor::TopRight)
        .trigger(btn_ghost("cat-sync-gear-btn", s.catalog_auto()).icon(icon_xs(UiIcon::Settings)))
        .content(move |_, _, cx| {
            let p = palette(cx);
            let s = crate::ui::tr(cx).settings();
            let interval_opts: Vec<(SharedString, u16)> = SYNC_INTERVAL_DAYS
                .into_iter()
                .map(|days| {
                    let lbl = match days {
                        1 => s.catalog_interval_daily(),
                        7 => s.catalog_interval_7d(),
                        _ => s.catalog_interval_30d(),
                    };
                    (SharedString::from(lbl), days)
                })
                .collect();
            let ent = ent_interval.clone();
            let next_due = next_due.clone();
            let interval_dropdown = select_dropdown(
                "cat-sync-interval",
                interval_label,
                false,
                148.0,
                interval_opts,
                interval_days,
                move |days, _window, cx| {
                    ent.update(cx, |this, cx| this.select_interval(days, cx));
                },
                cx,
            );
            v_col()
                .w(px(268.0))
                .p(px(12.0))
                .gap(px(10.0))
                .child(
                    h_row()
                        .w_full()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.ink))
                                .child(s.catalog_auto()),
                        )
                        .child({
                            let ent = ent_toggle.clone();
                            toggle_switch("cat-auto-sync-sw", auto_on).on_click(move |_, _, cx| {
                                ent.update(cx, |this, cx| this.toggle_auto_sync(cx));
                            })
                        }),
                )
                .children(auto_on.then(|| {
                    h_row()
                        .w_full()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.muted))
                                .child(s.sec_catalog_sync()),
                        )
                        .child(interval_dropdown)
                }))
                .children(next_due.map(|next| {
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.muted))
                        .child(SharedString::from(next))
                }))
        });

    let sync_btn = if view.syncing {
        btn_secondary("cat-sync-cancel", crate::ui::tr(cx).common().cancel())
            .on_click(cx.listener(|this, _, _, cx| this.cancel_sync(cx)))
    } else {
        btn_secondary("cat-sync-now", s.catalog_sync_now())
            .icon(icon_xs(UiIcon::Refresh))
            .on_click(cx.listener(|this, _, _, cx| this.start_sync(cx)))
    };

    let bar = h_row()
        .w_full()
        .justify_between()
        .gap(px(12.0))
        .flex_wrap()
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(10.0))
        .bg(to_hsla(palette(cx).surface))
        .border_1()
        .border_color(to_hsla(
            palette(cx).line_strong.composite_over(palette(cx).pane),
        ))
        .child(
            h_row()
                .flex_1()
                .min_w_0()
                .gap(px(8.0))
                .flex_wrap()
                .child(status_indicator(status_shape, cx))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(palette(cx).ink))
                        .child(SharedString::from(headline)),
                )
                .children(summary.map(|sum| {
                    div()
                        .text_xs()
                        .text_color(to_hsla(palette(cx).muted))
                        .child(SharedString::from(sum))
                })),
        )
        .child(
            h_row()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(gear)
                .child(sync_btn),
        );

    let mut col = v_col().w_full().gap(px(8.0)).child(bar);

    if let Some(rep) = &view.last_sync_report {
        col = col.child(dismissible_banner(
            "cat-sync-report-close",
            Tone::Success,
            s.sync_section_synced_added_updated_unchanged(rep.added, rep.updated, rep.unchanged),
            cx.listener(|this, _, _, cx| {
                this.last_sync_report = None;
                cx.notify();
            }),
            cx,
        ));
    } else if let Some(err) = view
        .sync_error
        .as_ref()
        .map(|e| render_transient_error(e, lang))
        .or(err_line)
    {
        col = col.child(alert_banner(
            Tone::Warning,
            err,
            Some(
                btn_ghost("cat-sync-retry", s.catalog_sync_now())
                    .disabled(view.syncing)
                    .on_click(cx.listener(|this, _, _, cx| this.start_sync(cx)))
                    .into_any_element(),
            ),
            cx,
        ));
    }

    col
}
