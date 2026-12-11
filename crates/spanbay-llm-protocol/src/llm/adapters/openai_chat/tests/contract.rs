//! Refusals, allow-listed tool choices, image detail, legacy shapes, finish words and error types.

use spanbay_model::hub::{HubFinish, HubImageDetail, HubPart, HubResponse, HubUsage};

use super::*;

fn decode(body: Value) -> Result<HubRequest, AppError> {
    OpenaiChat.decode_request(&body, &InboundHint::default())
}

fn function_tool(name: &str) -> Value {
    json!({"type": "function", "function": {"name": name, "parameters": {"type": "object"}}})
}

#[test]
fn an_upstream_refusal_reaches_the_hub_and_a_chat_client() {
    let body = json!({"id": "r", "model": "m", "choices": [{"message": {
        "role": "assistant", "content": null, "refusal": "I can't help with that."},
        "finish_reason": "stop"}]});
    let response = OpenaiChat.decode_response(&body).unwrap();
    assert_eq!(
        response.content,
        vec![HubPart::Refusal {
            text: "I can't help with that.".into()
        }]
    );
    let encoded = OpenaiChat.encode_response(&response);
    let message = &encoded["choices"][0]["message"];
    assert_eq!(message["content"], Value::Null);
    assert_eq!(message["refusal"], "I can't help with that.");
}

#[test]
fn a_streamed_refusal_is_its_own_delta_both_ways() {
    let raw = concat!(
        "data: {\"id\":\"c\",\"model\":\"m\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"refusal\":\"No\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"refusal\":\" way\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let events = test_support::decode_sse_text(&OpenaiChat, raw);
    let response = collect_events(&events).unwrap();
    assert_eq!(
        response.content,
        vec![HubPart::Refusal {
            text: "No way".into()
        }]
    );
    let sse = test_support::encode_stream(&OpenaiChat, &events);
    assert!(sse.contains(r#""delta":{"refusal":"No"}"#), "{sse}");
    assert!(!sse.contains(r#""content":"No"#), "{sse}");
}

#[test]
fn an_assistant_refusal_in_history_is_kept_and_sent_back_as_refusal() {
    let req = decode(json!({"model": "m", "messages": [
        {"role": "user", "content": "q"},
        {"role": "assistant", "content": [{"type": "refusal", "refusal": "no"}]},
        {"role": "user", "content": "please"},
    ]}))
    .unwrap();
    assert_eq!(
        req.messages[1].content,
        vec![HubPart::Refusal { text: "no".into() }]
    );
    let body = encode(&req, &Quirks::default());
    assert_eq!(body["messages"][1]["refusal"], "no");
    assert_eq!(body["messages"][1]["content"], Value::Null);
}

#[test]
fn allowed_tools_required_is_an_allow_list_and_auto_narrows_the_table() {
    let tools = json!([function_tool("a"), function_tool("b"), function_tool("c")]);
    let allowed = |mode: &str| {
        json!({"type": "allowed_tools", "allowed_tools": {"mode": mode, "tools": [
            {"type": "function", "function": {"name": "a"}},
            {"type": "function", "function": {"name": "c"}}]}})
    };
    let required = decode(
        json!({"model": "m", "messages": [{"role": "user", "content": "q"}],
        "tools": tools, "tool_choice": allowed("required")}),
    )
    .unwrap();
    assert_eq!(
        required.tool_choice,
        Some(HubToolChoice::Allowed {
            names: vec!["a".into(), "c".into()]
        })
    );
    assert_eq!(required.tools.len(), 3);
    let auto = decode(
        json!({"model": "m", "messages": [{"role": "user", "content": "q"}],
        "tools": tools, "tool_choice": allowed("auto")}),
    )
    .unwrap();
    assert_eq!(auto.tool_choice, Some(HubToolChoice::Auto));
    let names: Vec<&str> = auto.tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["a", "c"]);
}

#[test]
fn unknown_tool_choices_and_formats_are_refused_not_ignored() {
    let with = |key: &str, value: Value| {
        let mut body = json!({"model": "m", "messages": [{"role": "user", "content": "q"}]});
        body[key] = value;
        decode(body)
    };
    assert!(matches!(
        with("tool_choice", json!("sometimes")),
        Err(AppError::Validation { .. })
    ));
    assert!(matches!(
        with(
            "tool_choice",
            json!({"type": "custom", "custom": {"name": "x"}})
        ),
        Err(AppError::Unsupported { .. })
    ));
    assert!(matches!(
        with("response_format", json!({"type": "grammar"})),
        Err(AppError::Unsupported { .. })
    ));
}

#[test]
fn image_detail_survives_decode_and_encode() {
    let req = decode(
        json!({"model": "m", "messages": [{"role": "user", "content": [
        {"type": "image_url", "image_url": {"url": "https://x/a.png", "detail": "low"}}]}]}),
    )
    .unwrap();
    assert!(matches!(
        req.messages[0].content[0],
        HubPart::Image {
            detail: Some(HubImageDetail::Low),
            ..
        }
    ));
    let body = encode(&req, &Quirks::default());
    assert_eq!(
        body["messages"][0]["content"][0]["image_url"],
        json!({"url": "https://x/a.png", "detail": "low"})
    );
    let bad = decode(
        json!({"model": "m", "messages": [{"role": "user", "content": [
        {"type": "image_url", "image_url": {"url": "https://x/a.png", "detail": "ultra"}}]}]}),
    );
    assert!(matches!(bad, Err(AppError::Validation { .. })));
}

#[test]
fn legacy_and_server_bound_history_is_refused_for_other_protocols() {
    let function = decode(json!({"model": "m", "messages": [
        {"role": "user", "content": "q"},
        {"role": "function", "name": "f", "content": "42"}]}));
    assert!(matches!(function, Err(AppError::Unsupported { .. })));
    let audio = decode(json!({"model": "m", "messages": [
        {"role": "user", "content": "q"},
        {"role": "assistant", "audio": {"id": "audio_1"}},
        {"role": "user", "content": "again"}]}));
    assert!(matches!(audio, Err(AppError::Unsupported { .. })));
}

#[test]
fn a_legacy_completion_chunk_is_text() {
    let raw = concat!(
        "data: {\"id\":\"cmpl\",\"model\":\"m\",\"choices\":[{\"text\":\"Hel\",\"index\":0}]}\n\n",
        "data: {\"choices\":[{\"text\":\"lo\",\"index\":0,\"finish_reason\":\"length\"}]}\n\n",
    );
    let response = collect_events(&test_support::decode_sse_text(&OpenaiChat, raw)).unwrap();
    assert_eq!(response.text(), "Hello");
    assert_eq!(response.finish, HubFinish::Length);
}

#[test]
fn every_hub_finish_becomes_a_chat_word() {
    let word = |finish: HubFinish| {
        let response = HubResponse {
            id: String::new(),
            model: String::new(),
            content: Vec::new(),
            finish,
            usage: HubUsage::default(),
        };
        OpenaiChat.encode_response(&response)["choices"][0]["finish_reason"].clone()
    };
    assert_eq!(word(HubFinish::Pause), "length");
    assert_eq!(word(HubFinish::ContentFilter), "content_filter");
    assert_eq!(
        word(HubFinish::Other("MALFORMED_FUNCTION_CALL".into())),
        "stop"
    );
    for wire in ["stop", "length", "tool_calls", "content_filter"] {
        let body = json!({"choices": [{"message": {"content": "x"}, "finish_reason": wire}]});
        let finish = OpenaiChat.decode_response(&body).unwrap().finish;
        assert_eq!(word(finish), wire);
    }
}

#[test]
fn error_bodies_use_openai_types() {
    let kind = |status: u16, kind: &str| {
        OpenaiChat.encode_error(status, "m", kind)["error"]["type"].clone()
    };
    assert_eq!(kind(404, "not_found_error"), "invalid_request_error");
    assert_eq!(kind(402, "billing_error"), "insufficient_quota");
    assert_eq!(kind(503, "overloaded_error"), "server_error");
    assert_eq!(kind(429, ""), "rate_limit_error");
    assert_eq!(kind(401, "authentication_error"), "authentication_error");
}
