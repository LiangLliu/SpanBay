//! Declarative GPUI feature views covering all 10 navigation modules + shell overlays.
//!
//! Strictly isolated from `gpui_kit::component::*` and `spanbay_core::store`
//! (verified by `cargo xtask check-arch`).

pub mod chat;
pub mod environments;
pub mod flows;
pub mod gateway;
pub mod global_ref_picker;
pub mod history;
pub mod load_state;
pub mod mock;
pub mod providers;
pub mod requests;
pub mod runs;
pub mod settings;
pub mod shell;
pub mod usage;
pub mod utility;
