//! The catalog offers of a model, as the price precedence reads them.
//!
//! Reads the `model_catalog` rows of one model (or of all models) into [`Offer`]s with their
//! publisher, and stamps a listed row with its default catalog price (the official offer, else the
//! reference offer; `llm::usage::default_price`).

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Row};

use super::index::CatalogIndex;
use super::{COLUMNS, row_record};
use crate::StorageError;
use spanbay_llm_domain::llm::usage::{
    Offer, Price, PriceSource, PricingRows, decide, default_price,
};
use spanbay_model::model_catalog::{
    DefaultBasis, ModelCatalogFamily, ModelCatalogRow, ModelRecord, PriceBasisKind, PricingMode,
};

const OFFER_COLUMNS: &str = "family, family_name, model_id, model_key, publisher, input_per_mtok, \
     output_per_mtok, cache_read_per_mtok, cache_write_per_mtok, reasoning_per_mtok, currency";
/// The offers of one model and who released it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelOffers {
    /// The publisher (the key's part before the first `/`, or a user row's family).
    pub publisher: String,
    pub offers: Vec<Offer>,
}

fn read_offer(row: &Row<'_>) -> rusqlite::Result<(String, String, Offer)> {
    let input: Option<f64> = row.get(5)?;
    let output: Option<f64> = row.get(6)?;
    let price = match (input, output) {
        (Some(input_per_mtok), Some(output_per_mtok)) => Some(Price {
            input_per_mtok,
            output_per_mtok,
            cache_read_per_mtok: row.get(7)?,
            cache_write_per_mtok: row.get(8)?,
            reasoning_per_mtok: row.get(9)?,
            currency: row.get(10)?,
            source: PriceSource::Catalog,
            per_call: None,
        }),
        _ => None,
    };
    Ok((
        row.get(3)?,
        row.get(4)?,
        Offer {
            family: row.get(0)?,
            family_name: row.get(1)?,
            model_id: row.get(2)?,
            price,
        },
    ))
}

/// The offers of `model_key` (none for an unlisted model), family order.
///
/// # Errors
/// [`StorageError::Sqlite`] on any `SQLite` failure.
pub(crate) fn offers_of(conn: &Connection, model_key: &str) -> Result<ModelOffers, StorageError> {
    let run = || -> rusqlite::Result<ModelOffers> {
        let mut out = ModelOffers::default();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {OFFER_COLUMNS} FROM model_catalog WHERE model_key = ?1 ORDER BY family, model_id"
        ))?;
        for row in statement.query_map([model_key], read_offer)? {
            let (_, publisher, offer) = row?;
            out.publisher = publisher;
            out.offers.push(offer);
        }
        Ok(out)
    };
    run().map_err(StorageError::from)
}

/// Batch-fetches offers for every model key in `model_keys` in one query, preserving family order
/// per key (equivalent to calling [`offers_of`] for each key).
///
/// # Errors
/// [`StorageError::Sqlite`] on any `SQLite` failure.
pub(crate) fn offers_of_many(
    conn: &Connection,
    model_keys: &[&str],
) -> Result<HashMap<String, ModelOffers>, StorageError> {
    if model_keys.is_empty() {
        return Ok(HashMap::new());
    }
    let keys_json = serde_json::to_string(model_keys).unwrap_or_else(|_| "[]".to_owned());
    let run = || -> rusqlite::Result<HashMap<String, ModelOffers>> {
        let mut by_key: HashMap<String, ModelOffers> = HashMap::with_capacity(model_keys.len());
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {OFFER_COLUMNS} FROM model_catalog \
             WHERE model_key IN (SELECT value FROM json_each(?1)) \
             ORDER BY family, model_id"
        ))?;
        for row in statement.query_map([&keys_json], read_offer)? {
            let (key, publisher, offer) = row?;
            let entry = by_key.entry(key).or_default();
            entry.publisher = publisher;
            entry.offers.push(offer);
        }
        Ok(by_key)
    };
    run().map_err(StorageError::from)
}

/// Everything read from `model_catalog` in one pass for [`crate::llm::store::PriceBookSnapshot`].
#[derive(Debug)]
pub(crate) struct CatalogLoad {
    pub(crate) index: CatalogIndex,
    pub(crate) offers: HashMap<String, ModelOffers>,
    pub(crate) key_of: HashMap<(String, String), String>,
    pub(crate) families: Vec<ModelCatalogFamily>,
    pub(crate) publishers: Vec<ModelCatalogFamily>,
}

fn offer_from_record(record: &ModelRecord) -> Offer {
    let price = match (record.input_per_mtok, record.output_per_mtok) {
        (Some(input_per_mtok), Some(output_per_mtok)) => Some(Price {
            input_per_mtok,
            output_per_mtok,
            cache_read_per_mtok: record.cache_read_per_mtok,
            cache_write_per_mtok: record.cache_write_per_mtok,
            reasoning_per_mtok: record.reasoning_per_mtok,
            currency: record.currency.clone(),
            source: PriceSource::Catalog,
            per_call: None,
        }),
        _ => None,
    };
    Offer {
        family: record.family.clone(),
        family_name: record.family_name.clone(),
        model_id: record.model_id.clone(),
        price,
    }
}

/// Reads `model_catalog` once to build the lookup index, all model offers, the `(family, id)` key
/// map, and the family/publisher facets.
///
/// # Errors
/// [`StorageError::Sqlite`] on any `SQLite` failure.
pub(crate) fn load_index_and_offers(conn: &Connection) -> Result<CatalogLoad, StorageError> {
    let extra_start = COLUMNS.split(", ").count();
    let run = || -> rusqlite::Result<CatalogLoad> {
        let mut records: Vec<ModelRecord> = Vec::new();
        let mut by_key: HashMap<String, ModelOffers> = HashMap::new();
        let mut key_of: HashMap<(String, String), String> = HashMap::new();
        let mut family_map: HashMap<String, (String, u32)> = HashMap::new();
        let mut publisher_map: HashMap<String, (String, HashSet<String>)> = HashMap::new();
        let mut labs: HashSet<String> = HashSet::new();
        let mut statement = conn.prepare_cached(&format!(
            "SELECT {COLUMNS}, model_key, publisher, publisher_name \
             FROM model_catalog ORDER BY family, model_id"
        ))?;
        let rows = statement.query_map([], |row| {
            let record = row_record(row)?;
            let key: String = row.get(extra_start)?;
            let publisher: String = row.get(extra_start + 1)?;
            let publisher_name: String = row.get(extra_start + 2)?;
            Ok((record, key, publisher, publisher_name))
        })?;
        for row in rows {
            let (record, key, publisher, publisher_name) = row?;
            if let Some((prefix, _)) = record.canonical_id.split_once('/')
                && !prefix.is_empty()
            {
                labs.insert(prefix.to_owned());
            }
            let fam = family_map
                .entry(record.family.clone())
                .or_insert_with(|| (record.family_name.clone(), 0));
            if record.family_name > fam.0 {
                fam.0.clone_from(&record.family_name);
            }
            fam.1 = fam.1.saturating_add(1);

            let pub_entry = publisher_map
                .entry(publisher.clone())
                .or_insert_with(|| (publisher_name.clone(), HashSet::new()));
            if publisher_name > pub_entry.0 {
                pub_entry.0 = publisher_name;
            }
            if !pub_entry.1.contains(&key) {
                pub_entry.1.insert(key.clone());
            }
            let offer = offer_from_record(&record);
            key_of.insert(
                (record.family.clone(), record.model_id.clone()),
                key.clone(),
            );
            let entry = by_key.entry(key).or_default();
            entry.publisher = publisher;
            entry.offers.push(offer);
            records.push(record);
        }
        let mut families: Vec<ModelCatalogFamily> = family_map
            .into_iter()
            .map(|(id, (name, models))| ModelCatalogFamily {
                id,
                name,
                models,
                lab: false,
            })
            .collect();
        families.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut publishers: Vec<ModelCatalogFamily> = publisher_map
            .into_iter()
            .map(|(id, (name, keys))| ModelCatalogFamily {
                lab: labs.contains(&id),
                id,
                name,
                models: u32::try_from(keys.len()).unwrap_or(u32::MAX),
            })
            .collect();
        publishers.sort_by(|a, b| {
            b.lab
                .cmp(&a.lab)
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(CatalogLoad {
            index: CatalogIndex::from_records(records),
            offers: by_key,
            key_of,
            families,
            publishers,
        })
    };
    run().map_err(StorageError::from)
}

/// Sets the catalog prices of a listed `row`: when its global pricing is `dynamic` with a
/// chosen `catalog_family`, uses that family's priced offer (falling back to the default offer
/// if the family no longer prices the model); otherwise uses the model's default (official,
/// else reference) and records which basis produced them.
pub(super) fn stamp_default(row: &mut ModelCatalogRow, offers: &ModelOffers) {
    let priced = if row.pricing.mode == PricingMode::Dynamic && row.pricing.catalog_family.is_some()
    {
        decide(
            &row.model_id,
            &offers.publisher,
            &offers.offers,
            PricingRows {
                global: Some(&row.pricing),
                ..PricingRows::default()
            },
        )
    } else {
        default_price(&offers.publisher, &row.model_id, &offers.offers)
    };
    let Some(priced) = priced else {
        row.price_basis = Some(DefaultBasis::None);
        return;
    };
    let price = priced.price;
    row.input_per_mtok = Some(price.input_per_mtok);
    row.output_per_mtok = Some(price.output_per_mtok);
    row.cache_read_per_mtok = price.cache_read_per_mtok;
    row.cache_write_per_mtok = price.cache_write_per_mtok;
    row.reasoning_per_mtok = price.reasoning_per_mtok;
    row.currency = price.currency;
    row.price_basis = Some(match priced.basis.kind {
        PriceBasisKind::Official => DefaultBasis::Official,
        PriceBasisKind::Model
            if priced.basis.family.as_deref() == Some(offers.publisher.as_str()) =>
        {
            DefaultBasis::Official
        }
        _ => DefaultBasis::Reference,
    });
    row.basis_family = priced.basis.family;
    row.basis_family_name = priced.basis.family_name;
    row.reference_from = priced.basis.reference_from;
}
