//! Byte-exact forwarding of a same-protocol request.
//!
//! Single responsibility: replace the value of the top-level `"model"` key (and an output cap above
//! the target's) inside the client's JSON text and touch nothing else, so key order, spacing,
//! number spelling, unknown fields and `cache_control` blocks reach the upstream exactly as the
//! client sent them. A parsed [`serde_json::Value`] cannot do that (it reorders keys), and prompt
//! caching depends on the bytes of the prefix. A body that echoes a signature of another protocol
//! (the `pdk1.` tag), or a citation the gateway made up for another protocol's source (an empty
//! `encrypted_index`), loses only those parts ([`strip_signature_tags`]) and is re-serialised.

use serde_json::Value;

use crate::llm::hub::unwrap_signature;
use crate::llm::wire::Protocol;

/// `raw` with every top-level string value of `"model"` replaced by `model`, or `None` when there
/// is none to replace (a Gemini body carries no model; the URL does) or `raw` is not a JSON object.
#[must_use]
pub(super) fn with_model(raw: &[u8], model: &str) -> Option<Vec<u8>> {
    let replacement = serde_json::to_vec(model).ok()?;
    edit_top_level(raw, |key, value| {
        (key == "model" && value.first() == Some(&b'"')).then(|| replacement.clone())
    })
}

/// The top-level output-cap fields of a body of `protocol` (Gemini's sits inside
/// `generationConfig`, see [`cap_output`]).
const fn output_fields(protocol: Protocol) -> &'static [&'static str] {
    match protocol {
        Protocol::OpenaiChat => &["max_tokens", "max_completion_tokens"],
        Protocol::OpenaiResponses => &["max_output_tokens"],
        Protocol::AnthropicMessages => &["max_tokens"],
        _ => &[],
    }
}

/// `raw` (a body of `protocol`) with every output cap above `cap` lowered to `cap`, and the field
/// and the value the client asked for; `None` when nothing is above it. Only the number changes:
/// every other byte stays (a Gemini body, whose cap is nested, is re-serialised).
#[must_use]
pub(super) fn cap_output(
    protocol: Protocol,
    raw: &[u8],
    json: &Value,
    cap: u32,
) -> Option<(Vec<u8>, &'static str, u64)> {
    if protocol == Protocol::Gemini {
        let asked = ["generationConfig", "generation_config"]
            .into_iter()
            .find_map(|config| {
                let config = json.get(config)?;
                ["maxOutputTokens", "max_output_tokens"]
                    .into_iter()
                    .find_map(|field| Some((config.get(field)?.as_u64()?, field)))
            })
            .filter(|(asked, _)| *asked > u64::from(cap));
        let (asked, _) = asked?;
        let mut json = json.clone();
        for config in ["generationConfig", "generation_config"] {
            if let Some(config) = json.get_mut(config).and_then(Value::as_object_mut) {
                for field in ["maxOutputTokens", "max_output_tokens"] {
                    if config.contains_key(field) {
                        config.insert(field.to_owned(), Value::from(cap));
                    }
                }
            }
        }
        return Some((serde_json::to_vec(&json).ok()?, "maxOutputTokens", asked));
    }
    let fields = output_fields(protocol);
    // O(1) check on already-parsed JSON avoids scanning or allocating raw bytes when under cap.
    if !fields.iter().any(|field| {
        json.get(*field)
            .and_then(Value::as_u64)
            .is_some_and(|v| v > u64::from(cap))
    }) {
        return None;
    }
    let mut found: Option<(&'static str, u64)> = None;
    let replacement = cap.to_string().into_bytes();
    let edited = edit_top_level(raw, |key, value| {
        let field = fields.iter().find(|field| **field == key)?;
        let asked: u64 = std::str::from_utf8(value).ok()?.parse().ok()?;
        (asked > u64::from(cap)).then(|| {
            found.get_or_insert((*field, asked));
            replacement.clone()
        })
    })?;
    found.map(|(field, asked)| (edited, field, asked))
}

/// Single-pass top-level rewrite for non-Gemini passthrough bodies: replaces `"model"` and
/// optionally lowers any over-cap output field in one scan of `raw` (instead of two full scans
/// and two up-to-32-MiB allocations). Returns `(edited_bytes_if_model_replaced, cap_note)`.
#[must_use]
pub(super) fn rewrite_model_and_cap(
    protocol: Protocol,
    raw: &[u8],
    json: &Value,
    model: &str,
    max_output: Option<u32>,
) -> (Option<Vec<u8>>, Option<(&'static str, u64)>) {
    let fields = output_fields(protocol);
    let cap = max_output.filter(|&cap| {
        fields.iter().any(|field| {
            json.get(*field)
                .and_then(Value::as_u64)
                .is_some_and(|v| v > u64::from(cap))
        })
    });
    let Ok(model_bytes) = serde_json::to_vec(model) else {
        return (None, None);
    };
    let cap_bytes = cap.map(|c| c.to_string().into_bytes());
    let mut model_replaced = false;
    let mut found_cap: Option<(&'static str, u64)> = None;
    let edited = edit_top_level(raw, |key, value| {
        if key == "model" && value.first() == Some(&b'"') {
            model_replaced = true;
            return Some(model_bytes.clone());
        }
        if let (Some(limit), Some(replacement)) = (cap, cap_bytes.as_ref())
            && let Some(field) = fields.iter().find(|field| **field == key)
            && let Some(asked) = std::str::from_utf8(value)
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
            && asked > u64::from(limit)
        {
            found_cap.get_or_insert((*field, asked));
            return Some(replacement.clone());
        }
        None
    });
    if model_replaced {
        (edited, found_cap)
    } else {
        (None, None)
    }
}

/// `raw` (a streaming Chat Completions or legacy completions body) with
/// `stream_options.include_usage` turned on, so the last chunk reports the usage the gateway
/// meters; `None` when the client already set `include_usage` (either way: an explicit `false`
/// is the client's choice). The member is added right after the opening brace of the body or of
/// its `stream_options`; every other byte stays.
#[must_use]
pub(super) fn with_stream_usage(raw: &[u8], json: &Value) -> Option<Vec<u8>> {
    match json.get("stream_options") {
        None => with_leading_member(raw, br#""stream_options":{"include_usage":true}"#),
        Some(Value::Null) => edit_top_level(raw, |key, _| {
            (key == "stream_options").then(|| br#"{"include_usage":true}"#.to_vec())
        }),
        Some(Value::Object(options)) if !options.contains_key("include_usage") => {
            edit_top_level(raw, |key, value| {
                (key == "stream_options")
                    .then(|| with_leading_member(value, br#""include_usage":true"#))
                    .flatten()
            })
        }
        _ => None,
    }
}

/// The JSON object `object` with `member` (`"key":value`) added right after its opening brace.
fn with_leading_member(object: &[u8], member: &[u8]) -> Option<Vec<u8>> {
    let open = skip_space(object, 0);
    if object.get(open) != Some(&b'{') {
        return None;
    }
    let empty = object.get(skip_space(object, open + 1)) == Some(&b'}');
    let mut out = Vec::with_capacity(object.len() + member.len() + 1);
    out.extend_from_slice(&object[..=open]);
    out.extend_from_slice(member);
    if !empty {
        out.push(b',');
    }
    out.extend_from_slice(&object[open + 1..]);
    Some(out)
}

/// Removes, in place, what a client echoed back that another protocol produced: a reasoning block
/// whose signature carries the `pdk1.` tag and a text citation with an empty `encrypted_index`
/// (Messages: the gateway's rendering of a foreign source), a tagged `thoughtSignature` (Gemini),
/// a reasoning item whose `encrypted_content` carries the tag (Responses).
/// The upstream of the client's own protocol would refuse it; every other field, `cache_control`
/// included, stays. Returns whether anything was removed.
pub(super) fn strip_signature_tags(protocol: Protocol, json: &mut Value) -> bool {
    let foreign = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .is_some_and(|raw| unwrap_signature(raw, protocol).0 != protocol)
    };
    let mut removed = false;
    match protocol {
        Protocol::AnthropicMessages => {
            let Some(messages) = json.get_mut("messages").and_then(Value::as_array_mut) else {
                return false;
            };
            for message in messages.iter_mut() {
                if let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) {
                    let before = blocks.len();
                    blocks.retain(|block| {
                        let kind = block.get("type").and_then(Value::as_str);
                        !(kind == Some("thinking") && foreign(block.get("signature"))
                            || kind == Some("redacted_thinking") && foreign(block.get("data")))
                    });
                    removed |= blocks.len() != before;
                    for block in blocks.iter_mut() {
                        removed |= strip_gateway_citations(block);
                    }
                }
            }
            // A reasoning-only turn left empty would be refused by the upstream.
            let before = messages.len();
            messages.retain(|message| {
                message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_none_or(|blocks| !blocks.is_empty())
            });
            removed |= messages.len() != before;
        }
        Protocol::Gemini => {
            let contents = json.get_mut("contents").and_then(Value::as_array_mut);
            for content in contents.into_iter().flatten() {
                let parts = content.get_mut("parts").and_then(Value::as_array_mut);
                for part in parts.into_iter().flatten().filter_map(Value::as_object_mut) {
                    for key in ["thoughtSignature", "thought_signature"] {
                        if foreign(part.get(key)) {
                            part.remove(key);
                            removed = true;
                        }
                    }
                }
            }
        }
        Protocol::OpenaiResponses => {
            // A reasoning item whose `encrypted_content` carries the tag came from another
            // protocol through the gateway; its item id means nothing to OpenAI.
            if let Some(items) = json.get_mut("input").and_then(Value::as_array_mut) {
                let before = items.len();
                items.retain(|item| {
                    !(item.get("type").and_then(Value::as_str) == Some("reasoning")
                        && foreign(item.get("encrypted_content")))
                });
                removed |= items.len() != before;
            }
        }
        _ => {}
    }
    removed
}

/// Whether a Messages body echoes a citation the gateway rendered for another protocol's source:
/// an `"encrypted_index"` whose value is the empty string (Anthropic always fills it).
#[must_use]
pub(super) fn carries_gateway_citation(body: &[u8]) -> bool {
    const KEY: &[u8] = b"\"encrypted_index\"";
    memchr::memmem::find_iter(body, KEY).any(|start| {
        let at = skip_space(body, start + KEY.len());
        body.get(at) == Some(&b':')
            && body
                .get(skip_space(body, at + 1)..)
                .is_some_and(|rest| rest.starts_with(b"\"\""))
    })
}

/// Drops the citations with an empty `encrypted_index` from a text block (and the `citations`
/// key once none is left); whether any went.
fn strip_gateway_citations(block: &mut Value) -> bool {
    let Some(object) = block.as_object_mut() else {
        return false;
    };
    let Some(citations) = object.get_mut("citations").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = citations.len();
    citations
        .retain(|citation| citation.get("encrypted_index").and_then(Value::as_str) != Some(""));
    let removed = citations.len() != before;
    if citations.is_empty() {
        object.remove("citations");
    }
    removed
}

/// Maximum Anthropic content-block nesting depth inspected for `cache_control` markers.
/// Legal Anthropic nesting (`message -> tool_result/search_result/document -> text`) is 2–4
/// levels deep; this explicit bound prevents stack overflow on synthetic deep `Value` trees.
const MAX_BLOCK_DEPTH: usize = 16;

/// Whether an Anthropic content block (or any protocol-defined nested block inside `tool_result`,
/// `search_result`, or `document.source.content`) carries a `cache_control` marker. Never enters
/// `tool_use.input` or `tools[].input_schema`.
fn block_has_cache_control(block: &Value, depth: usize) -> bool {
    if depth >= MAX_BLOCK_DEPTH {
        return false;
    }
    let Some(obj) = block.as_object() else {
        return false;
    };
    if obj.contains_key("cache_control") {
        return true;
    }
    match obj.get("type").and_then(Value::as_str) {
        Some("tool_result" | "search_result") => obj
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|inner| {
                inner
                    .iter()
                    .any(|item| block_has_cache_control(item, depth + 1))
            }),
        Some("document") => obj
            .get("source")
            .and_then(Value::as_object)
            .and_then(|source| source.get("content"))
            .and_then(Value::as_array)
            .is_some_and(|inner| {
                inner
                    .iter()
                    .any(|item| block_has_cache_control(item, depth + 1))
            }),
        _ => false,
    }
}

/// Strips `cache_control` from an Anthropic content block and its protocol-defined nested content
/// blocks (`tool_result.content`, `search_result.content`, `document.source.content`).
fn strip_block_cache_control(block: &mut Value, depth: usize) -> bool {
    if depth >= MAX_BLOCK_DEPTH {
        return false;
    }
    let Some(obj) = block.as_object_mut() else {
        return false;
    };
    let mut removed = obj.remove("cache_control").is_some();
    match obj.get("type").and_then(Value::as_str) {
        Some("tool_result" | "search_result") => {
            if let Some(inner) = obj.get_mut("content").and_then(Value::as_array_mut) {
                for item in inner {
                    removed |= strip_block_cache_control(item, depth + 1);
                }
            }
        }
        Some("document") => {
            if let Some(inner) = obj
                .get_mut("source")
                .and_then(Value::as_object_mut)
                .and_then(|source| source.get_mut("content"))
                .and_then(Value::as_array_mut)
            {
                for item in inner {
                    removed |= strip_block_cache_control(item, depth + 1);
                }
            }
        }
        _ => {}
    }
    removed
}
/// Whether `value` carries a protocol cache-hint marker in any protocol-defined position.
/// Never inspects arbitrary user data (`tools[].input_schema`, `tool_use.input`, etc.).
#[must_use]
pub(super) fn has_cache_control(protocol: Protocol, value: &Value) -> bool {
    let Some(root) = value.as_object() else {
        return false;
    };
    match protocol {
        Protocol::AnthropicMessages => {
            if root.contains_key("cache_control") {
                return true;
            }
            if root
                .get("system")
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(|item| block_has_cache_control(item, 0)))
                || root
                    .get("tools")
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items.iter().any(|item| {
                            item.as_object()
                                .is_some_and(|m| m.contains_key("cache_control"))
                        })
                    })
            {
                return true;
            }
            root.get("messages")
                .and_then(Value::as_array)
                .is_some_and(|messages| {
                    messages.iter().any(|message| {
                        message
                            .get("content")
                            .and_then(Value::as_array)
                            .is_some_and(|blocks| {
                                blocks.iter().any(|b| block_has_cache_control(b, 0))
                            })
                    })
                })
        }
        Protocol::OpenaiChat | Protocol::OpenaiResponses => root.contains_key("prompt_cache_key"),
        _ => false,
    }
}

/// Removes protocol cache-hint markers from `value` in protocol-defined positions only (a provider
/// that refused cache hints this session gets none, same-protocol requests included), leaving
/// user data such as `tools[].input_schema` and `tool_use.input` untouched. Returns whether any
/// marker was removed.
pub(super) fn strip_cache_control(protocol: Protocol, value: &mut Value) -> bool {
    let Some(root) = value.as_object_mut() else {
        return false;
    };
    match protocol {
        Protocol::AnthropicMessages => {
            let mut removed = root.remove("cache_control").is_some();
            if let Some(system) = root.get_mut("system").and_then(Value::as_array_mut) {
                for item in system {
                    removed |= strip_block_cache_control(item, 0);
                }
            }
            if let Some(tools) = root.get_mut("tools").and_then(Value::as_array_mut) {
                for item in tools {
                    if let Some(obj) = item.as_object_mut() {
                        removed |= obj.remove("cache_control").is_some();
                    }
                }
            }
            if let Some(messages) = root.get_mut("messages").and_then(Value::as_array_mut) {
                for message in messages {
                    if let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) {
                        for block in blocks {
                            removed |= strip_block_cache_control(block, 0);
                        }
                    }
                }
            }
            removed
        }
        Protocol::OpenaiChat | Protocol::OpenaiResponses => {
            root.remove("prompt_cache_key").is_some()
        }
        _ => false,
    }
}

/// `raw` with the values of top-level keys replaced where `edit` (given the key and the raw value
/// bytes) answers new bytes; `None` when nothing changed or `raw` is not a JSON object.
fn edit_top_level(
    raw: &[u8],
    mut edit: impl FnMut(&str, &[u8]) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut copied = 0;
    let mut changed = false;
    let mut at = skip_space(raw, 0);
    if raw.get(at) != Some(&b'{') {
        return None;
    }
    at = skip_space(raw, at + 1);
    while raw.get(at)? != &b'}' {
        let key_end = skip_string(raw, at)?;
        let key_slice = &raw[at + 1..key_end - 1];
        let key_owned;
        let key: &str = if memchr::memchr(b'\\', key_slice).is_none() {
            std::str::from_utf8(key_slice).ok()?
        } else {
            key_owned = serde_json::from_slice::<String>(&raw[at..key_end]).ok()?;
            &key_owned
        };
        at = skip_space(raw, key_end);
        if raw.get(at)? != &b':' {
            return None;
        }
        at = skip_space(raw, at + 1);
        let value_end = skip_value(raw, at)?;
        if let Some(replacement) = edit(key, &raw[at..value_end]) {
            if !changed {
                out.reserve(raw.len() + 16);
            }
            out.extend_from_slice(&raw[copied..at]);
            out.extend_from_slice(&replacement);
            copied = value_end;
            changed = true;
        }
        at = skip_space(raw, value_end);
        match raw.get(at)? {
            b',' => at = skip_space(raw, at + 1),
            b'}' => {}
            _ => return None,
        }
    }
    if !changed {
        return None;
    }
    out.extend_from_slice(&raw[copied..]);
    Some(out)
}

fn skip_space(raw: &[u8], mut at: usize) -> usize {
    while raw.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

/// The index after the string that starts at `at` (a `"`). Uses SIMD `memchr2` to skip
/// multi-megabyte base64/text payloads without byte-by-byte branching.
fn skip_string(raw: &[u8], at: usize) -> Option<usize> {
    if raw.get(at)? != &b'"' {
        return None;
    }
    let mut i = at + 1;
    loop {
        let off = memchr::memchr2(b'"', b'\\', raw.get(i..)?)?;
        i += off;
        if raw[i] == b'\\' {
            i += 2;
            if i > raw.len() {
                return None;
            }
        } else {
            return Some(i + 1);
        }
    }
}

/// The index after the JSON value that starts at `at`.
fn skip_value(raw: &[u8], at: usize) -> Option<usize> {
    match raw.get(at)? {
        b'"' => skip_string(raw, at),
        b'{' | b'[' => {
            let mut depth = 0_usize;
            let mut i = at;
            loop {
                match raw.get(i)? {
                    b'"' => {
                        i = skip_string(raw, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }
        _ => {
            let mut i = at;
            while raw.get(i).is_some_and(|byte| {
                !matches!(byte, b',' | b'}' | b']') && !byte.is_ascii_whitespace()
            }) {
                i += 1;
            }
            (i > at).then_some(i)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewritten(raw: &str, model: &str) -> Option<String> {
        with_model(raw.as_bytes(), model).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn only_the_model_value_changes_and_every_other_byte_stays() {
        let raw = r#" { "z": 1.0 ,"model" : "claude-code", "x_custom":{"model":"inner","a":[1, 2 ]},"messages":[{"role":"user","content":"hi\"} {"}] , "cache_control":{"type":"ephemeral"}} "#;
        let out = rewritten(raw, "deepseek-v4").unwrap();
        assert_eq!(out, raw.replace("\"claude-code\"", "\"deepseek-v4\""));
    }

    #[test]
    fn the_new_model_is_escaped() {
        let out = rewritten(r#"{"model":"a"}"#, "we\"ird\\name").unwrap();
        assert_eq!(out, r#"{"model":"we\"ird\\name"}"#);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&out).unwrap()["model"],
            "we\"ird\\name"
        );
    }

    #[test]
    fn an_escaped_key_and_a_model_after_nested_values_are_found() {
        let out = rewritten(
            r#"{"a":{"model":"x"},"mod\u0065l":"m","b":[{"model":1}]}"#,
            "n",
        )
        .unwrap();
        assert_eq!(
            out,
            r#"{"a":{"model":"x"},"mod\u0065l":"n","b":[{"model":1}]}"#
        );
    }

    #[test]
    fn nothing_to_replace_is_none() {
        assert_eq!(rewritten(r#"{"contents":[]}"#, "m"), None);
        assert_eq!(rewritten(r#"{"model":7}"#, "m"), None);
        assert_eq!(rewritten(r#"{"a":{"model":"x"}}"#, "m"), None);
        assert_eq!(rewritten("[1]", "m"), None);
        assert_eq!(rewritten(r#"{"model":"a""#, "m"), None);
        assert_eq!(rewritten("", "m"), None);
    }

    #[test]
    fn an_output_cap_above_the_target_is_lowered_and_nothing_else_moves() {
        let raw = r#"{"max_tokens" : 64000,"model":"m","messages":[{"max_tokens":9}]}"#;
        let json: Value = serde_json::from_str(raw).unwrap();
        let (out, field, asked) =
            cap_output(Protocol::AnthropicMessages, raw.as_bytes(), &json, 8192).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            raw.replace("64000", "8192")
        );
        assert_eq!((field, asked), ("max_tokens", 64000));
        assert!(cap_output(Protocol::AnthropicMessages, raw.as_bytes(), &json, 64000).is_none());
        let gemini = serde_json::json!({"generationConfig": {"maxOutputTokens": 99999}});
        let raw = serde_json::to_vec(&gemini).unwrap();
        let (out, _, asked) = cap_output(Protocol::Gemini, &raw, &gemini, 100).unwrap();
        let out: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(out["generationConfig"]["maxOutputTokens"], 100);
        assert_eq!(asked, 99999);
    }

    #[test]
    fn foreign_signatures_are_stripped_and_cache_control_stays() {
        let mut body = serde_json::json!({"messages": [{"role": "assistant", "content": [
            {"type": "thinking", "thinking": "t", "signature": "pdk1.gemini.abc"},
            {"type": "thinking", "thinking": "u", "signature": "own-sig"},
            {"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}
        ]}]});
        assert!(strip_signature_tags(Protocol::AnthropicMessages, &mut body));
        let blocks = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["signature"], "own-sig");
        assert_eq!(blocks[1]["cache_control"]["type"], "ephemeral");
        assert!(!strip_signature_tags(
            Protocol::AnthropicMessages,
            &mut body
        ));
        let mut gemini = serde_json::json!({"contents": [{"parts": [
            {"functionCall": {"name": "f"}, "thoughtSignature": "pdk1.anthropic_messages.x"}
        ]}]});
        assert!(strip_signature_tags(Protocol::Gemini, &mut gemini));
        assert!(
            gemini["contents"][0]["parts"][0]
                .get("thoughtSignature")
                .is_none()
        );
        assert_eq!(
            gemini["contents"][0]["parts"][0]["functionCall"]["name"],
            "f"
        );
        let mut responses = serde_json::json!({"input": [
            {"type": "reasoning", "id": "rs_0", "summary": [],
             "encrypted_content": "pdk1.anthropic_messages.sig"},
            {"type": "reasoning", "id": "rs_up", "summary": [], "encrypted_content": "own"},
            {"type": "function_call", "call_id": "c1", "name": "f", "arguments": "{}"}
        ]});
        assert!(strip_signature_tags(
            Protocol::OpenaiResponses,
            &mut responses
        ));
        let items = responses["input"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], "rs_up");
    }

    #[test]
    fn literals_and_numbers_are_skipped_whole() {
        let out = rewritten(r#"{"n":-1.5e3,"t":true,"z":null,"model":"a","e":{}}"#, "b").unwrap();
        assert_eq!(out, r#"{"n":-1.5e3,"t":true,"z":null,"model":"b","e":{}}"#);
    }

    #[test]
    fn rewrite_model_and_cap_matches_separate_passes_with_escapes() {
        let payload = "x".repeat(4096) + r#"\"nested\""# + &"y".repeat(2048);
        let raw = format!(
            r#"{{"max_tokens":64000,"model":"old","messages":[{{"role":"user","content":"{payload}"}}]}}"#
        );
        let json: Value = serde_json::from_str(&raw).unwrap();
        let (single, capped) = rewrite_model_and_cap(
            Protocol::AnthropicMessages,
            raw.as_bytes(),
            &json,
            "new-model",
            Some(8192),
        );
        let single = single.expect("should rewrite");
        assert_eq!(capped, Some(("max_tokens", 64000)));
        let step1 = with_model(raw.as_bytes(), "new-model").unwrap();
        let (step2, field, asked) =
            cap_output(Protocol::AnthropicMessages, &step1, &json, 8192).unwrap();
        assert_eq!((field, asked), ("max_tokens", 64000));
        assert_eq!(single, step2);
    }

    #[test]
    fn strip_cache_control_only_touches_protocol_slots_and_preserves_user_data() {
        let mut body = serde_json::json!({
            "model": "claude-x",
            "cache_control": {"type": "ephemeral"},
            "system": [{"type": "text", "text": "sys", "cache_control": {"type": "ephemeral"}}],
            "tools": [{
                "name": "configure",
                "cache_control": {"type": "ephemeral"},
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "cache_control": {"type": "string", "description": "HTTP Cache-Control header"}
                    }
                }
            }],
            "messages": [
                {"role": "assistant", "content": [{
                    "type": "tool_use",
                    "id": "t1",
                    "name": "configure",
                    "cache_control": {"type": "ephemeral"},
                    "input": {
                        "cache_control": "no-store",
                        "nested": {"cache_control": true}
                    }
                }]},
                {"role": "user", "content": [{
                    "type": "tool_result",
                    "tool_use_id": "t1",
                    "cache_control": {"type": "ephemeral"},
                    "content": [{"type": "text", "text": "ok", "cache_control": {"type": "ephemeral"}}]
                }]}
            ]
        });
        assert!(has_cache_control(Protocol::AnthropicMessages, &body));
        assert!(strip_cache_control(Protocol::AnthropicMessages, &mut body));
        assert!(!has_cache_control(Protocol::AnthropicMessages, &body));
        assert!(body.get("cache_control").is_none());
        assert!(body["system"][0].get("cache_control").is_none());
        assert!(body["tools"][0].get("cache_control").is_none());
        assert!(
            body["messages"][0]["content"][0]
                .get("cache_control")
                .is_none()
        );
        assert!(
            body["messages"][1]["content"][0]
                .get("cache_control")
                .is_none()
        );
        assert!(
            body["messages"][1]["content"][0]["content"][0]
                .get("cache_control")
                .is_none()
        );
        // Schema properties and tool call arguments with the same key name stay untouched.
        assert_eq!(
            body["tools"][0]["input_schema"]["properties"]["cache_control"]["type"],
            "string"
        );
        assert_eq!(
            body["messages"][0]["content"][0]["input"]["cache_control"],
            "no-store"
        );
        assert_eq!(
            body["messages"][0]["content"][0]["input"]["nested"]["cache_control"],
            true
        );
        // A second pass is a no-op and does not mutate user fields.
        assert!(!strip_cache_control(Protocol::AnthropicMessages, &mut body));

        // OpenAI/Responses: only top-level prompt_cache_key is touched, not tool schemas.
        let mut openai = serde_json::json!({
            "model": "gpt-x",
            "prompt_cache_key": "sess-1",
            "tools": [{
                "type": "function",
                "function": {
                    "name": "f",
                    "parameters": {"properties": {"prompt_cache_key": {"type": "string"}}}
                }
            }]
        });
        assert!(has_cache_control(Protocol::OpenaiChat, &openai));
        assert!(strip_cache_control(Protocol::OpenaiChat, &mut openai));
        assert!(!has_cache_control(Protocol::OpenaiChat, &openai));
        assert!(openai.get("prompt_cache_key").is_none());
        assert_eq!(
            openai["tools"][0]["function"]["parameters"]["properties"]["prompt_cache_key"]["type"],
            "string"
        );

        // Nested search_result.content and document.source.content blocks are detected and stripped.
        let mut nested = serde_json::json!({
            "model": "claude-x",
            "messages": [{"role": "user", "content": [
                {
                    "type": "search_result",
                    "source": "https://example.com",
                    "title": "t",
                    "content": [{"type": "text", "text": "hit", "cache_control": {"type": "ephemeral"}}]
                },
                {
                    "type": "document",
                    "source": {
                        "type": "content",
                        "content": [{"type": "text", "text": "doc", "cache_control": {"type": "ephemeral"}}]
                    }
                }
            ]}]
        });
        assert!(has_cache_control(Protocol::AnthropicMessages, &nested));
        assert!(strip_cache_control(
            Protocol::AnthropicMessages,
            &mut nested
        ));
        assert!(!has_cache_control(Protocol::AnthropicMessages, &nested));
        assert!(
            nested["messages"][0]["content"][0]["content"][0]
                .get("cache_control")
                .is_none()
        );
        assert!(
            nested["messages"][0]["content"][1]["source"]["content"][0]
                .get("cache_control")
                .is_none()
        );
    }

    #[test]
    fn nested_cache_control_stops_at_max_block_depth() {
        let mut block = serde_json::json!({"type": "text", "text": "leaf", "cache_control": {"type": "ephemeral"}});
        for _ in 0..=MAX_BLOCK_DEPTH {
            block = serde_json::json!({"type": "tool_result", "content": [block]});
        }
        let mut body = serde_json::json!({"model": "claude-x", "messages": [{"role": "user", "content": [block]}]});
        assert!(!has_cache_control(Protocol::AnthropicMessages, &body));
        assert!(!strip_cache_control(Protocol::AnthropicMessages, &mut body));
    }

    #[test]
    fn gateway_citations_are_found_in_any_spacing_and_real_ones_are_not() {
        assert!(carries_gateway_citation(br#"{"encrypted_index" :  "" }"#));
        assert!(carries_gateway_citation(b"{\"encrypted_index\":\n\"\"}"));
        assert!(!carries_gateway_citation(br#"{"encrypted_index": "Eo8B"}"#));
        assert!(!carries_gateway_citation(br#"{"text": "encrypted_index"}"#));
    }

    #[test]
    fn stream_usage_is_added_or_merged_and_a_client_choice_stays() {
        let usage = |raw: &str| {
            let json: Value = serde_json::from_str(raw).unwrap();
            with_stream_usage(raw.as_bytes(), &json).map(|out| String::from_utf8(out).unwrap())
        };
        assert_eq!(
            usage(r#" {"stream": true}"#).as_deref(),
            Some(r#" {"stream_options":{"include_usage":true},"stream": true}"#)
        );
        assert_eq!(
            usage(r#"{"stream_options": null, "stream": true}"#).as_deref(),
            Some(r#"{"stream_options": {"include_usage":true}, "stream": true}"#)
        );
        assert_eq!(
            usage(r#"{"stream_options": {"x": 1}}"#).as_deref(),
            Some(r#"{"stream_options": {"include_usage":true,"x": 1}}"#)
        );
        assert_eq!(
            usage(r#"{"stream_options": {"include_usage": false}}"#),
            None
        );
        assert_eq!(
            usage(r#"{"stream_options": {"include_usage": true}}"#),
            None
        );
    }
}
