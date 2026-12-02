//! Settings › Request Defaults page: HTTP transport defaults, editor/viewer preferences,
//! and response size / preview thresholds — all live-validated and resettable per section.

use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, px};
use spanbay_desktop::core::model::models::HttpVersionPreference;
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

use crate::ui::{
    Tone, UiIcon, alert_banner, btn_ghost, icon_xs, number_field, select_dropdown, setting_row,
    settings_section, toggle_switch, v_col,
};

use super::SettingsView;

pub fn render_requests(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let net = &view.settings.network;
    let s = crate::ui::tr(cx).settings();
    let auto_lbl = s.opt_network_http_version_auto();
    let http_label = match net.http_version {
        HttpVersionPreference::Auto => auto_lbl,
        HttpVersionPreference::Http10 => "HTTP/1.0",
        HttpVersionPreference::Http11 => "HTTP/1.1",
        HttpVersionPreference::Http2 => "HTTP/2",
    };
    let http_options = vec![
        (SharedString::from(auto_lbl), HttpVersionPreference::Auto),
        (
            SharedString::from("HTTP/1.0"),
            HttpVersionPreference::Http10,
        ),
        (
            SharedString::from("HTTP/1.1"),
            HttpVersionPreference::Http11,
        ),
        (SharedString::from("HTTP/2"), HttpVersionPreference::Http2),
    ];
    let ent_http = cx.entity().clone();

    let transport_rows = v_col()
        .w_full()
        .child(setting_row(
            s.page_requests_default_timeout(),
            None,
            Some(SharedString::from(
                s.page_requests_inherited_by_new_requests_1(),
            )),
            number_field(&view.inputs.req_timeout_ms, Some("ms"), 128.0, cx),
            cx,
        ))
        .child(setting_row(
            s.page_requests_transport_retries(),
            None,
            Some(SharedString::from(
                s.page_requests_automatic_retries_after_transport_level(),
            )),
            number_field(
                &view.inputs.req_retry_count,
                Some(s.page_advanced_x()),
                128.0,
                cx,
            ),
            cx,
        ))
        .child(setting_row(
            s.page_requests_preferred_http_version(),
            None,
            Some(SharedString::from(
                s.page_requests_auto_negotiates_via_alpn_by(),
            )),
            select_dropdown(
                "req-http-ver",
                http_label,
                false,
                160.0,
                http_options,
                net.http_version,
                move |ver, _, cx| {
                    let wire = match ver {
                        HttpVersionPreference::Auto => "Auto",
                        HttpVersionPreference::Http10 => "Http10",
                        HttpVersionPreference::Http11 => "Http11",
                        HttpVersionPreference::Http2 => "Http2",
                    };
                    ent_http.update(cx, |this, cx| {
                        this.patch_section(
                            CoreSection::Network,
                            serde_json::json!({ "http_version": wire }),
                            cx,
                        );
                    });
                },
                cx,
            ),
            cx,
        ))
        .child(setting_row(
            s.page_requests_follow_redirects(),
            None,
            Some(SharedString::from(
                s.page_requests_automatically_follow_http_3xx_location(),
            )),
            toggle_switch("req-follow-redir", net.follow_redirects).on_change(cx.listener(
                |this, checked: &bool, _, cx| {
                    this.patch_section(
                        CoreSection::Network,
                        serde_json::json!({ "follow_redirects": *checked }),
                        cx,
                    );
                },
            )),
            cx,
        ))
        .child(setting_row(
            s.page_requests_max_redirect_hops(),
            None,
            Some(SharedString::from(
                s.page_requests_maximum_redirect_hops_allowed_per(),
            )),
            number_field(
                &view.inputs.req_max_redirects,
                Some(s.page_advanced_x()),
                128.0,
                cx,
            ),
            cx,
        ))
        .child(setting_row(
            s.page_requests_verify_tls_certificates(),
            None,
            Some(SharedString::from(
                s.page_requests_keep_enabled_whenever_possible_for(),
            )),
            toggle_switch("req-verify-tls", net.verify_tls).on_change(cx.listener(
                |this, checked: &bool, _, cx| {
                    this.patch_section(
                        CoreSection::Network,
                        serde_json::json!({ "verify_tls": *checked }),
                        cx,
                    );
                },
            )),
            cx,
        ));

    let mut transport = v_col().w_full().gap(px(10.0)).child(settings_section(
        s.page_requests_http_request_defaults(),
        Some(
            btn_ghost("req-reset-net", s.page_defaults_reset())
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_keys(
                        CoreSection::Network,
                        Some(
                            [
                                "timeout_ms",
                                "retry_count",
                                "http_version",
                                "follow_redirects",
                                "max_redirects",
                                "verify_tls",
                            ]
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                        ),
                        cx,
                    );
                }))
                .into_any_element(),
        ),
        transport_rows,
        cx,
    ));

    if !net.verify_tls {
        transport = transport.child(alert_banner(
            Tone::Warning,
            s.page_requests_global_tls_verification_is_disabled(),
            None,
            cx,
        ));
    }

    let editor_sec = settings_section(
        s.page_requests_editor_syntax_highlighting(),
        Some(
            btn_ghost("req-reset-editor", s.page_defaults_reset())
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_section(CoreSection::Editor, cx);
                }))
                .into_any_element(),
        ),
        v_col().w_full().child(setting_row(
            s.page_requests_tab_size(),
            None,
            Some(SharedString::from(
                s.page_requests_number_of_spaces_inserted_by(),
            )),
            number_field(
                &view.inputs.ed_tab_size,
                Some(s.page_requests_spaces()),
                128.0,
                cx,
            ),
            cx,
        )),
        cx,
    );

    let response_sec = settings_section(
        s.page_requests_response_large_body_thresholds(),
        Some(
            btn_ghost("req-reset-resp", s.page_defaults_reset())
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_keys(
                        CoreSection::Data,
                        Some(
                            [
                                "response_body_cap_bytes",
                                "inline_threshold_bytes",
                                "preview_bytes",
                            ]
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                        ),
                        cx,
                    );
                }))
                .into_any_element(),
        ),
        v_col()
            .w_full()
            .child(setting_row(
                s.page_requests_response_body_cap(),
                None,
                Some(SharedString::from(
                    s.page_requests_maximum_bytes_buffered_for_a(),
                )),
                number_field(&view.inputs.resp_body_cap_mib, Some("MiB"), 128.0, cx),
                cx,
            ))
            .child(setting_row(
                s.page_requests_inline_body_threshold(),
                None,
                Some(SharedString::from(
                    s.page_requests_responses_up_to_this_size(),
                )),
                number_field(&view.inputs.resp_inline_kib, Some("KiB"), 128.0, cx),
                cx,
            ))
            .child(setting_row(
                s.page_requests_large_body_preview_size(),
                None,
                Some(SharedString::from(
                    s.page_requests_initial_preview_chunk_shown_for(),
                )),
                number_field(&view.inputs.resp_preview_kib, Some("KiB"), 128.0, cx),
                cx,
            )),
        cx,
    );

    v_col()
        .w_full()
        .gap(px(22.0))
        .child(transport)
        .child(editor_sec)
        .child(response_sec)
}
