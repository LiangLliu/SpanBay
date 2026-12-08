//! Legacy MCP HTTP+SSE transport (spec 2024-11-05).
//!
//! Opens a persistent `GET` stream (`Accept: text/event-stream`), waits for an `endpoint` event,
//! resolves that endpoint relative to the configured URL while strictly enforcing same-origin
//! (scheme + host + effective port) and unchanged URL credentials, then POSTs JSON-RPC messages to
//! that endpoint while a background reader task dispatches `message` events from the SSE stream
//! back to waiting requests and [`Signals`]. Reuses [`super::http`] client rules (no redirects,
//! strict TLS verification, effective proxy/`no_proxy`/CA bundle, auth rejection detection) and
//! `SseParser` (8 MiB line/event limits with `memchr` scanning).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CACHE_CONTROL, CONTENT_TYPE, HeaderMap};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{AbortHandle, JoinSet};

use super::http::{
    MAX_BODY_BYTES, build_http_client_async, read_error_body, safe_url_summary, status_error,
};
use super::signals::Signals;
use super::{LogSink, lock, timed_out};
use spanbay_base::error::AppError;
use spanbay_llm::llm::sse::{OVERFLOW_EVENT, SseEvent, SseParser};

/// How long a best-effort server-to-client reply (e.g. `ping`) POST may take.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum concurrent POST requests replying to server-initiated JSON-RPC requests.
const MAX_CONCURRENT_REPLIES: usize = 4;
/// Maximum queued server-initiated JSON-RPC replies before the stream disconnects as overloaded.
pub(super) const MAX_QUEUED_REPLIES: usize = 32;

/// State shared with the background SSE stream reader task.
struct SseShared {
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    alive: AtomicBool,
    failure: Mutex<Option<AppError>>,
    signals: Arc<Signals>,
}

impl SseShared {
    fn closed(&self) -> AppError {
        lock(&self.failure)
            .clone()
            .unwrap_or_else(|| AppError::network("MCP SSE stream closed"))
    }
}

/// Removes the pending entry of a request when its future finishes or is cancelled.
struct PendingGuard<'a> {
    shared: &'a SseShared,
    id: u64,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        lock(&self.shared.pending).remove(&self.id);
    }
}

/// A live legacy HTTP+SSE MCP connection.
pub(super) struct SseTransport {
    client: reqwest::Client,
    post_url: url::Url,
    headers: HeaderMap,
    shared: Arc<SseShared>,
    reader: Mutex<Option<AbortHandle>>,
    reply_worker: Mutex<Option<AbortHandle>>,
}

/// Resolves an SSE `endpoint` event payload relative to `base` and rejects any URL that is not
/// strictly same-origin (`scheme + host + effective port`) or alters URL credentials.
pub(super) fn resolve_same_origin_endpoint(
    base: &url::Url,
    raw_endpoint: &str,
) -> Result<url::Url, AppError> {
    let trimmed = raw_endpoint.trim();
    if trimmed.is_empty() {
        return Err(AppError::network(
            "MCP SSE server sent an empty endpoint event",
        ));
    }
    // Reject ASCII control characters before WHATWG URL parsing strips tabs/newlines.
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(AppError::network(
            "MCP SSE endpoint contains control characters",
        ));
    }
    let resolved = base
        .join(trimmed)
        .map_err(|_| AppError::network("MCP SSE server sent an invalid endpoint URL"))?;
    if !matches!(resolved.scheme(), "http" | "https") || !resolved.has_host() {
        return Err(AppError::network(
            "MCP SSE endpoint must be an http:// or https:// URL",
        ));
    }
    if !base.origin().is_tuple() || resolved.origin() != base.origin() {
        return Err(AppError::network(format!(
            "MCP SSE endpoint origin `{}` does not match configured server origin `{}`",
            resolved.origin().ascii_serialization(),
            base.origin().ascii_serialization(),
        )));
    }
    if resolved.username() != base.username() || resolved.password() != base.password() {
        return Err(AppError::network(
            "MCP SSE endpoint must not alter URL credentials",
        ));
    }
    Ok(resolved)
}

impl SseTransport {
    /// Connects to the SSE stream at `url`, waits for the `endpoint` event within `timeout`,
    /// verifies it is same-origin, and starts the background SSE reader task.
    pub(super) async fn connect(
        url: &str,
        headers: &BTreeMap<String, String>,
        network: Option<&spanbay_model::settings::NetworkSettings>,
        timeout: Duration,
        signals: Arc<Signals>,
        log: Option<LogSink>,
    ) -> Result<Self, AppError> {
        let (client, base_url, header_map) = build_http_client_async(url, headers, network).await?;
        let deadline = tokio::time::Instant::now() + timeout;

        let mut response = tokio::time::timeout_at(deadline, async {
            let mut response = client
                .get(base_url.clone())
                .headers(header_map.clone())
                .header(ACCEPT, "text/event-stream")
                .header(CACHE_CONTROL, "no-cache")
                .send()
                .await
                .map_err(|error| {
                    AppError::network(format!(
                        "MCP SSE connection failed: {}",
                        error.without_url()
                    ))
                })?;
            let status = response.status();
            if !status.is_success() {
                let body = read_error_body(&mut response).await;
                return Err(status_error(
                    status,
                    response.headers(),
                    (!body.is_empty()).then_some(body.as_str()),
                ));
            }
            let content_type = response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !content_type
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
            {
                return Err(AppError::network(format!(
                    "MCP SSE endpoint returned unexpected Content-Type `{content_type}` \
                     (expected text/event-stream)"
                )));
            }
            Ok(response)
        })
        .await
        .map_err(|_| timed_out(timeout))??;

        let mut parser = SseParser::new();
        let (post_url, trailing_events) = tokio::time::timeout_at(deadline, async {
            loop {
                let (events, ended) = match response.chunk().await {
                    Ok(Some(chunk)) => (parser.feed(&chunk), false),
                    Ok(None) => (parser.finish(), true),
                    Err(error) => {
                        return Err(AppError::network(format!(
                            "Failed to read MCP SSE stream: {}",
                            error.without_url()
                        )));
                    }
                };
                let mut iter = events.into_iter();
                while let Some(event) = iter.next() {
                    if event.event.as_deref() == Some(OVERFLOW_EVENT) {
                        return Err(AppError::network(format!(
                            "MCP SSE event stream rejected: {}",
                            event.data
                        )));
                    }
                    if event.event.as_deref() == Some("endpoint") {
                        let endpoint = resolve_same_origin_endpoint(&base_url, &event.data)?;
                        return Ok((endpoint, iter.collect::<Vec<_>>()));
                    }
                }
                if ended {
                    return Err(AppError::network(
                        "MCP SSE stream ended before sending an endpoint event",
                    ));
                }
            }
        })
        .await
        .map_err(|_| timed_out(timeout))??;

        if let Some(log) = &log {
            log(format!(
                "[spanbay] SSE endpoint ready: {}",
                safe_url_summary(&post_url)
            ));
        }

        let shared = Arc::new(SseShared {
            pending: Mutex::default(),
            alive: AtomicBool::new(true),
            failure: Mutex::default(),
            signals,
        });
        let (reply_tx, reply_rx) = mpsc::channel(MAX_QUEUED_REPLIES);
        let reply_worker = tokio::spawn(reply_loop(
            reply_rx,
            client.clone(),
            post_url.clone(),
            header_map.clone(),
        ))
        .abort_handle();
        let reader_handle = tokio::spawn({
            let shared = Arc::clone(&shared);
            let log = log.clone();
            let reply_abort = reply_worker.clone();
            async move {
                read_loop(&shared, reply_tx, response, parser, trailing_events, log).await;
                reply_abort.abort();
            }
        })
        .abort_handle();

        Ok(Self {
            client,
            post_url,
            headers: header_map,
            shared,
            reader: Mutex::new(Some(reader_handle)),
            reply_worker: Mutex::new(Some(reply_worker)),
        })
    }

    async fn post(&self, message: &Value) -> Result<reqwest::Response, AppError> {
        self.client
            .post(self.post_url.clone())
            .headers(self.headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(serde_json::to_vec(message)?)
            .send()
            .await
            .map_err(|error| {
                AppError::network(format!("MCP SSE POST failed: {}", error.without_url()))
            })
    }

    /// POSTs a JSON-RPC request to the session endpoint and waits for the matching `message`
    /// event on the SSE stream (also accepting an inline JSON-RPC response on `200 OK`).
    pub(super) async fn send_request(&self, id: u64, message: &Value) -> Result<Value, AppError> {
        let (sender, receiver) = oneshot::channel();
        {
            let mut pending = lock(&self.shared.pending);
            // Checked under lock: the reader clears `alive` before draining `pending`.
            if !self.shared.alive.load(Ordering::SeqCst) {
                return Err(self.shared.closed());
            }
            pending.insert(id, sender);
        }
        let _guard = PendingGuard {
            shared: &self.shared,
            id,
        };

        let mut response = self.post(message).await?;
        let status = response.status();
        if !status.is_success() {
            let body = read_error_body(&mut response).await;
            return Err(status_error(
                status,
                response.headers(),
                (!body.is_empty()).then_some(body.as_str()),
            ));
        }

        // Standard 2024-11-05 servers return `202 Accepted` and deliver the response over SSE;
        // tolerate servers that return the matching JSON-RPC response directly on `200 OK`.
        if status == StatusCode::OK
            && response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("application/json"))
            && let Some(inline) = read_inline_json_response(&mut response, id).await?
        {
            return Ok(inline);
        }

        receiver.await.map_err(|_| self.shared.closed())
    }

    /// POSTs a JSON-RPC notification to the session endpoint.
    pub(super) async fn send_notification(&self, message: &Value) -> Result<(), AppError> {
        if !self.shared.alive.load(Ordering::SeqCst) {
            return Err(self.shared.closed());
        }
        let mut response = self.post(message).await?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            let body = read_error_body(&mut response).await;
            Err(status_error(
                status,
                response.headers(),
                (!body.is_empty()).then_some(body.as_str()),
            ))
        }
    }

    /// Whether the underlying SSE GET stream is still open.
    pub(super) fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::SeqCst)
    }

    /// Aborts the background SSE reader task and wakes all pending requests.
    pub(super) fn shutdown(&self) {
        self.shared.alive.store(false, Ordering::SeqCst);
        if let Some(handle) = lock(&self.reader).take() {
            handle.abort();
        }
        if let Some(handle) = lock(&self.reply_worker).take() {
            handle.abort();
        }
        lock(&self.shared.pending).clear();
    }
}

impl Drop for SseTransport {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn read_inline_json_response(
    response: &mut reqwest::Response,
    id: u64,
) -> Result<Option<Value>, AppError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        AppError::network(format!(
            "Failed to read MCP SSE POST response: {}",
            error.without_url()
        ))
    })? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(AppError::network("MCP server response is over 16 MiB"));
        }
        body.extend_from_slice(&chunk);
    }
    if body.is_empty() {
        return Ok(None);
    }
    Ok(serde_json::from_slice::<Value>(&body)
        .ok()
        .filter(|value| value.get("method").is_none() && value.get("id") == Some(&Value::from(id))))
}

async fn read_loop(
    shared: &SseShared,
    reply_tx: mpsc::Sender<Vec<u8>>,
    mut response: reqwest::Response,
    mut parser: SseParser,
    initial_events: Vec<SseEvent>,
    log: Option<LogSink>,
) {
    if handle_events(shared, &reply_tx, initial_events).is_err() {
        close_shared(shared, log.as_ref());
        return;
    }
    loop {
        let (events, ended) = match response.chunk().await {
            Ok(Some(chunk)) => (parser.feed(&chunk), false),
            Ok(None) => (parser.finish(), true),
            Err(error) => {
                *lock(&shared.failure) = Some(AppError::network(format!(
                    "Failed to read MCP SSE stream: {}",
                    error.without_url()
                )));
                break;
            }
        };
        if handle_events(shared, &reply_tx, events).is_err() || ended {
            break;
        }
    }
    close_shared(shared, log.as_ref());
}

async fn reply_loop(
    mut rx: mpsc::Receiver<Vec<u8>>,
    client: reqwest::Client,
    post_url: url::Url,
    headers: HeaderMap,
) {
    let mut in_flight = JoinSet::new();
    while let Some(body) = rx.recv().await {
        while in_flight.try_join_next().is_some() {}
        if in_flight.len() >= MAX_CONCURRENT_REPLIES {
            let _ = in_flight.join_next().await;
        }
        let request = client
            .post(post_url.clone())
            .headers(headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(body);
        in_flight.spawn(async move {
            let _ = tokio::time::timeout(REPLY_TIMEOUT, request.send()).await;
        });
    }
    // On clean channel close wait for started replies; when aborted by `read_loop` exit or
    // `shutdown()`, dropping `in_flight` aborts every in-flight POST task immediately.
    while in_flight.join_next().await.is_some() {}
}

fn handle_events(
    shared: &SseShared,
    reply_tx: &mpsc::Sender<Vec<u8>>,
    events: Vec<SseEvent>,
) -> Result<(), ()> {
    for event in events {
        if event.event.as_deref() == Some(OVERFLOW_EVENT) {
            *lock(&shared.failure) = Some(AppError::network(format!(
                "MCP SSE event stream rejected: {}",
                event.data
            )));
            return Err(());
        }
        // Per MCP 2024-11-05, JSON-RPC payloads arrive as `message` (or default unnamed) events.
        if !event.event.as_deref().is_none_or(|name| name == "message") {
            continue;
        }
        let data = event.data.trim();
        if data.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        route(shared, reply_tx, message)?;
    }
    Ok(())
}

fn route(shared: &SseShared, reply_tx: &mpsc::Sender<Vec<u8>>, message: Value) -> Result<(), ()> {
    let method = message.get("method").and_then(Value::as_str);
    let id = message.get("id");
    match (method, id) {
        (Some(method), Some(id)) => {
            let reply = if method == "ping" {
                json!({"jsonrpc": "2.0", "id": id, "result": {}})
            } else {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("Method not found: {method}")},
                })
            };
            let Ok(body) = serde_json::to_vec(&reply) else {
                return Ok(());
            };
            if reply_tx.try_send(body).is_err() {
                *lock(&shared.failure) = Some(AppError::network(
                    "MCP SSE server sent too many concurrent requests",
                ));
                return Err(());
            }
        }
        (None, Some(id)) => {
            if let Some(id) = id.as_u64()
                && let Some(sender) = lock(&shared.pending).remove(&id)
            {
                let _ = sender.send(message);
            }
        }
        (Some(_), None) => shared.signals.notice(&message),
        (None, None) => {}
    }
    Ok(())
}

fn close_shared(shared: &SseShared, log: Option<&LogSink>) {
    shared.alive.store(false, Ordering::SeqCst);
    lock(&shared.pending).clear();
    if let Some(log) = log {
        let reason = lock(&shared.failure)
            .as_ref()
            .map(|e| e.message().to_owned());
        match reason {
            Some(reason) => log(format!("[spanbay] SSE stream closed: {reason}")),
            None => log("[spanbay] SSE stream closed".to_owned()),
        }
    }
}
