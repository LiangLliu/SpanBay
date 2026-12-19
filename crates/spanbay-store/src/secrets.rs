//! The `secrets` table of the application database: plaintext, in the `<db>.secrets` vault file
//! when one is attached (never encrypted). The raw row functions (`get`, `put`, `delete`, ...) take
//! a connection or a [`crate::Tx`]; [`SqliteSecretStore`] serves them through
//! [`spanbay_base::secrets::SecretStore`].

use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use spanbay_base::{
    error::AppError,
    secrets::{MIN_REDACTION_CHARS, SecretHint, SecretStore},
};

use crate::StorageError;
use crate::write;
use crate::{Db, DbConn};

mod rows;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use rows::values_at_least;
pub use rows::{delete, get, get_many, prune_orphan_transport};
pub(crate) use rows::{hint, put};

#[derive(Clone, Copy, PartialEq, Eq)]
struct NeedleVersion {
    changes: u64,
    data_version: i64,
}

/// Every stored value with its character count, counted once per refresh so a read only filters.
type NeedleSnapshot = (NeedleVersion, Vec<(usize, String)>);

#[derive(Default)]
struct NeedleCache {
    connection: Option<DbConn>,
    snapshot: Option<NeedleSnapshot>,
}

fn filter_at_least(values: &[(usize, String)], min_chars: usize) -> Vec<String> {
    let floor = min_chars.max(1);
    values
        .iter()
        .filter(|(chars, _)| *chars >= floor)
        .map(|(_, value)| value.clone())
        .collect()
}

fn cached_needles(
    connection: &Connection,
    snapshot: &mut Option<NeedleSnapshot>,
    version: NeedleVersion,
    min_chars: usize,
) -> Result<Vec<String>, StorageError> {
    if let Some((cached_version, all_values)) = snapshot
        && *cached_version == version
    {
        return Ok(filter_at_least(all_values, min_chars));
    }
    let all_values: Vec<(usize, String)> = rows::values_at_least(connection, 1)?
        .into_iter()
        .map(|value| (value.chars().count(), value))
        .collect();
    let filtered = filter_at_least(&all_values, min_chars);
    *snapshot = Some((version, all_values));
    Ok(filtered)
}

fn vault_data_version(connection: &Connection) -> Result<i64, StorageError> {
    Ok(connection
        .prepare_cached("PRAGMA vault.data_version")?
        .query_row([], |row| row.get(0))?)
}

/// The default [`SecretStore`].
#[derive(Clone)]
pub struct SqliteSecretStore {
    db: Db,
    needle_cache: Arc<Mutex<NeedleCache>>,
}

impl SqliteSecretStore {
    /// A store over `db`. Every call borrows its own connection: over a file database a caller
    /// holding an idle connection can still read and write secrets, but `put`/`delete` while
    /// this thread holds an open [`crate::write`] transaction wait on that transaction's lock
    /// and fail with `DatabaseBusy` (write through the `secrets` row functions on the `Tx`
    /// instead); over an in-memory database (one connection) no call may be made while this
    /// thread holds it.
    #[must_use]
    pub fn new(db: Db) -> Self {
        Self {
            db,
            needle_cache: Arc::new(Mutex::new(NeedleCache::default())),
        }
    }

    /// A store over a private in-memory database, for headless tools and tests without an
    /// application state.
    ///
    /// # Errors
    /// [`AppError::Database`] when SQLite cannot open the in-memory database.
    #[cfg(any(test, feature = "test-support"))]
    pub fn in_memory() -> Result<Self, AppError> {
        Ok(Self::new(Db::open_in_memory()?))
    }

    /// Runs `work` on a connection borrowed for the call.
    fn with<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, AppError> {
        Ok(work(&*self.db.conn()?)?)
    }

    /// Drops any cached redaction snapshot after a write so a failed refresh cannot serve stale
    /// needles.
    fn invalidate_needle_cache(&self) {
        self.needle_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot = None;
    }
}

impl SecretStore for SqliteSecretStore {
    fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
        self.with(|connection| rows::get(connection, secret_ref))
    }

    fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
        let now_ms = spanbay_base::time::now_ms();
        let hint = self.with(|connection| {
            write(connection, |tx| {
                rows::put(tx, secret_ref, plaintext, now_ms)
            })
        })?;
        self.invalidate_needle_cache();
        Ok(hint)
    }

    fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
        let deleted =
            self.with(|connection| write(connection, |tx| rows::delete(tx, secret_ref)))?;
        self.invalidate_needle_cache();
        Ok(deleted)
    }

    fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
        self.with(|connection| rows::hint(connection, secret_ref))
    }

    /// Best-effort view of [`SqliteSecretStore::try_active_redaction_needles`].
    fn active_redaction_needles(&self) -> Vec<String> {
        self.try_active_redaction_needles().unwrap_or_default()
    }

    /// Reads every active redaction needle of at least [`MIN_REDACTION_CHARS`] (8) characters,
    /// failing closed on error (never returning a stale cached snapshot after a failed refresh).
    fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
        self.try_redaction_needles_at_least(MIN_REDACTION_CHARS)
    }

    /// Reads every stored secret of at least `min_chars` characters, sharing the versioned cache
    /// and failing closed on error.
    fn try_redaction_needles_at_least(&self, min_chars: usize) -> Result<Vec<String>, AppError> {
        let floor = min_chars.max(1);
        if self.db.is_pooled() {
            let mut cache = self
                .needle_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let NeedleCache {
                connection,
                snapshot,
                ..
            } = &mut *cache;
            let conn = match connection {
                Some(conn) => conn,
                None => connection.insert(self.db.conn()?),
            };
            // data_version is comparable only on the same connection, and changes at commit.
            let result = vault_data_version(conn)
                .and_then(|data_version| {
                    let version = NeedleVersion {
                        changes: 0,
                        data_version,
                    };
                    cached_needles(conn, snapshot, version, floor)
                })
                .map_err(AppError::from);
            if result.is_err() {
                *connection = None;
                *snapshot = None;
            }
            return result;
        }
        self.with(|connection| {
            let mut cache = self
                .needle_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let version = NeedleVersion {
                changes: connection.total_changes(),
                data_version: 0,
            };
            let result = cached_needles(connection, &mut cache.snapshot, version, floor);
            if result.is_err() {
                cache.snapshot = None;
            }
            result
        })
    }
}
