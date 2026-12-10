//! Run persistence: the newest collection runs (`collection_runs`) and flow runs (`flow_runs`),
//! pruned to their retention in the transaction that stores a newer one.

mod collection;
mod flow;
#[cfg(test)]
mod tests;

use crate::StorageError;
use crate::Tx;
use crate::sql::i64_from_usize;

#[cfg(test)]
use collection::COLLECTION_RUN_RETENTION;
#[cfg(any(test, feature = "test-support"))]
pub use collection::get_collection_run;
pub use collection::save_collection_run;
#[cfg(test)]
pub(super) use flow::FLOW_RUN_RETENTION;
pub use flow::{last_flow_runs, list_flow_runs, save_flow_run};

/// Keeps at most `keep` newest rows for `parent_id` inside `table` (`collection_runs` or
/// `flow_runs`). `table` and `parent_column` must be static column/table names.
fn prune_runs_by_parent(
    tx: &Tx<'_>,
    table: &'static str,
    parent_column: &'static str,
    parent_id: &str,
    keep: usize,
) -> Result<(), StorageError> {
    tx.execute(
        &format!(
            "DELETE FROM {table}
             WHERE {parent_column} = ?1
               AND rowid NOT IN (
                   SELECT rowid FROM {table}
                   WHERE {parent_column} = ?1
                   ORDER BY started_at_ms DESC, rowid DESC
                   LIMIT ?2
               )"
        ),
        rusqlite::params![parent_id, i64_from_usize(keep)],
    )?;
    Ok(())
}
