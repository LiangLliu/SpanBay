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
    let mut block =
        serde_json::json!({"type": "text", "text": "leaf", "cache_control": {"type": "ephemeral"}});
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
