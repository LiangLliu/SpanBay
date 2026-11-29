//! App-global profiles and app-global shared variable/secret vault persistence.

use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::OnceLock;

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::proxy_url;
use spanbay_base::time::now_ms;
use spanbay_model::models::{EnvColor, EnvironmentVariable, GlobalProfile, ProfileProxyMode};
use spanbay_model::variables::{VariableScopes, global_scopes};

use crate::sqlite::i64_from_usize;
use crate::storage::{StorageError, WorkspaceStore, secrets};

/// SQL expression resolving a stored variable value: secret values live in `vault.secrets`
/// while the main column holds `''` when a secret value was written.
const VAR_VALUE: &str =
    "CASE WHEN v.is_secret = 1 AND v.value = '' THEN COALESCE(s.value_text, '') ELSE v.value END";

const SELECT_PROFILE: &str = "SELECT id, name, color, is_active, proxy_mode, proxy_url, \
    no_proxy_json, ca_bundle_path, verify_tls, position FROM global_profiles";

const INSERT_PROFILE_VARIABLE: &str = "
    INSERT INTO global_profile_variables (
        profile_id, position, key, value, local_value, is_secret, enabled, note, variable_id
    )
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
";

const INSERT_APP_GLOBAL_VARIABLE: &str = "
    INSERT INTO app_global_variables (
        position, key, value, local_value, is_secret, enabled, note, variable_id
    )
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
";

/// Secret-store ref for an app-global vault secret variable.
#[must_use]
pub fn app_global_secret_ref(key: &str) -> String {
    format!("app_global.{key}")
}

/// Secret-store ref for a global profile's secret variable.
#[must_use]
pub fn profile_variable_secret_ref(profile_id: &str, key: &str) -> String {
    format!("profile.{profile_id}.{key}")
}

fn revision_hash(head: impl Hash, variables: &[EnvironmentVariable]) -> String {
    static KEY: OnceLock<RandomState> = OnceLock::new();
    let mut hasher = KEY.get_or_init(RandomState::new).build_hasher();
    head.hash(&mut hasher);
    variables.len().hash(&mut hasher);
    for variable in variables {
        (
            &variable.id,
            &variable.key,
            &variable.value,
            &variable.local_value,
            variable.is_secret,
            variable.enabled,
            &variable.note,
        )
            .hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Opaque per-process revision of a saved [`GlobalProfile`].
#[must_use]
pub fn global_profile_revision(profile: &GlobalProfile) -> String {
    revision_hash(
        (
            &profile.name,
            profile.color,
            profile.is_active,
            profile.proxy_mode,
            &profile.proxy_url,
            &profile.no_proxy,
            &profile.ca_bundle_path,
            profile.verify_tls,
            profile.position,
        ),
        &profile.variables,
    )
}

/// Opaque per-process revision of the app-global shared variables list.
#[must_use]
pub fn app_globals_revision(variables: &[EnvironmentVariable]) -> String {
    revision_hash((), variables)
}

fn column_value<'a>(
    connection: &Connection,
    secret_ref: &str,
    variable: &'a EnvironmentVariable,
    now: i64,
) -> Result<Option<&'a str>, StorageError> {
    match variable.value.as_deref() {
        Some(value) if variable.is_secret && !value.is_empty() => {
            secrets::put(connection, secret_ref, value, now)?;
            Ok(Some(""))
        }
        other => Ok(other),
    }
}

struct StoredProfile {
    id: String,
    name: String,
    color: String,
    is_active: bool,
    proxy_mode: String,
    proxy_url: String,
    no_proxy_json: Option<String>,
    ca_bundle_path: Option<String>,
    verify_tls: Option<bool>,
    position: i64,
}

fn profile_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredProfile> {
    Ok(StoredProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
        is_active: row.get(3)?,
        proxy_mode: row.get(4)?,
        proxy_url: row.get(5)?,
        no_proxy_json: row.get(6)?,
        ca_bundle_path: row.get(7)?,
        verify_tls: row.get::<_, Option<i64>>(8)?.map(|v| v != 0),
        position: row.get(9)?,
    })
}

struct StoredVar {
    key: String,
    value: Option<String>,
    local_value: Option<String>,
    is_secret: bool,
    enabled: bool,
    note: String,
    id: String,
}

fn var_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredVar> {
    Ok(StoredVar {
        key: row.get(0)?,
        value: row.get(1)?,
        local_value: row.get(2)?,
        is_secret: row.get(3)?,
        enabled: row.get(4)?,
        note: row.get(5)?,
        id: row.get(6)?,
    })
}

impl StoredVar {
    fn into_domain(self, owner: &str) -> Result<EnvironmentVariable, StorageError> {
        let value = self
            .value
            .ok_or_else(|| StorageError::InvalidStoredVariable {
                environment_id: owner.to_owned(),
                key: self.key.clone(),
                reason: if self.is_secret {
                    "secret variable is missing value"
                } else {
                    "plain variable is missing value"
                },
            })?;
        let mut variable = if self.is_secret {
            EnvironmentVariable::masked(&self.key, value)?
        } else {
            EnvironmentVariable::plain(&self.key, value)?
        };
        variable.local_value = if self.is_secret {
            None
        } else {
            self.local_value
        };
        variable.enabled = self.enabled;
        variable.note = self.note;
        variable.id = self.id;
        Ok(variable)
    }
}

fn load_profile_variables_on(
    connection: &Connection,
    profile_id: &str,
) -> Result<Vec<EnvironmentVariable>, StorageError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT v.key, {VAR_VALUE}, v.local_value, v.is_secret, v.enabled, v.note, v.variable_id \
         FROM global_profile_variables v \
         LEFT JOIN secrets s \
           ON s.secret_ref = 'profile.' || v.profile_id || '.' || v.key \
         WHERE v.profile_id = ?1 \
         ORDER BY v.position ASC, v.key ASC"
    ))?;
    let rows = statement.query_map(params![profile_id], var_row)?;
    let mut variables = Vec::new();
    for row in rows {
        variables.push(row?.into_domain(profile_id)?);
    }
    Ok(variables)
}

fn profile_from_row(
    connection: &Connection,
    row: StoredProfile,
) -> Result<GlobalProfile, StorageError> {
    let mut profile = GlobalProfile::new(&row.id, &row.name)?;
    profile.color = EnvColor::from_stored(&row.color);
    profile.is_active = row.is_active;
    profile.proxy_mode = ProfileProxyMode::from_stored(&row.proxy_mode);
    profile.proxy_url = row.proxy_url;
    if !profile.proxy_url.is_empty()
        && let Some(password) = secrets::get(connection, &proxy_url::profile_secret(&row.id))?
    {
        profile.proxy_url = proxy_url::restore(&profile.proxy_url, &password);
    }
    profile.no_proxy = row
        .no_proxy_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?;
    profile.ca_bundle_path = row.ca_bundle_path;
    profile.verify_tls = row.verify_tls;
    profile.position = row.position;
    profile.variables = load_profile_variables_on(connection, &row.id)?;
    Ok(profile)
}

/// Lists all app-global shared variables (Global Vault) on `connection`, ordered by position.
pub fn list_app_global_variables_on(
    connection: &Connection,
) -> Result<Vec<EnvironmentVariable>, StorageError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT v.key, {VAR_VALUE}, v.local_value, v.is_secret, v.enabled, v.note, v.variable_id \
         FROM app_global_variables v \
         LEFT JOIN secrets s \
           ON s.secret_ref = 'app_global.' || v.key \
         ORDER BY v.position ASC, v.key ASC"
    ))?;
    let rows = statement.query_map([], var_row)?;
    let mut variables = Vec::new();
    for row in rows {
        variables.push(row?.into_domain("app_global")?);
    }
    Ok(variables)
}

/// Replaces all app-global shared variables on `connection`.
pub fn save_app_global_variables_on(
    connection: &Connection,
    variables: &[EnvironmentVariable],
) -> Result<(), StorageError> {
    connection.execute(
        "DELETE FROM secrets WHERE secret_ref IN (
             SELECT 'app_global.' || key FROM app_global_variables WHERE is_secret = 1
         )",
        [],
    )?;
    connection.execute("DELETE FROM app_global_variables", [])?;
    let now = now_ms();
    let mut insert = connection.prepare(INSERT_APP_GLOBAL_VARIABLE)?;
    for (position, variable) in variables.iter().enumerate() {
        let stored_value = column_value(
            connection,
            &app_global_secret_ref(&variable.key),
            variable,
            now,
        )?;
        let local_value = if variable.is_secret {
            None
        } else {
            variable.local_value.as_deref()
        };
        insert.execute(params![
            i64_from_usize(position),
            variable.key,
            stored_value,
            local_value,
            variable.is_secret,
            variable.enabled,
            variable.note,
            variable.id,
        ])?;
    }
    Ok(())
}

/// Lists all global profiles in display order (`position`, `name`, `id`) on `connection`.
pub fn list_global_profiles_on(
    connection: &Connection,
) -> Result<Vec<GlobalProfile>, StorageError> {
    let rows = {
        let mut statement = connection.prepare_cached(&format!(
            "{SELECT_PROFILE} ORDER BY position ASC, name ASC, id ASC"
        ))?;
        statement
            .query_map([], profile_row)?
            .collect::<Result<Vec<_>, _>>()?
    };
    rows.into_iter()
        .map(|row| profile_from_row(connection, row))
        .collect()
}

/// Loads one global profile by `id` on `connection`.
pub fn get_global_profile_on(
    connection: &Connection,
    id: &str,
) -> Result<Option<GlobalProfile>, StorageError> {
    let row = connection
        .prepare_cached(&format!("{SELECT_PROFILE} WHERE id = ?1"))?
        .query_row(params![id], profile_row)
        .optional()?;
    row.map(|row| profile_from_row(connection, row)).transpose()
}

/// Returns the currently active global profile, if any, on `connection`.
pub fn active_global_profile_on(
    connection: &Connection,
) -> Result<Option<GlobalProfile>, StorageError> {
    let row = connection
        .prepare_cached(&format!(
            "{SELECT_PROFILE} WHERE is_active = 1 ORDER BY position ASC, id ASC LIMIT 1"
        ))?
        .query_row([], profile_row)
        .optional()?;
    row.map(|row| profile_from_row(connection, row)).transpose()
}

/// Builds the app-global [`VariableScopes`] (active profile variables overriding Global Vault)
/// on `connection`. Shared by API execution, LLM runtime, and MCP credential resolution.
pub fn resolve_global_scopes_on(connection: &Connection) -> Result<VariableScopes, StorageError> {
    let profile_vars = active_global_profile_on(connection)?
        .map(|profile| profile.variables)
        .unwrap_or_default();
    let app_globals = list_app_global_variables_on(connection)?;
    Ok(global_scopes(profile_vars, app_globals))
}

/// Upserts `profile` and its variables on `connection`. If `profile.is_active` is true, every
/// other profile is deactivated in the same transaction.
pub fn save_global_profile_on(
    connection: &Connection,
    profile: &GlobalProfile,
) -> Result<(), StorageError> {
    let now = now_ms();
    let id = profile.id.as_str();
    let split = proxy_url::split(profile.proxy_url.trim());
    let proxy_ref = proxy_url::profile_secret(id);
    if let Some(password) = split.password {
        secrets::put(connection, &proxy_ref, &password, now)?;
    } else if !split.is_masked {
        secrets::delete(connection, &proxy_ref)?;
    }
    if profile.is_active {
        connection.execute(
            "UPDATE global_profiles SET is_active = 0 WHERE id <> ?1 AND is_active = 1",
            params![id],
        )?;
    }
    let no_proxy_json = profile
        .no_proxy
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    connection.execute(
        "INSERT INTO global_profiles (
            id, name, color, is_active, proxy_mode, proxy_url,
            no_proxy_json, ca_bundle_path, verify_tls, position, updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            color = excluded.color,
            is_active = excluded.is_active,
            proxy_mode = excluded.proxy_mode,
            proxy_url = excluded.proxy_url,
            no_proxy_json = excluded.no_proxy_json,
            ca_bundle_path = excluded.ca_bundle_path,
            verify_tls = excluded.verify_tls,
            position = excluded.position,
            updated_at = excluded.updated_at",
        params![
            id,
            profile.name,
            profile.color.as_str(),
            profile.is_active,
            profile.proxy_mode.as_str(),
            split.masked,
            no_proxy_json,
            profile.ca_bundle_path,
            profile.verify_tls.map(i64::from),
            profile.position,
        ],
    )?;

    connection.execute(
        "DELETE FROM secrets WHERE secret_ref IN (
             SELECT 'profile.' || profile_id || '.' || key
             FROM global_profile_variables WHERE profile_id = ?1 AND is_secret = 1
         )",
        params![id],
    )?;
    connection.execute(
        "DELETE FROM global_profile_variables WHERE profile_id = ?1",
        params![id],
    )?;

    let mut insert = connection.prepare(INSERT_PROFILE_VARIABLE)?;
    for (position, variable) in profile.variables.iter().enumerate() {
        let stored_value = column_value(
            connection,
            &profile_variable_secret_ref(id, &variable.key),
            variable,
            now,
        )?;
        let local_value = if variable.is_secret {
            None
        } else {
            variable.local_value.as_deref()
        };
        insert.execute(params![
            id,
            i64_from_usize(position),
            variable.key,
            stored_value,
            local_value,
            variable.is_secret,
            variable.enabled,
            variable.note,
            variable.id,
        ])?;
    }
    Ok(())
}

/// Activates `id` (or deactivates all profiles when `None`), returning the active profile.
pub fn set_active_global_profile_on(
    connection: &Connection,
    id: Option<&str>,
) -> Result<Option<GlobalProfile>, StorageError> {
    connection.execute(
        "UPDATE global_profiles SET is_active = 0 WHERE is_active = 1",
        [],
    )?;
    if let Some(id) = id {
        let changed = connection.execute(
            "UPDATE global_profiles SET is_active = 1 WHERE id = ?1",
            params![id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        get_global_profile_on(connection, id)
    } else {
        Ok(None)
    }
}

/// Deletes the global profile `id` and all of its vault secrets (variables + proxy password).
pub fn delete_global_profile_on(connection: &Connection, id: &str) -> Result<bool, StorageError> {
    connection.execute(
        "DELETE FROM secrets WHERE secret_ref IN (
             SELECT 'profile.' || profile_id || '.' || key
             FROM global_profile_variables WHERE profile_id = ?1 AND is_secret = 1
         )",
        params![id],
    )?;
    secrets::delete(connection, &proxy_url::profile_secret(id))?;
    let affected = connection.execute("DELETE FROM global_profiles WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

impl WorkspaceStore {
    /// Lists all app-global shared variables (Global Vault).
    pub fn list_app_global_variables(&self) -> Result<Vec<EnvironmentVariable>, StorageError> {
        list_app_global_variables_on(&self.connection)
    }

    /// Replaces all app-global shared variables in one transaction.
    pub fn save_app_global_variables(
        &self,
        variables: &[EnvironmentVariable],
    ) -> Result<(), StorageError> {
        self.atomic(|tx| save_app_global_variables_on(tx, variables))
    }

    /// Lists all global profiles in display order.
    pub fn list_global_profiles(&self) -> Result<Vec<GlobalProfile>, StorageError> {
        list_global_profiles_on(&self.connection)
    }

    /// Loads one global profile by id.
    pub fn get_global_profile(&self, id: &str) -> Result<Option<GlobalProfile>, StorageError> {
        get_global_profile_on(&self.connection, id)
    }

    /// Loads the currently active global profile, if any.
    pub fn active_global_profile(&self) -> Result<Option<GlobalProfile>, StorageError> {
        active_global_profile_on(&self.connection)
    }

    /// Resolves the app-global [`VariableScopes`] (active profile overriding Global Vault).
    pub fn resolve_global_scopes(&self) -> Result<VariableScopes, StorageError> {
        resolve_global_scopes_on(&self.connection)
    }

    /// Whether another global profile already uses `name` (case-insensitive).
    pub fn global_profile_name_taken(
        &self,
        name: &str,
        except_id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM global_profiles WHERE name = ?1 COLLATE NOCASE AND id <> ?2)",
            params![name, except_id],
            |row| row.get(0),
        )?)
    }

    /// Upserts a global profile and its variables atomically.
    pub fn save_global_profile(&self, profile: &GlobalProfile) -> Result<(), StorageError> {
        self.atomic(|tx| save_global_profile_on(tx, profile))
    }

    /// Activates the profile `id`, or deactivates all profiles when `None`.
    pub fn set_active_global_profile(
        &self,
        id: Option<&str>,
    ) -> Result<Option<GlobalProfile>, StorageError> {
        self.atomic(|tx| set_active_global_profile_on(tx, id))
    }

    /// Deletes a global profile and all of its secrets.
    pub fn delete_global_profile(&self, id: &str) -> Result<bool, StorageError> {
        self.atomic(|tx| delete_global_profile_on(tx, id))
    }

    /// Stamps `updated_at` of a global profile during config sync import.
    pub fn sync_stamp_global_profile(
        &self,
        id: &str,
        updated_at_ms: i64,
    ) -> Result<(), StorageError> {
        self.connection.execute(
            "UPDATE global_profiles \
             SET updated_at = COALESCE(strftime('%Y-%m-%dT%H:%M:%fZ', ?1 / 1000.0, 'unixepoch'), updated_at) \
             WHERE id = ?2",
            params![updated_at_ms, id],
        )?;
        Ok(())
    }

    /// Returns `id -> updated_at_ms` for every global profile (used by config sync).
    pub fn sync_global_profile_stamps(&self) -> Result<BTreeMap<String, i64>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, \
             (CAST(strftime('%s', updated_at) AS INTEGER) * 1000 + CAST(substr(updated_at, 21, 3) AS INTEGER)) \
             FROM global_profiles",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
        })?;
        let mut out = BTreeMap::new();
        for row in rows {
            if let (id, Some(ms)) = row? {
                out.insert(id, ms);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::store::{
        Provider, ProviderKey, get_provider, get_resolved_key, provider_header_hints,
        resolve_provider_for_runtime, resolve_provider_headers, save_key, save_provider,
    };
    use spanbay_model::models::{Environment, Workspace};
    use spanbay_model::wire::{AuthStyle, Protocol, ProviderEndpoint, Quirks};

    #[test]
    fn global_profiles_vault_env_color_proxy_and_local_override_roundtrip() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        let mut vault_plain = EnvironmentVariable::plain("ORG_ID", "acme").unwrap();
        vault_plain.local_value = Some("acme-local".to_owned());
        let vault_secret = EnvironmentVariable::masked("SHARED_KEY", "sk-shared-9999").unwrap();
        store
            .save_app_global_variables(&[vault_plain, vault_secret])
            .unwrap();

        let loaded_vault = store.list_app_global_variables().unwrap();
        assert_eq!(loaded_vault.len(), 2);
        assert_eq!(loaded_vault[0].local_value.as_deref(), Some("acme-local"));
        assert_eq!(loaded_vault[0].effective_value(), Some("acme-local"));
        assert_eq!(loaded_vault[1].value.as_deref(), Some("sk-shared-9999"));
        assert!(store.secret_get("app_global.SHARED_KEY").unwrap().is_some());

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
        store.save_global_profile(&office).unwrap();

        let active = store.active_global_profile().unwrap().unwrap();
        assert_eq!(active.color, EnvColor::Blue);
        assert_eq!(active.proxy_url, "http://user:pw123@proxy.corp:8080");
        assert!(
            store
                .secret_get(&proxy_url::profile_secret("prof_office"))
                .unwrap()
                .as_deref()
                == Some("pw123")
        );

        let scopes = store.resolve_global_scopes().unwrap();
        assert_eq!(
            scopes.resolve_plain("global.ORG_ID").as_deref(),
            Some("acme-office")
        );
        assert_eq!(
            scopes.resolve_plain("global.SHARED_KEY").as_deref(),
            Some("sk-shared-9999")
        );

        // Workspace environment color + proxy + local_value roundtrip
        store
            .save_workspace(&Workspace::new("ws_1", "Main").unwrap())
            .unwrap();
        let mut env = Environment::new("env_1", "ws_1", "Staging").unwrap();
        env.color = EnvColor::Amber;
        env.proxy_url = "http://envu:envpw@proxy.stage:3128".to_owned();
        let mut env_var = EnvironmentVariable::plain("HOST", "stage.api").unwrap();
        env_var.local_value = Some("127.0.0.1:4000".to_owned());
        env.variables = vec![env_var];
        store.save_environment(&env).unwrap();

        let loaded_env = store
            .get_environment(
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
        assert!(store.delete_global_profile("prof_office").unwrap());
        assert_eq!(
            store
                .secret_get(&proxy_url::profile_secret("prof_office"))
                .unwrap(),
            None
        );
        assert_eq!(
            store.secret_get("profile.prof_office.PROXY_TOK").unwrap(),
            None
        );
    }

    #[test]
    fn provider_resolves_global_vars_in_base_url_proxy_headers_and_keys() {
        let store = WorkspaceStore::open_in_memory().unwrap();
        store
            .save_app_global_variables(&[
                EnvironmentVariable::plain("LLM_HOST", "relay.example.com").unwrap(),
                EnvironmentVariable::plain("CORP_PROXY", "http://127.0.0.1:7890").unwrap(),
                EnvironmentVariable::masked("CF_SECRET", "cf-sec-987654").unwrap(),
                EnvironmentVariable::masked("SHARED_API_KEY", "sk-shared-key-5555").unwrap(),
            ])
            .unwrap();

        let conn = store.connection();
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
        let saved = save_provider(conn, &provider, 1000).unwrap();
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
        let saved_key = save_key(conn, &key, Some("{{global.SHARED_API_KEY}}"), 1000).unwrap();
        assert_eq!(
            saved_key.global_secret_ref.as_deref(),
            Some("SHARED_API_KEY")
        );
        assert_eq!(saved_key.secret_hint, "global:SHARED_API_KEY");
        // No private copy in vault for llm.key.k_shared.
        assert_eq!(store.secret_get("llm.key.k_shared").unwrap(), None);
        let resolved_key = get_resolved_key(conn, "k_shared").unwrap().unwrap();
        assert_eq!(resolved_key.secret, "sk-shared-key-5555");
        assert!(get_provider(conn, "p_global").unwrap().is_some());
    }
}
