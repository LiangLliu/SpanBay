//! Global code & editor preferences store, safe system monospace font detection, and unified
//! `EditorState` factory & synchronization contract.

use std::sync::OnceLock;

use gpui_kit::component::input::{EditorState, TabSize};
use gpui_kit::component::theme::Theme;
use gpui_kit::{App, AppContext as _, Context, Entity, Global, SharedString, Window};
use spanbay_desktop::core::model::settings::{AppearanceSettings, EditorSettings, IndentStyle};

use super::language::{CodeLanguage, ensure_custom_grammars_registered};

/// Curated coding monospace families probed against the host OS's installed fonts.
const CANDIDATE_MONO_FONTS: &[&str] = &[
    "JetBrains Mono",
    "SF Mono",
    "Fira Code",
    "Cascadia Mono",
    "Cascadia Code",
    "Maple Mono",
    "Iosevka",
    "Hack",
    "Source Code Pro",
    "IBM Plex Mono",
    "Geist Mono",
    "Roboto Mono",
    "Menlo",
    "Monaco",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
    "Courier New",
];

/// Platform fallback order matching `gpui-component`'s verified default mono probe.
const PLATFORM_DEFAULT_MONOS: &[&str] = if cfg!(target_os = "macos") {
    &["Menlo", "Monaco", "Courier New"]
} else if cfg!(target_os = "windows") {
    &["Cascadia Mono", "Courier New"]
} else {
    &[
        "DejaVu Sans Mono",
        "Noto Sans Mono",
        "Liberation Mono",
        "Ubuntu Mono",
    ]
};

const SYSTEM_FALLBACK_FONT: &str = ".SystemUIFont";

fn all_installed_fonts(cx: &App) -> &'static [String] {
    static INSTALLED: OnceLock<Vec<String>> = OnceLock::new();
    INSTALLED.get_or_init(|| cx.text_system().all_font_names())
}

/// Installed coding monospace fonts detected on this machine (probed once per process).
#[must_use]
pub fn available_mono_fonts(cx: &App) -> &'static [String] {
    static AVAILABLE: OnceLock<Vec<String>> = OnceLock::new();
    AVAILABLE.get_or_init(|| {
        let installed = all_installed_fonts(cx);
        let mut out = Vec::new();
        for &candidate in CANDIDATE_MONO_FONTS {
            if installed.iter().any(|n| n == candidate) {
                out.push(candidate.to_owned());
            }
        }
        out
    })
}

/// Verified default platform monospace font guaranteed to exist on this machine (never panics GPUI).
#[must_use]
pub fn system_mono_font(cx: &App) -> SharedString {
    static SYS_MONO: OnceLock<SharedString> = OnceLock::new();
    SYS_MONO
        .get_or_init(|| {
            let installed = all_installed_fonts(cx);
            for &candidate in PLATFORM_DEFAULT_MONOS {
                if installed.iter().any(|n| n == candidate) {
                    return SharedString::from(candidate);
                }
            }
            if let Some(first) = available_mono_fonts(cx).first() {
                return SharedString::from(first.clone());
            }
            SharedString::from(SYSTEM_FALLBACK_FONT)
        })
        .clone()
}

/// Resolves `requested` (empty = platform default) to a verified installed monospace font family,
/// safely falling back to [`system_mono_font`] if `requested` is missing on this machine.
#[must_use]
pub fn resolve_mono_font(requested: &str, cx: &App) -> SharedString {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return system_mono_font(cx);
    }
    if all_installed_fonts(cx).iter().any(|n| n == trimmed) {
        SharedString::from(trimmed.to_owned())
    } else {
        system_mono_font(cx)
    }
}

/// Resolved runtime configuration consumed by [`super::CodeEditorSurface`], `PayloadViewer`,
/// `payload_block`, Markdown code blocks, diffs, and logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeEditorConfig {
    /// Verified installed monospace font family applied to GPUI elements.
    pub font_family: SharedString,
    /// Raw persisted preference (`""` means System default).
    pub requested_font_family: String,
    /// Verified platform default mono font name (for `"System default (Menlo)"` display).
    pub system_mono_font: SharedString,
    /// Monospace font size in logical pixels (`10..=24`).
    pub font_size_px: u8,
    /// Line-height percentage (`120..=200`, e.g. `150` = `1.50×`).
    pub line_height_percent: u8,
    /// Columns per indent level (`1..=8`).
    pub tab_size: u8,
    /// Spaces or hard Tab characters.
    pub indent_style: IndentStyle,
    pub soft_wrap: bool,
    pub line_numbers: bool,
    pub indent_guides: bool,
    pub code_folding: bool,
    pub highlight_active_line: bool,
    pub show_whitespace: bool,
    pub auto_close_brackets: bool,
    pub smart_indent: bool,
    pub scroll_beyond_last_line: bool,
}

impl CodeEditorConfig {
    /// Builds a resolved [`CodeEditorConfig`] from persisted settings + verified machine fonts.
    #[must_use]
    pub fn from_settings(
        editor: &EditorSettings,
        appearance: &AppearanceSettings,
        cx: &App,
    ) -> Self {
        let sys_mono = system_mono_font(cx);
        let font_family = resolve_mono_font(&editor.font_family, cx);
        Self {
            font_family,
            requested_font_family: editor.font_family.clone(),
            system_mono_font: sys_mono,
            font_size_px: appearance.mono_font_size.clamp(10, 24),
            line_height_percent: editor.line_height_percent.clamp(120, 200),
            tab_size: editor.tab_size.clamp(1, 8),
            indent_style: editor.indent_style,
            soft_wrap: editor.soft_wrap,
            line_numbers: editor.line_numbers,
            indent_guides: editor.indent_guides,
            code_folding: editor.code_folding,
            highlight_active_line: editor.highlight_active_line,
            show_whitespace: editor.show_whitespace,
            auto_close_brackets: editor.auto_close_brackets,
            smart_indent: editor.smart_indent,
            scroll_beyond_last_line: editor.scroll_beyond_last_line,
        }
    }

    /// `gpui-kit` [`TabSize`] matching `tab_size` and `indent_style`.
    #[must_use]
    pub fn tab_config(&self) -> TabSize {
        TabSize {
            tab_size: usize::from(self.tab_size.clamp(1, 8)),
            hard_tabs: self.indent_style == IndentStyle::Tabs,
        }
    }

    /// One indentation level string for pretty-printers and live specimens.
    #[must_use]
    pub fn indent_unit(&self) -> String {
        match self.indent_style {
            IndentStyle::Spaces => " ".repeat(usize::from(self.tab_size.clamp(1, 8))),
            IndentStyle::Tabs => "\t".to_owned(),
        }
    }

    /// Relative line-height multiplier (`1.20..=2.00`).
    #[must_use]
    pub fn line_height_ratio(&self) -> f32 {
        f32::from(self.line_height_percent.clamp(120, 200)) / 100.0
    }

    /// Applies all stateful editor preferences onto a live [`EditorState`].
    pub fn apply_to_state(
        &self,
        ed: &mut EditorState,
        wrap_override: Option<bool>,
        line_numbers_override: Option<bool>,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let wrap = wrap_override.unwrap_or(self.soft_wrap);
        let line_numbers = line_numbers_override.unwrap_or(self.line_numbers);
        ed.set_tab_size(self.tab_config(), cx);
        ed.set_soft_wrap(wrap, window, cx);
        ed.set_line_number(line_numbers, window, cx);
        ed.set_indent_guides(self.indent_guides, window, cx);
        ed.set_folding(self.code_folding, window, cx);
        ed.set_show_whitespaces(self.show_whitespace, window, cx);
        ed.set_auto_close(self.auto_close_brackets, window, cx);
        ed.set_smart_indent(self.smart_indent, window, cx);
        ed.set_scroll_beyond_last_line(
            if self.scroll_beyond_last_line {
                None
            } else {
                Some(0)
            },
            window,
            cx,
        );
    }
}

/// GPUI global storing the active [`CodeEditorConfig`] and a monotonic generation counter so every
/// mounted [`super::CodeEditorSurface`] automatically re-syncs whenever any code setting changes.
#[derive(Clone)]
pub(crate) struct SpanBayCodePrefs {
    pub config: CodeEditorConfig,
    pub generation: u64,
}

impl Global for SpanBayCodePrefs {}

/// Updates the global [`CodeEditorConfig`], bumps the sync generation if anything changed, and
/// returns the newly resolved config.
pub fn update_code_prefs(
    editor: &EditorSettings,
    appearance: &AppearanceSettings,
    cx: &mut App,
) -> CodeEditorConfig {
    ensure_custom_grammars_registered();
    let next = CodeEditorConfig::from_settings(editor, appearance, cx);
    let next_gen = if let Some(prev) = cx.try_global::<SpanBayCodePrefs>() {
        if prev.config == next {
            prev.generation
        } else {
            prev.generation.saturating_add(1)
        }
    } else {
        1
    };
    cx.set_global(SpanBayCodePrefs {
        config: next.clone(),
        generation: next_gen,
    });
    next
}

/// Reads the currently active global [`CodeEditorConfig`], falling back to defaults if called
/// before [`crate::ui::apply_theme`] initializes the global.
#[must_use]
pub fn code_editor_config(cx: &App) -> CodeEditorConfig {
    if let Some(prefs) = cx.try_global::<SpanBayCodePrefs>() {
        return prefs.config.clone();
    }
    let font = cx
        .try_global::<Theme>()
        .map_or_else(|| system_mono_font(cx), |t| t.mono_font_family.clone());
    CodeEditorConfig {
        font_family: font.clone(),
        requested_font_family: String::new(),
        system_mono_font: font,
        font_size_px: AppearanceSettings::default().mono_font_size,
        line_height_percent: EditorSettings::default().line_height_percent,
        tab_size: EditorSettings::default().tab_size,
        indent_style: EditorSettings::default().indent_style,
        soft_wrap: EditorSettings::default().soft_wrap,
        line_numbers: EditorSettings::default().line_numbers,
        indent_guides: EditorSettings::default().indent_guides,
        code_folding: EditorSettings::default().code_folding,
        highlight_active_line: EditorSettings::default().highlight_active_line,
        show_whitespace: EditorSettings::default().show_whitespace,
        auto_close_brackets: EditorSettings::default().auto_close_brackets,
        smart_indent: EditorSettings::default().smart_indent,
        scroll_beyond_last_line: EditorSettings::default().scroll_beyond_last_line,
    }
}

pub(crate) fn code_prefs_snapshot(cx: &App) -> (CodeEditorConfig, u64) {
    if let Some(prefs) = cx.try_global::<SpanBayCodePrefs>() {
        (prefs.config.clone(), prefs.generation)
    } else {
        (code_editor_config(cx), 0)
    }
}

/// Constructs a fully configured [`EditorState`] initialized with all active global
/// [`CodeEditorConfig`] settings, built-in Cmd/Ctrl+F search, and `lang` Tree-sitter highlighting.
pub fn new_code_editor_state(
    lang: CodeLanguage,
    window: &mut Window,
    cx: &mut App,
) -> Entity<EditorState> {
    let cfg = code_editor_config(cx);
    let hl = lang.highlighter_name();
    cx.new(|cx| {
        let mut ed = EditorState::new(window, cx)
            .searchable(true)
            .soft_wrap(cfg.soft_wrap)
            .line_number(cfg.line_numbers)
            .indent_guides(cfg.indent_guides)
            .folding(cfg.code_folding)
            .show_whitespaces(cfg.show_whitespace)
            .auto_close(cfg.auto_close_brackets)
            .smart_indent(cfg.smart_indent)
            .scroll_beyond_last_line(if cfg.scroll_beyond_last_line {
                None
            } else {
                Some(0)
            })
            .tab_size(cfg.tab_config());
        ed.set_highlighter(hl, cx);
        ed
    })
}
