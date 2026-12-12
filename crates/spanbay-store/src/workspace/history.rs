//! Execution history persistence. This module writes: insert, per-source retention, deletes,
//! the Undo take and restore, and the scrub of a value turned into a secret. Reads live in
//! `query` (paging, counts, run summaries) with `enrich` (collection paths, chat titles),
//! `filter` builds the shared `WHERE` clause and `row` maps the columns.

mod enrich;
mod filter;
mod query;
mod row;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use spanbay_base::secrets::MIN_REDACTION_CHARS;
use spanbay_model::history_filter::{HistoryCursor, HistoryFilter, HistoryRunSummary};
use spanbay_model::models::{
    EnvironmentId, ExecutionHistoryEntry, HISTORY_BODY_PREVIEW_LIMIT_BYTES,
    HISTORY_CALL_CHAIN_LIMIT_BYTES, HISTORY_REQUEST_SNAPSHOT_LIMIT_BYTES, HistoryEntryId,
    HistoryOriginRef, HistorySource, RequestId, bounded_body_preview, capped_masked_headers,
};

#[cfg(any(test, feature = "test-support"))]
pub use query::list_execution_history;
pub use query::{
    get_execution_history, get_execution_history_for_export_by_ids, query_execution_history,
    query_execution_history_for_export, query_run_children,
};

use filter::filter_clause;
use row::{
    SELECT_FULL_ROW_BY_ID, execution_history_result_kind_to_storage, history_columns,
    stored_execution_history_row,
};

use crate::sql::{i64_from_u128, i64_from_usize, to_u64};
use crate::{StorageError, Tx};

/// Default execution history rows kept per workspace and source (`data.history_retention`
/// overrides it).
pub const HISTORY_RETENTION_PER_WORKSPACE: usize = 2000;

/// Mock-hit rows kept per workspace: a noisy mock cannot flush request history.
pub const HISTORY_MOCK_RETENTION: usize = 500;

/// The sources that each keep their own `data.history_retention` budget per workspace, so a
/// collection run, a flow or the agent never flushes the rows of another source. Runner and flow
/// rows are kept and dropped by whole runs ([`RUN_BUCKETS`]); the others row by row. Mock hits
/// have their own fixed budget ([`HISTORY_MOCK_RETENTION`]).
pub(crate) const HISTORY_ROW_BUCKETS: [HistorySource; 4] = [
    HistorySource::Request,
    HistorySource::Agent,
    HistorySource::Runner,
    HistorySource::Flow,
];

/// Sources whose rows are counted and evicted by run: the newest run is always kept whole, older
/// runs stay while the rows kept so far fit the budget. A row without a run id is its own run.
const RUN_BUCKETS: [HistorySource; 2] = [HistorySource::Runner, HistorySource::Flow];

/// The run keys of one workspace (`?1`) and source (`?2`) beyond a budget of `?3` rows, newest
/// run first: everything after the first run whose cumulative row count passes the budget, the
/// newest run excepted.
const EVICTED_RUNS_SQL: &str = "
    WITH runs AS (
        SELECT COALESCE(run_id, id) AS run_key, COUNT(*) AS n, MAX(executed_at) AS last_at
        FROM execution_history
        WHERE workspace_id = ?1 AND source = ?2
        GROUP BY run_key
    ),
    ranked AS (
        SELECT run_key, n,
               SUM(n) OVER (ORDER BY last_at DESC, run_key DESC ROWS UNBOUNDED PRECEDING) AS kept,
               ROW_NUMBER() OVER (ORDER BY last_at DESC, run_key DESC) AS rank
        FROM runs
    )
    SELECT run_key, n FROM ranked WHERE rank > 1 AND kept > ?3
";

/// How a row is inserted: [`Insert::Always`] for a live row, [`Insert::UnlessPresent`] for a
/// restored one whose id may exist again.
#[derive(Clone, Copy)]
enum Insert {
    Always,
    UnlessPresent,
}

/// An insert of one whole row, binding `?1..?35` in `history_columns!` order.
macro_rules! insert_history {
    ($verb:literal) => {
        concat!(
            $verb,
            " INTO execution_history (",
            history_columns!(),
            ")
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                     ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32,
                     ?33, ?34, ?35)"
        )
    };
}

impl Insert {
    const fn sql(self) -> &'static str {
        match self {
            Self::Always => insert_history!("INSERT"),
            Self::UnlessPresent => insert_history!("INSERT OR IGNORE"),
        }
    }
}

/// One page of history rows with its continuation and the run totals of its rows.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRows {
    /// At most the requested number of rows, newest first.
    pub entries: Vec<ExecutionHistoryEntry>,
    /// Where the next page starts; `None` on the last page.
    pub next_cursor: Option<HistoryCursor>,
    /// Rows the filter matches in total; only computed for the first page (no cursor).
    pub total: Option<u64>,
    /// Rows of the whole workspace, whatever the filter; first page of a list query only. Tells
    /// "nothing in this range" from "nothing ever recorded".
    pub workspace_total: Option<u64>,
    /// Totals of every run that has a row on this page, over the rows the filter keeps.
    pub runs: Vec<HistoryRunSummary>,
}

/// Inserts a history entry and prunes its source to the retention limit.
pub fn save_execution_history(
    tx: &Tx<'_>,
    entry: &ExecutionHistoryEntry,
    retention: usize,
) -> Result<(), StorageError> {
    save_execution_history_batch(tx, std::slice::from_ref(entry), retention)
}

/// Inserts history entries in one transaction (the mock-hit writer batches this way) and
/// prunes each touched workspace and source once, after the inserts.
pub fn save_execution_history_batch(
    tx: &Tx<'_>,
    entries: &[ExecutionHistoryEntry],
    retention: usize,
) -> Result<(), StorageError> {
    if entries.is_empty() {
        return Ok(());
    }
    let mut touched: BTreeSet<(&str, &'static str)> = BTreeSet::new();
    for entry in entries {
        insert_row(tx, Insert::Always, entry)?;
        touched.insert((entry.workspace_id.as_str(), entry.source.as_str()));
    }
    for (workspace_id, source) in touched {
        prune_source(tx, workspace_id, source, retention)?;
    }
    Ok(())
}

/// Deletes the rows of a workspace that `filter` selects and returns how many were removed;
/// the predicate is the one paging and counting use.
pub fn delete_filtered_execution_history(
    tx: &Tx<'_>,
    workspace_id: &str,
    filter: &HistoryFilter,
) -> Result<u64, StorageError> {
    let clause = filter_clause(workspace_id, filter);
    let removed = tx.execute(
        &format!("DELETE FROM execution_history WHERE {}", clause.sql),
        params_from_iter(clause.params.iter()),
    )?;

    Ok(removed as u64)
}

/// Re-inserts previously deleted history entries, skipping ids that already exist.
///
/// The rows come from the UI, so each one is re-bounded like a live row
/// (`bound_restored_entry`) and the touched workspaces and sources are pruned to their
/// retention afterwards. Only the ids that were really inserted *and* survived the prune are
/// reported.
pub fn restore_execution_history_entries(
    tx: &Tx<'_>,
    entries: Vec<ExecutionHistoryEntry>,
    retention: usize,
) -> Result<Vec<HistoryEntryId>, StorageError> {
    let mut restored_ids = Vec::new();
    let mut touched: BTreeSet<(String, &'static str)> = BTreeSet::new();

    for mut entry in entries {
        bound_restored_entry(&mut entry);
        if insert_row(tx, Insert::UnlessPresent, &entry)? > 0 {
            touched.insert((
                entry.workspace_id.as_str().to_owned(),
                entry.source.as_str(),
            ));
            restored_ids.push(entry.id);
        }
    }
    for (workspace_id, source) in touched {
        prune_source(tx, &workspace_id, source, retention)?;
    }
    let mut exists = tx.prepare_cached("SELECT 1 FROM execution_history WHERE id = ?1")?;
    let mut surviving = Vec::with_capacity(restored_ids.len());
    for id in restored_ids {
        if exists.exists(params![id.as_str()])? {
            surviving.push(id);
        }
    }
    Ok(surviving)
}

/// Loads the full rows of `ids` in `workspace_id` and deletes them in one transaction (the
/// Undo hold keeps what was read); ids unknown or owned by another workspace are skipped.
pub fn take_execution_history_entries(
    tx: &Tx<'_>,
    workspace_id: &str,
    ids: &[HistoryEntryId],
) -> Result<Vec<ExecutionHistoryEntry>, StorageError> {
    let mut taken = Vec::new();
    let mut select = tx.prepare_cached(SELECT_FULL_ROW_BY_ID)?;
    let mut delete =
        tx.prepare_cached("DELETE FROM execution_history WHERE workspace_id = ?1 AND id = ?2")?;
    for id in ids {
        let row = select
            .query_row(
                params![workspace_id, id.as_str()],
                stored_execution_history_row,
            )
            .optional()?;
        if let Some(row) = row {
            taken.push(row.into_domain()?);
            delete.execute(params![workspace_id, id.as_str()])?;
        }
    }
    Ok(taken)
}

/// The most rows the retention keeps in one workspace: each budgeted source plus the mock
/// hits (a run may run past its source budget until the next run starts).
#[must_use]
pub fn history_capacity(retention: usize) -> usize {
    retention
        .saturating_mul(HISTORY_ROW_BUCKETS.len())
        .saturating_add(HISTORY_MOCK_RETENTION)
}

/// Rewrites `value` to `replacement` in every text column of `workspace_id`'s history that can
/// carry it (the value became a secret, so earlier rows must stop carrying its plaintext) and
/// returns how many rows changed: the request snapshot, sent request, response headers and call
/// chain (JSON), the request and final URLs, the response body preview and the error message.
/// Values shorter than the redaction floor are left alone: they would match unrelated text. The
/// JSON columns are parsed and only their string values are rewritten, so a match never breaks
/// the JSON around it; a column that does not parse (a row synced or imported broken) gets the
/// JSON-escaped value replaced in its raw text instead of failing the whole scrub. Plain columns
/// get the value replaced raw, JSON-escaped (a JSON body) and percent-encoded (a URL).
pub fn scrub_history_value(
    tx: &Tx<'_>,
    workspace_id: &str,
    value: &str,
    replacement: &str,
) -> Result<u64, StorageError> {
    if value.chars().count() < MIN_REDACTION_CHARS {
        return Ok(0);
    }
    // The value as it appears inside a JSON string literal.
    let encoded = serde_json::to_string(value)?;
    let needle = &encoded[1..encoded.len() - 1];
    let encoded_replacement = serde_json::to_string(replacement)?;
    let percent = spanbay_base::url_encode::encode_path_segment(value);
    let scrub = Scrub {
        value,
        replacement,
        needle,
        encoded_replacement: &encoded_replacement[1..encoded_replacement.len() - 1],
        percent: &percent,
    };
    // Each column is searched on its own (a NULL column matches nothing): no per-row haystack
    // string is built.
    let rows: Vec<ScrubRow> = {
        let mut statement = tx.prepare_cached(
            "SELECT id, request_snapshot_json, sent_request_json, response_headers_json,
                    call_chain_json, request_url, final_url, response_body_preview, error_message
             FROM execution_history
             WHERE workspace_id = ?1
               AND (instr(request_snapshot_json, ?2) > 0 OR instr(request_snapshot_json, ?3) > 0 OR instr(request_snapshot_json, ?4) > 0
                 OR instr(sent_request_json, ?2) > 0 OR instr(sent_request_json, ?3) > 0 OR instr(sent_request_json, ?4) > 0
                 OR instr(response_headers_json, ?2) > 0 OR instr(response_headers_json, ?3) > 0 OR instr(response_headers_json, ?4) > 0
                 OR instr(call_chain_json, ?2) > 0 OR instr(call_chain_json, ?3) > 0 OR instr(call_chain_json, ?4) > 0
                 OR instr(request_url, ?2) > 0 OR instr(request_url, ?3) > 0 OR instr(request_url, ?4) > 0
                 OR instr(final_url, ?2) > 0 OR instr(final_url, ?3) > 0 OR instr(final_url, ?4) > 0
                 OR instr(response_body_preview, ?2) > 0 OR instr(response_body_preview, ?3) > 0 OR instr(response_body_preview, ?4) > 0
                 OR instr(error_message, ?2) > 0 OR instr(error_message, ?3) > 0 OR instr(error_message, ?4) > 0)",
        )?;
        statement
            .query_map(params![workspace_id, value, needle, percent], |row| {
                Ok(ScrubRow {
                    id: row.get(0)?,
                    json: [row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?],
                    request_url: row.get(5)?,
                    final_url: row.get(6)?,
                    body: row.get(7)?,
                    error: row.get(8)?,
                })
            })?
            .collect::<Result<_, _>>()?
    };
    let mut update = tx.prepare_cached(
        "UPDATE execution_history
             SET request_snapshot_json = ?2, sent_request_json = ?3, response_headers_json = ?4,
                 call_chain_json = ?5, request_url = ?6, final_url = ?7,
                 response_body_preview = ?8, error_message = ?9
             WHERE id = ?1",
    )?;
    let mut changed = 0;
    for row in &rows {
        let json = row
            .json
            .each_ref()
            .map(|column| column.as_deref().map(|json| scrub.json(json)));
        let request_url = scrub.text(&row.request_url);
        let final_url = scrub.text(&row.final_url);
        let body = scrub.text(&row.body);
        let error = row.error.as_deref().map(|text| scrub.text(text));
        if json == row.json
            && request_url == row.request_url
            && final_url == row.final_url
            && body == row.body
            && error == row.error
        {
            continue;
        }
        let [snapshot, sent, headers, chain] = json;
        update.execute(params![
            row.id,
            snapshot,
            sent,
            headers,
            chain,
            request_url,
            final_url,
            body,
            error
        ])?;
        changed += 1;
    }
    Ok(changed)
}

/// Prunes one workspace's rows of one source to its budget; a cheap row count first skips
/// the work while the source is within it. Cached: it runs after every insert.
fn prune_source(
    tx: &Tx<'_>,
    workspace_id: &str,
    source: &str,
    retention: usize,
) -> Result<(), StorageError> {
    let keep = if source == HistorySource::Mock.as_str() {
        HISTORY_MOCK_RETENTION
    } else {
        retention
    };
    if source_rows(tx, workspace_id, source)? <= keep as u64 {
        return Ok(());
    }
    if RUN_BUCKETS.iter().any(|bucket| bucket.as_str() == source) {
        let mut delete = tx.prepare_cached(
            "DELETE FROM execution_history
             WHERE workspace_id = ?1 AND source = ?2 AND COALESCE(run_id, id) = ?3",
        )?;
        for (run_key, _) in evicted_runs(tx, workspace_id, source, keep)? {
            delete.execute(params![workspace_id, source, run_key])?;
        }
    } else {
        tx.prepare_cached(
            "DELETE FROM execution_history
                 WHERE workspace_id = ?1 AND source = ?2
                   AND id NOT IN (
                       SELECT id FROM execution_history
                       WHERE workspace_id = ?1 AND source = ?2
                       ORDER BY executed_at DESC, id DESC
                       LIMIT ?3
                   )",
        )?
        .execute(params![workspace_id, source, i64_from_usize(keep)])?;
    }
    Ok(())
}
/// The columns a scrub rewrites.
struct ScrubRow {
    id: String,
    /// Request snapshot, sent request, response headers and call chain.
    json: [Option<String>; 4],
    request_url: String,
    final_url: String,
    body: String,
    error: Option<String>,
}

/// Rows of one workspace and source (served by the `workspace, source` index).
fn source_rows(
    connection: &Connection,
    workspace_id: &str,
    source: &str,
) -> Result<u64, StorageError> {
    let count: i64 = connection
        .prepare_cached(
            "SELECT COUNT(*) FROM execution_history WHERE workspace_id = ?1 AND source = ?2",
        )?
        .query_row(params![workspace_id, source], |row| row.get(0))?;
    Ok(to_u64(count))
}

/// The runs of a run-counted source beyond `keep` rows, with their row counts.
fn evicted_runs(
    connection: &Connection,
    workspace_id: &str,
    source: &str,
    keep: usize,
) -> Result<Vec<(String, u64)>, StorageError> {
    let mut statement = connection.prepare_cached(EVICTED_RUNS_SQL)?;
    let rows = statement.query_map(params![workspace_id, source, i64_from_usize(keep)], |row| {
        Ok((row.get::<_, String>(0)?, to_u64(row.get::<_, i64>(1)?)))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// One value to rewrite in history rows: plain, as it appears inside a JSON string literal
/// (`needle`) and percent-encoded (`percent`).
struct Scrub<'a> {
    value: &'a str,
    replacement: &'a str,
    needle: &'a str,
    encoded_replacement: &'a str,
    percent: &'a str,
}

impl Scrub<'_> {
    /// Plain `text` with the value replaced raw, JSON-escaped and percent-encoded.
    fn text(&self, text: &str) -> String {
        let mut out = text.replace(self.value, self.replacement);
        for form in [self.needle, self.percent] {
            if form != self.value && out.contains(form) {
                out = out.replace(form, self.replacement);
            }
        }
        out
    }

    /// `json` with the value rewritten in its string values; raw text that does not parse gets
    /// the JSON-escaped and percent-encoded value replaced instead. Text without the value is
    /// returned as is (not re-serialized), so an unchanged column compares equal.
    fn json(&self, json: &str) -> String {
        if !json.contains(self.needle) && !json.contains(self.percent) {
            return json.to_owned();
        }
        let raw = || {
            json.replace(self.needle, self.encoded_replacement)
                .replace(self.percent, self.encoded_replacement)
        };
        match serde_json::from_str::<serde_json::Value>(json) {
            Ok(mut node) => {
                self.strings(&mut node);
                serde_json::to_string(&node).unwrap_or_else(|_| raw())
            }
            Err(_) => raw(),
        }
    }

    /// Rewrites every string value under `node` with [`Scrub::text`].
    fn strings(&self, node: &mut serde_json::Value) {
        match node {
            serde_json::Value::String(text) => *text = self.text(text),
            serde_json::Value::Array(items) => {
                for item in items {
                    self.strings(item);
                }
            }
            serde_json::Value::Object(fields) => {
                for field in fields.values_mut() {
                    self.strings(field);
                }
            }
            _ => {}
        }
    }
}

/// Re-applies the live-row size limits to an entry the UI sent back: response body preview,
/// masked and capped response headers, sent request, and drops a request snapshot or call chain
/// that exceeds its stored limit.
fn bound_restored_entry(entry: &mut ExecutionHistoryEntry) {
    if entry.response_body_preview.len() > HISTORY_BODY_PREVIEW_LIMIT_BYTES {
        entry.response_body_preview = bounded_body_preview(
            &entry.response_body_preview,
            HISTORY_BODY_PREVIEW_LIMIT_BYTES,
        )
        .0;
        entry.response_body_truncated = true;
    }
    let (headers, cut) = capped_masked_headers(&entry.response_headers);
    entry.response_headers = headers;
    entry.response_headers_truncated |= cut;
    if let Some(sent) = entry.sent_request.as_mut() {
        sent.headers = capped_masked_headers(&sent.headers).0;
        if sent.body_preview.len() > HISTORY_BODY_PREVIEW_LIMIT_BYTES {
            sent.body_preview =
                bounded_body_preview(&sent.body_preview, HISTORY_BODY_PREVIEW_LIMIT_BYTES).0;
        }
    }
    if entry.request_snapshot.as_ref().is_some_and(|snapshot| {
        !serde_json::to_string(snapshot)
            .is_ok_and(|json| json.len() <= HISTORY_REQUEST_SNAPSHOT_LIMIT_BYTES)
    }) {
        entry.request_snapshot = None;
    }
    if entry.call_chain.as_ref().is_some_and(|chain| {
        !serde_json::to_string(chain).is_ok_and(|json| json.len() <= HISTORY_CALL_CHAIN_LIMIT_BYTES)
    }) {
        entry.call_chain = None;
    }
}

/// Inserts `entry` as `mode` says; returns the rows inserted. Cached: every executed request
/// comes through here.
fn insert_row(
    tx: &Tx<'_>,
    mode: Insert,
    entry: &ExecutionHistoryEntry,
) -> Result<usize, StorageError> {
    let snapshot = entry
        .request_snapshot
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let timing = entry
        .timing
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let headers = (!entry.response_headers.is_empty())
        .then(|| serde_json::to_string(&entry.response_headers))
        .transpose()?;
    let sent_request = entry
        .sent_request
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let call_chain = entry
        .call_chain
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;

    Ok(tx.prepare_cached(mode.sql())?.execute(params![
        entry.id.as_str(),
        entry.workspace_id.as_str(),
        entry.request_id.as_ref().map(RequestId::as_str),
        entry.environment_id.as_ref().map(EnvironmentId::as_str),
        execution_history_result_kind_to_storage(&entry.result_kind),
        entry.request_name,
        entry.method.as_str(),
        entry.request_url,
        i64::from(entry.status_code),
        entry.status_text,
        entry.final_url,
        i64_from_u128(entry.elapsed_ms),
        i64_from_usize(entry.body_size_bytes),
        i64::from(entry.attempt_count.max(1)),
        entry.response_body_preview,
        entry.response_body_truncated,
        entry.error_kind,
        entry.error_message,
        entry.executed_at,
        snapshot,
        entry.source.as_str(),
        entry.source_name,
        entry.source_id,
        entry.run_id,
        entry.protocol,
        timing,
        entry.environment_name,
        headers,
        entry.response_headers_truncated,
        sent_request,
        call_chain,
        entry.connect_phase,
        entry.check_summary.map(|summary| i64::from(summary.passed)),
        entry.check_summary.map(|summary| i64::from(summary.failed)),
        entry.origin_ref.as_ref().map(HistoryOriginRef::to_storage),
    ])?)
}
