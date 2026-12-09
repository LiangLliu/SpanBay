//! Semantic SpanBay UI primitives wrapping `gpui-kit`'s component library.
//!
//! `src/ui/` is the ONLY directory allowed to import `gpui_kit::component::*` (enforced by
//! `cargo xtask check-arch`). All feature views in `src/views/` import solely from `crate::ui::*`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::{
    Sizable as _, TitleBar,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{
        EditorState, Escape as InputEscape, Input, InputState, TabSize, Textarea, TextareaState,
    },
    switch::Switch,
    text::TextView,
};
use gpui_kit::{
    App, BoxShadow, ClickEvent, Div, ElementId, Entity, EntityInputHandler, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, div, px, relative,
    transparent_black,
};

use spanbay_desktop::core::model::HttpMethod;

use super::code_editor::{CodeEditorSurface, code_editor_config};
use super::icons::{UiIcon, icon, icon_px, icon_xs};
use super::theme::{mcp_focus_ring_color, mono_font_family, palette, to_hsla};
/// Semantic status tone for badges, pills, and banners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Returns `TitlebarOptions` placing macOS traffic lights vertically centered inside the unified
/// 38px top bar (`--bg-shell`).
#[must_use]
pub fn title_bar_options() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("SpanBay".into()),
        appears_transparent: true,
        traffic_light_position: Some(gpui_kit::point(px(14.0), px(13.0))),
    }
}

/// Unified 38px cross-platform application title bar seamless with the outer shell canvas.
///
/// Clears macOS traffic lights on the left (`78px`), renders native Windows/Linux window controls
/// automatically via `gpui-component`'s [`TitleBar`], and owns drag + double-click zoom cleanly.
#[must_use]
pub fn app_title_bar(cx: &App) -> TitleBar {
    let p = palette(cx);
    let bar = TitleBar::new()
        .h(px(38.0))
        .bg(to_hsla(p.canvas))
        .border_b_0();
    if cfg!(target_os = "macos") {
        bar.pl(px(78.0)).pr(px(10.0))
    } else {
        bar.pl(px(8.0)).pr(px(0.0))
    }
}

/// Wraps any [`EntityInputHandler`]-backed input widget (`Input`, `Textarea`, `Editor`) so
/// pressing `Escape` during an active OS IME composition unmarks the preedit text and stops
/// propagation instead of leaking `input::Escape` / `CloseOverlay` to outer modals or sheets.
#[must_use]
pub(super) fn ime_escape_guarded<S, E>(state: &Entity<S>, child: E) -> Div
where
    S: EntityInputHandler + 'static,
    E: IntoElement,
{
    let state_cap = state.clone();
    let consumed = Rc::new(Cell::new(false));
    let consumed_cap = Rc::clone(&consumed);
    let consumed_bub = Rc::clone(&consumed);
    div()
        .w_full()
        .capture_action(move |_: &InputEscape, window, cx| {
            let composing = state_cap.update(cx, |s, cx| s.marked_text_range(window, cx).is_some());
            consumed_cap.set(composing);
        })
        .on_action(move |_: &InputEscape, _window, cx| {
            if consumed_bub.replace(false) {
                // Stop propagation after `Input::escape` unmarked IME so outer overlays stay open.
                return;
            }
            cx.propagate();
        })
        .child(child)
}

/// Single-line text input widget guarded against IME Escape propagation.
#[must_use]
pub fn text_input(state: &Entity<InputState>) -> Div {
    ime_escape_guarded(state, Input::new(state).small())
}

/// Single-line monospace text input widget (`30px` height) matching `.input-box.mono`.
#[must_use]
pub fn text_input_mono(state: &Entity<InputState>, cx: &App) -> Div {
    let p = palette(cx);
    ime_escape_guarded(
        state,
        Input::new(state)
            .small()
            .h(px(30.0))
            .rounded(px(6.0))
            .bg(to_hsla(p.surface))
            .border_color(to_hsla(p.line_control.composite_over(p.surface)))
            .font_family(mono_font_family(cx)),
    )
}

/// Compact numeric input with an optional trailing muted unit rendered *inside* the same bordered
/// `30px` `.input-box` frame (matching `docs/design/prototype/js/data-settings.js` `num()`).
#[must_use]
pub fn number_input_box(
    state: &Entity<InputState>,
    unit: Option<&'static str>,
    width_px: f32,
    cx: &App,
) -> Div {
    number_input_box_disabled(state, unit, width_px, false, cx)
}

/// Compact numeric input with an optional disabled state (blocks focus/editing and dims cleanly).
#[must_use]
pub fn number_input_box_disabled(
    state: &Entity<InputState>,
    unit: Option<&'static str>,
    width_px: f32,
    disabled: bool,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let mut input = Input::new(state)
        .small()
        .disabled(disabled)
        .h(px(30.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.surface))
        .border_color(to_hsla(p.line_control.composite_over(p.surface)))
        .font_family(mono_font_family(cx));
    if let Some(u) = unit {
        input = input.suffix(
            div()
                .pl(px(4.0))
                .text_size(px(11.0))
                .text_color(to_hsla(p.muted))
                .flex_shrink_0()
                .child(u),
        );
    }
    let mut wrap = ime_escape_guarded(state, input).w(px(width_px));
    if disabled {
        wrap = wrap.opacity(0.55);
    }
    wrap
}

/// Single-line masked secret input widget with a built-in eye show/hide toggle.
#[must_use]
pub fn secret_input(state: &Entity<InputState>) -> Div {
    ime_escape_guarded(state, Input::new(state).small().mask_toggle())
}

/// Form-height (30px, matching `--control-h` / `.input-box`) single-line input (`12px` font size,
/// hover `--accent-line` border, and `3px --focus-ring` halo when focused).
#[must_use]
pub fn form_input(state: &Entity<InputState>, mono: bool, window: &Window, cx: &App) -> Div {
    form_input_inner(state, mono, false, window, cx)
}

/// Read-only form-height (30px) single-line input (keeps focus/selection/copy, rejects edits).
#[must_use]
pub fn form_input_readonly(
    state: &Entity<InputState>,
    mono: bool,
    window: &Window,
    cx: &App,
) -> Div {
    form_input_inner(state, mono, true, window, cx)
}

/// Form-height (`30px`) single-line input with a non-editable leading monospace prefix addon
/// (e.g. `"127.0.0.1 :"`) and optional invalid border/focus state.
#[must_use]
pub fn form_input_with_prefix(
    state: &Entity<InputState>,
    prefix: impl Into<SharedString>,
    mono: bool,
    invalid: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let border_col = if invalid {
        to_hsla(p.bad)
    } else if focused {
        to_hsla(p.accent_mark)
    } else {
        to_hsla(p.line_control.composite_over(p.surface))
    };
    let hover_border = if invalid {
        to_hsla(p.bad)
    } else {
        to_hsla(p.accent_line.composite_over(p.surface))
    };
    let mut input = Input::new(state)
        .bordered(false)
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .bg(to_hsla(p.surface))
        .text_size(px(12.0))
        .line_height(relative(1.45));
    if mono {
        input = input.font_family(mono_font_family(cx));
    }
    let prefix_el = h_row()
        .h_full()
        .pl(px(10.0))
        .pr(px(8.0))
        .border_r_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .font_family(mono_font_family(cx))
        .text_size(px(12.0))
        .text_color(to_hsla(p.muted))
        .flex_shrink_0()
        .child(prefix.into());
    let mut frame = h_row()
        .w_full()
        .h(px(30.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(border_col)
        .child(prefix_el)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(ime_escape_guarded(state, input)),
        );
    if focused {
        let ring = if invalid {
            to_hsla(p.bad_soft)
        } else {
            mcp_focus_ring_color(cx)
        };
        frame = frame.shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), ring)
                .blur_radius(px(0.0))
                .spread_radius(px(3.0)),
        ]);
    } else {
        frame = frame.hover(move |s| s.border_color(hover_border));
    }
    frame
}

fn form_input_inner(
    state: &Entity<InputState>,
    mono: bool,
    readonly: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let border_col = if focused {
        to_hsla(p.accent_mark)
    } else {
        to_hsla(p.line_control.composite_over(p.surface))
    };
    let hover_border = to_hsla(p.accent_line.composite_over(p.surface));
    let mut input = Input::new(state)
        .bordered(false)
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .bg(to_hsla(p.surface))
        .text_size(px(12.0))
        .line_height(relative(1.45))
        .readonly(readonly);
    if mono {
        input = input.font_family(mono_font_family(cx));
    }
    let mut frame = ime_escape_guarded(state, input)
        .h(px(30.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(border_col);
    if focused {
        let ring = mcp_focus_ring_color(cx);
        frame = frame.shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), ring)
                .blur_radius(px(0.0))
                .spread_radius(px(3.0)),
        ]);
    } else {
        frame = frame.hover(move |s| s.border_color(hover_border));
    }
    frame
}

/// Form-height (30px) surface-filled dropdown trigger matching `.mcp-select` (`12px` font size,
/// no hover background fill, `0 10px` padding).
#[must_use]
pub fn form_select_trigger(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let bg = to_hsla(p.surface);
    let border = to_hsla(p.line_control.composite_over(p.surface));
    let fg = to_hsla(p.ink);
    Button::new(id)
        .outline()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(bg)
                .foreground(fg)
                .hover(bg)
                .active(bg),
        )
        .w_full()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui_kit::FontWeight::NORMAL)
                        .text_color(fg)
                        .truncate()
                        .child(label.into()),
                )
                .child(
                    div()
                        .text_color(to_hsla(p.muted))
                        .child(icon_xs(UiIcon::ChevronDown)),
                ),
        )
}

/// IME-Escape-guarded wrapper around `gpui-component`'s [`Textarea`] supporting explicit or
/// parent-filling height.
///
/// Without an explicit height, `gpui-component`'s multi-line `Input` uses `h_auto()` and
/// sizes to `TextareaState::rows` (which defaults to 1 line).
#[derive(IntoElement)]
pub struct GuardedTextarea {
    state: Entity<TextareaState>,
    textarea: Textarea,
    fill_height: bool,
}

impl GuardedTextarea {
    /// Sets a fixed height on the textarea instead of sizing from `TextareaState::rows`.
    #[must_use]
    pub fn h(mut self, height: gpui_kit::Pixels) -> Self {
        self.textarea = self.textarea.h(height);
        self
    }

    /// Fills 100% of its bounded parent container's height (`h(relative(1.0))`).
    #[must_use]
    pub fn h_full(mut self) -> Self {
        self.textarea = self.textarea.h(gpui_kit::relative(1.0));
        self.fill_height = true;
        self
    }

    /// Renders editor text in the configured monospace font family (code / instructions boxes).
    #[must_use]
    pub fn mono(mut self, cx: &App) -> Self {
        self.textarea = self.textarea.font_family(mono_font_family(cx));
        self
    }
}

impl RenderOnce for GuardedTextarea {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut el = ime_escape_guarded(&self.state, self.textarea);
        if self.fill_height {
            el = el.h_full();
        }
        el
    }
}

/// Multi-line ordinary text area widget (chat composer, instructions, notes).
#[must_use]
pub fn multiline_input(state: &Entity<TextareaState>) -> GuardedTextarea {
    GuardedTextarea {
        state: state.clone(),
        textarea: Textarea::new(state),
        fill_height: false,
    }
}

/// Tree-sitter syntax-highlighted source code editor / viewer component ([`CodeEditorSurface`]).
///
/// Auto-syncs with all global `Settings › Code & Editor` preferences (font family, font size,
/// line height, Tab size, Spaces vs Tabs, soft wrap, line numbers, indent guides, code folding,
/// whitespace markers, auto-close brackets, smart indent, scroll beyond last line) and fills
/// 100% of its bounded parent container height by default.
#[must_use]
pub fn code_editor(state: &Entity<EditorState>) -> CodeEditorSurface {
    CodeEditorSurface::new(state)
}

/// Live-updates the Tab indentation width on a slice of mounted code editors.
pub fn sync_editors_tab_size(editors: &[&Entity<EditorState>], spaces: u8, cx: &mut App) {
    let tab = TabSize {
        tab_size: usize::from(spaces.clamp(1, 8)),
        hard_tabs: code_editor_config(cx).tab_config().hard_tabs,
    };
    for ed in editors {
        ed.update(cx, |e, cx| e.set_tab_size(tab, cx));
    }
}

/// Counts displayed lines from the Rope summary without materializing the editor text.
/// Cache this value at text-update boundaries when a render path needs an O(1) read.
#[must_use]
pub fn editor_line_count(editor: &Entity<EditorState>, cx: &App) -> usize {
    use gpui_kit::component::input::RopeExt as _;
    let rope = editor.read(cx).text();
    if rope.len() == 0 {
        0
    } else {
        rope.lines_len() - usize::from(rope.get_byte(rope.len() - 1) == Some(b'\n'))
    }
}
/// Validates a Markdown link URL against the core trust boundary (`http`, `https` with host, or
/// `mailto` without `attach*` parameters); returns the normalized URL or `None`.
#[must_use]
pub fn validate_markdown_link_url(url: &str) -> Option<String> {
    spanbay_desktop::core::app::open_external_validate(url).ok()
}

fn configure_markdown_security(view: TextView) -> TextView {
    super::code_editor::ensure_custom_grammars_registered();
    view.selectable(true)
        // Never load local `file:`, relative paths, `data:`, or remote images from Markdown.
        .image_source(|_| gpui_kit::ImageSource::Custom(std::sync::Arc::new(|_, _| None)))
        .link(|link, _| validate_markdown_link_url(&link.url).map(|url| link.clone().url(url)))
        .code_block_actions(|block, _window, cx| {
            let p = palette(cx);
            let copy_lbl = super::i18n::tr(cx).exchange().payload_copy();
            let raw = block.code().to_string();
            let lang = block
                .lang()
                .filter(|l| !l.trim().is_empty())
                .map(|l| SharedString::from(l.to_string()));
            h_row()
                .gap(px(6.0))
                .px(px(6.0))
                .py(px(2.0))
                .children(lang.map(|lbl| {
                    div()
                        .text_size(px(10.5))
                        .font_family(mono_font_family(cx))
                        .text_color(to_hsla(p.muted))
                        .child(lbl)
                }))
                .child(
                    btn_ghost("md-cb-copy", copy_lbl)
                        .icon(icon_xs(UiIcon::Copy))
                        .on_click(move |_, _, _| {
                            let _ = spanbay_desktop::services::clipboard::set_text(&raw);
                        }),
                )
        })
        .on_link_click(|url, _, _, cx| {
            let Some(valid) = validate_markdown_link_url(url.as_ref()) else {
                return;
            };
            if cx.has_global::<crate::bridge::CoreBridge>() {
                drop(crate::bridge::runtime(cx).run_state(move |_| {
                    let _ = spanbay_desktop::core::app::system_open_external_impl(&valid);
                }));
            } else {
                cx.background_executor()
                    .spawn(async move {
                        let _ = spanbay_desktop::core::app::system_open_external_impl(&valid);
                    })
                    .detach();
            }
        })
}

/// Selectable Markdown rich-text renderer with scheme-guarded links and blocked image loading.
#[must_use]
pub fn markdown_view(id: impl Into<ElementId>, source: impl Into<SharedString>) -> TextView {
    configure_markdown_security(TextView::markdown(id, source))
}

/// Streaming Markdown rich-text renderer with smooth token fade, text selection, and link/image guards.
#[must_use]
pub fn streaming_markdown_view(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
) -> TextView {
    configure_markdown_security(TextView::markdown(id, source)).stream_fade(true)
}

/// Primary accent CTA button.
#[must_use]
pub fn btn_primary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).primary().small().label(label)
}

/// Standard secondary button.
#[must_use]
pub fn btn_secondary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().label(label)
}

/// Subtle ghost button (toolbars, inline row actions).
#[must_use]
pub fn btn_ghost(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).ghost().small().label(label)
}

/// Destructive danger button.
#[must_use]
pub fn btn_danger(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).danger().small().label(label)
}

/// Red text link button for bottom-of-page destructive actions (`.mcp-danger-link`: `padding: 6px 10px`,
/// `6px` radius, `12px`, `fw: 500`, `--bad`).
#[must_use]
pub fn btn_danger_link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let fg = to_hsla(p.bad);
    let hover_bg = to_hsla(p.bad_soft);
    Button::new(id)
        .ghost()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(hover_bg),
        )
        .h_auto()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(fg)
                .child(label.into()),
        )
}

/// MCP 30px primary CTA button matching `.btn.btn-primary` (`30px` height, `padding: 0 11px`,
/// `6px` radius, `12px`, `fw: 600`).
#[must_use]
pub fn mcp_btn_primary(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .primary()
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(label.into()),
        )
}

/// MCP 26px compact primary button matching `.btn.btn-primary.btn-sm` (`26px` height,
/// `padding: 0 9px`, `6px` radius, `12px`, `fw: 600`).
#[must_use]
pub fn mcp_btn_primary_sm(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .primary()
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(label.into()),
        )
}

/// MCP 26px compact warning button matching `.btn.btn-warning.btn-sm` (`26px` height,
/// `padding: 0 9px`, `6px` radius, `12px`, `fw: 500`).
#[must_use]
pub fn mcp_btn_warning_sm(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .warning()
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(label.into()),
        )
}

/// MCP 30px danger button matching `.btn.btn-danger` (`30px` height, `padding: 0 11px`,
/// `6px` radius, `12px`, `fw: 500`).
#[must_use]
pub fn mcp_btn_danger(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .danger()
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(label.into()),
        )
}

/// MCP 30px ghost button matching `.btn.btn-ghost` (`30px` height, `padding: 0 11px`, `6px`
/// radius, `12px`, `fw: 500`, `--ink-2` -> `--ink-1` + `--bg-hover`).
#[must_use]
pub fn mcp_btn_ghost(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let p = palette(cx);
    let fg = to_hsla(p.ink_2);
    let hover_fg = to_hsla(p.ink);
    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let active_bg = to_hsla(p.press.composite_over(p.surface));
    let id_el: ElementId = id.into();
    let grp = SharedString::from(format!("{id_el:?}-grp"));
    let grp_ref = grp.clone();
    Button::new(id_el)
        .ghost()
        .group(grp)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(fg)
                .group_hover(grp_ref, move |s| s.text_color(hover_fg))
                .child(label.into()),
        )
}

/// MCP 26px surface secondary button matching `.btn.btn-sm` (`26px` height, `padding: 0 9px`,
/// `--bg-surface`, `1px solid --border-default`, `12px`, `fw: 500`).
#[must_use]
pub fn mcp_btn_surface_sm(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let bg = to_hsla(p.surface);
    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let active_bg = to_hsla(p.press.composite_over(p.surface));
    let border = to_hsla(p.line_strong.composite_over(p.surface));
    let fg = to_hsla(p.ink);
    Button::new(id)
        .outline()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(bg)
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(fg)
                .child(label.into()),
        )
}

/// MCP 26x26px icon-only ghost button matching `.btn-icon` (`--ink-3` -> `--ink-1` + `--bg-hover`,
/// `13px` `.icon-sm` SVG).
#[must_use]
pub fn mcp_btn_icon(id: impl Into<ElementId>, glyph: UiIcon, cx: &App) -> Button {
    let p = palette(cx);
    let fg = to_hsla(p.muted);
    let hover_fg = to_hsla(p.ink);
    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let active_bg = to_hsla(p.press.composite_over(p.surface));
    let id_el: ElementId = id.into();
    let grp = SharedString::from(format!("{id_el:?}-grp"));
    let grp_ref = grp.clone();
    Button::new(id_el)
        .ghost()
        .group(grp)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .size(px(26.0))
        .px(px(0.0))
        .py(px(0.0))
        .rounded(px(6.0))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg)
                .group_hover(grp_ref, move |s| s.text_color(hover_fg))
                .child(icon_px(glyph, 13.0)),
        )
}

/// MCP 26x26px text-glyph icon button matching `.btn-icon` (`"⋯"` or `"×"`, `--ink-3` -> `--ink-1`).
#[must_use]
pub fn mcp_btn_icon_text(id: impl Into<ElementId>, text_glyph: &'static str, cx: &App) -> Button {
    let p = palette(cx);
    let fg = to_hsla(p.muted);
    let hover_fg = to_hsla(p.ink);
    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let active_bg = to_hsla(p.press.composite_over(p.surface));
    let id_el: ElementId = id.into();
    let grp = SharedString::from(format!("{id_el:?}-grp"));
    let grp_ref = grp.clone();
    Button::new(id_el)
        .ghost()
        .group(grp)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .size(px(26.0))
        .px(px(0.0))
        .py(px(0.0))
        .rounded(px(6.0))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.0))
                .line_height(px(14.0))
                .text_color(fg)
                .group_hover(grp_ref, move |s| s.text_color(hover_fg))
                .child(text_glyph),
        )
}

/// MCP back-to-list text link button matching `.mcp-back-btn` (`12px`, `--ink-3` -> `--ink-1`,
/// `padding: 2px 6px 2px 2px`, `6px` radius).
#[must_use]
pub fn mcp_back_btn(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let p = palette(cx);
    let fg = to_hsla(p.muted);
    let hover_fg = to_hsla(p.ink);
    let hover_bg = to_hsla(p.hover.composite_over(p.pane));
    let active_bg = to_hsla(p.press.composite_over(p.pane));
    let id_el: ElementId = id.into();
    let grp = SharedString::from(format!("{id_el:?}-grp"));
    let grp_ref = grp.clone();
    Button::new(id_el)
        .ghost()
        .group(grp)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .h_auto()
        .pl(px(2.0))
        .pr(px(6.0))
        .py(px(2.0))
        .mb(px(4.0))
        .rounded(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(relative(1.45))
                .text_color(fg)
                .group_hover(grp_ref, move |s| s.text_color(hover_fg))
                .child(label.into()),
        )
}

/// MCP optional section disclosure trigger matching `.mcp-disclosure-btn` (`12.5px`, `fw: 500`,
/// `--ink-2` -> `--ink-1` on hover, inline `›`/`▾` with `6px` gap, `padding: 3px 6px 3px 2px`).
#[must_use]
pub fn mcp_disclosure_btn(id: &'static str, open: bool, label: &'static str, cx: &App) -> Button {
    let p = palette(cx);
    let fg = to_hsla(p.ink_2);
    let hover_fg = to_hsla(p.ink);
    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let active_bg = to_hsla(p.press.composite_over(p.surface));
    let grp = SharedString::from(format!("{id}-grp"));
    let grp_ref = grp.clone();
    Button::new(id)
        .ghost()
        .group(grp)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .aria_expanded(open)
        .w_auto()
        .h_auto()
        .pl(px(2.0))
        .pr(px(6.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .child(
            h_row()
                .gap(px(6.0))
                .text_size(px(12.5))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(fg)
                .group_hover(grp_ref, move |s| s.text_color(hover_fg))
                .child(if open { "▾" } else { "›" })
                .child(label),
        )
}

/// Compact icon-only ghost button.
#[must_use]
pub fn btn_icon(id: impl Into<ElementId>, glyph: UiIcon) -> Button {
    Button::new(id).ghost().small().icon(icon(glyph))
}

/// Native boolean switch control (unified `36x20px` sizing matching `.switch-ui`).
#[must_use]
pub fn toggle_switch(id: impl Into<ElementId>, checked: bool) -> Switch {
    Switch::new(id).checked(checked)
}

/// Medium boolean switch control (36x20px, matching `.switch-ui`).
#[must_use]
pub fn toggle_switch_md(id: impl Into<ElementId>, checked: bool) -> Switch {
    Switch::new(id).checked(checked)
}

/// Horizontal flex container with centered items.
#[must_use]
pub fn h_row() -> Div {
    div().flex().flex_row().items_center()
}

/// Vertical flex container.
#[must_use]
pub fn v_col() -> Div {
    div().flex().flex_col()
}

/// Elevated vertical flex card container styled from the active OKLCH palette.
#[must_use]
pub fn card(cx: &App) -> Div {
    let p = palette(cx);
    v_col()
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.surface)))
        .rounded(px(8.0))
}

/// Quiet structural group / section heading label (11px medium faint) clearly subordinate to
/// interactive 13px nav/list items beneath it across all 16 OKLCH palettes.
#[must_use]
pub fn section_heading(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .text_size(px(11.0))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(to_hsla(p.faint))
        .child(text.into())
}

fn tone_colors(tone: Tone, cx: &App) -> (Hsla, Hsla, Hsla) {
    let p = palette(cx);
    match tone {
        Tone::Neutral => (
            to_hsla(p.sunken),
            to_hsla(p.ink_2),
            to_hsla(p.line_strong.composite_over(p.sunken)),
        ),
        Tone::Accent => (
            to_hsla(p.accent_soft),
            to_hsla(p.accent_ink),
            to_hsla(p.accent_line.composite_over(p.accent_soft)),
        ),
        Tone::Success => (
            to_hsla(p.ok_soft),
            to_hsla(p.ok),
            to_hsla(p.ok_line.composite_over(p.ok_soft)),
        ),
        Tone::Warning => (
            to_hsla(p.warn_soft),
            to_hsla(p.warn),
            to_hsla(p.warn_line.composite_over(p.warn_soft)),
        ),
        Tone::Danger => (
            to_hsla(p.bad_soft),
            to_hsla(p.bad),
            to_hsla(p.bad_line.composite_over(p.bad_soft)),
        ),
    }
}
/// Semantic pill badge with OKLCH-paired soft background, border, and foreground.
#[must_use]
pub fn badge(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let (bg, fg, border) = tone_colors(tone, cx);
    div()
        .px(px(7.0))
        .rounded(px(999.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(fg)
        .child(text.into())
}

/// Compact rectangular semantic tag (`4px` radius, `21px` height) matching `.tag` / `.tag-*`.
#[must_use]
pub fn inline_tag(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let (bg, fg, border) = tone_colors(tone, cx);
    h_row()
        .h(px(21.0))
        .px(px(7.0))
        .rounded(px(4.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(11.0))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(fg)
        .child(text.into())
}

/// Monospace variant of [`inline_tag`] matching `.tag.mono` (e.g. `/skill`, status codes).
#[must_use]
pub fn inline_tag_mono(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    inline_tag(text, tone, cx).font_family(mono_font_family(cx))
}

/// Colour-coded HTTP method badge matching SpanBay's `--m-*` OKLCH tokens.
#[must_use]
pub fn method_badge(method: HttpMethod, cx: &App) -> Div {
    method_label(method.as_str(), super::menus::method_color(method, cx))
}

/// Badge for a method as received or configured (mock traffic, mock routes): a known method is
/// colour-coded like [`method_badge`]; a wildcard (`ANY`) or custom verb (`PROPFIND`) is muted.
#[must_use]
pub fn method_badge_raw(method: &str, cx: &App) -> Div {
    match method.parse::<HttpMethod>() {
        Ok(method) => method_badge(method, cx),
        Err(_) => method_label(
            method.trim().to_ascii_uppercase(),
            to_hsla(palette(cx).muted),
        ),
    }
}

fn method_label(text: impl Into<SharedString>, fg: Hsla) -> Div {
    div()
        .w(px(54.0))
        .text_xs()
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(text.into())
}

/// Compact keyboard shortcut keycap (`⌘K`, `⌘1`, etc.).
#[must_use]
pub fn kbd_chip(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(to_hsla(p.surface))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.surface)))
        .text_xs()
        .font_family(mono_font_family(cx))
        .text_color(to_hsla(p.muted))
        .child(text.into())
}

/// Accent-tinted shortcut keycap matching `.kbd.sc-kbd-accent` for customized bindings.
#[must_use]
pub fn kbd_chip_accent(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .px(px(5.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(to_hsla(p.accent_soft))
        .border_1()
        .border_color(to_hsla(p.accent_line.composite_over(p.accent_soft)))
        .text_xs()
        .font_family(mono_font_family(cx))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(to_hsla(p.accent_ink))
        .child(text.into())
}

/// Settings / form field row with label, optional description, and right-aligned control.
#[must_use]
pub fn field_row(
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let mut left = v_col().flex_1().min_w_0().gap(px(2.0)).child(
        div()
            .text_size(px(13.0))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(to_hsla(p.ink))
            .child(label.into()),
    );
    if let Some(desc) = description {
        left = left.child(div().text_xs().text_color(to_hsla(p.muted)).child(desc));
    }
    h_row()
        .justify_between()
        .gap(px(16.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .child(left)
        .child(div().flex_shrink_0().child(control))
}

/// Interactive selectable list/sidebar row with SpanBay's signature 3px inset vertical
/// selection indicator, compact density awareness, and clean hover tint.
pub fn list_row(
    id: impl Into<ElementId>,
    selected: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let compact = super::theme::is_compact(cx);
    let py_px = if compact { 4.5 } else { 6.0 };
    let hover_bg = to_hsla(p.hover.composite_over(p.pane));
    let active_bg = to_hsla(p.selected);
    let active_border = to_hsla(p.line_strong.composite_over(p.selected));
    let mut row = div()
        .id(id)
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .pl(px(10.0))
        .pr(px(8.0))
        .py(px(py_px))
        .rounded(px(8.0))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .on_click(on_click);
    if selected {
        row = row
            .bg(active_bg)
            .border_color(active_border)
            .text_color(to_hsla(p.ink))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(
                div()
                    .absolute()
                    .left(px(2.0))
                    .top(px(6.0))
                    .bottom(px(6.0))
                    .w(px(3.0))
                    .rounded(px(999.0))
                    .bg(to_hsla(p.accent_mark)),
            );
    } else {
        row = row
            .text_color(to_hsla(p.ink_2))
            .hover(move |s| s.bg(hover_bg).text_color(to_hsla(p.ink)));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::validate_markdown_link_url;

    #[test]
    fn markdown_link_scheme_filter_allows_only_safe_http_https_and_mailto() {
        assert!(validate_markdown_link_url("https://docs.rs/gpui").is_some());
        assert!(validate_markdown_link_url("http://localhost:8080/health").is_some());
        assert!(validate_markdown_link_url("mailto:ops@example.com").is_some());

        for unsafe_url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vscode://file/etc/passwd",
            "mailto:ops@example.com?attach=/etc/passwd",
            "/etc/passwd",
            "relative/path.sh",
            "",
        ] {
            assert!(
                validate_markdown_link_url(unsafe_url).is_none(),
                "unsafe URL must be rejected: {unsafe_url}"
            );
        }
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn editor_line_summary_tracks_programmatic_same_length_replacement(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Context, IntoElement, Render, Window, div};
        struct Harness {
            editor: gpui_kit::Entity<super::EditorState>,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        cx.update(gpui_kit::init);
        let (harness, visual) = cx.add_window_view(|window, cx| Harness {
            editor: cx.new(|cx| super::EditorState::new(window, cx)),
        });
        visual.update(|window, cx| {
            let editor = harness.read(cx).editor.clone();
            for (text, expected) in [
                ("a\nb", 2),
                ("ab\n", 1),
                ("", 0),
                ("甲乙\n丙", 2),
                ("甲\r\n", 1),
                ("😀", 1),
                ("\n\n", 2),
            ] {
                editor.update(cx, |e, cx| e.set_value(text, window, cx));
                assert_eq!(super::editor_line_count(&editor, cx), expected, "{text:?}");
            }
        });
    }
}
