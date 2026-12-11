//! Bulk reads for price views assembled outside the store.

use std::collections::HashMap;

use rusqlite::Connection;

use spanbay_llm_domain::llm::providers::Provider;
use spanbay_model::model_catalog::{
    ModelCatalogFamily, ModelCatalogQuery, ModelCatalogRow, UNLISTED_PREFIX,
};

use super::{KEYED_ALL, KeyedPricing, list_aliases, list_provider_pricing, read_keyed};
use crate::StorageError;
use crate::llm::catalog::{self, CatalogIndex, ModelOffers};
use crate::llm::store::{list_models, list_providers};

/// Most offer rows a model detail view lists.
const DETAIL_OFFER_LIMIT: u32 = 500;

/// Everything a price view needs: catalog offers, pricing rows, provider bases, aliases,
/// providers and enabled models. Separate reads in one pass, not a transactional snapshot.
#[derive(Debug)]
pub struct PriceBookSnapshot {
    /// The whole catalog index.
    pub index: CatalogIndex,
    /// Every catalog model's offers: `model_key -> offers`.
    pub offers: HashMap<String, ModelOffers>,
    /// The model of every catalog row: `(family, model_id) -> model_key`.
    pub key_of: HashMap<(String, String), String>,
    /// Every catalog family with its row count, sorted by display name then id.
    pub families: Vec<ModelCatalogFamily>,
    /// Every catalog publisher with its model count (labs first).
    pub publishers: Vec<ModelCatalogFamily>,
    /// Every pricing row, ordered by provider then model, those never keyed included.
    pub pricing: Vec<KeyedPricing>,
    /// The catalog family each provider follows: `provider_id -> family`.
    pub bases: HashMap<String, String>,
    /// Every alias: `(provider_id, model_id) -> model_key`.
    pub aliases: HashMap<(String, String), String>,
    /// Every provider.
    pub providers: Vec<Provider>,
    /// Every enabled model: `(provider_id, model_id)`.
    pub models: Vec<(String, String)>,
}

/// Reads everything [`PriceBookSnapshot`] holds in one pass.
///
/// # Errors
/// [`StorageError::Sqlite`] on `SQLite` failure.
pub fn load_price_book_snapshot(
    connection: &Connection,
) -> Result<PriceBookSnapshot, StorageError> {
    let catalog = catalog::load_index_and_offers(connection)?;
    Ok(PriceBookSnapshot {
        index: catalog.index,
        offers: catalog.offers,
        key_of: catalog.key_of,
        families: catalog.families,
        publishers: catalog.publishers,
        pricing: read_keyed(connection, KEYED_ALL, &[])?,
        bases: list_provider_pricing(connection)?
            .into_iter()
            .map(|basis| (basis.provider_id, basis.catalog_family))
            .collect(),
        aliases: list_aliases(connection)?
            .into_iter()
            .map(|alias| ((alias.provider_id, alias.model_id), alias.model_key))
            .collect(),
        providers: list_providers(connection)?,
        models: list_models(connection, None)?
            .into_iter()
            .filter(|model| model.enabled)
            .map(|model| (model.provider_id, model.model_id))
            .collect(),
    })
}

/// Catalog row and offers for one model detail view.
#[derive(Debug)]
pub struct ModelDetailCatalog {
    pub row: Option<ModelCatalogRow>,
    pub offers: Vec<ModelCatalogRow>,
}

/// Reads the catalog row and offer rows for `model_key` with precomputed `in_use` provider count.
///
/// # Errors
/// [`StorageError::Sqlite`] on `SQLite` failure.
pub fn model_detail_catalog(
    connection: &Connection,
    model_key: &str,
    in_use: u32,
    cached_offers: Option<&ModelOffers>,
) -> Result<ModelDetailCatalog, StorageError> {
    let offers = if model_key.starts_with(UNLISTED_PREFIX) {
        Vec::new()
    } else {
        catalog::list_page(
            connection,
            &ModelCatalogQuery {
                model_key: Some(model_key.to_owned()),
                limit: Some(DETAIL_OFFER_LIMIT),
                ..Default::default()
            },
            &HashMap::new(),
        )?
        .rows
    };
    Ok(ModelDetailCatalog {
        row: catalog::model_row(connection, model_key, in_use, cached_offers)?,
        offers,
    })
}
