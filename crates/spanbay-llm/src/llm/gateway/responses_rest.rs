//! The OpenAI Responses endpoints besides `POST /v1/responses`, and the bindings that route
//! follow-ups to the key that created a response.
//!
//! Single responsibility: a stored response lives in one upstream account. A same-protocol
//! Responses passthrough that the upstream stores (`store` not `false`, or `background`) records
//! response id → (provider, key, upstream model) for the calling client in the bounded in-memory
//! `bindings` book. A later `previous_response_id` (in `POST /v1/responses`,
//! `/v1/responses/compact` and `/v1/responses/input_tokens`) is then planned on exactly that key,
//! with no failover to another key or model, and the by-id calls (`GET`/`DELETE
//! /v1/responses/{id}`, `POST /v1/responses/{id}/cancel`, `GET /v1/responses/{id}/input_items`)
//! go there verbatim (`bindings`); an unknown id answers 404. By-id calls and counts spend
//! nothing: no log row, no health record. `POST /v1/responses/input_tokens` asks a Responses
//! target and falls back to SpanBay's estimate. Conversations and the WebSocket mode are refused
//! by name (`errors::not_served`, docs/architecture.md §8).

use std::time::Duration;

use bytes::Bytes;
use hyper::{Method, Response};
use serde_json::{Value, json};

use crate::llm::adapters::codec;
use crate::llm::hub::HubEvent;
use crate::llm::router::{RequestNeeds, Target};
use crate::llm::upstream::{Call, parse_json, read_body, remaining_timeout, send_measured_bytes};
use crate::llm::wire::Protocol;

use super::bindings;
use super::calls::forwarded;
use super::chat::Inbound;
use super::errors::error_response;
use super::handlers::ESTIMATE_HEADER;
use super::reply::bytes_response;
use super::server::{Context, GatewayBody};

/// Responses protocol only.
const RESPONSES: &[Protocol] = &[Protocol::OpenaiResponses];

/// Whole-request timeout of a by-id call.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// Whole-request timeout of an upstream token count; a slower one gives way to the estimate.
const COUNT_TIMEOUT: Duration = Duration::from_secs(30);

/// A Responses call other than creating a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ResponsesCall {
    /// `POST /v1/responses/compact`.
    Compact,
    /// `POST /v1/responses/input_tokens`.
    InputTokens,
    /// A call about one stored response.
    ById { action: ById, id: String },
    /// An endpoint the gateway answers with an explicit error.
    Unsupported(Unsupported),
}

/// What a by-id call does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ById {
    /// `GET /v1/responses/{id}` (a stream with `?stream=true`).
    Retrieve,
    /// `DELETE /v1/responses/{id}`.
    Delete,
    /// `POST /v1/responses/{id}/cancel`.
    Cancel,
    /// `GET /v1/responses/{id}/input_items`.
    InputItems,
}

/// An endpoint the gateway does not serve, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unsupported {
    /// `GET /v1/responses` (the WebSocket mode).
    WebSocket,
    /// `/v1/conversations…`.
    Conversations,
}

impl Unsupported {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::WebSocket => {
                "The SpanBay gateway does not offer the Responses WebSocket mode: send \
                 POST /v1/responses (with \"stream\": true for events)."
            }
            Self::Conversations => {
                "The SpanBay gateway does not route the Conversations API: a conversation lives \
                 in one upstream account the gateway cannot choose without a model. Send the \
                 history in `input` or chain turns with `previous_response_id`."
            }
        }
    }
}

/// Whether `id` can be put in an upstream path as it is.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The call for a method and path (trailing `/` already trimmed); `None` for any other path.
pub(super) fn route(method: &Method, path: &str) -> Option<ResponsesCall> {
    if path == "/v1/conversations" || path.starts_with("/v1/conversations/") {
        return Some(ResponsesCall::Unsupported(Unsupported::Conversations));
    }
    if path == "/v1/responses" {
        return (method == Method::GET)
            .then_some(ResponsesCall::Unsupported(Unsupported::WebSocket));
    }
    let rest = path.strip_prefix("/v1/responses/")?;
    let post = method == Method::POST;
    let get = method == Method::GET;
    let by_id = |action: ById, id: &str| {
        valid_id(id).then(|| ResponsesCall::ById {
            action,
            id: id.to_owned(),
        })
    };
    match rest.split_once('/') {
        None if post && rest == "compact" => Some(ResponsesCall::Compact),
        None if post && rest == "input_tokens" => Some(ResponsesCall::InputTokens),
        None if get => by_id(ById::Retrieve, rest),
        None if method == Method::DELETE => by_id(ById::Delete, rest),
        Some((id, "cancel")) if post => by_id(ById::Cancel, id),
        Some((id, "input_items")) if get => by_id(ById::InputItems, id),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------ bindings

/// `(provider id, key id, upstream model)`: the one key a follow-up goes to.
pub(super) type Pinned = (String, String, String);

/// The key that stored response `id` for the calling client; `None` when unknown (another
/// client's, forgotten, or made before a restart).
fn pinned(context: &Context, id: &str) -> Option<Pinned> {
    let binding = context.shared.responses.lookup(context, id)?;
    Some((binding.provider_id, binding.key_id, binding.model))
}

/// The pin of a Responses request body that continues a stored response
/// (`previous_response_id`), when this gateway created it for the same client.
pub(super) fn pin_for(context: &Context, json: &Value) -> Option<Pinned> {
    pinned(context, json.get("previous_response_id")?.as_str()?)
}

/// Whether the upstream stores the response a request creates: only a stored one can be
/// continued or fetched by id, so only it is bound.
fn stored(json: &Value) -> bool {
    json.get("store").and_then(Value::as_bool) != Some(false)
        || json.get("background").and_then(Value::as_bool) == Some(true)
}

/// Records that `target` created response `id` for the calling client.
fn bind(context: &Context, id: &str, target: &Target) {
    if valid_id(id) {
        context.shared.responses.bind(context, id, target);
    }
}

/// Binds the response of a same-protocol Responses passthrough answered as one JSON body.
pub(super) fn bind_json(context: &Context, inbound: &Inbound, target: &Target, body: &[u8]) {
    #[derive(serde::Deserialize)]
    struct Head {
        id: String,
    }
    if !stored(&inbound.json) {
        return;
    }
    if let Ok(head) = serde_json::from_slice::<Head>(body) {
        bind(context, &head.id, target);
    }
}

/// Binds the response of a same-protocol Responses passthrough stream by the id its
/// `response.created` event names (among the events read before the stream was committed).
pub(super) fn bind_stream<'a>(
    context: &Context,
    inbound: &Inbound,
    target: &Target,
    events: impl IntoIterator<Item = &'a HubEvent>,
) {
    if !stored(&inbound.json) {
        return;
    }
    let id = events.into_iter().find_map(|event| match event {
        HubEvent::Start { id, .. } if !id.is_empty() => Some(id.as_str()),
        _ => None,
    });
    if let Some(id) = id {
        bind(context, id, target);
    }
}

// ----------------------------------------------------------------------------------- endpoints

/// The URL of `suffix` under the target's Responses endpoint (`…/v1/responses` →
/// `…/v1/responses/compact`), keeping the endpoint's own query and adding `query`.
fn responses_url(target: &Target, suffix: &str, query: Option<&str>) -> Option<String> {
    target.endpoint(Protocol::OpenaiResponses)?;
    let url = target.url(Protocol::OpenaiResponses, false).ok()?;
    let (address, own) = match url.split_once('?') {
        Some((address, own)) => (address, Some(own)),
        None => (url.as_str(), None),
    };
    let mut out = format!("{}{suffix}", address.trim_end_matches('/'));
    let queries: Vec<&str> = own
        .into_iter()
        .chain(query)
        .filter(|q| !q.is_empty())
        .collect();
    if !queries.is_empty() {
        out.push('?');
        out.push_str(&queries.join("&"));
    }
    Some(out)
}

/// Answers a call that needs no request body: the by-id calls. `None` for the calls that carry a
/// body (they go through the body pipeline) and the refused ones (answered before the token).
pub(super) async fn without_body(
    context: &Context,
    call: &ResponsesCall,
    query: Option<&str>,
) -> Option<Response<GatewayBody>> {
    match call {
        ResponsesCall::Compact | ResponsesCall::InputTokens | ResponsesCall::Unsupported(_) => None,
        ResponsesCall::ById { action, id } => Some(by_id(context, *action, id, query).await),
    }
}

/// A by-id call, forwarded verbatim to the key that stored the response.
async fn by_id(
    context: &Context,
    action: ById,
    id: &str,
    query: Option<&str>,
) -> Response<GatewayBody> {
    let Some(binding) = context.shared.responses.lookup(context, id) else {
        return bindings::unknown(None, id);
    };
    let target = match bindings::bound_target(context, &binding, RESPONSES, None).await {
        Ok(target) => target,
        Err(response) => return response,
    };
    let (method, suffix, query) = match action {
        ById::Retrieve => (Method::GET, format!("/{id}"), query),
        ById::Delete => (Method::DELETE, format!("/{id}"), None),
        ById::Cancel => (Method::POST, format!("/{id}/cancel"), None),
        ById::InputItems => (Method::GET, format!("/{id}/input_items"), query),
    };
    let query = bindings::upstream_query(query);
    let Some(url) = responses_url(&target, &suffix, query.as_deref()) else {
        return bindings::unknown(None, id);
    };
    // `GET /v1/responses/{id}?stream=true` resumes a background response's event stream.
    let stream = action == ById::Retrieve
        && query
            .as_deref()
            .is_some_and(|query| query.split('&').any(|pair| pair == "stream=true"));
    let null = Value::Null;
    let call = Call {
        runtime: &context.llm,
        target: &target,
        protocol: Protocol::OpenaiResponses,
        stream,
        url: Some(&url),
        body: &null,
        timeout: REQUEST_TIMEOUT,
        cancel: None,
    };
    let body = (method == Method::POST).then(Bytes::new);
    match bindings::send(context, &call, &method, body, None).await {
        Ok(response) => {
            if action == ById::Delete {
                context.shared.responses.remove(context, id);
            }
            bindings::relayed(response)
        }
        Err(response) => response,
    }
}

/// `POST /v1/responses/input_tokens`: the count of the first Responses target of the model (or
/// of the pinned key, for a `previous_response_id`) that answers it, else SpanBay's estimate,
/// marked as one. Like the Messages count it spends nothing: no log row, no health record.
pub(super) async fn input_tokens(context: &Context, inbound: &Inbound) -> Response<GatewayBody> {
    if let Some(answer) = upstream_count(context, inbound).await {
        return answer;
    }
    if inbound.pin.is_some() {
        // The count needs the stored conversation, which only its upstream can see.
        return error_response(
            None,
            502,
            "the upstream that stored `previous_response_id` did not count the input",
            "api_error",
        );
    }
    let Some(codec) = codec(Protocol::OpenaiResponses) else {
        return error_response(None, 500, "no codec for this endpoint", "api_error");
    };
    let request = match codec.decode_request(&inbound.json, &inbound.hint) {
        Ok(request) => request,
        Err(error) => {
            return error_response(
                None,
                super::server::status_of(&error),
                error.message(),
                "invalid_request_error",
            );
        }
    };
    let count = super::handlers::estimate_tokens(&request);
    let mut response = super::server::json(
        200,
        &json!({"object": "response.input_tokens", "input_tokens": count}),
    );
    response.headers_mut().insert(
        ESTIMATE_HEADER,
        hyper::header::HeaderValue::from_static("1"),
    );
    response
}

/// The first upstream answer with an `input_tokens` count, at most as many targets as the
/// failover attempt budget; `None` when none answered.
async fn upstream_count(context: &Context, inbound: &Inbound) -> Option<Response<GatewayBody>> {
    let targets: Vec<Target> = match (&inbound.pin, &inbound.pin_key) {
        (Some((provider, model)), Some(key)) => {
            vec![bindings::pinned_target(context, provider, key, model, RESPONSES).await?]
        }
        _ => {
            let snapshot = context.llm.snapshot().await.ok()?;
            let identity = context.identity();
            let scope = |name: &str| identity.allows(name);
            let needs = RequestNeeds {
                endpoints: &[Protocol::OpenaiResponses],
                ..RequestNeeds::default()
            };
            snapshot
                .plan_explained(
                    &inbound.route_name(),
                    &needs,
                    Some(&scope),
                    &context.llm.health,
                    &context.llm.keys,
                )
                .ok()?
                .groups
                .into_iter()
                .flat_map(|group| group.targets)
                .take(context.shared.failover().max_attempts.max(1))
                .collect()
        }
    };
    let null = Value::Null;
    for target in &targets {
        let Some(url) = responses_url(target, "/input_tokens", None) else {
            continue;
        };
        let call = Call {
            runtime: &context.llm,
            target,
            protocol: Protocol::OpenaiResponses,
            stream: false,
            url: Some(&url),
            body: &null,
            timeout: COUNT_TIMEOUT,
            cancel: inbound.cancel.as_ref(),
        };
        let (Ok(response), meta) = send_measured_bytes(
            &call,
            forwarded(inbound, Protocol::OpenaiResponses, &target.model),
        )
        .await
        else {
            continue;
        };
        let Ok(raw) = read_body(
            response,
            remaining_timeout(COUNT_TIMEOUT, meta.started()),
            inbound.cancel.as_ref(),
        )
        .await
        else {
            continue;
        };
        if parse_json(&raw).is_ok_and(|json| json.get("input_tokens").is_some_and(Value::is_u64)) {
            return Some(bytes_response(200, "application/json", raw));
        }
    }
    None
}

#[cfg(test)]
#[path = "responses_rest_tests.rs"]
mod tests;
