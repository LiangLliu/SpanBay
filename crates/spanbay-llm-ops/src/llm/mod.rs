//! LLM provider operations: sniffing, balance adapters, catalog download, capture redaction and
//! timing, and the guarded transport.
//!
//! Module map:
//! - Providers: [`sniff`], [`balance`], [`catalog_fetch`].
//! - Captures: [`capture`].
//! - Transport: [`safe_http`], [`timing`].

pub mod balance;
pub mod capture;
pub mod catalog_fetch;
pub mod safe_http;
pub mod sniff;
pub mod timing;
