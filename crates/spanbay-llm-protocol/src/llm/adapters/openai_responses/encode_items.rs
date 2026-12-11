//! Output items and the response envelope toward a client, shared by the whole-response encoder
//! and the stream encoder.

use serde_json::{Map, Value, json};

use spanbay_model::hub::{HubCitation, HubFinish, HubUsage, signature_usable, wrap_signature};
use spanbay_model::wire::Protocol;

use super::{OWN, REDACTED_MARK};
use crate::llm::adapters::{WEB_SEARCH_TOOL_NAME, insert_some, object, unix_now};

/// An `output_text` content part.
pub(super) fn output_text_part(text: &str, annotations: Vec<Value>) -> Value {
    object([
        ("type", "output_text".into()),
        ("text", text.into()),
        ("annotations", Value::Array(annotations)),
        ("logprobs", Value::Array(Vec::new())),
    ])
}

/// A `refusal` content part.
pub(super) fn refusal_part(text: &str) -> Value {
    object([("type", "refusal".into()), ("refusal", text.into())])
}

/// An assistant message item with its content parts.
pub(super) fn message_item(id: &str, status: &str, content: Vec<Value>) -> Value {
    object([
        ("id", id.into()),
        ("type", "message".into()),
        ("role", "assistant".into()),
        ("status", status.into()),
        ("content", Value::Array(content)),
    ])
}

/// A `url_citation` annotation whose range is shifted by `shift`, the UTF-16 length of the message
/// text before the cited part. A citation without a range covers the whole part (`len` units).
pub(super) fn annotation_json(citation: &HubCitation, shift: u32, len: u32) -> Value {
    json!({
        "type": "url_citation",
        "url": citation.url,
        "title": citation.title,
        "start_index": citation.start_index.map_or(shift, |start| start.saturating_add(shift)),
        "end_index": citation
            .end_index
            .map_or(shift.saturating_add(len), |end| end.saturating_add(shift)),
    })
}

/// A `web_search_call` output item.
pub(super) fn web_search_call_item(id: &str, status: &str, action: &Value) -> Value {
    json!({"id": id, "type": "web_search_call", "status": status, "action": action})
}

/// Whether a server tool call is a web search this protocol ran, the only one it can replay.
pub(super) fn is_own_search(origin: Option<Protocol>, name: &str) -> bool {
    name == WEB_SEARCH_TOOL_NAME && signature_usable(origin, OWN)
}

/// The `encrypted_content` that carries another protocol's reasoning proof to a client: its
/// signature, else its encrypted payload marked with [`REDACTED_MARK`], in a `pdk1.<origin>.`
/// envelope, so the client hands it back and `decode_items::reasoning_part` returns it to its
/// producer. An item with neither still gets the bare envelope: it marks the item as foreign, so a
/// same-protocol passthrough strips it instead of sending an unknown item id to OpenAI.
pub(super) fn foreign_payload(
    origin: Protocol,
    signature: Option<&str>,
    encrypted: Option<&str>,
) -> String {
    let payload = match (
        signature.filter(|s| !s.is_empty()),
        encrypted.filter(|e| !e.is_empty()),
    ) {
        (Some(signature), _) => signature.to_owned(),
        (None, Some(data)) => format!("{REDACTED_MARK}{data}"),
        (None, None) => String::new(),
    };
    wrap_signature(Some(origin), &payload, OWN)
}

/// A reasoning item toward a client. Reasoning from this protocol (or of unknown origin) keeps its
/// upstream id and encrypted payload; another protocol's reasoning goes out under
/// `synthesized_id` with its proof in `encrypted_content` ([`foreign_payload`]). Reasoning of
/// unknown origin with neither id nor text is dropped.
pub(super) fn client_reasoning_item(
    text: &str,
    signature: Option<&str>,
    encrypted: Option<&str>,
    id: Option<&str>,
    origin: Option<Protocol>,
    synthesized_id: &str,
) -> Option<Value> {
    match origin {
        Some(origin) if origin != OWN => {
            let payload = foreign_payload(origin, signature, encrypted);
            Some(reasoning_item(synthesized_id, text, Some(&payload)))
        }
        _ => match id {
            Some(id) => Some(reasoning_item(id, text, encrypted)),
            None if !text.is_empty() || encrypted.is_some() => {
                Some(reasoning_item(synthesized_id, text, encrypted))
            }
            None => None,
        },
    }
}

/// A `reasoning` item with an optional summary text and encrypted payload.
pub(super) fn reasoning_item(id: &str, text: &str, encrypted: Option<&str>) -> Value {
    let summary = if text.is_empty() {
        json!([])
    } else {
        json!([{"type": "summary_text", "text": text}])
    };
    let mut item = Map::new();
    item.insert("id".into(), id.into());
    item.insert("type".into(), "reasoning".into());
    item.insert("summary".into(), summary);
    insert_some(&mut item, "encrypted_content", encrypted);
    Value::Object(item)
}

/// A `function_call` output item.
pub(super) fn function_call_item(
    id: &str,
    status: &str,
    call_id: &str,
    name: &str,
    arguments: &str,
) -> Value {
    json!({
        "id": id,
        "type": "function_call",
        "call_id": call_id,
        "name": name,
        "arguments": arguments,
        "status": status,
    })
}

/// The response status and incomplete reason for a finish. Responses names only two incomplete
/// reasons: `Pause` (an unfinished answer) reads as `max_output_tokens`, a provider-specific
/// reason as completed.
pub(super) fn status_of(finish: &HubFinish) -> (&'static str, Option<&'static str>) {
    match finish {
        HubFinish::Length | HubFinish::Pause => ("incomplete", Some("max_output_tokens")),
        HubFinish::ContentFilter => ("incomplete", Some("content_filter")),
        HubFinish::Stop | HubFinish::ToolCalls | HubFinish::Other(_) => ("completed", None),
    }
}

/// The identity of a response, the same in every event of a stream.
pub(super) struct ResponseHead<'a> {
    pub(super) id: &'a str,
    pub(super) model: &'a str,
    pub(super) created_at: u64,
}

impl<'a> ResponseHead<'a> {
    pub(super) fn new(id: &'a str, model: &'a str) -> Self {
        Self {
            id,
            model,
            created_at: unix_now(),
        }
    }
}

/// How a response ended, for its envelope.
pub(super) enum Outcome<'a> {
    /// Still streaming: no usage yet.
    InProgress,
    /// Ended with a status from [`status_of`].
    Ended {
        status: &'static str,
        incomplete_reason: Option<&'static str>,
        usage: &'a HubUsage,
    },
    /// Failed with an error code and message.
    Failed {
        code: &'a str,
        message: &'a str,
        usage: &'a HubUsage,
    },
}

/// The `usage` object of a response.
fn usage_json(usage: &HubUsage) -> Value {
    let input = usage.input_tokens.unwrap_or(0);
    let output = usage.output_tokens.unwrap_or(0);
    json!({
        "input_tokens": input,
        "input_tokens_details": {"cached_tokens": usage.cached_input_tokens.unwrap_or(0)},
        "output_tokens": output,
        "output_tokens_details": {"reasoning_tokens": usage.reasoning_tokens.unwrap_or(0)},
        "total_tokens": input.saturating_add(output),
    })
}

/// The response envelope shared by whole responses and stream events, with every field the
/// Response object documents. The gateway answers from a converted request, so the echoed
/// request settings (`instructions`, `tools`, sampling) are the documented defaults, and nothing
/// is stored upstream (`store: false`).
pub(super) fn response_object(
    head: &ResponseHead<'_>,
    outcome: &Outcome<'_>,
    output: Vec<Value>,
) -> Value {
    let (status, incomplete, usage, error) = match outcome {
        Outcome::InProgress => ("in_progress", None, Value::Null, Value::Null),
        Outcome::Ended {
            status,
            incomplete_reason,
            usage,
        } => (*status, *incomplete_reason, usage_json(usage), Value::Null),
        Outcome::Failed {
            code,
            message,
            usage,
        } => (
            "failed",
            None,
            usage_json(usage),
            json!({"code": code, "message": message}),
        ),
    };
    json!({
        "id": head.id,
        "object": "response",
        "created_at": head.created_at,
        "status": status,
        "background": false,
        "error": error,
        "incomplete_details": incomplete.map(|reason| json!({"reason": reason})),
        "instructions": null,
        "max_output_tokens": null,
        "max_tool_calls": null,
        "metadata": {},
        "model": head.model,
        "output": output,
        "parallel_tool_calls": true,
        "previous_response_id": null,
        "reasoning": {"effort": null, "summary": null},
        "service_tier": "default",
        "store": false,
        "temperature": null,
        "text": {"format": {"type": "text"}},
        "tool_choice": "auto",
        "tools": [],
        "top_logprobs": 0,
        "top_p": null,
        "truncation": "disabled",
        "usage": usage,
        "user": null,
    })
}
