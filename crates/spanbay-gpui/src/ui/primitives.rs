//! Semantic SpanBay UI primitives wrapping `gpui-kit`'s component library.
//!
//! `src/ui/` is the ONLY directory allowed to import `gpui_kit::component::*` (enforced by
//! `cargo xtask check-arch`). All feature views in `src/views/` import solely from `crate::ui::*`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::{
    Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    input::{
        Editor, EditorState, Escape as InputEscape, Input, InputState, Textarea, TextareaState,
    },
    switch::Switch,
    table::{Column, DataTable, TableDelegate, TableState},
    text::TextView,
};
use gpui_kit::{
    App, ClickEvent, Div, ElementId, Entity, EntityInputHandler, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, div, px,
};

use super::icons::{UiIcon, icon};
use super::theme::{palette, to_hsla};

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

/// Single-line masked secret input widget with a built-in eye show/hide toggle.
#[must_use]
pub fn secret_input(state: &Entity<InputState>) -> Div {
    ime_escape_guarded(state, Input::new(state).small().mask_toggle())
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

/// IME-Escape-guarded wrapper around `gpui-component`'s [`Editor`] preserving `.readonly(bool)`.
#[derive(IntoElement)]
pub struct GuardedEditor {
    state: Entity<EditorState>,
    editor: Editor,
}

impl GuardedEditor {
    /// Sets whether the editor rejects text edits while keeping selection and copy enabled.
    #[must_use]
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.editor = self.editor.readonly(readonly);
        self
    }
}

impl RenderOnce for GuardedEditor {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        ime_escape_guarded(&self.state, self.editor).h_full()
    }
}

/// Tree-sitter syntax-highlighted source code editor widget (JSON, JS, YAML, SQL, etc.).
///
/// Fills 100% of its bounded parent container height (`h(relative(1.0))`) instead of collapsing
/// to `gpui-component`'s 2-line `h_auto()` default.
#[must_use]
pub fn code_editor(state: &Entity<EditorState>) -> GuardedEditor {
    GuardedEditor {
        state: state.clone(),
        editor: Editor::new(state).small().h(gpui_kit::relative(1.0)),
    }
}
/// Virtualized high-performance data table (10,000+ rows at 120fps).
#[must_use]
pub fn virtual_table<D: TableDelegate>(state: &Entity<TableState<D>>) -> DataTable<D> {
    DataTable::new(state)
}

/// Builds a virtual table column specification.
#[must_use]
pub fn table_column(key: impl Into<SharedString>, name: impl Into<SharedString>) -> Column {
    Column::new(key, name)
}

/// Validates a Markdown link URL against the core trust boundary (`http`, `https` with host, or
/// `mailto` without `attach*` parameters); returns the normalized URL or `None`.
#[must_use]
pub fn validate_markdown_link_url(url: &str) -> Option<String> {
    spanbay_desktop::core::app::open_external_validate(url).ok()
}

fn configure_markdown_security(view: TextView) -> TextView {
    view.selectable(true)
        // Never load local `file:`, relative paths, `data:`, or remote images from Markdown.
        .image_source(|_| gpui_kit::ImageSource::Custom(std::sync::Arc::new(|_, _| None)))
        .link(|link, _| validate_markdown_link_url(&link.url).map(|url| link.clone().url(url)))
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

/// Compact icon-only ghost button.
#[must_use]
pub fn btn_icon(id: impl Into<ElementId>, glyph: UiIcon) -> Button {
    Button::new(id).ghost().small().icon(icon(glyph))
}

/// Native boolean switch control.
#[must_use]
pub fn toggle_switch(id: impl Into<ElementId>, checked: bool) -> Switch {
    Switch::new(id).checked(checked).small()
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

/// Semantic pill badge with OKLCH-paired soft background, border, and foreground.
#[must_use]
pub fn badge(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let p = palette(cx);
    let (bg, fg, border) = match tone {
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
    };
    div()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(fg)
        .child(text.into())
}

/// Colour-coded HTTP method badge matching SpanBay's `--m-*` OKLCH tokens.
#[must_use]
pub fn method_badge(method: &str, cx: &App) -> Div {
    let upper = method.to_ascii_uppercase();
    let fg: Hsla = super::menus::method_color(&upper, cx);
    div()
        .w(px(54.0))
        .text_xs()
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(SharedString::from(upper))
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
        .text_color(to_hsla(p.muted))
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
        .rounded(px(7.0))
        .cursor_pointer()
        .on_click(on_click);
    if selected {
        row = row
            .bg(active_bg)
            .text_color(to_hsla(p.ink))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(3.0))
                    .rounded(px(2.0))
                    .bg(to_hsla(p.accent)),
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
}
