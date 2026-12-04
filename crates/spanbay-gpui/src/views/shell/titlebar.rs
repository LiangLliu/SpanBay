//! Unified 38px cross-platform top titlebar chrome.
//!
//! Balanced hit targets, crisp theme-aware hover states, and strict event-propagation guards so
//! rapid multi-clicks on controls never bubble into the titlebar's double-click window zoom handler:
//! - **macOS** (traffic lights on left): `[traffic lights] [◫] ... [● Global Profile] [>_] [☾/☀]`
//! - **Windows / Linux**: `[◫] ... [● Global Profile] [>_] [☾/☀] | [─ □ ×]`

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::proxy_url;

use super::AppShell;
use super::global_context::render_global_profile_popover;
use crate::app::actions::{current_shortcut_os, shortcut_label};
use crate::ui::{
    UiIcon, app_title_bar, palette, titlebar_icon_btn, to_hsla, tr, track_test_bounds,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GlobalProxyMode {
    System,
    Custom,
    Direct,
}

impl GlobalProxyMode {
    #[must_use]
    pub(crate) fn from_url(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Self::System
        } else if trimmed.eq_ignore_ascii_case(proxy_url::DIRECT) {
            Self::Direct
        } else {
            Self::Custom
        }
    }
}

/// Formats a compact host:port preview for custom proxy URLs so the top bar pill stays crisp.
pub(crate) fn compact_proxy_host(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_scheme = trimmed
        .split_once("://")
        .map_or(trimmed, |(_, rest)| rest)
        .trim_end_matches('/');
    // Strip any embedded userinfo (`user:pass@host:port`) before display.
    let host = without_scheme
        .rsplit_once('@')
        .map_or(without_scheme, |(_, h)| h);
    if host.chars().count() > 24 {
        let prefix: String = host.chars().take(23).collect();
        format!("{prefix}…")
    } else {
        host.to_owned()
    }
}

pub fn render_title_bar(shell: &AppShell, cx: &mut Context<AppShell>) -> impl IntoElement {
    let p = palette(cx);
    let sh = tr(cx).shell();
    let os = current_shortcut_os(cx);
    let overrides = &shell.state.settings.shortcuts.overrides;
    let collapsed = shell.state.sidebar_collapsed;
    let sidebar_tip = match shortcut_label("app.sidebar", overrides, os) {
        Some(key) if collapsed => sh.titlebar_expand_sidebar(&key),
        Some(key) => sh.titlebar_collapse_sidebar(&key),
        None => sh.palette_cmd_toggle_sidebar().to_owned(),
    };
    let diag_tip = match shortcut_label("app.diagnostics", overrides, os) {
        Some(key) => format!("{} ({key})", sh.util_console()),
        None => sh.util_console().to_owned(),
    };
    let (theme_icon, theme_tip) = if p.is_dark {
        (UiIcon::Sun, sh.titlebar_toggle_to_light())
    } else {
        (UiIcon::Moon, sh.titlebar_toggle_to_dark())
    };

    let toggle_btn = titlebar_icon_btn("tb-sidebar-toggle", UiIcon::PanelLeft, None, cx)
        .tooltip(sidebar_tip)
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_sidebar(cx);
        }));
    // Stop MouseDown and Click propagation on both interactive clusters so rapid multi-clicks on
    // any titlebar control never reach `TitleBar`'s double-click window zoom handler.
    let left_cluster = div()
        .id("tb-left-cluster")
        .flex()
        .flex_row()
        .items_center()
        .h_full()
        .gap(px(4.0))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(toggle_btn);

    let mut right_cluster = div()
        .id("tb-right-cluster")
        .flex()
        .flex_row()
        .items_center()
        .h_full()
        .gap(px(4.0))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(render_global_profile_popover(shell, cx))
        .child(
            titlebar_icon_btn("tb-console", UiIcon::Terminal, None, cx)
                .tooltip(diag_tip)
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_diagnostics(window, cx);
                })),
        )
        .child(track_test_bounds(
            titlebar_icon_btn("tb-theme", theme_icon, None, cx)
                .tooltip(theme_tip)
                .accessibility_label(theme_tip)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_theme_mode(cx);
                })),
            || "tb-theme".to_owned(),
        ));

    if !cfg!(target_os = "macos") {
        // Subtle divider separating app global actions from Windows/Linux window controls.
        right_cluster = right_cluster.child(
            div()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(4.0))
                .bg(to_hsla(p.line_strong.composite_over(p.canvas))),
        );
    }

    let shell_close = cx.entity().clone();
    app_title_bar(cx)
        .on_close_window(move |_, window, cx| {
            let should_close =
                shell_close.update(cx, |this, cx| this.handle_window_close_request(window, cx));
            if should_close {
                window.remove_window();
            }
        })
        .child(left_cluster)
        .child(right_cluster)
}
