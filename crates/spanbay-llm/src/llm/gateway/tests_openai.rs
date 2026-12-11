//! End-to-end tests of the OpenAI REST passthrough through a real listener: streamed completions,
//! the usage option of streamed passthroughs, multipart and binary media calls, stored chat
//! completions bound to their key, models by id and the endpoints refused by name.

use serde_json::json;

use super::tests::{Fake, Harness, Reply, Step, TOKEN};
use crate::llm::wire::Protocol;

const CHAT: Protocol = Protocol::OpenaiChat;

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_streamed_completion_passes_through_and_asks_for_usage() {
    let up = Fake::start(|_, _| {
        Reply::Sse(vec![
            Step::Frame(
                "data: {\"id\":\"cmpl-1\",\"object\":\"text_completion\",\"model\":\"code\",\"choices\":[{\"text\":\"fn\",\"index\":0,\"finish_reason\":null}]}\n\n".into(),
            ),
            Step::Frame(
                "data: {\"id\":\"cmpl-1\",\"object\":\"text_completion\",\"model\":\"code\",\"choices\":[{\"text\":\" main\",\"index\":0,\"finish_reason\":\"stop\"}]}\n\n".into(),
            ),
            Step::Frame(
                "data: {\"id\":\"cmpl-1\",\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\n".into(),
            ),
            Step::Frame("data: [DONE]\n\n".into()),
        ])
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("o", up.port, &[CHAT], &["ko"], &["code"]);
    let bearer = bearer();
    let body = r#"{"model":"o/code","prompt":"def","stream":true}"#;
    let r = h
        .send_raw(
            "POST",
            "/v1/completions",
            &[("authorization", &bearer)],
            Some(body.as_bytes().to_vec()),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let text = r.text();
    assert!(text.contains("\"text\":\" main\""), "{text}");
    assert!(text.trim_end().ends_with("data: [DONE]"), "{text}");
    let sent = &up.requests()[0];
    assert_eq!(sent.path, "/v1/completions");
    assert_eq!(
        String::from_utf8_lossy(&sent.raw),
        r#"{"stream_options":{"include_usage":true},"model":"code","prompt":"def","stream":true}"#
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_streamed_chat_passthrough_asks_for_usage_unless_the_client_chose() {
    let up = super::tests_pipeline::upstream(CHAT, "ok").await;
    let h = Harness::start(|_| {});
    h.add_provider("o", up.port, &[CHAT], &["ko"], &["gpt"]);
    let bearer = bearer();
    let auth = [("authorization", bearer.as_str())];
    let plain = r#"{"model":"o/gpt","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
    let r = h
        .send_raw(
            "POST",
            "/v1/chat/completions",
            &auth,
            Some(plain.as_bytes().to_vec()),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        String::from_utf8_lossy(&up.requests()[0].raw),
        r#"{"stream_options":{"include_usage":true},"model":"gpt","stream":true,"messages":[{"role":"user","content":"hi"}]}"#
    );
    let declined = r#"{"model":"o/gpt","stream":true,"stream_options":{"include_usage":false},"messages":[{"role":"user","content":"hi"}]}"#;
    let r = h
        .send_raw(
            "POST",
            "/v1/chat/completions",
            &auth,
            Some(declined.as_bytes().to_vec()),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        String::from_utf8_lossy(&up.requests()[1].raw),
        declined.replace("o/gpt", "gpt")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn multipart_and_binary_media_calls_pass_through_unchanged() {
    let up = Fake::start(|_, req| match req.path.as_str() {
        "/v1/audio/transcriptions" => Reply::Text(200, "text/plain", "hello world".into()),
        "/v1/audio/speech" => Reply::Text(200, "audio/mpeg", "ID3-audio-bytes".into()),
        _ => Reply::Json(404, json!({"error": {"message": "no"}})),
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("o", up.port, &[CHAT], &["ko"], &["whisper-1", "tts-1"]);
    let bearer = bearer();
    let form = |model: &str| {
        format!(
            "--b0undary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\x01\x02WAVE\r\n--b0undary\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n--b0undary\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\ntext\r\n--b0undary--\r\n"
        )
    };
    let r = h
        .send_raw(
            "POST",
            "/v1/audio/transcriptions",
            &[
                ("authorization", &bearer),
                ("content-type", "multipart/form-data; boundary=b0undary"),
            ],
            Some(form("o/whisper-1").into_bytes()),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.text(), "hello world");
    assert!(r.headers["content-type"].starts_with("text/plain"));
    let sent = &up.requests()[0];
    assert_eq!(sent.raw, form("whisper-1").into_bytes());
    assert_eq!(
        sent.header("content-type"),
        Some("multipart/form-data; boundary=b0undary")
    );
    let speech = json!({"model": "o/tts-1", "input": "hi", "voice": "alloy"});
    let r = h
        .send(
            "POST",
            "/v1/audio/speech",
            &[("authorization", &bearer)],
            Some(&speech),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.headers["content-type"], "audio/mpeg");
    assert_eq!(r.text(), "ID3-audio-bytes");
    assert_eq!(up.requests()[1].body["model"], "tts-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stored_completion_is_reached_through_the_key_that_stored_it() {
    let up = Fake::start(|_, req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/chat/completions") => Reply::Json(
            200,
            json!({"id": "chatcmpl-abc", "object": "chat.completion", "model": "gpt",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"},
                    "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}),
        ),
        (_, "/v1/chat/completions/chatcmpl-abc") => Reply::Json(
            200,
            json!({"id": "chatcmpl-abc", "object": "chat.completion", "deleted": req.method == "DELETE"}),
        ),
        (_, path) if path.starts_with("/v1/chat/completions/chatcmpl-abc/messages") => {
            Reply::Json(200, json!({"object": "list", "data": []}))
        }
        _ => Reply::Json(404, json!({"error": {"message": "no"}})),
    })
    .await;
    let h = Harness::start(|_| {});
    h.add_provider("o", up.port, &[CHAT], &["ko"], &["gpt"]);
    let bearer = bearer();
    let auth = [("authorization", bearer.as_str())];
    let unknown = h
        .send("GET", "/v1/chat/completions/chatcmpl-abc", &auth, None)
        .await;
    assert_eq!(unknown.status, 404, "{}", unknown.text());
    assert_eq!(unknown.json()["error"]["type"], "invalid_request_error");
    let create = json!({"model": "o/gpt", "store": true,
        "messages": [{"role": "user", "content": "hi"}]});
    let r = h
        .send("POST", "/v1/chat/completions", &auth, Some(&create))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The gateway token in `?key=` authenticates the follow-up and never reaches the upstream.
    let path = format!("/v1/chat/completions/chatcmpl-abc/messages?limit=5&key={TOKEN}");
    let r = h.send("GET", &path, &[], None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        up.requests().last().unwrap().path,
        "/v1/chat/completions/chatcmpl-abc/messages?limit=5"
    );
    let update = json!({"metadata": {"k": "v"}});
    let r = h
        .send(
            "POST",
            "/v1/chat/completions/chatcmpl-abc",
            &auth,
            Some(&update),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(up.requests().last().unwrap().body, update);
    let r = h
        .send("DELETE", "/v1/chat/completions/chatcmpl-abc", &auth, None)
        .await;
    assert_eq!(r.json()["deleted"], true, "{}", r.text());
    let gone = h
        .send("GET", "/v1/chat/completions/chatcmpl-abc", &auth, None)
        .await;
    assert_eq!(gone.status, 404, "{}", gone.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn models_by_id_and_refused_endpoints_answer_in_openai_shape() {
    let h = Harness::start(|_| {});
    h.add_provider("o", 9, &[CHAT], &["ko"], &["gpt"]);
    let bearer = bearer();
    let auth = [("authorization", bearer.as_str())];
    let r = h.send("GET", "/v1/models/o/gpt", &auth, None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["id"], "o/gpt");
    assert_eq!(r.json()["object"], "model");
    let r = h.send("GET", "/v1/models/nobody/gpt", &auth, None).await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert_eq!(r.json()["error"]["type"], "invalid_request_error");
    for (method, path) in [("GET", "/v1/files"), ("GET", "/v1/chat/completions")] {
        let r = h.send(method, path, &auth, None).await;
        assert_eq!(r.status, 501, "{path}: {}", r.text());
        assert_eq!(r.headers["x-should-retry"], "false", "{path}");
        assert!(
            r.json()["error"]["message"]
                .as_str()
                .unwrap()
                .contains("SpanBay gateway"),
            "{path}"
        );
    }
}
