//! The secrets of a provider: extra request headers, custom balance-query headers and the proxy
//! password.
//!
//! Single responsibility: keep header *values* out of `llm_providers` (they go to the secret
//! store; the row keeps names and `{{secret:...}}` placeholders), resolve them again for sending,
//! and delete them with the provider. A value never appears in an error, a log line or a DTO.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::secrets::SecretRef;
use spanbay_llm_domain::llm::balance_state::{
    CustomBalanceQuery, CustomHeaderRef, ResolvedHeaders,
};
use spanbay_llm_domain::llm::providers::Provider;
use spanbay_llm_domain::llm::providers::origin_label;
use spanbay_model::variables::{contains_global_ref, resolve_global_template};
use spanbay_model::wire::Quirks;

use super::json_text;
#[cfg(test)]
#[cfg(test)]
use super::providers::get_provider;
use crate::secrets;
use crate::workspace::resolve_global_scopes;
use crate::{StorageError, Tx};

/// What opens a placeholder; a header value holding it must be exactly this provider's own.
pub(super) const PLACEHOLDER_OPEN: &str = "{{secret:";

pub(super) fn header_secret(provider_id: &str, name: &str) -> SecretRef {
    SecretRef(format!("llm.{provider_id}.header.{name}"))
}

pub(super) fn balance_header_secret(provider_id: &str, name: &str) -> SecretRef {
    SecretRef(format!("llm.{provider_id}.balance.header.{name}"))
}

pub(super) fn proxy_secret(provider_id: &str) -> SecretRef {
    SecretRef(format!("llm.provider.{provider_id}.proxy_password"))
}

/// Moves the password in `proxy_url` into the secret store under the provider's proxy ref and
/// returns the masked URL (keeping any stored password when the URL is already masked).
///
/// # Errors
/// [`StorageError::Sqlite`] on SQLite failure.
pub(super) fn split_proxy_password(
    tx: &Tx<'_>,
    provider_id: &str,
    proxy_url: &str,
    now_ms: i64,
) -> Result<String, StorageError> {
    let proxy_url = proxy_url.trim();
    let reference = proxy_secret(provider_id);
    if contains_global_ref(proxy_url) {
        // Keep `{{global.KEY}}` template intact rather than duplicating into provider vault.
        secrets::delete(tx, reference.as_str())?;
        return Ok(proxy_url.to_owned());
    }
    let split = spanbay_base::proxy_url::split(proxy_url);
    if let Some(password) = split.password {
        secrets::put(tx, reference.as_str(), &password, now_ms)?;
    } else if !split.is_masked {
        secrets::delete(tx, reference.as_str())?;
    }
    Ok(split.masked)
}

/// Puts the stored password back into a masked proxy URL, for the HTTP clients; the DTO still
/// serializes it masked. A `{{global.KEY}}` template stays intact until runtime resolution.
pub(super) fn hydrate_proxy(
    connection: &Connection,
    provider: &mut Provider,
) -> Result<(), StorageError> {
    if provider.proxy_url.is_empty() || contains_global_ref(&provider.proxy_url) {
        return Ok(());
    }
    if let Some(password) = secrets::get(connection, proxy_secret(&provider.id).as_str())? {
        provider.proxy_url = spanbay_base::proxy_url::restore(&provider.proxy_url, &password);
    }
    Ok(())
}

/// Replaces every plaintext header value of `quirks` by its placeholder and stores the value
/// under [`header_secret`]; deletes the secrets of headers that are gone. Placeholders of the
/// provider's own headers and explicit `{{global.KEY}}` templates pass through without duplicating
/// secrets; any other `{{secret:...}}` is refused, so a header can never read another provider's
/// or key's secret.
///
/// # Errors
/// [`StorageError::Validation`] naming the header (never its value).
pub(super) fn split_extra_headers(
    tx: &Tx<'_>,
    provider_id: &str,
    quirks: &Quirks,
    now_ms: i64,
) -> Result<Quirks, StorageError> {
    let mut split = quirks.clone();
    for (name, value) in &mut split.extra_headers {
        let own = header_secret(provider_id, name);
        if *value == own.placeholder() {
            continue;
        }
        if value.contains(PLACEHOLDER_OPEN) {
            return Err(StorageError::validation(format!(
                "the {name} header cannot reference a secret"
            )));
        }
        if contains_global_ref(value) {
            secrets::delete(tx, own.as_str())?;
            continue;
        }
        if value.is_empty() {
            secrets::delete(tx, own.as_str())?;
            continue;
        }
        secrets::put(tx, own.as_str(), value, now_ms)?;
        *value = own.placeholder();
    }
    if let Some(stored) = stored_quirks(tx, provider_id)? {
        for name in stored.extra_headers.keys() {
            if !split.extra_headers.contains_key(name) {
                secrets::delete(tx, header_secret(provider_id, name).as_str())?;
            }
        }
    }
    Ok(split)
}

fn stored_quirks(
    connection: &Connection,
    provider_id: &str,
) -> Result<Option<Quirks>, StorageError> {
    let text: Option<String> = connection
        .query_row(
            "SELECT quirks_json FROM llm_providers WHERE id = ?1",
            params![provider_id],
            |row| row.get(0),
        )
        .optional()?;
    // An unreadable stored value only means there is nothing to compare against.
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
}

/// The extra headers of `provider` with every `{{secret:...}}` and `{{global.KEY}}` placeholder
/// resolved, ready to send.
///
/// # Errors
/// [`StorageError::Validation`] naming the header when its secret or global variable is missing or its
/// value references a secret that is not the header's own.
pub fn resolve_provider_headers(
    connection: &Connection,
    provider: &Provider,
) -> Result<BTreeMap<String, String>, StorageError> {
    let mut global_scopes = None;
    resolve_provider_headers_with_scopes(connection, provider, &mut global_scopes)
}

/// [`resolve_provider_headers`] sharing a caller-owned lazy `VariableScopes` slot across providers.
pub fn resolve_provider_headers_with_scopes(
    connection: &Connection,
    provider: &Provider,
    global_scopes: &mut Option<spanbay_model::variables::VariableScopes>,
) -> Result<BTreeMap<String, String>, StorageError> {
    let references: Vec<String> = provider
        .quirks
        .extra_headers
        .iter()
        .filter_map(|(name, value)| {
            let own = header_secret(&provider.id, name);
            (*value == own.placeholder()).then(|| own.as_str().to_owned())
        })
        .collect();
    let mut stored_values = secrets::get_many(connection, &references)?;
    let mut resolved = BTreeMap::new();
    for (name, value) in &provider.quirks.extra_headers {
        let own = header_secret(&provider.id, name);
        let text = if *value == own.placeholder() {
            stored_values.remove(own.as_str()).ok_or_else(|| {
                StorageError::validation(format!("the secret of the {name} header is missing"))
            })?
        } else if value.contains(PLACEHOLDER_OPEN) {
            return Err(StorageError::validation(format!(
                "the {name} header references a secret that is not its own"
            )));
        } else {
            value.clone()
        };
        let text = if contains_global_ref(&text) {
            let scopes = match global_scopes.as_ref() {
                Some(scopes) => scopes,
                None => global_scopes.insert(resolve_global_scopes(connection)?),
            };
            resolve_global_template(&text, scopes).map_err(|error| {
                StorageError::validation(format!("the {name} header has {error}"))
            })?
        } else {
            text
        };
        resolved.insert(name.clone(), text);
    }
    Ok(resolved)
}

fn stored_balance_headers(
    connection: &Connection,
    provider_id: &str,
) -> Result<Vec<String>, StorageError> {
    Ok(stored_custom_balance(connection, provider_id)?
        .map(|query| {
            query
                .headers
                .into_iter()
                .map(|header| header.name)
                .collect()
        })
        .unwrap_or_default())
}

/// The custom balance query stored for `provider_id`: names and references, never values.
pub(super) fn stored_custom_balance(
    connection: &Connection,
    provider_id: &str,
) -> Result<Option<CustomBalanceQuery>, StorageError> {
    let text: Option<Option<String>> = connection
        .query_row(
            "SELECT custom_balance_json FROM llm_providers WHERE id = ?1",
            params![provider_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(text
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok()))
}

/// The stored form of `query` for [`super::save_provider`]: canonical secret references, no
/// resolved values, validated; the header secrets of a query it no longer lists are deleted.
///
/// A header whose value is not stored yet is kept as is: the balance runner reports the missing
/// secret, and an import that carries the query but not the value still saves the provider.
///
/// # Errors
/// [`StorageError::Validation`] for a query [`CustomBalanceQuery::validate`] refuses.
pub(super) fn stored_custom_balance_json(
    tx: &Tx<'_>,
    provider_id: &str,
    query: Option<&CustomBalanceQuery>,
    base_url: &str,
    same_base: bool,
) -> Result<Option<String>, StorageError> {
    let before = stored_custom_balance(tx, provider_id)?;
    let previous: Vec<String> = before
        .iter()
        .flat_map(|query| query.headers.iter().map(|header| header.name.clone()))
        .collect();
    let scopes = query
        .is_some_and(|query| contains_global_ref(&query.url))
        .then(|| resolve_global_scopes(tx))
        .transpose()?;
    let stored = query
        .map(|query| {
            let mut stored = canonical_balance_query(provider_id, query);
            let mut for_check = stored.clone();
            if let Some(scopes) = scopes.as_ref()
                && contains_global_ref(&for_check.url)
            {
                for_check.url = resolve_global_template(&for_check.url, scopes).map_err(|err| {
                    StorageError::validation(format!("the custom balance URL has {err}"))
                })?;
            }
            // A cross-host confirmation is this machine's, given for one balance URL beside
            // one base URL. A save keeps it only when both stay; a caller's (or a file's) flag
            // never counts on its own.
            stored.cross_host = for_check.is_cross_host(std::slice::from_ref(&base_url.to_owned()))
                && same_base
                && before.as_ref().is_some_and(|before| {
                    before.cross_host && origin_label(&before.url) == origin_label(&query.url)
                });
            for_check.validate().map_err(StorageError::validation)?;
            Ok::<_, StorageError>(stored)
        })
        .transpose()?;
    delete_dropped_balance_secrets(tx, provider_id, &previous, stored.as_ref())?;
    stored.as_ref().map(json_text).transpose()
}

/// `query` as stored: no resolved values, every header pointing at its canonical secret ref.
/// `cross_host` is the input's; the caller decides it.
fn canonical_balance_query(provider_id: &str, query: &CustomBalanceQuery) -> CustomBalanceQuery {
    let mut stored = query.clone();
    stored.resolved_headers = ResolvedHeaders::default();
    stored.headers = query
        .headers
        .iter()
        .map(|header| CustomHeaderRef {
            name: header.name.clone(),
            secret_ref: balance_header_secret(provider_id, &header.name)
                .as_str()
                .to_owned(),
        })
        .collect();
    stored
}

/// Deletes the header secrets of the `previous` header names that `stored` no longer lists.
fn delete_dropped_balance_secrets(
    tx: &Tx<'_>,
    provider_id: &str,
    previous: &[String],
    stored: Option<&CustomBalanceQuery>,
) -> Result<(), StorageError> {
    let kept: BTreeSet<&str> = stored
        .iter()
        .flat_map(|query| query.headers.iter().map(|header| header.name.as_str()))
        .collect();
    for name in previous.iter().filter(|name| !kept.contains(name.as_str())) {
        secrets::delete(tx, balance_header_secret(provider_id, name).as_str())?;
    }
    Ok(())
}

/// Saves (or, with `None`, removes) the custom balance query of a provider.
///
/// `header_values` maps a header name to its new plaintext value; it goes to the secret store
/// under `llm.<provider_id>.balance.header.<NAME>` and the stored JSON keeps the name and that
/// reference only. A header of the query without a value here keeps its stored secret; one that
/// has none yet is an error. Secrets of headers the query no longer lists are deleted.
///
/// # Errors
/// [`StorageError::NotFound`] when the provider does not exist, [`StorageError::Validation`] for an
/// invalid query or a header without a value (naming the header, never its value).
#[cfg(test)]
pub(crate) fn set_custom_balance(
    tx: &Tx<'_>,
    provider_id: &str,
    query: Option<&CustomBalanceQuery>,
    header_values: &BTreeMap<String, String>,
    now_ms: i64,
) -> Result<(), StorageError> {
    let Some(provider) = get_provider(tx, provider_id)? else {
        return Err(StorageError::not_found(format!(
            "provider {provider_id} not found"
        )));
    };
    let previous = stored_balance_headers(tx, provider_id)?;
    let stored = match query {
        None => None,
        Some(query) => {
            let mut stored = canonical_balance_query(provider_id, query);
            let mut for_check = stored.clone();
            let need_scopes =
                contains_global_ref(&for_check.url) || contains_global_ref(&provider.base_url);
            let resolved_base = if need_scopes {
                let scopes = resolve_global_scopes(tx)?;
                if contains_global_ref(&for_check.url) {
                    for_check.url =
                        resolve_global_template(&for_check.url, &scopes).map_err(|err| {
                            StorageError::validation(format!("the custom balance URL has {err}"))
                        })?;
                }
                if contains_global_ref(&provider.base_url) {
                    spanbay_model::variables::resolve_global_template_lenient(
                        &provider.base_url,
                        &scopes,
                    )
                } else {
                    provider.base_url.clone()
                }
            } else {
                provider.base_url.clone()
            };
            for_check.validate().map_err(StorageError::validation)?;
            // A query on another host than the provider's needs the user's confirmation, which
            // is recorded; on the provider's own host the flag is cleared.
            let cross_host = for_check.is_cross_host(std::slice::from_ref(&resolved_base));
            if cross_host && !query.cross_host {
                return Err(spanbay_base::error::AppError::confirmation_required(
                    "the balance URL is on another host than the provider: confirm to save it",
                )
                .into());
            }
            stored.cross_host = cross_host;
            for header in &stored.headers {
                match header_values.get(&header.name) {
                    Some(value) => {
                        secrets::put(tx, &header.secret_ref, value, now_ms)?;
                    }
                    None if secrets::get(tx, &header.secret_ref)?.is_some() => {}
                    None => {
                        return Err(StorageError::validation(format!(
                            "the {} header needs a value",
                            header.name
                        )));
                    }
                }
            }
            Some(stored)
        }
    };
    delete_dropped_balance_secrets(tx, provider_id, &previous, stored.as_ref())?;
    let json = stored.as_ref().map(json_text).transpose()?;
    tx.execute(
        "UPDATE llm_providers SET custom_balance_json = ?2 WHERE id = ?1",
        params![provider_id, json],
    )?;
    Ok(())
}

/// The saved custom balance query of a provider with its header values and `{{global.KEY}}`
/// references resolved, ready for the balance runner; `None` when the provider has no query.
///
/// # Errors
/// [`StorageError::Validation`] naming the header whose secret or global variable is missing.
pub fn resolved_custom_balance(
    connection: &Connection,
    provider_id: &str,
) -> Result<Option<CustomBalanceQuery>, StorageError> {
    let Some(mut query) = stored_custom_balance(connection, provider_id)? else {
        return Ok(None);
    };
    let mut global_scopes = None;
    if contains_global_ref(&query.url) {
        let scopes = global_scopes.insert(resolve_global_scopes(connection)?);
        query.url = resolve_global_template(&query.url, scopes).map_err(|error| {
            StorageError::validation(format!("the custom balance URL has {error}"))
        })?;
    }
    let mut headers = Vec::with_capacity(query.headers.len());
    for header in &query.headers {
        let raw_value = secrets::get(
            connection,
            balance_header_secret(provider_id, &header.name).as_str(),
        )?
        .ok_or_else(|| {
            StorageError::validation(format!(
                "the secret of the {} header is missing",
                header.name
            ))
        })?;
        let value = if contains_global_ref(&raw_value) {
            let scopes = match global_scopes.as_ref() {
                Some(scopes) => scopes,
                None => global_scopes.insert(resolve_global_scopes(connection)?),
            };
            resolve_global_template(&raw_value, scopes).map_err(|error| {
                StorageError::validation(format!("the {} balance header has {error}", header.name))
            })?
        } else {
            raw_value
        };
        headers.push((header.name.clone(), value));
    }
    query.resolved_headers = ResolvedHeaders(headers);
    Ok(Some(query))
}

/// The masked hints of a provider's write-only header secrets. Never a value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderHints {
    /// Extra request header name -> hint of its secret (or `{{global.KEY}}` template; empty when unset).
    pub extra: BTreeMap<String, String>,
    /// Custom balance query header name -> hint of its secret (empty when unset).
    pub balance: BTreeMap<String, String>,
}

/// The [`HeaderHints`] of `provider`: one entry per extra header and per header of its saved
/// custom balance query, the masked hint of the stored secret (or global template reference) or
/// an empty string when none is.
///
/// # Errors
/// [`StorageError::Sqlite`] when the secret store cannot be read.
pub fn provider_header_hints(
    connection: &Connection,
    provider: &Provider,
) -> Result<HeaderHints, StorageError> {
    let hint_of = |reference: &SecretRef| -> Result<String, StorageError> {
        Ok(secrets::hint(connection, reference.as_str())?.hint)
    };
    let mut hints = HeaderHints::default();
    for (name, raw) in &provider.quirks.extra_headers {
        let hint = if contains_global_ref(raw) {
            raw.clone()
        } else {
            hint_of(&header_secret(&provider.id, name))?
        };
        hints.extra.insert(name.clone(), hint);
    }
    for header in provider
        .custom_balance
        .iter()
        .flat_map(|query| &query.headers)
    {
        hints.balance.insert(
            header.name.clone(),
            hint_of(&balance_header_secret(&provider.id, &header.name))?,
        );
    }
    Ok(hints)
}

/// Deletes every secret of a provider's own (extra headers, custom balance headers); the secrets
/// of its keys are deleted by the key code.
pub(super) fn delete_provider_secrets(tx: &Tx<'_>, provider_id: &str) -> Result<(), StorageError> {
    if let Some(quirks) = stored_quirks(tx, provider_id)? {
        for name in quirks.extra_headers.keys() {
            secrets::delete(tx, header_secret(provider_id, name).as_str())?;
        }
    }
    for name in stored_balance_headers(tx, provider_id)? {
        secrets::delete(tx, balance_header_secret(provider_id, &name).as_str())?;
    }
    secrets::delete(tx, proxy_secret(provider_id).as_str())?;
    Ok(())
}
