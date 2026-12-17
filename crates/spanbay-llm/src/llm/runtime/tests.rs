use spanbay_base::secrets::SecretStore;
use spanbay_store::{secrets::SqliteSecretStore, write};

use super::*;

fn runtime(settings: Settings) -> LlmRuntime {
    LlmRuntime::new(
        Db::open_in_memory().unwrap(),
        Arc::new(settings),
        Arc::new(SqliteSecretStore::in_memory().unwrap()),
    )
    .unwrap()
}

#[test]
fn a_bad_proxy_error_never_echoes_the_password() {
    let runtime = runtime(Settings::default());
    for provider_proxy in ["ftp://user:hunter2@proxy.test:1", "user:hunter2@proxy.test"] {
        let error = runtime
            .http_for("https://example.test", provider_proxy)
            .unwrap_err();
        assert!(matches!(error, AppError::Validation { .. }), "{error:?}");
        assert!(!error.message().contains("hunter2"), "{}", error.message());
    }
    let mut settings = Settings::default();
    settings.network.proxy_url = "ftp://user:hunter2@proxy.test:1".into();
    let error = self::runtime(settings)
        .http_for("https://example.test", "")
        .unwrap_err();
    assert!(!error.message().contains("hunter2"), "{}", error.message());
}

#[test]
fn debug_output_hides_the_stored_secrets() {
    let secrets = Arc::new(SqliteSecretStore::in_memory().unwrap());
    secrets.put("llm.key.k1", "pdk_super_secret").unwrap();
    let runtime = LlmRuntime::new(
        Db::open_in_memory().unwrap(),
        Arc::new(Settings::default()),
        secrets,
    )
    .unwrap();
    let text = format!("{runtime:?}");
    assert!(!text.contains("pdk_super_secret"), "{text}");
}

#[test]
fn the_snapshot_carries_each_keys_stored_secret_into_its_targets() {
    use crate::llm::wire::{AuthStyle, Protocol, ProviderEndpoint, Quirks};
    use crate::llm::{providers::Provider, records::ProviderKey};

    let c = spanbay_store::test_support::memory_connection();
    write(&c, |tx| {
        store::save_provider(
            tx,
            &Provider {
                id: "p1".into(),
                name: "P1".into(),
                preset_id: None,
                category: "custom".into(),
                base_url: "https://example.test".into(),
                auth: AuthStyle::Bearer,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".into(),
                    auth: None,
                    url_mode: Default::default(),
                    enabled: true,
                }],
                models_endpoint: None,
                quirks: Quirks::default(),
                proxy_url: String::new(),
                enabled: true,
                position: 0,
                notes: String::new(),
                created_at_ms: 0,
                updated_at_ms: 0,
                ..Default::default()
            },
            1,
        )
    })
    .unwrap();
    for (id, secret) in [("k1", "sk-first-111111"), ("k2", "sk-second-222222")] {
        let key = ProviderKey {
            id: id.into(),
            provider_id: "p1".into(),
            name: id.into(),
            secret_hint: String::new(),
            enabled: true,
            position: i64::from(id == "k2"),
            created_at_ms: 0,
            updated_at_ms: 0,
            ..Default::default()
        };
        write(&c, |tx| store::save_key(tx, &key, Some(secret), 1)).unwrap();
    }
    let snapshot = build_snapshot(&c).unwrap();
    let targets = snapshot.direct_targets("p1", None, "m").unwrap();
    let pairs: Vec<(&str, &str)> = targets
        .iter()
        .map(|t| (t.key_id.as_str(), t.secret.as_str()))
        .collect();
    assert_eq!(
        pairs,
        [("k1", "sk-first-111111"), ("k2", "sk-second-222222")]
    );
}

#[test]
fn circuit_config_follows_every_failover_setting() {
    let mut gateway = AiGatewaySettings::default();
    assert_eq!(circuit_config(&gateway), CircuitConfig::default());
    gateway.circuit_failure_threshold = 5;
    gateway.circuit_window_s = 12;
    gateway.circuit_open_s = 7;
    gateway.circuit_open_max_s = 90;
    assert_eq!(
        circuit_config(&gateway),
        CircuitConfig {
            failure_threshold: 5,
            window: Duration::from_secs(12),
            open_for: Duration::from_secs(7),
            open_max: Duration::from_secs(90),
        }
    );
}

fn provider_with_header(c: &DbConnection) {
    use crate::llm::providers::Provider;
    use crate::llm::wire::{AuthStyle, Protocol, ProviderEndpoint, Quirks};
    let mut quirks = Quirks::default();
    quirks
        .extra_headers
        .insert("x-org".into(), "org-secret-7".into());
    write(c, |tx| {
        store::save_provider(
            tx,
            &Provider {
                id: "p1".into(),
                name: "P1".into(),
                category: "custom".into(),
                base_url: "https://example.test".into(),
                auth: AuthStyle::Bearer,
                endpoints: vec![ProviderEndpoint {
                    protocol: Protocol::OpenaiChat,
                    path_prefix: "/v1".into(),
                    auth: None,
                    url_mode: Default::default(),
                    enabled: true,
                }],
                quirks,
                enabled: true,
                ..Default::default()
            },
            1,
        )
    })
    .unwrap();
}

#[test]
fn the_snapshot_resolves_provider_header_secrets_into_targets() {
    use crate::llm::records::ProviderKey;
    let c = spanbay_store::test_support::memory_connection();
    provider_with_header(&c);
    let key = ProviderKey {
        id: "k1".into(),
        provider_id: "p1".into(),
        name: "k1".into(),
        enabled: true,
        ..Default::default()
    };
    write(&c, |tx| store::save_key(tx, &key, Some("sk-111111111"), 1)).unwrap();
    let snapshot = build_snapshot(&c).unwrap();
    let target = snapshot.target_for("p1", None, "m", None).unwrap();
    assert_eq!(target.quirks.extra_headers["x-org"], "org-secret-7");
    // The stored provider keeps only the placeholder.
    assert!(
        snapshot.providers["p1"].quirks.extra_headers["x-org"].starts_with("{{secret:"),
        "{:?}",
        snapshot.providers["p1"].quirks.extra_headers
    );
    let debug = format!("{snapshot:?}");
    assert!(!debug.contains("org-secret-7"), "{debug}");
}

#[test]
fn a_missing_header_secret_breaks_only_that_provider_and_names_the_header() {
    use crate::llm::records::ProviderKey;
    let c = spanbay_store::test_support::memory_connection();
    provider_with_header(&c);
    write(&c, |tx| {
        spanbay_store::secrets::delete(tx, "llm.p1.header.x-org")
    })
    .unwrap();
    let key = ProviderKey {
        id: "k1".into(),
        provider_id: "p1".into(),
        name: "k1".into(),
        enabled: true,
        ..Default::default()
    };
    write(&c, |tx| store::save_key(tx, &key, Some("sk-111111111"), 1)).unwrap();
    let snapshot = build_snapshot(&c).unwrap();
    let error = snapshot.target_for("p1", None, "m", None).unwrap_err();
    assert!(error.message().contains("x-org"), "{}", error.message());
    assert!(!error.message().contains("org-secret-7"));
}

#[test]
fn the_log_writer_is_one_per_runtime_and_does_not_keep_the_runtime_alive() {
    let runtime = Arc::new(runtime(Settings::default()));
    let first = runtime.log().unwrap();
    let again = runtime.log_with(1).unwrap();
    assert!(
        Arc::ptr_eq(&first, &again),
        "one writer, whatever the capacity asked"
    );
    let weak = Arc::downgrade(&runtime);
    drop((first, again));
    drop(runtime);
    assert!(
        weak.upgrade().is_none(),
        "the writer thread holds the runtime only weakly"
    );
}

/// An unavailable database makes every miss an error, so only a hit can answer. The blocking
/// pool has one thread here and it is parked on a channel until the end, so a read that
/// reached the pool cannot finish (it queues behind the parked job) and one that never did
/// answers on the calling task.
#[test]
fn a_cache_hit_answers_without_the_blocking_pool_and_a_miss_does_not() {
    use futures_util::FutureExt;
    use std::sync::mpsc;

    let pool = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .expect("tokio runtime");
    pool.block_on(async {
        let runtime = Arc::new(self::runtime(Settings::default()));
        let connection = spanbay_store::test_support::memory_connection();
        let snapshot = Arc::new(build_snapshot(&connection).unwrap());
        let version = runtime.version();
        *runtime.cache.lock().unwrap() = Some(Cached {
            version,
            snapshot: Arc::clone(&snapshot),
        });
        let entries = Arc::new(Vec::new());
        *runtime.clients.lock().unwrap() = Some(CachedClients {
            version,
            entries: Arc::clone(&entries),
        });
        // The pool's only thread is busy until `release` is sent: nothing else that reached
        // the pool can run, so `now_or_never` answers exactly the futures that stayed on this
        // task, whatever the machine's load.
        let (release, parked) = mpsc::channel::<()>();
        let blocker = tokio::task::spawn_blocking(move || {
            let _ = parked.recv();
        });
        let hit = runtime.snapshot().now_or_never().unwrap().unwrap();
        assert!(Arc::ptr_eq(&hit, &snapshot));
        let hit = runtime.client_hashes().now_or_never().unwrap().unwrap();
        assert!(Arc::ptr_eq(&hit, &entries));
        runtime.touch();
        assert!(
            runtime.snapshot().now_or_never().is_none(),
            "a stale snapshot is rebuilt"
        );
        assert!(
            runtime.client_hashes().now_or_never().is_none(),
            "stale hashes are re-read"
        );
        release.send(()).unwrap();
        blocker.await.unwrap();
        assert!(runtime.snapshot().await.is_err());
    });
}
