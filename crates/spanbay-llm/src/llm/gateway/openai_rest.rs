//! The OpenAI REST endpoints besides creating a chat completion: `GET /v1/models/{id}`, the
//! model-routed calls forwarded verbatim (`/v1/completions`, `/v1/moderations`, `/v1/images/*`,
//! `/v1/audio/*`), the stored chat completions and the OpenAI families the gateway refuses by name.
//!
//! Single responsibility: a model-routed call goes, byte for byte except `model`, to the same path
//! next to the target's OpenAI chat endpoint (`…/v1/chat/completions` → `…/v1/audio/speech`), with
//! the chat pipeline's planning, failover, health, log row and capture. A multipart body (audio
//! transcriptions, image edits) keeps its framing and its `Content-Type`; only the `model` field's
//! value changes. A binary answer (speech audio, a `text`/`srt` transcript) is relayed with the
//! upstream's content type; a stream is relayed as it comes, a `/v1/completions` stream through
//! the pump so it commits at its first token and gets the usage chunk the gateway meters. A chat
//! completion stored upstream (`store: true`) is remembered in the `openai` bindings with the key
//! that made it, so `GET`/`POST`/`DELETE /v1/chat/completions/{id}` and its `/messages` reach
//! that key; an unknown id answers 404 (`bindings`, docs/architecture.md §8).

use std::time::Duration;

use bytes::Bytes;
use hyper::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue};
use hyper::{Method, Response};
use serde_json::{Value, json};

use crate::llm::adapters::codec;
use crate::llm::capture::{BoundedBody, bound_body};
use crate::llm::failure::FailureKind;
use crate::llm::hub::{HubEvent, HubUsage};
use crate::llm::router::{PlanError, RequestNeeds, Target};
use crate::llm::upstream::{
    Call, UpstreamStream, carries_content, read_body, remaining_timeout, send_measured_bytes,
};
use crate::llm::wire::Protocol;

use super::bindings;
use super::calls::sibling_url;
use super::chat::{Inbound, capture_wanted, with_headers};
use super::ending::{exhausted, fail, plan_failed, stopped};
use super::exchange::Sent;
use super::journal::{Ended, Journal};
use super::multipart;
use super::passthrough::with_stream_usage;
use super::pump::Pump;
use super::reply::bytes_response;
use super::server::{Context, GatewayBody, status_of};
use super::walk::{Gate, PrepCache, Refusal, Spent, Stop, Walk};

/// OpenAI chat protocol only: every OpenAI REST path hangs next to its chat endpoint.
const OPENAI: &[Protocol] = &[Protocol::OpenaiChat];

/// Whole-request timeout of a forwarded call (image generation can take minutes).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// Whole-request timeout of a stored-completion call.
const STORED_TIMEOUT: Duration = Duration::from_secs(120);
/// The moderation model OpenAI uses when the body names none.
const DEFAULT_MODERATION_MODEL: &str = "omni-moderation-latest";

/// The text of the refused stored-completion list, which spans provider keys.
const LIST: &str = "The SpanBay gateway cannot list stored chat completions across provider keys; \
                    read each one by the id its create call returned.";
/// The text of the refused OpenAI families that are not routed by model.
const UNROUTED: &str = "The SpanBay gateway routes OpenAI calls by model and does not proxy this \
                        endpoint (files, uploads, batches, fine-tuning, vector stores, assistants, \
                        threads, evals, containers, videos, realtime and organization APIs are \
                        not tied to a model); call the provider directly.";

/// The OpenAI families answered with [`UNROUTED`] (`/v1/conversations` is the Responses
/// module's, `/v1/files` with an `anthropic-version` header the Messages module's).
const UNROUTED_PREFIXES: [&str; 12] = [
    "files",
    "uploads",
    "batches",
    "fine_tuning",
    "vector_stores",
    "assistants",
    "threads",
    "evals",
    "containers",
    "videos",
    "realtime",
    "organization",
];

/// What an OpenAI REST request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum OpenaiCall {
    /// `GET /v1/models/{id}`.
    Model(String),
    /// A model-routed `POST`, forwarded to this path under the target's OpenAI root.
    Create(&'static str),
    /// A call on a stored chat completion: `GET`/`POST`/`DELETE /v1/chat/completions/{id}`, or
    /// `GET …/{id}/messages` when `messages`.
    Stored {
        method: Method,
        id: String,
        messages: bool,
    },
    /// An endpoint the gateway refuses by name; the text says why.
    Unsupported(&'static str),
}

/// The model-routed paths, as they sit under `/v1`.
const CREATE_PATHS: [&str; 8] = [
    "/completions",
    "/moderations",
    "/images/generations",
    "/images/edits",
    "/images/variations",
    "/audio/speech",
    "/audio/transcriptions",
    "/audio/translations",
];

/// The call for a method and path (trailing `/` already trimmed); `None` for any other path.
pub(super) fn route(method: &Method, path: &str) -> Option<OpenaiCall> {
    let rest = path.strip_prefix("/v1")?;
    if *method == Method::POST
        && let Some(create) = CREATE_PATHS.iter().find(|known| **known == rest)
    {
        return Some(OpenaiCall::Create(create));
    }
    if let Some(id) = rest.strip_prefix("/models/") {
        return (*method == Method::GET && !id.is_empty())
            .then(|| OpenaiCall::Model(super::handlers::percent_decode(id)));
    }
    if rest == "/chat/completions" {
        return (*method == Method::GET).then_some(OpenaiCall::Unsupported(LIST));
    }
    if let Some(stored) = rest.strip_prefix("/chat/completions/") {
        let (id, messages) = match stored.split_once('/') {
            None => (stored, false),
            Some((id, "messages")) => (id, true),
            Some(_) => return None,
        };
        let allowed = if messages {
            *method == Method::GET
        } else {
            [Method::GET, Method::POST, Method::DELETE].contains(method)
        };
        return (allowed && valid_id(id)).then(|| OpenaiCall::Stored {
            method: method.clone(),
            id: id.to_owned(),
            messages,
        });
    }
    let family = rest.trim_start_matches('/').split('/').next()?;
    UNROUTED_PREFIXES
        .contains(&family)
        .then_some(OpenaiCall::Unsupported(UNROUTED))
}

/// A stored completion id as OpenAI mints it (`chatcmpl-…`): nothing that could leave the path.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

// ------------------------------------------------------------------------------- request body

/// The JSON the gateway reads of a model-routed body: the body itself, or, for a multipart
/// body, its `model` and `stream` fields; a moderation without a model gets OpenAI's default.
///
/// # Errors
/// The client's 400 text for a body that is neither JSON nor a multipart form.
pub(super) fn request_json(
    call: &OpenaiCall,
    content_type: Option<&str>,
    body: &[u8],
) -> Result<Value, String> {
    let mut json = match content_type.and_then(multipart::boundary) {
        Some(Err(())) => return Err("the multipart content type names no boundary".to_owned()),
        Some(Ok(boundary)) => {
            let mut json = json!({});
            for part in multipart::parts(body, boundary) {
                let value = std::str::from_utf8(&body[part.content]).map(str::trim);
                match (part.name, value) {
                    (Some("model"), Ok(model)) => json["model"] = Value::String(model.to_owned()),
                    (Some("stream"), Ok("true")) => json["stream"] = Value::Bool(true),
                    _ => {}
                }
            }
            json
        }
        None => serde_json::from_slice(body)
            .map_err(|error| format!("the request body is not valid JSON: {error}"))?,
    };
    if *call == OpenaiCall::Create("/moderations") && json.get("model").is_none() {
        json["model"] = Value::String(DEFAULT_MODERATION_MODEL.to_owned());
    }
    Ok(json)
}

/// The boundary of the client's multipart body, if it sent one.
fn form_boundary(inbound: &Inbound) -> Option<&str> {
    inbound
        .header("content-type")
        .and_then(multipart::boundary)
        .and_then(Result::ok)
}

/// The client's body with `model` set to the target's: in a multipart form only the field's
/// value changes, in JSON only the value of `model` (a body without one gets it added).
fn forwarded(inbound: &Inbound, model: &str) -> Bytes {
    let raw = &inbound.bytes;
    if let Some(boundary) = form_boundary(inbound) {
        return match multipart::parts(raw, boundary).find(|part| part.name == Some("model")) {
            Some(part) => Bytes::from(
                [
                    &raw[..part.content.start],
                    model.as_bytes(),
                    &raw[part.content.end..],
                ]
                .concat(),
            ),
            None => raw.clone(),
        };
    }
    super::calls::forwarded(inbound, Protocol::OpenaiChat, model)
}

/// Whether the client wants a stream: `stream: true` (JSON or form field), or speech as SSE.
fn wants_stream(json: &Value) -> bool {
    json.get("stream").and_then(Value::as_bool) == Some(true)
        || json.get("stream_format").and_then(Value::as_str) == Some("sse")
}

/// The usage an answer reports: Chat's `prompt_tokens`/`completion_tokens` or the
/// `input_tokens`/`output_tokens` of images and audio.
fn usage_of(json: &Value) -> HubUsage {
    let count = |keys: [&str; 2]| {
        keys.iter()
            .find_map(|key| json.get("usage")?.get(*key)?.as_u64())
    };
    HubUsage {
        input_tokens: count(["prompt_tokens", "input_tokens"]),
        output_tokens: count(["completion_tokens", "output_tokens"]),
        ..HubUsage::default()
    }
}

// --------------------------------------------------------------------------------- forwarding

/// How one provider model takes the request.
struct Prepared {
    url: String,
    body: Bytes,
    /// The body as captured when it differs from the client's beyond `model`.
    bounded: Option<BoundedBody>,
}

/// Prepares the request once per provider model; a target without an OpenAI root is skipped.
struct Preparer<'a> {
    inbound: &'a Inbound,
    path: &'static str,
    stream: bool,
    capture: bool,
    cache: PrepCache<Option<Prepared>>,
}

impl Preparer<'_> {
    fn prepared(&mut self, group: usize, target: &Target) -> Option<&Prepared> {
        if let Some(at) = self.cache.position(group, target) {
            return self.cache.at(group, at).as_ref();
        }
        let prepared = self.build(target);
        self.cache.insert(group, target, prepared).as_ref()
    }

    fn build(&self, target: &Target) -> Option<Prepared> {
        let inbound = self.inbound;
        let (_, url) = sibling_url(target, OPENAI, self.path)?;
        let mut body = forwarded(inbound, &target.model);
        let mut bounded = None;
        // A streamed completion asks for the usage chunk, as a streamed chat passthrough does.
        if self.stream
            && self.path == "/completions"
            && target.quirks.stream_usage != Some(false)
            && let Some(edited) = with_stream_usage(&body, &inbound.json)
        {
            body = Bytes::from(edited);
            bounded = self.capture.then(|| bound_body(&body));
        }
        Some(Prepared { url, body, bounded })
    }
}

impl Gate for Preparer<'_> {
    fn refuse(&mut self, group: usize, target: &Target) -> Option<Refusal> {
        self.prepared(group, target).is_none().then(|| Refusal {
            reason: "the provider has no OpenAI endpoint root".to_owned(),
            message: format!(
                "provider {} has no OpenAI-style endpoint for {}",
                target.provider_name, self.path
            ),
        })
    }
}

/// A model-routed call: the targets of the body's model in plan order, each sent the client's
/// bytes (only `model` changed) at `path` next to its OpenAI chat endpoint.
pub(super) async fn create(
    context: &Context,
    inbound: Inbound,
    path: &'static str,
) -> Response<GatewayBody> {
    let protocol = Protocol::OpenaiChat;
    let requested = inbound.requested();
    let stream = wants_stream(&inbound.json);
    let mut journal = Journal::new(
        context,
        &inbound,
        &requested,
        stream,
        capture_wanted(context),
    );
    if requested.trim().is_empty() {
        return fail(
            &mut journal,
            protocol,
            400,
            "the request has no model",
            None,
            FailureKind::Unknown,
        );
    }
    let snapshot = match context.llm.snapshot().await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let status = status_of(&error);
            return fail(
                &mut journal,
                protocol,
                status,
                error.message(),
                None,
                FailureKind::Unknown,
            );
        }
    };
    let needs = RequestNeeds {
        endpoints: OPENAI,
        ..RequestNeeds::default()
    };
    let identity = context.identity();
    let scope = |name: &str| identity.allows(name);
    let planned = snapshot.plan_explained(
        &inbound.route_name(),
        &needs,
        Some(&scope),
        &context.llm.health,
        &context.llm.keys,
    );
    let plan = match planned {
        Ok(plan) => plan,
        Err(failure) => {
            let close = match &failure.error {
                PlanError::UnknownModel(name) => snapshot.close_names(name),
                _ => Vec::new(),
            };
            return plan_failed(&mut journal, protocol, &failure, &close);
        }
    };
    journal.planned(&plan);
    let failover = context.shared.failover();
    let max_retries = u8::try_from(failover.max_attempts.saturating_sub(1)).unwrap_or(u8::MAX);
    // A multipart body names its boundary in the content type: the upstream needs that header.
    let headers: Vec<(String, String)> = form_boundary(&inbound)
        .and(inbound.header("content-type"))
        .map(|value| vec![("content-type".to_owned(), value.to_owned())])
        .unwrap_or_default();
    let mut gate = Preparer {
        inbound: &inbound,
        path,
        stream,
        capture: journal.capturing(),
        cache: PrepCache::new(plan.groups.len()),
    };
    let mut walk = Walk::new(plan, max_retries, failover.circuit);
    let cancel = inbound.cancel.as_ref();
    loop {
        let permitted = match walk.next(context, &mut journal, cancel, &mut gate).await {
            Ok(Some(permitted)) => permitted,
            Ok(None) => return exhausted(&mut journal, context, protocol, &mut walk).await,
            Err(()) => return stopped(&mut journal, context, protocol, Stop::Canceled).await,
        };
        let Some(prepared) = gate.prepared(permitted.group, &permitted.target) else {
            continue;
        };
        let with_type;
        let target = if headers.is_empty() {
            &permitted.target
        } else {
            with_type = with_headers(&permitted.target, &headers);
            &with_type
        };
        let sent = journal.capturing().then(|| {
            Sent::of(
                target,
                protocol,
                prepared.url.clone(),
                stream,
                prepared.bounded.clone(),
            )
        });
        let null = Value::Null;
        let call = Call {
            runtime: &context.llm,
            target,
            protocol,
            stream,
            url: Some(&prepared.url),
            body: &null,
            timeout: if stream {
                failover.first_byte.max(Duration::from_secs(1))
            } else {
                REQUEST_TIMEOUT
            },
            cancel,
        };
        journal.attempting(target, Some(protocol));
        let (sent_result, meta) = send_measured_bytes(&call, prepared.body.clone()).await;
        let response = match sent_result {
            Ok(response) => response,
            Err(error) => {
                let spent = Spent {
                    protocol: Some(protocol),
                    meta,
                    sent,
                };
                if let Some(stop) = walk.failed(&mut journal, permitted, spent, error) {
                    return stopped(&mut journal, context, protocol, stop).await;
                }
                continue;
            }
        };
        let answer_type = meta
            .response_headers
            .iter()
            .find(|(name, _)| name == "content-type")
            .map_or_else(|| "application/json".to_owned(), |(_, value)| value.clone());
        if stream && path == "/completions" {
            // Committed at its first token like a chat stream; until then a failure fails over.
            let primed =
                match UpstreamStream::new(response, protocol, failover.idle, cancel.cloned()) {
                    Ok(upstream) => {
                        let mut upstream = upstream.lenient();
                        upstream
                            .prime(remaining_timeout(call.timeout, meta.started()))
                            .await
                            .map(|buffered| (upstream, buffered))
                    }
                    Err(error) => Err(error),
                };
            match primed {
                Ok((upstream, buffered)) => {
                    journal.serving(&permitted.target, Some(protocol), meta, sent);
                    if buffered
                        .iter()
                        .flat_map(|chunk| &chunk.events)
                        .any(carries_content)
                    {
                        journal.first_content();
                    }
                    journal.client_stream("text/event-stream", None);
                    let Some(chat) = codec(protocol) else {
                        return fail(
                            &mut journal,
                            protocol,
                            500,
                            "no codec for this endpoint",
                            None,
                            FailureKind::Unknown,
                        );
                    };
                    let encoder = chat.stream_encoder();
                    let pump =
                        Pump::new(upstream, buffered, None, encoder, permitted.guard, journal);
                    return event_stream(pump.into_body());
                }
                Err(error) => {
                    let spent = Spent {
                        protocol: Some(protocol),
                        meta,
                        sent,
                    };
                    if let Some(stop) = walk.failed(&mut journal, permitted, spent, error) {
                        return stopped(&mut journal, context, protocol, stop).await;
                    }
                    continue;
                }
            }
        }
        let mut permitted = permitted;
        if stream {
            // Speech and transcription events carry no tokens to commit on: the 2xx head commits.
            permitted.guard.finish(crate::llm::health::Outcome::Success);
            journal.serving(&permitted.target, Some(protocol), meta, sent);
            journal.client_stream(&answer_type, None);
            journal.end(&Ended::Success);
            return bindings::relayed(response);
        }
        match read_body(
            response,
            remaining_timeout(REQUEST_TIMEOUT, meta.started()),
            cancel,
        )
        .await
        {
            Ok(raw) => {
                permitted.guard.finish(crate::llm::health::Outcome::Success);
                journal.serving(&permitted.target, Some(protocol), meta, sent);
                if let Ok(json) = serde_json::from_slice::<Value>(&raw) {
                    journal.add_usage(&usage_of(&json));
                }
                journal.client_answer(&answer_type, None, &raw);
                journal.end(&Ended::Success);
                return bytes_response(200, &answer_type, raw);
            }
            Err(error) => {
                let spent = Spent {
                    protocol: Some(protocol),
                    meta,
                    sent,
                };
                if let Some(stop) = walk.failed(&mut journal, permitted, spent, error) {
                    return stopped(&mut journal, context, protocol, stop).await;
                }
            }
        }
    }
}

/// `body` as an event stream response.
fn event_stream(body: GatewayBody) -> Response<GatewayBody> {
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

// ------------------------------------------------------------------------ stored completions

/// Records that `target` stored chat completion `id` for the calling client.
fn bind(context: &Context, inbound: &Inbound, target: &Target, id: &str) {
    if inbound.json.get("store").and_then(Value::as_bool) == Some(true) && valid_id(id) {
        context.shared.openai.bind(context, id, target);
    }
}

/// Binds the completion of a same-protocol Chat passthrough answered as one JSON body.
pub(super) fn bind_json(context: &Context, inbound: &Inbound, target: &Target, body: &[u8]) {
    #[derive(serde::Deserialize)]
    struct Head {
        id: String,
    }
    if inbound.json.get("store").and_then(Value::as_bool) != Some(true) {
        return;
    }
    if let Ok(head) = serde_json::from_slice::<Head>(body) {
        bind(context, inbound, target, &head.id);
    }
}

/// Binds the completion of a same-protocol Chat passthrough stream by the id of its first chunk.
pub(super) fn bind_stream<'a>(
    context: &Context,
    inbound: &Inbound,
    target: &Target,
    events: impl IntoIterator<Item = &'a HubEvent>,
) {
    let id = events.into_iter().find_map(|event| match event {
        HubEvent::Start { id, .. } if !id.is_empty() => Some(id.as_str()),
        _ => None,
    });
    if let Some(id) = id {
        bind(context, inbound, target, id);
    }
}

/// Answers a call that needs no model routing: a model by id, a stored completion. `None` for a
/// model-routed call (it goes through the body pipeline) and a refused one (answered before the
/// token check).
pub(super) async fn without_routing(
    context: &Context,
    call: &OpenaiCall,
    query: Option<&str>,
    body: Option<Bytes>,
) -> Option<Response<GatewayBody>> {
    Some(match call {
        OpenaiCall::Create(_) | OpenaiCall::Unsupported(_) => return None,
        OpenaiCall::Model(id) => super::handlers::model_by_id(context, None, id).await,
        OpenaiCall::Stored {
            method,
            id,
            messages,
        } => stored(context, method, id, *messages, query, body).await,
    })
}

/// Whether a stored-completion call carries a body (`POST` updates the metadata).
pub(super) fn stored_body(call: &OpenaiCall) -> bool {
    matches!(call, OpenaiCall::Stored { method, .. } if *method == Method::POST)
}

/// A stored-completion call, forwarded verbatim to the key that stored it.
async fn stored(
    context: &Context,
    method: &Method,
    id: &str,
    messages: bool,
    query: Option<&str>,
    body: Option<Bytes>,
) -> Response<GatewayBody> {
    let Some(binding) = context.shared.openai.lookup(context, id) else {
        return bindings::unknown(None, id);
    };
    let target = match bindings::bound_target(context, &binding, OPENAI, None).await {
        Ok(target) => target,
        Err(response) => return response,
    };
    let suffix = if messages {
        format!("/chat/completions/{id}/messages")
    } else {
        format!("/chat/completions/{id}")
    };
    let Some((_, url)) = sibling_url(&target, OPENAI, &suffix) else {
        return bindings::unknown(None, id);
    };
    let url = bindings::with_query(url, bindings::upstream_query(query).as_deref());
    let null = Value::Null;
    let call = Call {
        runtime: &context.llm,
        target: &target,
        protocol: Protocol::OpenaiChat,
        stream: false,
        url: Some(&url),
        body: &null,
        timeout: STORED_TIMEOUT,
        cancel: None,
    };
    match bindings::send(context, &call, method, body, None).await {
        Ok(response) => {
            if *method == Method::DELETE {
                context.shared.openai.remove(context, id);
            }
            bindings::relayed(response)
        }
        Err(response) => response,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDARY: &str = "XyZ";

    fn form(fields: &[(&str, &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, value) in fields {
            body.extend_from_slice(
                format!(
                    "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .as_bytes(),
            );
        }
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        body
    }

    const FORM_TYPE: &str = "multipart/form-data; boundary=XyZ";

    #[test]
    fn routes_cover_the_openai_families() {
        let post = |path| route(&Method::POST, path);
        assert_eq!(
            post("/v1/audio/transcriptions"),
            Some(OpenaiCall::Create("/audio/transcriptions"))
        );
        assert_eq!(
            post("/v1/images/edits"),
            Some(OpenaiCall::Create("/images/edits"))
        );
        assert_eq!(
            route(&Method::GET, "/v1/models/ft:gpt-4o:org:abc"),
            Some(OpenaiCall::Model("ft:gpt-4o:org:abc".into()))
        );
        assert_eq!(
            route(&Method::DELETE, "/v1/chat/completions/chatcmpl-1"),
            Some(OpenaiCall::Stored {
                method: Method::DELETE,
                id: "chatcmpl-1".into(),
                messages: false,
            })
        );
        assert!(matches!(
            route(&Method::GET, "/v1/chat/completions/chatcmpl-1/messages"),
            Some(OpenaiCall::Stored { messages: true, .. })
        ));
        assert_eq!(
            route(&Method::GET, "/v1/chat/completions"),
            Some(OpenaiCall::Unsupported(LIST))
        );
        assert_eq!(
            route(&Method::POST, "/v1/fine_tuning/jobs"),
            Some(OpenaiCall::Unsupported(UNROUTED))
        );
        assert_eq!(route(&Method::GET, "/v1/chat/completions/../x"), None);
        assert_eq!(route(&Method::POST, "/v1/conversations"), None);
    }

    #[test]
    fn a_multipart_body_keeps_its_framing_and_changes_only_the_model() {
        let body = form(&[
            ("file", "RIFF....WAVE"),
            ("model", "openai/whisper-1"),
            ("stream", "true"),
        ]);
        let call = OpenaiCall::Create("/audio/transcriptions");
        let json = request_json(&call, Some(FORM_TYPE), &body).unwrap();
        assert_eq!(json, json!({"model": "openai/whisper-1", "stream": true}));
        let inbound = Inbound {
            protocol: Protocol::OpenaiChat,
            hint: crate::llm::adapters::InboundHint::default(),
            bytes: Bytes::from(body),
            json,
            tagged: false,
            headers: vec![("content-type".to_owned(), FORM_TYPE.to_owned())],
            pin: None,
            pin_key: None,
            routed: None,
            cancel: None,
        };
        assert_eq!(
            forwarded(&inbound, "whisper-1"),
            form(&[
                ("file", "RIFF....WAVE"),
                ("model", "whisper-1"),
                ("stream", "true")
            ])
        );
        assert!(request_json(&call, Some("multipart/form-data"), b"").is_err());
    }

    #[test]
    fn a_moderation_without_a_model_gets_openais_default_and_bad_json_is_refused() {
        let call = OpenaiCall::Create("/moderations");
        let json = request_json(&call, None, br#"{"input":"hi"}"#).unwrap();
        assert_eq!(json["model"], DEFAULT_MODERATION_MODEL);
        assert!(request_json(&call, None, b"not json").is_err());
    }

    #[test]
    fn usage_reads_chat_and_media_names() {
        let chat = usage_of(&json!({"usage": {"prompt_tokens": 3, "completion_tokens": 4}}));
        assert_eq!((chat.input_tokens, chat.output_tokens), (Some(3), Some(4)));
        let image = usage_of(&json!({"usage": {"input_tokens": 50, "output_tokens": 4160}}));
        assert_eq!(
            (image.input_tokens, image.output_tokens),
            (Some(50), Some(4160))
        );
    }
}
