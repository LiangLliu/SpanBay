//! App-global context use-cases: Global Profiles (outbound network + variable overrides),
//! Global Vault (shared app-wide variables & secrets), reference impact scanning, and
//! provider host-change confirmation.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent::mcp::mcp_transport_global_refs;
use crate::error::{AppError, ErrorCode};
use crate::llm::events::LlmEvent;
use crate::llm::store::{self as llm_store, Provider, outbound_hosts, validate_proxy_url};
use crate::storage::{app_globals_revision, global_profile_revision, resolve_global_scopes_on};
use crate::workspace::WorkspaceStore;
use crate::workspace::models::{EffectiveNetworkConfig, EnvColor, GlobalProfile, ProfileProxyMode};
use crate::workspace::variables::{
    GLOBAL_NAMESPACE_PREFIX, VariableScopes, contains_global_ref, extract_global_refs,
    global_scopes, resolve_global_template_lenient,
};

use super::environment_service::{
    EnvironmentVariableDto, effective_variable_id, ensure_revision, redact_variables,
    variables_from_rows,
};
use super::factory_service::new_entity_id;
use super::unresolved_scan::request_tokens;
use super::{AppState, EnvironmentVariableInput, command_error, current_time_ms};

/// One entity (provider, MCP server, or saved request) referencing a `{{global.KEY}}` variable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalRefItemDto {
    pub id: String,
    pub name: String,
    pub field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
}

/// Reference impact summary for one app-global key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalKeyUsageDto {
    pub providers: Vec<GlobalRefItemDto>,
    pub mcp_servers: Vec<GlobalRefItemDto>,
    pub requests: Vec<GlobalRefItemDto>,
    pub total: usize,
}

/// Redacted DTO for one app-global profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalProfileDto {
    pub id: String,
    pub name: String,
    pub color: EnvColor,
    pub is_active: bool,
    pub proxy_mode: ProfileProxyMode,
    /// Masked proxy URL (`http://user:****@host`), never carrying plaintext password.
    pub proxy_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_proxy: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_tls: Option<bool>,
    pub variables: Vec<EnvironmentVariableDto>,
    pub position: i64,
    pub revision: String,
}

impl From<&GlobalProfile> for GlobalProfileDto {
    fn from(profile: &GlobalProfile) -> Self {
        Self {
            id: profile.id.as_str().to_owned(),
            name: profile.name.clone(),
            color: profile.color,
            is_active: profile.is_active,
            proxy_mode: profile.proxy_mode,
            proxy_url: spanbay_base::proxy_url::mask(&profile.proxy_url),
            no_proxy: profile.no_proxy.clone(),
            ca_bundle_path: profile.ca_bundle_path.clone(),
            verify_tls: profile.verify_tls,
            variables: redact_variables(profile.id.as_str(), &profile.variables),
            position: profile.position,
            revision: global_profile_revision(profile),
        }
    }
}

/// Input of [`global_profile_save_impl`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveGlobalProfileInput {
    /// Empty creates a fresh profile id (`prof_…`).
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: EnvColor,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub proxy_mode: ProfileProxyMode,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub no_proxy: Option<Vec<String>>,
    #[serde(default)]
    pub ca_bundle_path: Option<String>,
    #[serde(default)]
    pub verify_tls: Option<bool>,
    #[serde(default)]
    pub variables: Vec<EnvironmentVariableInput>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub base_revision: Option<String>,
    /// Set true once the user confirmed any AI provider host changes caused by this edit.
    #[serde(default)]
    pub confirm_host_change: bool,
}

/// Redacted DTO for the app-global shared variable/secret vault (`app_global_variables`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppGlobalsDto {
    pub variables: Vec<EnvironmentVariableDto>,
    pub revision: String,
    /// Per-key reference impact across providers, MCP servers, and workspace requests.
    pub references: BTreeMap<String, GlobalKeyUsageDto>,
}

/// Input of [`app_globals_save_impl`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveAppGlobalsInput {
    pub variables: Vec<EnvironmentVariableInput>,
    #[serde(default)]
    pub base_revision: Option<String>,
    /// Set true once the user confirmed any AI provider host changes caused by this edit.
    #[serde(default)]
    pub confirm_host_change: bool,
}

/// Complete app-global context snapshot consumed by the titlebar switcher and Environments view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalContextSnapshotDto {
    pub profiles: Vec<GlobalProfileDto>,
    pub active_profile: Option<GlobalProfileDto>,
    pub app_globals: AppGlobalsDto,
    /// Effective proxy string (masked, or `""` for system / `"direct"`).
    pub effective_proxy: String,
    /// Effective CA bundle path (empty when unset).
    pub effective_ca_bundle: String,
}

fn validate_profile_network(input: &SaveGlobalProfileInput) -> Result<(), AppError> {
    if input.proxy_mode == ProfileProxyMode::Custom {
        let proxy = input.proxy_url.trim();
        if proxy.is_empty() {
            return Err(AppError::validation(
                "Custom proxy mode requires a proxy URL",
            ));
        }
        validate_proxy_url(proxy)?;
    }
    if let Some(ca) = input.ca_bundle_path.as_deref() {
        let ca = ca.trim();
        if !ca.is_empty()
            && (ca.len() > 1024 || ca.chars().any(char::is_control) || !Path::new(ca).is_absolute())
        {
            return Err(AppError::validation(
                "CA bundle path must be an absolute path of at most 1024 bytes without control characters",
            ));
        }
    }
    if let Some(no_proxy) = input.no_proxy.as_ref() {
        if no_proxy.len() > 64 {
            return Err(AppError::validation(
                "no_proxy must hold at most 64 entries",
            ));
        }
        if no_proxy.iter().any(|item| {
            item.trim().is_empty() || item.len() > 255 || item.chars().any(char::is_control)
        }) {
            return Err(AppError::validation(
                "no_proxy entries must be 1-255 bytes without control characters",
            ));
        }
    }
    Ok(())
}

/// Scans all AI providers, MCP servers, and workspace requests for `{{global.KEY}}` references.
pub fn scan_global_references(
    store: &WorkspaceStore,
) -> Result<BTreeMap<String, GlobalKeyUsageDto>, AppError> {
    let mut map: BTreeMap<String, GlobalKeyUsageDto> = BTreeMap::new();
    let conn = store.connection();

    let providers = llm_store::list_providers(conn)?;
    let keys = llm_store::list_keys(conn, None)?;
    for provider in &providers {
        let mut add = |key: String, field: &str| {
            let usage = map.entry(key).or_default();
            usage.providers.push(GlobalRefItemDto {
                id: provider.id.clone(),
                name: provider.name.clone(),
                field: field.to_owned(),
                workspace_id: None,
            });
        };
        for key in extract_global_refs(&provider.base_url) {
            add(key, "base_url");
        }
        for key in extract_global_refs(&provider.proxy_url) {
            add(key, "proxy_url");
        }
        for (header, value) in &provider.quirks.extra_headers {
            for key in extract_global_refs(value) {
                add(key, &format!("header:{header}"));
            }
        }
        if let Some(custom) = &provider.custom_balance {
            for key in extract_global_refs(&custom.url) {
                add(key, "custom_balance.url");
            }
            for header in &custom.headers {
                if let Ok(Some(val)) = store.secret_get(&header.secret_ref) {
                    for key in extract_global_refs(&val) {
                        add(key, &format!("custom_balance.header:{}", header.name));
                    }
                }
            }
        }
    }
    for key_row in &keys {
        if let Some(global_ref) = key_row.global_secret_ref.as_deref() {
            let provider_name = providers
                .iter()
                .find(|p| p.id == key_row.provider_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| key_row.provider_id.clone());
            let usage = map.entry(global_ref.to_owned()).or_default();
            usage.providers.push(GlobalRefItemDto {
                id: key_row.provider_id.clone(),
                name: provider_name,
                field: format!("key:{}", key_row.name),
                workspace_id: None,
            });
        }
    }

    for server in store.list_agent_mcp_servers().map_err(command_error)? {
        for key in mcp_transport_global_refs(&server.transport) {
            let usage = map.entry(key).or_default();
            usage.mcp_servers.push(GlobalRefItemDto {
                id: server.id.clone(),
                name: server.name.clone(),
                field: "transport".to_owned(),
                workspace_id: None,
            });
        }
    }

    for workspace in store.list_workspaces().map_err(command_error)? {
        for request in store
            .list_requests(workspace.id.as_str())
            .map_err(command_error)?
        {
            let mut seen_for_req = BTreeSet::new();
            for token in request_tokens(&request) {
                if let Some(global_key) = token.strip_prefix(GLOBAL_NAMESPACE_PREFIX)
                    && !global_key.is_empty()
                    && seen_for_req.insert(global_key.to_owned())
                {
                    let usage = map.entry(global_key.to_owned()).or_default();
                    usage.requests.push(GlobalRefItemDto {
                        id: request.id.as_str().to_owned(),
                        name: request.name.clone(),
                        field: "request".to_owned(),
                        workspace_id: Some(workspace.id.as_str().to_owned()),
                    });
                }
            }
        }
    }

    for usage in map.values_mut() {
        usage.total = usage.providers.len() + usage.mcp_servers.len() + usage.requests.len();
    }
    Ok(map)
}

fn provider_resolved_hosts(provider: &Provider, scopes: &VariableScopes) -> BTreeSet<String> {
    let mut copy = provider.clone();
    if contains_global_ref(&copy.base_url) {
        copy.base_url = resolve_global_template_lenient(&copy.base_url, scopes);
    }
    if let Some(custom) = copy.custom_balance.as_mut()
        && contains_global_ref(&custom.url)
    {
        custom.url = resolve_global_template_lenient(&custom.url, scopes);
    }
    outbound_hosts(&copy)
}

/// Finds every provider whose resolved outbound host(s) change between `before` and `after`.
fn affected_provider_hosts(
    providers: &[Provider],
    before: &VariableScopes,
    after: &VariableScopes,
) -> Vec<(String, String, Vec<String>)> {
    let mut changed = Vec::new();
    for provider in providers {
        let uses_global = contains_global_ref(&provider.base_url)
            || provider
                .custom_balance
                .as_ref()
                .is_some_and(|cb| contains_global_ref(&cb.url));
        if !uses_global {
            continue;
        }
        let prev = provider_resolved_hosts(provider, before);
        let next = provider_resolved_hosts(provider, after);
        let added: Vec<String> = next.difference(&prev).cloned().collect();
        if !added.is_empty() {
            changed.push((provider.id.clone(), provider.name.clone(), added));
        }
    }
    changed
}

fn changed_global_keys(before: &VariableScopes, after: &VariableScopes) -> BTreeSet<String> {
    let prev = before.merged_plain_variables();
    let next = after.merged_plain_variables();
    let mut diff = BTreeSet::new();
    for (k, v) in &prev {
        if next.get(k) != Some(v) {
            diff.insert(k.clone());
        }
    }
    for (k, v) in &next {
        if prev.get(k) != Some(v) {
            diff.insert(k.clone());
        }
    }
    diff
}

fn stale_mcp_servers_for_change(
    store: &WorkspaceStore,
    changed_keys: &BTreeSet<String>,
    network_changed: bool,
) -> Vec<String> {
    let Ok(servers) = store.list_agent_mcp_servers() else {
        return Vec::new();
    };
    servers
        .into_iter()
        .filter(|server| {
            let refs = mcp_transport_global_refs(&server.transport);
            let key_hit = refs.iter().any(|key| changed_keys.contains(key));
            let net_hit = network_changed
                && matches!(
                    server.transport,
                    crate::agent::mcp::McpTransportConfig::Http { .. }
                );
            key_hit || net_hit
        })
        .map(|server| server.id)
        .collect()
}

fn sync_runtime_after_global_change(
    state: &AppState,
    active_profile: Option<GlobalProfile>,
    reset_provider_ids: &[String],
    stale_mcp_ids: &[String],
    source: &str,
) {
    let active_id = active_profile.as_ref().map(|p| p.id.as_str().to_owned());
    state.llm.set_active_profile(active_profile);
    state.llm.touch();
    state.agent.mcp.set_network(state.effective_llm_network());
    if !stale_mcp_ids.is_empty() {
        state.agent.mcp.mark_stale_if_running(stale_mcp_ids);
    }
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::GlobalContextChanged {
        active_profile_id: active_id,
        source: source.to_owned(),
    });
    if !reset_provider_ids.is_empty() {
        state.llm.emit(LlmEvent::ProvidersChanged);
        for provider_id in reset_provider_ids {
            state.llm.emit(LlmEvent::KeysChanged {
                provider_id: provider_id.clone(),
            });
        }
    }
}

/// Returns the full app-global context snapshot (profiles, active profile, Global Vault + impact,
/// effective proxy & CA bundle summary).
pub fn global_context_get_impl(state: &AppState) -> Result<GlobalContextSnapshotDto, AppError> {
    let store = state.store();
    let profiles = store.list_global_profiles().map_err(command_error)?;
    let active = profiles.iter().find(|p| p.is_active).cloned();
    let app_globals_vars = store.list_app_global_variables().map_err(command_error)?;
    let references = scan_global_references(&store)?;
    drop(store);

    let settings = state.settings();
    let effective = EffectiveNetworkConfig::resolve(&settings.network, active.as_ref());
    let active_dto = active.as_ref().map(GlobalProfileDto::from);
    let profile_dtos = profiles.iter().map(GlobalProfileDto::from).collect();
    let app_globals = AppGlobalsDto {
        variables: redact_variables("app_global", &app_globals_vars),
        revision: app_globals_revision(&app_globals_vars),
        references,
    };

    Ok(GlobalContextSnapshotDto {
        profiles: profile_dtos,
        active_profile: active_dto,
        app_globals,
        effective_proxy: spanbay_base::proxy_url::mask(&effective.proxy_url),
        effective_ca_bundle: effective.ca_bundle_path,
    })
}

/// Lists all app-global profiles (secrets redacted).
pub fn global_profile_list_impl(state: &AppState) -> Result<Vec<GlobalProfileDto>, AppError> {
    let store = state.store();
    let profiles = store.list_global_profiles().map_err(command_error)?;
    Ok(profiles.iter().map(GlobalProfileDto::from).collect())
}

/// Returns the app-global shared variables & secrets with live reference impact counts.
pub fn app_globals_get_impl(state: &AppState) -> Result<AppGlobalsDto, AppError> {
    let store = state.store();
    let variables = store.list_app_global_variables().map_err(command_error)?;
    let references = scan_global_references(&store)?;
    Ok(AppGlobalsDto {
        revision: app_globals_revision(&variables),
        variables: redact_variables("app_global", &variables),
        references,
    })
}

/// Returns reference impact for the specified keys (or all referenced keys when empty).
pub fn global_key_impact_impl(
    state: &AppState,
    keys: &[String],
) -> Result<BTreeMap<String, GlobalKeyUsageDto>, AppError> {
    let store = state.store();
    let mut refs = scan_global_references(&store)?;
    if !keys.is_empty() {
        let wanted: BTreeSet<&str> = keys.iter().map(String::as_str).collect();
        refs.retain(|k, _| wanted.contains(k.as_str()));
    }
    Ok(refs)
}

/// Creates or updates a global profile. If the profile is (or becomes) active and alters any
/// provider's resolved host without `confirm_host_change`, refuses with
/// [`ErrorCode::HostChangeNeedsConfirm`].
pub fn global_profile_save_impl(
    state: &AppState,
    input: SaveGlobalProfileInput,
) -> Result<GlobalProfileDto, AppError> {
    validate_profile_network(&input)?;
    let id = if input.id.trim().is_empty() {
        new_entity_id("prof")
    } else {
        input.id.trim().to_owned()
    };
    let mut profile = GlobalProfile::new(&id, &input.name).map_err(command_error)?;
    profile.color = input.color;
    profile.is_active = input.is_active;
    profile.proxy_mode = input.proxy_mode;
    profile.proxy_url = input.proxy_url.trim().to_owned();
    profile.no_proxy = input.no_proxy;
    profile.ca_bundle_path = input
        .ca_bundle_path
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    profile.verify_tls = input.verify_tls;
    profile.position = input.position;

    let (saved_dto, active_after, reset_ids, stale_mcp) = {
        let store = state.store();
        let stored = store.get_global_profile(&id).map_err(command_error)?;
        if let Some(base) = input.base_revision.as_deref() {
            let current = stored.as_ref().map(global_profile_revision);
            ensure_revision(current.as_deref(), base, "global profile")?;
        }
        if store
            .global_profile_name_taken(&profile.name, &id)
            .map_err(command_error)?
        {
            return Err(AppError::validation(format!(
                "A global profile named {} already exists",
                profile.name
            )));
        }
        let stored_vars = stored.as_ref().map_or(&[][..], |p| &p.variables);
        profile.variables = variables_from_rows(input.variables, &id, stored_vars)?;

        let before_active = store.active_global_profile().map_err(command_error)?;
        let app_globals = store.list_app_global_variables().map_err(command_error)?;
        let before_scopes = global_scopes(
            before_active
                .as_ref()
                .map(|p| p.variables.clone())
                .unwrap_or_default(),
            app_globals.clone(),
        );
        let after_active_vars = if profile.is_active {
            profile.variables.clone()
        } else if before_active.as_ref().is_some_and(|p| p.id.as_str() == id) {
            Vec::new()
        } else {
            before_active
                .as_ref()
                .map(|p| p.variables.clone())
                .unwrap_or_default()
        };
        let after_scopes = global_scopes(after_active_vars, app_globals);
        let providers = llm_store::list_providers(store.connection())?;
        let host_changes = affected_provider_hosts(&providers, &before_scopes, &after_scopes);
        if !host_changes.is_empty() && !input.confirm_host_change {
            let names: Vec<String> = host_changes
                .iter()
                .map(|(_, name, hosts)| format!("{name} -> {}", hosts.join(", ")))
                .collect();
            return Err(AppError::conflict(format!(
                "This global profile change moves AI providers to new hosts ({}): confirm to continue",
                names.join("; ")
            ))
            .coded(ErrorCode::HostChangeNeedsConfirm, names.join(";")));
        }

        store.save_global_profile(&profile).map_err(command_error)?;
        let now = current_time_ms();
        let mut reset_ids = Vec::new();
        for (pid, _, _) in &host_changes {
            llm_store::forget_provider_old_host(store.connection(), pid, now)?;
            reset_ids.push(pid.clone());
        }
        let reloaded = store
            .get_global_profile(&id)
            .map_err(command_error)?
            .ok_or_else(|| AppError::internal("global profile vanished after save"))?;
        let active_after = store.active_global_profile().map_err(command_error)?;
        let changed_keys = changed_global_keys(&before_scopes, &after_scopes);
        let net_changed = before_active.as_ref().map(|p| {
            (
                p.id.as_str(),
                p.proxy_mode,
                p.proxy_url.as_str(),
                p.no_proxy.as_ref(),
                p.ca_bundle_path.as_deref(),
            )
        }) != active_after.as_ref().map(|p| {
            (
                p.id.as_str(),
                p.proxy_mode,
                p.proxy_url.as_str(),
                p.no_proxy.as_ref(),
                p.ca_bundle_path.as_deref(),
            )
        });
        let stale_mcp = stale_mcp_servers_for_change(&store, &changed_keys, net_changed);
        (
            GlobalProfileDto::from(&reloaded),
            active_after,
            reset_ids,
            stale_mcp,
        )
    };

    sync_runtime_after_global_change(state, active_after, &reset_ids, &stale_mcp, "ui");
    Ok(saved_dto)
}

/// Switches the active global profile (`None` deactivates all profiles, reverting to base Settings
/// + Global Vault). Checks provider host-change confirmation before committing.
pub fn global_profile_activate_impl(
    state: &AppState,
    profile_id: Option<String>,
    confirm_host_change: bool,
) -> Result<Option<GlobalProfileDto>, AppError> {
    let target_id = profile_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);

    let (active_after, reset_ids, stale_mcp) = {
        let store = state.store();
        let before_active = store.active_global_profile().map_err(command_error)?;
        let next_profile = match target_id.as_deref() {
            Some(id) => Some(
                store
                    .get_global_profile(id)
                    .map_err(command_error)?
                    .ok_or_else(|| AppError::not_found(format!("global profile {id} not found")))?,
            ),
            None => None,
        };
        let app_globals = store.list_app_global_variables().map_err(command_error)?;
        let before_scopes = global_scopes(
            before_active
                .as_ref()
                .map(|p| p.variables.clone())
                .unwrap_or_default(),
            app_globals.clone(),
        );
        let after_scopes = global_scopes(
            next_profile
                .as_ref()
                .map(|p| p.variables.clone())
                .unwrap_or_default(),
            app_globals,
        );
        let providers = llm_store::list_providers(store.connection())?;
        let host_changes = affected_provider_hosts(&providers, &before_scopes, &after_scopes);
        if !host_changes.is_empty() && !confirm_host_change {
            let names: Vec<String> = host_changes
                .iter()
                .map(|(_, name, hosts)| format!("{name} -> {}", hosts.join(", ")))
                .collect();
            return Err(AppError::conflict(format!(
                "Switching to this profile moves AI providers to new hosts ({}): confirm to continue",
                names.join("; ")
            ))
            .coded(ErrorCode::HostChangeNeedsConfirm, names.join(";")));
        }

        let active_after = store
            .set_active_global_profile(target_id.as_deref())
            .map_err(command_error)?;
        let now = current_time_ms();
        let mut reset_ids = Vec::new();
        for (pid, _, _) in &host_changes {
            llm_store::forget_provider_old_host(store.connection(), pid, now)?;
            reset_ids.push(pid.clone());
        }
        let changed_keys = changed_global_keys(&before_scopes, &after_scopes);
        let net_changed = before_active.as_ref().map(|p| p.id.as_str())
            != active_after.as_ref().map(|p| p.id.as_str());
        let stale_mcp = stale_mcp_servers_for_change(&store, &changed_keys, net_changed);
        (active_after, reset_ids, stale_mcp)
    };

    let dto = active_after.as_ref().map(GlobalProfileDto::from);
    sync_runtime_after_global_change(state, active_after, &reset_ids, &stale_mcp, "ui");
    Ok(dto)
}

/// Deletes a global profile and all of its secrets.
pub fn global_profile_delete_impl(
    state: &AppState,
    profile_id: String,
    confirm_host_change: bool,
) -> Result<(), AppError> {
    let (active_after, reset_ids, stale_mcp) = {
        let store = state.store();
        let Some(existing) = store
            .get_global_profile(&profile_id)
            .map_err(command_error)?
        else {
            return Err(AppError::not_found(format!(
                "global profile {profile_id} not found"
            )));
        };
        let app_globals = store.list_app_global_variables().map_err(command_error)?;
        let before_scopes = global_scopes(
            if existing.is_active {
                existing.variables.clone()
            } else {
                store
                    .active_global_profile()
                    .map_err(command_error)?
                    .map(|p| p.variables)
                    .unwrap_or_default()
            },
            app_globals.clone(),
        );
        let after_scopes = if existing.is_active {
            global_scopes(Vec::new(), app_globals)
        } else {
            before_scopes.clone()
        };
        let providers = llm_store::list_providers(store.connection())?;
        let host_changes = affected_provider_hosts(&providers, &before_scopes, &after_scopes);
        if !host_changes.is_empty() && !confirm_host_change {
            let names: Vec<String> = host_changes
                .iter()
                .map(|(_, name, hosts)| format!("{name} -> {}", hosts.join(", ")))
                .collect();
            return Err(AppError::conflict(format!(
                "Deleting this active profile moves AI providers to new hosts ({}): confirm to continue",
                names.join("; ")
            ))
            .coded(ErrorCode::HostChangeNeedsConfirm, names.join(";")));
        }

        store
            .delete_global_profile(&profile_id)
            .map_err(command_error)?;
        let now = current_time_ms();
        let mut reset_ids = Vec::new();
        for (pid, _, _) in &host_changes {
            llm_store::forget_provider_old_host(store.connection(), pid, now)?;
            reset_ids.push(pid.clone());
        }
        let active_after = store.active_global_profile().map_err(command_error)?;
        let changed_keys = changed_global_keys(&before_scopes, &after_scopes);
        let stale_mcp = stale_mcp_servers_for_change(&store, &changed_keys, existing.is_active);
        (active_after, reset_ids, stale_mcp)
    };

    sync_runtime_after_global_change(state, active_after, &reset_ids, &stale_mcp, "ui");
    Ok(())
}

/// Replaces the app-global shared variables & secrets (Global Vault). Checks optimistic revision
/// and provider host-change confirmation before committing.
pub fn app_globals_save_impl(
    state: &AppState,
    input: SaveAppGlobalsInput,
) -> Result<AppGlobalsDto, AppError> {
    let (dto, active_after, reset_ids, stale_mcp) = {
        let store = state.store();
        let stored = store.list_app_global_variables().map_err(command_error)?;
        if let Some(base) = input.base_revision.as_deref() {
            let current = app_globals_revision(&stored);
            ensure_revision(Some(current.as_str()), base, "global vault")?;
        }
        let next_vars = variables_from_rows(input.variables, "app_global", &stored)?;
        let active = store.active_global_profile().map_err(command_error)?;
        let active_vars = active
            .as_ref()
            .map(|p| p.variables.clone())
            .unwrap_or_default();
        let before_scopes = global_scopes(active_vars.clone(), stored);
        let after_scopes = global_scopes(active_vars, next_vars.clone());
        let providers = llm_store::list_providers(store.connection())?;
        let host_changes = affected_provider_hosts(&providers, &before_scopes, &after_scopes);
        if !host_changes.is_empty() && !input.confirm_host_change {
            let names: Vec<String> = host_changes
                .iter()
                .map(|(_, name, hosts)| format!("{name} -> {}", hosts.join(", ")))
                .collect();
            return Err(AppError::conflict(format!(
                "This Global Vault change moves AI providers to new hosts ({}): confirm to continue",
                names.join("; ")
            ))
            .coded(ErrorCode::HostChangeNeedsConfirm, names.join(";")));
        }

        store
            .save_app_global_variables(&next_vars)
            .map_err(command_error)?;
        let now = current_time_ms();
        let mut reset_ids = Vec::new();
        for (pid, _, _) in &host_changes {
            llm_store::forget_provider_old_host(store.connection(), pid, now)?;
            reset_ids.push(pid.clone());
        }
        let saved = store.list_app_global_variables().map_err(command_error)?;
        let references = scan_global_references(&store)?;
        let changed_keys = changed_global_keys(&before_scopes, &after_scopes);
        let stale_mcp = stale_mcp_servers_for_change(&store, &changed_keys, false);
        let dto = AppGlobalsDto {
            revision: app_globals_revision(&saved),
            variables: redact_variables("app_global", &saved),
            references,
        };
        (dto, active, reset_ids, stale_mcp)
    };

    sync_runtime_after_global_change(state, active_after, &reset_ids, &stale_mcp, "ui");
    Ok(dto)
}

/// Copies a secret variable from Global Vault (`profile_id == None`) or a Global Profile directly
/// to the system clipboard callback `write`, never returning plaintext in a DTO.
pub fn app_global_secret_copy_impl(
    state: &AppState,
    profile_id: Option<&str>,
    variable_id: &str,
    write: impl FnOnce(&str) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let value = {
        let store = state.store();
        let (owner, variables) = match profile_id {
            Some(id) => {
                let profile = store
                    .get_global_profile(id)
                    .map_err(command_error)?
                    .ok_or_else(|| AppError::not_found(format!("global profile {id} not found")))?;
                (id.to_owned(), profile.variables)
            }
            None => (
                "app_global".to_owned(),
                store.list_app_global_variables().map_err(command_error)?,
            ),
        };
        variables
            .into_iter()
            .find(|v| v.is_secret && effective_variable_id(&owner, v) == variable_id)
            .and_then(|v| v.value)
            .filter(|v| !v.is_empty())
    };
    let value = value.ok_or_else(|| AppError::not_found("no stored secret with this id"))?;
    write(&value)
}

/// Notifies subscribers that global context changed (called by sync import as well).
pub fn notify_global_context_changed(state: &AppState, source: &str) {
    let active = state.store().active_global_profile().ok().flatten();
    let active_id = active.as_ref().map(|p| p.id.as_str().to_owned());
    state.llm.set_active_profile(active);
    state.llm.touch();
    state.agent.mcp.set_network(state.effective_llm_network());
    state.llm.emit(LlmEvent::GlobalContextChanged {
        active_profile_id: active_id,
        source: source.to_owned(),
    });
}

/// Resolves current app-global scopes from `state` (used by MCP and quick inspections).
pub fn current_global_scopes(state: &AppState) -> Result<VariableScopes, AppError> {
    let store = state.store();
    resolve_global_scopes_on(store.connection()).map_err(command_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        EnvironmentVariableInput, SaveEnvironmentInput, environment_save_impl,
        workspace_create_impl,
    };
    use crate::llm::store::{ProviderKey, SaveProviderOptions};
    use crate::llm::wire::{AuthStyle, EndpointUrlMode, Protocol, ProviderEndpoint};
    use crate::workspace::models::Request;

    fn var(key: &str, value: &str, is_secret: bool) -> EnvironmentVariableInput {
        EnvironmentVariableInput {
            id: None,
            key: key.to_owned(),
            value: Some(value.to_owned()),
            local_value: None,
            is_secret,
            enabled: true,
            note: String::new(),
        }
    }

    #[test]
    fn global_profile_lifecycle_and_tls_invariant_for_llm() {
        let state = AppState::open_in_memory().unwrap();
        let saved = global_profile_save_impl(
            &state,
            SaveGlobalProfileInput {
                id: String::new(),
                name: "Debug Proxy".into(),
                color: EnvColor::Amber,
                is_active: true,
                proxy_mode: ProfileProxyMode::Custom,
                proxy_url: "http://alice:topsecret@127.0.0.1:8888".into(),
                no_proxy: Some(vec!["localhost".into()]),
                ca_bundle_path: None,
                verify_tls: Some(false),
                variables: vec![var("REGION", "corp-us", false)],
                position: 0,
                base_revision: None,
                confirm_host_change: false,
            },
        )
        .unwrap();

        assert!(saved.is_active);
        assert_eq!(saved.color, EnvColor::Amber);
        // Proxy password must be masked in DTO.
        assert!(
            !saved.proxy_url.contains("topsecret"),
            "{}",
            saved.proxy_url
        );

        // API network honors verify_tls = false; LLM/MCP network ALWAYS keeps verify_tls = true.
        let api_net = state.effective_api_network();
        assert!(!api_net.verify_tls);
        assert!(api_net.proxy_url.contains("127.0.0.1:8888"));
        let llm_net = state.effective_llm_network();
        assert!(llm_net.verify_tls);
        assert!(llm_net.proxy_url.contains("127.0.0.1:8888"));

        // Deactivating restores system proxy default.
        let active_after = global_profile_activate_impl(&state, None, false).unwrap();
        assert!(active_after.is_none());
        assert_eq!(state.effective_api_network().proxy_url, "");
    }

    #[test]
    fn global_vault_refs_secret_copy_and_provider_host_change_gate() {
        let state = AppState::open_in_memory().unwrap();
        workspace_create_impl(&state, "ws1".into(), "Main".into()).unwrap();

        let vault = app_globals_save_impl(
            &state,
            SaveAppGlobalsInput {
                variables: vec![
                    var("RELAY_HOST", "relay-a.example.com", false),
                    var("SHARED_KEY", "sk-shared-99999", true),
                ],
                base_revision: None,
                confirm_host_change: false,
            },
        )
        .unwrap();
        // Secret plaintext never appears in DTO; direct copy works.
        let secret_dto = vault
            .variables
            .iter()
            .find(|v| v.key == "SHARED_KEY")
            .unwrap();
        assert!(secret_dto.value.is_none());
        assert!(secret_dto.has_secret);
        let mut copied = String::new();
        app_global_secret_copy_impl(&state, None, &secret_dto.id, |plain| {
            copied = plain.to_owned();
            Ok(())
        })
        .unwrap();
        assert_eq!(copied, "sk-shared-99999");

        // Save a provider referencing {{global.RELAY_HOST}} and {{global.SHARED_KEY}}, plus a request.
        {
            let store = state.store();
            let provider = Provider {
                id: "relay".into(),
                name: "Corp Relay".into(),
                category: "custom".into(),
                base_url: "https://{{global.RELAY_HOST}}/v1".into(),
                auth: AuthStyle::Bearer,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".into(),
                    auth: None,
                    url_mode: EndpointUrlMode::default(),
                    enabled: true,
                }],
                ..Provider::default()
            };
            llm_store::save_provider_with(
                store.connection(),
                &provider,
                SaveProviderOptions::default(),
                100,
            )
            .unwrap();
            let key = ProviderKey {
                id: "k1".into(),
                provider_id: "relay".into(),
                name: "Shared".into(),
                enabled: true,
                ..ProviderKey::default()
            };
            llm_store::save_key(store.connection(), &key, Some("{{global.SHARED_KEY}}"), 100)
                .unwrap();

            let req =
                Request::new("req1", "ws1", "Ping", "https://{{global.RELAY_HOST}}/ping").unwrap();
            store.save_request(&req).unwrap();
        }

        // Reference impact scan reports both provider and saved request.
        let snap = global_context_get_impl(&state).unwrap();
        let host_usage = snap.app_globals.references.get("RELAY_HOST").unwrap();
        assert_eq!(host_usage.providers.len(), 1);
        assert_eq!(host_usage.requests.len(), 1);
        let key_usage = snap.app_globals.references.get("SHARED_KEY").unwrap();
        assert_eq!(key_usage.providers.len(), 1);

        // Moving RELAY_HOST to a new host without confirmation must be rejected.
        let blocked = app_globals_save_impl(
            &state,
            SaveAppGlobalsInput {
                variables: vec![
                    var("RELAY_HOST", "relay-b.example.com", false),
                    var("SHARED_KEY", "", true),
                ],
                base_revision: Some(snap.app_globals.revision.clone()),
                confirm_host_change: false,
            },
        );
        assert_eq!(
            blocked.unwrap_err().code(),
            Some(ErrorCode::HostChangeNeedsConfirm)
        );

        // Confirming moves the host and disables provider keys for safety.
        app_globals_save_impl(
            &state,
            SaveAppGlobalsInput {
                variables: vec![
                    var("RELAY_HOST", "relay-b.example.com", false),
                    var("SHARED_KEY", "", true),
                ],
                base_revision: Some(snap.app_globals.revision),
                confirm_host_change: true,
            },
        )
        .unwrap();
        let keys = llm_store::list_keys(state.store().connection(), Some("relay")).unwrap();
        assert!(!keys[0].enabled, "host move must disable provider keys");
    }

    #[test]
    fn seven_layer_scopes_and_local_override_precedence() {
        let state = AppState::open_in_memory().unwrap();
        workspace_create_impl(&state, "ws1".into(), "Main".into()).unwrap();

        app_globals_save_impl(
            &state,
            SaveAppGlobalsInput {
                variables: vec![
                    var("HOST", "vault.example.com", false),
                    var("TIER", "vault", false),
                ],
                base_revision: None,
                confirm_host_change: false,
            },
        )
        .unwrap();
        global_profile_save_impl(
            &state,
            SaveGlobalProfileInput {
                id: "prof_office".into(),
                name: "Office".into(),
                color: EnvColor::Blue,
                is_active: true,
                proxy_mode: ProfileProxyMode::Inherit,
                proxy_url: String::new(),
                no_proxy: None,
                ca_bundle_path: None,
                verify_tls: None,
                variables: vec![var("TIER", "profile", false)],
                position: 0,
                base_revision: None,
                confirm_host_change: false,
            },
        )
        .unwrap();
        environment_save_impl(
            &state,
            SaveEnvironmentInput {
                id: "env_dev".into(),
                workspace_id: "ws1".into(),
                name: "Dev".into(),
                color: Some(EnvColor::Green),
                proxy_url: Some("http://127.0.0.1:9090".into()),
                variables: vec![EnvironmentVariableInput {
                    id: None,
                    key: "TIER".into(),
                    value: Some("env-shared".into()),
                    local_value: Some("env-local-override".into()),
                    is_secret: false,
                    enabled: true,
                    note: String::new(),
                }],
                confirm_before_send: None,
                confirm_safe_methods: None,
                declared_hosts: None,
                base_revision: None,
            },
        )
        .unwrap();

        let global = current_global_scopes(&state).unwrap();
        assert_eq!(
            spanbay_model::variables::resolve_global_template(
                "{{global.HOST}}/{{global.TIER}}",
                &global
            )
            .unwrap(),
            "vault.example.com/profile"
        );
        let ws1 = crate::workspace::WorkspaceId::new("ws1").unwrap();
        let env_dev = crate::workspace::EnvironmentId::new("env_dev").unwrap();
        let env = state
            .store()
            .get_environment(&ws1, &env_dev)
            .unwrap()
            .unwrap();
        assert_eq!(env.color, EnvColor::Green);
        assert_eq!(env.proxy_url, "http://127.0.0.1:9090");
        assert_eq!(
            env.variables[0].effective_value(),
            Some("env-local-override")
        );
    }
}
