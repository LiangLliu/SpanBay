//! Per-client gateway tokens: list, create, update, rotate, revoke, delete, and the first request
//! a new token brought in.
//!
//! Single responsibility: the shell-facing calls over `llm::store::clients`. A token is returned
//! once, by create and by "rotate and copy"; only its SHA-256 and a masked hint are stored. Every
//! change refreshes the gateway's token cache at once (a revoked or rotated token gets 401 on
//! the next request), turns "Serve on local network" off when the last active client goes
//! and pushes the new gateway status (the active client count). SpanBay never writes a token
//! into another program's config: the user copies it (D-392).

use serde::{Deserialize, Serialize};

use spanbay_app_state::{AppState, settings_update_impl};
use spanbay_base::error::AppError;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_base::time;
use spanbay_llm::llm::events::LlmEvent;
use spanbay_llm::llm::{
    records::{ClientInput, ClientPolicyInput, ClientWithToken, GatewayClient},
    store::{self, ModelGrant},
};
use spanbay_model::settings::SettingsSection;

/// Refreshes what depends on the client list after a change: the gateway's token cache, the LAN
/// rule (when no active client is left LAN serving is turned off, restarted on loopback and
/// stored as off), the pushed status and the `ClientsChanged` event. Blocks while a LAN gateway
/// drains.
pub(super) fn clients_changed(state: &AppState) {
    if state.llm.gateway.on_clients_changed(&state.llm) {
        let off = serde_json::json!({"gateway": {"serve_lan": false}});
        if let Err(error) = settings_update_impl(state, SettingsSection::Ai, &off) {
            log_line(
                LogLevel::Warn,
                "llm.clients",
                &format!("could not store serve_lan = false: {}", error.message()),
            );
        }
    }
    state.llm.emit(LlmEvent::GatewayStatus {
        status: state.llm.gateway.status(&state.llm),
    });
    state.llm.emit(LlmEvent::ClientsChanged);
}

/// Every client, oldest first, active and revoked (the token is never part of a record).
///
/// # Errors
/// [`AppError::Database`] on failure.
pub fn llm_gateway_client_list_impl(state: &AppState) -> Result<Vec<GatewayClient>, AppError> {
    Ok(store::list_clients(&*state.db().conn()?)?)
}

/// Creates a client and returns its token **once**: the caller shows it, the store
/// keeps only the hash. The first-request watcher starts for the new client.
///
/// # Errors
/// [`AppError::Validation`] for a bad name or allow-list, a duplicate name or the 65th record;
/// [`AppError::Internal`] without OS randomness (nothing is created).
pub fn llm_gateway_client_create_impl(
    state: &AppState,
    input: ClientInput,
) -> Result<ClientWithToken, AppError> {
    let created = state
        .db()
        .write(|tx| store::create_client(tx, &input, time::now_ms()))?;
    state
        .llm
        .services
        .client_watch
        .first_requests
        .arm(&created.client.id);
    clients_changed(state);
    Ok(created)
}

/// `name`, or the first of `name 2`, `name 3`, … that no client has (case-insensitively, as the
/// store compares names).
fn free_name(clients: &[GatewayClient], name: &str) -> String {
    let taken = |candidate: &str| {
        let candidate = candidate.to_lowercase();
        clients
            .iter()
            .any(|client| client.name.to_lowercase() == candidate)
    };
    if !taken(name) {
        return name.to_owned();
    }
    // The store holds at most 64 clients, so a free number is always near.
    (2_u32..)
        .map(|n| format!("{name} {n}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// The setup guide's "Create token": an allow-all client named after the tool (numbered past
/// the names taken) whose default model is `model` (a model reference), so mapping unknown bare
/// names can be switched on in its limits later. Returns the token **once**.
///
/// # Errors
/// [`AppError::Validation`] when `model` names no model of this gateway, as for create otherwise.
pub fn llm_gateway_client_create_for_setup_impl(
    state: &AppState,
    name: &str,
    model: Option<&str>,
) -> Result<ClientWithToken, AppError> {
    let default_model = match model.map(str::trim).filter(|model| !model.is_empty()) {
        Some(reference) => Some(
            state
                .llm
                .snapshot_blocking()?
                .resolve_ref(reference)
                .ok_or_else(|| {
                    AppError::validation(format!(
                        "`{reference}` is not a provider/model of this gateway"
                    ))
                })?
                .id_form(),
        ),
        None => None,
    };
    let created = state.db().write(|tx| -> Result<_, AppError> {
        let input = ClientInput {
            name: free_name(&store::list_clients(tx)?, name.trim()),
            allow_all: true,
            allowed_aliases: Vec::new(),
            allowed_models: Vec::new(),
        };
        let mut created = store::create_client(tx, &input, time::now_ms())?;
        if default_model.is_some() {
            let grant = ModelGrant {
                default_model,
                ..ModelGrant::default()
            };
            created.client = store::grant_model(tx, &created.client.id, &grant)?;
        }
        Ok(created)
    })?;
    state
        .llm
        .services
        .client_watch
        .first_requests
        .arm(&created.client.id);
    clients_changed(state);
    Ok(created)
}

/// Saves a client's name and allow-list; takes effect on the next request.
///
/// # Errors
/// [`AppError::Validation`] as for create, [`AppError::NotFound`] for an unknown id.
pub fn llm_gateway_client_update_impl(
    state: &AppState,
    client_id: &str,
    input: ClientInput,
) -> Result<GatewayClient, AppError> {
    let client = state
        .db()
        .write(|tx| store::update_client(tx, client_id, &input))?;
    clients_changed(state);
    Ok(client)
}

/// Saves a client's limits (requests per minute, requests in flight, spend and token budgets,
/// expiry) and, when given, whether bare unknown model names go to its default model; takes
/// effect on the next request.
///
/// # Errors
/// [`AppError::Validation`] for limits out of range, [`AppError::NotFound`] for an unknown id.
pub fn llm_gateway_client_set_policy_impl(
    state: &AppState,
    client_id: &str,
    input: ClientPolicyInput,
) -> Result<GatewayClient, AppError> {
    let client = state
        .db()
        .write(|tx| store::set_client_policy(tx, client_id, &input))?;
    clients_changed(state);
    Ok(client)
}

/// "Rotate and copy token": replaces the token of an active client and returns the new
/// one **once**. The old token stops working at once (no grace period); the user pastes the new
/// one into the tool's config.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown id, [`AppError::Validation`] for a revoked client.
pub fn llm_gateway_client_rotate_impl(
    state: &AppState,
    client_id: &str,
) -> Result<ClientWithToken, AppError> {
    let rotated = state
        .db()
        .write(|tx| store::rotate_client_token(tx, client_id))?;
    state
        .llm
        .services
        .client_watch
        .first_requests
        .arm(client_id);
    clients_changed(state);
    Ok(rotated)
}

/// Revokes a client: its token gets 401 from the next request, the record stays for the log's
/// attribution. Revoking twice keeps the first time.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown id.
pub fn llm_gateway_client_revoke_impl(
    state: &AppState,
    client_id: &str,
) -> Result<GatewayClient, AppError> {
    let client = state
        .db()
        .write(|tx| store::revoke_client(tx, client_id, time::now_ms()))?;
    clients_changed(state);
    Ok(client)
}

/// Deletes a revoked client for good; its log rows keep the name.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown id, [`AppError::Validation`] for an active client.
pub fn llm_gateway_client_delete_impl(state: &AppState, client_id: &str) -> Result<(), AppError> {
    state.db().write(|tx| store::delete_client(tx, client_id))?;
    state
        .llm
        .services
        .client_watch
        .first_requests
        .disarm(client_id);
    clients_changed(state);
    Ok(())
}

/// The first answered request of a client since its token was created or rotated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstRequest {
    /// `rq_<16 hex>` of the request.
    pub request_id: String,
    /// The log row (the "Open request" link filtered to this client); `None` while the row is
    /// still being written.
    pub log_id: Option<i64>,
    /// The HTTP status the gateway answered with: a refusal shows as "received but rejected"
    /// until a later request succeeds.
    pub status: u16,
}

/// The first request seen from `client_id` since it was armed (create or rotate), or `None`
/// while the tool has not called the gateway yet. Read it again on each
/// [`LlmEvent::GatewayLogBatch`]. It is the only proof that a hand-edited config works: SpanBay
/// sends no test request of its own.
///
/// # Errors
/// [`AppError::Database`] on failure.
pub fn llm_client_first_request_impl(
    state: &AppState,
    client_id: &str,
) -> Result<Option<FirstRequest>, AppError> {
    let Some(seen) = state
        .llm
        .services
        .client_watch
        .first_requests
        .seen(client_id)
    else {
        return Ok(None);
    };
    let log_id = store::log_id_for_request_id(&*state.db().conn()?, &seen.request_id)?;
    Ok(Some(FirstRequest {
        request_id: seen.request_id,
        log_id,
        status: seen.status,
    }))
}

#[cfg(test)]
mod tests;
