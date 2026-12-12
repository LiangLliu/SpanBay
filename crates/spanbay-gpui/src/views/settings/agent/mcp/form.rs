//! Shared Form | JSON configuration editor and New MCP Server page.

use gpui_kit::{
    Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div, px,
    relative,
};
use spanbay_desktop::state::{McpEditMode, McpTransportKind};

use crate::ui::{
    Anchor, BtnSize, ButtonSizeExt as _, CodeEditorSurface, Disableable as _, UiIcon, btn_ghost,
    btn_icon, btn_primary, btn_secondary, form_input, form_input_readonly, form_select_trigger,
    h_row, icon_xs, mcp_back_btn, mcp_disclosure_btn, menu_option, mono_font_family, palette,
    popover_full_trigger, segmented_toggle, to_hsla, v_col,
};

use super::{KvInputRow, McpSettingsView};

/// Compact muted back-to-list link (`"← 返回列表"` / `"← Back to list"`).
pub(super) fn render_back_button(
    id: &'static str,
    cx: &mut Context<McpSettingsView>,
) -> impl gpui_kit::IntoElement {
    let s = crate::ui::tr(cx).settings();
    mcp_back_btn(id, format!("← {}", s.mcp_back_to_list()), cx)
        .on_click(cx.listener(|this, _, _, cx| this.go_list(cx)))
}

pub(super) fn render_new_page(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();

    let header = h_row()
        .w_full()
        .items_start()
        .justify_between()
        .gap(px(16.0))
        .child(
            v_col()
                .min_w_0()
                .gap(px(4.0))
                .child(h_row().child(render_back_button("mcp-new-back", cx)))
                .child(
                    div()
                        .text_size(px(22.0))
                        .line_height(relative(1.25))
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_color(to_hsla(p.ink))
                        .child(s.mcp_title_new()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(relative(1.5))
                        .text_color(to_hsla(p.muted))
                        .child(s.mcp_sub_new()),
                ),
        )
        .child(
            h_row()
                .flex_shrink_0()
                .gap(px(10.0))
                .pt(px(2.0))
                .child(render_mode_toggle(view, cx)),
        );

    v_col().w_full().gap(px(20.0)).child(header).child(
        McpSettingsView::surface_card(cx)
            .px(px(24.0))
            .py(px(22.0))
            .child(render_config_editor(view, window, cx)),
    )
}

pub(super) fn render_mode_toggle(
    view: &McpSettingsView,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let s = crate::ui::tr(cx).settings();
    let ent = cx.entity().clone();
    let active = usize::from(view.edit_mode == McpEditMode::Json);
    segmented_toggle(
        "mcp-edit-mode-seg",
        &[s.mcp_tab_form(), s.mcp_tab_json()],
        active,
        move |idx, window, cx| {
            let next = if idx == 1 {
                McpEditMode::Json
            } else {
                McpEditMode::Form
            };
            ent.update(cx, |this, cx| this.switch_edit_mode(next, window, cx));
        },
        cx,
    )
}

pub(super) fn render_config_editor(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    match view.edit_mode {
        McpEditMode::Form => render_form_body(view, window, cx),
        McpEditMode::Json => render_json_body(view, window, cx),
    }
}

fn render_form_body(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let (live_valid, live_err) = view.live_form_validation(cx);
    let can_save = !view.saving && live_valid;

    let mut form = v_col().w_full().gap(px(18.0));

    // 1. Name (max-width 340px)
    form = form.child(div().w_full().max_w(px(340.0)).child(field_block(
        s.mcp_fld_name(),
        form_input(&view.name_input, false, window, cx).into_any_element(),
        None,
        view.field_errors.get("name").map(String::as_str),
        cx,
    )));

    // 2. Type (max-width 280px, stacked vertically)
    let sse_hint = (view.transport == McpTransportKind::Sse).then(|| s.mcp_hint_sse());
    form = form.child(field_block(
        s.mcp_fld_type(),
        div()
            .w_full()
            .max_w(px(280.0))
            .child(render_type_picker(view.transport, cx))
            .into_any_element(),
        sse_hint,
        None,
        cx,
    ));

    // 3. Timeout (max-width 160px, mono, stacked vertically)
    form = form.child(field_block(
        s.mcp_fld_timeout(),
        div()
            .w_full()
            .max_w(px(160.0))
            .child(form_input(&view.timeout_input, true, window, cx))
            .into_any_element(),
        Some(s.mcp_hint_timeout()),
        None,
        cx,
    ));

    match view.transport {
        McpTransportKind::Stdio => {
            let cmd_hint = (!view.auto_split_notice).then(|| s.mcp_hint_cmd_paste());
            let mut cmd_block = field_block(
                s.mcp_fld_command(),
                form_input(&view.command_input, true, window, cx).into_any_element(),
                cmd_hint,
                view.field_errors.get("command").map(String::as_str),
                cx,
            );
            if view.auto_split_notice {
                cmd_block = cmd_block.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.45))
                        .text_color(to_hsla(p.ok))
                        .child(format!("✓ {}", s.mcp_auto_split_ok())),
                );
            }
            form = form.child(cmd_block);

            form = form.child(field_block(
                s.mcp_fld_args(),
                form_input(&view.args_input, true, window, cx).into_any_element(),
                None,
                None,
                cx,
            ));

            form = form.child(render_env_disclosure(view, window, cx));
        }
        McpTransportKind::Http | McpTransportKind::Sse => {
            form = form.child(field_block(
                s.mcp_fld_url(),
                form_input(&view.url_input, true, window, cx).into_any_element(),
                None,
                view.field_errors.get("url").map(String::as_str),
                cx,
            ));
            form = form.child(render_headers_disclosure(view, window, cx));
        }
    }

    let inline_err = live_err.or_else(|| view.field_errors.get("headers").cloned());
    if let Some(err) = inline_err {
        form = form.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.bad))
                .child(err),
        );
    }

    form.child(render_form_footer("mcp-form", can_save, cx))
}

fn render_json_body(
    view: &McpSettingsView,
    _window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let mut block = v_col()
        .w_full()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .child(s.mcp_fld_full_json()),
        )
        .child(
            CodeEditorSurface::new(&view.json_input)
                .framed(true)
                .h_px(260.0),
        )
        .child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.muted))
                .child(s.mcp_hint_full_json()),
        );

    if let Some(err) = &view.json_error {
        block = block.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.bad))
                .child(err.clone()),
        );
    } else if let Some((count, names)) = &view.json_preview {
        block = block.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.ok))
                .child(format!("✓ {}", s.mcp_json_detected(*count, names.clone()))),
        );
    }

    let can_save = !view.saving
        && view.json_error.is_none()
        && !view.json_input.read(cx).value().trim().is_empty();

    v_col()
        .w_full()
        .gap(px(18.0))
        .child(block)
        .child(render_form_footer("mcp-json", can_save, cx))
}

fn render_form_footer(
    id_prefix: &'static str,
    can_save: bool,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let c = crate::ui::tr(cx).common();
    h_row()
        .w_full()
        .justify_end()
        .gap(px(10.0))
        .pt(px(6.0))
        .child(
            btn_ghost(
                SharedString::from(format!("{id_prefix}-cancel")),
                c.cancel(),
            )
            .sized(BtnSize::Md)
            .on_click(cx.listener(|this, _, _, cx| this.go_list(cx))),
        )
        .child(
            btn_primary(SharedString::from(format!("{id_prefix}-save")), c.save())
                .sized(BtnSize::Md)
                .disabled(!can_save)
                .on_click(cx.listener(|this, _, window, cx| this.submit_save(window, cx))),
        )
}

fn render_type_picker(
    current: McpTransportKind,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::AnyElement {
    let ent = cx.entity().clone();
    let label = transport_label(current, cx);
    let trigger = form_select_trigger("mcp-type-btn", label, cx);
    popover_full_trigger("mcp-type-pop")
        .anchor(Anchor::TopLeft)
        .trigger(trigger)
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let choices = [
                McpTransportKind::Stdio,
                McpTransportKind::Http,
                McpTransportKind::Sse,
            ];
            let mut col = v_col().w(px(280.0)).gap(px(2.0));
            for (idx, kind) in choices.into_iter().enumerate() {
                let sel = kind == current;
                let ent_c = ent.clone();
                let pop_h = pop_cx.entity().clone();
                col = col.child(
                    menu_option(
                        SharedString::from(format!("mcp-type-opt-{idx}")),
                        sel,
                        pop_cx,
                        move |_, window, cx| {
                            ent_c.update(cx, |this, cx| this.set_transport(kind, window, cx));
                            pop_h.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .child(transport_label(kind, pop_cx)),
                    )
                    .children(sel.then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            col
        })
        .into_any_element()
}

fn transport_label(kind: McpTransportKind, cx: &gpui_kit::App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match kind {
        McpTransportKind::Stdio => s.mcp_type_stdio(),
        McpTransportKind::Http => s.mcp_type_http(),
        McpTransportKind::Sse => s.mcp_type_sse(),
    }
}

fn disclosure_trigger(
    id: &'static str,
    open: bool,
    label: &'static str,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static,
    cx: &gpui_kit::App,
) -> impl gpui_kit::IntoElement {
    mcp_disclosure_btn(id, open, label, cx).on_click(on_click)
}

fn render_env_disclosure(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();

    let mut sec = v_col()
        .w_full()
        .gap(px(10.0))
        .pt(px(2.0))
        .child(h_row().child(disclosure_trigger(
            "mcp-env-disclosure",
            view.env_open,
            s.mcp_opt_env(),
            cx.listener(|this, _, window, cx| this.toggle_env_open(window, cx)),
            cx,
        )));

    if !view.env_open {
        return sec;
    }

    let mut stack = v_col().w_full().gap(px(8.0));
    for row in &view.env_rows {
        stack = stack.child(render_kv_row("env", true, row, window, cx));
    }

    let body = v_col()
        .w_full()
        .gap(px(10.0))
        .pl(px(2.0))
        .child(stack)
        .child(
            h_row().child(
                btn_secondary("mcp-env-add", s.mcp_btn_add_env())
                    .sized(BtnSize::Sm)
                    .on_click(cx.listener(|this, _, window, cx| this.add_env_row(window, cx))),
            ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.muted))
                .child(s.mcp_env_vault_note()),
        );

    sec = sec.child(body);
    sec
}

fn render_headers_disclosure(
    view: &McpSettingsView,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();

    let mut sec = v_col()
        .w_full()
        .gap(px(10.0))
        .pt(px(2.0))
        .child(h_row().child(disclosure_trigger(
            "mcp-hdrs-disclosure",
            view.headers_open,
            s.mcp_opt_headers(),
            cx.listener(|this, _, _, cx| this.toggle_headers_open(cx)),
            cx,
        )));

    if !view.headers_open {
        return sec;
    }

    let content: gpui_kit::AnyElement = if view.has_masked_header_rows() {
        let mut stack = v_col().w_full().gap(px(8.0));
        for row in &view.header_rows {
            stack = stack.child(render_kv_row("hdr", false, row, window, cx));
        }
        stack.into_any_element()
    } else {
        CodeEditorSurface::new(&view.headers_json_input)
            .framed(true)
            .h_px(120.0)
            .into_any_element()
    };

    sec = sec.child(
        v_col()
            .w_full()
            .gap(px(10.0))
            .pl(px(2.0))
            .child(content)
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(to_hsla(p.muted))
                    .child(s.mcp_headers_vault_note()),
            ),
    );
    sec
}

fn render_kv_row(
    prefix: &'static str,
    is_env: bool,
    row: &KvInputRow,
    window: &Window,
    cx: &mut Context<McpSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let row_id = row.id;

    let val_cell: gpui_kit::AnyElement = if let Some(mask) = &row.saved_mask {
        h_row()
            .w_full()
            .h(px(30.0))
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .bg(to_hsla(p.sunken))
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.sunken)))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_family(mono_font_family(cx))
                    .text_color(to_hsla(p.ink_2))
                    .truncate()
                    .child(s.mcp_saved_mask(mask.clone())),
            )
            .child(
                btn_ghost(
                    SharedString::from(format!("mcp-{prefix}-replace-{row_id}")),
                    s.mcp_btn_replace(),
                )
                .sized(BtnSize::Md)
                .h(px(20.0))
                .px(px(6.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.replace_kv_secret(is_env, row_id, window, cx);
                })),
            )
            .into_any_element()
    } else {
        form_input(&row.val_input, true, window, cx).into_any_element()
    };

    // Matches `.mcp-kv-line` (`grid-template-columns: minmax(140px, 0.7fr) minmax(0, 1.3fr) auto`):
    // key & value sit inside a `flex_1` track where key is 35% (`0.7 / (0.7 + 1.3)`) of the
    // non-button width.
    h_row()
        .w_full()
        .gap(px(8.0))
        .child(
            h_row()
                .flex_1()
                .min_w_0()
                .gap(px(8.0))
                .child(
                    div()
                        .w(relative(0.35))
                        .min_w(px(140.0))
                        .flex_shrink_0()
                        .child(if !is_env || row.saved_mask.is_some() {
                            form_input_readonly(&row.key_input, true, window, cx)
                        } else {
                            form_input(&row.key_input, true, window, cx)
                        }),
                )
                .child(div().flex_1().min_w_0().child(val_cell)),
        )
        .child(
            btn_icon(
                SharedString::from(format!("mcp-{prefix}-del-{row_id}")),
                UiIcon::Close,
            )
            .tooltip(crate::ui::tr(cx).common().delete())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.remove_kv_row(is_env, row_id, window, cx);
            })),
        )
}

fn field_block(
    label: &'static str,
    control: gpui_kit::AnyElement,
    hint: Option<&'static str>,
    error: Option<&str>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let p = palette(cx);
    let lbl = div()
        .text_size(px(12.5))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(to_hsla(p.ink))
        .child(label);
    let mut block = v_col().w_full().gap(px(6.0)).child(lbl).child(control);
    if let Some(err) = error {
        block = block.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.bad))
                .child(err.to_owned()),
        );
    } else if let Some(h) = hint {
        block = block.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(to_hsla(p.muted))
                .child(h),
        );
    }
    block
}
