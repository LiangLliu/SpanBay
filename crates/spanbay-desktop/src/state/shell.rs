//! Shell navigation, settings taxonomy (all 20 pages), shell-level utility overlay
//! (Import/Export modal), toast notifications, and shell-level ViewModel.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use spanbay_core::{
    agent::attention::AgentAttention,
    app::RunningWork,
    model::{
        Workspace,
        settings::{Language, Settings},
    },
};

use crate::i18n::tr;
use crate::persistence::UiLocalState;
use crate::shortcuts::{ShortcutOs, contexts, shortcut_label};
use crate::theme::{AccentChoice, PaletteId, SyntaxThemeId, ThemePreferences};

/// Sidebar navigation group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavGroup {
    Workspace,
    AiShared,
    Footer,
}

/// All 11 top-level navigation modules of SpanBay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NavModule {
    #[default]
    Requests,
    Mock,
    Flows,
    History,
    Environments,
    Chat,
    Runs,
    Providers,
    Gateway,
    Usage,
    Settings,
}

impl NavModule {
    /// Workspace-scoped API workbench modules (top sidebar section).
    pub const WORKSPACE_MODULES: [Self; 5] = [
        Self::Requests,
        Self::Mock,
        Self::Flows,
        Self::History,
        Self::Environments,
    ];

    /// Shared AI workbench modules (middle sidebar section).
    pub const AI_MODULES: [Self; 5] = [
        Self::Chat,
        Self::Runs,
        Self::Providers,
        Self::Gateway,
        Self::Usage,
    ];

    pub const ALL: [Self; 11] = [
        Self::Requests,
        Self::Mock,
        Self::Flows,
        Self::History,
        Self::Environments,
        Self::Chat,
        Self::Runs,
        Self::Providers,
        Self::Gateway,
        Self::Usage,
        Self::Settings,
    ];

    #[must_use]
    pub const fn group(self) -> NavGroup {
        match self {
            Self::Requests | Self::Mock | Self::Flows | Self::History | Self::Environments => {
                NavGroup::Workspace
            }
            Self::Chat | Self::Runs | Self::Providers | Self::Gateway | Self::Usage => {
                NavGroup::AiShared
            }
            Self::Settings => NavGroup::Footer,
        }
    }

    #[must_use]
    pub const fn id_slug(self) -> &'static str {
        match self {
            Self::Requests => "requests",
            Self::Mock => "mock",
            Self::Flows => "flows",
            Self::History => "history",
            Self::Environments => "environments",
            Self::Chat => "chat",
            Self::Runs => "runs",
            Self::Providers => "providers",
            Self::Gateway => "gateway",
            Self::Usage => "usage",
            Self::Settings => "settings",
        }
    }

    /// Canonical shortcut spec ID for navigating to this module.
    #[must_use]
    pub const fn shortcut_id(self) -> &'static str {
        match self {
            Self::Requests => "nav.1",
            Self::Mock => "nav.2",
            Self::Flows => "nav.3",
            Self::History => "nav.4",
            Self::Environments => "nav.5",
            Self::Chat => "nav.6",
            Self::Runs => "nav.7",
            Self::Providers => "nav.8",
            Self::Gateway => "nav.9",
            Self::Usage => "nav.usage",
            Self::Settings => "app.settings",
        }
    }

    /// Canonical GPUI `key_context` name mounted on this module's root view.
    #[must_use]
    pub const fn key_context(self) -> &'static str {
        match self {
            Self::Requests => contexts::REQUESTS,
            Self::Mock => contexts::MOCK,
            Self::Flows => contexts::FLOWS,
            Self::History => contexts::HISTORY,
            Self::Environments => contexts::ENVIRONMENTS,
            Self::Chat => contexts::CHAT,
            Self::Runs => contexts::RUNS,
            Self::Providers => contexts::PROVIDERS,
            Self::Gateway => contexts::GATEWAY,
            Self::Usage => contexts::USAGE,
            Self::Settings => contexts::SETTINGS,
        }
    }

    /// Registry-derived shortcut label honoring live user overrides and target platform.
    #[must_use]
    pub fn shortcut_label_for(
        self,
        overrides: &BTreeMap<String, String>,
        os: ShortcutOs,
    ) -> Option<String> {
        shortcut_label(self.shortcut_id(), overrides, os)
    }

    /// Localized module label sourced from `locales/shell/`.
    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::Requests => sh.nav_requests(),
            Self::Mock => sh.nav_mock_short(),
            Self::Flows => sh.nav_flows(),
            Self::History => sh.nav_history(),
            Self::Environments => sh.nav_environments(),
            Self::Chat => sh.nav_chat(),
            Self::Runs => sh.nav_runs(),
            Self::Providers => sh.nav_providers(),
            Self::Gateway => sh.nav_gateway(),
            Self::Usage => sh.nav_usage_short(),
            Self::Settings => sh.nav_settings(),
        }
    }
}

/// Deep-link target tabs inside the Environments module (`GlobalProfiles`, `GlobalVault`,
/// `Cookies`, `TLS Certificates`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnvironmentResourceTarget {
    GlobalProfiles,
    GlobalVault,
    Cookies,
    Certificates,
}

/// Focused shell-level utility overlays outside the 10 primary navigation modules.
///
/// Cookies, TLS Certificates, Folder Sync, and Collection Runner live exclusively in their
/// canonical modules (`Environments`, `Settings › Data & Sync`, `Requests`) and are reached
/// via direct `⌘K` deep links rather than duplicate utility tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UtilityDialog {
    ImportExport,
}

impl UtilityDialog {
    pub const ALL: [Self; 1] = [Self::ImportExport];

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::ImportExport => sh.util_import_export(),
        }
    }
}

/// Settings navigation category group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsGroup {
    General,
    RequestsAndData,
    Agent,
    Models,
    System,
}

impl SettingsGroup {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::RequestsAndData,
        Self::Agent,
        Self::Models,
        Self::System,
    ];

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::General => sh.settings_group_general(),
            Self::RequestsAndData => sh.settings_group_requests_and_data(),
            Self::Agent => sh.settings_group_agent(),
            Self::Models => sh.settings_group_models(),
            Self::System => sh.settings_group_system(),
        }
    }
}

/// All 20 Settings pages in SpanBay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
    Editor,
    Shortcuts,
    Requests,
    Network,
    Mock,
    Data,
    Agent,
    Personalization,
    Memory,
    Subagents,
    Tools,
    Permissions,
    Mcp,
    Skills,
    Catalog,
    Routing,
    Advanced,
    About,
}

impl<'de> Deserialize<'de> for SettingsSection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let mapped = match raw.as_str() {
            "general" => Self::General,
            "appearance" => Self::Appearance,
            "editor" => Self::Editor,
            "shortcuts" => Self::Shortcuts,
            "requests" => Self::Requests,
            "network" => Self::Network,
            "mock" => Self::Mock,
            "data" | "usage" => Self::Data,
            "agent" => Self::Agent,
            "personalization" => Self::Personalization,
            "memory" => Self::Memory,
            "subagents" => Self::Subagents,
            "tools" => Self::Tools,
            "permissions" => Self::Permissions,
            "mcp" => Self::Mcp,
            "skills" => Self::Skills,
            "catalog" => Self::Catalog,
            "routing" => Self::Routing,
            "advanced" => Self::Advanced,
            "about" => Self::About,
            _ => Self::Data,
        };
        Ok(mapped)
    }
}

impl SettingsSection {
    pub const ALL: [Self; 20] = [
        Self::General,
        Self::Appearance,
        Self::Editor,
        Self::Shortcuts,
        Self::Requests,
        Self::Network,
        Self::Mock,
        Self::Data,
        Self::Agent,
        Self::Personalization,
        Self::Memory,
        Self::Subagents,
        Self::Tools,
        Self::Permissions,
        Self::Mcp,
        Self::Skills,
        Self::Catalog,
        Self::Routing,
        Self::Advanced,
        Self::About,
    ];

    #[must_use]
    pub const fn group(self) -> SettingsGroup {
        match self {
            Self::General | Self::Appearance | Self::Editor | Self::Shortcuts => {
                SettingsGroup::General
            }
            Self::Requests | Self::Network | Self::Mock | Self::Data => {
                SettingsGroup::RequestsAndData
            }
            Self::Agent
            | Self::Personalization
            | Self::Memory
            | Self::Subagents
            | Self::Tools
            | Self::Permissions
            | Self::Mcp
            | Self::Skills => SettingsGroup::Agent,
            Self::Catalog | Self::Routing => SettingsGroup::Models,
            Self::Advanced | Self::About => SettingsGroup::System,
        }
    }

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::General => sh.settings_section_general(),
            Self::Appearance => sh.settings_section_appearance(),
            Self::Editor => sh.settings_section_editor(),
            Self::Shortcuts => sh.settings_section_shortcuts(),
            Self::Requests => sh.settings_section_requests(),
            Self::Network => sh.settings_section_network(),
            Self::Mock => sh.settings_section_mock(),
            Self::Data => sh.settings_section_data(),
            Self::Agent => sh.settings_section_agent(),
            Self::Personalization => sh.settings_section_personalization(),
            Self::Memory => sh.settings_section_memory(),
            Self::Subagents => sh.settings_section_subagents(),
            Self::Tools => sh.settings_section_tools(),
            Self::Permissions => sh.settings_section_permissions(),
            Self::Mcp => sh.settings_section_mcp(),
            Self::Skills => sh.settings_section_skills(),
            Self::Catalog => sh.settings_section_catalog(),
            Self::Routing => sh.settings_section_routing(),
            Self::Advanced => sh.settings_section_advanced(),
            Self::About => sh.settings_section_about(),
        }
    }
}

/// Toast severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

/// Ephemeral feedback toast shown by the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastMessage {
    pub id: u64,
    pub kind: ToastKind,
    pub title: String,
    pub detail: Option<String>,
}

/// Headless shell ViewModel holding cross-module navigation, workspace, and status state.
#[derive(Debug, Clone)]
pub struct ShellState {
    pub active_module: NavModule,
    pub previous_non_settings_module: NavModule,
    pub active_settings_section: SettingsSection,
    pub palette: PaletteId,
    pub accent: AccentChoice,
    pub syntax_theme: SyntaxThemeId,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub workspaces: Vec<Workspace>,
    pub active_workspace_id: Option<String>,
    pub active_environment_id: Option<String>,
    pub settings: Settings,
    pub attention: AgentAttention,
    pub running_work: RunningWork,
    pub gateway_port: Option<u16>,
    pub startup_notices: Vec<String>,
    pub palette_open: bool,
    pub shortcuts_overlay_open: bool,
    pub active_utility: Option<UtilityDialog>,
    pub toasts: Vec<ToastMessage>,
    nav_back: Vec<NavModule>,
    nav_forward: Vec<NavModule>,
    next_toast_id: u64,
}

impl ShellState {
    #[must_use]
    pub fn new(ui: &UiLocalState, settings: Settings, workspaces: Vec<Workspace>) -> Self {
        // `general.restore_session` off: start from the default workspace, module and
        // environment; layout and theme preferences still come from `ui`.
        let fresh;
        let session = if settings.general.restore_session {
            ui
        } else {
            fresh = UiLocalState::default();
            &fresh
        };
        let active_workspace_id = session
            .active_workspace_id
            .as_ref()
            .filter(|id| workspaces.iter().any(|w| w.id.as_str() == id.as_str()))
            .cloned()
            .or_else(|| workspaces.first().map(|w| w.id.as_str().to_owned()));

        let prev = if session.active_module == NavModule::Settings {
            NavModule::Requests
        } else {
            session.active_module
        };

        let active_environment_id = active_workspace_id
            .as_deref()
            .and_then(|wid| session.active_environment_for(wid));

        Self {
            active_module: session.active_module,
            previous_non_settings_module: prev,
            active_settings_section: ui.active_settings_section,
            palette: ui.palette,
            accent: ui.accent,
            syntax_theme: ui.syntax_theme,
            sidebar_collapsed: ui.sidebar_collapsed,
            sidebar_width: ui.sidebar_width.clamp(180.0, 320.0),
            workspaces,
            active_workspace_id,
            active_environment_id,
            settings,
            attention: AgentAttention::default(),
            running_work: RunningWork::default(),
            gateway_port: None,
            startup_notices: Vec::new(),
            palette_open: false,
            shortcuts_overlay_open: false,
            active_utility: None,
            toasts: Vec::new(),
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            next_toast_id: 1,
        }
    }

    pub fn navigate(&mut self, module: NavModule) {
        if module == self.active_module {
            return;
        }
        if module == NavModule::Settings && self.active_module != NavModule::Settings {
            self.previous_non_settings_module = self.active_module;
        }
        self.push_back_history();
        self.nav_forward.clear();
        self.active_module = module;
    }

    /// Records the current module as a back step, keeping the 32 most recent.
    fn push_back_history(&mut self) {
        self.nav_back.push(self.active_module);
        if self.nav_back.len() > 32 {
            self.nav_back.remove(0);
        }
    }

    pub fn leave_settings(&mut self) {
        if self.active_module == NavModule::Settings {
            self.active_module = self.previous_non_settings_module;
            // Entering Settings recorded this module as a back step; landing on it again must not
            // leave a back step that goes nowhere.
            if self.nav_back.last() == Some(&self.active_module) {
                self.nav_back.pop();
            }
        }
    }

    /// Toggles Settings (`⌘,` / `Ctrl+,`): enters Settings, or returns to the previous module
    /// when already viewing Settings.
    pub fn toggle_settings(&mut self) -> NavModule {
        if self.active_module == NavModule::Settings {
            self.leave_settings();
        } else {
            self.navigate(NavModule::Settings);
        }
        self.active_module
    }

    /// Steps backward in module navigation history (`⌘[` on macOS / `Alt+Left` on Linux).
    pub fn navigate_back(&mut self) -> Option<NavModule> {
        if self.active_module == NavModule::Settings {
            self.leave_settings();
            return Some(self.active_module);
        }
        let prev = self.nav_back.pop()?;
        self.nav_forward.push(self.active_module);
        self.active_module = prev;
        Some(prev)
    }

    /// Steps forward in module navigation history (`⌘]` on macOS / `Alt+Right` on Linux).
    pub fn navigate_forward(&mut self) -> Option<NavModule> {
        let next = self.nav_forward.pop()?;
        self.push_back_history();
        if next == NavModule::Settings && self.active_module != NavModule::Settings {
            self.previous_non_settings_module = self.active_module;
        }
        self.active_module = next;
        Some(next)
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
    }

    pub fn push_toast(
        &mut self,
        kind: ToastKind,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.saturating_add(1);
        self.toasts.push(ToastMessage {
            id,
            kind,
            title: title.into(),
            detail,
        });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
        id
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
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

    /// Exports persistent fields back into [`UiLocalState`] for atomic disk save.
    pub fn sync_to_local(&self, local: &mut UiLocalState) {
        local.palette = self.palette;
        local.accent = self.accent;
        local.syntax_theme = self.syntax_theme;
        local.active_module = self.active_module;
        local.active_settings_section = self.active_settings_section;
        local.sidebar_collapsed = self.sidebar_collapsed;
        local.sidebar_width = self.sidebar_width;
        local.active_workspace_id = self.active_workspace_id.clone();
        local.active_environment_id = self.active_environment_id.clone();
        // Forget environments of deleted workspaces (an empty list means none were loaded).
        if !self.workspaces.is_empty() {
            local.active_environment_by_workspace.retain(|wid, _| {
                self.workspaces
                    .iter()
                    .any(|w| w.id.as_str() == wid.as_str())
            });
        }
        if let Some(wid) = &self.active_workspace_id {
            local.set_active_environment_for(wid, self.active_environment_id.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_navigation_and_toggle_remember_previous_module() {
        let mut shell = ShellState::new(&UiLocalState::default(), Settings::default(), vec![]);
        shell.navigate(NavModule::Flows);
        assert_eq!(shell.toggle_settings(), NavModule::Settings);
        assert_eq!(shell.active_module, NavModule::Settings);
        assert_eq!(shell.toggle_settings(), NavModule::Flows);
        assert_eq!(shell.active_module, NavModule::Flows);
    }

    #[test]
    fn going_back_out_of_settings_leaves_no_dead_back_step() {
        let mut shell = ShellState::new(&UiLocalState::default(), Settings::default(), vec![]);
        shell.navigate(NavModule::Flows);
        shell.navigate(NavModule::Settings);
        assert_eq!(shell.navigate_back(), Some(NavModule::Flows));
        assert_eq!(shell.navigate_back(), Some(NavModule::Requests));
    }

    #[test]
    fn usage_module_has_no_default_shortcut_label() {
        assert_eq!(
            NavModule::Usage.shortcut_label_for(&BTreeMap::new(), ShortcutOs::Mac),
            None
        );
    }

    #[test]
    fn back_and_forward_navigation_history_tracks_module_transitions() {
        let mut shell = ShellState::new(&UiLocalState::default(), Settings::default(), vec![]);
        assert_eq!(shell.navigate_back(), None);
        shell.navigate(NavModule::Chat);
        shell.navigate(NavModule::Runs);
        assert_eq!(shell.navigate_back(), Some(NavModule::Chat));
        assert_eq!(shell.navigate_back(), Some(NavModule::Requests));
        assert_eq!(shell.navigate_back(), None);
        assert_eq!(shell.navigate_forward(), Some(NavModule::Chat));
        // Navigating to a new destination clears forward history.
        shell.navigate(NavModule::Providers);
        assert_eq!(shell.navigate_forward(), None);
    }

    #[test]
    fn restore_session_off_starts_at_defaults_but_keeps_layout_preferences() {
        let workspaces = vec![
            Workspace::new("ws_first", "First").expect("workspace"),
            Workspace::new("ws_last", "Last").expect("workspace"),
        ];
        let mut ui = UiLocalState {
            active_module: NavModule::Flows,
            active_workspace_id: Some("ws_last".to_owned()),
            sidebar_collapsed: true,
            sidebar_width: 300.0,
            ..UiLocalState::default()
        };
        ui.set_active_environment_for("ws_last", Some("env_last".to_owned()));
        ui.set_active_environment_for("ws_first", Some("env_first".to_owned()));

        let restored = ShellState::new(&ui, Settings::default(), workspaces.clone());
        assert_eq!(restored.active_module, NavModule::Flows);
        assert_eq!(restored.active_workspace_id.as_deref(), Some("ws_last"));
        assert_eq!(restored.active_environment_id.as_deref(), Some("env_last"));

        let mut settings = Settings::default();
        settings.general.restore_session = false;
        let fresh = ShellState::new(&ui, settings, workspaces);
        assert_eq!(fresh.active_module, NavModule::Requests);
        assert_eq!(fresh.previous_non_settings_module, NavModule::Requests);
        assert_eq!(fresh.active_workspace_id.as_deref(), Some("ws_first"));
        assert_eq!(fresh.active_environment_id, None);
        assert!(fresh.sidebar_collapsed);
        assert!((fresh.sidebar_width - 300.0).abs() < 1e-3);
    }

    #[test]
    fn persisted_removed_settings_sections_redirect_to_data() {
        for section in SettingsSection::ALL {
            let encoded = serde_json::to_string(&section).expect("serialize section");
            let decoded: SettingsSection =
                serde_json::from_str(&encoded).expect("round-trip section");
            assert_eq!(decoded, section);
        }
        let legacy_usage: SettingsSection =
            serde_json::from_str("\"usage\"").expect("deserialize retired usage section");
        assert_eq!(legacy_usage, SettingsSection::Data);

        let unknown_removed: SettingsSection =
            serde_json::from_str("\"retired_unknown_page\"").expect("deserialize removed section");
        assert_eq!(unknown_removed, SettingsSection::Data);

        let state: UiLocalState = serde_json::from_str(r#"{"active_settings_section":"usage"}"#)
            .expect("deserialize legacy ui_state");
        assert_eq!(state.active_settings_section, SettingsSection::Data);
    }
}
