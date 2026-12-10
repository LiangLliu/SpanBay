//! Runner data parsing, history paging, save destinations, script catalog, validation messages.
//!
//! Single responsibility: pure UI-supporting logic (runner data dialog, history panel,
//! save-request dialog, script snippets, form pre-checks) exposed as plain use-cases any shell
//! can call.

use serde::{Deserialize, Serialize};
use spanbay_store::workspace;

use crate::{
    error::AppError,
    workspace::{ExecutionHistoryEntry, HistoryCursor, HistoryFilter, HistoryRunSummary},
};

use super::AppState;

mod history_remove;
#[cfg(test)]
mod tests;
mod validation;

pub(crate) use history_remove::HistoryUndoStore;
pub use history_remove::{
    HISTORY_UNDO_MAX_ROWS, HistoryRemoveResult, history_entries_delete_impl,
    history_entries_undo_impl,
};
#[cfg(test)]
pub(crate) use history_remove::{history_entries_delete_at, history_entries_undo_at};
pub use validation::{
    ValidationIssue, first_flow_issue_error, first_issue_error, validate_flow, validate_mock_server,
};

/// Default history page size.
pub const HISTORY_PAGE_SIZE: u32 = 50;
/// Largest page the store serves; one extra row is fetched to find the continuation.
pub const HISTORY_MAX_PAGE_SIZE: u32 = 200;

/// One page of history, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryPageDto {
    /// At most `limit` entries, in store order (`executed_at` then `id`, both descending).
    pub entries: Vec<ExecutionHistoryEntry>,
    /// Opaque cursor of the next page; `None` on the last page.
    pub next_cursor: Option<String>,
    /// Rows the filter matches in total; only on the first page (no cursor).
    pub total: Option<u64>,
    /// Totals of the runs (collection runs, flow runs) that have rows on this page, over the rows
    /// the filter keeps: collapse a page's rows by `run_id` and read the counts from here.
    pub runs: Vec<HistoryRunSummary>,
    /// Rows of the whole workspace whatever the filter; first page of `history_page` only. Zero
    /// means nothing was ever recorded, as opposed to nothing in the chosen range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_total: Option<u64>,
    /// Mock hits this process could not write (the writer's queue was full); first page of
    /// `history_page` only, and only when some were dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mock_dropped: Option<u64>,
}

/// Loads one history page under `filter` with a keyset cursor.
///
/// `limit` is the page size (default [`HISTORY_PAGE_SIZE`], clamped to
/// `1..=`[`HISTORY_MAX_PAGE_SIZE`]); `cursor` is the previous page's `next_cursor`, so rows
/// inserted while paging cannot repeat or skip. A cursor that is not one of ours is a
/// validation error.
pub fn history_page_impl(
    state: &AppState,
    workspace_id: String,
    filter: HistoryFilter,
    limit: Option<u32>,
    cursor: Option<String>,
) -> Result<HistoryPageDto, AppError> {
    let page_size = limit
        .unwrap_or(HISTORY_PAGE_SIZE)
        .clamp(1, HISTORY_MAX_PAGE_SIZE);
    let cursor = decode_cursor(cursor)?;
    let first = cursor.is_none();
    // One read snapshot: the page, its total and its runs agree, and the scan holds no write lock.
    let rows = state.db().read(|connection| {
        workspace::query_execution_history(
            connection,
            &workspace_id,
            &filter,
            page_size,
            cursor.as_ref(),
        )
    })?;
    let dropped = state.mock_history.dropped();
    Ok(HistoryPageDto {
        entries: rows.entries,
        next_cursor: rows.next_cursor.as_ref().map(HistoryCursor::encode),
        total: rows.total,
        runs: rows.runs,
        workspace_total: rows.workspace_total,
        mock_dropped: (first && dropped > 0).then_some(dropped),
    })
}

/// Parses a page cursor the shell sends back; one that is not one of ours is a validation error.
fn decode_cursor(cursor: Option<String>) -> Result<Option<HistoryCursor>, AppError> {
    cursor
        .map(|text| {
            HistoryCursor::decode(&text)
                .ok_or_else(|| AppError::validation("invalid history cursor"))
        })
        .transpose()
}

/// Loads one page of the rows of run `run_id`, [`HISTORY_MAX_PAGE_SIZE`] rows at most.
///
/// `filter` applies to the children, the keyset `cursor` is the previous page's `next_cursor`,
/// and `total` (first page) counts the matching children. `runs` is empty: the page of the run
/// row already carries the totals. A run with no matching rows (or one pruned meanwhile) is an
/// empty page, not an error.
pub fn history_run_children_impl(
    state: &AppState,
    workspace_id: String,
    run_id: String,
    filter: HistoryFilter,
    cursor: Option<String>,
) -> Result<HistoryPageDto, AppError> {
    if run_id.trim().is_empty() {
        return Err(AppError::validation("run id cannot be blank"));
    }
    let cursor = decode_cursor(cursor)?;
    let rows = workspace::query_run_children(
        &*state.db().conn()?,
        &workspace_id,
        &run_id,
        &filter,
        HISTORY_MAX_PAGE_SIZE,
        cursor.as_ref(),
    )?;
    Ok(HistoryPageDto {
        entries: rows.entries,
        next_cursor: rows.next_cursor.as_ref().map(HistoryCursor::encode),
        total: rows.total,
        runs: rows.runs,
        workspace_total: None,
        mock_dropped: None,
    })
}
