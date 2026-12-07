//! Settings › Calls & Failover page: shared Agent Chat & Local Gateway retries, streaming
//! timeouts, and circuit breaker sensitivity presets + collapsible thresholds (all live-applied).

use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::core::model::settings::registry::RegistryConstant;

use crate::ui::{
    UiIcon, btn_ghost, h_row, icon_xs, mono_font_family, number_field, palette, select_dropdown,
    setting_row, setting_row_with_error, settings_section, tab_bar_segmented, tab_item, to_hsla,
    v_col,
};

use super::SettingsView;

const RETRY_PRESETS: [u8; 4] = [0, 2, 4, 6];
const FIRST_BYTE_PRESETS: [u32; 4] = [15, 30, 60, 120];
const IDLE_PRESETS: [u32; 5] = [30, 60, 90, 180, 300];

const CB_RELAXED: (u8, u32, u32, u32) = (5, 60, 15, 120);
const CB_STANDARD: (u8, u32, u32, u32) = (3, 30, 30, 300);
const CB_SENSITIVE: (u8, u32, u32, u32) = (2, 30, 60, 600);

fn cb_preset_index(thresh: u8, win: u32, open: u32, max: u32) -> usize {
    match (thresh, win, open, max) {
        CB_RELAXED => 0,
        CB_STANDARD => 1,
        CB_SENSITIVE => 2,
        _ => 3,
    }
}

pub fn render_routing(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let p = palette(cx);
    let gw = &view.settings.ai.gateway;
    let s = crate::ui::tr(cx).settings();

    let failover_codes = match view.registry.constants.get("failover.status_codes") {
        Some(RegistryConstant::List(codes)) => codes.join(" / "),
        _ => "401 / 402 / 403 / 429".to_owned(),
    };

    let field_err = |key: &str| -> Option<SharedString> {
        view.routing_ui
            .field_errors
            .get(key)
            .cloned()
            .map(SharedString::from)
    };

    // --------------------------------------------------- Retries & Timeouts
    let retry_is_preset = RETRY_PRESETS.contains(&gw.max_retries);
    let show_retry_custom = view.routing_ui.retry_custom_open || !retry_is_preset;
    let retry_seg_idx = if show_retry_custom {
        4
    } else {
        RETRY_PRESETS
            .iter()
            .position(|&v| v == gw.max_retries)
            .unwrap_or(4)
    };
    let ent_retry = cx.entity().clone();
    let retry_seg = tab_bar_segmented("route-retry-seg")
        .selected_index(retry_seg_idx)
        .child(tab_item(s.page_routing_retry_off()))
        .child(tab_item(SharedString::from(s.page_routing_retry_n(2))))
        .child(tab_item(SharedString::from(s.page_routing_retry_n(4))))
        .child(tab_item(SharedString::from(s.page_routing_retry_n(6))))
        .child(tab_item(s.page_routing_custom()))
        .on_click(move |idx, _, cx| {
            ent_retry.update(cx, |this, cx| {
                this.routing_ui.field_errors.remove("gateway.max_retries");
                if let Some(&val) = RETRY_PRESETS.get(*idx) {
                    this.routing_ui.retry_custom_open = false;
                    this.patch_section(
                        CoreSection::Ai,
                        serde_json::json!({ "gateway": { "max_retries": val } }),
                        cx,
                    );
                } else {
                    this.routing_ui.retry_custom_open = true;
                    cx.notify();
                }
            });
        });

    let retry_ctrl = h_row()
        .gap(px(8.0))
        .child(retry_seg)
        .children(show_retry_custom.then(|| {
            number_field(
                &view.inputs.gw_max_retries,
                Some(s.page_advanced_x()),
                88.0,
                cx,
            )
        }));

    let fb_is_preset = FIRST_BYTE_PRESETS.contains(&gw.first_byte_timeout_s);
    let show_fb_custom = view.routing_ui.fb_custom_open || !fb_is_preset;
    let fb_selected = (!show_fb_custom).then_some(gw.first_byte_timeout_s);
    let fb_label = fb_selected.map_or_else(
        || SharedString::from(s.page_routing_custom()),
        |v| SharedString::from(s.page_routing_sec_s(v)),
    );
    let mut fb_opts: Vec<(SharedString, Option<u32>)> = FIRST_BYTE_PRESETS
        .into_iter()
        .map(|v| (SharedString::from(s.page_routing_sec_s(v)), Some(v)))
        .collect();
    fb_opts.push((SharedString::from(s.page_routing_custom()), None));
    let ent_fb = cx.entity().clone();
    let fb_ctrl = h_row()
        .gap(px(8.0))
        .child(select_dropdown(
            "route-fb-timeout",
            fb_label,
            false,
            132.0,
            fb_opts,
            fb_selected,
            move |pick, _, cx| {
                ent_fb.update(cx, |this, cx| {
                    this.routing_ui
                        .field_errors
                        .remove("gateway.first_byte_timeout_s");
                    match pick {
                        Some(secs) => {
                            this.routing_ui.fb_custom_open = false;
                            this.patch_section(
                                CoreSection::Ai,
                                serde_json::json!({ "gateway": { "first_byte_timeout_s": secs } }),
                                cx,
                            );
                        }
                        None => {
                            this.routing_ui.fb_custom_open = true;
                            cx.notify();
                        }
                    }
                });
            },
            cx,
        ))
        .children(
            show_fb_custom.then(|| number_field(&view.inputs.gw_first_byte_s, Some("s"), 92.0, cx)),
        );

    let idle_is_preset = IDLE_PRESETS.contains(&gw.idle_timeout_s);
    let show_idle_custom = view.routing_ui.idle_custom_open || !idle_is_preset;
    let idle_selected = (!show_idle_custom).then_some(gw.idle_timeout_s);
    let idle_label = idle_selected.map_or_else(
        || SharedString::from(s.page_routing_custom()),
        |v| SharedString::from(s.page_routing_sec_s(v)),
    );
    let mut idle_opts: Vec<(SharedString, Option<u32>)> = IDLE_PRESETS
        .into_iter()
        .map(|v| (SharedString::from(s.page_routing_sec_s(v)), Some(v)))
        .collect();
    idle_opts.push((SharedString::from(s.page_routing_custom()), None));
    let ent_idle = cx.entity().clone();
    let idle_ctrl = h_row()
        .gap(px(8.0))
        .child(select_dropdown(
            "route-idle-timeout",
            idle_label,
            false,
            132.0,
            idle_opts,
            idle_selected,
            move |pick, _, cx| {
                ent_idle.update(cx, |this, cx| {
                    this.routing_ui
                        .field_errors
                        .remove("gateway.idle_timeout_s");
                    match pick {
                        Some(secs) => {
                            this.routing_ui.idle_custom_open = false;
                            this.patch_section(
                                CoreSection::Ai,
                                serde_json::json!({ "gateway": { "idle_timeout_s": secs } }),
                                cx,
                            );
                        }
                        None => {
                            this.routing_ui.idle_custom_open = true;
                            cx.notify();
                        }
                    }
                });
            },
            cx,
        ))
        .children(
            show_idle_custom.then(|| number_field(&view.inputs.gw_idle_s, Some("s"), 92.0, cx)),
        );

    let retry_sec = v_col()
        .w_full()
        .gap(px(8.0))
        .child(settings_section(
            s.page_routing_gateway_retries_timeouts(),
            Some(
                btn_ghost("route-reset-gw", s.page_defaults_reset())
                    .icon(icon_xs(UiIcon::RotateCcw))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.routing_ui.retry_custom_open = false;
                        this.routing_ui.fb_custom_open = false;
                        this.routing_ui.idle_custom_open = false;
                        this.routing_ui.field_errors.remove("gateway.max_retries");
                        this.routing_ui
                            .field_errors
                            .remove("gateway.first_byte_timeout_s");
                        this.routing_ui
                            .field_errors
                            .remove("gateway.idle_timeout_s");
                        this.reset_keys(
                            CoreSection::Ai,
                            Some(
                                [
                                    "gateway.max_retries",
                                    "gateway.first_byte_timeout_s",
                                    "gateway.idle_timeout_s",
                                ]
                                .map(str::to_owned)
                                .to_vec(),
                            ),
                            cx,
                        );
                    }))
                    .into_any_element(),
            ),
            v_col()
                .w_full()
                .child(setting_row_with_error(
                    s.page_routing_max_upstream_retries_failover_hops(),
                    None,
                    Some(SharedString::from(
                        s.page_routing_retries_and_backup_key_failovers(),
                    )),
                    retry_ctrl,
                    field_err("gateway.max_retries"),
                    cx,
                ))
                .child(setting_row_with_error(
                    s.page_routing_first_byte_timeout(),
                    None,
                    Some(SharedString::from(s.page_routing_seconds_to_wait_for_the())),
                    fb_ctrl,
                    field_err("gateway.first_byte_timeout_s"),
                    cx,
                ))
                .child(setting_row_with_error(
                    s.page_routing_stream_idle_timeout(),
                    None,
                    Some(SharedString::from(
                        s.page_routing_seconds_an_open_stream_may(),
                    )),
                    idle_ctrl,
                    field_err("gateway.idle_timeout_s"),
                    cx,
                )),
            cx,
        ))
        .child(
            div()
                .px(px(4.0))
                .text_xs()
                .text_color(to_hsla(p.faint))
                .child(SharedString::from(
                    s.page_routing_auth_quota_rate_limit_5xx(failover_codes),
                )),
        );

    // --------------------------------------------------- Circuit Breaker
    let cb_idx = cb_preset_index(
        gw.circuit_failure_threshold,
        gw.circuit_window_s,
        gw.circuit_open_s,
        gw.circuit_open_max_s,
    );
    let has_cb_error = [
        "gateway.circuit_failure_threshold",
        "gateway.circuit_window_s",
        "gateway.circuit_open_s",
        "gateway.circuit_open_max_s",
    ]
    .iter()
    .any(|k| view.routing_ui.field_errors.contains_key(k));
    let adv_open = view.routing_ui.cb_advanced_open || has_cb_error;

    let ent_cb = cx.entity().clone();
    let cb_seg = tab_bar_segmented("route-cb-preset")
        .selected_index(cb_idx)
        .child(tab_item(s.page_routing_cb_relaxed()))
        .child(tab_item(s.page_routing_cb_standard()))
        .child(tab_item(s.page_routing_cb_sensitive()))
        .child(tab_item(s.page_routing_custom()))
        .on_click(move |idx, _, cx| {
            ent_cb.update(cx, |this, cx| {
                let preset = match *idx {
                    0 => Some(CB_RELAXED),
                    1 => Some(CB_STANDARD),
                    2 => Some(CB_SENSITIVE),
                    _ => None,
                };
                if let Some((thresh, win, open, max)) = preset {
                    for k in [
                        "gateway.circuit_failure_threshold",
                        "gateway.circuit_window_s",
                        "gateway.circuit_open_s",
                        "gateway.circuit_open_max_s",
                    ] {
                        this.routing_ui.field_errors.remove(k);
                    }
                    this.patch_section(
                        CoreSection::Ai,
                        serde_json::json!({
                            "gateway": {
                                "circuit_failure_threshold": thresh,
                                "circuit_window_s": win,
                                "circuit_open_s": open,
                                "circuit_open_max_s": max,
                            }
                        }),
                        cx,
                    );
                } else {
                    this.routing_ui.cb_advanced_open = true;
                    cx.notify();
                }
            });
        });

    let cb_summary_bar = h_row()
        .w_full()
        .justify_between()
        .gap(px(12.0))
        .py(px(9.0))
        .child(
            div()
                .font_family(mono_font_family(cx))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(s.page_routing_cb_summary(
                    gw.circuit_failure_threshold,
                    gw.circuit_window_s,
                    gw.circuit_open_s,
                    gw.circuit_open_max_s,
                ))),
        )
        .child(
            btn_ghost(
                "route-cb-toggle-adv",
                if adv_open {
                    s.page_routing_cb_advanced_hide()
                } else {
                    s.page_routing_cb_advanced_toggle()
                },
            )
            .icon(icon_xs(if adv_open {
                UiIcon::ChevronDown
            } else {
                UiIcon::ChevronRight
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.routing_ui.cb_advanced_open = !this.routing_ui.cb_advanced_open;
                cx.notify();
            })),
        );

    let mut circuit_rows = v_col()
        .w_full()
        .child(setting_row(
            s.page_routing_cb_sensitivity(),
            None,
            Some(SharedString::from(s.page_routing_cb_sensitivity_desc())),
            cb_seg,
            cx,
        ))
        .child(cb_summary_bar);

    if adv_open {
        circuit_rows = circuit_rows
            .child(setting_row_with_error(
                s.page_routing_failure_threshold(),
                None,
                Some(SharedString::from(
                    s.page_routing_consecutive_failures_inside_the_window(),
                )),
                number_field(
                    &view.inputs.gw_cb_threshold,
                    Some(s.page_advanced_x()),
                    128.0,
                    cx,
                ),
                field_err("gateway.circuit_failure_threshold"),
                cx,
            ))
            .child(setting_row_with_error(
                s.page_routing_failure_counting_window(),
                None,
                Some(SharedString::from(
                    s.page_routing_rolling_window_in_which_consecutive(),
                )),
                number_field(&view.inputs.gw_cb_window_s, Some("s"), 128.0, cx),
                field_err("gateway.circuit_window_s"),
                cx,
            ))
            .child(setting_row_with_error(
                s.page_routing_initial_open_cooldown(),
                None,
                Some(SharedString::from(
                    s.page_routing_cooldown_before_a_half_open(),
                )),
                number_field(&view.inputs.gw_cb_open_s, Some("s"), 128.0, cx),
                field_err("gateway.circuit_open_s"),
                cx,
            ))
            .child(setting_row_with_error(
                s.page_routing_max_backoff_cooldown(),
                None,
                Some(SharedString::from(
                    s.page_routing_upper_cap_for_exponential_circuit(),
                )),
                number_field(&view.inputs.gw_cb_open_max_s, Some("s"), 128.0, cx),
                field_err("gateway.circuit_open_max_s"),
                cx,
            ));
    }

    let circuit_sec = settings_section(
        s.page_routing_circuit_breaker(),
        Some(
            btn_ghost("route-reset-cb", s.page_defaults_reset())
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_keys(
                        CoreSection::Ai,
                        Some(
                            [
                                "gateway.circuit_failure_threshold",
                                "gateway.circuit_window_s",
                                "gateway.circuit_open_s",
                                "gateway.circuit_open_max_s",
                            ]
                            .map(str::to_owned)
                            .to_vec(),
                        ),
                        cx,
                    );
                }))
                .into_any_element(),
        ),
        circuit_rows,
        cx,
    );

    v_col()
        .w_full()
        .gap(px(20.0))
        .child(retry_sec)
        .child(circuit_sec)
}
