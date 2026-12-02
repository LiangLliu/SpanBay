//! Settings › Usage & Logging page: usage rollup retention, balance auto-refresh interval,
//! read-only gateway body capture summary (configured in Local Gateway › Access),
//! and read-only retention constants from `settings_registry_get`.

use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, px};
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::core::model::settings::limits::CaptureMode;
use spanbay_desktop::core::model::settings::registry::RegistryConstant;
use spanbay_desktop::state::{NavModule, SettingsSection};

use crate::ui::{
    Tone, UiIcon, alert_banner, btn_ghost, btn_secondary, h_row, icon_xs, inline_tag, kv_line,
    select_dropdown, setting_row, settings_section, settings_section_padded, v_col,
};

use super::SettingsView;
use super::state_inputs::format_bytes;

pub fn render_usage(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let prov = &view.settings.ai.providers;
    let gw = &view.settings.ai.gateway;
    let s = crate::ui::tr(cx).settings();

    let (capture_label, capture_tone) = match gw.capture_mode {
        CaptureMode::Off => (s.notify_off(), Tone::Neutral),
        CaptureMode::ErrorsOnly => (s.page_usage_errors_only(), Tone::Accent),
        CaptureMode::All => (s.page_usage_all_requests(), Tone::Warning),
    };

    let reg_num = |key: &str, fallback: i64| -> i64 {
        match view.registry.constants.get(key) {
            Some(RegistryConstant::Number(n)) => *n,
            _ => fallback,
        }
    };
    let log_max_rows = reg_num("log.max_rows", 100_000);
    let log_max_days = reg_num("log.max_days", 90);
    let cap_max_days = reg_num("capture.max_days", 7);
    let cap_max_mb = reg_num("capture.max_mb", 500);

    let mut retention_presets: Vec<u16> = vec![30, 90, 180, 365, 730, 1825, 3650];
    if !retention_presets.contains(&prov.usage_retention_days) {
        retention_presets.push(prov.usage_retention_days);
        retention_presets.sort_unstable();
    }
    let retention_opts: Vec<(SharedString, u16)> = retention_presets
        .into_iter()
        .map(|d| (SharedString::from(s.page_data_d(d)), d))
        .collect();
    let cur_retention_lbl = SharedString::from(s.page_data_d(prov.usage_retention_days));

    let label_for_mins = |mins: u16| -> SharedString {
        if mins == 0 {
            SharedString::from(s.page_usage_manual())
        } else {
            SharedString::from(s.page_usage_m(mins))
        }
    };
    let mut refresh_presets: Vec<u16> = vec![0, 5, 15, 30, 60, 360, 1440];
    if !refresh_presets.contains(&prov.balance_refresh_min) {
        refresh_presets.push(prov.balance_refresh_min);
        refresh_presets.sort_unstable();
    }
    let refresh_opts: Vec<(SharedString, u16)> = refresh_presets
        .into_iter()
        .map(|m| (label_for_mins(m), m))
        .collect();
    let cur_refresh_lbl = label_for_mins(prov.balance_refresh_min);

    let ent_days = cx.entity().clone();
    let ent_bal = cx.entity().clone();

    let retention_sec = settings_section(
        s.page_usage_usage_retention_balance_refresh(),
        Some(
            h_row()
                .gap(px(6.0))
                .child(
                    btn_ghost("usage-reset-sec", s.page_defaults_reset())
                        .icon(icon_xs(UiIcon::RotateCcw))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reset_keys(
                                CoreSection::Ai,
                                Some(
                                    [
                                        "providers.usage_retention_days",
                                        "providers.balance_refresh_min",
                                    ]
                                    .into_iter()
                                    .map(str::to_owned)
                                    .collect(),
                                ),
                                cx,
                            );
                        })),
                )
                .child(
                    btn_secondary("usage-jump-mod", s.page_usage_open_usage())
                        .icon(icon_xs(UiIcon::ExternalLink))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.jump_to_module(NavModule::Usage, cx);
                        })),
                )
                .into_any_element(),
        ),
        v_col()
            .w_full()
            .child(setting_row(
                s.page_usage_usage_record_retention(),
                None,
                Some(SharedString::from(match view.usage_retention_preview {
                    Some((rows, bytes)) => {
                        s.usage_retention_desc_preview(format_bytes(bytes), rows)
                    }
                    None => s.usage_retention_desc().to_owned(),
                })),
                select_dropdown(
                    "usage-days",
                    cur_retention_lbl,
                    false,
                    160.0,
                    retention_opts,
                    prov.usage_retention_days,
                    move |days, _, cx| {
                        ent_days.update(cx, |this, cx| {
                            this.patch_section(
                                CoreSection::Ai,
                                serde_json::json!({ "providers": { "usage_retention_days": days } }),
                                cx,
                            );
                        });
                    },
                    cx,
                ),
                cx,
            ))
            .child(setting_row(
                s.page_usage_balance_auto_refresh_interval(),
                None,
                Some(SharedString::from(
                    s.page_usage_0_refreshes_only_on_demand(),
                )),
                select_dropdown(
                    "bal-min",
                    cur_refresh_lbl,
                    false,
                    160.0,
                    refresh_opts,
                    prov.balance_refresh_min,
                    move |mins, _, cx| {
                        ent_bal.update(cx, |this, cx| {
                            this.patch_section(
                                CoreSection::Ai,
                                serde_json::json!({ "providers": { "balance_refresh_min": mins } }),
                                cx,
                            );
                        });
                    },
                    cx,
                ),
                cx,
            )),
        cx,
    );

    let mut capture_sec = v_col().w_full().gap(px(10.0)).child(settings_section(
        s.page_usage_gateway_payload_capture(),
        None,
        setting_row(
            s.page_usage_capture_mode(),
            None,
            Some(SharedString::from(
                s.page_usage_store_request_response_payloads_locally(),
            )),
            h_row()
                .gap(px(8.0))
                .child(inline_tag(capture_label, capture_tone, cx))
                .child(
                    btn_secondary(
                        "usage-jump-gateway",
                        crate::ui::tr(cx)
                            .settings()
                            .page_usage_configure_in_gateway(),
                    )
                    .icon(icon_xs(UiIcon::ExternalLink))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.jump_to_module(NavModule::Gateway, cx);
                    })),
                ),
            cx,
        ),
        cx,
    ));

    if gw.capture_mode == CaptureMode::All {
        capture_sec = capture_sec.child(alert_banner(
            Tone::Warning,
            crate::ui::tr(cx)
                .settings()
                .page_usage_all_requests_stores_full_prompts(cap_max_days, cap_max_mb),
            Some(
                btn_secondary(
                    "usage-go-data",
                    crate::ui::tr(cx).settings().page_usage_open_data_sync(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_section(SettingsSection::Data, cx);
                }))
                .into_any_element(),
            ),
            cx,
        ));
    }

    let constants_sec = settings_section_padded(
        crate::ui::tr(cx)
            .settings()
            .page_usage_fixed_log_capture_bounds_read(),
        None,
        v_col()
            .w_full()
            .gap(px(8.0))
            .child(kv_line(
                crate::ui::tr(cx)
                    .settings()
                    .page_usage_gateway_log_max_rows(),
                format!("{log_max_rows}"),
                220.0,
                cx,
            ))
            .child(kv_line(
                crate::ui::tr(cx)
                    .settings()
                    .page_usage_gateway_log_max_age(),
                crate::ui::tr(cx).settings().page_usage_days(log_max_days),
                220.0,
                cx,
            ))
            .child(kv_line(
                crate::ui::tr(cx)
                    .settings()
                    .page_usage_captured_body_max_age(),
                crate::ui::tr(cx).settings().page_usage_days_2(cap_max_days),
                220.0,
                cx,
            ))
            .child(kv_line(
                crate::ui::tr(cx)
                    .settings()
                    .page_usage_captured_body_storage_cap(),
                format!("{cap_max_mb} MiB"),
                220.0,
                cx,
            )),
        cx,
    );

    v_col()
        .w_full()
        .gap(px(20.0))
        .child(retention_sec)
        .child(capture_sec)
        .child(constants_sec)
}
