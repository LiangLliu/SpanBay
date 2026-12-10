//! The transaction API: [`write`] hands out the only [`Tx`], [`read`] pins one snapshot.
//!
//! Repository writes take `&Tx` and never open a transaction themselves, so a caller composes
//! several writes into one all-or-nothing unit by running them in one [`write`]. The closures are
//! synchronous, so a transaction can never be held across an `.await`.

use std::ops::Deref;

use rusqlite::{Connection, Transaction, TransactionBehavior, TransactionState};

use crate::StorageError;

/// A write transaction on a borrowed connection. Only [`write`] creates one: `BEGIN IMMEDIATE`
/// on an autocommit connection, a savepoint inside an enclosing `Tx`. Reads run on it through
/// `Deref`.
pub struct Tx<'c> {
    connection: &'c Connection,
}

impl Deref for Tx<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.connection
    }
}

/// Runs `work` in one write transaction.
///
/// On an autocommit connection this starts `BEGIN IMMEDIATE`, taking the write lock up front so a
/// write that reads first never fails on a snapshot another connection changed meanwhile. Called
/// with a `Tx` (through `Deref`) it nests as a savepoint: an `Err` undoes only the nested part and
/// the enclosing transaction stays usable. `Ok` commits (or releases the savepoint into the
/// enclosing transaction), `Err` rolls back to where this call began.
///
/// # Errors
/// The error of `work`; [`StorageError::WriteInReadTransaction`] inside a [`read`] snapshot
/// (upgrading it could fail on a concurrent commit); [`StorageError::Sqlite`] when the
/// transaction cannot be opened or committed.
pub fn write<T, E: From<StorageError>>(
    connection: &Connection,
    work: impl FnOnce(&Tx<'_>) -> Result<T, E>,
) -> Result<T, E> {
    // Any open transaction that does not hold the write lock is a snapshot: a `read`, also one
    // whose first statement is this write or that has read only the vault so far.
    if !connection.is_autocommit()
        && connection
            .transaction_state(None::<&str>)
            .map_err(StorageError::from)?
            != TransactionState::Write
    {
        return Err(StorageError::WriteInReadTransaction.into());
    }
    if connection.is_autocommit() {
        let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
            .map_err(StorageError::from)?;
        let value = work(&Tx {
            connection: &transaction,
        })?;
        transaction.commit().map_err(StorageError::from)?;
        return Ok(value);
    }
    // Nested savepoints share the name; SQLite resolves `ROLLBACK TO` / `RELEASE` to the
    // innermost one.
    connection
        .execute_batch("SAVEPOINT sb_tx")
        .map_err(StorageError::from)?;
    match work(&Tx { connection }) {
        Ok(value) => {
            connection
                .execute_batch("RELEASE sb_tx")
                .map_err(StorageError::from)?;
            Ok(value)
        }
        Err(error) => {
            // Best effort: the caller needs the error of `work`, not a cleanup failure.
            let _ = connection.execute_batch("ROLLBACK TO sb_tx; RELEASE sb_tx");
            Err(error)
        }
    }
}

/// Runs `work` on one consistent snapshot: `BEGIN DEFERRED` on an autocommit connection, so every
/// statement in `work` sees the same committed state; inside a transaction `work` simply runs in
/// it.
///
/// # Errors
/// The error of `work`, or [`StorageError::Sqlite`] when the snapshot cannot be opened or ended.
pub fn read<T, E: From<StorageError>>(
    connection: &Connection,
    work: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, E> {
    if !connection.is_autocommit() {
        return work(connection);
    }
    let snapshot = Transaction::new_unchecked(connection, TransactionBehavior::Deferred)
        .map_err(StorageError::from)?;
    let value = work(&snapshot)?;
    snapshot.commit().map_err(StorageError::from)?;
    Ok(value)
}

#[cfg(test)]
mod tests;
