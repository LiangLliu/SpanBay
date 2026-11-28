//! OS termination signal listener (`SIGTERM` / `SIGINT` on Unix), decoupled from any GUI toolkit.
//!
//! Translates POSIX termination signals into [`HostWindow::terminate`] so the UI shell flushes
//! drafts, exits the event loop, runs `DesktopRuntime::shutdown_blocking()` (stopping agent runs,
//! MCP servers, background process groups, mock servers, and the local gateway), and exits `0`
//! instead of dying abruptly with status 143/130.

use std::sync::Arc;

use crate::runtime::DesktopRuntime;
use crate::services::ports::HostWindow;

/// Starts the background OS termination signal listener on the shared Tokio runtime.
///
/// On Unix, listens once for `SIGTERM` or `SIGINT` and requests graceful shutdown via
/// [`HostWindow::terminate`]. On non-Unix targets this is a no-op.
pub fn start_termination_signals(runtime: &DesktopRuntime, window: Arc<dyn HostWindow>) {
    #[cfg(unix)]
    {
        use spanbay_core::logging::{LogLevel, log_line};
        use tokio::signal::unix::{SignalKind, signal};

        // Register OS signal handlers synchronously inside the Tokio runtime context so SIGTERM /
        // SIGINT are already caught before the UI event loop begins.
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

        runtime.spawn_async(async move {
            let received = match (sigterm.as_mut(), sigint.as_mut()) {
                (Some(term), Some(int)) => {
                    tokio::select! {
                        Some(()) = term.recv() => Some("SIGTERM"),
                        Some(()) = int.recv() => Some("SIGINT"),
                        else => None,
                    }
                }
                (Some(term), None) => term.recv().await.map(|()| "SIGTERM"),
                (None, Some(int)) => int.recv().await.map(|()| "SIGINT"),
                (None, None) => None,
            };

            if let Some(name) = received {
                log_line(
                    LogLevel::Info,
                    "shutdown",
                    &format!("received {name}; initiating graceful shutdown"),
                );
                window.terminate();
            }
        });
    }
    #[cfg(not(unix))]
    {
        let _ = (runtime, window);
    }
}
