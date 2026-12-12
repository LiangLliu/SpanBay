//! Unified popover menu primitives (headers, dividers, icon menu items) and semantic HTTP
//! method color pills.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::{
    App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use spanbay_desktop::core::model::HttpMethod;

use super::icons::{UiIcon, icon_xs};
use super::primitives::{h_row, v_col};
use super::theme::{palette, to_hsla, ui_px};
use super::widgets::text_tooltip;
/// Semantic OKLCH foreground color for an HTTP method: GET, POST, PUT, PATCH and DELETE have
/// their own `--m-*` token; the read-only rest (HEAD, OPTIONS, TRACE) is muted.
#[must_use]
pub(super) fn method_color(method: HttpMethod, cx: &App) -> Hsla {
    let p = palette(cx);
    to_hsla(match method {
        HttpMethod::Get => p.m_get,
        HttpMethod::Post => p.m_post,
        HttpMethod::Put => p.m_put,
        HttpMethod::Patch => p.m_patch,
        HttpMethod::Delete => p.m_delete,
        HttpMethod::Head | HttpMethod::Options | HttpMethod::Trace => p.muted,
    })
}

/// Bordered HTTP method dropdown trigger pill preserving each HTTP verb's OKLCH semantic color.
#[must_use]
pub fn method_pill(id: impl Into<ElementId>, method: HttpMethod, cx: &App) -> Button {
    let p = palette(cx);
    let fg = method_color(method, cx);
    let bg = to_hsla(p.sunken);
    let hover_bg = to_hsla(p.hover.composite_over(p.sunken));
    let border = to_hsla(p.line_strong.composite_over(p.sunken));

    Button::new(id)
        .outline()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(border)
                .foreground(fg)
                .hover(hover_bg)
                .active(hover_bg),
        )
        .bg(bg)
        .border_color(border)
        .text_color(fg)
        .xsmall()
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .child(
            h_row()
                .gap(px(5.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(method.as_str()),
                )
                .child(
                    div()
                        .text_color(to_hsla(p.faint))
                        .child(icon_xs(UiIcon::ChevronDown)),
                ),
        )
}

/// Optional trailing action link for [`popover_header`]: `(id, label, click_handler)`.
pub type PopoverHeaderAction = (
    ElementId,
    SharedString,
    Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
);

/// Consistent popover menu header with muted title on left and optional accent link on right.
#[must_use]
pub fn popover_header(
    title: impl Into<SharedString>,
    action: Option<PopoverHeaderAction>,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let mut row = h_row()
        .w_full()
        .justify_between()
        .gap(px(8.0))
        .px(px(8.0))
        .pt(px(2.0))
        .pb(px(6.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.overlay)))
        .child(
            div()
                .text_size(ui_px(11.0))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.muted))
                .child(title.into()),
        );
    if let Some((act_id, act_label, handler)) = action {
        row = row.child(
            div()
                .id(act_id)
                .cursor_pointer()
                .text_size(ui_px(11.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.accent_ink))
                .on_click(move |ev, window, cx| handler(ev, window, cx))
                .child(act_label),
        );
    }
    row
}

/// 1px hairline separator for popover and context menus.
#[must_use]
pub fn menu_divider(cx: &App) -> Div {
    let p = palette(cx);
    div()
        .w_full()
        .my(px(3.0))
        .h(px(1.0))
        .bg(to_hsla(p.line.composite_over(p.overlay)))
}

/// Selectable option row designed specifically for floating popover menus (`--overlay` surface).
///
/// Unlike [`super::primitives::list_row`] (whose `--selected` fill is calibrated against
/// `--canvas`/`--pane` sidebars and blends invisibly into `--overlay`), `menu_option` highlights
/// active rows with `--accent-soft`, hovers cleanly over `--overlay`, and aligns flush with
/// [`popover_header`] and [`menu_item`].
pub fn menu_option(
    id: impl Into<ElementId>,
    selected: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let compact = super::theme::is_compact(cx);
    let py_px = if compact { 5.0 } else { 6.5 };
    let hover_bg = to_hsla(p.hover.composite_over(p.overlay));
    let mut row = div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(py_px))
        .rounded(px(7.0))
        .cursor_pointer()
        .on_click(on_click);
    if selected {
        row = row
            .bg(to_hsla(p.accent_soft))
            .text_color(to_hsla(p.ink))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD);
    } else {
        let hover_fg = to_hsla(p.ink);
        row = row
            .text_color(to_hsla(p.ink_2))
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg));
    }
    row
}

/// Text-only popover menu option matching prototype `.pop-opt` (`padding: 7px 9px`, `6px` radius,
/// `12px`, `--ink-2` -> `--ink-1` + `--bg-hover` on hover, no leading icon).
pub fn pop_opt(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let hover_bg = to_hsla(p.hover.composite_over(p.overlay));
    let hover_fg = to_hsla(p.ink);
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(9.0))
        .py(px(7.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .text_xs()
        .text_color(to_hsla(p.ink_2))
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .on_click(on_click)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// Standard clickable popover menu item with leading icon and optional danger red tint.
///
/// Builds its own `Stateful<Div>` with a single `.hover(...)` style (never layering on top of
/// `list_row`, which already sets `.hover(...)` and would trigger GPUI's `hover style already set`
/// panic when customized for danger items).
pub fn menu_item(
    id: impl Into<ElementId>,
    glyph: UiIcon,
    label: impl Into<SharedString>,
    danger: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = palette(cx);
    let compact = super::theme::is_compact(cx);
    let py_px = if compact { 4.5 } else { 6.0 };
    let (fg, hover_bg, hover_fg) = if danger {
        let bad = to_hsla(p.bad);
        (bad, to_hsla(p.bad_soft), bad)
    } else {
        (
            to_hsla(p.ink_2),
            to_hsla(p.hover.composite_over(p.overlay)),
            to_hsla(p.ink),
        )
    };
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(py_px))
        .rounded(px(7.0))
        .cursor_pointer()
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .on_click(on_click)
        .child(div().flex_shrink_0().child(icon_xs(glyph)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .truncate()
                .child(label.into()),
        )
}

/// Compact muted group heading inside a floating popover menu.
#[must_use]
pub fn menu_group_label(label: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .w_full()
        .px(px(8.0))
        .pt(px(4.0))
        .pb(px(2.0))
        .text_size(ui_px(11.0))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(to_hsla(p.muted))
        .child(label.into())
}

/// Disabled popover menu row using the non-opacity disabled color recipe with explicit reason hint.
#[must_use]
pub fn menu_item_disabled(
    id: impl Into<ElementId>,
    glyph: UiIcon,
    label: impl Into<SharedString>,
    reason: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let p = palette(cx);
    let compact = super::theme::is_compact(cx);
    let py_px = if compact { 4.5 } else { 6.0 };
    let reason_s: SharedString = reason.into();
    let fg = to_hsla(p.faint);
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(py_px))
        .rounded(px(7.0))
        .cursor_default()
        .text_color(fg)
        .tooltip(text_tooltip(reason_s.clone()))
        .child(div().flex_shrink_0().child(icon_xs(glyph)))
        .child(
            v_col()
                .flex_1()
                .min_w_0()
                .gap(px(1.0))
                .child(div().text_xs().truncate().child(label.into()))
                .child(div().text_size(ui_px(10.5)).truncate().child(reason_s)),
        )
}
