//! Tests of the Host and Origin guards over real HTTP: the loopback and LAN host matrices
//! (DNS rebinding, an unassigned LAN address), extra allowed hosts in both modes, and the
//! refusal of every `Origin` (preflights included) without any CORS header.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;

use super::tests::{Harness, TOKEN, mac_lan};

fn refusal_body(message: &str, code: &str) -> serde_json::Value {
    json!({"error": {"message": message, "type": "permission_error", "param": null, "code": code}})
}

/// The 403 text, which names the rejected Host.
fn host_message(host: &str) -> String {
    format!("Host {host} is not allowed. Add it under Extra allowed hosts in Settings.")
}

#[tokio::test(flavor = "multi_thread")]
async fn loopback_mode_accepts_only_loopback_names_with_no_port_or_the_bound_port() {
    let h = Harness::start(|_| {});
    let port = h.port();
    let accepted = [
        "127.0.0.1".to_owned(),
        format!("127.0.0.1:{port}"),
        "localhost".to_owned(),
        format!("LocalHost:{port}"),
        "[::1]".to_owned(),
        format!("[::1]:{port}"),
    ];
    for host in &accepted {
        let r = h.send("GET", "/health", &[("host", host)], None).await;
        assert_eq!(r.status, 200, "{host}: {}", r.text());
    }
    let refused = [
        "evil.example".to_owned(),
        format!("evil.example:{port}"),
        // A DNS-rebinding page: its own name, the gateway's port.
        format!("rebind.test:{port}"),
        format!("127.0.0.1:{}", port.wrapping_add(1)),
        format!("192.168.1.20:{port}"),
        format!("mac:{port}"),
        format!("0.0.0.0:{port}"),
        "localhost.evil.example".to_owned(),
    ];
    for host in &refused {
        let r = h.send("GET", "/health", &[("host", host)], None).await;
        assert_eq!(r.status, 403, "{host}");
        assert_eq!(
            r.json(),
            refusal_body(&host_message(host), "host_not_allowed"),
            "{host}"
        );
    }
    // Every refusal is a row: 403, the reason, no client, no peer (loopback), the response's id.
    let rows = h.logs(refused.len()).await;
    for (row, host) in rows.iter().zip(&refused) {
        assert_eq!(
            (row.status, row.error.as_deref(), row.outcome.as_str()),
            (
                403,
                Some(format!("Host {host} is not allowed").as_str()),
                "failure"
            ),
            "the row names the rejected Host"
        );
        assert_eq!(
            (row.client_id.as_deref(), row.peer.as_deref()),
            (None, None)
        );
        assert!(
            row.request_id
                .as_deref()
                .is_some_and(|id| id.starts_with("rq_"))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lan_listener_requires_a_token_until_it_is_rebound_on_loopback() {
    let h = Harness::build(|gateway| gateway.serve_lan = true);
    h.llm.gateway.pin_lan(mac_lan());
    h.llm.gateway.start(&h.llm).unwrap();
    // The settings already say loopback without tokens; the listener is not rebound yet.
    h.set_gateway(|gateway| {
        gateway.serve_lan = false;
        gateway.require_token = false;
    });
    let r = h.send("GET", "/v1/models", &[], None).await;
    assert_eq!(r.status, 401, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn lan_mode_adds_exactly_the_assigned_address_the_machine_names_and_the_extra_hosts() {
    let h = Harness::build(|gateway| {
        gateway.serve_lan = true;
        gateway.extra_allowed_hosts = vec!["Relay.Example".to_owned()];
    });
    h.llm.gateway.pin_lan(mac_lan());
    h.llm.gateway.start(&h.llm).unwrap();
    let port = h.port();
    let bearer = format!("Bearer {TOKEN}");
    let accepted = [
        "127.0.0.1".to_owned(),
        format!("localhost:{port}"),
        format!("192.168.1.20:{port}"),
        "192.168.1.20".to_owned(),
        format!("MAC:{port}"),
        "mac.local".to_owned(),
        format!("Mac.Local:{port}"),
        format!("relay.example:{port}"),
        "RELAY.EXAMPLE".to_owned(),
    ];
    for host in &accepted {
        let r = h
            .send(
                "GET",
                "/v1/models",
                &[("host", host), ("authorization", &bearer)],
                None,
            )
            .await;
        assert_eq!(r.status, 200, "{host}: {}", r.text());
    }
    let refused = [
        // Not assigned to any interface of this machine.
        format!("192.168.1.21:{port}"),
        "10.0.0.5".to_owned(),
        "evil.example".to_owned(),
        format!("rebind.test:{port}"),
        format!("mac.local:{}", port.wrapping_add(1)),
        format!("relay.example:{}", port.wrapping_add(1)),
        "mac.example".to_owned(),
    ];
    for host in &refused {
        let r = h
            .send(
                "GET",
                "/v1/models",
                &[("host", host), ("authorization", &bearer)],
                None,
            )
            .await;
        assert_eq!(r.status, 403, "{host}");
        assert_eq!(
            r.json(),
            refusal_body(&host_message(host), "host_not_allowed"),
            "{host}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn extra_allowed_hosts_work_with_lan_off_and_name_the_host_until_added() {
    let h = Harness::start(|_| {});
    let port = h.port();
    let host = format!("abc.ngrok.app:{port}");
    let bearer = format!("Bearer {TOKEN}");
    // Before adding it: 403 naming the host, token or not.
    let r = h
        .send(
            "GET",
            "/v1/models",
            &[("host", &host), ("authorization", &bearer)],
            None,
        )
        .await;
    assert_eq!(r.status, 403);
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("abc.ngrok.app")
    );
    // After adding it (case-insensitive, with LAN still off): 401 without a token, 200 with.
    h.set_gateway(|gateway| gateway.extra_allowed_hosts = vec!["ABC.ngrok.app".to_owned()]);
    let r = h.send("GET", "/v1/models", &[("host", &host)], None).await;
    assert_eq!(r.status, 401);
    let r = h
        .send(
            "GET",
            "/v1/models",
            &[("host", &host), ("authorization", &bearer)],
            None,
        )
        .await;
    assert_eq!(r.status, 200);
    // An entry with a port needs exactly that port.
    h.set_gateway(|gateway| {
        gateway.extra_allowed_hosts = vec!["host.docker.internal:9999".to_owned()]
    });
    for (value, status) in [
        ("host.docker.internal:9999".to_owned(), 200),
        (format!("host.docker.internal:{port}"), 403),
        ("host.docker.internal".to_owned(), 403),
    ] {
        let r = h.send("GET", "/health", &[("host", &value)], None).await;
        assert_eq!(r.status, status, "{value}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn any_origin_is_403_without_cors_headers_preflights_included() {
    let h = Harness::start(|_| {});
    let bearer = format!("Bearer {TOKEN}");
    for origin in [
        "http://app.example",
        "https://other.example",
        "https://app.example.evil.test",
        "null",
    ] {
        for path in ["/v1/models", "/health"] {
            let r = h
                .send(
                    "GET",
                    path,
                    &[("origin", origin), ("authorization", &bearer)],
                    None,
                )
                .await;
            assert_eq!(r.status, 403, "{origin} {path}");
            assert_eq!(
                r.json(),
                refusal_body(
                    "Browser requests (with an Origin header) are not allowed.",
                    "origin_not_allowed"
                )
            );
            assert!(
                !r.headers
                    .keys()
                    .any(|name| name.starts_with("access-control-")),
                "{origin}: {:?}",
                r.headers
            );
        }
    }
    // A preflight is refused like any other request with an Origin.
    let r = h
        .send(
            "OPTIONS",
            "/v1/chat/completions",
            &[
                ("origin", "https://app.example"),
                ("access-control-request-method", "POST"),
            ],
            None,
        )
        .await;
    assert_eq!(r.status, 403);
    assert!(
        !r.headers
            .keys()
            .any(|name| name.starts_with("access-control-"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn gwy3_extra_hosts_require_a_token_even_with_tokens_off() {
    let h = Harness::start(|gateway| gateway.require_token = false);
    // Loopback only: tokens off lets an anonymous call through.
    assert_eq!(h.send("GET", "/v1/models", &[], None).await.status, 200);
    // A tunnel may rewrite Host to a loopback name, so every call needs a token now.
    h.set_gateway(|gateway| gateway.extra_allowed_hosts = vec!["abc.ngrok.app".to_owned()]);
    let tunnel = format!("abc.ngrok.app:{}", h.port());
    for host in [tunnel.as_str(), "127.0.0.1"] {
        let r = h.send("GET", "/v1/models", &[("host", host)], None).await;
        assert_eq!(r.status, 401, "{host}: {}", r.text());
    }
    let bearer = format!("Bearer {TOKEN}");
    let r = h
        .send(
            "GET",
            "/v1/models",
            &[("host", &tunnel), ("authorization", &bearer)],
            None,
        )
        .await;
    assert_eq!(r.status, 200);
    assert!(h.llm.gateway.status(&h.llm).token_required);
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_credentials_are_never_anonymous_and_are_throttled() {
    let h = Harness::start(|gateway| gateway.require_token = false);
    assert_eq!(h.send("GET", "/v1/models", &[], None).await.status, 200);

    for (path, headers) in [
        (
            "/v1/models",
            vec![("x-api-key", TOKEN), ("x-api-key", TOKEN)],
        ),
        ("/v1/models", vec![("authorization", "Basic invalid")]),
        ("/v1/models", vec![("authorization", "Bearer ")]),
        ("/v1/models?key=", vec![]),
        ("/v1/models?key=a&key=b", vec![]),
    ] {
        assert_eq!(h.send("GET", path, &headers, None).await.status, 401);
    }
    for _ in 0..5 {
        assert_eq!(
            h.send(
                "GET",
                "/v1/models",
                &[("authorization", "Basic invalid")],
                None
            )
            .await
            .status,
            401
        );
    }
    assert_eq!(
        h.send(
            "GET",
            "/v1/models",
            &[("authorization", "Basic invalid")],
            None
        )
        .await
        .status,
        429
    );
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(
        h.send("GET", "/v1/models", &[("authorization", &bearer)], None)
            .await
            .status,
        200
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_secret_store_withholds_upstream_error_text_from_client_and_log() {
    use std::sync::Arc;

    use spanbay_base::error::AppError;
    use spanbay_base::secrets::{SecretHint, SecretStore};

    use super::tests::{Fake, Reply};
    use crate::llm::wire::Protocol;
    struct BrokenNeedles {
        inner: spanbay_store::secrets::SqliteSecretStore,
    }
    impl SecretStore for BrokenNeedles {
        fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
            self.inner.get(secret_ref)
        }
        fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
            self.inner.put(secret_ref, plaintext)
        }
        fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
            self.inner.delete(secret_ref)
        }
        fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
            self.inner.hint(secret_ref)
        }
        fn active_redaction_needles(&self) -> Vec<String> {
            Vec::new()
        }
        fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
            Err(AppError::database("vault offline"))
        }
    }

    let leaked = "sk-provider-secret-echo-987654321";
    let fake = Fake::start(move |n, _| {
        if n == 0 {
            Reply::Json(
                400,
                json!({"error": {"message": format!("Incorrect API key provided: {leaked}"), "type": "invalid_request_error"}}),
            )
        } else {
            Reply::Json(
                500,
                json!({"error": {"message": format!("Upstream boom with {leaked}"), "type": "server_error"}}),
            )
        }
    })
    .await;

    let secrets = Arc::new(BrokenNeedles {
        inner: spanbay_store::secrets::SqliteSecretStore::in_memory().unwrap(),
    }) as Arc<dyn SecretStore>;
    let h = Harness::start_with_secrets(secrets, |_| {});
    h.add_provider("p", fake.port, &[Protocol::OpenaiChat], &["k1"], &["m"]);

    let body = json!({"model": "p/m", "messages": [{"role": "user", "content": "hi"}]});
    // 1. Direct upstream 400 answer: client and log must not see the echoed secret.
    let r400 = h.post("/v1/chat/completions", &body).await;
    assert_eq!(r400.status, 400);
    assert!(
        !r400.text().contains(leaked),
        "client leaked 400: {}",
        r400.text()
    );
    assert!(
        !r400.text().contains("Incorrect API key"),
        "client leaked upstream prose: {}",
        r400.text()
    );

    // 2. Exhausted upstream 500 walk: client and log must not see the echoed secret.
    let r500 = h.post("/v1/chat/completions", &body).await;
    assert_eq!(r500.status, 500);
    assert!(
        !r500.text().contains(leaked),
        "client leaked 500: {}",
        r500.text()
    );
    assert!(
        !r500.text().contains("Upstream boom"),
        "client leaked upstream prose: {}",
        r500.text()
    );

    let rows = h.logs(2).await;
    for row in &rows {
        assert!(
            !row.error.as_deref().unwrap_or_default().contains(leaked),
            "log error leaked: {:?}",
            row.error
        );
        assert!(
            !row.attempts.to_string().contains(leaked),
            "log attempts leaked: {}",
            row.attempts
        );
        assert!(!row.has_capture);
    }

    // A split error frame follows a byte-exact ordinary frame with unknown fields and CRLF.
    const ORDINARY: &str = ": heartbeat\r\ndata: { \"custom\":\"keep me\", \"id\":\"c\",\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\r\n\r\n";
    let leaked_stream = "opaque-password/part+987654321";
    let stream_fake = Fake::start(move |_, _| {
        let error = serde_json::json!({
            "error": {"message": format!("midstream failure: {leaked_stream}"), "type": leaked_stream},
            "debug": leaked_stream,
        });
        Reply::Sse(vec![
            super::tests::Step::Frame(ORDINARY.into()),
            super::tests::Step::Frame(format!("event: error\r\ndata: {error}\r")),
            super::tests::Step::Pause(std::time::Duration::from_millis(5)),
            super::tests::Step::Frame("\n".into()),
            super::tests::Step::Pause(std::time::Duration::from_millis(5)),
            super::tests::Step::Frame("\r\n".into()),
        ])
    }).await;
    for unavailable in [false, true] {
        let inner = spanbay_store::secrets::SqliteSecretStore::in_memory().unwrap();
        inner.put("stream-secret", leaked_stream).unwrap();
        let secrets: Arc<dyn SecretStore> = if unavailable {
            Arc::new(BrokenNeedles { inner })
        } else {
            Arc::new(inner)
        };
        let stream_harness =
            Harness::start_with_secrets(secrets, |gateway| gateway.max_retries = 0);
        stream_harness.add_provider(
            "ps",
            stream_fake.port,
            &[Protocol::OpenaiChat],
            &["ks"],
            &["ms"],
        );
        for (path, body, passthrough) in [
            (
                "/v1/chat/completions",
                json!({"model": "ps/ms", "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
                true,
            ),
            (
                "/v1/messages",
                json!({"model": "ps/ms", "stream": true, "max_tokens": 5, "messages": [{"role": "user", "content": "hi"}]}),
                false,
            ),
        ] {
            let response = stream_harness.post(path, &body).await;
            let text = response.text();
            assert_eq!(response.status, 200);
            assert!(text.contains("hello"), "lost initial content: {text}");
            if passthrough {
                assert!(
                    text.starts_with(ORDINARY),
                    "ordinary frames must stay byte-exact: {text}"
                );
            }
            assert!(
                !text.contains(leaked_stream),
                "leaked error text or metadata: {text}"
            );
            assert!(text.contains("error"), "missing terminal error: {text}");
            if unavailable {
                assert!(
                    !text.contains("midstream failure"),
                    "unredacted upstream prose: {text}"
                );
            } else {
                assert!(
                    text.contains("midstream failure"),
                    "redaction must preserve safe error text: {text}"
                );
            }
        }
        for row in stream_harness.logs(2).await {
            assert!(!serde_json::to_string(&row).unwrap().contains(leaked_stream));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn passthrough_redacts_or_withholds_non_json_event_error_frames() {
    use std::sync::Arc;

    use spanbay_base::error::AppError;
    use spanbay_base::secrets::{SecretHint, SecretStore};

    use super::tests::{Fake, Reply};
    use crate::llm::wire::Protocol;

    struct BrokenNeedles {
        inner: spanbay_store::secrets::SqliteSecretStore,
    }
    impl SecretStore for BrokenNeedles {
        fn get(&self, r: &str) -> Result<Option<String>, AppError> {
            self.inner.get(r)
        }
        fn put(&self, r: &str, p: &str) -> Result<SecretHint, AppError> {
            self.inner.put(r, p)
        }
        fn delete(&self, r: &str) -> Result<bool, AppError> {
            self.inner.delete(r)
        }
        fn hint(&self, r: &str) -> Result<SecretHint, AppError> {
            self.inner.hint(r)
        }
        fn active_redaction_needles(&self) -> Vec<String> {
            Vec::new()
        }
        fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
            Err(AppError::database("vault offline"))
        }
    }

    let leaked = "opaque-nonjson-secret-99887766";
    let fake = Fake::start(move |_, _| {
        Reply::Sse(vec![
            super::tests::Step::Frame(
                "data: {\"id\":\"c\",\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n"
                    .into(),
            ),
            super::tests::Step::Frame(format!("event: ERROR\ndata: upstream refused {leaked}\n\n")),
        ])
    })
    .await;

    for unavailable in [false, true] {
        let inner = spanbay_store::secrets::SqliteSecretStore::in_memory().unwrap();
        inner.put("nonjson-secret", leaked).unwrap();
        let secrets: Arc<dyn SecretStore> = if unavailable {
            Arc::new(BrokenNeedles { inner })
        } else {
            Arc::new(inner)
        };
        let h = Harness::start_with_secrets(secrets, |g| g.max_retries = 0);
        h.add_provider("p", fake.port, &[Protocol::OpenaiChat], &["k"], &["m"]);
        let body = json!({"model": "p/m", "stream": true, "messages": [{"role": "user", "content": "hi"}]});
        let response = h.post("/v1/chat/completions", &body).await;
        let text = response.text();
        assert_eq!(response.status, 200);
        assert!(text.contains("hi"), "{text}");
        assert!(
            !text.contains(leaked),
            "leaked non-JSON error frame: {text}"
        );
        assert!(text.contains("error"), "{text}");
        if unavailable {
            assert!(!text.contains("upstream refused"), "{text}");
        } else {
            assert!(text.contains("upstream refused"), "{text}");
        }
    }
}
