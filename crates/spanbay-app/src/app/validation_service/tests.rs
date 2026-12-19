//! Tests of the validation lists and their agreement with the save errors.

use spanbay_app_state::AppState;
use spanbay_model::items::{
    MockResponse, MockResponseMode, MockRoute, MockRouteType, MockRule, MockRuleOperator,
    MockRuleTarget, MockRulesOperator,
};
use spanbay_model::{MockServer, WorkspaceId};
use spanbay_store::workspace;

use super::*;
use crate::app::{flow_save, mock_server_save, workspace_create};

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
    workspace_create(&state, "ws_1".into(), "Workspace".into()).expect("workspace");
    state
}

#[test]
fn mock_server_issues_cover_every_rule_and_match_the_save_error() {
    let state = state_with_workspace();
    let mut server = mock_server("ws_1", 4010);
    assert!(mock_server_issues(&server).is_empty());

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
    let issues = mock_server_issues(&server);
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
    let error = mock_server_save(&state, server.clone()).unwrap_err();
    assert_eq!(error.message(), issues[0].message);
    server.id = "m1".into();
    let error = mock_server_save(&state, server).unwrap_err();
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
    let issues = mock_server_issues(&server);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].field, "routes[0].responses[0].rules[3].value");
    assert_eq!(
        issues[0].message,
        "mock route /users, response \"Not found\", rule 4: regular expression not supported: negative look-ahead (?!…) — use a simpler pattern"
    );
    let error = mock_server_save(&state, server.clone()).unwrap_err();
    assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
    assert_eq!(error.message(), issues[0].message);

    // A server stored before the check existed is refused at start, not served half-working.
    state
        .db()
        .write(|tx| workspace::save_mock_server(tx, &server))
        .expect("stored");
    let error =
        crate::app::mock_server_start(&state, "ws_1".into(), server.id.to_string()).unwrap_err();
    assert_eq!(error.message(), issues[0].message);

    server.routes[0].responses[0].rules[3].value = "^admin".into();
    assert!(mock_server_issues(&server).is_empty());
    mock_server_save(&state, server).expect("a valid regex saves");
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
    let error = flow_save(&state, flow.clone()).unwrap_err();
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
    let error = flow_save(&state, flow.clone()).unwrap_err();
    assert_eq!(error.message(), issues[0].message);
    match &error {
        AppError::Validation { keys, .. } => assert_eq!(
            keys.as_deref().map(Vec::as_slice),
            Some(["bad".to_owned(), "condition_expression".to_owned()].as_slice())
        ),
        other => panic!("{other:?}"),
    }

    flow.steps[1].condition_expression = "{{count}} == 10".into();
    assert!(flow_save(&state, flow).is_ok());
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
    let error = flow_save(&state, flow).unwrap_err();
    assert_eq!(error.message(), "flow name cannot be blank");

    // Dangling `depends_on`, dangling `target_step_ids`, and self-dependencies are rejected.
    let mut bad_dag = Flow {
        id: "f_dag_bad".into(),
        workspace_id: spanbay_model::WorkspaceId::new("ws_1").expect("id"),
        name: "DAG".into(),
        description: String::new(),
        steps: vec![step("s1", 0)],
        updated_at_ms: 0,
        options: Default::default(),
    };
    bad_dag.steps[0].depends_on = vec!["missing_dep".into(), "s1".into()];
    bad_dag.steps[0].branches = vec![spanbay_model::items::FlowBranch {
        id: "b1".into(),
        label: " route ".into(),
        expression: String::new(),
        target_step_ids: vec!["missing_target".into()],
    }];
    let dag_issues = validate_flow(&bad_dag);
    let dag_fields: Vec<_> = dag_issues.iter().map(|i| i.field.as_str()).collect();
    assert_eq!(
        dag_fields,
        [
            "steps[0].depends_on",
            "steps[0].branches[0].target_step_ids",
            "steps",
        ]
    );
}
