use spanbay_desktop::core::model::{HttpMethod, Request, RequestBody};

#[test]
fn switching_to_graphql_and_back_restores_a_body_graphql_cannot_carry() {
    let mut req = Request::new("r", "ws", "R", "https://example.test").unwrap();
    req.method = HttpMethod::Put;
    let form = RequestBody::Binary {
        file_path: "/tmp/keep.bin".to_owned(),
        content_type: None,
    };
    req.body = form.clone();
    let mut stash = None;
    assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
    assert!(matches!(req.body, RequestBody::Graphql { .. }));
    assert_eq!(req.method, HttpMethod::Post);
    if let RequestBody::Graphql { query, .. } = &mut req.body {
        *query = "{ edited }".to_owned();
    }
    assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
    assert_eq!(req.body, form);
    assert_eq!(req.method, HttpMethod::Put);
    // The query edited as GraphQL comes back on the next switch.
    assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
    assert!(matches!(&req.body, RequestBody::Graphql { query, .. } if query == "{ edited }"));
    assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
    assert_eq!(req.body, form);
}

#[test]
fn only_an_exact_graphql_shaped_body_converts_without_a_stash() {
    let mut req = Request::new("r", "ws", "R", "https://example.test").unwrap();
    req.method = HttpMethod::Post;
    let extra = RequestBody::Json {
        content: r#"{"query": "{ a }", "extensions": {"persisted": true}}"#.to_owned(),
    };
    req.body = extra.clone();
    let mut stash = None;
    assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
    assert!(
        stash.is_some(),
        "a field GraphQL cannot carry stays in the stash"
    );
    assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
    assert_eq!(req.body, extra);

    req.body = RequestBody::Json {
        content: r#"{"query": "{ a }", "operationName": "A"}"#.to_owned(),
    };
    stash = None;
    assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
    assert!(stash.is_none());
    assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
    let RequestBody::Json { content } = &req.body else {
        panic!("expected a JSON body");
    };
    assert!(content.contains("\"operationName\": \"A\""), "{content}");
}

#[test]
fn a_graphql_shaped_json_body_converts_both_ways_without_a_stash() {
    let mut req = Request::new("r", "ws", "R", "https://example.test").unwrap();
    req.method = HttpMethod::Post;
    req.body = super::json_body_from_graphql("{ a }", None, None);
    let mut stash = None;
    assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
    assert!(stash.is_none());
    if let RequestBody::Graphql { query, .. } = &mut req.body {
        *query = "{ b }".to_owned();
    }
    assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
    let RequestBody::Json { content } = &req.body else {
        panic!("expected a JSON body");
    };
    assert!(
        content.contains("{ b }"),
        "edits made as GraphQL carry back"
    );
}

#[test]
fn http_graphql_round_trip_keeps_query_and_variables() {
    let json = super::json_body_from_graphql("query Q { a }", Some(r#"{"id": 1}"#), None);
    let RequestBody::Graphql {
        query,
        variables_json,
        ..
    } = super::graphql_body_from(&json)
    else {
        panic!("expected a GraphQL body");
    };
    assert_eq!(query, "query Q { a }");
    let vars: serde_json::Value =
        serde_json::from_str(&variables_json.unwrap_or_default()).unwrap();
    assert_eq!(vars, serde_json::json!({ "id": 1 }));
}

#[test]
fn invalid_variables_survive_as_text_and_plain_bodies_get_a_template() {
    let RequestBody::Json { content } = super::json_body_from_graphql("{ a }", Some("{oops"), None)
    else {
        panic!("expected a JSON body");
    };
    assert!(content.contains("\"{oops\""));
    let RequestBody::Graphql { query, .. } = super::graphql_body_from(&RequestBody::None) else {
        panic!("expected a GraphQL body");
    };
    assert!(query.starts_with("query"));
}

#[test]
fn sidebar_search_handles_unicode_lowercase_expansion() {
    let request =
        spanbay_desktop::core::model::Request::new("r", "ws", "İ", "https://example.test").unwrap();
    assert!(super::matches_sidebar_request(
        &(&request).into(),
        &"İ".to_lowercase(),
        false
    ));
}
