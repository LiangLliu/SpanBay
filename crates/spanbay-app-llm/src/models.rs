//! Model-list use cases of a provider: the read-only refresh and its drift, "Mark as seen",
//! capability overrides, and bulk enable and disable with Undo.
//!
//! Glue the store's model functions to the app. The refresh fetches the
//! list through the safe transport with the provider's own origin and auth style and parses it
//! with the sniffer's tolerant parser; it never adds, enables or deletes a row.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use spanbay_base::cancel::CancelToken;
use spanbay_base::error::{AppError, ErrorCode};
use spanbay_base::time;
use spanbay_llm::llm::catalog::CatalogIndex;
use spanbay_llm::llm::events::LlmEvent;
use spanbay_llm::llm::probe::listing::{KeyListFailure, ModelDrift};
use spanbay_llm::llm::safe_http::{
    SafeHttp, SafeMethod, SafeRequest, SafeResponse, SafeTransportError,
};
use spanbay_llm::llm::sniff::{ListCursor, MAX_PAGES, parse_list_page};
use spanbay_llm::llm::wire::{AuthStyle, Protocol, Quirks, models_url, request_headers};
use spanbay_llm::llm::{
    providers::Provider,
    records::{BulkEnableReport, ProviderKey, UndoReport},
    store::{self, ListedModel},
};
use spanbay_model::model_catalog::{ModelPricing, PricingMode};
use spanbay_store::write;

use super::{AppState, SAVED_PROVIDER_ALLOW_PRIVATE, safe_http_for};

/// Time limit of one list request.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

/// Time limit of connection setup.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Body cap of one list page: OpenRouter's list exceeds 256 KiB.
const LIST_BODY_CAP: usize = 2 * 1024 * 1024;

/// Entries asked per page where the protocol takes a page size.
const PAGE_SIZE: &str = "1000";

/// The chat protocol whose headers authenticate the list request: the provider's primary
/// protocol, else the first of the chat preference order it speaks, else OpenAI-style.
pub(super) fn list_protocol(provider: &Provider) -> Protocol {
    let speaks = |protocol: Protocol| {
        provider
            .endpoints
            .iter()
            .any(|endpoint| endpoint.enabled && endpoint.protocol == protocol)
    };
    provider
        .primary_protocol
        .filter(|protocol| speaks(*protocol))
        .or_else(|| {
            [
                Protocol::OpenaiChat,
                Protocol::AnthropicMessages,
                Protocol::OpenaiResponses,
                Protocol::Gemini,
            ]
            .into_iter()
            .find(|protocol| speaks(*protocol))
        })
        .unwrap_or(Protocol::OpenaiChat)
}

/// The URL of one list page: the provider's list URL plus the protocol's page-size parameter and
/// the cursor of the previous page.
fn page_url(base: &str, protocol: Protocol, cursor: Option<&ListCursor>) -> String {
    let Ok(mut url) = url::Url::parse(base) else {
        return base.to_owned();
    };
    {
        let mut query = url.query_pairs_mut();
        match protocol {
            Protocol::Gemini => {
                query.append_pair("pageSize", PAGE_SIZE);
            }
            Protocol::AnthropicMessages => {
                query.append_pair("limit", PAGE_SIZE);
            }
            _ => {}
        }
        if let Some(cursor) = cursor {
            let (name, value) = cursor.query_pair();
            query.append_pair(name, value);
        }
    }
    if url.query() == Some("") {
        url.set_query(None);
    }
    url.into()
}

fn transport_error(error: &SafeTransportError) -> AppError {
    match error {
        SafeTransportError::Cancelled => AppError::cancelled(),
        SafeTransportError::Blocked { .. } => {
            AppError::validation("the provider's address is not allowed (blocked_address)")
        }
        SafeTransportError::Timeout => {
            AppError::network("the provider did not answer the model list request in time")
                .coded(ErrorCode::ModelListTimeout, None)
        }
        other => AppError::network(format!(
            "the provider did not answer the model list request ({})",
            other.kind()
        ))
        .coded(ErrorCode::ModelListTransport, Some(other.kind().to_owned())),
    }
}

/// A failed list answer, coded by what the UI tells the user to fix: the key, the list
/// address, or an address that serves a web page.
fn status_error(response: &SafeResponse) -> AppError {
    let status = response.status;
    match status {
        401 | 403 => AppError::network(format!(
            "the provider rejected the key on the model list ({status})"
        ))
        .coded(ErrorCode::ModelListUnauthorized, Some(status.to_string())),
        404 => AppError::network("the provider answered the model list request with 404")
            .coded(ErrorCode::ModelListNotFound, Some(status.to_string())),
        _ if response.looks_like_html() => AppError::network(format!(
            "the provider answered the model list request with a web page ({status})"
        ))
        .coded(ErrorCode::ModelListHtml, Some(status.to_string())),
        _ => AppError::network(format!(
            "the provider answered the model list request with {status}"
        )),
    }
}

/// A list page that does not parse: a web page is coded (`model_list_html`), any other shape is not.
fn shape_error(response: &SafeResponse) -> AppError {
    if response.looks_like_html() {
        AppError::network("the model list address answered with a web page, not a list")
            .coded(ErrorCode::ModelListHtml, None)
    } else {
        AppError::network("the model list has an unrecognised shape")
    }
}

/// The `NotFound` for a provider id that no longer exists.
pub(crate) fn provider_not_found(id: &str) -> AppError {
    AppError::not_found(format!("provider {id} not found"))
        .coded(ErrorCode::ProviderNotFound, Some(id.to_owned()))
}

/// Fetches the provider's model list with each of its keys and stores the comparison with the
/// stored rows. Read-only for the rows: it adds, enables and deletes nothing; it updates
/// the metadata of rows that exist and flags those no key lists any more.
///
/// Relays such as sub2api and new-api bind each key to a group with its own models,
/// so every key's list is read and stored as that
/// key's (`llm_key_models`): with `key_id` that key and every enabled key never read before,
/// else every enabled key. A key whose list fails keeps its previous one (in
/// [`ModelDrift::key_failures`]); the refresh fails only when every key fails.
///
/// Each list is fetched through the safe transport (no redirects, pinned addresses, 2 MiB cap per
/// page, at most 5 pages) from the provider's origin only.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown provider or key or a provider that needs a key it does not
/// have, [`AppError::Unsupported`] when the provider has no list endpoint, [`AppError::Network`]
/// for an upstream failure or an unrecognised answer, [`AppError::Cancelled`].
pub async fn llm_models_refresh(
    state: &AppState,
    provider_id: &str,
    key_id: Option<&str>,
    cancel_token: Option<String>,
) -> Result<ModelDrift, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    let id = provider_id.to_owned();
    let (base_url, proxy_url) = state
        .db_blocking(move |connection| -> Result<_, AppError> {
            let raw =
                store::get_provider(connection, &id)?.ok_or_else(|| provider_not_found(&id))?;
            let provider = store::resolve_provider_for_runtime(connection, &raw)?;
            Ok((provider.base_url, provider.proxy_url))
        })
        .await?;
    if guard.token().is_cancelled() {
        return Err(AppError::cancelled());
    }
    let http = safe_http_for(state, &base_url, &proxy_url)?;
    refresh_models_with_token(state, &http, provider_id, key_id, guard.token()).await
}

/// One key's model list.
struct KeyList {
    /// The models with their metadata.
    listed: Vec<ListedModel>,
    /// Each model with its default enabled flag (Chat and Embedding start enabled).
    seeded: Vec<(ListedModel, bool)>,
    /// Prices the provider's own list declared (`PricingMode::Custom`).
    declared_prices: Vec<ModelPricing>,
    /// Each model with the protocols the relay declared for it.
    declared: Vec<(String, Option<Vec<Protocol>>)>,
    /// The native protocol the list's shape suggests.
    preferred: Option<Protocol>,
    /// False when a page was cut at the size cap, unreadable after the first, or the pages ran
    /// past [`MAX_PAGES`]: the list may lack models the provider still serves.
    complete: bool,
}

/// What one list request needs besides the key.
struct ListContext<'a> {
    http: &'a dyn SafeHttp,
    provider: &'a Provider,
    base: String,
    quirks: Quirks,
    index: &'a CatalogIndex,
}

/// The protocols new-api's `supported_endpoint_types` name; `None` when it names none of them.
fn declared_protocols(types: &[String]) -> Option<Vec<Protocol>> {
    let mut protocols: Vec<Protocol> = types
        .iter()
        .filter_map(|word| match word.to_ascii_lowercase().as_str() {
            "openai" => Some(Protocol::OpenaiChat),
            "openai-response" | "openai-responses" => Some(Protocol::OpenaiResponses),
            "anthropic" => Some(Protocol::AnthropicMessages),
            "gemini" => Some(Protocol::Gemini),
            "embeddings" => Some(Protocol::Embeddings),
            _ => None,
        })
        .collect();
    protocols.sort_unstable();
    protocols.dedup();
    (!protocols.is_empty()).then_some(protocols)
}

/// The native protocol a list body's shape suggests: Anthropic's entries (`type: "model"` with a
/// `display_name`, as sub2api answers for a Claude group) or Gemini's (`models[]` with
/// `supportedGenerationMethods`). An OpenAI-shaped list says nothing: relays answer it for chat,
/// Responses and converted groups alike.
fn list_shape_protocol(body: &[u8]) -> Option<Protocol> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let first = |field: &str| {
        value
            .get(field)
            .and_then(serde_json::Value::as_array)
            .and_then(|items| items.first())
            .cloned()
    };
    if let Some(entry) = first("data")
        && entry.get("type").and_then(serde_json::Value::as_str) == Some("model")
        && entry.get("display_name").is_some()
        && entry.get("object").is_none()
    {
        return Some(Protocol::AnthropicMessages);
    }
    first("models")
        .filter(|entry| entry.get("supportedGenerationMethods").is_some())
        .map(|_| Protocol::Gemini)
}

/// The protocol whose headers authenticate `key`'s list request: the first chat protocol the
/// user limited the key to, else the key's native protocol, when the provider speaks it; else
/// the provider's list protocol.
fn key_list_protocol(provider: &Provider, key: Option<&ProviderKey>) -> Protocol {
    let speaks = |protocol: &Protocol| {
        protocol.is_chat()
            && provider
                .endpoints
                .iter()
                .any(|endpoint| endpoint.enabled && endpoint.protocol == *protocol)
    };
    key.and_then(|key| {
        key.protocols
            .as_deref()
            .and_then(|limit| limit.iter().copied().find(speaks))
            .or(key.preferred_protocol.filter(speaks))
    })
    .unwrap_or_else(|| list_protocol(provider))
}

/// Reads one key's list. A first page rejected (401/403) with headers that carried no
/// `x-api-key` is asked once more the Anthropic way (`Authorization` and `x-api-key`), with
/// headers that carried no `Authorization` once more the OpenAI way: relays disagree on the
/// header a key travels in, and a key's group can decide it.
async fn read_key_list(
    context: &ListContext<'_>,
    key: Option<&ProviderKey>,
    secret: &str,
    token: &CancelToken,
) -> Result<KeyList, AppError> {
    let mut protocol = key_list_protocol(context.provider, key);
    let auth_for = |protocol: Protocol| {
        context
            .provider
            .endpoints
            .iter()
            .find(|endpoint| endpoint.enabled && endpoint.protocol == protocol)
            .and_then(|endpoint| endpoint.auth)
            .unwrap_or(context.provider.auth)
    };
    let mut headers = request_headers(protocol, auth_for(protocol), secret, &context.quirks);
    let lookup = |id: &str| context.index.lookup(id);
    let mut list = KeyList {
        listed: Vec::new(),
        seeded: Vec::new(),
        declared_prices: Vec::new(),
        declared: Vec::new(),
        preferred: None,
        complete: true,
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut cursor: Option<ListCursor> = None;
    let mut retried = secret.trim().is_empty();
    let mut page = 0;
    while page < MAX_PAGES {
        let request = SafeRequest {
            method: SafeMethod::Get,
            url: page_url(&context.base, protocol, cursor.as_ref()),
            headers: headers.clone(),
            body: None,
            timeout: LIST_TIMEOUT,
            connect_timeout: CONNECT_TIMEOUT,
            max_body: LIST_BODY_CAP,
            allow_private: SAVED_PROVIDER_ALLOW_PRIVATE,
        };
        let response = context
            .http
            .send(request, token)
            .await
            .map_err(|error| transport_error(&error))?;
        if !response.is_success() {
            if page == 0 && !retried && matches!(response.status, 401 | 403) {
                retried = true;
                let has = |name: &str| headers.iter().any(|(header, _)| header == name);
                let other = if has("x-api-key") {
                    (!has("authorization")).then_some(Protocol::OpenaiChat)
                } else {
                    Some(Protocol::AnthropicMessages)
                };
                if let Some(other) = other {
                    protocol = other;
                    headers = request_headers(other, AuthStyle::Bearer, secret, &context.quirks);
                    continue;
                }
            }
            return Err(status_error(&response));
        }
        list.complete &= !response.truncated;
        let Some(parsed) = parse_list_page(&response.body, response.truncated, &lookup) else {
            if page == 0 {
                return Err(shape_error(&response));
            }
            list.complete = false;
            break;
        };
        if page == 0 && !response.truncated {
            list.preferred = list_shape_protocol(&response.body);
        }
        for model in parsed.models {
            if seen.insert(model.id.clone()) {
                if model.price_declared
                    && let Ok(pricing) = (ModelPricing {
                        mode: PricingMode::Custom,
                        input_per_mtok: model.input_cost_per_mtok,
                        output_per_mtok: model.output_cost_per_mtok,
                        ..ModelPricing::dynamic("", &model.id)
                    })
                    .validated()
                {
                    list.declared_prices.push(pricing);
                }
                list.declared.push((
                    model.id.clone(),
                    declared_protocols(&model.declared_endpoint_types),
                ));
                let entry = ListedModel {
                    id: model.id,
                    context: model.context_window,
                    max_output: model.max_output,
                    capabilities: model.capabilities,
                };
                list.seeded.push((entry.clone(), model.default_enabled));
                list.listed.push(entry);
            }
        }
        cursor = parsed.next;
        if cursor.is_none() {
            break;
        }
        page += 1;
    }
    list.complete &= cursor.is_none();
    Ok(list)
}

const fn error_code_str(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::UnresolvedVariable => "unresolved_variable",
        ErrorCode::InvalidUrl => "invalid_url",
        ErrorCode::ClientBuild => "client_build",
        ErrorCode::BodyRead => "body_read",
        ErrorCode::InvalidHeader => "invalid_header",
        ErrorCode::MultipartRead => "multipart_read",
        ErrorCode::GraphqlVariables => "graphql_variables",
        ErrorCode::GraphqlSerialize => "graphql_serialize",
        ErrorCode::OauthToken => "oauth_token",
        ErrorCode::RedirectRefused => "redirect_refused",
        ErrorCode::GuardRefused => "guard_refused",
        ErrorCode::RequestTooLarge => "request_too_large",
        ErrorCode::ScriptFailed => "script_failed",
        ErrorCode::UnsupportedProtocol => "unsupported_protocol",
        ErrorCode::UnsupportedMethod => "unsupported_method",
        ErrorCode::UnsupportedBody => "unsupported_body",
        ErrorCode::StaleWrite => "stale_write",
        ErrorCode::HostChangeNeedsConfirm => "host_change_needs_confirm",
        ErrorCode::GatewayTokenRequired => "gateway_token_required",
        ErrorCode::NoModel => "no_model",
        ErrorCode::ModelListUnauthorized => "model_list_unauthorized",
        ErrorCode::ModelListNotFound => "model_list_not_found",
        ErrorCode::ModelListHtml => "model_list_html",
        ErrorCode::ModelListTimeout => "model_list_timeout",
        ErrorCode::ModelListTransport => "model_list_transport",
        ErrorCode::ProviderNotFound => "provider_not_found",
        ErrorCode::KeyStoreUnavailable => "key_store_unavailable",
        ErrorCode::NameTaken => "name_taken",
        ErrorCode::NameHasSlash => "name_has_slash",
        ErrorCode::AgentTouchedSecret => "agent_touched_secret",
        ErrorCode::AgentTouchedSecretGuarded => "agent_touched_secret_guarded",
        ErrorCode::WorkspaceNotFound => "workspace_not_found",
        ErrorCode::DatabaseBusy => "database_busy",
        ErrorCode::DiskFull => "disk_full",
        ErrorCode::PermissionDenied => "permission_denied",
    }
}

/// Records how reading `key_id`'s list ended: a success or a cancel forgets the key, a failure
/// keeps its code for the key's `models_listing`.
fn note_listing(state: &AppState, key_id: &str, error: Option<&AppError>) {
    let mut listing = state
        .llm
        .services
        .key_listing
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match error.filter(|error| !error.is_cancelled()) {
        Some(error) => {
            let code = error
                .code()
                .map(error_code_str)
                .unwrap_or_default()
                .to_owned();
            listing.insert(key_id.to_owned(), Some(code));
        }
        None => {
            listing.remove(key_id);
        }
    }
}

/// Marks `key_id`'s list as being read (its `models_listing` says `reading` until the read
/// ends), or, with `reading = false`, drops a mark no read cleared (the refresh failed before it
/// reached the key).
pub(crate) fn mark_listing(state: &AppState, key_id: &str, reading: bool) {
    let mut listing = state
        .llm
        .services
        .key_listing
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if reading {
        listing.insert(key_id.to_owned(), None);
    } else if listing.get(key_id).is_some_and(Option::is_none) {
        listing.remove(key_id);
    }
}

type ListInputs = (
    Provider,
    String,
    Vec<(Option<ProviderKey>, String)>,
    std::collections::BTreeMap<String, String>,
    Arc<spanbay_llm::llm::price_book::PriceBook>,
);

async fn load_list_inputs(
    state: &AppState,
    provider_id: &str,
    key_id: Option<&str>,
) -> Result<ListInputs, AppError> {
    let (provider_id_owned, key_id_owned) = (provider_id.to_owned(), key_id.map(str::to_owned));
    let llm = Arc::clone(&state.llm);
    state
        .db_blocking(move |connection| {
            let provider_id = provider_id_owned.as_str();
            let key_id = key_id_owned.as_deref();
            let raw_provider = store::get_provider(connection, provider_id)?
                .ok_or_else(|| provider_not_found(provider_id))?;
            let provider = store::resolve_provider_for_runtime(connection, &raw_provider)?;
            let endpoint = provider.models_endpoint.clone().ok_or_else(|| {
                AppError::unsupported(format!(
                    "{} has no model list endpoint: add models by hand",
                    provider.name
                ))
            })?;
            if let Some(id) = key_id
                && store::get_key(connection, id)?.is_none_or(|key| key.provider_id != provider.id)
            {
                return Err(AppError::not_found("the provider has no usable key"));
            }
            let mut keys: Vec<(Option<ProviderKey>, String)> = Vec::new();
            for key in store::list_keys(connection, Some(&provider.id))? {
                // The asked key, plus the enabled keys whose list was never read: the union of
                // the stored lists then covers every key.
                let wanted = match key_id {
                    Some(id) => key.id == id || (key.enabled && key.models_listed_at_ms.is_none()),
                    None => key.enabled,
                };
                if wanted && let Some(resolved) = store::get_resolved_key(connection, &key.id)? {
                    keys.push((Some(resolved.key), resolved.secret));
                }
            }
            if keys.is_empty() {
                if key_id.is_none() && provider.auth == AuthStyle::None {
                    keys.push((None, String::new()));
                } else {
                    return Err(AppError::not_found("the provider has no usable key"));
                }
            }
            let headers = store::resolve_provider_headers(connection, &provider)?;
            Ok((
                provider,
                endpoint,
                keys,
                headers,
                llm.price_book_with(connection)?,
            ))
        })
        .await
}

/// Fetches the provider's model list and imports the discovered models as new `live` rows
/// (chat and embedding models enabled by default, others disabled).
///
/// # Errors
/// [`AppError::NotFound`] for an unknown provider or a provider that needs a key it does not
/// have, [`AppError::Unsupported`] when the provider has no list endpoint, [`AppError::Network`]
/// for an upstream failure or an unrecognised answer.
pub async fn llm_provider_discover_models(
    state: &AppState,
    provider_id: &str,
    key_id: Option<&str>,
    cancel_token: Option<String>,
) -> Result<usize, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    discover_models_entry(state, provider_id, key_id, false, guard.token()).await
}

/// Discovers and seeds models when the provider still has zero models at write time, or
/// applies a read-only refresh if models were added while the fetch was in flight.
pub(crate) async fn llm_provider_discover_models_if_empty(
    state: &AppState,
    provider_id: &str,
    key_id: Option<&str>,
    cancel: Option<&CancelToken>,
) -> Result<usize, AppError> {
    let owned_cancel = CancelToken::new();
    let token = cancel.unwrap_or(&owned_cancel);
    discover_models_entry(state, provider_id, key_id, true, token).await
}

async fn discover_models_entry(
    state: &AppState,
    provider_id: &str,
    key_id: Option<&str>,
    only_when_empty: bool,
    cancel: &CancelToken,
) -> Result<usize, AppError> {
    let id = provider_id.to_owned();
    let (base_url, proxy_url) = state
        .db_blocking(move |connection| -> Result<_, AppError> {
            let raw =
                store::get_provider(connection, &id)?.ok_or_else(|| provider_not_found(&id))?;
            let provider = store::resolve_provider_for_runtime(connection, &raw)?;
            Ok((provider.base_url, provider.proxy_url))
        })
        .await?;
    if cancel.is_cancelled() {
        return Err(AppError::cancelled());
    }
    let http = safe_http_for(state, &base_url, &proxy_url)?;
    discover_models_with_token(state, &http, provider_id, key_id, only_when_empty, cancel).await
}

/// [`llm_provider_discover_models`] over an explicit transport (tests script it).
#[cfg(test)]
pub(crate) async fn llm_provider_discover_models_in(
    state: &AppState,
    http: &dyn SafeHttp,
    provider_id: &str,
    key_id: Option<&str>,
    cancel_token: Option<String>,
) -> Result<usize, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    discover_models_with_token(state, http, provider_id, key_id, false, guard.token()).await
}

async fn discover_models_with_token(
    state: &AppState,
    http: &dyn SafeHttp,
    provider_id: &str,
    key_id: Option<&str>,
    only_when_empty: bool,
    cancel: &CancelToken,
) -> Result<usize, AppError> {
    let (provider, endpoint, keys, extra_headers, book) =
        load_list_inputs(state, provider_id, key_id).await?;
    let mut quirks = provider.quirks.clone();
    quirks.extra_headers = extra_headers;
    let context = ListContext {
        http,
        provider: &provider,
        base: models_url(&provider.base_url, &endpoint),
        quirks,
        index: book.catalog_index(),
    };
    let mut fresh: Vec<(Option<String>, KeyList)> = Vec::new();
    let mut failures: Vec<KeyListFailure> = Vec::new();
    let mut first_error: Option<AppError> = None;
    for (key, secret) in &keys {
        let result = read_key_list(&context, key.as_ref(), secret, cancel).await;
        if let Some(key) = key {
            note_listing(state, &key.id, result.as_ref().err());
        }
        match result {
            Ok(list) => fresh.push((key.as_ref().map(|key| key.id.clone()), list)),
            Err(error) if error.is_cancelled() => {
                if keys.iter().any(|(k, _)| k.is_some()) {
                    state.llm.emit(LlmEvent::KeysChanged {
                        provider_id: provider_id.to_owned(),
                    });
                }
                return Err(error);
            }
            Err(error) => {
                if let Some(key) = key {
                    failures.push(KeyListFailure {
                        key_id: key.id.clone(),
                        message: error.to_string(),
                    });
                }
                first_error.get_or_insert(error);
            }
        }
    }
    if fresh.is_empty() {
        if keys.iter().any(|(k, _)| k.is_some()) {
            state.llm.emit(LlmEvent::KeysChanged {
                provider_id: provider_id.to_owned(),
            });
        }
        return Err(first_error.unwrap_or_else(|| AppError::network("no key could read the list")));
    }
    // A failed key that was never read leaves the union incomplete: keep every stored row listed.
    let keep_stored = keys.iter().any(|(key, _)| {
        key.as_ref().is_some_and(|key| {
            key.models_listed_at_ms.is_none() && failures.iter().any(|f| f.key_id == key.id)
        })
    });
    let complete = fresh.iter().all(|(_, list)| list.complete);
    let id = provider_id.to_owned();
    let (created, price_saved) = state
        .db_blocking(move |connection| {
            write(connection, |tx| -> Result<_, AppError> {
                let now = time::now_ms();
                let mut seeded: Vec<(ListedModel, bool)> = Vec::new();
                let mut listed: Vec<ListedModel> = Vec::new();
                let mut declared_prices: Vec<ModelPricing> = Vec::new();
                let mut seen: HashSet<String> = HashSet::new();
                let mut priced: HashSet<String> = HashSet::new();
                let mut refreshed: HashSet<String> = HashSet::new();
                let mut confirmed: BTreeSet<String> = BTreeSet::new();
                for (key_id, list) in fresh {
                    confirmed.extend(list.listed.iter().map(|model| model.id.clone()));
                    if let Some(key_id) = key_id {
                        store::replace_key_models(
                            tx,
                            &key_id,
                            &list.declared,
                            list.preferred,
                            now,
                        )?;
                        refreshed.insert(key_id);
                    }
                    for (model, default_enabled) in list.seeded {
                        if seen.insert(model.id.clone()) {
                            seeded.push((model, default_enabled));
                        }
                    }
                    for declared in list.declared_prices {
                        if priced.insert(declared.model_id.clone()) {
                            declared_prices.push(declared);
                        }
                    }
                    listed.extend(list.listed);
                }
                let should_seed = !only_when_empty || store::list_models(tx, Some(&id))?.is_empty();
                if !should_seed {
                    for row in store::list_key_models(tx, Some(&id))? {
                        if !refreshed.contains(&row.key_id) {
                            listed.push(ListedModel {
                                id: row.model_id,
                                ..ListedModel::default()
                            });
                        }
                    }
                    if keep_stored {
                        for model in store::list_models(tx, Some(&id))? {
                            listed.push(ListedModel {
                                id: model.model_id,
                                ..ListedModel::default()
                            });
                        }
                    }
                    let mut drift = store::apply_model_listing(tx, &id, &listed, complete, now)?;
                    if !failures.is_empty() {
                        drift.key_failures = failures;
                        store::set_model_drift(tx, &id, &drift)?;
                    }
                    store::confirm_listed(tx, &id, &confirmed, now)?;
                    return Ok((0, false));
                }
                let created = store::insert_models_from_sniff(tx, &id, &seeded, now)?;
                let existing_priced: HashSet<String> = store::list_pricing(tx, None)?
                    .into_iter()
                    .filter(|row| row.provider_id == id)
                    .map(|row| row.model_id)
                    .collect();
                let mut price_saved = false;
                for declared in declared_prices
                    .into_iter()
                    .filter(|d| !existing_priced.contains(&d.model_id))
                {
                    store::save_pricing(
                        tx,
                        ModelPricing {
                            provider_id: id.clone(),
                            ..declared
                        },
                        now,
                    )?;
                    price_saved = true;
                }
                for row in store::list_key_models(tx, Some(&id))? {
                    if !refreshed.contains(&row.key_id) {
                        listed.push(ListedModel {
                            id: row.model_id,
                            ..ListedModel::default()
                        });
                    }
                }
                if keep_stored {
                    for model in store::list_models(tx, Some(&id))? {
                        listed.push(ListedModel {
                            id: model.model_id,
                            ..ListedModel::default()
                        });
                    }
                }
                let drift = store::apply_model_listing(tx, &id, &listed, complete, now)?;
                store::confirm_listed(tx, &id, &confirmed, now)?;
                if drift.added.is_empty() && drift.removed.is_empty() {
                    store::clear_model_drift(tx, &id)?;
                }
                Ok((created, price_saved))
            })
        })
        .await?;
    state.llm.touch();
    if price_saved {
        state.llm.emit(LlmEvent::CatalogChanged);
    }
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::ModelsChanged {
        provider_id: provider_id.to_owned(),
    });
    state.llm.emit(LlmEvent::KeysChanged {
        provider_id: provider_id.to_owned(),
    });
    state.llm.emit(LlmEvent::ProvidersChanged);
    Ok(created)
}

/// [`llm_models_refresh`] over an explicit transport (tests script it).
#[cfg(test)]
pub(crate) async fn llm_models_refresh_in(
    state: &AppState,
    http: &dyn SafeHttp,
    provider_id: &str,
    key_id: Option<&str>,
    cancel_token: Option<String>,
) -> Result<ModelDrift, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    refresh_models_with_token(state, http, provider_id, key_id, guard.token()).await
}

async fn refresh_models_with_token(
    state: &AppState,
    http: &dyn SafeHttp,
    provider_id: &str,
    key_id: Option<&str>,
    cancel: &CancelToken,
) -> Result<ModelDrift, AppError> {
    let (provider, endpoint, keys, extra_headers, book) =
        load_list_inputs(state, provider_id, key_id).await?;
    let mut quirks = provider.quirks.clone();
    quirks.extra_headers = extra_headers;
    let context = ListContext {
        http,
        provider: &provider,
        base: models_url(&provider.base_url, &endpoint),
        quirks,
        index: book.catalog_index(),
    };
    let mut fresh: Vec<(Option<String>, KeyList)> = Vec::new();
    let mut failures: Vec<KeyListFailure> = Vec::new();
    let mut first_error: Option<AppError> = None;
    for (key, secret) in &keys {
        let result = read_key_list(&context, key.as_ref(), secret, cancel).await;
        if let Some(key) = key {
            note_listing(state, &key.id, result.as_ref().err());
        }
        match result {
            Ok(list) => fresh.push((key.as_ref().map(|key| key.id.clone()), list)),
            Err(error) if error.is_cancelled() => {
                if keys.iter().any(|(k, _)| k.is_some()) {
                    state.llm.emit(LlmEvent::KeysChanged {
                        provider_id: provider_id.to_owned(),
                    });
                }
                return Err(error);
            }
            Err(error) => {
                if let Some(key) = key {
                    failures.push(KeyListFailure {
                        key_id: key.id.clone(),
                        message: error.to_string(),
                    });
                }
                first_error.get_or_insert(error);
            }
        }
    }
    if fresh.is_empty() {
        if keys.iter().any(|(k, _)| k.is_some()) {
            state.llm.emit(LlmEvent::KeysChanged {
                provider_id: provider_id.to_owned(),
            });
        }
        return Err(first_error.unwrap_or_else(|| AppError::network("no key could read the list")));
    }
    // A failed key that was never read leaves the union incomplete: keep every stored row listed.
    let keep_stored = keys.iter().any(|(key, _)| {
        key.as_ref().is_some_and(|key| {
            key.models_listed_at_ms.is_none() && failures.iter().any(|f| f.key_id == key.id)
        })
    });
    let complete = fresh.iter().all(|(_, list)| list.complete);
    let id = provider_id.to_owned();
    let mut drift = state
        .db_blocking(move |connection| {
            write(connection, |tx| -> Result<_, AppError> {
                let now = time::now_ms();
                let mut listed: Vec<ListedModel> = Vec::new();
                let mut refreshed: HashSet<String> = HashSet::new();
                let mut confirmed: BTreeSet<String> = BTreeSet::new();
                for (key_id, list) in fresh {
                    confirmed.extend(list.listed.iter().map(|model| model.id.clone()));
                    if let Some(key_id) = key_id {
                        store::replace_key_models(
                            tx,
                            &key_id,
                            &list.declared,
                            list.preferred,
                            now,
                        )?;
                        refreshed.insert(key_id);
                    }
                    listed.extend(list.listed);
                }
                // The other keys' stored lists (not asked, or failed this time) still count.
                for row in store::list_key_models(tx, Some(&id))? {
                    if !refreshed.contains(&row.key_id) {
                        listed.push(ListedModel {
                            id: row.model_id,
                            ..ListedModel::default()
                        });
                    }
                }
                if keep_stored {
                    for model in store::list_models(tx, Some(&id))? {
                        listed.push(ListedModel {
                            id: model.model_id,
                            ..ListedModel::default()
                        });
                    }
                }
                let drift = store::apply_model_listing(tx, &id, &listed, complete, now)?;
                store::confirm_listed(tx, &id, &confirmed, now)?;
                Ok(drift)
            })
        })
        .await?;
    drift.key_failures = failures;
    // The listing rewrites capability bits and limits the routing snapshot reads.
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::ModelsChanged {
        provider_id: provider_id.to_owned(),
    });
    state.llm.emit(LlmEvent::KeysChanged {
        provider_id: provider_id.to_owned(),
    });
    state.llm.emit(LlmEvent::ProvidersChanged);
    Ok(drift)
}

/// "Mark as seen": clears the stored drift and the "New" chips; the "Not in provider"
/// flags stay.
///
/// # Errors
/// [`AppError::NotFound`] when the provider does not exist.
pub fn llm_models_drift_ack(state: &AppState, provider_id: &str) -> Result<(), AppError> {
    {
        let connection = &*state.db().conn()?;
        if store::get_provider(connection, provider_id)?.is_none() {
            return Err(provider_not_found(provider_id));
        }
        write(connection, |tx| {
            store::ack_model_drift(tx, provider_id, time::now_ms())
        })?
    };
    state.llm.emit(LlmEvent::ModelsChanged {
        provider_id: provider_id.to_owned(),
    });
    state.llm.emit(LlmEvent::ProvidersChanged);
    Ok(())
}

/// Switches models on or off in bulk (or one row), logging the previous values for Undo (the newest
/// 5 operations). A model without a row or that already has the value is
/// skipped.
///
/// # Errors
/// [`AppError::NotFound`] when the provider does not exist.
pub fn llm_models_set_enabled(
    state: &AppState,
    provider_id: &str,
    changes: &[(String, bool)],
) -> Result<BulkEnableReport, AppError> {
    let report = {
        let connection = &*state.db().conn()?;
        if store::get_provider(connection, provider_id)?.is_none() {
            return Err(provider_not_found(provider_id));
        }
        write(connection, |tx| {
            store::set_models_enabled_bulk(tx, provider_id, changes, time::now_ms())
        })?
    };
    if !report.previous.is_empty() {
        state.llm.touch();
        state.sync.notify_changed();
        state.llm.emit(LlmEvent::ModelsChanged {
            provider_id: provider_id.to_owned(),
        });
    }
    Ok(report)
}

/// Undoes a bulk switch or an applied probe run: every model whose flag still has the value the
/// operation wrote gets its previous value back; a model edited since is left alone.
///
/// # Errors
/// [`AppError::NotFound`] when the operation is unknown, already undone or older than the newest 5.
pub fn llm_models_undo(state: &AppState, op_id: &str) -> Result<UndoReport, AppError> {
    let (provider_id, report) = {
        let connection = &*state.db().conn()?;
        let provider_id = store::get_probe_apply(connection, op_id)?
            .map(|record| record.provider_id)
            .ok_or_else(|| AppError::not_found(format!("operation {op_id} not found")))?;
        (
            provider_id,
            write(connection, |tx| store::undo_bulk(tx, op_id))?,
        )
    };
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::ModelsChanged { provider_id });
    Ok(report)
}

#[cfg(test)]
mod tests {
    use spanbay_llm::llm::safe_http::scripted::{Reply, ScriptedHttp};

    use super::*;
    use crate::test_support::{deepseek, open};

    async fn refresh_with(reply: Reply) -> AppError {
        let state = open();
        let (provider, _) = deepseek(&state);
        let http = ScriptedHttp::new().route(SafeMethod::Get, "/v1/models", vec![reply]);
        llm_models_refresh_in(&state, &http, &provider.id, None, None)
            .await
            .expect_err("the list fails")
    }

    #[tokio::test]
    async fn a_failed_model_list_carries_the_code_the_ui_branches_on() {
        let html = "<!doctype html><title>Sign in</title>";
        let cases = [
            (
                Reply::json(401, &serde_json::json!({})),
                Some(ErrorCode::ModelListUnauthorized),
            ),
            (
                Reply::json(404, &serde_json::json!({})),
                Some(ErrorCode::ModelListNotFound),
            ),
            (
                Reply::text(200, "text/html", html),
                Some(ErrorCode::ModelListHtml),
            ),
            (
                Reply::Error(SafeTransportError::Timeout),
                Some(ErrorCode::ModelListTimeout),
            ),
            (
                Reply::Error(SafeTransportError::Dns),
                Some(ErrorCode::ModelListTransport),
            ),
            (Reply::json(502, &serde_json::json!({})), None),
        ];
        for (reply, code) in cases {
            let label = format!("{reply:?}");
            assert_eq!(refresh_with(reply).await.code(), code, "{label}");
        }
    }

    #[tokio::test]
    async fn an_unknown_provider_is_coded_provider_not_found() {
        let state = open();
        let error = llm_models_refresh_in(&state, &ScriptedHttp::new(), "gone", None, None)
            .await
            .expect_err("no provider");
        assert_eq!(error.code(), Some(ErrorCode::ProviderNotFound));
        assert!(matches!(error, AppError::NotFound { .. }));
    }

    #[tokio::test]
    async fn preset_creation_starts_empty_and_discovers_models_when_supported() {
        use crate::{ProviderFromPresetInput, llm_model_list, llm_provider_create_from_preset};
        use spanbay_llm::llm::records::ModelSource;

        let state = open();

        // 1. Preset with models_endpoint + key: starts with 0 models, then discovers from /models.
        let openai = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "openai".into(),
                secret: Some("sk-openai-test-key".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            llm_model_list(&state, Some(&openai.id)).unwrap().is_empty(),
            "preset creation never seeds static models"
        );
        let http = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/v1/models",
            vec![Reply::json(
                200,
                &serde_json::json!({
                    "object": "list",
                    "data": [
                        {"id": "gpt-4o", "object": "model"},
                        {"id": "dall-e-3", "object": "model"}
                    ]
                }),
            )],
        );
        let created = llm_provider_discover_models_in(&state, &http, &openai.id, None, None)
            .await
            .unwrap();
        assert_eq!(created, 2);
        let models = llm_model_list(&state, Some(&openai.id)).unwrap();
        assert_eq!(models.len(), 2);
        assert!(models.iter().all(|m| m.source == ModelSource::Live));
        assert!(
            models
                .iter()
                .find(|m| m.model_id == "gpt-4o")
                .unwrap()
                .enabled
        );
        assert!(
            !models
                .iter()
                .find(|m| m.model_id == "dall-e-3")
                .unwrap()
                .enabled
        );

        // 2. Preset with models_endpoint but no key: starts empty, discovery returns NotFound.
        let deepseek_no_key = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "deepseek".into(),
                secret: None,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            llm_model_list(&state, Some(&deepseek_no_key.id))
                .unwrap()
                .is_empty()
        );
        let no_key_err = llm_provider_discover_models_in(
            &state,
            &ScriptedHttp::new(),
            &deepseek_no_key.id,
            None,
            None,
        )
        .await
        .expect_err("requires key");
        assert!(matches!(no_key_err, AppError::NotFound { .. }));

        // 3. Preset with models_endpoint: None (zhipu): starts empty, discovery returns Unsupported.
        let zhipu = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "zhipu".into(),
                secret: Some("sk-zhipu-key".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(llm_model_list(&state, Some(&zhipu.id)).unwrap().is_empty());
        let unsup =
            llm_provider_discover_models_in(&state, &ScriptedHttp::new(), &zhipu.id, None, None)
                .await
                .expect_err("no models_endpoint");
        assert!(matches!(unsup, AppError::Unsupported { .. }));
    }

    #[tokio::test]
    async fn discover_models_saves_declared_prices_respects_cancel_and_preserves_multi_key_models()
    {
        use crate::{ProviderFromPresetInput, llm_model_list, llm_provider_create_from_preset};
        use spanbay_llm::llm::probe::listing::Presence;

        let state = open();
        let provider = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "openrouter".into(),
                secret: Some("sk-or-key-1".into()),
                ..Default::default()
            },
        )
        .unwrap();

        // 1. Discovers models with declared prices, saves custom pricing, and clears drift.
        let http = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/api/v1/models",
            vec![Reply::json(
                200,
                &serde_json::json!({
                    "data": [{
                        "id": "openai/gpt-4o",
                        "pricing": {"prompt": "0.0000025", "completion": "0.00001"}
                    }]
                }),
            )],
        );
        let created = llm_provider_discover_models_in(&state, &http, &provider.id, None, None)
            .await
            .unwrap();
        assert_eq!(created, 1);
        {
            let conn = state.db().conn().unwrap();
            let pricing = store::list_pricing(&conn, None).unwrap();
            assert_eq!(pricing.len(), 1);
            assert_eq!(pricing[0].provider_id, provider.id);
            assert_eq!(pricing[0].model_id, "openai/gpt-4o");
            assert_eq!(pricing[0].mode, PricingMode::Custom);
            assert_eq!(
                (pricing[0].input_per_mtok, pricing[0].output_per_mtok),
                (Some(2.5), Some(10.0))
            );
            assert!(
                store::get_provider(&conn, &provider.id)
                    .unwrap()
                    .unwrap()
                    .model_drift
                    .is_none()
            );
        }

        // 2. Second key added; when one key fails and the other succeeds during discovery,
        // existing live models from the other key stay Listed rather than NotInProvider.
        let key2 = state
            .db()
            .write(|tx| {
                store::save_key(
                    tx,
                    &ProviderKey {
                        id: "k2".into(),
                        provider_id: provider.id.clone(),
                        name: "Key 2".into(),
                        enabled: true,
                        ..ProviderKey::default()
                    },
                    Some("sk-or-key-2"),
                    1,
                )
            })
            .unwrap();
        let http_partial = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/api/v1/models",
            vec![
                Reply::json(500, &serde_json::json!({"error": "upstream down"})),
                Reply::json(
                    200,
                    &serde_json::json!({
                        "data": [{"id": "anthropic/claude-sonnet-4"}]
                    }),
                ),
            ],
        );
        let added =
            llm_provider_discover_models_in(&state, &http_partial, &provider.id, None, None)
                .await
                .unwrap();
        assert_eq!(added, 1);
        let models = llm_model_list(&state, Some(&provider.id)).unwrap();
        assert_eq!(models.len(), 2);
        assert!(models.iter().all(|m| m.presence == Presence::Listed));

        // 3. Duplicate cancel token is rejected, and cancelled transport returns AppError::Cancelled.
        let held = state.cancellations.register(Some("disc-tok")).unwrap();
        let dup = llm_provider_discover_models_in(
            &state,
            &ScriptedHttp::new(),
            &provider.id,
            None,
            Some("disc-tok".into()),
        )
        .await
        .expect_err("duplicate cancel token must fail");
        assert!(matches!(dup, AppError::Conflict { .. }));
        drop(held);

        let http_cancelled = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/api/v1/models",
            vec![Reply::Error(SafeTransportError::Cancelled)],
        );
        let cancelled = llm_provider_discover_models_in(
            &state,
            &http_cancelled,
            &provider.id,
            Some(&key2.id),
            Some("disc-tok".into()),
        )
        .await
        .expect_err("cancelled request must fail");
        assert!(cancelled.is_cancelled());
    }

    #[tokio::test]
    async fn discover_preserves_existing_custom_pricing_and_deleted_model_reappears_in_drift_and_drift_apply_sets_catalog_caps_without_listed_limits()
     {
        use crate::{
            ProviderFromPresetInput, llm_model_catalog_user_save, llm_model_delete, llm_model_list,
            llm_model_pricing_save, llm_models_drift_apply, llm_provider_create_from_preset,
        };
        use spanbay_llm::llm::capabilities::{Capability, CapabilitySource};
        use spanbay_model::model_catalog::{CatalogKind, UserModelInput};

        let state = open();
        let provider = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "openrouter".into(),
                secret: Some("sk-or-key-1".into()),
                ..Default::default()
            },
        )
        .unwrap();

        // Pre-configure custom pricing for `openai/gpt-4o` before discovery.
        llm_model_pricing_save(
            &state,
            ModelPricing {
                mode: PricingMode::Custom,
                input_per_mtok: Some(99.0),
                output_per_mtok: Some(199.0),
                ..ModelPricing::dynamic(&provider.id, "openai/gpt-4o")
            },
        )
        .unwrap();

        let list_reply = || {
            Reply::json(
                200,
                &serde_json::json!({
                    "data": [
                        {
                            "id": "openai/gpt-4o",
                            "pricing": {"prompt": "0.0000025", "completion": "0.00001"}
                        },
                        {
                            "id": "openai/gpt-4o-mini",
                            "context_length": 128000,
                            "top_provider": {"max_completion_tokens": 16384}
                        }
                    ]
                }),
            )
        };
        let http = ScriptedHttp::new().route(SafeMethod::Get, "/api/v1/models", vec![list_reply()]);
        let created = llm_provider_discover_models_in(&state, &http, &provider.id, None, None)
            .await
            .unwrap();
        assert_eq!(created, 2);

        // Existing user-configured custom price row must not be overwritten by declared prices.
        {
            let conn = state.db().conn().unwrap();
            let pricing = store::list_pricing(&conn, None).unwrap();
            assert_eq!(pricing.len(), 1);
            assert_eq!(
                (pricing[0].input_per_mtok, pricing[0].output_per_mtok),
                (Some(99.0), Some(199.0))
            );
        }

        // Mark drift as seen so `llm_key_models.acked_at_ms` is populated, then delete a
        // discovered model and refresh: `delete_model` must clear `acked_at_ms` so the model
        // re-surfaces in `drift.added`.
        llm_models_drift_ack(&state, &provider.id).unwrap();
        llm_model_delete(&state, &provider.id, "openai/gpt-4o-mini").unwrap();
        let http_refresh =
            ScriptedHttp::new().route(SafeMethod::Get, "/api/v1/models", vec![list_reply()]);
        let drift = llm_models_refresh_in(&state, &http_refresh, &provider.id, None, None)
            .await
            .unwrap();
        assert_eq!(drift.added, vec!["openai/gpt-4o-mini".to_owned()]);

        // Populate catalog entry with context/max_output and capabilities; `llm_models_drift_apply`
        // must apply catalog capabilities while leaving `listed_context` and `listed_max_output` None.
        llm_model_catalog_user_save(
            &state,
            UserModelInput {
                family: "openai".into(),
                model_id: "gpt-4o-mini".into(),
                name: "GPT-4o mini".into(),
                kind: CatalogKind::Chat,
                context_tokens: Some(128_000),
                max_output_tokens: Some(16_384),
                reasoning: false,
                vision: true,
                tools: true,
                input_per_mtok: Some(0.15),
                output_per_mtok: Some(0.6),
                cache_read_per_mtok: None,
                cache_write_per_mtok: None,
                reasoning_per_mtok: None,
                currency: "usd".into(),
            },
        )
        .unwrap();

        let applied = llm_models_drift_apply(&state, &provider.id, None).unwrap();
        assert_eq!(applied.added, vec!["openai/gpt-4o-mini".to_owned()]);
        let models = llm_model_list(&state, Some(&provider.id)).unwrap();
        let mini = models
            .iter()
            .find(|m| m.model_id == "openai/gpt-4o-mini")
            .expect("re-added model");
        assert_eq!(mini.listed_context, None);
        assert_eq!(mini.listed_max_output, None);
        assert_eq!(
            mini.capabilities.get(Capability::Vision).source,
            CapabilitySource::Catalog
        );
        assert!(mini.capabilities.get(Capability::Vision).supported);
        assert_eq!(
            mini.capabilities.get(Capability::Tools).source,
            CapabilitySource::Catalog
        );
        assert!(mini.capabilities.get(Capability::Tools).supported);
    }

    #[tokio::test]
    async fn discover_models_preserves_removed_drift_and_if_empty_skips_seed_when_non_empty() {
        use crate::{
            ProviderFromPresetInput, llm_model_list, llm_model_save,
            llm_provider_create_from_preset,
        };
        use spanbay_llm::llm::records::ProviderModel;

        let state = open();
        let provider = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "openai".into(),
                secret: Some("sk-openai-key".into()),
                ..Default::default()
            },
        )
        .unwrap();

        // 1. Seed two live models, then run discover again when upstream drops `gpt-4o-mini`:
        //    `drift.removed` must be preserved (not wiped by `clear_model_drift`).
        let http_two = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/v1/models",
            vec![Reply::json(
                200,
                &serde_json::json!({
                    "object": "list",
                    "data": [
                        {"id": "gpt-4o", "object": "model"},
                        {"id": "gpt-4o-mini", "object": "model"}
                    ]
                }),
            )],
        );
        assert_eq!(
            llm_provider_discover_models_in(&state, &http_two, &provider.id, None, None)
                .await
                .unwrap(),
            2
        );

        let http_one = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/v1/models",
            vec![Reply::json(
                200,
                &serde_json::json!({
                    "object": "list",
                    "data": [
                        {"id": "gpt-4o", "object": "model"}
                    ]
                }),
            )],
        );
        assert_eq!(
            llm_provider_discover_models_in(&state, &http_one, &provider.id, None, None)
                .await
                .unwrap(),
            0
        );
        {
            let conn = state.db().conn().unwrap();
            let stored = store::get_provider(&conn, &provider.id).unwrap().unwrap();
            let drift = stored
                .model_drift
                .expect("removed drift must not be cleared");
            assert_eq!(drift.removed, vec!["gpt-4o-mini".to_owned()]);
        }

        // 2. When `only_when_empty` is true on a provider that already has a model,
        //    upstream models are recorded in drift.added instead of bulk-inserted.
        let manual_prov = llm_provider_create_from_preset(
            &state,
            ProviderFromPresetInput {
                preset_id: "openai".into(),
                name: Some("OpenAI Manual".into()),
                secret: Some("sk-oa-key-2".into()),
                ..Default::default()
            },
        )
        .unwrap();
        llm_model_save(
            &state,
            ProviderModel {
                provider_id: manual_prov.id.clone(),
                model_id: "deepseek-chat".into(),
                ..ProviderModel::default()
            },
        )
        .unwrap();
        let http_ds = ScriptedHttp::new().route(
            SafeMethod::Get,
            "/v1/models",
            vec![Reply::json(
                200,
                &serde_json::json!({
                    "object": "list",
                    "data": [
                        {"id": "deepseek-chat", "object": "model"},
                        {"id": "deepseek-reasoner", "object": "model"}
                    ]
                }),
            )],
        );
        let cancel = CancelToken::new();
        let seeded =
            discover_models_with_token(&state, &http_ds, &manual_prov.id, None, true, &cancel)
                .await
                .unwrap();
        assert_eq!(seeded, 0);
        let models = llm_model_list(&state, Some(&manual_prov.id)).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model_id, "deepseek-chat");
        {
            let conn = state.db().conn().unwrap();
            let stored = store::get_provider(&conn, &manual_prov.id)
                .unwrap()
                .unwrap();
            let drift = stored.model_drift.expect("drift recorded instead of seed");
            assert_eq!(drift.added, vec!["deepseek-reasoner".to_owned()]);
        }
    }
}
