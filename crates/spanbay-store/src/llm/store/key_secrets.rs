//! A key's secret-store side: the plaintext views for routing and sync ([`ResolvedKey`], never
//! serialized, redacted `Debug`), reveal, the management token and secret deletion.
//!
//! The API key lives under `llm.key.<id>`, the console token under
//! `llm.key.<id>.management_token`. Neither ever enters a DTO: only masked hints do.

use rusqlite::{Connection, Row};

use super::keys::{KEY_SELECT_COLUMNS, get_key, key_from_row};
use super::{ProviderKey, db};
use crate::storage::secrets;
use spanbay_base::error::AppError;
use spanbay_base::secrets::SecretRef;

/// A key with its secrets loaded, for routing and sync only: it is never serialized and prints
/// `***`, so a stray `{:?}` or a DTO cannot leak a secret.
#[derive(Clone, PartialEq, Default)]
pub struct ResolvedKey {
    pub key: ProviderKey,
    /// The plaintext secret; empty when none is stored.
    pub secret: String,
    /// The plaintext management token, when one is stored (for balance adapters that need a
    /// console credential).
    pub management_token: Option<String>,
}

/// Id suffix of [`ResolvedKey::keyless`]: `~` never appears in a stored key id.
const KEYLESS_SUFFIX: &str = "~keyless";

/// Whether `key_id` names an implicit keyless target (no `llm_keys` row behind it).
#[must_use]
pub(crate) fn is_keyless(key_id: &str) -> bool {
    key_id.ends_with(KEYLESS_SUFFIX)
}

impl ResolvedKey {
    /// The implicit target of a provider that takes no key (`AuthStyle::None`): enabled, without
    /// a secret, named after the provider. It exists only in routing snapshots.
    #[must_use]
    pub fn keyless(provider_id: &str) -> Self {
        Self {
            key: ProviderKey {
                id: format!("{provider_id}{KEYLESS_SUFFIX}"),
                provider_id: provider_id.to_owned(),
                name: "No key".to_owned(),
                enabled: true,
                ..ProviderKey::default()
            },
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for ResolvedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedKey")
            .field("key", &self.key)
            .field("secret", &"***")
            .field(
                "management_token",
                &self.management_token.as_ref().map(|_| "***"),
            )
            .finish()
    }
}

/// The secret ref of a key's management token (the key listing joins on the same text).
pub(super) fn management_token_secret(key_id: &str) -> SecretRef {
    SecretRef(format!("llm.key.{key_id}.management_token"))
}

/// Deletes every secret of a key (its API key and its management token).
pub(super) fn delete_key_secrets(connection: &Connection, key_id: &str) -> Result<(), AppError> {
    secrets::delete(connection, SecretRef::llm_key(key_id).as_str())?;
    secrets::delete(connection, management_token_secret(key_id).as_str())?;
    Ok(())
}

/// Every key with its secrets loaded, in order: the routing snapshot and config sync need the
/// plaintext, nothing that is serialized does.
///
/// # Errors
/// [`AppError::Database`] on SQLite failure.
pub fn list_resolved_keys(connection: &Connection) -> Result<Vec<ResolvedKey>, AppError> {
    let mut scopes = None;
    list_resolved_keys_with_scopes(connection, &mut scopes)
}

/// [`list_resolved_keys`] sharing a caller-owned lazy `VariableScopes` slot and joining the key's
/// secret and management token in one query (zero per-key `SELECT`s).
pub fn list_resolved_keys_with_scopes(
    connection: &Connection,
    scopes: &mut Option<spanbay_model::variables::VariableScopes>,
) -> Result<Vec<ResolvedKey>, AppError> {
    let mut statement = connection
        .prepare_cached(&format!(
            "{KEY_SELECT_COLUMNS}, ks.value_text, s.value_text \
             FROM llm_keys k \
             LEFT JOIN secrets s ON s.secret_ref = 'llm.key.' || k.id || '.management_token' \
             LEFT JOIN secrets ks ON ks.secret_ref = 'llm.key.' || k.id \
             ORDER BY k.provider_id, k.position, k.name, k.id"
        ))
        .map_err(db)?;
    let raw_rows: Vec<(ProviderKey, Option<String>, Option<String>)> = statement
        .query_map([], |row: &Row<'_>| {
            Ok((key_from_row(row)?, row.get(22)?, row.get(23)?))
        })
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)?;
    drop(statement);

    let mut resolved = Vec::with_capacity(raw_rows.len());
    for (key, private_secret, mgmt_token) in raw_rows {
        let secret = if let Some(global_key) = key.global_secret_ref.as_deref() {
            let s = match scopes.as_ref() {
                Some(s) => s,
                None => scopes.insert(crate::storage::resolve_global_scopes_on(connection)?),
            };
            s.resolve_plain(&format!(
                "{}{global_key}",
                spanbay_model::variables::GLOBAL_NAMESPACE_PREFIX
            ))
            .unwrap_or_default()
        } else {
            private_secret.unwrap_or_default()
        };
        let management_token = if key.has_management_token {
            mgmt_token.filter(|token| !token.is_empty())
        } else {
            None
        };
        resolved.push(ResolvedKey {
            key,
            secret,
            management_token,
        });
    }
    Ok(resolved)
}

/// The key with `id`, with its secrets loaded.
///
/// # Errors
/// [`AppError::Database`] on SQLite failure.
pub fn get_resolved_key(
    connection: &Connection,
    id: &str,
) -> Result<Option<ResolvedKey>, AppError> {
    let Some(key) = get_key(connection, id)? else {
        return Ok(None);
    };
    let scopes = key
        .global_secret_ref
        .is_some()
        .then(|| crate::storage::resolve_global_scopes_on(connection))
        .transpose()?;
    resolve_key_with_scopes(connection, key, scopes.as_ref()).map(Some)
}

fn resolve_key_with_scopes(
    connection: &Connection,
    key: ProviderKey,
    scopes: Option<&spanbay_model::variables::VariableScopes>,
) -> Result<ResolvedKey, AppError> {
    let secret = if let Some(global_key) = key.global_secret_ref.as_deref() {
        scopes
            .and_then(|s| {
                s.resolve_plain(&format!(
                    "{}{global_key}",
                    spanbay_model::variables::GLOBAL_NAMESPACE_PREFIX
                ))
            })
            .unwrap_or_default()
    } else {
        secrets::get(connection, SecretRef::llm_key(&key.id).as_str())?.unwrap_or_default()
    };
    let management_token = if key.has_management_token {
        secrets::get(connection, management_token_secret(&key.id).as_str())?
            .filter(|token| !token.is_empty())
    } else {
        None
    };
    Ok(ResolvedKey {
        key,
        secret,
        management_token,
    })
}

/// The plaintext secret of key `id`, for the user who asked to see it. Never logged; the errors
/// never contain it.
///
/// # Errors
/// [`AppError::NotFound`] when the key does not exist or holds no secret, [`AppError::Database`]
/// on SQLite failure.
pub fn reveal_key(connection: &Connection, id: &str) -> Result<String, AppError> {
    let key = get_key(connection, id)?
        .ok_or_else(|| AppError::not_found(format!("key {id} not found")))?;
    if let Some(global_key) = key.global_secret_ref.as_deref() {
        let scopes = crate::storage::resolve_global_scopes_on(connection)?;
        return scopes
            .resolve_plain(&format!(
                "{}{global_key}",
                spanbay_model::variables::GLOBAL_NAMESPACE_PREFIX
            ))
            .filter(|secret| !secret.is_empty())
            .ok_or_else(|| {
                AppError::not_found(format!(
                    "global variable `{global_key}` has no value for key {id}"
                ))
            });
    }
    secrets::get(connection, SecretRef::llm_key(id).as_str())?
        .filter(|secret| !secret.is_empty())
        .ok_or_else(|| AppError::not_found("the key holds no secret"))
}

/// Stores or clears the management (console) token of a key, write-only: `None` or a blank token
/// removes it.
///
/// # Errors
/// [`AppError::NotFound`] when the key does not exist, [`AppError::Database`] otherwise.
pub fn set_key_management_token(
    connection: &Connection,
    key_id: &str,
    token: Option<&str>,
    now_ms: i64,
) -> Result<(), AppError> {
    if get_key(connection, key_id)?.is_none() {
        return Err(AppError::not_found(format!("key {key_id} not found")));
    }
    let secret_ref = management_token_secret(key_id);
    match token.map(str::trim).filter(|token| !token.is_empty()) {
        Some(token) => {
            secrets::put(connection, secret_ref.as_str(), token, now_ms)?;
        }
        None => {
            secrets::delete(connection, secret_ref.as_str())?;
        }
    }
    Ok(())
}
