use super::*;
use crate::db::schema::CURRENT_SCHEMA_VERSION;
use crate::{workspace, write};
use spanbay_model::models::Workspace;

/// A directory of its own per call: the tests run in parallel and each removes its directory.
fn temp_dir() -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "spanbay-maint-{}-{}-{}",
        std::process::id(),
        spanbay_base::time::now_ms(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_database_of_another_build_is_moved_aside_with_its_vault_and_a_fresh_one_opens() {
    let dir = temp_dir();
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
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_taken_backup_name_gets_a_counter() {
    let dir = temp_dir();
    let db = dir.join("a.sqlite3");
    std::fs::write(&db, b"x").unwrap();
    std::fs::write(with_suffix(&db, ".bak-stamp"), b"older").unwrap();
    let moved = set_aside(&db, &[dir.join("attachments")], "stamp").unwrap();
    assert_eq!(moved, vec![with_suffix(&db, ".bak-stamp-2")]);
    assert_eq!(
        std::fs::read(with_suffix(&db, ".bak-stamp")).unwrap(),
        b"older"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn backup_copies_database_and_vault_and_compaction_returns_free_pages() {
    let dir = temp_dir();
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
    let _ = std::fs::remove_dir_all(dir);
}
