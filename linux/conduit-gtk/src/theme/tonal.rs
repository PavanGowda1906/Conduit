//! Monet-style tonal palettes from a single seed, pure Rust.
//!
//! An approximation of Material's HCT space: *hue* and *chroma* come from OKLCh and *tone* is
//! CIELAB `L*` (exactly what HCT uses for tone). [`TonalPalette::tone`] finds the OKLab
//! lightness whose gamut-mapped color has the requested `L*`, reducing chroma (never hue) until
//! the color fits in sRGB. That keeps tones perceptually even and hue-stable across the scale,
//! which is what the Monet palettes on the phone provide, without the CAM16 machinery.

use super::color::{linear_to_srgb, srgb_to_linear, Rgb};

/// OKLab `(L, a, b)` of an sRGB color.
pub fn oklab(c: Rgb) -> (f64, f64, f64) {
    let (r, g, b) = (
        srgb_to_linear(c.r),
        srgb_to_linear(c.g),
        srgb_to_linear(c.b),
    );
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    (
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    )
}

/// Linear sRGB (unclamped) of an OKLab color.
fn oklab_to_linear(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    (
        4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3,
        -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3,
        -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701 * s3,
    )
}

/// OKLCh `(L, C, h radians)`.
pub fn oklch(c: Rgb) -> (f64, f64, f64) {
    let (l, a, b) = oklab(c);
    (l, a.hypot(b), b.atan2(a))
}

/// CIELAB `L*` (0..=100) of an sRGB color: the HCT tone.
pub fn tone_of(c: Rgb) -> f64 {
    lstar_from_y(c.luminance())
}

fn lstar_from_y(y: f64) -> f64 {
    let f = if y > 216.0 / 24389.0 {
        y.cbrt()
    } else {
        (24389.0 / 27.0 * y + 16.0) / 116.0
    };
    116.0 * f - 16.0
}

fn y_from_lstar(t: f64) -> f64 {
    let fy = (t + 16.0) / 116.0;
    let cube = fy * fy * fy;
    if cube > 216.0 / 24389.0 {
        cube
    } else {
        (116.0 * fy - 16.0) / (24389.0 / 27.0)
    }
}

fn in_gamut((r, g, b): (f64, f64, f64)) -> bool {
    const E: f64 = 1e-7;
    [r, g, b].iter().all(|v| (-E..=1.0 + E).contains(v))
}

/// The most saturated in-gamut linear color at OKLab lightness `l` with `hue`, chroma <= `chroma`.
fn gamut_mapped(l: f64, chroma: f64, hue: f64) -> (f64, f64, f64) {
    let at = |c: f64| oklab_to_linear(l, c * hue.cos(), c * hue.sin());
    let full = at(chroma);
    if in_gamut(full) {
        return full;
    }
    let (mut lo, mut hi) = (0.0, chroma);
    for _ in 0..22 {
        let mid = (lo + hi) / 2.0;
        if in_gamut(at(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(lo)
}

/// One hue + chroma, any tone. Hue in radians, chroma in OKLCh units (sRGB max ~0.32).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TonalPalette {
    pub hue: f64,
    pub chroma: f64,
}

impl TonalPalette {
    pub fn new(hue: f64, chroma: f64) -> TonalPalette {
        let chroma = if chroma.is_finite() {
            chroma.clamp(0.0, 0.4)
        } else {
            0.0
        };
        let hue = if hue.is_finite() { hue } else { 0.0 };
        TonalPalette { hue, chroma }
    }

    /// The color with CIELAB lightness `tone` (0 black … 100 white).
    pub fn tone(&self, tone: f64) -> Rgb {
        if !tone.is_finite() || tone <= 0.0 {
            return Rgb::BLACK;
        }
        if tone >= 100.0 {
            return Rgb::WHITE;
        }
        let target = y_from_lstar(tone);
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        let mut best = (0.0, 0.0, 0.0);
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            let lin = gamut_mapped(mid, self.chroma, self.hue);
            let y = 0.2126 * lin.0 + 0.7152 * lin.1 + 0.0722 * lin.2;
            best = lin;
            if y < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let enc = |v: f64| linear_to_srgb(v.clamp(0.0, 1.0));
        Rgb::new(enc(best.0), enc(best.1), enc(best.2))
    }
}

/// The five palettes Material derives from one seed (a "tonal spot" scheme).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeedScheme {
    pub seed: Rgb,
    pub primary: TonalPalette,
    pub secondary: TonalPalette,
    pub tertiary: TonalPalette,
    pub neutral: TonalPalette,
    pub neutral_variant: TonalPalette,
}

impl SeedScheme {
    pub fn from_seed(seed: Rgb) -> SeedScheme {
        let (_, c, h) = oklch(seed);
        // Near-gray seeds stay monochrome; others get at least a calm, legible accent.
        let primary_c = if c < 0.02 { c } else { c.max(0.09) };
        SeedScheme {
            seed,
            primary: TonalPalette::new(h, primary_c),
            secondary: TonalPalette::new(h, primary_c / 2.6),
            tertiary: TonalPalette::new(h + std::f64::consts::PI / 3.0, primary_c * 0.7),
            neutral: TonalPalette::new(h, (primary_c / 8.0).min(0.012)),
            neutral_variant: TonalPalette::new(h, (primary_c / 5.0).min(0.02)),
        }
    }
}

/// Signed angular distance between two hues in radians, `-PI..=PI`.
pub fn hue_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(std::f64::consts::TAU);
    if d > std::f64::consts::PI {
        d - std::f64::consts::TAU
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips() {
        for v in [
            0xA8C7FAu32,
            0x9CD699,
            0xE5A982,
            0x123456,
            0xFFFFFF,
            0x000000,
        ] {
            let c = Rgb::from_u32(v);
            let (l, a, b) = oklab(c);
            let (r, g, bl) = oklab_to_linear(l, a, b);
            let back = Rgb::new(linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(bl));
            assert_eq!(back.to_u32(), v);
        }
    }

    #[test]
    fn tones_hit_their_lstar() {
        for seed in [
            0xA8C7FAu32,
            0x9CD699,
            0xE5A982,
            0xD1BCF5,
            0xC7C6CB,
            0xFF0000,
            0x00FF00,
        ] {
            let p = SeedScheme::from_seed(Rgb::from_u32(seed)).primary;
            for t in [
                5.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 95.0, 99.0,
            ] {
                let got = tone_of(p.tone(t));
                assert!((got - t).abs() < 0.8, "seed {seed:06x} tone {t} got {got}");
            }
            assert_eq!(p.tone(0.0), Rgb::BLACK);
            assert_eq!(p.tone(100.0), Rgb::WHITE);
        }
    }

    #[test]
    fn tones_keep_the_seed_hue() {
        let seed = Rgb::from_u32(0xA8C7FA);
        let (_, _, h) = oklch(seed);
        let p = SeedScheme::from_seed(seed).primary;
        for t in [30.0, 40.0, 60.0, 80.0, 90.0] {
            let (_, c, ht) = oklch(p.tone(t));
            assert!(c > 0.02, "tone {t} lost its chroma");
            assert!(hue_distance(ht, h).abs() < 0.12, "tone {t} hue drifted");
        }
    }

    #[test]
    fn tones_are_monotonic() {
        let p = SeedScheme::from_seed(Rgb::from_u32(0xE5A982)).primary;
        let mut last = -1.0;
        for t in 0..=100 {
            let l = p.tone(f64::from(t)).luminance();
            assert!(l >= last - 1e-9);
            last = l;
        }
    }

    #[test]
    fn monochrome_stays_gray() {
        let s = SeedScheme::from_seed(Rgb::from_u32(0xC7C6CB));
        assert!(s.primary.chroma < 0.02);
        assert!(s.neutral.chroma < 0.003);
    }

    #[test]
    fn nonsense_input_is_safe() {
        let p = TonalPalette::new(f64::NAN, f64::INFINITY);
        assert_eq!(p.tone(f64::NAN), Rgb::BLACK);
        let _ = p.tone(50.0);
    }
}
