//! Store-backed request code-snippet use-case; pure multi-language rendering and credential
//! redaction live in `spanbay_workbench::snippets`.

#[cfg(test)]
mod tests;

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_llm::llm::ai_run::missing_endpoint;
use spanbay_llm::llm::store::get_provider;
use spanbay_model::ai_request::{AiTarget, RequestMode, plain_http_headers};
use spanbay_model::wire::endpoint_url;
use spanbay_model::{AuthConfig, ProtocolKind, Request, effective_auth};
use spanbay_workbench::snippets::{
    PROVIDER_KEY_VARIABLE, SnippetLanguage, SnippetOptions, render_redacted_snippet,
    request_code_snippet,
};

use super::execution_service::{ExecutionContext, execution_scopes_context};

/// [`request_code_snippet`] with the store behind it: resolves inherited auth, scopes and
/// provider-target AI requests before delegating pure rendering to `spanbay_workbench::snippets`.
///
/// # Errors
/// [`AppError::Unsupported`] for WebSocket/gRPC or missing provider endpoint,
/// [`AppError::NotFound`] when a referenced provider is gone, and [`AppError::Validation`] when
/// its endpoint URL cannot be built.
pub fn request_code_snippet_render(
    state: &AppState,
    request: &Request,
    language: SnippetLanguage,
    options: &SnippetOptions,
) -> Result<String, AppError> {
    if let Some(plain) = provider_export(state, request)? {
        return request_code_snippet(&plain, language);
    }
    if matches!(
        request.protocol,
        ProtocolKind::WebSocket | ProtocolKind::Grpc
    ) {
        return request_code_snippet(request, language);
    }
    let context = {
        let store = state.db().conn()?;
        execution_scopes_context(&store, request, options.environment_id.as_deref()).ok()
    };
    let mut resolved = request.clone();
    resolved.auth = match &context {
        Some(context) => effective_auth(request, context.collection.as_ref(), &context.folders),
        None if matches!(request.auth, AuthConfig::Inherit) => AuthConfig::None,
        None => request.auth.clone(),
    };
    let scopes = context.as_ref().map(ExecutionContext::scopes);
    render_redacted_snippet(&resolved, language, options.mode, scopes.as_ref())
}

fn provider_export(state: &AppState, request: &Request) -> Result<Option<Request>, AppError> {
    let Some(ai) = request
        .ai
        .as_ref()
        .filter(|_| request.mode == RequestMode::AiApi)
    else {
        return Ok(None);
    };
    let AiTarget::Provider {
        provider_id, model, ..
    } = &ai.target
    else {
        return Ok(None);
    };
    let provider = {
        let store = state.db().conn()?;
        get_provider(&store, provider_id)?
    }
    .ok_or_else(|| AppError::not_found(format!("provider {provider_id} not found")))?;
    let endpoint = provider
        .endpoints
        .iter()
        .find(|endpoint| endpoint.protocol == ai.protocol)
        .ok_or_else(|| AppError::unsupported(missing_endpoint(&provider.name, ai.protocol)))?;
    let mut plain = request.clone();
    plain.mode = RequestMode::Http;
    plain.ai = None;
    plain.url = endpoint_url(
        &provider.base_url,
        &endpoint.path_prefix,
        endpoint.url_mode,
        ai.protocol,
        Some(model),
        false,
    )?;
    plain.headers = plain_http_headers(&request.headers, ai.protocol, PROVIDER_KEY_VARIABLE);
    plain.auth = AuthConfig::None;
    plain.query_params.clear();
    plain.path_variables.clear();
    Ok(Some(plain))
}
