#![forbid(unsafe_code)]

//! UI-framework-agnostic desktop host and headless presenter layer for SpanBay.
//!
//! Strictly isolated from any concrete GUI toolkit (no `gpui*`, no `objc2*`); each module's own
//! docs describe its part.

pub use spanbay_core as core;

pub mod dotenv;
pub mod i18n;
pub mod persistence;
pub mod runtime;
pub mod services;
pub mod shortcuts;
pub mod state;
pub mod streams;
pub mod theme;
pub mod time;
