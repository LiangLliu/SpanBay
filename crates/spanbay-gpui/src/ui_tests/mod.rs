//! Headless GPUI UI integration tests (`cargo test -p spanbay-gpui --features test-support`): the
//! real `AppShell` and views in a `TestAppContext` window over an in-memory `DesktopRuntime`, one
//! file per area. Shared mounting and polling live in [`support`].

mod chat;
mod chat_composer;
mod chat_session;
mod providers;
mod requests;
mod runs;
mod settings;
mod shell;
mod shortcuts;
mod support;
mod workbench;
mod workspace;
