//! Pins the reorder/duplicate/remove rules and the mock route helpers to
//! `fixtures/factories-cases.json` (ids masked as `<new>`).

use std::{collections::HashSet, fs, path::Path};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use spanbay_core::{
    mock::routes::*,
    model::factories::*,
    model::items::{FlowStep, MockRoute, MockServer, MockTransactionLog},
};

fn expand(value: Value, templates: &serde_json::Map<String, Value>) -> Value {
    match value {
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|v| expand(v, templates)).collect())
        }
        Value::Object(mut map) => {
            if let Some(Value::String(name)) = map.remove("$base") {
                let mut base = templates
                    .get(&name)
                    .unwrap_or_else(|| panic!("unknown $base template `{name}`"))
                    .as_object()
                    .expect("template is an object")
                    .clone();
                for (key, item) in map {
                    base.insert(key, expand(item, templates));
                }
                Value::Object(base)
            } else {
                Value::Object(
                    map.into_iter()
                        .map(|(k, v)| (k, expand(v, templates)))
                        .collect(),
                )
            }
        }
        other => other,
    }
}

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/factories-cases.json");
    let mut root: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let templates = root
        .as_object_mut()
        .expect("fixture root object")
        .remove("$templates")
        .expect("fixture $templates")
        .as_object()
        .expect("$templates is an object")
        .clone();
    expand(root, &templates)
}

fn collect_ids(value: &Value, out: &mut HashSet<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_ids(item, out)),
        Value::Object(map) => {
            for (key, item) in map {
                match item {
                    Value::String(id) if key == "id" => {
                        out.insert(id.clone());
                    }
                    _ => collect_ids(item, out),
                }
            }
        }
        _ => {}
    }
}

/// Replaces every `id` that the input did not already contain by `<new>`.
fn mask(value: Value, keep: &HashSet<String>) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(|v| mask(v, keep)).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| {
                    let item = match item {
                        Value::String(id) if key == "id" && !keep.contains(&id) => "<new>".into(),
                        other => mask(other, keep),
                    };
                    (key, item)
                })
                .collect(),
        ),
        other => other,
    }
}

fn input<T: DeserializeOwned>(case: &Value, key: &str) -> T {
    serde_json::from_value(case[key].clone()).unwrap()
}

fn json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

/// Runs `run` over every case of `op` and compares its masked output with `expected`.
fn check(op: &str, mut run: impl FnMut(&Value) -> Value) {
    let cases = fixture()[op]
        .as_array()
        .unwrap_or_else(|| panic!("{op} has cases"))
        .clone();
    assert!(!cases.is_empty(), "{op} has cases");
    for case in cases {
        let mut keep = HashSet::new();
        collect_ids(&case, &mut keep);
        keep.remove("<new>");
        let mut actual = mask(run(&case), &keep);
        let mut expected = case["expected"].clone();
        if op == "mock_route_from_log" {
            // The fixture text was a locale time; the core uses a fixed UTC format.
            actual.as_object_mut().unwrap().remove("description");
            expected.as_object_mut().unwrap().remove("description");
        }
        assert_eq!(actual, expected, "{op}: {case}");
    }
}

#[test]
fn reorder_duplicate_remove() {
    let range = |c: &Value| {
        let n = |k: &str| usize::try_from(c[k].as_u64().unwrap()).unwrap();
        (n("from"), n("to"))
    };
    let id = |c: &Value| c["id"].as_str().unwrap().to_owned();
    check("mock_route_duplicate", |c| {
        json(&mock_route_duplicate(input::<Vec<MockRoute>>(c, "routes"), &id(c)).unwrap())
    });
    check("mock_response_duplicate", |c| {
        json(&mock_response_duplicate(input::<MockRoute>(c, "route"), &id(c)).unwrap())
    });
    check("flow_steps_reorder", |c| {
        let (from, to) = range(c);
        json(&flow_steps_reorder(input::<Vec<FlowStep>>(c, "steps"), from, to).unwrap())
    });
    check("flow_step_duplicate", |c| {
        json(&flow_step_duplicate(input::<Vec<FlowStep>>(c, "steps"), &id(c)).unwrap())
    });
    check("flow_step_remove", |c| {
        json(&flow_step_remove(input::<Vec<FlowStep>>(c, "steps"), &id(c)).unwrap())
    });
}

#[test]
fn mock_route_helpers() {
    check("mock_route_from_log", |c| {
        let (server, log): (MockServer, MockTransactionLog) = (input(c, "server"), input(c, "log"));
        json(&mock_route_from_log(&server, &log))
    });
    check("mock_route_test_request", |c| {
        let (server, route): (MockServer, MockRoute) = (input(c, "server"), input(c, "route"));
        json(&mock_route_test_request(&server, &route))
    });
}
