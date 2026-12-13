//! About, workspace counts and the settings registry.
//!
//! Single responsibility: read-only facts about this installation for Settings and the workspace
//! switcher. Nothing here writes user data.

use serde::{Deserialize, Serialize};

use spanbay_base::error::AppError;
use spanbay_base::platform::normalize_display_path;
use spanbay_model::settings::registry::{SettingsRegistryDto, settings_registry};

use spanbay_app_state::AppState;

/// Where the secret store keeps its values (the file-backed default; an OS credential store
/// would report its own name).
const SECRET_STORE_BACKEND: &str = "sqlite";

/// The reference the secret-store health probe writes and deletes again.
const SECRET_PROBE_REF: &str = "app.health_probe";

/// What only the shell knows: the app's own version and the UI renderer in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellInfo {
    /// The packaged app version.
    pub app_version: String,
    /// The UI renderer label (e.g. `GPUI (Metal)` or `GPUI (Vulkan)`).
    pub renderer: String,
}

/// Whether secrets can be read and written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStoreState {
    /// Where the values live (`sqlite`: a file only the user can read).
    pub backend: String,
    /// A probe value was stored, read back and removed.
    pub ok: bool,
    /// Why the probe failed; absent when `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The About page: versions, places and what the machine can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfoDto {
    /// The packaged app version.
    pub app_version: String,
    /// The version of the Rust core.
    pub core_version: String,
    /// The database schema version.
    pub schema_version: i64,
    /// The data folder, display-normalised; empty for an in-memory state.
    pub data_dir: String,
    /// The database file, display-normalised; empty for an in-memory state.
    pub db_path: String,
    /// The operating system family (`macos`, `linux`, `windows`).
    pub os: String,
    /// The CPU architecture (`aarch64`, `x86_64`).
    pub arch: String,
    /// The UI renderer label (e.g. `GPUI (Metal)` or `GPUI (Vulkan)`).
    pub renderer: String,
    /// Whether secrets can be stored.
    pub secret_store: SecretStoreState,
    /// The release notes page of the project; empty while the repository URL is not set in the
    /// workspace package metadata (`repository` in `Cargo.toml`).
    pub release_notes_url: String,
    /// The issue tracker of the project; empty like [`AppInfoDto::release_notes_url`].
    pub issue_tracker_url: String,
}

/// The project's repository URL as Cargo records it; empty while the workspace package sets none.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// `path` below the repository URL `repository` (no URL: empty, so the UI shows no link).
fn link_under(repository: &str, path: &str) -> String {
    let base = repository.trim().trim_end_matches('/');
    if base.is_empty() {
        String::new()
    } else {
        format!("{base}/{path}")
    }
}

/// Stores, reads back and removes a probe value, so a broken secret store is seen before a key
/// is typed into it. Call it without holding a connection (an in-memory state has only one).
#[must_use]
pub fn secret_store_state(state: &AppState) -> SecretStoreState {
    let secrets = state.secrets();
    let probe = || -> Result<(), AppError> {
        secrets.put(SECRET_PROBE_REF, "probe")?;
        let read = secrets.get(SECRET_PROBE_REF);
        secrets.delete(SECRET_PROBE_REF)?;
        match read? {
            Some(value) if value == "probe" => Ok(()),
            _ => Err(AppError::internal(
                "the secret store returned another value than the one stored",
            )),
        }
    };
    match probe() {
        Ok(()) => SecretStoreState {
            backend: SECRET_STORE_BACKEND.to_owned(),
            ok: true,
            error: None,
        },
        Err(error) => SecretStoreState {
            backend: SECRET_STORE_BACKEND.to_owned(),
            ok: false,
            error: Some(error.message().to_owned()),
        },
    }
}

/// Versions, places and secret store of this installation. Blocking: it writes and removes one
/// probe value.
///
/// # Errors
/// [`AppError::Database`] when the schema version cannot be read.
pub fn app_info_impl(state: &AppState, shell: &ShellInfo) -> Result<AppInfoDto, AppError> {
    let schema_version = state.db().schema_version()?;
    let (data_dir, db_path) = state.data_dirs().map_or_else(
        || (String::new(), String::new()),
        |dirs| {
            (
                normalize_display_path(&dirs.root),
                normalize_display_path(&dirs.db),
            )
        },
    );
    Ok(AppInfoDto {
        app_version: shell.app_version.clone(),
        core_version: env!("CARGO_PKG_VERSION").to_owned(),
        schema_version,
        data_dir,
        db_path,
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        renderer: shell.renderer.clone(),
        secret_store: secret_store_state(state),
        release_notes_url: link_under(REPOSITORY, "releases"),
        issue_tracker_url: link_under(REPOSITORY, "issues"),
    })
}

/// The ranges, allowed values, defaults and flags of every setting, and the read-only retention
/// and failover constants. Contains no stored value.
#[must_use]
pub fn settings_registry_get_impl() -> SettingsRegistryDto {
    settings_registry()
}

#[cfg(test)]
mod link_tests {
    use super::link_under;

    #[test]
    fn project_links_hang_below_the_repository_url_and_vanish_without_one() {
        assert_eq!(link_under("", "releases"), "");
        assert_eq!(link_under("  ", "issues"), "");
        assert_eq!(
            link_under("https://example.test/spanbay/", "releases"),
            "https://example.test/spanbay/releases"
        );
        assert_eq!(
            link_under("https://example.test/spanbay", "issues"),
            "https://example.test/spanbay/issues"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> ShellInfo {
        ShellInfo {
            app_version: "1.2.3".into(),
            renderer: "GPUI (Metal)".into(),
        }
    }

    #[test]
    fn app_info_reports_versions_places_and_a_working_secret_store() {
        let state = AppState::open_in_memory().unwrap();
        let info = app_info_impl(&state, &shell()).unwrap();
        assert_eq!(
            (info.app_version.as_str(), info.renderer.as_str()),
            ("1.2.3", "GPUI (Metal)")
        );
        assert_eq!((info.data_dir.as_str(), info.db_path.as_str()), ("", ""));
        assert!(info.secret_store.ok && info.secret_store.error.is_none());

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("info.sqlite3");
        let file_state = AppState::open(&db).unwrap();
        let on_disk = app_info_impl(&file_state, &shell()).unwrap();
        assert_eq!(on_disk.db_path, normalize_display_path(&db));
        assert_eq!(on_disk.data_dir, normalize_display_path(dir.path()));
    }

    #[test]
    fn the_secret_store_probe_leaves_nothing_behind() {
        let state = AppState::open_in_memory().unwrap();
        app_info_impl(&state, &shell()).unwrap();
        assert!(!state.secrets().hint("app.health_probe").unwrap().has_secret);
    }
}
