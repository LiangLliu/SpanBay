use super::*;

#[test]
fn lowering_drops_native_web_search_only_when_unsupported() {
    use crate::capabilities::{Capability, CapabilitySource};
    let search = || HubNativeTool::WebSearch {
        max_uses: None,
        allowed_domains: Vec::new(),
        blocked_domains: Vec::new(),
    };
    let mut request = HubRequest::user_prompt("m", "hi");
    request.native_tools = vec![search()];
    let mut supported = ModelCapabilities::default();
    supported.apply(Capability::WebSearch, true, CapabilitySource::Declared);
    assert!(!lower_native_tools(&mut request, &supported));
    assert_eq!(request.native_tools.len(), 1);
    // Unknown counts as unsupported: the function tool is the safe fallback.
    assert!(lower_native_tools(
        &mut request,
        &ModelCapabilities::default()
    ));
    assert!(request.native_tools.is_empty());
    assert!(!lower_native_tools(
        &mut request,
        &ModelCapabilities::default()
    ));
}

#[test]
fn collect_events_merges_deltas_and_assembles_tool_calls() {
    let events = vec![
        HubEvent::Start {
            id: "r1".into(),
            model: "m".into(),
        },
        HubEvent::ReasoningDelta {
            text: "think ".into(),
        },
        HubEvent::ReasoningDelta {
            text: "hard".into(),
        },
        HubEvent::ReasoningSignature {
            signature: "sig".into(),
        },
        HubEvent::TextDelta { text: "Hel".into() },
        HubEvent::TextDelta { text: "lo".into() },
        HubEvent::ToolCallStart {
            index: 0,
            id: "c1".into(),
            name: "f".into(),
            signature: None,
        },
        HubEvent::ToolCallDelta {
            index: 0,
            arguments: "{\"a\":".into(),
        },
        HubEvent::ToolCallDelta {
            index: 0,
            arguments: "1}".into(),
        },
        HubEvent::Usage {
            usage: HubUsage {
                input_tokens: Some(3),
                ..HubUsage::default()
            },
        },
        HubEvent::Usage {
            usage: HubUsage {
                output_tokens: Some(4),
                ..HubUsage::default()
            },
        },
        HubEvent::Finish {
            reason: HubFinish::ToolCalls,
        },
    ];
    let response = collect_events(&events).unwrap();
    assert_eq!(response.id, "r1");
    assert_eq!(response.text(), "Hello");
    assert_eq!(response.tool_calls(), vec![("c1", "f", "{\"a\":1}")]);
    assert_eq!(response.finish, HubFinish::ToolCalls);
    assert_eq!(response.usage.total_tokens(), Some(7));
    assert!(matches!(
        &response.content[0],
        HubPart::Reasoning { text, signature: Some(sig), origin: None, .. }
            if text == "think hard" && sig == "sig"
    ));
}

#[test]
fn collect_events_surfaces_stream_errors() {
    let events = vec![HubEvent::Error {
        message: "boom".into(),
        kind: None,
    }];
    assert_eq!(collect_events(&events).unwrap_err(), "boom");
}

#[test]
fn collect_events_caps_tool_arguments_and_reasoning() {
    let chunk = "x".repeat(MAX_TOOL_ARGUMENT_BYTES);
    let calls = vec![
        HubEvent::ToolCallStart {
            index: 0,
            id: "c".into(),
            name: "f".into(),
            signature: None,
        },
        HubEvent::ToolCallDelta {
            index: 0,
            arguments: chunk.clone(),
        },
        HubEvent::ToolCallDelta {
            index: 0,
            arguments: "y".into(),
        },
    ];
    assert!(
        collect_events(&calls)
            .unwrap_err()
            .contains("tool-call arguments")
    );
    assert!(collect_events(&calls[..2]).is_ok());
    let thoughts: Vec<HubEvent> = [chunk.as_str(), "y"]
        .iter()
        .map(|text| HubEvent::ReasoningDelta {
            text: (*text).into(),
        })
        .collect();
    assert!(
        collect_events(&thoughts)
            .unwrap_err()
            .contains("reasoning text")
    );
}

#[test]
fn collect_events_caps_answer_text() {
    let text = |text: &str| HubEvent::TextDelta { text: text.into() };
    let full = "x".repeat(MAX_TEXT_BYTES);
    let events = [text(&full), text("y")];
    assert!(collect_events(&events).unwrap_err().contains("answer text"));
    assert!(collect_events(&events[..1]).is_ok());
    let one_big = [text(&format!("{full}y"))];
    assert!(
        collect_events(&one_big)
            .unwrap_err()
            .contains("answer text")
    );
}

#[test]
fn stream_limits_apply_across_signed_parts() {
    let text = "x".repeat(MAX_TEXT_BYTES / 2 + 1);
    let events = [
        HubEvent::TextDelta { text: text.clone() },
        HubEvent::TextSignature {
            signature: "sig".into(),
        },
        HubEvent::TextDelta { text: text.clone() },
    ];
    assert!(collect_events(&events).unwrap_err().contains("answer text"));
    let events = [
        HubEvent::ReasoningDelta { text: text.clone() },
        HubEvent::ReasoningSignature {
            signature: "sig".into(),
        },
        HubEvent::ReasoningDelta { text },
    ];
    assert!(
        collect_events(&events)
            .unwrap_err()
            .contains("reasoning text")
    );
}

#[test]
fn a_thinking_block_after_a_redacted_one_stays_separate() {
    let events = vec![
        HubEvent::RedactedReasoning {
            data: "blob".into(),
        },
        HubEvent::ReasoningDelta {
            text: "visible".into(),
        },
        HubEvent::ReasoningSignature {
            signature: "sig".into(),
        },
    ];
    let response = collect_events(&events).unwrap();
    assert_eq!(response.content.len(), 2);
    assert!(matches!(
        &response.content[0],
        HubPart::Reasoning { text, encrypted: Some(data), signature: None, .. }
            if text.is_empty() && data == "blob"
    ));
    assert!(matches!(
        &response.content[1],
        HubPart::Reasoning { text, signature: Some(sig), encrypted: None, .. }
            if text == "visible" && sig == "sig"
    ));
}

#[test]
fn the_stream_origin_is_stamped_on_every_signed_part() {
    let events = vec![
        HubEvent::Origin {
            protocol: Protocol::Gemini,
        },
        HubEvent::ReasoningDelta { text: "t".into() },
        HubEvent::ReasoningSignature {
            signature: "r".into(),
        },
        HubEvent::TextDelta { text: "hi".into() },
        HubEvent::TextSignature {
            signature: "ts".into(),
        },
        HubEvent::ToolCallStart {
            index: 0,
            id: "c".into(),
            name: "f".into(),
            signature: Some("cs".into()),
        },
        HubEvent::ToolCallStart {
            index: 1,
            id: "d".into(),
            name: "g".into(),
            signature: None,
        },
        HubEvent::RedactedReasoning { data: "x".into() },
    ];
    let content = collect_events(&events).unwrap().content;
    let gemini = Some(Protocol::Gemini);
    assert!(matches!(
        &content[0],
        HubPart::Reasoning { signature: Some(_), origin, .. } if *origin == gemini
    ));
    assert!(matches!(
        &content[1],
        HubPart::Text { text, signature: Some(sig), origin, .. } if text == "hi" && sig == "ts" && *origin == gemini
    ));
    assert!(matches!(
        &content[2],
        HubPart::ToolCall { signature: Some(_), origin, .. } if *origin == gemini
    ));
    assert!(matches!(
        &content[3],
        HubPart::ToolCall {
            signature: None,
            origin: None,
            ..
        }
    ));
    assert!(matches!(
        &content[4],
        HubPart::Reasoning { encrypted: Some(_), origin, .. } if *origin == gemini
    ));
    // Without an Origin event nothing is stamped (unknown provenance).
    let plain = collect_events(&events[1..3]).unwrap().content;
    assert!(matches!(&plain[0], HubPart::Reasoning { origin: None, .. }));
}

#[test]
fn a_second_thinking_block_after_a_signature_is_its_own_part() {
    let events = vec![
        HubEvent::ReasoningDelta { text: "one".into() },
        HubEvent::ReasoningSignature {
            signature: "s1".into(),
        },
        HubEvent::ReasoningDelta { text: "two".into() },
        HubEvent::ReasoningSignature {
            signature: "s2".into(),
        },
        // A signature with no thinking text of its own is a block as well.
        HubEvent::ReasoningSignature {
            signature: "s3".into(),
        },
    ];
    let content = collect_events(&events).unwrap().content;
    assert_eq!(content.len(), 3);
    let seen: Vec<(&str, &str)> = content
        .iter()
        .filter_map(|part| match part {
            HubPart::Reasoning {
                text,
                signature: Some(sig),
                ..
            } => Some((text.as_str(), sig.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(seen, vec![("one", "s1"), ("two", "s2"), ("", "s3")]);
}

#[test]
fn two_responses_reasoning_items_stay_separate() {
    let item = |id: &str, encrypted: Option<&str>| HubEvent::ReasoningItem {
        id: Some(id.into()),
        encrypted: encrypted.map(str::to_owned),
    };
    let events = vec![
        HubEvent::Origin {
            protocol: Protocol::OpenaiResponses,
        },
        HubEvent::ReasoningDelta {
            text: "first".into(),
        },
        item("rs_1", Some("enc1")),
        HubEvent::ReasoningDelta {
            text: "second".into(),
        },
        item("rs_2", None),
        HubEvent::TextDelta { text: "hi".into() },
    ];
    let content = collect_events(&events).unwrap().content;
    let responses = Some(Protocol::OpenaiResponses);
    assert!(matches!(
        &content[0],
        HubPart::Reasoning { text, id: Some(id), encrypted: Some(enc), origin, .. }
            if text == "first" && id == "rs_1" && enc == "enc1" && *origin == responses
    ));
    assert!(matches!(
        &content[1],
        HubPart::Reasoning { text, id: Some(id), encrypted: None, .. }
            if text == "second" && id == "rs_2"
    ));
    assert_eq!(content.len(), 3);
}

#[test]
fn an_item_never_overwrites_metadata_a_block_already_has() {
    // A redacted block followed by an item: the item is its own part, the blob survives.
    let events = vec![
        HubEvent::RedactedReasoning {
            data: "blob".into(),
        },
        HubEvent::ReasoningItem {
            id: Some("rs_1".into()),
            encrypted: None,
        },
    ];
    let content = collect_events(&events).unwrap().content;
    assert_eq!(content.len(), 2);
    assert!(matches!(&content[0], HubPart::Reasoning { encrypted: Some(d), .. } if d == "blob"));
    assert!(
        matches!(&content[1], HubPart::Reasoning { id: Some(i), encrypted: None, .. } if i == "rs_1")
    );
    // An item with no payload leaves what the open block has.
    let events = vec![
        HubEvent::ReasoningDelta { text: "t".into() },
        HubEvent::ReasoningItem {
            id: Some("rs_1".into()),
            encrypted: Some("enc".into()),
        },
        HubEvent::ReasoningItem {
            id: None,
            encrypted: None,
        },
    ];
    let content = collect_events(&events).unwrap().content;
    assert!(matches!(
        &content[0],
        HubPart::Reasoning {
            id: Some(_),
            encrypted: Some(_),
            ..
        }
    ));
    assert_eq!(content.len(), 1, "an empty item is ignored, not an eraser");
}

#[test]
fn text_after_a_signed_text_part_starts_a_new_part() {
    let events = vec![
        HubEvent::TextDelta { text: "a".into() },
        HubEvent::TextSignature {
            signature: "s".into(),
        },
        HubEvent::TextDelta { text: "b".into() },
        HubEvent::TextDelta { text: "c".into() },
    ];
    let content = collect_events(&events).unwrap().content;
    assert_eq!(content.len(), 2);
    assert!(matches!(&content[0], HubPart::Text { text, signature: Some(_), .. } if text == "a"));
    assert!(matches!(&content[1], HubPart::Text { text, signature: None, .. } if text == "bc"));
}

#[test]
fn provenance_rules_and_the_client_wire_tag_round_trip() {
    assert!(signature_usable(None, Protocol::Gemini));
    assert!(signature_usable(Some(Protocol::Gemini), Protocol::Gemini));
    assert!(!signature_usable(
        Some(Protocol::AnthropicMessages),
        Protocol::Gemini
    ));
    let own = Protocol::AnthropicMessages;
    assert_eq!(wrap_signature(Some(own), "abc", own), "abc");
    assert_eq!(wrap_signature(None, "abc", own), "abc");
    let wrapped = wrap_signature(Some(Protocol::Gemini), "abc.def", own);
    assert_eq!(wrapped, "pdk1.gemini.abc.def");
    assert_eq!(
        unwrap_signature(&wrapped, own),
        (Protocol::Gemini, "abc.def".to_owned())
    );
    assert_eq!(
        unwrap_signature("raw-sig", own),
        (own, "raw-sig".to_owned())
    );
    // An unknown protocol name in a tag is not ours: the value is taken as the client's own.
    assert_eq!(
        unwrap_signature("pdk1.nope.sig", own),
        (own, "pdk1.nope.sig".to_owned())
    );
}

#[test]
fn a_legacy_stored_message_without_provenance_deserializes_and_re_serializes_unchanged() {
    let old = r#"{"role":"assistant","content":[
            {"type":"reasoning","text":"t"},
            {"type":"text","text":"answer"},
            {"type":"tool_call","id":"c","name":"f","arguments":"{}"}
        ]}"#;
    let message: HubMessage = serde_json::from_str(old).unwrap();
    assert!(matches!(
        &message.content[0],
        HubPart::Reasoning {
            signature: None,
            origin: None,
            ..
        }
    ));
    assert!(matches!(
        &message.content[2],
        HubPart::ToolCall {
            signature: None,
            origin: None,
            ..
        }
    ));
    let again = serde_json::to_value(&message).unwrap();
    assert_eq!(again, serde_json::from_str::<Value>(old).unwrap());
}

#[test]
fn old_stored_parts_without_provenance_still_deserialize() {
    let old = r#"[
            {"type":"text","text":"hi"},
            {"type":"tool_call","id":"c","name":"f","arguments":"{}","signature":"s"},
            {"type":"reasoning","text":"t","signature":"s"}
        ]"#;
    let parts: Vec<HubPart> = serde_json::from_str(old).unwrap();
    assert!(matches!(
        &parts[0],
        HubPart::Text {
            signature: None,
            origin: None,
            ..
        }
    ));
    assert!(matches!(&parts[1], HubPart::ToolCall { origin: None, .. }));
    assert!(matches!(&parts[2], HubPart::Reasoning { origin: None, .. }));
    let json = serde_json::to_string(&HubPart::text("x")).unwrap();
    assert_eq!(json, r#"{"type":"text","text":"x"}"#);
}

#[test]
fn ends_with_assistant_checks_last_message_role() {
    let user_last = HubRequest {
        messages: vec![HubMessage::user("hi")],
        ..HubRequest::default()
    };
    assert!(!user_last.ends_with_assistant());
    let prefill = HubRequest {
        messages: vec![
            HubMessage::user("q"),
            HubMessage::assistant("The answer is"),
        ],
        ..HubRequest::default()
    };
    assert!(prefill.ends_with_assistant());
}

#[test]
fn oversized_single_reasoning_delta_is_rejected_by_collector_and_collect_events() {
    let huge = "r".repeat(MAX_REASONING_BYTES + 1);
    let event = HubEvent::ReasoningDelta { text: huge };
    assert!(collect_events(std::slice::from_ref(&event)).is_err());
    let mut collector = HubEventCollector::default();
    collector.push(event);
    assert!(collector.has_error());
    assert!(collector.partial_parts().is_empty());
    assert!(collector.finish().is_err());
}

#[test]
fn finish_with_partial_moves_collected_text_and_reasoning_on_error() {
    let mut ok_collector = HubEventCollector::default();
    ok_collector.push(HubEvent::ReasoningDelta {
        text: "plan".into(),
    });
    ok_collector.push(HubEvent::TextDelta {
        text: "answer".into(),
    });
    let ok = ok_collector
        .finish_with_partial()
        .expect("clean stream succeeds");
    assert_eq!(ok.content.len(), 2);

    // Tool-call argument overflow after reasoning + text keeps reasoning/text and drops the
    // incomplete tool call.
    let mut overflow = HubEventCollector::default();
    overflow.push(HubEvent::ReasoningDelta {
        text: "check".into(),
    });
    overflow.push(HubEvent::TextDelta {
        text: "partial ".into(),
    });
    overflow.push(HubEvent::ToolCallStart {
        index: 0,
        id: "c1".into(),
        name: "read_file".into(),
        signature: None,
    });
    overflow.push(HubEvent::ToolCallDelta {
        index: 0,
        arguments: "a".repeat(MAX_TOOL_ARGUMENT_BYTES + 1),
    });
    overflow.push(HubEvent::TextDelta {
        text: "ignored after error".into(),
    });
    assert_eq!(
        overflow.partial_parts(),
        vec![
            HubPart::Reasoning {
                text: "check".into(),
                signature: None,
                encrypted: None,
                id: None,
                origin: None,
            },
            HubPart::text("partial "),
        ]
    );
    let (err, partial) = overflow
        .finish_with_partial()
        .expect_err("overflow must fail");
    assert!(err.contains("tool-call arguments"));
    assert_eq!(
        partial,
        vec![
            HubPart::Reasoning {
                text: "check".into(),
                signature: None,
                encrypted: None,
                id: None,
                origin: None,
            },
            HubPart::text("partial "),
        ]
    );

    // Stream Error event after text preserves collected text.
    let mut stream_err = HubEventCollector::default();
    stream_err.push(HubEvent::TextDelta {
        text: "before drop".into(),
    });
    stream_err.push(HubEvent::Error {
        kind: None,
        message: "upstream reset".into(),
    });
    let (err, partial) = stream_err
        .finish_with_partial()
        .expect_err("error event must fail");
    assert_eq!(err, "upstream reset");
    assert_eq!(partial, vec![HubPart::text("before drop")]);

    // Overflow on first event yields empty partial parts.
    let mut first_overflow = HubEventCollector::default();
    first_overflow.push(HubEvent::TextDelta {
        text: "x".repeat(MAX_TEXT_BYTES + 1),
    });
    let (err, partial) = first_overflow
        .finish_with_partial()
        .expect_err("first-event overflow must fail");
    assert!(err.contains("answer text"));
    assert!(partial.is_empty());
}
