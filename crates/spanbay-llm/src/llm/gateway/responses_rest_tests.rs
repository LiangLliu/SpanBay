use serde_json::json;

use super::*;
use crate::llm::gateway::tests::{Fake, Harness, Reply, TOKEN};
use crate::llm::providers::KeyStrategy;

#[test]
fn responses_paths_route_to_their_call_and_reject_unsafe_ids() {
    let (get, post, delete) = (Method::GET, Method::POST, Method::DELETE);
    let by_id = |action, id: &str| {
        Some(ResponsesCall::ById {
            action,
            id: id.to_owned(),
        })
    };
    assert_eq!(
        route(&post, "/v1/responses/compact"),
        Some(ResponsesCall::Compact)
    );
    assert_eq!(
        route(&post, "/v1/responses/input_tokens"),
        Some(ResponsesCall::InputTokens)
    );
    assert_eq!(
        route(&get, "/v1/responses/resp_1"),
        by_id(ById::Retrieve, "resp_1")
    );
    assert_eq!(
        route(&delete, "/v1/responses/resp_1"),
        by_id(ById::Delete, "resp_1")
    );
    assert_eq!(
        route(&post, "/v1/responses/resp_1/cancel"),
        by_id(ById::Cancel, "resp_1")
    );
    assert_eq!(
        route(&get, "/v1/responses/resp_1/input_items"),
        by_id(ById::InputItems, "resp_1")
    );
    assert_eq!(
        route(&get, "/v1/responses"),
        Some(ResponsesCall::Unsupported(Unsupported::WebSocket))
    );
    assert_eq!(
        route(&post, "/v1/conversations/conv_1/items"),
        Some(ResponsesCall::Unsupported(Unsupported::Conversations))
    );
    // An id that would change the upstream path is no id.
    assert_eq!(route(&get, "/v1/responses/..%2Fx"), None);
    assert_eq!(route(&get, "/v1/responses/a.b"), None);
    assert_eq!(route(&post, "/v1/responses/resp_1"), None);
    assert_eq!(route(&get, "/v1/responses/resp_1/cancel"), None);
}

#[test]
fn only_a_stored_response_is_bound() {
    assert!(stored(&json!({"input": "hi"})));
    assert!(stored(&json!({"store": true})));
    assert!(!stored(&json!({"store": false})));
    assert!(stored(&json!({"store": false, "background": true})));
}

#[tokio::test(flavor = "multi_thread")]
async fn follow_ups_reach_the_key_that_stored_the_response() {
    let fake = Fake::start(|_, request| {
        if request.path.contains("/input_tokens") {
            return Reply::Json(
                200,
                json!({"object": "response.input_tokens", "input_tokens": 7}),
            );
        }
        Reply::Json(
            200,
            json!({
                "id": "resp_1", "object": "response", "status": "completed", "model": "m",
                "output": [], "usage": {"input_tokens": 1, "output_tokens": 1},
            }),
        )
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider(
        "p",
        fake.port,
        &[Protocol::OpenaiResponses],
        &["k1", "k2"],
        &["m"],
    );
    h.edit_provider("p", |provider| {
        provider.key_strategy = Some(KeyStrategy::RoundRobin);
    });
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let created = h
        .send(
            "POST",
            "/v1/responses",
            &auth,
            Some(&json!({"model": "p/m", "input": "hi"})),
        )
        .await;
    assert_eq!(created.status, 200, "{}", created.text());
    // Different conversations spread over both keys under round robin; a follow-up must not.
    for turn in 0..6 {
        let body = json!({"model": "p/m", "input": format!("turn {turn}"), "previous_response_id": "resp_1"});
        let answer = h.send("POST", "/v1/responses", &auth, Some(&body)).await;
        assert_eq!(answer.status, 200, "{}", answer.text());
    }
    let count = json!({"model": "p/m", "input": "more", "previous_response_id": "resp_1"});
    let counted = h
        .send("POST", "/v1/responses/input_tokens", &auth, Some(&count))
        .await;
    assert_eq!(counted.json()["input_tokens"], 7);
    let fetched = h.send("GET", "/v1/responses/resp_1", &auth, None).await;
    assert_eq!(fetched.status, 200, "{}", fetched.text());
    let items = h
        .send(
            "GET",
            "/v1/responses/resp_1/input_items?limit=2",
            &auth,
            None,
        )
        .await;
    assert_eq!(items.status, 200, "{}", items.text());

    let requests = fake.requests();
    assert_eq!(requests.len(), 10);
    let creator = requests[0].header("authorization").map(str::to_owned);
    assert!(
        requests
            .iter()
            .all(|request| request.header("authorization").map(str::to_owned) == creator),
        "a follow-up went to another key"
    );
    assert!(requests.iter().any(|request| request.method == "GET"
        && request.path.starts_with("/v1/responses/resp_1/input_items")
        && request.path.contains("limit=2")));

    // An id the gateway never stored is not guessed at.
    let unknown = h.send("GET", "/v1/responses/resp_other", &auth, None).await;
    assert_eq!(unknown.status, 404);
    let unsupported = h
        .send("POST", "/v1/conversations", &auth, Some(&json!({})))
        .await;
    assert_eq!(unsupported.status, 501);
    assert_eq!(fake.count(), 10);
}
