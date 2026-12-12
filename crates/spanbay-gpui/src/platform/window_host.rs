//! Implements [`spanbay_desktop::services::HostWindow`] for a GPUI main window.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use spanbay_desktop::core::model::events::EventSink;
use spanbay_desktop::services::HostWindow;
use spanbay_desktop::streams::{ChannelSink, StreamReceiver};

/// Commands sent from background OS services (notifications, tray, dock) to the GPUI main loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCommand {
    ShowAndFocus,
    Hide,
    OpenChat(String),
    Quit,
    Terminate,
}

/// Thread-safe window host handle shared with `spanbay-desktop` background services.
pub struct GpuiHostWindow {
    focused: AtomicBool,
    commands: ChannelSink<HostCommand>,
}

impl GpuiHostWindow {
    #[must_use]
    pub fn pair() -> (Arc<Self>, StreamReceiver<HostCommand>) {
        // Subscribed once for the app's life and cannot resubscribe: never close on backlog.
        let (commands, rx) = ChannelSink::unbounded_pair();
        let host = Arc::new(Self {
            focused: AtomicBool::new(true),
            commands,
        });
        (host, rx)
    }

    pub fn set_focused(&self, focused: bool) {
        self.focused.store(focused, Ordering::SeqCst);
    }

    pub fn send(&self, cmd: HostCommand) {
        let _ = self.commands.emit(cmd);
    }
}

impl HostWindow for GpuiHostWindow {
    fn is_focused(&self) -> bool {
        self.focused.load(Ordering::SeqCst)
    }

    fn show_and_focus(&self) {
        self.send(HostCommand::ShowAndFocus);
    }

    fn hide(&self) {
        self.send(HostCommand::Hide);
    }

    fn request_open_chat(&self, session_id: &str) {
        self.send(HostCommand::OpenChat(session_id.to_owned()));
    }

    fn request_quit(&self) {
        self.send(HostCommand::Quit);
    }

    fn terminate(&self) {
        self.send(HostCommand::Terminate);
    }
}
