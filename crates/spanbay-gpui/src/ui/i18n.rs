//! GPUI global language state and zero-cost typed i18n accessors.
//!
//! Keeps the active [`Language`] synchronized in GPUI global state whenever settings load or
//! change so views can read `tr(cx)` without threading `lang` / `zh` booleans everywhere.

use gpui_kit::{App, Global};
use spanbay_desktop::core::model::settings::Language;
pub use spanbay_desktop::i18n::{Tr, resolve_language};

/// GPUI global holding the active interface [`Language`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpanBayLanguage(Language);

impl Global for SpanBayLanguage {}

/// Updates the active interface [`Language`] in GPUI global state.
pub fn apply_language(lang: Language, cx: &mut App) {
    cx.set_global(SpanBayLanguage(lang));
}

/// Returns the active interface [`Language`], defaulting to [`Language::En`] if unset.
#[must_use]
pub fn active_language(cx: &App) -> Language {
    cx.try_global::<SpanBayLanguage>()
        .map_or(Language::En, |g| g.0)
}

/// Returns the compile-time typed i18n facade bound to the active GPUI interface language.
#[must_use]
pub fn tr(cx: &App) -> Tr {
    Tr::new(active_language(cx))
}
