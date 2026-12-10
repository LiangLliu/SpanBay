//! The database handle and its connection pool.
//!
//! A [`Db`] is a cheap, cloneable handle to one database. [`Db::conn`] borrows a [`DbConn`] that
//! returns to the pool on drop, rolled back if it was left inside a transaction. Two pool shapes:
//!
//! * **single** (capacity 1): exactly one connection; another thread's borrow waits until it comes
//!   back, a second borrow on the owning thread fails with [`StorageError::NestedBorrow`] instead
//!   of deadlocking. Every in-memory database.
//! * **pooled**: borrows are unbounded, new connections are opened on demand and at most
//!   [`MAX_IDLE`] idle ones are kept. Every file database: writers serialize in SQLite
//!   (`BEGIN IMMEDIATE` plus `busy_timeout`), not in this process.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};

use rusqlite::Connection;

use crate::StorageError;

/// Most idle connections a pooled [`Db`] keeps; it does not cap how many are borrowed at once.
const MAX_IDLE: usize = 8;

/// A handle to one database: the in-memory one or a file with its vault.
#[derive(Debug, Clone)]
pub struct Db {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// `None` for an in-memory database.
    path: Option<PathBuf>,
    state: Mutex<State>,
    returned: Condvar,
}

#[derive(Debug, Default)]
struct State {
    idle: Vec<Connection>,
    /// The thread holding the connection of a single pool.
    owner: Option<ThreadId>,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Frees the single connection's slot and wakes one waiting borrower.
    fn release(&self, mut state: MutexGuard<'_, State>) {
        state.owner = None;
        drop(state);
        self.returned.notify_one();
    }
}

impl Db {
    /// A handle over an opened, configured `connection`: pooled on the file at `path`, single
    /// for an in-memory database (`path` is `None`).
    pub(super) fn new(path: Option<PathBuf>, connection: Connection) -> Self {
        Self {
            inner: Arc::new(Inner {
                path,
                state: Mutex::new(State {
                    idle: vec![connection],
                    owner: None,
                }),
                returned: Condvar::new(),
            }),
        }
    }

    /// Borrows a connection: the pool's idle one, a freshly opened and configured one (pooled
    /// file database), or the single one once it is returned.
    ///
    /// # Errors
    /// [`StorageError::NestedBorrow`] when this thread already holds the connection of a single
    /// handle; [`StorageError::Sqlite`]/[`StorageError::Io`] when a new file connection cannot be
    /// opened or configured.
    pub fn conn(&self) -> Result<DbConn, StorageError> {
        let inner = &self.inner;
        let mut state = inner.state();
        if inner.path.is_none() {
            let me = thread::current().id();
            loop {
                match state.owner {
                    Some(owner) if owner == me => return Err(StorageError::NestedBorrow),
                    Some(_) => {
                        state = inner
                            .returned
                            .wait(state)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                    None => break,
                }
            }
            state.owner = Some(me);
        }
        let idle = state.idle.pop();
        drop(state);
        let connection = match (idle, &inner.path) {
            (Some(connection), _) => connection,
            (None, Some(path)) => Self::fresh(path)?,
            (None, None) => {
                inner.release(inner.state());
                return Err(StorageError::internal(
                    "the in-memory database connection is gone",
                ));
            }
        };
        Ok(DbConn {
            conn: Some(connection),
            db: Arc::clone(inner),
        })
    }

    /// A new configured connection to the file at `path`.
    fn fresh(path: &Path) -> Result<Connection, StorageError> {
        let connection = Connection::open(path)?;
        super::configure(&connection, Some(path))?;
        Ok(connection)
    }

    /// The database file; `None` for an in-memory database.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// Whether borrows never wait and never conflict (a file database), so a borrowed connection
    /// may be kept for a while.
    pub(crate) fn is_pooled(&self) -> bool {
        self.inner.path.is_some()
    }

    /// Fails for an in-memory database: what `needs` names runs on the file only.
    ///
    /// # Errors
    /// [`StorageError::MemoryDatabase`] for an in-memory database.
    pub fn require_file(&self, needs: &'static str) -> Result<(), StorageError> {
        match self.inner.path {
            Some(_) => Ok(()),
            None => Err(StorageError::MemoryDatabase { needs }),
        }
    }
}

/// A borrowed connection. On drop it rolls back a transaction left open and goes back to its
/// pool (a file connection still inside a transaction after the rollback is closed instead).
/// `Send`, so it may move to a blocking thread; never hold it across an `.await` (clippy
/// `await_holding_invalid_type`). Do not move a single-handle (in-memory) `DbConn` across
/// threads, because ownership is tracked by the borrowing thread.
#[derive(Debug)]
pub struct DbConn {
    conn: Option<Connection>,
    db: Arc<Inner>,
}

impl std::ops::Deref for DbConn {
    type Target = Connection;

    #[expect(
        clippy::expect_used,
        reason = "conn is Some from construction until Drop"
    )]
    fn deref(&self) -> &Connection {
        self.conn
            .as_ref()
            .expect("conn is Some from construction until Drop")
    }
}

// Tests install connection hooks (a busy handler) that need `&mut Connection`.
#[cfg(any(test, feature = "test-support"))]
impl std::ops::DerefMut for DbConn {
    #[expect(
        clippy::expect_used,
        reason = "conn is Some from construction until Drop"
    )]
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn
            .as_mut()
            .expect("conn is Some from construction until Drop")
    }
}

impl Drop for DbConn {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK;");
        }
        let db = &self.db;
        let mut state = db.state();
        let is_single = db.path.is_none();
        // The in-memory connection is the database itself: it always goes back.
        let reusable = conn.is_autocommit() || is_single;
        if reusable && (is_single || state.idle.len() < MAX_IDLE) {
            state.idle.push(conn);
        }
        if is_single {
            db.release(state);
        }
    }
}

#[cfg(test)]
mod tests;
