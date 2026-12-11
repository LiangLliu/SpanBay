//! Behaviour contracts of the official Generative Language API the codec must keep: parts the hub
//! cannot carry, usage, finish reasons, byte offsets, tool modes, thinking levels, output
//! formats and the `google.rpc` error model.

use super::*;

fn text_of_parts(response: &HubResponse) -> Vec<&str> {
    response
        .content
        .iter()
        .filter_map(|part| match part {
            HubPart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_response_with_code_execution_and_video_parts_still_decodes_with_its_usage() {
    let body = json!({
        "candidates": [{
            "content": {"role": "model", "parts": [
                {"executableCode": {"language": "PYTHON", "code": "print(1)"}},
                {"codeExecutionResult": {"outcome": "OUTCOME_OK", "output": "1"}},
                {"fileData": {"mimeType": "video/mp4", "fileUri": "files/v"}},
                {"toolCall": {"toolType": "GOOGLE_SEARCH_WEB", "id": "t"}},
                {"text": "one"},
            ]},
            "finishReason": "STOP",
        }],
        "usageMetadata": {
            "promptTokenCount": 10, "toolUsePromptTokenCount": 7, "candidatesTokenCount": 3,
        },
    });
    let response = GeminiGenerate.decode_response(&body).unwrap();
    assert_eq!(text_of_parts(&response), ["one"]);
    assert_eq!(response.finish, HubFinish::Stop);
    // The server-side tool's prompt is billed input too.
    assert_eq!(response.usage.input_tokens, Some(17));
    assert_eq!(response.usage.output_tokens, Some(3));
}

#[test]
fn a_streamed_chunk_with_media_keeps_its_usage_and_finish() {
    let events = test_support::decode_sse_text(
        &GeminiGenerate,
        concat!(
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[",
            "{\"text\":\"here\"},{\"inlineData\":{\"mimeType\":\"image/png\",\"data\":\"AA\"}},",
            "{\"executableCode\":{\"language\":\"PYTHON\",\"code\":\"x\"}}]},",
            "\"finishReason\":\"STOP\"}],",
            "\"usageMetadata\":{\"promptTokenCount\":4,\"candidatesTokenCount\":2}}\n\n",
        ),
    );
    assert!(events.contains(&HubEvent::TextDelta {
        text: "here".into()
    }));
    assert!(events.iter().any(|event| matches!(
        event,
        HubEvent::Usage { usage } if usage.input_tokens == Some(4)
    )));
    assert!(events.contains(&HubEvent::Finish {
        reason: HubFinish::Stop
    }));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, HubEvent::Error { .. }))
    );
}

#[test]
fn a_client_request_with_a_part_the_hub_cannot_carry_is_still_refused() {
    let body = json!({"contents": [{"role": "user", "parts": [
        {"executableCode": {"language": "PYTHON", "code": "x"}},
    ]}]});
    let error = GeminiGenerate
        .decode_request(&body, &hint(false))
        .unwrap_err();
    assert!(matches!(error, AppError::Unsupported { .. }), "{error:?}");
}

#[test]
fn every_official_finish_reason_maps_to_a_hub_finish_and_back() {
    let decoded = |reason: &str| {
        let body = json!({"candidates": [{"content": {"parts": [{"text": "x"}]},
            "finishReason": reason}]});
        GeminiGenerate.decode_response(&body).unwrap().finish
    };
    assert_eq!(decoded("MAX_TOKENS"), HubFinish::Length);
    assert_eq!(decoded("CONTINUATION"), HubFinish::Pause);
    for filter in [
        "SAFETY",
        "LANGUAGE",
        "SPII",
        "IMAGE_SAFETY",
        "PROHIBITED_CONTENT",
    ] {
        assert_eq!(decoded(filter), HubFinish::ContentFilter, "{filter}");
    }
    let malformed = decoded("MALFORMED_FUNCTION_CALL");
    assert_eq!(
        malformed,
        HubFinish::Other("malformed_function_call".into())
    );
    // A value the API may add later never reaches another protocol verbatim.
    assert_eq!(decoded("SOMETHING_NEW"), HubFinish::Other("other".into()));
    let encoded = |finish: HubFinish| {
        let response = HubResponse {
            id: String::new(),
            model: String::new(),
            content: vec![],
            finish,
            usage: HubUsage::default(),
        };
        GeminiGenerate.encode_response(&response)["candidates"][0]["finishReason"].clone()
    };
    assert_eq!(encoded(malformed), "MALFORMED_FUNCTION_CALL");
    assert_eq!(encoded(HubFinish::Other("refusal".into())), "OTHER");
}

#[test]
fn a_blocked_prompt_is_a_content_filter_finish() {
    let body = json!({"promptFeedback": {"blockReason": "PROHIBITED_CONTENT"}});
    let response = GeminiGenerate.decode_response(&body).unwrap();
    assert_eq!(response.finish, HubFinish::ContentFilter);
}

#[test]
fn grounding_byte_offsets_become_utf16_offsets_over_cjk_text_and_back() {
    // "你好" is 6 bytes and 2 UTF-16 units; the cited "世界" spans bytes 6..12.
    let body = json!({"candidates": [{
        "content": {"role": "model", "parts": [{"text": "你好世界"}]},
        "finishReason": "STOP",
        "groundingMetadata": {
            "groundingChunks": [{"web": {"uri": "https://a", "title": "A"}}],
            "groundingSupports": [{"segment": {"startIndex": 6, "endIndex": 12, "text": "世界"},
                "groundingChunkIndices": [0]}],
        },
    }]});
    let response = GeminiGenerate.decode_response(&body).unwrap();
    let citation = response
        .content
        .iter()
        .find_map(|part| match part {
            HubPart::Text { citations, .. } => citations.first(),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        (citation.start_index, citation.end_index),
        (Some(2), Some(4))
    );
    let encoded = GeminiGenerate.encode_response(&response);
    let segment = &encoded["candidates"][0]["groundingMetadata"]["groundingSupports"][0]["segment"];
    assert_eq!(
        (segment["startIndex"].clone(), segment["endIndex"].clone()),
        (json!(6), json!(12))
    );
}

#[test]
fn streamed_grounding_offsets_count_over_the_whole_answer() {
    let events = test_support::decode_sse_text(
        &GeminiGenerate,
        concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ab你\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"好😀\"}]},",
            "\"finishReason\":\"STOP\",\"groundingMetadata\":{",
            "\"groundingChunks\":[{\"web\":{\"uri\":\"https://a\",\"title\":\"A\"}}],",
            "\"groundingSupports\":[{\"segment\":{\"startIndex\":5,\"endIndex\":12},",
            "\"groundingChunkIndices\":[0]}]}}]}\n\n",
        ),
    );
    // Bytes 5..12 are "好😀": UTF-16 3..6 (the emoji is two units).
    assert!(events.iter().any(|event| matches!(
        event,
        HubEvent::Citation { citation }
            if citation.start_index == Some(3) && citation.end_index == Some(6)
    )));
}

#[test]
fn validated_mode_lets_the_model_answer_and_narrows_the_tools() {
    let body = json!({
        "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
        "tools": [{"functionDeclarations": [{"name": "f"}, {"name": "g"}]}],
        "toolConfig": {"functionCallingConfig": {"mode": "VALIDATED",
            "allowedFunctionNames": ["g"]}},
    });
    let req = GeminiGenerate.decode_request(&body, &hint(false)).unwrap();
    assert_eq!(req.tool_choice, Some(HubToolChoice::Auto));
    let names: Vec<&str> = req.tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["g"]);
}

#[test]
fn the_xhigh_thinking_level_survives_both_directions() {
    let body = json!({
        "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
        "generationConfig": {"thinkingConfig": {"thinkingLevel": "XHIGH"}},
    });
    let mut req = GeminiGenerate.decode_request(&body, &hint(false)).unwrap();
    assert_eq!(
        req.reasoning
            .as_ref()
            .and_then(|reasoning| reasoning.effort),
        Some(HubEffort::XHigh)
    );
    req.model = "gemini-3-pro".into();
    assert_eq!(
        encode(&req)["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "xhigh"
    );
}

#[test]
fn outputs_other_protocols_cannot_ask_for_are_refused_and_json_formats_map() {
    let request = |config: Value| {
        let body = json!({
            "contents": [{"role": "user", "parts": [{"text": "hi"}]}],
            "generationConfig": config,
        });
        GeminiGenerate.decode_request(&body, &hint(false))
    };
    for config in [
        json!({"responseModalities": ["TEXT", "IMAGE"]}),
        json!({"responseMimeType": "text/x.enum"}),
        json!({"responseFormat": {"audio": {"mimeType": "AUDIO_PCM"}}}),
    ] {
        let error = request(config.clone()).unwrap_err();
        assert!(matches!(error, AppError::Unsupported { .. }), "{config}");
    }
    let schema = json!({"type": "object"});
    let req = request(json!({"responseModalities": ["TEXT"],
        "responseFormat": {"text": {"mimeType": "APPLICATION_JSON", "schema": schema}}}))
    .unwrap();
    assert!(matches!(
        req.response_format,
        Some(HubResponseFormat::JsonSchema { schema: ref found, .. }) if *found == schema
    ));
}

#[test]
fn errors_carry_the_google_rpc_status_of_their_code_or_kind() {
    let status = |code: u16, kind: &str| {
        GeminiGenerate.encode_error(code, "m", kind)["error"]["status"].clone()
    };
    assert_eq!(status(402, "permission_error"), "RESOURCE_EXHAUSTED");
    assert_eq!(status(408, "timeout_error"), "DEADLINE_EXCEEDED");
    assert_eq!(status(501, "api_error"), "UNIMPLEMENTED");
    assert_eq!(status(504, "api_error"), "DEADLINE_EXCEEDED");
    // An upstream Gemini status passed on as the kind wins over the code's word.
    assert_eq!(status(400, "FAILED_PRECONDITION"), "FAILED_PRECONDITION");
    let frame = test_support::encode_stream(
        &GeminiGenerate,
        &[HubEvent::Error {
            message: "slow down".into(),
            kind: Some("rate_limit_error".into()),
        }],
    );
    assert!(
        frame.contains(r#""code":429"#) && frame.contains("RESOURCE_EXHAUSTED"),
        "{frame}"
    );
}
