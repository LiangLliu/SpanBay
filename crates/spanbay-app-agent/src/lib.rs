#![forbid(unsafe_code)]

//! Agent harness use-cases and agent tools over SpanBay data.

use spanbay_app_state::AppState;

pub mod agent_service;
pub mod agent_tools;

pub use agent_service::*;

/// The desktop shell reports whether the main window has focus. The core only keeps the state;
/// readers decide what "nobody is looking" changes.
pub fn set_window_focused(state: &AppState, focused: bool) {
    state.agent.set_window_focused(focused);
}

/// Whether the main window has focus; `true` until the shell reported otherwise.
#[must_use]
pub fn window_focused(state: &AppState) -> bool {
    state.agent.window_focused()
}

/// The title of a live chat, for a system notification; `None` when it is unknown or deleted.
#[must_use]
pub fn agent_session_title_impl(state: &AppState, session_id: &str) -> Option<String> {
    let conn = match state.db().conn() {
        Ok(conn) => conn,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.session",
                &format!("could not borrow database for session title {session_id}: {error}"),
            );
            return None;
        }
    };
    spanbay_store::agent::get_agent_session(&conn, session_id)
        .ok()
        .flatten()
        .filter(|session| session.deleted_at_ms.is_none())
        .map(|session| session.title)
}
