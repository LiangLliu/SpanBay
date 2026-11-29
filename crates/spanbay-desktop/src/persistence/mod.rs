//! Atomic `0600` local UI-state and unsent chat-draft persistence.
//!
//! Persists the two local client-side JSON files inside the data directory:
//! - `ui_state.json`: active module, eye-care palette, sidebar width/mode, active workspace,
//!   pane widths, command palette frecency, and open request tab ids;
//! - `chat_drafts.json`: unsent message text per session.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use spanbay_core::error::AppError;

use crate::state::{NavModule, SettingsSection};
use crate::theme::{AccentChoice, PaletteId, SyntaxThemeId, ThemePreferences};

/// Persisted local desktop shell preferences & layout state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLocalState {
    pub version: u32,
    pub palette: PaletteId,
    pub accent: AccentChoice,
    pub syntax_theme: SyntaxThemeId,
    pub active_module: NavModule,
    pub active_settings_section: SettingsSection,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub active_workspace_id: Option<String>,
    pub active_environment_id: Option<String>,
    /// Per-workspace remembered active environment id (`workspace_id -> environment_id`).
    pub active_environment_by_workspace: BTreeMap<String, String>,
    pub pane_widths: BTreeMap<String, f32>,
    /// Command palette frecency map: `item_id -> (use_count, last_used_ms)`.
    pub palette_frecency: BTreeMap<String, (u32, i64)>,
    pub open_request_tab_ids: Vec<String>,
    pub active_request_tab_id: Option<String>,
}

impl Default for UiLocalState {
    fn default() -> Self {
        Self {
            version: 1,
            palette: PaletteId::Slate,
            accent: AccentChoice::FollowPalette,
            syntax_theme: SyntaxThemeId::Catppuccin,
            active_module: NavModule::Requests,
            active_settings_section: SettingsSection::General,
            sidebar_collapsed: false,
            sidebar_width: 224.0,
            active_workspace_id: None,
            active_environment_id: None,
            active_environment_by_workspace: BTreeMap::new(),
            pane_widths: BTreeMap::new(),
            palette_frecency: BTreeMap::new(),
            open_request_tab_ids: Vec::new(),
            active_request_tab_id: None,
        }
    }
}

impl UiLocalState {
    /// Returns the remembered active environment id for `workspace_id`, falling back to the
    /// legacy single `active_environment_id` slot when `workspace_id` matches `active_workspace_id`.
    #[must_use]
    pub fn active_environment_for(&self, workspace_id: &str) -> Option<String> {
        if let Some(id) = self.active_environment_by_workspace.get(workspace_id) {
            return Some(id.clone());
        }
        if self.active_workspace_id.as_deref() == Some(workspace_id) {
            return self.active_environment_id.clone();
        }
        None
    }

    /// Remembers `env_id` for `workspace_id` (passing `None` clears the active environment).
    pub fn set_active_environment_for(&mut self, workspace_id: &str, env_id: Option<String>) {
        match env_id {
            Some(id) if !id.trim().is_empty() => {
                self.active_environment_by_workspace
                    .insert(workspace_id.to_owned(), id.clone());
                if self.active_workspace_id.as_deref() == Some(workspace_id) {
                    self.active_environment_id = Some(id);
                }
            }
            _ => {
                self.active_environment_by_workspace.remove(workspace_id);
                if self.active_workspace_id.as_deref() == Some(workspace_id) {
                    self.active_environment_id = None;
                }
            }
        }
    }

    /// Returns the consolidated local visual theme preferences.
    #[must_use]
    pub const fn theme_prefs(&self) -> ThemePreferences {
        ThemePreferences {
            palette: self.palette,
            accent: self.accent,
            syntax_theme: self.syntax_theme,
        }
    }
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), AppError> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::io(format!("serialize ui_state: {e}")))?;
        atomic_write_private(path, json.as_bytes())
    }
}

/// Persisted atomic inline token span inside a chat composer draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedDraftToken {
    pub start: usize,
    pub end: usize,
    pub id: String,
    pub text: String,
    pub label: String,
}

/// Persisted unsent chat composer drafts keyed by `session_id` (or `"__new__"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatDraftsStore {
    pub version: u32,
    pub drafts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub draft_tokens: BTreeMap<String, Vec<PersistedDraftToken>>,
}

impl Default for ChatDraftsStore {
    fn default() -> Self {
        Self {
            version: 1,
            drafts: BTreeMap::new(),
            draft_tokens: BTreeMap::new(),
        }
    }
}

impl ChatDraftsStore {
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .unwrap_or_default()
    }

    pub fn set(&mut self, session_id: &str, text: String) {
        self.set_with_tokens(session_id, text, Vec::new());
    }

    pub fn set_with_tokens(
        &mut self,
        session_id: &str,
        text: String,
        tokens: Vec<PersistedDraftToken>,
    ) {
        if text.trim().is_empty() && tokens.is_empty() {
            self.drafts.remove(session_id);
            self.draft_tokens.remove(session_id);
        } else {
            self.drafts.insert(session_id.to_owned(), text);
            if tokens.is_empty() {
                self.draft_tokens.remove(session_id);
            } else {
                self.draft_tokens.insert(session_id.to_owned(), tokens);
            }
        }
    }

    #[must_use]
    pub fn get(&self, session_id: &str) -> Option<&str> {
        self.drafts.get(session_id).map(String::as_str)
    }

    #[must_use]
    pub fn get_tokens(&self, session_id: &str) -> &[PersistedDraftToken] {
        self.draft_tokens.get(session_id).map_or(&[], Vec::as_slice)
    }

    pub fn save(&self, path: &Path) -> Result<(), AppError> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::io(format!("serialize chat_drafts: {e}")))?;
        atomic_write_private(path, json.as_bytes())
    }
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::io(format!("create {}: {e}", parent.display())))?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = open_private_file(&tmp)?;
    file.write_all(bytes)
        .map_err(|e| AppError::io(format!("write {}: {e}", tmp.display())))?;
    file.sync_all()
        .map_err(|e| AppError::io(format!("sync {}: {e}", tmp.display())))?;
    drop(file);
    fs::rename(&tmp, path).map_err(|e| AppError::io(format!("rename {}: {e}", path.display())))?;
    Ok(())
}

#[cfg(unix)]
fn open_private_file(path: &Path) -> Result<fs::File, AppError> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| AppError::io(format!("open {}: {e}", path.display())))
}

#[cfg(not(unix))]
fn open_private_file(path: &Path) -> Result<fs::File, AppError> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|e| AppError::io(format!("open {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_ui_state_and_chat_drafts_atomically() {
        let dir =
            std::env::temp_dir().join(format!("spanbay-desktop-persist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let ui_path = dir.join("ui_state.json");
        let mut ui = UiLocalState {
            palette: PaletteId::Nord,
            accent: AccentChoice::Custom(0xE11D48),
            syntax_theme: SyntaxThemeId::RosePine,
            active_module: NavModule::Chat,
            sidebar_collapsed: true,
            active_workspace_id: Some("ws_a".into()),
            ..UiLocalState::default()
        };
        ui.set_active_environment_for("ws_a", Some("env_prod".into()));
        ui.set_active_environment_for("ws_b", Some("env_dev".into()));
        assert_eq!(
            ui.active_environment_for("ws_a").as_deref(),
            Some("env_prod")
        );
        assert_eq!(
            ui.active_environment_for("ws_b").as_deref(),
            Some("env_dev")
        );
        assert_eq!(ui.active_environment_id.as_deref(), Some("env_prod"));
        ui.save(&ui_path).unwrap();
        let loaded = UiLocalState::load_or_default(&ui_path);
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded, ui);
        assert_eq!(
            loaded.active_environment_for("ws_b").as_deref(),
            Some("env_dev")
        );

        let draft_path = dir.join("chat_drafts.json");
        let mut drafts = ChatDraftsStore::default();
        let tok = PersistedDraftToken {
            start: 6,
            end: 17,
            id: r#"{"k":"file","path":"src/lib.rs"}"#.into(),
            text: "@src/lib.rs".into(),
            label: "lib.rs".into(),
        };
        drafts.set_with_tokens("s1", "check @src/lib.rs".into(), vec![tok.clone()]);
        drafts.set("s2", "   ".into());
        drafts.save(&draft_path).unwrap();
        let loaded_drafts = ChatDraftsStore::load_or_default(&draft_path);
        assert_eq!(loaded_drafts.version, 1);
        assert_eq!(loaded_drafts.get("s1"), Some("check @src/lib.rs"));
        assert_eq!(loaded_drafts.get_tokens("s1"), &[tok]);
        assert_eq!(loaded_drafts.get("s2"), None);
        assert!(loaded_drafts.get_tokens("s2").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
