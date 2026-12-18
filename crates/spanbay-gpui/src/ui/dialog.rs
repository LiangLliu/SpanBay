//! Unified window-level modal dialog rendered via GPUI `deferred(anchored)` so every dialog
//! across SpanBay covers the entire window (sidebar + page card) cleanly without clipping or
//! layout seams, and works both inside `Root` and standalone headless tests.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::component::{ElementExt as _, FocusTrapElement as _};
use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, Div, ElementId, FocusHandle, Global, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, WindowId,
    anchored, canvas, deferred, div, point, px, transparent_black,
};
use spanbay_desktop::shortcuts::contexts;

use super::icons::UiIcon;
use super::primitives::{Tone, btn_danger, btn_icon, btn_secondary, h_row, v_col};
use super::theme::{palette, to_hsla, ui_px};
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
struct ModalDialogSpec<'a> {
    id: SharedString,
    title: SharedString,
    subtitle: Option<SharedString>,
    tone: Option<Tone>,
    initial: DialogFocus,
    fixed_width: bool,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    focus: Option<&'a FocusHandle>,
}

#[expect(
    clippy::too_many_arguments,
    reason = "modal dialog builder takes id, title, width, body/footer slots, window, and close callback"
)]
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
        id,
        title,
        None,
        DialogFocus::Primary,
        width_px,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

/// Renders a full-window modal dialog tracking `focus` on its backdrop so callers can detect
/// whether focus remained inside any modal control (input, close icon, or footer buttons).
#[expect(
    clippy::too_many_arguments,
    reason = "tracked modal dialog builder takes id, title, focus policy, width, body/footer slots, focus handle, window, and close callback"
)]
#[must_use]
pub fn modal_dialog_tracked(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    initial: DialogFocus,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    focus: &FocusHandle,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog_inner(
        ModalDialogSpec {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            tone: None,
            initial,
            fixed_width: false,
            width_px,
            body,
            footer,
            focus: Some(focus),
        },
        window,
        cx,
        on_close,
    )
}

/// Renders a full-window modal dialog with a subtitle while tracking `focus` on its backdrop.
#[expect(
    clippy::too_many_arguments,
    reason = "subtitle modal dialog builder takes id, title, subtitle, width, body/footer slots, focus handle, window, and close callback"
)]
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
        ModalDialogSpec {
            id: id.into(),
            title: title.into(),
            subtitle: Some(subtitle.into()),
            tone: None,
            initial: DialogFocus::Primary,
            fixed_width: true,
            width_px,
            body,
            footer,
            focus: Some(focus),
        },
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
/// status indicator (`.dialog-box.warn` / `.dialog-box.danger`). `initial` is chosen by whether
/// the action is risky, not by the tone.
#[expect(
    clippy::too_many_arguments,
    reason = "toned modal dialog builder takes id, title, tone, focus policy, width, body/footer slots, window, and close callback"
)]
#[must_use]
pub fn toned_modal_dialog(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    tone: Option<Tone>,
    initial: DialogFocus,
    width_px: f32,
    body: AnyElement,
    footer: AnyElement,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    toned_modal_dialog_inner(
        ModalDialogSpec {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            tone,
            initial,
            fixed_width: false,
            width_px,
            body,
            footer,
            focus: None,
        },
        window,
        cx,
        on_close,
    )
}

/// Renders a danger confirmation modal with Cancel focused first and a destructive confirm button.
#[expect(
    clippy::too_many_arguments,
    reason = "danger confirmation dialog builder takes ids, labels, width, body, window, and cancel/confirm callbacks"
)]
#[must_use]
pub fn danger_confirm_modal(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    width_px: f32,
    body: AnyElement,
    cancel_id: impl Into<ElementId>,
    cancel_label: impl Into<SharedString>,
    confirm_id: impl Into<ElementId>,
    confirm_label: impl Into<SharedString>,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_cancel = on_close.clone();
    let footer = h_row()
        .gap(px(8.0))
        .child(btn_secondary(cancel_id, cancel_label).on_click(on_cancel))
        .child(btn_danger(confirm_id, confirm_label).on_click(on_confirm))
        .into_any_element();
    toned_modal_dialog(
        id,
        title,
        Some(Tone::Danger),
        DialogFocus::Cancel,
        width_px,
        body,
        footer,
        window,
        cx,
        on_close,
    )
}

fn toned_modal_dialog_inner(
    spec: ModalDialogSpec<'_>,
    window: &Window,
    cx: &App,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let ModalDialogSpec {
        id: id_s,
        title,
        subtitle,
        tone,
        initial,
        fixed_width,
        width_px,
        body,
        footer,
        focus,
    } = spec;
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
            .child(title_text.text_size(ui_px(15.0)))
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
            .text_size(ui_px(15.0))
            .line_height(ui_px(15.0))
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
        let top_highlight = to_hsla(p.overlay_highlight);
        inner_box = inner_box.shadow(vec![
            BoxShadow::new(px(0.0), px(1.0), top_highlight)
                .blur_radius(px(0.0))
                .spread_radius(px(0.0))
                .inset(),
        ]);
    }
    let build = move |content: &FocusHandle| {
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
                        // The content (body and footer) is where the initial focus lands, so the
                        // header's close button is never the "first" or "last" control.
                        v_col()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .track_focus(content)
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
                    ),
            );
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
            .p(px(24.0))
            .on_click(on_close)
            .child(card_el)
    };
    DialogLayer {
        id: id_s,
        backdrop: Box::new(build),
        initial_scope: InitialScope::Content,
        focus: focus.cloned(),
        initial,
    }
    .into_any_element()
}

/// Where keyboard focus lands when a dialog opens. Footers put Cancel first and
/// the primary action last, so `Cancel` is the first control and `Primary` the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogFocus {
    /// Destructive / irreversible / risky confirmations: start on Cancel.
    Cancel,
    /// Ordinary dialogs: start on the primary action.
    Primary,
}

/// Window-level layer of every modal: takes focus when it opens, keeps Tab/Shift-Tab inside via
/// the Root focus trap, and gives focus back to the opener when it closes unless
/// focus moved on. With several dialogs stacked only the topmost one claims focus.
#[derive(IntoElement)]
struct DialogLayer {
    id: SharedString,
    /// Builds the backdrop, given the handle to track on the dialog's content.
    backdrop: BuildBackdrop,
    /// Where the initial focus is searched.
    initial_scope: InitialScope,
    /// Caller-owned container handle; otherwise one is kept in keyed element state.
    focus: Option<FocusHandle>,
    initial: DialogFocus,
}

/// Builds a dialog's backdrop, given the handle to track on its content.
type BuildBackdrop = Box<dyn FnOnce(&FocusHandle) -> Stateful<Div>>;

/// Where a dialog's initial focus is searched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InitialScope {
    /// Body and footer only: the header's close button is no first or last control.
    Content,
    /// The whole dialog, header controls included.
    Container,
}

/// Keyed per-dialog focus state; its release (dialog no longer rendered) restores the opener.
struct DialogFocusState {
    container: FocusHandle,
    /// Tracked on the body and footer of a dialog with [`InitialScope::Content`].
    content: FocusHandle,
    /// The container the dialog was last drawn with: the caller's handle or `container`.
    mounted: Rc<RefCell<Option<FocusHandle>>>,
    /// Initial focus already happened; later re-entry follows the Tab direction instead.
    opened: Rc<Cell<bool>>,
}

/// One dialog painted this frame, in paint order (last = topmost).
struct DialogFocusRequest {
    window: WindowId,
    container: FocusHandle,
    /// Where the initial focus goes: the content handle or the container.
    initial: FocusHandle,
    opened: Rc<Cell<bool>>,
    first: bool,
}

/// Dialogs registered during the current frame; drained once after the frame is drawn.
#[derive(Default)]
struct DialogStack(RefCell<Vec<DialogFocusRequest>>);

impl Global for DialogStack {}

/// Runs after a frame with dialogs: only the topmost dialog may pull focus in, and only when
/// focus is outside it (or parked on its container before its first focus).
fn resolve_dialog_focus(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let top = cx.try_global::<DialogStack>().and_then(|stack| {
        let mut list = stack.0.borrow_mut();
        let mut top = None;
        list.retain(|req| {
            if req.window == id {
                top = Some((
                    req.container.clone(),
                    req.initial.clone(),
                    Rc::clone(&req.opened),
                    req.first,
                ));
                false
            } else {
                true
            }
        });
        top
    });
    let Some((container, initial, opened, first)) = top else {
        return;
    };
    let inside = container.contains_focused(window, cx) && !container.is_focused(window);
    if inside || (container.is_focused(window) && opened.get()) {
        opened.set(true);
        return;
    }
    if opened.get() {
        // Focus left the open dialog: it comes back in from the Tab direction.
        focus_into(&container, !window.modifiers().shift, window, cx);
    } else {
        focus_into(&initial, first, window, cx);
        // Nothing to focus in the content: any control of the dialog will do.
        if initial.is_focused(window) || !initial.contains_focused(window, cx) {
            focus_into(&container, first, window, cx);
        }
    }
    opened.set(true);
}

impl RenderOnce for DialogLayer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            SharedString::from(format!("{}-focus", self.id)),
            cx,
            |window, cx| {
                let opener = window.focused(cx);
                let win = window.window_handle();
                cx.on_release(move |state: &mut DialogFocusState, cx| {
                    let Some(opener) = opener else {
                        return;
                    };
                    // The handles focus may be parked on when the dialog goes: the container it
                    // was drawn with (the caller's, when given) and its content.
                    let parked = [state.mounted.borrow().clone(), Some(state.content.clone())];
                    cx.defer(move |cx| {
                        let _ = win.update(cx, |_, window, cx| {
                            let current = window.focused(cx);
                            if current.is_none() || parked.contains(&current) {
                                opener.focus(window, cx);
                            }
                        });
                    });
                })
                .detach();
                DialogFocusState {
                    container: cx.focus_handle(),
                    content: cx.focus_handle(),
                    mounted: Rc::default(),
                    opened: Rc::default(),
                }
            },
        );
        let (keyed_container, content, mounted, opened) = {
            let s = state.read(cx);
            (
                s.container.clone(),
                s.content.clone(),
                Rc::clone(&s.mounted),
                Rc::clone(&s.opened),
            )
        };
        let container = self.focus.unwrap_or(keyed_container);
        *mounted.borrow_mut() = Some(container.clone());
        let request_container = container.clone();
        let initial_focus = match self.initial_scope {
            InitialScope::Content => content.clone(),
            InitialScope::Container => container.clone(),
        };
        let first = self.initial == DialogFocus::Cancel;
        let trap_id = SharedString::from(format!("{}-trap", self.id));
        let backdrop = (self.backdrop)(&content)
            .on_prepaint(move |_, window, cx| {
                if !cx.has_global::<DialogStack>() {
                    cx.set_global(DialogStack::default());
                }
                let window_id = window.window_handle().window_id();
                let stack = cx.global::<DialogStack>();
                let schedule = !stack.0.borrow().iter().any(|r| r.window == window_id);
                stack.0.borrow_mut().push(DialogFocusRequest {
                    window: window_id,
                    container: request_container,
                    initial: initial_focus,
                    opened,
                    first,
                });
                // Resolved once per frame after drawing, when every dialog has registered and
                // this frame's tab stops exist; no extra frames are scheduled.
                if schedule {
                    window.defer(cx, resolve_dialog_focus);
                }
            })
            .tab_group()
            .focus_trap(trap_id, &container);
        deferred(anchored().position(point(px(0.0), px(0.0))).child(backdrop)).with_priority(10)
    }
}

/// Moves focus to the first (or last) tab stop inside `container`; stays on the container when
/// nothing inside is reachable.
fn focus_into(container: &FocusHandle, first: bool, window: &mut Window, cx: &mut App) {
    if container.contains_focused(window, cx) && !container.is_focused(window) {
        return;
    }
    container.focus(window, cx);
    let mut visited = Vec::new();
    loop {
        if first {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        if container.contains_focused(window, cx) && !container.is_focused(window) {
            return;
        }
        let focused = window.focused(cx);
        if visited.contains(&focused) {
            container.focus(window, cx);
            return;
        }
        visited.push(focused);
    }
}

/// MCP confirmation card with borderless rounded fills and a clipped 3px accent stripe.
#[expect(
    clippy::too_many_arguments,
    reason = "MCP modal dialog builder takes id, title, tone, width, body/footer slots, window, and close callback"
)]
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
                        .text_size(ui_px(15.0))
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
                .text_size(ui_px(15.0))
                .line_height(ui_px(15.0))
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
        .text_size(ui_px(13.0))
        .font_weight(gpui_kit::FontWeight::NORMAL)
        .line_height(gpui_kit::relative(1.45))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(inner)
        .child(stripe);
    let backdrop = div()
        .id(SharedString::from(format!("{id}-backdrop")))
        .key_context(contexts::APP_MODAL_OVERLAY)
        .occlude()
        .w(vp.width)
        .h(vp.height)
        .bg(to_hsla(p.scrim))
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .on_click(on_close)
        .child(card);
    DialogLayer {
        id,
        backdrop: Box::new(move |_: &FocusHandle| backdrop),
        initial_scope: InitialScope::Container,
        focus: None,
        // Both MCP dialogs confirm risky actions (run a stdio command, delete a server).
        initial: DialogFocus::Cancel,
    }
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
#[expect(
    clippy::too_many_arguments,
    reason = "viewport modal builder takes id, width/height ratios, header/body/footer slots, window, and close callback"
)]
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

    let backdrop = div()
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
        .child(card_el);
    DialogLayer {
        id: id_s,
        backdrop: Box::new(move |_: &FocusHandle| backdrop),
        initial_scope: InitialScope::Container,
        focus: None,
        // Full-canvas monitor: start on its first control.
        initial: DialogFocus::Cancel,
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{responsive_modal_bounds, responsive_sheet_width, viewport_modal_bounds};

    /// Only the safety invariant is pinned: a narrow window never pushes a modal or sheet past its
    /// viewport margins. The proportions themselves are design tuning.
    #[test]
    fn modals_and_sheets_never_overflow_a_narrow_viewport() {
        let (sw, sh) = viewport_modal_bounds(0.90, 0.90, 600.0, 480.0);
        assert!(sw <= 568.0 && sh <= 448.0);
        let (nw, nh) = responsive_modal_bounds(760.0, 680.0, 500.0);
        assert!(nw <= 616.5 && nh <= 436.0);
        assert!(responsive_sheet_width(640.0, 600.0) <= 536.5);
    }

    #[cfg(feature = "test-support")]
    mod focus {
        use super::super::{DialogFocus, toned_modal_dialog};
        use crate::bridge::CoreBridge;
        use gpui_kit::{
            AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement,
            ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window,
            div,
        };
        use spanbay_desktop::runtime::DesktopRuntime;
        use std::sync::Arc;

        /// Up to two stacked dialogs, each with a Cancel-like first and Primary-like last stop.
        struct Harness {
            lower: [FocusHandle; 2],
            upper: Option<[FocusHandle; 2]>,
            lower_focus: DialogFocus,
        }

        fn stops(handles: &[FocusHandle; 2]) -> AnyElement {
            div()
                .child(div().track_focus(&handles[0]).size_4())
                .child(div().track_focus(&handles[1]).size_4())
                .into_any_element()
        }

        impl Render for Harness {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let mut root = div().size_full().child(toned_modal_dialog(
                    "lower",
                    "Lower",
                    None,
                    self.lower_focus,
                    400.0,
                    stops(&self.lower),
                    div().into_any_element(),
                    window,
                    cx,
                    |_, _, _| {},
                ));
                if let Some(upper) = &self.upper {
                    root = root.child(toned_modal_dialog(
                        "upper",
                        "Upper",
                        None,
                        DialogFocus::Cancel,
                        400.0,
                        stops(upper),
                        div().into_any_element(),
                        window,
                        cx,
                        |_, _, _| {},
                    ));
                }
                root
            }
        }

        fn setup(cx: &mut TestAppContext) -> Arc<DesktopRuntime> {
            let rt = Arc::new(DesktopRuntime::open_in_memory().expect("memory runtime"));
            cx.update(|cx| {
                gpui_kit::init(cx);
                cx.set_global(CoreBridge::new(Arc::clone(&rt)));
                crate::ui::apply_palette(
                    spanbay_desktop::theme::PaletteId::Ming,
                    false,
                    &rt.state().settings().appearance,
                    cx,
                );
            });
            rt
        }

        fn frame(visual: &mut VisualTestContext) {
            visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            visual.run_until_parked();
        }

        fn stop_handles(cx: &mut gpui_kit::App) -> [FocusHandle; 2] {
            [
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ]
        }

        #[gpui_kit::test]
        fn initial_focus_follows_risk_not_tone(cx: &mut TestAppContext) {
            let rt = setup(cx);
            for (initial, expect) in [(DialogFocus::Cancel, 0), (DialogFocus::Primary, 1)] {
                let (view, visual) = cx.add_window_view(|_, cx| Harness {
                    lower: stop_handles(cx),
                    upper: None,
                    lower_focus: initial,
                });
                for _ in 0..3 {
                    frame(visual);
                }
                visual.update(|window, cx| {
                    let h = view.read(cx).lower[expect].clone();
                    assert!(h.is_focused(window), "{initial:?} must focus stop {expect}");
                });
            }
            rt.shutdown_blocking();
        }

        #[gpui_kit::test]
        fn stacked_dialogs_do_not_fight_over_focus(cx: &mut TestAppContext) {
            let rt = setup(cx);
            let (view, visual) = cx.add_window_view(|_, cx| Harness {
                lower: stop_handles(cx),
                upper: None,
                lower_focus: DialogFocus::Primary,
            });
            frame(visual);
            view.update(visual, |h, cx| {
                h.upper = Some(stop_handles(cx));
                cx.notify();
            });
            for _ in 0..6 {
                frame(visual);
                visual.update(|window, cx| {
                    let h = view.read(cx);
                    let upper = h.upper.as_ref().expect("upper dialog");
                    assert!(
                        upper[0].is_focused(window),
                        "only the topmost dialog owns focus, every frame"
                    );
                    assert!(!h.lower.iter().any(|l| l.is_focused(window)));
                });
            }
            rt.shutdown_blocking();
        }
    }
}
