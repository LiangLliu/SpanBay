//! Optimistic versions (stale writes) and confirmed host changes of providers and keys.

use spanbay_base::error::AppError;
use spanbay_llm_domain::llm::{
    providers::{Provider, SaveProviderOptions},
    records::ProviderKey,
};

use super::{connection, key, single_endpoint_provider};
use crate::llm::store::providers::save_provider_guarded;
use crate::llm::store::{
    get_key, get_provider, reveal_key, save_key, save_key_guarded, save_provider,
    save_provider_with, set_key_management_token,
};
use crate::write;

fn is_stale<T: std::fmt::Debug>(result: Result<T, crate::StorageError>) -> bool {
    matches!(result.map_err(AppError::from), Err(ref e @ AppError::Conflict { .. })
        if e.code() == Some(spanbay_base::error::ErrorCode::StaleWrite))
}

#[test]
fn a_save_of_an_old_version_is_refused_and_writes_nothing() {
    let c = connection();
    let read = write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 10)
    })
    .unwrap();
    let elsewhere = Provider {
        name: "Imported".into(),
        ..read.clone()
    };
    write(&c, |tx| save_provider(tx, &elsewhere, 20)).unwrap();
    let mine = Provider {
        name: "Mine".into(),
        ..read.clone()
    };
    assert!(is_stale(write(&c, |tx| save_provider_guarded(
        tx,
        &mine,
        Some(read.updated_at_ms),
        30
    ))));
    assert_eq!(get_provider(&c, "p1").unwrap().unwrap().name, "Imported");
    // A row deleted elsewhere is not recreated by a page that still holds it.
    assert!(is_stale(write(&c, |tx| save_provider_guarded(
        tx,
        &single_endpoint_provider("gone"),
        Some(10),
        30
    ))));
    assert!(get_provider(&c, "gone").unwrap().is_none());

    let key_read = write(&c, |tx| {
        save_key(tx, &key("k1", "p1"), Some("sk-one-secret"), 10)
    })
    .unwrap();
    write(&c, |tx| save_key(tx, &key_read, None, 20)).unwrap();
    let renamed = ProviderKey {
        name: "renamed".into(),
        ..key_read.clone()
    };
    assert!(is_stale(write(&c, |tx| save_key_guarded(
        tx,
        &renamed,
        Some("sk-other-secret"),
        Some(key_read.updated_at_ms),
        30
    ))));
    let stored = get_key(&c, "k1").unwrap().unwrap();
    assert_eq!(stored.name, "k1");
    assert_eq!(reveal_key(&c, "k1").unwrap(), "sk-one-secret");
}

#[test]
fn a_save_without_a_version_still_succeeds() {
    let c = connection();
    write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 10)
    })
    .unwrap();
    write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 20)
    })
    .unwrap();
    let saved = write(&c, |tx| {
        save_provider_guarded(tx, &single_endpoint_provider("p1"), None, 30)
    })
    .unwrap();
    assert_eq!(saved.updated_at_ms, 30);
    write(&c, |tx| save_key(tx, &key("k1", "p1"), None, 10)).unwrap();
    let saved = write(&c, |tx| {
        save_key_guarded(tx, &key("k1", "p1"), None, None, 30)
    })
    .unwrap();
    assert_eq!(saved.updated_at_ms, 30);
    let current = write(&c, |tx| save_key_guarded(tx, &saved, None, Some(30), 40)).unwrap();
    assert_eq!(current.updated_at_ms, 40);
}

#[test]
fn two_writes_in_one_millisecond_never_share_a_version() {
    let c = connection();
    let first = write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 5)
    })
    .unwrap();
    let second = write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 5)
    })
    .unwrap();
    // A clock that went back still moves the version forward.
    let third = write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 3)
    })
    .unwrap();
    assert_eq!(
        (
            first.updated_at_ms,
            second.updated_at_ms,
            third.updated_at_ms
        ),
        (5, 6, 7)
    );
    assert!(is_stale(write(&c, |tx| save_provider_guarded(
        tx,
        &single_endpoint_provider("p1"),
        Some(6),
        7
    ))));
    let k1 = write(&c, |tx| save_key(tx, &key("k1", "p1"), None, 5)).unwrap();
    let k2 = write(&c, |tx| save_key(tx, &key("k1", "p1"), None, 5)).unwrap();
    assert_eq!((k1.updated_at_ms, k2.updated_at_ms), (5, 6));
}

fn needs_host_confirm<T: std::fmt::Debug>(result: Result<T, crate::StorageError>) -> bool {
    matches!(result.map_err(AppError::from), Err(ref e @ AppError::Conflict { .. })
        if e.code() == Some(spanbay_base::error::ErrorCode::HostChangeNeedsConfirm))
}

#[test]
fn a_new_path_on_the_same_host_needs_no_confirmation() {
    let c = connection();
    write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 10)
    })
    .unwrap();
    let moved = Provider {
        base_url: "https://EXAMPLE.test:443/api".into(),
        ..single_endpoint_provider("p1")
    };
    assert_eq!(
        write(&c, |tx| save_provider(tx, &moved, 20))
            .unwrap()
            .base_url,
        "https://EXAMPLE.test:443/api"
    );
}

#[test]
fn another_host_without_confirmation_is_refused_and_writes_nothing() {
    let c = connection();
    write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 10)
    })
    .unwrap();
    write(&c, |tx| {
        save_key(tx, &key("k1", "p1"), Some("sk-kept-secret"), 10)
    })
    .unwrap();
    let moved = Provider {
        base_url: "https://evil.test".into(),
        ..single_endpoint_provider("p1")
    };
    assert!(needs_host_confirm(write(&c, |tx| save_provider(
        tx, &moved, 20
    ))));
    assert_eq!(
        get_provider(&c, "p1").unwrap().unwrap().base_url,
        "https://example.test"
    );
    assert!(get_key(&c, "k1").unwrap().unwrap().enabled);
}

#[test]
fn a_confirmed_host_change_switches_keys_off_and_forgets_the_old_host() {
    let c = connection();
    write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 10)
    })
    .unwrap();
    let stored = write(&c, |tx| {
        save_key(tx, &key("k1", "p1"), Some("sk-kept-secret"), 10)
    })
    .unwrap();
    write(&c, |tx| {
        save_key(
            tx,
            &ProviderKey {
                api_user_id: Some("42".into()),
                ..stored
            },
            None,
            11,
        )
    })
    .unwrap();
    write(&c, |tx| {
        set_key_management_token(tx, "k1", Some("console-token"), 11)
    })
    .unwrap();
    c.execute(
        "UPDATE llm_keys SET balance_json = '{}' WHERE id = 'k1'",
        [],
    )
    .unwrap();
    c.execute(
        "UPDATE llm_providers SET quota_per_unit = 500000, gateway_family = 'new_api' WHERE id = 'p1'",
        [],
    )
    .unwrap();
    let moved = Provider {
        base_url: "https://other.test".into(),
        ..single_endpoint_provider("p1")
    };
    let options = SaveProviderOptions {
        confirm_host_change: true,
        ..SaveProviderOptions::default()
    };
    let saved = write(&c, |tx| save_provider_with(tx, &moved, options, 20)).unwrap();
    assert_eq!(saved.base_url, "https://other.test");
    assert!(saved.needs_resniff && saved.quota_per_unit.is_none());
    assert_eq!(
        saved.gateway_family,
        spanbay_model::wire::GatewayFamily::UnknownCompatible
    );
    let key = get_key(&c, "k1").unwrap().unwrap();
    assert!(!key.enabled && key.api_user_id.is_none());
    let balance_gone: bool = c
        .query_row("SELECT balance_json IS NULL FROM llm_keys", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(balance_gone);
    assert!(!key.has_management_token);
    assert_eq!(reveal_key(&c, "k1").unwrap(), "sk-kept-secret");
}
