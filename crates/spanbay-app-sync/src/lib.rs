#![forbid(unsafe_code)]

//! Config sync use-cases: the sync file format, merge rules, folder export and import, and
//! secret clean-up.
//!
//! The sync runtime `AppState` holds lives in `spanbay_app_state::sync_runtime`;
//! [`attach_auto_export`] installs the export job into it.

pub mod sync;
pub mod sync_service;

pub use sync::attach_auto_export;
pub use sync_service::*;
