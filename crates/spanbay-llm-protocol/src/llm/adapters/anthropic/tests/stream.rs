//! Stream decoding and encoding.

use super::*;

#[test]
fn stream_round_trip_preserves_events() {
    let events = vec![
        HubEvent::Start {
            id: "msg_b".into(),
            model: "claude-x".into(),
        },
        HubEvent::Origin { protocol: OWN },
        HubEvent::Usage {
            usage: HubUsage {
                input_tokens: Some(30),
                output_tokens: Some(0),
                cached_input_tokens: Some(10),
                ..HubUsage::default()
            },
        },
        HubEvent::ReasoningDelta {
            text: "think hard".into(),
        },
        HubEvent::ReasoningSignature {
            signature: "SIG".into(),
        },
        HubEvent::TextDelta {
            text: "answer".into(),
        },
        HubEvent::ToolCallStart {
            index: 0,
            id: "t1".into(),
            name: "f".into(),
            signature: None,
        },
        HubEvent::ToolCallDelta {
            index: 0,
            arguments: r#"{"city":"Paris"}"#.into(),
        },
        HubEvent::Usage {
            usage: HubUsage {
                input_tokens: Some(30),
                output_tokens: Some(12),
                cached_input_tokens: Some(10),
                ..HubUsage::default()
            },
        },
        HubEvent::Finish {
            reason: HubFinish::ToolCalls,
        },
    ];
    let (text, decoded) = reencode(&events);
    assert!(text.ends_with("event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"));
    assert_eq!(collect_events(&decoded), collect_events(&events));
}

#[test]
fn a_tool_use_block_that_carries_its_input_up_front_keeps_its_arguments() {
    let raw = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"c\",\"usage\":{\"input_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"f\",\"input\":{\"city\":\"Paris\"}}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    let events = decode_stream(raw);
    let arguments: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            HubEvent::ToolCallDelta { arguments, .. } => Some(arguments.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(arguments, [r#"{"city":"Paris"}"#]);
}

#[test]
fn a_tool_use_block_with_initial_input_and_deltas_does_not_duplicate_arguments() {
    let raw = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"c\",\"usage\":{\"input_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"f\",\"input\":{\"city\":\"Paris\"}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\":\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"Paris\\\"}\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    let response = collect_events(&decode_stream(raw)).unwrap();
    assert_eq!(response.tool_calls(), [("t1", "f", r#"{"city":"Paris"}"#)]);
}

#[test]
fn a_parameterless_tool_use_with_empty_initial_input_and_no_delta_emits_empty_object() {
    let raw = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"c\",\"usage\":{\"input_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"ping\",\"input\":{}}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    let response = collect_events(&decode_stream(raw)).unwrap();
    assert_eq!(response.tool_calls(), [("t1", "ping", "{}")]);
}

#[test]
fn an_empty_upstream_id_does_not_erase_the_synthetic_message_id() {
    let events = [
        HubEvent::Start {
            id: String::new(),
            model: "c".into(),
        },
        HubEvent::TextDelta { text: "hi".into() },
    ];
    let (text, _) = reencode(&events);
    assert!(text.contains("\"id\":\"msg_"), "{text}");
}

#[test]
fn stream_duplicate_fields_keep_escaped_fragments_usage_and_errors() {
    let raw = concat!(
        "event: message_start\ndata: ",
        r#"{"type":"message_start","message":{"id":"m1","model":"old","model":"claude","usage":{"input_tokens":10,"cache_read_input_tokens":2,"cache_creation_input_tokens":3,"output_tokens":0}}}"#,
        "\n\nevent: content_block_start\ndata: ",
        r#"{"type":"content_block_start","index":5,"content_block":{"type":"tool_use","id":null,"id":"call","name":false,"name":"read"}}"#,
        "\n\nevent: content_block_delta\ndata: ",
        r#"{"type":"content_block_delta","index":8,"delta":{"type":"text_delta","text":"old","text":"\u4e2d"}}"#,
        "\n\nevent: content_block_delta\ndata: ",
        r#"{"type":"content_block_delta","index":5,"delta":{"type":"input_json_delta","partial_json":null,"partial_json":"{\"city\":\"\u4e2d"}}"#,
        "\n\nevent: content_block_delta\ndata: ",
        r#"{"type":"content_block_delta","index":5,"delta":{"type":"input_json_delta","partial_json":"\"}"}}"#,
        "\n\nevent: message_delta\ndata: ",
        r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":[],"usage":{"output_tokens":2}}"#,
        "\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    let response = collect_events(&decode_stream(raw)).unwrap();
    assert_eq!(response.text(), "中");
    assert_eq!(
        response.tool_calls(),
        [("call", "read", "{\"city\":\"中\"}")]
    );
    assert_eq!(response.model, "claude");
    assert_eq!(response.usage.input_tokens, Some(15));
    assert_eq!(response.usage.cached_input_tokens, Some(2));
    assert_eq!(response.usage.cache_write_tokens, Some(3));
    assert_eq!(response.usage.output_tokens, Some(2));
    assert_eq!(response.finish, HubFinish::ToolCalls);

    let errors = decode_stream(concat!(
        "event: error\ndata: ",
        r#"{"type":"error","error":{"message":null,"message":"boom","type":7,"type":""}}"#,
        "\n\n",
    ));
    assert_eq!(
        errors,
        [HubEvent::Error {
            message: "boom".into(),
            kind: Some(String::new())
        }]
    );
}

fn encode_all(events: &[HubEvent]) -> String {
    test_support::encode_stream(&AnthropicMessages, events)
}

fn try_decode(raw: &str) -> Result<Vec<HubEvent>, AppError> {
    test_support::try_decode_sse_text(&AnthropicMessages, raw)
}

/// Renders `(event, data)` pairs as the SSE text the encoder must produce.
fn sse_text(frames: &[(&str, &str)]) -> String {
    frames
        .iter()
        .map(|(event, data)| format!("event: {event}\ndata: {data}\n\n"))
        .collect()
}

fn start(id: &str) -> HubEvent {
    HubEvent::Start {
        id: id.into(),
        model: "claude-x".into(),
    }
}

fn scenario_reasoning_then_text() -> Vec<HubEvent> {
    vec![
        start("msg_a"),
        HubEvent::Origin { protocol: OWN },
        HubEvent::Usage {
            usage: HubUsage {
                input_tokens: Some(30),
                output_tokens: Some(4),
                cached_input_tokens: Some(10),
                cache_write_tokens: Some(5),
                ..HubUsage::default()
            },
        },
        HubEvent::ReasoningDelta {
            text: "think".into(),
        },
        HubEvent::ReasoningSignature {
            signature: "SIG".into(),
        },
        HubEvent::TextDelta { text: "hi".into() },
        HubEvent::Finish {
            reason: HubFinish::Stop,
        },
    ]
}

fn scenario_interleaved_tools() -> Vec<HubEvent> {
    let tool = |index: u32, id: &str, name: &str| HubEvent::ToolCallStart {
        index,
        id: id.into(),
        name: name.into(),
        signature: None,
    };
    let delta = |index: u32, arguments: &str| HubEvent::ToolCallDelta {
        index,
        arguments: arguments.into(),
    };
    vec![
        start("msg_b"),
        tool(0, "t0", "f"),
        tool(1, "t1", "g"),
        delta(0, r#"{"a":1}"#),
        delta(1, "{}"),
        HubEvent::TextDelta { text: "x".into() },
    ]
}

fn scenario_foreign_reasoning() -> Vec<HubEvent> {
    vec![
        start("msg_c"),
        HubEvent::Origin {
            protocol: Protocol::Gemini,
        },
        HubEvent::RedactedReasoning {
            data: "blob".into(),
        },
        HubEvent::ReasoningSignature {
            signature: "gsig".into(),
        },
        HubEvent::Finish {
            reason: HubFinish::Stop,
        },
    ]
}

fn scenario_server_tools(origin: Protocol) -> Vec<HubEvent> {
    vec![
        start("msg_d"),
        HubEvent::Origin { protocol: origin },
        HubEvent::ServerToolStart {
            id: "srv_1".into(),
            name: "web_search".into(),
            input: json!({"query": "q\n1"}),
        },
        HubEvent::ServerToolResult {
            call_id: "srv_1".into(),
            name: "web_search".into(),
            payload: json!([{"type": "web_search_result", "url": "https://a.test", "title": "A"}]),
            citations: Vec::new(),
        },
    ]
}

// Golden byte tests: the expected frames were produced by the unmodified encoder and checked by
// hand (block indices ascend, every payload repeats its `type`, keys are in alphabetical order).

#[test]
fn golden_reasoning_signature_then_text_with_cached_usage() {
    let expected = sse_text(&[
        (
            "message_start",
            r#"{"message":{"content":[],"id":"msg_a","model":"claude-x","role":"assistant","stop_reason":null,"stop_sequence":null,"type":"message","usage":{"cache_creation_input_tokens":5,"cache_read_input_tokens":10,"input_tokens":15,"output_tokens":0}},"type":"message_start"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"thinking":"","type":"thinking"},"index":0,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"thinking":"think","type":"thinking_delta"},"index":0,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"signature":"SIG","type":"signature_delta"},"index":0,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":0,"type":"content_block_stop"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"text":"","type":"text"},"index":1,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"text":"hi","type":"text_delta"},"index":1,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":1,"type":"content_block_stop"}"#,
        ),
        (
            "message_delta",
            r#"{"delta":{"stop_reason":"end_turn","stop_sequence":null},"type":"message_delta","usage":{"cache_creation_input_tokens":5,"cache_read_input_tokens":10,"input_tokens":15,"output_tokens":4}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ]);
    assert_eq!(encode_all(&scenario_reasoning_then_text()), expected);
}

#[test]
fn golden_interleaved_tool_calls_stay_open_and_close_in_index_order() {
    let expected = sse_text(&[
        (
            "message_start",
            r#"{"message":{"content":[],"id":"msg_b","model":"claude-x","role":"assistant","stop_reason":null,"stop_sequence":null,"type":"message","usage":{"input_tokens":0,"output_tokens":0}},"type":"message_start"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"id":"t0","input":{},"name":"f","type":"tool_use"},"index":0,"type":"content_block_start"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"id":"t1","input":{},"name":"g","type":"tool_use"},"index":1,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"partial_json":"{\"a\":1}","type":"input_json_delta"},"index":0,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"partial_json":"{}","type":"input_json_delta"},"index":1,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"text":"","type":"text"},"index":2,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"text":"x","type":"text_delta"},"index":2,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":0,"type":"content_block_stop"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":1,"type":"content_block_stop"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":2,"type":"content_block_stop"}"#,
        ),
        (
            "message_delta",
            r#"{"delta":{"stop_reason":"end_turn","stop_sequence":null},"type":"message_delta","usage":{"output_tokens":0}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ]);
    assert_eq!(encode_all(&scenario_interleaved_tools()), expected);
}

#[test]
fn golden_foreign_reasoning_is_wrapped_in_a_pdk1_envelope() {
    let expected = sse_text(&[
        (
            "message_start",
            r#"{"message":{"content":[],"id":"msg_c","model":"claude-x","role":"assistant","stop_reason":null,"stop_sequence":null,"type":"message","usage":{"input_tokens":0,"output_tokens":0}},"type":"message_start"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"data":"pdk1.gemini.blob","type":"redacted_thinking"},"index":0,"type":"content_block_start"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":0,"type":"content_block_stop"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"thinking":"","type":"thinking"},"index":1,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"signature":"pdk1.gemini.gsig","type":"signature_delta"},"index":1,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":1,"type":"content_block_stop"}"#,
        ),
        (
            "message_delta",
            r#"{"delta":{"stop_reason":"end_turn","stop_sequence":null},"type":"message_delta","usage":{"output_tokens":0}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ]);
    assert_eq!(encode_all(&scenario_foreign_reasoning()), expected);
}

#[test]
fn golden_server_tools_are_replayed_only_for_an_anthropic_origin() {
    let own = sse_text(&[
        (
            "message_start",
            r#"{"message":{"content":[],"id":"msg_d","model":"claude-x","role":"assistant","stop_reason":null,"stop_sequence":null,"type":"message","usage":{"input_tokens":0,"output_tokens":0}},"type":"message_start"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"id":"srv_1","input":{},"name":"web_search","type":"server_tool_use"},"index":0,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"partial_json":"{\"query\":\"q\\n1\"}","type":"input_json_delta"},"index":0,"type":"content_block_delta"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":0,"type":"content_block_stop"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"content":[{"title":"A","type":"web_search_result","url":"https://a.test"}],"tool_use_id":"srv_1","type":"web_search_tool_result"},"index":1,"type":"content_block_start"}"#,
        ),
        (
            "content_block_stop",
            r#"{"index":1,"type":"content_block_stop"}"#,
        ),
        (
            "message_delta",
            r#"{"delta":{"stop_reason":"end_turn","stop_sequence":null},"type":"message_delta","usage":{"output_tokens":0}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ]);
    assert_eq!(encode_all(&scenario_server_tools(OWN)), own);
    let foreign = sse_text(&[
        (
            "message_start",
            r#"{"message":{"content":[],"id":"msg_d","model":"claude-x","role":"assistant","stop_reason":null,"stop_sequence":null,"type":"message","usage":{"input_tokens":0,"output_tokens":0}},"type":"message_start"}"#,
        ),
        (
            "message_delta",
            r#"{"delta":{"stop_reason":"end_turn","stop_sequence":null},"type":"message_delta","usage":{"output_tokens":0}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ]);
    assert_eq!(
        encode_all(&scenario_server_tools(Protocol::OpenaiResponses)),
        foreign
    );
}

#[test]
fn golden_an_error_ends_the_stream_without_a_message_stop() {
    let mut encoder = AnthropicMessages.stream_encoder();
    let mut bytes = Vec::new();
    for event in [
        start("msg_e"),
        HubEvent::TextDelta { text: "a".into() },
        HubEvent::Error {
            message: "boom".into(),
            kind: Some("overloaded_error".into()),
        },
    ] {
        bytes.extend(encoder.push(&event));
    }
    assert!(
        encoder
            .push(&HubEvent::TextDelta { text: "b".into() })
            .is_empty()
    );
    assert!(encoder.finish().is_empty());
    let expected = sse_text(&[
        (
            "message_start",
            r#"{"message":{"content":[],"id":"msg_e","model":"claude-x","role":"assistant","stop_reason":null,"stop_sequence":null,"type":"message","usage":{"input_tokens":0,"output_tokens":0}},"type":"message_start"}"#,
        ),
        (
            "content_block_start",
            r#"{"content_block":{"text":"","type":"text"},"index":0,"type":"content_block_start"}"#,
        ),
        (
            "content_block_delta",
            r#"{"delta":{"text":"a","type":"text_delta"},"index":0,"type":"content_block_delta"}"#,
        ),
        (
            "error",
            r#"{"error":{"message":"boom","type":"overloaded_error"},"type":"error"}"#,
        ),
    ]);
    assert_eq!(
        test_support::canonicalize_sse(&String::from_utf8(bytes).unwrap()),
        expected
    );
}

#[test]
fn golden_an_empty_stream_writes_nothing_and_a_lone_error_only_its_frame() {
    assert_eq!(encode_all(&[]), "");
    let expected = sse_text(&[(
        "error",
        r#"{"error":{"message":"boom","type":"api_error"},"type":"error"}"#,
    )]);
    assert_eq!(
        encode_all(&[HubEvent::Error {
            message: "boom".into(),
            kind: None,
        }]),
        expected
    );
}

fn upstream(frames: &[Value]) -> String {
    frames
        .iter()
        .map(|data| format!("data: {data}\n\n"))
        .collect()
}

fn message_start() -> Value {
    json!({"type": "message_start", "message": {"id": "m", "model": "claude-x"}})
}

fn server_tool_start(index: u64) -> Value {
    json!({"type": "content_block_start", "index": index,
           "content_block": {"type": "server_tool_use", "id": "srv", "name": "web_search"}})
}

fn input_delta(index: u64, partial: &str) -> Value {
    json!({"type": "content_block_delta", "index": index,
           "delta": {"type": "input_json_delta", "partial_json": partial}})
}

#[test]
fn server_tool_input_beyond_the_argument_cap_is_an_error() {
    let half = "x".repeat(MAX_TOOL_ARGUMENT_BYTES / 2 + 1);
    let raw = upstream(&[
        message_start(),
        server_tool_start(0),
        input_delta(0, &half),
        input_delta(0, &half),
    ]);
    let err = try_decode(&raw).unwrap_err();
    assert_eq!(
        err.message(),
        too_large("server tool input", MAX_TOOL_ARGUMENT_BYTES)
    );
}

#[test]
fn a_stream_ending_inside_a_server_tool_call_is_an_error() {
    let raw = upstream(&[message_start(), server_tool_start(0), input_delta(0, "{")]);
    assert_eq!(
        try_decode(&raw).unwrap_err().message(),
        "anthropic stream ended inside a server tool call"
    );
}

#[test]
fn invalid_server_tool_input_json_is_an_error() {
    let raw = upstream(&[
        message_start(),
        server_tool_start(0),
        input_delta(0, "{not json"),
        json!({"type": "content_block_stop", "index": 0}),
    ]);
    let message = try_decode(&raw).unwrap_err().message().to_owned();
    assert!(
        message.starts_with("invalid anthropic server tool input for `web_search`: "),
        "{message}"
    );
}

#[test]
fn unknown_content_blocks_and_their_deltas_are_skipped() {
    let raw = upstream(&[
        message_start(),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "hologram"}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "noise"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "kept"}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 3}}),
        json!({"type": "message_stop"}),
    ]);
    let response = collect_events(&try_decode(&raw).unwrap()).unwrap();
    assert_eq!(response.content, [HubPart::text("kept")]);
    assert_eq!(response.usage.output_tokens, Some(3));
}

#[test]
fn any_server_tool_result_block_streams_as_a_result_named_after_its_tool() {
    let raw = upstream(&[
        message_start(),
        json!({"type": "content_block_start", "index": 0, "content_block": {
            "type": "web_fetch_tool_result", "tool_use_id": "srv",
            "content": {"type": "web_fetch_result", "url": "https://a.test/p",
                        "content": {"type": "document", "title": "Page"}},
        }}),
        json!({"type": "content_block_stop", "index": 0}),
    ]);
    let events = try_decode(&raw).unwrap();
    let result = events.iter().find_map(|event| match event {
        HubEvent::ServerToolResult {
            name, citations, ..
        } => Some((name.as_str(), citations.clone())),
        _ => None,
    });
    let (name, citations) = result.unwrap();
    assert_eq!(name, "web_fetch");
    assert_eq!(citations[0].url, "https://a.test/p");
    assert_eq!(citations[0].title, "Page");
}

#[test]
fn foreign_citations_stream_as_citations_deltas_on_the_text_block() {
    let cited = HubCitation {
        url: "https://a.test".into(),
        title: "A".into(),
        snippet: Some("quote".into()),
        start_index: Some(0),
        end_index: Some(3),
    };
    let text = encode_all(&[
        start("msg_c"),
        HubEvent::Origin {
            protocol: Protocol::OpenaiResponses,
        },
        HubEvent::TextDelta { text: "abc".into() },
        HubEvent::Citation { citation: cited },
        HubEvent::Citation {
            citation: HubCitation {
                url: String::new(),
                title: "no url".into(),
                snippet: None,
                start_index: None,
                end_index: None,
            },
        },
        HubEvent::Finish {
            reason: HubFinish::Stop,
        },
    ]);
    let delta = r#"{"delta":{"citation":{"cited_text":"quote","encrypted_index":"","title":"A","type":"web_search_result_location","url":"https://a.test"},"type":"citations_delta"},"index":0,"type":"content_block_delta"}"#;
    assert!(text.contains(delta), "{text}");
    assert_eq!(text.matches("citations_delta").count(), 1, "{text}");
    // Read back by the decoder, the citation attaches to the text.
    let response = collect_events(&decode_stream(&text)).unwrap();
    assert!(matches!(
        &response.content[..],
        [HubPart::Text { citations, .. }] if citations[0].url == "https://a.test"
    ));
}

#[test]
fn stream_error_words_of_other_dialects_become_official_types() {
    for (kind, expected) in [
        (Some("upstream_error"), "api_error"),
        (Some("rate_limit_exceeded"), "rate_limit_error"),
        (Some("overloaded_error"), "overloaded_error"),
        (Some("UNAVAILABLE"), "overloaded_error"),
        (None, "api_error"),
    ] {
        let text = encode_all(&[HubEvent::Error {
            message: "boom".into(),
            kind: kind.map(Into::into),
        }]);
        assert!(
            text.contains(&format!(r#""type":"{expected}""#)),
            "{kind:?}: {text}"
        );
    }
}

#[test]
fn the_closing_usage_carries_thinking_tokens_and_the_one_hour_cache_split() {
    let text = encode_all(&[
        start("msg_u"),
        HubEvent::TextDelta { text: "a".into() },
        HubEvent::Usage {
            usage: HubUsage {
                input_tokens: Some(100),
                output_tokens: Some(50),
                cache_write_tokens: Some(40),
                cache_write_long_tokens: Some(30),
                reasoning_tokens: Some(20),
                ..HubUsage::default()
            },
        },
        HubEvent::Finish {
            reason: HubFinish::Stop,
        },
    ]);
    let delta = text
        .split("\n\n")
        .find(|frame| frame.starts_with("event: message_delta"))
        .unwrap();
    assert!(
        delta.contains(r#""output_tokens_details":{"thinking_tokens":20}"#),
        "{delta}"
    );
    assert!(
        delta.contains(
            r#""cache_creation":{"ephemeral_1h_input_tokens":30,"ephemeral_5m_input_tokens":10}"#
        ),
        "{delta}"
    );
    let usage = collect_events(&decode_stream(&text)).unwrap().usage;
    assert_eq!(usage.reasoning_tokens, Some(20));
    assert_eq!(usage.cache_write_long_tokens, Some(30));
}

#[test]
fn citations_deltas_become_citation_events() {
    let raw = upstream(
        &[json!({"type": "content_block_delta", "index": 0, "delta": {
            "type": "citations_delta",
            "citation": {"type": "web_search_result_location", "url": "https://a.test",
                         "title": "A", "cited_text": "quote"},
        }})],
    );
    assert_eq!(
        try_decode(&raw).unwrap(),
        [
            HubEvent::Start {
                id: String::new(),
                model: String::new(),
            },
            HubEvent::Origin { protocol: OWN },
            HubEvent::Citation {
                citation: HubCitation {
                    url: "https://a.test".into(),
                    title: "A".into(),
                    snippet: Some("quote".into()),
                    start_index: None,
                    end_index: None,
                },
            },
            HubEvent::Finish {
                reason: HubFinish::Stop,
            },
        ]
    );
}

#[test]
fn a_missing_message_stop_is_synthesised_with_the_delta_stop_reason() {
    let raw = upstream(&[
        message_start(),
        json!({"type": "message_delta", "delta": {"stop_reason": "max_tokens"}}),
    ]);
    let events = try_decode(&raw).unwrap();
    assert_eq!(
        events.last(),
        Some(&HubEvent::Finish {
            reason: HubFinish::Length
        })
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, HubEvent::Finish { .. }))
            .count(),
        1
    );
}

#[test]
fn chunked_signature_deltas_coalesce_per_thinking_block() {
    let raw = upstream(&[
        message_start(),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "step 1"}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig_part_1"}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "_part_2"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "done"}}),
        json!({"type": "content_block_stop", "index": 1}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
        json!({"type": "message_stop"}),
    ]);
    let events = try_decode(&raw).unwrap();
    let signatures: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            HubEvent::ReasoningSignature { signature } => Some(signature.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(signatures, ["sig_part_1_part_2"]);
    let response = collect_events(&events).unwrap();
    assert_eq!(
        response.content,
        [
            HubPart::Reasoning {
                text: "step 1".into(),
                signature: Some("sig_part_1_part_2".into()),
                encrypted: None,
                id: None,
                origin: Some(OWN),
            },
            HubPart::text("done"),
        ]
    );
}

#[test]
fn a_foreign_refusal_reads_as_text_that_stopped_for_refusal() {
    let text = encode_all(&[
        start("msg_r"),
        HubEvent::RefusalDelta {
            text: "I can't help with that.".into(),
        },
        HubEvent::Finish {
            reason: HubFinish::Stop,
        },
    ]);
    assert!(text.contains(r#""stop_reason":"refusal""#), "{text}");
    let response = HubResponse {
        id: "r".into(),
        model: "m".into(),
        content: vec![HubPart::Refusal { text: "no".into() }],
        finish: HubFinish::Stop,
        usage: HubUsage::default(),
    };
    let body = AnthropicMessages.encode_response(&response);
    assert_eq!(body["stop_reason"], "refusal");
    assert_eq!(body["content"], json!([{"type": "text", "text": "no"}]));
}
