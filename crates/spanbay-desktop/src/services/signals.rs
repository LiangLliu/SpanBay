//! OS termination signal listener (`SIGTERM` / `SIGINT` on Unix), decoupled from any GUI toolkit.
//!
//! Translates POSIX termination signals into [`HostWindow::terminate`] so the UI shell flushes
//! drafts, exits the event loop, runs `DesktopRuntime::shutdown_blocking()` (stopping agent runs,
//! MCP servers, background process groups, mock servers, and the local gateway), and exits `0`
//! instead of dying abruptly with status 143/130. Tokio never unregisters a signal handler, so a
//! second signal while that shutdown is still running exits at once with the signal's status.

use std::sync::Arc;

use spanbay_core::logging::{LogLevel, log_line};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::runtime::DesktopRuntime;
use crate::services::ports::HostWindow;

/// A received signal: its name and the conventional `128 + signo` exit status.
type Received = (&'static str, i32);

/// Starts the background OS termination signal listener on the shared Tokio runtime.
///
/// On Unix, the first `SIGTERM` or `SIGINT` requests graceful shutdown via
/// [`HostWindow::terminate`]; a second one exits immediately. On non-Unix targets this is a no-op.
pub fn start_termination_signals(runtime: &DesktopRuntime, window: Arc<dyn HostWindow>) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        // `signal()` must be called inside the runtime context so it registers with the
        // reactor.
        let handle = runtime.tokio_handle();
        let _enter = handle.enter();
        let mut sigterm = match signal(SignalKind::terminate()) {
            Ok(s) => Some(s),
            Err(error) => {
                log_line(
                    LogLevel::Warn,
                    "shutdown",
                    &format!("failed to register SIGTERM handler: {error}"),
                );
                None
            }
        };
        let mut sigint = match signal(SignalKind::interrupt()) {
            Ok(s) => Some(s),
            Err(error) => {
                log_line(
                    LogLevel::Warn,
                    "shutdown",
                    &format!("failed to register SIGINT handler: {error}"),
                );
                None
            }
        };
        drop(_enter);

        if sigterm.is_none() && sigint.is_none() {
            return;
        }

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Received>();
        runtime.spawn_async(async move {
            loop {
                let received = match (sigterm.as_mut(), sigint.as_mut()) {
                    (Some(term), Some(int)) => {
                        tokio::select! {
                            Some(()) = term.recv() => Some(("SIGTERM", 143)),
                            Some(()) = int.recv() => Some(("SIGINT", 130)),
                            else => None,
                        }
                    }
                    (Some(term), None) => term.recv().await.map(|()| ("SIGTERM", 143)),
                    (None, Some(int)) => int.recv().await.map(|()| ("SIGINT", 130)),
                    (None, None) => None,
                };
                let Some(received) = received else { break };
                if tx.send(received).is_err() {
                    break;
                }
            }
        });
        runtime.spawn_async(react(rx, window, |status| std::process::exit(status)));
    }
    #[cfg(not(unix))]
    {
        let _ = (runtime, window);
    }
}

/// First signal: graceful shutdown through the window. Second signal: `force_exit(status)`.
async fn react(
    mut signals: UnboundedReceiver<Received>,
    window: Arc<dyn HostWindow>,
    force_exit: impl FnOnce(i32),
) {
    let Some((name, _)) = signals.recv().await else {
        return;
    };
    log_line(
        LogLevel::Info,
        "shutdown",
        &format!("received {name}; initiating graceful shutdown"),
    );
    window.terminate();
    if let Some((name, status)) = signals.recv().await {
        log_line(
            LogLevel::Warn,
            "shutdown",
            &format!("received {name} again during shutdown; exiting now"),
        );
        force_exit(status);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Default)]
    struct CountingWindow {
        terminated: AtomicUsize,
    }

    impl HostWindow for CountingWindow {
        fn is_focused(&self) -> bool {
            true
        }
        fn show_and_focus(&self) {}
        fn hide(&self) {}
        fn request_open_chat(&self, _session_id: &str) {}
        fn request_quit(&self) {}
        fn terminate(&self) {
            self.terminated.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn first_signal_shuts_down_gracefully_and_a_second_one_forces_exit() {
        let window = Arc::new(CountingWindow::default());
        let exited = Arc::new(Mutex::new(None));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(("SIGTERM", 143)).unwrap();
        tx.send(("SIGINT", 130)).unwrap();
        let exit_slot = Arc::clone(&exited);
        react(rx, window.clone(), move |status| {
            *exit_slot.lock().unwrap() = Some(status);
        })
        .await;
        assert_eq!(window.terminated.load(Ordering::SeqCst), 1);
        assert_eq!(*exited.lock().unwrap(), Some(130));

        // A single signal never forces the exit: the graceful path finishes the process.
        let window = Arc::new(CountingWindow::default());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(("SIGTERM", 143)).unwrap();
        drop(tx);
        react(rx, window.clone(), |_| {
            panic!("forced exit after one signal")
        })
        .await;
        assert_eq!(window.terminated.load(Ordering::SeqCst), 1);
    }
}
