//! App-global profiles and app-global shared variable/secret vault persistence.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::proxy_url;
use spanbay_base::time::now_ms;
use spanbay_model::models::{EnvColor, EnvironmentVariable, GlobalProfile, ProfileProxyMode};
use spanbay_model::variables::{VariableScopes, global_scopes};

use super::environments::{
    column_value, has_legacy_proxy_password, reject_proxy_password_key, revision_of, variable_row,
};
use crate::secrets;
use crate::sql::i64_from_usize;
use crate::{StorageError, Tx};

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
pub(crate) fn app_global_secret_ref(key: &str) -> String {
    format!("app_global.{key}")
}

/// Secret-store ref for a global profile's secret variable.
#[must_use]
pub(crate) fn profile_variable_secret_ref(profile_id: &str, key: &str) -> String {
    format!("profile.{profile_id}.{key}")
}

/// Opaque per-process revision of a saved [`GlobalProfile`].
#[must_use]
pub fn global_profile_revision(profile: &GlobalProfile) -> String {
    revision_of(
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
    revision_of((), variables)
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
    let rows = statement.query_map(params![profile_id], variable_row)?;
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
    let proxy_password = if !row.proxy_url.is_empty() && proxy_url::split(&row.proxy_url).is_masked
    {
        secrets::get(
            connection,
            &spanbay_model::credentials::profile_secret(&row.id),
        )?
    } else {
        None
    };
    let variables = load_profile_variables_on(connection, &row.id)?;
    build_profile(row, proxy_password, variables)
}

fn build_profile(
    row: StoredProfile,
    proxy_password: Option<String>,
    variables: Vec<EnvironmentVariable>,
) -> Result<GlobalProfile, StorageError> {
    let mut profile = GlobalProfile::new(&row.id, &row.name)?;
    profile.color = EnvColor::from_stored(&row.color);
    profile.is_active = row.is_active;
    profile.proxy_mode = ProfileProxyMode::from_stored(&row.proxy_mode);
    profile.proxy_url = row.proxy_url;
    if !profile.proxy_url.is_empty()
        && let Some(password) = proxy_password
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
    profile.variables = variables;
    Ok(profile)
}

/// Lists all app-global shared variables (Global Vault) on `connection`, ordered by position.
pub fn list_app_global_variables(
    connection: &Connection,
) -> Result<Vec<EnvironmentVariable>, StorageError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT v.key, {VAR_VALUE}, v.local_value, v.is_secret, v.enabled, v.note, v.variable_id \
         FROM app_global_variables v \
         LEFT JOIN secrets s \
           ON s.secret_ref = 'app_global.' || v.key \
         ORDER BY v.position ASC, v.key ASC"
    ))?;
    let rows = statement.query_map([], variable_row)?;
    let mut variables = Vec::new();
    for row in rows {
        variables.push(row?.into_domain("app_global")?);
    }
    Ok(variables)
}

/// Replaces all app-global shared variables on `connection`.
pub fn save_app_global_variables(
    tx: &Tx<'_>,
    variables: &[EnvironmentVariable],
) -> Result<(), StorageError> {
    tx.execute(
        "DELETE FROM secrets WHERE secret_ref IN (
             SELECT 'app_global.' || key FROM app_global_variables WHERE is_secret = 1
         )",
        [],
    )?;
    tx.execute("DELETE FROM app_global_variables", [])?;
    let now = now_ms();
    let mut insert = tx.prepare_cached(INSERT_APP_GLOBAL_VARIABLE)?;
    for (position, variable) in variables.iter().enumerate() {
        let stored_value = column_value(tx, &app_global_secret_ref(&variable.key), variable, now)?;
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
pub fn list_global_profiles(connection: &Connection) -> Result<Vec<GlobalProfile>, StorageError> {
    let rows = {
        let mut statement = connection.prepare_cached(
            "SELECT p.id, p.name, p.color, p.is_active, p.proxy_mode, p.proxy_url,
                    p.no_proxy_json, p.ca_bundle_path, p.verify_tls, p.position,
                    sp.value_text
             FROM global_profiles p
             LEFT JOIN secrets sp
               ON sp.secret_ref = CASE WHEN p.proxy_url <> '' THEN 'profile.' || p.id || '.proxy_password' ELSE NULL END
             ORDER BY p.position ASC, p.name ASC, p.id ASC",
        )?;
        statement
            .query_map([], |row| {
                Ok((profile_row(row)?, row.get::<_, Option<String>>(10)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut vars_by_profile: BTreeMap<String, Vec<EnvironmentVariable>> = BTreeMap::new();
    {
        let mut statement = connection.prepare_cached(&format!(
            "SELECT v.profile_id, v.key, {VAR_VALUE}, v.local_value, v.is_secret, v.enabled, v.note, v.variable_id
             FROM global_profile_variables v
             LEFT JOIN secrets s
               ON s.secret_ref = 'profile.' || v.profile_id || '.' || v.key
             ORDER BY v.profile_id ASC, v.position ASC, v.key ASC"
        ))?;
        let var_rows = statement.query_map([], |row| {
            let profile_id: String = row.get(0)?;
            let stored = super::environments::StoredEnvironmentVariable {
                key: row.get(1)?,
                value: row.get(2)?,
                local_value: row.get(3)?,
                is_secret: row.get(4)?,
                enabled: row.get(5)?,
                note: row.get(6)?,
                id: row.get(7)?,
            };
            Ok((profile_id, stored))
        })?;
        for var_row in var_rows {
            let (profile_id, stored) = var_row?;
            let domain_var = stored.into_domain(&profile_id)?;
            vars_by_profile
                .entry(profile_id)
                .or_default()
                .push(domain_var);
        }
    }
    let mut profiles = Vec::with_capacity(rows.len());
    for (row, proxy_password) in rows {
        let variables = vars_by_profile.remove(&row.id).unwrap_or_default();
        profiles.push(build_profile(row, proxy_password, variables)?);
    }
    Ok(profiles)
}

/// Loads one global profile by `id` on `connection`.
pub fn get_global_profile(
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
pub fn active_global_profile(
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
pub fn resolve_global_scopes(connection: &Connection) -> Result<VariableScopes, StorageError> {
    let profile_vars = active_global_profile(connection)?
        .map(|profile| profile.variables)
        .unwrap_or_default();
    let app_globals = list_app_global_variables(connection)?;
    Ok(global_scopes(profile_vars, app_globals))
}

/// Upserts `profile` and its variables on `connection`. If `profile.is_active` is true, every
/// other profile is deactivated in the same transaction.
pub fn save_global_profile(tx: &Tx<'_>, profile: &GlobalProfile) -> Result<(), StorageError> {
    reject_proxy_password_key(&profile.variables, "profile")?;
    let now = now_ms();
    let id = profile.id.as_str();
    let split = proxy_url::split(profile.proxy_url.trim());
    if profile.is_active {
        tx.execute(
            "UPDATE global_profiles SET is_active = 0 WHERE id <> ?1 AND is_active = 1",
            params![id],
        )?;
    }
    let no_proxy_json = profile
        .no_proxy
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    tx.execute(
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

    // A masked URL's stored password survives the variable secrets' delete (see
    // `save_environment`).
    let proxy_ref = spanbay_model::credentials::profile_secret(id);
    let kept_password = if split.password.is_none()
        && split.is_masked
        && has_legacy_proxy_password(tx, "global_profile_variables", "profile_id", id)?
    {
        secrets::get(tx, &proxy_ref)?
    } else {
        None
    };
    tx.execute(
        "DELETE FROM secrets WHERE secret_ref IN (
             SELECT 'profile.' || profile_id || '.' || key
             FROM global_profile_variables WHERE profile_id = ?1 AND is_secret = 1
         )",
        params![id],
    )?;
    if let Some(password) = split.password.or(kept_password) {
        secrets::put(tx, &proxy_ref, &password, now)?;
    } else if !split.is_masked {
        secrets::delete(tx, &proxy_ref)?;
    }
    tx.execute(
        "DELETE FROM global_profile_variables WHERE profile_id = ?1",
        params![id],
    )?;

    let mut insert = tx.prepare_cached(INSERT_PROFILE_VARIABLE)?;
    for (position, variable) in profile.variables.iter().enumerate() {
        let stored_value = column_value(
            tx,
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
pub fn set_active_global_profile(
    tx: &Tx<'_>,
    id: Option<&str>,
) -> Result<Option<GlobalProfile>, StorageError> {
    tx.execute(
        "UPDATE global_profiles SET is_active = 0 WHERE is_active = 1",
        [],
    )?;
    if let Some(id) = id {
        let changed = tx.execute(
            "UPDATE global_profiles SET is_active = 1 WHERE id = ?1",
            params![id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        get_global_profile(tx, id)
    } else {
        Ok(None)
    }
}

/// Deletes the global profile `id` and all of its vault secrets (variables + proxy password).
pub fn delete_global_profile(tx: &Tx<'_>, id: &str) -> Result<bool, StorageError> {
    tx.execute(
        "DELETE FROM secrets WHERE secret_ref IN (
             SELECT 'profile.' || profile_id || '.' || key
             FROM global_profile_variables WHERE profile_id = ?1 AND is_secret = 1
         )",
        params![id],
    )?;
    secrets::delete(tx, &spanbay_model::credentials::profile_secret(id))?;
    let affected = tx.execute("DELETE FROM global_profiles WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

/// Whether another global profile already uses `name` (case-insensitive).
pub fn global_profile_name_taken(
    connection: &Connection,
    name: &str,
    except_id: &str,
) -> Result<bool, StorageError> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM global_profiles WHERE name = ?1 COLLATE NOCASE AND id <> ?2)",
        params![name, except_id],
        |row| row.get(0),
    )?)
}

/// Stamps `updated_at` of a global profile during config sync import.
pub fn sync_stamp_global_profile(
    tx: &Tx<'_>,
    id: &str,
    updated_at_ms: i64,
) -> Result<(), StorageError> {
    tx.execute(
        "UPDATE global_profiles \
         SET updated_at = COALESCE(strftime('%Y-%m-%dT%H:%M:%fZ', ?1 / 1000.0, 'unixepoch'), updated_at) \
         WHERE id = ?2",
        params![updated_at_ms, id],
    )?;
    Ok(())
}

/// Returns `id -> updated_at_ms` for every global profile (used by config sync).
pub fn sync_global_profile_stamps(
    connection: &Connection,
) -> Result<BTreeMap<String, i64>, StorageError> {
    let mut statement = connection.prepare_cached(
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
#[cfg(test)]
mod tests;
