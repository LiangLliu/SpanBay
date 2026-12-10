use rusqlite::MAIN_DB;

use super::*;

fn connection() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch("CREATE TABLE t (v INTEGER)")
        .unwrap();
    connection
}

fn insert(connection: &Connection, value: i64) -> Result<(), StorageError> {
    connection.execute("INSERT INTO t (v) VALUES (?1)", [value])?;
    Ok(())
}

fn values(connection: &Connection) -> Vec<i64> {
    let mut statement = connection.prepare("SELECT v FROM t ORDER BY v").unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn failed() -> StorageError {
    StorageError::internal("failed on purpose")
}

#[test]
fn a_top_level_write_commits_on_ok_and_rolls_back_on_err() {
    let c = connection();
    write(&c, |tx| insert(tx, 1)).unwrap();
    assert!(c.is_autocommit());
    let result: Result<(), StorageError> = write(&c, |tx| {
        insert(tx, 2)?;
        Err(failed())
    });
    assert!(result.is_err());
    assert!(c.is_autocommit());
    assert_eq!(values(&c), [1]);
}

#[test]
fn a_write_holds_the_write_lock_before_its_first_statement() {
    let c = connection();
    write(&c, |tx| {
        assert_eq!(
            tx.transaction_state(Some(MAIN_DB)).unwrap(),
            TransactionState::Write
        );
        Ok::<_, StorageError>(())
    })
    .unwrap();
}

#[test]
fn a_failed_nested_write_undoes_only_its_own_rows() {
    let c = connection();
    write(&c, |outer| {
        insert(outer, 1)?;
        let inner: Result<(), StorageError> = write(outer, |tx| {
            insert(tx, 2)?;
            Err(failed())
        });
        assert!(inner.is_err());
        assert!(!outer.is_autocommit(), "the outer transaction stays open");
        insert(outer, 3)
    })
    .unwrap();
    assert_eq!(values(&c), [1, 3]);
}

#[test]
fn a_released_nested_write_rolls_back_with_its_failed_outer_transaction() {
    let c = connection();
    let result: Result<(), StorageError> = write(&c, |outer| {
        insert(outer, 1)?;
        write(outer, |tx| insert(tx, 2))?;
        Err(failed())
    });
    assert!(result.is_err());
    assert!(c.is_autocommit());
    assert!(values(&c).is_empty());
}

#[test]
fn same_named_savepoints_roll_back_the_innermost_one_only() {
    let c = connection();
    write(&c, |outer| {
        insert(outer, 1)?;
        write(outer, |middle| {
            insert(middle, 2)?;
            let inner: Result<(), StorageError> = write(middle, |tx| {
                insert(tx, 3)?;
                Err(failed())
            });
            assert!(inner.is_err());
            insert(middle, 4)
        })
    })
    .unwrap();
    assert_eq!(values(&c), [1, 2, 4]);
}

#[test]
fn a_write_inside_a_read_snapshot_is_refused_and_writes_nothing() {
    let c = connection();
    let result: Result<(), StorageError> = read(&c, |snapshot| {
        assert_eq!(values(snapshot), Vec::<i64>::new());
        write(snapshot, |tx| insert(tx, 1))
    });
    assert!(matches!(result, Err(StorageError::WriteInReadTransaction)));
    assert!(c.is_autocommit());
    assert!(values(&c).is_empty());
}

#[test]
fn a_write_as_the_first_statement_of_a_read_is_refused() {
    let c = connection();
    let result: Result<(), StorageError> = read(&c, |snapshot| write(snapshot, |tx| insert(tx, 1)));
    assert!(matches!(result, Err(StorageError::WriteInReadTransaction)));
    assert!(values(&c).is_empty());
}

#[test]
fn a_write_after_reading_only_the_vault_inside_a_read_is_refused() {
    let c = connection();
    c.execute_batch("ATTACH ':memory:' AS vault; CREATE TABLE vault.s (v INTEGER)")
        .unwrap();
    let result: Result<(), StorageError> = read(&c, |snapshot| {
        let _: i64 = snapshot.query_row("SELECT count(*) FROM vault.s", [], |row| row.get(0))?;
        write(snapshot, |tx| insert(tx, 1))
    });
    assert!(matches!(result, Err(StorageError::WriteInReadTransaction)));
    assert!(values(&c).is_empty());
}

#[test]
fn a_read_sees_one_snapshot_while_another_connection_commits() {
    let dir = std::env::temp_dir().join(format!("spanbay-tx-read-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("snapshot.sqlite3");
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (v INTEGER);")
        .unwrap();
    let reader = Connection::open(&path).unwrap();
    let (before, after) = read(&reader, |snapshot| {
        let before = values(snapshot);
        insert(&writer, 1)?;
        Ok::<_, StorageError>((before, values(snapshot)))
    })
    .unwrap();
    assert_eq!((before, after), (Vec::new(), Vec::new()));
    assert_eq!(values(&reader), [1]);
    drop((reader, writer));
    std::fs::remove_dir_all(&dir).unwrap();
}
