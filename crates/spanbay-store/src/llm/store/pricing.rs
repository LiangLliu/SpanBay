//! The user's pricing and the effective price of a model.
//!
//! CRUD over `model_pricing` rows (`provider_id` empty = every provider; `model_key` is the model
//! the row's id resolves to) and `provider_pricing` (a provider following a models.dev provider's
//! catalog prices); and [`effective_price`]/[`resolve_price`].
//! `model_alias` rows are in `aliases`; the bulk reads for price views assembled outside the store
//! ([`load_price_book_snapshot`], [`model_detail_catalog`]) are in `snapshot`.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};

use super::{atomic, db, get_provider};
use crate::llm::catalog::{self, PRICING_COLUMNS, pricing_from_row, rekey_pricing};
use crate::llm::usage::{
    Price, PriceResolution, Priced, PricingRows, UnknownReason, apply_relay, decide,
    is_free_provider, official_family, preset_family,
};
use spanbay_base::error::AppError;
use spanbay_model::model_catalog::{
    MAX_ID_CHARS, ModelAlias, ModelPricing, PricingMode, ProviderPricing, UNLISTED_PREFIX,
};

mod aliases;
mod snapshot;

pub use aliases::{delete_alias, list_aliases, save_alias, save_alias_clearing_pricing};
pub use snapshot::{
    ModelDetailCatalog, PriceBookSnapshot, load_price_book_snapshot, model_detail_catalog,
};

/// `read_keyed` filters. Only these shapes are spliced into its statement, so the statement
/// cache holds one entry per shape.
const KEYED_ALL: &str = "";
const KEYED_BY_MODEL: &str = "WHERE model_id = ?1 OR model_key = ?1";
const KEYED_FOR_PRICE: &str =
    "WHERE (model_key = ?1 OR (model_key = '' AND model_id = ?2)) AND provider_id IN (?3, '')";

/// The price of `model_id` at `provider_id` in three states: the effective price, free for a
/// local runtime without a key, or unknown (with whether the catalogue knows the model).
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn resolve_price(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<PriceResolution, AppError> {
    if let Some(price) = effective_price(connection, provider_id, model_id)? {
        return Ok(PriceResolution::Known(price));
    }
    let free =
        get_provider(connection, provider_id)?.is_some_and(|provider| is_free_provider(&provider));
    Ok(if free {
        PriceResolution::Free
    } else if catalog::lookup(connection, model_id)?.is_some() {
        PriceResolution::Unknown(UnknownReason::CatalogWithoutPrice)
    } else {
        PriceResolution::Unknown(UnknownReason::NotInCatalog)
    })
}

/// A stored pricing row with the model it prices.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyedPricing {
    pub pricing: ModelPricing,
    /// Empty when the row was never keyed; callers key it as a request would.
    pub model_key: String,
}

/// The `model_pricing` rows matching `filter` (one of the `KEYED_*` consts) with `args` bound,
/// ordered by provider then model.
fn read_keyed(
    connection: &Connection,
    filter: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<KeyedPricing>, AppError> {
    let mut statement = connection
        .prepare_cached(&format!(
            "SELECT {PRICING_COLUMNS}, model_key FROM model_pricing {filter} \
             ORDER BY provider_id, model_id"
        ))
        .map_err(db)?;
    let width = PRICING_COLUMNS.split(", ").count();
    let rows = statement
        .query_map(args, |row| {
            Ok(pricing_from_row(row, 0)?.map(|pricing| KeyedPricing {
                pricing,
                model_key: row.get::<_, String>(width).unwrap_or_default(),
            }))
        })
        .map_err(db)?;
    // A corrupt row maps to None and is skipped (a_corrupt_row_is_skipped_and_the_walk_continues).
    let mut all = Vec::new();
    for row in rows {
        all.extend(row.map_err(db)?);
    }
    Ok(all)
}

/// The rows that price `model_id` at `provider_id`: the provider's row
/// (the one saved under this very id first, else the newest) and the every-provider row (the
/// newest).
pub fn pick_rows<'a>(
    rows: impl Iterator<Item = &'a KeyedPricing> + Clone,
    provider_id: &str,
    model_id: &str,
) -> (Option<&'a ModelPricing>, Option<&'a ModelPricing>) {
    let best = |scope: &str| {
        rows.clone()
            .map(|row| &row.pricing)
            .filter(|row| row.provider_id == scope)
            .max_by_key(|row| (row.model_id == model_id, row.updated_at_ms))
    };
    let provider = if provider_id.is_empty() {
        None
    } else {
        best(provider_id)
    };
    (provider, best(""))
}

/// Every pricing row, or those saved under or resolving to one model id or key, ordered by
/// provider then model.
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn list_pricing(
    connection: &Connection,
    model_id: Option<&str>,
) -> Result<Vec<ModelPricing>, AppError> {
    let rows = match model_id {
        Some(model_id) => read_keyed(connection, KEYED_BY_MODEL, &[&model_id])?,
        None => read_keyed(connection, KEYED_ALL, &[])?,
    };
    Ok(rows.into_iter().map(|row| row.pricing).collect())
}

/// The model `model_id` of `provider_id` prices (see `catalog::resolve`).
fn model_key(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<String, AppError> {
    Ok(catalog::resolve(connection, Some(provider_id), model_id)?.model_key)
}

/// Saves the pricing of one model after [`ModelPricing::validated`] and stamps it with `now_ms`.
/// A global (`provider_id` empty) `dynamic` pricing without a catalog family deletes the model's
/// global rows instead — that is what a model without a row already is — and a provider-scoped
/// `dynamic` row is kept: it tells the resolver to ignore the provider basis and the global row
/// for that provider. A global save replaces any other global row of the same model (one saved
/// under another of its ids). Returns the pricing as it now holds.
///
/// # Errors
/// [`AppError::Validation`] for a bad price, currency or id, [`AppError::Database`] on `SQLite`
/// failure.
pub fn save_pricing(
    connection: &Connection,
    pricing: ModelPricing,
    now_ms: i64,
) -> Result<ModelPricing, AppError> {
    let mut pricing = pricing.validated()?;
    pricing.updated_at_ms = now_ms;
    let key = model_key(connection, &pricing.provider_id, &pricing.model_id)?;
    let global = pricing.provider_id.is_empty();
    if global && pricing.mode == PricingMode::Dynamic && pricing.catalog_family.is_none() {
        delete_pricing(connection, "", &pricing.model_id)?;
        return Ok(pricing);
    }
    if global {
        connection
            .execute(
                "DELETE FROM model_pricing WHERE provider_id = '' AND model_key = ?1 \
                 AND model_id <> ?2",
                params![key, pricing.model_id],
            )
            .map_err(db)?;
    }
    connection
        .execute(
            "INSERT INTO model_pricing (provider_id, model_id, mode, per_call, input_per_mtok, \
                 output_per_mtok, cache_read_per_mtok, cache_write_per_mtok, reasoning_per_mtok, \
                 currency, updated_at_ms, catalog_family, model_key) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
             ON CONFLICT (provider_id, model_id) DO UPDATE SET mode = excluded.mode, \
                 per_call = excluded.per_call, input_per_mtok = excluded.input_per_mtok, \
                 output_per_mtok = excluded.output_per_mtok, \
                 cache_read_per_mtok = excluded.cache_read_per_mtok, \
                 cache_write_per_mtok = excluded.cache_write_per_mtok, \
                 reasoning_per_mtok = excluded.reasoning_per_mtok, \
                 currency = excluded.currency, updated_at_ms = excluded.updated_at_ms, \
                 catalog_family = excluded.catalog_family, model_key = excluded.model_key",
            params![
                pricing.provider_id,
                pricing.model_id,
                pricing.mode.as_str(),
                pricing.per_call,
                pricing.input_per_mtok,
                pricing.output_per_mtok,
                pricing.cache_read_per_mtok,
                pricing.cache_write_per_mtok,
                pricing.reasoning_per_mtok,
                pricing.currency,
                pricing.updated_at_ms,
                pricing.catalog_family,
                key,
            ],
        )
        .map_err(db)?;
    Ok(pricing)
}

/// Removes one pricing row ("back to inheriting"); `true` when one existed. For every provider
/// (`provider_id` empty) it removes every global row of the model `model_id` stands for.
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn delete_pricing(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<bool, AppError> {
    let deleted = if provider_id.is_empty() {
        let key = model_key(connection, "", model_id)?;
        connection.execute(
            "DELETE FROM model_pricing WHERE provider_id = '' AND (model_id = ?1 OR model_key = ?2)",
            params![model_id, key],
        )
    } else {
        connection.execute(
            "DELETE FROM model_pricing WHERE provider_id = ?1 AND model_id = ?2",
            params![provider_id, model_id],
        )
    }
    .map_err(db)?;
    Ok(deleted > 0)
}

/// Every provider that follows a catalog family's prices.
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn list_provider_pricing(connection: &Connection) -> Result<Vec<ProviderPricing>, AppError> {
    let mut statement = connection
        .prepare_cached(
            "SELECT provider_id, catalog_family, updated_at_ms FROM provider_pricing \
             ORDER BY provider_id",
        )
        .map_err(db)?;
    let rows = statement
        .query_map([], |row| {
            Ok(ProviderPricing {
                provider_id: row.get(0)?,
                catalog_family: row.get(1)?,
                updated_at_ms: row.get(2)?,
            })
        })
        .map_err(db)?;
    rows.collect::<rusqlite::Result<_>>().map_err(db)
}

fn provider_family(connection: &Connection, provider_id: &str) -> Result<Option<String>, AppError> {
    connection
        .prepare_cached("SELECT catalog_family FROM provider_pricing WHERE provider_id = ?1")
        .map_err(db)?
        .query_row([provider_id], |row| row.get(0))
        .optional()
        .map_err(db)
}

/// Makes `provider_id` follow `catalog_family`'s catalog prices, or the official ones again
/// (`None`, the default: the row is removed).
///
/// # Errors
/// [`AppError::Validation`] for an empty id or a family the catalog does not have,
/// [`AppError::Database`] on `SQLite` failure.
pub fn save_provider_pricing(
    connection: &Connection,
    provider_id: &str,
    catalog_family: Option<&str>,
    now_ms: i64,
) -> Result<(), AppError> {
    let provider_id = provider_id.trim();
    if provider_id.is_empty() {
        return Err(AppError::validation("A provider basis needs a provider"));
    }
    let Some(family) = catalog_family.map(str::trim).filter(|f| !f.is_empty()) else {
        connection
            .execute(
                "DELETE FROM provider_pricing WHERE provider_id = ?1",
                [provider_id],
            )
            .map_err(db)?;
        return Ok(());
    };
    let known: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM model_catalog WHERE family = ?1 AND source = 'models.dev')",
            [family],
            |row| row.get(0),
        )
        .map_err(db)?;
    if !known {
        return Err(AppError::validation(format!(
            "The model catalog has no provider {family}"
        )));
    }
    connection
        .execute(
            "INSERT INTO provider_pricing (provider_id, catalog_family, updated_at_ms) \
             VALUES (?1, ?2, ?3) \
             ON CONFLICT (provider_id) DO UPDATE SET catalog_family = excluded.catalog_family, \
                 updated_at_ms = excluded.updated_at_ms",
            params![provider_id, family, now_ms],
        )
        .map_err(db)?;
    Ok(())
}

/// The price that applies to `model_id` of `provider_id` and why (precedence in
/// `llm::usage::decide`): the provider's row of the model, the provider's catalog basis, the
/// model's every-provider row, the official offer, the reference offer, else `None` (no cost is
/// invented). Rows without a model key still match by their saved id. Every price but the
/// provider's own row is then multiplied by the relay's multiplier (`llm::usage::apply_relay`).
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn effective_priced(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<Option<Priced>, AppError> {
    let key = model_key(connection, provider_id, model_id)?;
    let offers = catalog::offers_of(connection, &key)?;
    let rows = read_keyed(
        connection,
        KEYED_FOR_PRICE,
        &[&key, &model_id, &provider_id],
    )?;
    let (provider, global) = pick_rows(rows.iter(), provider_id, model_id);
    let (family, preset, relay) = if provider_id.is_empty() {
        (None, None, None)
    } else {
        let stored = get_provider(connection, provider_id)?;
        let preset = stored
            .as_ref()
            .and_then(|p| preset_family(p.preset_id.as_deref(), &p.base_url));
        let relay = stored.and_then(|p| p.quirks.relay_pricing);
        (provider_family(connection, provider_id)?, preset, relay)
    };
    Ok(decide(
        model_id,
        official_family(&offers.publisher, preset.as_deref(), &offers.offers),
        &offers.offers,
        PricingRows {
            provider,
            provider_family: family.as_deref(),
            global,
        },
    )
    .map(|priced| apply_relay(priced, relay.as_ref())))
}

/// [`effective_priced`] without the reason.
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn effective_price(
    connection: &Connection,
    provider_id: &str,
    model_id: &str,
) -> Result<Option<Price>, AppError> {
    Ok(effective_priced(connection, provider_id, model_id)?.map(|priced| priced.price))
}

#[cfg(test)]
mod tests;

fn check_sync_id(label: &str, value: &str) -> Result<String, AppError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_ID_CHARS
        || trimmed.chars().any(char::is_control)
    {
        return Err(AppError::validation(format!(
            "{label} must be 1 to {MAX_ID_CHARS} printable characters"
        )));
    }
    Ok(trimmed.to_owned())
}

/// Atomically replaces `model_alias`, `provider_pricing`, and `model_pricing` from a validated
/// folder-sync document. Entries referencing a `provider_id` that does not exist locally are
/// skipped with a warning note instead of failing the import; any structurally invalid or
/// duplicate entry fails the whole transaction before any write occurs.
///
/// # Errors
/// [`AppError::Validation`] for invalid or duplicate entries, [`AppError::Database`] on `SQLite`
/// failure.
pub fn replace_pricing_from_sync(
    connection: &Connection,
    model_pricing: &[ModelPricing],
    provider_pricing: &[ProviderPricing],
    model_aliases: &[ModelAlias],
    now_ms: i64,
) -> Result<Vec<String>, AppError> {
    let mut valid_pricing: Vec<ModelPricing> = Vec::with_capacity(model_pricing.len());
    let mut seen_pricing: HashSet<(String, String)> = HashSet::with_capacity(model_pricing.len());
    for row in model_pricing {
        let mut p = row.clone().validated()?;
        if p.provider_id.chars().count() > MAX_ID_CHARS
            || p.provider_id.chars().any(char::is_control)
            || p.model_id.chars().any(char::is_control)
        {
            return Err(AppError::validation(
                "pricing row ids must be valid printable identifiers",
            ));
        }
        if let Some(family) = p.catalog_family.as_deref() {
            p.catalog_family = Some(check_sync_id("Catalog family", family)?);
        }
        if !seen_pricing.insert((p.provider_id.clone(), p.model_id.clone())) {
            return Err(AppError::validation(format!(
                "duplicate pricing row ({}, {})",
                p.provider_id, p.model_id
            )));
        }
        valid_pricing.push(p);
    }

    let mut valid_bases: Vec<ProviderPricing> = Vec::with_capacity(provider_pricing.len());
    let mut seen_bases: HashSet<String> = HashSet::with_capacity(provider_pricing.len());
    for basis in provider_pricing {
        let provider_id = check_sync_id("Provider", &basis.provider_id)?;
        let catalog_family = check_sync_id("Catalog family", &basis.catalog_family)?;
        if !seen_bases.insert(provider_id.clone()) {
            return Err(AppError::validation(format!(
                "duplicate provider pricing basis for {provider_id}"
            )));
        }
        valid_bases.push(ProviderPricing {
            provider_id,
            catalog_family,
            updated_at_ms: basis.updated_at_ms,
        });
    }

    let mut valid_aliases: Vec<ModelAlias> = Vec::with_capacity(model_aliases.len());
    let mut seen_aliases: HashSet<(String, String)> = HashSet::with_capacity(model_aliases.len());
    for alias in model_aliases {
        let provider_id = check_sync_id("Provider", &alias.provider_id)?;
        let model_id = check_sync_id("Model id", &alias.model_id)?;
        let model_key = check_sync_id("Model key", &alias.model_key)?;
        if model_key.starts_with(UNLISTED_PREFIX) {
            return Err(AppError::validation(format!(
                "alias target {model_key} must be a catalog model key"
            )));
        }
        if !seen_aliases.insert((provider_id.clone(), model_id.clone())) {
            return Err(AppError::validation(format!(
                "duplicate model alias ({provider_id}, {model_id})"
            )));
        }
        valid_aliases.push(ModelAlias {
            provider_id,
            model_id,
            model_key,
            updated_at_ms: alias.updated_at_ms,
        });
    }

    let stamped = |ms: i64| if ms > 0 { ms } else { now_ms };
    atomic(connection, |tx| {
        let known_providers: HashSet<String> = {
            let mut stmt = tx
                .prepare_cached("SELECT id FROM llm_providers")
                .map_err(db)?;
            stmt.query_map([], |row| row.get(0))
                .and_then(Iterator::collect)
                .map_err(db)?
        };
        tx.execute("DELETE FROM model_alias", []).map_err(db)?;
        tx.execute("DELETE FROM provider_pricing", []).map_err(db)?;
        tx.execute("DELETE FROM model_pricing", []).map_err(db)?;

        let mut notes = Vec::new();
        for alias in valid_aliases {
            if !known_providers.contains(&alias.provider_id) {
                notes.push(format!(
                    "Model alias {}/{} skipped: provider {} is not configured locally",
                    alias.provider_id, alias.model_id, alias.provider_id
                ));
                continue;
            }
            tx.prepare_cached(
                "INSERT INTO model_alias (provider_id, model_id, model_key, updated_at_ms) \
                 VALUES (?1, ?2, ?3, ?4)",
            )
            .and_then(|mut stmt| {
                stmt.execute(params![
                    alias.provider_id,
                    alias.model_id,
                    alias.model_key,
                    stamped(alias.updated_at_ms),
                ])
            })
            .map_err(db)?;
        }
        for basis in valid_bases {
            if !known_providers.contains(&basis.provider_id) {
                notes.push(format!(
                    "Provider pricing basis for {} skipped: provider is not configured locally",
                    basis.provider_id
                ));
                continue;
            }
            tx.prepare_cached(
                "INSERT INTO provider_pricing (provider_id, catalog_family, updated_at_ms) \
                 VALUES (?1, ?2, ?3)",
            )
            .and_then(|mut stmt| {
                stmt.execute(params![
                    basis.provider_id,
                    basis.catalog_family,
                    stamped(basis.updated_at_ms),
                ])
            })
            .map_err(db)?;
        }
        for row in valid_pricing {
            if !row.provider_id.is_empty() && !known_providers.contains(&row.provider_id) {
                notes.push(format!(
                    "Model pricing {}/{} skipped: provider {} is not configured locally",
                    row.provider_id, row.model_id, row.provider_id
                ));
                continue;
            }
            let stamp = stamped(row.updated_at_ms);
            save_pricing(tx, row, stamp)?;
        }
        rekey_pricing(tx).map_err(db)?;
        Ok(notes)
    })
}

/// Removes all `model_alias`, `provider_pricing`, and `model_pricing` rows in one transaction
/// (used when a sync removal deletes `llm/pricing.json`).
///
/// # Errors
/// [`AppError::Database`] on `SQLite` failure.
pub fn clear_pricing_from_sync(connection: &Connection) -> Result<(), AppError> {
    atomic(connection, |tx| {
        tx.execute("DELETE FROM model_alias", []).map_err(db)?;
        tx.execute("DELETE FROM provider_pricing", []).map_err(db)?;
        tx.execute("DELETE FROM model_pricing", []).map_err(db)?;
        Ok(())
    })
}
