//! Gemini's REST surface beyond generation: `models.get`, the calls that make a server-side
//! resource (batches, cached contents, long-running predictions) and their follow-ups, and the
//! endpoints the gateway refuses by name.
//!
//! Route these paths and forward them to a Gemini target as they are. A
//! resource lives in the project of the API key that made it, so the `gemini` bindings remember
//! which provider key made each one and send every follow-up, and every `generateContent` that
//! names a remembered `cachedContent`, to that same key (`bindings`).

use std::time::Duration;

use bytes::Bytes;
use hyper::{Method, Response};
use serde_json::Value;

use crate::llm::router::Target;
use crate::llm::upstream::Call;
use crate::llm::wire::Protocol;

use super::bindings;
use super::errors::error_response;
use super::handlers::{Route, percent_decode};
use super::server::{Context, GatewayBody};

/// Gemini protocol only.
const GEMINI: &[Protocol] = &[Protocol::Gemini];

/// Whole-request timeout of a follow-up call.
const FOLLOW_UP_TIMEOUT: Duration = Duration::from_secs(60);

/// The model actions that make a resource (or answer at once, `:predict`), forwarded verbatim.
const CREATING_ACTIONS: [&str; 4] = [
    "batchGenerateContent",
    "asyncBatchEmbedContent",
    "predict",
    "predictLongRunning",
];

/// Model actions of the Generative Language API the gateway refuses by name (semantic retrieval
/// answers and the PaLM methods).
const LEGACY_ACTIONS: [&str; 7] = [
    "generateAnswer",
    "generateMessage",
    "generateText",
    "countMessageTokens",
    "countTextTokens",
    "embedText",
    "batchEmbedText",
];

/// The 501 text of an endpoint the gateway does not serve.
const FILES: &str = "The SpanBay gateway forwards JSON bodies only and does not proxy the Gemini \
                     Files API (resumable uploads, downloads); upload files to the provider \
                     directly or send media inline.";
const LIVE: &str = "The SpanBay gateway does not proxy the Gemini Live API (WebSocket \
                    BidiGenerateContent).";
const LISTS: &str = "The SpanBay gateway cannot list Gemini resources across provider keys; read \
                     each resource by the name its create call returned.";
const OTHER: &str = "The SpanBay gateway does not serve this Gemini endpoint (file search stores, \
                     corpora, tuned models, ephemeral tokens and the legacy PaLM methods are not \
                     forwarded).";

/// The Gemini route of `full` (a path without the trailing `/`), or `None` when it is no Gemini
/// REST path the gateway knows. Resource paths count under `/v1beta/` only: `/v1/files` and
/// `/v1/batches` are OpenAI's; a model action (`models/{model}:{action}`) counts under `/v1/` too.
pub(super) fn route(method: &Method, full: &str) -> Option<Route> {
    if full.starts_with("/upload/v1beta/") || full.starts_with("/download/v1beta/") {
        return Some(Route::GeminiUnsupported(FILES));
    }
    if full.starts_with("/ws/google.ai.generativelanguage.") {
        return Some(Route::GeminiUnsupported(LIVE));
    }
    let (path, beta) = match full.strip_prefix("/v1beta/") {
        Some(path) => (path, true),
        None => (full.strip_prefix("/v1/models/")?, false),
    };
    // Only a model action is Gemini's under `/v1/`.
    if !beta && !path.contains(':') {
        return None;
    }
    let owned;
    let path = if beta {
        path
    } else {
        owned = format!("models/{path}");
        owned.as_str()
    };
    let (resource, action) = match path.split_once(':') {
        Some((resource, action)) => (resource, Some(action)),
        None => (path, None),
    };
    let segments: Vec<&str> = resource.split('/').collect();
    let bound = || {
        let decoded: Vec<String> = segments.iter().map(|s| percent_decode(s)).collect();
        let joined = decoded.join("/");
        let path = match action {
            Some(act) => format!("{joined}:{}", percent_decode(act)),
            None => joined,
        };
        Route::GeminiBound {
            method: method.clone(),
            path,
        }
    };
    Some(match (segments.as_slice(), action) {
        (["models", model], None) if beta && *method == Method::GET => {
            Route::GeminiModel(percent_decode(model))
        }
        (["models", model], Some(action))
            if *method == Method::POST && CREATING_ACTIONS.contains(&action) =>
        {
            Route::GeminiCreate {
                model: Some(percent_decode(model)),
                action: Some(action.to_owned()),
            }
        }
        (["models", _], Some(action)) if LEGACY_ACTIONS.contains(&action) => {
            Route::GeminiUnsupported(OTHER)
        }
        (["cachedContents"], None) if *method == Method::POST => Route::GeminiCreate {
            model: None,
            action: None,
        },
        (["cachedContents" | "batches" | "operations"], None)
        | (["models", _, "operations"], None) => Route::GeminiUnsupported(LISTS),
        (["cachedContents", _] | ["batches", _] | ["operations", _], _)
        | (["models", _, "operations", _], _) => bound(),
        (["files" | "generatedFiles", ..], _) => Route::GeminiUnsupported(FILES),
        (
            [
                "fileSearchStores" | "corpora" | "tunedModels" | "auth_tokens" | "dynamic"
                | "ragStores",
                ..,
            ],
            _,
        ) => Route::GeminiUnsupported(OTHER),
        _ => return None,
    })
}

/// The URL of `path` (a resource path such as `cachedContents/abc`) under the target's Gemini
/// endpoint, with the client's query and the endpoint's own; `None` when the target speaks no
/// Gemini or its address has no `/models/` root to hang the path on.
fn resource_url(target: &Target, path: &str, client_query: Option<&str>) -> Option<String> {
    let url = target.url(Protocol::Gemini, false).ok()?;
    let (address, endpoint_query) = match url.split_once('?') {
        Some((address, query)) => (address, Some(query)),
        None => (url.as_str(), None),
    };
    let root = &address[..address.rfind("/models/")?];
    let client_query = bindings::upstream_query(client_query);
    let query: Vec<&str> = client_query
        .as_deref()
        .into_iter()
        .chain(endpoint_query)
        .filter(|query| !query.is_empty())
        .collect();
    Some(if query.is_empty() {
        format!("{root}/{path}")
    } else {
        format!("{root}/{path}?{}", query.join("&"))
    })
}

/// The body and URL of a creating call for one target: `models/{target}:{action}` with the
/// client's bytes, or `cachedContents` with the body's `model` set to the target's.
pub(super) fn create_request(
    target: &Target,
    action: Option<&str>,
    raw: &[u8],
) -> Option<(String, Bytes)> {
    let model = target.model.trim_start_matches("models/");
    if !valid_model_segment(model) {
        return None;
    }
    match action {
        Some(action) if bindings::valid_id(action) => Some((
            resource_url(target, &format!("models/{model}:{action}"), None)?,
            Bytes::copy_from_slice(raw),
        )),
        Some(_) => None,
        None => {
            let body = super::passthrough::with_model(raw, &format!("models/{model}"))?;
            Some((
                resource_url(target, "cachedContents", None)?,
                Bytes::from(body),
            ))
        }
    }
}

fn valid_model_segment(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 256
        && !model.contains("..")
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn valid_bound_path(path: &str) -> bool {
    let (resource, action) = match path.split_once(':') {
        Some((resource, action)) => (resource, Some(action)),
        None => (path, None),
    };
    if action.is_some_and(|act| !bindings::valid_id(act)) {
        return false;
    }
    let segments: Vec<&str> = resource.split('/').collect();
    match segments.as_slice() {
        ["cachedContents" | "batches" | "operations", id] => bindings::valid_id(id),
        ["models", model, "operations", id] => valid_model_segment(model) && bindings::valid_id(id),
        _ => false,
    }
}

/// Remembers the resource an answer names (`name` of a batch, cached content or operation) as
/// made by `target` for the caller.
pub(super) fn remember(context: &Context, target: &Target, answer: &[u8]) {
    let Ok(answer) = serde_json::from_slice::<Value>(answer) else {
        return;
    };
    let Some(name) = answer.get("name").and_then(Value::as_str) else {
        return;
    };
    if valid_bound_path(name) {
        context.shared.gemini.bind(context, name, target);
    }
}

/// The provider, key and model a `generateContent` must use for the `cachedContent` it names,
/// when this gateway made that cache for the caller.
pub(super) fn cache_pin(context: &Context, json: &Value) -> Option<(String, String, String)> {
    let name = ["cachedContent", "cached_content"]
        .iter()
        .find_map(|key| json.get(*key)?.as_str())?;
    let binding = context.shared.gemini.lookup(context, name)?;
    Some((binding.provider_id, binding.key_id, binding.model))
}

/// A call on a resource this gateway made, forwarded to the key that made it; a successful
/// `DELETE` forgets it.
pub(super) async fn follow_up(
    context: &Context,
    method: &Method,
    path: &str,
    query: Option<&str>,
    body: Bytes,
) -> Response<GatewayBody> {
    let family = Some(Protocol::Gemini);
    if !valid_bound_path(path) {
        return error_response(family, 400, "invalid resource id", "invalid_request_error");
    }
    let name = path.split_once(':').map_or(path, |(name, _)| name);
    let Some(binding) = context.shared.gemini.lookup(context, name) else {
        return bindings::unknown(family, name);
    };
    let target = match bindings::bound_target(context, &binding, GEMINI, family).await {
        Ok(target) => target,
        Err(response) => return response,
    };
    let Some(url) = resource_url(&target, path, query) else {
        return bindings::unknown(family, name);
    };
    let null = Value::Null;
    let call = Call {
        runtime: &context.llm,
        target: &target,
        protocol: Protocol::Gemini,
        stream: false,
        url: Some(&url),
        body: &null,
        timeout: FOLLOW_UP_TIMEOUT,
        cancel: None,
    };
    let body = (!body.is_empty()).then_some(body);
    match bindings::send(context, &call, method, body, family).await {
        Ok(response) => {
            if *method == Method::DELETE {
                context.shared.gemini.remove(context, name);
            }
            bindings::relayed(response)
        }
        Err(response) => response,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_rest_paths_route_to_create_follow_up_or_an_explicit_refusal() {
        let post = Method::POST;
        assert_eq!(
            route(&Method::GET, "/v1beta/models/gemini-x"),
            Some(Route::GeminiModel("gemini-x".into()))
        );
        assert_eq!(
            route(&post, "/v1beta/models/gemini-x:batchGenerateContent"),
            Some(Route::GeminiCreate {
                model: Some("gemini-x".into()),
                action: Some("batchGenerateContent".into())
            })
        );
        assert_eq!(
            route(&post, "/v1beta/cachedContents"),
            Some(Route::GeminiCreate {
                model: None,
                action: None
            })
        );
        assert_eq!(
            route(&post, "/v1beta/batches/b1:cancel"),
            Some(Route::GeminiBound {
                method: post.clone(),
                path: "batches/b1:cancel".into()
            })
        );
        assert_eq!(
            route(&Method::GET, "/v1beta/models/veo/operations/op1"),
            Some(Route::GeminiBound {
                method: Method::GET,
                path: "models/veo/operations/op1".into()
            })
        );
        assert_eq!(
            route(&Method::GET, "/v1beta/cachedContents"),
            Some(Route::GeminiUnsupported(LISTS))
        );
        assert_eq!(
            route(&post, "/upload/v1beta/files"),
            Some(Route::GeminiUnsupported(FILES))
        );
        assert_eq!(
            route(&Method::GET, "/v1beta/files/abc"),
            Some(Route::GeminiUnsupported(FILES))
        );
        assert_eq!(
            route(
                &Method::GET,
                "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
            ),
            Some(Route::GeminiUnsupported(LIVE))
        );
        assert_eq!(
            route(&post, "/v1beta/models/x:generateAnswer"),
            Some(Route::GeminiUnsupported(OTHER))
        );
        assert_eq!(route(&post, "/v1beta/nope"), None);
        assert!(valid_bound_path("operations/op_123"));
        assert!(valid_bound_path(
            "models/gemini-2.5-flash/operations/op_123"
        ));
        assert!(valid_bound_path("batches/b1:cancel"));
        assert!(!valid_bound_path("operations/../../evil"));
        assert!(!valid_bound_path("operations/bad.id"));
        assert!(!valid_bound_path("models/..%2Fevil/operations/op_123"));
    }
}
