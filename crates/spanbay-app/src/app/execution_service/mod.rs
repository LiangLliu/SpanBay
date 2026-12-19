//! Request execution, draft execution, script orchestration, collection runs and
//! request-body file resolution.
//!
//! Turn a saved or draft request into an executed
//! [`ExecutionResult`] through one pipeline shared by Send, the collection runner, tools and
//! flows, persisting script variable changes (and, for [`Persistence::Record`], history) exactly
//! once per attempt. No UI or dialog code lives here.

mod context;
mod pipeline;
mod runner;
mod scripts;

use std::{fs, path::PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};

use spanbay_app_state::AppState;
use spanbay_base::error::{AppError, ErrorCode};
use spanbay_base::proxy_url;
use spanbay_executor::executor::ExecutionResult;
use spanbay_model::models::bounded_body_preview;
use spanbay_model::prod_guard::guard_request;
use spanbay_model::variables::resolve_template_lenient;
use spanbay_model::{
    HistoryOrigin, Request, RequestBodyFileValidationResult, RequestId, VariableResolutionError,
    WorkspaceId, effective_auth, resolve_template,
};
use spanbay_store::workspace;

#[cfg(any(test, feature = "test-support"))]
use super::ExecuteRequestInput;
use super::secret_hosts::{carried_secret_with_auth, declared_hosts, host_listed, host_of_url};
use super::{ExecuteDraftRequestInput, request_from_input};

pub use context::{ExecutionContext, ExecutionMeta, SentCredentials, execution_context_for};
pub(crate) use context::{
    blocking, execution_context, execution_scopes_context, execution_scopes_context_for,
    with_transport,
};
pub use pipeline::response_cookie_entries;
#[cfg(test)]
pub(crate) use pipeline::store_response_cookies;
pub use pipeline::{Persistence, execute_request_pipeline, execute_request_pipeline_traced};
pub(crate) use pipeline::{run_pipeline, save_execution_history_if_workspace_exists};
pub use runner::run_collection;
pub(crate) use scripts::{ScriptDiagnostics, script_sources};
#[cfg(test)]
pub(crate) use scripts::{apply_script_variables, persist_script_state, script_input};

/// Whether sending `request` in `context` runs any pre-request script (collection, folders or
/// its own), which may send requests of its own (`pm.sendRequest`).
#[must_use]
pub fn runs_pre_request_scripts(context: &ExecutionContext, request: &Request) -> bool {
    !script_sources(
        context,
        request,
        spanbay_executor::scripts::ScriptPhase::PreRequest,
    )
    .is_empty()
}

/// Executes a saved request and records history; `cancel_token` lets `execution_cancel`
/// abort it. Before the response headers that returns [`AppError::Cancelled`] without a history
/// row; after them the partial response is returned and recorded (Stop on a stream).
#[cfg(any(test, feature = "test-support"))]
pub async fn request_execute(
    state: &AppState,
    input: ExecuteRequestInput,
    cancel_token: Option<String>,
) -> Result<ExecutionResult, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    let workspace_id = WorkspaceId::new(&input.workspace_id)?;
    let request_id = RequestId::new(&input.request_id)?;

    let environment_id = input.environment_id;
    let (request, context) = blocking(state, move |state| {
        let store = state.db().conn()?;
        let request =
            workspace::get_request(&store, &workspace_id, &request_id)?.ok_or_else(|| {
                AppError::not_found(format!("request {} not found", request_id.as_str()))
            })?;
        let context = execution_context(&store, &request, environment_id.as_deref())?;

        Ok((request, context))
    })
    .await?;
    let clears_marker = confirm_agent_request(state, &request, &context, input.confirmed).await?;
    guard_request(
        context.environment.as_ref(),
        request.method,
        input.confirmed,
    )?;

    let workspace_id = request.workspace_id.as_str().to_owned();
    let request_id = request.id.as_str().to_owned();
    let mut result = execute_request_pipeline(
        state,
        request,
        context,
        ExecutionMeta::confirmed(input.confirmed).interactive(),
        Some(guard.token()),
        Persistence::Record(HistoryOrigin::request()),
    )
    .await?;
    if clears_marker {
        clear_agent_marker(state, workspace_id, request_id).await;
    }
    externalize_body(state, &mut result);
    Ok(result)
}

/// Executes an unsaved draft request; cancellation behaves like `request_execute`.
///
/// The UI sends through here, so a draft clears the agent marker of the stored request with the
/// same id, but only when the stored request targets the host the draft went to: a draft edited
/// to another host leaves the agent's target unreviewed.
pub async fn request_execute_draft(
    state: &AppState,
    input: ExecuteDraftRequestInput,
    cancel_token: Option<String>,
) -> Result<ExecutionResult, AppError> {
    execute_draft(state, input, cancel_token, None).await
}

/// "Send and save to file": executes a draft like [`request_execute_draft`] and streams the
/// whole response body to `path` as it arrives, with no size cap; the result captures what the
/// cap allows and names the file. `path` comes from the native save dialog the shell opened.
pub async fn request_execute_draft_to_file(
    state: &AppState,
    input: ExecuteDraftRequestInput,
    cancel_token: Option<String>,
    path: PathBuf,
) -> Result<ExecutionResult, AppError> {
    execute_draft(state, input, cancel_token, Some(path)).await
}

async fn execute_draft(
    state: &AppState,
    input: ExecuteDraftRequestInput,
    cancel_token: Option<String>,
    save_body_to: Option<PathBuf>,
) -> Result<ExecutionResult, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    let mut request = request_from_input(input.request)?;
    let persistence = if input.save_to_history == Some(false) {
        Persistence::Unrecorded(HistoryOrigin::request())
    } else {
        Persistence::Record(HistoryOrigin::request())
    };

    let environment_id = input.environment_id;
    let (request, context) = blocking(state, move |state| {
        let store = state.db().conn()?;
        hydrate_draft_proxy(&store, &mut request)?;
        let context = execution_context(&store, &request, environment_id.as_deref())?;
        Ok((request, context))
    })
    .await?;
    let clears_marker = confirm_agent_request(state, &request, &context, input.confirmed).await?;
    guard_request(
        context.environment.as_ref(),
        request.method,
        input.confirmed,
    )?;

    let ids = (
        request.workspace_id.as_str().to_owned(),
        request.id.as_str().to_owned(),
    );
    let meta = ExecutionMeta::confirmed(input.confirmed).interactive();
    let meta = match save_body_to {
        Some(path) => meta.saving_body_to(path),
        None => meta,
    };
    let mut result = execute_request_pipeline(
        state,
        request,
        context,
        meta,
        Some(guard.token()),
        persistence,
    )
    .await?;
    if clears_marker {
        clear_agent_marker(state, ids.0, ids.1).await;
    }
    externalize_body(state, &mut result);
    Ok(result)
}

/// How a request stands against the agent rules when the user (or a run) sends it.
enum AgentReview {
    /// The agent never touched it, or the user has sent it since.
    Untouched,
    /// The agent touched it and its target host is declared without it.
    Declared,
    /// The agent touched it, its target host is not declared, and it carries no credential.
    Undeclared,
    /// The agent touched it and it carries `carried` to the undeclared `host` (`None`: the host
    /// cannot be determined).
    Carries {
        carried: String,
        host: Option<String>,
    },
}

/// The one policy for a request the agent wrote or changed, shared by Send, collection runs and
/// flows: what it carries (with its inherited auth expanded) and whether the host it goes to is
/// declared without it. Blocking: the store.
fn review_agent_request(
    state: &AppState,
    request: &Request,
    context: &ExecutionContext,
    untrusted: &std::collections::HashSet<String>,
) -> Result<AgentReview, AppError> {
    if !untrusted.contains(request.id.as_str()) {
        return Ok(AgentReview::Untouched);
    }
    let declared: Vec<String> = declared_hosts(
        state,
        &request.workspace_id,
        context.environment.as_ref(),
        untrusted,
    )?
    .into_iter()
    .map(|entry| entry.host)
    .collect();
    Ok(review_agent_request_with_declared(
        request, context, untrusted, &declared,
    ))
}

fn review_agent_request_with_declared(
    request: &Request,
    context: &ExecutionContext,
    untrusted: &std::collections::HashSet<String>,
    declared: &[String],
) -> AgentReview {
    if !untrusted.contains(request.id.as_str()) {
        return AgentReview::Untouched;
    }
    if request.is_provider_target() {
        return AgentReview::Declared;
    }
    let scopes = context.scopes();
    let auth = effective_auth(request, context.collection.as_ref(), &context.folders);
    let target = host_of_url(&resolve_template_lenient(&request.url, &scopes));
    let target_declared = target
        .as_deref()
        .is_some_and(|target| host_listed(declared, target));
    let undeclared_token_host = match &auth {
        spanbay_model::AuthConfig::OAuth2 {
            access_token_url, ..
        } if !access_token_url.trim().is_empty() => {
            let token_host = host_of_url(&resolve_template_lenient(access_token_url, &scopes));
            if token_host
                .as_deref()
                .is_some_and(|host| host_listed(declared, host))
            {
                None
            } else {
                Some(token_host)
            }
        }
        _ => None,
    };
    if target_declared && undeclared_token_host.is_none() {
        return AgentReview::Declared;
    }
    let undeclared_host = if !target_declared {
        target
    } else {
        undeclared_token_host.flatten()
    };
    match carried_secret_with_auth(request, &auth, &scopes) {
        Some(carried) => AgentReview::Carries {
            carried,
            host: undeclared_host,
        },
        None => AgentReview::Undeclared,
    }
}

/// A request the agent wrote or changed (not sent from the UI since) that carries a secret
/// or credential to a host its environment does not declare asks once before the UI sends it:
/// [`AppError::ConfirmationRequired`] coded `agent_touched_secret` with the host, or
/// `agent_touched_secret_guarded` when the environment also guards the method, since the one
/// `confirmed` flag then answers the production guard too.
///
/// The result says whether the send clears the agent marker (after which the request's host
/// counts as declared): only when the target host was already declared without it, or when the
/// user confirmed the card that named the host, and in both cases only when the stored request
/// targets the host this send goes to. A send that carries nothing to an undeclared host goes out
/// without a question and leaves the marker, so a request the agent wrote cannot make its host a
/// declared one through a click on Send.
pub(crate) async fn confirm_agent_request(
    state: &AppState,
    request: &Request,
    context: &ExecutionContext,
    confirmed: Option<bool>,
) -> Result<bool, AppError> {
    let (request, context) = (request.clone(), context.clone());
    blocking(state, move |state| {
        let untrusted = workspace::agent_touched_request_ids(
            &*state.db().conn()?,
            request.workspace_id.as_str(),
        )?;
        let clears = || -> Result<bool, AppError> {
            let stored =
                workspace::get_request(&*state.db().conn()?, &request.workspace_id, &request.id)?;
            Ok(stored.is_some_and(|stored| {
                if stored.is_provider_target() && request.is_provider_target() {
                    return true;
                }
                let scopes = context.scopes();
                let resolved_host = |req: &Request| {
                    let resolved = resolve_template_lenient(&req.url, &scopes);
                    let with_path = spanbay_executor::executor::apply_path_variables(
                        &resolved,
                        &req.path_variables,
                        &scopes,
                        req.network_options.encode_url_automatically,
                    )
                    .unwrap_or(resolved);
                    host_of_url(&with_path)
                };
                let stored_host = resolved_host(&stored);
                let current_host = resolved_host(&request);
                if stored_host.is_none() || stored_host != current_host {
                    return false;
                }
                let stored_auth =
                    effective_auth(&stored, context.collection.as_ref(), &context.folders);
                let current_auth =
                    effective_auth(&request, context.collection.as_ref(), &context.folders);
                let token_host_of = |auth: &spanbay_model::AuthConfig| match auth {
                    spanbay_model::AuthConfig::OAuth2 {
                        access_token_url, ..
                    } if !access_token_url.trim().is_empty() => Some(host_of_url(
                        &resolve_template_lenient(access_token_url, &scopes),
                    )),
                    _ => None,
                };
                match (token_host_of(&stored_auth), token_host_of(&current_auth)) {
                    (None, None) => true,
                    (Some(Some(stored_token_host)), Some(Some(current_token_host))) => {
                        stored_token_host == current_token_host
                    }
                    _ => false,
                }
            }))
        };
        match review_agent_request(state, &request, &context, &untrusted)? {
            AgentReview::Untouched | AgentReview::Undeclared => Ok(false),
            AgentReview::Declared => clears(),
            AgentReview::Carries { .. } if confirmed == Some(true) => clears(),
            AgentReview::Carries { carried, host } => {
                let host = host.unwrap_or_else(|| "an undetermined host".to_owned());
                let guarded = context
                    .environment
                    .as_ref()
                    .filter(|environment| environment.requires_confirmation(request.method));
                let (code, also) = match guarded {
                    Some(environment) => (
                        ErrorCode::AgentTouchedSecretGuarded,
                        format!(" {} is guarded too.", environment.name),
                    ),
                    None => (ErrorCode::AgentTouchedSecret, String::new()),
                };
                Err(AppError::confirmation_required(format!(
                    "The agent wrote this request and it has not been sent from SpanBay yet: \
                     {carried} would go to {host}, which this environment does not declare.{also}"
                ))
                .coded(code, host))
            }
        }
    })
    .await
}

/// Most requests a refused run names.
const UNREVIEWED_NAMED: usize = 5;

/// Refuses a collection run or a flow, before anything is sent, when one of `requests` was
/// written or changed by the agent and carries a secret or credential (inherited auth included) to
/// a host `environment_id` does not declare. A run has no per-request card and its one
/// `confirmed` flag answers the production guard, so it cannot confirm such a target: the user
/// reviews each one with a single Send from the Requests module (which shows the host), then
/// runs again.
///
/// # Errors
/// [`AppError::Validation`] naming the requests and hosts.
pub(crate) async fn refuse_unreviewed_agent_requests(
    state: &AppState,
    requests: Vec<Request>,
    environment_id: Option<String>,
) -> Result<(), AppError> {
    let Some(workspace_id) = requests.first().map(|request| request.workspace_id.clone()) else {
        return Ok(());
    };
    blocking(state, move |state| {
        let untrusted =
            workspace::agent_touched_request_ids(&*state.db().conn()?, workspace_id.as_str())?;
        let touched: Vec<Request> = requests
            .into_iter()
            .filter(|request| untrusted.contains(request.id.as_str()))
            .collect();
        if touched.is_empty() {
            return Ok(());
        }
        let (shared, contexts) = {
            let store = state.db().conn()?;
            let first = &touched[0];
            let shared = std::sync::Arc::new(execution_scopes_context(
                &store,
                first,
                environment_id.as_deref(),
            )?);
            let first_placement = (&first.collection_id, &first.folder_id);
            let mut by_placement =
                std::collections::HashMap::<_, std::sync::Arc<ExecutionContext>>::new();
            let mut contexts = Vec::with_capacity(touched.len());
            for request in &touched {
                let placement = (&request.collection_id, &request.folder_id);
                let context = if let Some(cached) = by_placement.get(&placement) {
                    std::sync::Arc::clone(cached)
                } else {
                    let context = if placement == first_placement {
                        std::sync::Arc::clone(&shared)
                    } else {
                        std::sync::Arc::new(context::execution_scopes_context_reusing_workspace(
                            &store, request, &shared,
                        )?)
                    };
                    by_placement.insert(placement, std::sync::Arc::clone(&context));
                    context
                };
                contexts.push(context);
            }
            (shared, contexts)
        };
        let declared: Vec<String> = declared_hosts(
            state,
            &workspace_id,
            shared.environment.as_ref(),
            &untrusted,
        )?
        .into_iter()
        .map(|entry| entry.host)
        .collect();
        let mut refused: Vec<String> = Vec::new();
        for (request, context) in touched.iter().zip(&contexts) {
            if let AgentReview::Carries { carried, host } =
                review_agent_request_with_declared(request, context, &untrusted, &declared)
            {
                refused.push(format!(
                    "\"{}\" ({carried} to {})",
                    request.name,
                    host.as_deref().unwrap_or("an undetermined host")
                ));
            }
        }
        if refused.is_empty() {
            return Ok(());
        }
        let more = refused.len().saturating_sub(UNREVIEWED_NAMED);
        refused.truncate(UNREVIEWED_NAMED);
        Err(AppError::validation(format!(
            "The agent wrote or changed {} that would send a credential to a host this \
             environment does not declare: {}{}. Send each once from the Requests module to review \
             its target, then run again.",
            if refused.len() + more == 1 {
                "a request".to_owned()
            } else {
                format!("{} requests", refused.len() + more)
            },
            refused.join(", "),
            if more > 0 {
                format!(", and {more} more")
            } else {
                String::new()
            }
        )))
    })
    .await
}

/// The same rule for one flow step as it is about to be sent: the request with the step's
/// overrides applied, resolved in the step's own context (the flow variables and what earlier
/// steps extracted), so a target the pre-run review could not see is held to the rule too.
///
/// # Errors
/// [`AppError::Validation`] naming the request and host; [`AppError::Database`] when the store
/// cannot be read.
pub(crate) fn refuse_unreviewed_agent_step(
    state: &AppState,
    request: &Request,
    context: &ExecutionContext,
) -> Result<(), AppError> {
    let untrusted =
        workspace::agent_touched_request_ids(&*state.db().conn()?, request.workspace_id.as_str())?;
    match review_agent_request(state, request, context, &untrusted)? {
        AgentReview::Carries { carried, host } => Err(AppError::validation(format!(
            "The agent wrote or changed \"{}\", which would send {carried} to {}, a host this \
             environment does not declare. Send it once from the Requests module to review its \
             target, then run again.",
            request.name,
            host.as_deref().unwrap_or("an undetermined host")
        ))),
        _ => Ok(()),
    }
}

/// Puts the stored proxy password back into a draft whose proxy URL carries the mask: the editor
/// echoes the masked URL of the saved request (`user:****@host`), and sending it as is would
/// authenticate with the literal mask. The same holds for a history snapshot re-sent as a
/// draft.
pub(crate) fn hydrate_draft_proxy(
    store: &spanbay_store::DbConnection,
    request: &mut Request,
) -> Result<(), AppError> {
    let Some(url) = request.network_options.proxy_url.as_deref() else {
        return Ok(());
    };
    if !proxy_url::split(url).is_masked {
        return Ok(());
    }
    let reference = spanbay_model::credentials::request_secret(request.id.as_str());
    if let Some(password) = spanbay_store::secrets::get(store, &reference)? {
        request.network_options.proxy_url = Some(proxy_url::restore(url, &password));
    }
    Ok(())
}

/// A request the user sent from the UI is no longer "touched by the agent": its host counts as
/// declared again. Storage errors are logged, never fail the send.
pub(crate) async fn clear_agent_marker(state: &AppState, workspace_id: String, request_id: String) {
    let cleared = blocking(state, {
        let request_id = request_id.clone();
        move |state| {
            state
                .db()
                .write(|tx| workspace::clear_request_agent_touched(tx, &workspace_id, &request_id))
                .map_err(AppError::from)
        }
    })
    .await;
    if let Err(error) = cleared {
        spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Warn,
            "execution.agent-marker",
            &format!("failed to clear the agent marker of {request_id}: {error}"),
        );
    }
}

/// Keeps a response body above [`spanbay_model::settings::limits::INLINE_BODY_LIMIT_BYTES`] (1 MiB) out of the
/// in-memory result struct: the full bytes go to the body store and the result keeps a 64 KiB text
/// preview, the total byte size and a `body_handle` for [`spanbay_app_state::bodies::BodyStore::get`]. Smaller
/// bodies stay inline. Scripts, assertions and history have already seen the full body by the time
/// this runs.
pub(crate) fn externalize_body(state: &AppState, result: &mut ExecutionResult) {
    let raw = result.raw_body.take();
    if result.body_size_bytes <= spanbay_model::settings::limits::INLINE_BODY_LIMIT_BYTES {
        return;
    }
    let preview = bounded_body_preview(
        &result.body_text,
        spanbay_model::settings::limits::LARGE_BODY_PREVIEW_BYTES,
    )
    .0;
    let old_text = std::mem::replace(&mut result.body_text, preview);
    let raw = raw.unwrap_or_else(|| match result.body_base64.take() {
        Some(encoded) => BASE64_STANDARD
            .decode(encoded)
            .map_or_else(|_| old_text.into_bytes().into(), Into::into),
        None => old_text.into_bytes().into(),
    });
    result.body_base64 = None;
    let content_type = result
        .headers
        .iter()
        .find(|header| header.key.eq_ignore_ascii_case("content-type"))
        .map(|header| header.value.clone());
    result.body_handle = Some(state.bodies.put_with_content_type(raw, content_type));
}

/// Cancels the operation registered under `cancel_token`; `false` when none is running.
pub fn execution_cancel(state: &AppState, cancel_token: String) -> bool {
    state.cancellations.cancel(&cancel_token)
}

/// Checks whether a literal request-body file path exists and is a readable file.
pub(crate) fn request_body_validate_file_path(
    path: String,
) -> Result<RequestBodyFileValidationResult, AppError> {
    let trimmed_path = path.trim();
    if trimmed_path.is_empty() {
        return Ok(RequestBodyFileValidationResult::empty());
    }

    let file_path = PathBuf::from(trimmed_path);
    let metadata = match fs::metadata(&file_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RequestBodyFileValidationResult::missing());
        }
        Err(error) => {
            return Ok(RequestBodyFileValidationResult::unreadable(
                error.to_string(),
            ));
        }
    };

    if !metadata.is_file() {
        return Ok(RequestBodyFileValidationResult::not_file());
    }
    // The same limit the send applies, so a file shown ready also sends.
    if metadata.len() > spanbay_executor::executor::MAX_REQUEST_BODY_BYTES {
        return Ok(RequestBodyFileValidationResult::too_large(
            spanbay_executor::executor::MAX_REQUEST_BODY_BYTES,
        ));
    }

    match fs::File::open(&file_path) {
        Ok(_) => Ok(RequestBodyFileValidationResult::ready()),
        Err(error) => Ok(RequestBodyFileValidationResult::unreadable(
            error.to_string(),
        )),
    }
}

/// Like [`request_body_validate_file_path`] after resolving `{{variables}}` in `path`.
pub fn request_body_validate_file_path_with_context(
    state: &AppState,
    workspace_id: String,
    request_id: String,
    environment_id: Option<String>,
    path: String,
) -> Result<RequestBodyFileValidationResult, AppError> {
    let workspace_id = WorkspaceId::new(&workspace_id)?;
    let request_id = RequestId::new(&request_id)?;
    let scopes = {
        let store = state.db().conn()?;
        let request =
            workspace::get_request(&store, &workspace_id, &request_id)?.ok_or_else(|| {
                AppError::not_found(format!("request {} not found", request_id.as_str()))
            })?;
        execution_context(&store, &request, environment_id.as_deref())?.scopes()
    };
    let resolved_path = match resolve_template(&path, &scopes) {
        Ok(path) => path,
        Err(VariableResolutionError::UnresolvedVariables { keys }) => {
            return Ok(RequestBodyFileValidationResult::unresolved_variable(
                keys.into_iter()
                    .next()
                    .unwrap_or_else(|| "unknown".to_owned()),
            ));
        }
    };

    request_body_validate_file_path(resolved_path)
}
