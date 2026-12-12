//! Request routing and the small endpoints of the gateway.
//!
//! Single responsibility: turn an HTTP request into a [`Route`], run the guards and the token
//! check in the documented order (Host, Origin, route 404 or a known endpoint the gateway does
//! not serve 501, token 401, an expired client token 401 on every route, the client's limits on
//! spending routes (`quota`), allow-list 403 once the body is parsed and the model is known, body
//! limits, forwarding), read the body, and hand chat, embedding, decision and passthrough calls to
//! `chat` and `calls`. It also answers the endpoints that need no upstream: `/health`, the
//! per-client model lists and models by id, and the token estimates (marked
//! `x-spanbay-token-estimate`), and stamps every response with `x-spanbay-request-id`.
//! Precedence is fixed: the Anthropic paths first (`/v1/models/{id}` and `/v1/files` only with an
//! `anthropic-version` header), then the fixed table, Responses, OpenAI REST and Gemini REST.
//!
//! Supported routes: `GET /health`; `GET /v1/models`, `GET /v1beta/models`;
//! `POST /v1/chat/completions`, `/v1/responses`, `/v1/messages`, `/v1/messages/count_tokens`
//! (forwarded to a Messages target, estimated when none counts it), `/v1/embeddings`, `/v1/rerank`
//! (OpenAI-style passthrough, not streamed), `/v1/systemone`, `/v1/decisions`;
//! `POST /v1beta/models/{model}:generateContent`, `:streamGenerateContent`, `:countTokens`
//! (estimated), `:embedContent` and `:batchEmbedContents` (also under `/v1/`);
//! `POST /v1/responses/compact` and `/v1/responses/input_tokens`, `GET`/`DELETE
//! /v1/responses/{id}`, `POST /v1/responses/{id}/cancel`, `GET /v1/responses/{id}/input_items`
//! (`responses_rest`); `POST /v1/completions`, `/v1/moderations`, `/v1/images/*` and
//! `/v1/audio/*`, `GET /v1/models/{id}` and the stored chat completions (`openai_rest`); with an
//! `anthropic-version` header `GET /v1/models/{id}` and `/v1/files…`, and always
//! `/v1/messages/batches…` (`anthropic_rest`).

use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, LengthLimitError, Limited};
use hyper::header::HeaderValue;
use hyper::{Method, Request, Response};
use serde_json::{Value, json};

use crate::llm::adapters::{InboundHint, codec};
use crate::llm::hub::HubRequest;
use crate::llm::router::RoutingSnapshot;
use crate::llm::wire::Protocol;

use super::auth;
use super::calls;
use super::chat::{self, Inbound};
use super::errors::{Refusal, error_response, not_found_kind, not_served};
use super::guard::{self, Verdict};
use super::openai_rest::{self, OpenaiCall};
use super::responses_rest::ResponsesCall;
use super::server::{AbortLog, Context, GatewayBody, InFlight, json as json_response};
use super::systemone;

/// How long reading one request body may take.
pub(super) const BODY_TIMEOUT: Duration = Duration::from_secs(120);

/// The response header that carries the log row's request id.
const REQUEST_ID_HEADER: &str = "x-spanbay-request-id";
/// The response header of a token count SpanBay estimated itself (no upstream counted it).
pub(super) const ESTIMATE_HEADER: &str = "x-spanbay-token-estimate";
/// The response header that names the client's default model a bare unknown name was mapped to.
const MAPPED_HEADER: &str = "x-spanbay-model-mapped";

/// What a request is asking for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Route {
    Health,
    Models,
    Chat {
        protocol: Protocol,
        hint: InboundHint,
    },
    CountTokens,
    /// Gemini `:countTokens` of the model in the path.
    GeminiCount(String),
    /// Gemini `:embedContent` (or `:batchEmbedContents` when `batch`) of the model in the path.
    GeminiEmbed {
        model: String,
        batch: bool,
    },
    Embeddings,
    /// The OpenAI REST calls besides creating a chat completion (`openai_rest`).
    Openai(OpenaiCall),
    /// `POST /v1/rerank`.
    Rerank,
    Decision(Protocol),
    /// Gemini `GET /v1beta/models/{model}`, answered from the routing snapshot.
    GeminiModel(String),
    /// A Gemini call that makes a server-side resource, forwarded to a Gemini target as it is:
    /// `POST models/{model}:{action}` (`action` set) or `POST cachedContents` (routed by the
    /// body's `model`).
    GeminiCreate {
        model: Option<String>,
        action: Option<String>,
    },
    /// A call on a resource an earlier [`Route::GeminiCreate`] made (`batches/…`,
    /// `cachedContents/…`, `…operations/…`), forwarded to the key that made it.
    GeminiBound {
        method: Method,
        path: String,
    },
    /// A Gemini endpoint the gateway does not serve (501); the text says why.
    GeminiUnsupported(&'static str),
    /// `/v1/responses/…` besides creating a response, and the Responses endpoints the gateway
    /// refuses by name (`responses_rest`).
    Responses(ResponsesCall),
    /// Anthropic `models/{id}`, message batches, files and the Anthropic endpoints the gateway
    /// refuses by name (`anthropic_rest`).
    Anthropic(super::anthropic_rest::Rest),
    NotFound,
}

/// Decodes `%XX` escapes (a model id may be percent-encoded in a Gemini path).
pub(super) fn percent_decode(text: &str) -> String {
    percent_encoding::percent_decode_str(text)
        .decode_utf8_lossy()
        .into_owned()
}

/// Maps a method and path to a [`Route`].
pub(super) fn route(method: &Method, path: &str) -> Route {
    let path = path.trim_end_matches('/');
    let get = method == Method::GET;
    let post = method == Method::POST;
    match path {
        "/health" if get => Route::Health,
        "/v1/models" | "/v1beta/models" if get => Route::Models,
        "/v1/chat/completions" if post => Route::Chat {
            protocol: Protocol::OpenaiChat,
            hint: InboundHint::default(),
        },
        "/v1/responses" if post => Route::Chat {
            protocol: Protocol::OpenaiResponses,
            hint: InboundHint::default(),
        },
        "/v1/messages" if post => Route::Chat {
            protocol: Protocol::AnthropicMessages,
            hint: InboundHint::default(),
        },
        "/v1/messages/count_tokens" if post => Route::CountTokens,
        "/v1/embeddings" if post => Route::Embeddings,
        "/v1/rerank" if post => Route::Rerank,
        "/v1/systemone" if post => Route::Decision(Protocol::DecisionSystemone),
        "/v1/decisions" if post => Route::Decision(Protocol::DecisionOpenai),
        _ => {
            if let Some(call) = super::responses_rest::route(method, path) {
                return Route::Responses(call);
            }
            if let Some(call) = openai_rest::route(method, path) {
                return Route::Openai(call);
            }
            let rest = path
                .strip_prefix("/v1beta/models/")
                .or_else(|| path.strip_prefix("/v1/models/"));
            match rest.and_then(|rest| rest.rsplit_once(':')) {
                Some((model, action)) if post && !model.is_empty() => match action {
                    "generateContent" => Route::Chat {
                        protocol: Protocol::Gemini,
                        hint: InboundHint {
                            model: Some(percent_decode(model)),
                            stream: false,
                        },
                    },
                    "streamGenerateContent" => Route::Chat {
                        protocol: Protocol::Gemini,
                        hint: InboundHint {
                            model: Some(percent_decode(model)),
                            stream: true,
                        },
                    },
                    "countTokens" => Route::GeminiCount(percent_decode(model)),
                    "embedContent" | "batchEmbedContents" => Route::GeminiEmbed {
                        model: percent_decode(model),
                        batch: action == "batchEmbedContents",
                    },
                    _ => super::gemini_rest::route(method, path).unwrap_or(Route::NotFound),
                },
                _ => super::gemini_rest::route(method, path).unwrap_or(Route::NotFound),
            }
        }
    }
}

impl Route {
    /// The dialect of this route's error bodies: its protocol's for chat, token count and decision
    /// routes, OpenAI's (`None`) for everything else.
    pub(super) fn family(&self) -> Option<Protocol> {
        match self {
            Self::Chat { protocol, .. } => Some(*protocol),
            Self::CountTokens | Self::Anthropic(_) => Some(Protocol::AnthropicMessages),
            Self::GeminiCount(_)
            | Self::GeminiEmbed { .. }
            | Self::GeminiModel(_)
            | Self::GeminiCreate { .. }
            | Self::GeminiBound { .. }
            | Self::GeminiUnsupported(_) => Some(Protocol::Gemini),
            Self::Decision(protocol) => Some(*protocol),
            _ => None,
        }
    }

    /// The `protocol_in` column of this route's log rows.
    pub(super) fn protocol_in(&self) -> &'static str {
        match self {
            Self::Chat { protocol, .. } | Self::Decision(protocol) => protocol.as_str(),
            Self::CountTokens | Self::Anthropic(_) => Protocol::AnthropicMessages.as_str(),
            Self::GeminiCount(_)
            | Self::GeminiEmbed { .. }
            | Self::GeminiModel(_)
            | Self::GeminiCreate { .. }
            | Self::GeminiBound { .. }
            | Self::GeminiUnsupported(_) => Protocol::Gemini.as_str(),
            Self::Embeddings | Self::Rerank => Protocol::Embeddings.as_str(),
            Self::Openai(_) => Protocol::OpenaiChat.as_str(),
            Self::Responses(_) => Protocol::OpenaiResponses.as_str(),
            Self::Models => "models",
            Self::Health | Self::NotFound => "unknown",
        }
    }

    /// The reason of an endpoint the gateway knows but does not serve (`errors::not_served`).
    fn not_served(&self) -> Option<&'static str> {
        match self {
            Self::GeminiUnsupported(reason)
            | Self::Openai(OpenaiCall::Unsupported(reason))
            | Self::Anthropic(super::anthropic_rest::Rest::Unsupported(reason)) => Some(reason),
            Self::Responses(ResponsesCall::Unsupported(what)) => Some(what.message()),
            _ => None,
        }
    }

    /// Whether the route can spend: the client's limits apply to it.
    fn spends(&self) -> bool {
        matches!(
            self,
            Self::Chat { .. }
                | Self::Embeddings
                | Self::Openai(OpenaiCall::Create(_))
                | Self::Rerank
                | Self::GeminiEmbed { .. }
                | Self::GeminiCreate { .. }
                | Self::Decision(_)
                | Self::Responses(ResponsesCall::Compact)
        ) || matches!(self, Self::Anthropic(rest) if rest.spends())
    }
}

/// The model a call names, when the route has one: the body's `model`, else the Gemini path's.
/// Token counts name one too but spend nothing, so they are not allow-listed.
fn requested_model(route: &Route, json: &Value) -> Option<String> {
    let from_body = json.get("model").and_then(Value::as_str).map(str::to_owned);
    let model = match route {
        // Gemini names the model in its URL; a body `model` does not override it.
        Route::Chat {
            protocol: Protocol::Gemini,
            hint,
        } => hint.model.clone().or(from_body),
        Route::Chat { hint, .. } => from_body.or_else(|| hint.model.clone()),
        Route::GeminiEmbed { model, .. } => Some(model.clone()),
        // `cachedContents` names its model in the body as `models/{model}`.
        Route::GeminiCreate { model, .. } => model
            .clone()
            .or_else(|| from_body.map(|model| model.trim_start_matches("models/").to_owned())),
        Route::Embeddings
        | Route::Openai(OpenaiCall::Create(_))
        | Route::Rerank
        | Route::Decision(_)
        | Route::Responses(ResponsesCall::Compact) => from_body,
        // A batch is planned by the one model its requests name.
        Route::Anthropic(_) => super::anthropic_rest::batch_model(json).ok(),
        _ => None,
    };
    model.filter(|model| !model.trim().is_empty())
}

/// Serves one request.
pub(super) async fn handle(
    context: Context,
    request: Request<hyper::body::Incoming>,
) -> Response<GatewayBody> {
    let (parts, body) = request.into_parts();
    // Anthropic claims its paths first (`/v1/models/{id}` and `/v1/files` only from an Anthropic
    // SDK); a path nothing serves is refused in Anthropic's shape for an Anthropic SDK.
    let route = super::anthropic_rest::route(&parts).unwrap_or_else(|| {
        match route(&parts.method, parts.uri.path()) {
            Route::NotFound => {
                super::anthropic_rest::unsupported_route(&parts).unwrap_or(Route::NotFound)
            }
            found => found,
        }
    });
    let in_flight = InFlight::enter(&context.shared);
    let mut abort = AbortLog {
        context: &context,
        route: &route,
        armed: true,
    };
    let settings = context.llm.settings();
    let mut response = match guard::check(&context.shared, &settings.ai.gateway, &parts).await {
        Verdict::Refuse(refusal) => context.refuse(&refusal, &route, None, true),
        Verdict::Pass => serve(&context, &route, &parts, body).await,
    };
    abort.armed = false;
    super::reply::with_target(&mut response, context.attempted());
    if let Ok(id) = HeaderValue::from_str(&context.request_id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, id);
    }
    in_flight.follow(response)
}

/// Everything after the guards: route, token, body, allow-list, forwarding.
async fn serve(
    context: &Context,
    route: &Route,
    parts: &hyper::http::request::Parts,
    body: hyper::body::Incoming,
) -> Response<GatewayBody> {
    match route {
        Route::Health => return json_response(200, &json!({"status": "ok", "app": "spanbay"})),
        Route::NotFound => return error_response(None, 404, "unknown endpoint", "not_found_error"),
        _ => {}
    }
    if let Some(reason) = route.not_served() {
        return not_served(route.family(), reason);
    }
    if let Some(refusal) = auth::authorize(context, parts, route).await {
        return refusal;
    }
    let identity = context.identity();
    // An expired token is dead on every route, the model list and token counts included; the
    // other limits only weigh on routes that spend.
    if identity
        .client()
        .is_some_and(|client| client.limits.expired(spanbay_base::time::now_ms()))
    {
        return context.refuse(&Refusal::Expired, route, None, true);
    }
    match route {
        Route::Models => return models(context, parts).await,
        Route::GeminiModel(model) => {
            return model_by_id(context, Some(Protocol::Gemini), model).await;
        }
        Route::Responses(call) => {
            if let Some(response) =
                super::responses_rest::without_body(context, call, parts.uri.query()).await
            {
                return response;
            }
        }
        Route::Openai(call) if !openai_rest::stored_body(call) => {
            if let Some(response) =
                openai_rest::without_routing(context, call, parts.uri.query(), None).await
            {
                return response;
            }
        }
        Route::Anthropic(rest) if rest.without_body() => {
            if let Some(response) = super::anthropic_rest::without_body(context, rest, parts).await
            {
                return response;
            }
        }
        _ => {}
    }
    let slot = match identity.client() {
        Some(client) if route.spends() => {
            match context.shared.quotas.admit(&context.llm, client).await {
                Ok(slot) => slot,
                Err(refusal) => return context.refuse(&refusal, route, None, true),
            }
        }
        _ => None,
    };
    let response = forward(context, route, parts, body).await;
    match slot {
        // The place among the client's requests in flight is held until the body ends.
        Some(slot) => response.map(|body| {
            body.map_frame(move |frame| {
                let _held = &slot;
                frame
            })
            .boxed_unsync()
        }),
        None => response,
    }
}

/// Body limits, the allow-list and the hand-over to the pipeline.
async fn forward(
    context: &Context,
    route: &Route,
    parts: &hyper::http::request::Parts,
    body: hyper::body::Incoming,
) -> Response<GatewayBody> {
    let family = route.family();
    let too_large = || context.refuse(&Refusal::BodyTooLarge, route, None, true);
    let limit = context.shared.limits.max_body;
    let declared = parts
        .headers
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > u64::try_from(limit).unwrap_or(u64::MAX)) {
        return too_large();
    }
    // Held until the request is answered (or, for a stream, until its head is): the body is
    // parsed, decoded and re-encoded meanwhile, several times its size. A body of unknown length
    // is accounted at the limit, and so is a compressed one (it decodes up to the limit).
    let weight = if parts.headers.contains_key(hyper::header::CONTENT_ENCODING) {
        limit
    } else {
        declared.map_or(limit, |length| usize::try_from(length).unwrap_or(limit))
    };
    let Ok(_budget) = Arc::clone(&context.shared.body_budget)
        .try_acquire_many_owned(u32::try_from(weight).unwrap_or(u32::MAX))
    else {
        return context.refuse(&Refusal::BodyBudget, route, None, true);
    };
    let bytes = match tokio::time::timeout(
        context.shared.limits.body_timeout,
        Limited::new(body, limit).collect(),
    )
    .await
    {
        Ok(Ok(collected)) => collected.to_bytes(),
        Ok(Err(error)) if error.is::<LengthLimitError>() => return too_large(),
        Ok(Err(_)) => {
            return error_response(
                family,
                400,
                "the request body could not be read",
                "invalid_request_error",
            );
        }
        Err(_) => {
            return error_response(
                family,
                408,
                "timed out reading the request body",
                "invalid_request_error",
            );
        }
    };
    // A System One body may be compressed or multipart (`systemone`); the JSON is the request part.
    let (bytes, span) = if *route == Route::Decision(Protocol::DecisionSystemone) {
        match systemone::read(&parts.headers, bytes, limit) {
            Ok(read) => read,
            Err(systemone::BodyError::TooLarge) => return too_large(),
            Err(error) => {
                return error_response(
                    family,
                    error.status(),
                    error.message(),
                    "invalid_request_error",
                );
            }
        }
    } else {
        let whole = 0..bytes.len();
        (bytes, whole)
    };
    // A follow-up on a Gemini resource carries no body or one the upstream reads as it is.
    if let Route::GeminiBound { method, path } = route {
        return super::gemini_rest::follow_up(context, method, path, parts.uri.query(), bytes)
            .await;
    }
    // A file upload is a multipart body the upstream reads as it is.
    if *route == Route::Anthropic(super::anthropic_rest::Rest::UploadFile) {
        return super::anthropic_rest::upload(context, parts, bytes).await;
    }
    // An update of a stored chat completion goes to the key that stored it, body as it is.
    if let Route::Openai(call) = route
        && openai_rest::stored_body(call)
        && let Some(response) =
            openai_rest::without_routing(context, call, parts.uri.query(), Some(bytes.clone()))
                .await
    {
        return response;
    }
    // A model-routed OpenAI body may be a multipart form: its `model` field is what routes it.
    let parsed = match route {
        Route::Openai(call) => {
            let content_type = parts
                .headers
                .get(hyper::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok());
            openai_rest::request_json(call, content_type, &bytes[span])
        }
        _ => serde_json::from_slice(&bytes[span])
            .map_err(|error| format!("the request body is not valid JSON: {error}")),
    };
    let json: Value = match parsed {
        Ok(json) => json,
        Err(message) => {
            return error_response(family, 400, &message, "invalid_request_error");
        }
    };
    // A bare name the gateway does not know goes to the client's default model; the body keeps
    // the client's name (the log and the answer show it), only the routing uses the mapping.
    let routed = unknown_model_default(context, route, &json).await;
    if let Some(model) = routed.clone().or_else(|| requested_model(route, &json))
        && context.identity().client().is_some()
        && !scope_allows(context, &model).await
    {
        let refusal = Refusal::ModelNotAllowed {
            model: model.clone(),
        };
        return context.refuse(&refusal, route, Some(&model), true);
    }
    // A Messages body may also echo a citation the gateway rendered for another protocol.
    let tagged = match route {
        Route::Chat {
            protocol: Protocol::AnthropicMessages,
            ..
        } => carries_signature_tag(&bytes) || super::passthrough::carries_gateway_citation(&bytes),
        Route::Chat { .. } => carries_signature_tag(&bytes),
        _ => false,
    };
    let (protocol, hint) = match route {
        Route::Chat { protocol, hint } => (*protocol, hint.clone()),
        Route::Embeddings | Route::Rerank => (Protocol::Embeddings, InboundHint::default()),
        Route::Openai(_) => (Protocol::OpenaiChat, InboundHint::default()),
        Route::GeminiEmbed { model, .. } => (
            Protocol::Gemini,
            InboundHint {
                model: Some(model.clone()),
                stream: false,
            },
        ),
        Route::Decision(protocol) => (*protocol, InboundHint::default()),
        Route::CountTokens => (Protocol::AnthropicMessages, InboundHint::default()),
        Route::Anthropic(_) => (
            Protocol::AnthropicMessages,
            InboundHint {
                model: requested_model(route, &json),
                stream: false,
            },
        ),
        Route::Responses(_) => (Protocol::OpenaiResponses, InboundHint::default()),
        Route::GeminiCount(model)
        | Route::GeminiCreate {
            model: Some(model), ..
        } => (
            Protocol::Gemini,
            InboundHint {
                model: Some(model.clone()),
                stream: false,
            },
        ),
        Route::GeminiCreate { model: None, .. } => (Protocol::Gemini, InboundHint::default()),
        Route::Health
        | Route::Models
        | Route::NotFound
        | Route::GeminiModel(_)
        | Route::GeminiBound { .. }
        | Route::GeminiUnsupported(_) => {
            return error_response(None, 404, "unknown endpoint", "not_found_error");
        }
    };
    let asked = requested_model(route, &json);
    // A `generateContent` naming a cache this gateway made goes to the key that made it, and a
    // Responses call naming a `previous_response_id` it stored to the key that stored it.
    let cache_pin = match route {
        Route::Chat {
            protocol: Protocol::Gemini,
            ..
        } => super::gemini_rest::cache_pin(context, &json),
        Route::Chat {
            protocol: Protocol::OpenaiResponses,
            ..
        }
        | Route::Responses(_) => super::responses_rest::pin_for(context, &json),
        // A Messages call naming a file this gateway uploaded goes to the key that holds it.
        Route::Chat {
            protocol: Protocol::AnthropicMessages,
            ..
        } => match routed.clone().or_else(|| asked.clone()) {
            Some(name) => super::anthropic_rest::file_pin(context, &bytes, &json, &name).await,
            None => None,
        },
        _ => None,
    };
    // `cachedContents` names `models/{model}` in its body: the routing uses the bare model.
    let route_as = match route {
        Route::GeminiCreate { model: None, .. } => routed.clone().or_else(|| asked.clone()),
        _ => routed.clone(),
    };
    // A pinned follow-up calls the model that made the resource, whatever the body names: the
    // client's scope must still allow that model.
    if let Some((provider, _, model)) = &cache_pin
        && context.identity().client().is_some()
        && !scope_allows(context, &format!("{provider}/{model}")).await
    {
        let refusal = Refusal::ModelNotAllowed {
            model: model.clone(),
        };
        return context.refuse(&refusal, route, Some(model), true);
    }
    let (pin, pin_key) = match cache_pin {
        Some((provider, key, model)) => (Some((provider, model)), Some(key)),
        None => (None, None),
    };
    let inbound = Inbound {
        protocol,
        hint,
        bytes,
        json,
        tagged,
        headers: parts
            .headers
            .iter()
            .filter_map(|(name, value)| {
                Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
            })
            .collect(),
        pin,
        pin_key,
        routed: route_as,
        cancel: None,
    };
    let mut response = match route {
        Route::Chat { .. } => chat::chat(context, inbound).await,
        Route::Embeddings => calls::embeddings(context, inbound).await,
        Route::Openai(OpenaiCall::Create(path)) => {
            openai_rest::create(context, inbound, path).await
        }
        Route::Rerank => calls::rerank(context, inbound).await,
        Route::GeminiEmbed { batch, .. } => calls::gemini_embed(context, inbound, *batch).await,
        Route::CountTokens => count_tokens(context, inbound).await,
        Route::GeminiCount(_) => gemini_count_tokens(context, inbound).await,
        Route::GeminiCreate { action, .. } => {
            calls::gemini_create(context, inbound, action.as_deref()).await
        }
        Route::Responses(ResponsesCall::InputTokens) => {
            super::responses_rest::input_tokens(context, &inbound).await
        }
        Route::Responses(_) => calls::responses_compact(context, inbound).await,
        Route::Anthropic(_) => calls::anthropic_batch(context, inbound).await,
        _ => calls::decision(context, inbound).await,
    };
    if let Some(target) = routed
        && let Some(asked) = asked
        && let Ok(value) = HeaderValue::from_str(&format!("{asked} -> {target}"))
    {
        response.headers_mut().insert(MAPPED_HEADER, value);
    }
    response
}

/// Whether a raw JSON body holds a wrapped signature (`hub::wrap_signature`): a string value
/// that starts with `pdk1.<protocol>.`. Text that mentions the tag mid-string does not count.
pub(super) fn carries_signature_tag(body: &[u8]) -> bool {
    const NEEDLE: &[u8] = b"\"pdk1.";
    memchr::memmem::find_iter(body, NEEDLE).any(|start| {
        let escaped = start > 0 && body[start - 1] == b'\\';
        let tail = &body[start + NEEDLE.len()..];
        !escaped
            && memchr::memchr(b'.', tail)
                .and_then(|end| std::str::from_utf8(&tail[..end]).ok())
                .and_then(Protocol::parse)
                .is_some()
    })
}

/// The calling client's default model when the body names a bare model this gateway cannot
/// resolve and the client maps unknown names; `None` otherwise.
async fn unknown_model_default(context: &Context, route: &Route, json: &Value) -> Option<String> {
    if !matches!(
        route,
        Route::Chat { .. }
            | Route::Embeddings
            | Route::Openai(OpenaiCall::Create(_))
            | Route::Rerank
            | Route::Decision(_)
            | Route::GeminiEmbed { .. }
            | Route::Responses(ResponsesCall::Compact)
    ) {
        return None;
    }
    // Gemini names its model in the path, not in the body.
    let model = requested_model(route, json)?;
    let client = {
        let identity = context.identity();
        let client = identity.client()?;
        (client.unknown_model_to_default && client.default_model.is_some())
            .then(|| client.clone())?
    };
    let snapshot = context.llm.snapshot().await.ok()?;
    client
        .unknown_model_target(&model, &|name: &str| snapshot.resolve_ref(name).is_some())
        .map(str::to_owned)
}

/// Whether the calling client may use `model` (see [`RoutingSnapshot::allowed_by`]); without a
/// snapshot only the name as sent counts.
async fn scope_allows(context: &Context, model: &str) -> bool {
    let identity = context.identity();
    match context.llm.snapshot().await {
        Ok(snapshot) => snapshot.allowed_by(model, &|name: &str| identity.allows(name)),
        Err(_) => identity.allows(model),
    }
}

/// The model list in the shape the request asks for, filtered to what the caller may use:
/// `<provider name>/<model>` references, each only when the client's allow-list (or
/// `allow_all`) includes it.
async fn models(context: &Context, parts: &hyper::http::request::Parts) -> Response<GatewayBody> {
    let snapshot: std::sync::Arc<RoutingSnapshot> = match context.llm.snapshot().await {
        Ok(snapshot) => snapshot,
        Err(error) => return error_response(None, 500, error.message(), "api_error"),
    };
    let identity = context.identity();
    let names: Vec<String> = snapshot
        .listed_models()
        .into_iter()
        .filter(|name| snapshot.allowed_by(name, &|name: &str| identity.allows(name)))
        .collect();
    let body = if parts.uri.path().starts_with("/v1beta")
        || parts.headers.contains_key("x-goog-api-key")
    {
        json!({"models": names.iter().map(|name| gemini_model_json(name)).collect::<Vec<_>>()})
    } else if parts.headers.contains_key("x-typesafe-sdk") {
        // TypeSafe's SDKs (they send `X-TypeSafe-SDK`) read `ModelMetadataList`.
        json!({"models": names.iter().map(|name| json!({
            "name": name, "description": "", "release_date": "",
        })).collect::<Vec<_>>()})
    } else if parts.headers.contains_key("anthropic-version") {
        json!({
            "data": names.iter().map(|name| anthropic_model_json(name)).collect::<Vec<_>>(),
            "has_more": false,
            "first_id": names.first(),
            "last_id": names.last(),
        })
    } else {
        json!({"object": "list", "data": names.iter().map(|name| openai_model_json(name)).collect::<Vec<_>>()})
    };
    json_response(200, &body)
}

/// `GET …/models/{name}` in `family`'s shape (OpenAI's when `None`) when the caller may use the
/// model (listed, or a reference the routing resolves, within the client's scope), else a 404.
pub(super) async fn model_by_id(
    context: &Context,
    family: Option<Protocol>,
    name: &str,
) -> Response<GatewayBody> {
    let snapshot = match context.llm.snapshot().await {
        Ok(snapshot) => snapshot,
        Err(error) => return error_response(family, 500, error.message(), "api_error"),
    };
    let identity = context.identity();
    let known = snapshot.listed_models().iter().any(|listed| listed == name)
        || snapshot.resolve_ref(name).is_some();
    if !known || !snapshot.allowed_by(name, &|name: &str| identity.allows(name)) {
        return error_response(
            family,
            404,
            &format!("The model '{name}' does not exist or is not available to this client."),
            not_found_kind(family),
        );
    }
    let body = match family {
        Some(Protocol::Gemini) => gemini_model_json(name),
        Some(Protocol::AnthropicMessages) => anthropic_model_json(name),
        _ => openai_model_json(name),
    };
    json_response(200, &body)
}

/// One model as OpenAI's `models.list` and `models.retrieve` describe it.
fn openai_model_json(name: &str) -> Value {
    json!({"id": name, "object": "model", "created": 0, "owned_by": "spanbay"})
}

/// One model as Anthropic's `models.list` and `models.retrieve` describe it.
fn anthropic_model_json(name: &str) -> Value {
    json!({"type": "model", "id": name, "display_name": name, "created_at": "1970-01-01T00:00:00Z"})
}

/// One model as Gemini's `models.list` and `models.get` describe it.
fn gemini_model_json(name: &str) -> Value {
    json!({
        "name": format!("models/{name}"),
        "displayName": name,
        "supportedGenerationMethods": ["generateContent", "streamGenerateContent", "countTokens"],
    })
}

/// The prompt size by the one estimate (`spanbay_model::tokens`).
#[must_use]
pub(super) fn estimate_tokens(request: &HubRequest) -> u64 {
    spanbay_model::tokens::request_tokens(request)
}

/// `response` marked as SpanBay's own estimate.
fn estimated(mut response: Response<GatewayBody>) -> Response<GatewayBody> {
    response
        .headers_mut()
        .insert(ESTIMATE_HEADER, HeaderValue::from_static("1"));
    response
}

/// `POST /v1/messages/count_tokens`: the count of the first Messages target of the model that
/// answers it (exact), else SpanBay's estimate, marked as one: no such target, or none of them
/// counted (a relay without the endpoint, an error, an unreachable address).
async fn count_tokens(context: &Context, inbound: Inbound) -> Response<GatewayBody> {
    if let Some(counted) = calls::count_tokens(context, &inbound).await {
        return counted;
    }
    let Some(codec) = codec(Protocol::AnthropicMessages) else {
        return error_response(None, 500, "the Anthropic codec is missing", "api_error");
    };
    match codec.decode_request(&inbound.json, &InboundHint::default()) {
        Ok(request) => estimated(json_response(
            200,
            &json!({"input_tokens": estimate_tokens(&request)}),
        )),
        Err(error) => error_response(
            Some(Protocol::AnthropicMessages),
            super::server::status_of(&error),
            error.message(),
            "invalid_request_error",
        ),
    }
}

/// Gemini `:countTokens`: the count of the first Gemini target of the model that answers it
/// (exact), else SpanBay's estimate, marked as one. Content the hub cannot represent (code
/// execution parts, video) is estimated from the JSON size instead of refused: a count is a
/// size question, not a translation.
async fn gemini_count_tokens(context: &Context, inbound: Inbound) -> Response<GatewayBody> {
    if let Some(counted) = calls::gemini_count_tokens(context, &inbound).await {
        return counted;
    }
    let Some(codec) = codec(Protocol::Gemini) else {
        return error_response(None, 500, "the Gemini codec is missing", "api_error");
    };
    let body = inbound
        .json
        .get("generateContentRequest")
        .unwrap_or(&inbound.json);
    let hint = InboundHint {
        model: Some("count".to_owned()),
        stream: false,
    };
    let tokens = match codec.decode_request(body, &hint) {
        Ok(request) => estimate_tokens(&request),
        Err(spanbay_base::error::AppError::Unsupported { .. }) => {
            let mut tally = spanbay_model::tokens::Tally::default();
            tally.json(body);
            tally.tokens()
        }
        Err(error) => {
            return error_response(
                Some(Protocol::Gemini),
                super::server::status_of(&error),
                error.message(),
                "INVALID_ARGUMENT",
            );
        }
    };
    estimated(json_response(200, &json!({"totalTokens": tokens})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_cover_every_documented_endpoint() {
        let chat = |protocol| Route::Chat {
            protocol,
            hint: InboundHint::default(),
        };
        assert_eq!(route(&Method::GET, "/health"), Route::Health);
        assert_eq!(route(&Method::GET, "/v1/models/"), Route::Models);
        assert_eq!(route(&Method::GET, "/v1beta/models"), Route::Models);
        assert_eq!(
            route(&Method::POST, "/v1/chat/completions"),
            chat(Protocol::OpenaiChat)
        );
        assert_eq!(
            route(&Method::POST, "/v1/responses"),
            chat(Protocol::OpenaiResponses)
        );
        assert_eq!(
            route(&Method::POST, "/v1/messages"),
            chat(Protocol::AnthropicMessages)
        );
        assert_eq!(
            route(&Method::POST, "/v1/messages/count_tokens"),
            Route::CountTokens
        );
        assert_eq!(route(&Method::POST, "/v1/embeddings"), Route::Embeddings);
        assert_eq!(
            route(&Method::POST, "/v1/completions"),
            Route::Openai(OpenaiCall::Create("/completions"))
        );
        assert_eq!(route(&Method::POST, "/v1/rerank"), Route::Rerank);
        assert_eq!(
            route(&Method::POST, "/v1/systemone"),
            Route::Decision(Protocol::DecisionSystemone)
        );
        assert_eq!(
            route(&Method::POST, "/v1/decisions"),
            Route::Decision(Protocol::DecisionOpenai)
        );
        assert!(matches!(
            route(&Method::GET, "/v1/chat/completions"),
            Route::Openai(OpenaiCall::Unsupported(_))
        ));
        assert_eq!(route(&Method::POST, "/nope"), Route::NotFound);
    }

    #[test]
    fn gemini_routes_carry_the_model_and_stream_flag() {
        assert_eq!(
            route(
                &Method::POST,
                "/v1beta/models/gemini-x:streamGenerateContent"
            ),
            Route::Chat {
                protocol: Protocol::Gemini,
                hint: InboundHint {
                    model: Some("gemini-x".into()),
                    stream: true
                }
            }
        );
        assert_eq!(
            route(
                &Method::POST,
                "/v1beta/models/openai%2Fgpt-x:generateContent"
            ),
            Route::Chat {
                protocol: Protocol::Gemini,
                hint: InboundHint {
                    model: Some("openai/gpt-x".into()),
                    stream: false
                }
            }
        );
        assert_eq!(
            route(&Method::POST, "/v1beta/models/x:countTokens"),
            Route::GeminiCount("x".into())
        );
        assert_eq!(
            route(&Method::POST, "/v1beta/models/e:batchEmbedContents"),
            Route::GeminiEmbed {
                model: "e".into(),
                batch: true
            }
        );
        assert_eq!(
            route(&Method::POST, "/v1beta/models/x:countTokensNow"),
            Route::NotFound
        );
    }

    #[test]
    fn token_estimate_counts_text_tools_and_images() {
        let mut request = HubRequest::user_prompt("m", "x".repeat(400));
        request.system = Some("y".repeat(40));
        assert_eq!(estimate_tokens(&request), 110);
        request.messages.push(crate::llm::hub::HubMessage {
            role: crate::llm::hub::HubRole::User,
            content: vec![crate::llm::hub::HubPart::Image {
                image: crate::llm::hub::HubImage::Url { url: "u".into() },
                detail: None,
            }],
        });
        assert_eq!(estimate_tokens(&request), 1610);
    }
}
