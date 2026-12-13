#![forbid(unsafe_code)]

//! Desktop runtime assembly and the single dependency of the desktop shell.
//!
//! * [`lifecycle`] — the post-paint startup phase and shutdown, which span the use-case crates
//!   ([`AppLifecycleExt`]); the composition root itself is `spanbay_app_state::AppState`;
//! * [`app`] — the use-case entry points the desktop host and UI shell call (`*_impl`), merged from
//!   `spanbay-app-state`, `spanbay-app`, `spanbay-app-llm`, `spanbay-app-agent` and
//!   `spanbay-app-sync`;
//! * every other path re-exports one module of another crate ([`model`] is the whole shared
//!   vocabulary crate), so `spanbay-desktop` reaches every type through one dependency. [`llm`] is
//!   the facade of the LLM crates (domain, ops, protocol and the LLM store modules). Each type has
//!   one path: the module of its defining crate as re-exported here (D-391). [`agent`] joins the
//!   agent harness (`spanbay-agent`) and its pure policy modules (`spanbay-agent-policy`).
//!
//! The cross-crate integration tests (`rule_conformance`, `gateway_latency`) live in `tests/`.
//! See `docs/architecture.md` §2–§3.

// Reached as `app::*` only: one path per item (D-391).
mod ai_config_service;
mod lifecycle;
pub use lifecycle::{AppLifecycleExt, BootstrapReport};

/// The use-case entry points the desktop host and UI shell call, merged from `spanbay-app-state`,
/// `spanbay-app`, `spanbay-app-llm`, `spanbay-app-agent`, `spanbay-app-sync`, and
/// `spanbay-core::ai_config_service`.
pub mod app {
    pub use crate::ai_config_service::*;
    pub use spanbay_app::app::*;
    pub use spanbay_app_agent::*;
    pub use spanbay_app_llm::*;
    pub use spanbay_app_state::*;
    pub use spanbay_app_sync::{
        SyncFolderInfoDto, SyncFolderKind, inspect_sync_folder_impl,
        remove_secrets_from_folder_impl, sync_export_impl, sync_import_impl, sync_preview_impl,
        sync_status_impl,
    };
}

/// The agent harness and its policy decisions under one path: `spanbay_agent::agent` plus the
/// modules of `spanbay-agent-policy` (permissions, path confinement, secret checks, the
/// external-data envelope, host provenance).
pub mod agent {
    pub use spanbay_agent::agent::*;
    pub use spanbay_agent_policy::{path_guard, permissions, secret_guard, seen_hosts, untrusted};
}
pub use spanbay_app_sync::sync;
pub use spanbay_attachments as attachments;
pub use spanbay_base::{error, id, logging, platform, proxy_url, secrets, time};
pub use spanbay_executor::executor;
pub use spanbay_llm::llm;
pub use spanbay_model as model;
pub use spanbay_response::response_viewer;
pub use spanbay_store as store;
pub use spanbay_workbench::{flows, importers, mock, snippets};
