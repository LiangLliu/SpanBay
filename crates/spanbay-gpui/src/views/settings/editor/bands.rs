//! Scrollable 5-band configuration sections for `Settings › Code & Editor`:
//! 1. Code Syntax Highlighting (6 curated light/dark themes, local-only)
//! 2. Typography (verified monospace font family, font size, line height)
//! 3. Indentation & Formatting (Spaces vs Tabs, Tab width 1–8)
//! 4. Display & Reading (Word wrap, Line numbers, Indent guides, Folding, Active line, Whitespace)
//! 5. Editing Behavior (Auto-close brackets/quotes, Smart auto-indent, Scroll beyond last line)

use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::json;
use spanbay_desktop::core::model::settings::{IndentStyle, SettingsSection as CoreSection};
use spanbay_desktop::theme::SyntaxThemeId;

use crate::ui::{
    Tone, UiIcon, available_mono_fonts, cached_syntax_preview, h_row, icon_xs, inline_tag_mono,
    meta_pill, palette, segmented_toggle, select_dropdown_lazy, setting_row, settings_section,
    settings_section_padded, slider, system_mono_font, to_hsla, toggle_switch, v_col,
};

use super::super::SettingsView;
use super::super::appearance::{syntax_theme_name, syntax_theme_sub};

/// Renders all 5 scrollable configuration bands below the pinned preview dock.
pub fn render_editor_bands(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    v_col()
        .w_full()
        .gap(px(20.0))
        .child(render_syntax_theme_band(view, cx))
        .child(render_typography_band(view, cx))
        .child(render_indentation_band(view, cx))
        .child(render_display_band(view, cx))
        .child(render_editing_band(view, cx))
}

fn render_syntax_theme_band(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let p = palette(cx);
    let is_dark = p.is_dark;
    let tr_set = crate::ui::tr(cx).settings();
    let active_st = view.theme_prefs.syntax_theme;

    let mut grid = v_col().w_full().gap(px(8.0));
    for chunk in SyntaxThemeId::ALL.chunks(3) {
        let mut row = h_row().w_full().gap(px(8.0));
        for &st in chunk {
            let syn = cached_syntax_preview(st, cx);
            let selected = active_st == st;
            let border = if selected {
                to_hsla(p.accent)
            } else {
                to_hsla(p.line_strong.composite_over(p.pane))
            };
            let mut dots = h_row()
                .w_full()
                .gap(px(5.0))
                .px(px(7.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(to_hsla(p.sunken))
                .border_1()
                .border_color(to_hsla(p.line.composite_over(p.sunken)));
            for c in syn.swatch_dots() {
                dots = dots.child(div().flex_1().h(px(6.0)).rounded(px(3.0)).bg(to_hsla(c)));
            }

            row = row.child(
                div()
                    .id(SharedString::from(format!("app-syntax-{}", st.id())))
                    .flex_1()
                    .min_w(px(140.0))
                    .p(px(9.0))
                    .rounded(px(9.0))
                    .bg(to_hsla(if selected { p.accent_soft } else { p.pane }))
                    .border_2()
                    .border_color(border)
                    .cursor_pointer()
                    .hover(|s| s.border_color(to_hsla(p.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.choose_syntax_theme(st, cx);
                    }))
                    .child(
                        v_col()
                            .gap(px(6.0))
                            .child(
                                h_row()
                                    .justify_between()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(if selected {
                                                p.accent_ink
                                            } else {
                                                p.ink
                                            }))
                                            .truncate()
                                            .child(syntax_theme_name(st, cx)),
                                    )
                                    .child(if selected {
                                        div()
                                            .text_color(to_hsla(p.accent))
                                            .child(icon_xs(UiIcon::Check))
                                    } else {
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(to_hsla(p.faint))
                                            .child(st.variant_pair(is_dark))
                                    }),
                            )
                            .child(dots)
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(to_hsla(p.muted))
                                    .truncate()
                                    .child(syntax_theme_sub(st, cx)),
                            ),
                    ),
            );
        }
        grid = grid.child(row);
    }

    let body = v_col()
        .w_full()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(to_hsla(p.muted))
                .child(tr_set.appearance_syntax_desc()),
        )
        .child(grid);

    settings_section_padded(
        tr_set.appearance_sec_syntax(),
        Some(meta_pill(tr_set.page_defaults_local_only(), cx).into_any_element()),
        body,
        cx,
    )
}

fn slider_card(
    label: &'static str,
    desc: &'static str,
    tag: SharedString,
    control: gpui_kit::Div,
    cx: &App,
) -> gpui_kit::Div {
    let p = palette(cx);
    v_col()
        .flex_1()
        .min_w(px(240.0))
        .gap(px(6.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            h_row()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .child(label),
                )
                .child(inline_tag_mono(tag, Tone::Accent, cx)),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(to_hsla(p.muted))
                .child(desc),
        )
        .child(control)
}

fn render_typography_band(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let p = palette(cx);
    let tr_set = crate::ui::tr(cx).settings();
    let sys_mono = system_mono_font(cx);
    let sys_label = tr_set.editor_font_system_default(sys_mono.as_ref());
    let cur_font = view.settings.editor.font_family.clone();
    let cur_label = if cur_font.is_empty() {
        SharedString::from(sys_label.clone())
    } else {
        SharedString::from(cur_font.clone())
    };

    let cur_font_for_loader = cur_font.clone();
    let ent_font = cx.entity().clone();
    let font_picker = select_dropdown_lazy(
        "ed-font-family",
        cur_label,
        !cur_font.is_empty(),
        220.0,
        move |app| {
            let mut font_opts = vec![(SharedString::from(sys_label.clone()), String::new())];
            for name in available_mono_fonts(app) {
                font_opts.push((SharedString::from(name.clone()), name.clone()));
            }
            if !cur_font_for_loader.is_empty()
                && !font_opts.iter().any(|(_, v)| v == &cur_font_for_loader)
            {
                font_opts.push((
                    SharedString::from(cur_font_for_loader.clone()),
                    cur_font_for_loader.clone(),
                ));
            }
            font_opts
        },
        cur_font,
        move |next, _, cx| {
            ent_font.update(cx, |this, cx| {
                this.patch_section(CoreSection::Editor, json!({ "font_family": next }), cx);
            });
        },
        cx,
    );

    let mono_px = (view.inputs.mono_font_slider.read(cx).value().end().round() as u8).clamp(10, 24);
    let lh_pct = (view
        .inputs
        .line_height_slider
        .read(cx)
        .value()
        .end()
        .round() as u8)
        .clamp(120, 200);

    let sliders_row = h_row()
        .w_full()
        .items_stretch()
        .gap(px(10.0))
        .p(px(14.0))
        .border_t_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .child(slider_card(
            tr_set.appearance_monospace_font_size(),
            tr_set.appearance_used_for_request_editors_response(),
            SharedString::from(format!("{mono_px} px")),
            div().w_full().child(slider(&view.inputs.mono_font_slider)),
            cx,
        ))
        .child(slider_card(
            tr_set.editor_line_height(),
            tr_set.editor_line_height_desc(),
            SharedString::from(format!("{:.2}×", f32::from(lh_pct) / 100.0)),
            div()
                .w_full()
                .child(slider(&view.inputs.line_height_slider)),
            cx,
        ));

    settings_section(
        tr_set.editor_sec_typography(),
        None,
        v_col()
            .w_full()
            .child(setting_row(
                tr_set.editor_font_family(),
                None,
                Some(tr_set.editor_font_family_desc().into()),
                font_picker,
                cx,
            ))
            .child(sliders_row),
        cx,
    )
}

fn render_indentation_band(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let p = palette(cx);
    let tr_set = crate::ui::tr(cx).settings();
    let ed = &view.settings.editor;
    let style_idx = usize::from(ed.indent_style == IndentStyle::Tabs);
    let ent_style = cx.entity().clone();
    let style_seg = segmented_toggle(
        "ed-indent-style-seg",
        &[tr_set.editor_indent_spaces(), tr_set.editor_indent_tabs()],
        style_idx,
        move |idx, _, cx| {
            let val = if idx == 1 { "tabs" } else { "spaces" };
            ent_style.update(cx, |this, cx| {
                this.patch_section(CoreSection::Editor, json!({ "indent_style": val }), cx);
            });
        },
        cx,
    );

    let tab_val = (view.inputs.tab_size_slider.read(cx).value().end().round() as u8).clamp(1, 8);
    let tab_tag = match ed.indent_style {
        IndentStyle::Spaces => format!("{tab_val} {}", tr_set.appearance_spaces()),
        IndentStyle::Tabs => format!("Tab ({tab_val})"),
    };

    settings_section(
        tr_set.editor_sec_indentation(),
        None,
        v_col()
            .w_full()
            .child(setting_row(
                tr_set.editor_indent_style(),
                None,
                Some(tr_set.editor_indent_style_desc().into()),
                style_seg,
                cx,
            ))
            .child(
                div()
                    .w_full()
                    .p(px(14.0))
                    .border_t_1()
                    .border_color(to_hsla(p.line.composite_over(p.surface)))
                    .child(slider_card(
                        tr_set.appearance_tab_size(),
                        tr_set.appearance_tab_size_desc(),
                        SharedString::from(tab_tag),
                        div().w_full().child(slider(&view.inputs.tab_size_slider)),
                        cx,
                    )),
            ),
        cx,
    )
}

fn editor_bool_row(
    id: &'static str,
    label: &'static str,
    desc: &'static str,
    key: &'static str,
    checked: bool,
    cx: &mut Context<SettingsView>,
) -> gpui_kit::Div {
    let ent = cx.entity().clone();
    let sw = toggle_switch(id, checked).on_click(move |next, _, cx| {
        let on = *next;
        ent.update(cx, |this, cx| {
            this.patch_section(CoreSection::Editor, json!({ key: on }), cx);
        });
    });
    setting_row(label, None, Some(desc.into()), sw, cx)
}

fn render_display_band(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let tr_set = crate::ui::tr(cx).settings();
    let ed = &view.settings.editor;
    settings_section(
        tr_set.editor_sec_display(),
        Some(meta_pill(tr_set.editor_scope_display(), cx).into_any_element()),
        v_col()
            .w_full()
            .child(editor_bool_row(
                "ed-sw-soft-wrap",
                tr_set.editor_soft_wrap(),
                tr_set.editor_soft_wrap_desc(),
                "soft_wrap",
                ed.soft_wrap,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-line-numbers",
                tr_set.editor_line_numbers(),
                tr_set.editor_line_numbers_desc(),
                "line_numbers",
                ed.line_numbers,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-indent-guides",
                tr_set.editor_indent_guides(),
                tr_set.editor_indent_guides_desc(),
                "indent_guides",
                ed.indent_guides,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-code-folding",
                tr_set.editor_code_folding(),
                tr_set.editor_code_folding_desc(),
                "code_folding",
                ed.code_folding,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-active-line",
                tr_set.editor_highlight_active_line(),
                tr_set.editor_highlight_active_line_desc(),
                "highlight_active_line",
                ed.highlight_active_line,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-whitespace",
                tr_set.editor_show_whitespace(),
                tr_set.editor_show_whitespace_desc(),
                "show_whitespace",
                ed.show_whitespace,
                cx,
            )),
        cx,
    )
}

fn render_editing_band(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let tr_set = crate::ui::tr(cx).settings();
    let ed = &view.settings.editor;
    settings_section(
        tr_set.editor_sec_editing(),
        Some(meta_pill(tr_set.editor_scope_editing(), cx).into_any_element()),
        v_col()
            .w_full()
            .child(editor_bool_row(
                "ed-sw-auto-close",
                tr_set.editor_auto_close(),
                tr_set.editor_auto_close_desc(),
                "auto_close_brackets",
                ed.auto_close_brackets,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-smart-indent",
                tr_set.editor_smart_indent(),
                tr_set.editor_smart_indent_desc(),
                "smart_indent",
                ed.smart_indent,
                cx,
            ))
            .child(editor_bool_row(
                "ed-sw-scroll-beyond",
                tr_set.editor_scroll_beyond(),
                tr_set.editor_scroll_beyond_desc(),
                "scroll_beyond_last_line",
                ed.scroll_beyond_last_line,
                cx,
            )),
        cx,
    )
}
