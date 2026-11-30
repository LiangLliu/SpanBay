//! Pure-Rust Björn Ottosson OKLab/OKLCH gamut mapping and WCAG 2.1 contrast math.
//!
//! Zero external dependencies so `xtask` can include this exact file via `#[path]` without
//! pulling desktop runtime dependencies into build tooling.

pub const GAMUT_STEPS: usize = 60;
pub const GAMUT_SHRINK: f64 = 0.95;
pub const GAMUT_EPSILON: f64 = 1e-4;

#[must_use]
pub fn to_gam(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

#[must_use]
pub fn from_gam(v: f64) -> f64 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[must_use]
pub fn oklch_to_linear(l: f64, c: f64, h: f64) -> [f64; 3] {
    let rad = h.to_radians();
    let a = c * rad.cos();
    let b = c * rad.sin();
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_,
    ]
}

#[must_use]
pub fn in_gamut(lin: [f64; 3]) -> bool {
    lin.iter()
        .all(|&v| (-GAMUT_EPSILON..=1.0 + GAMUT_EPSILON).contains(&v))
}

#[must_use]
pub fn to_u8_rgb(lin: [f64; 3]) -> [u8; 3] {
    let conv = |v: f64| -> u8 { (to_gam(v).clamp(0.0, 1.0) * 255.0).round() as u8 };
    [conv(lin[0]), conv(lin[1]), conv(lin[2])]
}

#[must_use]
pub fn oklch_to_rgb(l: f64, c: f64, h: f64) -> [u8; 3] {
    let mut cur_c = c;
    for _ in 0..GAMUT_STEPS {
        let lin = oklch_to_linear(l, cur_c, h);
        if in_gamut(lin) {
            return to_u8_rgb(lin);
        }
        cur_c *= GAMUT_SHRINK;
    }
    to_u8_rgb(oklch_to_linear(l, 0.0, h))
}

/// Converts sRGB `u8` channels into perceptual OKLCH `(L, C, H_deg)`.
#[must_use]
pub fn rgb_to_oklch(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let lr = from_gam(f64::from(r) / 255.0);
    let lg = from_gam(f64::from(g) / 255.0);
    let lb = from_gam(f64::from(b) / 255.0);
    let l_ = (0.412_221_470_8 * lr + 0.536_332_536_3 * lg + 0.051_445_992_9 * lb).cbrt();
    let m_ = (0.211_903_498_2 * lr + 0.680_699_545_1 * lg + 0.107_396_956_6 * lb).cbrt();
    let s_ = (0.088_302_461_9 * lr + 0.281_718_837_6 * lg + 0.629_978_700_5 * lb).cbrt();
    let l = 0.210_454_255_3 * l_ + 0.793_617_785_0 * m_ - 0.004_072_046_8 * s_;
    let a = 1.977_998_495_1 * l_ - 2.428_592_205_0 * m_ + 0.450_593_709_9 * s_;
    let b_ = 0.025_904_037_1 * l_ + 0.782_771_766_2 * m_ - 0.808_675_766_0 * s_;
    let c = a.hypot(b_);
    let h = b_.atan2(a).to_degrees().rem_euclid(360.0);
    (l, c, h)
}

#[must_use]
pub fn rel_luminance(rgb: [u8; 3]) -> f64 {
    let r = from_gam(f64::from(rgb[0]) / 255.0);
    let g = from_gam(f64::from(rgb[1]) / 255.0);
    let b = from_gam(f64::from(rgb[2]) / 255.0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Computes WCAG 2.1 contrast ratio (`1.0..=21.0`) between two opaque sRGB triples.
#[must_use]
pub fn wcag_contrast_rgb(a: [u8; 3], b: [u8; 3]) -> f64 {
    let la = rel_luminance(a);
    let lb = rel_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Composites translucent `fg` (`alpha` in `0.0..=1.0`) over opaque `bg`.
#[must_use]
pub fn composite_rgb(fg: [u8; 3], alpha: f64, bg: [u8; 3]) -> [u8; 3] {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |f: u8, b: u8| -> u8 {
        (f64::from(f) * a + f64::from(b) * (1.0 - a))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(fg[0], bg[0]), mix(fg[1], bg[1]), mix(fg[2], bg[2])]
}

#[must_use]
pub fn parse_hex_rgb6(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}
