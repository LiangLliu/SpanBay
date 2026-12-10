#![forbid(unsafe_code)]

//! The LLM operations that need neither SQLite, the executor nor the gateway runtime: provider
//! sniffing, balance adapters, live `models.dev` catalog download, capture redaction, the
//! SSRF-guarded HTTP transport and the timing resolver. The persisted vocabulary and the pure
//! rules on it come from `spanbay-llm-domain`.
//!
//! Rationale for existing as a separate crate from `spanbay-llm`:
//! - Isolates ~14.5k lines of operational tooling (sniffer, balance adapters, capture redaction,
//!   guarded HTTP transport) from the gateway/router/probe runtime so changes to either compile in
//!   parallel and without pulling SQLite (`spanbay-store`) into operational adapters.
//!
//! Invariants:
//! - Depends only on `spanbay-base`, `spanbay-model`, `spanbay-response`,
//!   `spanbay-llm-protocol` and `spanbay-llm-domain` among workspace crates.
//! - Network I/O happens in `safe_http` (SSRF-guarded transport, injectable as `SafeHttp`),
//!   `timing::TimedResolver` (timing DNS resolver), and `catalog_fetch::download` (models.dev).
//! - CA bundle PEM loading lives in `spanbay-base::ca_bundle`; this crate only converts PEM bytes
//!   into `reqwest::Certificate`.

pub mod llm;
