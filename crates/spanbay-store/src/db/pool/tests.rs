//! The pool's borrow and return contract.

use std::sync::mpsc;
use std::time::Duration;

use super::Db;
use crate::StorageError;
use crate::db::test_support::TestDb;
use crate::{workspace, write};

#[test]
fn a_connection_dropped_mid_transaction_returns_rolled_back() {
    let file = TestDb::new("pool_rollback");
    let pool = Db::open(&file.path).unwrap();

    let connection = pool.conn().unwrap();
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
             INSERT INTO app_settings (section, version, value_json, updated_at_ms)
             VALUES ('dropped', 1, '{}', 0);",
        )
        .unwrap();
    drop(connection);

    let connection = pool.conn().unwrap();
    assert!(connection.is_autocommit());
    let rows: i64 = connection
        .query_row(
            "SELECT count(*) FROM app_settings WHERE section = 'dropped'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn a_second_borrow_on_the_holding_thread_fails_instead_of_deadlocking() {
    let db = Db::open_in_memory().unwrap();
    let held = db.conn().unwrap();
    assert!(matches!(db.conn(), Err(StorageError::NestedBorrow)));
    drop(held);
    assert!(db.conn().is_ok());
}

#[test]
fn another_thread_waits_for_the_single_connection_and_sees_its_writes() {
    let db = Db::open_in_memory().unwrap();
    let held = db.conn().unwrap();
    let (tx, rx) = mpsc::channel();
    let waiter = {
        let db = db.clone();
        std::thread::spawn(move || {
            let connection = db.conn().unwrap();
            tx.send(()).unwrap();
            workspace::list_app_settings(&connection).unwrap().len()
        })
    };
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    write(&held, |tx| {
        workspace::save_app_settings(
            tx,
            &[spanbay_model::stored_setting::StoredSetting {
                section: "s".to_owned(),
                version: 1,
                value_json: "{}".to_owned(),
            }],
            workspace::ProxyPasswordWrite::Keep,
            0,
        )
    })
    .unwrap();
    drop(held);
    assert_eq!(waiter.join().unwrap(), 1);
}

#[test]
fn a_new_pooled_connection_is_configured_like_the_first() {
    let file = TestDb::new("pool_configured");
    let pool = Db::open(&file.path).unwrap();
    let first = pool.conn().unwrap();
    // Held, so the second borrow opens a fresh connection.
    let fresh = pool.conn().unwrap();
    let folded: String = fresh
        .query_row("SELECT pd_unicode_casefold('ÉLAN')", [], |row| row.get(0))
        .unwrap();
    assert_eq!(folded, "élan");
    let vault: i64 = fresh
        .query_row(
            "SELECT count(*) FROM pragma_database_list WHERE name = 'vault'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(vault, 1);
    drop(first);
}

#[test]
fn the_gateway_needs_a_file() {
    assert!(matches!(
        Db::open_in_memory().unwrap().require_file("the gateway"),
        Err(StorageError::MemoryDatabase {
            needs: "the gateway"
        })
    ));
}
