//! Which provider key made a server-side resource (a Gemini batch or cached content, an
//! Anthropic batch or file, a stored OpenAI chat completion or response), and the follow-up calls
//! that must reach that same key, only for the client that made it.
//!
//! A bounded in-memory map per protocol (in `Shared`, forgotten on
//! restart), and the one way every protocol forwards a call on a bound resource: the pinned
//! target, the client's query without its `key=` gateway token, the upstream answer relayed as it
//! comes (status, content type, length), the same protocol-shaped errors for an unknown id (404),
//! a key that is gone (503) and an upstream failure (redacted, 502/504). Follow-ups spend
//! nothing: no log row, no health record.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt};
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Frame;
use hyper::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use hyper::{Method, Response, StatusCode};

use crate::llm::router::{RequestNeeds, Target};
use crate::llm::upstream::{AttemptError, Call, send_measured_method};
use crate::llm::wire::Protocol;

use super::errors::{error_response, not_found_kind};
use super::reply::upstream_error;
use super::server::{Context, GatewayBody};

/// Resources remembered at once per protocol; the oldest is forgotten first.
pub(super) const MAX_BINDINGS: usize = 4096;

/// Which provider key made a resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub(super) provider_id: String,
    pub(super) key_id: String,
    pub(super) model: String,
}

/// The client that made a resource (`None` for an anonymous caller) and its upstream name or id:
/// two clients' resources never share an entry, even when their upstreams hand out the same id.
type Owned = (Option<String>, String);

/// The resources this gateway made, by client and upstream name or id: at most
/// [`MAX_BINDINGS`], oldest forgotten first.
#[derive(Debug, Default)]
pub(super) struct Bindings {
    inner: Mutex<(HashMap<Owned, Binding>, VecDeque<Owned>)>,
}

impl Bindings {
    fn insert(&self, client: Option<String>, name: String, binding: Binding) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let (map, order) = &mut *guard;
        let owned = (client, name);
        if map.insert(owned.clone(), binding).is_none() {
            order.push_back(owned);
            if order.len() > MAX_BINDINGS
                && let Some(oldest) = order.pop_front()
            {
                map.remove(&oldest);
            }
        }
    }

    fn get(&self, client: Option<String>, name: &str) -> Option<Binding> {
        let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.0.get(&(client, name.to_owned())).cloned()
    }

    fn forget(&self, client: Option<String>, name: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let (map, order) = &mut *guard;
        let owned = (client, name.to_owned());
        if map.remove(&owned).is_some() {
            order.retain(|known| *known != owned);
        }
    }

    /// Records that `target` made resource `name` for the calling client.
    pub(super) fn bind(&self, context: &Context, name: &str, target: &Target) {
        let binding = Binding {
            provider_id: target.provider_id.clone(),
            key_id: target.key_id.clone(),
            model: target.model.clone(),
        };
        self.insert(caller(context), name.to_owned(), binding);
    }

    /// The binding of `name` when the calling client made it; `None` for another client's, a
    /// forgotten one or one made before a restart.
    pub(super) fn lookup(&self, context: &Context, name: &str) -> Option<Binding> {
        self.get(caller(context), name)
    }

    /// Forgets the calling client's `name` (its resource was deleted upstream).
    pub(super) fn remove(&self, context: &Context, name: &str) {
        self.forget(caller(context), name);
    }
}

/// The calling client's id, `None` when anonymous.
fn caller(context: &Context) -> Option<String> {
    context.identity().client().map(|client| client.id.clone())
}

/// The one target of a pinned key and model that speaks one of `endpoints`, still routable.
pub(super) async fn pinned_target(
    context: &Context,
    provider_id: &str,
    key_id: &str,
    model: &str,
    endpoints: &'static [Protocol],
) -> Option<Target> {
    let snapshot = context.llm.snapshot().await.ok()?;
    let needs = RequestNeeds {
        endpoints,
        ..RequestNeeds::default()
    };
    snapshot
        .plan_pinned_explained(
            provider_id,
            Some(key_id),
            model,
            &needs,
            &context.llm.health,
            &context.llm.keys,
        )
        .ok()?
        .groups
        .into_iter()
        .flat_map(|group| group.targets)
        .next()
}

/// [`pinned_target`] of a binding, or the protocol-shaped 503 of a key that is gone.
pub(super) async fn bound_target(
    context: &Context,
    binding: &Binding,
    endpoints: &'static [Protocol],
    family: Option<Protocol>,
) -> Result<Target, Response<GatewayBody>> {
    pinned_target(
        context,
        &binding.provider_id,
        &binding.key_id,
        &binding.model,
        endpoints,
    )
    .await
    .ok_or_else(|| {
        error_response(
            family,
            503,
            "the provider key that made this resource is no longer available",
            "api_error",
        )
    })
}

/// The protocol-shaped 404 of a resource name this gateway holds no binding for: never a guess
/// at a key.
pub(super) fn unknown(family: Option<Protocol>, name: &str) -> Response<GatewayBody> {
    error_response(
        family,
        404,
        &format!(
            "'{name}' is unknown to this SpanBay gateway: it reaches only the resources it made \
             for this client since it started"
        ),
        not_found_kind(family),
    )
}

/// The client's query as an upstream may see it: without `key=`, which carries the client's
/// gateway token (`auth::presented_token` accepts it on every route).
pub(super) fn upstream_query(query: Option<&str>) -> Option<String> {
    let query = query.filter(|query| !query.is_empty())?;
    let kept = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(
            url::form_urlencoded::parse(query.as_bytes()).filter(|(name, _)| name != "key"),
        )
        .finish();
    (!kept.is_empty()).then_some(kept)
}

/// `url` with `query` (already stripped by [`upstream_query`]) appended to its own.
pub(super) fn with_query(mut url: String, query: Option<&str>) -> String {
    if let Some(query) = query.filter(|query| !query.is_empty()) {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(query);
    }
    url
}

/// Sends a follow-up as the client made it (`method`, `body`): the 2xx answer still unread, or
/// the client's error response (the upstream's own error body, redacted, keeps its status).
pub(super) async fn send(
    context: &Context,
    call: &Call<'_>,
    method: &Method,
    body: Option<Bytes>,
    family: Option<Protocol>,
) -> Result<reqwest::Response, Response<GatewayBody>> {
    let method =
        reqwest::Method::from_bytes(method.as_str().as_bytes()).unwrap_or(reqwest::Method::GET);
    let (sent, _) = send_measured_method(call, method, body).await;
    match sent {
        Ok(response) => Ok(response),
        Err(AttemptError::Status { status, body, .. }) => Err(upstream_error(
            status,
            &super::ending::redacted(context, &body).await,
        )),
        Err(AttemptError::Timeout) => Err(error_response(
            family,
            504,
            "the upstream did not answer in time",
            "timeout_error",
        )),
        Err(error) => {
            let text = super::ending::redacted(context, &error.message()).await;
            Err(error_response(family, 502, &text, "api_error"))
        }
    }
}

/// Per-chunk idle limit for relayed pass-through bodies (file contents, batch results, resumed
/// event streams), matching the default stream idle timeout so stalled sockets do not hang.
const RELAY_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Whether `id` can be placed in an upstream resource path verbatim.
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn relay_frames<E>(
    stream: BoxStream<'static, Result<Bytes, E>>,
    idle_timeout: Duration,
) -> impl Stream<Item = Result<Frame<Bytes>, Infallible>> + Send + 'static
where
    E: Send + 'static,
{
    futures_util::stream::unfold(stream, move |mut stream| async move {
        match tokio::time::timeout(idle_timeout, stream.next()).await {
            Ok(Some(Ok(bytes))) => Some((Ok(Frame::data(bytes)), stream)),
            Ok(Some(Err(_))) | Ok(None) | Err(_) => None,
        }
    })
}

/// The upstream's answer relayed to the client as it arrives (batch results, file contents and
/// resumed event streams may be large or long), with its status, content type and length; a
/// transfer error or idle timeout ends the body, so a client that checks the length sees the cut.
pub(super) fn relayed(upstream: reqwest::Response) -> Response<GatewayBody> {
    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let content_type = upstream.headers().get(CONTENT_TYPE).cloned();
    let length = upstream.headers().get(CONTENT_LENGTH).cloned();
    let frames = relay_frames(upstream.bytes_stream().boxed(), RELAY_IDLE_TIMEOUT);
    let mut response = Response::new(StreamBody::new(frames).boxed_unsync());
    *response.status_mut() = status;
    let headers = response.headers_mut();
    let event_stream = content_type
        .as_ref()
        .is_some_and(|value| value.as_bytes().starts_with(b"text/event-stream"));
    headers.insert(
        CONTENT_TYPE,
        content_type.unwrap_or_else(|| HeaderValue::from_static("application/json")),
    );
    if event_stream {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    if let Some(length) = length {
        headers.insert(CONTENT_LENGTH, length);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(key_id: &str) -> Binding {
        Binding {
            provider_id: "p".into(),
            key_id: key_id.into(),
            model: "m".into(),
        }
    }

    fn client(id: &str) -> Option<String> {
        Some(id.to_owned())
    }

    #[test]
    fn a_binding_answers_only_its_own_client_and_the_oldest_is_forgotten_first() {
        let bindings = Bindings::default();
        bindings.insert(client("cl_1"), "cachedContents/a".into(), binding("k1"));
        assert!(bindings.get(client("cl_1"), "cachedContents/a").is_some());
        assert!(bindings.get(client("cl_2"), "cachedContents/a").is_none());
        assert!(bindings.get(None, "cachedContents/a").is_none());
        for index in 0..MAX_BINDINGS {
            bindings.insert(None, format!("batches/{index}"), binding("k"));
        }
        assert!(bindings.get(client("cl_1"), "cachedContents/a").is_none());
        assert!(bindings.get(None, "batches/0").is_some());
        bindings.forget(None, "batches/0");
        assert!(bindings.get(None, "batches/0").is_none());
    }

    #[test]
    fn the_same_id_from_two_clients_keeps_both_bindings() {
        let bindings = Bindings::default();
        bindings.insert(client("cl_1"), "file_1".into(), binding("k1"));
        bindings.insert(client("cl_2"), "file_1".into(), binding("k2"));
        assert_eq!(bindings.get(client("cl_1"), "file_1"), Some(binding("k1")));
        assert_eq!(bindings.get(client("cl_2"), "file_1"), Some(binding("k2")));
    }

    #[test]
    fn the_gateway_token_in_key_never_reaches_an_upstream_query() {
        assert_eq!(
            upstream_query(Some("key=pd_secret&limit=2&order=asc")).as_deref(),
            Some("limit=2&order=asc")
        );
        assert_eq!(upstream_query(Some("key=pd_secret")), None);
        assert_eq!(upstream_query(None), None);
        assert_eq!(
            with_query("https://u/v1/x?api-version=1".into(), Some("limit=2")),
            "https://u/v1/x?api-version=1&limit=2"
        );
    }

    #[test]
    fn valid_id_rejects_empty_oversized_or_path_characters() {
        assert!(valid_id("resp_01-AZ"));
        assert!(!valid_id(""));
        assert!(!valid_id("a.b"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(&"x".repeat(257)));
    }

    #[tokio::test(start_paused = true)]
    async fn relay_frames_ends_cleanly_on_error_and_idle_timeout() {
        let with_err = futures_util::stream::iter([
            Ok(Bytes::from_static(b"a")),
            Err("boom"),
            Ok(Bytes::from_static(b"b")),
        ])
        .boxed();
        let collected: Vec<Bytes> = relay_frames(with_err, RELAY_IDLE_TIMEOUT)
            .filter_map(|res| std::future::ready(res.ok().and_then(|f| f.into_data().ok())))
            .collect()
            .await;
        assert_eq!(collected, vec![Bytes::from_static(b"a")]);

        let stalled = futures_util::stream::unfold(0u8, |state| async move {
            if state == 0 {
                Some((Ok::<Bytes, ()>(Bytes::from_static(b"first")), 1))
            } else {
                std::future::pending().await
            }
        })
        .boxed();
        let start = tokio::time::Instant::now();
        let collected: Vec<Bytes> = relay_frames(stalled, RELAY_IDLE_TIMEOUT)
            .filter_map(|res| std::future::ready(res.ok().and_then(|f| f.into_data().ok())))
            .collect()
            .await;
        assert_eq!(collected, vec![Bytes::from_static(b"first")]);
        assert!(start.elapsed() >= RELAY_IDLE_TIMEOUT);
    }
}
