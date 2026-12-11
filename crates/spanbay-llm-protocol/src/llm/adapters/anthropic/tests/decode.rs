//! Response and request decoding.

use super::*;

fn sample_request_body() -> Value {
    json!({
        "model": "claude-x",
        "max_tokens": 1000,
        "system": [{"type": "text", "text": "one"}, {"type": "text", "text": "two"}],
        "stream": true,
        "thinking": {"type": "enabled", "budget_tokens": 2048},
        "output_config": {"effort": "high", "format": {"type": "json_schema", "schema": {"type": "object"}}},
        "tools": [
            {"name": "f", "description": "d", "input_schema": {"type": "object", "properties": {}}},
            {"type": "web_search_20250305", "name": "web_search"},
        ],
        "tool_choice": {"type": "any", "disable_parallel_tool_use": true},
        "messages": [
            {"role": "user", "content": "hi"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "hm", "signature": "s"},
                {"type": "tool_use", "id": "tu1", "name": "f", "input": {"a": 1}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "tu1", "content": "done", "is_error": true},
                {"type": "text", "text": "and then?"},
            ]},
        ],
    })
}

#[test]
fn decode_response_totals_cached_input() {
    let body = json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-x",
        "content": [
            {"type": "thinking", "thinking": "hm", "signature": "sg"},
            {"type": "redacted_thinking", "data": "zzz"},
            {"type": "text", "text": "hello"},
            {"type": "tool_use", "id": "tu", "name": "f", "input": {"a": 1}},
        ],
        "stop_reason": "tool_use",
        "usage": {"input_tokens": 10, "cache_read_input_tokens": 100, "cache_creation_input_tokens": 5, "output_tokens": 7},
    });
    let response = AnthropicMessages.decode_response(&body).unwrap();
    assert_eq!(response.finish, HubFinish::ToolCalls);
    assert_eq!(response.usage.input_tokens, Some(115));
}

#[test]
fn decode_request_reads_system_tools_and_messages() {
    let req_body = sample_request_body();
    let req = AnthropicMessages
        .decode_request(&req_body, &InboundHint::default())
        .unwrap();
    assert_eq!(req.system.as_deref(), Some("one\n\ntwo"));
    assert_eq!(req.tools.len(), 1);
    assert_eq!(req.native_tools.len(), 1);
    assert_eq!(req.messages.len(), 4);
}

#[test]
fn pause_turn_asks_to_continue_and_thinking_tokens_are_reasoning() {
    // `pause_turn` is no normal end; `output_tokens_details.thinking_tokens` count as reasoning.
    let body = json!({
        "id": "m", "type": "message", "role": "assistant", "model": "claude-opus-4-7",
        "content": [{"type": "text", "text": "part"}],
        "stop_reason": "pause_turn",
        "usage": {"input_tokens": 5, "output_tokens": 40, "output_tokens_details": {"thinking_tokens": 30}}
    });
    let response = AnthropicMessages.decode_response(&body).unwrap();
    assert_eq!(response.finish, HubFinish::Pause);
    assert_eq!(response.usage.reasoning_tokens, Some(30));
    let encoded = AnthropicMessages.encode_response(&response);
    assert_eq!(encoded["stop_reason"], "pause_turn");
    assert_eq!(
        encoded["usage"]["output_tokens_details"]["thinking_tokens"],
        30
    );
}

#[test]
fn server_tool_results_of_every_tool_decode_and_unknown_blocks_do_not_fail_the_answer() {
    let body = json!({
        "id": "m", "type": "message", "role": "assistant", "model": "claude-x",
        "content": [
            {"type": "server_tool_use", "id": "s1", "name": "code_execution", "input": {"code": "1"}},
            {"type": "code_execution_tool_result", "tool_use_id": "s1",
             "content": {"type": "code_execution_result", "stdout": "1", "stderr": "", "return_code": 0}},
            {"type": "web_fetch_tool_result", "tool_use_id": "s2",
             "content": {"type": "web_fetch_result", "url": "https://a.test"}},
            {"type": "container_upload", "file_id": "f1"},
            {"type": "hologram"},
            {"type": "text", "text": "done"},
        ],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 9, "output_tokens": 4},
    });
    let response = AnthropicMessages.decode_response(&body).unwrap();
    assert_eq!(response.usage.total_tokens(), Some(13));
    let names: Vec<&str> = response
        .content
        .iter()
        .filter_map(|part| match part {
            HubPart::ServerToolResult { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["code_execution", "web_fetch"]);
    assert_eq!(response.text(), "done");
    // Re-encoded for a Messages client, each result keeps its own block type.
    let types: Vec<String> = AnthropicMessages.encode_response(&response)["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        [
            "server_tool_use",
            "code_execution_tool_result",
            "web_fetch_tool_result",
            "text"
        ]
    );
}

#[test]
fn every_documented_stop_reason_maps_and_others_never_leak() {
    for (reason, finish) in [
        ("end_turn", HubFinish::Stop),
        ("stop_sequence", HubFinish::Stop),
        ("max_tokens", HubFinish::Length),
        ("model_context_window_exceeded", HubFinish::Length),
        ("tool_use", HubFinish::ToolCalls),
        ("pause_turn", HubFinish::Pause),
        ("refusal", HubFinish::ContentFilter),
        ("relay_specific", HubFinish::Stop),
    ] {
        assert_eq!(decode_stop_reason(Some(reason)), finish, "{reason}");
    }
    let foreign = HubResponse {
        id: "r".into(),
        model: "m".into(),
        content: vec![HubPart::text("x")],
        finish: HubFinish::Other("RECITATION".into()),
        usage: HubUsage::default(),
    };
    assert_eq!(
        AnthropicMessages.encode_response(&foreign)["stop_reason"],
        "end_turn"
    );
}

#[test]
fn error_bodies_carry_the_official_type_for_their_status() {
    for (status, kind, expected) in [
        (413, "invalid_request_error", "request_too_large"),
        (402, "permission_error", "billing_error"),
        (409, "api_error", "conflict_error"),
        (529, "api_error", "overloaded_error"),
        (503, "upstream_error", "overloaded_error"),
        (500, "timeout_error", "timeout_error"),
        (502, "upstream_error", "api_error"),
        (499, "api_error", "api_error"),
    ] {
        assert_eq!(
            AnthropicMessages.encode_error(status, "m", kind),
            json!({"type": "error", "error": {"type": expected, "message": "m"}}),
            "{status} {kind}"
        );
    }
}

#[test]
fn search_results_and_content_sources_decode_as_text_documents_and_file_ids_are_refused() {
    let body = json!({
        "model": "claude-x", "max_tokens": 10,
        "messages": [{"role": "user", "content": [
            {"type": "search_result", "source": "https://a.test", "title": "A",
             "content": [{"type": "text", "text": "one"}, {"type": "text", "text": "two"}]},
            {"type": "document", "source": {"type": "content", "content": [{"type": "text", "text": "body"}]}},
        ]}],
    });
    let req = AnthropicMessages
        .decode_request(&body, &InboundHint::default())
        .unwrap();
    let texts: Vec<(Option<&str>, &str)> = req.messages[0]
        .content
        .iter()
        .map(|part| match part {
            HubPart::Document {
                document:
                    HubDocument {
                        name,
                        source: HubDocumentSource::Text { text },
                        ..
                    },
            } => (name.as_deref(), text.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, [(Some("A"), "one\n\ntwo"), (None, "body")]);

    for source in [
        json!({"type": "document", "source": {"type": "file", "file_id": "f"}}),
        json!({"type": "image", "source": {"type": "file", "file_id": "f"}}),
    ] {
        let body = json!({"model": "c", "messages": [{"role": "user", "content": [source]}]});
        let error = AnthropicMessages
            .decode_request(&body, &InboundHint::default())
            .unwrap_err();
        assert!(matches!(error, AppError::Unsupported { .. }), "{error:?}");
    }
}

#[test]
fn decode_request_reads_roles_tool_names_reasoning_format_and_flags() {
    let req = AnthropicMessages
        .decode_request(&sample_request_body(), &InboundHint::default())
        .unwrap();
    let roles: Vec<HubRole> = req.messages.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [
            HubRole::User,
            HubRole::Assistant,
            HubRole::Tool,
            HubRole::User
        ]
    );
    // The tool result names its call through the earlier tool_use id.
    assert!(matches!(
        &req.messages[2].content[..],
        [HubPart::ToolResult { call_id, name: Some(name), is_error: true, .. }]
            if call_id == "tu1" && name == "f"
    ));
    assert_eq!(
        req.reasoning,
        Some(HubReasoning {
            enabled: Some(true),
            budget_tokens: Some(2048),
            effort: Some(HubEffort::High),
        })
    );
    assert_eq!(
        req.response_format,
        Some(HubResponseFormat::JsonSchema {
            name: "response".into(),
            schema: json!({"type": "object"}),
            strict: None,
        })
    );
    assert_eq!(req.parallel_tool_calls, Some(false));
    assert_eq!(req.tool_choice, Some(HubToolChoice::Required));
    assert!(req.stream);
    assert_eq!(req.max_tokens, Some(1000));
}
