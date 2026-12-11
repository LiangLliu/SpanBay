//! Tests for the misc logic use-cases: history paging and validation lists.

use serde_json::{Value, json};

use spanbay_app_state::AppState;
use spanbay_model::items::{
    MockResponse, MockResponseMode, MockRoute, MockRouteType, MockRule, MockRuleOperator,
    MockRuleTarget, MockRulesOperator,
};
use spanbay_model::{
    ExecutionHistoryEntry, ExecutionHistoryResultKind, HistoryFilter, MockServer, Request,
    WorkspaceId,
};
use spanbay_store::{workspace, write};

use super::*;
use crate::app::validation_service::{validate_flow, validate_mock_server};
use crate::app::{flow_save_impl, mock_server_save_impl, workspace_create_impl};

fn mock_server(workspace_id: &str, port: u16) -> MockServer {
    MockServer {
        id: "mock_1".into(),
        workspace_id: WorkspaceId::new(workspace_id).expect("workspace id"),
        name: "Mock".into(),
        port,
        endpoint_prefix: String::new(),
        latency_ms: 0,
        cors_enabled: true,
        headers: Vec::new(),
        data_buckets: Vec::new(),
        callbacks: Vec::new(),
        proxy_enabled: false,
        proxy_base_url: String::new(),
        proxy_remove_prefix: false,
        proxy_req_headers: Vec::new(),
        proxy_res_headers: Vec::new(),
        routes: vec![MockRoute {
            id: "route_1".into(),
            method: "GET".into(),
            path: "/hello".into(),
            enabled: true,
            description: String::new(),
            route_type: MockRouteType::Http,
            data_bucket_id: String::new(),
            crud_id_key: "id".into(),
            response_mode: MockResponseMode::FirstMatch,
            responses: vec![MockResponse {
                id: "resp_1".into(),
                label: "OK".into(),
                status_code: 200,
                headers: Vec::new(),
                body: String::new(),
                body_source: None,
                fault: None,
                latency_ms: 0,
                is_default: true,
                rules_operator: MockRulesOperator::And,
                rules: Vec::new(),
                callback_ids: Vec::new(),
                position: 0,
                stream: None,
            }],
            position: 0,
        }],
        updated_at_ms: 0,
        environment_id: None,
    }
}

fn state_with_workspace() -> AppState {
    let state = AppState::open_in_memory().expect("state opens");
    workspace_create_impl(&state, "ws_1".into(), "Workspace".into()).expect("workspace");
    state
}

#[test]
fn history_page_reports_has_more_in_server_order_and_searches() {
    let state = state_with_workspace();
    let request = Request::new(
        "req_1",
        "ws_1",
        "List users",
        "https://api.example.com/users",
    )
    .expect("request");
    {
        let store = state.db().conn().unwrap();
        write(&store, |tx| workspace::save_request(tx, &request)).expect("save request");
        for index in 0..5 {
            let entry = ExecutionHistoryEntry::from_success(
                format!("hist_{index}"),
                &request,
                None,
                if index == 3 { 0 } else { 200 },
                "OK",
                "https://api.example.com/users",
                10,
                "{}",
                2,
                1,
                format!("170000000000{index}"),
            )
            .expect("entry");
            let entry = if index == 3 {
                ExecutionHistoryEntry {
                    result_kind: ExecutionHistoryResultKind::Failure,
                    request_name: "Broken call".into(),
                    ..entry
                }
            } else {
                entry
            };
            write(&store, |tx| {
                workspace::save_execution_history(
                    tx,
                    &entry,
                    workspace::HISTORY_RETENTION_PER_WORKSPACE,
                )
            })
            .expect("save history");
        }
    }
    let ids = |page: &HistoryPageDto| {
        page.entries
            .iter()
            .map(|entry| entry.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let page = |filter: HistoryFilter, limit, cursor: Option<String>| {
        history_page_impl(&state, "ws_1".into(), filter, limit, cursor).expect("page")
    };

    let first = page(HistoryFilter::default(), Some(2), None);
    assert_eq!(ids(&first), ["hist_4", "hist_3"]);
    assert_eq!(first.total, Some(5));
    assert!(first.next_cursor.is_some());
    let second = page(HistoryFilter::default(), Some(2), first.next_cursor.clone());
    assert_eq!(ids(&second), ["hist_2", "hist_1"]);
    assert_eq!(second.total, None);
    let last = page(
        HistoryFilter::default(),
        Some(2),
        second.next_cursor.clone(),
    );
    assert_eq!(ids(&last), ["hist_0"]);
    assert_eq!(last.next_cursor, None);
    let exact = page(HistoryFilter::default(), Some(5), None);
    assert_eq!((exact.entries.len(), exact.next_cursor), (5, None));
    let default_size = page(HistoryFilter::default(), None, None);
    assert_eq!(default_size.entries.len(), 5);

    let blank = HistoryFilter {
        query: "  ".into(),
        ..HistoryFilter::default()
    };
    assert_eq!(page(blank, Some(10), None).entries.len(), 5);
    let failures = HistoryFilter {
        include_failed: true,
        ..HistoryFilter::default()
    };
    assert_eq!(ids(&page(failures, None, None)), ["hist_3"]);
    let server_errors = HistoryFilter {
        status_classes: vec![5],
        ..HistoryFilter::default()
    };
    assert!(page(server_errors, None, None).entries.is_empty());
    let text = HistoryFilter {
        query: " BROKEN ".into(),
        ..HistoryFilter::default()
    };
    let found = page(text, Some(1), None);
    assert_eq!(
        (ids(&found), found.next_cursor, found.total),
        (vec!["hist_3".to_owned()], None, Some(1))
    );

    let invalid = history_page_impl(
        &state,
        "ws_1".into(),
        HistoryFilter::default(),
        None,
        Some("not-a-cursor".into()),
    )
    .expect_err("a foreign cursor is rejected");
    assert!(
        matches!(invalid, AppError::Validation { .. }),
        "{invalid:?}"
    );

    let cleared = crate::app::history_clear_filtered_impl(
        &state,
        "ws_1".into(),
        HistoryFilter {
            query: "broken".into(),
            ..HistoryFilter::default()
        },
    )
    .expect("clear filtered");
    assert_eq!(cleared, 1);
    assert_eq!(page(HistoryFilter::default(), None, None).entries.len(), 4);
}

#[test]
fn mock_server_issues_cover_every_rule_and_match_the_save_error() {
    let state = state_with_workspace();
    let mut server = mock_server("ws_1", 4010);
    assert!(validate_mock_server(&server).is_empty());

    server.id = " ".into();
    server.name = "".into();
    server.port = 0;
    server.latency_ms = 60_001;
    server.routes[0].id = "".into();
    server.routes[0].path = "hello".into();
    server.routes[0].method = "FETCH".into();
    server.routes[0].route_type = MockRouteType::Crud;
    server.routes[0].data_bucket_id = " ".into();
    server.routes[0].responses[0].status_code = 99;
    server.routes[0].responses[0].latency_ms = 60_001;
    let issues = validate_mock_server(&server);
    let fields: Vec<_> = issues.iter().map(|i| i.field.as_str()).collect();
    assert_eq!(
        fields,
        [
            "id",
            "name",
            "port",
            "latency_ms",
            "routes[0].id",
            "routes[0].path",
            "routes[0].method",
            "routes[0].data_bucket_id",
            "routes[0].responses[0].status_code",
            "routes[0].responses[0].latency_ms",
        ]
    );
    let error = mock_server_save_impl(&state, server.clone()).unwrap_err();
    assert_eq!(error.message(), issues[0].message);
    server.id = "m1".into();
    let error = mock_server_save_impl(&state, server).unwrap_err();
    assert_eq!(error.message(), "mock server name cannot be blank");
}

fn rule(id: &str, operator: MockRuleOperator, value: &str) -> MockRule {
    MockRule {
        id: id.into(),
        target: MockRuleTarget::Query,
        modifier: "q".into(),
        operator,
        value: value.into(),
        invert: false,
        position: 0,
    }
}

#[test]
fn unsupported_regex_rules_are_rejected_on_save_and_start_but_other_operators_are_ignored() {
    use MockRuleOperator::{Contains, Equals, Regex, RegexIgnoreCase};
    let state = state_with_workspace();
    let mut server = mock_server("ws_1", 4011);
    server.routes[0].path = "/users".into();
    server.routes[0].responses[0].label = "Not found".into();
    server.routes[0].responses[0].rules = vec![
        rule("r1", Equals, "(?=x)"),
        rule("r2", Contains, r"(a)\1"),
        rule("r3", Regex, r"^\d+$"),
        rule("r4", RegexIgnoreCase, "^(?!admin)"),
    ];
    let issues = validate_mock_server(&server);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].field, "routes[0].responses[0].rules[3].value");
    assert_eq!(
        issues[0].message,
        "mock route /users, response \"Not found\", rule 4: regular expression not supported: negative look-ahead (?!…) — use a simpler pattern"
    );
    let error = mock_server_save_impl(&state, server.clone()).unwrap_err();
    assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
    assert_eq!(error.message(), issues[0].message);

    // A server stored before the check existed is refused at start, not served half-working.
    state
        .db()
        .write(|tx| workspace::save_mock_server(tx, &server))
        .expect("stored");
    let error = crate::app::mock_server_start_impl(&state, "ws_1".into(), server.id.to_string())
        .unwrap_err();
    assert_eq!(error.message(), issues[0].message);

    server.routes[0].responses[0].rules[3].value = "^admin".into();
    assert!(validate_mock_server(&server).is_empty());
    mock_server_save_impl(&state, server).expect("a valid regex saves");
}

#[test]
fn unsupported_body_regex_extractions_are_rejected_on_flow_save() {
    use spanbay_model::items::{Flow, FlowStep};
    let state = state_with_workspace();
    let step: FlowStep = serde_json::from_value(serde_json::json!({
        "id": "s1", "name": "Login", "delay_ms": 0, "continue_on_error": false, "position": 0,
        "extractions": [
            {"variable_name": "a", "source": "BodyRegex", "expression": r#""id":(\d+)"#},
            {"variable_name": "b", "source": "BodyRegex", "expression": "(?<=id:)\\d+"},
            {"variable_name": "c", "source": "Header", "expression": "(?=x)"}
        ]
    }))
    .expect("step");
    let mut flow = Flow {
        id: "f1".into(),
        workspace_id: spanbay_model::WorkspaceId::new("ws_1").expect("id"),
        name: "Flow".into(),
        description: String::new(),
        steps: vec![step],
        updated_at_ms: 0,
        options: Default::default(),
    };
    let issues = validate_flow(&flow);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].field, "steps[0].extractions[1].expression");
    assert_eq!(
        issues[0].message,
        "flow step \"Login\", extraction 2 (b): regular expression not supported: look-behind (?<=…) — use a simpler pattern"
    );
    let error = flow_save_impl(&state, flow.clone()).unwrap_err();
    assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
    assert_eq!(error.message(), issues[0].message);

    flow.steps[0].extractions[1].expression = r"id:(\d+)".into();
    assert!(validate_flow(&flow).is_empty());
}

#[test]
fn malformed_step_conditions_are_rejected_on_flow_save_naming_the_step_and_field() {
    use spanbay_model::items::{Flow, FlowStep};
    let state = state_with_workspace();
    let step = |id: &str, condition: &str| -> FlowStep {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "Check", "delay_ms": 0, "continue_on_error": false, "position": 0,
            "condition_expression": condition
        }))
        .expect("step")
    };
    let mut flow = Flow {
        id: "f_cond".into(),
        workspace_id: spanbay_model::WorkspaceId::new("ws_1").expect("id"),
        name: "Flow".into(),
        description: String::new(),
        steps: vec![
            step("ok", "{{count}} > 10 and {{plan}} == 'pro'"),
            step("bad", "{{count}} = 10"),
        ],
        updated_at_ms: 0,
        options: Default::default(),
    };
    let issues = validate_flow(&flow);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].field, "steps[1].condition_expression");
    assert_eq!(
        issues[0].message,
        "flow step \"Check\" condition: use '==' to compare"
    );
    let error = flow_save_impl(&state, flow.clone()).unwrap_err();
    assert_eq!(error.message(), issues[0].message);
    match &error {
        AppError::Validation { keys, .. } => assert_eq!(
            keys.as_deref().map(Vec::as_slice),
            Some(["bad".to_owned(), "condition_expression".to_owned()].as_slice())
        ),
        other => panic!("{other:?}"),
    }

    flow.steps[1].condition_expression = "{{count}} == 10".into();
    assert!(flow_save_impl(&state, flow).is_ok());
}

#[test]
fn flow_issues_cover_every_rule_and_match_the_save_error() {
    use spanbay_model::items::{Flow, FlowStep};
    let state = state_with_workspace();
    let step = |id: &str, delay_ms: u64| -> FlowStep {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "s", "delay_ms": delay_ms, "continue_on_error": false, "position": 0
        }))
        .expect("step")
    };
    let flow = Flow {
        id: " ".into(),
        workspace_id: spanbay_model::WorkspaceId::new("ws_1").expect("id"),
        name: "".into(),
        description: String::new(),
        steps: vec![step("a", 0), step("", 0), step("a", 60_001)],
        updated_at_ms: 0,
        options: Default::default(),
    };
    let issues = validate_flow(&flow);
    let summary: Vec<_> = issues
        .iter()
        .map(|i| (i.field.as_str(), i.message.as_str()))
        .collect();
    assert_eq!(
        summary,
        [
            ("name", "flow name cannot be blank"),
            ("id", "flow id cannot be blank"),
            ("steps[1].id", "step id cannot be blank"),
            ("steps[2].id", "duplicate step id a in flow"),
            (
                "steps[2].delay_ms",
                "flow step a delay cannot exceed 60000 ms"
            ),
        ]
    );
    let error = flow_save_impl(&state, flow).unwrap_err();
    assert_eq!(error.message(), "flow name cannot be blank");
}

/// `fixtures/rule-conformance/mock-validation.json`: pins the validation issue fields against the
/// shared conformance fixture.
#[test]
fn mock_server_issues_match_the_shared_conformance_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/rule-conformance/mock-validation.json"
    ))
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut server = serde_json::to_value(mock_server("ws_1", 4010)).unwrap();
        for pair in case["patch"].as_array().unwrap() {
            let pointer = format!("/{}", pair[0].as_str().unwrap().replace('.', "/"));
            *server.pointer_mut(&pointer).unwrap() = pair[1].clone();
        }
        let server: MockServer = serde_json::from_value(server).unwrap();
        let fields: Vec<String> = validate_mock_server(&server)
            .into_iter()
            .map(|issue| issue.field)
            .collect();
        assert_eq!(json!(fields), case["fields"], "{}", case["name"]);
    }
}
