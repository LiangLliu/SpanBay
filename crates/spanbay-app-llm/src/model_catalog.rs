//! The "Models & pricing" use-cases: the catalog list, its models.dev sync (manual and the
//! delayed automatic one), the user's own models and the pricing rows.
//!
//! The UI-agnostic entry points over `llm::catalog` and
//! `llm::store::pricing`. A sync downloads on the async side, then parses and writes on the
//! blocking pool in one transaction; a failure keeps every old row and records the reason. The
//! automatic sync only runs while the setting `ai.providers.catalog_auto_refresh` is on (read
//! live on every check), starts 2 s after launch and then sleeps until the sync is due (at most
//! 6 h, at least a minute; ten minutes while the setting is off), woken early when the interval
//! changes or a manual sync finishes; it waits 24 h after a failed attempt and stops with the
//! background token. An applied sync announces `CatalogChanged`. Defaults precedence, for the record: a value the provider reported or the user
//! set on a provider model row beats the catalog row, which beats unknown.

use std::sync::Arc;
use std::time::{Duration, Instant};

use spanbay_app_state::AppState;
use spanbay_base::cancel::{CancelToken, until_cancelled};
use spanbay_base::error::AppError;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_base::time;
use spanbay_llm::llm::events::LlmEvent;
use spanbay_llm::llm::models_dev;
use spanbay_llm::llm::price_book::{
    ModelPriceDetail, PriceBook, ProviderPricingView, UnlistedModel,
};
use spanbay_llm::llm::store;
use spanbay_llm::llm::{catalog, catalog_fetch};
use spanbay_model::model_catalog::{
    MODELS_DEV_URL, ModelAlias, ModelCatalogFamily, ModelCatalogPage, ModelCatalogQuery,
    ModelCatalogRow, ModelCatalogStatus, ModelCatalogSyncReport, ModelPricing, UserModelInput,
};
use spanbay_store::write;

use super::balance::{background_token, begin_flight};

/// The automatic sync waits this long after launch before its first non-blocking check.
pub(super) const AUTO_SYNC_FIRST_DELAY: Duration = Duration::from_secs(2);
/// The longest the automatic sync sleeps before it re-checks whether it is due.
pub(super) const AUTO_SYNC_RECHECK: Duration = Duration::from_secs(6 * 60 * 60);
/// How often the automatic sync re-reads the setting while it is off.
const AUTO_SYNC_OFF_RECHECK: Duration = Duration::from_secs(10 * 60);
/// The shortest sleep between two checks (a due time in the past is checked after this).
const AUTO_SYNC_MIN_WAIT: Duration = Duration::from_secs(60);
/// The job name of a catalog sync: one at a time.
const CATALOG_FLIGHT: &str = "catalog";

fn auto_sync_enabled(state: &AppState) -> bool {
    state.settings().ai.providers.catalog_auto_refresh
}

/// Returns the version-keyed cached [`PriceBook`] (zero DB/pool hop on cache hit).
async fn price_book_async(state: &AppState) -> Result<Arc<PriceBook>, AppError> {
    if let Some(book) = state.llm.cached_price_book() {
        return Ok(book);
    }
    let llm = Arc::clone(&state.llm);
    state
        .db_blocking(move |connection| llm.price_book_with(connection))
        .await
}

/// Every catalog family with its row count, ordered by display name then id.
pub async fn llm_catalog_families(state: &AppState) -> Result<Vec<ModelCatalogFamily>, AppError> {
    if let Some(book) = state.llm.cached_price_book() {
        return Ok(book.families().to_vec());
    }
    state.db_blocking(catalog::list_catalog_families).await
}

/// One page of the catalog: lab models, the user's own and the models the user's providers serve,
/// each at its default catalog price.
pub async fn llm_model_catalog_list(
    state: &AppState,
    query: ModelCatalogQuery,
) -> Result<ModelCatalogPage, AppError> {
    let llm = Arc::clone(&state.llm);
    state
        .db_blocking(move |connection| {
            let book = llm.price_book_with(connection)?;
            catalog::list_page_with(
                connection,
                &query,
                book.in_use(),
                Some(book.offers()),
                Some(book.publishers()),
            )
        })
        .await
}

/// One model's prices: its default, its every-provider row, its catalog offers and its price at
/// every provider of the user's that serves it.
pub async fn llm_model_price_detail(
    state: &AppState,
    model_key: String,
) -> Result<ModelPriceDetail, AppError> {
    let llm = Arc::clone(&state.llm);
    state
        .db_blocking(move |connection| {
            llm.price_book_with(connection)?
                .detail(connection, model_key.trim())
        })
        .await
}

/// The enabled models of the user's providers that no catalog row matches.
pub async fn llm_model_unlisted(state: &AppState) -> Result<Vec<UnlistedModel>, AppError> {
    Ok(price_book_async(state).await?.unlisted())
}

/// Saves that a provider's model id is a catalog model, removing any stale provider-level
/// `model_pricing` row for `(provider_id, model_id)` in the same transaction so the mapped model
/// follows catalog pricing (callers setting an explicit override save it afterwards).
///
/// # Errors
/// [`AppError::Validation`] for an unknown model or provider, [`AppError::Database`] on failure.
pub async fn llm_model_alias_save(
    state: &AppState,
    alias: ModelAlias,
) -> Result<ModelAlias, AppError> {
    let (saved, cleared_pricing) = state
        .db_blocking(move |connection| {
            if store::get_provider(connection, alias.provider_id.trim())?.is_none() {
                return Err(AppError::validation(format!(
                    "provider {} not found",
                    alias.provider_id
                )));
            }
            Ok(write(connection, |tx| {
                store::save_alias_clearing_pricing(tx, alias, time::now_ms())
            })?)
        })
        .await?;
    state.llm.touch();
    state.sync.notify_changed();
    if cleared_pricing {
        state.llm.emit(LlmEvent::ModelsChanged {
            provider_id: saved.provider_id.clone(),
        });
    }
    state.llm.emit(LlmEvent::CatalogChanged);
    Ok(saved)
}

/// Removes a saved catalog alias for `(provider_id, model_id)`; returns `true` when one existed.
pub async fn llm_model_alias_delete(
    state: &AppState,
    provider_id: String,
    model_id: String,
) -> Result<bool, AppError> {
    let deleted = state
        .db_blocking(move |connection| {
            write(connection, |tx| {
                store::delete_alias(tx, provider_id.trim(), model_id.trim())
            })
        })
        .await?;
    if deleted {
        state.llm.touch();
        state.sync.notify_changed();
        state.llm.emit(LlmEvent::CatalogChanged);
    }
    Ok(deleted)
}

/// Every provider of the user's with its catalog basis.
pub async fn llm_provider_pricing_list(
    state: &AppState,
) -> Result<Vec<ProviderPricingView>, AppError> {
    Ok(price_book_async(state).await?.provider_views())
}

/// Makes a provider follow a models.dev provider's catalog prices (`None`: the official ones);
/// returns every provider's basis afterwards.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown provider, [`AppError::Validation`] for an unknown
/// family, [`AppError::Database`] on failure.
pub async fn llm_provider_pricing_save(
    state: &AppState,
    provider_id: String,
    catalog_family: Option<String>,
) -> Result<Vec<ProviderPricingView>, AppError> {
    state
        .db_blocking(move |connection| {
            if store::get_provider(connection, &provider_id)?.is_none() {
                return Err(AppError::not_found(format!(
                    "provider {provider_id} not found"
                )));
            }
            Ok(write(connection, |tx| {
                store::save_provider_pricing(
                    tx,
                    &provider_id,
                    catalog_family.as_deref(),
                    time::now_ms(),
                )
            })?)
        })
        .await?;
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::CatalogChanged);
    Ok(price_book_async(state).await?.provider_views())
}

/// Where the catalog stands: size, last sync and the automatic-sync schedule.
pub fn llm_model_catalog_status(state: &AppState) -> Result<ModelCatalogStatus, AppError> {
    let auto_sync = auto_sync_enabled(state);
    Ok(catalog::sync_status(&*state.db().conn()?, auto_sync)?)
}

/// Downloads `url`, parses it and applies it. Any failure but a cancel is recorded in the sync
/// state, and the catalog is left as it was.
async fn sync_from(
    state: &AppState,
    client: &reqwest::Client,
    url: &str,
    cancel: Option<&CancelToken>,
) -> Result<ModelCatalogSyncReport, AppError> {
    let started = Instant::now();
    let applied = async {
        let body = catalog_fetch::download(client, url, cancel).await?;
        state
            .db_blocking(move |connection| {
                let now = time::now_ms();
                let parsed = models_dev::parse_remote(&body, now)?;
                let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                write(connection, |tx| {
                    catalog::apply_sync(tx, &parsed.records, now, elapsed)
                })
            })
            .await
    }
    .await;
    match applied {
        Ok(report) => {
            // Prices are cached per configuration version: a sync can change them.
            state.llm.touch();
            state.llm.emit(LlmEvent::CatalogChanged);
            Ok(report)
        }
        Err(error) => {
            if !error.is_cancelled() {
                let message = error.message().to_owned();
                // Best effort: the original error is what the caller needs.
                let _ = state
                    .db_blocking(move |connection| {
                        write(connection, |tx| {
                            catalog::record_failure(tx, &message, time::now_ms())
                        })
                    })
                    .await;
                state.llm.emit(LlmEvent::CatalogChanged);
            }
            Err(error)
        }
    }
}

/// Syncs the catalog from models.dev now (manual "Sync now"): `GET https://models.dev/api.json`,
/// 30 s, at most 16 MiB, redirects not followed. Only
/// `models.dev` rows are written; user rows and pricing are never touched; rows models.dev no
/// longer lists are kept.
///
/// # Errors
/// [`AppError::Network`] on download failure, [`AppError::Validation`] for a body that is not a
/// catalog, [`AppError::Cancelled`] when cancelled.
pub async fn llm_model_catalog_sync(
    state: &AppState,
    cancel_token: Option<String>,
) -> Result<ModelCatalogSyncReport, AppError> {
    sync_manual_from(state, MODELS_DEV_URL, cancel_token).await
}

pub(super) async fn sync_manual_from(
    state: &AppState,
    url: &str,
    cancel_token: Option<String>,
) -> Result<ModelCatalogSyncReport, AppError> {
    let guard = state.cancellations.register(cancel_token.as_deref())?;
    // Single flight both ways: the automatic sync skips its turn while this one holds the name,
    // and this one refuses while another sync holds it (that one emits `CatalogChanged`).
    let Some(flight) = begin_flight(state, CATALOG_FLIGHT.to_owned()) else {
        return Err(AppError::conflict(
            "A model catalog sync is already running. Try again when it finishes.",
        ));
    };
    let client = match state.llm.http_for(url, "") {
        Ok(client) => client,
        Err(error) => {
            let message = error.message().to_owned();
            let _ = state
                .db_blocking(move |connection| {
                    write(connection, |tx| {
                        catalog::record_failure(tx, &message, time::now_ms())
                    })
                })
                .await;
            drop(flight);
            state.llm.emit(LlmEvent::CatalogChanged);
            state.llm.services.catalog_wake.notify_one();
            return Err(error);
        }
    };
    let synced = sync_from(state, &client, url, Some(guard.token())).await;
    drop(flight);
    if !synced.as_ref().is_err_and(AppError::is_cancelled) {
        state.llm.services.catalog_wake.notify_one();
    }
    synced
}

/// One check of the automatic sync against `url`: nothing while the setting is off, the next
/// sync is not due or another sync runs, else a sync stopped by `cancel`. `true` when it tried to
/// sync.
pub(super) async fn auto_sync_tick(state: &AppState, url: &str, cancel: &CancelToken) -> bool {
    if !auto_sync_enabled(state) {
        return false;
    }
    let due = state
        .db_blocking(|connection| catalog::auto_sync_due(connection, time::now_ms()))
        .await;
    if !matches!(due, Ok(true)) {
        return false;
    }
    let Some(_flight) = begin_flight(state, CATALOG_FLIGHT.to_owned()) else {
        return false;
    };
    let client = match state.llm.http_for(url, "") {
        Ok(client) => client,
        Err(error) => {
            let message = error.message().to_owned();
            log_line(
                LogLevel::Warn,
                "llm.catalog",
                &format!("automatic model catalog sync: {message}"),
            );
            let _ = state
                .db_blocking(move |connection| {
                    write(connection, |tx| {
                        catalog::record_failure(tx, &message, time::now_ms())
                    })
                })
                .await;
            state.llm.emit(LlmEvent::CatalogChanged);
            return true;
        }
    };
    if let Err(error) = sync_from(state, &client, url, Some(cancel)).await
        && !error.is_cancelled()
    {
        log_line(
            LogLevel::Warn,
            "llm.catalog",
            &format!("automatic model catalog sync failed: {}", error.message()),
        );
    }
    true
}

/// How long the automatic sync sleeps before its next check: until the sync is due, within
/// [`AUTO_SYNC_MIN_WAIT`] and `recheck`; [`AUTO_SYNC_OFF_RECHECK`] (at most `recheck`) while the
/// setting is off.
async fn next_wait(state: &AppState, recheck: Duration) -> Duration {
    if !auto_sync_enabled(state) {
        return AUTO_SYNC_OFF_RECHECK.min(recheck);
    }
    let next_due = state
        .db_blocking(|connection| {
            catalog::sync_status(connection, true).map(|status| status.next_due_ms)
        })
        .await
        .ok()
        .flatten();
    let Some(next_due) = next_due else {
        return recheck;
    };
    let left = u64::try_from(next_due.saturating_sub(time::now_ms())).unwrap_or(0);
    Duration::from_millis(left).clamp(AUTO_SYNC_MIN_WAIT.min(recheck), recheck)
}

/// Starts the background task of the automatic sync: first check after `first_delay`, then a
/// sleep until the sync is due (at most `recheck`), woken early by `catalog_wake`, each check
/// reading the setting live. Runs on the background token, so shutdown stops it. Never blocks
/// the caller.
pub(super) fn spawn_auto_sync(
    state: &AppState,
    url: &'static str,
    first_delay: Duration,
    recheck: Duration,
) {
    let state = state.clone();
    let token = background_token(&state);
    tokio::spawn(async move {
        if until_cancelled(Some(&token), tokio::time::sleep(first_delay))
            .await
            .is_none()
        {
            return;
        }
        loop {
            auto_sync_tick(&state, url, &token).await;
            let wait = next_wait(&state, recheck).await;
            tokio::select! {
                () = token.cancelled() => return,
                () = tokio::time::sleep(wait) => {}
                () = state.llm.services.catalog_wake.notified() => {}
            }
        }
    });
}

/// Saves the interval between automatic syncs (1, 7 or 30 days) and returns the new status.
///
/// # Errors
/// [`AppError::Validation`] for any other number.
pub fn llm_model_catalog_config_save(
    state: &AppState,
    auto_interval_days: u16,
) -> Result<ModelCatalogStatus, AppError> {
    state
        .db()
        .write(|tx| catalog::save_config(tx, auto_interval_days))?;
    // The automatic sync re-reads when it is due.
    state.llm.services.catalog_wake.notify_one();
    llm_model_catalog_status(state)
}

/// Adds or replaces a model of the user's own; a sync never touches it.
///
/// # Errors
/// [`AppError::Validation`] for a bad input, [`AppError::Conflict`] when a synced model has that
/// family and id.
pub fn llm_model_catalog_user_save(
    state: &AppState,
    model: UserModelInput,
) -> Result<ModelCatalogRow, AppError> {
    let row = state
        .db()
        .write(|tx| catalog::save_user_model(tx, model, time::now_ms()))?;
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::CatalogChanged);
    Ok(row)
}

/// Adds or replaces a model of the user's own and atomically reconciles its global per-call
/// pricing row (`Some` upserts the `Fixed` row; `None` deletes any global override row so the
/// catalog row's token prices or no-price state take effect) in a single transaction.
///
/// # Errors
/// [`AppError::Validation`] for a bad input or pricing, [`AppError::Conflict`] when a synced model
/// has that family and id.
pub fn llm_model_catalog_user_save_with_pricing(
    state: &AppState,
    model: UserModelInput,
    fixed_pricing: Option<ModelPricing>,
) -> Result<ModelCatalogRow, AppError> {
    let row = state.db().write(|tx| {
        catalog::save_user_model_with_pricing(tx, model, fixed_pricing, time::now_ms())
    })?;
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::CatalogChanged);
    Ok(row)
}

/// Deletes a model of the user's own; `true` when one existed. Synced models stay.
pub fn llm_model_catalog_user_delete(
    state: &AppState,
    family: &str,
    model_id: &str,
) -> Result<bool, AppError> {
    let deleted = state
        .db()
        .write(|tx| catalog::delete_user_model(tx, family, model_id))?;
    if deleted {
        state.llm.touch();
        state.sync.notify_changed();
        state.llm.emit(LlmEvent::CatalogChanged);
    }
    Ok(deleted)
}

/// Saves the pricing of one model for one provider (`provider_id` empty: every provider); see
/// [`store::save_pricing`] for what `dynamic` does. Applies to requests made from now on; rows
/// already logged keep their cost.
///
/// # Errors
/// [`AppError::Validation`] for a bad price, currency or id, [`AppError::NotFound`] for an
/// unknown provider.
pub fn llm_model_pricing_save(
    state: &AppState,
    pricing: ModelPricing,
) -> Result<ModelPricing, AppError> {
    let saved = {
        let connection = &*state.db().conn()?;
        let pricing = pricing.validated()?;
        if !pricing.provider_id.is_empty()
            && store::get_provider(connection, &pricing.provider_id)?.is_none()
        {
            return Err(AppError::not_found(format!(
                "provider {} not found",
                pricing.provider_id
            )));
        }
        write(connection, |tx| {
            store::save_pricing(tx, pricing, time::now_ms())
        })?
    };
    state.llm.touch();
    state.sync.notify_changed();
    if !saved.provider_id.is_empty() {
        state.llm.emit(LlmEvent::ModelsChanged {
            provider_id: saved.provider_id.clone(),
        });
    }
    state.llm.emit(LlmEvent::CatalogChanged);
    Ok(saved)
}

/// Removes one pricing row ("back to inheriting"); `true` when one existed.
pub fn llm_model_pricing_delete(
    state: &AppState,
    provider_id: &str,
    model_id: &str,
) -> Result<bool, AppError> {
    let deleted = state
        .db()
        .write(|tx| store::delete_pricing(tx, provider_id, model_id))?;
    if deleted {
        state.llm.touch();
        state.sync.notify_changed();
        if !provider_id.is_empty() {
            state.llm.emit(LlmEvent::ModelsChanged {
                provider_id: provider_id.to_owned(),
            });
        }
        state.llm.emit(LlmEvent::CatalogChanged);
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests;
