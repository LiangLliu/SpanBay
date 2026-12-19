//! End-to-end tests of Anthropic's REST surface through a real listener: `models.retrieve`,
//! message batches and files bound to the key that made them, file pinning of `/v1/messages`,
//! header forwarding of token counts, citation stripping and the endpoints refused by name.

use serde_json::json;

use super::{Canned, Fake, Harness, Reply, Step, TOKEN, canned_json};
use crate::llm::wire::Protocol;

const MSG: Protocol = Protocol::AnthropicMessages;
const VERSION: (&str, &str) = ("anthropic-version", "2023-06-01");

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

#[tokio::test(flavor = "multi_thread")]
async fn models_retrieve_answers_known_models_and_404s_the_rest() {
    let msg = Fake::always(Reply::Json(200, json!({}))).await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["ka"], &["claude-x"]);
    let bearer = bearer();
    let auth = [("authorization", bearer.as_str()), VERSION];
    let r = h.send("GET", "/v1/models/a%2Fclaude-x", &auth, None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["type"], "model");
    // A direct id of a configured provider routes, so it exists; an unknown provider does not.
    let r = h
        .send("GET", "/v1/models/nobody%2Fclaude-x", &auth, None)
        .await;
    assert_eq!(r.status, 404);
    assert_eq!(r.json()["error"]["type"], "not_found_error");
    assert_eq!(msg.count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_is_created_on_the_target_model_and_followed_up_through_the_same_key() {
    let msg = Fake::start(|_, req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/messages/batches") => Reply::Json(
            200,
            json!({"id": "msgbatch_1", "type": "message_batch", "processing_status": "in_progress"}),
        ),
        ("GET", "/v1/messages/batches/msgbatch_1") => Reply::Json(
            200,
            json!({"id": "msgbatch_1", "type": "message_batch", "processing_status": "ended"}),
        ),
        ("GET", "/v1/messages/batches/msgbatch_1/results") => Reply::Text(
            200,
            "application/x-jsonl",
            "{\"custom_id\":\"a\"}\n{\"custom_id\":\"b\"}\n".to_owned(),
        ),
        ("DELETE", "/v1/messages/batches/msgbatch_1") => Reply::Json(
            200,
            json!({"id": "msgbatch_1", "type": "message_batch_deleted"}),
        ),
        _ => Reply::Json(404, json!({"type": "error", "error": {"type": "not_found_error", "message": "no"}})),
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["k1", "k2"], &["claude-x"]);
    let bearer = bearer();
    let auth = [
        ("authorization", bearer.as_str()),
        VERSION,
        ("anthropic-beta", "client-beta"),
    ];
    let create = json!({"requests": [
        {"custom_id": "a", "params": {"model": "a/claude-x", "max_tokens": 8, "messages": [{"role": "user", "content": "hi"}]}},
        {"custom_id": "b", "params": {"model": "a/claude-x", "max_tokens": 8, "messages": [{"role": "user", "content": "yo"}]}},
    ]});
    let r = h
        .send("POST", "/v1/messages/batches", &auth, Some(&create))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let created = &msg.requests()[0];
    // Every request names the upstream model; the client's beta reaches the upstream.
    assert_eq!(created.body["requests"][0]["params"]["model"], "claude-x");
    assert_eq!(created.body["requests"][1]["params"]["model"], "claude-x");
    assert!(
        created
            .header("anthropic-beta")
            .is_some_and(|beta| beta.contains("client-beta")),
        "{:?}",
        created.headers
    );
    let made_with = created.header("x-api-key").map(str::to_owned);
    for _ in 0..3 {
        let r = h
            .send("GET", "/v1/messages/batches/msgbatch_1", &auth, None)
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(r.json()["processing_status"], "ended");
    }
    let r = h
        .send(
            "GET",
            "/v1/messages/batches/msgbatch_1/results",
            &auth,
            None,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.headers["content-type"], "application/x-jsonl");
    assert_eq!(r.text().lines().count(), 2);
    let r = h
        .send("DELETE", "/v1/messages/batches/msgbatch_1", &auth, None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    for follow_up in &msg.requests()[1..] {
        assert_eq!(
            follow_up.header("x-api-key").map(str::to_owned),
            made_with,
            "{}",
            follow_up.path
        );
    }
    // Deleted, so forgotten; an id the gateway never made is unknown without asking anyone.
    let before = msg.count();
    for id in ["msgbatch_1", "msgbatch_never"] {
        let r = h
            .send("GET", &format!("/v1/messages/batches/{id}"), &auth, None)
            .await;
        assert_eq!(r.status, 404, "{id}");
        assert_eq!(r.json()["error"]["type"], "not_found_error");
    }
    assert_eq!(msg.count(), before);
    // A batch over two models cannot be one upstream call.
    let mixed = json!({"requests": [
        {"custom_id": "a", "params": {"model": "a/claude-x", "max_tokens": 8, "messages": []}},
        {"custom_id": "b", "params": {"model": "a/other", "max_tokens": 8, "messages": []}},
    ]});
    let r = h
        .send("POST", "/v1/messages/batches", &auth, Some(&mixed))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(r.json()["error"]["type"], "invalid_request_error");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_uploaded_file_pins_later_messages_to_the_key_that_holds_it() {
    let msg = Fake::start(|_, req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/files") => Reply::Json(
            200,
            json!({"id": "file_1", "type": "file", "filename": "a.txt", "size_bytes": 3}),
        ),
        ("GET", "/v1/files/file_1/content") => Reply::Text(200, "text/plain", "abc".to_owned()),
        ("POST", "/v1/messages") => {
            Reply::Json(200, canned_json(MSG, "claude-x", &Canned::text(&["read"])))
        }
        _ => Reply::Json(
            404,
            json!({"type": "error", "error": {"type": "not_found_error", "message": "no"}}),
        ),
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["k1", "k2", "k3"], &["claude-x"]);
    let bearer = bearer();
    let boundary = "XyZ";
    let multipart = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
         Content-Type: text/plain\r\n\r\nabc\r\n--{boundary}--\r\n"
    );
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let upload_headers = [
        ("authorization", bearer.as_str()),
        VERSION,
        ("anthropic-beta", "files-api-2025-04-14"),
        ("content-type", content_type.as_str()),
    ];
    let r = h
        .send_raw(
            "POST",
            "/v1/files",
            &upload_headers,
            Some(multipart.clone().into_bytes()),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let uploaded = &msg.requests()[0];
    assert_eq!(uploaded.raw, multipart.as_bytes());
    assert_eq!(uploaded.header("content-type"), Some(content_type.as_str()));
    assert!(
        uploaded
            .header("anthropic-beta")
            .is_some_and(|beta| beta.contains("files-api-2025-04-14"))
    );
    let made_with = uploaded.header("x-api-key").map(str::to_owned);
    let auth = [("authorization", bearer.as_str()), VERSION];
    let r = h.send("GET", "/v1/files/file_1/content", &auth, None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.text(), "abc");
    let ask = json!({"model": "a/claude-x", "max_tokens": 8, "messages": [{"role": "user", "content": [
        {"type": "document", "source": {"type": "file", "file_id": "file_1"}},
        {"type": "text", "text": "summarise"},
    ]}]});
    for _ in 0..3 {
        let r = h.send("POST", "/v1/messages", &auth, Some(&ask)).await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
    for request in &msg.requests()[1..] {
        assert_eq!(
            request.header("x-api-key").map(str::to_owned),
            made_with,
            "{}",
            request.path
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_unserved_anthropic_endpoints_are_refused_by_name() {
    let msg = Fake::always(Reply::Json(200, json!({}))).await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["ka"], &["claude-x"]);
    let bearer = bearer();
    let auth = [("authorization", bearer.as_str()), VERSION];
    for (method, path) in [
        ("GET", "/v1/messages/batches"),
        ("GET", "/v1/files"),
        ("POST", "/v1/agents"),
        ("GET", "/v1/skills"),
    ] {
        let r = h.send(method, path, &auth, None).await;
        assert_eq!(r.status, 501, "{path}");
        assert_eq!(r.headers["x-should-retry"], "false", "{path}");
        assert_eq!(r.json()["type"], "error", "{path}");
        assert_eq!(r.json()["error"]["type"], "api_error", "{path}");
    }
    // Without an Anthropic SDK's version header an unknown path stays a plain 404.
    let plain = [("authorization", bearer.as_str())];
    assert_eq!(h.send("POST", "/v1/agents", &plain, None).await.status, 404);
    assert_eq!(msg.count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn token_counts_carry_the_client_beta_and_version_upstream() {
    let msg = Fake::always(Reply::Json(200, json!({"input_tokens": 12}))).await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["ka"], &["claude-x"]);
    let bearer = bearer();
    let auth = [
        ("authorization", bearer.as_str()),
        ("anthropic-version", "2099-01-01"),
        ("anthropic-beta", "token-counting-beta"),
    ];
    let body = json!({"model": "a/claude-x", "messages": [{"role": "user", "content": "hi"}]});
    let r = h
        .send("POST", "/v1/messages/count_tokens", &auth, Some(&body))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["input_tokens"], 12);
    let counted = &msg.requests()[0];
    assert_eq!(counted.header("anthropic-version"), Some("2099-01-01"));
    assert!(
        counted
            .header("anthropic-beta")
            .is_some_and(|beta| beta.contains("token-counting-beta"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn citations_the_gateway_rendered_are_stripped_before_an_anthropic_upstream() {
    let msg = Fake::always(Reply::Json(
        200,
        canned_json(MSG, "claude-x", &Canned::text(&["ok"])),
    ))
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["ka"], &["claude-x"]);
    let bearer = bearer();
    let auth = [("authorization", bearer.as_str()), VERSION];
    let body = json!({"model": "a/claude-x", "max_tokens": 8, "messages": [
        {"role": "user", "content": "where?"},
        {"role": "assistant", "content": [{"type": "text", "text": "Paris", "citations": [
            {"type": "web_search_result_location", "url": "https://a.test", "title": "A",
             "cited_text": "", "encrypted_index": ""},
            {"type": "web_search_result_location", "url": "https://b.test", "title": "B",
             "cited_text": "x", "encrypted_index": "Eo8BCioIAhgB"},
        ]}]},
        {"role": "user", "content": "thanks"},
    ]});
    let r = h.send("POST", "/v1/messages", &auth, Some(&body)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let citations = &msg.requests()[0].body["messages"][1]["content"][0]["citations"];
    assert_eq!(
        citations,
        &json!([{"type": "web_search_result_location", "url": "https://b.test", "title": "B",
                 "cited_text": "x", "encrypted_index": "Eo8BCioIAhgB"}])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_returns_502_when_upstream_body_cuts_off() {
    let msg = Fake::always(Reply::Sse(vec![Step::Die])).await;
    let h = Harness::start(|_| {});
    h.add_provider("a", msg.port, &[MSG], &["ka"], &["claude-x"]);
    let bearer = bearer();
    let boundary = "XyZ";
    let multipart = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
         Content-Type: text/plain\r\n\r\nabc\r\n--{boundary}--\r\n"
    );
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let headers = [
        ("authorization", bearer.as_str()),
        VERSION,
        ("content-type", content_type.as_str()),
    ];
    let r = h
        .send_raw("POST", "/v1/files", &headers, Some(multipart.into_bytes()))
        .await;
    assert_eq!(r.status, 502, "{}", r.text());
    assert_eq!(r.json()["error"]["type"], "api_error");
}
