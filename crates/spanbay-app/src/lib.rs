#![forbid(unsafe_code)]

//! The request, workspace, Flow, Mock, history, import/export, response and system use-cases in
//! [`app`], over the composition root of `spanbay-app-state`.
//!
//! See `docs/architecture.md` §1–§3.

pub mod app;
#[cfg(any(test, feature = "test-support"))]
pub mod test_upstream;
