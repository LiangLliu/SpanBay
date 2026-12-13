use super::*;

#[test]
fn quirk_flags_keep_an_explicit_off_and_follow_the_preset_when_unset() {
    // A stored `false` is the user's Off; a missing flag is Auto and is not written.
    let stored: Quirks = serde_json::from_str(r#"{"drop_sampling_params":false}"#).unwrap();
    let preset = Quirks {
        drop_sampling_params: Some(true),
        echo_reasoning_in_tool_turns: Some(true),
        ..Quirks::default()
    };
    let effective = stored.clone().or_preset(&preset);
    assert!(!effective.drops_sampling());
    assert!(effective.echoes_reasoning());
    assert_eq!(
        serde_json::to_string(&stored).unwrap(),
        r#"{"drop_sampling_params":false}"#
    );
}

#[test]
fn urls_are_base_plus_prefix_plus_suffix() {
    let url = |base, prefix, protocol, model, stream| {
        endpoint_url(
            base,
            prefix,
            EndpointUrlMode::Standard,
            protocol,
            model,
            stream,
        )
        .unwrap()
    };
    assert_eq!(
        url(
            "https://api.openai.com/",
            "/v1",
            Protocol::OpenaiChat,
            None,
            false
        ),
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(
        url(
            "https://api.deepseek.com",
            "",
            Protocol::OpenaiResponses,
            None,
            false
        ),
        "https://api.deepseek.com/responses"
    );
    assert_eq!(
        url(
            "https://api.anthropic.com",
            "/v1",
            Protocol::AnthropicMessages,
            None,
            true
        ),
        "https://api.anthropic.com/v1/messages"
    );
    assert_eq!(
        url(
            "https://qianfan.baidubce.com/v2",
            "",
            Protocol::Embeddings,
            None,
            false
        ),
        "https://qianfan.baidubce.com/v2/embeddings"
    );
    assert_eq!(
        url(
            "https://api.typesafe.ai",
            "v1",
            Protocol::DecisionSystemone,
            None,
            false
        ),
        "https://api.typesafe.ai/v1/systemone"
    );
}

#[test]
fn gemini_urls_carry_model_and_action() {
    let base = "https://generativelanguage.googleapis.com";
    let standard = EndpointUrlMode::Standard;
    assert_eq!(
        endpoint_url(
            base,
            "/v1beta",
            standard,
            Protocol::Gemini,
            Some("models/gemini-x"),
            false
        )
        .unwrap(),
        format!("{base}/v1beta/models/gemini-x:generateContent")
    );
    assert_eq!(
        endpoint_url(
            base,
            "/v1beta",
            standard,
            Protocol::Gemini,
            Some("gemini-x"),
            true
        )
        .unwrap(),
        format!("{base}/v1beta/models/gemini-x:streamGenerateContent?alt=sse")
    );
    assert_eq!(
        gemini_embed_url(base, "/v1beta", "gemini-embedding-2").unwrap(),
        format!("{base}/v1beta/models/gemini-embedding-2:embedContent")
    );
    assert!(endpoint_url(base, "/v1beta", standard, Protocol::Gemini, None, false).is_err());
}

#[test]
fn an_as_typed_endpoint_is_used_verbatim() {
    let typed = |base, protocol, model| {
        endpoint_url(base, "", EndpointUrlMode::AsTyped, protocol, model, true).unwrap()
    };
    assert_eq!(
        typed("https://gw.example/custom/chat", Protocol::OpenaiChat, None),
        "https://gw.example/custom/chat"
    );
    assert_eq!(
        typed(
            "https://gw.example/v1beta/models/{model}:gen",
            Protocol::Gemini,
            Some("g-1")
        ),
        "https://gw.example/v1beta/models/g-1:gen"
    );
    assert!(
        endpoint_url(
            "https://gw/{model}",
            "",
            EndpointUrlMode::AsTyped,
            Protocol::Gemini,
            None,
            false
        )
        .is_err()
    );
}

#[test]
fn raw_authorization_sends_the_key_without_a_scheme() {
    let headers = request_headers(
        Protocol::OpenaiChat,
        AuthStyle::RawAuthorization,
        " k-1 ",
        &Quirks::default(),
    );
    assert_eq!(headers, [("authorization".to_owned(), "k-1".to_owned())]);
}

#[test]
fn models_url_is_relative_to_the_base() {
    assert_eq!(
        models_url("https://api.groq.com/", "/openai/v1/models"),
        "https://api.groq.com/openai/v1/models"
    );
}

#[test]
fn auth_headers_follow_the_style_and_protocol() {
    let quirks = Quirks::default();
    let headers = request_headers(Protocol::OpenaiChat, AuthStyle::Bearer, " k ", &quirks);
    assert_eq!(
        headers,
        vec![("authorization".to_owned(), "Bearer k".to_owned())]
    );

    let headers = request_headers(Protocol::AnthropicMessages, AuthStyle::Bearer, "k", &quirks);
    assert!(headers.contains(&("x-api-key".to_owned(), "k".to_owned())));
    assert!(headers.contains(&("authorization".to_owned(), "Bearer k".to_owned())));
    assert!(headers.contains(&(
        "anthropic-version".to_owned(),
        DEFAULT_ANTHROPIC_VERSION.to_owned()
    )));

    let headers = request_headers(
        Protocol::AnthropicMessages,
        AuthStyle::XApiKey,
        "k",
        &quirks,
    );
    assert!(!headers.iter().any(|(name, _)| name == "authorization"));

    let mut pinned = Quirks {
        anthropic_version: Some("2026-10-21".into()),
        ..Quirks::default()
    };
    pinned.extra_headers.insert("X-Beta".into(), "1".into());
    let headers = request_headers(
        Protocol::AnthropicMessages,
        AuthStyle::XApiKey,
        "k",
        &pinned,
    );
    assert!(headers.contains(&("anthropic-version".to_owned(), "2026-10-21".to_owned())));
    assert!(headers.contains(&("x-beta".to_owned(), "1".to_owned())));

    assert!(request_headers(Protocol::OpenaiChat, AuthStyle::None, "k", &quirks).is_empty());
    assert!(request_headers(Protocol::OpenaiChat, AuthStyle::Bearer, "  ", &quirks).is_empty());
    assert_eq!(
        request_headers(Protocol::Gemini, AuthStyle::XGoogApiKey, "g", &quirks),
        vec![("x-goog-api-key".to_owned(), "g".to_owned())]
    );
}

#[test]
fn protocol_identifiers_round_trip() {
    use crate::test_support::{assert_names_round_trip, assert_serde_names};
    assert_names_round_trip(Protocol::ALL, Protocol::as_str, Protocol::parse);
    assert_serde_names(Protocol::ALL, Protocol::as_str);
}

#[test]
fn rewrite_model_skips_gemini() {
    let mut body = serde_json::json!({"model": "a"});
    rewrite_model(Protocol::OpenaiChat, &mut body, "b");
    assert_eq!(body["model"], "b");
    let mut body = serde_json::json!({"contents": []});
    rewrite_model(Protocol::Gemini, &mut body, "b");
    assert!(body.get("model").is_none());
}

#[test]
fn old_quirks_json_loads_with_the_new_flags_on_auto() {
    let old: Quirks = serde_json::from_str(
            r#"{"reasoning_request":"thinking_type","drop_sampling_params":true,"extra_headers":{"X":"{{secret:a}}"}}"#,
        )
        .unwrap();
    assert_eq!(old.developer_role_as_system, None);
    assert_eq!(old.stream_usage, None);
    assert_eq!(old.max_tokens_field, None);
    assert_eq!(old.reasoning_request, Some(ReasoningStyle::ThinkingType));
    let empty: Quirks = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, Quirks::default());
}

#[test]
fn auto_quirks_serialize_nothing_and_set_ones_use_snake_case() {
    assert_eq!(serde_json::to_string(&Quirks::default()).unwrap(), "{}");
    let set = Quirks {
        developer_role_as_system: Some(true),
        stream_usage: Some(false),
        max_tokens_field: Some(MaxTokensField::MaxCompletionTokens),
        reasoning_request: Some(ReasoningStyle::None),
        ..Quirks::default()
    };
    let json = serde_json::to_value(&set).unwrap();
    assert_eq!(json["developer_role_as_system"], true);
    assert_eq!(json["stream_usage"], false);
    assert_eq!(json["max_tokens_field"], "max_completion_tokens");
    assert_eq!(json["reasoning_request"], "none");
    assert_eq!(serde_json::from_value::<Quirks>(json).unwrap(), set);
}

#[test]
fn max_tokens_field_identifiers() {
    assert_eq!(
        serde_json::to_string(&MaxTokensField::MaxTokens).unwrap(),
        "\"max_tokens\""
    );
    assert_eq!(
        serde_json::from_str::<MaxTokensField>("\"max_completion_tokens\"").unwrap(),
        MaxTokensField::MaxCompletionTokens
    );
    assert!(serde_json::from_str::<MaxTokensField>("\"auto\"").is_err());
}

#[test]
fn an_endpoint_without_enabled_loads_enabled_and_a_disabled_one_round_trips() {
    let old: ProviderEndpoint =
        serde_json::from_str(r#"{"protocol":"openai_chat","path_prefix":"/v1"}"#).unwrap();
    assert!(old.enabled);
    assert_eq!(
        serde_json::to_value(&old).unwrap(),
        serde_json::json!({"protocol": "openai_chat", "path_prefix": "/v1"}),
        "enabled endpoints keep the old JSON shape"
    );
    let off = ProviderEndpoint {
        enabled: false,
        ..old
    };
    let json = serde_json::to_value(&off).unwrap();
    assert_eq!(json["enabled"], false);
    assert_eq!(
        serde_json::from_value::<ProviderEndpoint>(json).unwrap(),
        off
    );
}

#[test]
fn openai_reasoning_models_with_tools_choose_responses() {
    let official = Quirks {
        reasoning_request: Some(ReasoningStyle::ReasoningEffort),
        ..Quirks::default()
    };
    for model in ["gpt-5.1", "openai/gpt-5-mini", "o3", "o4-mini"] {
        assert!(official.tools_via_responses_for(model), "{model}");
    }
    for model in ["gpt-4o", "o3x", "omni"] {
        assert!(!official.tools_via_responses_for(model), "{model}");
    }
    // Another provider's gpt-5 alias is left alone; the setting wins either way.
    assert!(!Quirks::default().tools_via_responses_for("gpt-5"));
    let off = Quirks {
        tools_via_responses: Some(false),
        ..official.clone()
    };
    assert!(!off.tools_via_responses_for("gpt-5"));
}
