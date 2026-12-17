//! Theme adapter mapping [`spanbay_desktop::theme::ResolvedPalette`] into GPUI & `gpui-component`.
//!
//! This module lives inside `src/ui/` — the sole boundary permitted to touch `gpui_kit::component`.

use std::sync::{Arc, LazyLock};

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, Rems, SharedString, Window, hsla, px, rems};
use spanbay_desktop::core::model::settings::{
    AppearanceSettings, Density, EditorSettings, Theme as SettingsTheme,
};
use spanbay_desktop::theme::{
    AccentPreset, PaletteId, ResolvedPalette, ResolvedSyntaxPalette, RgbaColor, SyntaxThemeId,
    ThemePreferences, resolve_palette, resolve_palette_with_accent, resolve_syntax_palette,
};

use super::code_editor::update_code_prefs;
use super::syntax_theme::build_highlight_theme;

/// GPUI global storing the resolved SpanBay OKLCH semantic palette, syntax highlighting palette,
/// local theme preferences, and typography/density mode so views can style domain visuals without
/// importing `gpui-component`.
#[derive(Clone)]
struct SpanBayPalette {
    pub colors: Arc<ResolvedPalette>,
    pub syntax: ResolvedSyntaxPalette,
    syntax_previews:
        std::cell::RefCell<std::collections::HashMap<SyntaxThemeId, ResolvedSyntaxPalette>>,
    pub prefs: ThemePreferences,
    pub density: Density,
    pub mono_font_size: u8,
}

impl Global for SpanBayPalette {}

static BASE_PALETTES: LazyLock<[ResolvedPalette; 10]> = LazyLock::new(|| {
    [
        resolve_palette(PaletteId::Qin, false),
        resolve_palette(PaletteId::Qin, true),
        resolve_palette(PaletteId::Han, false),
        resolve_palette(PaletteId::Han, true),
        resolve_palette(PaletteId::Tang, false),
        resolve_palette(PaletteId::Tang, true),
        resolve_palette(PaletteId::Song, false),
        resolve_palette(PaletteId::Song, true),
        resolve_palette(PaletteId::Ming, false),
        resolve_palette(PaletteId::Ming, true),
    ]
});

static PRESET_SWATCHES: LazyLock<[[RgbaColor; 2]; 8]> =
    LazyLock::new(|| AccentPreset::ALL.map(|p| [p.swatch_color(false), p.swatch_color(true)]));

/// Returns a pre-resolved static reference to one of the 10 base SpanBay surface palettes
/// (`5 PaletteId × light/dark`) in $O(1)$ without per-frame JSON `HashMap` lookups.
#[inline]
#[must_use]
pub fn cached_base_palette(palette_id: PaletteId, is_dark: bool) -> &'static ResolvedPalette {
    let idx = match palette_id {
        PaletteId::Qin => 0,
        PaletteId::Han => 2,
        PaletteId::Tang => 4,
        PaletteId::Song => 6,
        PaletteId::Ming => 8,
    } + usize::from(is_dark);
    &BASE_PALETTES[idx]
}

/// Returns the pre-computed sRGB swatch color for `preset` in light or dark mode in $O(1)$ without
/// per-frame OKLCH gamut binary search.
#[inline]
#[must_use]
pub fn cached_preset_swatch_color(preset: AccentPreset, is_dark: bool) -> RgbaColor {
    let idx = match preset {
        AccentPreset::Indigo => 0,
        AccentPreset::Ocean => 1,
        AccentPreset::Teal => 2,
        AccentPreset::Emerald => 3,
        AccentPreset::Amber => 4,
        AccentPreset::Coral => 5,
        AccentPreset::Rose => 6,
        AccentPreset::Violet => 7,
    };
    PRESET_SWATCHES[idx][usize::from(is_dark)]
}

/// Resolves a syntax preview only once for the active theme, and only when a preview is requested.
#[must_use]
pub fn cached_syntax_preview(id: SyntaxThemeId, cx: &App) -> ResolvedSyntaxPalette {
    let Some(theme) = cx.try_global::<SpanBayPalette>() else {
        return resolve_syntax_palette(id, &palette(cx));
    };
    *theme
        .syntax_previews
        .borrow_mut()
        .entry(id)
        .or_insert_with(|| resolve_syntax_palette(id, &theme.colors))
}

/// A prototype pixel size (authored at the default 14px UI font) expressed in rems, so primitive
/// text follows `appearance.ui_font_size` through [`sync_window_scale`]'s rem size.
#[must_use]
pub const fn ui_px(px_at_default: f32) -> Rems {
    rems(px_at_default / 16.0)
}

/// Converts a framework-agnostic [`RgbaColor`] to GPUI [`Hsla`].
#[must_use]
pub fn to_hsla(color: RgbaColor) -> Hsla {
    let (h, s, l, a) = color.to_hsla();
    hsla(h, s, l, a)
}

/// Returns the prototype `--focus-ring` color (`accent_mark` at `0.35` alpha in light mode,
/// `0.42` alpha in dark mode) for MCP-scoped 3px focus halos.
#[must_use]
pub fn mcp_focus_ring_color(cx: &App) -> Hsla {
    let p = palette(cx);
    let alpha = if p.is_dark { 0.42 } else { 0.35 };
    to_hsla(RgbaColor::rgba(
        p.accent_mark.r,
        p.accent_mark.g,
        p.accent_mark.b,
        alpha,
    ))
}

/// Softens a base semantic hue toward the active surface (light) or ink (dark) for `*_light`
/// `ThemeColor` slots without introducing extra JSON keys.
#[must_use]
fn soft_base_hue(base: RgbaColor, resolved: &ResolvedPalette) -> Hsla {
    let target = if resolved.is_dark {
        resolved.ink
    } else {
        resolved.surface
    };
    to_hsla(RgbaColor::rgba(base.r, base.g, base.b, 0.72).composite_over(target))
}

/// Reads a cheaply cloned handle to the currently active SpanBay [`ResolvedPalette`],
/// avoiding holding an immutable borrow of `App` / `Context` across `cx.listener(...)` calls.
#[must_use]
pub fn palette(cx: &App) -> Arc<ResolvedPalette> {
    Arc::clone(&cx.global::<SpanBayPalette>().colors)
}

/// Reads the currently active code syntax highlighting token palette.
#[must_use]
pub fn syntax_palette(cx: &App) -> ResolvedSyntaxPalette {
    cx.global::<SpanBayPalette>().syntax
}

/// Reads the currently active consolidated [`ThemePreferences`] (`palette`, `accent`, `syntax_theme`).
#[must_use]
pub fn theme_prefs(cx: &App) -> ThemePreferences {
    cx.global::<SpanBayPalette>().prefs
}

/// Returns whether compact UI density is currently active.
#[must_use]
pub fn is_compact(cx: &App) -> bool {
    cx.global::<SpanBayPalette>().density == Density::Compact
}

/// Returns the active monospace code font size in logical pixels.
#[must_use]
pub fn mono_font_size(cx: &App) -> u8 {
    cx.global::<SpanBayPalette>().mono_font_size
}

/// Returns the active monospace font family configured on `gpui-component`'s global [`Theme`].
#[must_use]
pub fn mono_font_family(cx: &App) -> SharedString {
    Theme::global(cx).mono_font_family.clone()
}

/// Synchronizes GPUI's window root `rem` scale with `AppearanceSettings::ui_font_size`
/// so all `rems`-based component typography and padding scale cleanly in real time.
pub fn sync_window_scale(appearance: &AppearanceSettings, window: &mut Window) {
    let base_px = f32::from(appearance.ui_font_size.clamp(10, 26));
    // GPUI default rem_size is 16px for 14px UI font scale; map proportionally.
    let rem_px = (base_px / 14.0) * 16.0;
    window.set_rem_size(px(rem_px));
}

/// Resolves whether dark mode should be active from `AppearanceSettings::theme` and window hint.
#[must_use]
pub fn resolve_is_dark(setting: SettingsTheme, system_is_dark: bool) -> bool {
    match setting {
        SettingsTheme::Light => false,
        SettingsTheme::Dark => true,
        SettingsTheme::System => system_is_dark,
    }
}

#[cfg(any(test, feature = "test-support"))]
/// Applies one of the 8 SpanBay eye-care palettes using the default accent and code syntax theme
/// (reading live [`EditorSettings`] from [`crate::bridge::CoreBridge`] when mounted).
pub fn apply_palette(
    palette_id: PaletteId,
    is_dark: bool,
    appearance: &AppearanceSettings,
    cx: &mut App,
) {
    let editor = cx
        .try_global::<crate::bridge::CoreBridge>()
        .map_or_else(EditorSettings::default, |rt| {
            spanbay_desktop::core::app::settings_get(rt.runtime().state()).editor
        });
    apply_theme(
        ThemePreferences {
            palette: palette_id,
            ..ThemePreferences::default()
        },
        is_dark,
        appearance,
        &editor,
        cx,
    );
}

/// Applies the full SpanBay visual theme (`palette` × `accent` × `syntax_theme` × light/dark) and
/// global [`EditorSettings`] to [`SpanBayPalette`], `SpanBayCodePrefs`, and `gpui-component`'s
/// global [`Theme`] (including its syntax highlight theme, `mono_font_family`, and `mono_font_size`)
/// atomically so every surface, code editor, viewer, diff, and Markdown code block updates in
/// a single frame.
pub fn apply_theme(
    prefs: ThemePreferences,
    is_dark: bool,
    appearance: &AppearanceSettings,
    editor: &EditorSettings,
    cx: &mut App,
) {
    let resolved = resolve_palette_with_accent(prefs.palette, prefs.accent, is_dark);
    let syntax = resolve_syntax_palette(prefs.syntax_theme, &resolved);
    let highlight = build_highlight_theme(&resolved, &syntax, editor.highlight_active_line);
    let code_cfg = update_code_prefs(editor, appearance, cx);
    cx.set_global(SpanBayPalette {
        colors: Arc::new(resolved.clone()),
        syntax,
        syntax_previews: std::cell::RefCell::new(std::collections::HashMap::new()),
        prefs,
        density: appearance.density,
        mono_font_size: appearance.mono_font_size,
    });

    let mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        theme.font_size = px(f32::from(appearance.ui_font_size));
        theme.mono_font_size = px(f32::from(code_cfg.font_size_px));
        theme.mono_font_family = code_cfg.font_family.clone();
        theme.radius = px(6.0);
        theme.radius_lg = px(10.0);
        // Disable the 3px outer focus ring (which paints a thick unblurred halo and clips inside
        // scroll containers); focused inputs show a crisp 1px accent border via `c.ring` instead.
        theme.focus_ring = false;
        theme.highlight_theme = highlight;

        let ui_mark = if is_dark {
            resolved.accent_mark
        } else {
            resolved.accent
        };

        let c = &mut theme.colors;
        c.background = to_hsla(resolved.surface);
        c.foreground = to_hsla(resolved.ink);
        c.accordion = to_hsla(resolved.surface);
        c.skeleton = to_hsla(resolved.sunken);
        c.border = to_hsla(resolved.line_strong.composite_over(resolved.surface));
        c.input = to_hsla(resolved.line_strong.composite_over(resolved.surface));
        c.ring = to_hsla(ui_mark);
        c.caret = to_hsla(ui_mark);
        c.drag_border = to_hsla(resolved.accent_mark);
        c.drop_target = to_hsla(resolved.accent_soft);
        c.selection = to_hsla(resolved.accent_soft);

        c.primary = to_hsla(resolved.accent);
        c.primary_hover = to_hsla(resolved.accent_hover);
        c.primary_active = to_hsla(resolved.accent_hover);
        c.primary_foreground = to_hsla(resolved.on_accent);

        c.secondary = to_hsla(resolved.surface_2);
        c.secondary_hover = to_hsla(resolved.hover.composite_over(resolved.surface_2));
        c.secondary_active = to_hsla(resolved.press.composite_over(resolved.surface_2));
        c.secondary_foreground = to_hsla(resolved.ink);

        c.accent = to_hsla(resolved.accent_soft);
        c.accent_foreground = to_hsla(resolved.accent_ink);
        c.muted = to_hsla(resolved.sunken);
        c.muted_foreground = to_hsla(resolved.muted);

        c.popover = to_hsla(resolved.overlay);
        c.popover_foreground = to_hsla(resolved.ink);
        c.overlay = to_hsla(resolved.scrim);
        c.window_border = to_hsla(resolved.page_edge.composite_over(resolved.canvas));

        c.scrollbar = to_hsla(RgbaColor::rgba(
            resolved.surface.r,
            resolved.surface.g,
            resolved.surface.b,
            0.0,
        ));
        c.scrollbar_thumb = to_hsla(RgbaColor::rgba(
            resolved.faint.r,
            resolved.faint.g,
            resolved.faint.b,
            0.55,
        ));
        c.scrollbar_thumb_hover = to_hsla(resolved.faint);

        c.sidebar = to_hsla(resolved.canvas);
        c.sidebar_foreground = to_hsla(resolved.ink_2);
        c.sidebar_border = to_hsla(resolved.line.composite_over(resolved.canvas));
        c.sidebar_accent = to_hsla(resolved.selected);
        c.sidebar_accent_foreground = to_hsla(resolved.ink);
        c.sidebar_primary = to_hsla(resolved.accent);
        c.sidebar_primary_foreground = to_hsla(resolved.on_accent);

        c.title_bar = to_hsla(resolved.canvas);
        c.title_bar_border = to_hsla(resolved.line.composite_over(resolved.canvas));
        c.status_bar = to_hsla(resolved.pane);
        c.status_bar_border = to_hsla(resolved.line.composite_over(resolved.pane));

        c.description_list_label = to_hsla(resolved.pane);
        c.description_list_label_foreground = to_hsla(resolved.muted);

        c.list = to_hsla(resolved.pane);
        c.list_even = to_hsla(resolved.surface);
        c.list_head = to_hsla(resolved.pane);
        c.list_hover = to_hsla(resolved.hover.composite_over(resolved.pane));
        c.list_active = to_hsla(resolved.selected_row);
        c.list_active_border = to_hsla(resolved.accent_line.composite_over(resolved.selected_row));

        c.table = to_hsla(resolved.surface);
        c.table_even = to_hsla(resolved.surface_2);
        c.table_head = to_hsla(resolved.pane);
        c.table_head_foreground = to_hsla(resolved.muted);
        c.table_foot = to_hsla(resolved.pane);
        c.table_foot_foreground = to_hsla(resolved.muted);
        c.table_hover = to_hsla(resolved.hover.composite_over(resolved.surface));
        c.table_active = to_hsla(resolved.selected_row);
        c.table_active_border = to_hsla(resolved.accent_line.composite_over(resolved.selected_row));
        c.table_row_border = to_hsla(resolved.line.composite_over(resolved.surface));

        c.tab_bar = to_hsla(resolved.pane);
        c.tab_bar_segmented = to_hsla(resolved.sunken);
        c.tab = to_hsla(resolved.pane);
        c.tab_foreground = to_hsla(resolved.muted);
        c.tab_active = to_hsla(resolved.surface);
        c.tab_active_foreground = to_hsla(resolved.accent_ink);

        // Bare status tokens (`success`/`warning`/`danger`/`info`) serve foreground text/icon/border
        // roles in kit widgets (`Alert`, `Notification`, `Tag::outline`, `Button::*.outline()`,
        // `InputGroup`), while `*_foreground` stays >= 4.5 when used as a solid fill (e.g. Linux
        // `TitleBar` close hover). Solid action buttons use `button_*` mapped to `*_fill*` below.
        let status_fg = to_hsla(if is_dark {
            resolved.canvas
        } else {
            resolved.on_status
        });
        c.success = to_hsla(resolved.ok);
        c.success_hover = to_hsla(if is_dark {
            resolved.ok
        } else {
            resolved.ok_fill_hover
        });
        c.success_active = c.success_hover;
        c.success_foreground = status_fg;

        c.warning = to_hsla(resolved.warn);
        c.warning_hover = to_hsla(if is_dark {
            resolved.warn
        } else {
            resolved.warn_fill_hover
        });
        c.warning_active = c.warning_hover;
        c.warning_foreground = status_fg;

        c.danger = to_hsla(resolved.bad);
        c.danger_hover = to_hsla(if is_dark {
            resolved.bad
        } else {
            resolved.bad_fill_hover
        });
        c.danger_active = c.danger_hover;
        c.danger_foreground = status_fg;

        c.info = to_hsla(resolved.accent_mark);
        c.info_hover = to_hsla(if is_dark {
            resolved.accent_mark
        } else {
            resolved.accent_hover
        });
        c.info_active = c.info_hover;
        c.info_foreground = status_fg;

        c.button = to_hsla(resolved.surface);
        c.button_hover = to_hsla(resolved.hover.composite_over(resolved.surface));
        c.button_active = to_hsla(resolved.press.composite_over(resolved.surface));
        c.button_foreground = to_hsla(resolved.ink);
        c.button_primary = c.primary;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        c.button_primary_foreground = c.primary_foreground;
        c.button_secondary = c.secondary;
        c.button_secondary_hover = c.secondary_hover;
        c.button_secondary_active = c.secondary_active;
        c.button_secondary_foreground = c.secondary_foreground;
        c.button_success = to_hsla(resolved.ok_fill);
        c.button_success_hover = to_hsla(resolved.ok_fill_hover);
        c.button_success_active = to_hsla(resolved.ok_fill_hover);
        c.button_success_foreground = to_hsla(resolved.on_status);
        c.button_warning = to_hsla(resolved.warn_fill);
        c.button_warning_hover = to_hsla(resolved.warn_fill_hover);
        c.button_warning_active = to_hsla(resolved.warn_fill_hover);
        c.button_warning_foreground = to_hsla(resolved.on_status);
        c.button_danger = to_hsla(resolved.bad_fill);
        c.button_danger_hover = to_hsla(resolved.bad_fill_hover);
        c.button_danger_active = to_hsla(resolved.bad_fill_hover);
        c.button_danger_foreground = to_hsla(resolved.on_status);
        c.button_info = to_hsla(resolved.accent);
        c.button_info_hover = to_hsla(resolved.accent_hover);
        c.button_info_active = to_hsla(resolved.accent_hover);
        c.button_info_foreground = to_hsla(resolved.on_accent);

        c.link = to_hsla(resolved.accent_ink);
        c.link_hover = to_hsla(ui_mark);
        c.link_active = to_hsla(resolved.accent_hover);

        c.switch = to_hsla(resolved.line_control.composite_over(resolved.surface));
        c.switch_thumb = to_hsla(resolved.surface);
        c.slider_bar = to_hsla(ui_mark);
        c.slider_thumb = to_hsla(resolved.surface);
        c.progress_bar = to_hsla(ui_mark);
        c.list_highlight_foreground = to_hsla(resolved.accent_ink);
        c.group_box = to_hsla(resolved.pane);
        c.group_box_foreground = to_hsla(resolved.ink);

        c.chart_1 = to_hsla(resolved.chart_1);
        c.chart_2 = to_hsla(resolved.chart_2);
        c.chart_3 = to_hsla(resolved.chart_3);
        c.chart_4 = to_hsla(resolved.chart_4);
        c.chart_5 = to_hsla(resolved.chart_5);
        c.chart_bullish = to_hsla(resolved.ok);
        c.chart_bearish = to_hsla(resolved.bad);
        c.chart_grid = to_hsla(resolved.line.composite_over(resolved.surface));

        c.red = to_hsla(resolved.bad);
        c.red_light = soft_base_hue(resolved.bad, &resolved);
        c.green = to_hsla(resolved.ok);
        c.green_light = soft_base_hue(resolved.ok, &resolved);
        c.blue = to_hsla(resolved.env_blue);
        c.blue_light = soft_base_hue(resolved.env_blue, &resolved);
        c.yellow = to_hsla(resolved.warn);
        c.yellow_light = soft_base_hue(resolved.warn, &resolved);
        c.cyan = to_hsla(resolved.env_teal);
        c.cyan_light = soft_base_hue(resolved.env_teal, &resolved);
        c.magenta = to_hsla(resolved.env_purple);
        c.magenta_light = soft_base_hue(resolved.env_purple, &resolved);
    });
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn syntax_preview_changes_when_the_active_theme_is_replaced(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            let appearance = AppearanceSettings::default();
            apply_palette(PaletteId::Ming, false, &appearance, cx);
            let light = cached_syntax_preview(SyntaxThemeId::FollowPalette, cx);
            apply_palette(PaletteId::Tang, true, &appearance, cx);
            let dark = cached_syntax_preview(SyntaxThemeId::FollowPalette, cx);
            assert!(!light.is_dark);
            assert!(dark.is_dark);
            assert_ne!(light.key, dark.key);
        });
    }
}
