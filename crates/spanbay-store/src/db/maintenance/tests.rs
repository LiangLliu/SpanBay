use super::*;
use crate::db::schema::CURRENT_SCHEMA_VERSION;
use crate::{workspace, write};
use spanbay_model::models::Workspace;

#[test]
fn a_database_of_another_build_is_moved_aside_with_its_vault_and_a_fresh_one_opens() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let db = dir.join("spanbay.sqlite3");
    {
        let store = Db::open(&db).unwrap().conn().unwrap();
        write(&store, |tx| {
            workspace::save_workspace(tx, &Workspace::new("ws_old", "Old").unwrap())
        })
        .unwrap();
        store
            .pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 1)
            .unwrap();
    }
    let blob = dir.join("attachments").join("ab").join("ab12");
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, b"old attachment").unwrap();
    let (store, aside) = Db::open_or_set_aside(&db).unwrap();
    let aside = aside.expect("the old database is moved aside");
    // The old database's blobs go with it, so the start's attachment GC cannot reach them.
    let moved_blobs = aside
        .moved
        .iter()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("attachments.bak-"))
        })
        .expect("the attachment directory is moved aside");
    assert_eq!(
        std::fs::read(moved_blobs.join("ab").join("ab12")).unwrap(),
        b"old attachment"
    );
    assert!(!dir.join("attachments").exists());
    assert_eq!(aside.version, CURRENT_SCHEMA_VERSION + 1);
    let names: Vec<String> = aside
        .moved
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert!(names[0].starts_with("spanbay.sqlite3.bak-"), "{names:?}");
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("spanbay.sqlite3.secrets.bak-")),
        "{names:?}"
    );
    assert!(
        workspace::list_workspaces(&store.conn().unwrap())
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
    // The moved copy still holds the old data.
    let old = Connection::open(&aside.moved[0]).unwrap();
    let count: i64 = old
        .query_row("SELECT count(*) FROM workspaces", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1);
    drop(store);
    // A current database opens without moving anything.
    let (_, again) = Db::open_or_set_aside(&db).unwrap();
    assert!(again.is_none());
}

#[test]
fn a_taken_backup_name_gets_a_counter() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let db = dir.join("a.sqlite3");
    std::fs::write(&db, b"x").unwrap();
    std::fs::write(with_suffix(&db, ".bak-stamp"), b"older").unwrap();
    let moved = set_aside(&db, &[dir.join("attachments")], "stamp").unwrap();
    assert_eq!(moved, vec![with_suffix(&db, ".bak-stamp-2")]);
    assert_eq!(
        std::fs::read(with_suffix(&db, ".bak-stamp")).unwrap(),
        b"older"
    );
}

#[test]
fn backup_copies_database_and_vault_and_compaction_returns_free_pages() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let db = dir.join("live.sqlite3");
    let store = Db::open(&db).unwrap().conn().unwrap();
    write(&store, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws_1", "One").unwrap())
    })
    .unwrap();
    write(&store, |tx| {
        crate::secrets::put(tx, "env.e.token", "s3cr3t-value", 1)
    })
    .unwrap();
    store
        .execute_batch(
            "CREATE TABLE filler(x BLOB); \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 64) \
             INSERT INTO filler SELECT zeroblob(4096) FROM n; \
             DROP TABLE filler;",
        )
        .unwrap();
    assert!(free_bytes(&store).unwrap() > 0);

    let target = dir.join("copy.sqlite3");
    std::fs::write(&target, b"an older backup").unwrap();
    let files = backup_database(&store, &target).unwrap();
    assert_eq!(files.secrets, Some(dir.join("copy.sqlite3.secrets")));
    assert!(files.bytes > 0);
    let copy = Connection::open(&target).unwrap();
    let workspaces: i64 = copy
        .query_row("SELECT count(*) FROM workspaces", [], |row| row.get(0))
        .unwrap();
    assert_eq!(workspaces, 1);
    let vault = Connection::open(dir.join("copy.sqlite3.secrets")).unwrap();
    let secret: String = vault
        .query_row("SELECT value_text FROM secrets", [], |row| row.get(0))
        .unwrap();
    assert_eq!(secret, "s3cr3t-value");
    assert!(!with_suffix(&target, ".partial").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("copy.sqlite3.secrets"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "the vault copy is owner-only");
    }

    compact_database(&store).unwrap();
    assert_eq!(free_bytes(&store).unwrap(), 0);
}

#[cfg(unix)]
#[test]
fn a_failed_rename_puts_back_every_file_already_moved() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let db = dir.join("a.sqlite3");
    std::fs::write(&db, b"db").unwrap();
    std::fs::write(vault_path(&db), b"vault").unwrap();
    // The extra directory sits in a folder that refuses renames, after the database and vault.
    let locked = dir.join("locked");
    let blobs = locked.join("attachments");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let enforced = std::fs::write(locked.join("probe"), b"").is_err();
    let result = set_aside(&db, std::slice::from_ref(&blobs), "stamp");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    if !enforced {
        // Running as root: directory permissions are not enforced, nothing to observe.
        return;
    }
    let error = result.unwrap_err();
    assert!(
        matches!(&error, StorageError::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied),
        "{error:?}"
    );
    assert_eq!(std::fs::read(&db).unwrap(), b"db");
    assert_eq!(std::fs::read(vault_path(&db)).unwrap(), b"vault");
    assert!(blobs.is_dir());
    assert!(!with_suffix(&db, ".bak-stamp").exists());
    assert!(!with_suffix(&vault_path(&db), ".bak-stamp").exists());
}

#[test]
fn a_writer_blocked_by_another_transaction_reports_busy_and_a_failed_compaction_restores_the_timeout()
 {
    use spanbay_base::error::{AppError, ErrorCode};
    let temp = tempfile::tempdir().unwrap();
    let store = Db::open(temp.path().join("busy.sqlite3")).unwrap();
    let holder = store.conn().unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    // `VACUUM` cannot run inside a transaction; the connection still goes back with the default
    // wait, not the long compaction one.
    assert!(compact_database(&holder).is_err());
    let wait_ms: i64 = holder
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        u128::try_from(wait_ms).unwrap(),
        crate::db::schema::DEFAULT_BUSY_TIMEOUT.as_millis()
    );

    let writer = store.conn().unwrap();
    writer.busy_timeout(Duration::from_millis(50)).unwrap();
    let error = write(&writer, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws_busy", "Busy").unwrap())
    })
    .unwrap_err();
    assert_eq!(AppError::from(error).code(), Some(ErrorCode::DatabaseBusy));
    holder.execute_batch("ROLLBACK").unwrap();
}
