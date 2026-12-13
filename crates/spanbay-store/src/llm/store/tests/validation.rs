//! Provider input validation: names, base URLs, paths, extra headers and proxies.

use spanbay_base::error::{AppError, ErrorCode};
use spanbay_llm_domain::llm::providers::Provider;

use super::{connection, single_endpoint_provider};
use crate::llm::store::{get_provider, list_providers, save_provider, unique_provider_name};
use crate::write;

#[test]
fn proxy_urls_are_validated_and_stored() {
    let c = connection();
    let mut with_proxy = single_endpoint_provider("p1");
    with_proxy.proxy_url = " http://127.0.0.1:7890 ".into();
    let saved = write(&c, |tx| save_provider(tx, &with_proxy, 1)).unwrap();
    assert_eq!(saved.proxy_url, "http://127.0.0.1:7890");
    with_proxy.proxy_url = "not a proxy".into();
    assert!(matches!(
        write(&c, |tx| save_provider(tx, &with_proxy, 2)).map_err(AppError::from),
        Err(AppError::Validation { .. })
    ));
    assert_eq!(
        get_provider(&c, "p1").unwrap().unwrap().proxy_url,
        "http://127.0.0.1:7890"
    );
}

#[test]
fn provider_names_are_unique_ignoring_case_and_never_another_providers_id() {
    let c = connection();
    write(&c, |tx| {
        save_provider(tx, &single_endpoint_provider("p1"), 1)
    })
    .unwrap();
    let named = |id: &str, name: &str| Provider {
        name: name.into(),
        ..single_endpoint_provider(id)
    };
    write(&c, |tx| save_provider(tx, &named("p2", "Hub"), 1)).unwrap();
    for (name, holder) in [("hub", "p2"), (" HUB ", "p2"), ("P1", "p1")] {
        let error =
            AppError::from(write(&c, |tx| save_provider(tx, &named("p3", name), 1)).unwrap_err());
        assert!(matches!(error, AppError::Conflict { .. }));
        assert_eq!(error.code(), Some(ErrorCode::NameTaken));
        assert!(
            matches!(&error, AppError::Conflict { detail, .. } if detail.subject.as_deref() == Some(holder))
        );
    }
    let slash =
        AppError::from(write(&c, |tx| save_provider(tx, &named("p3", "a/b"), 1)).unwrap_err());
    assert_eq!(slash.code(), Some(ErrorCode::NameHasSlash));
    for name in ["a\"b", "a`b", "a\\b", "a\u{7}b"] {
        assert!(matches!(
            write(&c, |tx| save_provider(tx, &named("p3", name), 1)).map_err(AppError::from),
            Err(AppError::Validation { .. })
        ));
    }
    // Renaming itself to another case is fine; spaces, parentheses and Chinese are allowed.
    write(&c, |tx| save_provider(tx, &named("p2", "HUB"), 1)).unwrap();
    write(&c, |tx| save_provider(tx, &named("p3", "中转 (Jev) 2"), 1)).unwrap();
    assert_eq!(unique_provider_name(&c, "p4", "hub").unwrap(), "hub 2");
    assert_eq!(unique_provider_name(&c, "p4", "Fresh").unwrap(), "Fresh");
}

fn validation_message(result: Result<Provider, crate::StorageError>) -> String {
    match result.map_err(AppError::from) {
        Err(AppError::Validation { message, .. }) => message,
        other => panic!("expected a validation error, got {other:?}"),
    }
}

#[test]
fn a_blank_name_or_base_url_is_rejected() {
    let c = connection();
    let mut blank_name = single_endpoint_provider("p1");
    blank_name.name = "   ".into();
    assert!(validation_message(write(&c, |tx| save_provider(tx, &blank_name, 1))).contains("name"));
    let mut blank_url = single_endpoint_provider("p1");
    blank_url.base_url = "  ".into();
    assert!(
        validation_message(write(&c, |tx| save_provider(tx, &blank_url, 1))).contains("base URL")
    );
    assert!(list_providers(&c).unwrap().is_empty());
}

/// Each field's rule (tested on its own in `spanbay_llm_domain::llm::providers::validate` and
/// `spanbay_base::proxy_url`) is applied on save: a refused provider writes nothing and the error
/// never echoes the credential it carried.
#[test]
fn a_provider_failing_any_field_rule_is_refused_whole_without_echoing_secrets() {
    let c = connection();
    type Break = fn(&mut Provider);
    let cases: [(&str, Break); 6] = [
        ("base URL with user info", |p| {
            p.base_url = "https://user:pw-secret@example.test".into();
        }),
        ("metadata host", |p| {
            p.base_url = "http://169.254.169.254/latest".into();
        }),
        ("absolute models endpoint", |p| {
            p.models_endpoint = Some("https://evil.test/models".into());
        }),
        ("path prefix with a query", |p| {
            p.endpoints[0].path_prefix = "/v1?x=1".into();
        }),
        ("reserved extra header", |p| {
            p.quirks
                .extra_headers
                .insert("Authorization".into(), "pw-secret".into());
        }),
        ("broken proxy", |p| {
            p.proxy_url = "ftp://user:pw-secret@h:1".into();
        }),
    ];
    for (case, break_it) in cases {
        let mut candidate = single_endpoint_provider("p1");
        break_it(&mut candidate);
        let message = validation_message(write(&c, |tx| save_provider(tx, &candidate, 1)));
        assert!(!message.contains("pw-secret"), "{case}: {message}");
    }
    assert!(list_providers(&c).unwrap().is_empty());

    // Saved values are trimmed; a models endpoint may carry a query, a path prefix may not.
    let mut good = single_endpoint_provider("p1");
    good.base_url = " http://127.0.0.1:8080/api ".into();
    good.models_endpoint = Some("/models?limit=5".into());
    good.quirks
        .extra_headers
        .insert("X-Beta".into(), "1".into());
    let saved = write(&c, |tx| save_provider(tx, &good, 1)).unwrap();
    assert_eq!(saved.base_url, "http://127.0.0.1:8080/api");
}
