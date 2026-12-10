//! Fixtures other crates' tests share: an in-memory connection at the current schema. Behind the
//! `test-support` feature, never in a release build.

use rusqlite::Connection;

/// The busy timeout every pooled connection starts with: a test that replaces it (a busy
/// handler) puts this back.
pub use crate::db::DEFAULT_BUSY_TIMEOUT;

/// A fresh in-memory connection at the current schema (foreign keys on, the secrets table in
/// `main`), for tests of modules that take a bare connection.
#[allow(clippy::unwrap_used)] // test support: panicking is the intended failure mode
#[must_use]
pub fn memory_connection() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .unwrap();
    crate::db::ensure_schema(&connection, 0, false).unwrap();
    connection
}
