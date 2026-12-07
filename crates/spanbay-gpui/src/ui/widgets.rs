//! Native `gpui-component` widget wrappers & SpanBay design-system primitives.
//!
//! All imports of `gpui_kit::component::*` remain strictly inside `src/ui/` (enforced by
//! `cargo xtask check-arch`). Feature views consume these semantic helpers instead of
//! binding directly to third-party widget types.

use gpui_kit::component::{
    Root, Sizable as _, Size,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    checkbox::Checkbox,
    collapsible::Collapsible,
    input::{Input, InputState},
    popover::Popover,
    progress::Progress,
    slider::{Slider, SliderState},
    spinner::Spinner,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
};
use gpui_kit::{
    Anchor, AnyElement, AnyView, App, AppContext as _, BoxShadow, Div, ElementId, Entity,
    Focusable as _, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, px, relative,
    transparent_black,
};

use super::icons::{UiIcon, icon_px, icon_sized, icon_xs};
use super::menus::menu_option;
use super::primitives::{Tone, h_row, ime_escape_guarded, kbd_chip, v_col};
use super::theme::{mcp_focus_ring_color, palette, to_hsla};

/// Wraps the top-level shell view in `gpui-component`'s [`Root`] so native popovers, tooltips,
/// sheets, dialogs, notifications, and cross-element text selection work window-wide.
pub fn wrap_root(view: impl Into<AnyView>, window: &mut Window, cx: &mut App) -> Entity<Root> {
    let view = view.into();
    cx.new(|cx| Root::new(view, window, cx))
}

/// Non-color-only geometric status indicator matching `docs/design.md §2.2`.
///
/// Every semantic state has a distinct geometry so status remains legible under color-vision
/// deficiency: filled circle (`Ok`), haloed dot (`Live`), triangle (`Warn`), 45-degree diamond
/// (`Bad`), hollow ring (`Idle`), rotating arc (`Run`), and hollow square (`Stopped`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusShape {
    Ok,
    Live,
    Warn,
    Bad,
    Idle,
    Run,
    Stopped,
}

/// Renders an accessible geometric status indicator.
#[must_use]
pub fn status_indicator(shape: StatusShape, cx: &App) -> AnyElement {
    let p = palette(cx);
    match shape {
        StatusShape::Ok => div()
            .size(px(7.0))
            .rounded(px(999.0))
            .bg(to_hsla(p.ok))
            .flex_shrink_0()
            .into_any_element(),
        StatusShape::Live => div()
            .size(px(12.0))
            .rounded(px(999.0))
            .bg(to_hsla(p.ok_soft))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .child(div().size(px(6.0)).rounded(px(999.0)).bg(to_hsla(p.live)))
            .into_any_element(),
        StatusShape::Warn => div()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .text_color(to_hsla(p.warn))
            .child(icon_xs(UiIcon::Triangle))
            .into_any_element(),
        StatusShape::Bad => div()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .text_color(to_hsla(p.bad))
            .child(icon_xs(UiIcon::Diamond))
            .into_any_element(),
        StatusShape::Idle => div()
            .size(px(8.0))
            .rounded(px(999.0))
            .border_2()
            .border_color(to_hsla(p.faint))
            .flex_shrink_0()
            .into_any_element(),
        StatusShape::Run => Spinner::new()
            .xsmall()
            .color(to_hsla(p.accent))
            .into_any_element(),
        StatusShape::Stopped => div()
            .size(px(8.0))
            .rounded(px(1.5))
            .border_2()
            .border_color(to_hsla(p.faint))
            .flex_shrink_0()
            .into_any_element(),
    }
}

/// Hairline divider with a centered neutral label (context compaction markers).
#[must_use]
pub fn labeled_divider(label: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    let line = || {
        div()
            .flex_1()
            .h(px(1.0))
            .bg(to_hsla(p.line.composite_over(p.surface)))
    };
    h_row()
        .gap(px(10.0))
        .py(px(4.0))
        .child(line())
        .child(super::primitives::badge(label, Tone::Neutral, cx))
        .child(line())
}

/// Non-zero process exit code badge (`Exit code N`); signals, timeouts and cancels have none.
#[must_use]
pub fn exit_code_badge(code: i32, cx: &App) -> Div {
    super::primitives::badge(
        super::i18n::tr(cx).chat().trace_exit_code(code),
        Tone::Danger,
        cx,
    )
}

/// Bounded image thumbnail (at most 160 px on either side); the caller wires clicks.
#[must_use]
pub fn image_thumb(image: std::sync::Arc<gpui_kit::Image>, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .rounded(px(6.0))
        .overflow_hidden()
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .child(
            gpui_kit::img(image)
                .max_w(px(160.0))
                .max_h(px(160.0))
                .object_fit(gpui_kit::ObjectFit::Contain),
        )
}

/// An image scaled to fit its box (both sides fill, aspect kept): the image viewer.
#[must_use]
pub fn image_fit(image: std::sync::Arc<gpui_kit::Image>) -> Div {
    div().size_full().child(
        gpui_kit::img(image)
            .size_full()
            .object_fit(gpui_kit::ObjectFit::Contain),
    )
}

/// An image at its pixel dimensions (for the viewer's "Actual size" mode).
#[must_use]
pub fn image_actual(image: std::sync::Arc<gpui_kit::Image>, dims: Option<(u32, u32)>) -> Div {
    let mut el = gpui_kit::img(image);
    if let Some((w, h)) = dims {
        el = el.w(px(w as f32)).h(px(h as f32));
    }
    div().child(el)
}

/// Builds a native GPUI tooltip closure for any stateful element without exposing
/// `gpui_kit::component::tooltip::Tooltip` outside `src/ui/`.
pub fn text_tooltip(
    tip: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let tip_text: SharedString = tip.into();
    move |window, cx| Tooltip::new(tip_text.clone()).build(window, cx)
}

/// Native anchored floating popover menu.
#[must_use]
pub fn popover(id: impl Into<ElementId>) -> Popover {
    Popover::new(id)
}

/// Native anchored floating popover menu whose trigger container fills its parent width (`w_full`),
/// keeping full-width sidebar pills and their anchored dropdowns flush on both edges.
#[must_use]
pub fn popover_full_trigger(id: impl Into<ElementId>) -> Popover {
    Popover::new(id).trigger_style(gpui_kit::StyleRefinement::default().w_full())
}

/// Native underline tab bar for sub-views and inspectors.
#[must_use]
pub fn tab_bar_underline(id: impl Into<ElementId>) -> TabBar {
    TabBar::new(id).underline().small()
}

/// Native segmented control tab bar (mode switches, view toggles).
#[must_use]
pub fn tab_bar_segmented(id: impl Into<ElementId>) -> TabBar {
    TabBar::new(id).segmented().small()
}

/// Single tab entry for [`tab_bar_underline`] or [`tab_bar_segmented`].
#[must_use]
pub fn tab_item(label: impl Into<SharedString>) -> Tab {
    Tab::new().label(label)
}

/// Native smooth collapsible disclosure container.
#[must_use]
pub fn collapsible_box(open: bool, motion_id: impl Into<ElementId>) -> Collapsible {
    Collapsible::new().open(open).motion_id(motion_id)
}

/// Native linear progress bar (0.0..=100.0).
#[must_use]
pub fn progress_bar(id: impl Into<ElementId>, pct: f32) -> Progress {
    Progress::new(id).value(pct.clamp(0.0, 100.0)).xsmall()
}

/// Compact activity spinner.
#[must_use]
pub fn spinner_xs() -> Spinner {
    Spinner::new().xsmall()
}

/// Native checkbox control.
#[must_use]
pub fn checkbox(id: impl Into<ElementId>, checked: bool) -> Checkbox {
    Checkbox::new(id).checked(checked).small()
}

/// Native horizontal slider control.
#[must_use]
pub fn slider(state: &Entity<SliderState>) -> Slider {
    Slider::new(state).horizontal()
}

/// Sunken macOS-style search field with leading magnifying-glass icon, comfortable 30px height,
/// subtle sunken fill, hairline border, crisp 1px accent focus edge, and built-in clear button.
#[must_use]
pub fn search_input(state: &Entity<InputState>, cx: &App) -> Div {
    search_input_inner(state, None, cx)
}

/// Sunken search field with a trailing keyboard-shortcut hint chip (e.g. `⌘F`).
#[must_use]
pub fn search_input_with_kbd(
    state: &Entity<InputState>,
    kbd: impl Into<SharedString>,
    cx: &App,
) -> Div {
    search_input_inner(state, Some(kbd.into()), cx)
}

fn search_input_inner(state: &Entity<InputState>, kbd: Option<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    let mut input = Input::new(state)
        .small()
        .cleanable(true)
        .prefix(
            div()
                .mr(px(2.0))
                .text_color(to_hsla(p.faint))
                .flex()
                .items_center()
                .child(icon_xs(UiIcon::Search)),
        )
        .h(px(30.0))
        .px(px(10.0))
        .text_xs()
        .rounded(px(8.0))
        .bg(to_hsla(p.sunken))
        .border_color(to_hsla(p.line_strong.composite_over(p.sunken)));
    if let Some(hint) = kbd {
        input = input.suffix(kbd_chip(hint, cx));
    }
    ime_escape_guarded(state, input)
}

/// Pill-shaped (full radius, 32px height) surface search field matching `.mcp-search` (`13px`
/// search icon, `7px` gap, `0 12px` padding, `12px` text, `3px --focus-ring` halo on focus).
#[must_use]
pub fn pill_search_input(state: &Entity<InputState>, window: &Window, cx: &App) -> Div {
    let p = palette(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let border_col = if focused {
        to_hsla(p.accent_mark)
    } else {
        to_hsla(p.line_control.composite_over(p.surface))
    };
    let mut input = Input::new(state)
        .cleanable(true)
        .prefix(
            div()
                .text_color(to_hsla(p.muted))
                .flex()
                .items_center()
                .child(icon_px(UiIcon::Search, 13.0)),
        )
        .h(px(32.0))
        .px(px(12.0))
        .gap(px(7.0))
        .text_size(px(12.0))
        .line_height(relative(1.45))
        .rounded(px(999.0))
        .bg(to_hsla(p.surface))
        .border_color(border_col);
    if focused {
        let ring = mcp_focus_ring_color(cx);
        input = input.shadow(vec![
            BoxShadow::new(px(0.0), px(0.0), ring)
                .blur_radius(px(0.0))
                .spread_radius(px(3.0)),
        ]);
    }
    ime_escape_guarded(state, input)
}

/// Crisp two-or-more-option segmented toggle matching `.seg` (24px pills, bordered active thumb).
#[must_use]
pub fn segmented_toggle<S: AsRef<str>>(
    id_prefix: impl Into<SharedString>,
    labels: &[S],
    active: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Div {
    segmented_toggle_with_disabled(id_prefix, labels, active, &[], on_select, cx)
}

/// Segmented toggle matching `.seg` with optional per-index disabled tooltips (e.g. a Graph tab
/// unavailable for simple single-turn runs).
#[must_use]
pub fn segmented_toggle_with_disabled<S: AsRef<str>>(
    id_prefix: impl Into<SharedString>,
    labels: &[S],
    active: usize,
    disabled_tips: &[(usize, SharedString)],
    on_select: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Div {
    let id_prefix: SharedString = id_prefix.into();
    let p = palette(cx);
    let track_bg = to_hsla(p.hover.composite_over(p.pane));
    let active_bg = to_hsla(p.surface);
    let active_border = to_hsla(p.line_control.composite_over(p.surface));
    let active_fg = to_hsla(p.ink);
    let idle_fg = to_hsla(p.ink_2);
    let disabled_fg = to_hsla(p.faint);

    let mut row = h_row()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(8.0))
        .bg(track_bg);
    for (idx, label_ref) in labels.iter().enumerate() {
        let label = label_ref.as_ref().to_owned();
        if let Some((_, tip)) = disabled_tips.iter().find(|(i, _)| *i == idx) {
            row = row.child(
                div()
                    .id(SharedString::from(format!("{id_prefix}-dis-{idx}")))
                    .h(px(24.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(disabled_fg)
                    .tooltip(text_tooltip(tip.clone()))
                    .child(label),
            );
            continue;
        }
        let is_active = idx == active;
        let cb = on_select.clone();
        let btn = if is_active {
            Button::new(SharedString::from(format!("{id_prefix}-{idx}")))
                .outline()
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(active_bg)
                        .foreground(active_fg)
                        .hover(active_bg)
                        .active(active_bg),
                )
                .h(px(24.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .bg(active_bg)
                .border_1()
                .border_color(active_border)
                .shadow_xs()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(active_fg)
                        .child(label),
                )
        } else {
            let grp = SharedString::from(format!("{id_prefix}-grp-{idx}"));
            let grp_ref = grp.clone();
            Button::new(SharedString::from(format!("{id_prefix}-{idx}")))
                .ghost()
                .group(grp)
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(transparent_black())
                        .foreground(idle_fg)
                        .hover(transparent_black())
                        .active(transparent_black()),
                )
                .h(px(24.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(idle_fg)
                        .group_hover(grp_ref, move |s| s.text_color(active_fg))
                        .child(label),
                )
        };
        row = row.child(btn.on_click(move |_, window, cx| cb(idx, window, cx)));
    }
    row
}

/// Bordered dropdown trigger pill (`label ▾`) with trailing chevron and active highlight,
/// matching SpanBay's `.select-pill` design token.
#[must_use]
pub fn select_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> Button {
    select_pill_with_dot(id, None, label, active, cx)
}

/// Bordered dropdown trigger pill (`[●] label ▾`) with an optional leading semantic color dot,
/// unified across Requests and Flows environment pickers.
#[must_use]
pub fn select_pill_with_dot(
    id: impl Into<ElementId>,
    dot_color: Option<Hsla>,
    label: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let chev_fg = if active {
        to_hsla(p.accent_ink)
    } else {
        to_hsla(p.faint)
    };
    let btn = if active {
        let bg = to_hsla(p.accent_soft);
        let border = to_hsla(p.accent_line.composite_over(p.accent_soft));
        let fg = to_hsla(p.accent_ink);
        Button::new(id)
            .outline()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(border)
                    .foreground(fg)
                    .hover(bg)
                    .active(bg),
            )
            .bg(bg)
            .border_color(border)
            .text_color(fg)
    } else {
        let bg = to_hsla(p.surface);
        let hover_bg = to_hsla(p.hover.composite_over(p.surface));
        let border = to_hsla(p.line_control.composite_over(p.surface));
        let fg = to_hsla(p.ink);
        Button::new(id)
            .outline()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(bg)
                    .foreground(fg)
                    .hover(hover_bg)
                    .active(hover_bg),
            )
            .bg(bg)
            .border_color(border)
            .text_color(fg)
    };
    btn.xsmall()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .child(
            h_row()
                .gap(px(6.0))
                .children(dot_color.map(|col| {
                    div()
                        .size(px(7.0))
                        .rounded(px(999.0))
                        .flex_shrink_0()
                        .bg(col)
                }))
                .child(div().text_xs().child(label.into()))
                .child(
                    div()
                        .text_color(chev_fg)
                        .child(icon_xs(UiIcon::ChevronDown)),
                ),
        )
}

/// Unified single-select dropdown (`select_pill` trigger + `--overlay` popover with `menu_option`
/// items and trailing check mark), matching prototype `.select-pill` + `.popover`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn select_dropdown<T: Clone + PartialEq + 'static>(
    id_prefix: impl Into<SharedString>,
    current_label: impl Into<SharedString>,
    active_highlight: bool,
    menu_width_px: f32,
    options: Vec<(SharedString, T)>,
    current: T,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Popover {
    select_dropdown_with_dot(
        id_prefix,
        None,
        current_label,
        active_highlight,
        menu_width_px,
        options.into_iter().map(|(l, v)| (None, l, v)).collect(),
        current,
        on_select,
        cx,
    )
}

/// Lazy variant of [`select_dropdown`] that builds `options` only while the dropdown popover is open.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn select_dropdown_lazy<T: Clone + PartialEq + 'static>(
    id_prefix: impl Into<SharedString>,
    current_label: impl Into<SharedString>,
    active_highlight: bool,
    menu_width_px: f32,
    options_loader: impl Fn(&App) -> Vec<(SharedString, T)> + 'static,
    current: T,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Popover {
    let prefix: SharedString = id_prefix.into();
    let trigger = select_pill_with_dot(
        SharedString::from(format!("{prefix}-btn")),
        None,
        current_label,
        active_highlight,
        cx,
    );
    popover(SharedString::from(format!("{prefix}-pop")))
        .anchor(Anchor::TopRight)
        .trigger(trigger)
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let options = options_loader(pop_cx);
            let mut col = v_col().w(px(menu_width_px)).gap(px(2.0));
            for (idx, (label, val)) in options.iter().enumerate() {
                let sel = *val == current;
                let cb = on_select.clone();
                let picked = val.clone();
                let ph = pop_cx.entity().clone();
                let left = h_row()
                    .gap(px(6.0))
                    .flex_1()
                    .min_w_0()
                    .child(div().text_xs().truncate().child(label.clone()));
                col = col.child(
                    menu_option(
                        SharedString::from(format!("{prefix}-opt-{idx}")),
                        sel,
                        pop_cx,
                        move |_, window, cx| {
                            cb(picked.clone(), window, cx);
                            ph.update(cx, |s, cx| s.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(left)
                    .children(sel.then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent_ink))
                            .flex_shrink_0()
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            col
        })
}

/// Unified single-select dropdown with optional semantic color dots on the trigger and rows
/// (used for environment pickers, status pickers, etc.).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn select_dropdown_with_dot<T: Clone + PartialEq + 'static>(
    id_prefix: impl Into<SharedString>,
    trigger_dot: Option<Hsla>,
    current_label: impl Into<SharedString>,
    active_highlight: bool,
    menu_width_px: f32,
    options: Vec<(Option<Hsla>, SharedString, T)>,
    current: T,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Popover {
    let prefix: SharedString = id_prefix.into();
    let trigger = select_pill_with_dot(
        SharedString::from(format!("{prefix}-btn")),
        trigger_dot,
        current_label,
        active_highlight,
        cx,
    );
    popover(SharedString::from(format!("{prefix}-pop")))
        .anchor(Anchor::TopRight)
        .trigger(trigger)
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let mut col = v_col().w(px(menu_width_px)).gap(px(2.0));
            for (idx, (dot, label, val)) in options.iter().enumerate() {
                let sel = *val == current;
                let cb = on_select.clone();
                let picked = val.clone();
                let ph = pop_cx.entity().clone();
                let mut left = h_row().gap(px(6.0)).flex_1().min_w_0();
                if let Some(d) = *dot {
                    left = left.child(div().size(px(7.0)).rounded(px(999.0)).flex_shrink_0().bg(d));
                }
                left = left.child(div().text_xs().truncate().child(label.clone()));
                col = col.child(
                    menu_option(
                        SharedString::from(format!("{prefix}-opt-{idx}")),
                        sel,
                        pop_cx,
                        move |_, window, cx| {
                            cb(picked.clone(), window, cx);
                            ph.update(cx, |s, cx| s.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(left)
                    .children(sel.then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent_ink))
                            .flex_shrink_0()
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            col
        })
}

/// Bordered toggle filter chip with leading icon and crisp active state.
#[must_use]
pub fn filter_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Option<UiIcon>,
    active: bool,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let btn = if active {
        let bg = to_hsla(p.accent_soft);
        let border = to_hsla(p.accent_line.composite_over(p.accent_soft));
        let fg = to_hsla(p.accent_ink);
        Button::new(id)
            .outline()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(border)
                    .foreground(fg)
                    .hover(bg)
                    .active(bg),
            )
            .bg(bg)
            .border_color(border)
            .text_color(fg)
    } else {
        Button::new(id)
            .bg(to_hsla(p.pane))
            .text_color(to_hsla(p.ink_2))
    };
    let mut b = btn
        .xsmall()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .label(label);
    if let Some(g) = glyph {
        b = b.icon(icon_xs(g));
    }
    b
}

/// Full-width or rail-sized ghost button container suitable as a [`Popover::trigger`] with custom
/// inner child layout (avoids `Button::label`'s forced horizontal centering on sidebar rows).
#[must_use]
pub fn popover_trigger_btn(id: impl Into<ElementId>, content: impl IntoElement) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .rounded(px(7.0))
        .child(content)
}

/// Full-width ghost disclosure row button (`aria-expanded`, Tab-focusable, Enter/Space activatable).
#[must_use]
pub fn disclosure_row_btn(
    id: impl Into<ElementId>,
    expanded: bool,
    content: impl IntoElement,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let hover_bg = to_hsla(p.hover.composite_over(p.surface));
    let fg = to_hsla(p.ink);
    Button::new(id)
        .ghost()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(hover_bg),
        )
        .aria_expanded(expanded)
        .w_full()
        .h_auto()
        .px(px(16.0))
        .py(px(13.0))
        .rounded(px(0.0))
        .child(content)
}

/// Interactive warning-tinted compact pill button (Tab-focusable, Enter/Space activatable).
#[must_use]
pub fn warn_pill_btn(id: impl Into<ElementId>, content: impl IntoElement, cx: &App) -> Button {
    let p = palette(cx);
    let bg = to_hsla(p.warn_soft);
    let hover_bg = to_hsla(p.hover.composite_over(p.warn_soft));
    let fg = to_hsla(p.warn);
    Button::new(id)
        .ghost()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(bg)
                .foreground(fg)
                .hover(hover_bg)
                .active(hover_bg),
        )
        .bg(bg)
        .xsmall()
        .h(px(24.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .child(content)
}

/// Balanced 28x28 icon-only titlebar button with a centered 16px Lucide glyph, crisp theme-aware
/// hover/active highlight, and optional corner status dot (e.g. Global Proxy state).
///
/// Works seamlessly both as a direct button and as a [`Popover::trigger`].
#[must_use]
pub fn titlebar_icon_btn(
    id: impl Into<ElementId>,
    glyph: UiIcon,
    status_dot_color: Option<Hsla>,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let hover_bg = to_hsla(p.hover.composite_over(p.canvas));
    let active_bg = to_hsla(p.press.composite_over(p.canvas));
    let fg = to_hsla(p.ink_2);
    let ring = to_hsla(p.canvas);
    let inner = div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(icon_sized(glyph, Size::Size(px(16.0))))
        .children(status_dot_color.map(|col| {
            div()
                .absolute()
                .bottom(px(3.5))
                .right(px(3.5))
                .size(px(6.0))
                .rounded(px(99.0))
                .bg(col)
                .border_1()
                .border_color(ring)
        }));
    Button::new(id)
        .ghost()
        .custom(
            ButtonCustomVariant::new(cx)
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_bg)
                .active(active_bg),
        )
        .size(px(28.0))
        .px(px(0.0))
        .py(px(0.0))
        .rounded(px(7.0))
        .child(inner)
}

/// Balanced 28px titlebar switcher pill matching [`titlebar_icon_btn`] chrome (`--canvas` hover,
/// hairline border, 7px color dot + compact label + subtle chevron) for active Global Profiles
/// or custom outbound proxy indicators.
#[must_use]
pub fn titlebar_pill_btn(
    id: impl Into<ElementId>,
    dot_color: Option<Hsla>,
    label: impl Into<SharedString>,
    active: bool,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let (bg, border, fg, hover_bg) = if active {
        (
            to_hsla(p.accent_soft),
            to_hsla(p.accent_line.composite_over(p.accent_soft)),
            to_hsla(p.accent_ink),
            to_hsla(p.hover.composite_over(p.accent_soft)),
        )
    } else {
        (
            to_hsla(p.surface),
            to_hsla(p.line_strong.composite_over(p.canvas)),
            to_hsla(p.ink_2),
            to_hsla(p.hover.composite_over(p.surface)),
        )
    };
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
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .child(
            h_row()
                .gap(px(5.0))
                .children(dot_color.map(|col| {
                    div()
                        .size(px(7.0))
                        .rounded(px(999.0))
                        .flex_shrink_0()
                        .bg(col)
                }))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .max_w(px(136.0))
                        .truncate()
                        .child(label.into()),
                )
                .child(
                    div()
                        .text_color(to_hsla(p.faint))
                        .child(icon_xs(UiIcon::ChevronDown)),
                ),
        )
}

/// Compact pill button suitable for toolbars and [`Popover::trigger`].
#[must_use]
pub fn pill_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: Option<UiIcon>,
    active: bool,
) -> Button {
    let mut b = if active {
        Button::new(id).outline().xsmall().label(label)
    } else {
        Button::new(id).ghost().xsmall().label(label)
    };
    if let Some(g) = glyph {
        b = b.icon(icon_xs(g));
    }
    b
}

/// Circular icon-only action button (e.g., Chat composer Send / Stop).
#[must_use]
pub fn round_icon_btn(id: impl Into<ElementId>, glyph: UiIcon, tone: Tone) -> Button {
    let b = Button::new(id)
        .small()
        .rounded(px(999.0))
        .icon(icon_xs(glyph));
    match tone {
        Tone::Accent => b.primary(),
        Tone::Danger => b.danger(),
        _ => b.ghost(),
    }
}

/// Elevated card with a crisp 3px semantic top accent stripe (approval gates, cost pauses,
/// warning/danger callouts).
#[must_use]
pub fn top_accent_card(tone: Tone, cx: &App) -> Div {
    let p = palette(cx);
    let (stripe, bg, border) = match tone {
        Tone::Warning => (
            to_hsla(p.warn),
            to_hsla(p.surface),
            to_hsla(p.warn_line.composite_over(p.surface)),
        ),
        Tone::Danger => (
            to_hsla(p.bad),
            to_hsla(p.surface),
            to_hsla(p.bad_line.composite_over(p.surface)),
        ),
        Tone::Success => (
            to_hsla(p.ok),
            to_hsla(p.surface),
            to_hsla(p.ok_line.composite_over(p.surface)),
        ),
        Tone::Accent => (
            to_hsla(p.accent_mark),
            to_hsla(p.surface),
            to_hsla(p.accent_line.composite_over(p.surface)),
        ),
        Tone::Neutral => (
            to_hsla(p.line_strong.composite_over(p.surface)),
            to_hsla(p.surface),
            to_hsla(p.line_strong.composite_over(p.surface)),
        ),
    };
    v_col()
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow_sm()
        .child(div().w_full().h(px(3.0)).bg(stripe))
}

/// Compact inline key-value chip for metadata strips.
#[must_use]
pub fn kv_chip(label: impl Into<SharedString>, value: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    h_row()
        .gap(px(4.0))
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.sunken))
        .text_xs()
        .child(div().text_color(to_hsla(p.muted)).child(label.into()))
        .child(
            div()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .child(value.into()),
        )
}

/// Renders a compact, syntax-tinted unified diff preview (for tool call traces and file changes),
/// honoring global `Settings › Code & Editor` typography, line-height, and tab-width preferences.
#[must_use]
pub fn diff_lines_preview(text: &str, max_lines: usize, cx: &App) -> Div {
    let p = palette(cx);
    let cfg = super::code_editor::code_editor_config(cx);
    let code_px = f32::from(cfg.font_size_px);
    let tab_spaces = " ".repeat(usize::from(cfg.tab_size));
    let line_height = cfg.line_height_ratio();
    let mut box_el = v_col()
        .w_full()
        .rounded(px(6.0))
        .overflow_hidden()
        .bg(to_hsla(p.sunken))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.sunken)))
        .py(px(4.0))
        .font_family(cfg.font_family)
        .line_height(gpui_kit::relative(line_height));

    let mut count = 0usize;
    let total = text.lines().count();
    for line in text.lines().take(max_lines) {
        count += 1;
        let expanded = if line.contains('\t') {
            line.replace('\t', &tab_spaces)
        } else {
            line.to_owned()
        };
        let (row_bg, stripe, fg) = if line.starts_with('+') && !line.starts_with("+++") {
            (
                Some(to_hsla(p.diff_add_bg.composite_over(p.sunken))),
                Some(to_hsla(p.diff_add)),
                to_hsla(p.diff_add),
            )
        } else if line.starts_with('-') && !line.starts_with("---") {
            (
                Some(to_hsla(p.diff_del_bg.composite_over(p.sunken))),
                Some(to_hsla(p.diff_del)),
                to_hsla(p.diff_del),
            )
        } else if line.starts_with("@@") {
            (
                Some(to_hsla(p.accent_soft.composite_over(p.sunken))),
                None,
                to_hsla(p.accent_ink),
            )
        } else {
            (None, None, to_hsla(p.ink_2))
        };
        let mut row = div()
            .w_full()
            .px(px(10.0))
            .py(px(1.5))
            .text_size(px(code_px))
            .text_color(fg)
            .child(SharedString::from(expanded));
        if let Some(bg) = row_bg {
            row = row.bg(bg);
        }
        if let Some(bar) = stripe {
            row = row.border_l_2().border_color(bar).pl(px(8.0));
        }
        box_el = box_el.child(row);
    }
    if total > count {
        box_el = box_el.child(
            div()
                .px(px(10.0))
                .pt(px(4.0))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(format!("… +{} lines", total - count))),
        );
    }
    box_el
}

/// Renders a clean, line-bounded monospace code or log snippet with an optional source line-number
/// gutter and subtle top/bottom omission banners (used by expanded agent tool call traces),
/// honoring global `Settings › Code & Editor` typography, line numbers, line height, and tab width.
#[must_use]
pub fn code_lines_preview(
    lines: &[spanbay_desktop::state::CodePreviewLine],
    omitted_above_label: Option<String>,
    omitted_below_label: Option<String>,
    is_error: bool,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let cfg = super::code_editor::code_editor_config(cx);
    let code_px = f32::from(cfg.font_size_px);
    let tab_spaces = " ".repeat(usize::from(cfg.tab_size));
    let border = if is_error {
        to_hsla(p.bad_line.composite_over(p.pane))
    } else {
        to_hsla(p.line.composite_over(p.sunken))
    };
    let text_fg = if is_error {
        to_hsla(p.bad)
    } else {
        to_hsla(p.ink_2)
    };
    let has_gutter = cfg.line_numbers && lines.iter().any(|l| l.line_no.is_some());

    let mut box_el = v_col().w_full();

    if let Some(above) = omitted_above_label {
        box_el = box_el.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(4.0))
                .border_b_1()
                .border_color(border)
                .text_size(px(11.0))
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(above)),
        );
    }

    let line_height = cfg.line_height_ratio();
    let mut body = v_col()
        .w_full()
        .py(px(5.0))
        .font_family(cfg.font_family)
        .line_height(gpui_kit::relative(line_height));
    for line in lines {
        let expanded = if line.text.contains('\t') {
            line.text.replace('\t', &tab_spaces)
        } else {
            line.text.clone()
        };
        if has_gutter {
            let gutter_text = line.line_no.map_or_else(String::new, |n| n.to_string());
            body = body.child(
                h_row()
                    .w_full()
                    .items_start()
                    .py(px(1.5))
                    .child(
                        div()
                            .w(px(42.0))
                            .flex_shrink_0()
                            .pr(px(8.0))
                            .pl(px(6.0))
                            .border_r_1()
                            .border_color(border)
                            .text_right()
                            .text_size(px((code_px - 1.0).max(9.0)))
                            .text_color(to_hsla(p.faint))
                            .child(SharedString::from(gutter_text)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .text_size(px(code_px))
                            .text_color(text_fg)
                            .child(SharedString::from(expanded)),
                    ),
            );
        } else {
            body = body.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(1.5))
                    .text_size(px(code_px))
                    .text_color(text_fg)
                    .child(SharedString::from(expanded)),
            );
        }
    }
    box_el = box_el.child(body);

    if let Some(below) = omitted_below_label {
        box_el = box_el.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(border)
                .text_size(px(11.0))
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(below)),
        );
    }

    box_el
}
