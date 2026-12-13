//! Wire facts about upstream protocols: endpoint suffixes, authentication, URL building.
//!
//! Single responsibility: everything needed to address one provider endpoint, and nothing about
//! message conversion (that lives in `adapters`). The identifiers serialize exactly as the
//! provider presets (`fixtures/llm-presets.json`) spell them.
//!
//! A request URL is `base_url + path_prefix + suffix`. The suffix belongs to the protocol:
//! `/chat/completions`, `/responses`, `/messages`, `/embeddings`, `/systemone`, `/decisions`, and
//! for Gemini `/models/{model}:generateContent` or `:streamGenerateContent?alt=sse`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use spanbay_base::error::AppError;

/// Default `anthropic-version` header when a provider does not pin one.
pub const DEFAULT_ANTHROPIC_VERSION: &str = "2023-06-01";

/// An upstream (and gateway-facing) API family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// OpenAI Chat Completions.
    OpenaiChat,
    /// OpenAI Responses.
    OpenaiResponses,
    /// Anthropic Messages.
    AnthropicMessages,
    /// Gemini native (`generateContent`, `embedContent`).
    Gemini,
    /// OpenAI-style embeddings.
    Embeddings,
    /// TypeSafe-style decision API (`/systemone`).
    DecisionSystemone,
    /// OpenAI decision API (`/decisions`).
    DecisionOpenai,
}

impl Protocol {
    /// Every protocol, in the order the UI lists them.
    pub const ALL: [Protocol; 7] = [
        Protocol::OpenaiChat,
        Protocol::OpenaiResponses,
        Protocol::AnthropicMessages,
        Protocol::Gemini,
        Protocol::Embeddings,
        Protocol::DecisionSystemone,
        Protocol::DecisionOpenai,
    ];

    /// The identifier used in presets, the database and DTOs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenaiChat => "openai_chat",
            Self::OpenaiResponses => "openai_responses",
            Self::AnthropicMessages => "anthropic_messages",
            Self::Gemini => "gemini",
            Self::Embeddings => "embeddings",
            Self::DecisionSystemone => "decision_systemone",
            Self::DecisionOpenai => "decision_openai",
        }
    }

    /// Parses [`Protocol::as_str`] output.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|protocol| protocol.as_str() == text)
    }

    /// Whether the protocol carries chat (the hub-convertible families).
    #[must_use]
    pub const fn is_chat(self) -> bool {
        matches!(
            self,
            Self::OpenaiChat | Self::OpenaiResponses | Self::AnthropicMessages | Self::Gemini
        )
    }

    /// Whether the protocol is a decision API (it answers typed questions, not chat).
    #[must_use]
    pub const fn is_decision(self) -> bool {
        matches!(self, Self::DecisionSystemone | Self::DecisionOpenai)
    }

    /// The fixed URL suffix; Gemini's depends on the model (see [`endpoint_url`]).
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::OpenaiChat => "/chat/completions",
            Self::OpenaiResponses => "/responses",
            Self::AnthropicMessages => "/messages",
            Self::Gemini => "/models/{model}:generateContent",
            Self::Embeddings => "/embeddings",
            Self::DecisionSystemone => "/systemone",
            Self::DecisionOpenai => "/decisions",
        }
    }
}

/// How the secret travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthStyle {
    /// `Authorization: Bearer <key>`. On the Anthropic Messages protocol this also sends
    /// `x-api-key`, because compat layers accept either and vendors disagree on which.
    #[default]
    Bearer,
    /// `x-api-key: <key>` only.
    XApiKey,
    /// `x-goog-api-key: <key>`.
    XGoogApiKey,
    /// `Authorization: <key>` with no scheme (Zhipu and compatible endpoints).
    RawAuthorization,
    /// No credential (local runtimes).
    None,
}

/// How a provider wants reasoning requested on OpenAI-compatible chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningStyle {
    /// Top-level `reasoning_effort`.
    ReasoningEffort,
    /// `reasoning: {"effort": …}` (OpenRouter, Together).
    ReasoningObject,
    /// `thinking: {"type": "enabled"|"disabled"}` (DeepSeek, Zhipu, Doubao, Hunyuan, Qianfan).
    ThinkingType,
    /// `enable_thinking` plus `thinking_budget` (Qwen, SiliconFlow).
    EnableThinking,
    /// `chat_template_kwargs: {"enable_thinking": …}` (vLLM).
    ChatTemplateKwargs,
    /// Anthropic `thinking` with adaptive/budget settings.
    AnthropicAdaptive,
    /// Gemini `generationConfig.thinkingConfig.thinkingLevel`.
    GeminiThinkingLevel,
    /// Send no reasoning controls at all (the provider rejects or ignores them).
    None,
}

/// Per-provider behaviour differences the adapters honour. Every flag is optional: `None`
/// follows the provider's preset, then the codec's own rule. `drop_sampling_params` and
/// `reasoning_request` act on every chat codec, `anthropic_version` on Messages, the rest on Chat
/// Completions only; `no_done_sentinel` is read by no codec.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quirks {
    /// Pinned `anthropic-version` header value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_version: Option<String>,
    /// How reasoning is requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_request: Option<ReasoningStyle>,
    /// Name of the response field carrying reasoning text (`reasoning_content`, `reasoning`,
    /// `thinking`); `None` means the adapter's default set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_response_field: Option<String>,
    /// Sampling parameters (`temperature`, `top_p`, …) are rejected or ignored: do not send them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_sampling_params: Option<bool>,
    /// Reasoning text must be sent back with tool results or the provider answers 400.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_reasoning_in_tool_turns: Option<bool>,
    /// The stream ends without a `[DONE]` sentinel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_done_sentinel: Option<bool>,
    /// Headers added to every request.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_headers: BTreeMap<String, String>,
    /// Whether the gateway lists this provider's models by direct id in `GET /v1/models`
    /// (`None`: on up to 50 enabled models, off above; direct ids still resolve either way).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_in_models: Option<bool>,
    /// Whether the system prompt on Chat Completions is sent with role `"system"` rather than
    /// `"developer"` (`None`: follows preset, defaulting to `"system"`; `Some(false)` sends `"developer"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub developer_role_as_system: Option<bool>,
    /// Whether streams ask for token usage (`stream_options.include_usage` on chat); `None` is
    /// Auto, the codec's own behaviour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_usage: Option<bool>,
    /// The Chat Completions field that carries the output cap; `None` is Auto (the model rule).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens_field: Option<MaxTokensField>,
    /// Whether a request with tools goes over Responses when the provider speaks it; `None` is
    /// Auto (see [`Quirks::tools_via_responses_for`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_via_responses: Option<bool>,
    /// How the relay prices its models against the official prices. Read by no codec: the
    /// price resolver applies it to every price that is not the provider's own row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_pricing: Option<crate::model_catalog::RelayPricing>,
}

impl Quirks {
    /// Whether sampling parameters are left out.
    #[must_use]
    pub fn drops_sampling(&self) -> bool {
        self.drop_sampling_params == Some(true)
    }

    /// Whether reasoning text goes back with tool results (Chat Completions).
    #[must_use]
    pub fn echoes_reasoning(&self) -> bool {
        self.echo_reasoning_in_tool_turns == Some(true)
    }

    /// These quirks with every unset flag taken from `preset` (Auto follows the preset).
    /// An explicit value, `false` included, stays.
    #[must_use]
    pub fn or_preset(mut self, preset: &Quirks) -> Self {
        fn fill<T: Clone>(slot: &mut Option<T>, preset: &Option<T>) {
            if slot.is_none() {
                slot.clone_from(preset);
            }
        }
        fill(&mut self.anthropic_version, &preset.anthropic_version);
        fill(&mut self.reasoning_request, &preset.reasoning_request);
        fill(
            &mut self.reasoning_response_field,
            &preset.reasoning_response_field,
        );
        fill(&mut self.drop_sampling_params, &preset.drop_sampling_params);
        fill(
            &mut self.echo_reasoning_in_tool_turns,
            &preset.echo_reasoning_in_tool_turns,
        );
        fill(&mut self.no_done_sentinel, &preset.no_done_sentinel);
        fill(&mut self.list_in_models, &preset.list_in_models);
        fill(
            &mut self.developer_role_as_system,
            &preset.developer_role_as_system,
        );
        fill(&mut self.stream_usage, &preset.stream_usage);
        fill(&mut self.max_tokens_field, &preset.max_tokens_field);
        fill(&mut self.tools_via_responses, &preset.tools_via_responses);
        self
    }

    /// Whether a request with tools to `model` goes over Responses: the setting, else
    /// Auto, which says yes for OpenAI's reasoning models (`gpt-5…`, `o1`, `o3`, `o4…` on a
    /// provider that asks for reasoning with `reasoning_effort`): their Chat Completions endpoint
    /// refuses function tools together with reasoning.
    #[must_use]
    pub fn tools_via_responses_for(&self, model: &str) -> bool {
        if let Some(setting) = self.tools_via_responses {
            return setting;
        }
        let id = model
            .rsplit('/')
            .next()
            .unwrap_or(model)
            .to_ascii_lowercase();
        let reasoning_family = id.starts_with("gpt-5")
            || ["o1", "o3", "o4"]
                .iter()
                .any(|family| id == *family || id.starts_with(&format!("{family}-")));
        self.reasoning_request == Some(ReasoningStyle::ReasoningEffort) && reasoning_family
    }
}

/// The Chat Completions field that carries the output-token cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaxTokensField {
    /// `max_tokens` (the classic field most compatible servers read).
    MaxTokens,
    /// `max_completion_tokens` (OpenAI reasoning models and newer servers).
    MaxCompletionTokens,
}

/// One protocol a provider speaks, with where it lives and how it authenticates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderEndpoint {
    /// The API family.
    pub protocol: Protocol,
    /// Path between `base_url` and the protocol suffix (`/v1`, `/api/paas/v4`, or empty).
    #[serde(default)]
    pub path_prefix: String,
    /// Authentication for this endpoint; `None` uses the provider's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthStyle>,
    /// How `base_url + path_prefix` becomes a request URL.
    #[serde(default, skip_serializing_if = "EndpointUrlMode::is_standard")]
    pub url_mode: EndpointUrlMode,
    /// Whether the endpoint is in use. A disabled endpoint keeps its prefix and auth override but
    /// is no available protocol for routing, probes or listings.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

/// Serde default of [`ProviderEndpoint::enabled`]: rows written before the field load enabled.
const fn default_true() -> bool {
    true
}

/// Whether `value` is `true` (serde skips the default).
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_true(value: &bool) -> bool {
    *value
}

/// How an endpoint's typed address turns into the request URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointUrlMode {
    /// `base_url + path_prefix + protocol suffix` (the default).
    #[default]
    Standard,
    /// The user typed the complete request URL (a trailing `#` in other tools): `base_url +
    /// path_prefix` is used verbatim, nothing is appended. A Gemini `{model}` placeholder is
    /// still filled.
    AsTyped,
}

impl EndpointUrlMode {
    /// Whether this is [`EndpointUrlMode::Standard`] (serde skips the default).
    #[must_use]
    pub const fn is_standard(&self) -> bool {
        matches!(self, Self::Standard)
    }
}

/// The kind of gateway software (or vendor) behind a base URL, as the sniffer identifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayFamily {
    /// The model vendor's own API.
    Official,
    /// QuantumNous new-api.
    NewApi,
    /// one-api.
    OneApi,
    /// Veloera.
    Veloera,
    /// done-hub.
    DoneHub,
    /// rix-api.
    RixApi,
    /// sub2api.
    Sub2Api,
    /// VoAPI.
    VoApi,
    /// LiteLLM proxy.
    LiteLlm,
    /// OpenRouter.
    OpenRouter,
    /// CLIProxyAPI.
    CliProxyApi,
    /// Vercel AI Gateway.
    VercelAiGateway,
    /// Ollama.
    Ollama,
    /// LM Studio.
    LmStudio,
    /// vLLM.
    Vllm,
    /// llama.cpp server.
    LlamaCpp,
    /// SGLang.
    Sglang,
    /// LocalAI.
    LocalAi,
    /// An OpenAI-compatible service that matched no known family.
    UnknownCompatible,
}

/// Builds the request URL for `protocol` against `base_url` + `path_prefix`.
///
/// `model` fills Gemini's `{model}` (a leading `models/` is dropped). `stream` selects Gemini's
/// `:streamGenerateContent?alt=sse`; other protocols stream by a body flag, not by URL.
///
/// # Errors
/// [`AppError::Validation`] when a Gemini URL is requested without a model.
pub fn endpoint_url(
    base_url: &str,
    path_prefix: &str,
    mode: EndpointUrlMode,
    protocol: Protocol,
    model: Option<&str>,
    stream: bool,
) -> Result<String, AppError> {
    let base = base_url.trim().trim_end_matches('/');
    let prefix = path_prefix.trim().trim_end_matches('/');
    let prefix = if prefix.is_empty() || prefix.starts_with('/') {
        prefix.to_owned()
    } else {
        format!("/{prefix}")
    };
    let gemini_model = || {
        model
            .map(|m| m.trim().trim_start_matches("models/"))
            .filter(|m| !m.is_empty())
            .ok_or_else(|| AppError::validation("a Gemini request needs a model id"))
    };
    if mode == EndpointUrlMode::AsTyped {
        let typed = format!("{base}{prefix}");
        return Ok(
            if protocol == Protocol::Gemini && typed.contains("{model}") {
                typed.replace("{model}", gemini_model()?)
            } else {
                typed
            },
        );
    }
    let suffix = match protocol {
        Protocol::Gemini => {
            let model = gemini_model()?;
            let action = if stream {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            format!("/models/{model}:{action}")
        }
        other => other.suffix().to_owned(),
    };
    Ok(format!("{base}{prefix}{suffix}"))
}

/// URL of Gemini's single-text embedding method for `model`.
///
/// # Errors
/// [`AppError::Validation`] when `model` is empty.
pub fn gemini_embed_url(
    base_url: &str,
    path_prefix: &str,
    model: &str,
) -> Result<String, AppError> {
    let url = endpoint_url(
        base_url,
        path_prefix,
        EndpointUrlMode::Standard,
        Protocol::Gemini,
        Some(model),
        false,
    )?;
    Ok(url.replace(":generateContent", ":embedContent"))
}

/// URL of a provider's model-list endpoint (`models_endpoint` is relative to `base_url`).
#[must_use]
pub fn models_url(base_url: &str, models_endpoint: &str) -> String {
    let endpoint = models_endpoint.trim();
    let separator = if endpoint.starts_with('/') { "" } else { "/" };
    format!(
        "{}{separator}{endpoint}",
        base_url.trim().trim_end_matches('/')
    )
}

/// Request headers for one upstream call: authentication, version pins and the provider's extras.
///
/// `style` is the resolved style (endpoint override, else provider, else the protocol default).
#[must_use]
pub fn request_headers(
    protocol: Protocol,
    style: AuthStyle,
    secret: &str,
    quirks: &Quirks,
) -> Vec<(String, String)> {
    let mut headers = Vec::new();
    let secret = secret.trim();
    if !secret.is_empty() {
        match style {
            AuthStyle::Bearer => {
                headers.push(("authorization".to_owned(), format!("Bearer {secret}")));
                if protocol == Protocol::AnthropicMessages {
                    headers.push(("x-api-key".to_owned(), secret.to_owned()));
                }
            }
            AuthStyle::XApiKey => headers.push(("x-api-key".to_owned(), secret.to_owned())),
            AuthStyle::XGoogApiKey => {
                headers.push(("x-goog-api-key".to_owned(), secret.to_owned()));
            }
            AuthStyle::RawAuthorization => {
                headers.push(("authorization".to_owned(), secret.to_owned()));
            }
            AuthStyle::None => {}
        }
    }
    if protocol == Protocol::AnthropicMessages {
        let version = quirks
            .anthropic_version
            .as_deref()
            .unwrap_or(DEFAULT_ANTHROPIC_VERSION);
        headers.push(("anthropic-version".to_owned(), version.to_owned()));
    }
    for (name, value) in &quirks.extra_headers {
        headers.push((name.to_ascii_lowercase(), value.clone()));
    }
    headers
}

/// Rewrites the model of a same-protocol request body in place (Gemini carries it in the URL).
pub fn rewrite_model(protocol: Protocol, body: &mut Value, model: &str) {
    if protocol == Protocol::Gemini {
        return;
    }
    if let Some(object) = body.as_object_mut() {
        object.insert("model".to_owned(), Value::String(model.to_owned()));
    }
}

#[cfg(test)]
mod tests;
