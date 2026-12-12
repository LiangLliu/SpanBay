use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, px};
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

use crate::ui::{
    Disableable as _, Tone, UiIcon, alert_banner, btn_ghost, btn_secondary, h_row, icon_xs,
    number_field, select_dropdown, setting_row, setting_row_with_error, settings_section, v_col,
};

use super::SettingsView;
use super::state_inputs::format_bytes;

fn usage_retention_label(days: u16, cx: &gpui_kit::App) -> SharedString {
    let s = crate::ui::tr(cx).settings();
    match days {
        30 => SharedString::from(s.page_usage_dur_30d()),
        90 => SharedString::from(s.page_usage_dur_90d()),
        180 => SharedString::from(s.page_usage_dur_6m()),
        365 => SharedString::from(s.page_usage_dur_1y()),
        730 => SharedString::from(s.page_usage_dur_2y()),
        1825 => SharedString::from(s.page_usage_dur_5y()),
        3650 => SharedString::from(s.page_usage_dur_10y()),
        other => SharedString::from(s.page_data_d(other)),
    }
}

pub(super) fn render_retention_section(
    view: &SettingsView,
    cx: &mut Context<SettingsView>,
) -> gpui_kit::Div {
    let data = &view.settings.data;
    let prov = &view.settings.ai.providers;
    let s = crate::ui::tr(cx).settings();
    let label_for_days = |days: u16| -> SharedString {
        if days == 0 {
            SharedString::from(s.notify_off())
        } else {
            SharedString::from(s.page_data_d(days))
        }
    };
    let mut presets: Vec<u16> = vec![0, 30, 90, 180, 365];
    if !presets.contains(&data.chat_retention_days) {
        presets.push(data.chat_retention_days);
        presets.sort_unstable();
    }
    let chat_ret_opts: Vec<(SharedString, u16)> = presets
        .into_iter()
        .map(|d| (label_for_days(d), d))
        .collect();
    let cur_chat_ret_label = label_for_days(data.chat_retention_days);

    let mut usage_presets: Vec<u16> = vec![30, 90, 180, 365, 730, 1825, 3650];
    if !usage_presets.contains(&prov.usage_retention_days) {
        usage_presets.push(prov.usage_retention_days);
        usage_presets.sort_unstable();
    }
    let usage_ret_opts: Vec<(SharedString, u16)> = usage_presets
        .into_iter()
        .map(|d| (usage_retention_label(d, cx), d))
        .collect();
    let cur_usage_ret_label = usage_retention_label(prov.usage_retention_days, cx);

    let ent_ret = cx.entity().clone();
    let ent_usage = cx.entity().clone();

    let rows = v_col()
        .w_full()
        .child(setting_row_with_error(
            s.page_data_request_history_limit_per_workspace(),
            None,
            Some(SharedString::from(
                s.page_data_oldest_request_history_entries_are(),
            )),
            number_field(
                &view.inputs.history_retention,
                Some(s.page_advanced_rows()),
                128.0,
                cx,
            ),
            view.inputs.error_for(&view.inputs.history_retention),
            cx,
        ))
        .child(setting_row(
            s.page_data_chat_auto_retention(),
            None,
            Some(SharedString::from(
                s.page_data_removes_inactive_chats_older_than(),
            )),
            select_dropdown(
                "chat-ret",
                cur_chat_ret_label,
                false,
                160.0,
                chat_ret_opts,
                data.chat_retention_days,
                move |days, _, cx| {
                    ent_ret.update(cx, |this, cx| this.select_chat_retention_days(days, cx));
                },
                cx,
            ),
            cx,
        ))
        .child(setting_row(
            s.page_usage_usage_record_retention(),
            Some(SharedString::from(s.page_defaults_local_only())),
            Some(SharedString::from(match view.usage_retention_preview {
                Some((rows, bytes)) => s.usage_retention_desc_preview(format_bytes(bytes), rows),
                None => s.usage_retention_desc().to_owned(),
            })),
            h_row()
                .gap(px(8.0))
                .child(select_dropdown(
                    "usage-days",
                    cur_usage_ret_label,
                    false,
                    148.0,
                    usage_ret_opts,
                    prov.usage_retention_days,
                    move |days, _, cx| {
                        ent_usage.update(cx, |this, cx| {
                            this.select_usage_retention_days(days, cx);
                        });
                    },
                    cx,
                ))
                .child(
                    btn_secondary("usage-prune-now", s.page_usage_prune_now())
                        .disabled(view.data_busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.prune_usage_now(cx);
                        })),
                ),
            cx,
        ));

    let mut sec = v_col().w_full().gap(px(10.0)).child(settings_section(
        s.page_data_retention_policies(),
        Some(
            btn_ghost("data-reset-ret", s.page_defaults_reset())
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.chat_retention_preview = None;
                    this.usage_retention_preview = None;
                    this.reset_keys(
                        CoreSection::Data,
                        Some(vec![
                            "history_retention".into(),
                            "chat_retention_days".into(),
                        ]),
                        cx,
                    );
                    this.reset_keys(
                        CoreSection::Ai,
                        Some(vec!["providers.usage_retention_days".into()]),
                        cx,
                    );
                }))
                .into_any_element(),
        ),
        rows,
        cx,
    ));
    if let Some(count) = view.chat_retention_preview
        && data.chat_retention_days > 0
    {
        sec = sec.child(alert_banner(
            if count > 0 {
                Tone::Warning
            } else {
                Tone::Neutral
            },
            if count > 0 {
                crate::ui::tr(cx)
                    .settings()
                    .page_data_inactive_chat_s_currently_qualify(count, data.chat_retention_days)
            } else {
                crate::ui::tr(cx)
                    .settings()
                    .page_data_no_inactive_chats_currently_qualify()
                    .to_owned()
            },
            (count > 0).then(|| {
                btn_secondary(
                    "chat-ret-apply-now",
                    crate::ui::tr(cx).settings().page_data_clean_up_now(),
                )
                .disabled(view.data_busy)
                .on_click(cx.listener(|this, _, _, cx| this.apply_chat_retention_now(cx)))
                .into_any_element()
            }),
            cx,
        ));
    }

    sec
}
