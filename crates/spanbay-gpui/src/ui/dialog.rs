//! Unified window-level modal dialog rendered via GPUI `deferred(anchored)` so every dialog
//! across SpanBay covers the entire window (sidebar + page card) cleanly without clipping or
//! layout seams, and works both inside `Root` and standalone headless tests.

use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, ElementId, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, anchored, canvas, deferred, div, hsla, point, px, transparent_black,
};
use spanbay_desktop::shortcuts::contexts;
use spanbay_desktop::theme::RgbaColor;

use super::icons::UiIcon;
use super::primitives::{Tone, btn_icon, h_row, v_col};
use super::theme::{palette, to_hsla};
/// `base_width_px` (authored for a 1280px window) so dialogs scale naturally in fullscreen without
/// bloating compact confirmations or cramping large wizards.
#[must_use]
pub fn responsive_modal_bounds(base_width_px: f32, vp_w: f32, vp_h: f32) -> (f32, f32) {
    let max_card_w = (vp_w - 64.0).max(320.0);
    let card_w = if base_width_px <= 500.0 {
        let pct_w = vp_w * (base_width_px / 1280.0);
        pct_w
            .clamp(base_width_px, (base_width_px * 1.25).min(600.0))
            .min(max_card_w)
    } else {
        let ratio = (base_width_px / 1200.0).clamp(0.56, 0.76);
        let pct_w = vp_w * ratio;
        pct_w.clamp(base_width_px, 1140.0).min(max_card_w)
    };
    let max_card_h = (vp_h * 0.84).clamp(320.0, (vp_h - 64.0).max(320.0));
    (card_w, max_card_h)
}

/// Computes responsive viewport-percentage slide-over sheet width from a 1280px baseline so
/// right-hand drawers scale proportionally in fullscreen without becoming cramped or overly wide.
#[must_use]
pub fn responsive_sheet_width(base_width_px: f32, vp_w: f32) -> f32 {
    let max_w = (vp_w - 64.0).max(360.0);
    let ratio = (base_width_px / 1280.0).clamp(0.42, 0.56);
    (vp_w * ratio).clamp(base_width_px, 920.0).min(max_w)
}

/// Renders a full-window modal dialog anchored at `(0, 0)` spanning the entire window viewport.
///
/// - Clicking outside the dialog card triggers `on_close`.
/// - Card width and max height scale proportionally with viewport size (so fullscreen layouts keep
///   balanced proportions while smaller windows remain unclipped).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn modal_dialog(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog(
        id, title, None, width_px, body, footer, window, cx, on_close,
    )
}

/// Renders a full-window modal dialog tracking `focus` on its backdrop so callers can detect
/// whether focus remained inside any modal control (input, close icon, or footer buttons).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn modal_dialog_tracked(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog_inner(
        id.into(),
        title.into(),
        None,
        None,
        false,
        width_px,
        body,
        footer,
        Some(focus),
        window,
        cx,
        on_close,
    )
}

/// Renders a full-window modal dialog with a muted subtitle line below the title in the header.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn modal_dialog_with_subtitle(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog_inner(
        id.into(),
        title.into(),
        Some(subtitle.into()),
        None,
        true,
        width_px,
        body,
        footer,
        None,
        window,
        cx,
        on_close,
    )
}

/// Renders a full-window modal dialog with a subtitle while tracking `focus` on its backdrop.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn modal_dialog_with_subtitle_tracked(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog_inner(
        id.into(),
        title.into(),
        Some(subtitle.into()),
        None,
        true,
        width_px,
        body,
        footer,
        Some(focus),
        window,
        cx,
        on_close,
    )
}

/// Renders the prototype modal title status indicator (`.dot-warn` = `8x7px` solid filled
/// triangle; `.dot-bad` = `7x7px` solid filled 45°-rotated diamond; `.dot-ok` = `7x7px` circle).
#[must_use]
fn dialog_title_dot(tone: Tone, cx: &App) -> Option<AnyElement> {
    let p = palette(cx);
    match tone {
        Tone::Warning => {
            let col: Hsla = to_hsla(p.warn);
            Some(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let ox = bounds.origin.x;
                        let oy = bounds.origin.y;
                        let w = bounds.size.width;
                        let h = bounds.size.height;
                        let mut pb = PathBuilder::fill();
                        pb.move_to(point(ox + w * 0.5, oy));
                        pb.line_to(point(ox + w, oy + h));
                        pb.line_to(point(ox, oy + h));
                        pb.line_to(point(ox + w * 0.5, oy));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, col);
                        }
                    },
                )
                .w(px(8.0))
                .h(px(7.0))
                .flex_shrink_0()
                .into_any_element(),
            )
        }
        Tone::Danger => {
            let col: Hsla = to_hsla(p.bad);
            Some(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let ox = bounds.origin.x;
                        let oy = bounds.origin.y;
                        let w = bounds.size.width;
                        let h = bounds.size.height;
                        let mut pb = PathBuilder::fill();
                        pb.move_to(point(ox + w * 0.5, oy));
                        pb.line_to(point(ox + w, oy + h * 0.5));
                        pb.line_to(point(ox + w * 0.5, oy + h));
                        pb.line_to(point(ox, oy + h * 0.5));
                        pb.line_to(point(ox + w * 0.5, oy));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, col);
                        }
                    },
                )
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .into_any_element(),
            )
        }
        Tone::Success => Some(
            div()
                .size(px(7.0))
                .rounded(px(999.0))
                .bg(to_hsla(p.ok))
                .flex_shrink_0()
                .into_any_element(),
        ),
        Tone::Accent | Tone::Neutral => None,
    }
}

/// Renders a centered modal dialog with an optional semantic 3px top accent stripe and title
/// status indicator (`.dialog-box.warn` / `.dialog-box.danger`).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn toned_modal_dialog(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    tone: Option<Tone>,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog_inner(
        id.into(),
        title.into(),
        None,
        tone,
        false,
        width_px,
        body,
        footer,
        None,
        window,
        cx,
        on_close,
    )
}

#[allow(clippy::too_many_arguments)]
fn toned_modal_dialog_inner(
    id_s: SharedString,
    title: SharedString,
    subtitle: Option<SharedString>,
    tone: Option<Tone>,
    fixed_width: bool,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    focus: Option<&FocusHandle>,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let vp = window.viewport_size();
    let (resp_w, max_card_h) =
        responsive_modal_bounds(width_px, f32::from(vp.width), f32::from(vp.height));
    let card_w = if tone.is_some() || fixed_width {
        width_px.min((f32::from(vp.width) - 64.0).max(320.0))
    } else {
        resp_w
    };
    let on_close_btn = on_close.clone();

    let backdrop_id: ElementId = SharedString::from(format!("{id_s}-backdrop")).into();
    let card_id: ElementId = SharedString::from(format!("{id_s}-card")).into();
    let close_id: ElementId = SharedString::from(format!("{id_s}-close")).into();

    let toned = tone.is_some();
    let stripe_color = match tone {
        Some(Tone::Warning) => Some(to_hsla(p.warn)),
        Some(Tone::Danger) => Some(to_hsla(p.bad)),
        Some(Tone::Success) => Some(to_hsla(p.ok)),
        Some(Tone::Accent) => Some(to_hsla(p.accent_mark)),
        Some(Tone::Neutral) | None => None,
    };
    let title_dot = tone.and_then(|t| dialog_title_dot(t, cx));
    let title_text = div()
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(to_hsla(p.ink))
        .truncate()
        .child(title);
    let title_row: AnyElement = if toned {
        h_row()
            .min_w_0()
            .gap(px(8.0))
            .children(title_dot)
            .child(title_text.text_size(px(15.0)))
            .into_any_element()
    } else {
        title_text.text_sm().into_any_element()
    };
    let title_el: AnyElement = if let Some(sub) = subtitle.filter(|s| !s.is_empty()) {
        v_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.0))
            .child(title_row)
            .child(div().text_xs().text_color(to_hsla(p.muted)).child(sub))
            .into_any_element()
    } else {
        title_row
    };
    let footer_surface = if toned { p.surface_2 } else { p.pane };

    let close_btn: AnyElement = if toned {
        let close_hover_bg = to_hsla(p.hover.composite_over(p.overlay));
        let close_fg = to_hsla(p.muted);
        let close_hover_fg = to_hsla(p.ink);
        div()
            .id(close_id)
            .size(px(26.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(15.0))
            .line_height(px(15.0))
            .text_color(close_fg)
            .hover(move |s| s.bg(close_hover_bg).text_color(close_hover_fg))
            .on_click(on_close_btn)
            .child("×")
            .into_any_element()
    } else {
        btn_icon(close_id, UiIcon::Close)
            .on_click(on_close_btn)
            .into_any_element()
    };

    let card_r = if toned { 14.0 } else { 12.0 };
    let inner_r = card_r - 1.0;
    let mut inner_box = v_col()
        .w_full()
        .max_h(px(max_card_h - 2.0))
        .rounded(px(inner_r))
        .overflow_hidden()
        .bg(to_hsla(p.overlay));
    if toned {
        let top_highlight = if p.is_dark {
            hsla(0.0, 0.0, 1.0, 0.075)
        } else {
            hsla(0.0, 0.0, 1.0, 0.70)
        };
        inner_box = inner_box.shadow(vec![
            BoxShadow::new(px(0.0), px(1.0), top_highlight)
                .blur_radius(px(0.0))
                .spread_radius(px(0.0))
                .inset(),
        ]);
    }
    let card_el = div()
        .id(card_id)
        .w(px(card_w))
        .max_h(px(max_card_h))
        .p(px(1.0))
        .rounded(px(card_r))
        .bg(to_hsla(p.line_strong.composite_over(p.overlay)))
        .shadow_xl()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            inner_box
                .children(stripe_color.map(|col| {
                    div()
                        .w_full()
                        .h(px(3.0))
                        .flex_shrink_0()
                        .rounded_t(px(inner_r))
                        .bg(col)
                }))
                .child(
                    h_row()
                        .w_full()
                        .flex_shrink_0()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(18.0))
                        .py(px(if toned { 14.0 } else { 13.0 }))
                        .bg(transparent_black())
                        .border_b_1()
                        .border_color(to_hsla(p.line.composite_over(p.overlay)))
                        .child(title_el)
                        .child(close_btn),
                )
                .child(
                    v_col()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .px(px(18.0))
                        .py(px(if toned { 16.0 } else { 18.0 }))
                        .bg(to_hsla(p.overlay))
                        .child(body),
                )
                .child(
                    h_row()
                        .w_full()
                        .flex_shrink_0()
                        .justify_end()
                        .gap(px(8.0))
                        .px(px(18.0))
                        .py(px(12.0))
                        .rounded_b(px(inner_r))
                        .bg(to_hsla(footer_surface))
                        .border_t_1()
                        .border_color(to_hsla(p.line.composite_over(footer_surface)))
                        .child(footer),
                ),
        );
    let mut backdrop = div()
        .id(backdrop_id)
        .key_context(contexts::APP_MODAL_OVERLAY)
        .occlude()
        .w(vp.width)
        .h(vp.height)
        .bg(if toned {
            to_hsla(RgbaColor::rgba(10, 14, 22, 0.48))
        } else {
            to_hsla(p.scrim)
        })
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .on_click(on_close)
        .child(card_el);
    if let Some(fh) = focus {
        backdrop = backdrop.track_focus(fh);
    }
    deferred(anchored().position(point(px(0.0), px(0.0))).child(backdrop))
        .with_priority(10)
        .into_any_element()
}

/// MCP confirmation card with borderless rounded fills and a clipped 3px accent stripe.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn mcp_modal_dialog(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    tone: Tone,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let vp = window.viewport_size();
    let id = id.into();
    let (_, max_h) = responsive_modal_bounds(width_px, f32::from(vp.width), f32::from(vp.height));
    let width = width_px.min((f32::from(vp.width) - 64.0).max(320.0));
    let border = to_hsla(p.line_strong.composite_over(p.overlay));
    let stripe_color = to_hsla(match tone {
        Tone::Warning => p.warn,
        Tone::Danger => p.bad,
        Tone::Success => p.ok,
        Tone::Accent => p.accent_mark,
        Tone::Neutral => p.line_strong.composite_over(p.overlay),
    });
    let close = on_close.clone();
    let close_fg = to_hsla(p.muted);
    let hover_bg = to_hsla(p.hover.composite_over(p.overlay));
    let hover_fg = to_hsla(p.ink);
    let header = h_row()
        .w_full()
        .flex_shrink_0()
        .justify_between()
        .gap(px(12.0))
        .px(px(18.0))
        .py(px(14.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.overlay)))
        .child(
            h_row()
                .min_w_0()
                .gap(px(8.0))
                .children(dialog_title_dot(tone, cx))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(title.into()),
                ),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-close")))
                .size(px(26.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(15.0))
                .line_height(px(15.0))
                .text_color(close_fg)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .on_click(close)
                .child("×"),
        );
    // Nested borderless fills avoid the renderer's rounded-border corner artifacts.
    let inner = v_col()
        .w_full()
        .max_h(px(max_h - 2.0))
        .rounded(px(13.0))
        .overflow_hidden()
        .bg(to_hsla(p.overlay))
        .child(header)
        .child(
            v_col()
                .w_full()
                .flex_1()
                .min_h_0()
                .px(px(18.0))
                .py(px(16.0))
                .child(body),
        )
        .child(
            div()
                .w_full()
                .h(px(1.0))
                .flex_shrink_0()
                .bg(to_hsla(p.line.composite_over(p.surface_2))),
        )
        .child(
            h_row()
                .w_full()
                .flex_shrink_0()
                .justify_end()
                .gap(px(8.0))
                .px(px(18.0))
                .py(px(12.0))
                .rounded_b(px(13.0))
                .bg(to_hsla(p.surface_2))
                .child(footer),
        );
    let stripe = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let rounded =
                gpui_kit::Bounds::new(bounds.origin, gpui_kit::size(bounds.size.width, px(28.0)));
            window.with_content_mask(Some(gpui_kit::ContentMask { bounds }), |window| {
                window.paint_quad(gpui_kit::fill(rounded, stripe_color).corner_radii(px(14.0)));
            });
        },
    )
    .absolute()
    .top(px(0.0))
    .left(px(0.0))
    .right(px(0.0))
    .h(px(3.0));
    let card = v_col()
        .id(SharedString::from(format!("{id}-card")))
        .relative()
        .w(px(width))
        .max_h(px(max_h))
        .p(px(1.0))
        .rounded(px(14.0))
        .bg(border)
        .shadow_xl()
        .text_size(px(13.0))
        .font_weight(gpui_kit::FontWeight::NORMAL)
        .line_height(gpui_kit::relative(1.45))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(inner)
        .child(stripe);
    deferred(
        anchored().position(point(px(0.0), px(0.0))).child(
            div()
                .id(SharedString::from(format!("{id}-backdrop")))
                .key_context(contexts::APP_MODAL_OVERLAY)
                .occlude()
                .w(vp.width)
                .h(vp.height)
                .bg(to_hsla(RgbaColor::rgba(10, 14, 22, 0.48)))
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .on_click(on_close)
                .child(card),
        ),
    )
    .with_priority(10)
    .into_any_element()
}

/// Computes responsive viewport-percentage modal dimensions for large full-canvas modals
/// (e.g. the 90% Workflow Monitor overlay).
#[must_use]
fn viewport_modal_bounds(width_ratio: f32, height_ratio: f32, vp_w: f32, vp_h: f32) -> (f32, f32) {
    let max_w = (vp_w - 32.0).max(360.0);
    let max_h = (vp_h - 32.0).max(320.0);
    let w = (vp_w * width_ratio.clamp(0.4, 0.96)).clamp(840.0_f32.min(max_w), max_w);
    let h = (vp_h * height_ratio.clamp(0.4, 0.96)).clamp(560.0_f32.min(max_h), max_h);
    (w, h)
}

/// Renders a spacious viewport-proportional modal overlay anchored over the entire application
/// window (used for the 90% Workflow Monitor modal), with custom header/body/footer slots.
///
/// Clicking the outer scrim backdrop invokes `on_close`.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn viewport_modal(
    id: impl Into<SharedString>,
    width_ratio: f32,
    height_ratio: f32,
    header: AnyElement,
    body: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let p = palette(cx);
    let vp = window.viewport_size();
    let id_s: SharedString = id.into();
    let (card_w, card_h) = viewport_modal_bounds(
        width_ratio,
        height_ratio,
        f32::from(vp.width),
        f32::from(vp.height),
    );
    let backdrop_id: ElementId = SharedString::from(format!("{id_s}-backdrop")).into();
    let card_id: ElementId = SharedString::from(format!("{id_s}-card")).into();

    let card_el = div()
        .id(card_id)
        .w(px(card_w))
        .h(px(card_h))
        .rounded(px(12.0))
        .shadow_xl()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            v_col()
                .size_full()
                .rounded(px(12.0))
                .overflow_hidden()
                .bg(to_hsla(p.surface))
                .border_1()
                .border_color(to_hsla(p.line_strong.composite_over(p.surface)))
                .child(header)
                .child(v_col().w_full().flex_1().min_h_0().child(body))
                .child(footer),
        );

    deferred(
        anchored().position(point(px(0.0), px(0.0))).child(
            div()
                .id(backdrop_id)
                .key_context(contexts::APP_MODAL_OVERLAY)
                .occlude()
                .w(vp.width)
                .h(vp.height)
                .bg(to_hsla(p.scrim))
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .on_click(on_close)
                .child(card_el),
        ),
    )
    .with_priority(10)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{responsive_modal_bounds, responsive_sheet_width, viewport_modal_bounds};

    #[test]
    fn viewport_modal_uses_ninety_percent_and_clamps_safely() {
        let (w, h) = viewport_modal_bounds(0.90, 0.90, 1280.0, 800.0);
        assert!((w - 1152.0).abs() < 1.0);
        assert!((h - 720.0).abs() < 1.0);
        let (sw, sh) = viewport_modal_bounds(0.90, 0.90, 600.0, 480.0);
        assert!(sw <= 568.0);
        assert!(sh <= 448.0);
    }

    #[test]
    fn modal_bounds_scale_proportionally_in_fullscreen_and_clamp_safely() {
        // Large workspace modal (760px baseline): grows proportionally on 1728px / 1920px fullscreen
        // and lifts height beyond the legacy 660px ceiling.
        let (w_1280, h_1280) = responsive_modal_bounds(760.0, 1280.0, 800.0);
        let (w_1728, h_1728) = responsive_modal_bounds(760.0, 1728.0, 1080.0);
        let (w_1920, h_1920) = responsive_modal_bounds(760.0, 1920.0, 1080.0);
        let (w_2560, h_2560) = responsive_modal_bounds(760.0, 2560.0, 1440.0);

        assert!((760.0..900.0).contains(&w_1280));
        assert!(w_1728 > w_1280 && w_1728 >= 1050.0);
        assert!((w_1920 - 1140.0).abs() < 0.5);
        assert!((w_2560 - 1140.0).abs() < 0.5);
        assert!((h_1280 - 672.0).abs() < 0.5);
        assert!(h_1728 > 850.0 && (h_1920 - 907.2).abs() < 0.5);
        assert!(h_2560 > 1100.0);

        // Compact confirmation modal (440px baseline): grows gently without overstretching.
        let (cw_1280, _) = responsive_modal_bounds(440.0, 1280.0, 800.0);
        let (cw_1920, _) = responsive_modal_bounds(440.0, 1920.0, 1080.0);
        assert!((cw_1280 - 440.0).abs() < 0.5);
        assert!(cw_1920 > cw_1280 && cw_1920 <= 550.5);

        // Narrow window guard: never overflows viewport margins.
        let (nw, nh) = responsive_modal_bounds(760.0, 680.0, 500.0);
        assert!((nw - 616.0).abs() < 0.5);
        assert!(nh <= 436.0);
    }

    #[test]
    fn sheet_width_scales_proportionally_across_viewports() {
        let s_1280 = responsive_sheet_width(640.0, 1280.0);
        let s_1728 = responsive_sheet_width(640.0, 1728.0);
        let s_2560 = responsive_sheet_width(640.0, 2560.0);
        let s_narrow = responsive_sheet_width(640.0, 600.0);

        assert!((s_1280 - 640.0).abs() < 0.5);
        assert!(s_1728 > s_1280 && s_1728 >= 860.0);
        assert!((s_2560 - 920.0).abs() < 0.5);
        assert!((s_narrow - 536.0).abs() < 0.5);
    }
}
