#![forbid(unsafe_code)]

//! The agent's policy decisions: pure functions and plain state that decide what a tool call may
//! do, before and after it runs.
//!
//! - [`permissions`]: the six-layer permission evaluation (hard block → stored Block → forced Ask
//!   → scope Allow → per-tool Allow → mode default) and what the approval card shows.
//! - [`path_guard`]: confinement of a path to the chat's folder, the locations no tool may touch
//!   and the paths that always ask.
//! - [`secret_guard`]: keeping secret values out of what the model controls (outbound checks and
//!   stream redaction).
//! - [`untrusted`]: the external-data envelope and the hidden-character reveal.
//! - [`seen_hosts`]: the hosts a run has seen from a trusted source.
//!
//! Invariant (enforced by `cargo xtask check-arch`): this crate depends on nothing that can reach
//! the network, the database, a model or an async runtime: no `reqwest`, `rusqlite`,
//! `spanbay-store`, `spanbay-llm*` or direct `tokio`. A decision here sees only its arguments
//! and the file system metadata the path checks read.
//!
//! Dependency direction: [`spanbay_base`] and [`spanbay_model`]. `spanbay-agent` runs the tools
//! and asks this crate; nothing here names the agent harness.

pub mod path_guard;
pub mod permissions;
pub mod secret_guard;
pub mod seen_hosts;
#[cfg(test)]
mod test_dir;
pub mod untrusted;
