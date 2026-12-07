//! [`SecretStore`] over the `secrets` table of the application database: plaintext, in the
//! `<db>.secrets` vault file when one is attached (never encrypted).

use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::Connection;
use spanbay_base::{
    error::AppError,
    secrets::{MIN_REDACTION_CHARS, SecretHint, SecretStore},
};

use crate::storage::{DbConn, DbHandle, StorageError, WorkspaceStore, secrets};

/// Where the secret statements run.
#[derive(Clone)]
enum Backend {
    /// Pooled connections of an on-disk database: the shared store lock is never taken, so a
    /// caller that holds it can still read and write secrets.
    Pool(DbHandle),
    /// The shared store connection (an in-memory store has no file to pool): every call takes the
    /// store lock, so it must not be used while the caller already holds that lock.
    Shared(Arc<Mutex<WorkspaceStore>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NeedleVersion {
    changes: u64,
    data_version: i64,
}

#[derive(Default)]
struct NeedleCache {
    connection: Option<DbConn>,
    has_vault: Option<bool>,
    snapshot: Option<(NeedleVersion, Vec<String>)>,
}

fn cached_needles(
    connection: &Connection,
    snapshot: &mut Option<(NeedleVersion, Vec<String>)>,
    version: NeedleVersion,
) -> Result<Vec<String>, StorageError> {
    if let Some((cached_version, needles)) = snapshot
        && *cached_version == version
    {
        return Ok(needles.clone());
    }
    let needles = secrets::values_at_least(connection, MIN_REDACTION_CHARS)?;
    *snapshot = Some((version, needles.clone()));
    Ok(needles)
}

fn vault_data_version(connection: &Connection) -> Result<i64, StorageError> {
    Ok(connection
        .prepare_cached("PRAGMA vault.data_version")?
        .query_row([], |row| row.get(0))?)
}

/// The default [`SecretStore`].
#[derive(Clone)]
pub struct SqliteSecretStore {
    backend: Backend,
    needle_cache: Arc<Mutex<NeedleCache>>,
}

impl SqliteSecretStore {
    /// A store over the shared store connection; see [`SqliteSecretStore::for_database`] for an
    /// on-disk database.
    #[must_use]
    pub fn new(store: Arc<Mutex<WorkspaceStore>>) -> Self {
        Self {
            backend: Backend::Shared(store),
            needle_cache: Arc::new(Mutex::new(NeedleCache::default())),
        }
    }

    /// A store over `db`'s pooled connections when it is on disk, else over the shared `store`
    /// connection.
    #[must_use]
    pub fn for_database(store: Arc<Mutex<WorkspaceStore>>, db: &DbHandle) -> Self {
        match db {
            DbHandle::Path { .. } => Self {
                backend: Backend::Pool(db.clone()),
                needle_cache: Arc::new(Mutex::new(NeedleCache::default())),
            },
            DbHandle::Unavailable => Self::new(store),
        }
    }

    /// A store over a private in-memory database, for headless tools and tests without an
    /// application state.
    ///
    /// # Errors
    /// [`AppError::Database`] when SQLite cannot open the in-memory database.
    pub fn in_memory() -> Result<Self, AppError> {
        Ok(Self::new(Arc::new(Mutex::new(
            WorkspaceStore::open_in_memory()?,
        ))))
    }

    /// Runs `work` on a pooled connection or under the shared store lock.
    fn with<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, StorageError>,
    ) -> Result<T, AppError> {
        match &self.backend {
            Backend::Pool(db) => {
                let connection = db.open()?;
                work(&connection).map_err(AppError::from)
            }
            Backend::Shared(store) => {
                let store = store.lock().unwrap_or_else(PoisonError::into_inner);
                work(store.connection()).map_err(AppError::from)
            }
        }
    }
}

impl SecretStore for SqliteSecretStore {
    fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
        self.with(|connection| secrets::get(connection, secret_ref))
    }

    fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
        self.with(|connection| {
            secrets::put(
                connection,
                secret_ref,
                plaintext,
                spanbay_base::time::now_ms(),
            )
        })
    }

    fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
        self.with(|connection| secrets::delete(connection, secret_ref))
    }

    fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
        self.with(|connection| secrets::hint(connection, secret_ref))
    }

    /// Fails open: the trait cannot return an error, so a failed read yields no needles and the
    /// caller redacts nothing.
    fn active_redaction_needles(&self) -> Vec<String> {
        let read = || -> Result<Vec<String>, AppError> {
            match &self.backend {
                Backend::Pool(db) => {
                    let mut cache = self.needle_cache.lock().unwrap_or_else(PoisonError::into_inner);
                    let NeedleCache { connection, snapshot, .. } = &mut *cache;
                    let connection = match connection {
                        Some(connection) => connection,
                        None => connection.insert(db.open()?),
                    };
                    // data_version is comparable only on the same connection, and changes at commit.
                    let version = NeedleVersion { changes: 0, data_version: vault_data_version(connection)? };
                    cached_needles(connection, snapshot, version).map_err(AppError::from)
                }
                Backend::Shared(_) => self.with(|connection| {
                    // A transaction's uncommitted values must not survive its rollback in the cache.
                    if !connection.is_autocommit() {
                        return secrets::values_at_least(connection, MIN_REDACTION_CHARS);
                    }
                    let mut cache = self.needle_cache.lock().unwrap_or_else(PoisonError::into_inner);
                    let has_vault = match cache.has_vault {
                        Some(has_vault) => has_vault,
                        None => {
                            let has_vault = connection.prepare_cached(
                                "SELECT EXISTS(SELECT 1 FROM pragma_database_list WHERE name = 'vault')",
                            )?.query_row([], |row| row.get::<_, bool>(0))?;
                            cache.has_vault = Some(has_vault);
                            has_vault
                        }
                    };
                    let version = NeedleVersion {
                        changes: connection.total_changes(),
                        data_version: if has_vault { vault_data_version(connection)? } else { 0 },
                    };
                    cached_needles(connection, &mut cache.snapshot, version)
                }),
            }
        };
        read().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_on_disk_store_serves_secrets_while_the_store_lock_is_held() {
        let dir = std::env::temp_dir().join(format!(
            "spanbay-secrets-{}-{}",
            std::process::id(),
            spanbay_base::time::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spanbay.sqlite3");
        let store = Arc::new(Mutex::new(WorkspaceStore::open(&path).unwrap()));
        let secrets = SqliteSecretStore::for_database(Arc::clone(&store), &DbHandle::path(&path));
        let held = store.lock().unwrap();
        secrets.put("env.e.token", "value-long-enough").unwrap();
        assert_eq!(
            secrets.get("env.e.token").unwrap().as_deref(),
            Some("value-long-enough")
        );
        // The shared connection sees what the pooled one wrote.
        assert_eq!(
            held.secret_get("env.e.token").unwrap().as_deref(),
            Some("value-long-enough")
        );
        assert_eq!(
            secrets.active_redaction_needles(),
            vec!["value-long-enough".to_owned()]
        );
        assert!(secrets.delete("env.e.token").unwrap());
        drop(held);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_redaction_needles_invalidates_on_put_delete_and_direct_store_writes() {
        let dir = std::env::temp_dir().join(format!(
            "spanbay-secrets-cache-{}-{}",
            std::process::id(),
            spanbay_base::time::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spanbay.sqlite3");
        let store = Arc::new(Mutex::new(WorkspaceStore::open(&path).unwrap()));
        let secrets = SqliteSecretStore::for_database(Arc::clone(&store), &DbHandle::path(&path));

        assert!(secrets.active_redaction_needles().is_empty());
        secrets.put("k1", "secret-val-alpha").unwrap();
        assert_eq!(
            secrets.active_redaction_needles(),
            vec!["secret-val-alpha".to_owned()]
        );

        // Direct write on WorkspaceStore connection invalidates the cache immediately.
        {
            let held = store.lock().unwrap();
            held.secret_put("k2", "secret-val-beta", 10).unwrap();
        }
        let mut needles = secrets.active_redaction_needles();
        needles.sort();
        assert_eq!(
            needles,
            vec!["secret-val-alpha".to_owned(), "secret-val-beta".to_owned()]
        );

        // Direct SQL delete via save_app_global_variables invalidates the cache too.
        {
            let held = store.lock().unwrap();
            let var = spanbay_model::models::EnvironmentVariable::masked("g1", "secret-val-gamma")
                .unwrap();
            held.save_app_global_variables(&[var]).unwrap();
        }
        assert!(
            secrets
                .active_redaction_needles()
                .contains(&"secret-val-gamma".to_owned())
        );
        {
            let held = store.lock().unwrap();
            held.save_app_global_variables(&[]).unwrap();
        }
        assert!(
            !secrets
                .active_redaction_needles()
                .contains(&"secret-val-gamma".to_owned())
        );

        secrets.delete("k1").unwrap();
        assert_eq!(
            secrets.active_redaction_needles(),
            vec!["secret-val-beta".to_owned()]
        );

        // An independent writer's commit invalidates even a cache read during its transaction.
        let shared_secrets = SqliteSecretStore::new(Arc::clone(&store));
        assert_eq!(
            shared_secrets.active_redaction_needles(),
            vec!["secret-val-beta"]
        );
        let writer = DbHandle::path(&path).open().unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        secrets::put(&writer, "k3", "secret-val-delta", 11).unwrap();
        assert_eq!(secrets.active_redaction_needles(), vec!["secret-val-beta"]);
        writer.execute_batch("COMMIT").unwrap();
        assert!(
            secrets
                .active_redaction_needles()
                .contains(&"secret-val-delta".to_owned())
        );
        assert!(
            shared_secrets
                .active_redaction_needles()
                .contains(&"secret-val-delta".to_owned())
        );
        writer
            .execute("DELETE FROM secrets WHERE secret_ref = 'k3'", [])
            .unwrap();
        assert_eq!(secrets.active_redaction_needles(), vec!["secret-val-beta"]);
        assert_eq!(
            shared_secrets.active_redaction_needles(),
            vec!["secret-val-beta"]
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn in_memory_needles_do_not_cache_rolled_back_values() {
        let store = Arc::new(Mutex::new(WorkspaceStore::open_in_memory().unwrap()));
        let secrets = SqliteSecretStore::new(Arc::clone(&store));
        secrets.put("k1", "committed-secret").unwrap();
        assert_eq!(secrets.active_redaction_needles(), vec!["committed-secret"]);
        {
            let held = store.lock().unwrap();
            held.connection().execute_batch("BEGIN IMMEDIATE").unwrap();
            secrets::put(held.connection(), "k2", "rolled-back-secret", 1).unwrap();
        }
        assert!(
            secrets
                .active_redaction_needles()
                .contains(&"rolled-back-secret".to_owned())
        );
        store
            .lock()
            .unwrap()
            .connection()
            .execute_batch("ROLLBACK")
            .unwrap();
        assert_eq!(secrets.active_redaction_needles(), vec!["committed-secret"]);
        store
            .lock()
            .unwrap()
            .connection()
            .execute("DELETE FROM secrets", [])
            .unwrap();
        assert!(secrets.active_redaction_needles().is_empty());
    }
}
