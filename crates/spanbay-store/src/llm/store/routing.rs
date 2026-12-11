//! Per-model fallback chains.

use std::collections::HashMap;

use rusqlite::{Connection, params};

use spanbay_llm_domain::llm::records::ModelRef;

use crate::sql::i64_from_usize;
use crate::{StorageError, Tx};

/// Longest fallback chain of one model.
pub const MAX_FALLBACKS: usize = 5;

/// Every stored chain, keyed by its primary model.
///
/// # Errors
/// [`StorageError::Sqlite`] on SQLite failure.
pub fn list_fallbacks(
    connection: &Connection,
) -> Result<HashMap<ModelRef, Vec<ModelRef>>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT provider_id, model_id, target_provider_id, target_model_id \
             FROM llm_model_fallbacks ORDER BY provider_id, model_id, position",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            ModelRef {
                provider_id: row.get(0)?,
                model: row.get(1)?,
            },
            ModelRef {
                provider_id: row.get(2)?,
                model: row.get(3)?,
            },
        ))
    })?;
    let mut chains: HashMap<ModelRef, Vec<ModelRef>> = HashMap::new();
    for row in rows {
        let (primary, fallback) = row?;
        chains.entry(primary).or_default().push(fallback);
    }
    Ok(chains)
}

/// The chain of one model, in order (empty when it has none).
///
/// # Errors
/// [`StorageError::Sqlite`] on SQLite failure.
pub(super) fn fallbacks_of(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<Vec<ModelRef>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT target_provider_id, target_model_id FROM llm_model_fallbacks \
             WHERE provider_id = ?1 AND model_id = ?2 ORDER BY position",
    )?;
    let rows = statement.query_map(params![provider_id, model_id], |row| {
        Ok(ModelRef {
            provider_id: row.get(0)?,
            model: row.get(1)?,
        })
    })?;
    rows.collect::<Result<_, _>>().map_err(StorageError::from)
}

/// Replaces the chain of `primary`. Checks the shape only (at most [`MAX_FALLBACKS`], no
/// self-reference, no duplicate); call-kind compatibility is the caller's.
///
/// # Errors
/// [`StorageError::Validation`] for a bad chain, [`StorageError::Sqlite`] otherwise.
pub fn set_model_fallbacks(
    tx: &Tx<'_>,
    primary: &ModelRef,
    fallbacks: &[ModelRef],
) -> Result<(), StorageError> {
    if fallbacks.len() > MAX_FALLBACKS {
        return Err(StorageError::validation(format!(
            "a model has at most {MAX_FALLBACKS} fallbacks"
        )));
    }
    for (index, fallback) in fallbacks.iter().enumerate() {
        if fallback.provider_id.trim().is_empty() || fallback.model.trim().is_empty() {
            return Err(StorageError::validation(
                "a fallback needs a provider and a model",
            ));
        }
        if fallback == primary {
            return Err(StorageError::validation(
                "a model cannot be its own fallback",
            ));
        }
        if fallbacks[..index].contains(fallback) {
            return Err(StorageError::validation(format!(
                "fallback {} is listed twice",
                fallback.id_form()
            )));
        }
    }
    tx.prepare_cached("DELETE FROM llm_model_fallbacks WHERE provider_id = ?1 AND model_id = ?2")?
        .execute(params![primary.provider_id, primary.model])?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO llm_model_fallbacks \
                 (provider_id, model_id, position, target_provider_id, target_model_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (position, fallback) in fallbacks.iter().enumerate() {
        insert.execute(params![
            primary.provider_id,
            primary.model,
            i64_from_usize(position),
            fallback.provider_id,
            fallback.model
        ])?;
    }
    Ok(())
}
