//! The chat/agent harness: sessions, the tool-calling runner, MCP client, web search, skills.
//!
//! Single responsibility: everything an agent conversation needs that is not LLM transport
//! (`crate::llm`) or storage plumbing (`spanbay_store::agent`). The use-cases live in
//! `app::agent_service`.

pub mod approvals;
pub mod attachments;
pub mod attention;
pub mod compaction;
pub mod context;
pub mod dto;
pub mod failure;
pub mod fetch;
pub mod gate;
pub mod git_head;
pub mod instructions;
pub mod limits;
pub mod login_path;
pub mod mcp;
pub use spanbay_model::agent as model;
pub mod permissions;
pub mod process_ledger;
pub mod prompt;
pub mod recovery;
pub mod registry;
pub mod retention;
pub mod runner;
pub mod runtime;
pub mod search;
pub mod secret_guard;
pub mod skills;
#[cfg(test)]
pub(crate) mod test_dir;
pub mod tool_output_files;
pub mod tools;
pub mod untrusted;

/// A random entity id (`<prefix>_<16 hex chars>`), the shape agent message rows use.
#[must_use]
pub fn prefixed_hex_id(prefix: &str) -> String {
    spanbay_base::id::prefixed_hex::<8>(prefix)
}

/// Whether an upper-cased environment variable name falls below the credential security floor
/// and must never be inherited by child processes (`shell` commands or MCP stdio servers).
#[must_use]
pub fn is_sensitive_env_name(upper: &str) -> bool {
    const FLOOR_PREFIXES: [&str; 3] = ["SPANBAY_", "AWS_", "AZURE_"];
    const FLOOR_WORDS: [&str; 6] = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL"];
    upper == "SSH_AUTH_SOCK"
        || FLOOR_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
        || FLOOR_WORDS.iter().any(|word| upper.contains(word))
}

/// Loads `network.ca_bundle_path` PEM bytes via [`spanbay_base::ca_bundle::load_ca_pem`] and
/// converts them into `reqwest::Certificate` roots for agent HTTP clients (`fetch`, `search`,
/// HTTP MCP).
///
/// # Errors
/// [`spanbay_base::error::AppError::Validation`] when the file cannot be read, exceeds 8 MiB, or
/// holds no valid PEM certificate.
pub(crate) fn load_ca_roots(
    path: &str,
) -> Result<Vec<reqwest::Certificate>, spanbay_base::error::AppError> {
    let pem = spanbay_base::ca_bundle::load_ca_pem(path)?;
    if pem.is_empty() {
        return Ok(Vec::new());
    }
    reqwest::Certificate::from_pem_bundle(&pem)
        .ok()
        .filter(|roots| !roots.is_empty())
        .ok_or_else(|| {
            spanbay_base::error::AppError::validation(
                "the CA bundle (network.ca_bundle_path) holds no certificate",
            )
        })
}
