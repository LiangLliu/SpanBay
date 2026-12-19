//! Anthropic's REST surface beyond `/v1/messages`: `models.retrieve`, message batches and the
//! Files API.
//!
//! Route these paths and forward them as they are to a target that speaks
//! Messages. A batch or a file lives in the workspace of the API key that made it, so the
//! `anthropic` bindings remember which provider key made each one: every follow-up goes to that
//! key, and so does a `/v1/messages` or batch that names a remembered `file_id` (`bindings`).
//! Lists cannot span provider keys and, like the endpoints the gateway does not serve, are refused
//! by name (`errors::not_served`). `/v1/models/{id}` and `/v1/files` are also OpenAI paths: they
//! count as Anthropic's only with an `anthropic-version` header, which every Anthropic SDK sends.
//! Follow-ups and uploads spend nothing: no log row, no health record (like the token counts).

use std::time::Duration;

use bytes::Bytes;
use hyper::header::CONTENT_TYPE;
use hyper::http::request::Parts;
use hyper::{Method, Response};
use serde_json::Value;

use crate::llm::router::{RequestNeeds, Target};
use crate::llm::upstream::{AttemptError, Call, read_body};
use crate::llm::wire::Protocol;

use super::bindings::{self, Binding};
use super::calls::sibling_url;
use super::chat::{with_client_headers, with_headers};
use super::errors::error_response;
use super::fields::BETA_HEADER;
use super::handlers::{Route, percent_decode};
use super::server::{Context, GatewayBody};

/// The header every Anthropic SDK sends; it claims the paths Anthropic shares with OpenAI.
const VERSION_HEADER: &str = "anthropic-version";
/// Whole-request timeout of a forwarded call, body included (downloads stream within it).
const REST_TIMEOUT: Duration = Duration::from_secs(300);
/// Deepest nesting searched for a `file_id` (message -> tool_result -> document -> source).
const MAX_FILE_ID_DEPTH: usize = 16;
/// Messages protocol only.
const MESSAGES: &[Protocol] = &[Protocol::AnthropicMessages];

const LISTS: &str = "The SpanBay gateway cannot list Anthropic message batches or files across \
                     provider keys; read each one by the id its create call returned.";
const OTHER: &str = "The SpanBay gateway serves the Anthropic Messages API (messages, token \
                     counts, models, message batches and files) only; this endpoint (agents, \
                     sessions, environments, skills, memory stores, Admin API and the other beta \
                     resources) is not forwarded.";

/// A Messages-family resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// `/v1/messages/batches/{id}`.
    Batch,
    /// `/v1/files/{id}`.
    File,
}

/// What follows the id in a follow-up path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tail {
    None,
    /// `POST …/cancel` (batches).
    Cancel,
    /// `GET …/results` (batches, JSONL).
    Results,
    /// `GET …/content` (files).
    Content,
}

impl Tail {
    fn suffix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Cancel => "/cancel",
            Self::Results => "/results",
            Self::Content => "/content",
        }
    }
}

/// An Anthropic REST call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Rest {
    /// `GET /v1/models/{id}`, answered from the routing snapshot.
    Model(String),
    /// `POST /v1/messages/batches`, planned by the model of its requests.
    CreateBatch,
    /// `POST /v1/files` (multipart).
    UploadFile,
    /// A call on a batch or file this gateway made, forwarded to the key that made it.
    Bound {
        kind: Kind,
        method: Method,
        id: String,
        tail: Tail,
    },
    /// An endpoint the gateway refuses by name (`errors::not_served`); the text says why.
    Unsupported(&'static str),
}

impl Rest {
    /// Whether the call can spend (a batch runs requests); the client's limits apply to it.
    pub(super) fn spends(&self) -> bool {
        matches!(self, Self::CreateBatch)
    }

    /// Whether the call is answered from its head alone (everything but creating a resource).
    pub(super) fn without_body(&self) -> bool {
        !matches!(self, Self::CreateBatch | Self::UploadFile)
    }
}

/// Whether the request names an Anthropic API version (an Anthropic SDK made it).
fn versioned(parts: &Parts) -> bool {
    parts.headers.contains_key(VERSION_HEADER)
}

/// The Anthropic route of the request, or `None` when the path is none the gateway claims for
/// Anthropic (the other routes are tried next).
pub(super) fn route(parts: &Parts) -> Option<Route> {
    let path = parts.uri.path().trim_end_matches('/');
    let method = &parts.method;
    let bound = |kind, id: &str, tail| {
        Route::Anthropic(Rest::Bound {
            kind,
            method: method.clone(),
            id: percent_decode(id),
            tail,
        })
    };
    if let Some(rest) = path
        .strip_prefix("/v1/messages/batches")
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        let segments: Vec<&str> = rest.split('/').skip(1).collect();
        return Some(match (segments.as_slice(), method) {
            ([], &Method::POST) => Route::Anthropic(Rest::CreateBatch),
            ([], &Method::GET) => Route::Anthropic(Rest::Unsupported(LISTS)),
            ([id], &Method::GET | &Method::DELETE) => bound(Kind::Batch, id, Tail::None),
            ([id, "cancel"], &Method::POST) => bound(Kind::Batch, id, Tail::Cancel),
            ([id, "results"], &Method::GET) => bound(Kind::Batch, id, Tail::Results),
            _ => return None,
        });
    }
    if !versioned(parts) {
        return None;
    }
    if let Some(id) = path.strip_prefix("/v1/models/") {
        return (*method == Method::GET && !id.is_empty())
            .then(|| Route::Anthropic(Rest::Model(percent_decode(id))));
    }
    let rest = path
        .strip_prefix("/v1/files")
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))?;
    let segments: Vec<&str> = rest.split('/').skip(1).collect();
    Some(match (segments.as_slice(), method) {
        ([], &Method::POST) => Route::Anthropic(Rest::UploadFile),
        ([], &Method::GET) => Route::Anthropic(Rest::Unsupported(LISTS)),
        ([id], &Method::GET | &Method::DELETE) => bound(Kind::File, id, Tail::None),
        ([id, "content"], &Method::GET) => bound(Kind::File, id, Tail::Content),
        _ => return None,
    })
}

/// The refusal of a `/v1/…` path no route serves, for an Anthropic SDK (`None` otherwise: the
/// plain 404 stays).
pub(super) fn unsupported_route(parts: &Parts) -> Option<Route> {
    (versioned(parts) && parts.uri.path().starts_with("/v1/"))
        .then_some(Route::Anthropic(Rest::Unsupported(OTHER)))
}

/// Answers a call that needs no body: a model, a follow-up on a bound resource. `None` for the
/// calls that create a resource (they read their body first) and the refused ones (answered
/// before the token check).
pub(super) async fn without_body(
    context: &Context,
    rest: &Rest,
    parts: &Parts,
) -> Option<Response<GatewayBody>> {
    Some(match rest {
        Rest::Model(id) => {
            super::handlers::model_by_id(context, Some(Protocol::AnthropicMessages), id).await
        }
        Rest::Bound {
            kind,
            method,
            id,
            tail,
        } => follow_up(context, parts, *kind, method, id, *tail).await,
        Rest::CreateBatch | Rest::UploadFile | Rest::Unsupported(_) => return None,
    })
}

/// The upstream URL of `path` (`/messages/batches/…`, `/files/…`) next to the target's Messages
/// endpoint, with the client's query (minus its `key=` token) appended.
fn resource_url(target: &Target, path: &str, query: Option<&str>) -> Option<String> {
    let (_, url) = sibling_url(target, MESSAGES, path)?;
    Some(bindings::with_query(
        url,
        bindings::upstream_query(query).as_deref(),
    ))
}

/// `target` with the client's `anthropic-beta` merged in (the Files API needs its beta) and its
/// `anthropic-version`, plus `content_type` for a body that is not JSON.
fn client_target(target: &Target, parts: &Parts, content_type: Option<&str>) -> Target {
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    let target = with_client_headers(target, header(BETA_HEADER), header(VERSION_HEADER));
    match content_type {
        Some(content_type) => with_headers(
            &target,
            &[("content-type".to_owned(), content_type.to_owned())],
        ),
        None => target,
    }
}

/// One forwarded call to `url` on `target`.
fn call<'a>(context: &'a Context, target: &'a Target, url: &'a str) -> Call<'a> {
    Call {
        runtime: &context.llm,
        target,
        protocol: Protocol::AnthropicMessages,
        stream: false,
        url: Some(url),
        body: &Value::Null,
        timeout: REST_TIMEOUT,
        cancel: None,
    }
}

/// A call on a batch or file this gateway made for the caller, forwarded to the key that made it;
/// a successful `DELETE` forgets it.
async fn follow_up(
    context: &Context,
    parts: &Parts,
    kind: Kind,
    method: &Method,
    id: &str,
    tail: Tail,
) -> Response<GatewayBody> {
    let family = Some(Protocol::AnthropicMessages);
    if !bindings::valid_id(id) {
        return error_response(family, 400, "invalid resource id", "invalid_request_error");
    }
    let Some(binding) = context.shared.anthropic.lookup(context, id) else {
        return bindings::unknown(family, id);
    };
    let target = match bindings::bound_target(context, &binding, MESSAGES, family).await {
        Ok(target) => target,
        Err(response) => return response,
    };
    let root = match kind {
        Kind::Batch => "/messages/batches",
        Kind::File => "/files",
    };
    let path = format!("{root}/{id}{}", tail.suffix());
    let Some(url) = resource_url(&target, &path, parts.uri.query()) else {
        return bindings::unknown(family, id);
    };
    let target = client_target(&target, parts, None);
    let body = (*method == Method::POST).then(|| Bytes::from_static(b"{}"));
    match bindings::send(context, &call(context, &target, &url), method, body, family).await {
        Ok(response) => {
            if *method == Method::DELETE {
                context.shared.anthropic.remove(context, id);
            }
            bindings::relayed(response)
        }
        Err(response) => response,
    }
}

/// Remembers the resource an answer names (`id` of a batch or file) as made by `target`.
pub(super) fn remember(context: &Context, target: &Target, answer: &[u8]) {
    if let Some(id) = serde_json::from_slice::<Value>(answer)
        .ok()
        .and_then(|answer| answer.get("id")?.as_str().map(str::to_owned))
        .filter(|id| bindings::valid_id(id))
    {
        context.shared.anthropic.bind(context, &id, target);
    }
}

/// The one model every request of a batch names (`requests[].params.model`); the gateway plans a
/// batch as one call, so mixed models are the client's error.
pub(super) fn batch_model(json: &Value) -> Result<String, String> {
    let requests = json
        .get("requests")
        .and_then(Value::as_array)
        .filter(|requests| !requests.is_empty())
        .ok_or("`requests` must be a non-empty array")?;
    let mut model: Option<&str> = None;
    for request in requests {
        let named = request
            .pointer("/params/model")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or("every request needs `params.model`")?;
        match model {
            Some(first) if first != named => {
                return Err(
                    "the SpanBay gateway sends a batch to one model: split requests for different \
                     models into separate batches"
                        .to_owned(),
                );
            }
            _ => model = Some(named),
        }
    }
    model.map(str::to_owned).ok_or_else(String::new)
}

/// A batch body for `target`: every `params.model` names the target's model.
pub(super) fn batch_body(json: &Value, target: &Target) -> Bytes {
    let mut json = json.clone();
    let requests = json.get_mut("requests").and_then(Value::as_array_mut);
    for params in requests
        .into_iter()
        .flatten()
        .filter_map(|request| request.get_mut("params").and_then(Value::as_object_mut))
    {
        params.insert("model".to_owned(), Value::String(target.model.clone()));
    }
    Bytes::from(serde_json::to_vec(&json).unwrap_or_default())
}

/// The binding of the first `file_id` the body names that this gateway uploaded for the caller.
pub(super) fn bound_file(context: &Context, raw: &[u8], json: &Value) -> Option<Binding> {
    // A cheap scan first: almost no body names a file.
    memchr::memmem::find(raw, b"\"file_id\"")?;
    first_bound_file(json, MAX_FILE_ID_DEPTH, &|id| {
        context.shared.anthropic.lookup(context, id)
    })
}

fn first_bound_file(
    value: &Value,
    depth: usize,
    lookup: &dyn Fn(&str) -> Option<Binding>,
) -> Option<Binding> {
    if depth == 0 {
        return None;
    }
    match value {
        Value::Object(object) => object
            .get("file_id")
            .and_then(Value::as_str)
            .and_then(lookup)
            .or_else(|| {
                object
                    .values()
                    .find_map(|inner| first_bound_file(inner, depth - 1, lookup))
            }),
        Value::Array(items) => items
            .iter()
            .find_map(|inner| first_bound_file(inner, depth - 1, lookup)),
        _ => None,
    }
}

/// The provider, key and model a `/v1/messages` call must use for an uploaded file it names:
/// the bound key, calling the model `requested` plans to on that provider. `None` when the body
/// names no such file, or the model has no target on the file's provider (the upstream then
/// reports the file missing, an honest answer).
pub(super) async fn file_pin(
    context: &Context,
    raw: &[u8],
    json: &Value,
    requested: &str,
) -> Option<(String, String, String)> {
    let binding = bound_file(context, raw, json)?;
    let snapshot = context.llm.snapshot().await.ok()?;
    let plan = {
        let identity = context.identity();
        let scope = |name: &str| identity.allows(name);
        let needs = RequestNeeds {
            endpoints: MESSAGES,
            ..RequestNeeds::default()
        };
        snapshot
            .plan_preview(
                requested,
                &needs,
                Some(&scope),
                &context.llm.health,
                &context.llm.keys,
            )
            .ok()?
    };
    let model = plan
        .groups
        .into_iter()
        .find(|group| group.provider_id == binding.provider_id)?
        .model;
    Some((binding.provider_id, binding.key_id, model))
}

/// `POST /v1/files`: the client's multipart body, forwarded to the first Messages target the
/// caller may use (its default model's, else the first listed one's); the file is remembered as
/// made by the key that took it. A transport failure or a server fault tries the next key.
pub(super) async fn upload(context: &Context, parts: &Parts, body: Bytes) -> Response<GatewayBody> {
    let family = Some(Protocol::AnthropicMessages);
    let Some(content_type) = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .filter(|value| super::multipart::boundary(value).is_some_and(|found| found.is_ok()))
    else {
        return error_response(
            family,
            400,
            "a file upload must be a multipart/form-data body with a boundary",
            "invalid_request_error",
        );
    };
    let targets = upload_targets(context).await;
    if targets.is_empty() {
        return error_response(
            family,
            404,
            "no Anthropic Messages provider is available to this client for file uploads",
            "not_found_error",
        );
    }
    let mut last = None;
    for target in targets
        .iter()
        .take(context.shared.failover().max_attempts.max(1))
    {
        let Some(url) = resource_url(target, "/files", parts.uri.query()) else {
            continue;
        };
        let forwarded = client_target(target, parts, Some(content_type));
        let upstream = call(context, &forwarded, &url);
        let sent = bindings::send(
            context,
            &upstream,
            &Method::POST,
            Some(body.clone()),
            family,
        )
        .await;
        match sent {
            Ok(response) => {
                let status = response.status().as_u16();
                let answer = match read_body(response, REST_TIMEOUT, None).await {
                    Ok(answer) => answer,
                    Err(AttemptError::Timeout) => {
                        return error_response(
                            family,
                            504,
                            "the upstream did not answer in time",
                            "timeout_error",
                        );
                    }
                    Err(error) => {
                        let text = super::ending::redacted(context, &error.message()).await;
                        return error_response(family, 502, &text, "api_error");
                    }
                };
                remember(context, target, &answer);
                return super::reply::bytes_response(status, "application/json", answer);
            }

            Err(response) => {
                let retry = response.status().is_server_error()
                    || matches!(response.status().as_u16(), 401 | 403 | 429);
                if !retry {
                    return response;
                }
                last = Some(response);
            }
        }
    }
    last.unwrap_or_else(|| {
        error_response(
            family,
            404,
            "no Anthropic Messages provider of this client has a Files API address",
            "not_found_error",
        )
    })
}

/// The targets an upload may go to, in order: those of the caller's default model, else of the
/// first listed Messages model the caller may use.
async fn upload_targets(context: &Context) -> Vec<Target> {
    let Ok(snapshot) = context.llm.snapshot().await else {
        return Vec::new();
    };
    let identity = context.identity();
    let scope = |name: &str| identity.allows(name);
    let needs = RequestNeeds {
        endpoints: MESSAGES,
        ..RequestNeeds::default()
    };
    let default = identity
        .client()
        .and_then(|client| client.default_model.clone());
    let listed = snapshot.listed_models_via(MESSAGES);
    default
        .into_iter()
        .chain(listed)
        .filter(|name| snapshot.allowed_by(name, &scope))
        .find_map(|name| {
            snapshot
                .plan_explained(
                    &name,
                    &needs,
                    Some(&scope),
                    &context.llm.health,
                    &context.llm.keys,
                )
                .ok()
        })
        .map(|plan| {
            plan.groups
                .into_iter()
                .flat_map(|group| group.targets)
                .filter(|target| target.endpoint(Protocol::AnthropicMessages).is_some())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parts(method: Method, path: &str, versioned: bool) -> Parts {
        let mut request = hyper::Request::builder().method(method).uri(path);
        if versioned {
            request = request.header(VERSION_HEADER, "2023-06-01");
        }
        request.body(()).unwrap().into_parts().0
    }

    fn rest(method: Method, path: &str, versioned: bool) -> Option<Rest> {
        match route(&parts(method, path, versioned)) {
            Some(Route::Anthropic(rest)) => Some(rest),
            Some(other) => panic!("{other:?}"),
            None => None,
        }
    }

    #[test]
    fn batches_route_always_and_shared_paths_only_with_a_version_header() {
        assert_eq!(
            rest(Method::POST, "/v1/messages/batches", false),
            Some(Rest::CreateBatch)
        );
        assert_eq!(
            rest(
                Method::POST,
                "/v1/messages/batches/msgbatch_1/cancel",
                false
            ),
            Some(Rest::Bound {
                kind: Kind::Batch,
                method: Method::POST,
                id: "msgbatch_1".into(),
                tail: Tail::Cancel,
            })
        );
        assert_eq!(
            rest(Method::GET, "/v1/messages/batches", false),
            Some(Rest::Unsupported(LISTS))
        );
        // `/v1/files` and `/v1/models/{id}` are OpenAI's too: without the header they fall through.
        assert_eq!(rest(Method::POST, "/v1/files", false), None);
        assert_eq!(rest(Method::GET, "/v1/models/gpt-x", false), None);
        // A longer path segment is not the resource's.
        assert_eq!(rest(Method::POST, "/v1/messages/batchesx", false), None);
        assert_eq!(rest(Method::POST, "/v1/filesystem", true), None);
        assert_eq!(
            rest(Method::GET, "/v1/files/file_1/content", true),
            Some(Rest::Bound {
                kind: Kind::File,
                method: Method::GET,
                id: "file_1".into(),
                tail: Tail::Content,
            })
        );
        assert_eq!(
            rest(Method::GET, "/v1/models/Relay%2Fclaude-x", true),
            Some(Rest::Model("Relay/claude-x".into()))
        );
        assert_eq!(
            unsupported_route(&parts(Method::POST, "/v1/agents", true)),
            Some(Route::Anthropic(Rest::Unsupported(OTHER)))
        );
        assert_eq!(
            unsupported_route(&parts(Method::POST, "/v1/agents", false)),
            None
        );
    }

    #[test]
    fn a_batch_names_one_model() {
        let one = json!({"requests": [
            {"custom_id": "a", "params": {"model": "m", "max_tokens": 1, "messages": []}},
            {"custom_id": "b", "params": {"model": "m", "max_tokens": 1, "messages": []}},
        ]});
        assert_eq!(batch_model(&one).as_deref(), Ok("m"));
        let mixed = json!({"requests": [
            {"params": {"model": "m"}}, {"params": {"model": "n"}},
        ]});
        assert!(batch_model(&mixed).unwrap_err().contains("one model"));
        assert!(batch_model(&json!({"requests": []})).is_err());
        assert!(batch_model(&json!({"requests": [{"params": {}}]})).is_err());
    }

    #[test]
    fn a_bound_file_id_is_found_in_nested_content() {
        let body = json!({"messages": [{"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t", "content": [
                {"type": "document", "source": {"type": "file", "file_id": "file_b"}},
            ]},
        ]}]});
        let binding = Binding {
            provider_id: "p".into(),
            key_id: "k".into(),
            model: "m".into(),
        };
        let found = first_bound_file(&body, MAX_FILE_ID_DEPTH, &|id| {
            (id == "file_b").then(|| binding.clone())
        });
        assert_eq!(found, Some(binding));
        assert_eq!(first_bound_file(&body, 3, &|_| None), None);
    }
}
