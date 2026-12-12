use spanbay_llm_domain::llm::providers::Provider;
use spanbay_llm_domain::llm::records::ProviderKey;
use spanbay_model::models::{Environment, Workspace};
use spanbay_model::wire::{AuthStyle, Protocol, ProviderEndpoint, Quirks};

use super::*;
use crate::Db;
use crate::llm::store::{
    get_provider, get_resolved_key, provider_header_hints, resolve_provider_for_runtime,
    resolve_provider_headers, save_key, save_provider,
};
use crate::{workspace, write};

#[test]
fn a_secret_profile_variable_cannot_be_named_proxy_password() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let mut profile = GlobalProfile::new("prof_a", "A").unwrap();
    profile.proxy_url = "http://u:proxy-pass-1@proxy.test:8080".to_owned();
    profile.variables = vec![EnvironmentVariable::masked("proxy_password", "other-1").unwrap()];
    assert!(matches!(
        write(&store, |tx| workspace::save_global_profile(tx, &profile)),
        Err(StorageError::Validation(_))
    ));
}

#[test]
fn a_masked_profile_proxy_url_keeps_its_password_past_a_legacy_proxy_password_variable() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let mut profile = GlobalProfile::new("prof_a", "A").unwrap();
    profile.proxy_url = "http://u:proxy-pass-1@proxy.test:8080".to_owned();
    profile.variables = vec![EnvironmentVariable::masked("TOKEN", "tok-1").unwrap()];
    write(&store, |tx| workspace::save_global_profile(tx, &profile)).unwrap();
    // Old data: the secret variable took the proxy password's name, and so its ref.
    store
        .execute_batch(
            "UPDATE global_profile_variables SET key = 'proxy_password' WHERE profile_id = 'prof_a';",
        )
        .unwrap();

    profile.proxy_url = format!("http://u:{}@proxy.test:8080", spanbay_base::proxy_url::MASK);
    write(&store, |tx| workspace::save_global_profile(tx, &profile)).unwrap();
    let loaded = workspace::list_global_profiles(&store).unwrap();
    assert_eq!(loaded[0].proxy_url, "http://u:proxy-pass-1@proxy.test:8080");
}

#[test]
fn global_profiles_vault_env_color_proxy_and_local_override_roundtrip() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let mut vault_plain = EnvironmentVariable::plain("ORG_ID", "acme").unwrap();
    vault_plain.local_value = Some("acme-local".to_owned());
    let vault_secret = EnvironmentVariable::masked("SHARED_KEY", "sk-shared-9999").unwrap();
    write(&store, |tx| {
        workspace::save_app_global_variables(tx, &[vault_plain, vault_secret])
    })
    .unwrap();

    let loaded_vault = workspace::list_app_global_variables(&store).unwrap();
    assert_eq!(loaded_vault.len(), 2);
    assert_eq!(loaded_vault[0].local_value.as_deref(), Some("acme-local"));
    assert_eq!(loaded_vault[0].effective_value(), Some("acme-local"));
    assert_eq!(loaded_vault[1].value.as_deref(), Some("sk-shared-9999"));
    assert!(
        crate::secrets::get(&store, "app_global.SHARED_KEY")
            .unwrap()
            .is_some()
    );

    let mut office = GlobalProfile::new("prof_office", "Office").unwrap();
    office.color = EnvColor::Blue;
    office.is_active = true;
    office.proxy_mode = ProfileProxyMode::Custom;
    office.proxy_url = "http://user:pw123@proxy.corp:8080".to_owned();
    office.no_proxy = Some(vec!["*.corp".to_owned()]);
    office.ca_bundle_path = Some("/etc/corp-ca.pem".to_owned());
    office.variables = vec![
        EnvironmentVariable::plain("ORG_ID", "acme-office").unwrap(),
        EnvironmentVariable::masked("PROXY_TOK", "tok-office-1234").unwrap(),
    ];
    write(&store, |tx| workspace::save_global_profile(tx, &office)).unwrap();

    let active = workspace::active_global_profile(&store).unwrap().unwrap();
    assert_eq!(active.color, EnvColor::Blue);
    assert_eq!(active.proxy_url, "http://user:pw123@proxy.corp:8080");
    assert!(
        crate::secrets::get(
            &store,
            &spanbay_model::credentials::profile_secret("prof_office")
        )
        .unwrap()
        .as_deref()
            == Some("pw123")
    );

    let scopes = workspace::resolve_global_scopes(&store).unwrap();
    assert_eq!(
        scopes.resolve_plain("global.ORG_ID").as_deref(),
        Some("acme-office")
    );
    assert_eq!(
        scopes.resolve_plain("global.SHARED_KEY").as_deref(),
        Some("sk-shared-9999")
    );

    // Workspace environment color + proxy + local_value roundtrip
    write(&store, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws_1", "Main").unwrap())
    })
    .unwrap();
    let mut env = Environment::new("env_1", "ws_1", "Staging").unwrap();
    env.color = EnvColor::Amber;
    env.proxy_url = "http://envu:envpw@proxy.stage:3128".to_owned();
    let mut env_var = EnvironmentVariable::plain("HOST", "stage.api").unwrap();
    env_var.local_value = Some("127.0.0.1:4000".to_owned());
    env.variables = vec![env_var];
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();

    let loaded_env = workspace::get_environment(
        &store,
        &spanbay_model::WorkspaceId::new("ws_1").unwrap(),
        &spanbay_model::EnvironmentId::new("env_1").unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(loaded_env.color, EnvColor::Amber);
    assert_eq!(loaded_env.proxy_url, "http://envu:envpw@proxy.stage:3128");
    assert_eq!(
        loaded_env.variables[0].local_value.as_deref(),
        Some("127.0.0.1:4000")
    );

    // Deleting profile cleans up its secrets
    assert!(
        write(&store, |tx| workspace::delete_global_profile(
            tx,
            "prof_office"
        ))
        .unwrap()
    );
    assert_eq!(
        crate::secrets::get(
            &store,
            &spanbay_model::credentials::profile_secret("prof_office")
        )
        .unwrap(),
        None
    );
    assert_eq!(
        crate::secrets::get(&store, "profile.prof_office.PROXY_TOK").unwrap(),
        None
    );
}

#[test]
fn provider_resolves_global_vars_in_base_url_proxy_headers_and_keys() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        workspace::save_app_global_variables(
            tx,
            &[
                EnvironmentVariable::plain("LLM_HOST", "relay.example.com").unwrap(),
                EnvironmentVariable::plain("CORP_PROXY", "http://127.0.0.1:7890").unwrap(),
                EnvironmentVariable::masked("CF_SECRET", "cf-sec-987654").unwrap(),
                EnvironmentVariable::masked("SHARED_API_KEY", "sk-shared-key-5555").unwrap(),
            ],
        )
    })
    .unwrap();

    let conn = &store;
    let mut quirks = Quirks::default();
    quirks.extra_headers.insert(
        "CF-Access-Secret".to_owned(),
        "{{global.CF_SECRET}}".to_owned(),
    );
    let provider = Provider {
        id: "p_global".to_owned(),
        name: "Corporate Relay".to_owned(),
        base_url: "https://{{global.LLM_HOST}}/v1".to_owned(),
        proxy_url: "{{global.CORP_PROXY}}".to_owned(),
        auth: AuthStyle::Bearer,
        endpoints: vec![ProviderEndpoint {
            protocol: Protocol::OpenaiChat,
            path_prefix: "/v1".to_owned(),
            auth: None,
            enabled: true,
            url_mode: Default::default(),
        }],
        quirks,
        ..Provider::default()
    };
    let saved = write(conn, |tx| save_provider(tx, &provider, 1000)).unwrap();
    // Stored provider keeps templates intact for UI/sync.
    assert_eq!(saved.base_url, "https://{{global.LLM_HOST}}/v1");
    assert_eq!(saved.proxy_url, "{{global.CORP_PROXY}}");
    assert_eq!(
        saved
            .quirks
            .extra_headers
            .get("CF-Access-Secret")
            .map(String::as_str),
        Some("{{global.CF_SECRET}}")
    );
    // Header hint shows template without duplicating secret.
    let hints = provider_header_hints(conn, &saved).unwrap();
    assert_eq!(
        hints.extra.get("CF-Access-Secret").map(String::as_str),
        Some("{{global.CF_SECRET}}")
    );
    // Runtime resolves templates cleanly.
    let runtime_provider = resolve_provider_for_runtime(conn, &saved).unwrap();
    assert_eq!(runtime_provider.base_url, "https://relay.example.com/v1");
    assert_eq!(runtime_provider.proxy_url, "http://127.0.0.1:7890");
    let headers = resolve_provider_headers(conn, &saved).unwrap();
    assert_eq!(
        headers.get("CF-Access-Secret").map(String::as_str),
        Some("cf-sec-987654")
    );

    // ProviderKey referencing `{{global.SHARED_API_KEY}}`
    let key = ProviderKey {
        id: "k_shared".to_owned(),
        provider_id: "p_global".to_owned(),
        name: "Shared Key".to_owned(),
        enabled: true,
        ..ProviderKey::default()
    };
    let saved_key = write(conn, |tx| {
        save_key(tx, &key, Some("{{global.SHARED_API_KEY}}"), 1000)
    })
    .unwrap();
    assert_eq!(
        saved_key.global_secret_ref.as_deref(),
        Some("SHARED_API_KEY")
    );
    assert_eq!(saved_key.secret_hint, "global:SHARED_API_KEY");
    // No private copy in vault for llm.key.k_shared.
    assert_eq!(
        crate::secrets::get(&store, "llm.key.k_shared").unwrap(),
        None
    );
    let resolved_key = get_resolved_key(conn, "k_shared").unwrap().unwrap();
    assert_eq!(resolved_key.secret, "sk-shared-key-5555");
    assert!(get_provider(conn, "p_global").unwrap().is_some());
}
