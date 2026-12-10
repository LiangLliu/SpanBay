//! Supported AI coding tool identifier (`ClientApp`) and the ledger shape of an applied config
//! file (`AppliedFile`).
//!
//! Pure persisted vocabulary shared by `spanbay-llm-domain`, `spanbay-store`, `spanbay-client-config`,
//! and `spanbay-app-llm`; the file-I/O writers live in `spanbay-client-config`.

use serde::{Deserialize, Serialize};

use spanbay_base::error::AppError;

/// A supported AI coding tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClientApp {
    /// Anthropic Claude Code.
    #[serde(rename = "claude_code")]
    ClaudeCode,
    /// OpenAI Codex CLI.
    #[serde(rename = "codex")]
    Codex,
    /// OpenCode.
    #[serde(rename = "opencode")]
    OpenCode,
    /// Google Gemini CLI.
    #[serde(rename = "gemini_cli")]
    GeminiCli,
}

impl ClientApp {
    /// Every supported app, in display order.
    pub const ALL: [Self; 4] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::OpenCode,
        Self::GeminiCli,
    ];

    /// Stable identifier (matches the serde name).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::GeminiCli => "gemini_cli",
        }
    }

    /// The tool's product name.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::GeminiCli => "Gemini CLI",
        }
    }

    /// Parses the identifier produced by [`ClientApp::as_str`].
    ///
    /// # Errors
    /// [`AppError::Validation`] for an unknown identifier.
    pub fn parse(value: &str) -> Result<Self, AppError> {
        Self::ALL
            .into_iter()
            .find(|app| app.as_str() == value)
            .ok_or_else(|| AppError::validation(format!("unknown client app `{value}`")))
    }
}

/// A file `spanbay_client_config::apply` wrote; the caller stores one ledger row per entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedFile {
    /// Absolute display path of the written file.
    pub path: String,
    /// Display path of the backup (in the data folder) of the previous content, when the file
    /// existed.
    pub backup_path: Option<String>,
    /// SHA-256 (lower-case hex) of the content written; restore compares it with the file.
    pub sha256_after: String,
    /// `false` when the file was created by the write (restoring deletes it).
    pub existed_before: bool,
}
