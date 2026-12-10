#![forbid(unsafe_code)]

//! The one crate that owns SQLite: every table, every statement, the connection handle.
//!
//! * [`Db`] — the handle callers share. [`Db::conn`] lends a [`DbConn`]: a file database pools
//!   connections (writers queue in SQLite, not in this process), an in-memory one has a single
//!   connection that a second borrow on the same thread refuses ([`StorageError::NestedBorrow`]).
//!   A connection is never held across an `.await`.
//! * [`write`] runs one all-or-nothing [`Tx`] (`BEGIN IMMEDIATE`, or a savepoint inside one);
//!   [`read`] one snapshot. [`Db::write`]/[`Db::read`] borrow a connection for the call.
//! * Repositories as free functions — reads take a `&Connection`, writes a `&Tx`:
//!   [`workspace`], [`agent`], [`llm::store`], [`llm::catalog`], and the `secrets` rows in
//!   [`secrets`] with [`secrets::SqliteSecretStore`] serving them as a
//!   [`spanbay_base::secrets::SecretStore`].
//! * Whole-file care: [`backup_database`], [`compact_database`], [`free_bytes`],
//!   [`Db::open_or_set_aside`].
//! * [`attachments`] — the content-addressed blob store under the data directory.
//! * [`StorageError`] — the one error type, with the single conversion into `AppError`.

/// The SQLite connection handle passed across repository boundaries. Other crates name the
/// connection type through this alias, because only `spanbay-store` depends on `rusqlite`.
pub type DbConnection = rusqlite::Connection;

pub mod agent;
pub mod attachments;
mod db;
mod error;
pub mod llm;
pub mod secrets;
mod sql;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod workspace;

pub use db::{
    BackupFiles, Db, DbConn, SetAsideDatabase, Tx, backup_database, compact_database, free_bytes,
    read, write,
};
pub use error::{PlacementFault, StorageError};
