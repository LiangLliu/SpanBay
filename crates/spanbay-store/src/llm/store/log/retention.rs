//! Retention of the request log: the product's limits and the one pass that applies them.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use spanbay_llm_domain::llm::records::LOG_ROWS_PER_SOURCE;
use spanbay_model::settings::limits::{
    CAPTURE_MAX_BYTES, CAPTURE_MAX_DAYS, LOG_MAX_DAYS, LOG_MAX_ROWS,
};

use crate::llm::store::captures::{prune_capture_age, prune_capture_bytes};
use crate::sql::to_u64;
use crate::{StorageError, Tx};

const MS_PER_DAY: i64 = 86_400_000;

/// Retention limits for [`prune_log`]. They are constants of the product, not settings
/// (`ai.gateway` has no retention fields): [`PruneLimits::default`] is the product's values and
/// the only constructor callers outside tests need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneLimits {
    /// Newest rows kept.
    pub max_rows: u32,
    /// Newest rows of each source kept whatever the others wrote: a long agent run never
    /// pushes the gateway's recent rows out.
    pub per_source_rows: u32,
    /// Rows older than this many days are deleted.
    pub max_days: u16,
    /// Captures older than this many days are deleted (their rows stay, `has_capture = 0`).
    pub max_capture_days: u16,
    /// Captures keep at most this many bytes (`bytes_total`); the oldest go first.
    pub max_capture_bytes: u64,
}

impl Default for PruneLimits {
    fn default() -> Self {
        Self {
            max_rows: LOG_MAX_ROWS,
            per_source_rows: LOG_ROWS_PER_SOURCE,
            max_days: LOG_MAX_DAYS,
            max_capture_days: CAPTURE_MAX_DAYS,
            max_capture_bytes: CAPTURE_MAX_BYTES,
        }
    }
}

/// What one [`prune_log`] deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneReport {
    /// Log rows deleted by the row and age limits.
    pub rows_deleted: u64,
    /// Capture rows deleted, with their rows or by the byte cap.
    pub captures_deleted: u64,
}

/// Applies the retention limits in the caller's transaction and reports what went. It counts
/// the captures before and after (two full-table counts), so only a caller that shows the
/// report uses it; the log writer's periodic pass runs [`prune_log_unreported`].
///
/// # Errors
/// [`StorageError::Sqlite`] on SQLite failure.
pub fn prune_log(
    tx: &Tx<'_>,
    limits: &PruneLimits,
    now_ms: i64,
) -> Result<PruneReport, StorageError> {
    let captures_before = capture_count(tx)?;
    let rows_deleted = prune(tx, limits, now_ms)?;
    // Counted as a difference: a cascade reports no changes of its own.
    let captures_deleted = to_u64(captures_before.saturating_sub(capture_count(tx)?));
    Ok(PruneReport {
        rows_deleted,
        captures_deleted,
    })
}

/// [`prune_log`] without the report or its capture counts.
///
/// # Errors
/// [`StorageError::Sqlite`] on SQLite failure.
pub fn prune_log_unreported(
    tx: &Tx<'_>,
    limits: &PruneLimits,
    now_ms: i64,
) -> Result<(), StorageError> {
    prune(tx, limits, now_ms).map(|_| ())
}

/// The retention pass: rows older than `max_days` and rows beyond the newest `max_rows` (each
/// source keeping its newest `per_source_rows`) are deleted with their captures; then captures
/// older than `max_capture_days` go, then the oldest ones until `max_capture_bytes` is respected
/// (their rows stay with `has_capture = 0`). The daily rollup is never touched. Returns the log
/// rows deleted.
fn prune(tx: &Tx<'_>, limits: &PruneLimits, now_ms: i64) -> Result<u64, StorageError> {
    let cutoff = now_ms.saturating_sub(i64::from(limits.max_days).saturating_mul(MS_PER_DAY));
    let mut rows_deleted = tx
        .prepare_cached("DELETE FROM llm_request_log WHERE ts_ms < ?1")?
        .execute(params![cutoff])?;
    // Skip the full-table window sort whenever row count is already within `max_rows`.
    let total_rows: i64 = tx
        .prepare_cached("SELECT COUNT(*) FROM llm_request_log")?
        .query_row([], |row| row.get(0))?;
    if total_rows > i64::from(limits.max_rows) {
        // Rows beyond each source's floor compete for what the floors leave of `max_rows`,
        // newest first; the oldest of them go.
        rows_deleted += tx
            .prepare_cached(
                "WITH ranked AS (SELECT id, ROW_NUMBER() OVER \
                         (PARTITION BY source ORDER BY id DESC) AS nth FROM llm_request_log), \
                     spare AS (SELECT id, ROW_NUMBER() OVER (ORDER BY id DESC) AS nth \
                         FROM ranked WHERE nth > ?2) \
                     DELETE FROM llm_request_log WHERE id IN (SELECT id FROM spare WHERE nth > \
                         MAX(0, ?1 - (SELECT COUNT(*) FROM ranked WHERE nth <= ?2)))",
            )?
            .execute(params![
                i64::from(limits.max_rows),
                i64::from(limits.per_source_rows)
            ])?;
    }
    // Every SpanBay connection cascades the row deletes to their captures (`foreign_keys = ON`);
    // this sweep covers a connection without foreign keys (an external tool). Skipped when no
    // log row was deleted.
    if rows_deleted > 0 {
        tx.prepare_cached(
            "DELETE FROM llm_debug_captures \
                     WHERE request_log_id NOT IN (SELECT id FROM llm_request_log)",
        )?
        .execute([])?;
    }
    let capture_cutoff =
        now_ms.saturating_sub(i64::from(limits.max_capture_days).saturating_mul(MS_PER_DAY));
    prune_capture_age(tx, capture_cutoff)?;
    prune_capture_bytes(tx, limits.max_capture_bytes)?;
    Ok(rows_deleted as u64)
}

/// How many captures are stored.
fn capture_count(tx: &Tx<'_>) -> Result<i64, StorageError> {
    Ok(tx
        .prepare_cached("SELECT COUNT(*) FROM llm_debug_captures")?
        .query_row([], |row| row.get(0))?)
}
