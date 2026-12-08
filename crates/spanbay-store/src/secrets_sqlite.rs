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

fn filter_at_least(values: &[String], min_chars: usize) -> Vec<String> {
    let floor = min_chars.max(1);
    values
        .iter()
        .filter(|value| value.chars().take(floor).count() == floor)
        .cloned()
        .collect()
}

fn cached_needles(
    connection: &Connection,
    snapshot: &mut Option<(NeedleVersion, Vec<String>)>,
    version: NeedleVersion,
    min_chars: usize,
) -> Result<Vec<String>, StorageError> {
    if let Some((cached_version, all_values)) = snapshot
        && *cached_version == version
    {
        return Ok(filter_at_least(all_values, min_chars));
    }
    let all_values = secrets::values_at_least(connection, 1)?;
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
        self.with(|connection| secrets::get(connection, secret_ref))
    }

    fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
        let hint = self.with(|connection| {
            secrets::put(
                connection,
                secret_ref,
                plaintext,
                spanbay_base::time::now_ms(),
            )
        })?;
        self.invalidate_needle_cache();
        Ok(hint)
    }

    fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
        let deleted = self.with(|connection| secrets::delete(connection, secret_ref))?;
        self.invalidate_needle_cache();
        Ok(deleted)
    }

    fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
        self.with(|connection| secrets::hint(connection, secret_ref))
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
        match &self.backend {
            Backend::Pool(db) => {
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
                    None => connection.insert(db.open()?),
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
                result
            }
            Backend::Shared(_) => self.with(|connection| {
                // A transaction's uncommitted values must not survive its rollback in the cache.
                if !connection.is_autocommit() {
                    return secrets::values_at_least(connection, floor);
                }
                let mut cache = self
                    .needle_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let has_vault = match cache.has_vault {
                    Some(has_vault) => has_vault,
                    None => {
                        let has_vault = connection
                            .prepare_cached(
                                "SELECT EXISTS(SELECT 1 FROM pragma_database_list WHERE name = 'vault')",
                            )?
                            .query_row([], |row| row.get::<_, bool>(0))?;
                        cache.has_vault = Some(has_vault);
                        has_vault
                    }
                };
                let version = NeedleVersion {
                    changes: connection.total_changes(),
                    data_version: if has_vault {
                        vault_data_version(connection)?
                    } else {
                        0
                    },
                };
                let result = cached_needles(connection, &mut cache.snapshot, version, floor);
                if result.is_err() {
                    cache.snapshot = None;
                }
                result
            }),
        }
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

    #[test]
    fn a_failed_refresh_never_returns_a_stale_cached_snapshot() {
        // Pooled on-disk store: populate cache, then break the vault so the next refresh fails.
        let dir = std::env::temp_dir().join(format!(
            "spanbay-secrets-failclosed-{}-{}",
            std::process::id(),
            spanbay_base::time::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spanbay.sqlite3");
        let store = Arc::new(Mutex::new(WorkspaceStore::open(&path).unwrap()));
        let secrets = SqliteSecretStore::for_database(Arc::clone(&store), &DbHandle::path(&path));
        secrets.put("k1", "old-secret-value").unwrap();
        assert_eq!(
            secrets.try_active_redaction_needles().unwrap(),
            vec!["old-secret-value".to_owned()]
        );
        // Another writer commits a schema break in the vault, bumping `vault.data_version`.
        {
            let held = store.lock().unwrap();
            held.connection()
                .execute_batch("DROP TABLE vault.secrets")
                .unwrap();
        }
        assert!(
            secrets.try_active_redaction_needles().is_err(),
            "pooled store must fail closed rather than returning the stale snapshot"
        );
        let _ = std::fs::remove_dir_all(dir);

        // Shared in-memory store: populate cache, rotate, then break the table.
        let mem = Arc::new(Mutex::new(WorkspaceStore::open_in_memory().unwrap()));
        let mem_secrets = SqliteSecretStore::new(Arc::clone(&mem));
        mem_secrets.put("k1", "old-mem-secret").unwrap();
        assert_eq!(
            mem_secrets.try_active_redaction_needles().unwrap(),
            vec!["old-mem-secret".to_owned()]
        );
        mem_secrets.put("k2", "new-mem-secret").unwrap();
        mem.lock()
            .unwrap()
            .connection()
            .execute_batch("DROP TABLE secrets")
            .unwrap();
        assert!(
            mem_secrets.try_active_redaction_needles().is_err(),
            "shared store must fail closed rather than returning the stale snapshot"
        );
    }

    #[test]
    fn try_redaction_needles_at_least_serves_short_secrets_for_agent_guard() {
        let secrets = SqliteSecretStore::in_memory().unwrap();
        for (key, value) in [
            ("tiny", "abc"),
            ("four", "four"),
            ("five", "five!"),
            ("six", "p4ss6!"),
            ("seven", "seven!!"),
            ("unicode", "秘密四字"),
            ("long", "sk-long-secret-value"),
        ] {
            secrets.put(key, value).unwrap();
        }
        assert_eq!(
            secrets.try_active_redaction_needles().unwrap(),
            ["sk-long-secret-value"]
        );
        let mut four = secrets.try_redaction_needles_at_least(4).unwrap();
        four.sort();
        assert_eq!(
            four,
            [
                "five!",
                "four",
                "p4ss6!",
                "seven!!",
                "sk-long-secret-value",
                "秘密四字"
            ]
        );
        // Switching thresholds reuses the full snapshot without changing the legacy floor.
        assert_eq!(
            secrets.try_active_redaction_needles().unwrap(),
            ["sk-long-secret-value"]
        );
    }
}
