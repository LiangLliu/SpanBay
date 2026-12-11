//! Storage tests for the cookie jar.

use spanbay_model::models::COOKIE_MAX_BYTES;
use spanbay_model::{CookieJarEntry, CookieJarEntryId, Request, Workspace, WorkspaceId};

use super::COOKIE_JAR_MAX_ROWS;
use crate::Db;
use crate::{workspace, write};

fn cookie_on(workspace_id: &str, name: &str, value: &str, stamp: usize) -> CookieJarEntry {
    CookieJarEntry::from_response_cookie(
        workspace_id,
        None,
        "https://api.example.com/",
        name,
        value,
        None,
        None,
        None,
        None,
        false,
        false,
        None,
        format!("{stamp:013}"),
    )
    .unwrap()
}

#[test]
fn cookie_jar_round_trips_upserts_and_updates_fields_in_place() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("ws_billing", "Billing APIs").unwrap();
    let request = Request::new(
        "req_cookie_source",
        workspace.id.as_str(),
        "Cookie source",
        "https://api.example.com/login",
    )
    .unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();
    write(&store, |tx| workspace::save_request(tx, &request)).unwrap();

    let explicit = CookieJarEntry::from_response_cookie(
        "ws_billing",
        None,
        "https://api.example.com/account/profile",
        "theme",
        "dark",
        Some(".Example.COM"),
        Some("/"),
        Some("Wed, 21 Oct 2030 07:28:00 GMT"),
        None,
        false,
        false,
        None,
        "1700000000002",
    )
    .unwrap();
    assert_eq!(
        (
            explicit.domain.as_str(),
            explicit.path.as_str(),
            explicit.host_only
        ),
        ("example.com", "/", false)
    );

    let first = CookieJarEntry::from_response_cookie(
        workspace.id.as_str(),
        Some(request.id.as_str()),
        "https://api.example.com/account/profile",
        "session",
        "abc123",
        None,
        None,
        None,
        Some("3600"),
        true,
        true,
        Some("Lax"),
        "1700000000000",
    )
    .unwrap();
    let mut second = first.clone();
    second.value = "def456".into();
    second.max_age = Some("7200".into());
    second.updated_at = "1700000000001".into();

    write(&store, |tx| workspace::save_cookie_jar_entry(tx, &first)).unwrap();
    write(&store, |tx| workspace::save_cookie_jar_entry(tx, &second)).unwrap();
    let entries = workspace::list_cookie_jar(&store, workspace.id.as_str()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0], second);
    assert_eq!(
        entries[0].id.as_str(),
        "cookie:ws_billing:api.example.com:/account:session"
    );
    assert_eq!(entries[0].value, "def456");
    assert_eq!(
        entries[0].source_request_id.as_ref().map(|id| id.as_str()),
        Some("req_cookie_source")
    );

    let id = entries[0].id.clone();
    let ws = workspace.id.as_str();
    let missing = CookieJarEntryId::new("cookie_missing").unwrap();
    let mut expected = second;

    let v = write(&store, |tx| {
        workspace::update_cookie_jar_entry_value(tx, ws, &id, "rotated", "1700000001000")
    })
    .unwrap()
    .unwrap();
    expected.value = "rotated".into();
    expected.updated_at = "1700000001000".into();
    assert_eq!(v, expected);
    assert!(
        write(&store, |tx| workspace::update_cookie_jar_entry_value(
            tx, ws, &missing, "x", "1"
        ))
        .unwrap()
        .is_none()
    );

    let f = write(&store, |tx| {
        workspace::update_cookie_jar_entry_flags(
            tx,
            ws,
            &id,
            false,
            false,
            Some("Strict"),
            "1700000002000",
        )
    })
    .unwrap()
    .unwrap();
    expected.secure = false;
    expected.http_only = false;
    expected.same_site = Some("Strict".into());
    expected.updated_at = "1700000002000".into();
    assert_eq!(f, expected);
    assert!(
        write(&store, |tx| workspace::update_cookie_jar_entry_flags(
            tx, ws, &missing, true, true, None, "1"
        ))
        .unwrap()
        .is_none()
    );

    // Deleting request clears source_request_id
    assert!(
        write(&store, |tx| workspace::delete_request(
            tx,
            &workspace.id,
            &request.id
        ))
        .unwrap()
    );
    let after_req_del = workspace::list_cookie_jar(&store, ws).unwrap();
    assert!(
        after_req_del
            .iter()
            .all(|entry| entry.source_request_id.is_none())
    );
}

#[test]
fn cookie_jar_import_delete_restore_and_workspace_isolation() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let owner = Workspace::new("ws_owner", "Owner").unwrap();
    let other = Workspace::new("ws_other", "Other").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &owner)).unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &other)).unwrap();
    let ws = owner.id.as_str();

    let c1 = cookie_on(ws, "c1", "v1", 10);
    let c2 = cookie_on(ws, "c2", "v2", 20);
    let c3 = cookie_on(ws, "c3", "v3", 30);
    write(&store, |tx| workspace::save_cookie_jar_entry(tx, &c1)).unwrap();

    let mut c1_updated = c1.clone();
    c1_updated.value = "v1_new".into();
    let imported = write(&store, |tx| {
        workspace::import_cookie_jar_entries(tx, &[c2.clone(), c1_updated, c3.clone()])
    })
    .unwrap();
    assert_eq!(imported.len(), 3);

    // Rollback when one entry has an invalid workspace
    let mut invalid = cookie_on(ws, "bad", "v", 40);
    invalid.workspace_id = WorkspaceId::new("ws_missing").unwrap();
    assert!(
        write(&store, |tx| workspace::import_cookie_jar_entries(
            tx,
            &[cookie_on(ws, "ok", "v", 41), invalid]
        ))
        .is_err()
    );
    assert_eq!(workspace::list_cookie_jar(&store, ws).unwrap().len(), 3);

    // Cross-workspace operations are isolated
    let other_ws = other.id.as_str();
    assert!(
        write(&store, |tx| workspace::update_cookie_jar_entry_value(
            tx, other_ws, &c1.id, "x", "1"
        ))
        .unwrap()
        .is_none()
    );
    assert!(
        write(&store, |tx| workspace::update_cookie_jar_entry_flags(
            tx, other_ws, &c1.id, true, true, None, "1"
        ))
        .unwrap()
        .is_none()
    );
    assert!(
        !write(&store, |tx| super::delete_cookie_jar_entry(
            tx, other_ws, &c1.id
        ))
        .unwrap()
    );
    assert!(
        write(&store, |tx| workspace::delete_cookie_jar_entries(
            tx,
            other_ws,
            std::slice::from_ref(&c1.id)
        ))
        .unwrap()
        .is_empty()
    );

    // Delete single, delete many, and restore without overwriting existing
    assert!(write(&store, |tx| super::delete_cookie_jar_entry(tx, ws, &c3.id)).unwrap());
    assert!(!write(&store, |tx| super::delete_cookie_jar_entry(tx, ws, &c3.id)).unwrap());
    let deleted = write(&store, |tx| {
        workspace::delete_cookie_jar_entries(
            tx,
            ws,
            &[
                c2.id.clone(),
                CookieJarEntryId::new("cookie_missing").unwrap(),
                c1.id.clone(),
            ],
        )
    })
    .unwrap();
    assert_eq!(deleted, vec![c2.id.clone(), c1.id.clone()]);

    let mut c2_replacement = c2.clone();
    c2_replacement.value = "v2_kept".into();
    write(&store, |tx| {
        workspace::save_cookie_jar_entry(tx, &c2_replacement)
    })
    .unwrap();
    let restored = write(&store, |tx| {
        workspace::restore_cookie_jar_entries(tx, &[c1.clone(), c2.clone()])
    })
    .unwrap();
    assert_eq!(restored, vec![c1.id]);
    let jar = workspace::list_cookie_jar(&store, ws).unwrap();
    assert_eq!(jar.iter().find(|e| e.id == c2.id).unwrap().value, "v2_kept");
}

#[test]
fn cookie_jar_expiry_pruning_and_batch_caps() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("ws_cap", "Cap").unwrap();
    let other = Workspace::new("ws_other", "Other").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &other)).unwrap();
    let ws = workspace.id.as_str();

    let mut expired_age = cookie_on(ws, "expired_age", "v", 1_700_000_000_000);
    expired_age.max_age = Some("2".into());
    let mut expired_date = cookie_on(ws, "expired_date", "v", 1_700_000_000_000);
    expired_date.expires = Some("Wed, 21 Oct 2015 07:28:00 GMT".into());
    let mut active_age = cookie_on(ws, "active_age", "v", 1_700_000_000_000);
    active_age.max_age = Some("3600".into());
    let mut other_expired = cookie_on(other.id.as_str(), "expired_age", "v", 1_700_000_000_000);
    other_expired.max_age = Some("2".into());
    for entry in [&expired_age, &expired_date, &active_age, &other_expired] {
        write(&store, |tx| workspace::save_cookie_jar_entry(tx, entry)).unwrap();
    }

    let now = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_003_000);
    let pruned = write(&store, |tx| {
        workspace::delete_expired_cookie_jar_entries(tx, ws, now)
    })
    .unwrap();
    assert_eq!(pruned, vec![expired_age.id, expired_date.id]);
    assert_eq!(
        workspace::list_cookie_jar(&store, other.id.as_str())
            .unwrap()
            .len(),
        1
    );
    assert!(
        write(&store, |tx| {
            workspace::delete_expired_cookie_jar_entries(tx, ws, now)
        })
        .unwrap()
        .is_empty()
    );
    assert!(
        write(&store, |tx| super::delete_cookie_jar_entry(
            tx,
            ws,
            &active_age.id
        ))
        .unwrap()
    );

    // Batch cap eviction, oversized drop, foreign drop, and max_age=0 drop
    let first: Vec<_> = (0..COOKIE_JAR_MAX_ROWS)
        .map(|n| cookie_on(ws, &format!("c{n}"), "v", n))
        .collect();
    write(&store, |tx| {
        workspace::save_cookie_jar_entries(tx, ws, &first)
    })
    .unwrap();
    assert_eq!(
        workspace::list_cookie_jar(&store, ws).unwrap().len(),
        COOKIE_JAR_MAX_ROWS
    );
    let mut dead = cookie_on(ws, "c2", "v", 10_004);
    dead.max_age = Some("0".into());
    let next = [
        cookie_on(ws, "new-a", "v", 10_000),
        cookie_on(ws, "new-b", "v", 10_001),
        cookie_on(ws, "huge", &"x".repeat(COOKIE_MAX_BYTES), 10_002),
        cookie_on(other.id.as_str(), "foreign", "v", 10_003),
        dead,
    ];
    write(&store, |tx| {
        workspace::save_cookie_jar_entries(tx, ws, &next)
    })
    .unwrap();
    let names: Vec<_> = workspace::list_cookie_jar(&store, ws)
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(names.contains(&"new-a".to_owned()) && names.contains(&"new-b".to_owned()));
    assert!(!names.contains(&"c0".to_owned()) && !names.contains(&"c2".to_owned()));
    assert!(!names.contains(&"huge".to_owned()));
}

#[test]
fn invalid_expiry_attributes_are_preserved_and_not_deleted_as_expired() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws", "W").unwrap())
    })
    .unwrap();
    for (name, expires, max_age, updated_at) in [
        ("invalid_age", None, Some("abc"), "1700000000000"),
        ("invalid_updated", None, Some("3600"), "not-a-timestamp"),
        ("invalid_expires", Some("2020-01-01"), None, "1700000000000"),
        ("session", None, None, "1700000000000"),
    ] {
        let mut entry = cookie_on("ws", name, "v", 1_700_000_000_000);
        entry.expires = expires.map(str::to_owned);
        entry.max_age = max_age.map(str::to_owned);
        entry.updated_at = updated_at.to_owned();
        write(&store, |tx| workspace::save_cookie_jar_entry(tx, &entry)).unwrap();
    }
    let now = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_003_000);
    assert!(
        write(&store, |tx| {
            workspace::delete_expired_cookie_jar_entries(tx, "ws", now)
        })
        .unwrap()
        .is_empty()
    );
    assert_eq!(workspace::list_cookie_jar(&store, "ws").unwrap().len(), 4);
}

#[test]
fn a_saved_cookie_keeps_its_first_creation_time_and_an_import_replaces_it() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws_created", "Created").unwrap())
    })
    .unwrap();
    let first = cookie_on("ws_created", "sid", "one", 1);
    write(&store, |tx| workspace::save_cookie_jar_entry(tx, &first)).unwrap();
    let mut again = cookie_on("ws_created", "sid", "two", 2);
    again.created_at = "0000000000009".into();
    write(&store, |tx| workspace::save_cookie_jar_entry(tx, &again)).unwrap();
    let saved = workspace::list_cookie_jar(&store, "ws_created").unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].value, "two");
    assert_eq!(saved[0].created_at, first.created_at);

    write(&store, |tx| {
        workspace::import_cookie_jar_entries(tx, std::slice::from_ref(&again))
    })
    .unwrap();
    let imported = workspace::list_cookie_jar(&store, "ws_created").unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].created_at, "0000000000009");
}

#[test]
fn cookie_save_short_circuit_and_expiry_prune_preserve_exact_semantics() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws_prune", "Prune").unwrap())
    })
    .unwrap();

    let mut batch = Vec::with_capacity(COOKIE_JAR_MAX_ROWS + 4);
    for i in 0..COOKIE_JAR_MAX_ROWS {
        batch.push(cookie_on("ws_prune", &format!("k{i:04}"), "v", 1000 + i));
    }
    write(&store, |tx| {
        workspace::save_cookie_jar_entries(tx, "ws_prune", &batch)
    })
    .unwrap();
    assert_eq!(
        workspace::list_cookie_jar(&store, "ws_prune")
            .unwrap()
            .len(),
        COOKIE_JAR_MAX_ROWS
    );

    // Adding 3 fresh cookies plus 1 already-expired cookie keeps exact cap and removes expired.
    let mut expired = cookie_on("ws_prune", "exp_now", "v", 9_999_999);
    expired.max_age = Some("0".into());
    let extra = vec![
        cookie_on("ws_prune", "fresh_1", "v", 9_000_001),
        cookie_on("ws_prune", "fresh_2", "v", 9_000_002),
        cookie_on("ws_prune", "fresh_3", "v", 9_000_003),
        expired,
    ];
    write(&store, |tx| {
        workspace::save_cookie_jar_entries(tx, "ws_prune", &extra)
    })
    .unwrap();
    let remaining = workspace::list_cookie_jar(&store, "ws_prune").unwrap();
    // 3000 + 4 = 3004 -> cap trims 4 oldest (k0000..k0003), then expiry removes exp_now -> 2999.
    assert_eq!(remaining.len(), COOKIE_JAR_MAX_ROWS - 1);
    let names: std::collections::HashSet<&str> =
        remaining.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains("fresh_1") && names.contains("fresh_2") && names.contains("fresh_3"));
    assert!(!names.contains("exp_now"));
    assert!(!names.contains("k0000") && !names.contains("k0003"));
    assert!(names.contains("k0004"));
}
