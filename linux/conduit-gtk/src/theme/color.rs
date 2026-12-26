//! sRGB value type with hex parsing, WCAG contrast and mixing. Port of
//! `macos/Conduit/Helpers/ThemeColor.swift` (`ThemeRGB`). Pure and unit-tested.

/// An sRGB color with components in `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

fn clamp01(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl Rgb {
    pub const BLACK: Rgb = Rgb {
        r: 0.0,
        g: 0.0,
        b: 0.0,
    };
    pub const WHITE: Rgb = Rgb {
        r: 1.0,
        g: 1.0,
        b: 1.0,
    };

    pub fn new(r: f64, g: f64, b: f64) -> Rgb {
        Rgb {
            r: clamp01(r),
            g: clamp01(g),
            b: clamp01(b),
        }
    }

    /// `0xRRGGBB`; higher bits are ignored.
    pub fn from_u32(rgb24: u32) -> Rgb {
        Rgb::new(
            f64::from((rgb24 >> 16) & 0xFF) / 255.0,
            f64::from((rgb24 >> 8) & 0xFF) / 255.0,
            f64::from(rgb24 & 0xFF) / 255.0,
        )
    }

    /// Accepts `#rrggbb`, `rrggbb`, `#rgb`, `0xrrggbb`, `#rrggbbaa` (alpha ignored) and the
    /// Xresources form `rgb:rr/gg/bb`. Surrounding quotes and whitespace are ignored.
    pub fn parse(text: &str) -> Option<Rgb> {
        let s = text.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        let lower = s.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("rgb:") {
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() != 3 {
                return None;
            }
            let mut comps = [0.0f64; 3];
            for (i, part) in parts.iter().enumerate() {
                if !(1..=4).contains(&part.len()) {
                    return None;
                }
                let v = u32::from_str_radix(part, 16).ok()?;
                let max = f64::from((1u32 << (4 * part.len() as u32)) - 1);
                comps[i] = f64::from(v) / max;
            }
            return Some(Rgb::new(comps[0], comps[1], comps[2]));
        }
        let hex = lower
            .strip_prefix('#')
            .or_else(|| lower.strip_prefix("0x"))
            .unwrap_or(&lower);
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let six: String = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 => hex.to_owned(),
            8 => hex[..6].to_owned(),
            _ => return None,
        };
        u32::from_str_radix(&six, 16).ok().map(Rgb::from_u32)
    }

    fn byte(v: f64) -> u32 {
        (clamp01(v) * 255.0).round() as u32
    }

    pub fn to_u32(self) -> u32 {
        (Self::byte(self.r) << 16) | (Self::byte(self.g) << 8) | Self::byte(self.b)
    }

    /// `#rrggbb` (lowercase, as GTK CSS expects nothing in particular).
    pub fn hex(self) -> String {
        format!("#{:06x}", self.to_u32())
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f64 {
        0.2126 * srgb_to_linear(self.r)
            + 0.7152 * srgb_to_linear(self.g)
            + 0.0722 * srgb_to_linear(self.b)
    }

    pub fn is_dark(self) -> bool {
        self.luminance() < 0.18
    }

    /// WCAG contrast ratio, `1..=21`.
    pub fn contrast(self, other: Rgb) -> f64 {
        let a = self.luminance() + 0.05;
        let b = other.luminance() + 0.05;
        a.max(b) / a.min(b)
    }

    /// sRGB-space mix: `0` is `self`, `1` is `other`.
    pub fn mix(self, other: Rgb, amount: f64) -> Rgb {
        let t = clamp01(amount);
        Rgb::new(
            self.r + (other.r - self.r) * t,
            self.g + (other.g - self.g) * t,
            self.b + (other.b - self.b) * t,
        )
    }

    /// HSB with every component in `0..=1`.
    pub fn hsb(self) -> (f64, f64, f64) {
        let max = self.r.max(self.g).max(self.b);
        let min = self.r.min(self.g).min(self.b);
        let delta = max - min;
        let mut hue = 0.0;
        if delta > 0.0 {
            hue = if max == self.r {
                ((self.g - self.b) / delta).rem_euclid(6.0)
            } else if max == self.g {
                (self.b - self.r) / delta + 2.0
            } else {
                (self.r - self.g) / delta + 4.0
            };
            hue /= 6.0;
        }
        (hue, if max > 0.0 { delta / max } else { 0.0 }, max)
    }

    pub fn from_hsb(hue: f64, saturation: f64, brightness: f64) -> Rgb {
        let h = hue.rem_euclid(1.0) * 6.0;
        let s = clamp01(saturation);
        let v = clamp01(brightness);
        let c = v * s;
        let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Rgb::new(r + m, g + m, b + m)
    }

    /// The candidate with the highest contrast against `self`.
    pub fn best_contrast(self, candidates: &[Rgb]) -> Rgb {
        candidates
            .iter()
            .copied()
            .max_by(|a, b| self.contrast(*a).total_cmp(&self.contrast(*b)))
            .unwrap_or(if self.is_dark() {
                Rgb::WHITE
            } else {
                Rgb::BLACK
            })
    }

    /// Moves `self` toward white or black until it reaches `ratio` against `background` (or as
    /// close as possible), keeping its hue.
    pub fn ensuring_contrast(self, ratio: f64, background: Rgb) -> Rgb {
        if self.contrast(background) >= ratio {
            return self;
        }
        let target = if background.is_dark() {
            Rgb::WHITE
        } else {
            Rgb::BLACK
        };
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..16 {
            let mid = (lo + hi) / 2.0;
            if self.mix(target, mid).contrast(background) >= ratio {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        self.mix(target, hi)
    }
}

pub(crate) fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_hex_form() {
        assert_eq!(Rgb::parse("#A8C7FA").map(Rgb::to_u32), Some(0xA8C7FA));
        assert_eq!(Rgb::parse("a8c7fa").map(Rgb::to_u32), Some(0xA8C7FA));
        assert_eq!(Rgb::parse("0xa8c7fa").map(Rgb::to_u32), Some(0xA8C7FA));
        assert_eq!(Rgb::parse("\"#fff\"").map(Rgb::to_u32), Some(0xFFFFFF));
        assert_eq!(Rgb::parse("#a8c7fa80").map(Rgb::to_u32), Some(0xA8C7FA));
        assert_eq!(Rgb::parse("rgb:ff/80/00").map(Rgb::to_u32), Some(0xFF8000));
        assert_eq!(Rgb::parse("rgb:ffff/0/0").map(Rgb::to_u32), Some(0xFF0000));
        assert!(Rgb::parse("#12345").is_none());
        assert!(Rgb::parse("zzzzzz").is_none());
        assert!(Rgb::parse("").is_none());
        assert_eq!(Rgb::from_u32(0x123456).hex(), "#123456");
    }

    #[test]
    fn contrast_and_luminance() {
        assert!((Rgb::BLACK.contrast(Rgb::WHITE) - 21.0).abs() < 1e-9);
        assert!(Rgb::BLACK.is_dark());
        assert!(!Rgb::WHITE.is_dark());
        let fixed = Rgb::from_u32(0x777777).ensuring_contrast(7.0, Rgb::BLACK);
        assert!(fixed.contrast(Rgb::BLACK) >= 7.0);
    }

    #[test]
    fn hsb_round_trips() {
        for v in [
            0xA8C7FAu32,
            0x9CD699,
            0xE5A982,
            0x000000,
            0xFFFFFF,
            0xFF0000,
        ] {
            let c = Rgb::from_u32(v);
            let (h, s, b) = c.hsb();
            assert_eq!(Rgb::from_hsb(h, s, b).to_u32(), v);
        }
    }

    #[test]
    fn nan_clamps() {
        assert_eq!(Rgb::new(f64::NAN, 2.0, -1.0).to_u32(), 0x00FF00);
    }
}
