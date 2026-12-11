//! End-to-end tests of `POST /v1/systemone` through a real listener: compressed and multipart
//! bodies the way TypeSafe's SDKs send them, the `TypeSafe-Danger-Zone-*` switches, usage, the
//! FastAPI error dialect, the SDK's model list and calls across protocols.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;

use serde_json::{Value, json};

use super::tests::{Fake, Harness, Reply, Resp, TOKEN};
use crate::llm::wire::Protocol;

const BOUNDARY: &str = "3f9a0c";

fn answer() -> Value {
    json!({
        "model": "jev-1.14.0",
        "answers": {
            "red": {"type": "box", "box": {"top": 0.2, "bottom": 0.66, "left": 0.19, "right": 0.68}, "confidence": 0.9},
            "tone": {"type": "choice", "choice": "calm", "confidence": 0.7, "probabilities": {"calm": 0.8, "angry": 0.2}},
            "urgency": {"type": "score", "score": 1.7, "confidence": 0.55, "legend": {"0": "later", "1": "now"}, "probabilities": {"0": 0.3, "1": 0.7}},
            "paid": {"type": "noul", "noul": 0.98}
        },
        "usage": {"input_tokens": 120, "output_tokens": 12}
    })
}

/// A multipart body as the SDK writes it: the JSON `request` first, then the image bytes.
fn multipart(model: &str) -> Vec<u8> {
    let request = format!(
        r#"{{"model": "{model}", "state": "photo", "questions": {{"red": {{"type": "box", "instructions": "Locate the red rectangle."}}}}, "assets": {{"photo": {{"type": "image", "part": "asset-0"}}}}}}"#
    );
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"request\"\r\nContent-Type: application/json\r\n\r\n{request}\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"asset-0\"; filename=\"asset-0\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x00, 0xff, 0x0d, 0x0a]);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

async fn post(h: &Harness, headers: &[(&str, &str)], body: Vec<u8>) -> Resp {
    let mut request = h
        .http
        .post(h.url("/v1/systemone"))
        .header("authorization", format!("Bearer {TOKEN}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.body(body).send().await.unwrap();
    Resp {
        status: response.status().as_u16(),
        headers: response
            .headers()
            .iter()
            .map(|(n, v)| (n.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
            .collect(),
        body: response.bytes().await.unwrap().to_vec(),
    }
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_multipart_requests_pass_through_with_their_switches_and_usage() {
    let up = Fake::always(Reply::Json(200, answer())).await;
    let h = Harness::start(|_| {});
    h.add_provider(
        "ts",
        up.port,
        &[Protocol::DecisionSystemone],
        &["k"],
        &["jev-latest"],
    );
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    let compressed = zstd::stream::encode_all(&multipart("ts/jev-latest")[..], 3).unwrap();
    let r = post(
        &h,
        &[
            ("content-type", &content_type),
            ("content-encoding", "zstd"),
            ("TypeSafe-Danger-Zone-Images", "true"),
            ("TypeSafe-Danger-Zone-Long-Context", "true"),
        ],
        compressed,
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), answer(), "the answer reaches the client as sent");
    let sent = &up.requests()[0];
    assert_eq!(sent.path, "/v1/systemone");
    // Decoded, the model set to the target's, every other byte (the image too) as the client sent.
    assert_eq!(sent.raw, multipart("jev-latest"));
    assert_eq!(sent.header("content-type"), Some(content_type.as_str()));
    assert_eq!(sent.header("content-encoding"), None);
    assert_eq!(sent.header("typesafe-danger-zone-images"), Some("true"));
    assert_eq!(
        sent.header("typesafe-danger-zone-long-context"),
        Some("true")
    );
    assert_eq!(sent.header("authorization"), Some("Bearer secret-k"));

    // A gzip JSON body: decoded, sent as JSON, without the switches the client did not send.
    let json =
        br#"{"model": "ts/jev-latest", "state": "s", "questions": {"paid": {"type": "noul"}}}"#;
    let r = post(
        &h,
        &[
            ("content-type", "application/json"),
            ("content-encoding", "gzip"),
        ],
        gzip(json),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let sent = &up.requests()[1];
    assert_eq!(
        sent.raw,
        br#"{"model": "jev-latest", "state": "s", "questions": {"paid": {"type": "noul"}}}"#
    );
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_eq!(sent.header("typesafe-danger-zone-images"), None);

    let rows = h.logs(2).await;
    assert!(
        rows.iter()
            .all(|row| row.protocol_in == "decision_systemone"
                && row.input_tokens == Some(120)
                && row.output_tokens == Some(12)),
        "{rows:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_speak_the_fastapi_dialect() {
    let validation = json!({"detail": [
        {"loc": ["body", "state"], "msg": "Field required", "type": "missing"},
        {"loc": ["body", "questions", "q", "score", "criteria"], "msg": "List should have at least 1 item", "type": "too_short"}
    ]});
    let up = Fake::always(Reply::Json(422, validation.clone())).await;
    let h = Harness::start(|_| {});
    h.add_provider(
        "ts",
        up.port,
        &[Protocol::DecisionSystemone],
        &["k"],
        &["jev-latest"],
    );
    let json = || br#"{"model": "ts/jev-latest", "questions": {}}"#.to_vec();
    // The upstream's validation error reaches the client as it is; the log row reads it.
    let r = post(&h, &[("content-type", "application/json")], json()).await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(r.json(), validation);
    let rows = h.logs(1).await;
    assert_eq!(
        rows[0].error.as_deref(),
        Some(
            "body.state: Field required; body.questions.q.score.criteria: List should have at least 1 item"
        )
    );
    // The gateway's own refusals use `{"detail": …}` too.
    for (headers, body, status) in [
        (vec![("content-encoding", "br")], json(), 415),
        (vec![("content-encoding", "gzip, zstd")], json(), 415),
        (vec![("content-encoding", "zstd")], json(), 400),
        (
            vec![("content-type", "multipart/form-data; boundary=x")],
            json(),
            400,
        ),
        (vec![], b"{not json".to_vec(), 400),
        (
            vec![],
            br#"{"model": "nobody/jev", "state": "s", "questions": {"q": {"type": "noul"}}}"#
                .to_vec(),
            404,
        ),
    ] {
        let r = post(&h, &headers, body).await;
        assert_eq!(r.status, status, "{headers:?}: {}", r.text());
        assert!(r.json()["detail"].is_string(), "{headers:?}: {}", r.text());
    }
    let r = h.send_raw("POST", "/v1/systemone", &[], Some(json())).await;
    assert_eq!(r.status, 401);
    assert!(r.json()["detail"].is_string(), "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_and_system_one_calls_do_not_cross() {
    let up = Fake::always(Reply::Json(200, answer())).await;
    let h = Harness::start(|_| {});
    h.add_provider(
        "ts",
        up.port,
        &[Protocol::DecisionSystemone],
        &["k"],
        &["jev-latest"],
    );
    h.add_provider("oa", up.port, &[Protocol::OpenaiChat], &["k2"], &["gpt"]);
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let chat = json!({"model": "ts/jev-latest", "messages": [{"role": "user", "content": "hi"}]});
    let r = h
        .send("POST", "/v1/chat/completions", &auth, Some(&chat))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        r.json()["error"]["message"],
        "model ts/jev-latest has no chat endpoint"
    );
    let decision = json!({"model": "oa/gpt", "state": "s", "questions": {"q": {"type": "noul"}}});
    let r = h
        .send("POST", "/v1/systemone", &auth, Some(&decision))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        r.json(),
        json!({"detail": "model oa/gpt has no Decision endpoint"})
    );
    assert_eq!(up.count(), 0, "neither call reached an upstream");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sdk_model_list_has_its_own_shape() {
    let h = Harness::start(|_| {});
    h.add_provider(
        "ts",
        1,
        &[Protocol::DecisionSystemone],
        &["k"],
        &["jev-latest"],
    );
    let bearer = format!("Bearer {TOKEN}");
    let r = h
        .send(
            "GET",
            "/v1/models",
            &[
                ("authorization", bearer.as_str()),
                ("x-typesafe-sdk", "typesafe-sdk/1.0.0"),
            ],
            None,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.json(),
        json!({"models": [{"name": "Prov ts/jev-latest", "description": "", "release_date": ""}]})
    );
}
