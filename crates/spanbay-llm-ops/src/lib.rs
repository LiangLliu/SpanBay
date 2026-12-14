#![forbid(unsafe_code)]

//! The LLM operations that need neither SQLite, the executor nor the gateway runtime: provider
//! sniffing, balance adapters, live `models.dev` catalog download, capture redaction, the
//! SSRF-guarded HTTP transport and the timing resolver. The persisted vocabulary and the pure
//! rules on it come from `spanbay-llm-domain`.
//!
//! A separate crate from `spanbay-llm` so operational tooling and the gateway/router/probe runtime
//! compile in parallel, and operational adapters never pull in SQLite (`spanbay-store`).
//!
//! Invariants:
//! - Network I/O happens in `safe_http` (SSRF-guarded transport, injectable as `SafeHttp`),
//!   `timing::TimedResolver` (timing DNS resolver), and `catalog_fetch::download` (models.dev).
//! - CA bundle PEM loading lives in `spanbay-base::ca_bundle`; this crate only converts PEM bytes
//!   into `reqwest::Certificate`.

pub mod llm;
