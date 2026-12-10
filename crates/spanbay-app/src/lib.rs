#![forbid(unsafe_code)]

//! The composition root ([`app::AppState`]) and the request, workspace, Flow, Mock, settings,
//! response-body cache and system use-cases in [`app`].
//!
//! See `docs/architecture.md` §1–§3.

pub mod app;
#[cfg(any(test, feature = "test-support"))]
pub mod test_upstream;
