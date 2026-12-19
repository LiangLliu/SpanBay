//! MCP server configuration, tool listing and skill management use-cases.
//!
//! MCP credentials never reach the database or a DTO: saving moves every environment/header value
//! into the secret store (`agent::mcp` credentials), listing returns the stored placeholders and
//! connecting resolves them. The secret store is never called while `state.db()` is borrowed. The
//! status, restart, log and subscribe use-cases expose what `agent::mcp::McpManager` knows.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use spanbay_agent::agent::mcp::{
    AgentMcpServerView, CONNECT_TIMEOUT, McpServerStatus, McpServerStatusDto, McpStreamEvent,
    McpTool, McpTrustState, TEST_ID_PREFIX, config_fingerprint, delete_server_secrets,
    effective_hints, externalize_transport, mcp_policy_key, mcp_tool_name, prune_server_secrets,
    resolve_transport_with_globals, tool_fingerprint, transport_secret_hints,
};
use spanbay_agent::agent::skills::{
    MANAGED_ORIGIN, SkillInfo, discover, discover_skills, import_skill,
};
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_base::time;
use spanbay_model::agent::mcp::{McpTransportConfig, mcp_name_key};
use spanbay_model::agent::{AgentMcpServer, AgentMcpTestResult, AgentSkill, AgentToolInfo};
use spanbay_model::events::{EventSink, Sequenced};
use spanbay_model::settings::Settings;
use spanbay_store::agent;

use super::tools::{builtin_available, builtin_specs, list_mcp_tools};

fn validate_transport(transport: &McpTransportConfig) -> Result<(), AppError> {
    match transport {
        McpTransportConfig::Stdio { command, .. } if command.trim().is_empty() => {
            Err(AppError::validation("an MCP stdio server needs a command"))
        }
        McpTransportConfig::Stdio { cwd: Some(cwd), .. }
            if !cwd.trim().is_empty() && !Path::new(cwd.trim()).is_absolute() =>
        {
            Err(AppError::validation(
                "an MCP stdio server's working directory must be an absolute path",
            ))
        }
        McpTransportConfig::Http { url, .. } | McpTransportConfig::Sse { url, .. } => {
            if spanbay_model::variables::contains_global_ref(url) {
                Ok(())
            } else {
                match url::Url::parse(url) {
                    Ok(parsed)
                        if matches!(parsed.scheme(), "http" | "https") && parsed.has_host() =>
                    {
                        Ok(())
                    }
                    _ => Err(AppError::validation(
                        "an MCP http/sse server needs an http:// or https:// URL",
                    )),
                }
            }
        }
        McpTransportConfig::Stdio { .. } => Ok(()),
    }
}

/// The app's effective outbound proxy URL (Global Profile > Settings.network) when one is set:
/// stdio MCP servers get the proxy variables only then.
pub(crate) fn app_proxy(state: &AppState) -> Option<String> {
    let proxy = state.effective_llm_network().proxy_url.trim().to_owned();
    (!proxy.is_empty() && !proxy.eq_ignore_ascii_case(spanbay_base::proxy_url::DIRECT))
        .then_some(proxy)
}

/// Whether the stored configuration of `server` is one the user has not reviewed: it arrived
/// through sync or import, or differs from what was last saved. The baseline is stored, so the
/// answer survives a restart; a server with none yet (saved before this existed) is taken as
/// reviewed and its current configuration becomes the baseline. Such a server is never started.
pub(crate) fn server_needs_review(state: &AppState, server: &AgentMcpServer) -> bool {
    let fingerprint = config_fingerprint(&server.transport);
    if let Ok(conn) = state.db().conn()
        && let Ok(Some(baseline)) = agent::mcp_review_baseline(&conn, &server.id)
    {
        return baseline != fingerprint;
    }
    match state
        .db()
        .write(|tx| -> Result<bool, spanbay_store::StorageError> {
            match agent::mcp_review_baseline(tx, &server.id)? {
                Some(baseline) => Ok(baseline != fingerprint),
                None => {
                    agent::set_mcp_review_baseline(tx, &server.id, &fingerprint)?;
                    Ok(false)
                }
            }
        }) {
        Ok(needs_review) => needs_review,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.config",
                &format!(
                    "could not check MCP review baseline for {}: {error}",
                    server.id
                ),
            );
            true
        }
    }
}

/// The tools of `server` whose definition is unpinned or no longer matches its pin, by
/// server-side name. Only a trusted server has pins: any newly advertised or modified tool
/// counts as drifted until the user explicitly reviews it ([`agent_mcp_tool_review`]). An
/// untrusted server has none drifted (all of its tools already ask once every time). A store
/// failure counts every tool as drifted, so nothing is believed that cannot be checked.
pub(crate) fn drifted_tools(
    state: &AppState,
    server: &AgentMcpServer,
    tools: &[McpTool],
) -> Vec<String> {
    if !server.trusted {
        return Vec::new();
    }
    let pins = match state
        .db()
        .conn()
        .and_then(|conn| agent::mcp_tool_pins(&conn, &server.id))
    {
        Ok(pins) => pins,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.config",
                &format!("could not read MCP tool pins for {}: {error}", server.id),
            );
            return tools.iter().map(|tool| tool.name.clone()).collect();
        }
    };
    tools
        .iter()
        .filter(|tool| {
            let fingerprint = tool_fingerprint(tool);
            match pins.get(&tool.name) {
                Some(pinned) => *pinned != fingerprint,
                None => true,
            }
        })
        .map(|tool| tool.name.clone())
        .collect()
}

/// The trust state of `server` and its drifted tools (from the cached tool list).
fn trust_of(state: &AppState, server: &AgentMcpServer) -> (McpTrustState, Vec<String>) {
    if !server.trusted {
        return (McpTrustState::Untrusted, Vec::new());
    }
    let tools = state.agent.mcp.cached_tools(&server.id).unwrap_or_default();
    let drifted = drifted_tools(state, server, &tools);
    let trust = if drifted.is_empty() {
        McpTrustState::Trusted
    } else {
        McpTrustState::NeedsReview
    };
    (trust, drifted)
}

/// The per-tool policy key of the tool the model calls `function`: `mcp:<server id>:<tool>` for
/// a cached MCP tool, else the function name itself.
pub(crate) fn policy_key_of(state: &AppState, function: &str) -> String {
    if !function.starts_with("mcp__") {
        return function.to_owned();
    }
    let servers = match state
        .db()
        .conn()
        .and_then(|conn| agent::list_agent_mcp_servers(&conn))
    {
        Ok(servers) => servers,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.config",
                &format!("could not list MCP servers for policy key {function}: {error}"),
            );
            return function.to_owned();
        }
    };
    servers
        .iter()
        .find_map(|server| {
            let tools = state.agent.mcp.cached_tools(&server.id)?;
            tools
                .iter()
                .find(|tool| mcp_tool_name(&server.name, &tool.name) == function)
                .map(|tool| mcp_policy_key(&server.id, &tool.name))
        })
        .unwrap_or_else(|| function.to_owned())
}

/// What the UI shows for `server`: switched off, changed since the user last saved it, missing a
/// stored token, or what the manager knows about its connection.
fn server_status(
    state: &AppState,
    server: &AgentMcpServer,
    global_scopes: Option<&spanbay_model::variables::VariableScopes>,
) -> McpServerStatus {
    if !server.enabled {
        return McpServerStatus::Disabled;
    }
    if server_needs_review(state, server) {
        return McpServerStatus::NeedsReview;
    }
    // A placeholder without a stored secret or unresolved global var reports NeedsAuth.
    match resolve_transport_with_globals(
        state.secrets().as_ref(),
        &server.id,
        &server.transport,
        global_scopes,
    ) {
        Ok(_) => state.agent.mcp.status(&server.id),
        Err(AppError::Validation { .. }) => McpServerStatus::NeedsAuth,
        Err(error) => McpServerStatus::Error {
            message: error.message().to_owned(),
        },
    }
}

/// The configured MCP servers with their live status and cached tool count. Credentials appear
/// only as `{{secret:…}}` placeholders.
pub fn agent_mcp_server_list(state: &AppState) -> Result<Vec<AgentMcpServerView>, AppError> {
    let servers = agent::list_agent_mcp_servers(&*state.db().conn()?)?;
    let global_scopes = spanbay_app::app::current_global_scopes(state).ok();
    Ok(servers
        .into_iter()
        .map(|server| view_of(state, server, global_scopes.as_ref()))
        .collect())
}

fn view_of(
    state: &AppState,
    server: AgentMcpServer,
    global_scopes: Option<&spanbay_model::variables::VariableScopes>,
) -> AgentMcpServerView {
    let counts = state.agent.mcp.tool_counts(&server);
    let (trust, drifted) = trust_of(state, &server);
    let needs_restart = state.agent.mcp.needs_restart(&server.id);
    let secret_hints =
        transport_secret_hints(state.secrets().as_ref(), &server.id, &server.transport);
    AgentMcpServerView {
        status: server_status(state, &server, global_scopes),
        tool_count: counts.0,
        read_only_count: counts.1,
        trust_state: Some(trust),
        drifted_tools: (!drifted.is_empty()).then_some(drifted),
        needs_restart,
        secret_hints,
        server,
    }
}

/// "Trust" and "Review" on a server row: trusts `server_id` (an untrusted server starts with no
/// pins) and pins the current definition of `tool_names` (all cached tools when empty), so those
/// tools follow the permission rules again. Returns the server's row.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown server; a storage failure.
pub fn agent_mcp_tool_review(
    state: &AppState,
    server_id: &str,
    tool_names: &[String],
) -> Result<AgentMcpServerView, AppError> {
    let mut server = agent::list_agent_mcp_servers(&*state.db().conn()?)?
        .into_iter()
        .find(|server| server.id == server_id)
        .ok_or_else(|| AppError::not_found(format!("MCP server {server_id} not found")))?;
    if !server.trusted {
        server.trusted = true;
        server.updated_at_ms = time::now_ms();
        state.db().write(|tx| -> Result<(), AppError> {
            agent::clear_mcp_tool_pins(tx, server_id)?;
            agent::save_agent_mcp_server(tx, &server)?;
            Ok(())
        })?;
        state.sync.notify_changed();
    }
    let pins: Vec<(String, String)> = state
        .agent
        .mcp
        .cached_tools(server_id)
        .unwrap_or_default()
        .iter()
        .filter(|tool| tool_names.is_empty() || tool_names.contains(&tool.name))
        .map(|tool| (tool.name.clone(), tool_fingerprint(tool)))
        .collect();
    state
        .db()
        .write(|tx| agent::pin_mcp_tools(tx, server_id, &pins))?;
    let global_scopes = spanbay_app::app::current_global_scopes(state).ok();
    Ok(view_of(state, server, global_scopes.as_ref()))
}

/// The confirmation a stdio server needs before it starts with a command the user has not
/// approved: a new one, one switched on, or one whose stored configuration changed since the user
/// last saved it (sync or import). `None` when no confirmation is needed.
fn start_confirmation(
    state: &AppState,
    server: &AgentMcpServer,
    previous: Option<&AgentMcpServer>,
) -> Option<String> {
    let McpTransportConfig::Stdio { command, args, .. } = &server.transport else {
        return None;
    };
    let unapproved = match previous {
        None => true,
        Some(previous) => {
            !previous.enabled
                || server_needs_review(state, previous)
                || previous.transport != server.transport
        }
    };
    (server.enabled && unapproved).then(|| {
        format!(
            "confirm the command before {} starts: {command} {}",
            server.name,
            args.join(" ")
        )
    })
}

/// Creates or updates an MCP server (a blank id creates): its environment/header values move into
/// the secret store and the stored (and returned) config holds placeholders; its cached connection
/// and tool list are dropped so the next use reconnects with the new configuration. A stdio server
/// about to start a command the user has not approved needs `confirmed`; an untrusted
/// server keeps no tool pins.
///
/// # Errors
/// [`AppError::ConfirmationRequired`] without `confirmed` for such a server (nothing is saved);
/// validation, conflict and storage errors.
pub fn agent_mcp_server_save(
    state: &AppState,
    mut server: AgentMcpServer,
    confirmed: bool,
) -> Result<AgentMcpServer, AppError> {
    server.name = server.name.trim().to_owned();
    if server.name.is_empty() {
        return Err(AppError::validation("an MCP server needs a name"));
    }
    validate_transport(&server.transport)?;
    if server.id.trim().is_empty() {
        server.id = prefixed_uuid("mcp");
    }
    server.updated_at_ms = time::now_ms();
    let previous = stored_server_with_unique_name(&*state.db().conn()?, &server)?;
    if !confirmed && let Some(message) = start_confirmation(state, &server, previous.as_ref()) {
        return Err(AppError::confirmation_required(message));
    }
    let secrets = state.secrets();
    externalize_transport(secrets.as_ref(), &server.id, &mut server.transport)?;
    let new_fp = config_fingerprint(&server.transport);
    let transport_changed = previous
        .as_ref()
        .is_none_or(|prev| config_fingerprint(&prev.transport) != new_fp);
    let was_needs_review = previous
        .as_ref()
        .is_some_and(|prev| server_needs_review(state, prev));
    // Never carry or grant trust across a brand-new server, a changed transport (command/args/
    // url/cwd/env_allow/keys), or an unreviewed synced config: trusting requires explicit review
    // of the settled server's tools.
    if transport_changed || was_needs_review {
        server.trusted = false;
    }
    let pins: Vec<(String, String)> = if !server.trusted
        || transport_changed
        || was_needs_review
        || previous.as_ref().is_some_and(|prev| prev.trusted)
    {
        Vec::new()
    } else {
        // Transitioning untrusted -> trusted on the same unchanged transport pins only the tools
        // already cached and visible to the user; any tool added later still requires review.
        state
            .agent
            .mcp
            .cached_tools(&server.id)
            .unwrap_or_default()
            .iter()
            .map(|tool| (tool.name.clone(), tool_fingerprint(tool)))
            .collect()
    };
    // Saving is the user's review of exactly this configuration (written atomically with the row).
    state.db().write(|tx| -> Result<(), AppError> {
        // Re-checked in the write: another save may have taken the name since the first check.
        stored_server_with_unique_name(tx, &server)?;
        agent::save_agent_mcp_server_with_review(tx, &server, Some(&new_fp))?;
        if !server.trusted || transport_changed || was_needs_review {
            agent::clear_mcp_tool_pins(tx, &server.id)?;
        } else if !pins.is_empty() {
            agent::pin_mcp_tools(tx, &server.id, &pins)?;
        }
        Ok(())
    })?;
    if let Some(prev) = &previous {
        prune_server_secrets(
            secrets.as_ref(),
            &server.id,
            &prev.transport,
            Some(&server.transport),
        )?;
    }
    if server.enabled {
        queue_mcp_connect(state, &server);
    } else {
        state.agent.mcp.mark_disabled(&server.id);
    }
    state.sync.notify_changed();
    Ok(server)
}

/// Connects an enabled, reviewed MCP server and caches its tools on the ambient Tokio runtime
/// when one is running, so saving immediately transitions `Starting -> Running` (or `Error` /
/// `NeedsAuth`). Without a runtime, marks the server `Idle`.
fn queue_mcp_connect(state: &AppState, server: &AgentMcpServer) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        state.agent.mcp.mark_idle(&server.id);
        return;
    };
    state.agent.mcp.restart(&server.id);
    let state_bg = state.clone();
    let server_bg = server.clone();
    let handle = runtime
        .spawn(async move {
            let proxy = app_proxy(&state_bg);
            match resolve_blocking(&state_bg, server_bg.id.clone(), server_bg.transport.clone())
                .await
            {
                Ok(transport) => {
                    let _ = state_bg
                        .agent
                        .mcp
                        .ensure_tools(&server_bg.id, &transport, proxy.as_deref(), CONNECT_TIMEOUT)
                        .await;
                }
                Err(AppError::Validation { .. }) => {
                    state_bg.agent.mcp.mark_needs_auth(&server_bg.id);
                }
                Err(error) => {
                    state_bg
                        .agent
                        .mcp
                        .mark_error(&server_bg.id, error.message().to_owned());
                }
            }
        })
        .abort_handle();
    state.agent.mcp.register_connect_task(&server.id, handle);
}

/// Saves an MCP server arriving from sync/import without counting it as reviewed by the user:
/// writes the server row and `MCP_REVIEW_PENDING` atomically in SQLite when the server is new or
/// its transport changed, never auto-restarting an unreviewed server.
///
/// # Errors
/// Validation, conflict, and storage errors.
pub fn agent_mcp_server_save_from_sync(
    state: &AppState,
    mut server: AgentMcpServer,
) -> Result<AgentMcpServer, AppError> {
    server.name = server.name.trim().to_owned();
    if server.name.is_empty() {
        return Err(AppError::validation("an MCP server needs a name"));
    }
    validate_transport(&server.transport)?;
    if server.id.trim().is_empty() {
        server.id = prefixed_uuid("mcp");
    }
    server.updated_at_ms = time::now_ms();
    let previous = stored_server_with_unique_name(&*state.db().conn()?, &server)?;
    let secrets = state.secrets();
    externalize_transport(secrets.as_ref(), &server.id, &mut server.transport)?;
    let new_fp = config_fingerprint(&server.transport);
    let needs_review = previous
        .as_ref()
        .is_none_or(|prev| config_fingerprint(&prev.transport) != new_fp);
    if needs_review {
        server.trusted = false;
    }
    let review_fp = needs_review.then_some(agent::MCP_REVIEW_PENDING);
    state.db().write(|tx| -> Result<(), AppError> {
        // Re-checked in the write: another save may have taken the name since the first check.
        stored_server_with_unique_name(tx, &server)?;
        agent::save_agent_mcp_server_with_review(tx, &server, review_fp)?;
        if !server.trusted || needs_review {
            agent::clear_mcp_tool_pins(tx, &server.id)?;
        }
        Ok(())
    })?;
    if let Some(prev) = &previous {
        prune_server_secrets(
            secrets.as_ref(),
            &server.id,
            &prev.transport,
            Some(&server.transport),
        )?;
    }
    if !server.enabled {
        state.agent.mcp.mark_disabled(&server.id);
    } else if needs_review || server_needs_review(state, &server) {
        state.agent.mcp.mark_needs_review(&server.id);
    }
    Ok(server)
}

/// The stored row of `server` (`None` for a new one), refusing a name another server already has.
/// Names compare as the model sees them (`my.srv` and `my_srv` are one prefix): otherwise one
/// server's tools would shadow the other's, trust flags included.
fn stored_server_with_unique_name(
    connection: &spanbay_store::DbConnection,
    server: &AgentMcpServer,
) -> Result<Option<AgentMcpServer>, AppError> {
    let servers = agent::list_agent_mcp_servers(connection)?;
    let key = mcp_name_key(&server.name);
    if servers
        .iter()
        .any(|other| mcp_name_key(&other.name) == key && other.id != server.id)
    {
        return Err(AppError::conflict(format!(
            "an MCP server named {} already exists (names are compared with every character \
             other than letters, digits and `-` read as `_`)",
            server.name
        )));
    }
    Ok(servers.into_iter().find(|other| other.id == server.id))
}

/// Deletes an MCP server, its secrets, its connection, its tool pins, its tools' per-tool
/// policies and its call timeout (`ai.agent.mcp_call_timeout_s`); returns how many policies went
/// with it.
pub fn agent_mcp_server_delete(state: &AppState, server_id: &str) -> Result<usize, AppError> {
    state.agent.mcp.forget(server_id);
    let not_found = || AppError::not_found(format!("MCP server {server_id} not found"));
    let (server, policies) = state.db().write(|tx| -> Result<_, AppError> {
        let server = agent::list_agent_mcp_servers(tx)?
            .into_iter()
            .find(|server| server.id == server_id)
            .ok_or_else(not_found)?;
        agent::clear_mcp_tool_pins(tx, server_id)?;
        if !agent::delete_agent_mcp_server(tx, server_id)? {
            return Err(not_found());
        }
        let policies = agent::delete_mcp_tool_policies(tx, server_id)?;
        Ok((server, policies))
    })?;
    delete_server_secrets(state.secrets().as_ref(), server_id, &server.transport)?;
    if state
        .settings()
        .ai
        .agent
        .mcp_call_timeout_s
        .contains_key(server_id)
    {
        // The server is gone either way; a refused patch only leaves an unused entry behind.
        let patch = serde_json::json!({"agent": {"mcp_call_timeout_s": {server_id: null}}});
        let _ = spanbay_app_state::settings_update(
            state,
            spanbay_model::settings::SettingsSection::Ai,
            &patch,
        );
    }
    state.sync.notify_changed();
    Ok(policies)
}

async fn blocking<T, F>(state: &AppState, work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, AppError> + Send + 'static,
{
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&state))
        .await
        .map_err(|error| AppError::internal(format!("blocking task failed: {error}")))?
}

/// Stops a server, reconnects it and returns its status: the way out of an `Error` or
/// `NeedsAuth` after fixing the cause. A disabled server or one that needs review is refused.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown id, [`AppError::Validation`] for a disabled server or one
/// that needs review.
pub async fn agent_mcp_server_restart(
    state: &AppState,
    server_id: &str,
) -> Result<McpServerStatusDto, AppError> {
    let id = server_id.to_owned();
    let (server, proxy, global_scopes) = blocking(state, move |state| {
        let server = agent::list_agent_mcp_servers(&*state.db().conn()?)?
            .into_iter()
            .find(|server| server.id == id)
            .ok_or_else(|| AppError::not_found(format!("MCP server {id} not found")))?;
        let proxy = app_proxy(state);
        let global_scopes = spanbay_app::app::current_global_scopes(state).ok();
        match server_status(state, &server, global_scopes.as_ref()) {
            McpServerStatus::Disabled => {
                return Err(AppError::validation("the MCP server is switched off"));
            }
            McpServerStatus::NeedsReview => {
                return Err(AppError::validation(
                    "the MCP server's configuration changed: review and save it first",
                ));
            }
            _ => {}
        }
        Ok((server, proxy, global_scopes))
    })
    .await?;
    state.agent.mcp.restart(server_id);
    let outcome = async {
        let transport =
            resolve_blocking(state, server.id.clone(), server.transport.clone()).await?;
        state
            .agent
            .mcp
            .ensure_tools(server_id, &transport, proxy.as_deref(), CONNECT_TIMEOUT)
            .await
    }
    .await;
    // A failed reconnect is a status, not an error of this use-case.
    drop(outcome);
    blocking(state, move |state| {
        let counts = state.agent.mcp.tool_counts(&server);
        Ok(McpServerStatusDto {
            server_id: server.id.clone(),
            status: server_status(state, &server, global_scopes.as_ref()),
            tool_count: counts.0,
            read_only_count: counts.1,
        })
    })
    .await
}

/// The last 200 redacted log lines of an MCP server (stdio stderr plus `[spanbay]` connection and
/// diagnostic lines for stdio, HTTP, and SSE), oldest first.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown id.
pub fn agent_mcp_server_log(state: &AppState, server_id: &str) -> Result<Vec<String>, AppError> {
    let known = agent::list_agent_mcp_servers(&*state.db().conn()?)?
        .iter()
        .any(|server| server.id == server_id);
    if !known {
        return Err(AppError::not_found(format!(
            "MCP server {server_id} not found"
        )));
    }
    Ok(state.agent.mcp.log(server_id))
}

/// The position of the MCP status stream: subscribe from it and no event is lost.
#[must_use]
pub fn agent_mcp_last_seq(state: &AppState) -> u64 {
    state.agent.mcp.last_seq()
}

/// Subscribes `sink` to live MCP server status changes (`McpStreamEvent`), replaying events after
/// `from_seq` (or all remembered events when `None`) and emitting `Gap` on eviction.
///
/// # Errors
/// [`AppError::Conflict`] when the hub has too many subscribers (or `from_seq` is `None` and the
/// replay ring has evicted sequence 1).
pub fn agent_mcp_subscribe(
    state: &AppState,
    from_seq: Option<u64>,
    sink: Arc<dyn EventSink<Sequenced<McpStreamEvent>>>,
) -> Result<u64, AppError> {
    state.agent.mcp.subscribe(from_seq, sink)
}

/// Ends an [`agent_mcp_subscribe`] subscription; returns whether it existed.
pub fn agent_mcp_unsubscribe(state: &AppState, subscription_id: u64) -> bool {
    state.agent.mcp.unsubscribe(subscription_id)
}

/// Resolves `transport`'s `{{secret:mcp.*}}` and `{{global.KEY}}` placeholders on a blocking
/// thread (both read from SQLite).
async fn resolve_blocking(
    state: &AppState,
    server_id: String,
    transport: McpTransportConfig,
) -> Result<McpTransportConfig, AppError> {
    let secrets = Arc::clone(state.secrets());
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let scopes = spanbay_app::app::current_global_scopes(&state)?;
        resolve_transport_with_globals(secrets.as_ref(), &server_id, &transport, Some(&scopes))
    })
    .await
    .map_err(|error| AppError::internal(format!("secret lookup failed: {error}")))?
}

/// Connects to `server` (saved or not), lists its tools and reports what happened; a connection
/// failure or a placeholder without a stored secret is a result with `ok: false`, not an error.
/// Placeholders resolve from the secret store; nothing is persisted.
pub async fn agent_mcp_server_test(
    state: &AppState,
    server: AgentMcpServer,
) -> Result<AgentMcpTestResult, AppError> {
    validate_transport(&server.transport)?;
    let proxy = app_proxy(state);
    let started = Instant::now();
    // A test always connects fresh, so a stale cached connection cannot hide a broken server.
    let test_id = format!("{TEST_ID_PREFIX}{}", server.id);
    state.agent.mcp.disconnect(&test_id);
    let outcome = async {
        let transport =
            resolve_blocking(state, server.id.clone(), server.transport.clone()).await?;
        let connection = state
            .agent
            .mcp
            .connection(&test_id, &transport, proxy.as_deref(), CONNECT_TIMEOUT)
            .await?;
        let tools = connection.list_tools(CONNECT_TIMEOUT).await?;
        let info = connection.server_info();
        Ok::<_, AppError>((format!("{} {}", info.name, info.version), tools))
    }
    .await;
    state.agent.mcp.disconnect(&test_id);
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(match outcome {
        Ok((server, tools)) => AgentMcpTestResult {
            ok: true,
            server: Some(server),
            tool_names: tools.into_iter().map(|tool| tool.name).collect(),
            error: None,
            elapsed_ms,
        },
        Err(error) => AgentMcpTestResult {
            ok: false,
            server: None,
            tool_names: Vec::new(),
            error: Some(error.message().to_owned()),
            elapsed_ms,
        },
    })
}

fn discover_for(
    state: &AppState,
    settings: &Settings,
    workspace_dir: Option<&Path>,
) -> Vec<SkillInfo> {
    // Folder skills are loaded only for a folder the user trusted, while its
    // instructions and skills are the ones trusted (trust digest v2).
    let trusted = workspace_dir
        .and_then(|dir| std::fs::canonicalize(dir).ok())
        .is_some_and(|dir| super::trust::folder_pinned(state, &dir));
    discover(
        settings,
        state.agent.managed_skills_dir.as_deref(),
        workspace_dir,
        trusted,
    )
}

fn with_flags(state: &AppState, skills: Vec<SkillInfo>) -> Result<Vec<AgentSkill>, AppError> {
    let flags = agent::list_agent_skill_flags(&*state.db().conn()?)?;
    Ok(skills
        .into_iter()
        .map(|skill| AgentSkill {
            enabled: flags.get(&skill.name).copied().unwrap_or(true),
            name: skill.name,
            description: skill.description,
            path: skill.path,
            origin: skill.origin,
        })
        .collect())
}

/// The skills the agent can see, with their enabled flag: the configured folders, the managed
/// folder and, with a `workspace_dir`, that workspace's `.claude/skills` and `.agents/skills`.
pub fn agent_skill_list(
    state: &AppState,
    workspace_dir: Option<&str>,
) -> Result<Vec<AgentSkill>, AppError> {
    with_flags(
        state,
        discover_for(state, &state.settings(), workspace_dir.map(Path::new)),
    )
}

/// Discovers skill `(name, origin)` metadata without reading `SKILL.md` bodies, for config sync.
#[must_use]
pub fn agent_skill_refs_discover(
    settings: &Settings,
    managed_skills_dir: Option<&Path>,
) -> Vec<(String, String)> {
    discover(settings, managed_skills_dir, None, false)
        .into_iter()
        .map(|skill| (skill.name, skill.origin))
        .collect()
}

/// The enabled skills only (the same folders as [`agent_skill_list`]).
pub(super) fn enabled_skills(
    state: &AppState,
    settings: &Settings,
    workspace_dir: Option<&Path>,
) -> Result<Vec<SkillInfo>, AppError> {
    let flags = agent::list_agent_skill_flags(&*state.db().conn()?)?;
    Ok(discover_for(state, settings, workspace_dir)
        .into_iter()
        .filter(|skill| flags.get(&skill.name).copied().unwrap_or(true))
        .collect())
}

/// Copies a folder containing `SKILL.md` into the managed skill folder.
pub fn agent_skill_import(state: &AppState, source_dir: &str) -> Result<AgentSkill, AppError> {
    let managed =
        state.agent.managed_skills_dir.as_deref().ok_or_else(|| {
            AppError::unsupported("this SpanBay session has no managed skill folder")
        })?;
    let info = import_skill(Path::new(source_dir), managed)?;
    state
        .db()
        .write(|tx| agent::set_agent_skill_enabled(tx, &info.name, true))?;
    state.sync.notify_changed();
    Ok(AgentSkill {
        name: info.name,
        description: info.description,
        path: info.path,
        origin: MANAGED_ORIGIN.to_owned(),
        enabled: true,
    })
}

/// Switches a skill on or off. The flag is keyed by name; `workspace_dir` lets a skill that only
/// the workspace provides be found.
pub fn agent_skill_set_enabled(
    state: &AppState,
    name: &str,
    enabled: bool,
    workspace_dir: Option<&str>,
) -> Result<(), AppError> {
    if !discover_for(state, &state.settings(), workspace_dir.map(Path::new))
        .iter()
        .any(|skill| skill.name == name)
    {
        return Err(AppError::not_found(format!("skill {name} not found")));
    }
    state
        .db()
        .write(|tx| agent::set_agent_skill_enabled(tx, name, enabled))?;
    state.sync.notify_changed();
    Ok(())
}

/// Deletes an imported skill's folder; skills from configured folders are never touched.
pub fn agent_skill_remove(state: &AppState, name: &str) -> Result<(), AppError> {
    let managed = state
        .agent
        .managed_skills_dir
        .as_deref()
        .ok_or_else(|| AppError::unsupported("no managed skill folder"))?;
    let skill = discover_skills(&[managed.to_path_buf()], &[MANAGED_ORIGIN.to_owned()])
        .into_iter()
        .find(|skill| skill.name == name)
        .ok_or_else(|| AppError::not_found(format!("no imported skill named {name}")))?;
    std::fs::remove_dir_all(&skill.path).map_err(|error| AppError::io(error.to_string()))?;
    if let Err(error) = state
        .db()
        .write(|tx| agent::delete_agent_skill_flag(tx, name))
    {
        spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Warn,
            "agent.config",
            &format!("could not delete skill flag {name}: {error}"),
        );
    }
    state.sync.notify_changed();
    Ok(())
}

/// Every tool the UI can offer: built-ins (with whether they work now) and the tools of the
/// enabled MCP servers that connect. With `session_id` the answer is that chat's: `read_skill`
/// is available only while a skill is enabled for it (the Folder's own skills included, the
/// chat's skill switches applied).
///
/// # Errors
/// [`AppError::NotFound`] for an unknown chat; a storage failure.
pub async fn agent_tool_list(
    state: &AppState,
    session_id: Option<&str>,
) -> Result<Vec<AgentToolInfo>, AppError> {
    let session_id = session_id.map(str::to_owned);
    blocking(state, move |state| {
        let settings = state.settings();
        let session = session_id
            .as_deref()
            .map(|id| super::sessions::load_session(state, id))
            .transpose()?;
        let workspace = session
            .as_ref()
            .and_then(|session| session.workspace_dir.as_deref().map(Path::new));
        let mut skills = enabled_skills(state, &settings, workspace)?;
        if let Some(session) = &session {
            skills.retain(|skill| !session.disabled_skills.contains(&skill.name));
        }
        let available = builtin_available(&skills);
        let mut tools: Vec<AgentToolInfo> = builtin_specs()
            .into_iter()
            .map(|spec| AgentToolInfo {
                policy_key: None,
                available: available[&spec.name],
                needs_workspace: crate::agent_tools::spanbay::WORKSPACE_SCOPED
                    .contains(&spec.name.as_str()),
                name: spec.name,
                description: spec.description,
                read_only: spec.read_only,
                destructive: spec.destructive,
                source: "builtin".to_owned(),
            })
            .collect();
        let servers: Vec<AgentMcpServer> = agent::list_agent_mcp_servers(&*state.db().conn()?)?
            .into_iter()
            .filter(|server| server.enabled)
            .collect();
        for (server, listed) in list_mcp_tools(state, servers) {
            let drifted = drifted_tools(state, &server, &listed);
            for tool in listed {
                let (read_only, destructive) = if drifted.contains(&tool.name) {
                    (false, true)
                } else {
                    effective_hints(&server, &tool)
                };
                tools.push(AgentToolInfo {
                    policy_key: Some(mcp_policy_key(&server.id, &tool.name)),
                    name: mcp_tool_name(&server.name, &tool.name),
                    description: tool.description,
                    read_only,
                    destructive,
                    source: server.name.clone(),
                    available: true,
                    needs_workspace: false,
                });
            }
        }
        Ok(tools)
    })
    .await
}
