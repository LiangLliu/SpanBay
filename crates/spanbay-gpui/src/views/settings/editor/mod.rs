//! Settings › Code & Editor page (`SettingsSection::Editor`).
//!
//! Unified, extensible global configuration for every code & structured-payload surface across
//! SpanBay (Requests, Responses, Scripts, Mock, Flows, Environments, Diffs, Logs, MCP, and
//! Chat code blocks):
//! - **Pinned Top Unified Live Preview** ([`render_preview_dock`]): powered directly by SpanBay's
//!   encapsulated [`CodeEditorSurface`] component with 14 live Tree-sitter formats, editable vs
//!   read-only toggle, sample reset, real-time slider feedback, and IDE status footer.
//! - **5 Scrollable Configuration Bands** ([`render_editor_bands`]): Syntax Theme, Typography,
//!   Indentation & Formatting, Display & Reading, and Editing Behavior.

mod bands;

use gpui_kit::{App, Context, ParentElement as _, SharedString, Styled as _, Window, div, px};
use spanbay_desktop::core::model::settings::IndentStyle;

use crate::ui::{
    CodeEditorConfig, CodeEditorSurface, CodeLanguage, CodeSurfaceHeader, Tone, UiIcon, btn_ghost,
    icon_xs, inline_tag, palette, sample_for, segmented_toggle, select_dropdown_lazy, to_hsla,
    v_col,
};

use super::SettingsView;
use super::appearance::syntax_theme_name;

pub use bands::render_editor_bands;

impl SettingsView {
    /// Builds a live transient [`CodeEditorConfig`] reflecting active slider drag positions before
    /// mouse release so the unified [`CodeEditorSurface`] preview updates smoothly at 120fps.
    #[must_use]
    pub fn live_editor_preview_config(&self, cx: &App) -> CodeEditorConfig {
        let mut cfg =
            CodeEditorConfig::from_settings(&self.settings.editor, &self.settings.appearance, cx);
        cfg.font_size_px =
            (self.inputs.mono_font_slider.read(cx).value().end().round() as u8).clamp(10, 24);
        cfg.editor.line_height_percent = (self
            .inputs
            .line_height_slider
            .read(cx)
            .value()
            .end()
            .round() as u8)
            .clamp(120, 200);
        cfg.editor.tab_size =
            (self.inputs.tab_size_slider.read(cx).value().end().round() as u8).clamp(1, 8);
        cfg
    }

    /// Switches the unified live preview to `lang` and loads its fresh formatted specimen.
    pub fn set_editor_preview_language(
        &mut self,
        lang: CodeLanguage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor_preview_lang = lang;
        self.reset_editor_preview_sample(window, cx);
    }

    /// Reloads the current language's built-in preview specimen using the active indent unit.
    pub fn reset_editor_preview_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live_cfg = self.live_editor_preview_config(cx);
        let indent = live_cfg.indent_unit();
        let hl = self.editor_preview_lang.highlighter_name();
        let text = sample_for(self.editor_preview_lang, &indent);
        self.editor_preview_last_indent = indent;
        self.editor_preview_user_edited = false;
        self.editor_preview.update(cx, |ed, cx| {
            ed.set_highlighter(hl, cx);
            ed.set_value(text, window, cx);
        });
        cx.notify();
    }
}

/// Renders the pinned unified live preview dock powered by [`CodeEditorSurface`].
pub fn render_preview_dock(
    view: &mut SettingsView,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let tr_set = crate::ui::tr(cx).settings();
    let live_cfg = view.live_editor_preview_config(cx);
    let indent_unit = live_cfg.indent_unit();

    // Auto-reindent the preview specimen when the user drags `tab_size` or toggles Spaces/Tabs
    // (unless they typed custom scratch code in the preview box).
    if !view.editor_preview_user_edited && view.editor_preview_last_indent != indent_unit {
        let text = sample_for(view.editor_preview_lang, &indent_unit);
        view.editor_preview_last_indent = indent_unit;
        view.editor_preview
            .update(cx, |ed, cx| ed.set_value(text, window, cx));
    }

    let active_st = view.theme_prefs.syntax_theme;
    let theme_badge = SharedString::from(format!(
        "{} · {}",
        syntax_theme_name(active_st, cx),
        active_st.variant_pair(p.is_dark)
    ));
    let indent_tag = match live_cfg.editor.indent_style {
        IndentStyle::Spaces => {
            format!(
                "{} {}",
                live_cfg.editor.tab_size,
                tr_set.appearance_spaces()
            )
        }
        IndentStyle::Tabs => format!("Tab ({})", live_cfg.editor.tab_size),
    };
    let meta_summary = SharedString::from(format!(
        "{} · {} px · {:.2}× · {}",
        live_cfg.font_family,
        live_cfg.font_size_px,
        live_cfg.line_height_ratio(),
        indent_tag
    ));

    let quick_labels: [&'static str; 6] = [
        CodeLanguage::PREVIEW_QUICK[0].short_label(),
        CodeLanguage::PREVIEW_QUICK[1].short_label(),
        CodeLanguage::PREVIEW_QUICK[2].short_label(),
        CodeLanguage::PREVIEW_QUICK[3].short_label(),
        CodeLanguage::PREVIEW_QUICK[4].short_label(),
        CodeLanguage::PREVIEW_QUICK[5].short_label(),
    ];
    let quick_idx = CodeLanguage::PREVIEW_QUICK
        .iter()
        .position(|&l| l == view.editor_preview_lang)
        .unwrap_or(usize::MAX);
    let ent_quick = cx.entity().clone();
    let quick_seg = segmented_toggle(
        "ed-prev-quick-seg",
        &quick_labels,
        quick_idx,
        move |idx, window, cx| {
            if let Some(&lang) = CodeLanguage::PREVIEW_QUICK.get(idx) {
                ent_quick.update(cx, |this, cx| {
                    this.set_editor_preview_language(lang, window, cx);
                });
            }
        },
        cx,
    );

    let is_extra_lang = quick_idx == usize::MAX;
    let all_btn_lbl = if is_extra_lang {
        SharedString::from(view.editor_preview_lang.label())
    } else {
        SharedString::from(tr_set.editor_more_formats(CodeLanguage::PREVIEW_ALL.len()))
    };
    let ent_all = cx.entity().clone();
    let all_picker = select_dropdown_lazy(
        "ed-prev-all-fmt",
        all_btn_lbl,
        is_extra_lang,
        156.0,
        |_| {
            CodeLanguage::PREVIEW_ALL
                .iter()
                .map(|&lang| (SharedString::from(lang.label()), lang))
                .collect()
        },
        view.editor_preview_lang,
        move |lang, window, cx| {
            ent_all.update(cx, |this, cx| {
                this.set_editor_preview_language(lang, window, cx);
            });
        },
        cx,
    );

    let ent_mode = cx.entity().clone();
    let mode_seg = segmented_toggle(
        "ed-prev-mode-seg",
        &[tr_set.editor_mode_edit(), tr_set.editor_mode_readonly()],
        usize::from(view.editor_preview_readonly),
        move |idx, _, cx| {
            ent_mode.update(cx, |this, cx| {
                this.editor_preview_readonly = idx == 1;
                cx.notify();
            });
        },
        cx,
    );

    let reset_btn = btn_ghost("ed-prev-reset", tr_set.editor_preview_reset())
        .icon(icon_xs(UiIcon::RotateCcw))
        .on_click(cx.listener(|this, _, window, cx| {
            this.reset_editor_preview_sample(window, cx);
        }));

    let header = CodeSurfaceHeader::new()
        .title(tr_set.editor_preview_title())
        .left_item(inline_tag(theme_badge, Tone::Accent, cx))
        .left_item(
            div()
                .text_size(px(11.0))
                .font_family(live_cfg.font_family.clone())
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(meta_summary),
        )
        .right_item(quick_seg)
        .right_item(all_picker)
        .right_item(mode_seg)
        .right_item(reset_btn);

    v_col().w_full().child(
        CodeEditorSurface::new(&view.editor_preview)
            .language(view.editor_preview_lang)
            .readonly(view.editor_preview_readonly)
            .h_px(178.0)
            .header(header)
            .status_bar(true)
            .config_override(live_cfg),
    )
}
