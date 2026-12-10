#![forbid(unsafe_code)]

//! Desktop runtime assembly and the single dependency of the desktop shell.
//!
//! * [`lifecycle`] — the post-paint startup phase and shutdown, which span the use-case crates
//!   ([`AppLifecycleExt`]); the composition root itself is `spanbay_app::app::AppState`;
//! * [`app`] — the use-case entry points the desktop host and UI shell call (`*_impl`), merged from
//!   `spanbay-app`, `spanbay-app-llm`, `spanbay-app-agent` and `spanbay-app-sync`;
//! * every other path re-exports one module of another crate ([`model`] is the whole shared
//!   vocabulary crate), so `spanbay-desktop` reaches every type through one dependency. [`llm`] and
//!   [`agent`] are the facades of their crates: besides their own code they re-export the model,
//!   store and LLM leaf modules they build on (`llm::wire`, `llm::store`, `agent::model`), so a
//!   type owned by `spanbay-model` can be named through them as well as through [`model`].
//!
//! The cross-crate integration tests (`use_case_contract`, `rule_conformance`, `gateway_latency`,
//! `system`) live in `tests/`. See `docs/architecture.md` §2–§3.

pub mod ai_config_service;
mod lifecycle;
pub use lifecycle::{AppLifecycleExt, BootstrapReport};

/// The use-case entry points the desktop host and UI shell call, merged from `spanbay-app`,
/// `spanbay-app-llm`, `spanbay-app-agent`, `spanbay-app-sync`, and `spanbay-core::ai_config_service`.
pub mod app {
    pub use crate::ai_config_service::*;
    pub use spanbay_app::app::*;
    pub use spanbay_app_agent::*;
    pub use spanbay_app_llm::*;
    pub use spanbay_app_sync::{
        SyncFolderInfoDto, SyncFolderKind, inspect_sync_folder_impl,
        remove_secrets_from_folder_impl, sync_export_impl, sync_import_impl, sync_preview_impl,
        sync_status_impl,
    };
}

pub use spanbay_agent::agent;
pub use spanbay_app_sync::sync;
pub use spanbay_attachments as attachments;
pub use spanbay_base::{error, id, logging, platform, proxy_url, secrets};
/// AI coding tool config writers.
pub use spanbay_client_config as client_config;
pub use spanbay_executor::executor;
pub use spanbay_llm::llm;
pub use spanbay_model as model;
pub use spanbay_response::response_viewer;
pub use spanbay_store as store;
pub use spanbay_workbench::{flows, importers, mock, snippets};
