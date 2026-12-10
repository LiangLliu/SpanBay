#![forbid(unsafe_code)]

//! Persisted LLM vocabulary and the pure rules on it: gateway and provider records, client app
//! records, provider validation, presets, probe planning and apply rules, health, failure and
//! status rules, usage pricing, catalog entries and grouping, models.dev parsing, and the stored
//! shapes of balance readings, captures and scan summaries. Both the store and the LLM operations
//! are written against it.
//!
//! Invariants:
//! - Depends only on `spanbay-base`, `spanbay-model` and `spanbay-response` among workspace crates.
//! - No SQLite, no network I/O, no file I/O (`models.dev` HTTP download lives in
//!   `spanbay-llm-ops::llm::catalog_fetch`).
//! - Owns the pure probe vocabulary, planning, estimation, capability and apply rules
//!   (`llm::probe`); probe HTTP execution lives in `spanbay-llm::llm::probe` and use-case
//!   orchestration in `spanbay-app-llm::probe`.
//!
//! Everything lives under [`llm`] so `crate::llm::*` paths line up with `spanbay-llm-ops` and the
//! `spanbay_llm::llm` facade.

pub mod llm;
