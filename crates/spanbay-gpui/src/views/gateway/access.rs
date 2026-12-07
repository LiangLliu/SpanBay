//! Gateway Access Control tab matching `docs/design/prototype/js/data-subtabs.js`:
//! inset-grouped `settings_section` + `setting_row` boundary card (port, autostart, token auth,
//! LAN bind, extra allowed Hosts) and runtime Host / circuit controls card.

use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::settings::limits::{
    CAPTURE_MAX_BYTES, CAPTURE_MAX_DAYS, CaptureMode, LOG_MAX_DAYS, LOG_MAX_ROWS,
};
use spanbay_desktop::state::SettingsSection;

use super::{GatewayHandoff, GatewayView};
use crate::ui::{
    Disableable as _, Tone, alert_banner, badge, btn_danger, btn_ghost, btn_secondary, h_row,
    number_field, palette, setting_row, settings_section, tab_bar_segmented, tab_item, text_input,
    to_hsla, toggle_switch, v_col,
};
use crate::views::settings::state_inputs::format_bytes;

pub fn render_access_tab(view: &GatewayView, cx: &mut Context<GatewayView>) -> gpui_kit::Div {
    let p = palette(cx);
    let gw = &view.gateway_settings;
    let pr = crate::ui::tr(cx).providers();
    let cm = crate::ui::tr(cx).common();

    let desc = |s: &'static str| Some(SharedString::from(s));
    let mode_badge = badge(
        if gw.serve_lan {
            pr.prov_gateway_access_lan_mode()
        } else {
            pr.prov_gateway_access_loopback_only()
        },
        if gw.serve_lan {
            Tone::Warning
        } else {
            Tone::Success
        },
        cx,
    )
    .into_any_element();

    let lan_confirm = view.confirm_lan_open.then(|| {
        let cands = view
            .overview
            .as_ref()
            .map(|o| {
                o.hosts
                    .lan_candidates
                    .iter()
                    .map(|a| a.host.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "0.0.0.0".to_owned());
        div().py(px(8.0)).child(alert_banner(
            Tone::Warning,
            pr.prov_gateway_access_expose_gateway_over_plaintext_http(cands),
            Some(
                h_row()
                    .gap(px(6.0))
                    .child(
                        btn_ghost("gw-lan-cancel", cm.cancel()).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.confirm_lan_open = false;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        btn_danger("gw-lan-confirm", pr.prov_gateway_access_enable_lan()).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.confirm_lan_open = false;
                                this.patch_gateway_setting(
                                    serde_json::json!({ "serve_lan": true }),
                                    true,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .into_any_element(),
            ),
            cx,
        ))
    });

    let boundary_rows = v_col()
        .w_full()
        .child(setting_row(
            pr.prov_gateway_access_listen_port(),
            Some(SharedString::from(format!(
                "{}:{}",
                if gw.serve_lan { "0.0.0.0" } else { "127.0.0.1" },
                gw.port
            ))),
            desc(pr.prov_gwa_desc_port()),
            h_row()
                .gap(px(6.0))
                .child(number_field(&view.gw_port_input, None, 108.0, cx))
                .child(
                    btn_secondary("gw-save-port", pr.prov_gateway_access_save_restart()).on_click(
                        cx.listener(|this, _, _, cx| {
                            let raw = this.gw_port_input.read(cx).value().trim().to_owned();
                            match raw.parse::<u16>() {
                                Ok(port) if port >= 1024 => {
                                    this.patch_gateway_setting(
                                        serde_json::json!({ "port": port }),
                                        true,
                                        cx,
                                    );
                                }
                                _ => {
                                    this.status_msg = Some((
                                        Tone::Danger,
                                        crate::ui::tr(cx)
                                            .providers()
                                            .prov_gateway_access_enter_a_port_between_1024()
                                            .into(),
                                    ));
                                    cx.notify();
                                }
                            }
                        }),
                    ),
                )
                .child(
                    btn_ghost("gw-rewrite-addrs", pr.prov_gateway_access_rewrite_urls()).on_click(
                        cx.listener(|this, _, _, cx| this.rewrite_all_client_addresses(cx)),
                    ),
                ),
            cx,
        ))
        .child(setting_row(
            pr.prov_gateway_access_require_client_token(),
            None,
            desc(pr.prov_gwa_desc_require_token()),
            toggle_switch("gw-opt-req-token", gw.require_token).on_click(cx.listener(
                |this, _, _, cx| {
                    let next = !this.gateway_settings.require_token;
                    this.patch_gateway_setting(
                        serde_json::json!({ "require_token": next }),
                        true,
                        cx,
                    );
                },
            )),
            cx,
        ))
        .child(setting_row(
            pr.prov_gateway_access_serve_on_local_network_lan(),
            None,
            desc(pr.prov_gwa_desc_serve_lan()),
            toggle_switch("gw-opt-lan", gw.serve_lan).on_click(cx.listener(|this, _, _, cx| {
                if !this.gateway_settings.serve_lan {
                    this.confirm_lan_open = true;
                    cx.notify();
                } else {
                    this.confirm_lan_open = false;
                    this.patch_gateway_setting(serde_json::json!({ "serve_lan": false }), true, cx);
                }
            })),
            cx,
        ))
        .children(lan_confirm)
        .child(setting_row(
            pr.prov_gateway_access_extra_allowed_host_names(),
            None,
            desc(pr.prov_gwa_desc_extra_hosts()),
            h_row()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(220.0))
                        .child(text_input(&view.gw_extra_hosts_input)),
                )
                .child(
                    btn_secondary("gw-save-hosts", cm.save()).on_click(cx.listener(
                        |this, _, _, cx| {
                            let raw = this.gw_extra_hosts_input.read(cx).value().to_string();
                            let hosts: Vec<String> = raw
                                .split([',', '\n', ' '])
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .collect();
                            this.patch_gateway_setting(
                                serde_json::json!({ "extra_allowed_hosts": hosts }),
                                true,
                                cx,
                            );
                        },
                    )),
                ),
            cx,
        ))
        .child(setting_row(
            pr.prov_gateway_access_start_on_app_launch(),
            None,
            desc(pr.prov_gwa_desc_autostart()),
            toggle_switch("gw-opt-autostart", gw.enabled_on_start).on_click(cx.listener(
                |this, _, _, cx| {
                    let next = !this.gateway_settings.enabled_on_start;
                    this.patch_gateway_setting(
                        serde_json::json!({ "enabled_on_start": next }),
                        false,
                        cx,
                    );
                },
            )),
            cx,
        ));

    let mut runtime_rows = v_col().w_full();
    if let Some(ov) = &view.overview {
        let lan_hosts: Vec<&str> = ov.hosts.lan.iter().map(|a| a.host.as_str()).collect();
        runtime_rows = runtime_rows
            .child(setting_row(
                pr.prov_gateway_access_loopback_always_accepted(),
                None,
                desc(pr.prov_gateway_access_anti_rebinding_guard_no_cors()),
                div()
                    .text_xs()
                    .text_color(to_hsla(p.ink_2))
                    .child(SharedString::from(ov.hosts.loopback.join(", "))),
                cx,
            ))
            .child(setting_row(
                pr.prov_gateway_access_lan_addresses(),
                None,
                None,
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(SharedString::from(if lan_hosts.is_empty() {
                        pr.prov_gateway_access_disabled().into()
                    } else {
                        lan_hosts.join(", ")
                    })),
                cx,
            ));
    }
    runtime_rows = runtime_rows.child(setting_row(
        pr.prov_gateway_access_reset_all_circuits(),
        None,
        desc(pr.prov_gateway_access_manually_clear_all_open_circuit()),
        h_row()
            .gap(px(6.0))
            .child(
                btn_ghost("gw-cb-thresholds", pr.prov_detail_side_circuit_thresholds()).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.pending_handoff
                            .set(Some(GatewayHandoff::OpenSettings(SettingsSection::Routing)));
                        cx.notify();
                    }),
                ),
            )
            .child(
                btn_danger(
                    "gw-reset-circuits",
                    pr.prov_gateway_access_reset_all_circuits(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.reset_all_circuits(cx))),
            ),
        cx,
    ));

    let s = crate::ui::tr(cx).settings();
    let cap_max_days = i64::from(CAPTURE_MAX_DAYS);
    let cap_max_mb = (CAPTURE_MAX_BYTES / (1024 * 1024)) as i64;
    let log_max_days = i64::from(LOG_MAX_DAYS);
    let log_max_rows = i64::from(LOG_MAX_ROWS);
    let (cap_count, cap_bytes) = view.captured_bodies;

    let cap_idx = match gw.capture_mode {
        CaptureMode::Off => 0,
        CaptureMode::ErrorsOnly => 1,
        CaptureMode::All => 2,
    };
    let ent_cap = cx.entity().clone();
    let capture_seg = tab_bar_segmented("gw-capture-mode")
        .selected_index(cap_idx)
        .child(tab_item(s.notify_off()))
        .child(tab_item(s.page_usage_errors_only()))
        .child(tab_item(s.page_usage_all_requests()))
        .on_click(move |idx, _, cx| {
            let mode = match *idx {
                1 => "errors_only",
                2 => "all",
                _ => "off",
            };
            ent_cap.update(cx, |this, cx| {
                this.patch_gateway_setting(serde_json::json!({ "capture_mode": mode }), false, cx);
            });
        });

    let clear_cap_ctrl = if view.confirm_clear_captures {
        h_row()
            .gap(px(6.0))
            .child(
                btn_ghost("gw-clear-cap-cancel", cm.cancel()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.confirm_clear_captures = false;
                        cx.notify();
                    },
                )),
            )
            .child(
                btn_danger("gw-clear-cap-confirm", s.modals_clear_bodies())
                    .disabled(view.clearing_captures)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_captured_bodies(cx))),
            )
            .into_any_element()
    } else {
        btn_secondary("gw-clear-captures", s.page_usage_clear_captures_btn())
            .disabled(cap_count == 0 || view.clearing_captures)
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_clear_captures = true;
                cx.notify();
            }))
            .into_any_element()
    };

    let mut capture_sec = v_col().w_full().gap(px(10.0)).child(settings_section(
        s.page_usage_payload_capture(),
        None,
        v_col()
            .w_full()
            .child(setting_row(
                s.page_usage_capture_mode(),
                None,
                Some(SharedString::from(s.page_usage_capture_mode_desc(
                    cap_max_days,
                    cap_max_mb,
                    log_max_days,
                    log_max_rows,
                ))),
                capture_seg,
                cx,
            ))
            .child(setting_row(
                s.page_usage_stored_captures(),
                None,
                Some(SharedString::from(s.page_usage_stored_captures_desc(
                    cap_count,
                    format_bytes(cap_bytes),
                    cap_max_days,
                    cap_max_mb,
                ))),
                clear_cap_ctrl,
                cx,
            )),
        cx,
    ));

    if gw.capture_mode == CaptureMode::All {
        capture_sec = capture_sec.child(alert_banner(
            Tone::Warning,
            s.page_usage_all_requests_stores_full_prompts(cap_max_days, cap_max_mb),
            None,
            cx,
        ));
    }

    v_col()
        .w_full()
        .gap(px(16.0))
        .child(settings_section(
            pr.prov_gateway_access_server_security_boundary(),
            Some(mode_badge),
            boundary_rows,
            cx,
        ))
        .child(capture_sec)
        .child(settings_section(
            pr.prov_gateway_access_accepted_host_names_runtime(),
            None,
            runtime_rows,
            cx,
        ))
}
