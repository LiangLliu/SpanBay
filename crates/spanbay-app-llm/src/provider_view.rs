//! The provider record the Providers page reads: the stored provider plus masked hints of its
//! write-only extra header secrets.
//!
//! Single responsibility: wrap [`Provider`] into a [`ProviderView`] with masked hints of the
//! write-only header secrets (never a value). Writes stay with `llm_provider_save_impl`; internal
//! callers keep using the stored [`Provider`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use spanbay_store::DbConnection as Connection;

use super::providers::llm_provider_save_guarded_impl;
use super::with_connection;
use crate::app::AppState;
use crate::error::AppError;
use crate::llm::store::{self, Provider};

/// A stored provider with its extra-header secret hints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderView {
    /// The stored provider; its fields stay at the top level of the JSON.
    #[serde(flatten)]
    pub provider: Provider,
    /// Extra request header name -> masked hint of its secret (`SecretStore::hint`; empty when
    /// the secret is unset). Values are write-only.
    pub extra_header_hints: BTreeMap<String, String>,
}

/// The [`ProviderView`] of `provider`.
fn view_of(connection: &Connection, provider: Provider) -> Result<ProviderView, AppError> {
    let extra_header_hints = if provider.quirks.extra_headers.is_empty() {
        BTreeMap::new()
    } else {
        store::provider_header_hints(connection, &provider)?.extra
    };
    Ok(ProviderView {
        extra_header_hints,
        provider,
    })
}

/// Every provider as a [`ProviderView`], in display order.
///
/// # Errors
/// [`AppError::Database`] on failure.
pub fn llm_provider_list_view_impl(state: &AppState) -> Result<Vec<ProviderView>, AppError> {
    with_connection(state, |connection| {
        store::list_providers(connection)?
            .into_iter()
            .map(|provider| view_of(connection, provider))
            .collect()
    })
}

/// [`llm_provider_save_guarded_impl`] returning the saved provider as a [`ProviderView`]: the page
/// gets the hints of the secrets it just wrote (an empty header value deletes its secret, a value
/// equal to its own placeholder leaves it unchanged).
///
/// # Errors
/// As [`llm_provider_save_guarded_impl`].
pub fn llm_provider_save_view_impl(
    state: &AppState,
    provider: Provider,
    options: store::SaveProviderOptions,
) -> Result<ProviderView, AppError> {
    let saved = llm_provider_save_guarded_impl(state, provider, options)?;
    with_connection(state, |connection| view_of(connection, saved))
}
