//! Pure entity defaults (`*_new`) and list reorder/duplicate/remove helpers.
//!
//! Single responsibility: build unsaved workspace entities and rearrange mock route, response and
//! flow step lists with dense `0..len` positions without needing a database connection.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;

use crate::items::{
    Flow, FlowStep, FlowStepKind, MockCallback, MockDataBucket, MockResponse, MockResponseMode,
    MockRoute, MockRouteType, MockRule, MockRuleOperator, MockRuleTarget, MockRulesOperator,
};
use crate::models::{Assertion, AssertionOp, AssertionTarget, Environment, HttpMethod, KeyValue};

/// Builds an assertion of `kind` with sensible defaults.
///
/// # Errors
/// [`AppError::Validation`] for an unknown assertion kind.
pub fn assertion_new(kind: &str) -> Result<Assertion, AppError> {
    Ok(match kind {
        "StatusEquals" => Assertion::StatusEquals { value: 200 },
        "StatusIn" => Assertion::StatusIn { values: vec![200] },
        "HeaderExists" => Assertion::HeaderExists {
            key: "content-type".to_owned(),
        },
        "HeaderEquals" => Assertion::HeaderEquals {
            key: "content-type".to_owned(),
            value: "application/json".to_owned(),
        },
        "JsonPathExists" => Assertion::JsonPathExists {
            path: "$.id".to_owned(),
        },
        "JsonPathEquals" => Assertion::JsonPathEquals {
            path: "$.id".to_owned(),
            value: Value::String(String::new()),
        },
        "BodyContains" => Assertion::BodyContains {
            value: String::new(),
        },
        "ResponseTimeLessThanMs" => Assertion::ResponseTimeLessThanMs { value: 1000 },
        "BodySizeLessThanBytes" => Assertion::BodySizeLessThanBytes { value: 1_000_000 },
        "Check" => Assertion::Check {
            target: AssertionTarget::Status,
            op: AssertionOp::LessThan,
            value: Value::from(400),
        },
        "JsonSchemaValid" => Assertion::JsonSchemaValid {
            schema: serde_json::json!({ "type": "object" }),
            path: None,
        },
        "AiReplyContains" => Assertion::AiReplyContains {
            value: String::new(),
        },
        "AiReplyMatches" => Assertion::AiReplyMatches {
            pattern: String::new(),
        },
        "AiJsonSchemaValid" => Assertion::AiJsonSchemaValid {
            schema: serde_json::json!({ "type": "object" }),
        },
        "AiTtftLessThanMs" => Assertion::AiTtftLessThanMs { value: 1000 },
        "AiTokensLessThan" => Assertion::AiTokensLessThan { value: 1000 },
        "AiNoError" => Assertion::AiNoError {},
        other => {
            return Err(AppError::validation(format!(
                "unknown assertion kind {other:?}"
            )));
        }
    })
}

/// Converts a list index into the `position` stored on an entity.
#[must_use]
pub fn to_position(index: usize) -> i64 {
    i64::try_from(index).unwrap_or(i64::MAX)
}

fn json_content_type() -> KeyValue {
    KeyValue {
        key: "Content-Type".to_owned(),
        value: "application/json".to_owned(),
        enabled: true,
        description: None,
    }
}

/// Picks the first name from the index-based sequence (`first`, then `<prefix> 2`, `<prefix> 3`,
/// ...) that no entity in `existing` uses, starting at `existing.len()` so the first entity of a
/// workspace gets `first` and later ones get their ordinal.
#[must_use]
pub fn unused_name(first: &str, prefix: &str, existing: &[String]) -> String {
    let taken: HashSet<&str> = existing.iter().map(String::as_str).collect();
    let mut index = existing.len();
    loop {
        let name = if index == 0 {
            first.to_owned()
        } else {
            format!("{prefix} {}", index + 1)
        };
        if !taken.contains(name.as_str()) {
            return name;
        }
        index += 1;
    }
}

/// Builds a default mock response at list `position` (the first one is the default).
#[must_use]
pub fn mock_response_new(position: usize) -> MockResponse {
    MockResponse {
        id: prefixed_uuid("resp"),
        label: if position == 0 {
            "200 OK".to_owned()
        } else {
            format!("Response {}", position + 1)
        },
        status_code: 200,
        headers: vec![json_content_type()],
        body: "{\n  \"ok\": true\n}".to_owned(),
        body_source: None,
        fault: None,
        latency_ms: 0,
        is_default: position == 0,
        rules_operator: MockRulesOperator::And,
        rules: Vec::new(),
        callback_ids: Vec::new(),
        position: to_position(position),
        stream: None,
    }
}

/// Builds a default mock route at list `position` for `kind`: an HTTP method name, `ANY`, or
/// `CRUD` (an `ANY` route of type `Crud`). The kind is case-insensitive; anything else is a
/// validation error. The route starts with one default response.
///
/// # Errors
/// [`AppError::Validation`] for an unknown route kind.
pub fn mock_route_new(kind: &str, position: usize) -> Result<MockRoute, AppError> {
    let kind = kind.trim().to_ascii_uppercase();
    if !matches!(kind.as_str(), "ANY" | "CRUD") && kind.parse::<HttpMethod>().is_err() {
        return Err(AppError::validation(format!(
            "unknown mock route kind {kind:?}"
        )));
    }
    let crud = kind == "CRUD";
    Ok(MockRoute {
        id: prefixed_uuid("route"),
        method: if crud { "ANY".to_owned() } else { kind },
        path: if crud {
            format!("/crud-{}", position + 1)
        } else {
            format!("/route-{}", position + 1)
        },
        enabled: true,
        description: String::new(),
        route_type: if crud {
            MockRouteType::Crud
        } else {
            MockRouteType::Http
        },
        data_bucket_id: String::new(),
        crud_id_key: "id".to_owned(),
        response_mode: MockResponseMode::FirstMatch,
        responses: vec![mock_response_new(0)],
        position: to_position(position),
    })
}

/// Builds an empty JSON-array data bucket called `name`.
#[must_use]
pub fn mock_bucket_new(name: &str) -> MockDataBucket {
    MockDataBucket {
        id: prefixed_uuid("bucket"),
        name: name.to_owned(),
        documentation: String::new(),
        value_json: "[]".to_owned(),
    }
}

/// Builds a default outbound webhook callback at list `position`.
#[must_use]
pub fn mock_callback_new(position: usize) -> MockCallback {
    MockCallback {
        id: prefixed_uuid("callback"),
        name: format!("Callback {}", position + 1),
        documentation: String::new(),
        method: HttpMethod::Post,
        url: "https://example.com/webhook".to_owned(),
        delay_ms: 0,
        headers: vec![json_content_type()],
        body: "{\n  \"event\": \"delivered\"\n}".to_owned(),
    }
}

/// Builds a default response rule (query param `page` equals empty) at list `position`.
#[must_use]
pub fn mock_rule_new(position: usize) -> MockRule {
    MockRule {
        id: prefixed_uuid("rule"),
        target: MockRuleTarget::Query,
        modifier: "page".to_owned(),
        operator: MockRuleOperator::Equals,
        value: String::new(),
        invert: false,
        position: to_position(position),
    }
}

/// Builds an unsaved empty step appended after `flow`'s last step.
#[must_use]
pub fn flow_step_new(flow: &Flow) -> FlowStep {
    let index = flow.steps.len();
    FlowStep {
        id: prefixed_uuid("step"),
        name: format!("Step {}", index + 1),
        request_id: String::new(),
        delay_ms: 0,
        extractions: Vec::new(),
        assertions: Vec::new(),
        ignore_request_assertions: false,
        continue_on_error: false,
        position: to_position(index),
        method_override: None,
        url_override: None,
        headers_override: Vec::new(),
        query_override: Vec::new(),
        body_override: None,
        body_override_kind: None,
        condition_expression: String::new(),
        retries: 0,
        retry_wait_ms: 0,
        retry_on: Vec::new(),
        timeout_ms: None,
        step_kind: FlowStepKind::Request,
        depends_on: Vec::new(),
        branches: Vec::new(),
        lane: None,
    }
}

/// Builds a blank, unsaved environment for `workspace_id`.
///
/// # Errors
/// [`AppError::Validation`] when `workspace_id` is blank.
pub fn environment_new(workspace_id: &str) -> Result<Environment, AppError> {
    Environment::new(prefixed_uuid("env"), workspace_id, "Untitled Environment")
        .map_err(AppError::from)
}

fn reindex<T>(items: &mut [T], set: impl Fn(&mut T, i64)) {
    for (index, item) in items.iter_mut().enumerate() {
        set(item, to_position(index));
    }
}

fn reindex_routes(routes: &mut [MockRoute]) {
    reindex(routes, |route, position| route.position = position);
}

fn reindex_responses(responses: &mut [MockResponse]) {
    reindex(responses, |response, position| response.position = position);
}

fn reindex_steps(steps: &mut [FlowStep]) {
    reindex(steps, |step, position| step.position = position);
}

fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize, what: &str) -> Result<(), AppError> {
    let len = items.len();
    if from >= len || to >= len {
        return Err(AppError::validation(format!(
            "cannot move {what} {from} to {to}: the list has {len} entries"
        )));
    }
    let item = items.remove(from);
    items.insert(to, item);
    Ok(())
}

fn fresh_response_ids(response: &mut MockResponse) {
    response.id = prefixed_uuid("resp");
    for rule in &mut response.rules {
        rule.id = prefixed_uuid("rule");
    }
}

/// Appends a copy of route `id`: fresh ids for the route, its responses and rules, path
/// suffixed `-copy`. The copy is the last entry of the returned list.
///
/// # Errors
/// [`AppError::NotFound`] when no route has `id`.
pub fn mock_route_duplicate(
    mut routes: Vec<MockRoute>,
    id: &str,
) -> Result<Vec<MockRoute>, AppError> {
    let mut copy = routes
        .iter()
        .find(|route| route.id == id)
        .cloned()
        .ok_or_else(|| AppError::not_found(format!("mock route {id} not found")))?;
    copy.id = prefixed_uuid("route");
    copy.path = format!("{}-copy", copy.path);
    copy.responses.iter_mut().for_each(fresh_response_ids);
    reindex_responses(&mut copy.responses);
    routes.push(copy);
    reindex_routes(&mut routes);
    Ok(routes)
}

/// Appends a copy of response `id` to `route`: fresh ids, label suffixed ` copy`, never the
/// default. The copy is the last response of the returned route.
///
/// # Errors
/// [`AppError::NotFound`] when no response has `id`.
pub fn mock_response_duplicate(mut route: MockRoute, id: &str) -> Result<MockRoute, AppError> {
    let mut copy = route
        .responses
        .iter()
        .find(|response| response.id == id)
        .cloned()
        .ok_or_else(|| AppError::not_found(format!("mock response {id} not found")))?;
    fresh_response_ids(&mut copy);
    copy.label = format!("{} copy", copy.label);
    copy.is_default = false;
    route.responses.push(copy);
    reindex_responses(&mut route.responses);
    Ok(route)
}

/// Moves a flow step from index `from` to `to`; out-of-range indexes are a validation error.
///
/// # Errors
/// [`AppError::Validation`] when `from` or `to` is out of bounds.
pub fn flow_steps_reorder(
    mut steps: Vec<FlowStep>,
    from: usize,
    to: usize,
) -> Result<Vec<FlowStep>, AppError> {
    move_item(&mut steps, from, to, "step")?;
    reindex_steps(&mut steps);
    Ok(steps)
}

/// Inserts a copy of step `id` right after it: fresh id, name suffixed ` copy`.
///
/// # Errors
/// [`AppError::NotFound`] when no step has `id`.
pub fn flow_step_duplicate(mut steps: Vec<FlowStep>, id: &str) -> Result<Vec<FlowStep>, AppError> {
    let index = step_index(&steps, id)?;
    let mut copy = steps[index].clone();
    copy.id = prefixed_uuid("step");
    copy.name = format!("{} copy", copy.name);
    steps.insert(index + 1, copy);
    reindex_steps(&mut steps);
    Ok(steps)
}

/// Removes step `id`; cleans dangling DAG references and renumbers remaining steps.
///
/// # Errors
/// [`AppError::NotFound`] when no step has `id`.
pub fn flow_step_remove(mut steps: Vec<FlowStep>, id: &str) -> Result<Vec<FlowStep>, AppError> {
    let index = step_index(&steps, id)?;
    steps.remove(index);
    for step in &mut steps {
        step.depends_on.retain(|dep| dep != id);
        for branch in &mut step.branches {
            branch.target_step_ids.retain(|t| t != id);
        }
    }
    reindex_steps(&mut steps);
    Ok(steps)
}

fn step_index(steps: &[FlowStep], id: &str) -> Result<usize, AppError> {
    steps
        .iter()
        .position(|step| step.id == id)
        .ok_or_else(|| AppError::not_found(format!("flow step {id} not found")))
}

/// Returns an unsaved copy of `flow`: fresh flow and step ids with DAG references and pinned
/// positions remapped, name suffixed ` copy`.
#[must_use]
pub fn flow_duplicate(mut flow: Flow) -> Flow {
    flow.id = prefixed_uuid("flow");
    flow.name = format!("{} copy", flow.name);
    flow.updated_at_ms = 0;
    let mut id_map = HashMap::with_capacity(flow.steps.len());
    for step in &mut flow.steps {
        let old = step.id.clone();
        let fresh = prefixed_uuid("step");
        step.id = fresh.clone();
        id_map.insert(old, fresh);
    }
    for step in &mut flow.steps {
        for dep in &mut step.depends_on {
            if let Some(mapped) = id_map.get(dep) {
                *dep = mapped.clone();
            }
        }
        for branch in &mut step.branches {
            branch.id = prefixed_uuid("br");
            for target in &mut branch.target_step_ids {
                if let Some(mapped) = id_map.get(target) {
                    *target = mapped.clone();
                }
            }
        }
    }
    flow.options.pinned_positions = flow
        .options
        .pinned_positions
        .into_iter()
        .map(|(k, v)| (id_map.get(&k).cloned().unwrap_or(k), v))
        .collect();
    reindex_steps(&mut flow.steps);
    flow
}
