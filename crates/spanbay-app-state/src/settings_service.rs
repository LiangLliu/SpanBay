//! Global settings use-cases: read, patch, reset, the search keys the settings point at,
//! subscribe.
//!
//! Single responsibility: tie the in-memory [`SettingsHub`](spanbay_model::settings::SettingsHub) to the
//! `app_settings` rows and the `ai.search.*` secrets. An update validates first, persists second and
//! only then swaps the snapshot and notifies subscribers, so a failed write never leaves readers
//! on unsaved values. The search keys live in the secret store; the settings keep only masked
//! hints, which [`settings_secret_set_impl`] (and nothing else) writes.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use spanbay_base::error::AppError;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_base::proxy_url;
use spanbay_base::secrets::{SEARCH_BRAVE, SEARCH_TAVILY, SecretHint};
use spanbay_base::time;
use spanbay_model::StoredSetting;
use spanbay_model::credentials::SETTINGS_PASSWORD_SECRET;
use spanbay_model::events::EventSink;
use spanbay_model::settings::{
    NetworkSettings, SETTINGS_VERSION, Settings, SettingsEvent, SettingsHub, SettingsSection,
    put_path, remove_path,
};
use spanbay_store::workspace::ProxyPasswordWrite;
use spanbay_store::{StorageError, workspace, write};
use spanbay_workbench::mock::MockServerManager;

use crate::AppState;
use crate::mcp_stale::stale_mcp_servers_for_change;

use spanbay_model::settings::policy::{SettingsSecret, local_only_fields};

mod role_checks;
pub use role_checks::{load_routing_facts, role_kind_of};

#[cfg(test)]
mod registry_tests;

/// Reads the stored settings and returns the hub. Called once while the state is built.
pub(super) fn load_settings(
    store: &spanbay_store::DbConnection,
) -> Result<SettingsHub, StorageError> {
    let mut settings = Settings::from_rows(&workspace::list_app_settings(store)?);
    // The stored row holds the proxy URL masked; the password comes from the secret store.
    let url = settings.network.proxy_url.clone();
    if proxy_url::split(&url).is_masked
        && let Some(password) = spanbay_store::secrets::get(store, SETTINGS_PASSWORD_SECRET)?
    {
        settings.network.proxy_url = proxy_url::restore(&url, &password);
    }
    Ok(SettingsHub::new(settings))
}

/// Pushes the settings the mock server manager owns (log capacity, extra allowed hosts) into it.
pub(super) fn apply_to_mocks(mocks: &MockServerManager, settings: &Settings) {
    mocks.set_log_capacity(settings.mock.log_capacity as usize);
    mocks.set_extra_allowed_hosts(settings.mock.extra_allowed_hosts.clone());
}

fn stored_section(section: SettingsSection, settings: &Settings) -> StoredSetting {
    StoredSetting {
        section: section.as_str().to_owned(),
        version: SETTINGS_VERSION,
        value_json: settings.section_value(section).to_string(),
    }
}

const NO_PROXY_PASSWORD: &str =
    "network.proxy_url has no stored password: type the proxy URL again";

/// The proxy password change that goes with a settings write, applied in its transaction.
enum ProxyPasswordChange {
    /// The URL did not change, or it carries the mask and the stored password stays.
    Keep,
    /// The URL carries a typed (or Undo-recovered) password: store it.
    Put(String),
    /// The URL has no password any more: delete the stored one, keeping the cleared one (masked
    /// URL, password) for the Undo of this write once it is stored.
    Delete(Option<(String, String)>),
}

impl ProxyPasswordChange {
    fn write(&self) -> ProxyPasswordWrite<'_> {
        match self {
            Self::Keep => ProxyPasswordWrite::Keep,
            Self::Put(password) => ProxyPasswordWrite::Put(password),
            Self::Delete(_) => ProxyPasswordWrite::Delete,
        }
    }
}

/// Joins the proxy password with `next.network.proxy_url` after a change and returns what the
/// write must do to the stored password: a URL with a typed password stores it, one that carries
/// the mask (the page sent back what it was shown) gets the stored password, one without a
/// password clears it. Writes nothing; the secret store is read with no connection held.
fn settle_proxy_password(
    state: &AppState,
    next: &mut Settings,
) -> Result<ProxyPasswordChange, AppError> {
    let current = state.settings();
    if next.network.proxy_url == current.network.proxy_url {
        return Ok(ProxyPasswordChange::Keep);
    }
    let url = next.network.proxy_url.clone();
    let split = proxy_url::split(&url);
    if let Some(password) = split.password {
        return Ok(ProxyPasswordChange::Put(password));
    }
    if split.is_masked {
        let (password, change) = match state.secrets().get(SETTINGS_PASSWORD_SECRET)? {
            Some(password) => (password, ProxyPasswordChange::Keep),
            // The Undo of a row, section or page restore sends back the masked URL it was shown,
            // after the reset deleted the password: the same URL gets it back within the window.
            None => {
                let password = state
                    .settings_undo
                    .take_cleared_proxy(&url)
                    .ok_or_else(|| AppError::validation(NO_PROXY_PASSWORD))?;
                (password.clone(), ProxyPasswordChange::Put(password))
            }
        };
        next.network.proxy_url = proxy_url::restore(&url, &password);
        return Ok(change);
    }
    let cleared = proxy_url::split(&current.network.proxy_url);
    Ok(ProxyPasswordChange::Delete(
        cleared.password.map(|password| (cleared.masked, password)),
    ))
}

/// How long the Undo of a reset-all stays available.
const RESET_UNDO_WINDOW: Duration = Duration::from_secs(60);

/// The settings before the last reset-all, kept in memory only, plus a counter of every settings
/// write (updates, resets, secret hints, sync imports) so an Undo can tell whether anything wrote
/// after the reset.
#[derive(Default)]
pub(crate) struct ResetUndoStore {
    writes: AtomicU64,
    last: Mutex<Option<ResetSnapshot>>,
    /// The proxy password the last write without one deleted, for the Undo of that write.
    cleared_proxy: Mutex<Option<ClearedProxy>>,
}

struct ResetSnapshot {
    before: Settings,
    /// The write count right after the reset.
    writes: u64,
    at: Instant,
}

struct ClearedProxy {
    /// The URL as the page was shown it (password masked): only this URL gets the password back.
    masked: String,
    password: String,
    at: Instant,
}

impl ResetUndoStore {
    fn keep_cleared_proxy(&self, masked: String, password: String) {
        *self
            .cleared_proxy
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(ClearedProxy {
            masked,
            password,
            at: Instant::now(),
        });
    }

    /// The password cleared from `masked` within the Undo window; it is handed out once.
    fn take_cleared_proxy(&self, masked: &str) -> Option<String> {
        let cleared = self
            .cleared_proxy
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        (cleared.masked == masked && cleared.at.elapsed() <= RESET_UNDO_WINDOW)
            .then_some(cleared.password)
    }
}

/// Stores `next` as the new state of every section in `sections` in one transaction (with the
/// proxy password it implies), then publishes it.
fn commit_many(
    state: &AppState,
    mut next: Settings,
    sections: &[SettingsSection],
) -> Result<Settings, AppError> {
    let proxy_password = settle_proxy_password(state, &mut next)?;
    let network_before = sections
        .contains(&SettingsSection::Network)
        .then(|| state.effective_llm_network());
    {
        let store = state.db().conn()?;
        let rows: Vec<StoredSetting> = sections
            .iter()
            .map(|&section| stored_section(section, &next))
            .collect();
        write(&store, |tx| {
            workspace::save_app_settings(tx, &rows, proxy_password.write(), time::now_ms())
        })?;
    }
    if let ProxyPasswordChange::Delete(Some((masked, password))) = proxy_password {
        state.settings_undo.keep_cleared_proxy(masked, password);
    }
    apply_to_mocks(&state.mocks, &next);
    state.settings_undo.writes.fetch_add(1, Ordering::SeqCst);
    let mut published = next.clone();
    for &section in sections {
        published = (*state.settings.publish(section, next.clone())).clone();
    }
    if let Some(before) = network_before {
        apply_network_to_mcp(state, &before);
    }
    if sections.contains(&SettingsSection::Ai) && published.ai.providers.catalog_auto_refresh {
        state.llm.services.catalog_wake.notify_one();
    }
    if sections != [SettingsSection::Sync] {
        state.sync.notify_changed();
    }
    Ok(published)
}

/// Hands the effective outbound network to the MCP manager after a `network` write. Running
/// servers took the proxy and CA bundle when they started, so when those changed against
/// `before` every running server is marked for a restart.
fn apply_network_to_mcp(state: &AppState, before: &NetworkSettings) {
    let after = state.effective_llm_network();
    let changed = (&before.proxy_url, &before.no_proxy, &before.ca_bundle_path)
        != (&after.proxy_url, &after.no_proxy, &after.ca_bundle_path);
    state.agent.mcp.set_network(after);
    if !changed {
        return;
    }
    match state.db().conn() {
        Ok(store) => state
            .agent
            .mcp
            .mark_stale_if_running(&stale_mcp_servers_for_change(
                &store,
                &BTreeSet::new(),
                true,
            )),
        Err(error) => log_line(
            LogLevel::Warn,
            "settings",
            &format!("could not mark MCP servers for a restart after a network change: {error}"),
        ),
    }
}

/// Stores `next` as the new state of `section`, then publishes it.
fn commit(
    state: &AppState,
    section: SettingsSection,
    next: Settings,
) -> Result<Settings, AppError> {
    commit_many(state, next, &[section])
}

/// The current settings of every section.
#[must_use]
pub fn settings_get_impl(state: &AppState) -> Settings {
    (*state.settings()).clone()
}

/// Merge-patches one section (RFC 7396: nested objects merge, `null` removes a key so it reads
/// as its default) and returns all settings. Fails with a validation error naming the field,
/// leaving the stored settings untouched.
pub fn settings_update_impl(
    state: &AppState,
    section: SettingsSection,
    patch: &Value,
) -> Result<Settings, AppError> {
    let _updating = state.settings.lock_updates();
    let next = state.settings().patched(section, patch)?;
    if section == SettingsSection::Ai {
        // Cross-checks settings validation cannot make: LAN serving needs a token and a client;
        // a sub-agent role's new model must exist and be able to do the role's job; a changed
        // agent fallback chain must list existing chat models.
        spanbay_llm::llm::gateway::GatewayManager::validate_lan(&state.llm, &next.ai.gateway)?;
        let current = state.settings();
        role_checks::check_role_models(
            state,
            &current.ai.agent.role_models,
            &next.ai.agent.role_models,
        )?;
        role_checks::check_agent_fallbacks(
            state,
            &current.ai.agent.fallbacks,
            &next.ai.agent.fallbacks,
        )?;
    }
    commit(state, section, next)
}

/// Replaces one section with `value` (fields it lacks take their defaults), validated like an
/// update; used by config sync, where the file is the whole section.
pub fn settings_replace_section_impl(
    state: &AppState,
    section: SettingsSection,
    value: &Value,
) -> Result<Settings, AppError> {
    let _updating = state.settings.lock_updates();
    let current = state.settings();
    let mut value = value.clone();
    keep_local_fields(&current, section, &mut value);
    let next = current.with_section_value(section, &value)?;
    if section == SettingsSection::Ai {
        // Cross-checks settings validation cannot make: LAN serving needs a token and a client.
        spanbay_llm::llm::gateway::GatewayManager::validate_lan(&state.llm, &next.ai.gateway)?;
    }
    commit(state, section, next)
}

/// Longest secret value accepted, in bytes.
const MAX_SECRET_BYTES: usize = 4096;

/// Stores `value` as `secret` (an empty value deletes it), updates the matching key hint through
/// the normal commit path so subscribers hear about it, and returns the stored hint (empty
/// `has_secret: false` after a delete).
///
/// # Errors
/// A validation error for a value that is too long or holds control characters.
pub fn settings_secret_set_impl(
    state: &AppState,
    secret: SettingsSecret,
    value: &str,
) -> Result<SecretHint, AppError> {
    let value = value.trim();
    if value.len() > MAX_SECRET_BYTES || value.chars().any(char::is_control) {
        return Err(AppError::validation(
            "a secret must be at most 4096 bytes without control characters",
        ));
    }
    let _updating = state.settings.lock_updates();
    let secret_ref = match secret {
        SettingsSecret::SearchTavily => SEARCH_TAVILY,
        SettingsSecret::SearchBrave => SEARCH_BRAVE,
    };
    let hint = if value.is_empty() {
        state.secrets().delete(secret_ref)?;
        SecretHint {
            secret_ref: secret_ref.to_owned(),
            has_secret: false,
            hint: String::new(),
            updated_at_ms: 0,
        }
    } else {
        state.secrets().put(secret_ref, value)?
    };
    let mut next = (*state.settings()).clone();
    match secret {
        SettingsSecret::SearchTavily => next.ai.search.tavily_key_hint = hint.hint.clone(),
        SettingsSecret::SearchBrave => next.ai.search.brave_key_hint = hint.hint.clone(),
    }
    commit(state, SettingsSection::Ai, next)?;
    Ok(hint)
}

/// Pushes every later change to `sink`; returns the id for [`settings_unsubscribe_impl`].
pub fn settings_subscribe_impl(
    state: &AppState,
    sink: Arc<dyn EventSink<SettingsEvent>>,
) -> Result<u64, AppError> {
    state.settings.subscribe(sink)
}

/// Ends a settings subscription; returns whether it was still active.
pub fn settings_unsubscribe_impl(state: &AppState, subscription_id: u64) -> bool {
    state.settings.unsubscribe(subscription_id)
}

pub fn keep_local_fields(local: &Settings, section: SettingsSection, value: &mut Value) {
    let mine = local.section_value(section);
    for path in local_only_fields(section) {
        match mine.pointer(&format!("/{}", path.replace('.', "/"))) {
            Some(own) => put_path(value, path, own),
            // At its default the local field is not stored: the incoming value goes too, so the
            // field stays at the default instead of taking the file's.
            None => remove_path(value, path),
        }
    }
}

/// Puts one section back to its defaults, or only the dotted `keys` of it (relative to the
/// section, e.g. `gateway.port`) when given, and returns all settings. The `ai` section keeps the
/// stored search keys (and so their hints): only settings fields reset.
pub fn settings_reset_section_impl(
    state: &AppState,
    section: SettingsSection,
    keys: Option<Vec<String>>,
) -> Result<Settings, AppError> {
    let _updating = state.settings.lock_updates();
    let next = match keys {
        None => state.settings().reset(section)?,
        Some(keys) => state.settings().reset_keys(section, &keys)?,
    };
    commit(state, section, next)
}

/// Puts every section back to its defaults in one write and returns all settings. Like a section
/// reset it keeps the stored search keys, and it touches no record, secret, chat or history:
/// the retention limits (whose lowering deletes data) and the sync folder binding stay.
/// The settings before it stay in memory for [`settings_undo_last_reset_impl`].
pub fn settings_reset_all_impl(state: &AppState) -> Result<Settings, AppError> {
    let _updating = state.settings.lock_updates();
    let current = state.settings();
    let mut next = (*current).clone();
    for &section in SettingsSection::ALL {
        next = next.reset(section)?;
    }
    keep_data_bindings_of(&mut next, &current);
    let published = commit_many(state, next, SettingsSection::ALL)?;
    let undo = &state.settings_undo;
    *undo.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(ResetSnapshot {
        before: (*current).clone(),
        writes: undo.writes.load(Ordering::SeqCst),
        at: Instant::now(),
    });
    Ok(published)
}

/// Writes back the settings the last reset-all replaced, within 60 s of it and only when no
/// settings write happened since; returns all settings. The snapshot is the core's own copy: the
/// page sends nothing.
///
/// # Errors
/// [`AppError::Conflict`] when there is nothing to undo, the window passed, or settings changed
/// after the reset.
pub fn settings_undo_last_reset_impl(state: &AppState) -> Result<Settings, AppError> {
    let _updating = state.settings.lock_updates();
    let undo = &state.settings_undo;
    let snapshot = undo
        .last
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .ok_or_else(|| AppError::conflict("there is no reset to undo"))?;
    if snapshot.at.elapsed() > RESET_UNDO_WINDOW {
        return Err(AppError::conflict("the reset is too old to undo"));
    }
    if snapshot.writes != undo.writes.load(Ordering::SeqCst) {
        return Err(AppError::conflict(
            "settings changed after the reset: it can no longer be undone",
        ));
    }
    restore_locked(state, &snapshot.before)
}

/// Takes the fields a reset-all keeps from `from`: retention limits and the sync folder binding.
fn keep_data_bindings_of(next: &mut Settings, from: &Settings) {
    next.data.history_retention = from.data.history_retention;
    next.data.chat_retention_days = from.data.chat_retention_days;
    next.ai.providers.usage_retention_days = from.ai.providers.usage_retention_days;
    next.mock.log_capacity = from.mock.log_capacity;
    next.sync.directory.clone_from(&from.sync.directory);
    next.sync.auto_export = from.sync.auto_export;
}

/// Writes `previous` (a [`Settings`] the page read before a reset) back in one write: the Undo of
/// a reset. Every section is validated first; the search-key hints stay as they are.
///
/// # Errors
/// A validation error when a section of `previous` is not valid any more.
pub fn settings_restore_impl(state: &AppState, previous: &Settings) -> Result<Settings, AppError> {
    let _updating = state.settings.lock_updates();
    restore_locked(state, previous)
}

/// [`settings_restore_impl`] for a caller that holds the update lock.
fn restore_locked(state: &AppState, previous: &Settings) -> Result<Settings, AppError> {
    let current = state.settings();
    let mut previous = previous.clone();
    previous.ai.keep_hints_of(&current.ai);
    let mut next = (*current).clone();
    for &section in SettingsSection::ALL {
        next = next.with_section_value(section, &previous.section_value(section))?;
    }
    commit_many(state, next, SettingsSection::ALL)
}
