//! Unified data-display primitives: selectable choice chips, key-value table headers & rows,
//! read-only inspector KV lines, and KPI summary cards.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::{App, Div, ElementId, ParentElement as _, SharedString, Styled as _, div, px};

use super::primitives::{card, h_row, v_col};
use super::theme::{is_compact, palette, to_hsla, ui_px};

/// Crisp selectable option chip (replaces ad-hoc `"● label"` / `"✓ label"` ghost buttons).
///
/// Active chips use OKLCH `accent_soft` fill + `accent_line` hairline border + `accent_ink` text;
/// inactive chips use `surface` fill + subtle hairline border.
#[must_use]
pub fn choice_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    cx: &App,
) -> Button {
    let p = palette(cx);
    let btn = if selected {
        let bg = to_hsla(p.accent_soft);
        let border = to_hsla(p.accent_line.composite_over(p.accent_soft));
        let fg = to_hsla(p.accent_ink);
        Button::new(id)
            .outline()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(border)
                    .foreground(fg)
                    .hover(bg)
                    .active(bg),
            )
            .bg(bg)
            .border_color(border)
            .text_color(fg)
    } else {
        let bg = to_hsla(p.surface);
        let hover_bg = to_hsla(p.hover.composite_over(p.surface));
        let border = to_hsla(p.line_strong.composite_over(p.surface));
        let fg = to_hsla(p.ink_2);
        Button::new(id)
            .outline()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(border)
                    .foreground(fg)
                    .hover(hover_bg)
                    .active(hover_bg),
            )
            .bg(bg)
            .border_color(border)
            .text_color(fg)
    };
    btn.xsmall()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .label(label)
}

/// Subtle column header strip for Key-Value tables and list grids.
/// Each column is `(label, fixed_width_px)` where `None` means `flex_1`.
#[must_use]
pub fn table_header(columns: &[(&str, Option<f32>)], cx: &App) -> Div {
    let p = palette(cx);
    let mut row = h_row()
        .w_full()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(4.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)));
    for &(label, width_opt) in columns {
        let mut cell = div()
            .text_size(ui_px(11.0))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_color(to_hsla(p.muted))
            .truncate()
            .child(SharedString::from(label.to_owned()));
        if let Some(w) = width_opt {
            cell = cell.w(px(w)).flex_shrink_0();
        } else {
            cell = cell.flex_1().min_w_0();
        }
        row = row.child(cell);
    }
    row
}

/// Consistent bordered data row for Key-Value tables, assertions, variables, and form rows.
#[must_use]
pub fn data_row(cx: &App) -> Div {
    let p = palette(cx);
    let compact = is_compact(cx);
    h_row()
        .w_full()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(if compact { 4.0 } else { 5.5 }))
        .rounded(px(6.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
}

/// Compact read-only key/value row for Headers, Trace, Timing, and Metadata inspectors.
#[must_use]
pub fn kv_line(
    key: impl Into<SharedString>,
    value: impl Into<SharedString>,
    key_width_px: f32,
    cx: &App,
) -> Div {
    let p = palette(cx);
    h_row()
        .w_full()
        .gap(px(10.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .bg(to_hsla(p.pane))
        .child(
            div()
                .w(px(key_width_px))
                .flex_shrink_0()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(key.into()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(to_hsla(p.ink_2))
                .truncate()
                .child(value.into()),
        )
}

/// Elevated KPI metric card (`label`, prominent `value`, optional muted subtitle).
#[must_use]
pub fn kpi_card(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    cx: &App,
) -> Div {
    let p = palette(cx);
    let mut inner = v_col()
        .gap(px(4.0))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(label.into()),
        )
        .child(
            div()
                .text_lg()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(value.into()),
        );
    if let Some(sub) = subtitle {
        inner = inner.child(
            div()
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.muted))
                .truncate()
                .child(sub),
        );
    }
    card(cx).flex_1().min_w_0().p(px(14.0)).child(inner)
}

pub use spanbay_desktop::state::{currency_symbol, format_human_bytes as format_bytes};

/// Formats token counts compactly (`128K`, `1M`, `16.4K`).
#[must_use]
pub fn format_tokens(n: u64) -> String {
    spanbay_desktop::state::format_tokens_compact(Some(n))
}

/// Formats token counts with thousands separators (e.g. `7,199`).
#[must_use]
pub fn format_tokens_int(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Formats millisecond durations compactly (`420ms`, `2.3s`, `1m 05s`, `1h 02m`).
#[must_use]
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else if ms < 3_600_000 {
        let secs = ms / 1_000;
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        let mins = ms / 60_000;
        format!("{}h {:02}m", mins / 60, mins % 60)
    }
}

/// Formats micro-currency amounts (`1_000_000` units per major unit) using [`currency_symbol`],
/// or `"US$"` for USD when `explicit_usd` is `true`.
#[must_use]
pub fn format_micro_money(micro: i64, currency: &str, explicit_usd: bool) -> String {
    let trimmed = currency.trim();
    let sym = if explicit_usd && (trimmed.is_empty() || trimmed.eq_ignore_ascii_case("USD")) {
        "US$"
    } else {
        currency_symbol(trimmed)
    };
    let val = micro as f64 / 1_000_000.0;
    let abs = val.abs();
    if micro == 0 {
        format!("{sym}0.00")
    } else if abs < 0.0001 {
        format!("{sym}{val:.6}")
    } else if abs < 0.01 {
        format!("{sym}{val:.4}")
    } else if abs < 0.1 && (abs * 1_000.0).round() as i64 % 10 != 0 {
        format!("{sym}{val:.3}")
    } else {
        format!("{sym}{val:.2}")
    }
}

/// Formats positive micro-currency cost cleanly when `currency` is non-empty.
#[must_use]
pub fn format_cost_micro(micro: i64, currency: Option<&str>) -> Option<String> {
    let cur = currency.map(str::trim).filter(|c| !c.is_empty())?;
    (micro > 0).then(|| format_micro_money(micro, cur, true))
}

/// Short display label for an [`AuthConfig`](spanbay_desktop::core::model::AuthConfig) scheme.
#[must_use]
pub const fn auth_summary_label(auth: &spanbay_desktop::core::model::AuthConfig) -> &'static str {
    use spanbay_desktop::core::model::AuthConfig;
    match auth {
        AuthConfig::Inherit => "Inherit",
        AuthConfig::None => "None",
        AuthConfig::Bearer { .. } => "Bearer",
        AuthConfig::Basic { .. } => "Basic",
        AuthConfig::ApiKey { .. } => "API Key",
        AuthConfig::OAuth2 { .. } => "OAuth 2.0",
        AuthConfig::Digest { .. } => "Digest",
        AuthConfig::AwsSignatureV4 { .. } => "AWS SigV4",
    }
}

/// User-facing outbound proxy mode (`system`, `custom`, `direct`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyModeChoice {
    System,
    Custom,
    Direct,
}

impl ProxyModeChoice {
    #[must_use]
    pub fn from_proxy_url(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Self::System
        } else if trimmed.eq_ignore_ascii_case(spanbay_desktop::core::proxy_url::DIRECT) {
            Self::Direct
        } else {
            Self::Custom
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        currency_symbol, format_bytes, format_cost_micro, format_duration_ms, format_micro_money,
        format_tokens, format_tokens_int,
    };

    #[test]
    fn currency_symbol_is_case_insensitive_and_consistent() {
        assert_eq!(currency_symbol("CNY"), "¥");
        assert_eq!(currency_symbol("rmb"), "¥");
        assert_eq!(currency_symbol(" jpy "), "¥");
        assert_eq!(currency_symbol("eur"), "€");
        assert_eq!(currency_symbol("GBP"), "£");
        assert_eq!(currency_symbol("HKD"), "HK$");
        assert_eq!(currency_symbol("hkd"), "HK$");
        assert_eq!(currency_symbol("usd"), "$");
        assert_eq!(currency_symbol("USD"), "$");
        assert_eq!(currency_symbol("UNKNOWN"), "$");
    }

    #[test]
    fn format_bytes_and_tokens_cover_unit_boundaries() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2.00 MB");
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(128_000), "128K");
        assert_eq!(format_tokens(16_400), "16.4K");
        assert_eq!(format_tokens(1_000_000), "1M");
        assert_eq!(format_tokens(1_250_000), "1.2M");
        assert_eq!(format_tokens_int(7_199), "7,199");
        assert_eq!(format_duration_ms(420), "420ms");
        assert_eq!(format_duration_ms(2_340), "2.3s");
        assert_eq!(format_duration_ms(65_000), "1m 05s");
        assert_eq!(format_duration_ms(3_720_000), "1h 02m");
        assert_eq!(format_micro_money(15_000, "USD", true), "US$0.015");
        assert_eq!(format_micro_money(500_000, "USD", false), "$0.50");
        assert_eq!(
            format_cost_micro(15_000, Some("USD")).as_deref(),
            Some("US$0.015")
        );
        assert_eq!(format_cost_micro(0, Some("USD")), None);
    }
}
