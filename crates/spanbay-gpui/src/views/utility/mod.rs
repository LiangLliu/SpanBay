//! Focused shell-level overlay outside the 10 primary navigation modules:
//! - [`ImportExportModal`]: unified centered workspace Import / Export dialog (8 formats,
//!   4 conflict strategies, preview, sanitized & plaintext export).

pub mod import_export;
mod import_export_actions;
mod import_export_tabs;

pub use import_export::{ImportExportModal, ImportExportOutcome, IoTab};
