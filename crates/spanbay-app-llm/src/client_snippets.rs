//! The copyable gateway settings of every supported client.
//!
//! Single responsibility: [`llm_client_snippets_impl`] renders, for one client, the standard
//! settings that point it at the gateway (address, token, model) as copyable blocks, plus the
//! files the user merges them into by hand. SpanBay never reads or writes another program's
//! config (D-392). The answer holds the token *placeholder* only: the one component that holds a
//! freshly revealed token splices it in.
//!
//! Keys, verified against the vendors' docs (2026-11-07). `GW` is the gateway root without a
//! trailing slash, `TOKEN` the token placeholder, `MODEL` the model's name form:
//!
//! | Client | File | Keys |
//! |--------|------|------|
//! | Claude Code | `~/.claude/settings.json` | `env.ANTHROPIC_BASE_URL = GW` (root, no `/v1`), `env.ANTHROPIC_AUTH_TOKEN`, `env.ANTHROPIC_MODEL`, `env.ANTHROPIC_DEFAULT_OPUS_MODEL`, `env.ANTHROPIC_DEFAULT_SONNET_MODEL` = `MODEL`, `env.ANTHROPIC_DEFAULT_HAIKU_MODEL` = the fast model or `MODEL` |
//! | Codex CLI | `~/.codex/config.toml` | `model_provider = "spanbay"`, `model`, `[model_providers.spanbay]` with `name`, `base_url = GW/v1`, `wire_api = "responses"`, `env_key = "SPANBAY_API_KEY"` (the token stays in the environment, never in the file); known facts as `model_context_window`, `model_max_output_tokens`, `model_supports_reasoning_summaries` |
//! | OpenCode | `~/.config/opencode/opencode.json` | `provider.spanbay = {npm: "@ai-sdk/openai-compatible", name, options{baseURL: GW/v1, apiKey}, models{MODEL: {name, limit{context, output}, reasoning, tool_call, attachment}}}`, `model = "spanbay/MODEL"` |
//! | Gemini CLI | `~/.gemini/.env`, `~/.gemini/settings.json` | `.env`: `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL = GW` (root; the SDK appends `/v1beta`); `security.auth.selectedType = "gemini-api-key"`, `model.name` |
//!
//! Sources: <https://code.claude.com/docs/en/env-vars>,
//! <https://developers.openai.com/codex/config-reference>, <https://opencode.ai/docs/providers/>,
//! <https://github.com/google-gemini/gemini-cli/blob/main/docs/reference/configuration.md>.

use serde::{Deserialize, Serialize};
use serde_json::json;

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::capabilities::Capability;

/// What blocks show in place of a token; the UI splices in a token it just revealed.
pub const TOKEN_PLACEHOLDER: &str = "YOUR_SPANBAY_TOKEN";
/// What blocks show in place of a model when the gateway has none enabled.
pub const MODEL_PLACEHOLDER: &str = "YOUR_MODEL";
/// The variable Codex reads the token from (`env_key`).
const CODEX_KEY_VAR: &str = "SPANBAY_API_KEY";
/// Zed's `max_tokens` when the model has no known context window.
const DEFAULT_MAX_TOKENS: u64 = 128_000;

/// A client configured by hand from copyable blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetClient {
    /// Anthropic Claude Code.
    ClaudeCode,
    /// OpenAI Codex CLI.
    Codex,
    /// OpenCode.
    OpenCode,
    /// Google Gemini CLI.
    GeminiCli,
    /// Cursor (needs a public HTTPS address).
    Cursor,
    /// Zed.
    Zed,
    /// Cherry Studio.
    CherryStudio,
    /// A plain environment-variable block for any other tool.
    GenericEnv,
}

impl SnippetClient {
    /// Every client, in display order.
    pub const ALL: [Self; 8] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::OpenCode,
        Self::GeminiCli,
        Self::Cursor,
        Self::Zed,
        Self::CherryStudio,
        Self::GenericEnv,
    ];

    /// The product name (the generic block has no product; the UI names it).
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::GeminiCli => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::Zed => "Zed",
            Self::CherryStudio => "Cherry Studio",
            Self::GenericEnv => "Environment variables",
        }
    }

    /// The files the user merges the blocks into, as the tool documents them.
    #[must_use]
    pub const fn files(self) -> &'static [&'static str] {
        match self {
            Self::ClaudeCode => &["~/.claude/settings.json"],
            Self::Codex => &["~/.codex/config.toml"],
            Self::OpenCode => &["~/.config/opencode/opencode.json"],
            Self::GeminiCli => &["~/.gemini/.env", "~/.gemini/settings.json"],
            Self::Zed => &["~/.config/zed/settings.json"],
            Self::Cursor | Self::CherryStudio | Self::GenericEnv => &[],
        }
    }
}

/// How loudly a note speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetTone {
    /// Something to know.
    Info,
    /// Something that may stop it from working.
    Warn,
}

/// A line of advice above the blocks of a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetNote {
    /// How loudly it speaks.
    pub tone: SnippetTone,
    /// A stable code (`generic_docker`, `cursor_public_https`) the UI maps to its own words.
    pub code: String,
    /// The note in English, for a UI that has no words for `code`.
    pub text: String,
}

/// One copyable block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetBlockView {
    /// A stable id derived from the title (`settings-json`, `config-toml`, `steps`).
    pub id: String,
    /// Heading above the block.
    pub title: String,
    /// Syntax name (`json`, `toml`, `bash`, `text`).
    pub language: String,
    /// The text the copy button puts on the clipboard, with the token placeholder in it.
    pub text: String,
}

/// The files, notes and blocks of one client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetSet {
    /// The files the user edits by hand (empty for clients set up in their own UI).
    pub files: Vec<String>,
    /// Advice above the blocks.
    pub notes: Vec<SnippetNote>,
    /// What to copy.
    pub blocks: Vec<SnippetBlockView>,
}

/// What the gateway knows about a model, for the clients that cannot tell a `provider/model`
/// name's family. `None` is unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Facts {
    context: Option<u64>,
    max_output: Option<u64>,
    reasoning: Option<bool>,
    tool_call: Option<bool>,
    attachment: Option<bool>,
}

/// The validated values every block is built from.
struct Values<'a> {
    gateway: &'a str,
    model: &'a str,
    fast: &'a str,
    facts: Facts,
}

/// `url` without blanks and trailing slashes.
///
/// # Errors
/// [`AppError::validation`] unless it is an http(s) URL with a host.
fn check_gateway_url(url: &str) -> Result<&str, AppError> {
    let gateway = url.trim().trim_end_matches('/');
    let valid = url::Url::parse(gateway)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some());
    if valid {
        Ok(gateway)
    } else {
        Err(AppError::validation(format!(
            "gateway URL `{gateway}` is not a valid http(s) URL"
        )))
    }
}

/// A model name without surrounding blanks, safe to splice into the blocks.
///
/// # Errors
/// [`AppError::validation`] when it is empty or holds quotes, backslashes or control characters.
fn check_model(model: &str) -> Result<&str, AppError> {
    let model = model.trim();
    if model.is_empty()
        || model
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\'))
    {
        return Err(AppError::validation(
            "model must be non-empty and contain no quotes, backslashes or control characters",
        ));
    }
    Ok(model)
}

fn id_of(title: &str) -> String {
    let mut id = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.ends_with('-') && !id.is_empty() {
            id.push('-');
        }
    }
    id.trim_end_matches('-').to_owned()
}

fn block(title: &str, language: &str, text: impl Into<String>) -> SnippetBlockView {
    SnippetBlockView {
        id: id_of(title),
        title: title.to_owned(),
        language: language.to_owned(),
        text: text.into(),
    }
}

fn note(tone: SnippetTone, code: &str, text: &str) -> SnippetNote {
    SnippetNote {
        tone,
        code: code.to_owned(),
        text: text.to_owned(),
    }
}

fn pretty(value: &serde_json::Value) -> String {
    // Serialising a `Value` built by `json!` cannot fail.
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// The notes and blocks of `client`; pure over validated values.
fn render(client: SnippetClient, v: &Values<'_>) -> (Vec<SnippetNote>, Vec<SnippetBlockView>) {
    let Values {
        gateway,
        model,
        fast,
        facts,
    } = *v;
    let token = TOKEN_PLACEHOLDER;
    match client {
        SnippetClient::ClaudeCode => (
            Vec::new(),
            vec![block(
                "settings.json",
                "json",
                pretty(&json!({ "env": {
                    "ANTHROPIC_BASE_URL": gateway,
                    "ANTHROPIC_AUTH_TOKEN": token,
                    "ANTHROPIC_MODEL": model,
                    "ANTHROPIC_DEFAULT_OPUS_MODEL": model,
                    "ANTHROPIC_DEFAULT_SONNET_MODEL": model,
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL": fast,
                } })),
            )],
        ),
        SnippetClient::Codex => {
            let mut toml = format!("model_provider = \"spanbay\"\nmodel = \"{model}\"\n");
            if let Some(context) = facts.context {
                toml.push_str(&format!("model_context_window = {context}\n"));
            }
            if let Some(output) = facts.max_output {
                toml.push_str(&format!("model_max_output_tokens = {output}\n"));
            }
            if let Some(reasoning) = facts.reasoning {
                toml.push_str(&format!(
                    "model_supports_reasoning_summaries = {reasoning}\n"
                ));
            }
            toml.push_str(&format!(
                "\n[model_providers.spanbay]\nname = \"SpanBay\"\nbase_url = \"{gateway}/v1\"\n\
                 wire_api = \"responses\"\nenv_key = \"{CODEX_KEY_VAR}\"\n"
            ));
            (
                Vec::new(),
                vec![
                    block("config.toml", "toml", toml),
                    block(
                        "Environment variable",
                        "bash",
                        format!("export {CODEX_KEY_VAR}={token}"),
                    ),
                ],
            )
        }
        SnippetClient::OpenCode => {
            let mut entry = serde_json::Map::new();
            entry.insert("name".to_owned(), model.into());
            if let (Some(context), Some(output)) = (facts.context, facts.max_output) {
                entry.insert(
                    "limit".to_owned(),
                    json!({ "context": context, "output": output }),
                );
            }
            for (key, known) in [
                ("reasoning", facts.reasoning),
                ("tool_call", facts.tool_call),
                ("attachment", facts.attachment),
            ] {
                if let Some(known) = known {
                    entry.insert(key.to_owned(), known.into());
                }
            }
            let config = json!({
                "$schema": "https://opencode.ai/config.json",
                "model": format!("spanbay/{model}"),
                "provider": { "spanbay": {
                    "npm": "@ai-sdk/openai-compatible",
                    "name": "SpanBay",
                    "options": { "baseURL": format!("{gateway}/v1"), "apiKey": token },
                    "models": serde_json::Map::from_iter([(model.to_owned(), entry.into())]),
                } },
            });
            (
                Vec::new(),
                vec![block("opencode.json", "json", pretty(&config))],
            )
        }
        SnippetClient::GeminiCli => (
            Vec::new(),
            vec![
                block(
                    ".env",
                    "bash",
                    format!("GEMINI_API_KEY={token}\nGOOGLE_GEMINI_BASE_URL={gateway}"),
                ),
                block(
                    "settings.json",
                    "json",
                    pretty(&json!({
                        "security": { "auth": { "selectedType": "gemini-api-key" } },
                        "model": { "name": model },
                    })),
                ),
            ],
        ),
        SnippetClient::Zed => (
            Vec::new(),
            vec![
                block(
                    "settings.json",
                    "json",
                    pretty(&json!({
                        "language_models": { "openai_compatible": { "spanbay": {
                            "api_url": format!("{gateway}/v1"),
                            "available_models": [{
                                "name": model,
                                "display_name": format!("SpanBay {model}"),
                                "max_tokens": facts.context.unwrap_or(DEFAULT_MAX_TOKENS),
                            }],
                        } } }
                    })),
                ),
                block(
                    "Environment variable",
                    "bash",
                    format!("SPANBAY_API_KEY={token}"),
                ),
            ],
        ),
        // Cherry Studio appends `/v1` to the root itself.
        SnippetClient::CherryStudio => (
            Vec::new(),
            vec![block(
                "Steps",
                "text",
                format!(
                    "1. Settings > Model Provider > Add, type OpenAI.\n\
                     2. API address: {gateway}\n\
                     3. API key: {token}\n\
                     4. Add model: {model}"
                ),
            )],
        ),
        SnippetClient::Cursor => (
            vec![note(
                SnippetTone::Warn,
                "cursor_public_https",
                "Cursor sends model requests from its own servers, so 127.0.0.1 and \
                 local-network addresses do not work. Cursor needs a public HTTPS address, which \
                 SpanBay does not provide. A tunnel plus an allowed host (Gateway > Access) can \
                 reach the gateway: a token is still required, the gateway is then exposed to \
                 the internet, and tunnels are outside SpanBay's support.",
            )],
            vec![block(
                "Steps",
                "text",
                format!(
                    "1. Settings > Models > OpenAI API Key: {token}\n\
                     2. Override OpenAI Base URL: {gateway}/v1\n\
                     3. Add model: {model}"
                ),
            )],
        ),
        SnippetClient::GenericEnv => (
            vec![note(
                SnippetTone::Info,
                "generic_docker",
                "From a container or devcontainer use `host.docker.internal` instead of \
                 `127.0.0.1` and add it under Extra allowed hosts (Gateway > Access).",
            )],
            vec![
                block(
                    "Environment variables",
                    "bash",
                    format!(
                        "OPENAI_BASE_URL={gateway}/v1\nOPENAI_API_KEY={token}\n\
                         ANTHROPIC_BASE_URL={gateway}\nANTHROPIC_AUTH_TOKEN={token}\n\
                         GOOGLE_GEMINI_BASE_URL={gateway}\nGEMINI_API_KEY={token}"
                    ),
                ),
                block("Model name", "text", model),
            ],
        ),
    }
}

/// The name form of the model `reference` names and what the gateway knows about it; an
/// unresolvable reference is kept as typed, without facts.
fn resolve_model(state: &AppState, reference: &str) -> Result<(String, Facts), AppError> {
    let snapshot = state.llm.snapshot_blocking()?;
    let Some(model) = snapshot.resolve_ref(reference) else {
        return Ok((reference.trim().to_owned(), Facts::default()));
    };
    let facts = snapshot
        .models
        .iter()
        .find(|stored| stored.provider_id == model.provider_id && stored.model_id == model.model)
        .map_or_else(Facts::default, |stored| Facts {
            context: stored.context.filter(|context| *context > 0),
            max_output: stored.max_output.filter(|output| *output > 0),
            reasoning: stored.capabilities.known(Capability::Reasoning),
            tool_call: stored.capabilities.known(Capability::Tools),
            attachment: stored.capabilities.known(Capability::Vision),
        });
    Ok((
        snapshot.display_ref(&model.provider_id, &model.model),
        facts,
    ))
}

/// The files, notes and blocks of `client` for `model` (a model reference; `None` or blank
/// shows [`MODEL_PLACEHOLDER`]) at `address` (a gateway root such as `http://127.0.0.1:4141`).
/// `fast_model` is Claude Code's background model; `None` uses `model`.
///
/// # Errors
/// [`AppError::Validation`] for a bad address or model name.
pub fn llm_client_snippets_impl(
    state: &AppState,
    client: SnippetClient,
    address: &str,
    model: Option<&str>,
    fast_model: Option<&str>,
) -> Result<SnippetSet, AppError> {
    let present = |value: &&str| !value.trim().is_empty();
    let (model, facts) = match model.filter(present) {
        Some(reference) => resolve_model(state, reference)?,
        None => (MODEL_PLACEHOLDER.to_owned(), Facts::default()),
    };
    let fast = match fast_model.filter(present) {
        Some(reference) => resolve_model(state, reference)?.0,
        None => model.clone(),
    };
    let values = Values {
        gateway: check_gateway_url(address)?,
        model: check_model(&model)?,
        fast: check_model(&fast)?,
        facts,
    };
    let (notes, blocks) = render(client, &values);
    Ok(SnippetSet {
        files: client.files().iter().map(|&file| file.to_owned()).collect(),
        notes,
        blocks,
    })
}

#[cfg(test)]
mod tests;
