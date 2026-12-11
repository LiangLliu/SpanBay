//! Application entry, native menus, keybindings, window lifecycle, and graceful shutdown.

pub mod actions;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, QuitMode, WeakEntity, WindowBounds,
    WindowOptions, px, size,
};
use spanbay_desktop::core::app::settings_get_impl;
use spanbay_desktop::core::logging::{LogLevel, log_line};
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::runtime::{DesktopRuntime, SET_ASIDE_DIALOG_TITLE};
use spanbay_desktop::services::{
    DialogKind, HostDialog as _, RfdDialog, start_dock, start_notifications,
    start_termination_signals,
};

use crate::bridge::CoreBridge;
use crate::platform::{GpuiHostWindow, HostCommand, apply_app_icon, create_host_dock};
use crate::ui::{
    SpanBayAssets, apply_language, apply_theme, resolve_is_dark, sync_window_scale,
    title_bar_options, wrap_root,
};
use crate::views::shell::AppShell;

use actions::{QuitApp, bind_keys_and_menus};

const BUNDLE_IDENTIFIER: &str = "com.spanbay.desktop";

/// Launches the SpanBay GPUI desktop application; exits cleanly on shutdown.
pub fn run() {
    let dialog = RfdDialog;
    let runtime = match DesktopRuntime::open_default() {
        Ok(rt) => Arc::new(rt),
        Err(failure) => {
            log_line(
                LogLevel::Error,
                "startup",
                &format!("{}: {}", failure.title, failure.message),
            );
            let kind = if failure.status == 0 {
                DialogKind::Info
            } else {
                DialogKind::Error
            };
            dialog.show_message(kind, failure.title, &failure.message);
            std::process::exit(failure.status);
        }
    };

    if let Some(notice) = runtime.set_aside_notice() {
        log_line(
            LogLevel::Warn,
            "startup",
            &format!("{SET_ASIDE_DIALOG_TITLE}: {notice}"),
        );
        dialog.show_message(DialogKind::Warning, SET_ASIDE_DIALOG_TITLE, notice);
    }

    let (host_window, host_cmd_rx) = GpuiHostWindow::pair();
    let app_runtime = Arc::clone(&runtime);
    let quit_runtime = Arc::clone(&runtime);

    let reopen_host = Arc::clone(&host_window);
    let app = gpui_kit::application()
        .with_assets(SpanBayAssets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    app.on_reopen(move |cx| {
        cx.activate(true);
        reopen_host.send(HostCommand::ShowAndFocus);
    });
    app.run(move |cx: &mut App| {
        gpui_kit::init(cx);
        apply_app_icon();
        cx.set_global(CoreBridge::new(Arc::clone(&app_runtime)));

        let initial_settings = settings_get_impl(app_runtime.state());
        let initial_ui = app_runtime.load_ui_state();
        apply_language(resolve_language(initial_settings.general.language), cx);
        let initial_dark = resolve_is_dark(initial_settings.appearance.theme, false);
        let initial_theme_prefs = initial_ui.theme_prefs();
        apply_theme(
            initial_theme_prefs,
            initial_dark,
            &initial_settings.appearance,
            &initial_settings.editor,
            cx,
        );

        bind_keys_and_menus(&initial_settings.shortcuts.overrides, cx);

        // Graceful core shutdown whenever the GPUI app exits (window close button, Cmd+Q / Ctrl+Q,
        // NSRunningApplication.terminate, or tray Quit).
        let shutdown_rt = Arc::clone(&quit_runtime);
        cx.on_app_quit(move |_cx| {
            let rt = Arc::clone(&shutdown_rt);
            async move {
                let _ = std::thread::Builder::new()
                    .name("spanbay-shutdown".into())
                    .spawn(move || rt.shutdown_blocking())
                    .map(|h| h.join());
            }
        })
        .detach();

        type MainWindowSlot = Rc<RefCell<Option<(AnyWindowHandle, WeakEntity<AppShell>)>>>;
        let main_window_ref: MainWindowSlot = Rc::new(RefCell::new(None));

        cx.on_action::<QuitApp>({
            let win_ref = Rc::clone(&main_window_ref);
            move |_, cx| {
                let target = win_ref.borrow().clone();
                if let Some((win_handle, weak_shell)) = target {
                    cx.activate(true);
                    let handled = win_handle
                        .update(cx, |_, window, cx| {
                            window.activate_window();
                            if let Some(shell) = weak_shell.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.request_quit_with_window(window, cx)
                                });
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if !handled {
                        cx.quit();
                    }
                } else {
                    cx.quit();
                }
            }
        });

        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(title_bar_options()),
            app_owns_titlebar_drag: true,
            app_id: Some(BUNDLE_IDENTIFIER.to_owned()),
            window_min_size: Some(size(px(900.0), px(600.0))),
            ..WindowOptions::default()
        };

        let host_for_window = Arc::clone(&host_window);
        let win_ref_for_open = Rc::clone(&main_window_ref);

        let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
            // Sync system dark-mode appearance once the window exists.
            let sys_dark = matches!(
                window.appearance(),
                gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
            );
            let dark = resolve_is_dark(initial_settings.appearance.theme, sys_dark);
            apply_theme(
                initial_theme_prefs,
                dark,
                &initial_settings.appearance,
                &initial_settings.editor,
                cx,
            );
            sync_window_scale(&initial_settings.appearance, window);

            let shell = cx.new(|cx| {
                AppShell::with_initial_ui(
                    host_cmd_rx,
                    Arc::clone(&host_for_window),
                    Some(initial_ui),
                    window,
                    cx,
                )
            });
            let weak_shell = shell.downgrade();
            let close_flag = shell.read(cx).allow_close_flag();
            *win_ref_for_open.borrow_mut() = Some((window.window_handle(), weak_shell.clone()));

            // Cross-platform close guard (Windows, macOS, Linux): closing the main window runs
            // the unified close check and terminates the app once approved (QuitMode::LastWindowClosed).
            window.on_window_should_close(cx, move |window, cx| {
                if close_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    return true;
                }
                if let Some(shell) = weak_shell.upgrade() {
                    shell.update(cx, |this, cx| this.handle_window_close_request(window, cx))
                } else {
                    true
                }
            });

            wrap_root(shell, window, cx)
        });

        cx.spawn(async move |cx| {
            if let Err(error) = open_task.await {
                log_line(
                    LogLevel::Error,
                    "startup",
                    &format!("failed to open main window: {error:#}"),
                );
                // Exit immediately rather than calling `cx.quit()`: on Linux
                // `calloop::EventLoop::run` can ignore a quit requested during early startup,
                // and a failed main window should terminate cleanly with a non-zero exit code.
                app_runtime.shutdown_blocking();
                std::process::exit(1);
            }

            // Start OS background services after the main window exists.
            cx.update(|cx| {
                let dock = create_host_dock(&app_runtime, cx);
                start_dock(&app_runtime, Arc::clone(&host_window) as _, dock);
                start_notifications(
                    &app_runtime,
                    Arc::clone(&host_window) as _,
                    BUNDLE_IDENTIFIER,
                );
                start_termination_signals(&app_runtime, Arc::clone(&host_window) as _);

                #[cfg(target_os = "macos")]
                crate::platform::tray_macos::start(&app_runtime, Arc::clone(&host_window) as _, cx);

                cx.activate(true);
            });
        })
        .detach();
    });
}
