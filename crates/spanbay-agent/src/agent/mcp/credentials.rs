//! Keeps MCP credentials out of stored configuration.
//!
//! Single responsibility: move the environment values of stdio servers and the header values of
//! http servers between the stored form (`{{secret:mcp.<server id>.env.<KEY>}}` placeholders) and
//! the connectable form (real values). The values live in the [`SecretStore`]; this module never
//! logs or returns one except inside the resolved config handed to the transport.
//!
//! Borrowing rule: the store behind [`SecretStore`] may be the application database; on an
//! in-memory one, none of these functions may be called while this thread holds its connection.

use std::collections::BTreeMap;

use spanbay_base::error::AppError;
use spanbay_base::secrets::{SecretHint, SecretRef, SecretStore, resolve_placeholders};
use spanbay_model::agent::mcp::McpTransportConfig;
use spanbay_model::variables::{
    VariableScopes, contains_global_ref, extract_global_refs, resolve_global_template,
};

/// Names the secret of one environment/header entry of a server.
type SecretRefFn = fn(&str, &str) -> SecretRef;

/// A map of values plus the function naming the secret of one of its entries.
type Slots<'a> = (&'a mut BTreeMap<String, String>, SecretRefFn);

fn slots(config: &mut McpTransportConfig) -> Slots<'_> {
    match config {
        McpTransportConfig::Stdio { env, .. } => (env, SecretRef::mcp_env),
        McpTransportConfig::Http { headers, .. } | McpTransportConfig::Sse { headers, .. } => {
            (headers, SecretRef::mcp_header)
        }
    }
}

/// Only `mcp.<server_id>.*` secrets: a synced or edited config must not be able to send a
/// provider key, a search key, or another MCP server's credential by naming it in a placeholder.
struct McpSecrets<'a> {
    store: &'a dyn SecretStore,
    prefix: String,
}

impl<'a> McpSecrets<'a> {
    fn new(store: &'a dyn SecretStore, server_id: &str) -> Self {
        Self {
            store,
            prefix: format!("mcp.{server_id}."),
        }
    }
}

impl SecretStore for McpSecrets<'_> {
    fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
        if self.prefix.len() > "mcp..".len() && secret_ref.starts_with(&self.prefix) {
            self.store.get(secret_ref)
        } else {
            Err(AppError::validation(format!(
                "secret `{secret_ref}` cannot be used in this MCP server configuration"
            )))
        }
    }

    fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
        self.store.put(secret_ref, plaintext)
    }

    fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
        self.store.delete(secret_ref)
    }

    fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
        self.store.hint(secret_ref)
    }

    fn active_redaction_needles(&self) -> Vec<String> {
        self.store.active_redaction_needles()
    }

    fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
        self.store.try_active_redaction_needles()
    }

    fn try_redaction_needles_at_least(&self, min_chars: usize) -> Result<Vec<String>, AppError> {
        self.store.try_redaction_needles_at_least(min_chars)
    }
}

/// `config` with every `{{secret:mcp.<server_id>.*}}` placeholder replaced by its stored secret.
/// Calls [`resolve_transport_with_globals`] without global variable expansion.
#[cfg(any(test, feature = "test-support"))]
pub fn resolve_transport(
    store: &dyn SecretStore,
    server_id: &str,
    config: &McpTransportConfig,
) -> Result<McpTransportConfig, AppError> {
    resolve_transport_with_globals(store, server_id, config, None)
}

/// `config` with every `{{secret:mcp.<server_id>.*}}` placeholder resolved from `store` and every
/// explicit `{{global.KEY}}` reference resolved from `global_scopes` (Active Global Profile ->
/// Global Vault). Workspace secrets, non-`mcp.*` vault entries, and other MCP servers' secrets
/// are never accessible here.
///
/// # Errors
/// [`AppError::Validation`] naming the secret reference or unresolved global variable (never a
/// secret value); [`AppError::Database`] when the store cannot be read.
pub fn resolve_transport_with_globals(
    store: &dyn SecretStore,
    server_id: &str,
    config: &McpTransportConfig,
    global_scopes: Option<&VariableScopes>,
) -> Result<McpTransportConfig, AppError> {
    let scoped = McpSecrets::new(store, server_id);
    let store: &dyn SecretStore = &scoped;
    let resolve_str = |raw: &str| -> Result<String, AppError> {
        let after_secrets = resolve_placeholders(store, raw)?;
        if let Some(scopes) = global_scopes
            && contains_global_ref(&after_secrets)
        {
            return resolve_global_template(&after_secrets, scopes).map_err(|error| {
                AppError::validation(format!(
                    "MCP configuration references an unresolved global variable ({error})"
                ))
            });
        }
        Ok(after_secrets)
    };
    let resolve_all = |values: &BTreeMap<String, String>| {
        values
            .iter()
            .map(|(name, value)| Ok((name.clone(), resolve_str(value)?)))
            .collect::<Result<BTreeMap<_, _>, AppError>>()
    };
    Ok(match config {
        McpTransportConfig::Stdio {
            command,
            args,
            env,
            env_allow,
            cwd,
        } => McpTransportConfig::Stdio {
            command: command.clone(),
            args: args
                .iter()
                .map(|arg| resolve_str(arg))
                .collect::<Result<_, _>>()?,
            env: resolve_all(env)?,
            env_allow: env_allow.clone(),
            cwd: cwd.clone(),
        },
        McpTransportConfig::Http { url, headers } => McpTransportConfig::Http {
            url: resolve_str(url)?,
            headers: resolve_all(headers)?,
        },
        McpTransportConfig::Sse { url, headers } => McpTransportConfig::Sse {
            url: resolve_str(url)?,
            headers: resolve_all(headers)?,
        },
    })
}

/// Lists every distinct `KEY` referenced as `{{global.KEY}}` anywhere in `config` (`args`, `env`,
/// `url`, or `headers`), in first-seen order.
#[must_use]
pub fn mcp_transport_global_refs(config: &McpTransportConfig) -> Vec<String> {
    let mut out = Vec::new();
    let mut scan = |text: &str| {
        for key in extract_global_refs(text) {
            if !out.contains(&key) {
                out.push(key);
            }
        }
    };
    match config {
        McpTransportConfig::Stdio { args, env, .. } => {
            for arg in args {
                scan(arg);
            }
            for val in env.values() {
                scan(val);
            }
        }
        McpTransportConfig::Http { url, headers } | McpTransportConfig::Sse { url, headers } => {
            scan(url);
            for val in headers.values() {
                scan(val);
            }
        }
    }
    out
}

/// A short stable fingerprint (16 hex digits of a SHA-256) of a stored configuration, for
/// detecting that it changed since the user last saved it.
#[must_use]
pub fn config_fingerprint(config: &McpTransportConfig) -> String {
    // A `BTreeMap`-backed struct serialises deterministically; serialising cannot fail.
    let json = serde_json::to_vec(config).unwrap_or_default();
    spanbay_base::crypto::sha256_hex(&json)[..16].to_owned()
}

/// Stores every non-empty environment/header value of `config` that is not yet its own placeholder
/// as the secret of `server_id` and replaces it with the placeholder. A value that is already the
/// placeholder of this very entry stays (the UI sends stored configs back unchanged); an emptied
/// value deletes its secret.
///
/// # Errors
/// [`AppError::Validation`] for a name that would corrupt a placeholder; [`AppError::Database`]
/// when the store fails.
pub fn externalize_transport(
    store: &dyn SecretStore,
    server_id: &str,
    config: &mut McpTransportConfig,
) -> Result<(), AppError> {
    let (values, secret_ref) = slots(config);
    if let Some(name) = values
        .keys()
        .find(|name| name.contains("{{") || name.contains("}}"))
    {
        return Err(AppError::validation(format!(
            "`{name}` must not contain braces"
        )));
    }
    for (name, value) in values.iter_mut() {
        let reference = secret_ref(server_id, name);
        let placeholder = reference.placeholder();
        if *value == placeholder {
            continue;
        }
        if contains_global_ref(value) {
            // Keep explicit `{{global.KEY}}` references in the stored transport so they never
            // duplicate global secrets and remain covered by `config_fingerprint` (`NeedsReview`).
            store.delete(reference.as_str())?;
            continue;
        }
        if value.is_empty() {
            store.delete(reference.as_str())?;
            continue;
        }
        store.put(reference.as_str(), value)?;
        *value = placeholder;
    }
    Ok(())
}

/// Deletes the secrets of every environment/header entry of `config` (the server is gone).
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub fn delete_server_secrets(
    store: &dyn SecretStore,
    server_id: &str,
    config: &McpTransportConfig,
) -> Result<(), AppError> {
    prune_server_secrets(store, server_id, config, None)
}

/// Deletes the secrets of the entries `previous` had and `current` no longer has (all of them when
/// `current` is `None` or of the other transport kind).
///
/// # Errors
/// [`AppError::Database`] when the store cannot be written.
pub fn prune_server_secrets(
    store: &dyn SecretStore,
    server_id: &str,
    previous: &McpTransportConfig,
    current: Option<&McpTransportConfig>,
) -> Result<(), AppError> {
    let (names, secret_ref): (Vec<&String>, SecretRefFn) = match previous {
        McpTransportConfig::Stdio { env, .. } => (env.keys().collect(), SecretRef::mcp_env),
        McpTransportConfig::Http { headers, .. } | McpTransportConfig::Sse { headers, .. } => {
            (headers.keys().collect(), SecretRef::mcp_header)
        }
    };
    let kept = |name: &String| match (previous, current) {
        (McpTransportConfig::Stdio { .. }, Some(McpTransportConfig::Stdio { env, .. })) => {
            env.contains_key(name)
        }
        (
            McpTransportConfig::Http { .. } | McpTransportConfig::Sse { .. },
            Some(
                McpTransportConfig::Http { headers, .. } | McpTransportConfig::Sse { headers, .. },
            ),
        ) => headers.contains_key(name),
        _ => false,
    };
    for name in names.into_iter().filter(|name| !kept(name)) {
        store.delete(secret_ref(server_id, name).as_str())?;
    }
    Ok(())
}

/// Returns masked [`SecretHint`]s for stored `env` / `headers` entries of `config` that reference
/// `server_id`'s own secret slots (never returns raw values).
#[must_use]
pub fn transport_secret_hints(
    store: &dyn SecretStore,
    server_id: &str,
    config: &McpTransportConfig,
) -> BTreeMap<String, SecretHint> {
    let (values, secret_ref): (&BTreeMap<String, String>, SecretRefFn) = match config {
        McpTransportConfig::Stdio { env, .. } => (env, SecretRef::mcp_env),
        McpTransportConfig::Http { headers, .. } | McpTransportConfig::Sse { headers, .. } => {
            (headers, SecretRef::mcp_header)
        }
    };
    let mut out = BTreeMap::new();
    for (name, value) in values {
        let reference = secret_ref(server_id, name);
        if *value == reference.placeholder()
            && let Ok(hint) = store.hint(reference.as_str())
            && hint.has_secret
        {
            out.insert(name.clone(), hint);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use spanbay_base::secrets::{SecretHint, mask_secret_hint};

    use super::*;

    #[derive(Default)]
    struct MapStore(Mutex<HashMap<String, String>>);

    impl SecretStore for MapStore {
        fn get(&self, secret_ref: &str) -> Result<Option<String>, AppError> {
            Ok(self.0.lock().unwrap().get(secret_ref).cloned())
        }
        fn put(&self, secret_ref: &str, plaintext: &str) -> Result<SecretHint, AppError> {
            self.0
                .lock()
                .unwrap()
                .insert(secret_ref.to_owned(), plaintext.to_owned());
            self.hint(secret_ref)
        }
        fn delete(&self, secret_ref: &str) -> Result<bool, AppError> {
            Ok(self.0.lock().unwrap().remove(secret_ref).is_some())
        }
        fn hint(&self, secret_ref: &str) -> Result<SecretHint, AppError> {
            let value = self.get(secret_ref)?;
            Ok(SecretHint {
                secret_ref: secret_ref.to_owned(),
                has_secret: value.is_some(),
                hint: value.as_deref().map(mask_secret_hint).unwrap_or_default(),
                updated_at_ms: 0,
            })
        }
        fn active_redaction_needles(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap()
                .values()
                .filter(|v| v.chars().count() >= spanbay_base::secrets::MIN_REDACTION_CHARS)
                .cloned()
                .collect()
        }
        fn try_redaction_needles_at_least(
            &self,
            min_chars: usize,
        ) -> Result<Vec<String>, AppError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .values()
                .filter(|v| v.chars().count() >= min_chars)
                .cloned()
                .collect())
        }
    }

    fn map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn stdio(env: &[(&str, &str)]) -> McpTransportConfig {
        McpTransportConfig::Stdio {
            command: "srv".to_owned(),
            args: vec!["--token={{secret:mcp.s1.env.TOKEN}}".to_owned()],
            env: map(env),
            env_allow: Vec::new(),
            cwd: None,
        }
    }

    fn http(headers: &[(&str, &str)]) -> McpTransportConfig {
        McpTransportConfig::Http {
            url: "https://example.com/mcp".to_owned(),
            headers: map(headers),
        }
    }

    #[test]
    fn externalize_resolve_validate_and_prune_server_secrets() {
        let store = MapStore::default();
        let mut config = stdio(&[("TOKEN", "tok-123456"), ("MODE", "fast"), ("EMPTY", "")]);
        externalize_transport(&store, "s1", &mut config).unwrap();
        assert_eq!(
            config,
            stdio(&[
                ("TOKEN", "{{secret:mcp.s1.env.TOKEN}}"),
                ("MODE", "{{secret:mcp.s1.env.MODE}}"),
                ("EMPTY", ""),
            ])
        );
        // Re-externalizing existing placeholder is a no-op
        externalize_transport(&store, "s1", &mut config).unwrap();
        assert_eq!(
            resolve_transport(&store, "s1", &config).unwrap(),
            McpTransportConfig::Stdio {
                command: "srv".to_owned(),
                args: vec!["--token=tok-123456".to_owned()],
                env: map(&[("TOKEN", "tok-123456"), ("MODE", "fast"), ("EMPTY", "")]),
                env_allow: Vec::new(),
                cwd: None,
            }
        );

        // Non-mcp secrets, cross-server MCP secrets, and missing secrets are rejected; braces in keys are rejected
        store.put("llm.key.k1", "sk-provider-key-123").unwrap();
        assert!(
            resolve_transport(
                &store,
                "s1",
                &http(&[("Authorization", "{{secret:llm.key.k1}}")])
            )
            .is_err()
        );
        // P1-4: server `s2` cannot read `s1`'s stored MCP credentials.
        assert!(
            resolve_transport(
                &store,
                "s2",
                &http(&[("Authorization", "{{secret:mcp.s1.env.TOKEN}}")])
            )
            .is_err()
        );
        assert!(
            resolve_transport(
                &store,
                "",
                &stdio(&[("TOKEN", "{{secret:mcp.s1.env.TOKEN}}")])
            )
            .is_err()
        );
        assert!(
            resolve_transport(
                &store,
                "s1",
                &stdio(&[("TOKEN", "{{secret:mcp.s1.env.MISSING}}")])
            )
            .is_err()
        );
        let before = store.0.lock().unwrap().clone();
        assert!(
            externalize_transport(
                &store,
                "s1",
                &mut http(&[("Good", "value-good-1"), ("Bad}}", "value-bad-1")])
            )
            .is_err()
        );
        assert_eq!(*store.0.lock().unwrap(), before);

        // Emptying value or pruning removed keys deletes secrets
        let mut slim = stdio(&[("TOKEN", "")]);
        externalize_transport(&store, "s1", &mut slim).unwrap();
        prune_server_secrets(&store, "s1", &config, Some(&slim)).unwrap();
        assert_eq!(store.get("mcp.s1.env.TOKEN").unwrap(), None);
        assert_eq!(store.get("mcp.s1.env.MODE").unwrap(), None);
        delete_server_secrets(&store, "s1", &slim).unwrap();

        let mut remote = http(&[("Authorization", "Bearer abc-123456")]);
        externalize_transport(&store, "s2", &mut remote).unwrap();
        assert_eq!(
            resolve_transport(&store, "s2", &remote).unwrap(),
            http(&[("Authorization", "Bearer abc-123456")])
        );
        if let McpTransportConfig::Http { url, .. } = &mut remote {
            *url = "https://example.com/mcp?key={{secret:mcp.s2.header.Authorization}}".to_owned();
        }
        let resolved = resolve_transport(&store, "s2", &remote).unwrap();
        assert!(
            matches!(resolved, McpTransportConfig::Http { url, .. } if url.ends_with("key=Bearer abc-123456"))
        );
        prune_server_secrets(&store, "s2", &remote, Some(&slim)).unwrap();
        assert_eq!(store.get("mcp.s2.header.Authorization").unwrap(), None);
    }

    #[test]
    fn mcp_secrets_propagates_try_active_redaction_needles_errors() {
        struct FailingNeedlesStore;

        impl SecretStore for FailingNeedlesStore {
            fn get(&self, _: &str) -> Result<Option<String>, AppError> {
                Ok(None)
            }
            fn put(&self, _: &str, _: &str) -> Result<SecretHint, AppError> {
                Err(AppError::database("vault corrupted"))
            }
            fn delete(&self, _: &str) -> Result<bool, AppError> {
                Ok(false)
            }
            fn hint(&self, _: &str) -> Result<SecretHint, AppError> {
                Err(AppError::database("vault corrupted"))
            }
            fn active_redaction_needles(&self) -> Vec<String> {
                Vec::new()
            }
            fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
                Err(AppError::database("vault corrupted"))
            }
            fn try_redaction_needles_at_least(&self, _: usize) -> Result<Vec<String>, AppError> {
                Err(AppError::database("vault corrupted"))
            }
        }

        let wrapped = McpSecrets::new(&FailingNeedlesStore, "s1");
        let error = wrapped
            .try_active_redaction_needles()
            .expect_err("inner try_active_redaction_needles error must propagate");
        let error_at_least = wrapped
            .try_redaction_needles_at_least(4)
            .expect_err("inner try_redaction_needles_at_least error must propagate");
        assert!(
            error_at_least.message().contains("vault corrupted"),
            "{error_at_least:?}"
        );
        assert!(error.message().contains("vault corrupted"), "{error:?}");

        let ok_store = MapStore::default();
        ok_store.put("mcp.s1.short", "pin654").unwrap();
        ok_store.put("mcp.s1.token", "secret-val-12345").unwrap();
        let ok_wrapped = McpSecrets::new(&ok_store, "s1");
        assert_eq!(
            ok_wrapped.try_active_redaction_needles().unwrap(),
            vec!["secret-val-12345".to_owned()]
        );
        let mut four_plus = ok_wrapped.try_redaction_needles_at_least(4).unwrap();
        four_plus.sort();
        assert_eq!(
            four_plus,
            vec!["pin654".to_owned(), "secret-val-12345".to_owned()]
        );
    }
}
