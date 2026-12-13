//! Fixtures other crates' tests share: an in-memory connection at the current schema. Behind the
//! `test-support` feature, never in a release build.

use rusqlite::Connection;

/// The busy timeout every pooled connection starts with: a test that replaces it (a busy
/// handler) puts this back.
pub use crate::db::DEFAULT_BUSY_TIMEOUT;

/// A fresh in-memory connection at the current schema (foreign keys on, the secrets table in
/// `main`), for tests of modules that take a bare connection.
#[expect(
    clippy::unwrap_used,
    reason = "test support: panicking is the intended failure mode"
)]
#[must_use]
pub fn memory_connection() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .unwrap();
    crate::db::ensure_schema(&connection, 0, false).unwrap();
    connection
}

/// A fresh in-memory database borrowed as a pooled [`DbConn`](crate::DbConn) (the vault attached,
/// as in the app).
#[expect(
    clippy::unwrap_used,
    reason = "test support: panicking is the intended failure mode"
)]
#[must_use]
pub fn memory_db() -> crate::DbConn {
    crate::Db::open_in_memory().unwrap().conn().unwrap()
}

/// [`memory_db`] holding one workspace `id` named `name`.
#[expect(
    clippy::unwrap_used,
    reason = "test support: panicking is the intended failure mode"
)]
#[must_use]
pub fn memory_db_with_workspace(id: &str, name: &str) -> crate::DbConn {
    let store = memory_db();
    crate::write(&store, |tx| {
        crate::workspace::save_workspace(tx, &spanbay_model::Workspace::new(id, name).unwrap())
    })
    .unwrap();
    store
}
