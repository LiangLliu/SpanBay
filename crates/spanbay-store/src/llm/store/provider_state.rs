//! Server-owned provider columns: the scan result, the gateway family, the model-list drift and
//! the re-scan banner. A user save never writes them (see `providers`).

use rusqlite::params;

use super::providers::ensure_provider_updated;
use super::{enum_text, flag, json_text};
use crate::{StorageError, Tx};
use spanbay_llm_domain::llm::probe::listing::ModelDrift;
use spanbay_llm_domain::llm::providers::{MAX_SNIFF_EVIDENCE, SniffPersist};
use spanbay_model::wire::GatewayFamily;

/// Stores the result of a scan (a create-from-sniff or a re-sniff) and clears `needs_resniff`.
/// At most [`MAX_SNIFF_EVIDENCE`] evidence entries are kept; a quota that is not a positive
/// number is dropped.
///
/// # Errors
/// [`StorageError::NotFound`] when the provider does not exist, [`StorageError::Sqlite`] otherwise.
pub fn set_provider_sniff(tx: &Tx<'_>, id: &str, sniff: &SniffPersist) -> Result<(), StorageError> {
    let evidence = &sniff.evidence[..sniff.evidence.len().min(MAX_SNIFF_EVIDENCE)];
    let updated = tx
        .prepare_cached(
            "UPDATE llm_providers SET gateway_family = ?2, quota_per_unit = ?3, \
                 display_in_currency = ?4, sniff_evidence_json = ?5, sniff_summary_json = ?6, \
                 needs_resniff = 0 WHERE id = ?1",
        )?
        .execute(params![
            id,
            enum_text(&sniff.family)?,
            sniff
                .quota_per_unit
                .filter(|quota| quota.is_finite() && *quota > 0.0),
            sniff.display_in_currency.map(flag),
            json_text(&evidence)?,
            json_text(&sniff.summary)?,
        ])?;
    ensure_provider_updated(updated, id)
}

/// Stores the gateway family a later scan or probe recognised.
///
/// # Errors
/// [`StorageError::NotFound`] when the provider does not exist, [`StorageError::Sqlite`] otherwise.
pub fn set_gateway_family(
    tx: &Tx<'_>,
    id: &str,
    family: GatewayFamily,
) -> Result<(), StorageError> {
    let updated = tx
        .prepare_cached("UPDATE llm_providers SET gateway_family = ?2 WHERE id = ?1")?
        .execute(params![id, enum_text(&family)?])?;
    ensure_provider_updated(updated, id)
}

/// Stores the comparison of a model-list refresh.
///
/// # Errors
/// [`StorageError::NotFound`] when the provider does not exist, [`StorageError::Sqlite`] otherwise.
pub(crate) fn set_model_drift(
    tx: &Tx<'_>,
    id: &str,
    drift: &ModelDrift,
) -> Result<(), StorageError> {
    let updated = tx
        .prepare_cached("UPDATE llm_providers SET model_drift_json = ?2 WHERE id = ?1")?
        .execute(params![id, json_text(drift)?])?;
    ensure_provider_updated(updated, id)
}

/// Removes the stored model-list comparison ("Mark as seen").
///
/// # Errors
/// [`StorageError::NotFound`] when the provider does not exist, [`StorageError::Sqlite`] otherwise.
pub(crate) fn clear_model_drift(tx: &Tx<'_>, id: &str) -> Result<(), StorageError> {
    let updated = tx
        .prepare_cached("UPDATE llm_providers SET model_drift_json = NULL WHERE id = ?1")?
        .execute(params![id])?;
    ensure_provider_updated(updated, id)
}

/// Sets or clears the banner "This host answered differently than when it was added".
///
/// # Errors
/// [`StorageError::NotFound`] when the provider does not exist, [`StorageError::Sqlite`] otherwise.
#[cfg(test)]
pub(crate) fn set_needs_resniff(
    tx: &Tx<'_>,
    id: &str,
    needs_resniff: bool,
) -> Result<(), StorageError> {
    let updated = tx
        .prepare_cached("UPDATE llm_providers SET needs_resniff = ?2 WHERE id = ?1")?
        .execute(params![id, flag(needs_resniff)])?;
    ensure_provider_updated(updated, id)
}

/// Test-only helper: writes a raw `base_url` value directly to exercise redaction of legacy or
/// malformed database rows without loosening save-time URL validation.
#[cfg(feature = "test-support")]
pub fn overwrite_provider_base_url_for_test(
    tx: &Tx<'_>,
    id: &str,
    base_url: &str,
) -> Result<(), StorageError> {
    let updated = tx
        .prepare_cached("UPDATE llm_providers SET base_url = ?2 WHERE id = ?1")?
        .execute(params![id, base_url])?;
    ensure_provider_updated(updated, id)
}
