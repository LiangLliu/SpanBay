//! Raw CRUD on the `secrets` table, one row per logical reference, plus the pruning of transport
//! secrets whose request or certificate is gone. Reads take a [`Connection`], writes a [`Tx`]; the
//! trait callers use lives in [`spanbay_base::secrets`]. Fixed-shape statements are cached: key
//! resolution reads a secret on every gateway request.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use crate::{StorageError, Tx};
use spanbay_base::secrets::{SecretHint, mask_secret_hint};

/// The stored value of `secret_ref`, if any.
pub fn get(connection: &Connection, secret_ref: &str) -> Result<Option<String>, StorageError> {
    Ok(connection
        .prepare_cached("SELECT value_text FROM secrets WHERE secret_ref = ?1")?
        .query_row(params![secret_ref], |row| row.get(0))
        .optional()?)
}

pub(crate) fn get_many(
    connection: &Connection,
    secret_refs: &[String],
) -> Result<HashMap<String, String>, StorageError> {
    if secret_refs.is_empty() {
        return Ok(HashMap::new());
    }
    let refs_json = serde_json::to_string(secret_refs)?;
    let mut statement = connection.prepare_cached(
        "SELECT secret_ref, value_text FROM secrets
         WHERE secret_ref IN (SELECT value FROM json_each(?1))",
    )?;
    Ok(statement
        .query_map([refs_json], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

/// Upserts `plaintext` under `secret_ref` and returns its masked hint.
pub(crate) fn put(
    tx: &Tx<'_>,
    secret_ref: &str,
    plaintext: &str,
    now_ms: i64,
) -> Result<SecretHint, StorageError> {
    let hint = mask_secret_hint(plaintext);
    tx.prepare_cached(
        "INSERT INTO secrets (secret_ref, value_text, hint, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(secret_ref) DO UPDATE SET
            value_text = excluded.value_text,
            hint = excluded.hint,
            updated_at_ms = excluded.updated_at_ms",
    )?
    .execute(params![secret_ref, plaintext, hint, now_ms])?;
    Ok(SecretHint {
        secret_ref: secret_ref.to_owned(),
        has_secret: true,
        hint,
        updated_at_ms: now_ms,
    })
}

/// Removes `secret_ref`; returns whether it existed.
pub fn delete(tx: &Tx<'_>, secret_ref: &str) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached("DELETE FROM secrets WHERE secret_ref = ?1")?
        .execute(params![secret_ref])?
        > 0)
}

/// The masked summary of `secret_ref`; `has_secret` is false when nothing is stored.
pub(crate) fn hint(connection: &Connection, secret_ref: &str) -> Result<SecretHint, StorageError> {
    let row = connection
        .prepare_cached("SELECT hint, updated_at_ms FROM secrets WHERE secret_ref = ?1")?
        .query_row(params![secret_ref], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .optional()?;
    Ok(match row {
        Some((hint, updated_at_ms)) => SecretHint {
            secret_ref: secret_ref.to_owned(),
            has_secret: true,
            hint,
            updated_at_ms,
        },
        None => SecretHint {
            secret_ref: secret_ref.to_owned(),
            has_secret: false,
            hint: String::new(),
            updated_at_ms: 0,
        },
    })
}

/// Every stored value of at least `min_chars` characters (for redaction needles).
pub(crate) fn values_at_least(
    connection: &Connection,
    min_chars: usize,
) -> Result<Vec<String>, StorageError> {
    let mut statement = connection.prepare_cached("SELECT value_text FROM secrets")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    // Characters, not bytes: the redaction floor is a character count.
    rows.filter(|value| {
        value.as_ref().map_or(true, |value| {
            value.chars().take(min_chars).count() == min_chars
        })
    })
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// Deletes transport secrets whose request, TLS certificate or workspace (OAuth 2.0 tokens)
/// no longer exists, in the caller's transaction.
///
/// Matches use `GLOB` (case-sensitive, `_` literal) and compare whole refs against the live
/// rows: a secret variable whose key ends in `.proxy_password` (`env.<id>.db.proxy_password`)
/// matches the pattern too, so the refs of live secret variables are kept explicitly.
pub fn prune_orphan_transport(tx: &Tx<'_>) -> Result<usize, StorageError> {
    let requests = tx.execute(
        "DELETE FROM secrets WHERE secret_ref GLOB 'request.*.proxy_password'
               AND secret_ref NOT IN (SELECT 'request.' || id || '.proxy_password' FROM requests)",
        [],
    )?;
    let certificates = tx.execute(
        "DELETE FROM secrets WHERE secret_ref GLOB 'tls.*.*.passphrase'
               AND secret_ref NOT IN (
                   SELECT 'tls.' || workspace_id || '.' || id || '.passphrase' FROM tls_certificates)",
        [],
    )?;
    // `oauth.<workspace>.<digest>.*`: kept while a workspace owns the prefix.
    let oauth = tx.execute(
        "DELETE FROM secrets WHERE secret_ref GLOB 'oauth.*'
               AND NOT EXISTS (
                   SELECT 1 FROM workspaces w
                   WHERE substr(secret_ref, 1, length(w.id) + 7) = 'oauth.' || w.id || '.')",
        [],
    )?;
    let profiles = tx.execute(
        "DELETE FROM secrets WHERE secret_ref GLOB 'profile.*.proxy_password'
               AND secret_ref NOT IN (
                   SELECT 'profile.' || id || '.proxy_password' FROM global_profiles
                   UNION ALL
                   SELECT 'profile.' || profile_id || '.' || key FROM global_profile_variables
                   WHERE is_secret = 1)",
        [],
    )?;
    let environments = tx.execute(
        "DELETE FROM secrets WHERE secret_ref GLOB 'env.*.proxy_password'
               AND secret_ref NOT IN (
                   SELECT 'env.' || id || '.proxy_password' FROM environments
                   UNION ALL
                   SELECT 'env.' || environment_id || '.' || key FROM environment_variables
                   WHERE is_secret = 1)",
        [],
    )?;
    Ok(requests + certificates + oauth + profiles + environments)
}
