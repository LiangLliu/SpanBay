//! End-to-end tests of Gemini's REST surface through a real listener: `models.get`, resources
//! bound to the key that made them, cached-content pinning, token counts and the endpoints the
//! gateway refuses by name.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::tests::{Canned, Fake, Harness, Reply, Step, TOKEN, canned_json, frame};
use super::tests_pipeline::request_of;
use crate::llm::wire::Protocol;

const GEM: Protocol = Protocol::Gemini;
const CHAT: Protocol = Protocol::OpenaiChat;

#[tokio::test(flavor = "multi_thread")]
async fn models_get_answers_known_models_and_404s_the_rest() {
    let gem = Fake::always(Reply::Json(200, json!({}))).await;
    let h = Harness::start(|_| {});
    h.add_provider("g", gem.port, &[GEM], &["kg"], &["gem"]);
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let r = h.send("GET", "/v1beta/models/g%2Fgem", &auth, None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["name"], "models/g/gem");
    let r = h
        .send("GET", "/v1beta/models/nobody%2Fgem", &auth, None)
        .await;
    assert_eq!(r.status, 404);
    assert_eq!(r.json()["error"]["status"], "NOT_FOUND");
    assert_eq!(gem.count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cached_content_is_reached_again_through_the_key_that_made_it() {
    let gem = Fake::start(|_, req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1beta/cachedContents") => Reply::Json(
            200,
            json!({"name": "cachedContents/c1", "model": req.body["model"].clone()}),
        ),
        ("GET", "/v1beta/cachedContents/c1?alt=json") => {
            Reply::Json(200, json!({"name": "cachedContents/c1"}))
        }
        ("DELETE", "/v1beta/cachedContents/c1") => Reply::Json(200, json!({})),
        (_, path) if path.contains(":generateContent") => {
            Reply::Json(200, canned_json(GEM, "gem", &Canned::text(&["ok"])))
        }
        _ => Reply::Json(404, json!({"error": {"message": "no"}})),
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("g", gem.port, &[GEM], &["kg"], &["gem"]);
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let create = json!({"model": "models/g/gem", "contents": [{"role": "user", "parts": [{"text": "doc"}]}]});
    let r = h
        .send("POST", "/v1beta/cachedContents", &auth, Some(&create))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The upstream gets its own model name in the body.
    assert_eq!(gem.requests()[0].body["model"], "models/gem");
    let made_with = gem.requests()[0].header("authorization").map(str::to_owned);
    let r = h
        .send("GET", "/v1beta/cachedContents/c1?alt=json", &auth, None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let follow_up = &gem.requests()[1];
    assert_eq!(follow_up.method, "GET");
    // The client's query goes along; its gateway credential would not.
    assert_eq!(follow_up.path, "/v1beta/cachedContents/c1?alt=json");
    assert_eq!(
        follow_up.header("authorization").map(str::to_owned),
        made_with
    );
    // A generation naming the cache goes to the same key.
    let generate = json!({"cachedContent": "cachedContents/c1",
        "contents": [{"role": "user", "parts": [{"text": "q"}]}]});
    let r = h
        .send(
            "POST",
            "/v1beta/models/g%2Fgem:generateContent",
            &auth,
            Some(&generate),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        gem.requests()[2].header("authorization").map(str::to_owned),
        made_with
    );
    assert_eq!(
        h.send("DELETE", "/v1beta/cachedContents/c1", &auth, None)
            .await
            .status,
        200
    );
    // Deleted, so forgotten; a name the gateway never made is unknown without asking anyone.
    let before = gem.count();
    for name in ["c1", "never"] {
        let r = h
            .send(
                "GET",
                &format!("/v1beta/cachedContents/{name}"),
                &auth,
                None,
            )
            .await;
        assert_eq!(r.status, 404, "{name}");
        assert_eq!(r.json()["error"]["status"], "NOT_FOUND");
    }
    assert_eq!(gem.count(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_is_created_on_the_target_model_and_polled_by_name() {
    let gem = Fake::start(|_, req| {
        if req.path.ends_with(":batchGenerateContent") {
            Reply::Json(200, json!({"name": "batches/b1", "metadata": {}}))
        } else {
            Reply::Json(200, json!({"name": "batches/b1", "done": true}))
        }
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("g", gem.port, &[GEM], &["kg"], &["gem"]);
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let batch =
        json!({"batch": {"displayName": "b", "inputConfig": {"requests": {"requests": []}}}});
    let r = h
        .send(
            "POST",
            "/v1beta/models/g%2Fgem:batchGenerateContent",
            &auth,
            Some(&batch),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        gem.requests()[0].path,
        "/v1beta/models/gem:batchGenerateContent"
    );
    let r = h
        .send("POST", "/v1beta/batches/b1:cancel", &auth, None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(gem.requests()[1].path, "/v1beta/batches/b1:cancel");
}

#[tokio::test(flavor = "multi_thread")]
async fn gemini_endpoints_the_gateway_does_not_serve_answer_501_not_404() {
    let h = Harness::start(|_| {});
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    for (method, path) in [
        ("POST", "/upload/v1beta/files"),
        ("GET", "/v1beta/files/abc"),
        ("GET", "/v1beta/cachedContents"),
        ("GET", "/v1beta/batches"),
        ("POST", "/v1beta/models/m:generateAnswer"),
    ] {
        let r = h.send(method, path, &auth, None).await;
        assert_eq!(r.status, 501, "{method} {path}");
        assert_eq!(r.json()["error"]["status"], "UNIMPLEMENTED");
        assert_eq!(r.headers["x-should-retry"], "false");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn count_tokens_asks_a_gemini_target_and_estimates_content_the_hub_cannot_carry() {
    let gem = Fake::start(|_, req| {
        if req.path.ends_with(":countTokens") {
            Reply::Json(200, json!({"totalTokens": 99}))
        } else {
            Reply::Json(404, json!({}))
        }
    })
    .await;
    let chat = Fake::always(Reply::Json(200, json!({}))).await;
    let h = Harness::start(|_| {});
    h.add_provider("g", gem.port, &[GEM], &["kg"], &["gem"]);
    h.add_provider("c", chat.port, &[CHAT], &["kc"], &["gpt"]);
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let r = h
        .send(
            "POST",
            "/v1beta/models/g%2Fgem:countTokens",
            &auth,
            Some(&request_of(GEM, "g/gem", false)),
        )
        .await;
    assert_eq!(r.json()["totalTokens"], 99);
    assert!(!r.headers.contains_key("x-spanbay-token-estimate"));
    assert_eq!(gem.requests()[0].path, "/v1beta/models/gem:countTokens");
    let code = json!({"contents": [{"role": "model", "parts": [
        {"executableCode": {"language": "PYTHON", "code": "print(1)"}}
    ]}]});
    let r = h
        .send(
            "POST",
            "/v1beta/models/c%2Fgpt:countTokens",
            &auth,
            Some(&code),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json()["totalTokens"].as_u64().unwrap() > 0);
    assert_eq!(r.headers["x-spanbay-token-estimate"], "1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_passthrough_stream_with_image_parts_completes_with_its_usage() {
    let chunk = |parts: serde_json::Value, last: bool| {
        let mut body = json!({"candidates": [{"content": {"role": "model", "parts": parts}}]});
        if last {
            body["candidates"][0]["finishReason"] = json!("STOP");
            body["usageMetadata"] = json!({"promptTokenCount": 5, "candidatesTokenCount": 3});
        }
        frame(None, &body)
    };
    let steps: Vec<Step> = vec![
        chunk(json!([{"text": "look"}]), false),
        chunk(
            json!([{"inlineData": {"mimeType": "image/png", "data": "AA"}}]),
            true,
        ),
    ];
    let gem = Fake::always(Reply::Sse(steps)).await;
    let h = Harness::start(|_| {});
    h.add_provider("g", gem.port, &[GEM], &["kg"], &["gem"]);
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let r = h
        .send(
            "POST",
            "/v1beta/models/g%2Fgem:streamGenerateContent?alt=sse",
            &auth,
            Some(&request_of(GEM, "g/gem", true)),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let text = r.text();
    assert!(text.contains("inlineData"), "{text}");
    assert!(!text.contains("\"error\""), "{text}");
    assert_eq!(gem.count(), 1, "no failover");
}
