//! UI-framework-agnostic OKLCH design token compiler reading `tokens/tokens.json`.
//!
//! Resolves all 5 curated dynasty eye-care palettes (`qin`, `han`, `tang`, `song`, `ming`) in
//! light/dark modes (10 variants) into concrete [`RgbaColor`] / HSLA values with post-merge alias
//! and alpha resolution, Björn Ottosson's OKLCH→sRGB gamut mapping (shared with `xtask check-tokens`),
//! optional theme accent overrides ([`AccentChoice`]), and light/dark-paired code syntax themes
//! ([`SyntaxThemeId`]).

pub mod accent;
pub(crate) mod math;
pub mod syntax;

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use spanbay_core::logging::{LogLevel, log_line};

pub use accent::{
    AccentChoice, AccentPreset, apply_accent_override, format_hex_rgb, parse_hex_rgb,
};
pub use syntax::{ResolvedSyntaxPalette, SyntaxThemeId, resolve_syntax_palette};

pub(crate) use math::{oklch_to_rgb, rgb_to_oklch};

/// Cohesive local visual theme configuration combining surface palette, theme accent color,
/// and code syntax highlighting scheme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePreferences {
    pub palette: PaletteId,
    pub accent: AccentChoice,
    pub syntax_theme: SyntaxThemeId,
}

const TOKENS_JSON: &str = include_str!("../../../../tokens/tokens.json");

/// The 5 curated SpanBay dynasty eye-care colour palettes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PaletteId {
    Qin,
    Han,
    Tang,
    Song,
    #[default]
    Ming,
}

impl<'de> Deserialize<'de> for PaletteId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        let mapped = match raw.to_ascii_lowercase().as_str() {
            "qin" | "graphite" => Self::Qin,
            "han" | "cinnabar" => Self::Han,
            "tang" | "amber" => Self::Tang,
            "song" | "sage" | "emerald" | "celadon" => Self::Song,
            "ming" | "slate" | "ocean" | "nord" | "violet" => Self::Ming,
            other => {
                log_line(
                    LogLevel::Warn,
                    "theme",
                    &format!("unknown persisted palette `{other}`, falling back to `ming`"),
                );
                Self::Ming
            }
        };
        Ok(mapped)
    }
}

impl PaletteId {
    pub const ALL: [Self; 5] = [Self::Qin, Self::Han, Self::Tang, Self::Song, Self::Ming];

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Qin => "qin",
            Self::Han => "han",
            Self::Tang => "tang",
            Self::Song => "song",
            Self::Ming => "ming",
        }
    }

    #[must_use]
    pub const fn label(self, lang: spanbay_core::model::settings::Language) -> &'static str {
        let s = crate::i18n::tr(lang).settings();
        match self {
            Self::Qin => s.palette_qin_name(),
            Self::Han => s.palette_han_name(),
            Self::Tang => s.palette_tang_name(),
            Self::Song => s.palette_song_name(),
            Self::Ming => s.palette_ming_name(),
        }
    }
}

/// Concrete sRGB + alpha colour (independent of any rendering toolkit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl RgbaColor {
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Converts to normalized `(h, s, l, a)` where each channel is in `0.0..=1.0`
    /// (matches GPUI `hsla(h, s, l, a)` directly).
    #[must_use]
    pub fn to_hsla(self) -> (f32, f32, f32, f32) {
        let r = f32::from(self.r) / 255.0;
        let g = f32::from(self.g) / 255.0;
        let b = f32::from(self.b) / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) * 0.5;
        let d = max - min;
        if d <= 1e-6 {
            return (0.0, 0.0, l, self.a);
        }
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let mut h = if (max - r).abs() <= 1e-6 {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() <= 1e-6 {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
        (
            h.clamp(0.0, 1.0),
            s.clamp(0.0, 1.0),
            l.clamp(0.0, 1.0),
            self.a.clamp(0.0, 1.0),
        )
    }

    /// Composites translucent `self` over opaque `bg`.
    #[must_use]
    pub fn composite_over(self, bg: Self) -> Self {
        let [r, g, b] = math::composite_rgb(
            [self.r, self.g, self.b],
            f64::from(self.a),
            [bg.r, bg.g, bg.b],
        );
        Self::rgb(r, g, b)
    }
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two opaque sRGB colors.
#[must_use]
pub fn wcag_contrast(a: RgbaColor, b: RgbaColor) -> f64 {
    math::wcag_contrast_rgb([a.r, a.g, a.b], [b.r, b.g, b.b])
}

/// All resolved semantic tokens for one `(PaletteId, is_dark)` configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPalette {
    pub palette: PaletteId,
    pub is_dark: bool,

    // Surfaces (strictly monotonic: canvas < sunken < pane < surface < surface_2 < overlay)
    pub canvas: RgbaColor,
    pub pane: RgbaColor,
    pub surface: RgbaColor,
    pub surface_2: RgbaColor,
    pub sunken: RgbaColor,
    pub overlay: RgbaColor,

    // Typography
    pub ink: RgbaColor,
    pub ink_2: RgbaColor,
    pub muted: RgbaColor,
    pub faint: RgbaColor,

    // Borders & interaction states
    pub line: RgbaColor,
    pub line_strong: RgbaColor,
    pub line_control: RgbaColor,
    pub hover: RgbaColor,
    pub press: RgbaColor,
    pub selected: RgbaColor,
    pub selected_row: RgbaColor,
    pub page_edge: RgbaColor,
    pub scrim: RgbaColor,
    /// Inset top-edge highlight of raised overlay cards (dialogs).
    pub overlay_highlight: RgbaColor,

    // Brand accent & focus
    pub accent: RgbaColor,
    pub accent_hover: RgbaColor,
    pub accent_mark: RgbaColor,
    pub accent_ink: RgbaColor,
    pub accent_soft: RgbaColor,
    pub accent_line: RgbaColor,
    pub on_accent: RgbaColor,

    // Status semantics (text + solid fills + fixed white on_status)
    pub ok: RgbaColor,
    pub ok_fill: RgbaColor,
    pub ok_fill_hover: RgbaColor,
    pub ok_soft: RgbaColor,
    pub ok_line: RgbaColor,
    pub warn: RgbaColor,
    pub warn_fill: RgbaColor,
    pub warn_fill_hover: RgbaColor,
    pub warn_soft: RgbaColor,
    pub warn_line: RgbaColor,
    pub bad: RgbaColor,
    pub bad_fill: RgbaColor,
    pub bad_fill_hover: RgbaColor,
    pub bad_soft: RgbaColor,
    pub bad_line: RgbaColor,
    pub on_status: RgbaColor,
    pub live: RgbaColor,

    // Fixed environment & categorical chart hues
    pub env_blue: RgbaColor,
    pub env_purple: RgbaColor,
    pub env_teal: RgbaColor,
    pub chart_1: RgbaColor,
    pub chart_2: RgbaColor,
    pub chart_3: RgbaColor,
    pub chart_4: RgbaColor,
    pub chart_5: RgbaColor,

    // HTTP methods
    pub m_get: RgbaColor,
    pub m_post: RgbaColor,
    pub m_put: RgbaColor,
    pub m_patch: RgbaColor,
    pub m_delete: RgbaColor,

    // Timing phases
    pub ph_dns: RgbaColor,
    pub ph_connect: RgbaColor,
    pub ph_tls: RgbaColor,
    pub ph_wait: RgbaColor,
    pub ph_recv: RgbaColor,

    // Diff & syntax highlighting
    pub diff_add: RgbaColor,
    pub diff_add_bg: RgbaColor,
    pub diff_del: RgbaColor,
    pub diff_del_bg: RgbaColor,
    pub tk_key: RgbaColor,
    pub tk_str: RgbaColor,
    pub tk_num: RgbaColor,
    pub tk_kw: RgbaColor,
    pub tk_com: RgbaColor,
    pub tk_fn: RgbaColor,
    pub bubble_user: RgbaColor,
}

type ColorMap = HashMap<String, RgbaColor>;

struct ParsedTokens {
    variants: HashMap<(PaletteId, bool), ColorMap>,
}

static PARSED: LazyLock<ParsedTokens> = LazyLock::new(parse_embedded_tokens);

/// Resolves a concrete semantic colour palette from embedded `tokens/tokens.json`.
#[must_use]
pub fn resolve_palette(palette: PaletteId, is_dark: bool) -> ResolvedPalette {
    let db = &*PARSED;
    let fallback = if is_dark {
        RgbaColor::rgb(28, 32, 38)
    } else {
        RgbaColor::rgb(245, 247, 250)
    };
    let map = db.variants.get(&(palette, is_dark));
    let get =
        |key: &str| -> RgbaColor { map.and_then(|m| m.get(key).copied()).unwrap_or(fallback) };

    ResolvedPalette {
        palette,
        is_dark,
        canvas: get("canvas"),
        pane: get("pane"),
        surface: get("surface"),
        surface_2: get("surface-2"),
        sunken: get("sunken"),
        overlay: get("overlay"),
        ink: get("ink"),
        ink_2: get("ink-2"),
        muted: get("muted"),
        faint: get("faint"),
        line: get("line"),
        line_strong: get("line-strong"),
        line_control: get("line-control"),
        hover: get("hover"),
        press: get("press"),
        selected: get("selected"),
        selected_row: get("selected-row"),
        page_edge: get("page-edge"),
        scrim: get("scrim"),
        overlay_highlight: get("overlay-highlight"),
        accent: get("accent"),
        accent_hover: get("accent-hover"),
        accent_mark: get("accent-mark"),
        accent_ink: get("accent-ink"),
        accent_soft: get("accent-soft"),
        accent_line: get("accent-line"),
        on_accent: get("on-accent"),
        ok: get("ok"),
        ok_fill: get("ok-fill"),
        ok_fill_hover: get("ok-fill-hover"),
        ok_soft: get("ok-soft"),
        ok_line: get("ok-line"),
        warn: get("warn"),
        warn_fill: get("warn-fill"),
        warn_fill_hover: get("warn-fill-hover"),
        warn_soft: get("warn-soft"),
        warn_line: get("warn-line"),
        bad: get("bad"),
        bad_fill: get("bad-fill"),
        bad_fill_hover: get("bad-fill-hover"),
        bad_soft: get("bad-soft"),
        bad_line: get("bad-line"),
        on_status: get("on-status"),
        live: get("live"),
        env_blue: get("env-blue"),
        env_purple: get("env-purple"),
        env_teal: get("env-teal"),
        chart_1: get("chart-1"),
        chart_2: get("chart-2"),
        chart_3: get("chart-3"),
        chart_4: get("chart-4"),
        chart_5: get("chart-5"),
        m_get: get("m-get"),
        m_post: get("m-post"),
        m_put: get("m-put"),
        m_patch: get("m-patch"),
        m_delete: get("m-delete"),
        ph_dns: get("ph-dns"),
        ph_connect: get("ph-connect"),
        ph_tls: get("ph-tls"),
        ph_wait: get("ph-wait"),
        ph_recv: get("ph-recv"),
        diff_add: get("diff-add"),
        diff_add_bg: get("diff-add-bg"),
        diff_del: get("diff-del"),
        diff_del_bg: get("diff-del-bg"),
        tk_key: get("tk-key"),
        tk_str: get("tk-str"),
        tk_num: get("tk-num"),
        tk_kw: get("tk-kw"),
        tk_com: get("tk-com"),
        tk_fn: get("tk-fn"),
        bubble_user: get("bubble-user"),
    }
}

/// Resolves a concrete semantic colour palette with an optional theme accent override applied.
#[must_use]
pub fn resolve_palette_with_accent(
    palette: PaletteId,
    accent: AccentChoice,
    is_dark: bool,
) -> ResolvedPalette {
    let mut resolved = resolve_palette(palette, is_dark);
    apply_accent_override(&mut resolved, accent);
    resolved
}

fn parse_embedded_tokens() -> ParsedTokens {
    let root: Value = serde_json::from_str(TOKENS_JSON).unwrap_or(Value::Null);
    let base_light = root.get("light").and_then(Value::as_object);
    let base_dark = root.get("dark").and_then(Value::as_object);
    let palettes_obj = root.get("palettes").and_then(Value::as_object);

    let mut variants = HashMap::new();
    for pid in PaletteId::ALL {
        for (is_dark, mode_key, base_opt) in
            [(false, "light", base_light), (true, "dark", base_dark)]
        {
            let mut merged = base_opt.cloned().unwrap_or_default();
            if pid != PaletteId::Ming
                && let Some(ov) = palettes_obj
                    .and_then(|p| p.get(pid.id()))
                    .and_then(|e| e.get(mode_key))
                    .and_then(Value::as_object)
            {
                for (k, v) in ov {
                    merged.insert(k.clone(), v.clone());
                }
            }
            variants.insert((pid, is_dark), resolve_merged_object(&merged));
        }
    }

    ParsedTokens { variants }
}

/// Resolves a post-merge raw JSON token table in three passes:
/// 1) solid OKLCH/hex literals, 2) string aliases, 3) alpha references.
fn resolve_merged_object(obj: &Map<String, Value>) -> ColorMap {
    let mut out = HashMap::with_capacity(obj.len());

    // Pass 1: direct solid colors.
    for (k, v) in obj {
        if let Some(rgb) = parse_solid(v) {
            out.insert(k.clone(), rgb);
        }
    }

    // Pass 2: string aliases referencing another solid token (bounded fixed-point).
    for _ in 0..8 {
        let mut progressed = false;
        for (k, v) in obj {
            if out.contains_key(k) {
                continue;
            }
            if let Some(target) = v.as_str()
                && !target.starts_with('#')
                && let Some(&resolved) = out.get(target)
            {
                out.insert(k.clone(), resolved);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    // Pass 3: translucent alpha objects resolved against the active palette's merged solids.
    for (k, v) in obj {
        if out.contains_key(k) {
            continue;
        }
        let Some(map) = v.as_object() else {
            continue;
        };
        let Some(alpha) = map.get("a").and_then(Value::as_f64) else {
            continue;
        };
        let Some(of) = map.get("of") else {
            continue;
        };
        let base = parse_solid(of).or_else(|| of.as_str().and_then(|name| out.get(name).copied()));
        if let Some(base) = base {
            out.insert(
                k.clone(),
                RgbaColor::rgba(base.r, base.g, base.b, alpha as f32),
            );
        }
    }

    out
}

fn parse_solid(v: &Value) -> Option<RgbaColor> {
    if let Some(arr) = v.as_array()
        && arr.len() == 3
    {
        let l = arr[0].as_f64()?;
        let c = arr[1].as_f64()?;
        let h = arr[2].as_f64()?;
        let [r, g, b] = math::oklch_to_rgb(l, c, h);
        return Some(RgbaColor::rgb(r, g, b));
    }
    let [r, g, b] = math::parse_hex_rgb6(v.as_str()?)?;
    Some(RgbaColor::rgb(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_8_variants_with_post_merge_alphas_and_wcag_floors() {
        let ming_l = resolve_palette(PaletteId::Ming, false);
        let ming_d = resolve_palette(PaletteId::Ming, true);
        assert!(ming_l.surface.r > 230 && ming_d.surface.r < 60);

        // Post-merge alpha resolution: tang/light `line` must derive from tang's warm `ink`, not ming's.
        let tang_l = resolve_palette(PaletteId::Tang, false);
        assert_eq!(
            (tang_l.line.r, tang_l.line.g, tang_l.line.b),
            (tang_l.ink.r, tang_l.ink.g, tang_l.ink.b)
        );
        assert_ne!(
            (tang_l.line.r, tang_l.line.g, tang_l.line.b),
            (ming_l.ink.r, ming_l.ink.g, ming_l.ink.b)
        );

        for pid in PaletteId::ALL {
            for dark in [false, true] {
                let p = resolve_palette(pid, dark);
                let (h, s, l, a) = p.accent.to_hsla();
                assert!((0.0..=1.0).contains(&h));
                assert!((0.0..=1.0).contains(&s));
                assert!((0.0..=1.0).contains(&l));
                assert!((a - 1.0).abs() < 1e-4);

                // Every status fill + on_status must sustain WCAG AA >= 4.5 (incl. graphite/dark).
                for (name, bg) in [
                    ("ok_fill", p.ok_fill),
                    ("ok_fill_hover", p.ok_fill_hover),
                    ("warn_fill", p.warn_fill),
                    ("warn_fill_hover", p.warn_fill_hover),
                    ("bad_fill", p.bad_fill),
                    ("bad_fill_hover", p.bad_fill_hover),
                ] {
                    let ratio = wcag_contrast(p.on_status, bg);
                    assert!(
                        ratio >= 4.5,
                        "{pid:?} dark={dark} on_status on {name}: {ratio:.2} < 4.5"
                    );
                }

                // Faint text & accent_mark must sustain >= 4.5 across all 6 surfaces.
                for surf in [
                    p.canvas,
                    p.sunken,
                    p.pane,
                    p.surface,
                    p.surface_2,
                    p.overlay,
                ] {
                    assert!(wcag_contrast(p.faint, surf) >= 4.5);
                    assert!(wcag_contrast(p.accent_mark, surf) >= 4.5);
                    assert!(wcag_contrast(p.live, surf) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn accent_overrides_guarantee_wcag_aa_across_all_palettes_and_custom_hexes() {
        let custom_samples = [0xFFEB3B, 0x00E5FF, 0xE11D48, 0x10B981, 0x6366F1, 0x18181B];
        let mut choices: Vec<AccentChoice> = AccentPreset::ALL
            .into_iter()
            .map(AccentChoice::Preset)
            .collect();
        choices.extend(custom_samples.into_iter().map(AccentChoice::Custom));

        for pid in PaletteId::ALL {
            for dark in [false, true] {
                for choice in &choices {
                    let p = resolve_palette_with_accent(pid, *choice, dark);
                    let btn_ratio = wcag_contrast(p.accent, p.on_accent);
                    let ink_surface = wcag_contrast(p.accent_ink, p.surface);
                    let ink_overlay = wcag_contrast(p.accent_ink, p.overlay);
                    let ink_soft = wcag_contrast(p.accent_ink, p.accent_soft);
                    let mark_surface = wcag_contrast(p.accent_mark, p.surface);
                    assert!(
                        btn_ratio >= 4.5,
                        "{pid:?} dark={dark} {choice:?} button contrast {btn_ratio:.2} < 4.5"
                    );
                    assert!(
                        ink_surface >= 4.5 && ink_overlay >= 4.5 && ink_soft >= 4.5,
                        "{pid:?} dark={dark} {choice:?} ink contrast ({ink_surface:.2}, {ink_overlay:.2}, {ink_soft:.2}) < 4.5"
                    );
                    assert!(
                        mark_surface >= 4.5,
                        "{pid:?} dark={dark} {choice:?} mark contrast {mark_surface:.2} < 4.5"
                    );
                }
            }
        }

        assert_eq!(parse_hex_rgb("#3b82f6"), Some(0x3B82F6));
        assert_eq!(parse_hex_rgb("f0a"), Some(0xFF00AA));
        assert_eq!(parse_hex_rgb("not-hex"), None);
    }

    #[test]
    fn syntax_themes_keep_legible_contrast_on_all_8_variants() {
        for pid in PaletteId::ALL {
            for dark in [false, true] {
                let p = resolve_palette(pid, dark);
                for st in SyntaxThemeId::ALL {
                    let syn = resolve_syntax_palette(st, &p);
                    for (name, fg) in [
                        ("key", syn.key),
                        ("string", syn.string),
                        ("number", syn.number),
                        ("boolean", syn.boolean),
                        ("keyword", syn.keyword),
                    ] {
                        let ratio_surface = wcag_contrast(fg, p.surface);
                        let ratio_sunken = wcag_contrast(fg, p.sunken);
                        assert!(
                            ratio_surface >= 4.0 && ratio_sunken >= 3.8,
                            "{st:?}.{name} on {pid:?} dark={dark}: surface={ratio_surface:.2}, sunken={ratio_sunken:.2}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn native_and_prototype_selected_row_and_bubble_user_formulas_match_across_every_dynasty() {
        let app_js = include_str!("../../../../prototype/js/app.js");
        assert!(
            app_js.contains("const [surfL] = rgbToOklch(surfRgb);")
                && app_js.contains(
                    "const selRow = oklchToRgb(Math.min(0.42, surfL + 0.064), Math.min(cMain * 0.16, 0.028), hue);"
                )
                && app_js.contains(
                    "const bubble = oklchToRgb(Math.min(0.40, surfL + 0.038), Math.min(cMain * 0.16, 0.028), hue);"
                ),
            "prototype/js/app.js dark synthesizeAccentRamp must derive selectedRow/bubbleUser from surfL"
        );

        let parse_proto_surface = |mode_block: &str, key: &str| -> [u8; 3] {
            let line = mode_block
                .lines()
                .find(|l| l.trim_start().starts_with(key))
                .expect("dynasty row in NATIVE_PALETTE_HEX");
            let after_surf = line
                .split("surface: [")
                .nth(1)
                .and_then(|s| s.split(']').next())
                .expect("surface RGB array");
            let nums: Vec<u8> = after_surf
                .split(',')
                .map(|n| n.trim().parse::<u8>().expect("u8 channel"))
                .collect();
            [nums[0], nums[1], nums[2]]
        };
        let native_table = app_js
            .split("const NATIVE_PALETTE_HEX = {")
            .nth(1)
            .and_then(|s| s.split("  };").next())
            .expect("NATIVE_PALETTE_HEX block");
        let light_block = native_table
            .split("light: {")
            .nth(1)
            .and_then(|s| s.split("dark: {").next())
            .expect("light block");
        let dark_block = native_table.split("dark: {").nth(1).expect("dark block");

        let proto_surfaces: Vec<(PaletteId, [u8; 3], [u8; 3])> = PaletteId::ALL
            .into_iter()
            .map(|pid| {
                let key = format!("{}:", pid.id());
                (
                    pid,
                    parse_proto_surface(light_block, &key),
                    parse_proto_surface(dark_block, &key),
                )
            })
            .collect();

        let mut choices: Vec<AccentChoice> = AccentPreset::ALL
            .into_iter()
            .map(AccentChoice::Preset)
            .collect();
        choices.extend([0xFFEB3B, 0x00E5FF, 0xE11D48, 0x6366F1].map(AccentChoice::Custom));

        for (pid, proto_light_surf, proto_dark_surf) in proto_surfaces {
            let base_l = resolve_palette(pid, false);
            let base_d = resolve_palette(pid, true);
            assert_eq!(
                [base_l.surface.r, base_l.surface.g, base_l.surface.b],
                proto_light_surf,
                "prototype light surface RGB must match resolved {pid:?}"
            );
            assert_eq!(
                [base_d.surface.r, base_d.surface.g, base_d.surface.b],
                proto_dark_surf,
                "prototype dark surface RGB must match resolved {pid:?}"
            );

            for (dark, surf_rgb) in [(false, proto_light_surf), (true, proto_dark_surf)] {
                let (surf_l, _, _) = rgb_to_oklch(surf_rgb[0], surf_rgb[1], surf_rgb[2]);
                for choice in &choices {
                    let resolved = resolve_palette_with_accent(pid, *choice, dark);
                    let (seed_c, hue) = match *choice {
                        AccentChoice::FollowPalette => continue,
                        AccentChoice::Preset(p) => p.oklch_chroma_hue(),
                        AccentChoice::Custom(hex) => {
                            let r = ((hex >> 16) & 0xFF) as u8;
                            let g = ((hex >> 8) & 0xFF) as u8;
                            let b = (hex & 0xFF) as u8;
                            let (_, c, h) = rgb_to_oklch(r, g, b);
                            (c.clamp(0.0, 0.21), h)
                        }
                    };
                    let (proto_sel, proto_bub) = if dark {
                        let c_main = seed_c.min(0.195);
                        (
                            oklch_to_rgb(
                                (surf_l + 0.064).min(0.42),
                                (c_main * 0.16).min(0.028),
                                hue,
                            ),
                            oklch_to_rgb(
                                (surf_l + 0.038).min(0.40),
                                (c_main * 0.16).min(0.028),
                                hue,
                            ),
                        )
                    } else {
                        let c_main = seed_c.min(0.205);
                        (
                            oklch_to_rgb(0.944, (c_main * 0.10).min(0.018), hue),
                            oklch_to_rgb(0.946, (c_main * 0.08).min(0.015), hue),
                        )
                    };
                    assert_eq!(
                        format_hex_rgb(resolved.selected_row),
                        format_hex_rgb(RgbaColor::rgb(proto_sel[0], proto_sel[1], proto_sel[2])),
                        "selectedRow mismatch for {pid:?} dark={dark} {choice:?}"
                    );
                    assert_eq!(
                        format_hex_rgb(resolved.bubble_user),
                        format_hex_rgb(RgbaColor::rgb(proto_bub[0], proto_bub[1], proto_bub[2])),
                        "bubbleUser mismatch for {pid:?} dark={dark} {choice:?}"
                    );
                }
            }
        }
    }
}
