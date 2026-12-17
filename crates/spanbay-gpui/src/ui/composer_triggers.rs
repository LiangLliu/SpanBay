//! Generic composer trigger autocomplete popup, inline atomic token chip,
//! hover tooltip, and `TextareaState` token/IME helpers.
//!
//! Lives inside `src/ui/` — the sole boundary permitted to import `gpui_kit::component`.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{
    InlineTokenContext, InlineTokenHoverEvent, Position, Textarea, TextareaState,
};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{ElementExt as _, Size};
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Div, ElementId, Entity, EntityInputHandler as _, FontWeight,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Pixels, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div,
    point, px,
};

use spanbay_desktop::core::model::HttpMethod;

use super::icons::{UiIcon, icon_sized, icon_xs};
use super::menus::method_color;
use super::primitives::{h_row, ime_escape_guarded, v_col};
use super::theme::{mono_font_family, palette, to_hsla, ui_px};
use super::widgets::{StatusShape, status_indicator};

/// Maximum viewport height of the trigger candidate list (8 visible 32px rows + headers).
const TRIGGER_LIST_MAX_HEIGHT_PX: f32 = 316.0;

/// Returns `true` while the textarea has an active OS IME composition (`marked_text_range`).
pub fn textarea_is_composing(
    state: &Entity<TextareaState>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    state.update(cx, |s, cx| s.marked_text_range(window, cx).is_some())
}

/// Returns `true` when the textarea has a non-empty text selection (e.g. `Cmd+A` or drag-select).
pub fn textarea_has_selection(state: &Entity<TextareaState>, cx: &App) -> bool {
    !state.read(cx).selected_range().is_empty()
}
/// Replaces a UTF-8 byte range in `TextareaState` with `replacement`, preserving undo history
/// and existing inline tokens outside `range`.
pub fn textarea_replace_utf8_range(
    state: &Entity<TextareaState>,
    range: Range<usize>,
    replacement: &str,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |s, cx| {
        let text = s.value();
        let start = range.start.min(text.len());
        let end = range.end.min(text.len()).max(start);
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return;
        }
        let start_u16 = text[..start].encode_utf16().count();
        let end_u16 = start_u16 + text[start..end].encode_utf16().count();
        s.replace_text_in_range(Some(start_u16..end_u16), replacement, window, cx);
    });
}

/// Moves the textarea cursor to UTF-8 byte `offset_utf8` (clamped to a valid char boundary).
fn textarea_set_cursor_utf8(
    state: &Entity<TextareaState>,
    offset_utf8: usize,
    window: &mut Window,
    cx: &mut App,
) {
    state.update(cx, |s, cx| {
        let text = s.value();
        let clamped = text.floor_char_boundary(offset_utf8.min(text.len()));
        let prefix = &text[..clamped];
        let line = prefix.bytes().filter(|&b| b == b'\n').count();
        let last_line = prefix.rsplit('\n').next().unwrap_or("");
        let col = last_line.chars().count();
        s.set_cursor_position(
            Position::new(
                u32::try_from(line).unwrap_or(u32::MAX),
                u32::try_from(col).unwrap_or(u32::MAX),
            ),
            window,
            cx,
        );
    });
}

/// Moves the textarea cursor to the end of its current text.
pub fn textarea_move_cursor_to_end(
    state: &Entity<TextareaState>,
    window: &mut Window,
    cx: &mut App,
) {
    let end = state.read(cx).value().len();
    textarea_set_cursor_utf8(state, end, window, cx);
}

/// Borderless multi-line textarea configured with custom atomic inline token rendering
/// and pointer hover reporting.
#[must_use]
pub fn borderless_multiline_with_tokens<R: IntoElement>(
    state: &Entity<TextareaState>,
    render_token: impl Fn(&InlineTokenContext, &mut Window, &mut App) -> R + 'static,
    on_hover: impl Fn(&InlineTokenHoverEvent, &mut Window, &mut App) + 'static,
) -> Div {
    ime_escape_guarded(
        state,
        Textarea::new(state)
            .appearance(false)
            .bordered(false)
            .token(render_token)
            .on_token_hover(on_hover),
    )
}

/// Attaches a prepaint bounds observer onto `element` without leaking `ElementExt` into views.
pub fn measure_element_bounds(element: Div, slot: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    element.on_prepaint(move |bounds, _, _| {
        slot.set(bounds);
    })
}

/// Renders `text` with matched char positions highlighted using `--accent-soft` + `--accent-ink`.
#[must_use]
fn highlighted_label(text: &str, indices: &[usize], mono: bool, cx: &App) -> Div {
    let p = palette(cx);
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap();
    if mono {
        row = row.font_family(mono_font_family(cx));
    }
    if indices.is_empty() {
        return row.child(SharedString::from(text.to_owned()));
    }

    let mut run = String::new();
    let mut in_hl = false;
    let flush = |container: Div, buf: &mut String, hl: bool| -> Div {
        if buf.is_empty() {
            return container;
        }
        let chunk = SharedString::from(std::mem::take(buf));
        if hl {
            container.child(
                div()
                    .px(px(1.0))
                    .rounded(px(2.0))
                    .bg(to_hsla(p.accent_soft))
                    .text_color(to_hsla(p.accent_ink))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(chunk),
            )
        } else {
            container.child(chunk)
        }
    };

    for (ci, ch) in text.chars().enumerate() {
        let hit = indices.binary_search(&ci).is_ok();
        if hit != in_hl {
            row = flush(row, &mut run, in_hl);
            in_hl = hit;
        }
        run.push(ch);
    }
    flush(row, &mut run, in_hl)
}

/// Visual variant of an inline atomic chip inside the composer text stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipVisualKind {
    Skill,
    File,
    Folder,
    Request,
    Object,
}

/// Styled inline atomic chip rendered via `Textarea::token`.
#[must_use]
pub fn inline_chip_element(
    ctx: &InlineTokenContext,
    kind: ChipVisualKind,
    glyph: Option<UiIcon>,
    http_method: Option<HttpMethod>,
    label: SharedString,
    range_suffix: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    let (bg, border, fg, ico_fg) = if ctx.is_selected() {
        (
            to_hsla(p.accent_soft),
            to_hsla(p.accent),
            to_hsla(p.accent_ink),
            to_hsla(p.accent_ink),
        )
    } else {
        match kind {
            ChipVisualKind::Skill => (
                to_hsla(p.accent_soft),
                to_hsla(p.accent_line.composite_over(p.accent_soft)),
                to_hsla(p.accent_ink),
                to_hsla(p.accent_ink),
            ),
            ChipVisualKind::Folder => (
                to_hsla(p.sunken),
                to_hsla(p.line_strong.composite_over(p.sunken)),
                to_hsla(p.ink),
                to_hsla(p.muted),
            ),
            ChipVisualKind::File | ChipVisualKind::Request | ChipVisualKind::Object => (
                to_hsla(p.pane),
                to_hsla(p.line_strong.composite_over(p.pane)),
                to_hsla(p.ink),
                to_hsla(p.muted),
            ),
        }
    };

    let mut chip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(ctx.line_height().min(px(21.0)))
        .max_w(ctx.available_width())
        .px(px(6.0))
        .rounded(px(4.0))
        .border_1()
        .bg(bg)
        .border_color(border)
        .text_color(fg)
        .text_size(ui_px(11.5))
        .font_family(mono_font_family(cx));

    if kind == ChipVisualKind::Skill {
        chip = chip.font_weight(FontWeight::MEDIUM);
    }

    if let Some(method) = http_method {
        chip = chip.child(
            div()
                .flex_shrink_0()
                .text_size(ui_px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(method_color(method, cx))
                .child(method.as_str()),
        );
    } else if let Some(ico) = glyph {
        chip = chip.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .text_color(ico_fg)
                .child(icon_xs(ico)),
        );
    }

    chip = chip.child(
        div()
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(label),
    );

    if let Some(range) = range_suffix {
        chip = chip.child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.accent_ink))
                .child(SharedString::from(format!(":{range}"))),
        );
    }

    chip.into_any_element()
}

/// Group section header inside the trigger popup (`Actions 6`).
#[must_use]
pub fn trigger_group_header(label: SharedString, count: usize, cx: &App) -> Div {
    let p = palette(cx);
    h_row()
        .w_full()
        .h(px(22.0))
        .px(px(10.0))
        .justify_between()
        .flex_shrink_0()
        .child(
            div()
                .text_size(ui_px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.faint))
                .child(label),
        )
        .child(
            div()
                .text_size(ui_px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .font_family(mono_font_family(cx))
                .text_color(to_hsla(p.faint))
                .child(SharedString::from(count.to_string())),
        )
}

/// Top loading bar shown only after the 200ms anti-flicker threshold while keeping old rows.
#[must_use]
pub fn trigger_loading_bar(label: SharedString, cx: &App) -> Div {
    let p = palette(cx);
    h_row()
        .w_full()
        .flex_shrink_0()
        .gap(px(7.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(to_hsla(p.pane))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(status_indicator(StatusShape::Run, cx))
        .child(
            div()
                .text_size(ui_px(11.5))
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(label),
        )
}

/// Folder drill-in breadcrumb strip (`@src/` + hint).
#[must_use]
pub fn trigger_folder_crumb_bar(crumb: SharedString, hint: SharedString, cx: &App) -> Div {
    let p = palette(cx);
    h_row()
        .w_full()
        .flex_shrink_0()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(to_hsla(p.pane))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            div()
                .text_size(ui_px(11.5))
                .font_family(mono_font_family(cx))
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(crumb),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.faint))
                .child(hint),
        )
}

/// Category drill-in header strip with clickable back action and Backspace hint.
#[must_use]
pub fn trigger_category_crumb_bar(
    back_label: SharedString,
    category_label: SharedString,
    hint: SharedString,
    on_back: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let hover_bg = to_hsla(p.hover.composite_over(p.pane));
    h_row()
        .w_full()
        .flex_shrink_0()
        .justify_between()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(5.0))
        .bg(to_hsla(p.pane))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            h_row()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    div()
                        .id("chat-trigger-cat-back")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .text_size(ui_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(p.accent_ink))
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(gpui_kit::MouseButton::Left, on_back)
                        .child(icon_xs(UiIcon::ArrowLeft))
                        .child(back_label),
                )
                .child(
                    div()
                        .text_size(ui_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(category_label),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.faint))
                .child(hint),
        )
}

/// Compact mention chip rendered inside a sent user message bubble for `<context>` attachments.
#[must_use]
pub fn user_message_context_chip(glyph: UiIcon, label: SharedString, cx: &App) -> AnyElement {
    let p = palette(cx);
    h_row()
        .gap(px(4.0))
        .max_w(px(320.0))
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.pane)))
        .text_size(ui_px(11.0))
        .font_family(mono_font_family(cx))
        .text_color(to_hsla(p.ink_2))
        .child(
            div()
                .flex_shrink_0()
                .text_color(to_hsla(p.muted))
                .child(icon_xs(glyph)),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label),
        )
        .into_any_element()
}

/// Subtle top banner shown inside `@` when no workspace directory is bound.
#[must_use]
pub fn trigger_no_dir_banner(
    text: SharedString,
    button_label: SharedString,
    on_bind: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let border = to_hsla(p.line_strong.composite_over(p.sunken));
    let btn_bg = to_hsla(p.surface);
    let btn_hover = to_hsla(p.hover.composite_over(p.surface));
    h_row()
        .w_full()
        .flex_shrink_0()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .mb(px(4.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.sunken))
        .border_1()
        .border_color(border)
        .child(
            div()
                .flex_shrink_0()
                .text_color(to_hsla(p.faint))
                .child(icon_sized(UiIcon::Folder, Size::Small)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(text),
        )
        .child(
            div()
                .id("chat-trigger-bind-dir-btn")
                .flex_shrink_0()
                .cursor_pointer()
                .h(px(22.0))
                .px(px(8.0))
                .rounded(px(5.0))
                .bg(btn_bg)
                .border_1()
                .border_color(to_hsla(p.line_control.composite_over(p.surface)))
                .flex()
                .items_center()
                .text_size(ui_px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .hover(move |s| s.bg(btn_hover))
                .on_mouse_down(gpui_kit::MouseButton::Left, on_bind)
                .child(button_label),
        )
}

/// Parameters for one selectable row inside the trigger popup.
pub struct TriggerRowProps<'a> {
    pub id: ElementId,
    pub active: bool,
    pub glyph: UiIcon,
    pub http_method: Option<HttpMethod>,
    pub name: &'a str,
    pub highlight_indices: &'a [usize],
    pub name_mono: bool,
    pub range_suffix: Option<&'a str>,
    pub secondary: &'a str,
    pub secondary_mono: bool,
    pub badge: SharedString,
}

/// One 32px candidate row matching `.ct-row` in the approved prototype.
pub fn trigger_popup_row(
    props: TriggerRowProps<'_>,
    on_select: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    let hover_bg = to_hsla(p.hover.composite_over(p.overlay));
    let active_bg = to_hsla(p.accent_soft.composite_over(p.overlay));
    let badge_bg = to_hsla(p.sunken);
    let badge_border = to_hsla(p.line.composite_over(p.sunken));

    let mut row = div()
        .id(props.id)
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .w_full()
        .h(px(32.0))
        .px(px(10.0))
        .gap(px(8.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_xs()
        .on_mouse_down(gpui_kit::MouseButton::Left, on_select)
        .on_hover(on_hover);

    if props.active {
        row = row.bg(active_bg).text_color(to_hsla(p.ink)).child(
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
        let hover_fg = to_hsla(p.ink);
        row = row
            .text_color(to_hsla(p.ink_2))
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg));
    }

    // Left 16px Lucide icon.
    let ico_color = if props.active {
        to_hsla(p.accent_ink)
    } else {
        to_hsla(p.muted)
    };
    row = row.child(
        div()
            .size(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .text_color(ico_color)
            .child(icon_sized(props.glyph, Size::Small)),
    );

    // Primary column: optional HTTP method + highlighted name + optional `:range`.
    let mut name_col = h_row()
        .gap(px(4.0))
        .flex_shrink_0()
        .max_w(gpui_kit::relative(0.48))
        .min_w_0()
        .overflow_hidden()
        .font_weight(FontWeight::MEDIUM)
        .text_color(to_hsla(p.ink));

    if let Some(method) = props.http_method {
        name_col = name_col.child(
            div()
                .flex_shrink_0()
                .text_size(ui_px(10.5))
                .font_family(mono_font_family(cx))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(method_color(method, cx))
                .child(method.as_str()),
        );
    }
    name_col = name_col.child(highlighted_label(
        props.name,
        props.highlight_indices,
        props.name_mono || props.http_method.is_some(),
        cx,
    ));
    if let Some(range) = props.range_suffix {
        name_col = name_col.child(
            div()
                .flex_shrink_0()
                .font_family(mono_font_family(cx))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.accent_ink))
                .child(SharedString::from(format!(":{range}"))),
        );
    }
    row = row.child(name_col);

    // Secondary column: elided parent dir or short description.
    let mut sec_col = div()
        .flex_1()
        .min_w_0()
        .text_size(ui_px(11.5))
        .text_color(to_hsla(p.faint))
        .truncate();
    if props.secondary_mono {
        sec_col = sec_col.font_family(mono_font_family(cx));
    }
    row = row.child(sec_col.child(SharedString::from(props.secondary.to_owned())));

    // Right-aligned kind badge.
    row = row.child(
        div()
            .flex_shrink_0()
            .h(px(18.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .bg(badge_bg)
            .border_1()
            .border_color(badge_border)
            .flex()
            .items_center()
            .text_size(ui_px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(to_hsla(p.muted))
            .child(props.badge),
    );

    row.into_any_element()
}

/// Centered no-match empty state inside the trigger popup.
#[must_use]
pub fn trigger_empty_state(title: SharedString, subtitle: SharedString, cx: &App) -> Div {
    let p = palette(cx);
    v_col()
        .w_full()
        .py(px(20.0))
        .px(px(14.0))
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink_2))
                .child(title),
        )
        .child(
            div()
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.faint))
                .child(subtitle),
        )
}

/// Anchored deferred popup container positioned flush above `composer_bounds` with matching width,
/// overlaying any dock tray above the composer card.
#[expect(
    clippy::too_many_arguments,
    reason = "trigger popup frame takes composer bounds, tray flag, scroll handle, header bars, rows, hints, and dismiss handler"
)]
pub fn trigger_popup_frame(
    composer_bounds: Bounds<Pixels>,
    has_dock_tray: bool,
    scroll_handle: &ScrollHandle,
    loading_bar: Option<AnyElement>,
    crumb_bar: Option<AnyElement>,
    list_children: Vec<AnyElement>,
    hint: SharedString,
    weak_note: Option<SharedString>,
    on_dismiss_out: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    let gap = if has_dock_tray { px(1.0) } else { px(6.0) };
    let measured = composer_bounds.size.width > px(1.0);
    let width = if measured {
        composer_bounds.size.width + px(2.0)
    } else {
        px(560.0)
    };
    let origin = if measured {
        point(
            composer_bounds.origin.x - px(1.0),
            composer_bounds.origin.y - gap,
        )
    } else {
        point(px(24.0), px(360.0))
    };

    let list_body = div()
        .relative()
        .w_full()
        .max_h(px(TRIGGER_LIST_MAX_HEIGHT_PX))
        .child(
            div()
                .id("chat-trigger-popup-list")
                .w_full()
                .max_h(px(TRIGGER_LIST_MAX_HEIGHT_PX))
                .p(px(4.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .overflow_y_scroll()
                .track_scroll(scroll_handle)
                .children(list_children),
        )
        .child(Scrollbar::vertical(scroll_handle));

    let mut foot = h_row()
        .w_full()
        .flex_shrink_0()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(to_hsla(p.pane))
        .border_t_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.faint))
                .truncate()
                .child(hint),
        );

    if let Some(note) = weak_note {
        foot = foot.child(
            div()
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(to_hsla(p.warn_soft))
                .border_1()
                .border_color(to_hsla(p.warn_line.composite_over(p.warn_soft)))
                .text_size(ui_px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(p.warn))
                .child(note),
        );
    }

    let popup_card = v_col()
        .id("chat-trigger-popup")
        .occlude()
        .w(width)
        .rounded(px(12.0))
        .bg(to_hsla(p.overlay))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.overlay)))
        .shadow_md()
        .overflow_hidden()
        // Keep focus inside the composer textarea when clicking popup rows or scrollbar.
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .on_mouse_down_out(on_dismiss_out)
        .children(loading_bar)
        .children(crumb_bar)
        .child(list_body)
        .child(foot);

    deferred(
        anchored()
            .anchor(Anchor::BottomLeft)
            .position(origin)
            .snap_to_window_with_margin(px(8.0))
            .child(popup_card),
    )
    .with_priority(20)
    .into_any_element()
}

/// Floating hover tooltip positioned above an inline atomic chip.
#[must_use]
pub fn chip_tooltip_overlay(
    chip_bounds: Bounds<Pixels>,
    primary: SharedString,
    secondary: Option<(SharedString, Option<bool>)>,
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    let mut box_el = v_col()
        .max_w(px(440.0))
        .overflow_hidden()
        .px(px(10.0))
        .py(px(6.0))
        .gap(px(2.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.overlay))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.overlay)))
        .shadow_md()
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_size(ui_px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .font_family(mono_font_family(cx))
                .text_color(to_hsla(p.ink))
                .child(primary),
        );

    if let Some((meta, is_over_limit)) = secondary {
        let color = match is_over_limit {
            Some(true) => to_hsla(p.warn),
            Some(false) => to_hsla(p.ok),
            None => to_hsla(p.muted),
        };
        box_el = box_el.child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_size(ui_px(11.0))
                .text_color(color)
                .child(meta),
        );
    }

    let pos = point(chip_bounds.origin.x, chip_bounds.origin.y - px(8.0));
    deferred(
        anchored()
            .anchor(Anchor::BottomLeft)
            .position(pos)
            .snap_to_window_with_margin(px(8.0))
            .child(box_el),
    )
    .with_priority(30)
    .into_any_element()
}
