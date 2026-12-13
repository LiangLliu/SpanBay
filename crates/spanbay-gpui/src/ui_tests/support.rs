//! Shared harness of the headless GPUI tests: an in-memory runtime on the bridge, the mounted
//! shell, redraws, and polling by wall-clock deadline instead of by iteration count.

use std::time::{Duration, Instant};

pub(super) use std::sync::Arc;

use gpui_kit::{App, Bounds, Entity, Pixels, VisualTestContext, Window};
pub(super) use gpui_kit::{AppContext as _, TestAppContext};
pub(super) use spanbay_desktop::core::app::{settings_get_impl, workspace_create_impl};
pub(super) use spanbay_desktop::runtime::DesktopRuntime;
pub(super) use spanbay_desktop::state::{NavModule, SettingsSection, UtilityDialog};
use spanbay_desktop::streams::StreamReceiver;
pub(super) use spanbay_desktop::theme::PaletteId;

pub(super) use crate::bridge::CoreBridge;
pub(super) use crate::platform::GpuiHostWindow;
use crate::platform::HostCommand;
pub(super) use crate::ui::{Root, apply_palette, palette};
pub(super) use crate::views::shell::AppShell;

/// How long a poll waits for background work (Tokio blocking saves, reloads) to reach GPUI.
const POLL_BUDGET: Duration = Duration::from_secs(10);
/// Pause between polls, so Tokio threads get to run.
const TICK: Duration = Duration::from_millis(10);

/// An in-memory runtime bound to the GPUI bridge, with the default Slate light palette applied.
pub(super) fn open_runtime(cx: &mut TestAppContext) -> Arc<DesktopRuntime> {
    // Real Tokio tasks wake GPUI foreground futures from Tokio threads: opt into parking mode.
    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
    let settings = settings_get_impl(rt.state());
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
    });
    rt
}

/// Mounts an `AppShell` under `Root` in a test window.
pub(super) fn mount_shell(cx: &mut TestAppContext) -> (Entity<AppShell>, &mut VisualTestContext) {
    mount_shell_with(cx, GpuiHostWindow::pair())
}

/// [`mount_shell`] over a host pair the test keeps a handle to.
pub(super) fn mount_shell_with(
    cx: &mut TestAppContext,
    (host, rx): (Arc<GpuiHostWindow>, StreamReceiver<HostCommand>),
) -> (Entity<AppShell>, &mut VisualTestContext) {
    let mut shell = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let s = cx.new(|cx| AppShell::new(rx, host, window, cx));
        shell = Some(s.clone());
        Root::new(s, window, cx)
    });
    (shell.expect("mounted AppShell"), visual)
}

/// Lays out and paints the window once, so render code runs.
pub(super) fn redraw(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
}

/// [`redraw`] from outside an update.
pub(super) fn draw(visual: &mut VisualTestContext) {
    visual.update(redraw);
}

/// Bounds a view registered for `selector` while it painted.
pub(super) fn test_bounds(
    visual: &mut VisualTestContext,
    selector: &str,
) -> Option<Bounds<Pixels>> {
    visual.read(|cx| {
        cx.try_global::<crate::ui::TestBoundsRegistry>()?
            .get(selector)
    })
}

/// Polls `done` until it holds or the budget runs out; `false` on timeout.
pub(super) fn poll_until(
    visual: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    poll(visual, false, &mut done)
}

/// [`poll_until`], advancing the fake clock 20 ms per round so GPUI timers (debounces) fire.
pub(super) fn poll_until_ticking(
    visual: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    poll(visual, true, &mut done)
}

/// Waits for an app-state predicate while refreshing the window.
pub(super) fn wait_for(visual: &mut VisualTestContext, pred: &dyn Fn(&App) -> bool) -> bool {
    wait_for_refresh(visual, pred)
}

/// [`wait_for`] accepting an owned predicate.
pub(super) fn wait_for_refresh(
    visual: &mut VisualTestContext,
    pred: impl Fn(&App) -> bool,
) -> bool {
    poll_until(visual, |visual| {
        visual.update(|window, cx| {
            window.refresh();
            pred(cx)
        })
    })
}

/// Waits for an app-state predicate while advancing GPUI's fake clock.
pub(super) fn wait_for_ticking(
    visual: &mut VisualTestContext,
    pred: &dyn Fn(&App) -> bool,
) -> bool {
    poll_until_ticking(visual, |visual| visual.update(|_, cx| pred(cx)))
}

fn poll(
    visual: &mut VisualTestContext,
    tick: bool,
    done: &mut dyn FnMut(&mut VisualTestContext) -> bool,
) -> bool {
    let deadline = Instant::now() + POLL_BUDGET;
    loop {
        if tick {
            visual
                .background_executor
                .advance_clock(Duration::from_millis(20));
        }
        visual.run_until_parked();
        if done(visual) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(TICK);
    }
}

/// Waits until `done` holds; fails at the caller after the budget.
#[track_caller]
pub(super) fn expect_soon(
    visual: &mut VisualTestContext,
    done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    assert!(poll_until(visual, done), "timed out after {POLL_BUDGET:?}");
}
