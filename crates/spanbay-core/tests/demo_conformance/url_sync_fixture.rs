//! Pins the request model helpers: `fixtures/url-sync-cases.json` (shared with the TypeScript
//! copy of the URL sync) for the pure functions, and in-memory app tests for drafts and
//! effective auth.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers

use serde_json::{Value, json};
use spanbay_core::{
    app::{
        AppState, collection_save_impl, folder_save_impl, request_model_service as model,
        request_save_impl, workspace_create_impl,
    },
    error::AppError,
    model::{
        Request,
        models::{AuthConfig, KeyValue},
    },
};

fn cases(section: &str) -> Vec<Value> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/url-sync-cases.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    fixture[section].as_array().unwrap().clone()
}

fn rows(value: &Value) -> Vec<KeyValue> {
    serde_json::from_value(value.clone()).unwrap()
}

fn text(case: &Value, key: &str) -> String {
    case[key].as_str().unwrap().to_owned()
}

#[test]
fn url_with_query_params_matches_the_fixture() {
    for case in cases("url_with_query_params") {
        let actual = model::url_with_query_params(&text(&case, "url"), &rows(&case["params"]));
        assert_eq!(json!(actual), case["expected"], "{}", case["name"]);
    }
}

#[test]
fn query_params_from_url_matches_the_fixture() {
    for case in cases("query_params_from_url") {
        let actual = model::query_params_from_url(&text(&case, "url"));
        assert_eq!(json!(actual), case["expected"], "{}", case["name"]);
    }
}

#[test]
fn path_variable_names_match_the_fixture() {
    for case in cases("path_variable_names") {
        let actual = model::path_variable_names(&text(&case, "url"));
        assert_eq!(json!(actual), case["expected"], "{}", case["name"]);
    }
}

#[test]
fn merge_path_variables_matches_the_fixture() {
    for case in cases("merge_path_variables") {
        let actual = model::merge_path_variables(&text(&case, "url"), &rows(&case["existing"]));
        assert_eq!(json!(actual), case["expected"], "{}", case["name"]);
    }
}

#[test]
fn sync_request_url_matches_the_fixture() {
    for case in cases("sync_request_url") {
        let input: model::UrlSyncInput = serde_json::from_value(case["input"].clone()).unwrap();
        assert_eq!(
            json!(model::sync_request_url(input)),
            case["expected"],
            "{}",
            case["name"]
        );
    }
}

/// Whatever the rows hold survives a trip through the URL text.
#[test]
fn rows_round_trip_through_the_url() {
    for case in cases("url_with_query_params") {
        let params = rows(&case["params"]);
        let url = model::url_with_query_params(&text(&case, "url"), &params);
        let expected: Vec<KeyValue> = params
            .into_iter()
            .filter(|row| row.enabled && !row.key.trim().is_empty())
            .collect();
        assert_eq!(
            model::query_params_from_url(&url),
            expected,
            "{}",
            case["name"]
        );
    }
}

/// Replaces a generated `req_<uuid>` id with `<new>` so a fresh id can be compared.
fn mask_new_id(mut request: Value) -> Value {
    let generated = request["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("req_") && id.len() == "req_".len() + 36);
    if generated {
        request["id"] = json!("<new>");
    }
    request
}

#[test]
fn draft_normalize_matches_the_fixture() {
    for case in cases("draft_normalize") {
        let request: Request = serde_json::from_value(case["request"].clone()).unwrap();
        let normalized = model::draft_normalize(request, &text(&case, "workspace_id")).unwrap();
        assert_eq!(
            mask_new_id(json!(normalized)),
            case["expected"],
            "{}",
            case["name"]
        );
    }
}

#[test]
fn normalize_assigns_workspace_id_and_name() {
    let mut request = Request::new("req_1", "old", "Name", "{{baseUrl}}/path").unwrap();
    request.name = "  ".to_owned();
    let normalized = model::draft_normalize(request, "new").unwrap();
    assert_eq!(normalized.workspace_id.as_str(), "new");
    assert_eq!(normalized.name, "Untitled Request");
    assert!(matches!(
        model::draft_normalize(normalized, ""),
        Err(AppError::Validation { .. })
    ));
}

fn save<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn bearer(token: &str) -> AuthConfig {
    AuthConfig::Bearer {
        token_ref: token.to_owned(),
    }
}

fn effective(state: &AppState, input: Value) -> Result<model::EffectiveAuth, AppError> {
    model::request_effective_auth(state, save(input))
}

#[test]
fn effective_auth_walks_folders_then_collection() {
    let state = AppState::open_in_memory().unwrap();
    workspace_create_impl(&state, "ws".into(), "WS".into()).unwrap();
    collection_save_impl(
        &state,
        save(json!({
            "id": "col", "workspace_id": "ws", "name": "API", "auth": bearer("{{col}}"),
        })),
    )
    .unwrap();
    collection_save_impl(
        &state,
        save(json!({
            "id": "col_inherit", "workspace_id": "ws", "name": "Plain",
        })),
    )
    .unwrap();
    let folder = |id: &str, parent: Option<&str>, auth: AuthConfig| {
        folder_save_impl(&state, save(json!({
            "id": id, "collection_id": "col", "parent_folder_id": parent, "name": id, "auth": auth,
        }))).unwrap();
    };
    folder("root", None, bearer("literal-secret"));
    folder("mid", Some("root"), AuthConfig::Inherit);
    folder("leaf", Some("mid"), AuthConfig::Inherit);
    folder("plain", None, AuthConfig::Inherit);

    let ctx = |collection: Option<&str>, folder: Option<&str>, auth: Value| json!({ "workspace_id": "ws", "collection_id": collection, "folder_id": folder, "auth": auth });

    let from_folder = effective(&state, ctx(Some("col"), Some("leaf"), json!("Inherit"))).unwrap();
    assert_eq!(from_folder.config, bearer("literal-secret"));
    assert_eq!(
        from_folder.source,
        model::AuthSource::Folder {
            id: "root".into(),
            name: "root".into()
        }
    );
    let preview = from_folder.preview.unwrap();
    assert_eq!(
        (preview.name.as_str(), preview.value.as_str()),
        ("Authorization", "Bearer ••••••")
    );

    // The collection is found through the folder when the draft names only the folder.
    let via_folder = effective(&state, ctx(None, Some("plain"), Value::Null)).unwrap();
    assert_eq!(
        via_folder.source,
        model::AuthSource::Collection {
            id: "col".into(),
            name: "API".into()
        }
    );
    assert_eq!(via_folder.preview.unwrap().value, "Bearer {{col}}");

    let own = effective(
        &state,
        ctx(
            Some("col"),
            Some("leaf"),
            json!({"ApiKey": {"key": "", "value_ref": "", "location": "Query"}}),
        ),
    )
    .unwrap();
    assert_eq!(own.source, model::AuthSource::Request);
    let preview = own.preview.unwrap();
    assert_eq!(
        (
            preview.location,
            preview.name.as_str(),
            preview.value.as_str()
        ),
        (model::AuthPreviewLocation::Query, "api_key", "{{apiKey}}")
    );

    let inherit_collection =
        effective(&state, ctx(Some("col_inherit"), None, Value::Null)).unwrap();
    assert_eq!(inherit_collection.config, AuthConfig::None);
    assert_eq!(
        inherit_collection.source,
        model::AuthSource::Collection {
            id: "col_inherit".into(),
            name: "Plain".into()
        }
    );
    assert!(inherit_collection.preview.is_none());

    let orphan = effective(&state, ctx(None, None, Value::Null)).unwrap();
    assert_eq!(
        (orphan.config, orphan.source),
        (AuthConfig::None, model::AuthSource::None)
    );
    let missing = effective(&state, ctx(Some("gone"), Some("gone"), Value::Null)).unwrap();
    assert_eq!(missing.source, model::AuthSource::None);
}

#[test]
fn effective_auth_of_a_saved_request_uses_the_stored_request() {
    let state = AppState::open_in_memory().unwrap();
    workspace_create_impl(&state, "ws".into(), "WS".into()).unwrap();
    collection_save_impl(
        &state,
        save(json!({
            "id": "col", "workspace_id": "ws", "name": "API", "auth": bearer("{{col}}"),
        })),
    )
    .unwrap();
    let draft = Request::new("req_1", "ws", "Get", "{{baseUrl}}/path")
        .unwrap()
        .with_collection("col")
        .unwrap();
    let saved = request_save_impl(&state, save(serde_json::to_value(&draft).unwrap())).unwrap();

    // Draft fields are ignored when a request id is given.
    let resolved = effective(
        &state,
        json!({
            "workspace_id": "ws", "request_id": saved.id.as_str(), "auth": bearer("ignored"),
        }),
    )
    .unwrap();
    assert_eq!(
        resolved.source,
        model::AuthSource::Collection {
            id: "col".into(),
            name: "API".into()
        }
    );

    for (workspace, request) in [("ws", "nope"), ("other", saved.id.as_str())] {
        assert!(matches!(
            effective(
                &state,
                json!({ "workspace_id": workspace, "request_id": request })
            ),
            Err(AppError::NotFound { .. })
        ));
    }
}
