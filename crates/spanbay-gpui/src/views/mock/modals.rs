//! Modal dialogs for `MockView`: Import (SpanBay / Mockoon / OpenAPI), and Export options.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};

use spanbay_desktop::i18n::Tr;

use crate::ui::{
    Disableable as _, Tone, UiIcon, alert_banner, btn_primary, btn_secondary, code_editor,
    form_input, form_input_with_prefix, h_row, icon_xs, modal_dialog,
    modal_dialog_with_subtitle_tracked, segmented_toggle, setting_row, stacked_field,
    toggle_switch, v_col,
};

use super::actions::parse_mock_port;
use super::state::{MockImportFormat, MockModal, MockView};

pub fn render_modal(
    view: &MockView,
    window: &Window,
    cx: &mut Context<MockView>,
) -> Option<AnyElement> {
    let modal = view.active_modal.clone()?;
    let entity = cx.entity().clone();
    let on_close = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        entity.update(cx, |this, cx| {
            this.active_modal = None;
            cx.notify();
        });
    };

    let el = match modal {
        MockModal::ConfirmDelete {
            id,
            name,
            running,
            dirty,
        } => super::actions_server::render_confirm_delete(
            view, id, name, running, dirty, window, cx, on_close,
        ),
        MockModal::CreateServer => {
            let m = Tr(view.lang).mock();
            let name_ok = !view.new_srv_name_input.read(cx).value().trim().is_empty();
            let port_ok =
                parse_mock_port(view.new_srv_port_input.read(cx).value().as_ref()).is_some();
            let can_create = name_ok && port_ok;
            let port_err = (!port_ok).then(|| SharedString::from(m.modals_port_range_error()));
            let body = v_col()
                .w_full()
                .gap(px(14.0))
                .child(stacked_field(
                    m.modals_server_name(),
                    form_input(&view.new_srv_name_input, false, window, cx),
                    None,
                    None,
                    cx,
                ))
                .child(stacked_field(
                    m.modals_listen_port(),
                    form_input_with_prefix(
                        &view.new_srv_port_input,
                        "127.0.0.1 :",
                        true,
                        !port_ok,
                        window,
                        cx,
                    ),
                    None,
                    port_err,
                    cx,
                ))
                .into_any_element();
            let footer = h_row()
                .gap(px(8.0))
                .child(
                    btn_secondary("mock-new-cancel", Tr(view.lang).common().cancel()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    btn_primary("mock-new-confirm", m.modals_create_server())
                        .disabled(!can_create)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.create_server_from_modal(cx);
                        })),
                )
                .into_any_element();
            modal_dialog_with_subtitle_tracked(
                "mock-create-modal",
                m.mock_new_mock_server(),
                m.modals_starts_with_a_default_get(),
                440.0,
                body,
                footer,
                &view.modal_focus,
                window,
                cx,
                on_close,
            )
        }
        MockModal::Import { format } => {
            let fmt_idx = match format {
                MockImportFormat::SpanBayJson => 0,
                MockImportFormat::Mockoon => 1,
                MockImportFormat::OpenApi => 2,
            };
            let ent_fmt = cx.entity().clone();
            let fmt_row = h_row()
                .gap(px(8.0))
                .child(segmented_toggle(
                    "mock-imp-fmt-seg",
                    &["SpanBay JSON", "Mockoon JSON", "OpenAPI 3 / Swagger"],
                    fmt_idx,
                    move |idx, _, cx| {
                        let next = match idx {
                            1 => MockImportFormat::Mockoon,
                            2 => MockImportFormat::OpenApi,
                            _ => MockImportFormat::SpanBayJson,
                        };
                        ent_fmt.update(cx, |this, cx| {
                            this.active_modal = Some(MockModal::Import { format: next });
                            cx.notify();
                        });
                    },
                    cx,
                ))
                .child(div().flex_1())
                .child(
                    btn_secondary("mock-imp-file", Tr(view.lang).mock().modals_load_file())
                        .icon(icon_xs(UiIcon::Upload))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.load_import_from_file(window, cx);
                        })),
                );
            let body = v_col()
                .w_full()
                .gap(px(10.0))
                .child(fmt_row)
                .child(alert_banner(
                    Tone::Neutral,
                    Tr(view.lang)
                        .mock()
                        .modals_imported_servers_start_stopped_with(),
                    None,
                    cx,
                ))
                .child(
                    div()
                        .w_full()
                        .h(px(240.0))
                        .child(code_editor(&view.import_editor)),
                )
                .into_any_element();
            let footer = h_row()
                .gap(px(8.0))
                .child(
                    btn_secondary("mock-imp-cancel", Tr(view.lang).common().cancel()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    btn_primary("mock-imp-submit", Tr(view.lang).mock().modals_import()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.run_import(format, cx);
                        }),
                    ),
                )
                .into_any_element();
            modal_dialog(
                "mock-import-modal",
                Tr(view.lang).mock().modals_import_mock_server(),
                620.0,
                body,
                footer,
                window,
                cx,
                on_close,
            )
        }
        MockModal::ExportOptions {
            include_credentials,
        } => {
            let body = v_col()
                .w_full()
                .gap(px(10.0))
                .child(setting_row(
                    Tr(view.lang)
                        .mock()
                        .modals_include_literal_credential_headers(),
                    None,
                    Some(SharedString::from(
                        Tr(view.lang).mock().modals_when_off_sensitive_proxy_and(),
                    )),
                    toggle_switch("mock-exp-creds", include_credentials).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.active_modal = Some(MockModal::ExportOptions {
                                include_credentials: !include_credentials,
                            });
                            cx.notify();
                        },
                    )),
                    cx,
                ))
                .into_any_element();
            let footer = h_row()
                .gap(px(8.0))
                .child(
                    btn_secondary("mock-exp-cancel", Tr(view.lang).common().cancel()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    btn_primary("mock-exp-confirm", Tr(view.lang).mock().modals_save_as())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.export_selected(include_credentials, cx);
                        })),
                )
                .into_any_element();
            modal_dialog(
                "mock-export-modal",
                Tr(view.lang).mock().modals_export_mock_server(),
                460.0,
                body,
                footer,
                window,
                cx,
                on_close,
            )
        }
    };
    Some(el)
}
