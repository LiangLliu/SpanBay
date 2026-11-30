//! Application-wide GPUI keyboard actions, canonical shortcut binding engine, native menu
//! synchronization, and `gpui-base` conflict patches.
//!
//! Pure shortcut metadata, formatting, OS-reserved checks, and scope-aware conflict detection live
//! in [`spanbay_desktop::shortcuts`] (single source of truth). This module maps every
//! [`ShortcutSpec`] into GPUI [`Action`]s and binds them via [`KeyBinding::load`] with explicit
//! context predicates (never `context = None`).

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use gpui_kit::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, Menu, MenuItem,
    NoAction, OperatingSystem, SystemMenuType, Unbind,
};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::i18n::tr;

pub use spanbay_desktop::shortcuts::{
    ReservedCheck, ReservedReason, SHORTCUT_SPECS, ShortcutCategory, ShortcutOs, ShortcutScope,
    ShortcutSpec, UNBOUND_KEY, canonical_spec_id, canonicalize_user_input, check_os_reserved,
    contexts, effective_key, find_scope_conflict, format_key_display, has_custom_override,
    is_unbound_override, keys_equal_on_os, normalize_override_value, raw_override_for,
    shortcut_label, spec_by_id,
};

gpui_kit::actions!(
    spanbay,
    [
        // ── A. Global & Window ──
        QuitApp,
        HideWindow,
        OpenSettings,
        ToggleSidebar,
        TogglePalette,
        OpenCommandPalette,
        ToggleShortcutsOverlay,
        ToggleDiagnostics,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        CloseOverlay,
        // ── B. Navigation & Modules ──
        NavBack,
        NavForward,
        Nav1,
        Nav2,
        Nav3,
        Nav4,
        Nav5,
        Nav6,
        Nav7,
        Nav8,
        Nav9,
        NavUsage,
        // ── C. Common Edit & Run Verbs ──
        NewItem,
        SaveActive,
        FindInView,
        DuplicateItem,
        RenameItem,
        RunPrimary,
        StopActive,
        // ── D. Requests Workbench ──
        NewTab,
        CloseTab,
        NextTab,
        PrevTab,
        FocusUrl,
        ToggleConsole,
        CopyAsCurl,
        SaveAs,
        // ── E. AI Chat Agent ──
        FocusComposer,
        SteerOrSend,
        StopAndSend,
        CycleChatMode,
        ToggleReviewPanel,
        ToggleWorkflowModal,
        CycleTranscriptDensity,
        // ── F. Chat Contextual Actions (for W3 card/gate migration) ──
        ApproveOnce,
        OpenApproveScope,
        ToggleDenyFeedback,
        DenyOrCloseFeedback,
        SubmitGate,
        SkipGate,
        ComposerPopupNext,
        ComposerPopupPrev,
        // ── G. Command Palette Structural Actions ──
        PaletteNext,
        PalettePrev,
        PaletteConfirm,
        PaletteDismiss,
    ]
);

/// Parameterized structural action for toggling question gate options `1`..=`9`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = spanbay, no_json)]
pub struct ToggleGateOption(pub u8);

/// Maps GPUI's runtime [`OperatingSystem`] to [`ShortcutOs`].
#[must_use]
pub fn current_shortcut_os(cx: &App) -> ShortcutOs {
    match cx.platform_info().os {
        OperatingSystem::Mac | OperatingSystem::Ios => ShortcutOs::Mac,
        OperatingSystem::Windows => ShortcutOs::Windows,
        _ => ShortcutOs::Linux,
    }
}

/// Validates and normalizes a user-typed GPUI keystroke expression (e.g. `secondary-k`,
/// `secondary-shift-p`, `ctrl-o`, `alt-left`, `⌘⇧P`).
pub fn normalize_keystroke(raw: &str, lang: Language, cx: &App) -> Result<String, String> {
    let s = tr(lang).settings();
    let Some(cleaned) = canonicalize_user_input(raw) else {
        return Err(s.shortcut_err_empty().to_owned());
    };
    KeyBinding::load(&cleaned, Box::new(NoAction), None, false, None, cx)
        .map_err(|_| s.shortcut_err_invalid(raw))?;
    Ok(cleaned)
}

/// Converts a live GPUI [`Keystroke`] captured from `KeyDownEvent` into SpanBay's portable
/// canonical shortcut syntax (mapping the host OS primary modifier to `secondary-`).
///
/// Returns `None` for bare modifier presses (e.g. pressing only `Shift` or `Cmd`).
#[must_use]
pub fn keystroke_to_canonical(ks: &Keystroke, os: ShortcutOs) -> Option<String> {
    let raw_key = ks.key.trim().to_ascii_lowercase();
    if raw_key.is_empty()
        || matches!(
            raw_key.as_str(),
            "shift"
                | "control"
                | "ctrl"
                | "alt"
                | "option"
                | "platform"
                | "meta"
                | "cmd"
                | "super"
                | "win"
                | "function"
                | "fn"
                | "capslock"
                | "os"
        )
    {
        return None;
    }

    let key = match raw_key.as_str() {
        "return" => "enter",
        "esc" => "escape",
        "pgup" => "pageup",
        "pgdn" => "pagedown",
        " " => "space",
        "+" => "=",
        other => other,
    };

    let m = ks.modifiers;
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if os.is_mac() {
        if m.control {
            parts.push("ctrl");
        }
        if m.alt {
            parts.push("alt");
        }
        if m.platform {
            parts.push("secondary");
        }
        if m.shift {
            parts.push("shift");
        }
    } else {
        if m.alt {
            parts.push("alt");
        }
        if m.control {
            parts.push("secondary");
        }
        if m.platform {
            parts.push(if matches!(os, ShortcutOs::Windows) {
                "win"
            } else {
                "super"
            });
        }
        if m.shift {
            parts.push("shift");
        }
    }
    parts.push(key);
    Some(parts.join("-"))
}

fn action_for_id(id: &str) -> Option<Box<dyn Action>> {
    Some(match id {
        // Global & Window
        "app.palette" => Box::new(TogglePalette),
        "app.command_palette" => Box::new(OpenCommandPalette),
        "app.shortcuts" => Box::new(ToggleShortcutsOverlay),
        "app.sidebar" => Box::new(ToggleSidebar),
        "app.settings" => Box::new(OpenSettings),
        "app.diagnostics" => Box::new(ToggleDiagnostics),
        "app.zoom_in" => Box::new(ZoomIn),
        "app.zoom_out" => Box::new(ZoomOut),
        "app.zoom_reset" => Box::new(ZoomReset),
        "app.hide" => Box::new(HideWindow),
        "app.quit" => Box::new(QuitApp),
        "app.close_overlay" => Box::new(CloseOverlay),
        // Navigation
        "nav.back" => Box::new(NavBack),
        "nav.forward" => Box::new(NavForward),
        "nav.1" => Box::new(Nav1),
        "nav.2" => Box::new(Nav2),
        "nav.3" => Box::new(Nav3),
        "nav.4" => Box::new(Nav4),
        "nav.5" => Box::new(Nav5),
        "nav.6" => Box::new(Nav6),
        "nav.7" => Box::new(Nav7),
        "nav.8" => Box::new(Nav8),
        "nav.9" => Box::new(Nav9),
        "nav.usage" => Box::new(NavUsage),
        // Common Edit & Run
        "edit.new" => Box::new(NewItem),
        "edit.save" => Box::new(SaveActive),
        "edit.find" => Box::new(FindInView),
        "edit.duplicate" => Box::new(DuplicateItem),
        "edit.rename" => Box::new(RenameItem),
        "run.primary" => Box::new(RunPrimary),
        "run.stop" => Box::new(StopActive),
        // Requests
        "req.new_tab" => Box::new(NewTab),
        "req.close_tab" => Box::new(CloseTab),
        "req.next_tab" => Box::new(NextTab),
        "req.prev_tab" => Box::new(PrevTab),
        "req.focus_url" => Box::new(FocusUrl),
        "req.console" => Box::new(ToggleConsole),
        "req.copy_curl" => Box::new(CopyAsCurl),
        "req.save_as" => Box::new(SaveAs),
        // Chat
        "chat.focus_composer" => Box::new(FocusComposer),
        "chat.steer_or_send" => Box::new(SteerOrSend),
        "chat.stop_and_send" => Box::new(StopAndSend),
        "chat.cycle_mode" => Box::new(CycleChatMode),
        "chat.toggle_review" => Box::new(ToggleReviewPanel),
        "chat.workflow_modal" => Box::new(ToggleWorkflowModal),
        "chat.cycle_density" => Box::new(CycleTranscriptDensity),
        _ => return None,
    })
}

fn parse_predicate(expr: &str) -> Option<Rc<KeyBindingContextPredicate>> {
    KeyBindingContextPredicate::parse(expr).ok().map(Rc::new)
}
/// Tracks `(context, key)` pairs applied by the previous [`bind_app_shortcuts`] call so
/// rebinding `A -> B -> C` silences stale custom key `B` cleanly without clearing `gpui-base`.
#[derive(Default)]
struct AppliedShortcutBindings {
    keys: HashSet<(&'static str, String)>,
    overrides: BTreeMap<String, String>,
}

impl Global for AppliedShortcutBindings {}

/// Returns the live platform-formatted shortcut badge for `spec_id` from the currently bound
/// overrides on `cx` (automatically updated whenever [`bind_app_shortcuts`] runs).
#[must_use]
pub fn live_shortcut_label(spec_id: &str, cx: &App) -> Option<String> {
    let os = current_shortcut_os(cx);
    let empty = BTreeMap::new();
    let overrides = cx
        .try_global::<AppliedShortcutBindings>()
        .map_or(&empty, |g| &g.overrides);
    shortcut_label(spec_id, overrides, os)
}

/// Appends ` ({key})` to `base` when `spec_id` has an active shortcut binding on `cx`.
#[must_use]
pub fn label_with_shortcut(base: &str, spec_id: &str, cx: &App) -> String {
    match live_shortcut_label(spec_id, cx) {
        Some(key) => format!("{base} ({key})"),
        None => base.to_owned(),
    }
}

/// Formats a static GPUI structural keystroke (e.g. `"enter"`, `"shift-enter"`, `"ctrl-n"`)
/// using the active runtime platform's native keycap conventions.
#[must_use]
pub fn format_live_key(raw: &str, cx: &App) -> String {
    format_key_display(raw, current_shortcut_os(cx))
}
/// Applies all SpanBay shortcuts (defaults + overrides + platform aliases + `gpui-base` patches)
/// live onto GPUI without calling `cx.clear_key_bindings()`, preserving built-in editor bindings.
pub fn bind_app_shortcuts(overrides: &BTreeMap<String, String>, cx: &mut App) {
    let os = current_shortcut_os(cx);
    let previous_keys = cx
        .try_global::<AppliedShortcutBindings>()
        .map(|g| g.keys.clone())
        .unwrap_or_default();
    let mut active_keys: HashSet<(&'static str, String)> = HashSet::new();
    let mut bindings: Vec<KeyBinding> = Vec::with_capacity(SHORTCUT_SPECS.len() + 28);
    for spec in SHORTCUT_SPECS {
        let Some(action) = action_for_id(spec.id) else {
            continue;
        };
        let Some(pred) = parse_predicate(spec.context) else {
            continue;
        };

        let key = effective_key(spec, overrides, os);
        if !key.is_empty() {
            if let Ok(binding) = KeyBinding::load(
                &key,
                action.boxed_clone(),
                Some(pred.clone()),
                false,
                None,
                cx,
            ) {
                active_keys.insert((spec.context, key));
                bindings.push(binding);
            } else {
                let fallback = spec.default_key(os);
                if !fallback.is_empty()
                    && let Ok(binding) = KeyBinding::load(
                        fallback,
                        action.boxed_clone(),
                        Some(pred.clone()),
                        false,
                        None,
                        cx,
                    )
                {
                    active_keys.insert((spec.context, fallback.to_owned()));
                    bindings.push(binding);
                }
            }
        }

        // Bind platform secondary aliases when using the default primary key.
        if !has_custom_override(spec.id, overrides) {
            for alias in spec.aliases(os) {
                if !alias.is_empty()
                    && let Ok(binding) = KeyBinding::load(
                        alias,
                        action.boxed_clone(),
                        Some(pred.clone()),
                        false,
                        None,
                        cx,
                    )
                {
                    active_keys.insert((spec.context, (*alias).to_owned()));
                    bindings.push(binding);
                }
            }
        }
    }

    // Silence any moved default keystroke, alias, or stale previous custom override in its
    // original context (never `None`) so A -> B -> C never leaves B live.
    let mut silenced: HashSet<(&'static str, String)> = HashSet::new();
    let mut silence_key = |ctx: &'static str, key: &str, bindings: &mut Vec<KeyBinding>| {
        if key.is_empty() {
            return;
        }
        let entry = (ctx, key.to_owned());
        if active_keys.contains(&entry) || !silenced.insert(entry) {
            return;
        }
        if let Some(pred) = parse_predicate(ctx)
            && let Ok(binding) =
                KeyBinding::load(key, Box::new(NoAction), Some(pred), false, None, cx)
        {
            bindings.push(binding);
        }
    };
    for spec in SHORTCUT_SPECS {
        silence_key(spec.context, spec.default_key(os), &mut bindings);
        for alias in spec.aliases(os) {
            silence_key(spec.context, alias, &mut bindings);
        }
    }
    for (ctx, key) in previous_keys {
        silence_key(ctx, &key, &mut bindings);
    }
    cx.set_global(AppliedShortcutBindings {
        keys: active_keys,
        overrides: overrides.clone(),
    });
    if let Some(pal_pred) = parse_predicate(contexts::COMMAND_PALETTE) {
        for (key, action) in [
            ("down", Box::new(PaletteNext) as Box<dyn Action>),
            ("ctrl-n", Box::new(PaletteNext)),
            ("up", Box::new(PalettePrev)),
            ("ctrl-p", Box::new(PalettePrev)),
            ("enter", Box::new(PaletteConfirm)),
            ("escape", Box::new(PaletteDismiss)),
        ] {
            if let Ok(binding) =
                KeyBinding::load(key, action, Some(pal_pred.clone()), false, None, cx)
            {
                bindings.push(binding);
            }
        }
    }

    // Chat Approval Card structural bindings (`ChatApprovalCard` beats `Root` Tab & `SpanBay` Esc).
    if let Some(appr_pred) = parse_predicate("ChatApprovalCard && !Input") {
        for (key, action) in [
            ("enter", Box::new(ApproveOnce) as Box<dyn Action>),
            ("shift-enter", Box::new(OpenApproveScope)),
            ("tab", Box::new(ToggleDenyFeedback)),
        ] {
            if let Ok(binding) =
                KeyBinding::load(key, action, Some(appr_pred.clone()), false, None, cx)
            {
                bindings.push(binding);
            }
        }
    }
    if let Some(appr_esc_pred) = parse_predicate(contexts::CHAT_APPROVAL_CARD)
        && let Ok(binding) = KeyBinding::load(
            "escape",
            Box::new(DenyOrCloseFeedback),
            Some(appr_esc_pred),
            false,
            None,
            cx,
        )
    {
        bindings.push(binding);
    }

    // Chat Question / Plan / Cost Gate Card structural bindings (`ChatGateCard`).
    if let Some(gate_pred) = parse_predicate("ChatGateCard && !Input") {
        if let Ok(binding) = KeyBinding::load(
            "enter",
            Box::new(SubmitGate),
            Some(gate_pred.clone()),
            false,
            None,
            cx,
        ) {
            bindings.push(binding);
        }
        for (digit, idx) in [
            ("1", 1u8),
            ("2", 2),
            ("3", 3),
            ("4", 4),
            ("5", 5),
            ("6", 6),
            ("7", 7),
            ("8", 8),
            ("9", 9),
        ] {
            if let Ok(binding) = KeyBinding::load(
                digit,
                Box::new(ToggleGateOption(idx)),
                Some(gate_pred.clone()),
                false,
                None,
                cx,
            ) {
                bindings.push(binding);
            }
        }
    }
    if let Some(gate_esc_pred) = parse_predicate(contexts::CHAT_GATE_CARD)
        && let Ok(binding) = KeyBinding::load(
            "escape",
            Box::new(SkipGate),
            Some(gate_esc_pred),
            false,
            None,
            cx,
        )
    {
        bindings.push(binding);
    }

    // Chat Composer inline `/` & `@` popup structural navigation (`Ctrl+N` / `Ctrl+P`).
    if let Some(popup_pred) = parse_predicate("ChatComposer && composer_popup") {
        for (key, action) in [
            ("ctrl-n", Box::new(ComposerPopupNext) as Box<dyn Action>),
            ("ctrl-p", Box::new(ComposerPopupPrev)),
        ] {
            if let Ok(binding) =
                KeyBinding::load(key, action, Some(popup_pred.clone()), false, None, cx)
            {
                bindings.push(binding);
            }
        }
    }

    // Suppress Root focus-tabbing and Quit/Hide inside ShortcutRecorder so pressed chords reach
    // the recorder's KeyDown handler instead of leaving focus or closing the app (Esc stays on
    // CloseOverlay so it cleanly cancels recording).
    if let Some(rec_pred) = parse_predicate(contexts::SHORTCUT_RECORDER) {
        for key in ["tab", "shift-tab", "secondary-q"] {
            if let Ok(binding) = KeyBinding::load(
                key,
                Box::new(NoAction),
                Some(rec_pred.clone()),
                false,
                None,
                cx,
            ) {
                bindings.push(binding);
            }
        }
        if os.is_mac()
            && let Ok(binding) =
                KeyBinding::load("cmd-h", Box::new(NoAction), Some(rec_pred), false, None, cx)
        {
            bindings.push(binding);
        }
    }

    // ── Spec §7.1 `gpui-base` built-in conflict patches ──
    // 1. Free `cmd-[` / `cmd-]` on macOS inside non-code inputs so `nav.back`/`nav.forward` work
    //    everywhere except code editors (`Input mode=editor` keeps Outdent/Indent).
    if os.is_mac()
        && let Some(non_editor_pred) = parse_predicate("Input && mode != editor")
    {
        for (key, action_name) in [("cmd-[", "input::Outdent"), ("cmd-]", "input::Indent")] {
            if let Ok(binding) = KeyBinding::load(
                key,
                Box::new(Unbind(action_name.into())),
                Some(non_editor_pred.clone()),
                false,
                None,
                cx,
            ) {
                bindings.push(binding);
            }
        }
    }

    // 2. Free `secondary-.` from `input::ToggleCodeActions` (unused in SpanBay) so `run.stop`
    //    works reliably even while focus sits inside URL bars or the chat composer.
    if let Some(input_pred) = parse_predicate("Input")
        && let Ok(binding) = KeyBinding::load(
            "secondary-.",
            Box::new(Unbind("input::ToggleCodeActions".into())),
            Some(input_pred),
            false,
            None,
            cx,
        )
    {
        bindings.push(binding);
    }

    // 3. Add GNOME/KDE standard `Ctrl+Shift+Z` redo inside `Input` on non-macOS (gpui-base only
    //    binds `ctrl-y`). Plain `"Input"` is required because `os == linux` only checks the
    //    deepest context (`Input` carries no `os` key) and we already gate on `!os.is_mac()`.
    if !os.is_mac()
        && let Some(input_pred) = parse_predicate("Input")
        && let Ok(binding) = KeyBinding::load(
            "ctrl-shift-z",
            Box::new(gpui_kit::component::input::Redo),
            Some(input_pred),
            false,
            None,
            cx,
        )
    {
        bindings.push(binding);
    }

    cx.bind_keys(bindings);
}

/// Applies all keybindings and refreshes native application menus from the updated keymap.
///
/// Must be called at startup AND whenever `shortcuts.overrides` changes so macOS menu key
/// equivalents stay in lockstep with live user overrides.
pub fn bind_keys_and_menus(overrides: &BTreeMap<String, String>, cx: &mut App) {
    bind_app_shortcuts(overrides, cx);

    cx.set_menus(vec![
        Menu {
            name: "SpanBay".into(),
            items: vec![
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Hide SpanBay", HideWindow),
                MenuItem::separator(),
                MenuItem::action("Quit SpanBay", QuitApp),
            ],
            disabled: false,
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New…", NewItem),
                MenuItem::action("New Request Tab", NewTab),
                MenuItem::action("Save", SaveActive),
                MenuItem::separator(),
                MenuItem::action("Close Tab", CloseTab),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Search or Jump To…", TogglePalette),
                MenuItem::action("Command Palette…", OpenCommandPalette),
                MenuItem::action("Keyboard Shortcuts", ToggleShortcutsOverlay),
                MenuItem::separator(),
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::action("Diagnostics & Logs", ToggleDiagnostics),
                MenuItem::separator(),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Reset Zoom", ZoomReset),
            ],
            disabled: false,
        },
        Menu {
            name: "Navigate".into(),
            items: vec![
                MenuItem::action("Back", NavBack),
                MenuItem::action("Forward", NavForward),
            ],
            disabled: false,
        },
    ]);
}
