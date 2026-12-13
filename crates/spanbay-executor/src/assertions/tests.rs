use super::*;
use serde_json::json;

fn response() -> ExecutionResult {
    let body_text =
        r#"{"data":{"items":[{"id":"inv_1","amount":42}],"total":1},"ok":true}"#.to_string();
    ExecutionResult {
        status_code: 200,
        status_text: "OK".to_string(),
        url: "https://api.example.com/v1/invoices".to_string(),
        elapsed_ms: 120,
        attempt_count: 1,
        headers: vec![
            ExecutionHeader {
                key: "Content-Type".into(),
                value: "application/json".into(),
            },
            ExecutionHeader {
                key: "set-cookie".into(),
                value: "a=1".into(),
            },
            ExecutionHeader {
                key: "Set-Cookie".into(),
                value: "b=2".into(),
            },
        ],
        cookies: Vec::new(),
        body_size_bytes: body_text.len(),
        raw_body: None,
        body_handle: None,
        suggested_view: crate::executor::SuggestedView::Raw,
        body_text,
        body_truncated: false,
        body_total_bytes: None,
        body_incomplete: None,
        saved_body_path: None,
        body_base64: None,
        raw_body_available: true,
        sent_request: None,
        assertion_results: Vec::new(),
        script_tests: Vec::new(),
        console: Vec::new(),
        script_error: None,
        next_request: None,
        stop_run: false,
        timing: Default::default(),
        call_chain: Default::default(),
        history_id: None,
        history_saved: false,
        ai: None,
        cookie_report: Default::default(),
    }
}

fn view(reply: &str) -> AiResultView<'_> {
    AiResultView {
        status: 200,
        reply,
        finish_reason: Some("stop"),
        error: None,
        ttft_ms: Some(120),
        input_tokens: Some(9),
        output_tokens: Some(2),
    }
}

#[test]
fn header_equality_ignores_outer_http_whitespace_and_reports_the_compared_values() {
    let mut result = response();
    result.headers = vec![ExecutionHeader {
        key: "X-Test".into(),
        value: "\t actual \t".into(),
    }];
    let assertions = [
        Assertion::HeaderEquals {
            key: "x-test".into(),
            value: " actual ".into(),
        },
        Assertion::HeaderEquals {
            key: "x-test".into(),
            value: " expected ".into(),
        },
    ];
    let checked = evaluate_assertions(&assertions, &result);
    assert!(checked[0].passed);
    assert!(!checked[1].passed);
    assert_eq!(checked[1].actual.as_deref(), Some("actual"));
    assert_eq!(checked[1].expected.as_deref(), Some("expected"));
}

#[test]
fn http_assertions_check_status_headers_json_paths_body_size_and_timing() {
    assert!(evaluate_assertions(&[], &response()).is_empty());
    let body = response();
    let body_len = body.body_size_bytes as u64;
    let results = evaluate_assertions(
        &[
            Assertion::StatusEquals { value: 200 },
            Assertion::StatusEquals { value: 500 },
            Assertion::StatusIn {
                values: vec![200, 201, 204],
            },
            Assertion::StatusIn {
                values: vec![400, 404],
            },
            Assertion::HeaderExists {
                key: "content-type".into(),
            },
            Assertion::HeaderExists {
                key: "x-missing".into(),
            },
            Assertion::HeaderEquals {
                key: "SET-COOKIE".into(),
                value: "a=1, b=2".into(),
            },
            Assertion::HeaderEquals {
                key: "content-type".into(),
                value: "text/plain".into(),
            },
            Assertion::JsonPathExists {
                path: "data.items[0].id".into(),
            },
            Assertion::JsonPathEquals {
                path: "data.items[0].id".into(),
                value: serde_json::json!("inv_1"),
            },
            Assertion::JsonPathEquals {
                path: "$.data.total".into(),
                value: serde_json::json!(1),
            },
            Assertion::JsonPathEquals {
                path: "data.items[0].amount".into(),
                value: serde_json::json!(7),
            },
            Assertion::JsonPathExists {
                path: "data.items[9].id".into(),
            },
            Assertion::JsonPathExists {
                path: "data.missing".into(),
            },
            Assertion::JsonPathExists {
                path: "data.items[abc]".into(),
            },
            Assertion::BodyContains {
                value: "inv_1".into(),
            },
            Assertion::BodyContains {
                value: "inv_2".into(),
            },
            Assertion::BodySizeLessThanBytes { value: body_len },
            Assertion::BodySizeLessThanBytes {
                value: body_len + 1,
            },
            Assertion::ResponseTimeLessThanMs { value: 120 },
            Assertion::ResponseTimeLessThanMs { value: 121 },
        ],
        &body,
    );
    let passed: Vec<bool> = results.iter().map(|r| r.passed).collect();
    assert_eq!(
        passed,
        [
            true, false, true, false, true, false, true, false, true, true, true, false, false,
            false, false, true, false, false, true, false, true
        ]
    );
    assert_eq!(results[0].label, "Status is 200");
    assert!(results[1].message.contains("Expected status 500, got 200"));
    assert_eq!(results[2].label, "Status in [200, 201, 204]");
    assert_eq!(results[6].label, "Header SET-COOKIE equals a=1, b=2");
    assert_eq!(results[8].label, "JSON data.items[0].id exists");
    assert_eq!(results[9].label, "JSON data.items[0].id equals inv_1");
    assert!(
        results[11]
            .message
            .contains("Expected data.items[0].amount to be 7, got 42")
    );
    assert!(results[12].message.contains("was not found"));
    assert!(results[14].message.contains("Unsupported selector \"abc\""));
    assert_eq!(results[19].label, "Response time under 120 ms");
    assert_eq!(results[20].index, 20);

    let mut invalid_body = response();
    invalid_body.body_text = "not json".into();
    let bad = evaluate_assertions(
        &[Assertion::JsonPathExists {
            path: "data.id".into(),
        }],
        &invalid_body,
    );
    assert!(!bad[0].passed && bad[0].message.contains("not valid JSON"));
}

#[test]
fn ai_assertions_check_view_presence_reply_schema_limits_errors_and_validation() {
    let kinds = [
        Assertion::AiReplyContains {
            value: "pong".into(),
        },
        Assertion::AiReplyMatches {
            pattern: "x".into(),
        },
        Assertion::AiJsonSchemaValid {
            schema: serde_json::json!({}),
        },
        Assertion::AiTtftLessThanMs { value: 500 },
        Assertion::AiTokensLessThan { value: 50 },
        Assertion::AiNoError {},
    ];
    for results in [
        evaluate_assertions(&kinds, &response()),
        evaluate_assertions_with_ai(&kinds, &response(), None),
    ] {
        assert!(
            results
                .iter()
                .all(|r| !r.passed && r.message.contains("needs an AI API request"))
        );
    }

    let ai = view("pong");
    let bible = evaluate_assertions_with_ai(
        &[
            kinds[0].clone(),
            kinds[3].clone(),
            kinds[4].clone(),
            kinds[5].clone(),
            Assertion::StatusEquals { value: 200 },
        ],
        &response(),
        Some(&ai),
    );
    assert!(bible.iter().all(|r| r.passed));
    assert_eq!(
        (bible[0].label.as_str(), bible[3].label.as_str()),
        ("Reply contains \"pong\"", "No error")
    );

    let pong = view("Pong!");
    let text_results = evaluate_assertions_with_ai(
        &[
            Assertion::AiReplyContains {
                value: "pong".into(),
            },
            Assertion::AiReplyMatches {
                pattern: "^P.ng!$".into(),
            },
            Assertion::AiReplyMatches {
                pattern: "^p".into(),
            },
            Assertion::AiReplyMatches {
                pattern: "(?=x)".into(),
            },
        ],
        &response(),
        Some(&pong),
    );
    assert_eq!(
        text_results.iter().map(|r| r.passed).collect::<Vec<_>>(),
        [false, true, false, false]
    );
    assert!(
        text_results[0].message.contains("\"Pong!\"")
            && text_results[3].message.contains("cannot be used")
    );

    let schema = Assertion::AiJsonSchemaValid {
        schema: serde_json::json!({
            "type": "object",
            "required": ["name"],
            "properties": {"name": {"type": "string"}, "age": {"type": "integer"}},
            "additionalProperties": false
        }),
    };
    let run_schema = |reply: &str| {
        evaluate_assertions_with_ai(
            std::slice::from_ref(&schema),
            &response(),
            Some(&view(reply)),
        )
        .remove(0)
    };
    assert!(run_schema(r#" {"name": "Ada", "age": 36} "#).passed);
    assert!(
        run_schema(r#"{"age": 36}"#)
            .message
            .contains("\"name\" is a required property")
    );
    assert!(
        run_schema(r#"{"name": "a", "x": 1}"#)
            .message
            .contains("'x' was unexpected")
    );
    assert!(
        run_schema("Sure! Here you go: {}")
            .message
            .contains("not valid JSON")
    );
    let ref_res = evaluate_assertions_with_ai(
        &[Assertion::AiJsonSchemaValid {
            schema: serde_json::json!({"$ref": "#/definitions/x"}),
        }],
        &response(),
        Some(&view("{}")),
    )
    .remove(0);
    assert!(!ref_res.passed && ref_res.message.starts_with("Invalid schema"));

    let pass = |assertion: Assertion, ai: &AiResultView<'_>| {
        evaluate_assertions_with_ai(&[assertion], &response(), Some(ai))[0].passed
    };
    let mut ai = view("x");
    assert!(pass(Assertion::AiTtftLessThanMs { value: 121 }, &ai));
    assert!(!pass(Assertion::AiTtftLessThanMs { value: 120 }, &ai));
    ai.ttft_ms = None;
    assert!(!pass(Assertion::AiTtftLessThanMs { value: u64::MAX }, &ai));

    let mut ai = view("x");
    assert!(
        pass(Assertion::AiTokensLessThan { value: 12 }, &ai)
            && !pass(Assertion::AiTokensLessThan { value: 11 }, &ai)
    );
    ai.input_tokens = None;
    assert!(
        pass(Assertion::AiTokensLessThan { value: 3 }, &ai)
            && !pass(Assertion::AiTokensLessThan { value: 2 }, &ai)
    );
    ai.output_tokens = None;
    assert!(!pass(Assertion::AiTokensLessThan { value: u64::MAX }, &ai));

    let check_err = |ai: &AiResultView<'_>| {
        evaluate_assertions_with_ai(&[Assertion::AiNoError {}], &response(), Some(ai)).remove(0)
    };
    assert!(check_err(&view("x")).passed);
    let mut ai = view("x");
    ai.status = 429;
    assert!(check_err(&ai).message.contains("429"));
    ai = view("x");
    ai.error = Some("overloaded");
    assert!(check_err(&ai).message.contains("overloaded"));
    ai = view("x");
    ai.finish_reason = Some("error");
    assert!(!check_err(&ai).passed);
    ai.finish_reason = None;
    assert!(check_err(&ai).passed);

    for bad in [
        Assertion::AiReplyContains { value: " ".into() },
        Assertion::AiReplyMatches {
            pattern: String::new(),
        },
        Assertion::AiReplyMatches {
            pattern: "(".into(),
        },
        Assertion::AiReplyMatches {
            pattern: "(?=x)".into(),
        },
        Assertion::AiJsonSchemaValid {
            schema: serde_json::json!([]),
        },
    ] {
        assert!(bad.validate().is_err());
    }
    for ok in [
        Assertion::AiReplyMatches {
            pattern: "^ok$".into(),
        },
        Assertion::AiJsonSchemaValid {
            schema: serde_json::json!({"$ref": "x"}),
        },
        Assertion::AiTtftLessThanMs { value: 0 },
        Assertion::AiNoError {},
    ] {
        assert!(ok.validate().is_ok());
    }
}

fn check(target: AssertionTarget, op: AssertionOp, value: Value) -> Assertion {
    Assertion::Check { target, op, value }
}

#[test]
fn check_operators_negate_compare_match_and_type_values() {
    use AssertionOp::*;
    let json = |path: &str| AssertionTarget::JsonPath { path: path.into() };
    let header = |name: &str| AssertionTarget::Header { name: name.into() };
    let cases = [
        (check(AssertionTarget::Status, NotEquals, json!(500)), true),
        (check(AssertionTarget::Status, Equals, json!("200")), true),
        (check(AssertionTarget::Status, LessThan, json!(300)), true),
        (
            check(AssertionTarget::Status, GreaterOrEqual, json!(400)),
            false,
        ),
        (
            check(json("data.items[0].amount"), GreaterThan, json!(41.5)),
            true,
        ),
        (
            check(json("data.items[0].amount"), LessOrEqual, json!(41)),
            false,
        ),
        (
            check(json("data.items[0].amount"), Equals, json!(42.0)),
            true,
        ),
        (
            check(json("data.items[0].id"), Matches, json!("^inv_\\d+$")),
            true,
        ),
        (
            check(json("data.items[0].id"), NotMatches, json!("^inv_")),
            false,
        ),
        (check(json("data.items"), IsType, json!("array")), true),
        (check(json("data.total"), IsType, json!("integer")), true),
        (check(json("ok"), IsType, json!("string")), false),
        (
            check(json("data.items[*].id"), Contains, json!("inv_1")),
            true,
        ),
        (check(json("data"), Contains, json!("total")), true),
        (check(json("data.missing"), NotExists, Value::Null), true),
        (check(json("data.missing"), NotEquals, json!(1)), false),
        (check(json("data.total"), Exists, Value::Null), true),
        (check(header("content-type"), Contains, json!("json")), true),
        (
            check(header("content-type"), NotContains, json!("xml")),
            true,
        ),
        (check(header("x-missing"), NotExists, Value::Null), true),
        (
            check(AssertionTarget::Body, NotContains, json!("inv_2")),
            true,
        ),
        (
            check(AssertionTarget::ResponseTimeMs, LessThan, json!(121)),
            true,
        ),
        (
            check(AssertionTarget::BodySizeBytes, GreaterThan, json!(10)),
            true,
        ),
    ];
    let (assertions, want): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
    let results = evaluate_assertions(&assertions, &response());
    let got: Vec<bool> = results.iter().map(|r| r.passed).collect();
    assert_eq!(got, want, "{results:#?}");
    assert_eq!(results[0].label, "Status does not equal 500");
    assert_eq!(results[14].label, "JSON data.missing does not exist");
    assert!(
        results[3]
            .message
            .contains("Expected Status is at least 400, got 200")
    );
    assert_eq!(results[3].expected.as_deref(), Some("is at least 400"));

    let mut text = response();
    text.body_text = "not json".into();
    let unreadable = evaluate_assertions(&[check(json("a"), NotExists, Value::Null)], &text);
    assert!(!unreadable[0].passed && unreadable[0].message.contains("not valid JSON"));
    let not_number = evaluate_assertions(
        &[check(json("data.items[0].id"), GreaterThan, json!(1))],
        &response(),
    );
    assert!(!not_number[0].passed && not_number[0].message.contains("is not a number"));

    let mut cut = response();
    cut.body_total_bytes = Some(5_000_000);
    let full = evaluate_assertions(
        &[Assertion::BodySizeLessThanBytes { value: 1_000_000 }],
        &cut,
    );
    assert!(
        !full[0].passed,
        "the full size, not the captured one, is checked"
    );
}

#[test]
fn check_validation_rejects_operators_that_do_not_fit() {
    use AssertionOp::*;
    for bad in [
        check(AssertionTarget::Status, Exists, Value::Null),
        check(AssertionTarget::Status, Contains, json!("2")),
        check(AssertionTarget::Body, Contains, Value::Null),
        check(AssertionTarget::Status, LessThan, json!("soon")),
        check(AssertionTarget::Body, Matches, json!("(")),
        check(AssertionTarget::Body, Matches, json!(1)),
        check(AssertionTarget::Body, IsType, json!("date")),
        check(
            AssertionTarget::Header { name: " ".into() },
            Exists,
            Value::Null,
        ),
        Assertion::JsonSchemaValid {
            schema: json!([]),
            path: None,
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    for ok in [
        check(AssertionTarget::Status, LessThan, json!("400")),
        check(
            AssertionTarget::JsonPath { path: "$.a".into() },
            NotExists,
            Value::Null,
        ),
        check(AssertionTarget::Body, NotMatches, json!("^error")),
        Assertion::JsonSchemaValid {
            schema: json!({}),
            path: Some("$.data".into()),
        },
    ] {
        assert!(ok.validate().is_ok(), "{ok:?}");
    }
}

#[test]
fn new_kinds_keep_their_wire_shape_and_old_kinds_still_load() {
    let stored = json!([
        {"StatusEquals": {"value": 200}},
        {"Check": {"target": {"kind": "header", "name": "etag"}, "op": "not_exists"}},
        {"JsonSchemaValid": {"schema": {"type": "object"}}}
    ]);
    let parsed: Vec<Assertion> = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(parsed[0], Assertion::StatusEquals { value: 200 });
    assert_eq!(
        parsed[1],
        check(
            AssertionTarget::Header {
                name: "etag".into()
            },
            AssertionOp::NotExists,
            Value::Null
        )
    );
    let round: Value = serde_json::to_value(&parsed).unwrap();
    assert_eq!(round[2], stored[2]);
    assert_eq!(
        round[1]["Check"]["target"],
        json!({"kind": "header", "name": "etag"})
    );
}

#[test]
fn json_schema_assertion_validates_the_body_or_a_path_with_openapi_annotations() {
    let schema = json!({
        "type": "object",
        "required": ["id", "amount"],
        "properties": {"id": {"type": "string", "example": "inv_1"}, "amount": {"type": "integer"}},
        "x-origin": "openapi"
    });
    let results = evaluate_assertions(
        &[
            Assertion::JsonSchemaValid {
                schema: schema.clone(),
                path: Some("data.items[0]".into()),
            },
            Assertion::JsonSchemaValid {
                schema: schema.clone(),
                path: None,
            },
            Assertion::JsonSchemaValid {
                schema,
                path: Some("data.nope".into()),
            },
        ],
        &response(),
    );
    assert!(results[0].passed, "{:?}", results[0]);
    assert!(!results[1].passed && results[1].message.contains("\"id\" is a required property"));
    assert!(!results[2].passed && results[2].message.contains("was not found"));
    assert_eq!(results[0].label, "JSON data.items[0] matches the schema");
}

/// One dialect in four places. Flow extraction and Mock rules (both through
/// `items::json_path_lookup`), request assertions (`lookup_body_json`) and the response
/// filter agree on every path. The filter takes the canonical `$` form, so a legacy dot path
/// is fed to it with `$.` in front. `-` is no match, `!` an error.
#[test]
fn json_path_is_one_dialect_in_four_places() {
    use spanbay_response::response_viewer::{JsonPathFilterOutcomeDto, filter_response_jsonpath};
    let text = r#"{"user":{"name":"Ada"},"items":[{"id":7},{"id":8}],"x-request-id":"r1","a.b":1,"0":"z"}"#;
    let body: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut result = response();
    result.body_text = text.to_owned();
    let shown = |found: Option<&serde_json::Value>| match found {
        Some(value) if *value == body => "$root".to_owned(),
        Some(value) => value.to_string(),
        None => "-".to_owned(),
    };
    let mut mismatches = Vec::new();
    for (path, want) in [
        ("$['x-request-id']", r#""r1""#),
        ("x-request-id", r#""r1""#),
        ("items.0.id", "7"),
        ("$.items[0].id", "7"),
        ("$.items.0.id", "7"),
        (" user.name ", r#""Ada""#),
        ("$.user['name']", r#""Ada""#),
        ("$.items[-1].id", "8"),
        ("$.items[*].id", "[7,8]"),
        ("$..id", "[7,8]"),
        ("$['a.b']", "1"),
        ("$.user.missing", "-"),
        ("$.0", r#""z""#),
        ("$", "$root"),
        ("$.user.name.", "!"),
        ("$.items[?(@.id && @.x)]", "!"),
    ] {
        let flow_and_mock = match spanbay_model::items::json_path_lookup(&body, path) {
            Ok(found) => shown(found.as_deref()),
            Err(_) => "!".to_owned(),
        };
        let parsed = OnceCell::new();
        let assertion = match lookup_body_json(&result, &parsed, path) {
            Ok(found) => shown(found.as_deref()),
            Err(_) => "!".to_owned(),
        };
        let trimmed = path.trim();
        let canonical = if trimmed.starts_with('$') {
            trimmed.to_owned()
        } else {
            format!("$.{trimmed}")
        };
        let viewer = match filter_response_jsonpath(text, &canonical, usize::MAX) {
            JsonPathFilterOutcomeDto::Filtered { mode, .. } if mode.contains("no matches") => {
                "-".to_owned()
            }
            JsonPathFilterOutcomeDto::Filtered { text, .. } => shown(
                serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .as_ref(),
            ),
            JsonPathFilterOutcomeDto::Error { .. } => "!".to_owned(),
        };
        if [&flow_and_mock, &assertion, &viewer]
            .iter()
            .any(|got| got.as_str() != want)
        {
            mismatches.push((path, flow_and_mock, assertion, viewer));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

#[test]
fn single_parse_assertions_match_individual_evaluation_on_valid_and_invalid_json() {
    let assertions = vec![
        Assertion::JsonPathExists {
            path: "$.data.items[0].id".into(),
        },
        Assertion::JsonPathEquals {
            path: "$.data.items[0].amount".into(),
            value: json!(42),
        },
        Assertion::JsonPathEquals {
            path: "$.data.total".into(),
            value: json!(99),
        },
        Assertion::Check {
            target: AssertionTarget::JsonPath {
                path: "$.ok".into(),
            },
            op: AssertionOp::Equals,
            value: json!(true),
        },
        Assertion::Check {
            target: AssertionTarget::Body,
            op: AssertionOp::Matches,
            value: json!(r#""inv_\d+""#),
        },
        Assertion::JsonSchemaValid {
            path: Some("$.data".into()),
            schema: json!({
                "type": "object",
                "required": ["items", "total"]
            }),
        },
        Assertion::JsonSchemaValid {
            path: None,
            schema: json!({
                "type": "object",
                "required": ["missing_key"]
            }),
        },
    ];

    for res in [response(), {
        let mut bad = response();
        bad.body_text = "{not-valid-json".into();
        bad
    }] {
        let batch = evaluate_assertions(&assertions, &res);
        assert_eq!(batch.len(), assertions.len());
        for (idx, assertion) in assertions.iter().enumerate() {
            let single = evaluate_assertions(std::slice::from_ref(assertion), &res);
            assert_eq!(
                (batch[idx].passed, &batch[idx].label, &batch[idx].message),
                (single[0].passed, &single[0].label, &single[0].message),
                "mismatch at assertion {idx}"
            );
        }
    }
}

#[test]
fn borrowed_body_comparison_matches_json_string_semantics() {
    let operators = [
        AssertionOp::Equals,
        AssertionOp::NotEquals,
        AssertionOp::Contains,
        AssertionOp::NotContains,
        AssertionOp::GreaterThan,
        AssertionOp::GreaterOrEqual,
        AssertionOp::LessThan,
        AssertionOp::LessOrEqual,
        AssertionOp::Matches,
        AssertionOp::NotMatches,
        AssertionOp::IsType,
        AssertionOp::Exists,
        AssertionOp::NotExists,
    ];
    let expected = [
        json!("2"),
        json!(2),
        json!(true),
        json!(null),
        json!("string"),
        json!("(?=x)"),
    ];
    for body in ["2", "  true  ", "abc", "NaN", ""] {
        for op in operators {
            for value in &expected {
                assert_eq!(
                    compare_body(op, body, value),
                    compare(op, &Value::String(body.into()), value),
                    "body={body:?} op={op:?} expected={value}"
                );
            }
        }
    }
}
