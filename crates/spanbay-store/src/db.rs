//! The connection layer: the database handle [`Db`] and its pool, configuring SQLite
//! connections, the baseline schema, the secret vault attachment, whole-file maintenance and the
//! transaction API ([`write`], [`read`], [`Tx`]).
//!
//! Tests: a module's own suite lives in `<module>/tests.rs`, suites spanning several modules in
//! `tests/`, shared fixtures in a `#[cfg(test)]` `test_support.rs`.
//! Here `tests.rs` checks that no other crate holds DDL.

mod functions;
mod maintenance;
mod pool;
mod schema;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
mod tx;
mod vault;

use std::path::Path;

use rusqlite::Connection;

use crate::StorageError;

pub use maintenance::{
    BackupFiles, SetAsideDatabase, backup_database, compact_database, free_bytes,
};
pub use pool::{Db, DbConn};
#[cfg(any(test, feature = "test-support"))]
pub use schema::DEFAULT_BUSY_TIMEOUT;
pub(crate) use schema::ensure_schema;
use schema::stored_version;
pub use tx::{Tx, read, write};

/// Configures a freshly opened connection the same way everywhere: the main-database pragmas,
/// the owner-only vault next to a file database (`path`), the prepared-statement cache and the
/// history search functions.
///
/// # Errors
/// [`StorageError::Sqlite`] when a pragma, the attachment or a function registration fails;
/// [`StorageError::Io`] when the vault file cannot be restricted to its owner.
pub(crate) fn configure(connection: &Connection, path: Option<&Path>) -> Result<(), StorageError> {
    connection.execute_batch(schema::CONNECTION_PRAGMAS)?;
    connection.busy_timeout(schema::DEFAULT_BUSY_TIMEOUT)?;
    if let Some(path) = path {
        vault::attach_vault(connection, path)?;
    }
    connection.set_prepared_statement_cache_capacity(schema::STATEMENT_CACHE_CAPACITY);
    functions::register(connection)
}

impl Db {
    /// Opens (or creates) the owner-only database at `path` with its vault, at the current
    /// schema, as a pooled handle shared by every caller.
    ///
    /// # Errors
    /// [`StorageError::UnsupportedSchemaVersion`] for a database another build created;
    /// [`StorageError::Sqlite`]/[`StorageError::Io`] when it cannot be opened or initialized.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        let connection = Connection::open(path)?;
        spanbay_base::platform::restrict_file_to_owner(path)?;
        let stored = stored_version(&connection)?;
        configure(&connection, Some(path))?;
        ensure_schema(&connection, stored, true)?;
        Ok(Self::new(Some(path.to_path_buf()), connection))
    }

    /// An in-memory database at the current schema: tests, previews and headless runs.
    ///
    /// # Errors
    /// [`StorageError::Sqlite`] when SQLite cannot create it.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let connection = Connection::open_in_memory()?;
        configure(&connection, None)?;
        ensure_schema(&connection, 0, false)?;
        Ok(Self::new(None, connection))
    }

    /// [`write`] on a connection borrowed for the call. Do not call while this thread holds a
    /// connection of a single handle (that is [`StorageError::NestedBorrow`]).
    ///
    /// # Errors
    /// As [`Db::conn`] and [`write`].
    pub fn write<T, E: From<StorageError>>(
        &self,
        work: impl FnOnce(&Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        write(&*self.conn()?, work)
    }

    /// [`read`] on a connection borrowed for the call.
    ///
    /// # Errors
    /// As [`Db::conn`] and [`read`].
    pub fn read<T, E: From<StorageError>>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, E>,
    ) -> Result<T, E> {
        read(&*self.conn()?, work)
    }

    /// The stored `user_version`: the schema fingerprint this database was built with.
    ///
    /// # Errors
    /// As [`Db::conn`], or [`StorageError::Sqlite`].
    pub fn schema_version(&self) -> Result<i64, StorageError> {
        stored_version(&*self.conn()?)
    }
}
