//! The user's own models (`source = 'user'`): saving one next to the synced rows and deleting it.

use std::collections::HashSet;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::error::AppError;
use spanbay_model::model_catalog::{
    CatalogKind, CatalogSource, ModelCatalogRow, ModelRecord, UserModelInput,
};

use super::grouping::regroup;
use super::list::first_row;
use super::records::{Conflict, insert, insert_sql};
use super::{db_error, rekey_pricing, tokens};
use crate::sqlite::atomic_with;

/// Adds or replaces a model of the user's own (`source = 'user'`) and returns its row.
///
/// # Errors
/// [`AppError::validation`] for a bad input, [`AppError::conflict`] when a models.dev row owns
/// that family and model id, [`AppError::database`] on any `SQLite` failure.
pub fn save_user_model(
    conn: &Connection,
    input: UserModelInput,
    now_ms: i64,
) -> Result<ModelCatalogRow, AppError> {
    let input = input.validated()?;
    let key = [
        Value::Text(input.family.clone()),
        Value::Text(input.model_id.clone()),
    ];
    atomic_with(conn, db_error, |tx| -> Result<(), AppError> {
        upsert_user_model_in_tx(tx, input, now_ms)
    })?;
    first_row(conn, "WHERE c.family = ?1 AND c.model_id = ?2", &key)
        .map_err(db_error)?
        .ok_or_else(|| AppError::internal("the user model vanished right after saving"))
}

/// Adds or replaces a model of the user's own (`source = 'user'`) and atomically reconciles its
/// global (`provider_id = ''`) pricing row in the same transaction:
/// - When `fixed_pricing` is `Some(pricing)`, saves that per-call (`Fixed`) global row.
/// - When `fixed_pricing` is `None` (`Custom` or `Dynamic`), deletes any global `model_pricing`
///   row for the model so its catalog row rates (or no-price state) take effect immediately.
///
/// # Errors
/// [`AppError::validation`] for a bad input or pricing row, [`AppError::conflict`] when a
/// models.dev row owns that family and model id, [`AppError::database`] on any `SQLite` failure.
pub fn save_user_model_with_pricing(
    conn: &Connection,
    input: UserModelInput,
    fixed_pricing: Option<spanbay_model::model_catalog::ModelPricing>,
    now_ms: i64,
) -> Result<ModelCatalogRow, AppError> {
    let input = input.validated()?;
    let fixed_pricing = match fixed_pricing {
        Some(mut p) => {
            p.provider_id = String::new();
            p.model_id = input.model_id.clone();
            Some(p.validated()?)
        }
        None => None,
    };
    let model_id = input.model_id.clone();
    let key = [
        Value::Text(input.family.clone()),
        Value::Text(input.model_id.clone()),
    ];
    atomic_with(conn, db_error, |tx| -> Result<(), AppError> {
        upsert_user_model_in_tx(tx, input, now_ms)?;
        if let Some(pricing) = fixed_pricing {
            crate::llm::store::save_pricing(tx, pricing, now_ms)?;
        } else {
            crate::llm::store::delete_pricing(tx, "", &model_id)?;
        }
        Ok(())
    })?;
    first_row(conn, "WHERE c.family = ?1 AND c.model_id = ?2", &key)
        .map_err(db_error)?
        .ok_or_else(|| AppError::internal("the user model vanished right after saving"))
}

fn upsert_user_model_in_tx(
    tx: &Connection,
    input: UserModelInput,
    now_ms: i64,
) -> Result<(), AppError> {
    let owner = owner_source(tx, &input.family, &input.model_id).map_err(db_error)?;
    if owner.as_deref() == Some(CatalogSource::ModelsDev.as_str()) {
        return Err(AppError::conflict(format!(
            "{}/{} is a synced model; pick another family or model id",
            input.family, input.model_id
        )));
    }
    let family_name = family_display_name(tx, &input.family);
    let record = user_record(input, family_name, now_ms);
    // The owner check above ruled a models.dev row out: only a user row can be replaced.
    tx.prepare_cached(&insert_sql(Conflict::ReplaceAny))
        .and_then(|mut statement| insert(&mut statement, &record))
        .map_err(db_error)?;
    regroup(tx).map_err(db_error)
}

/// The `source` of the stored `(family, model_id)` row, `None` when there is none.
fn owner_source(tx: &Connection, family: &str, model_id: &str) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        "SELECT source FROM model_catalog WHERE family = ?1 AND model_id = ?2",
        params![family, model_id],
        |row| row.get(0),
    )
    .optional()
}

/// The provider name some stored row of `family` carries, else `family` itself.
///
/// Long-standing behaviour kept as is: any `SQLite` error also falls back to `family`, and with no
/// `ORDER BY` the row it reads is unspecified when the rows of `family` disagree on the name.
fn family_display_name(tx: &Connection, family: &str) -> String {
    tx.query_row(
        "SELECT family_name FROM model_catalog WHERE family = ?1 LIMIT 1",
        params![family],
        |row| row.get(0),
    )
    .unwrap_or_else(|_| family.to_owned())
}

/// The catalog row of a validated user model.
fn user_record(input: UserModelInput, family_name: String, now_ms: i64) -> ModelRecord {
    ModelRecord {
        family: input.family,
        family_name,
        model_id: input.model_id,
        name: input.name,
        release_date: None,
        kind: input.kind,
        context_tokens: input.context_tokens,
        max_output_tokens: input.max_output_tokens,
        reasoning: input.reasoning,
        vision: input.vision,
        input_modalities: Vec::new(),
        tools: input.tools,
        prompt_caching: input.cache_read_per_mtok.is_some() || input.cache_write_per_mtok.is_some(),
        canonical_id: String::new(),
        input_per_mtok: input.input_per_mtok,
        output_per_mtok: input.output_per_mtok,
        cache_read_per_mtok: input.cache_read_per_mtok,
        cache_write_per_mtok: input.cache_write_per_mtok,
        reasoning_per_mtok: input.reasoning_per_mtok,
        currency: input.currency,
        source: CatalogSource::User,
        synced_at_ms: now_ms,
    }
}

/// Deletes a user's own model together with any catalog aliases and pricing rows referencing its
/// key, then rekeys remaining pricing rows in the same transaction. Synced rows are untouched.
/// Returns `true` when a user model was deleted.
///
/// # Errors
/// [`AppError::database`] on any `SQLite` failure.
pub fn delete_user_model(
    conn: &Connection,
    family: &str,
    model_id: &str,
) -> Result<bool, AppError> {
    atomic_with(conn, db_error, |tx| {
        let stored_key: Option<String> = tx
            .query_row(
                "SELECT model_key FROM model_catalog \
                 WHERE family = ?1 AND model_id = ?2 AND source = 'user'",
                params![family, model_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(stored_key) = stored_key else {
            return Ok(false);
        };
        let deleted = tx
            .execute(
                "DELETE FROM model_catalog \
                 WHERE family = ?1 AND model_id = ?2 AND source = 'user'",
                params![family, model_id],
            )
            .map_err(db_error)?;
        if deleted == 0 {
            return Ok(false);
        }
        let canonical_key = format!("user:{family}/{model_id}");
        let mut keys = vec![canonical_key.as_str()];
        if !stored_key.is_empty() && stored_key != canonical_key {
            keys.push(stored_key.as_str());
        }
        for key in keys {
            tx.execute("DELETE FROM model_alias WHERE model_key = ?1", params![key])
                .map_err(db_error)?;
            tx.execute(
                "DELETE FROM model_pricing WHERE model_key = ?1 OR model_id = ?1",
                params![key],
            )
            .map_err(db_error)?;
        }
        rekey_pricing(tx).map_err(db_error)?;
        Ok(true)
    })
}

/// Lists every user-added catalog model (`source = 'user'`) with its `synced_at_ms` timestamp,
/// ordered by `(family, model_id)`.
///
/// # Errors
/// [`AppError::database`] on any `SQLite` failure.
pub fn list_user_models(conn: &Connection) -> Result<Vec<(UserModelInput, i64)>, AppError> {
    let read = || -> rusqlite::Result<Vec<(UserModelInput, i64)>> {
        let mut statement = conn.prepare_cached(
            "SELECT family, model_id, name, kind, context_tokens, max_output_tokens, \
                    reasoning, vision, tools, input_per_mtok, output_per_mtok, \
                    cache_read_per_mtok, cache_write_per_mtok, reasoning_per_mtok, \
                    currency, synced_at_ms \
             FROM model_catalog WHERE source = 'user' ORDER BY family, model_id",
        )?;
        statement
            .query_map([], |row| {
                Ok((
                    UserModelInput {
                        family: row.get(0)?,
                        model_id: row.get(1)?,
                        name: row.get(2)?,
                        kind: CatalogKind::parse(&row.get::<_, String>(3)?).unwrap_or_default(),
                        context_tokens: tokens(row, 4)?,
                        max_output_tokens: tokens(row, 5)?,
                        reasoning: row.get(6)?,
                        vision: row.get(7)?,
                        tools: row.get(8)?,
                        input_per_mtok: row.get(9)?,
                        output_per_mtok: row.get(10)?,
                        cache_read_per_mtok: row.get(11)?,
                        cache_write_per_mtok: row.get(12)?,
                        reasoning_per_mtok: row.get(13)?,
                        currency: row.get(14)?,
                    },
                    row.get(15)?,
                ))
            })?
            .collect()
    };
    read().map_err(db_error)
}

/// Atomically replaces all user-added catalog models (`source = 'user'`) with `models` stamped at
/// `stamp_ms`. Refuses the whole batch if any entry is invalid, duplicated, or collides with a
/// `models.dev` row. Cleans up aliases and pricing rows referencing removed user models, then
/// re-groups the catalog once.
///
/// # Errors
/// [`AppError::validation`] for invalid or duplicate inputs, [`AppError::conflict`] when a
/// `models.dev` row owns `(family, model_id)`, [`AppError::database`] on `SQLite` failure.
pub fn replace_user_models(
    conn: &Connection,
    models: &[UserModelInput],
    stamp_ms: i64,
) -> Result<(), AppError> {
    let mut validated: Vec<UserModelInput> = Vec::with_capacity(models.len());
    let mut seen: HashSet<(String, String)> = HashSet::with_capacity(models.len());
    for model in models {
        let item = model.clone().validated()?;
        if item.family.chars().any(char::is_control)
            || item.model_id.chars().any(char::is_control)
            || item.name.chars().any(char::is_control)
        {
            return Err(AppError::validation(
                "user model fields must not contain control characters",
            ));
        }
        if !seen.insert((item.family.clone(), item.model_id.clone())) {
            return Err(AppError::validation(format!(
                "duplicate custom model {}/{}",
                item.family, item.model_id
            )));
        }
        validated.push(item);
    }
    atomic_with(conn, db_error, |tx| -> Result<(), AppError> {
        for item in &validated {
            if owner_source(tx, &item.family, &item.model_id)
                .map_err(db_error)?
                .as_deref()
                == Some(CatalogSource::ModelsDev.as_str())
            {
                return Err(AppError::conflict(format!(
                    "{}/{} is a synced model; pick another family or model id",
                    item.family, item.model_id
                )));
            }
        }
        let existing: Vec<(String, String, String)> = {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT family, model_id, model_key FROM model_catalog WHERE source = 'user'",
                )
                .map_err(db_error)?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .and_then(Iterator::collect)
                .map_err(db_error)?
        };
        for (family, model_id, stored_key) in existing {
            if !seen.contains(&(family.clone(), model_id.clone())) {
                tx.execute(
                    "DELETE FROM model_catalog \
                     WHERE family = ?1 AND model_id = ?2 AND source = 'user'",
                    params![family, model_id],
                )
                .map_err(db_error)?;
                let canonical_key = format!("user:{family}/{model_id}");
                let mut keys = vec![canonical_key.as_str()];
                if !stored_key.is_empty() && stored_key != canonical_key {
                    keys.push(stored_key.as_str());
                }
                for key in keys {
                    tx.execute("DELETE FROM model_alias WHERE model_key = ?1", params![key])
                        .map_err(db_error)?;
                    tx.execute(
                        "DELETE FROM model_pricing WHERE model_key = ?1 OR model_id = ?1",
                        params![key],
                    )
                    .map_err(db_error)?;
                }
            }
        }
        for item in validated {
            let family_name = family_display_name(tx, &item.family);
            let record = user_record(item, family_name, stamp_ms);
            tx.prepare_cached(&insert_sql(Conflict::ReplaceAny))
                .and_then(|mut statement| insert(&mut statement, &record))
                .map_err(db_error)?;
        }
        regroup(tx).map_err(db_error)
    })
}

/// Deletes every user-added catalog model (`source = 'user'`) together with aliases and pricing
/// rows referencing their keys, then rekeys remaining pricing rows. Synced rows are untouched.
///
/// # Errors
/// [`AppError::database`] on any `SQLite` failure.
pub fn delete_all_user_models(conn: &Connection) -> Result<usize, AppError> {
    atomic_with(conn, db_error, |tx| -> Result<usize, AppError> {
        let existing: Vec<(String, String, String)> = {
            let mut stmt = tx
                .prepare_cached(
                    "SELECT family, model_id, model_key FROM model_catalog WHERE source = 'user'",
                )
                .map_err(db_error)?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .and_then(Iterator::collect)
                .map_err(db_error)?
        };
        if existing.is_empty() {
            return Ok(0);
        }
        let count = existing.len();
        tx.execute("DELETE FROM model_catalog WHERE source = 'user'", [])
            .map_err(db_error)?;
        for (family, model_id, stored_key) in existing {
            let canonical_key = format!("user:{family}/{model_id}");
            let mut keys = vec![canonical_key.as_str()];
            if !stored_key.is_empty() && stored_key != canonical_key {
                keys.push(stored_key.as_str());
            }
            for key in keys {
                tx.execute("DELETE FROM model_alias WHERE model_key = ?1", params![key])
                    .map_err(db_error)?;
                tx.execute(
                    "DELETE FROM model_pricing WHERE model_key = ?1 OR model_id = ?1",
                    params![key],
                )
                .map_err(db_error)?;
            }
        }
        rekey_pricing(tx).map_err(db_error)?;
        Ok(count)
    })
}
