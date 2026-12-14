#![forbid(unsafe_code)]

//! The LLM wire-protocol codecs: the adapters between each chat and embeddings protocol and the
//! hub format, and the bounded SSE parser and frame writers.
//!
//! No network, file or async runtime: every codec is a pure transform over bytes and values.
//!
//! Everything lives under [`llm`] so paths line up with `spanbay_llm::llm::*`, which re-exports
//! both modules: code moving between the crates keeps its `crate::llm::...` paths.

pub mod llm;
