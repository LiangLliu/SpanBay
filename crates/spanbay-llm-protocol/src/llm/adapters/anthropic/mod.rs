//! The Anthropic Messages codec: hub format <-> `/v1/messages`, on both sides of the gateway.
//!
//! `encode`/`decode` handle whole requests and responses (block builders and readers live in
//! `encode_blocks`/`decode_blocks`, the generation-dependent thinking shape in `thinking`);
//! `stream_decode`/`stream_encode` handle the SSE streams.

mod decode;
mod decode_blocks;
mod encode;
mod encode_blocks;
mod stream_decode;
mod stream_encode;
#[cfg(test)]
mod tests;
mod thinking;

use serde_json::{Map, Value, json};

use spanbay_base::error::AppError;
use spanbay_model::hub::{HubFinish, HubRequest, HubResponse, HubUsage};
use spanbay_model::wire::Protocol;

use crate::llm::adapters::{ChatCodec, EncodeCtx, InboundHint, StreamDecoder, StreamEncoder};

/// `max_tokens` when the request sets none; Anthropic requires the field.
const DEFAULT_MAX_TOKENS: u32 = 8192;
/// Appended to the system prompt for a JSON-object response format, which Anthropic lacks.
const JSON_OBJECT_NOTE: &str = "Respond with a single valid JSON object only.";
/// The protocol this codec speaks; signatures it produced need no `pdk1.` envelope.
const OWN: Protocol = Protocol::AnthropicMessages;
/// The web search tool type; the suffix is Anthropic's dated tool version.
const WEB_SEARCH_TOOL: &str = "web_search_20250305";

/// The Anthropic Messages codec (`/v1/messages`).
pub(crate) struct AnthropicMessages;

impl ChatCodec for AnthropicMessages {
    fn protocol(&self) -> Protocol {
        OWN
    }

    fn encode_request(&self, req: &HubRequest, ctx: &EncodeCtx<'_>) -> Result<Value, AppError> {
        encode::request(req, ctx)
    }

    fn decode_response(&self, body: &Value) -> Result<HubResponse, AppError> {
        decode::response(body)
    }

    fn stream_decoder(&self) -> Box<dyn StreamDecoder> {
        Box::new(stream_decode::Decoder::default())
    }

    fn decode_request(&self, body: &Value, hint: &InboundHint) -> Result<HubRequest, AppError> {
        decode::request(body, hint)
    }

    fn encode_response(&self, response: &HubResponse) -> Value {
        encode::response(response)
    }

    fn stream_encoder(&self) -> Box<dyn StreamEncoder> {
        Box::new(stream_encode::Encoder::default())
    }

    /// Anthropic error bodies carry no status; it picks the official error type instead.
    fn encode_error(&self, status: u16, message: &str, kind: &str) -> Value {
        json!({"type": "error", "error": {
            "type": ErrorType::of(Some(status), Some(kind)).as_str(),
            "message": message,
        }})
    }
}

/// The message of an Anthropic error body, or the whole body when it has none.
fn error_text(body: &Value) -> String {
    body.pointer("/error/message")
        .and_then(Value::as_str)
        .map_or_else(|| body.to_string(), str::to_owned)
}

/// The official `error.type` values of the Messages API (docs/architecture.md §8: a client of
/// this protocol never reads another dialect's error word).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErrorType {
    InvalidRequest,
    Authentication,
    Billing,
    Permission,
    NotFound,
    Conflict,
    RequestTooLarge,
    RateLimit,
    Api,
    Timeout,
    Overloaded,
}

impl ErrorType {
    fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request_error",
            Self::Authentication => "authentication_error",
            Self::Billing => "billing_error",
            Self::Permission => "permission_error",
            Self::NotFound => "not_found_error",
            Self::Conflict => "conflict_error",
            Self::RequestTooLarge => "request_too_large",
            Self::RateLimit => "rate_limit_error",
            Self::Api => "api_error",
            Self::Timeout => "timeout_error",
            Self::Overloaded => "overloaded_error",
        }
    }

    /// An official type word, or a foreign one (OpenAI, Gemini status names) with the same
    /// meaning; `None` for a word that says nothing (`upstream_error`, `server_error`...).
    fn parse(kind: &str) -> Option<Self> {
        Some(match kind {
            "invalid_request_error"
            | "invalid_request"
            | "INVALID_ARGUMENT"
            | "FAILED_PRECONDITION" => Self::InvalidRequest,
            "authentication_error" | "invalid_api_key" | "UNAUTHENTICATED" => Self::Authentication,
            "billing_error" | "insufficient_quota" => Self::Billing,
            "permission_error" | "PERMISSION_DENIED" => Self::Permission,
            "not_found_error" | "model_not_found" | "NOT_FOUND" => Self::NotFound,
            "conflict_error" => Self::Conflict,
            "request_too_large" => Self::RequestTooLarge,
            "rate_limit_error" | "rate_limit_exceeded" | "RESOURCE_EXHAUSTED" => Self::RateLimit,
            "api_error" | "INTERNAL" => Self::Api,
            "timeout_error" | "DEADLINE_EXCEEDED" => Self::Timeout,
            "overloaded_error" | "UNAVAILABLE" => Self::Overloaded,
            _ => return None,
        })
    }

    /// The type of an error with this HTTP `status` (when known) and type word `kind`: a status
    /// the API documents one type for decides, else the word, else the status class.
    fn of(status: Option<u16>, kind: Option<&str>) -> Self {
        let documented = match status {
            Some(400 | 422) => Some(Self::InvalidRequest),
            Some(401) => Some(Self::Authentication),
            Some(402) => Some(Self::Billing),
            Some(403) => Some(Self::Permission),
            Some(404) => Some(Self::NotFound),
            Some(409) => Some(Self::Conflict),
            Some(413) => Some(Self::RequestTooLarge),
            Some(429) => Some(Self::RateLimit),
            Some(529) => Some(Self::Overloaded),
            _ => None,
        };
        documented
            .or_else(|| kind.and_then(Self::parse))
            .unwrap_or(match status {
                Some(408 | 504) => Self::Timeout,
                Some(503) => Self::Overloaded,
                Some(status) if (400..500).contains(&status) => Self::InvalidRequest,
                _ => Self::Api,
            })
    }
}

/// Reads a `stop_reason`. Every documented value maps; an undocumented one (a relay's own word)
/// reads as a normal end so it never reaches a client of another protocol verbatim.
fn decode_stop_reason(reason: Option<&str>) -> HubFinish {
    match reason {
        Some("max_tokens" | "model_context_window_exceeded") => HubFinish::Length,
        Some("pause_turn") => HubFinish::Pause,
        Some("tool_use") => HubFinish::ToolCalls,
        Some("refusal") => HubFinish::ContentFilter,
        _ => HubFinish::Stop,
    }
}

/// The `stop_reason` of a hub finish; another protocol's own reason becomes `end_turn`, the only
/// documented value that claims nothing more than "the answer ended". An answer that carries a
/// refusal (OpenAI's `refusal` text) and otherwise ended normally stopped for `refusal`.
fn client_stop_reason(finish: &HubFinish, refused: bool) -> &'static str {
    match finish {
        HubFinish::Stop | HubFinish::Other(_) if refused => "refusal",
        HubFinish::Stop | HubFinish::Other(_) => "end_turn",
        HubFinish::Length => "max_tokens",
        HubFinish::Pause => "pause_turn",
        HubFinish::ToolCalls => "tool_use",
        HubFinish::ContentFilter => "refusal",
    }
}

/// Reads an Anthropic `usage` object into hub usage.
///
/// Anthropic's `input_tokens` excludes cache reads and writes, while the hub's is the total, so
/// the three are added. In a stream, `base` holds what earlier events reported (`message_start`):
/// a `message_delta` that carries only cache fields then rebuilds the raw input from `base`, and
/// every field it omits keeps the `base` value. `ephemeral_1h_input_tokens == 0` counts as absent.
fn read_usage(usage: &Value, base: &HubUsage) -> HubUsage {
    let get = |key: &str| usage.get(key).and_then(Value::as_u64);
    let (input, read, write) = (
        get("input_tokens"),
        get("cache_read_input_tokens"),
        get("cache_creation_input_tokens"),
    );
    let input_tokens = if input.is_some() || read.is_some() || write.is_some() {
        let read_total = read.or(base.cached_input_tokens);
        let write_total = write.or(base.cache_write_tokens);
        Some(
            input
                .unwrap_or_else(|| uncached_input_tokens(base))
                .saturating_add(read_total.unwrap_or(0))
                .saturating_add(write_total.unwrap_or(0)),
        )
    } else {
        None
    };
    HubUsage {
        input_tokens,
        output_tokens: get("output_tokens"),
        cached_input_tokens: read.or(base.cached_input_tokens),
        cache_write_tokens: write.or(base.cache_write_tokens),
        cache_write_long_tokens: usage
            .pointer("/cache_creation/ephemeral_1h_input_tokens")
            .and_then(Value::as_u64)
            .filter(|tokens| *tokens > 0)
            .or(base.cache_write_long_tokens),
        reasoning_tokens: usage
            .pointer("/output_tokens_details/thinking_tokens")
            .and_then(Value::as_u64)
            .or(base.reasoning_tokens),
    }
}

/// The hub's total input minus cache reads and writes: Anthropic's `input_tokens`.
fn uncached_input_tokens(usage: &HubUsage) -> u64 {
    usage
        .input_tokens
        .unwrap_or(0)
        .saturating_sub(usage.cached_input_tokens.unwrap_or(0))
        .saturating_sub(usage.cache_write_tokens.unwrap_or(0))
}

/// The `usage` object of a response body; the inverse of [`read_usage`].
fn usage_json(usage: &HubUsage) -> Value {
    let mut out = Map::new();
    out.insert("input_tokens".into(), json!(uncached_input_tokens(usage)));
    out.insert(
        "output_tokens".into(),
        json!(usage.output_tokens.unwrap_or(0)),
    );
    out.insert(
        "cache_read_input_tokens".into(),
        json!(usage.cached_input_tokens.unwrap_or(0)),
    );
    out.insert(
        "cache_creation_input_tokens".into(),
        json!(usage.cache_write_tokens.unwrap_or(0)),
    );
    usage_details(usage, &mut out);
    Value::Object(out)
}

/// Writes the breakdowns hub usage knows: `cache_creation` by TTL when a one-hour write is known,
/// `output_tokens_details.thinking_tokens` when reasoning is.
fn usage_details(usage: &HubUsage, out: &mut Map<String, Value>) {
    if let Some(long) = usage.cache_write_long_tokens {
        let short = usage.cache_write_tokens.unwrap_or(0).saturating_sub(long);
        out.insert(
            "cache_creation".into(),
            json!({"ephemeral_1h_input_tokens": long, "ephemeral_5m_input_tokens": short}),
        );
    }
    if let Some(thinking) = usage.reasoning_tokens {
        out.insert(
            "output_tokens_details".into(),
            json!({"thinking_tokens": thinking}),
        );
    }
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}
