//! UI-framework-agnostic canonical keyboard shortcut registry, cross-platform formatter,
//! legacy override normalization, OS-reserved denylist, and scope-aware conflict detection.
//!
//! Single source of truth consumed by:
//! - GPUI keybinding & native menu registration (`spanbay-gpui::app::actions`),
//! - Command Palette shortcut chips (`state::palette`),
//! - Navigation labels (`state::shell::NavModule`),
//! - Settings › Shortcuts validation & display, and
//! - The `⌘/` (`Ctrl+/`) keyboard shortcuts cheatsheet overlay.

use std::collections::BTreeMap;

use spanbay_core::model::settings::Language;

use crate::i18n::{Settings as SettingsTr, tr};

/// Target host operating system for platform-specific keystroke resolution and display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutOs {
    Mac,
    Linux,
    Windows,
}

impl ShortcutOs {
    /// Returns the compile-time host OS.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    #[must_use]
    pub const fn is_mac(self) -> bool {
        matches!(self, Self::Mac)
    }
}

/// Canonical GPUI `key_context` identifiers and context predicates.
///
/// Every view and overlay attaches these constants via `.key_context(...)` so bindings never rely
/// on `context = None` (which in GPUI matches at the deepest tree level and preempts `Input`).
pub mod contexts {
    // ── Root & overlay identifiers ──
    pub const ROOT: &str = "SpanBay";
    pub const MODAL_OVERLAY: &str = "ModalOverlay";
    pub const COMMAND_PALETTE: &str = "CommandPalette";
    pub const SHORTCUTS_OVERLAY: &str = "ShortcutsOverlay";
    pub const SHORTCUT_RECORDER: &str = "ShortcutRecorder";
    pub const APP_MODAL: &str = "AppModal";

    // ── Module identifiers ──
    pub const REQUESTS: &str = "Requests";
    pub const MOCK: &str = "Mock";
    pub const FLOWS: &str = "Flows";
    pub const HISTORY: &str = "History";
    pub const ENVIRONMENTS: &str = "Environments";
    pub const CHAT: &str = "Chat";
    pub const RUNS: &str = "Runs";
    pub const PROVIDERS: &str = "Providers";
    pub const GATEWAY: &str = "Gateway";
    pub const USAGE: &str = "Usage";
    pub const SETTINGS: &str = "Settings";

    // ── Panel / card identifiers (consumed by W2/W3) ──
    pub const CHAT_COMPOSER: &str = "ChatComposer";
    pub const COMPOSER_POPUP: &str = "composer_popup";
    pub const CHAT_APPROVAL_CARD: &str = "ChatApprovalCard";
    pub const CHAT_GATE_CARD: &str = "ChatGateCard";
    pub const SIDEBAR_LIST: &str = "SidebarList";

    // ── Composite `.key_context(...)` strings for overlays ──
    pub const PALETTE_OVERLAY: &str = "CommandPalette ModalOverlay";
    pub const SHORTCUTS_MODAL_OVERLAY: &str = "ShortcutsOverlay ModalOverlay";
    pub const RECORDER_OVERLAY: &str = "ShortcutRecorder ModalOverlay";
    pub const APP_MODAL_OVERLAY: &str = "AppModal ModalOverlay";

    // ── KeyBindingContextPredicate expressions ──
    pub const PRED_GLOBAL: &str = "SpanBay";
    pub const PRED_GLOBAL_MAC: &str = "SpanBay && os == macos";
    pub const PRED_GLOBAL_NO_RECORDER: &str = "SpanBay && !ShortcutRecorder";
    pub const PRED_GLOBAL_NO_MODAL: &str = "SpanBay && !ModalOverlay";
    pub const PRED_REQUESTS: &str = "Requests && !ModalOverlay";
    pub const PRED_CHAT: &str = "Chat && !ModalOverlay";
    pub const PRED_CHAT_COMPOSER: &str = "ChatComposer && !ModalOverlay";
    pub const PRED_REQUESTS_OR_CHAT: &str = "(Requests || Chat) && !ModalOverlay";
    pub const PRED_RUN_PRIMARY: &str = "(Requests || Flows) && !ModalOverlay";
    pub const PRED_RUN_STOP: &str = "(Requests || Flows || Chat) && !ModalOverlay";
    pub const PRED_DUPLICATE: &str =
        "(Requests || Mock || Flows || Environments) && !ModalOverlay && !Input";
    pub const PRED_RENAME: &str =
        "(Requests || Mock || Flows || Chat || Environments) && !ModalOverlay && !Input";
}

/// Logical grouping shown in Settings › Shortcuts and the `⌘/` cheatsheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutCategory {
    Global,
    Navigation,
    Editing,
    Requests,
    Chat,
}

impl ShortcutCategory {
    pub const ALL: [Self; 5] = [
        Self::Global,
        Self::Navigation,
        Self::Editing,
        Self::Requests,
        Self::Chat,
    ];

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let s = tr(lang).settings();
        match self {
            Self::Global => s.shortcut_cat_global(),
            Self::Navigation => s.shortcut_cat_navigation(),
            Self::Editing => s.shortcut_cat_editing(),
            Self::Requests => s.shortcut_cat_requests(),
            Self::Chat => s.shortcut_cat_chat(),
        }
    }
}

/// Coarse scope classification used for deterministic conflict detection across contexts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutScope {
    Global,
    Requests,
    Chat,
    RequestsOrChat,
    RequestsOrFlows,
    StopModules,
    DuplicateModules,
    RenameModules,
}

impl ShortcutScope {
    /// Bitmask over the 11 top-level modules (`bit 0..=10` matching `NavModule::ALL`).
    const fn module_mask(self) -> u16 {
        const REQ: u16 = 1 << 0;
        const MOCK: u16 = 1 << 1;
        const FLOWS: u16 = 1 << 2;
        const HIST: u16 = 1 << 3;
        const ENV: u16 = 1 << 4;
        const CHAT: u16 = 1 << 5;
        const RUNS: u16 = 1 << 6;
        const PROV: u16 = 1 << 7;
        const GW: u16 = 1 << 8;
        const USAGE: u16 = 1 << 9;
        const SET: u16 = 1 << 10;
        const ALL: u16 = REQ | MOCK | FLOWS | HIST | ENV | CHAT | RUNS | PROV | GW | USAGE | SET;

        match self {
            Self::Global => ALL,
            Self::Requests => REQ,
            Self::Chat => CHAT,
            Self::RequestsOrChat => REQ | CHAT,
            Self::RequestsOrFlows => REQ | FLOWS,
            Self::StopModules => REQ | FLOWS | CHAT,
            Self::DuplicateModules => REQ | MOCK | FLOWS | ENV,
            Self::RenameModules => REQ | MOCK | FLOWS | CHAT | ENV,
        }
    }

    /// Returns `true` when two scopes can be active simultaneously in at least one module.
    #[must_use]
    pub const fn overlaps(self, other: Self) -> bool {
        (self.module_mask() & other.module_mask()) != 0
    }

    /// Compact localized scope pill label shown in Settings › Shortcuts.
    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let s = tr(lang).settings();
        match self {
            Self::Global => s.shortcut_scope_global(),
            Self::Requests => s.shortcut_scope_requests(),
            Self::Chat => s.shortcut_scope_chat(),
            Self::RequestsOrChat => s.shortcut_scope_requests_chat(),
            Self::RequestsOrFlows => s.shortcut_scope_requests_flows(),
            Self::StopModules => s.shortcut_scope_stop_modules(),
            Self::DuplicateModules | Self::RenameModules => s.shortcut_scope_non_input(),
        }
    }
}

/// Metadata for one canonical keyboard command.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutSpec {
    pub id: &'static str,
    pub mac_default: &'static str,
    pub linux_default: &'static str,
    pub mac_aliases: &'static [&'static str],
    pub linux_aliases: &'static [&'static str],
    pub context: &'static str,
    pub scope: ShortcutScope,
    pub category: ShortcutCategory,
    pub rebindable: bool,
    pub show_in_palette: bool,
    title_fn: fn(SettingsTr) -> &'static str,
    desc_fn: fn(SettingsTr) -> &'static str,
}

impl ShortcutSpec {
    #[must_use]
    pub fn title(self, lang: Language) -> &'static str {
        (self.title_fn)(tr(lang).settings())
    }

    #[must_use]
    pub fn desc(self, lang: Language) -> &'static str {
        (self.desc_fn)(tr(lang).settings())
    }

    #[must_use]
    pub const fn default_key(self, os: ShortcutOs) -> &'static str {
        if os.is_mac() {
            self.mac_default
        } else {
            self.linux_default
        }
    }

    #[must_use]
    pub const fn aliases(self, os: ShortcutOs) -> &'static [&'static str] {
        if os.is_mac() {
            self.mac_aliases
        } else {
            self.linux_aliases
        }
    }
}

/// Complete canonical keyboard shortcut registry (46 entries matching spec §3.3 A–E).
pub const SHORTCUT_SPECS: &[ShortcutSpec] = &[
    // ── A. Global & Window ──
    ShortcutSpec {
        id: "app.palette",
        mac_default: "secondary-k",
        linux_default: "secondary-k",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_RECORDER,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_app_palette_title,
        desc_fn: SettingsTr::shortcut_app_palette_desc,
    },
    ShortcutSpec {
        id: "app.command_palette",
        mac_default: "secondary-shift-p",
        linux_default: "secondary-shift-p",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_RECORDER,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_app_command_palette_title,
        desc_fn: SettingsTr::shortcut_app_command_palette_desc,
    },
    ShortcutSpec {
        id: "app.shortcuts",
        mac_default: "secondary-/",
        linux_default: "secondary-/",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_RECORDER,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_shortcuts_title,
        desc_fn: SettingsTr::shortcut_app_shortcuts_desc,
    },
    ShortcutSpec {
        id: "app.sidebar",
        mac_default: "secondary-b",
        linux_default: "secondary-b",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_sidebar_title,
        desc_fn: SettingsTr::shortcut_app_sidebar_desc,
    },
    ShortcutSpec {
        id: "app.settings",
        mac_default: "secondary-,",
        linux_default: "secondary-,",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_RECORDER,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_settings_title,
        desc_fn: SettingsTr::shortcut_app_settings_desc,
    },
    ShortcutSpec {
        id: "app.diagnostics",
        mac_default: "secondary-shift-j",
        linux_default: "secondary-shift-j",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_diagnostics_title,
        desc_fn: SettingsTr::shortcut_app_diagnostics_desc,
    },
    ShortcutSpec {
        id: "app.zoom_in",
        mac_default: "secondary-=",
        linux_default: "secondary-=",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_zoom_in_title,
        desc_fn: SettingsTr::shortcut_app_zoom_in_desc,
    },
    ShortcutSpec {
        id: "app.zoom_out",
        mac_default: "secondary--",
        linux_default: "secondary--",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_zoom_out_title,
        desc_fn: SettingsTr::shortcut_app_zoom_out_desc,
    },
    ShortcutSpec {
        id: "app.zoom_reset",
        mac_default: "secondary-0",
        linux_default: "secondary-0",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_app_zoom_reset_title,
        desc_fn: SettingsTr::shortcut_app_zoom_reset_desc,
    },
    ShortcutSpec {
        id: "app.hide",
        mac_default: "cmd-h",
        linux_default: "",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_MAC,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: false,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_app_hide_title,
        desc_fn: SettingsTr::shortcut_app_hide_desc,
    },
    ShortcutSpec {
        id: "app.quit",
        mac_default: "secondary-q",
        linux_default: "secondary-q",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: false,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_app_quit_title,
        desc_fn: SettingsTr::shortcut_app_quit_desc,
    },
    ShortcutSpec {
        id: "app.close_overlay",
        mac_default: "escape",
        linux_default: "escape",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Global,
        rebindable: false,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_app_close_overlay_title,
        desc_fn: SettingsTr::shortcut_app_close_overlay_desc,
    },
    // ── B. Navigation & Modules (strictly matching NavModule sidebar order) ──
    ShortcutSpec {
        id: "nav.back",
        mac_default: "cmd-[",
        linux_default: "alt-left",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_nav_back_title,
        desc_fn: SettingsTr::shortcut_nav_back_desc,
    },
    ShortcutSpec {
        id: "nav.forward",
        mac_default: "cmd-]",
        linux_default: "alt-right",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_nav_forward_title,
        desc_fn: SettingsTr::shortcut_nav_forward_desc,
    },
    ShortcutSpec {
        id: "nav.1",
        mac_default: "secondary-1",
        linux_default: "secondary-1",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_1_title,
        desc_fn: SettingsTr::shortcut_nav_1_desc,
    },
    ShortcutSpec {
        id: "nav.2",
        mac_default: "secondary-2",
        linux_default: "secondary-2",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_2_title,
        desc_fn: SettingsTr::shortcut_nav_2_desc,
    },
    ShortcutSpec {
        id: "nav.3",
        mac_default: "secondary-3",
        linux_default: "secondary-3",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_3_title,
        desc_fn: SettingsTr::shortcut_nav_3_desc,
    },
    ShortcutSpec {
        id: "nav.4",
        mac_default: "secondary-4",
        linux_default: "secondary-4",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_4_title,
        desc_fn: SettingsTr::shortcut_nav_4_desc,
    },
    ShortcutSpec {
        id: "nav.5",
        mac_default: "secondary-5",
        linux_default: "secondary-5",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_5_title,
        desc_fn: SettingsTr::shortcut_nav_5_desc,
    },
    ShortcutSpec {
        id: "nav.6",
        mac_default: "secondary-6",
        linux_default: "secondary-6",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_6_title,
        desc_fn: SettingsTr::shortcut_nav_6_desc,
    },
    ShortcutSpec {
        id: "nav.7",
        mac_default: "secondary-7",
        linux_default: "secondary-7",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_7_title,
        desc_fn: SettingsTr::shortcut_nav_7_desc,
    },
    ShortcutSpec {
        id: "nav.8",
        mac_default: "secondary-8",
        linux_default: "secondary-8",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_8_title,
        desc_fn: SettingsTr::shortcut_nav_8_desc,
    },
    ShortcutSpec {
        id: "nav.9",
        mac_default: "secondary-9",
        linux_default: "secondary-9",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_9_title,
        desc_fn: SettingsTr::shortcut_nav_9_desc,
    },
    ShortcutSpec {
        id: "nav.usage",
        mac_default: "",
        linux_default: "",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Navigation,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_nav_usage_title,
        desc_fn: SettingsTr::shortcut_nav_usage_desc,
    },
    // ── C. Common Edit & Run Verbs ──
    ShortcutSpec {
        id: "edit.new",
        mac_default: "secondary-n",
        linux_default: "secondary-n",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_edit_new_title,
        desc_fn: SettingsTr::shortcut_edit_new_desc,
    },
    ShortcutSpec {
        id: "edit.save",
        mac_default: "secondary-s",
        linux_default: "secondary-s",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_edit_save_title,
        desc_fn: SettingsTr::shortcut_edit_save_desc,
    },
    ShortcutSpec {
        id: "edit.find",
        mac_default: "secondary-f",
        linux_default: "secondary-f",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_GLOBAL_NO_MODAL,
        scope: ShortcutScope::Global,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_edit_find_title,
        desc_fn: SettingsTr::shortcut_edit_find_desc,
    },
    ShortcutSpec {
        id: "edit.duplicate",
        mac_default: "secondary-d",
        linux_default: "secondary-d",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_DUPLICATE,
        scope: ShortcutScope::DuplicateModules,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_edit_duplicate_title,
        desc_fn: SettingsTr::shortcut_edit_duplicate_desc,
    },
    ShortcutSpec {
        id: "edit.rename",
        mac_default: "f2",
        linux_default: "f2",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_RENAME,
        scope: ShortcutScope::RenameModules,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_edit_rename_title,
        desc_fn: SettingsTr::shortcut_edit_rename_desc,
    },
    ShortcutSpec {
        id: "run.primary",
        mac_default: "secondary-enter",
        linux_default: "secondary-enter",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_RUN_PRIMARY,
        scope: ShortcutScope::RequestsOrFlows,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_run_primary_title,
        desc_fn: SettingsTr::shortcut_run_primary_desc,
    },
    ShortcutSpec {
        id: "run.stop",
        mac_default: "secondary-.",
        linux_default: "secondary-.",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_RUN_STOP,
        scope: ShortcutScope::StopModules,
        category: ShortcutCategory::Editing,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_run_stop_title,
        desc_fn: SettingsTr::shortcut_run_stop_desc,
    },
    // ── D. Requests Workbench ──
    ShortcutSpec {
        id: "req.new_tab",
        mac_default: "secondary-t",
        linux_default: "secondary-t",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_REQUESTS,
        scope: ShortcutScope::Requests,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_req_new_tab_title,
        desc_fn: SettingsTr::shortcut_req_new_tab_desc,
    },
    ShortcutSpec {
        id: "req.close_tab",
        mac_default: "secondary-w",
        linux_default: "secondary-w",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_REQUESTS,
        scope: ShortcutScope::Requests,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_req_close_tab_title,
        desc_fn: SettingsTr::shortcut_req_close_tab_desc,
    },
    ShortcutSpec {
        id: "req.next_tab",
        mac_default: "ctrl-tab",
        linux_default: "ctrl-tab",
        mac_aliases: &["cmd-shift-]"],
        linux_aliases: &["ctrl-pagedown"],
        context: contexts::PRED_REQUESTS_OR_CHAT,
        scope: ShortcutScope::RequestsOrChat,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_req_next_tab_title,
        desc_fn: SettingsTr::shortcut_req_next_tab_desc,
    },
    ShortcutSpec {
        id: "req.prev_tab",
        mac_default: "ctrl-shift-tab",
        linux_default: "ctrl-shift-tab",
        mac_aliases: &["cmd-shift-["],
        linux_aliases: &["ctrl-pageup"],
        context: contexts::PRED_REQUESTS_OR_CHAT,
        scope: ShortcutScope::RequestsOrChat,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_req_prev_tab_title,
        desc_fn: SettingsTr::shortcut_req_prev_tab_desc,
    },
    ShortcutSpec {
        id: "req.focus_url",
        mac_default: "secondary-l",
        linux_default: "secondary-l",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_REQUESTS,
        scope: ShortcutScope::Requests,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_req_focus_url_title,
        desc_fn: SettingsTr::shortcut_req_focus_url_desc,
    },
    ShortcutSpec {
        id: "req.console",
        mac_default: "secondary-j",
        linux_default: "secondary-j",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_REQUESTS,
        scope: ShortcutScope::Requests,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_req_console_title,
        desc_fn: SettingsTr::shortcut_req_console_desc,
    },
    ShortcutSpec {
        id: "req.copy_curl",
        mac_default: "secondary-shift-c",
        linux_default: "secondary-shift-c",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_REQUESTS,
        scope: ShortcutScope::Requests,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_req_copy_curl_title,
        desc_fn: SettingsTr::shortcut_req_copy_curl_desc,
    },
    ShortcutSpec {
        id: "req.save_as",
        mac_default: "secondary-shift-s",
        linux_default: "secondary-shift-s",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_REQUESTS,
        scope: ShortcutScope::Requests,
        category: ShortcutCategory::Requests,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_req_save_as_title,
        desc_fn: SettingsTr::shortcut_req_save_as_desc,
    },
    // ── E. AI Chat Agent ──
    ShortcutSpec {
        id: "chat.focus_composer",
        mac_default: "secondary-l",
        linux_default: "secondary-l",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_chat_focus_composer_title,
        desc_fn: SettingsTr::shortcut_chat_focus_composer_desc,
    },
    ShortcutSpec {
        id: "chat.steer_or_send",
        mac_default: "secondary-enter",
        linux_default: "secondary-enter",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT_COMPOSER,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: false,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_chat_steer_or_send_title,
        desc_fn: SettingsTr::shortcut_chat_steer_or_send_desc,
    },
    ShortcutSpec {
        id: "chat.stop_and_send",
        mac_default: "secondary-shift-enter",
        linux_default: "secondary-shift-enter",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT_COMPOSER,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: true,
        show_in_palette: false,
        title_fn: SettingsTr::shortcut_chat_stop_and_send_title,
        desc_fn: SettingsTr::shortcut_chat_stop_and_send_desc,
    },
    ShortcutSpec {
        id: "chat.cycle_mode",
        mac_default: "secondary-shift-o",
        linux_default: "secondary-shift-o",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_chat_cycle_mode_title,
        desc_fn: SettingsTr::shortcut_chat_cycle_mode_desc,
    },
    ShortcutSpec {
        id: "chat.toggle_review",
        mac_default: "secondary-shift-d",
        linux_default: "secondary-shift-d",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_chat_toggle_review_title,
        desc_fn: SettingsTr::shortcut_chat_toggle_review_desc,
    },
    ShortcutSpec {
        id: "chat.workflow_modal",
        mac_default: "secondary-shift-a",
        linux_default: "secondary-shift-a",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_chat_workflow_modal_title,
        desc_fn: SettingsTr::shortcut_chat_workflow_modal_desc,
    },
    ShortcutSpec {
        id: "chat.cycle_density",
        mac_default: "ctrl-o",
        linux_default: "ctrl-o",
        mac_aliases: &[],
        linux_aliases: &[],
        context: contexts::PRED_CHAT,
        scope: ShortcutScope::Chat,
        category: ShortcutCategory::Chat,
        rebindable: true,
        show_in_palette: true,
        title_fn: SettingsTr::shortcut_chat_cycle_density_title,
        desc_fn: SettingsTr::shortcut_chat_cycle_density_desc,
    },
];

/// Legacy command IDs retained on read for smooth upgrade from pre-redesign `shortcuts.overrides`.
const LEGACY_ID_ALIASES: &[(&str, &str)] = &[
    ("req.send", "run.primary"),
    ("req.save", "edit.save"),
    ("app.runs", "chat.workflow_modal"),
];

/// Resolves a legacy override ID to its canonical spec ID when applicable.
#[must_use]
pub fn canonical_spec_id(id: &str) -> &str {
    for &(old_id, new_id) in LEGACY_ID_ALIASES {
        if id == old_id {
            return new_id;
        }
    }
    id
}

/// Finds a [`ShortcutSpec`] by canonical or legacy ID.
#[must_use]
pub fn spec_by_id(id: &str) -> Option<&'static ShortcutSpec> {
    let canonical = canonical_spec_id(id);
    SHORTCUT_SPECS.iter().find(|s| s.id == canonical)
}

/// Parsed single keystroke with platform-independent or resolved modifier flags.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedStroke {
    ctrl: bool,
    alt: bool,
    shift: bool,
    platform: bool,
    secondary: bool,
    key: String,
}

fn parse_single_stroke(raw: &str) -> Option<ParsedStroke> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lowered = trimmed
        .replace('⌘', "secondary-")
        .replace('⇧', "shift-")
        .replace('⌥', "alt-")
        .replace('⌃', "ctrl-")
        .replace('+', "-")
        .to_ascii_lowercase();

    let trailing_minus = lowered == "-" || lowered.ends_with("--");
    let body = if lowered == "-" {
        ""
    } else if lowered.ends_with("--") {
        &lowered[..lowered.len() - 1]
    } else {
        &lowered
    };

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut platform = false;
    let mut secondary = false;
    let mut key: Option<String> = None;

    for tok in body.split('-').filter(|t| !t.is_empty()) {
        match tok {
            "secondary" => secondary = true,
            "cmd" | "super" | "win" => platform = true,
            "ctrl" | "control" => ctrl = true,
            "alt" | "opt" | "option" => alt = true,
            "shift" => shift = true,
            other => {
                let normalized_key = match other {
                    "return" => "enter",
                    "esc" => "escape",
                    "pgup" => "pageup",
                    "pgdn" => "pagedown",
                    _ => other,
                };
                key = Some(normalized_key.to_owned());
            }
        }
    }
    if trailing_minus {
        key = Some("-".to_owned());
    }

    let key = key?;
    Some(ParsedStroke {
        ctrl,
        alt,
        shift,
        platform,
        secondary,
        key,
    })
}

impl ParsedStroke {
    fn to_canonical(&self) -> String {
        let mut out = Vec::with_capacity(5);
        if self.ctrl {
            out.push("ctrl");
        }
        if self.alt {
            out.push("alt");
        }
        if self.secondary {
            out.push("secondary");
        } else if self.platform {
            out.push("cmd");
        }
        if self.shift {
            out.push("shift");
        }
        out.push(&self.key);
        out.join("-")
    }

    /// Resolves `secondary` into `platform` (macOS) or `ctrl` (Linux/Windows) for exact comparison.
    fn resolve_for_os(&self, os: ShortcutOs) -> (bool, bool, bool, bool, &str) {
        let ctrl = self.ctrl || (self.secondary && !os.is_mac());
        let platform = self.platform || (self.secondary && os.is_mac());
        (ctrl, self.alt, self.shift, platform, self.key.as_str())
    }
}

/// Normalizes a user-typed or persisted keystroke string into canonical GPUI syntax
/// (supporting `⌘⇧⌥⌃`, `+`, chords separated by whitespace, and trailing `-` minus keys).
///
/// On non-macOS, legacy `cmd-*` values from pre-redesign saves or Mac-synced folders are
/// transparently rewritten to `secondary-*` (since `Super` is OS-reserved on Linux/Windows).
#[must_use]
pub fn normalize_override_value(raw: &str, os: ShortcutOs) -> Option<String> {
    let mut parts = Vec::new();
    for stroke_raw in raw.split_whitespace() {
        let mut parsed = parse_single_stroke(stroke_raw)?;
        if parsed.platform && !os.is_mac() {
            parsed.platform = false;
            parsed.secondary = true;
        }
        parts.push(parsed.to_canonical());
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join(" "))
}

/// Canonicalizes a user input keystroke expression for saving in `shortcuts.overrides`.
///
/// Maps the host OS primary modifier (`cmd` on macOS, `ctrl` on Linux/Windows when written as
/// `secondary` or `⌘`) consistently so local-folder sync stays portable across macOS and Linux.
pub fn canonicalize_user_input(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    for stroke_raw in raw.split_whitespace() {
        let parsed = parse_single_stroke(stroke_raw)?;
        parts.push(parsed.to_canonical());
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" ");
    if joined.len() > 64 {
        return None;
    }
    Some(joined)
}

/// Looks up a user override for `spec_id`, falling back to legacy ID aliases on read (§8.4).
#[must_use]
pub fn raw_override_for<'a>(
    spec_id: &str,
    overrides: &'a BTreeMap<String, String>,
) -> Option<&'a str> {
    if let Some(val) = overrides.get(spec_id) {
        return Some(val.trim());
    }
    for &(old_id, new_id) in LEGACY_ID_ALIASES {
        if new_id == spec_id
            && let Some(val) = overrides.get(old_id)
        {
            return Some(val.trim());
        }
    }
    None
}

/// Persisted override sentinel representing an explicitly cleared (unbound) shortcut.
///
/// Stored as a non-empty token so `ShortcutsSettings::validate` accepts it with zero schema change.
pub const UNBOUND_KEY: &str = "none";

/// Returns `true` when an override value explicitly unbinds a command.
#[must_use]
pub fn is_unbound_override(raw: &str) -> bool {
    raw.trim().eq_ignore_ascii_case(UNBOUND_KEY)
}

/// Returns `true` when `spec_id` (or one of its legacy aliases) has a non-empty override entry.
#[must_use]
pub fn has_custom_override(spec_id: &str, overrides: &BTreeMap<String, String>) -> bool {
    raw_override_for(spec_id, overrides).is_some_and(|s| !s.is_empty())
}

/// Returns the active canonical GPUI keystroke string for `spec` on `os`, honoring `overrides`
/// and normalizing legacy `cmd-*` overrides on non-macOS.
#[must_use]
pub fn effective_key(
    spec: &ShortcutSpec,
    overrides: &BTreeMap<String, String>,
    os: ShortcutOs,
) -> String {
    if spec.rebindable
        && let Some(raw) = raw_override_for(spec.id, overrides)
        && !raw.is_empty()
    {
        if is_unbound_override(raw) {
            return String::new();
        }
        return normalize_override_value(raw, os).unwrap_or_else(|| raw.to_owned());
    }
    spec.default_key(os).to_owned()
}
/// Formats a GPUI keystroke (or space-separated chord) into native platform labels:
/// - macOS: Apple HIG order `⌃⌥⇧⌘` with glyphs and no separator (`⇧⌘P`, `⌃Tab`, `⌘↵`).
/// - Linux / Windows: `Ctrl+Alt+Shift+Super+Key` (`Win` on Windows) with `+` separator.
#[must_use]
pub fn format_key_display(raw: &str, os: ShortcutOs) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let formatted: Vec<String> = trimmed
        .split_whitespace()
        .map(|stroke| format_single_stroke(stroke, os))
        .collect();
    formatted.join(" ")
}

fn format_single_stroke(raw: &str, os: ShortcutOs) -> String {
    let Some(parsed) = parse_single_stroke(raw) else {
        return raw.to_owned();
    };
    let (ctrl, alt, shift, platform, key) = parsed.resolve_for_os(os);

    if os.is_mac() {
        let mut out = String::new();
        // Apple HIG strict order: ⌃ ⌥ ⇧ ⌘
        if ctrl {
            out.push('⌃');
        }
        if alt {
            out.push('⌥');
        }
        if shift {
            out.push('⇧');
        }
        if platform {
            out.push('⌘');
        }
        match key {
            "enter" => out.push('↵'),
            "escape" => out.push_str("Esc"),
            "backspace" => out.push('⌫'),
            "delete" => out.push('⌦'),
            "tab" => out.push('⇥'),
            "space" => out.push_str("Space"),
            "up" => out.push('↑'),
            "down" => out.push('↓'),
            "left" => out.push('←'),
            "right" => out.push('→'),
            "pageup" => out.push('⇞'),
            "pagedown" => out.push('⇟'),
            "=" => out.push('+'),
            other if other.len() == 1 => out.push_str(&other.to_ascii_uppercase()),
            other if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) => {
                out.push_str(&other.to_ascii_uppercase());
            }
            other => out.push_str(other),
        }
        out
    } else {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if ctrl {
            parts.push("Ctrl".to_owned());
        }
        if alt {
            parts.push("Alt".to_owned());
        }
        if shift {
            parts.push("Shift".to_owned());
        }
        if platform {
            parts.push(if matches!(os, ShortcutOs::Windows) {
                "Win".to_owned()
            } else {
                "Super".to_owned()
            });
        }
        let key_disp = match key {
            "enter" => "Enter".to_owned(),
            "escape" => "Esc".to_owned(),
            "backspace" => "Backspace".to_owned(),
            "delete" => "Delete".to_owned(),
            "tab" => "Tab".to_owned(),
            "space" => "Space".to_owned(),
            "up" => "Up".to_owned(),
            "down" => "Down".to_owned(),
            "left" => "Left".to_owned(),
            "right" => "Right".to_owned(),
            "pageup" => "PgUp".to_owned(),
            "pagedown" => "PgDn".to_owned(),
            "=" => "+".to_owned(),
            other if other.len() == 1 => other.to_ascii_uppercase(),
            other if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) => {
                other.to_ascii_uppercase()
            }
            other => other.to_owned(),
        };
        parts.push(key_disp);
        parts.join("+")
    }
}

/// Derives the user-visible platform-formatted shortcut badge for command `id` directly from
/// [`SHORTCUT_SPECS`] and live `overrides`. Returns `None` when unassigned on `os`.
#[must_use]
pub fn shortcut_label(
    id: &str,
    overrides: &BTreeMap<String, String>,
    os: ShortcutOs,
) -> Option<String> {
    let spec = spec_by_id(id)?;
    let key = effective_key(spec, overrides, os);
    if key.is_empty() {
        return None;
    }
    Some(format_key_display(&key, os))
}

/// Localized reason category for OS-reserved or text-editing-protected shortcuts (§6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservedReason {
    PrintableKey,
    TextEditing,
    MacSystem,
    MacInputOrSpaces,
    LinuxWmOrSuper,
    LinuxIbusUnicode,
    LinuxWmOrImeWarn,
    DebugInspector,
}

impl ReservedReason {
    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let s = tr(lang).settings();
        match self {
            Self::PrintableKey => s.shortcut_reserved_printable(),
            Self::TextEditing => s.shortcut_reserved_text_editing(),
            Self::MacSystem => s.shortcut_reserved_mac_system(),
            Self::MacInputOrSpaces => s.shortcut_reserved_mac_input_warn(),
            Self::LinuxWmOrSuper => s.shortcut_reserved_linux_wm(),
            Self::LinuxIbusUnicode => s.shortcut_reserved_linux_ibus(),
            Self::LinuxWmOrImeWarn => s.shortcut_reserved_linux_wm_warn(),
            Self::DebugInspector => s.shortcut_reserved_debug_inspector(),
        }
    }
}

/// Outcome of the §6 OS-reserved keystroke guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservedCheck {
    /// Must be rejected (OS unconditionally intercepts or breaks basic text editing).
    HardBlock(ReservedReason),
    /// Permitted with an advisory warning (may collide with user DE/IME settings).
    SoftWarn(ReservedReason),
}

impl ReservedCheck {
    #[must_use]
    pub const fn reason(self) -> ReservedReason {
        match self {
            Self::HardBlock(r) | Self::SoftWarn(r) => r,
        }
    }

    #[must_use]
    pub const fn is_hard_block(self) -> bool {
        matches!(self, Self::HardBlock(_))
    }
}

fn is_function_key(key: &str) -> bool {
    key.starts_with('f')
        && key.len() >= 2
        && key[1..].parse::<u8>().is_ok_and(|n| (1..=20).contains(&n))
}

/// Checks whether `canonical` hits an OS-reserved or text-editing-protected keystroke on `os` (§6).
///
/// Pass `spec_id` when validating a specific command so `app.quit` (`⌘Q`/`Ctrl+Q`) and
/// `app.hide` (`⌘H`) are recognized as their own owners.
#[must_use]
pub fn check_os_reserved(
    canonical: &str,
    os: ShortcutOs,
    spec_id: Option<&str>,
) -> Option<ReservedCheck> {
    let first = canonical.split_whitespace().next()?;
    let parsed = parse_single_stroke(first)?;
    let (ctrl, alt, shift, platform, key) = parsed.resolve_for_os(os);
    let primary = if os.is_mac() { platform } else { ctrl };
    let no_cmd_mod = !ctrl && !alt && !platform;

    // 1. Universal: bare Escape or unmodified / Shift-only printable keys.
    if no_cmd_mod && !shift && key == "escape" {
        if spec_id == Some("app.close_overlay") {
            return None;
        }
        return Some(ReservedCheck::HardBlock(ReservedReason::TextEditing));
    }
    if no_cmd_mod && !is_function_key(key) {
        return Some(ReservedCheck::HardBlock(ReservedReason::PrintableKey));
    }

    // 2. Universal: standard clipboard & undo/redo editing combinations.
    let only_primary =
        primary && !alt && !shift && !(os.is_mac() && ctrl) && !(!os.is_mac() && platform);
    let only_primary_shift =
        primary && shift && !alt && !(os.is_mac() && ctrl) && !(!os.is_mac() && platform);
    if only_primary && matches!(key, "c" | "x" | "v" | "a" | "z") {
        return Some(ReservedCheck::HardBlock(ReservedReason::TextEditing));
    }
    if only_primary_shift && key == "z" {
        return Some(ReservedCheck::HardBlock(ReservedReason::TextEditing));
    }

    if os.is_mac() {
        // macOS hard blocks
        if platform && !ctrl && !alt && !shift {
            if key == "q" && spec_id != Some("app.quit") {
                return Some(ReservedCheck::HardBlock(ReservedReason::MacSystem));
            }
            if key == "h" && spec_id != Some("app.hide") {
                return Some(ReservedCheck::HardBlock(ReservedReason::MacSystem));
            }
            if matches!(key, "space" | "tab" | "m" | "`") {
                return Some(ReservedCheck::HardBlock(ReservedReason::MacSystem));
            }
        }
        if platform && shift && !ctrl && !alt && matches!(key, "tab" | "3" | "4" | "5") {
            return Some(ReservedCheck::HardBlock(ReservedReason::MacSystem));
        }
        if platform && alt && !ctrl && !shift && matches!(key, "space" | "escape") {
            return Some(ReservedCheck::HardBlock(ReservedReason::MacSystem));
        }
        if platform && ctrl && !alt && !shift && matches!(key, "space" | "f") {
            return Some(ReservedCheck::HardBlock(ReservedReason::MacSystem));
        }
        // macOS soft warnings
        if platform && alt && !ctrl && !shift && key == "i" {
            return Some(ReservedCheck::SoftWarn(ReservedReason::DebugInspector));
        }
        if ctrl
            && !platform
            && !shift
            && (key == "space"
                || (key.len() == 1 && key.as_bytes()[0].is_ascii_digit() && key != "0"))
        {
            return Some(ReservedCheck::SoftWarn(ReservedReason::MacInputOrSpaces));
        }
        if alt && !platform && !ctrl && !shift && key.len() == 1 && key.is_ascii() {
            return Some(ReservedCheck::SoftWarn(ReservedReason::MacInputOrSpaces));
        }
    } else {
        // Linux / Windows hard blocks
        if platform {
            return Some(ReservedCheck::HardBlock(ReservedReason::LinuxWmOrSuper));
        }
        if alt && !ctrl && matches!(key, "tab" | "f4" | "space") {
            return Some(ReservedCheck::HardBlock(ReservedReason::LinuxWmOrSuper));
        }
        if ctrl && alt && !shift && (matches!(key, "delete" | "backspace") || is_function_key(key))
        {
            return Some(ReservedCheck::HardBlock(ReservedReason::LinuxWmOrSuper));
        }
        if ctrl && shift && !alt && key == "u" {
            return Some(ReservedCheck::HardBlock(ReservedReason::LinuxIbusUnicode));
        }
        if ctrl && !alt && !shift && key == "q" && spec_id != Some("app.quit") {
            return Some(ReservedCheck::HardBlock(ReservedReason::LinuxWmOrSuper));
        }
        // Linux / Windows soft warnings
        if ctrl && shift && !alt && key == "i" {
            return Some(ReservedCheck::SoftWarn(ReservedReason::DebugInspector));
        }
        if ctrl && alt {
            return Some(ReservedCheck::SoftWarn(ReservedReason::LinuxWmOrImeWarn));
        }
        if ctrl && !alt && !shift && key == "space" {
            return Some(ReservedCheck::SoftWarn(ReservedReason::LinuxWmOrImeWarn));
        }
        if alt && !ctrl && !shift && key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() {
            return Some(ReservedCheck::SoftWarn(ReservedReason::LinuxWmOrImeWarn));
        }
    }

    None
}

/// Returns `true` when two keystroke expressions resolve to the same physical chord on `os`.
#[must_use]
pub fn keys_equal_on_os(a: &str, b: &str, os: ShortcutOs) -> bool {
    let sa: Vec<_> = a
        .split_whitespace()
        .filter_map(parse_single_stroke)
        .collect();
    let sb: Vec<_> = b
        .split_whitespace()
        .filter_map(parse_single_stroke)
        .collect();
    if sa.is_empty() || sa.len() != sb.len() {
        return false;
    }
    sa.iter()
        .zip(sb.iter())
        .all(|(x, y)| x.resolve_for_os(os) == y.resolve_for_os(os))
}

/// Checks whether binding `spec_id` to `canonical` collides with another command whose scope
/// overlaps on `os`. Mutually exclusive module scopes (e.g. `req.focus_url` and
/// `chat.focus_composer` both on `⌘L`) do NOT conflict.
#[must_use]
pub fn find_scope_conflict(
    spec_id: &str,
    canonical: &str,
    overrides: &BTreeMap<String, String>,
    os: ShortcutOs,
) -> Option<&'static ShortcutSpec> {
    let target = spec_by_id(spec_id)?;
    if canonical.trim().is_empty() {
        return None;
    }
    for other in SHORTCUT_SPECS {
        if other.id == target.id || !target.scope.overlaps(other.scope) {
            continue;
        }
        let other_key = effective_key(other, overrides, os);
        if !other_key.is_empty() && keys_equal_on_os(canonical, &other_key, os) {
            return Some(other);
        }
        // Only check aliases when the other command is still using its default binding.
        if !has_custom_override(other.id, overrides) {
            for alias in other.aliases(os) {
                if keys_equal_on_os(canonical, alias, os) {
                    return Some(other);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_same_scope_conflicts_across_all_defaults_on_mac_and_linux() {
        let empty = BTreeMap::new();
        for os in [ShortcutOs::Mac, ShortcutOs::Linux] {
            for spec in SHORTCUT_SPECS {
                let key = spec.default_key(os);
                if key.is_empty() {
                    continue;
                }
                let conflict = find_scope_conflict(spec.id, key, &empty, os);
                assert!(
                    conflict.is_none(),
                    "default conflict on {os:?}: {} ({key}) clashes with {:?}",
                    spec.id,
                    conflict.map(|c| c.id)
                );
                for alias in spec.aliases(os) {
                    let alias_conflict = find_scope_conflict(spec.id, alias, &empty, os);
                    assert!(
                        alias_conflict.is_none(),
                        "alias conflict on {os:?}: {} ({alias}) clashes with {:?}",
                        spec.id,
                        alias_conflict.map(|c| c.id)
                    );
                }
            }
        }
    }

    #[test]
    fn mutually_exclusive_modules_may_share_keys() {
        let empty = BTreeMap::new();
        // Requests and Chat both use secondary-l without conflicting.
        assert!(
            find_scope_conflict("req.focus_url", "secondary-l", &empty, ShortcutOs::Mac).is_none()
        );
        assert!(
            find_scope_conflict(
                "chat.focus_composer",
                "secondary-l",
                &empty,
                ShortcutOs::Linux
            )
            .is_none()
        );
        // Requests/Flows run.primary and Chat steer_or_send both use secondary-enter cleanly.
        assert!(
            find_scope_conflict("run.primary", "secondary-enter", &empty, ShortcutOs::Mac)
                .is_none()
        );
        assert!(
            find_scope_conflict("run.primary", "secondary-enter", &empty, ShortcutOs::Linux)
                .is_none()
        );
        // Global binding collides with any module binding on the same key.
        let clash = find_scope_conflict("req.focus_url", "secondary-k", &empty, ShortcutOs::Mac);
        assert_eq!(clash.map(|s| s.id), Some("app.palette"));
    }

    #[test]
    fn formats_mac_apple_hig_order_and_linux_plus_labels() {
        // Apple HIG strict order: ⌃ ⌥ ⇧ ⌘
        assert_eq!(
            format_key_display("secondary-shift-alt-ctrl-p", ShortcutOs::Mac),
            "⌃⌥⇧⌘P"
        );
        assert_eq!(
            format_key_display("secondary-shift-p", ShortcutOs::Linux),
            "Ctrl+Shift+P"
        );
        assert_eq!(format_key_display("secondary-enter", ShortcutOs::Mac), "⌘↵");
        assert_eq!(
            format_key_display("secondary-enter", ShortcutOs::Linux),
            "Ctrl+Enter"
        );
        assert_eq!(format_key_display("secondary--", ShortcutOs::Mac), "⌘-");
        assert_eq!(
            format_key_display("secondary--", ShortcutOs::Linux),
            "Ctrl+-"
        );
        assert_eq!(format_key_display("secondary-=", ShortcutOs::Mac), "⌘+");
        assert_eq!(
            format_key_display("secondary-=", ShortcutOs::Linux),
            "Ctrl++"
        );
        assert_eq!(
            format_key_display("alt-left", ShortcutOs::Linux),
            "Alt+Left"
        );
        assert_eq!(
            format_key_display("ctrl-pagedown", ShortcutOs::Linux),
            "Ctrl+PgDn"
        );
        assert_eq!(format_key_display("super-k", ShortcutOs::Linux), "Super+K");
        assert_eq!(format_key_display("super-k", ShortcutOs::Windows), "Win+K");
    }

    #[test]
    fn legacy_overrides_normalize_old_ids_and_cmd_on_linux() {
        let mut overrides = BTreeMap::new();
        overrides.insert("req.send".to_owned(), "cmd-shift-enter".to_owned());
        overrides.insert("req.save".to_owned(), "cmd-s".to_owned());
        overrides.insert("app.runs".to_owned(), "cmd-shift-r".to_owned());

        let run_spec = spec_by_id("run.primary").expect("run.primary spec");
        assert_eq!(
            effective_key(run_spec, &overrides, ShortcutOs::Linux),
            "secondary-shift-enter"
        );
        assert_eq!(
            shortcut_label("run.primary", &overrides, ShortcutOs::Linux).as_deref(),
            Some("Ctrl+Shift+Enter")
        );
        assert_eq!(
            shortcut_label("run.primary", &overrides, ShortcutOs::Mac).as_deref(),
            Some("⇧⌘↵")
        );
        assert_eq!(
            shortcut_label("chat.workflow_modal", &overrides, ShortcutOs::Linux).as_deref(),
            Some("Ctrl+Shift+R")
        );
    }

    #[test]
    fn os_reserved_checker_blocks_system_and_editing_keys() {
        // Bare printable & text editing blocked on all OSes
        assert!(
            check_os_reserved("k", ShortcutOs::Mac, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("shift-a", ShortcutOs::Linux, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("secondary-c", ShortcutOs::Mac, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("secondary-shift-z", ShortcutOs::Linux, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        // macOS reserved
        assert!(
            check_os_reserved("secondary-space", ShortcutOs::Mac, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("secondary-tab", ShortcutOs::Mac, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("secondary-q", ShortcutOs::Mac, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(check_os_reserved("secondary-q", ShortcutOs::Mac, Some("app.quit")).is_none());
        // Linux reserved: Super, IBus Ctrl+Shift+U, Alt+F4
        assert!(
            check_os_reserved("super-k", ShortcutOs::Linux, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("secondary-shift-u", ShortcutOs::Linux, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        assert!(
            check_os_reserved("alt-f4", ShortcutOs::Linux, Some("app.palette"))
                .is_some_and(ReservedCheck::is_hard_block)
        );
        // Soft warnings (allowed with warning)
        assert_eq!(
            check_os_reserved("ctrl-alt-k", ShortcutOs::Linux, Some("app.palette")),
            Some(ReservedCheck::SoftWarn(ReservedReason::LinuxWmOrImeWarn))
        );
        // Valid bindings pass
        assert!(
            check_os_reserved("secondary-shift-k", ShortcutOs::Mac, Some("app.palette")).is_none()
        );
        assert!(check_os_reserved("f2", ShortcutOs::Linux, Some("edit.rename")).is_none());
    }

    #[test]
    fn all_default_keys_pass_os_reserved_guard_and_have_non_empty_i18n() {
        for spec in SHORTCUT_SPECS {
            assert!(!spec.context.is_empty(), "empty context on {}", spec.id);
            for lang in [Language::En, Language::ZhCn] {
                assert!(!spec.title(lang).is_empty(), "empty title on {}", spec.id);
                assert!(!spec.desc(lang).is_empty(), "empty desc on {}", spec.id);
            }
            for os in [ShortcutOs::Mac, ShortcutOs::Linux] {
                let key = spec.default_key(os);
                if key.is_empty() {
                    continue;
                }
                assert!(
                    canonicalize_user_input(key).is_some(),
                    "failed to parse default key {key} for {}",
                    spec.id
                );
                let reserved = check_os_reserved(key, os, Some(spec.id));
                assert!(
                    !reserved.is_some_and(ReservedCheck::is_hard_block),
                    "default key {key} for {} tripped hard block on {os:?}: {reserved:?}",
                    spec.id
                );
            }
        }
    }

    #[test]
    fn unbound_sentinel_clears_default_key_and_frees_scope() {
        let mut overrides = BTreeMap::new();
        overrides.insert("app.sidebar".to_owned(), UNBOUND_KEY.to_owned());
        let spec = spec_by_id("app.sidebar").expect("app.sidebar spec");
        assert!(has_custom_override("app.sidebar", &overrides));
        assert!(effective_key(spec, &overrides, ShortcutOs::Mac).is_empty());
        assert!(shortcut_label("app.sidebar", &overrides, ShortcutOs::Linux).is_none());
        assert!(
            find_scope_conflict("app.palette", "secondary-b", &overrides, ShortcutOs::Mac)
                .is_none(),
            "cleared shortcut must not block another command from claiming its old key"
        );
    }
}
