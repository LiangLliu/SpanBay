//! Unified, extensible Code & Editor UI component subsystem (`crate::ui::code_editor`).
//!
//! Encapsulates:
//! - [`CodeLanguage`]: 16-language Tree-sitter registry with custom `graphql` highlights & `xml` alias
//! - [`CodeEditorConfig`]: global settings store + verified system monospace font detection
//! - [`CodeEditorSurface`] & [`CodeSurfaceHeader`]: auto-syncing framed/borderless code editor and
//!   read-only viewer element with palette-synced gutter, line height, IME guard, and status bar
//! - [`sample_for`]: 14-format live preview catalog

pub mod config;
pub mod language;
pub mod samples;
pub mod surface;

pub use config::{
    CodeEditorConfig, available_mono_fonts, code_editor_config, new_code_editor_state,
    resolve_mono_font, system_mono_font, update_code_prefs,
};
pub use language::{CodeLanguage, ensure_custom_grammars_registered};
pub use samples::sample_for;
pub use surface::{CodeEditorSurface, CodeSurfaceHeader};
