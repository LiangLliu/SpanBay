#![forbid(unsafe_code)]

//! Foundation of SpanBay.
//!
//! A module lives here only when all three hold:
//!
//! 1. it needs no other workspace crate;
//! 2. it is either a cross-layer contract every layer must agree on, or a generic mechanism
//!    reused across multiple domains;
//! 3. at least two other workspace crates call it, and no crate that all of its callers depend on
//!    owns the concern.
//!
//! Explicit cross-layer contracts kept here by design:
//! * [`error::ErrorCode`] is the shared cross-layer error-code registry carried on [`error::AppError`].
//! * [`platform::DataDirs`] defines SpanBay's on-disk data directory layout (`skills`, `attachments`,
//!   `tmp`, `logs`).
//!
//! I/O stays at the platform edge: owner-only files, bounded CA PEM reading, the diagnostic log,
//! and DNS resolution in the SSRF guard.

pub mod ca_bundle;
pub mod cancel;
pub mod crypto;
pub mod diff;
pub mod error;
pub mod id;
pub mod json;
pub mod logging;
pub mod net_guard;
pub mod platform;
pub mod proxy_url;
pub mod regex;
pub mod secrets;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod time;
pub mod url_encode;
pub mod yaml;

pub use json::canonicalize_json_keys;
