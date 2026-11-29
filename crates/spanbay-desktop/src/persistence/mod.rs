//! Atomic `0600` local UI-state and unsent chat-draft persistence.
//!
//! Persists the two local client-side JSON files inside the data directory:
//! - `ui_state.json`: active module, eye-care palette, sidebar width/mode, active workspace,
//!   pane widths, command palette frecency, and open request tab ids;
//! - `chat_drafts.json`: unsent message text per session.

use serde::{Deserialize, Serialize};
use spanbay_core::error::AppError;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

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
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        if let Ok(mut store) = serde_json::from_str::<Self>(&raw) {
            store.sanitize_all_tokens();
            return store;
        }
        // Per-draft fallback: salvage valid drafts/tokens instead of resetting the entire store.
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return Self::default();
        };
        let mut store = Self::default();
        if let Some(v) = val.get("version").and_then(serde_json::Value::as_u64) {
            store.version = u32::try_from(v).unwrap_or(1);
        }
        if let Some(obj) = val.get("drafts").and_then(serde_json::Value::as_object) {
            for (sid, text_val) in obj {
                if let Some(text) = text_val.as_str() {
                    store.drafts.insert(sid.clone(), text.to_owned());
                }
            }
        }
        if let Some(obj) = val
            .get("draft_tokens")
            .and_then(serde_json::Value::as_object)
        {
            for (sid, list_val) in obj {
                let Some(arr) = list_val.as_array() else {
                    continue;
                };
                let parsed: Vec<PersistedDraftToken> = arr
                    .iter()
                    .filter_map(|item| {
                        serde_json::from_value::<PersistedDraftToken>(item.clone()).ok()
                    })
                    .collect();
                if !parsed.is_empty() {
                    store.draft_tokens.insert(sid.clone(), parsed);
                }
            }
        }
        store.sanitize_all_tokens();
        store
    }

    fn sanitize_all_tokens(&mut self) {
        let keys: Vec<String> = self.draft_tokens.keys().cloned().collect();
        for sid in keys {
            let Some(text) = self.drafts.get(&sid) else {
                self.draft_tokens.remove(&sid);
                continue;
            };
            if let Some(tokens) = self.draft_tokens.get_mut(&sid) {
                *tokens = sanitize_draft_tokens(text, std::mem::take(tokens));
                if tokens.is_empty() {
                    self.draft_tokens.remove(&sid);
                }
            }
        }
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
        let clean_tokens = sanitize_draft_tokens(&text, tokens);
        if text.trim().is_empty() && clean_tokens.is_empty() {
            self.drafts.remove(session_id);
            self.draft_tokens.remove(session_id);
        } else {
            self.drafts.insert(session_id.to_owned(), text);
            if clean_tokens.is_empty() {
                self.draft_tokens.remove(session_id);
            } else {
                self.draft_tokens
                    .insert(session_id.to_owned(), clean_tokens);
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

/// Validates persisted token ranges against `text`, keeping only sorted, non-overlapping,
/// char-boundary-aligned tokens whose slice matches `tok.text`.
fn sanitize_draft_tokens(text: &str, tokens: Vec<PersistedDraftToken>) -> Vec<PersistedDraftToken> {
    let mut valid: Vec<PersistedDraftToken> = tokens
        .into_iter()
        .filter(|tok| {
            tok.start < tok.end
                && tok.end <= text.len()
                && text.is_char_boundary(tok.start)
                && text.is_char_boundary(tok.end)
                && !tok.id.trim().is_empty()
                && !tok.label.is_empty()
                && text[tok.start..tok.end] == tok.text
        })
        .collect();
    valid.sort_by_key(|t| (t.start, t.end));
    let mut out: Vec<PersistedDraftToken> = Vec::with_capacity(valid.len());
    let mut last_end = 0usize;
    for tok in valid {
        if tok.start >= last_end {
            last_end = tok.end;
            out.push(tok);
        }
    }
    out
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| AppError::io(format!("create {}: {e}", parent.display())))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state.json");
    let tmp = path.with_file_name(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> Result<(), AppError> {
        let mut file = open_private_file(&tmp)?;
        file.write_all(bytes)
            .map_err(|e| AppError::io(format!("write {}: {e}", tmp.display())))?;
        file.sync_all()
            .map_err(|e| AppError::io(format!("sync {}: {e}", tmp.display())))?;
        drop(file);
        fs::rename(&tmp, path)
            .map_err(|e| AppError::io(format!("rename {}: {e}", path.display())))?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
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

#[cfg(test)]
mod validation_tests {
    use super::*;

    #[test]
    fn chat_drafts_store_sanitizes_bad_tokens_per_draft_without_resetting_store() {
        let dir = std::env::temp_dir().join(format!(
            "spanbay-desktop-draft-sanitize-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("chat_drafts.json");

        // Contains one healthy draft (`s_good`), one draft with out-of-bounds/mid-UTF8/overlapping/
        // unsorted tokens (`s_mixed`), and one malformed token entry that cannot deserialize.
        let raw = r#"{
            "version": 1,
            "drafts": {
                "s_good": "check @src/lib.rs",
                "s_mixed": "中文 @a.rs @b.rs"
            },
            "draft_tokens": {
                "s_good": [
                    { "start": 6, "end": 17, "id": "{\"k\":\"file\",\"path\":\"src/lib.rs\"}", "text": "@src/lib.rs", "label": "lib.rs" }
                ],
                "s_mixed": [
                    { "start": 1, "end": 2, "id": "bad-utf8", "text": "x", "label": "x" },
                    { "start": 13, "end": 18, "id": "tok-b", "text": "@b.rs", "label": "b.rs" },
                    { "start": 7, "end": 12, "id": "tok-a", "text": "@a.rs", "label": "a.rs" },
                    { "start": 8, "end": 14, "id": "tok-overlap", "text": "a.rs @", "label": "ov" },
                    { "start": 0, "end": 999, "id": "tok-oob", "text": "oob", "label": "oob" },
                    { "not_a_token": true }
                ],
                "s_orphan": [
                    { "start": 0, "end": 3, "id": "x", "text": "abc", "label": "abc" }
                ]
            }
        }"#;
        fs::write(&path, raw).unwrap();

        let loaded = ChatDraftsStore::load_or_default(&path);
        assert_eq!(loaded.get("s_good"), Some("check @src/lib.rs"));
        assert_eq!(loaded.get_tokens("s_good").len(), 1);
        assert_eq!(loaded.get("s_mixed"), Some("中文 @a.rs @b.rs"));
        let mixed_toks = loaded.get_tokens("s_mixed");
        assert_eq!(mixed_toks.len(), 2);
        assert_eq!(mixed_toks[0].id, "tok-a");
        assert_eq!(mixed_toks[1].id, "tok-b");
        assert!(loaded.get_tokens("s_orphan").is_empty());

        // Atomic saves use unique temp names and leave zero leftover `.tmp` files.
        loaded.save(&path).unwrap();
        loaded.save(&path).unwrap();
        let leftover_tmps: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
