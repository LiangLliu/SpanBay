//! Reusable, extensible [`CodeEditorSurface`] component wrapping `gpui-kit`'s `Editor`.
//!
//! Single visual and behavioural contract for every interactive code editor and read-only code /
//! payload / response viewer across SpanBay:
//! - Automatic live synchronization with global [`CodeEditorConfig`] (zero boilerplate per view)
//! - Transient `config_override(...)` support for 120fps Settings live preview while dragging sliders
//! - Built-in IME-Escape guard, palette-synced [`GutterStyle`], `line_height`, `font_family`,
//!   and `font_size`
//! - Optional unified micro-header bar ([`CodeSurfaceHeader`]) and IDE-style status footer

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Editor, EditorState, GutterStyle};
use gpui_kit::{
    AnyElement, App, DefiniteLength, ElementId, Entity, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Styled as _, Window, div, px, relative,
};
use spanbay_desktop::core::model::settings::IndentStyle;

use crate::ui::icons::{UiIcon, icon_xs};
use crate::ui::primitives::{Tone, badge, btn_ghost, h_row, ime_escape_guarded, v_col};
use crate::ui::theme::{palette, to_hsla, ui_px};

use super::config::{CodeEditorConfig, code_prefs_snapshot};
use super::language::CodeLanguage;

/// Optional unified micro-header rendered above a [`CodeEditorSurface`].
#[derive(Default)]
pub struct CodeSurfaceHeader {
    pub title: Option<SharedString>,
    pub language_badge: Option<SharedString>,
    pub extra_left: Vec<AnyElement>,
    pub extra_right: Vec<AnyElement>,
    pub copy_id: Option<SharedString>,
    pub copy_text: Option<String>,
}

impl CodeSurfaceHeader {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    #[must_use]
    pub fn language_badge(mut self, label: impl Into<SharedString>) -> Self {
        self.language_badge = Some(label.into());
        self
    }

    #[must_use]
    pub fn left_item(mut self, el: impl IntoElement) -> Self {
        self.extra_left.push(el.into_any_element());
        self
    }

    #[must_use]
    pub fn right_item(mut self, el: impl IntoElement) -> Self {
        self.extra_right.push(el.into_any_element());
        self
    }

    #[must_use]
    pub fn copy_action(mut self, id: impl Into<SharedString>, text: impl Into<String>) -> Self {
        self.copy_id = Some(id.into());
        self.copy_text = Some(text.into());
        self
    }
}

#[derive(Clone, PartialEq, Eq)]
struct SyncMarker {
    generation: u64,
    override_cfg: Option<CodeEditorConfig>,
    wrap_override: Option<bool>,
    line_numbers_override: Option<bool>,
}

/// Encapsulated SpanBay code editor & read-only code viewer surface.
///
/// Use [`fn@crate::ui::code_editor`] for the compact fill-parent shorthand, or build with
/// `.framed(true)`, `.header(...)`, `.status_bar(true)`, `.readonly(true)`,
/// `.config_override(...)`, and `.soft_wrap_override(...)`.
#[derive(IntoElement)]
pub struct CodeEditorSurface {
    state: Entity<EditorState>,
    language: Option<CodeLanguage>,
    readonly: bool,
    disabled: bool,
    framed: bool,
    bordered: bool,
    appearance: bool,
    height: DefiniteLength,
    header: Option<CodeSurfaceHeader>,
    status_bar: bool,
    config_override: Option<CodeEditorConfig>,
    soft_wrap_override: Option<bool>,
    line_numbers_override: Option<bool>,
    aria_label: Option<SharedString>,
}

impl CodeEditorSurface {
    #[must_use]
    pub fn new(state: &Entity<EditorState>) -> Self {
        Self {
            state: state.clone(),
            language: None,
            readonly: false,
            disabled: false,
            framed: false,
            bordered: true,
            appearance: true,
            height: relative(1.0),
            header: None,
            status_bar: false,
            config_override: None,
            soft_wrap_override: None,
            line_numbers_override: None,
            aria_label: None,
        }
    }

    /// Annotates the active [`CodeLanguage`] (shown in the optional status bar).
    #[must_use]
    pub fn language(mut self, lang: CodeLanguage) -> Self {
        self.language = Some(lang);
        self
    }

    /// Rejects text edits while preserving selection, copy, and Cmd/Ctrl+F search.
    #[must_use]
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.readonly = readonly;
        self
    }

    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Wraps the editor in SpanBay's unified bordered rounded surface container.
    #[must_use]
    pub fn framed(mut self, framed: bool) -> Self {
        self.framed = framed;
        self
    }

    #[must_use]
    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    #[must_use]
    pub fn appearance(mut self, appearance: bool) -> Self {
        self.appearance = appearance;
        self
    }

    /// Sets an explicit editor viewport height in logical pixels.
    #[must_use]
    pub fn h_px(mut self, height_px: f32) -> Self {
        self.height = px(height_px).into();
        self
    }

    /// Sets an explicit GPUI definite height (default `relative(1.0)`).
    #[must_use]
    pub fn h(mut self, height: impl Into<DefiniteLength>) -> Self {
        self.height = height.into();
        self
    }

    /// Attaches a unified micro-header bar and automatically enables the outer surface frame.
    #[must_use]
    pub fn header(mut self, header: CodeSurfaceHeader) -> Self {
        self.header = Some(header);
        self.framed = true;
        self
    }

    /// Shows a compact IDE-style status footer (cursor `Ln/Col`, indent mode, wrap, language).
    #[must_use]
    pub fn status_bar(mut self, show: bool) -> Self {
        self.status_bar = show;
        if show {
            self.framed = true;
        }
        self
    }

    /// Overrides global [`CodeEditorConfig`] for transient live previewing (e.g. while dragging
    /// sliders in `Settings › Code & Editor`).
    #[must_use]
    pub fn config_override(mut self, cfg: CodeEditorConfig) -> Self {
        self.config_override = Some(cfg);
        self
    }

    /// Overrides global `soft_wrap` for per-viewer Wrap toggles (`PayloadViewer`, Response pane).
    #[must_use]
    pub fn soft_wrap_override(mut self, wrap: Option<bool>) -> Self {
        self.soft_wrap_override = wrap;
        self
    }

    /// Overrides global `line_numbers` for compact embedded surfaces.
    #[must_use]
    pub fn line_numbers_override(mut self, show: Option<bool>) -> Self {
        self.line_numbers_override = show;
        self
    }

    #[must_use]
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }
}

impl RenderOnce for CodeEditorSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette(cx);
        let (global_cfg, generation) = code_prefs_snapshot(cx);
        let effective_cfg = self.config_override.clone().unwrap_or(global_cfg);

        // Auto-sync `EditorState` whenever global settings or transient overrides change.
        let desired = SyncMarker {
            generation,
            override_cfg: self.config_override.clone(),
            wrap_override: self.soft_wrap_override,
            line_numbers_override: self.line_numbers_override,
        };
        let sync_id = ElementId::from(("code-surface-sync", self.state.entity_id().as_u64()));
        let marker = window.use_keyed_state(sync_id, cx, |_, _| None::<SyncMarker>);
        let needs_sync = marker.read(cx).as_ref() != Some(&desired);
        if needs_sync {
            let cfg_ref = &effective_cfg;
            let wrap_ov = self.soft_wrap_override;
            let ln_ov = self.line_numbers_override;
            self.state.update(cx, |ed, cx| {
                cfg_ref.apply_to_state(ed, wrap_ov, ln_ov, window, cx);
            });
            marker.update(cx, |slot, _| {
                *slot = Some(desired);
            });
        }

        let gutter_font_px = (f32::from(effective_cfg.font_size_px) - 1.0).max(9.0);
        let gutter = GutterStyle::default()
            .with_line_number_color(to_hsla(p.faint))
            .with_active_line_number_color(to_hsla(p.ink_2))
            .with_line_number_font_family(effective_cfg.font_family.clone())
            .with_line_number_font_size(px(gutter_font_px));

        let inner_bordered = if self.framed { false } else { self.bordered };
        let mut editor = Editor::new(&self.state)
            .small()
            .h(self.height)
            .bordered(inner_bordered)
            .appearance(self.appearance)
            .disabled(self.disabled)
            .readonly(self.readonly)
            .gutter_style(gutter)
            .font_family(effective_cfg.font_family.clone())
            .text_size(px(f32::from(effective_cfg.font_size_px)))
            .line_height(relative(effective_cfg.line_height_ratio()));

        if let Some(label) = self.aria_label {
            editor = editor.aria_label(label);
        }

        let mut guarded = ime_escape_guarded(&self.state, editor);
        if !self.framed && self.height == relative(1.0) {
            guarded = guarded.h_full();
        }

        if !self.framed {
            return guarded;
        }

        let mut frame = v_col()
            .w_full()
            .rounded(px(8.0))
            .bg(to_hsla(p.surface))
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.surface)))
            .overflow_hidden();

        if self.height == relative(1.0) {
            frame = frame.h_full().min_h_0();
        }

        if let Some(hdr) = self.header {
            let mut left = h_row().gap(px(6.0)).min_w_0().flex_wrap();
            if let Some(title) = hdr.title {
                left = left.child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(title),
                );
            }
            if let Some(lang_lbl) = hdr.language_badge {
                left = left.child(badge(lang_lbl, Tone::Accent, cx));
            }
            for el in hdr.extra_left {
                left = left.child(el);
            }

            let mut right = h_row().gap(px(6.0)).flex_shrink_0().flex_wrap();
            for el in hdr.extra_right {
                right = right.child(el);
            }
            if let (Some(copy_id), Some(copy_text)) = (hdr.copy_id, hdr.copy_text) {
                let copy_lbl = crate::ui::tr(cx).exchange().payload_copy();
                right = right.child(
                    btn_ghost(copy_id, copy_lbl)
                        .icon(icon_xs(UiIcon::Copy))
                        .on_click(move |_, _, cx| {
                            let msg = crate::ui::tr(cx).common().copied();
                            crate::ui::copy_with_feedback(&copy_text, msg, cx);
                        }),
                );
            }

            frame = frame.child(
                h_row()
                    .w_full()
                    .flex_shrink_0()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(to_hsla(p.pane))
                    .border_b_1()
                    .border_color(to_hsla(p.line.composite_over(p.pane)))
                    .child(left)
                    .child(right),
            );
        }

        let body_wrap = if self.height == relative(1.0) {
            v_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(to_hsla(p.surface))
                .child(guarded.h_full())
        } else {
            v_col()
                .w_full()
                .h(self.height)
                .bg(to_hsla(p.surface))
                .child(guarded)
        };
        frame = frame.child(body_wrap);

        if self.status_bar {
            let tr_set = crate::ui::tr(cx).settings();
            let pos = self.state.read(cx).cursor_position();
            let mode_lbl = if self.readonly {
                tr_set.editor_mode_readonly()
            } else {
                tr_set.editor_mode_edit()
            };
            let indent_lbl = match effective_cfg.indent_style {
                IndentStyle::Spaces => {
                    format!(
                        "{}: {}",
                        tr_set.editor_indent_spaces(),
                        effective_cfg.tab_size
                    )
                }
                IndentStyle::Tabs => {
                    format!(
                        "{}: {}",
                        tr_set.editor_indent_tabs(),
                        effective_cfg.tab_size
                    )
                }
            };
            let wrap_eff = self.soft_wrap_override.unwrap_or(effective_cfg.soft_wrap);
            let wrap_lbl = if wrap_eff {
                tr_set.editor_wrap_on()
            } else {
                tr_set.editor_wrap_off()
            };
            let lang_lbl = self.language.map_or_else(
                || self.state.read(cx).language_name(),
                |l| SharedString::from(l.label()),
            );

            let left_status = format!(
                "Ln {}, Col {} · {}",
                pos.line + 1,
                pos.character + 1,
                mode_lbl
            );
            let right_status = format!(
                "{} · {} · {} · {}",
                lang_lbl,
                indent_lbl,
                wrap_lbl,
                tr_set.editor_preview_status_formats(CodeLanguage::PREVIEW_ALL.len())
            );

            frame = frame.child(
                h_row()
                    .w_full()
                    .flex_shrink_0()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(4.0))
                    .bg(to_hsla(p.pane))
                    .border_t_1()
                    .border_color(to_hsla(p.line.composite_over(p.pane)))
                    .font_family(effective_cfg.font_family)
                    .text_size(ui_px(11.0))
                    .text_color(to_hsla(p.muted))
                    .child(div().truncate().child(SharedString::from(left_status)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(SharedString::from(right_status)),
                    ),
            );
        }

        frame
    }
}
