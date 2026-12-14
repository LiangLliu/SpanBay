#![forbid(unsafe_code)]

//! The agent's policy decisions: pure functions and plain state that decide what a tool call may
//! do, before and after it runs.
//!
//! Invariant (enforced by `cargo xtask check-arch`): this crate depends on nothing that can reach
//! the network, the database, a model or an async runtime: no `reqwest`, `rusqlite`,
//! `spanbay-store`, `spanbay-llm*` or direct `tokio`. A decision here sees only its arguments
//! and the file system metadata the path checks read.

pub mod path_guard;
pub mod permissions;
pub mod secret_guard;
pub mod seen_hosts;
pub mod untrusted;
