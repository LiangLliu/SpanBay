//! Whole-file database care: moving aside a database this build cannot open, consistent copies
//! (`VACUUM INTO`) for the in-app backup, compaction (`VACUUM`) and the free space a compaction
//! would give back. The functions take a [`Connection`] so the app runs the long ones on a
//! pooled connection.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_base::platform::DataDirs;

use super::Db;
use super::vault::{vault_attached, vault_path};
use crate::StorageError;

/// A database moved aside at start because another SpanBay build created it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAsideDatabase {
    /// The schema fingerprint the old database carried.
    pub version: i64,
    /// Where each moved file went, the database first and its `.secrets` vault next when it
    /// existed (write-ahead log and journal files and the attachment directory follow).
    pub moved: Vec<PathBuf>,
}

/// What [`backup_database`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFiles {
    /// The copy of the main database.
    pub database: PathBuf,
    /// The copy of the vault next to it (`<database>.secrets`, plaintext, owner-only); `None` for a
    /// store without a vault.
    pub secrets: Option<PathBuf>,
    /// Bytes of both copies together.
    pub bytes: u64,
}

/// Suffixes of the files that belong to one SQLite database, besides the file itself.
const COMPANIONS: [&str; 3] = ["-wal", "-shm", "-journal"];

impl Db {
    /// [`Db::open`], except that a database created by another build (a schema
    /// fingerprint this build does not know) is moved aside, with its vault, journal files and
    /// the `attachments` directory next to it, to `<name>.bak-<UTC time>` and a fresh database is
    /// created in its place. The moved files
    /// are reported so the caller can tell the user where the old data is. Any other failure is
    /// returned as is.
    ///
    /// # Errors
    /// [`StorageError`] when the database cannot be opened, moved aside or created.
    pub fn open_or_set_aside(
        path: impl AsRef<Path>,
    ) -> Result<(Self, Option<SetAsideDatabase>), StorageError> {
        let path = path.as_ref();
        match Self::open(path) {
            Ok(db) => Ok((db, None)),
            Err(StorageError::UnsupportedSchemaVersion { version }) => {
                // The attachment blobs belong to the old database: left in place, the start's
                // attachment GC would find no reference to them in the fresh database and delete
                // them, leaving the moved copy with dangling attachments and undo journal.
                let attachments = DataDirs::for_database(path).attachments;
                let moved = set_aside(path, &[attachments], &backup_stamp()?)?;
                let db = Self::open(path)?;
                Ok((db, Some(SetAsideDatabase { version, moved })))
            }
            Err(error) => Err(error),
        }
    }
}

/// UTC time as `YYYYMMDD-HHMMSS`, from SQLite's clock so no time crate is needed.
fn backup_stamp() -> Result<String, StorageError> {
    Ok(Connection::open_in_memory()?.query_row(
        "SELECT strftime('%Y%m%d-%H%M%S', 'now')",
        [],
        |row| row.get(0),
    )?)
}

/// `file` with `suffix` appended to its name.
fn with_suffix(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Renames the database at `path`, its vault, their companion files and the `extra` files or
/// directories that belong to it to `<name>.bak-<stamp>` (`-2`, `-3` … when that name is taken,
/// one suffix for all). All or nothing: when one rename fails, the files already moved are put
/// back, so a fresh database never starts next to a stale write-ahead log, vault or blob store.
fn set_aside(path: &Path, extra: &[PathBuf], stamp: &str) -> Result<Vec<PathBuf>, StorageError> {
    let vault = vault_path(path);
    let mut files = vec![path.to_path_buf(), vault.clone()];
    for base in [path, vault.as_path()] {
        files.extend(COMPANIONS.iter().map(|suffix| with_suffix(base, suffix)));
    }
    files.extend(extra.iter().cloned());
    let mut attempt = 1;
    let suffix = loop {
        let suffix = if attempt == 1 {
            format!(".bak-{stamp}")
        } else {
            format!(".bak-{stamp}-{attempt}")
        };
        if !files.iter().any(|file| with_suffix(file, &suffix).exists()) {
            break suffix;
        }
        attempt += 1;
    };
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for file in files.into_iter().filter(|file| file.exists()) {
        let target = with_suffix(&file, &suffix);
        if let Err(error) = std::fs::rename(&file, &target) {
            for (from, to) in moved.iter().rev() {
                let _ = std::fs::rename(to, from);
            }
            return Err(StorageError::Io(std::io::Error::new(
                error.kind(),
                format!(
                    "could not move {} aside to {}: {error}",
                    file.display(),
                    target.display()
                ),
            )));
        }
        moved.push((file, target));
    }
    Ok(moved.into_iter().map(|(_, target)| target).collect())
}

/// Writes a copy of the database to `destination` and, when a vault is attached, of the vault to
/// `<destination>.secrets`, each through `VACUUM INTO`. Each copy is consistent in itself (one
/// read transaction, so concurrent writers neither block nor tear it), but the two are separate
/// snapshots: SQLite cannot run `VACUUM INTO` inside a transaction, so a write committed between
/// them can be in one copy and not the other. Each copy is built in an owner-only temp file next
/// to its destination and renamed over it at the end, the vault first, so an existing file is
/// replaced only by a complete copy and a failure never pairs a new database with an old vault.
///
/// # Errors
/// [`StorageError::Validation`] for a destination that is not valid UTF-8 (SQLite would write
/// another file); [`StorageError`] when a file cannot be created or SQLite fails. Temp files
/// that were not renamed are removed.
pub fn backup_database(
    connection: &Connection,
    destination: &Path,
) -> Result<BackupFiles, StorageError> {
    if destination.to_str().is_none() {
        return Err(StorageError::validation(format!(
            "the backup path {} is not valid UTF-8",
            destination.display()
        )));
    }
    let secrets = vault_attached(connection)?.then(|| vault_path(destination));
    let mut targets = vec![("main", destination.to_path_buf())];
    if let Some(secrets) = &secrets {
        targets.push(("vault", secrets.clone()));
    }
    let mut written: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| {
        for (schema, target) in &targets {
            let temp = with_suffix(target, ".partial");
            // `VACUUM INTO` needs an absent or empty file; an empty owner-only one keeps the copy
            // (the vault holds secrets in plaintext) unreadable to others from the first byte.
            let _ = std::fs::remove_file(&temp);
            spanbay_base::platform::open_private_append(&temp).map(drop)?;
            written.push((temp.clone(), target.clone()));
            // Lossless: `destination` was checked to be UTF-8 and the suffixes are ASCII.
            connection.execute(
                &format!("VACUUM {schema} INTO ?1"),
                [temp.to_string_lossy().as_ref()],
            )?;
        }
        Ok::<(), StorageError>(())
    })();
    if let Err(error) = result {
        for (temp, _) in &written {
            let _ = std::fs::remove_file(temp);
        }
        return Err(error);
    }
    // The vault (last written) is renamed first: when a later rename fails, the old database is
    // left next to a newer vault rather than a new database next to an old vault.
    for (index, (temp, target)) in written.iter().enumerate().rev() {
        if let Err(error) = std::fs::rename(temp, target) {
            for (temp, _) in &written[..=index] {
                let _ = std::fs::remove_file(temp);
            }
            return Err(error.into());
        }
    }
    let bytes = written
        .iter()
        .map(|(_, target)| std::fs::metadata(target).map_or(0, |meta| meta.len()))
        .sum();
    Ok(BackupFiles {
        database: destination.to_path_buf(),
        secrets,
        bytes,
    })
}

/// How long the compacting connection waits for other writers to finish before `VACUUM` gives
/// up; every other connection keeps [`super::schema::DEFAULT_BUSY_TIMEOUT`].
const COMPACT_BUSY_TIMEOUT: Duration = Duration::from_secs(60);

/// Rebuilds the database (and the vault when attached) without free pages and truncates the
/// write-ahead log, so space freed by clears goes back to the file system. The connection waits
/// up to a minute for writers in flight; writers that start meanwhile wait up to their own busy
/// timeout and then fail with `DatabaseBusy`. A checkpoint that cannot truncate because a reader
/// still pins the log is logged, not an error: the next checkpoint finishes it.
///
/// # Errors
/// [`StorageError::Sqlite`] when SQLite cannot vacuum (for example inside a transaction).
pub fn compact_database(connection: &Connection) -> Result<(), StorageError> {
    connection.busy_timeout(COMPACT_BUSY_TIMEOUT)?;
    let result = vacuum_and_checkpoint(connection);
    // Restored even after a failure: the connection goes back to the pool.
    connection.busy_timeout(super::schema::DEFAULT_BUSY_TIMEOUT)?;
    result
}

fn vacuum_and_checkpoint(connection: &Connection) -> Result<(), StorageError> {
    connection.execute_batch("VACUUM main;")?;
    let schemas: &[&str] = if vault_attached(connection)? {
        connection.execute_batch("VACUUM vault;")?;
        &["main", "vault"]
    } else {
        &["main"]
    };
    // The pragma answers a row (busy, log, checkpointed): read it rather than execute it. The
    // vault's log is truncated too, so deleted secrets do not linger in it; on a database that
    // is not in WAL mode the pragma is a no-op.
    for schema in schemas {
        let busy: i64 = connection.query_row(
            &format!("PRAGMA {schema}.wal_checkpoint(TRUNCATE)"),
            [],
            |row| row.get(0),
        )?;
        if busy != 0 {
            log_line(
                LogLevel::Info,
                "store",
                &format!(
                    "compaction left the {schema} write-ahead log for the next checkpoint: a reader holds it"
                ),
            );
        }
    }
    Ok(())
}

/// Bytes of the main database's free pages: what a compaction would give back to the disk.
///
/// # Errors
/// [`StorageError::Sqlite`] when the pragmas cannot be read.
pub fn free_bytes(connection: &Connection) -> Result<u64, StorageError> {
    let pages: i64 = connection.query_row("PRAGMA main.freelist_count", [], |row| row.get(0))?;
    let size: i64 = connection.query_row("PRAGMA main.page_size", [], |row| row.get(0))?;
    Ok(u64::try_from(pages.saturating_mul(size)).unwrap_or(0))
}

#[cfg(test)]
mod tests;
