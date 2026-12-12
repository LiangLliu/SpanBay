//! The secret CRUD edges and the pruning of orphaned transport secrets.

use spanbay_model::models::{
    Environment, EnvironmentVariable, GlobalProfile, TlsCertificate, TlsCertificateId,
    TlsCertificateKind,
};
use spanbay_model::{Request, Workspace};

use super::*;
use crate::Db;
use crate::{workspace, write};

#[test]
fn the_hint_of_a_missing_secret_is_empty() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let hint = super::hint(&store, "request.none.proxy_password").unwrap();
    assert!(!hint.has_secret);
    assert_eq!(hint.updated_at_ms, 0);
    assert!(hint.hint.is_empty());
}

#[test]
fn redaction_values_are_selected_by_characters_not_bytes() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    // Three characters, nine bytes.
    write(&store, |tx| super::put(tx, "llm.p1.header.x", "密码锁", 1)).unwrap();
    assert!(super::values_at_least(&store, 4).unwrap().is_empty());
    assert_eq!(super::values_at_least(&store, 3).unwrap(), ["密码锁"]);
}

#[test]
fn pruning_drops_only_transport_secrets_whose_owner_is_gone() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("ws", "Workspace").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();
    write(&store, |tx| {
        workspace::save_request(
            tx,
            &Request::new("r1", "ws", "R1", "https://a.test").unwrap(),
        )
    })
    .unwrap();
    write(&store, |tx| {
        workspace::save_tls_certificate(
            tx,
            &TlsCertificate {
                id: TlsCertificateId::new("cert").unwrap(),
                workspace_id: workspace.id.clone(),
                kind: TlsCertificateKind::Client,
                host_pattern: "a.test".into(),
                cert_path: "/tmp/client.pem".into(),
                key_path: None,
                passphrase_ref: None,
                enabled: true,
            },
        )
    })
    .unwrap();
    let refs = [
        "request.r1.proxy_password",
        "request.gone.proxy_password",
        "tls.ws.cert.passphrase",
        "tls.ws.gone.passphrase",
        "llm.p1.header.x",
        "oauth.ws.0123456789abcdef.refresh",
        "oauth.gone.0123456789abcdef.refresh",
        // Workspace `ws` does not own the tokens of a workspace `wsx` that is gone.
        "oauth.wsx.0123456789abcdef.access",
    ];
    for secret_ref in refs {
        write(&store, |tx| super::put(tx, secret_ref, "value", 1)).unwrap();
    }

    assert_eq!(write(&store, super::prune_orphan_transport).unwrap(), 4);
    let kept: Vec<_> = refs
        .into_iter()
        .filter(|secret_ref| super::get(&store, secret_ref).unwrap().is_some())
        .collect();
    assert_eq!(
        kept,
        [
            "request.r1.proxy_password",
            "tls.ws.cert.passphrase",
            "llm.p1.header.x",
            "oauth.ws.0123456789abcdef.refresh"
        ]
    );
}

#[test]
fn pruning_keeps_secret_variables_whose_key_ends_in_proxy_password() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("ws", "Workspace").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();
    let mut environment = Environment::new("env_a", "ws", "A").unwrap();
    environment.variables =
        vec![EnvironmentVariable::masked("db.proxy_password", "db-pass-1").unwrap()];
    write(&store, |tx| workspace::save_environment(tx, &environment)).unwrap();
    let mut profile = GlobalProfile::new("prof_a", "A").unwrap();
    profile.variables =
        vec![EnvironmentVariable::masked("x.proxy_password", "prof-pass-1").unwrap()];
    write(&store, |tx| workspace::save_global_profile(tx, &profile)).unwrap();
    write(&store, |tx| {
        super::put(tx, "env.gone.proxy_password", "orphan", 1)
    })
    .unwrap();
    // `_` is a literal, not a wildcard: this ref belongs to no pattern and stays.
    write(&store, |tx| {
        super::put(tx, "env.x.proxy-password", "other", 1)
    })
    .unwrap();

    assert_eq!(write(&store, super::prune_orphan_transport).unwrap(), 1);
    assert_eq!(
        super::get(&store, "env.env_a.db.proxy_password")
            .unwrap()
            .as_deref(),
        Some("db-pass-1")
    );
    assert_eq!(
        super::get(&store, "profile.prof_a.x.proxy_password")
            .unwrap()
            .as_deref(),
        Some("prof-pass-1")
    );
    assert!(
        super::get(&store, "env.gone.proxy_password")
            .unwrap()
            .is_none()
    );
    assert!(
        super::get(&store, "env.x.proxy-password")
            .unwrap()
            .is_some()
    );
}

#[test]
fn deleting_a_workspace_deletes_its_oauth_tokens_only() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    for id in ["ws_1", "wsx1", "ws_1.dev"] {
        write(&store, |tx| {
            workspace::save_workspace(tx, &Workspace::new(id, id).unwrap())
        })
        .unwrap();
    }
    let refs = [
        "oauth.ws_1.0123456789abcdef.access",
        "oauth.ws_1.0123456789abcdef.refresh",
        // `_` would match any character under LIKE.
        "oauth.wsx1.0123456789abcdef.refresh",
        // `oauth.ws_1.` also prefixes the tokens of a workspace whose id continues with a dot.
        "oauth.ws_1.dev.0123456789abcdef.access",
    ];
    for secret_ref in refs {
        write(&store, |tx| super::put(tx, secret_ref, "value", 1)).unwrap();
    }
    assert!(
        write(&store, |tx| workspace::delete_workspace(
            tx,
            &spanbay_model::WorkspaceId::new("ws_1").unwrap()
        ))
        .unwrap()
    );
    let kept: Vec<_> = refs
        .into_iter()
        .filter(|secret_ref| super::get(&store, secret_ref).unwrap().is_some())
        .collect();
    assert_eq!(
        kept,
        [
            "oauth.wsx1.0123456789abcdef.refresh",
            "oauth.ws_1.dev.0123456789abcdef.access"
        ]
    );
}

// SqliteSecretStore

/// A database file in a private temp directory, removed by the caller.
fn temp_db(name: &str) -> (std::path::PathBuf, Db) {
    let dir = std::env::temp_dir().join(format!(
        "spanbay-secrets-{name}-{}-{}",
        std::process::id(),
        spanbay_base::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Db::open(dir.join("spanbay.sqlite3")).unwrap();
    (dir, db)
}

#[test]
fn an_on_disk_store_serves_secrets_while_the_app_connection_is_held() {
    let (dir, db) = temp_db("held");
    let secrets = SqliteSecretStore::new(db.clone());
    let held = db.conn().unwrap();
    secrets.put("env.e.token", "value-long-enough").unwrap();
    assert_eq!(
        secrets.get("env.e.token").unwrap().as_deref(),
        Some("value-long-enough")
    );
    // The application connection sees what the pooled one wrote.
    assert_eq!(
        super::get(&held, "env.e.token").unwrap().as_deref(),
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
    let (dir, db) = temp_db("cache");
    let secrets = SqliteSecretStore::new(db.clone());

    assert!(secrets.active_redaction_needles().is_empty());
    secrets.put("k1", "secret-val-alpha").unwrap();
    assert_eq!(
        secrets.active_redaction_needles(),
        vec!["secret-val-alpha".to_owned()]
    );

    // A direct write on the application connection invalidates the cache immediately.
    db.write(|tx| super::put(tx, "k2", "secret-val-beta", 10))
        .unwrap();
    let mut needles = secrets.active_redaction_needles();
    needles.sort();
    assert_eq!(
        needles,
        vec!["secret-val-alpha".to_owned(), "secret-val-beta".to_owned()]
    );

    // Direct SQL delete via save_app_global_variables invalidates the cache too.
    let var = spanbay_model::models::EnvironmentVariable::masked("g1", "secret-val-gamma").unwrap();
    db.write(|tx| workspace::save_app_global_variables(tx, &[var]))
        .unwrap();
    assert!(
        secrets
            .active_redaction_needles()
            .contains(&"secret-val-gamma".to_owned())
    );
    db.write(|tx| workspace::save_app_global_variables(tx, &[]))
        .unwrap();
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
    let shared_secrets = SqliteSecretStore::new(db.clone());
    assert_eq!(
        shared_secrets.active_redaction_needles(),
        vec!["secret-val-beta"]
    );
    let writer = db.clone().conn().unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    write(&writer, |tx| super::put(tx, "k3", "secret-val-delta", 11)).unwrap();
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
fn a_failed_refresh_never_returns_a_stale_cached_snapshot() {
    // Pooled on-disk store: populate cache, then break the vault so the next refresh fails.
    let (dir, db) = temp_db("failclosed");
    let secrets = SqliteSecretStore::new(db.clone());
    secrets.put("k1", "old-secret-value").unwrap();
    assert_eq!(
        secrets.try_active_redaction_needles().unwrap(),
        vec!["old-secret-value".to_owned()]
    );
    // Another writer commits a schema break in the vault, bumping `vault.data_version`.
    db.conn()
        .unwrap()
        .execute_batch("DROP TABLE vault.secrets")
        .unwrap();
    assert!(
        secrets.try_active_redaction_needles().is_err(),
        "pooled store must fail closed rather than returning the stale snapshot"
    );
    let _ = std::fs::remove_dir_all(dir);

    // In-memory store: populate cache, rotate, then break the table.
    let mem = Db::open_in_memory().unwrap();
    let mem_secrets = SqliteSecretStore::new(mem.clone());
    mem_secrets.put("k1", "old-mem-secret").unwrap();
    assert_eq!(
        mem_secrets.try_active_redaction_needles().unwrap(),
        vec!["old-mem-secret".to_owned()]
    );
    mem_secrets.put("k2", "new-mem-secret").unwrap();
    mem.conn()
        .unwrap()
        .execute_batch("DROP TABLE secrets")
        .unwrap();
    assert!(
        mem_secrets.try_active_redaction_needles().is_err(),
        "in-memory store must fail closed rather than returning the stale snapshot"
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
