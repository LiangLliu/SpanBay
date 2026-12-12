//! Centered confirmation modals for stdio launch approval and server deletion.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, IntoElement as _, ParentElement as _, Styled as _,
    Window, div, px, relative,
};
use spanbay_desktop::state::{McpModal, McpStdioConfirmInfo};

use super::McpSettingsView;
use crate::ui::{
    BtnSize, ButtonSizeExt as _, Tone, btn_danger, btn_ghost, btn_primary, h_row, mcp_modal_dialog,
    mono_font_family, palette, to_hsla, v_col,
};

pub(super) fn render_modal(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> Option<AnyElement> {
    let modal = view.modal.as_ref()?;
    let entity = cx.entity().clone();
    let on_close = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        entity.update(cx, |this, cx| {
            this.dismiss_modal_if_open(cx);
        });
    };

    match modal {
        McpModal::StdioConfirm(info) => Some(render_stdio_modal(info, window, cx, on_close)),
        McpModal::DeleteConfirm {
            server_id,
            server_name,
        } => Some(render_delete_modal(
            server_id.clone(),
            server_name.clone(),
            window,
            cx,
            on_close,
        )),
    }
}

fn render_stdio_modal(
    info: &McpStdioConfirmInfo,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let c = crate::ui::tr(cx).common();

    let cwd_text = info
        .cwd_display
        .clone()
        .unwrap_or_else(|| s.mcp_audit_cwd_default().to_owned());
    let env_text = if info.env_keys.is_empty() {
        s.mcp_audit_none().to_owned()
    } else {
        info.env_keys.join(", ")
    };

    let audit_box = v_col()
        .w_full()
        .gap(px(7.0))
        .text_size(px(12.0))
        .line_height(relative(1.45))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.sunken))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.sunken)))
        .child(audit_row(s.mcp_audit_argv(), &info.argv_display, cx))
        .child(audit_row(s.mcp_audit_cwd(), &cwd_text, cx))
        .child(audit_row(s.mcp_audit_env(), &env_text, cx));

    let body = v_col()
        .w_full()
        .gap(px(14.0))
        .child(
            div()
                .w_full()
                .text_size(px(12.0))
                .line_height(relative(1.55))
                .text_color(to_hsla(p.ink_2))
                .child(s.mcp_stdio_modal_desc()),
        )
        .child(audit_box)
        .into_any_element();

    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_ghost("mcp-stdio-cancel", c.cancel())
                .sized(BtnSize::Md)
                .on_click(on_close.clone()),
        )
        .child(
            btn_primary("mcp-stdio-allow", s.mcp_btn_allow_save())
                .sized(BtnSize::Md)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.confirm_pending_stdio_save(window, cx);
                })),
        )
        .into_any_element();

    mcp_modal_dialog(
        "mcp-stdio-confirm-modal",
        s.mcp_stdio_modal_title(),
        Tone::Warning,
        460.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

fn render_delete_modal(
    server_id: String,
    server_name: String,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let c = crate::ui::tr(cx).common();

    let body = div()
        .w_full()
        .text_size(px(12.0))
        .line_height(relative(1.55))
        .text_color(to_hsla(p.ink_2))
        .child(s.mcp_del_modal_desc(server_name))
        .into_any_element();

    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_ghost("mcp-del-cancel", c.cancel())
                .sized(BtnSize::Md)
                .on_click(on_close.clone()),
        )
        .child(
            btn_danger("mcp-del-confirm", s.mcp_btn_delete())
                .sized(BtnSize::Md)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm_delete(server_id.clone(), cx);
                })),
        )
        .into_any_element();

    mcp_modal_dialog(
        "mcp-delete-confirm-modal",
        s.mcp_del_modal_title(),
        Tone::Danger,
        430.0,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

fn audit_row(label: &'static str, value: &str, cx: &App) -> gpui_kit::Div {
    let p = palette(cx);
    h_row()
        .w_full()
        .items_baseline()
        .gap(px(8.0))
        .child(
            div()
                .w(px(74.0))
                .flex_shrink_0()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.muted))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .line_height(relative(1.45))
                .font_family(mono_font_family(cx))
                .text_color(to_hsla(p.ink))
                .child(value.to_owned()),
        )
}
