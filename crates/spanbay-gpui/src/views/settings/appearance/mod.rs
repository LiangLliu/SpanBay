//! Modular `Settings › Appearance` studio organized into three non-stacked domain bands:
//! 1. **Theme & Accent Studio** (`theme_studio`): visual light/dark/system mode cards,
//!    customizable theme accent color (follow palette, 8 OKLCH swatches, or `#RRGGBB` hex),
//!    and 5 miniature OKLCH dynasty eye-care surface palettes.
//! 2. **Interface Typography** (`typography_layout`): UI font scale slider paired with a live
//!    workbench specimen.
//! 3. **Workspace Layout** (`typography_layout`): 2-column visual domain cards for density and
//!    sidebar layout.
//!
//! Global code & editor preferences (syntax theme, monospace typography, indentation,
//! display, and editing behavior) live in `Settings › Code & Editor` ([`super::editor`]).

mod palette_grid;
mod theme_studio;
mod typography_layout;

use std::sync::Arc;

use gpui_kit::{Context, ParentElement as _, Styled as _, px};
use spanbay_desktop::theme::{
    AccentPreset, PaletteId, ResolvedPalette, SyntaxThemeId, resolve_palette_with_accent,
};

use crate::ui::{palette, v_col};

use super::SettingsView;

/// Renders the refactored `Settings › Appearance` page.
pub fn render_appearance(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let is_dark = palette(cx).is_dark;
    v_col()
        .w_full()
        .gap(px(20.0))
        .child(theme_studio::render_theme_studio(view, is_dark, cx))
        .child(typography_layout::render_typography_section(view, cx))
        .child(typography_layout::render_layout_motion_section(view, cx))
}

impl SettingsView {
    pub(super) fn mode_preview_palettes(&self) -> (Arc<ResolvedPalette>, Arc<ResolvedPalette>) {
        let key = (self.theme_prefs.palette, self.theme_prefs.accent);
        if let Some((cached_key, pair)) = self.mode_preview_cache.borrow().as_ref()
            && *cached_key == key
        {
            return pair.clone();
        }
        let pair = (
            Arc::new(resolve_palette_with_accent(key.0, key.1, false)),
            Arc::new(resolve_palette_with_accent(key.0, key.1, true)),
        );
        *self.mode_preview_cache.borrow_mut() = Some((key, pair.clone()));
        pair
    }
}

pub(crate) fn palette_name(pid: PaletteId, cx: &gpui_kit::App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match pid {
        PaletteId::Qin => s.palette_qin_name(),
        PaletteId::Han => s.palette_han_name(),
        PaletteId::Tang => s.palette_tang_name(),
        PaletteId::Song => s.palette_song_name(),
        PaletteId::Ming => s.palette_ming_name(),
    }
}

pub(crate) fn palette_subtitle(pid: PaletteId, cx: &gpui_kit::App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match pid {
        PaletteId::Qin => s.palette_qin_sub(),
        PaletteId::Han => s.palette_han_sub(),
        PaletteId::Tang => s.palette_tang_sub(),
        PaletteId::Song => s.palette_song_sub(),
        PaletteId::Ming => s.palette_ming_sub(),
    }
}

pub(crate) fn accent_preset_name(preset: AccentPreset, cx: &gpui_kit::App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match preset {
        AccentPreset::Indigo => s.appearance_accent_indigo(),
        AccentPreset::Ocean => s.appearance_accent_ocean(),
        AccentPreset::Teal => s.appearance_accent_teal(),
        AccentPreset::Emerald => s.appearance_accent_emerald(),
        AccentPreset::Amber => s.appearance_accent_amber(),
        AccentPreset::Coral => s.appearance_accent_coral(),
        AccentPreset::Rose => s.appearance_accent_rose(),
        AccentPreset::Violet => s.appearance_accent_violet(),
    }
}

pub(crate) fn syntax_theme_name(id: SyntaxThemeId, cx: &gpui_kit::App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match id {
        SyntaxThemeId::Catppuccin => s.appearance_syntax_catppuccin_name(),
        SyntaxThemeId::RosePine => s.appearance_syntax_rose_pine_name(),
        SyntaxThemeId::TokyoNight => s.appearance_syntax_tokyo_night_name(),
        SyntaxThemeId::GitHub => s.appearance_syntax_github_name(),
        SyntaxThemeId::OnePro => s.appearance_syntax_one_pro_name(),
        SyntaxThemeId::FollowPalette => s.appearance_syntax_follow_name(),
    }
}

pub(crate) fn syntax_theme_sub(id: SyntaxThemeId, cx: &gpui_kit::App) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match id {
        SyntaxThemeId::Catppuccin => s.appearance_syntax_catppuccin_sub(),
        SyntaxThemeId::RosePine => s.appearance_syntax_rose_pine_sub(),
        SyntaxThemeId::TokyoNight => s.appearance_syntax_tokyo_night_sub(),
        SyntaxThemeId::GitHub => s.appearance_syntax_github_sub(),
        SyntaxThemeId::OnePro => s.appearance_syntax_one_pro_sub(),
        SyntaxThemeId::FollowPalette => s.appearance_syntax_follow_sub(),
    }
}
