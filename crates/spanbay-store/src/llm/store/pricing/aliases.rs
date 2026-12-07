//! `model_alias` rows: an unlisted id of a provider mapped to a catalog model, and the rekey of
//! pricing rows it triggers.

use rusqlite::{Connection, params};

use crate::llm::catalog::rekey_pricing;
use crate::llm::store::{atomic, db};
use spanbay_base::error::AppError;
use spanbay_model::model_catalog::{MAX_ID_CHARS, ModelAlias, UNLISTED_PREFIX};

/// Every alias.
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn list_aliases(connection: &Connection) -> Result<Vec<ModelAlias>, AppError> {
    let mut statement = connection
        .prepare_cached(
            "SELECT provider_id, model_id, model_key, updated_at_ms FROM model_alias \
             ORDER BY provider_id, model_id",
        )
        .map_err(db)?;
    let rows = statement
        .query_map([], |row| {
            Ok(ModelAlias {
                provider_id: row.get(0)?,
                model_id: row.get(1)?,
                model_key: row.get(2)?,
                updated_at_ms: row.get(3)?,
            })
        })
        .map_err(db)?;
    rows.collect::<rusqlite::Result<_>>().map_err(db)
}

fn check_alias_id(label: &str, value: &str) -> Result<(), AppError> {
    if value.is_empty() || value.chars().count() > MAX_ID_CHARS {
        return Err(AppError::validation(format!(
            "{label} must be 1 to {MAX_ID_CHARS} characters"
        )));
    }
    Ok(())
}

fn save_alias_inner(
    connection: &Connection,
    alias: ModelAlias,
    clear_provider_pricing: bool,
    now_ms: i64,
) -> Result<(ModelAlias, bool), AppError> {
    let alias = ModelAlias {
        provider_id: alias.provider_id.trim().to_owned(),
        model_id: alias.model_id.trim().to_owned(),
        model_key: alias.model_key.trim().to_owned(),
        updated_at_ms: now_ms,
    };
    check_alias_id("Provider", &alias.provider_id)?;
    check_alias_id("Model id", &alias.model_id)?;
    let listed: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM model_catalog WHERE model_key = ?1)",
            [&alias.model_key],
            |row| row.get(0),
        )
        .map_err(db)?;
    if !listed || alias.model_key.starts_with(UNLISTED_PREFIX) {
        return Err(AppError::validation(format!(
            "The model catalog has no model {}",
            alias.model_key
        )));
    }
    let cleared = atomic(connection, |tx| {
        tx.execute(
            "INSERT INTO model_alias (provider_id, model_id, model_key, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (provider_id, model_id) DO UPDATE SET model_key = excluded.model_key, \
                 updated_at_ms = excluded.updated_at_ms",
            params![alias.provider_id, alias.model_id, alias.model_key, now_ms],
        )
        .map_err(db)?;
        let cleared = if clear_provider_pricing {
            tx.execute(
                "DELETE FROM model_pricing WHERE provider_id = ?1 AND model_id = ?2",
                params![alias.provider_id, alias.model_id],
            )
            .map_err(db)?
                > 0
        } else {
            false
        };
        rekey_pricing(tx).map_err(db)?;
        Ok(cleared)
    })?;
    Ok((alias, cleared))
}

/// Saves that `alias.model_id` of `alias.provider_id` is the catalog model `alias.model_key`,
/// and moves that id's pricing rows to it. Returns the stored alias.
///
/// # Errors
/// [`AppError::Validation`] for an empty id or a key the catalog does not list,
/// [`AppError::Database`] on `SQLite` failure.
pub fn save_alias(
    connection: &Connection,
    alias: ModelAlias,
    now_ms: i64,
) -> Result<ModelAlias, AppError> {
    save_alias_inner(connection, alias, false, now_ms).map(|(saved, _)| saved)
}

/// Saves that `alias.model_id` of `alias.provider_id` is the catalog model `alias.model_key` and
/// deletes any stale provider-level `model_pricing` row for `(provider_id, model_id)` in the same
/// transaction so the mapped model follows the catalog's pricing. Returns the stored alias and
/// whether a pricing row was removed.
///
/// # Errors
/// [`AppError::Validation`] for an empty id or a key the catalog does not list,
/// [`AppError::Database`] on `SQLite` failure.
pub fn save_alias_clearing_pricing(
    connection: &Connection,
    alias: ModelAlias,
    now_ms: i64,
) -> Result<(ModelAlias, bool), AppError> {
    save_alias_inner(connection, alias, true, now_ms)
}

/// Removes an alias (the id is unlisted again, or matches the catalog by itself); `true` when
/// one existed.
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn delete_alias(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<bool, AppError> {
    atomic(connection, |tx| {
        let deleted = tx
            .execute(
                "DELETE FROM model_alias WHERE provider_id = ?1 AND model_id = ?2",
                params![provider_id, model_id],
            )
            .map_err(db)?;
        rekey_pricing(tx).map_err(db)?;
        Ok(deleted > 0)
    })
}
