//! Resource modal dialogs for `EnvironmentsView`: Add Cookie, Add TLS Certificate, Delete TLS Certificate.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use spanbay_desktop::core::model::models::TlsCertificateKind;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::services::{FileFilter, FilePickerSpec};

use crate::ui::{
    DialogFocus, Tone, alert_banner, btn_danger, btn_primary, btn_secondary, h_row, modal_dialog,
    prompt_pick_file_in, segmented_toggle, setting_row, text_input, toggle_switch,
    toned_modal_dialog, v_col,
};

use super::state::{EnvModal, EnvironmentsView};

pub fn render_add_cookie_modal(
    view: &EnvironmentsView,
    secure: bool,
    http_only: bool,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let body = v_col()
        .w_full()
        .gap(px(8.0))
        .child(setting_row(
            Tr(view.lang).environments().modals_resources_domain(),
            None,
            None,
            div().w(px(280.0)).child(text_input(&view.ck_domain_input)),
            cx,
        ))
        .child(setting_row(
            Tr(view.lang).environments().modals_resources_name(),
            None,
            None,
            div().w(px(280.0)).child(text_input(&view.ck_name_input)),
            cx,
        ))
        .child(setting_row(
            Tr(view.lang).environments().modals_resources_value(),
            None,
            None,
            div().w(px(280.0)).child(text_input(&view.ck_value_input)),
            cx,
        ))
        .child(setting_row(
            Tr(view.lang).environments().modals_resources_path(),
            None,
            None,
            div().w(px(280.0)).child(text_input(&view.ck_path_input)),
            cx,
        ))
        .child(setting_row(
            "Secure",
            None,
            None,
            toggle_switch("ck-m-sec", secure).on_click(cx.listener(move |this, _, _, cx| {
                this.active_modal = Some(EnvModal::AddCookie {
                    secure: !secure,
                    http_only,
                });
                cx.notify();
            })),
            cx,
        ))
        .child(setting_row(
            "HttpOnly",
            None,
            None,
            toggle_switch("ck-m-http", http_only).on_click(cx.listener(move |this, _, _, cx| {
                this.active_modal = Some(EnvModal::AddCookie {
                    secure,
                    http_only: !http_only,
                });
                cx.notify();
            })),
            cx,
        ))
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("ck-m-cancel", Tr(view.lang).common().cancel()).on_click(cx.listener(
                |this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                },
            )),
        )
        .child(
            btn_primary(
                "ck-m-save",
                Tr(view.lang).environments().modals_resources_add(),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.add_cookie_from_modal(secure, http_only, window, cx);
            })),
        )
        .into_any_element();
    modal_dialog(
        "env-add-cookie-modal",
        Tr(view.lang).environments().modals_resources_add_cookie(),
        480.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

pub fn render_add_cert_modal(
    view: &EnvironmentsView,
    kind: TlsCertificateKind,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let is_client = kind == TlsCertificateKind::Client;
    let cert_labels = [
        Tr(view.lang).environments().modals_resources_client_mtls(),
        Tr(view.lang).environments().modals_resources_custom_ca(),
    ];
    let ent_ck = cx.entity().clone();
    let body = v_col()
        .w_full()
        .gap(px(8.0))
        .child(segmented_toggle(
            "cert-k",
            &cert_labels,
            usize::from(!is_client),
            move |idx, _, cx| {
                let next_kind = if idx == 1 {
                    TlsCertificateKind::Ca
                } else {
                    TlsCertificateKind::Client
                };
                ent_ck.update(cx, |this, cx| {
                    this.active_modal = Some(EnvModal::AddCert { kind: next_kind });
                    cx.notify();
                });
            },
            cx,
        ))
        .child(setting_row(
            Tr(view.lang).environments().modals_resources_host_pattern(),
            None,
            Some(SharedString::from(
                Tr(view.lang)
                    .environments()
                    .modals_resources_e_g_api_example_com(),
            )),
            div().w(px(260.0)).child(text_input(&view.cert_host_input)),
            cx,
        ))
        .child(setting_row(
            Tr(view.lang)
                .environments()
                .modals_resources_certificate_file(),
            None,
            None,
            h_row()
                .gap(px(6.0))
                .child(div().w(px(220.0)).child(text_input(&view.cert_path_input)))
                .child(
                    btn_secondary(
                        "cert-pick-c",
                        Tr(view.lang).environments().modals_resources_browse(),
                    )
                    .on_click(cx.listener(|_, _, window, cx| {
                        let spec = FilePickerSpec {
                            title: None,
                            filters: vec![FileFilter {
                                name: "Certificates".to_owned(),
                                extensions: vec![
                                    "pem".into(),
                                    "crt".into(),
                                    "cer".into(),
                                    "p12".into(),
                                    "pfx".into(),
                                ],
                            }],
                            starting_dir: None,
                        };
                        prompt_pick_file_in(window, cx, spec, |this, path, window, cx| {
                            this.cert_path_input.update(cx, |s, cx| {
                                s.set_value(path.display().to_string(), window, cx);
                            });
                            cx.notify();
                        });
                    })),
                ),
            cx,
        ))
        .children(is_client.then(|| {
            setting_row(
                Tr(view.lang)
                    .environments()
                    .modals_resources_private_key_file(),
                None,
                None,
                h_row()
                    .gap(px(6.0))
                    .child(div().w(px(220.0)).child(text_input(&view.cert_key_input)))
                    .child(
                        btn_secondary(
                            "cert-pick-k",
                            Tr(view.lang).environments().modals_resources_browse(),
                        )
                        .on_click(cx.listener(|_, _, window, cx| {
                            let spec = FilePickerSpec {
                                title: None,
                                filters: vec![FileFilter {
                                    name: "Private Keys".to_owned(),
                                    extensions: vec!["key".into(), "pem".into()],
                                }],
                                starting_dir: None,
                            };
                            prompt_pick_file_in(window, cx, spec, |this, path, window, cx| {
                                this.cert_key_input.update(cx, |s, cx| {
                                    s.set_value(path.display().to_string(), window, cx);
                                });
                                cx.notify();
                            });
                        })),
                    ),
                cx,
            )
        }))
        .children(is_client.then(|| {
            setting_row(
                Tr(view.lang)
                    .environments()
                    .modals_resources_key_passphrase_optional(),
                None,
                Some(SharedString::from(
                    Tr(view.lang)
                        .environments()
                        .modals_resources_stored_in_owner_only_0600(),
                )),
                div().w(px(260.0)).child(text_input(&view.cert_pass_input)),
                cx,
            )
        }))
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("cert-m-cancel", Tr(view.lang).common().cancel()).on_click(cx.listener(
                |this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                },
            )),
        )
        .child(
            btn_primary(
                "cert-m-save",
                Tr(view.lang)
                    .environments()
                    .modals_resources_save_certificate(),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.add_certificate(kind, window, cx);
            })),
        )
        .into_any_element();
    modal_dialog(
        "env-add-cert-modal",
        Tr(view.lang)
            .environments()
            .modals_resources_add_tls_certificate(),
        560.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

pub fn render_delete_cert_modal(
    view: &EnvironmentsView,
    id: String,
    label: String,
    window: &Window,
    cx: &mut Context<EnvironmentsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let body = v_col()
        .gap(px(8.0))
        .child(alert_banner(
            Tone::Warning,
            Tr(view.lang)
                .environments()
                .modals_resources_delete_tls_certificate_and_its(label),
            None,
            cx,
        ))
        .into_any_element();
    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("cert-del-cancel", Tr(view.lang).common().cancel()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }),
            ),
        )
        .child(
            btn_danger("cert-del-confirm", Tr(view.lang).common().delete()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.delete_certificate(id.clone(), cx);
                },
            )),
        )
        .into_any_element();
    toned_modal_dialog(
        "env-del-cert-modal",
        Tr(view.lang)
            .environments()
            .modals_resources_delete_tls_certificate(),
        Some(Tone::Danger),
        DialogFocus::Cancel,
        440.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}
