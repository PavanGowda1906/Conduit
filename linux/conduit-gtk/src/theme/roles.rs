//! The Material 3 color roles the app paints with, and every way to get them: Monet seed presets
//! (tonal palettes from [`super::tonal`]), the phone's Material You system palettes, and terminal
//! themes. Port of `Helpers/ThemeRoles.swift` and `UI/PixelTheme/PixelPalette.swift`.

use super::color::Rgb;
use super::terminal::TerminalTheme;
use super::tonal::SeedScheme;

/// Number of colors sent to the phone (`MAC_THEME_ROLE_NAMES` in conduit-protocol).
pub const PHONE_ROLE_COUNT: usize = 20;
/// Tones per Android system palette: 0, 10, 50, 100, 200 … 900, 1000.
pub const PHONE_TONES: usize = 13;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeRoles {
    pub is_dark: bool,
    pub seed: Rgb,

    pub surface: Rgb,
    pub surface_container_lowest: Rgb,
    pub surface_container_low: Rgb,
    pub surface_container: Rgb,
    pub surface_container_high: Rgb,
    pub surface_container_highest: Rgb,

    pub primary: Rgb,
    pub on_primary: Rgb,
    pub primary_container: Rgb,
    pub on_primary_container: Rgb,
    pub secondary_container: Rgb,
    pub on_secondary_container: Rgb,

    pub on_surface: Rgb,
    pub on_surface_variant: Rgb,
    pub outline: Rgb,
    pub outline_variant: Rgb,

    pub error: Rgb,
    pub error_container: Rgb,
    pub on_error_container: Rgb,
}

impl ThemeRoles {
    /// The 20 `0x00RRGGBB` colors for `ConduitClient::set_mac_theme`, in `MAC_THEME_ROLE_NAMES`
    /// order. The last ("seed") slot carries `primaryContainer`, exactly like the Mac app.
    pub fn phone_colors(&self) -> Vec<u32> {
        [
            self.surface,
            self.surface_container_lowest,
            self.surface_container_low,
            self.surface_container,
            self.surface_container_high,
            self.surface_container_highest,
            self.primary,
            self.on_primary,
            self.primary_container,
            self.on_primary_container,
            self.secondary_container,
            self.on_secondary_container,
            self.on_surface,
            self.on_surface_variant,
            self.outline,
            self.outline_variant,
            self.error,
            self.error_container,
            self.on_error_container,
            self.primary_container,
        ]
        .iter()
        .map(|c| c.to_u32())
        .collect()
    }
}

const ERR_DARK: (u32, u32, u32) = (0xFFB4AB, 0x93000A, 0xFFDAD6);
const ERR_LIGHT: (u32, u32, u32) = (0xBA1A1A, 0xFFDAD6, 0x410002);

// MARK: - Monet seed presets

/// The five curated PixelOS Wallpaper & Style seeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MonetPreset {
    PixelBlue,
    Sage,
    Terracotta,
    Lavender,
    Monochrome,
}

impl MonetPreset {
    pub const ALL: [MonetPreset; 5] = [
        MonetPreset::PixelBlue,
        MonetPreset::Sage,
        MonetPreset::Terracotta,
        MonetPreset::Lavender,
        MonetPreset::Monochrome,
    ];

    pub fn id(self) -> &'static str {
        match self {
            MonetPreset::PixelBlue => "pixel_blue",
            MonetPreset::Sage => "sage",
            MonetPreset::Terracotta => "terracotta",
            MonetPreset::Lavender => "lavender",
            MonetPreset::Monochrome => "monochrome",
        }
    }

    pub fn from_id(id: &str) -> Option<MonetPreset> {
        MonetPreset::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            MonetPreset::PixelBlue => "Pixel Blue",
            MonetPreset::Sage => "Sage",
            MonetPreset::Terracotta => "Terracotta",
            MonetPreset::Lavender => "Lavender",
            MonetPreset::Monochrome => "Monochrome",
        }
    }

    pub fn seed(self) -> Rgb {
        Rgb::from_u32(match self {
            MonetPreset::PixelBlue => 0xA8C7FA,
            MonetPreset::Sage => 0x9CD699,
            MonetPreset::Terracotta => 0xE5A982,
            MonetPreset::Lavender => 0xD1BCF5,
            MonetPreset::Monochrome => 0xC7C6CB,
        })
    }

    /// Four-quadrant swatch (top-left, top-right, bottom-left, bottom-right), as on PixelOS.
    pub fn swatch(self) -> [Rgb; 4] {
        let v: [u32; 4] = match self {
            MonetPreset::PixelBlue => [0xA8C7FA, 0xD3E2FF, 0x274773, 0x0A315B],
            MonetPreset::Sage => [0x9CD699, 0xC2ECC0, 0x244F27, 0x123815],
            MonetPreset::Terracotta => [0xE5A982, 0xFFDCC6, 0x6B3B1E, 0x46220B],
            MonetPreset::Lavender => [0xD1BCF5, 0xECE0FD, 0x49346D, 0x331F54],
            MonetPreset::Monochrome => [0xC7C6CB, 0xE4E2E7, 0x44464C, 0x2D3036],
        };
        v.map(Rgb::from_u32)
    }

    /// The preset's roles. Pixel Blue dark is the exact `macos/DESIGN.md` table; everything else
    /// comes from the tonal palettes.
    pub fn roles(self, is_dark: bool) -> ThemeRoles {
        if self == MonetPreset::PixelBlue && is_dark {
            return pixel_blue_dark();
        }
        roles_from_seed(self.seed(), is_dark)
    }
}

/// `macos/DESIGN.md` 2.1, Pixel Blue dark.
pub fn pixel_blue_dark() -> ThemeRoles {
    let c = Rgb::from_u32;
    ThemeRoles {
        is_dark: true,
        seed: c(0xA8C7FA),
        surface: c(0x111318),
        surface_container_lowest: c(0x0C0E13),
        surface_container_low: c(0x191C20),
        surface_container: c(0x1E2025),
        surface_container_high: c(0x23262C),
        surface_container_highest: c(0x2D3037),
        primary: c(0xD3E2FF),
        on_primary: c(0x0A315B),
        primary_container: c(0xA8C7FA),
        on_primary_container: c(0x062E6F),
        secondary_container: c(0x464951),
        on_secondary_container: c(0xD8DAE3),
        on_surface: c(0xE2E2E9),
        on_surface_variant: c(0xC3C6D0),
        outline: c(0x8D9199),
        outline_variant: c(0x43474F),
        error: c(ERR_DARK.0),
        error_container: c(ERR_DARK.1),
        on_error_container: c(ERR_DARK.2),
    }
}

/// Material 3 tonal-spot roles from one seed, with the PixelOS twist that dark mode fills
/// `primaryContainer` with the light seed tone (tone 80) for the active pills and tiles.
pub fn roles_from_seed(seed: Rgb, is_dark: bool) -> ThemeRoles {
    let s = SeedScheme::from_seed(seed);
    let (p, sc, n, nv) = (s.primary, s.secondary, s.neutral, s.neutral_variant);
    if is_dark {
        let primary_container = p.tone(80.0);
        let secondary_container = sc.tone(30.0);
        ThemeRoles {
            is_dark: true,
            seed,
            surface: n.tone(6.0),
            surface_container_lowest: n.tone(4.0),
            surface_container_low: n.tone(10.0),
            surface_container: n.tone(12.0),
            surface_container_high: n.tone(17.0),
            surface_container_highest: n.tone(22.0),
            primary: p.tone(90.0),
            on_primary: p.tone(20.0),
            primary_container,
            on_primary_container: p.tone(20.0).ensuring_contrast(4.5, primary_container),
            secondary_container,
            on_secondary_container: sc.tone(90.0),
            on_surface: n.tone(90.0),
            on_surface_variant: nv.tone(80.0),
            outline: nv.tone(60.0),
            outline_variant: nv.tone(30.0),
            error: Rgb::from_u32(ERR_DARK.0),
            error_container: Rgb::from_u32(ERR_DARK.1),
            on_error_container: Rgb::from_u32(ERR_DARK.2),
        }
    } else {
        ThemeRoles {
            is_dark: false,
            seed,
            surface: n.tone(98.0),
            surface_container_lowest: Rgb::WHITE,
            surface_container_low: n.tone(96.0),
            surface_container: n.tone(94.0),
            surface_container_high: n.tone(92.0),
            surface_container_highest: n.tone(90.0),
            primary: p.tone(40.0),
            on_primary: Rgb::WHITE,
            primary_container: p.tone(90.0),
            on_primary_container: p.tone(10.0),
            secondary_container: sc.tone(90.0),
            on_secondary_container: sc.tone(10.0),
            on_surface: n.tone(10.0),
            on_surface_variant: nv.tone(30.0),
            outline: nv.tone(50.0),
            outline_variant: nv.tone(80.0),
            error: Rgb::from_u32(ERR_LIGHT.0),
            error_container: Rgb::from_u32(ERR_LIGHT.1),
            on_error_container: Rgb::from_u32(ERR_LIGHT.2),
        }
    }
}

// MARK: - Phone (Material You system palette)

/// Android's five 13-tone system palettes, as reported by `telemetry.theme` / `PhoneThemeInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct PhonePalettes {
    pub accent1: Vec<Rgb>,
    pub accent2: Vec<Rgb>,
    pub accent3: Vec<Rgb>,
    pub neutral1: Vec<Rgb>,
    pub neutral2: Vec<Rgb>,
}

/// Index of each tone in a 13-entry palette.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
enum Tone {
    T0 = 0,
    T10,
    T50,
    T100,
    T200,
    T300,
    T400,
    T500,
    T600,
    T700,
    T800,
    T900,
    T1000,
}

impl PhonePalettes {
    /// `None` unless every palette has exactly 13 tones.
    pub fn new(
        a1: &[u32],
        a2: &[u32],
        a3: &[u32],
        n1: &[u32],
        n2: &[u32],
    ) -> Option<PhonePalettes> {
        if [a1, a2, a3, n1, n2].iter().any(|p| p.len() != PHONE_TONES) {
            return None;
        }
        let conv = |v: &[u32]| v.iter().map(|x| Rgb::from_u32(*x)).collect();
        Some(PhonePalettes {
            accent1: conv(a1),
            accent2: conv(a2),
            accent3: conv(a3),
            neutral1: conv(n1),
            neutral2: conv(n2),
        })
    }

    /// From the core's `PhoneThemeInfo`; `None` when unavailable or malformed.
    pub fn from_info(info: &conduit_ffi::PhoneThemeInfo) -> Option<PhonePalettes> {
        if !info.available {
            return None;
        }
        PhonePalettes::new(
            &info.accent1,
            &info.accent2,
            &info.accent3,
            &info.neutral1,
            &info.neutral2,
        )
    }

    /// All 65 values, `accent1 … neutral2`, for persisting.
    pub fn flatten(&self) -> Vec<u32> {
        [
            &self.accent1,
            &self.accent2,
            &self.accent3,
            &self.neutral1,
            &self.neutral2,
        ]
        .iter()
        .flat_map(|p| p.iter().map(|c| c.to_u32()))
        .collect()
    }

    pub fn unflatten(v: &[u32]) -> Option<PhonePalettes> {
        if v.len() != PHONE_TONES * 5 || v.iter().any(|x| *x > 0xFF_FFFF) {
            return None;
        }
        let t = PHONE_TONES;
        PhonePalettes::new(
            &v[0..t],
            &v[t..2 * t],
            &v[2 * t..3 * t],
            &v[3 * t..4 * t],
            &v[4 * t..5 * t],
        )
    }

    /// Maps the system palettes onto the app roles, mirroring the Material 3 schemes Android
    /// derives from them (same mapping as the Mac).
    pub fn roles(&self, is_dark: bool) -> ThemeRoles {
        let a1 = |t: Tone| self.accent1[t as usize];
        let a2 = |t: Tone| self.accent2[t as usize];
        let n1 = |t: Tone| self.neutral1[t as usize];
        let n2 = |t: Tone| self.neutral2[t as usize];
        if is_dark {
            return ThemeRoles {
                is_dark: true,
                seed: a1(Tone::T500),
                surface: n1(Tone::T900).mix(n1(Tone::T1000), 0.35),
                surface_container_lowest: n1(Tone::T900).mix(n1(Tone::T1000), 0.55),
                surface_container_low: n1(Tone::T900),
                surface_container: n1(Tone::T900).mix(n1(Tone::T800), 0.25),
                surface_container_high: n1(Tone::T900).mix(n1(Tone::T800), 0.5),
                surface_container_highest: n1(Tone::T800),
                primary: a1(Tone::T100),
                on_primary: a1(Tone::T800),
                primary_container: a1(Tone::T200),
                on_primary_container: a1(Tone::T800).ensuring_contrast(4.5, a1(Tone::T200)),
                secondary_container: a2(Tone::T700),
                on_secondary_container: a2(Tone::T100),
                on_surface: n1(Tone::T100),
                on_surface_variant: n2(Tone::T200),
                outline: n2(Tone::T400),
                outline_variant: n2(Tone::T700),
                error: Rgb::from_u32(ERR_DARK.0),
                error_container: Rgb::from_u32(ERR_DARK.1),
                on_error_container: Rgb::from_u32(ERR_DARK.2),
            };
        }
        ThemeRoles {
            is_dark: false,
            seed: a1(Tone::T500),
            surface: n1(Tone::T10).mix(n1(Tone::T50), 0.5),
            surface_container_lowest: n1(Tone::T0),
            surface_container_low: n1(Tone::T50),
            surface_container: n1(Tone::T50).mix(n1(Tone::T100), 0.5),
            surface_container_high: n1(Tone::T100),
            surface_container_highest: n1(Tone::T100).mix(n1(Tone::T200), 0.4),
            primary: a1(Tone::T600),
            on_primary: n1(Tone::T0),
            primary_container: a1(Tone::T100),
            on_primary_container: a1(Tone::T900),
            secondary_container: a2(Tone::T100),
            on_secondary_container: a2(Tone::T900),
            on_surface: n1(Tone::T900),
            on_surface_variant: n2(Tone::T700),
            outline: n2(Tone::T500),
            outline_variant: n2(Tone::T200),
            error: Rgb::from_u32(ERR_LIGHT.0),
            error_container: Rgb::from_u32(ERR_LIGHT.1),
            on_error_container: Rgb::from_u32(ERR_LIGHT.2),
        }
    }
}

// MARK: - Terminal themes

/// Which ANSI hue becomes the accent of a terminal theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeAccent {
    Auto,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
}

impl ThemeAccent {
    pub const ALL: [ThemeAccent; 7] = [
        ThemeAccent::Auto,
        ThemeAccent::Red,
        ThemeAccent::Green,
        ThemeAccent::Yellow,
        ThemeAccent::Blue,
        ThemeAccent::Magenta,
        ThemeAccent::Cyan,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ThemeAccent::Auto => "auto",
            ThemeAccent::Red => "red",
            ThemeAccent::Green => "green",
            ThemeAccent::Yellow => "yellow",
            ThemeAccent::Blue => "blue",
            ThemeAccent::Magenta => "magenta",
            ThemeAccent::Cyan => "cyan",
        }
    }

    pub fn from_id(id: &str) -> Option<ThemeAccent> {
        ThemeAccent::ALL.into_iter().find(|a| a.id() == id)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ThemeAccent::Auto => "Auto",
            ThemeAccent::Red => "Red",
            ThemeAccent::Green => "Green",
            ThemeAccent::Yellow => "Yellow",
            ThemeAccent::Blue => "Blue",
            ThemeAccent::Magenta => "Magenta",
            ThemeAccent::Cyan => "Cyan",
        }
    }

    /// ANSI normal-color index (1…6); `None` for `Auto`.
    pub fn ansi_index(self) -> Option<usize> {
        match self {
            ThemeAccent::Auto => None,
            ThemeAccent::Red => Some(1),
            ThemeAccent::Green => Some(2),
            ThemeAccent::Yellow => Some(3),
            ThemeAccent::Blue => Some(4),
            ThemeAccent::Magenta => Some(5),
            ThemeAccent::Cyan => Some(6),
        }
    }
}

/// Normal or bright variant of ANSI hue `index` (1…6), whichever stands out more.
pub fn accent_color(theme: &TerminalTheme, index: usize) -> Rgb {
    let normal = theme.ansi[index];
    let bright = theme.ansi[index + 8];
    if normal.contrast(theme.background) >= bright.contrast(theme.background) {
        normal
    } else {
        bright
    }
}

/// Blue unless it is too dull or too close to the background, then the most vivid readable hue.
pub fn resolved_accent(theme: &TerminalTheme, choice: ThemeAccent) -> Rgb {
    if let Some(i) = choice.ansi_index() {
        return accent_color(theme, i);
    }
    let blue = accent_color(theme, 4);
    if blue.hsb().1 >= 0.18 && blue.contrast(theme.background) >= 2.2 {
        return blue;
    }
    let candidates: Vec<Rgb> = [4, 5, 6, 2, 3, 1]
        .iter()
        .map(|i| accent_color(theme, *i))
        .collect();
    let readable: Vec<Rgb> = candidates
        .iter()
        .copied()
        .filter(|c| c.contrast(theme.background) >= 2.2)
        .collect();
    let pool = if readable.is_empty() {
        &candidates
    } else {
        &readable
    };
    pool.iter()
        .copied()
        .max_by(|a, b| a.hsb().1.total_cmp(&b.hsb().1))
        .unwrap_or(blue)
}

fn readable_on(fill: Rgb, preferred: &[Rgb]) -> Rgb {
    if let Some(ok) = preferred.iter().find(|c| c.contrast(fill) >= 4.5) {
        return *ok;
    }
    let mut all = preferred.to_vec();
    all.extend([Rgb::BLACK, Rgb::WHITE]);
    fill.best_contrast(&all)
}

/// Roles for a terminal theme; the theme's background decides light or dark.
pub fn roles_from_terminal(theme: &TerminalTheme, choice: ThemeAccent) -> ThemeRoles {
    let bg = theme.background;
    let fg = theme.foreground;
    let dark = theme.is_dark();
    let accent = resolved_accent(theme, choice);
    let primary = (if dark {
        accent.mix(Rgb::WHITE, 0.3)
    } else {
        accent.mix(Rgb::BLACK, 0.25)
    })
    .ensuring_contrast(3.0, bg);
    let red = if theme.ansi[1].contrast(bg) >= theme.ansi[9].contrast(bg) {
        theme.ansi[1]
    } else {
        theme.ansi[9]
    };
    let error_container = bg.mix(red, if dark { 0.32 } else { 0.22 });
    let secondary_container = bg.mix(accent, 0.22);
    ThemeRoles {
        is_dark: dark,
        seed: accent,
        surface: bg,
        surface_container_lowest: if dark {
            bg.mix(Rgb::BLACK, 0.3)
        } else {
            bg.mix(Rgb::WHITE, 0.6)
        },
        surface_container_low: bg.mix(fg, 0.035),
        surface_container: bg.mix(fg, 0.06),
        surface_container_high: bg.mix(fg, 0.09),
        surface_container_highest: bg.mix(fg, 0.13),
        primary,
        on_primary: primary.best_contrast(&[bg, Rgb::BLACK, Rgb::WHITE]),
        primary_container: accent,
        on_primary_container: readable_on(accent, &[bg, bg.mix(Rgb::BLACK, 0.5), fg]),
        secondary_container,
        on_secondary_container: fg.ensuring_contrast(4.5, secondary_container),
        on_surface: fg.ensuring_contrast(4.5, bg),
        on_surface_variant: fg.mix(bg, 0.25).ensuring_contrast(3.5, bg),
        outline: fg.mix(bg, 0.5),
        outline_variant: fg.mix(bg, 0.78),
        error: red.ensuring_contrast(3.0, bg),
        error_container,
        on_error_container: (if dark {
            red.mix(Rgb::WHITE, 0.55)
        } else {
            red.mix(Rgb::BLACK, 0.55)
        })
        .ensuring_contrast(4.5, error_container),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_legible(r: &ThemeRoles, label: &str) {
        assert!(
            r.on_surface.contrast(r.surface) >= 4.5,
            "{label}: onSurface"
        );
        assert!(
            r.on_surface.contrast(r.surface_container_highest) >= 4.5,
            "{label}: onSurface/highest"
        );
        assert!(
            r.on_primary_container.contrast(r.primary_container) >= 4.5,
            "{label}: onPrimaryContainer"
        );
        assert!(
            r.on_secondary_container.contrast(r.secondary_container) >= 4.5,
            "{label}: onSecondaryContainer"
        );
        assert!(
            r.on_error_container.contrast(r.error_container) >= 4.5,
            "{label}: onErrorContainer"
        );
        assert!(
            r.on_surface_variant.contrast(r.surface) >= 3.0,
            "{label}: onSurfaceVariant"
        );
    }

    #[test]
    fn every_preset_is_legible_in_both_modes() {
        for p in MonetPreset::ALL {
            for dark in [true, false] {
                let r = p.roles(dark);
                assert_eq!(r.is_dark, dark);
                assert_eq!(r.surface.is_dark(), dark, "{} dark={dark}", p.id());
                assert_legible(&r, p.id());
                assert!(
                    r.on_primary.contrast(r.primary) >= 4.5,
                    "{} onPrimary",
                    p.id()
                );
            }
        }
    }

    #[test]
    fn surfaces_step_in_order() {
        for p in MonetPreset::ALL {
            let d = p.roles(true);
            let ls: Vec<f64> = [
                d.surface_container_lowest,
                d.surface,
                d.surface_container_low,
                d.surface_container,
                d.surface_container_high,
                d.surface_container_highest,
            ]
            .iter()
            .map(|c| c.luminance())
            .collect();
            assert!(
                ls.windows(2).all(|w| w[0] <= w[1]),
                "{} dark surfaces {ls:?}",
                p.id()
            );
            let l = p.roles(false);
            let ls: Vec<f64> = [
                l.surface_container_lowest,
                l.surface,
                l.surface_container_low,
                l.surface_container,
                l.surface_container_high,
                l.surface_container_highest,
            ]
            .iter()
            .map(|c| c.luminance())
            .collect();
            assert!(
                ls.windows(2).all(|w| w[0] >= w[1]),
                "{} light surfaces {ls:?}",
                p.id()
            );
        }
    }

    #[test]
    fn pixel_blue_dark_matches_design_table() {
        let r = MonetPreset::PixelBlue.roles(true);
        assert_eq!(r.surface.to_u32(), 0x111318);
        assert_eq!(r.primary_container.to_u32(), 0xA8C7FA);
        assert_eq!(r.on_primary_container.to_u32(), 0x062E6F);
    }

    #[test]
    fn preset_ids_round_trip() {
        for p in MonetPreset::ALL {
            assert_eq!(MonetPreset::from_id(p.id()), Some(p));
        }
        for a in ThemeAccent::ALL {
            assert_eq!(ThemeAccent::from_id(a.id()), Some(a));
        }
        assert_eq!(MonetPreset::from_id("nope"), None);
    }

    #[test]
    fn phone_colors_follow_protocol_order() {
        let r = MonetPreset::PixelBlue.roles(true);
        let v = r.phone_colors();
        assert_eq!(v.len(), PHONE_ROLE_COUNT);
        assert_eq!(
            v.len(),
            conduit_protocol::device::MAC_THEME_ROLE_NAMES.len()
        );
        assert_eq!(v[0], 0x111318);
        assert_eq!(v[8], 0xA8C7FA);
        assert_eq!(v[19], 0xA8C7FA);
    }

    fn sample_phone() -> PhonePalettes {
        // A blue Material You palette built from our own tonal engine.
        let s = SeedScheme::from_seed(Rgb::from_u32(0x4285F4));
        let tones = [
            100.0, 99.0, 95.0, 90.0, 80.0, 70.0, 60.0, 50.0, 40.0, 30.0, 20.0, 10.0, 0.0,
        ];
        let pal = |p: super::super::tonal::TonalPalette| -> Vec<u32> {
            tones.iter().map(|t| p.tone(*t).to_u32()).collect()
        };
        PhonePalettes::new(
            &pal(s.primary),
            &pal(s.secondary),
            &pal(s.tertiary),
            &pal(s.neutral),
            &pal(s.neutral_variant),
        )
        .expect("13 tones each")
    }

    #[test]
    fn phone_palettes_map_and_round_trip() {
        let p = sample_phone();
        assert_eq!(PhonePalettes::unflatten(&p.flatten()), Some(p.clone()));
        assert!(PhonePalettes::unflatten(&[0; 64]).is_none());
        assert!(PhonePalettes::new(&[0; 12], &[0; 13], &[0; 13], &[0; 13], &[0; 13]).is_none());
        let d = p.roles(true);
        let l = p.roles(false);
        assert!(d.surface.is_dark() && !l.surface.is_dark());
        assert_legible(&d, "phone dark");
        assert_legible(&l, "phone light");
    }

    #[test]
    fn terminal_roles_take_mode_from_background() {
        let t = TerminalTheme::new(
            "test".into(),
            Rgb::from_u32(0x1d1f21),
            Rgb::from_u32(0xc5c8c6),
            vec![
                0x282a2e, 0xa54242, 0x8c9440, 0xde935f, 0x5f819d, 0x85678f, 0x5e8d87, 0x707880,
                0x373b41, 0xcc6666, 0xb5bd68, 0xf0c674, 0x81a2be, 0xb294bb, 0x8abeb7, 0xc5c8c6,
            ]
            .into_iter()
            .map(Rgb::from_u32)
            .collect(),
        );
        let r = roles_from_terminal(&t, ThemeAccent::Auto);
        assert!(r.is_dark);
        assert_eq!(r.surface.to_u32(), 0x1d1f21);
        assert!(r.on_surface.contrast(r.surface) >= 4.5);
        assert!(r.primary.contrast(r.surface) >= 3.0);
        assert_eq!(resolved_accent(&t, ThemeAccent::Red), accent_color(&t, 1));
    }
}
