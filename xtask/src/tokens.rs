//! Design token verification (`check-tokens`) and prototype CSS generator (`gen-tokens-css`)
//! for `tokens/tokens.json` (4 curated eye-care OKLCH palettes × light/dark = 8 variants).
//!
//! Shares Björn Ottosson's OKLab/OKLCH and WCAG 2.1 math directly with `spanbay-desktop` via
//! `#[path]` so build tooling stays lightweight with zero duplicated color math.

#[allow(dead_code)]
#[path = "../../crates/spanbay-desktop/src/theme/math.rs"]
mod math;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use serde_json::{Map, Value};

use crate::{err_line, out_line};

const NAMED_PALETTES: &[&str] = &["sage", "amber", "graphite"];
const ALL_PALETTES: &[&str] = &["slate", "sage", "amber", "graphite"];
const PROTOTYPE_TOKENS_CSS: &str = "docs/design/prototype/styles/tokens.css";

const SURFACES: &[&str] = &[
    "canvas",
    "sunken",
    "pane",
    "surface",
    "surface-2",
    "overlay",
];

const FOREGROUND_TOKENS: &[&str] = &[
    "ink",
    "ink-2",
    "muted",
    "faint",
    "accent-ink",
    "accent-mark",
    "ok",
    "warn",
    "bad",
    "live",
    "env-blue",
    "env-purple",
    "env-teal",
    "chart-1",
    "chart-2",
    "chart-3",
    "chart-4",
    "chart-5",
    "m-get",
    "m-post",
    "m-put",
    "m-patch",
    "m-delete",
    "diff-add",
    "diff-del",
    "tk-key",
    "tk-str",
    "tk-num",
    "tk-kw",
    "tk-com",
    "tk-fn",
];

const FILLED_BUTTON_PAIRINGS: &[(&str, &str)] = &[
    ("on-accent", "accent"),
    ("on-accent", "accent-hover"),
    ("on-status", "ok-fill"),
    ("on-status", "ok-fill-hover"),
    ("on-status", "warn-fill"),
    ("on-status", "warn-fill-hover"),
    ("on-status", "bad-fill"),
    ("on-status", "bad-fill-hover"),
];

const SOFT_PAIRINGS: &[(&str, &str)] = &[
    ("accent-ink", "accent-soft"),
    ("ok", "ok-soft"),
    ("warn", "warn-soft"),
    ("bad", "bad-soft"),
    ("diff-add", "diff-add-bg"),
    ("diff-del", "diff-del-bg"),
    ("ink", "selected-row"),
    ("ink", "bubble-user"),
];

#[derive(Debug, Clone)]
struct ResolvedToken {
    rgb: Option<[u8; 3]>,
    base: Option<[u8; 3]>,
    alpha: Option<f64>,
    oklch_l: Option<f64>,
}

type TokenMap = BTreeMap<String, ResolvedToken>;
type VariantMap = BTreeMap<(String, String), TokenMap>;

fn parse_solid(
    v: &Value,
    label: &str,
    key: &str,
    probs: &mut Vec<String>,
) -> Option<([u8; 3], Option<f64>)> {
    if let Some(arr) = v.as_array()
        && arr.len() == 3
    {
        let l = arr[0].as_f64()?;
        let c = arr[1].as_f64()?;
        let h = arr[2].as_f64()?;
        let lin = math::oklch_to_linear(l, c, h);
        if !math::in_gamut(lin) {
            probs.push(format!(
                "{label}: token `{key}` OKLCH [{l}, {c}, {h}] exceeds sRGB gamut"
            ));
        }
        return Some((math::oklch_to_rgb(l, c, h), Some(l)));
    }
    let rgb = math::parse_hex_rgb6(v.as_str()?)?;
    Some((rgb, None))
}

/// Resolves a post-merge token object in three passes: solids -> string aliases -> alpha objects.
fn resolve_merged(
    obj: &Map<String, Value>,
    label: &str,
    probs: &mut Vec<String>,
) -> Result<BTreeMap<String, ResolvedToken>, String> {
    let mut out = BTreeMap::new();

    // Pass 1: direct solid OKLCH or #RRGGBB literals.
    for (k, v) in obj {
        if let Some((rgb, oklch_l)) = parse_solid(v, label, k, probs) {
            out.insert(
                k.clone(),
                ResolvedToken {
                    rgb: Some(rgb),
                    base: None,
                    alpha: None,
                    oklch_l,
                },
            );
        }
    }

    // Pass 2: string aliases pointing to another token in the merged variant.
    for _ in 0..8 {
        let mut progressed = false;
        for (k, v) in obj {
            if out.contains_key(k) {
                continue;
            }
            if let Some(target) = v.as_str()
                && !target.starts_with('#')
                && let Some(resolved) = out.get(target).cloned()
            {
                out.insert(k.clone(), resolved);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    // Pass 3: translucent alpha objects resolved against the merged variant's solids.
    for (k, v) in obj {
        if out.contains_key(k) {
            continue;
        }
        if let Some(target) = v.as_str() {
            return Err(format!(
                "{label}: token `{k}` has unresolved alias `{target}`"
            ));
        }
        let Some(map) = v.as_object() else {
            return Err(format!("{label}: token `{k}` has unsupported value"));
        };
        let Some(alpha) = map.get("a").and_then(Value::as_f64) else {
            return Err(format!("{label}: token `{k}` missing numeric alpha `a`"));
        };
        let Some(of) = map.get("of") else {
            return Err(format!("{label}: token `{k}` missing `of` base"));
        };
        let base = parse_solid(of, label, k, probs)
            .map(|(rgb, _)| rgb)
            .or_else(|| {
                of.as_str()
                    .and_then(|name| out.get(name).and_then(|t| t.rgb))
            });
        let Some(base) = base else {
            return Err(format!("{label}: token `{k}` has unknown alpha base {of}"));
        };
        out.insert(
            k.clone(),
            ResolvedToken {
                rgb: None,
                base: Some(base),
                alpha: Some(alpha),
                oklch_l: None,
            },
        );
    }

    Ok(out)
}

fn rgb_on(map: &BTreeMap<String, ResolvedToken>, key: &str, bg: [u8; 3]) -> Option<[u8; 3]> {
    let tok = map.get(key)?;
    if let Some(rgb) = tok.rgb {
        Some(rgb)
    } else {
        Some(math::composite_rgb(tok.base?, tok.alpha?, bg))
    }
}

fn load_and_resolve_all(root: &Path) -> Result<(VariantMap, Vec<String>), Vec<String>> {
    let path = root.join("tokens/tokens.json");
    let raw = fs::read_to_string(&path).map_err(|e| vec![format!("{}: {e}", path.display())])?;
    let json: Value =
        serde_json::from_str(&raw).map_err(|e| vec![format!("{}: {e}", path.display())])?;

    let mut problems = Vec::new();

    if json.get("contrast").is_some() {
        problems.push("tokens.json still contains retired `contrast` table".into());
    }

    let Some(light_obj) = json.get("light").and_then(Value::as_object) else {
        return Err(vec!["tokens.json missing `light` object".into()]);
    };
    let Some(dark_obj) = json.get("dark").and_then(Value::as_object) else {
        return Err(vec!["tokens.json missing `dark` object".into()]);
    };
    let Some(palettes_obj) = json.get("palettes").and_then(Value::as_object) else {
        return Err(vec!["tokens.json missing `palettes` object".into()]);
    };

    let light_keys: BTreeSet<&str> = light_obj.keys().map(String::as_str).collect();
    let dark_keys: BTreeSet<&str> = dark_obj.keys().map(String::as_str).collect();
    for k in light_keys.difference(&dark_keys) {
        problems.push(format!(
            "token `{k}` exists in `light` but is missing in `dark`"
        ));
    }
    for k in dark_keys.difference(&light_keys) {
        problems.push(format!(
            "token `{k}` exists in `dark` but is missing in `light`"
        ));
    }

    for key in palettes_obj.keys() {
        if !NAMED_PALETTES.contains(&key.as_str()) {
            problems.push(format!("tokens.json contains unexpected palette `{key}`"));
        }
    }

    let mut variants = BTreeMap::new();
    for &pal in ALL_PALETTES {
        for (mode, base_obj) in [("light", light_obj), ("dark", dark_obj)] {
            let mut merged = base_obj.clone();
            if pal != "slate" {
                let Some(p_obj) = palettes_obj.get(pal).and_then(Value::as_object) else {
                    problems.push(format!("tokens.json missing required palette `{pal}`"));
                    continue;
                };
                let Some(m_obj) = p_obj.get(mode).and_then(Value::as_object) else {
                    problems.push(format!("palette `{pal}` missing `{mode}`"));
                    continue;
                };
                for (k, v) in m_obj {
                    if !base_obj.contains_key(k) {
                        problems.push(format!(
                            "palette `{pal}/{mode}` overrides unknown token `{k}`"
                        ));
                    }
                    merged.insert(k.clone(), v.clone());
                }
            }
            let label = format!("{pal}/{mode}");
            match resolve_merged(&merged, &label, &mut problems) {
                Ok(resolved) => {
                    variants.insert((pal.to_owned(), mode.to_owned()), resolved);
                }
                Err(e) => problems.push(e),
            }
        }
    }

    Ok((variants, problems))
}

fn check_variant(
    label: &str,
    is_dark: bool,
    theme: &BTreeMap<String, ResolvedToken>,
    probs: &mut Vec<String>,
) {
    // 1. Strict monotonic surface lightness ladder: canvas < sunken < pane < surface < surface-2 < overlay.
    let mut prev_l: Option<(&str, f64)> = None;
    for &surf in SURFACES {
        if let Some(l) = theme.get(surf).and_then(|t| t.oklch_l) {
            if let Some((prev_name, pl)) = prev_l
                && l <= pl
            {
                probs.push(format!(
                    "{label}: surface ladder inversion `{surf}` (L={l:.3}) <= `{prev_name}` (L={pl:.3})"
                ));
            }
            prev_l = Some((surf, l));
        }
    }

    // 2. All foreground / semantic / chart / method / syntax tokens >= 4.5 on all 6 surfaces.
    for &surf in SURFACES {
        let Some(bg) = theme.get(surf).and_then(|t| t.rgb) else {
            probs.push(format!("{label}: missing solid surface `{surf}`"));
            continue;
        };
        for &fg_key in FOREGROUND_TOKENS {
            let Some(fg) = rgb_on(theme, fg_key, bg) else {
                probs.push(format!("{label}: missing foreground token `{fg_key}`"));
                continue;
            };
            let ratio = math::wcag_contrast_rgb(fg, bg);
            if ratio < 4.5 {
                probs.push(format!("{label}: {fg_key} on {surf} WCAG {ratio:.2} < 4.5"));
            }
        }
    }

    // 3. Solid filled button pairings >= 4.5.
    for &(fg_key, bg_key) in FILLED_BUTTON_PAIRINGS {
        let (Some(fg), Some(bg)) = (
            theme.get(fg_key).and_then(|t| t.rgb),
            theme.get(bg_key).and_then(|t| t.rgb),
        ) else {
            probs.push(format!(
                "{label}: missing solid button pair `{fg_key}` on `{bg_key}`"
            ));
            continue;
        };
        let ratio = math::wcag_contrast_rgb(fg, bg);
        if ratio < 4.5 {
            probs.push(format!(
                "{label}: {fg_key} on {bg_key} WCAG {ratio:.2} < 4.5"
            ));
        }
    }

    // 4. Soft badge / diff / selected-row / bubble pairings >= 4.5.
    for &(fg_key, bg_key) in SOFT_PAIRINGS {
        let Some(bg) = theme.get(bg_key).and_then(|t| t.rgb) else {
            probs.push(format!("{label}: missing soft background `{bg_key}`"));
            continue;
        };
        let Some(fg) = rgb_on(theme, fg_key, bg) else {
            probs.push(format!("{label}: missing foreground `{fg_key}`"));
            continue;
        };
        let ratio = math::wcag_contrast_rgb(fg, bg);
        if ratio < 4.5 {
            probs.push(format!(
                "{label}: {fg_key} on {bg_key} WCAG {ratio:.2} < 4.5"
            ));
        }
    }

    // 5. Bare kit status colors paired with their mode-appropriate foreground (`canvas` in dark,
    //    `on-status` in light) must stay >= 4.5 (e.g. Linux TitleBar close hover & solid Tag).
    let status_fg_key = if is_dark { "canvas" } else { "on-status" };
    if let Some(fg) = theme.get(status_fg_key).and_then(|t| t.rgb) {
        for bg_key in ["ok", "warn", "bad", "accent-mark"] {
            if let Some(bg) = theme.get(bg_key).and_then(|t| t.rgb) {
                let ratio = math::wcag_contrast_rgb(fg, bg);
                if ratio < 4.5 {
                    probs.push(format!(
                        "{label}: {status_fg_key} on {bg_key} WCAG {ratio:.2} < 4.5"
                    ));
                }
            }
        }
    }

    // 6. Primary accent non-text UI contrast on `surface` >= 3.0 (TabBar underline, Checkbox, Switch).
    if let (Some(acc), Some(surf)) = (
        theme.get("accent").and_then(|t| t.rgb),
        theme.get("surface").and_then(|t| t.rgb),
    ) {
        let ratio = math::wcag_contrast_rgb(acc, surf);
        if ratio < 3.0 {
            probs.push(format!(
                "{label}: accent on surface WCAG {ratio:.2} < 3.0 (non-text UI)"
            ));
        }
    }
}

fn fmt_css_token(map: &BTreeMap<String, ResolvedToken>, key: &str) -> Result<String, String> {
    let tok = map
        .get(key)
        .ok_or_else(|| format!("missing token `{key}` for CSS generation"))?;
    if let Some([r, g, b]) = tok.rgb {
        return Ok(format!("#{r:02x}{g:02x}{b:02x}"));
    }
    if let (Some([r, g, b]), Some(a)) = (tok.base, tok.alpha) {
        return Ok(format!("rgb({r} {g} {b} / {a})"));
    }
    Err(format!("invalid resolved token `{key}`"))
}

fn fmt_focus_ring(map: &BTreeMap<String, ResolvedToken>, is_dark: bool) -> Result<String, String> {
    let [r, g, b] = map
        .get("accent-mark")
        .and_then(|t| t.rgb)
        .ok_or_else(|| "missing solid `accent-mark` for --focus-ring".to_owned())?;
    let a = if is_dark { "0.42" } else { "0.35" };
    Ok(format!("rgb({r} {g} {b} / {a})"))
}

fn fmt_border_selected(
    map: &BTreeMap<String, ResolvedToken>,
    is_dark: bool,
) -> Result<String, String> {
    if is_dark {
        return Ok("rgb(255 255 255 / 0.14)".to_owned());
    }
    let [r, g, b] = map
        .get("ink")
        .and_then(|t| t.rgb)
        .ok_or_else(|| "missing solid `ink` for --border-selected".to_owned())?;
    Ok(format!("rgb({r} {g} {b} / 0.14)"))
}

const FULL_CSS_MAPPING: &[(&str, &str)] = &[
    ("--bg-shell", "canvas"),
    ("--bg-pane", "pane"),
    ("--bg-surface", "surface"),
    ("--bg-elevated", "surface-2"),
    ("--bg-sunken", "sunken"),
    ("--bg-popover", "overlay"),
    ("--ink-1", "ink"),
    ("--ink-2", "ink-2"),
    ("--ink-3", "muted"),
    ("--ink-4", "faint"),
    ("--ink-placeholder", "faint"),
    ("--border-subtle", "line"),
    ("--border-default", "line-strong"),
    ("--border-control", "line-control"),
    ("--bg-hover", "hover"),
    ("--bg-press", "press"),
    ("--bg-selected", "selected"),
    ("--bg-selected-soft", "selected-row"),
    ("--accent", "accent"),
    ("--accent-hover", "accent-hover"),
    ("--accent-mark", "accent-mark"),
    ("--accent-ink", "accent-ink"),
    ("--accent-soft", "accent-soft"),
    ("--accent-line", "accent-line"),
    ("--on-accent", "on-accent"),
    ("--ok", "ok"),
    ("--ok-fill", "ok-fill"),
    ("--ok-fill-hover", "ok-fill-hover"),
    ("--ok-soft", "ok-soft"),
    ("--ok-border", "ok-line"),
    ("--warn", "warn"),
    ("--warn-fill", "warn-fill"),
    ("--warn-fill-hover", "warn-fill-hover"),
    ("--warn-soft", "warn-soft"),
    ("--warn-border", "warn-line"),
    ("--bad", "bad"),
    ("--bad-fill", "bad-fill"),
    ("--bad-fill-hover", "bad-fill-hover"),
    ("--bad-soft", "bad-soft"),
    ("--bad-border", "bad-line"),
    ("--on-status", "on-status"),
    ("--live", "live"),
    ("--env-blue", "env-blue"),
    ("--env-purple", "env-purple"),
    ("--env-teal", "env-teal"),
    ("--chart-1", "chart-1"),
    ("--chart-2", "chart-2"),
    ("--chart-3", "chart-3"),
    ("--chart-4", "chart-4"),
    ("--chart-5", "chart-5"),
    ("--m-get", "m-get"),
    ("--m-post", "m-post"),
    ("--m-put", "m-put"),
    ("--m-patch", "m-patch"),
    ("--m-delete", "m-delete"),
    ("--ph-dns", "ph-dns"),
    ("--ph-connect", "ph-connect"),
    ("--ph-tls", "ph-tls"),
    ("--ph-wait", "ph-wait"),
    ("--ph-recv", "ph-recv"),
    ("--diff-add", "diff-add"),
    ("--diff-add-bg", "diff-add-bg"),
    ("--diff-del", "diff-del"),
    ("--diff-del-bg", "diff-del-bg"),
    ("--tk-key", "tk-key"),
    ("--tk-str", "tk-str"),
    ("--tk-num", "tk-num"),
    ("--tk-kw", "tk-kw"),
    ("--tk-com", "tk-com"),
    ("--tk-fn", "tk-fn"),
    ("--bg-bubble-user", "bubble-user"),
    ("--page-edge", "page-edge"),
    ("--scrim", "scrim"),
    ("--overlay-highlight", "overlay-highlight"),
];

const PALETTE_CSS_MAPPING: &[(&str, &str)] = &[
    ("--bg-shell", "canvas"),
    ("--bg-pane", "pane"),
    ("--bg-surface", "surface"),
    ("--bg-elevated", "surface-2"),
    ("--bg-sunken", "sunken"),
    ("--bg-popover", "overlay"),
    ("--bg-selected", "selected"),
    ("--bg-selected-soft", "selected-row"),
    ("--bg-bubble-user", "bubble-user"),
    ("--ink-1", "ink"),
    ("--ink-2", "ink-2"),
    ("--ink-3", "muted"),
    ("--ink-4", "faint"),
    ("--ink-placeholder", "faint"),
    ("--border-subtle", "line"),
    ("--border-default", "line-strong"),
    ("--border-control", "line-control"),
    ("--bg-hover", "hover"),
    ("--bg-press", "press"),
    ("--page-edge", "page-edge"),
    ("--scrim", "scrim"),
    ("--overlay-highlight", "overlay-highlight"),
    ("--accent", "accent"),
    ("--accent-hover", "accent-hover"),
    ("--accent-mark", "accent-mark"),
    ("--accent-ink", "accent-ink"),
    ("--accent-soft", "accent-soft"),
    ("--accent-line", "accent-line"),
    ("--on-accent", "on-accent"),
    ("--tk-key", "tk-key"),
    ("--tk-com", "tk-com"),
];

fn write_mode_vars(
    out: &mut String,
    map: &BTreeMap<String, ResolvedToken>,
    is_dark: bool,
) -> Result<(), String> {
    for &(css_var, tok_key) in FULL_CSS_MAPPING {
        let val = fmt_css_token(map, tok_key)?;
        let _ = writeln!(out, "  {css_var}: {val};");
        if css_var == "--bg-selected" {
            let bs = fmt_border_selected(map, is_dark)?;
            let _ = writeln!(out, "  --border-selected: {bs};");
        }
    }
    let fr = fmt_focus_ring(map, is_dark)?;
    let _ = writeln!(out, "  --focus-ring: {fr};");
    Ok(())
}

fn write_palette_vars(
    out: &mut String,
    map: &BTreeMap<String, ResolvedToken>,
    is_dark: bool,
) -> Result<(), String> {
    for &(css_var, tok_key) in PALETTE_CSS_MAPPING {
        let val = fmt_css_token(map, tok_key)?;
        let _ = writeln!(out, "  {css_var}: {val};");
        if css_var == "--bg-press" {
            let bs = fmt_border_selected(map, is_dark)?;
            let _ = writeln!(out, "  --border-selected: {bs};");
        }
    }
    let fr = fmt_focus_ring(map, is_dark)?;
    let _ = writeln!(out, "  --focus-ring: {fr};");
    Ok(())
}

/// Renders the canonical `docs/design/prototype/styles/tokens.css` from resolved tokens.
fn render_tokens_css(
    variants: &BTreeMap<(String, String), BTreeMap<String, ResolvedToken>>,
) -> Result<String, String> {
    let slate_light = variants
        .get(&("slate".to_owned(), "light".to_owned()))
        .ok_or_else(|| "missing slate/light".to_owned())?;
    let slate_dark = variants
        .get(&("slate".to_owned(), "dark".to_owned()))
        .ok_or_else(|| "missing slate/dark".to_owned())?;

    let mut out = String::with_capacity(16 * 1024);
    out.push_str(
        "/* SpanBay Design Tokens — Auto-synced from tokens/tokens.json via `cargo xtask gen-tokens-css`.\n\
         \x20  4 Curated Eye-Care OKLCH Palettes (slate, sage, amber, graphite) x Light & Dark. */\n\n\
         :root {\n\
         \x20 --font-ui: \"Hanken Grotesk\", \"PingFang SC\", \"Hiragino Sans GB\", \"Microsoft YaHei UI\", \"Microsoft YaHei\", \"Noto Sans CJK SC\", \"Noto Sans SC\", system-ui, -apple-system, sans-serif;\n\
         \x20 --font-mono: \"Geist Mono\", ui-monospace, \"SF Mono\", Menlo, Consolas, \"PingFang SC\", \"Microsoft YaHei UI\", monospace;\n\n\
         \x20 /* Typography */\n\
         \x20 --fs-2xs: 11px;\n\
         \x20 --fs-xs: 12px;\n\
         \x20 --fs-sm: 13px;\n\
         \x20 --fs-md: 15px;\n\
         \x20 --fs-fig: 22px;\n\n\
         \x20 /* Spacing & Layout */\n\
         \x20 --top-h: 48px;\n\
         \x20 --subbar-h: 36px;\n\
         \x20 --control-h: 30px;\n\
         \x20 --control-h-sm: 26px;\n\
         \x20 --row-h: 30px;\n\
         \x20 --nav-w: 220px;\n\
         \x20 --pane-w: 268px;\n\
         \x20 --inspector-w: 324px;\n\n\
         \x20 /* Radii */\n\
         \x20 --r-xs: 4px;\n\
         \x20 --r-sm: 6px;\n\
         \x20 --r-md: 8px;\n\
         \x20 --r-lg: 10px;\n\
         \x20 --r-xl: 14px;\n\
         \x20 --r-full: 999px;\n\n\
         \x20 /* ── Light Base (slate) ─────────────────────────────────────────── */\n",
    );
    write_mode_vars(&mut out, slate_light, false)?;
    out.push_str(
        "  --shadow-card: 0 1px 2px rgb(14 23 34 / 0.045), 0 8px 22px -10px rgb(14 23 34 / 0.14);\n\
         \x20 --shadow-pop: 0 1px 3px rgb(14 23 34 / 0.06), 0 10px 26px -4px rgb(14 23 34 / 0.15);\n\
         \x20 --highlight: inset 0 1px 0 rgb(255 255 255 / 0.7);\n\
         \x20 --shadow-window: 0 20px 60px -15px rgb(14 23 34 / 0.18), 0 0 0 1px rgb(14 23 34 / 0.1);\n\
         \x20 --shadow-gate: 0 6px 24px -6px rgb(14 23 34 / 0.12), 0 0 0 1px rgb(14 23 34 / 0.095);\n\
         }\n\n\
         /* Compact Density */\n\
         [data-density=\"compact\"] {\n\
         \x20 --control-h: 26px;\n\
         \x20 --control-h-sm: 22px;\n\
         \x20 --row-h: 26px;\n\
         \x20 --top-h: 44px;\n\
         \x20 --subbar-h: 32px;\n\
         }\n\n\
         /* ── Dark Base (slate) ────────────────────────────────────────────── */\n\
         [data-mode=\"dark\"] {\n",
    );
    write_mode_vars(&mut out, slate_dark, true)?;
    out.push_str(
        "  --shadow-card: 0 10px 30px -10px rgb(0 0 0 / 0.52);\n\
         \x20 --shadow-pop: 0 0 0 1px rgb(255 255 255 / 0.09), 0 12px 30px -4px rgb(0 0 0 / 0.5);\n\
         \x20 --highlight: inset 0 1px 0 rgb(255 255 255 / 0.075);\n\
         \x20 --shadow-window: 0 24px 70px -12px rgb(0 0 0 / 0.65), 0 0 0 1px rgb(255 255 255 / 0.1);\n\
         \x20 --shadow-gate: 0 10px 30px -6px rgb(0 0 0 / 0.5), 0 0 0 1px rgb(255 255 255 / 0.1);\n\
         }\n\n\
         /* ── 4 Curated Eye-Care Palettes (native preview stays immune to :root accent overrides) ── */\n\
         [data-palette-preview=\"slate\"] {\n",
    );
    write_palette_vars(&mut out, slate_light, false)?;
    out.push_str("}\n\n[data-mode=\"dark\"] [data-palette-preview=\"slate\"] {\n");
    write_palette_vars(&mut out, slate_dark, true)?;
    out.push_str("}\n");

    for &pal in NAMED_PALETTES {
        let light = variants
            .get(&(pal.to_owned(), "light".to_owned()))
            .ok_or_else(|| format!("missing {pal}/light"))?;
        let dark = variants
            .get(&(pal.to_owned(), "dark".to_owned()))
            .ok_or_else(|| format!("missing {pal}/dark"))?;
        let _ = write!(
            out,
            "\n[data-palette=\"{pal}\"],\n[data-palette-preview=\"{pal}\"] {{\n"
        );
        write_palette_vars(&mut out, light, false)?;
        let _ = write!(
            out,
            "}}\n\n[data-mode=\"dark\"][data-palette=\"{pal}\"],\n[data-mode=\"dark\"] [data-palette-preview=\"{pal}\"] {{\n"
        );
        write_palette_vars(&mut out, dark, true)?;
        out.push_str("}\n");
    }

    out.push_str("/* ── end palettes ─────────────────────────────────────────────────── */\n");
    Ok(out)
}

pub fn check_all(root: &Path) -> Result<usize, Vec<String>> {
    let (variants, mut problems) = load_and_resolve_all(root)?;

    for ((pal, mode), resolved) in &variants {
        check_variant(
            &format!("{pal}/{mode}"),
            mode == "dark",
            resolved,
            &mut problems,
        );
    }

    if problems.is_empty() {
        match render_tokens_css(&variants) {
            Ok(expected_css) => {
                let css_path = root.join(PROTOTYPE_TOKENS_CSS);
                match fs::read_to_string(&css_path) {
                    Ok(actual_css) if actual_css == expected_css => {}
                    Ok(_) => problems.push(format!(
                        "{PROTOTYPE_TOKENS_CSS} is out of sync with tokens/tokens.json; run `cargo xtask gen-tokens-css`"
                    )),
                    Err(e) => problems.push(format!("{}: {e}", css_path.display())),
                }
            }
            Err(e) => problems.push(e),
        }
    }

    if problems.is_empty() {
        Ok(variants.len())
    } else {
        Err(problems)
    }
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    if !args.is_empty() {
        err_line("usage: cargo xtask check-tokens");
        return ExitCode::from(2);
    }
    match check_all(root) {
        Ok(variants) => {
            out_line(&format!(
                "tokens ok: {variants} palette variants verified (OKLCH in-gamut + WCAG >= 4.5 + prototype CSS in sync)"
            ));
            ExitCode::SUCCESS
        }
        Err(problems) => {
            for p in &problems {
                err_line(&format!("token error: {p}"));
            }
            err_line(&format!(
                "check-tokens failed with {} issue(s)",
                problems.len()
            ));
            ExitCode::FAILURE
        }
    }
}

pub fn run_gen_css(root: &Path, args: &[String]) -> ExitCode {
    if !args.is_empty() {
        err_line("usage: cargo xtask gen-tokens-css");
        return ExitCode::from(2);
    }
    let (variants, problems) = match load_and_resolve_all(root) {
        Ok(v) => v,
        Err(errs) => {
            for e in errs {
                err_line(&format!("gen-tokens-css error: {e}"));
            }
            return ExitCode::FAILURE;
        }
    };
    if !problems.is_empty() {
        for p in problems {
            err_line(&format!("gen-tokens-css error: {p}"));
        }
        return ExitCode::FAILURE;
    }
    let css = match render_tokens_css(&variants) {
        Ok(c) => c,
        Err(e) => {
            err_line(&format!("gen-tokens-css error: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let css_path = root.join(PROTOTYPE_TOKENS_CSS);
    if let Err(e) = fs::write(&css_path, css) {
        err_line(&format!("failed to write {}: {e}", css_path.display()));
        return ExitCode::FAILURE;
    }
    out_line(&format!(
        "generated {PROTOTYPE_TOKENS_CSS} ({} palette variants)",
        variants.len()
    ));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo_root;

    #[test]
    fn tokens_json_passes_gamut_wcag_and_prototype_css_sync_checks() {
        let variants = check_all(&repo_root()).expect("tokens.json must pass all checks");
        assert_eq!(variants, 8, "4 curated palettes in light and dark = 8");
    }
}
