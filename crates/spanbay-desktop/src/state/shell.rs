//! Shell navigation, settings taxonomy (all 20 pages), shell-level utility overlays
//! (Import/Export modal & Diagnostics slide-over), toast notifications, and shell-level ViewModel.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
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

    /// Sidebar 1..=9 digit binding matching visual sidebar order (`Usage` #10 is unassigned by
    /// default so `⌘0` stays Zoom Reset and Linux avoids `Ctrl+Shift+U` IBus conflicts).
    #[must_use]
    pub const fn shortcut_digit(self) -> Option<u8> {
        match self {
            Self::Requests => Some(1),
            Self::Mock => Some(2),
            Self::Flows => Some(3),
            Self::History => Some(4),
            Self::Environments => Some(5),
            Self::Chat => Some(6),
            Self::Runs => Some(7),
            Self::Providers => Some(8),
            Self::Gateway => Some(9),
            Self::Usage | Self::Settings => None,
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

    /// Registry-derived default shortcut label for the current host platform.
    #[must_use]
    pub fn shortcut_label(self) -> Option<String> {
        let empty = BTreeMap::new();
        self.shortcut_label_for(&empty, ShortcutOs::current())
    }

    #[must_use]
    pub const fn from_digit(digit: u8) -> Option<Self> {
        match digit {
            1 => Some(Self::Requests),
            2 => Some(Self::Mock),
            3 => Some(Self::Flows),
            4 => Some(Self::History),
            5 => Some(Self::Environments),
            6 => Some(Self::Chat),
            7 => Some(Self::Runs),
            8 => Some(Self::Providers),
            9 => Some(Self::Gateway),
            _ => None,
        }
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
/// `Globals`, `Cookies`, `TLS Certificates`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnvironmentResourceTarget {
    GlobalProfiles,
    GlobalVault,
    Globals,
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
    Diagnostics,
}

impl UtilityDialog {
    pub const ALL: [Self; 2] = [Self::ImportExport, Self::Diagnostics];

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::ImportExport => sh.util_import_export(),
            Self::Diagnostics => sh.util_console(),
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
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
    Routing,
    Catalog,
    Usage,
    Advanced,
    About,
}

impl SettingsSection {
    pub const ALL: [Self; 20] = [
        Self::General,
        Self::Appearance,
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
        Self::Routing,
        Self::Catalog,
        Self::Usage,
        Self::Advanced,
        Self::About,
    ];

    #[must_use]
    pub const fn group(self) -> SettingsGroup {
        match self {
            Self::General | Self::Appearance | Self::Shortcuts => SettingsGroup::General,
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
            Self::Routing | Self::Catalog | Self::Usage => SettingsGroup::Models,
            Self::Advanced | Self::About => SettingsGroup::System,
        }
    }

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::General => sh.settings_section_general(),
            Self::Appearance => sh.settings_section_appearance(),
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
            Self::Routing => sh.settings_section_routing(),
            Self::Catalog => sh.settings_section_catalog(),
            Self::Usage => sh.settings_section_usage(),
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
        let active_workspace_id = ui
            .active_workspace_id
            .as_ref()
            .filter(|id| workspaces.iter().any(|w| w.id.as_str() == id.as_str()))
            .cloned()
            .or_else(|| workspaces.first().map(|w| w.id.as_str().to_owned()));

        let prev = if ui.active_module == NavModule::Settings {
            NavModule::Requests
        } else {
            ui.active_module
        };

        let active_environment_id = active_workspace_id
            .as_deref()
            .and_then(|wid| ui.active_environment_for(wid));

        Self {
            active_module: ui.active_module,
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
        self.nav_back.push(self.active_module);
        if self.nav_back.len() > 32 {
            self.nav_back.remove(0);
        }
        self.nav_forward.clear();
        self.active_module = module;
    }

    pub fn leave_settings(&mut self) {
        if self.active_module == NavModule::Settings {
            self.active_module = self.previous_non_settings_module;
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
        self.nav_back.push(self.active_module);
        if next == NavModule::Settings && self.active_module != NavModule::Settings {
            self.previous_non_settings_module = self.active_module;
        }
        self.active_module = next;
        Some(next)
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.active_module == NavModule::Settings || !self.nav_back.is_empty()
    }

    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        !self.nav_forward.is_empty()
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
    fn module_digits_match_sidebar_order_and_leave_usage_unassigned() {
        let sidebar: Vec<NavModule> = NavModule::WORKSPACE_MODULES
            .into_iter()
            .chain(NavModule::AI_MODULES)
            .collect();
        for (idx, module) in sidebar.iter().take(9).enumerate() {
            let digit = (idx + 1) as u8;
            assert_eq!(module.shortcut_digit(), Some(digit));
            assert_eq!(NavModule::from_digit(digit), Some(*module));
        }
        assert_eq!(NavModule::Runs.shortcut_digit(), Some(7));
        assert_eq!(NavModule::Providers.shortcut_digit(), Some(8));
        assert_eq!(NavModule::Gateway.shortcut_digit(), Some(9));
        assert_eq!(NavModule::Usage.shortcut_digit(), None);
        assert_eq!(
            NavModule::Usage.shortcut_label_for(&BTreeMap::new(), ShortcutOs::Mac),
            None
        );
    }

    #[test]
    fn back_and_forward_navigation_history_tracks_module_transitions() {
        let mut shell = ShellState::new(&UiLocalState::default(), Settings::default(), vec![]);
        assert!(!shell.can_go_back());
        shell.navigate(NavModule::Chat);
        shell.navigate(NavModule::Runs);
        assert!(shell.can_go_back());
        assert_eq!(shell.navigate_back(), Some(NavModule::Chat));
        assert_eq!(shell.navigate_back(), Some(NavModule::Requests));
        assert_eq!(shell.navigate_back(), None);
        assert!(shell.can_go_forward());
        assert_eq!(shell.navigate_forward(), Some(NavModule::Chat));
        // Navigating to a new destination clears forward history.
        shell.navigate(NavModule::Providers);
        assert!(!shell.can_go_forward());
    }

    #[test]
    fn exposes_all_20_settings_sections_and_10_modules() {
        assert_eq!(NavModule::ALL.len(), 11);
        assert_eq!(SettingsSection::ALL.len(), 20);
        assert_eq!(UtilityDialog::ALL.len(), 2);
    }
}
