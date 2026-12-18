//! Atomic `0600` local UI-state and unsent chat-draft persistence.
//!
//! Persists the two local client-side JSON files inside the data directory:
//! - `ui_state.json`: active module, eye-care palette, sidebar width/mode, active workspace,
//!   pane widths and command palette frecency (open request tabs live in the core's per-workspace
//!   tab session; keys a former build wrote are ignored on load);
//! - `chat_drafts.json`: unsent message text per session.

use serde::{Deserialize, Serialize};
use spanbay_core::error::AppError;
use spanbay_core::logging::{LogLevel, log_line};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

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
    /// Command palette frecency map: `item_id -> (use_count, last_used_ms)`; the most recently
    /// used [`MAX_PALETTE_FRECENCY`] entries are kept.
    pub palette_frecency: BTreeMap<String, (u32, i64)>,
}

/// Command palette items whose frecency is remembered; older ones (often deleted requests or
/// chats) are dropped on save and load.
pub const MAX_PALETTE_FRECENCY: usize = 200;

impl Default for UiLocalState {
    fn default() -> Self {
        Self {
            version: 1,
            palette: PaletteId::Ming,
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
    /// Loads `ui_state.json`; a file that does not parse is moved to `ui_state.json.corrupt`
    /// (logged) so the next save cannot silently overwrite the only copy.
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut state) => {
                state.enforce_bounds();
                state
            }
            Err(error) => {
                backup_corrupt_file(path, &error);
                Self::default()
            }
        }
    }

    /// Keeps the [`MAX_PALETTE_FRECENCY`] most recently used palette entries.
    fn enforce_bounds(&mut self) {
        let excess = self
            .palette_frecency
            .len()
            .saturating_sub(MAX_PALETTE_FRECENCY);
        if excess == 0 {
            return;
        }
        let mut by_age: Vec<(i64, String)> = self
            .palette_frecency
            .iter()
            .map(|(id, &(_, last_used))| (last_used, id.clone()))
            .collect();
        by_age.sort_unstable();
        for (_, id) in by_age.into_iter().take(excess) {
            self.palette_frecency.remove(&id);
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), AppError> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::io(format!("serialize ui_state: {e}")))?;
        atomic_write_private(path, json.as_bytes())
    }
}

fn backup_corrupt_file(path: &Path, error: &dyn std::fmt::Display) {
    let mut backup = path.as_os_str().to_owned();
    backup.push(".corrupt");
    let moved = fs::rename(path, &backup).map_or_else(
        |rename_error| format!("could not keep a copy: {rename_error}"),
        |()| format!("kept as {}", Path::new(&backup).display()),
    );
    log_line(
        LogLevel::Warn,
        "persistence",
        &format!("ignoring unreadable {} ({error}); {moved}", path.display()),
    );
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

/// Supported schema version for `chat_drafts.json`.
pub const CHAT_DRAFTS_VERSION: u32 = 1;
/// Maximum number of persisted session drafts in `chat_drafts.json`.
/// Bounds atomic JSON write size and load time across long-lived installations while comfortably
/// exceeding realistic concurrent unfinished drafts.
pub const MAX_CHAT_DRAFTS: usize = 200;
/// Maximum UTF-8 byte length of one persisted draft's text (256 KiB).
/// Fits large pasted logs/code snippets while capping single-entry memory and serialization cost.
pub const MAX_CHAT_DRAFT_BYTES: usize = 256 * 1024;
/// Maximum persisted inline atomic tokens per draft.
/// Generously above `MAX_CONTEXTS_PER_MESSAGE` (20) plus attached skills while bounding malformed input.
pub const MAX_CHAT_DRAFT_TOKENS: usize = 64;

/// Persisted unsent chat composer drafts keyed by `session_id` (or `"__new__"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatDraftsStore {
    pub version: u32,
    pub drafts: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub draft_tokens: BTreeMap<String, Vec<PersistedDraftToken>>,
    /// Last edit per draft (Unix ms), so the cap evicts the least recently edited draft.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    updated_ms: BTreeMap<String, i64>,
    /// Set when `load_or_default` encountered a newer/unknown schema version so subsequent
    /// `save()` calls leave the on-disk file intact instead of clobbering it.
    #[serde(skip)]
    preserve_unknown_version: bool,
}

impl Default for ChatDraftsStore {
    fn default() -> Self {
        Self {
            version: CHAT_DRAFTS_VERSION,
            drafts: BTreeMap::new(),
            draft_tokens: BTreeMap::new(),
            updated_ms: BTreeMap::new(),
            preserve_unknown_version: false,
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
            if store.version != CHAT_DRAFTS_VERSION {
                log_line(
                    LogLevel::Warn,
                    "persistence",
                    &format!(
                        "ignoring {} with unsupported version {} (expected {})",
                        path.display(),
                        store.version,
                        CHAT_DRAFTS_VERSION
                    ),
                );
                return Self {
                    preserve_unknown_version: true,
                    ..Self::default()
                };
            }
            store.enforce_bounds(None);
            return store;
        }
        // Per-draft fallback: salvage valid drafts/tokens instead of resetting the entire store.
        let val = match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(val) => val,
            Err(error) => {
                backup_corrupt_file(path, &error);
                return Self::default();
            }
        };
        if let Some(v) = val.get("version")
            && v.as_u64() != Some(u64::from(CHAT_DRAFTS_VERSION))
        {
            log_line(
                LogLevel::Warn,
                "persistence",
                &format!(
                    "ignoring {} with unsupported version {v} (expected {})",
                    path.display(),
                    CHAT_DRAFTS_VERSION
                ),
            );
            return Self {
                preserve_unknown_version: true,
                ..Self::default()
            };
        }
        let mut store = Self::default();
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
        if let Some(obj) = val.get("updated_ms").and_then(serde_json::Value::as_object) {
            for (sid, ts_val) in obj {
                if let Some(ts) = ts_val.as_i64() {
                    store.updated_ms.insert(sid.clone(), ts);
                }
            }
        }
        store.enforce_bounds(None);
        store
    }

    fn evict_excess(&mut self, keep_sid: Option<&str>) {
        while self.drafts.len() > MAX_CHAT_DRAFTS {
            // Least recently edited first; drafts saved before edit times existed count as oldest.
            let victim = self
                .drafts
                .keys()
                .filter(|key| key.as_str() != "__new__" && keep_sid != Some(key.as_str()))
                .min_by_key(|key| (self.updated_ms.get(*key).copied().unwrap_or(0), *key))
                .cloned();
            let Some(victim) = victim else { break };
            self.drafts.remove(&victim);
            self.draft_tokens.remove(&victim);
            self.updated_ms.remove(&victim);
        }
    }

    fn enforce_bounds(&mut self, keep_sid: Option<&str>) {
        let drafts = &self.drafts;
        self.updated_ms.retain(|sid, _| drafts.contains_key(sid));
        self.evict_excess(keep_sid);
        for text in self.drafts.values_mut() {
            truncate_draft_text(text);
        }
        self.sanitize_all_tokens();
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
        mut text: String,
        tokens: Vec<PersistedDraftToken>,
    ) {
        truncate_draft_text(&mut text);
        let clean_tokens = sanitize_draft_tokens(&text, tokens);
        if text.trim().is_empty() && clean_tokens.is_empty() {
            self.drafts.remove(session_id);
            self.draft_tokens.remove(session_id);
            self.updated_ms.remove(session_id);
        } else {
            self.drafts.insert(session_id.to_owned(), text);
            self.updated_ms
                .insert(session_id.to_owned(), spanbay_core::time::now_ms());
            if clean_tokens.is_empty() {
                self.draft_tokens.remove(session_id);
            } else {
                self.draft_tokens
                    .insert(session_id.to_owned(), clean_tokens);
            }
            self.evict_excess(Some(session_id));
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
        if self.preserve_unknown_version {
            return Ok(());
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::io(format!("serialize chat_drafts: {e}")))?;
        atomic_write_private(path, json.as_bytes())
    }
}

fn truncate_draft_text(text: &mut String) {
    if text.len() > MAX_CHAT_DRAFT_BYTES {
        let cut = text.floor_char_boundary(MAX_CHAT_DRAFT_BYTES);
        text.truncate(cut);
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
        if out.len() >= MAX_CHAT_DRAFT_TOKENS {
            break;
        }
        if tok.start >= last_end {
            last_end = tok.end;
            out.push(tok);
        }
    }
    out
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|error| AppError::io(format!("create {}: {error}", parent.display())))?;
    }
    spanbay_core::platform::write_atomic(path, bytes, true)
        .map_err(|error| AppError::io(format!("save {}: {error}", path.display())))
}

enum PersistCommand {
    Changed,
    Flush(Sender<()>),
    Shutdown,
}

enum PendingWrite {
    Ui(Arc<UiLocalState>),
    Drafts(Arc<ChatDraftsStore>),
}

#[derive(Default)]
struct PersistenceState {
    ui: Option<Arc<UiLocalState>>,
    drafts: Option<Arc<ChatDraftsStore>>,
    pending: BTreeMap<PathBuf, PendingWrite>,
}

fn flush_pending(state: &Mutex<PersistenceState>) {
    let writes = std::mem::take(&mut state.lock().unwrap_or_else(PoisonError::into_inner).pending);
    for (path, value) in writes {
        let result = match value {
            PendingWrite::Ui(ui) => ui.save(&path),
            PendingWrite::Drafts(drafts) => drafts.save(&path),
        };
        if let Err(error) = result {
            log_line(
                LogLevel::Warn,
                "persistence",
                &format!("failed to save {}: {error}", path.display()),
            );
        }
    }
}

/// Latest-wins file writes with immediate cached reads and an explicit durability barrier.
pub(crate) struct PersistenceWorker {
    state: Arc<Mutex<PersistenceState>>,
    tx: SyncSender<PersistCommand>,
    thread: Option<JoinHandle<()>>,
}

impl Default for PersistenceWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl PersistenceWorker {
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(PersistenceState::default()));
        let writer_state = Arc::clone(&state);
        let (tx, rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("spanbay-persistence".to_owned())
            .spawn(move || {
                while let Ok(command) = rx.recv() {
                    flush_pending(&writer_state);
                    match command {
                        PersistCommand::Changed => {}
                        PersistCommand::Flush(done) => {
                            let _ = done.send(());
                        }
                        PersistCommand::Shutdown => break,
                    }
                }
            })
            .map_err(|error| {
                log_line(
                    LogLevel::Warn,
                    "persistence",
                    &format!("background writer unavailable: {error}"),
                )
            })
            .ok();
        Self { state, tx, thread }
    }

    pub fn load_ui_state(&self, path: &Path) -> UiLocalState {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .ui
            .get_or_insert_with(|| Arc::new(UiLocalState::load_or_default(path)))
            .as_ref()
            .clone()
    }

    pub fn save_ui_state(&self, path: PathBuf, ui: &UiLocalState) {
        let mut ui = ui.clone();
        ui.enforce_bounds();
        let ui = Arc::new(ui);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.ui = Some(Arc::clone(&ui));
        state.pending.insert(path, PendingWrite::Ui(ui));
        drop(state);
        self.wake();
    }

    pub fn load_chat_drafts(&self, path: &Path) -> ChatDraftsStore {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .drafts
            .get_or_insert_with(|| Arc::new(ChatDraftsStore::load_or_default(path)))
            .as_ref()
            .clone()
    }

    pub fn save_chat_drafts(&self, path: PathBuf, drafts: &ChatDraftsStore) {
        let drafts = Arc::new(drafts.clone());
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.drafts = Some(Arc::clone(&drafts));
        if drafts.preserve_unknown_version {
            return;
        }
        state.pending.insert(path, PendingWrite::Drafts(drafts));
        drop(state);
        self.wake();
    }

    fn wake(&self) {
        // The queue holds only a wake-up; superseded JSON never accumulates behind slow disk I/O.
        if matches!(
            self.tx.try_send(PersistCommand::Changed),
            Err(TrySendError::Disconnected(_))
        ) {
            flush_pending(&self.state);
        }
    }

    /// Waits for pending atomic writes and fsync; I/O errors are logged.
    pub fn flush(&self) {
        let (done, finished) = mpsc::channel();
        if self.tx.send(PersistCommand::Flush(done)).is_ok() {
            let _ = finished.recv();
        } else {
            flush_pending(&self.state);
        }
    }
}

impl Drop for PersistenceWorker {
    fn drop(&mut self) {
        self.flush();
        let _ = self.tx.send(PersistCommand::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_ui_state_and_chat_drafts_atomically() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();

        let ui_path = dir.join("ui_state.json");
        let mut ui = UiLocalState {
            palette: PaletteId::Song,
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
    }

    #[test]
    fn ui_state_keeps_recent_frecency_and_backs_up_an_unreadable_file() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let ui_path = dir.join("ui_state.json");

        let mut ui = UiLocalState::default();
        let total = MAX_PALETTE_FRECENCY + 50;
        for n in 0..total {
            ui.palette_frecency
                .insert(format!("item-{n:04}"), (1, i64::try_from(n).unwrap()));
        }
        let worker = PersistenceWorker::new();
        worker.save_ui_state(ui_path.clone(), &ui);
        worker.flush();
        let loaded = UiLocalState::load_or_default(&ui_path);
        assert_eq!(loaded.palette_frecency.len(), MAX_PALETTE_FRECENCY);
        assert!(!loaded.palette_frecency.contains_key("item-0049"));
        assert!(loaded.palette_frecency.contains_key("item-0050"));
        assert!(
            loaded
                .palette_frecency
                .contains_key(&format!("item-{:04}", total - 1))
        );

        fs::write(&ui_path, "{ not json").unwrap();
        assert_eq!(
            UiLocalState::load_or_default(&ui_path),
            UiLocalState::default()
        );
        assert!(!ui_path.exists());
        assert_eq!(
            fs::read_to_string(dir.join("ui_state.json.corrupt")).unwrap(),
            "{ not json"
        );
    }

    #[test]
    fn migrates_legacy_palette_ids_without_dropping_ui_state() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let ui_path = dir.join("ui_state.json");

        for (legacy_id, expected) in [
            ("qin", PaletteId::Qin),
            ("graphite", PaletteId::Qin),
            ("han", PaletteId::Han),
            ("cinnabar", PaletteId::Han),
            ("tang", PaletteId::Tang),
            ("amber", PaletteId::Tang),
            ("song", PaletteId::Song),
            ("sage", PaletteId::Song),
            ("emerald", PaletteId::Song),
            ("celadon", PaletteId::Song),
            ("ming", PaletteId::Ming),
            ("slate", PaletteId::Ming),
            ("nord", PaletteId::Ming),
            ("ocean", PaletteId::Ming),
            ("violet", PaletteId::Ming),
            ("unknown_future_palette", PaletteId::Ming),
        ] {
            let raw = format!(
                r#"{{
                  "version": 1,
                  "palette": "{legacy_id}",
                  "accent": {{"kind": "preset", "value": "coral"}},
                  "syntax_theme": "git_hub",
                  "active_workspace_id": "ws_keep",
                  "sidebar_width": 264.0,
                  "open_request_tab_ids": ["req_1", "req_2"]
                }}"#
            );
            fs::write(&ui_path, raw).unwrap();
            let loaded = UiLocalState::load_or_default(&ui_path);
            assert_eq!(loaded.palette, expected, "legacy palette `{legacy_id}`");
            assert_eq!(
                loaded.accent,
                AccentChoice::Preset(crate::theme::AccentPreset::Coral),
                "user accent must be preserved on migration"
            );
            assert_eq!(loaded.syntax_theme, SyntaxThemeId::GitHub);
            assert_eq!(loaded.active_workspace_id.as_deref(), Some("ws_keep"));
            assert!((loaded.sidebar_width - 264.0).abs() < 1e-3);
        }
    }

    #[test]
    fn persistence_worker_coalesces_latest_wins_and_flushes_on_shutdown() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let ui_path = dir.join("ui_state.json");
        let draft_path = dir.join("chat_drafts.json");

        let worker = PersistenceWorker::new();
        for width in [200.0_f32, 220.0, 240.0, 268.0] {
            let ui = UiLocalState {
                sidebar_width: width,
                active_workspace_id: Some(format!("ws_{width}")),
                ..UiLocalState::default()
            };
            worker.save_ui_state(ui_path.clone(), &ui);
        }
        let mut drafts = ChatDraftsStore::default();
        drafts.set("s1", "first".into());
        worker.save_chat_drafts(draft_path.clone(), &drafts);
        drafts.set("s1", "latest".into());
        worker.save_chat_drafts(draft_path.clone(), &drafts);

        // In-memory read-after-write is immediate even before flush.
        assert_eq!(
            worker
                .load_ui_state(&ui_path)
                .active_workspace_id
                .as_deref(),
            Some("ws_268")
        );
        assert_eq!(
            worker.load_chat_drafts(&draft_path).get("s1"),
            Some("latest")
        );
        worker.flush();
        assert_eq!(
            ChatDraftsStore::load_or_default(&draft_path).get("s1"),
            Some("latest")
        );
        drafts.set("s1", "saved on quit".into());
        worker.save_chat_drafts(draft_path.clone(), &drafts);

        drop(worker);
        let disk_ui = UiLocalState::load_or_default(&ui_path);
        assert_eq!(disk_ui.active_workspace_id.as_deref(), Some("ws_268"));
        let disk_drafts = ChatDraftsStore::load_or_default(&draft_path);
        assert_eq!(disk_drafts.get("s1"), Some("saved on quit"));

        let future = r#"{"version":99,"drafts":{"s1":"future draft"}}"#;
        fs::write(&draft_path, future).unwrap();
        let mut drafts = ChatDraftsStore::load_or_default(&draft_path);
        drafts.set("s1", "local edit".into());
        let worker = PersistenceWorker::new();
        worker.save_chat_drafts(draft_path.clone(), &drafts);
        worker.flush();
        assert_eq!(fs::read_to_string(&draft_path).unwrap(), future);
        drop(worker);
    }
}

#[cfg(test)]
mod validation_tests {
    use super::*;

    #[test]
    fn chat_drafts_store_sanitizes_bad_tokens_per_draft_without_resetting_store() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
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
        let leftover_tmps: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty());
    }

    #[test]
    fn chat_drafts_store_ignores_unknown_version_without_clobbering_and_enforces_bounds() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join("chat_drafts.json");

        // Unknown version (compatible and incompatible schemas) must be ignored and never clobbered on save.
        for future_raw in [
            r#"{"version": 2, "drafts": {"s1": "future draft"}}"#,
            r#"{"version": 99, "drafts": ["v99-array-schema"]}"#,
        ] {
            fs::write(&path, future_raw).unwrap();
            let mut loaded = ChatDraftsStore::load_or_default(&path);
            assert!(loaded.get("s1").is_none());
            assert!(loaded.drafts.is_empty());
            loaded.set("s_new", "local edit".into());
            loaded.save(&path).unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                future_raw,
                "saving after loading an unknown schema version must not clobber the file"
            );
        }

        let mut drafts = ChatDraftsStore::default();
        drafts.set("__new__", "unfinished new chat".into());
        for i in 0..MAX_CHAT_DRAFTS {
            drafts.set(&format!("sess-{i:04}"), format!("draft {i}"));
        }
        assert_eq!(drafts.get("__new__"), Some("unfinished new chat"));
        // Enforce draft count cap (retaining newly set draft), per-draft byte cap (UTF-8 safe), and token cap.
        let mut store = ChatDraftsStore::default();
        for i in 0..(MAX_CHAT_DRAFTS + 25) {
            store.set(&format!("sess-{i:04}"), format!("draft {i}"));
        }
        assert_eq!(store.drafts.len(), MAX_CHAT_DRAFTS);
        assert_eq!(
            store.get(&format!("sess-{:04}", MAX_CHAT_DRAFTS + 24)),
            Some(format!("draft {}", MAX_CHAT_DRAFTS + 24).as_str())
        );

        // Multi-byte UTF-8 truncation at MAX_CHAT_DRAFT_BYTES.
        let huge = "中".repeat(MAX_CHAT_DRAFT_BYTES / 3 + 50);
        assert!(huge.len() > MAX_CHAT_DRAFT_BYTES);
        store.set("sess-huge", huge);
        let stored = store.get("sess-huge").expect("truncated draft stored");
        assert!(stored.len() <= MAX_CHAT_DRAFT_BYTES);
        assert!(stored.ends_with('中'));

        // Token count cap per draft.
        let mut tok_text = String::new();
        let mut many_tokens = Vec::new();
        for i in 0..(MAX_CHAT_DRAFT_TOKENS + 15) {
            let start = tok_text.len();
            let raw = format!("@f{i}");
            tok_text.push_str(&raw);
            let end = tok_text.len();
            tok_text.push(' ');
            many_tokens.push(PersistedDraftToken {
                start,
                end,
                id: format!("id-{i}"),
                text: raw,
                label: format!("f{i}"),
            });
        }
        store.set_with_tokens("sess-toks", tok_text, many_tokens);
        assert_eq!(store.get_tokens("sess-toks").len(), MAX_CHAT_DRAFT_TOKENS);
    }

    #[test]
    fn chat_drafts_store_backs_up_corrupt_json_and_preserves_updated_ms_on_salvage() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let path = dir.join("chat_drafts.json");
        let corrupt = dir.join("chat_drafts.json.corrupt");

        // 1. Invalid JSON is moved to `.corrupt`.
        fs::write(&path, "{not-valid-json").unwrap();
        let loaded = ChatDraftsStore::load_or_default(&path);
        assert!(loaded.drafts.is_empty());
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&corrupt).unwrap(), "{not-valid-json");

        // 2. Partial salvage preserves `updated_ms` so eviction order remains deterministic.
        let partial = r#"{
            "version": 1,
            "drafts": {
                "s_old": "old draft",
                "s_recent": "recent draft"
            },
            "draft_tokens": {
                "s_recent": [{ "not_a_token": true }]
            },
            "updated_ms": {
                "s_old": 1000,
                "s_recent": 9999999999999
            }
        }"#;
        fs::write(&path, partial).unwrap();
        let salvaged = ChatDraftsStore::load_or_default(&path);
        assert_eq!(salvaged.updated_ms.get("s_old"), Some(&1000));
        assert_eq!(
            salvaged.updated_ms.get("s_recent"),
            Some(&9_999_999_999_999)
        );
    }
}
