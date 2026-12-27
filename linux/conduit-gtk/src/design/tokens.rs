//! Design tokens: typography, shape, spacing, motion, icon names, and the glass colour tokens
//! derived from a [`ThemeRoles`] palette and a [`GlassLevel`]. Pure and unit-tested.
//!
//! Colour math is not duplicated here: every colour comes from the theme crate's roles, and
//! contrast uses [`Rgb::contrast`] / [`Rgb::ensuring_contrast`]. The only thing this module adds
//! is alpha: glass fills are `rgba()` layers, and [`GlassTokens::new`] solves the window alpha so
//! body text stays at 4.5:1 over the worst-case desktop behind the window (white behind a dark
//! window, black behind a light one), since a blurred wallpaper can be anything.

use super::glass::{by_tint, GlassLevel, DEFAULT_TINT};
use crate::theme::color::Rgb;
use crate::theme::roles::ThemeRoles;

// MARK: Typography

/// Default UI font stack: Plus Jakarta Sans (bundled, OFL), the Mac app's face, then Inter and
/// GNOME's Cantarell. The user's "Interface font" choice replaces the head of this stack at runtime
/// (`fonts::UiFont::stack`); this constant is what a stylesheet gets before that applies.
pub const FONT_STACK: &str =
    "\"Plus Jakarta Sans\", \"Inter Variable\", \"Inter\", \"Cantarell\", sans-serif";
/// What follows the chosen face in every UI stack (`fonts::UiFont::stack`).
pub const FONT_FALLBACK: &str = FONT_STACK;
/// Numerals, codes and readouts: Google Sans Code (bundled, OFL), then common monospace faces.
pub const MONO_STACK: &str =
    "\"Google Sans Code\", \"JetBrains Mono\", \"Cascadia Code\", \"DejaVu Sans Mono\", monospace";

/// A type role: size in px and weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeRole {
    pub class: &'static str,
    pub size_px: u32,
    pub weight: u32,
}

pub const DISPLAY: TypeRole = TypeRole { class: "cg-display", size_px: 44, weight: 600 };
pub const TITLE: TypeRole = TypeRole { class: "cg-title", size_px: 20, weight: 600 };
pub const BODY: TypeRole = TypeRole { class: "cg-body", size_px: 15, weight: 400 };
pub const LABEL: TypeRole = TypeRole { class: "cg-label", size_px: 13, weight: 500 };
pub const TYPE_ROLES: [TypeRole; 4] = [DISPLAY, TITLE, BODY, LABEL];

/// Which family a Lens type role uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// The interface face: Plus Jakarta Sans by default ([`FONT_STACK`]), or the user's choice.
    Sans,
    /// Google Sans Code ([`MONO_STACK`]), tabular figures.
    Code,
}

/// A type role: px size, line height, weight, tracking (px) and family. Display sizes also
/// set the variable font's optical size axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LensType {
    pub class: &'static str,
    pub size: f32,
    pub line: f32,
    pub weight: u32,
    pub tracking: f32,
    pub face: Face,
}

const fn lt(class: &'static str, size: f32, line: f32, weight: u32, tracking: f32, face: Face) -> LensType {
    LensType { class, size, line, weight, tracking, face }
}

/// The type scale of the Mac app (`PixelTypography.swift`), under the class names the pages use.
pub mod lens_type {
    use super::{lt, Face, LensType};
    /// Home's title, the phone's name: `displaySmall`.
    pub const HERO: LensType = lt("cg-hero-title", 34.0, 42.0, 600, 0.0, Face::Sans);
    pub const DISPLAY: LensType = lt("cg-display", 34.0, 42.0, 600, 0.0, Face::Sans);
    /// Page titles: `headlineMedium`.
    pub const HEADLINE: LensType = lt("cg-headline", 24.0, 30.0, 600, 0.0, Face::Sans);
    /// `titleLarge`.
    pub const TITLE: LensType = lt("cg-title", 20.0, 26.0, 600, 0.0, Face::Sans);
    /// Section headings ("Quick Controls"): `titleMedium`.
    pub const SECTION: LensType = lt("cg-section-title", 16.0, 20.0, 600, 0.0, Face::Sans);
    /// `bodyMedium`.
    pub const BODY_LARGE: LensType = lt("cg-body-large", 14.0, 19.0, 400, 0.0, Face::Sans);
    pub const BODY: LensType = lt("cg-body", 14.0, 19.0, 400, 0.0, Face::Sans);
    /// List row, card and button titles: `labelLarge`.
    pub const ROW_TITLE: LensType = lt("cg-row-title", 14.0, 18.0, 600, 0.0, Face::Sans);
    /// `labelMedium`.
    pub const LABEL: LensType = lt("cg-label", 12.0, 16.0, 500, 0.0, Face::Sans);
    /// The line under a title: `labelSmall`.
    pub const CAPTION: LensType = lt("cg-caption", 11.0, 15.0, 500, 0.0, Face::Sans);
    /// StatTile numbers.
    pub const STAT: LensType = lt("cg-stat", 24.0, 30.0, 600, 0.0, Face::Code);
    pub const STAT_UNIT: LensType = lt("cg-stat-unit", 14.0, 18.0, 500, 0.0, Face::Code);
    /// Codes, paths, readouts inline with text.
    pub const MONO: LensType = lt("cg-mono", 13.0, 18.0, 500, 0.0, Face::Code);
    pub const MONO_SMALL: LensType = lt("cg-mono-small", 12.0, 16.0, 500, 0.0, Face::Code);
    /// Lock-screen clock on the hero phone.
    pub const CLOCK: LensType = lt("cg-clock", 88.0, 82.0, 500, -4.4, Face::Sans);
    pub const ALL: [LensType; 15] = [
        HERO, DISPLAY, HEADLINE, TITLE, SECTION, BODY_LARGE, BODY, ROW_TITLE, LABEL, CAPTION, STAT,
        STAT_UNIT, MONO, MONO_SMALL, CLOCK,
    ];
}

// MARK: Lens spacing, shape and elevation

/// 4 px spacing grid.
pub mod space {
    pub const XXS: i32 = 4;
    pub const XS: i32 = 8;
    pub const S: i32 = 12;
    pub const M: i32 = 16;
    pub const L: i32 = 24;
    pub const XL: i32 = 32;
    pub const XXL: i32 = 40;
    /// Page gutter (the mockup's 56 px left margin).
    pub const PAGE: i32 = 56;
    /// Page gutter below 760 px.
    pub const PAGE_COMPACT: i32 = 20;
}

/// Aero Command precision shape scale, plus the Lens object radii.
pub mod shape {
    pub const NONE: f32 = 0.0;
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 10.0;
    pub const L: f32 = 14.0;
    pub const L_INCREASED: f32 = 16.0;
    pub const XL: f32 = 18.0;
    pub const XL_INCREASED: f32 = 22.0;
    pub const XXL: f32 = 36.0;
    /// Stadium / circle: clamped to half the short side when drawn.
    pub const FULL: f32 = 9999.0;
    /// The app window and large glass panels.
    pub const WINDOW: f32 = 20.0;
    /// Icon tiles in list rows (40 px tile).
    pub const ICON_TILE: f32 = 10.0;
    /// List rows (hover fill).
    pub const ROW: f32 = 12.0;
    /// Hero phone outer corner (272 x 592 body).
    pub const PHONE: f32 = 42.0;
}

/// Concentric corner: the inner radius of something inset by `padding` inside a shape of
/// radius `outer` (never below `min`).
pub fn concentric(outer: f32, padding: f32, min: f32) -> f32 {
    (outer - padding).max(min)
}

/// Elevation is light, not borders: a wide soft shadow, a top rim light and an inner top glow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Elevation {
    pub shadow_y: f32,
    pub shadow_blur: f32,
    pub shadow_alpha: f32,
    /// Contact shadow (tight, under the edge).
    pub contact_alpha: f32,
    pub rim_alpha: f32,
    pub glow_alpha: f32,
}

pub const ELEVATION: [Elevation; 4] = [
    Elevation { shadow_y: 0.0, shadow_blur: 0.0, shadow_alpha: 0.0, contact_alpha: 0.0, rim_alpha: 0.20, glow_alpha: 0.12 },
    Elevation { shadow_y: 6.0, shadow_blur: 18.0, shadow_alpha: 0.26, contact_alpha: 0.28, rim_alpha: 0.28, glow_alpha: 0.18 },
    Elevation { shadow_y: 16.0, shadow_blur: 38.0, shadow_alpha: 0.38, contact_alpha: 0.42, rim_alpha: 0.32, glow_alpha: 0.24 },
    Elevation { shadow_y: 40.0, shadow_blur: 100.0, shadow_alpha: 0.58, contact_alpha: 0.38, rim_alpha: 0.24, glow_alpha: 0.20 },
];

// MARK: Shape and spacing

pub const RADIUS_CARD: u32 = 24;
pub const RADIUS_HERO: u32 = 28;
pub const RADIUS_STADIUM: u32 = 999;
/// Active Quick Tile squircle.
pub const RADIUS_TILE_ACTIVE: u32 = 20;
pub const RADIUS_FAB: u32 = 16;
pub const RADIUS_ARTWORK: u32 = 16;
/// Grouped list: outer corners, inner corners, gap between rows.
pub const LIST_OUTER: u32 = 24;
pub const LIST_INNER: u32 = 6;
pub const LIST_GAP: u32 = 2;
/// Minimum interactive target.
pub const TARGET: u32 = 44;
pub const ICON: u32 = 20;
/// Bottom inset pages keep so content scrolls clear of the floating nav pill.
pub const NAV_CLEARANCE: i32 = 88;
/// Bottom margin of a page's scrolled content: clears the floating dock (nav pill and route
/// pill) so the last row can scroll above it. Use this instead of hard-coded clearances.
pub const PAGE_BOTTOM: i32 = NAV_CLEARANCE;
/// Gap between the pill and the window's bottom edge.
pub const NAV_MARGIN: i32 = 18;
/// Below this width (sp) the pill gives way to the sidebar.
pub const NAV_PILL_MIN_WIDTH_SP: f64 = 560.0;

// MARK: Motion

/// Ease-out-expo-like Material emphasized decelerate.
pub const EASE: &str = "cubic-bezier(0.2, 0, 0, 1)";
pub const DURATION_FAST_MS: u32 = 180;
pub const DURATION_MEDIUM_MS: u32 = 250;

// MARK: Icons (Adwaita symbolic names, all shipped by adwaita-icon-theme 46+)

pub mod icons {
    pub const HOME: &str = "go-home-symbolic";
    pub const FILES: &str = "folder-symbolic";
    pub const APPS: &str = "view-app-grid-symbolic";
    pub const ALERTS: &str = "preferences-system-notifications-symbolic";
    pub const MIRROR: &str = "camera-video-symbolic";
    pub const SETTINGS: &str = "emblem-system-symbolic";
    pub const ROUTE_USB: &str = "drive-harddisk-usb-symbolic";
    pub const ROUTE_WIFI: &str = "network-wireless-symbolic";
    pub const OFFLINE: &str = "network-wireless-offline-symbolic";
    pub const PLAY: &str = "media-playback-start-symbolic";
    pub const PAUSE: &str = "media-playback-pause-symbolic";
    pub const NEXT: &str = "media-skip-forward-symbolic";
    pub const PREVIOUS: &str = "media-skip-backward-symbolic";
    pub const ARTWORK: &str = "audio-x-generic-symbolic";
    pub const CHECK: &str = "object-select-symbolic";
    pub const CLOSE: &str = "window-close-symbolic";
    pub const ADD: &str = "list-add-symbolic";
    pub const COPY: &str = "edit-copy-symbolic";
    pub const SEND: &str = "document-send-symbolic";
    pub const SEARCH: &str = "system-search-symbolic";
    pub const DISPLAY: &str = "video-display-symbolic";
    pub const CAMERA: &str = "camera-photo-symbolic";
    pub const PHONE: &str = "phone-symbolic";
    pub const EMPTY_ALERTS: &str = "notifications-disabled-symbolic";
    pub const INFO: &str = "dialog-information-symbolic";
}

// MARK: Colour with alpha

/// An sRGB colour with straight alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub rgb: Rgb,
    pub a: f64,
}

impl Rgba {
    pub fn new(rgb: Rgb, a: f64) -> Rgba {
        let a = if a.is_finite() { a.clamp(0.0, 1.0) } else { 1.0 };
        Rgba { rgb, a }
    }

    pub fn opaque(rgb: Rgb) -> Rgba {
        Rgba::new(rgb, 1.0)
    }

    pub const TRANSPARENT: Rgba = Rgba { rgb: Rgb::BLACK, a: 0.0 };

    /// Source-over compositing in sRGB space (what GTK's renderer does).
    pub fn over(self, below: Rgb) -> Rgb {
        below.mix(self.rgb, self.a)
    }

    /// CSS literal: `#rrggbb` when opaque, else `rgba(r, g, b, a)`.
    pub fn css(self) -> String {
        if self.a >= 0.999 {
            return self.rgb.hex();
        }
        let v = self.rgb.to_u32();
        format!(
            "rgba({}, {}, {}, {:.3})",
            (v >> 16) & 0xFF,
            (v >> 8) & 0xFF,
            v & 0xFF,
            self.a
        )
    }
}

/// Minimum contrast for body and label text (WCAG AA).
pub const TEXT_CONTRAST: f64 = 4.5;
/// Minimum contrast for icons and other non-text UI (WCAG 1.4.11).
pub const UI_CONTRAST: f64 = 3.0;

/// Every glass colour the stylesheet uses, resolved for one palette and level.
#[derive(Debug, Clone, PartialEq)]
pub struct GlassTokens {
    pub level: GlassLevel,
    pub is_dark: bool,
    /// The window background (the only translucent layer the compositor sees).
    pub window: Rgba,
    /// Level-1 card fill.
    pub card: Rgba,
    /// Level-2 fill (a card inside a card, tiles and chips at rest).
    pub card_inner: Rgba,
    /// 1px inner highlight border.
    pub highlight: Rgba,
    /// Top of the specular sheen gradient (fades to transparent).
    pub sheen: Rgba,
    /// Soft card shadow.
    pub shadow: Rgba,
    /// Hero header fill and its text colour.
    pub hero: Rgba,
    pub hero_text: Rgb,
    /// Floating nav pill and in-app alert cards: opaque enough to float over content.
    pub float: Rgba,
    /// Hover / pressed state layers.
    pub hover: Rgba,
    pub pressed: Rgba,
    /// Body text and secondary text, adjusted to 4.5:1 over every glass fill.
    pub text: Rgb,
    pub text_variant: Rgb,
    /// Solid fills from the palette.
    pub accent_fill: Rgb,
    pub accent_text: Rgb,
    pub accent: Rgb,
    pub track: Rgb,
    pub outline: Rgb,
}

struct Prefs {
    alpha: f64,
    card: Rgba,
    card_inner: Rgba,
    hero_alpha: f64,
}

fn prefs(r: &ThemeRoles, level: GlassLevel, tint: f64) -> Prefs {
    let white = Rgb::WHITE;
    let (alpha, card_a, inner_a) = match (level, r.is_dark) {
        (GlassLevel::Glass, true) => (by_tint(tint, 0.36, 0.62, 0.94), 0.07, 0.06),
        (GlassLevel::Glass, false) => (by_tint(tint, 0.46, 0.70, 0.95), 0.55, 0.45),
        (GlassLevel::Solid, _) => (1.0, 1.0, 1.0),
    };
    if level == GlassLevel::Solid {
        return Prefs {
            alpha,
            card: Rgba::opaque(r.surface_container_high),
            card_inner: Rgba::opaque(r.surface_container_low),
            hero_alpha: 1.0,
        };
    }
    Prefs {
        alpha,
        card: Rgba::new(white, card_a),
        card_inner: Rgba::new(white, inner_a),
        hero_alpha: if r.is_dark { 0.16 } else { 0.30 },
    }
}

impl GlassTokens {
    /// Resolves the tokens. For the translucent levels the window alpha starts at the design
    /// value and rises in 0.01 steps until body text on the bare window, a card and the hero
    /// reaches 4.5:1 over both a white and a black desktop.
    #[cfg(test)]
    pub fn new(r: &ThemeRoles, level: GlassLevel) -> GlassTokens {
        Self::tinted(r, level, DEFAULT_TINT)
    }

    /// The tokens with the glass as tinted as the slider says (0..=1).
    pub fn tinted(r: &ThemeRoles, level: GlassLevel, tint: f64) -> GlassTokens {
        let p = prefs(r, level, tint);
        let hero = if level == GlassLevel::Solid {
            Rgba::opaque(r.secondary_container)
        } else {
            Rgba::new(r.primary_container, p.hero_alpha)
        };
        let hero_text_base = if level == GlassLevel::Solid {
            r.on_secondary_container
        } else {
            r.on_surface
        };

        let mut alpha = p.alpha;
        if level != GlassLevel::Solid {
            while alpha < 1.0 {
                let window = Rgba::new(r.surface, alpha);
                let ok = backgrounds(window, &[p.card, hero])
                    .iter()
                    .all(|bg| r.on_surface.contrast(*bg) >= TEXT_CONTRAST);
                if ok {
                    break;
                }
                alpha = ((alpha + 0.01) * 100.0).round() / 100.0;
            }
            alpha = alpha.min(1.0);
        }
        let window = Rgba::new(r.surface, alpha);
        let bgs = backgrounds(window, &[p.card, p.card_inner]);
        let text = ensure_all(r.on_surface, TEXT_CONTRAST, &bgs);
        let text_variant = ensure_all(r.on_surface_variant, TEXT_CONTRAST, &bgs);
        let hero_bgs = backgrounds(window, &[hero]);
        let hero_text = ensure_all(hero_text_base, TEXT_CONTRAST, &hero_bgs[1..]);

        let glassy = level != GlassLevel::Solid;
        let (highlight, sheen, shadow) = match (glassy, r.is_dark) {
            (false, _) => (Rgba::TRANSPARENT, Rgba::TRANSPARENT, Rgba::TRANSPARENT),
            (true, true) => (
                Rgba::new(Rgb::WHITE, 0.16),
                Rgba::new(Rgb::WHITE, 0.07),
                Rgba::new(Rgb::BLACK, 0.30),
            ),
            // Light glass: a white sheen alone vanishes on a light window, so the edge is a
            // soft outlineVariant hairline instead.
            (true, false) => (
                Rgba::new(r.outline_variant, 0.55),
                Rgba::new(Rgb::WHITE, 0.40),
                Rgba::new(Rgb::BLACK, 0.10),
            ),
        };
        let float = if glassy {
            Rgba::new(r.surface_container_high, if r.is_dark { 0.90 } else { 0.88 })
        } else {
            Rgba::opaque(r.surface_container_high)
        };
        GlassTokens {
            level,
            is_dark: r.is_dark,
            window,
            card: p.card,
            card_inner: p.card_inner,
            highlight,
            sheen,
            shadow,
            hero,
            hero_text,
            float,
            hover: Rgba::new(r.on_surface, 0.08),
            pressed: Rgba::new(r.on_surface, 0.12),
            text,
            text_variant,
            accent_fill: r.primary_container,
            accent_text: r.on_primary_container,
            accent: r.primary,
            track: r.surface_container_highest,
            outline: r.outline,
        }
    }

    /// Worst-case backgrounds behind floating surfaces (nav pill, alerts): the window over a
    /// white or black desktop, and an accent tile scrolled underneath.
    pub fn float_backgrounds(&self) -> Vec<Rgb> {
        let mut out = Vec::new();
        for desk in [Rgb::WHITE, Rgb::BLACK] {
            let w = self.window.over(desk);
            out.push(self.float.over(w));
            out.push(self.float.over(self.accent_fill));
            out.push(self.float.over(self.card.over(w)));
        }
        out
    }
}

/// The window over a white and a black desktop, then each fill on top of those.
fn backgrounds(window: Rgba, fills: &[Rgba]) -> Vec<Rgb> {
    let mut out = Vec::new();
    for desk in [Rgb::WHITE, Rgb::BLACK] {
        let w = window.over(desk);
        out.push(w);
        for f in fills {
            out.push(f.over(w));
        }
    }
    out
}

/// Adjusts `c` until it meets `ratio` against every background (a few passes; each pass only
/// moves toward the extreme the backgrounds need).
fn ensure_all(c: Rgb, ratio: f64, bgs: &[Rgb]) -> Rgb {
    let mut out = c;
    for _ in 0..4 {
        let mut changed = false;
        for bg in bgs {
            if out.contrast(*bg) < ratio {
                out = out.ensuring_contrast(ratio, *bg);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    out
}


// MARK: Lens palette

/// The Lens colours for one palette and glass level. The mockup's values are what Pixel Blue
/// dark produces; any other seed keeps the same lightness structure in its own hue (low
/// chroma neutrals, `primaryContainer` as the single accent in dark, `primary` in light).
#[derive(Debug, Clone, PartialEq)]
pub struct LensTokens {
    pub is_dark: bool,
    pub level: GlassLevel,
    /// Hue of the accent (`0..1`), used for the procedural backdrop and neutrals.
    pub hue: f64,
    /// Deepest backdrop colour (`#0B111B` for Pixel Blue dark).
    pub base: Rgb,
    /// The window scrim over the frosted backdrop (rgba(16,20,28,.56)); the ambient layer
    /// raises its alpha when the backdrop is bright (see [`solve_alpha`]).
    pub scrim: Rgba,
    /// Tint colour of glass surfaces, and the clear / tinted base alphas.
    pub glass_tint: Rgb,
    pub glass_clear: f64,
    pub glass_tinted: f64,
    /// The thin film on top of every glass surface (rgba(255,255,255,.065) in dark).
    pub film: Rgba,
    /// Ink ramp, strongest to faintest. All >= 4.5:1 over the Lens plane limit.
    pub ink_strong: Rgb,
    pub ink: Rgb,
    pub ink_body: Rgb,
    pub ink_muted: Rgb,
    pub ink_faint: Rgb,
    /// Single accent and its ink.
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_pressed: Rgb,
    /// Tonal accent (chips, active pills on glass) and its ink.
    pub accent_soft: Rgba,
    pub accent_soft_hover: Rgba,
    pub accent_soft_ink: Rgb,
    /// Callout lines.
    pub accent_line: Rgba,
    /// State layers on glass.
    pub hover: Rgba,
    pub pressed: Rgba,
    pub selected: Rgba,
    /// Light: rim highlight, top inner glow, bottom inner shade, outer shadow.
    pub rim_light: Rgba,
    pub glow: Rgba,
    pub shade: Rgba,
    pub shadow: Rgba,
    /// Switch track off / icon tile fill.
    pub track: Rgba,
    pub tile: Rgba,
    /// Surfaces of the Pixel look, as the Mac app uses them: cards, tiles and buttons on the page
    /// (`solid`, and `solid_high` for what floats), circles and buttons on a card (`inner`),
    /// anything under the pointer (`raised`), chips and tracks (`quiet`).
    pub solid: Rgb,
    pub solid_high: Rgb,
    pub inner: Rgb,
    pub raised: Rgb,
    pub quiet: Rgb,
    pub error: Rgb,
    /// How solid these surfaces are: see-through while the playing picture is behind them.
    pub solidity: Solidity,
}

/// The opacity of each of the Pixel look's surfaces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Solidity {
    pub card: f64,
    pub inner: f64,
    pub raised: f64,
    pub quiet: f64,
}

impl Solidity {
    pub const FULL: Solidity = Solidity { card: 1.0, inner: 1.0, raised: 1.0, quiet: 1.0 };
}

/// What text needs from the plane behind it: a luminance ceiling (dark UI) or floor (light UI).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaneLimit {
    Ceiling(f64),
    Floor(f64),
}

impl PlaneLimit {
    pub fn satisfied(self, lum: f64) -> bool {
        match self {
            PlaneLimit::Ceiling(c) => lum <= c + 1e-9,
            PlaneLimit::Floor(f) => lum >= f - 1e-9,
        }
    }
}

/// sRGB grey with relative luminance `lum`.
pub fn grey_of_luminance(lum: f64) -> Rgb {
    let l = lum.clamp(0.0, 1.0);
    let v = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
    Rgb::new(v, v, v)
}

/// The smallest alpha (>= `base`, 0.01 steps) at which `tint` over a backdrop of luminance
/// `backdrop_lum` (plus an optional `film` layer on top) meets `limit`. 1.0 if nothing lower does.
pub fn solve_alpha(tint: Rgb, film: Rgba, backdrop_lum: f64, base: f64, limit: PlaneLimit) -> f64 {
    let bg = grey_of_luminance(backdrop_lum);
    let mut a = base.clamp(0.0, 1.0);
    loop {
        let c = film.over(Rgba::new(tint, a).over(bg));
        if limit.satisfied(c.luminance()) || a >= 1.0 {
            return a.min(1.0);
        }
        a = ((a + 0.01) * 100.0).round() / 100.0;
    }
}

/// The backdrop luminance a surface must cope with: mean pushed 1.5 standard deviations
/// toward the side that hurts contrast.
pub fn worst_luminance(mean: f64, spread: f64, dark_ui: bool) -> f64 {
    if dark_ui {
        (mean + 1.5 * spread).clamp(0.0, 1.0)
    } else {
        (mean - 1.5 * spread).clamp(0.0, 1.0)
    }
}

fn hsb(h: f64, s: f64, b: f64) -> Rgb {
    Rgb::from_hsb(h, s, b)
}

impl LensTokens {
    pub fn new(r: &ThemeRoles, level: GlassLevel) -> LensTokens {
        Self::tinted(r, level, DEFAULT_TINT)
    }

    /// The tokens with the glass as tinted as the slider says (0..=1). The contrast solvers still
    /// make any surface denser when what is behind it asks for it, so text stays readable at 0.
    pub fn tinted(r: &ThemeRoles, level: GlassLevel, tint: f64) -> LensTokens {
        let dark = r.is_dark;
        let accent = if dark { r.primary_container } else { r.primary };
        let on_accent = if dark { r.on_primary_container } else { r.on_primary };
        let (h, s, _) = accent.hsb();
        // Neutrals keep a trace of the accent; a grey seed (s ~ 0) gives true greys.
        let chroma = (s / 0.33).clamp(0.0, 1.0);
        let n = |sat: f64, b: f64| hsb(h, sat * chroma, b);
        let white = Rgb::WHITE;
        let black = Rgb::BLACK;
        let solid_level = level == GlassLevel::Solid;
        let (base, glass_tint, scrim_a, inks, film, hover, pressed, selected) = if dark {
            (
                n(0.60, 0.107),
                n(0.43, 0.11),
                if solid_level { 1.0 } else { by_tint(tint, 0.24, 0.56, 0.94) },
                [n(0.025, 0.98), n(0.035, 0.965), n(0.095, 0.84), n(0.11, 0.77), n(0.13, 0.71)],
                Rgba::new(white, 0.065),
                Rgba::new(white, 0.06),
                Rgba::new(white, 0.11),
                Rgba::new(white, 0.10),
            )
        } else {
            (
                n(0.05, 0.955),
                n(0.03, 0.995),
                if solid_level { 1.0 } else { by_tint(tint, 0.34, 0.62, 0.95) },
                [n(0.40, 0.09), n(0.36, 0.12), n(0.24, 0.27), n(0.20, 0.34), n(0.18, 0.39)],
                Rgba::new(white, 0.18),
                Rgba::new(black, 0.05),
                Rgba::new(black, 0.09),
                Rgba::new(white, 0.55),
            )
        };
        let inks = if solid_level {
            [r.on_surface, r.on_surface, r.on_surface, r.on_surface_variant, r.on_surface_variant]
        } else {
            inks
        };
        let mut t = LensTokens {
            is_dark: dark,
            level,
            hue: h,
            base: if solid_level { r.surface } else { base },
            scrim: Rgba::new(glass_tint, scrim_a),
            glass_tint,
            glass_clear: if dark { by_tint(tint, 0.10, 0.30, 0.82) } else { by_tint(tint, 0.16, 0.38, 0.86) },
            glass_tinted: if dark { by_tint(tint, 0.34, 0.62, 0.92) } else { by_tint(tint, 0.44, 0.70, 0.94) },
            film,
            ink_strong: inks[0],
            ink: inks[1],
            ink_body: inks[2],
            ink_muted: inks[3],
            ink_faint: inks[4],
            accent,
            on_accent,
            accent_hover: accent.mix(white, if dark { 0.22 } else { 0.12 }),
            accent_pressed: accent.mix(black, if dark { 0.08 } else { 0.12 }),
            accent_soft: Rgba::new(accent, if dark { 0.15 } else { 0.12 }),
            accent_soft_hover: Rgba::new(accent, if dark { 0.24 } else { 0.18 }),
            accent_soft_ink: if dark { r.primary.mix(white, 0.1) } else { r.on_primary_container },
            accent_line: Rgba::new(accent, if dark { 0.38 } else { 0.55 }),
            hover,
            pressed,
            selected,
            rim_light: Rgba::new(white, if dark { 0.26 } else { 0.85 }),
            glow: Rgba::new(hsb(h, 0.19 * chroma, 1.0), if dark { 0.22 } else { 0.50 }),
            shade: Rgba::new(black, if dark { 0.38 } else { 0.10 }),
            shadow: Rgba::new(n(0.6, 0.02), if dark { 0.34 } else { 0.14 }),
            track: Rgba::new(if dark { white } else { black }, if dark { 0.14 } else { 0.12 }),
            tile: Rgba::new(if dark { white } else { black }, if dark { 0.07 } else { 0.05 }),
            solid: r.surface_container_high,
            solid_high: r.surface_container_high,
            inner: r.surface_container_low,
            raised: r.surface_container_highest,
            quiet: r.surface_container,
            error: r.error,
            solidity: Solidity::FULL,
        };
        // Accent ink on the accent fill, and the tonal ink on tonal-over-glass, stay AA.
        t.on_accent = t.on_accent.ensuring_contrast(TEXT_CONTRAST, t.accent);
        t.on_accent = t.on_accent.ensuring_contrast(TEXT_CONTRAST, t.accent_hover);
        // Inks hold 4.5:1 over the worst plane the ambient layer and glass solvers allow.
        let worst = grey_of_luminance(match t.plane_limit() {
            PlaneLimit::Ceiling(c) => c,
            PlaneLimit::Floor(f) => f,
        });
        let planes = [worst, t.hover.over(worst), t.selected.over(worst), t.film.over(worst)];
        if !solid_level {
            for ink in [&mut t.ink_strong, &mut t.ink, &mut t.ink_body, &mut t.ink_muted, &mut t.ink_faint] {
                *ink = ensure_all(*ink, TEXT_CONTRAST, &planes);
            }
        }
        let soft_planes = [t.accent_soft.over(worst), t.accent_soft_hover.over(worst)];
        t.accent_soft_ink = ensure_all(t.accent_soft_ink, TEXT_CONTRAST, &soft_planes);
        if solid_level {
            for ink in [&mut t.ink_strong, &mut t.ink, &mut t.ink_body, &mut t.ink_muted, &mut t.ink_faint] {
                *ink = ensure_all(*ink, TEXT_CONTRAST, &[t.solid, t.inner, t.quiet, t.raised, t.base]);
            }
            // Tonal, without light: what the Mac app's Pixel look does.
            t.accent_hover = r.primary;
            t.on_accent = t.on_accent.ensuring_contrast(TEXT_CONTRAST, t.accent_hover);
            t.accent_soft = Rgba::opaque(t.raised);
            t.accent_soft_hover = Rgba::opaque(t.raised);
            t.accent_soft_ink = r.primary.ensuring_contrast(TEXT_CONTRAST, t.raised);
            t.accent_line = Rgba::TRANSPARENT;
            t.hover = Rgba::new(r.on_surface, 0.08);
            t.pressed = Rgba::new(r.on_surface, 0.12);
            t.selected = Rgba::opaque(t.raised);
            t.track = Rgba::opaque(t.raised);
            t.tile = Rgba::opaque(t.inner);
            t.shade = Rgba::TRANSPARENT;
        }
        t
    }

    /// The same colours with the playing picture behind the window (the Mac's `overAmbient`): the Pixel look's
    /// surfaces let it through. What floats over content stays solid, and glass is see-through already.
    pub fn over_picture(mut self) -> LensTokens {
        if self.level != GlassLevel::Solid {
            return self;
        }
        self.solidity = if self.is_dark {
            Solidity { card: 0.58, inner: 0.46, raised: 0.70, quiet: 0.52 }
        } else {
            // The surfaces' own greys would vanish into the picture: white shows.
            (self.solid, self.inner, self.quiet) = (Rgb::WHITE, Rgb::WHITE, Rgb::WHITE);
            Solidity { card: 0.46, inner: 0.64, raised: 0.85, quiet: 0.50 }
        };
        let raised = Rgba::new(self.raised, self.solidity.raised);
        (self.accent_soft, self.accent_soft_hover, self.selected, self.track) = (raised, raised, raised, raised);
        self.tile = Rgba::new(self.inner, self.solidity.inner);
        let lum = if self.is_dark { super::picture::DARK_CEILING } else { super::picture::LIGHT_FLOOR };
        let page = grey_of_luminance(lum);
        let s = self.solidity;
        let card = Rgba::new(self.solid, s.card).over(page);
        let planes = [
            page,
            card,
            Rgba::new(self.inner, s.inner).over(card),
            Rgba::new(self.quiet, s.quiet).over(page),
            raised.over(page),
            raised.over(card),
            self.solid_high,
        ];
        for ink in [
            &mut self.ink_strong,
            &mut self.ink,
            &mut self.ink_body,
            &mut self.ink_muted,
            &mut self.ink_faint,
            &mut self.accent_soft_ink,
        ] {
            *ink = ensure_all(*ink, TEXT_CONTRAST, &planes);
        }
        self
    }

    /// The luminance limit for any plane text sits on: the faintest ink keeps 4.5:1 (with a
    /// small margin) at this limit. Dark UI: a ceiling; light UI: a floor.
    pub fn plane_limit(&self) -> PlaneLimit {
        // Design inks (before any solve) define the limit, so it is stable across solves.
        if self.is_dark {
            // #9EA7B6-like faint ink, L ~ 0.38 -> ceiling ~ 0.045.
            let l = hsb(self.hue, 0.0, 0.71).luminance();
            PlaneLimit::Ceiling(((l + 0.05) / (TEXT_CONTRAST + 0.15) - 0.05).max(0.0))
        } else {
            let l = hsb(self.hue, 0.0, 0.39).luminance();
            PlaneLimit::Floor(((l + 0.05) * (TEXT_CONTRAST + 0.15) - 0.05).min(1.0))
        }
    }

    /// Scrim alpha for the window plane over a backdrop whose brightest region has luminance
    /// `max_lum` (the frost plane is blurred, so its maximum is the honest worst case).
    pub fn scrim_alpha(&self, max_lum: f64) -> f64 {
        if self.level == GlassLevel::Solid {
            return 1.0;
        }
        solve_alpha(self.glass_tint, Rgba::TRANSPARENT, max_lum, self.scrim.a, self.plane_limit())
    }

    /// Tint alpha for a glass surface over a backdrop with these luminance statistics.
    pub fn glass_alpha(&self, mean: f64, spread: f64, tinted: bool) -> f64 {
        let base = if tinted { self.glass_tinted } else { self.glass_clear };
        let worst = worst_luminance(mean, spread, self.is_dark);
        solve_alpha(self.glass_tint, self.film, worst, base, self.plane_limit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::roles::MonetPreset;

    fn every_palette() -> Vec<ThemeRoles> {
        let mut v = Vec::new();
        for p in MonetPreset::ALL {
            v.push(p.roles(true));
            v.push(p.roles(false));
        }
        v
    }

    const LEVELS: [GlassLevel; 2] = [GlassLevel::Glass, GlassLevel::Solid];
    const TINTS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

    #[test]
    fn rgba_css_and_compositing() {
        assert_eq!(Rgba::opaque(Rgb::from_u32(0x111318)).css(), "#111318");
        assert_eq!(Rgba::new(Rgb::WHITE, 0.07).css(), "rgba(255, 255, 255, 0.070)");
        assert_eq!(Rgba::new(Rgb::WHITE, f64::NAN).a, 1.0);
        let half = Rgba::new(Rgb::WHITE, 0.5).over(Rgb::BLACK);
        assert!((half.r - 0.5).abs() < 1e-9);
    }

    #[test]
    fn text_meets_aa_over_every_glass_fill_on_any_desktop() {
        for r in every_palette() {
            for level in LEVELS {
                let t = GlassTokens::new(&r, level);
                for bg in backgrounds(t.window, &[t.card, t.card_inner]) {
                    assert!(t.text.contrast(bg) >= TEXT_CONTRAST, "{level:?} dark={}", r.is_dark);
                    assert!(
                        t.text_variant.contrast(bg) >= TEXT_CONTRAST - 1e-6,
                        "variant {level:?} dark={} {:.2}",
                        r.is_dark,
                        t.text_variant.contrast(bg)
                    );
                }
                for bg in &backgrounds(t.window, &[t.hero])[1..] {
                    assert!(t.hero_text.contrast(*bg) >= TEXT_CONTRAST - 1e-6, "hero {level:?}");
                }
            }
        }
    }

    #[test]
    fn floating_surfaces_keep_text_and_icons_legible() {
        for r in every_palette() {
            for level in LEVELS {
                let t = GlassTokens::new(&r, level);
                for bg in t.float_backgrounds() {
                    assert!(t.text.contrast(bg) >= TEXT_CONTRAST, "float text {level:?}");
                    assert!(t.text_variant.contrast(bg) >= UI_CONTRAST, "float icon {level:?}");
                }
                // Accent capsule (active nav item, active tile, FAB) is opaque palette ink.
                assert!(t.accent_text.contrast(t.accent_fill) >= TEXT_CONTRAST);
            }
        }
    }

    #[test]
    fn alpha_starts_at_design_value_and_only_rises() {
        let dark = MonetPreset::PixelBlue.roles(true);
        let light = MonetPreset::PixelBlue.roles(false);
        let g = GlassTokens::new(&dark, GlassLevel::Glass);
        assert!(g.window.a >= 0.62 && g.window.a <= 0.80, "dark glass alpha {}", g.window.a);
        let l = GlassTokens::new(&light, GlassLevel::Glass);
        assert!(l.window.a >= 0.70 && l.window.a <= 0.80, "light glass alpha {}", l.window.a);
        assert!(GlassTokens::tinted(&dark, GlassLevel::Glass, 1.0).window.a >= 0.94);
        assert_eq!(GlassTokens::new(&dark, GlassLevel::Solid).window.a, 1.0);
    }

    #[test]
    fn solid_is_tonal_material_without_glass_effects() {
        let r = MonetPreset::Sage.roles(true);
        let t = GlassTokens::new(&r, GlassLevel::Solid);
        assert_eq!(t.card, Rgba::opaque(r.surface_container_high));
        assert_eq!(t.shadow.a, 0.0);
        assert_eq!(t.sheen.a, 0.0);
        assert_eq!(t.highlight.a, 0.0);
    }

    #[test]
    fn icon_names_are_symbolic() {
        for n in [
            icons::HOME,
            icons::FILES,
            icons::APPS,
            icons::ALERTS,
            icons::MIRROR,
            icons::SETTINGS,
            icons::ROUTE_USB,
            icons::ROUTE_WIFI,
            icons::CHECK,
        ] {
            assert!(n.ends_with("-symbolic"), "{n}");
        }
    }

    #[test]
    fn lens_pixel_blue_dark_matches_the_mockup() {
        let r = MonetPreset::PixelBlue.roles(true);
        let t = LensTokens::new(&r, GlassLevel::Glass);
        assert_eq!(t.accent.hex(), "#a8c7fa");
        assert_eq!(t.on_accent.hex(), "#062e6f");
        // Near-black blue-grey base, ~#0B111B.
        assert!(t.base.luminance() < 0.008, "{}", t.base.hex());
        let (h, _, _) = t.base.hsb();
        assert!((h * 360.0 - 216.0).abs() < 8.0, "hue {}", h * 360.0);
    }

    #[test]
    fn inks_hold_aa_on_every_preset_look_and_tint() {
        for r in every_palette() {
            for tint in TINTS {
                let t = LensTokens::tinted(&r, GlassLevel::Glass, tint);
                let worst = grey_of_luminance(match t.plane_limit() {
                    PlaneLimit::Ceiling(c) => c,
                    PlaneLimit::Floor(f) => f,
                });
                for ink in [t.ink_strong, t.ink, t.ink_body, t.ink_muted, t.ink_faint] {
                    assert!(ink.contrast(worst) >= TEXT_CONTRAST - 1e-6, "{tint} dark={} {}", r.is_dark, ink.hex());
                    assert!(ink.contrast(t.hover.over(worst)) >= TEXT_CONTRAST - 1e-6);
                }
                assert!(t.on_accent.contrast(t.accent) >= TEXT_CONTRAST - 1e-6);
                assert!(t.accent_soft_ink.contrast(t.accent_soft.over(worst)) >= TEXT_CONTRAST - 1e-6);
                // Whatever is behind it, the glass itself stays within what the inks need.
                for lum in [0.0, 0.05, 0.2, 0.5, 0.9, 1.0] {
                    for tinted in [false, true] {
                        let a = t.glass_alpha(lum, 0.0, tinted);
                        let c = t.film.over(Rgba::new(t.glass_tint, a).over(grey_of_luminance(lum)));
                        assert!(t.plane_limit().satisfied(c.luminance()), "tint {tint} lum {lum} a {a}");
                    }
                }
            }
            let t = LensTokens::new(&r, GlassLevel::Solid);
            for bg in [t.base, t.solid, t.inner, t.quiet, t.raised] {
                for ink in [t.ink_strong, t.ink, t.ink_body, t.ink_muted, t.ink_faint] {
                    assert!(ink.contrast(bg) >= TEXT_CONTRAST - 1e-6, "dark={} {}", r.is_dark, ink.hex());
                }
            }
            assert!(t.on_accent.contrast(t.accent) >= TEXT_CONTRAST - 1e-6);
            assert!(t.on_accent.contrast(t.accent_hover) >= TEXT_CONTRAST - 1e-6);
        }
    }

    #[test]
    fn text_stays_readable_on_cards_that_let_the_picture_through() {
        for r in every_palette() {
            let t = LensTokens::new(&r, GlassLevel::Solid).over_picture();
            assert!(t.solidity.card < 0.6 && t.solidity != Solidity::FULL);
            assert_eq!(t.solid_high, r.surface_container_high, "what floats stays solid");
            let lum = if r.is_dark { crate::design::picture::DARK_CEILING } else { crate::design::picture::LIGHT_FLOOR };
            let page = grey_of_luminance(lum);
            let card = Rgba::new(t.solid, t.solidity.card).over(page);
            for bg in [page, card, Rgba::new(t.inner, t.solidity.inner).over(card), Rgba::new(t.raised, t.solidity.raised).over(card)] {
                for ink in [t.ink_strong, t.ink, t.ink_body, t.ink_muted, t.ink_faint, t.accent_soft_ink] {
                    assert!(ink.contrast(bg) >= TEXT_CONTRAST - 1e-6, "dark={} {} on {}", r.is_dark, ink.hex(), bg.hex());
                }
            }
            let glass = LensTokens::new(&r, GlassLevel::Glass);
            assert_eq!(glass.clone().over_picture(), glass);
        }
    }

    /// `PixelComponents.swift`: cards High, circles on them Low, hover Highest, chips Container.
    #[test]
    fn the_pixel_look_uses_the_macs_surfaces() {
        for r in every_palette() {
            let t = LensTokens::new(&r, GlassLevel::Solid);
            assert_eq!(t.base, r.surface);
            assert_eq!((t.solid, t.inner), (r.surface_container_high, r.surface_container_low));
            assert_eq!((t.raised, t.quiet), (r.surface_container_highest, r.surface_container));
            assert_eq!(t.accent, if r.is_dark { r.primary_container } else { r.primary });
            assert_eq!(t.accent_line.a, 0.0);
        }
    }

    #[test]
    fn more_tint_covers_more() {
        let r = MonetPreset::PixelBlue.roles(true);
        let steps: Vec<LensTokens> = TINTS.iter().map(|t| LensTokens::tinted(&r, GlassLevel::Glass, *t)).collect();
        for w in steps.windows(2) {
            assert!(w[0].scrim.a < w[1].scrim.a);
            assert!(w[0].glass_clear < w[1].glass_clear && w[0].glass_tinted < w[1].glass_tinted);
        }
        // The Pixel look does not know the slider.
        let solid = |t| LensTokens::tinted(&r, GlassLevel::Solid, t);
        assert_eq!(solid(0.0).scrim, solid(1.0).scrim);
        assert_eq!(solid(0.0).solid, solid(1.0).solid);
    }

    #[test]
    fn adaptive_glass_alpha_rises_over_bright_backdrops() {
        let t = LensTokens::new(&MonetPreset::PixelBlue.roles(true), GlassLevel::Glass);
        let dark_bg = t.glass_alpha(0.01, 0.005, false);
        let bright_bg = t.glass_alpha(0.7, 0.1, false);
        assert!((dark_bg - t.glass_clear).abs() < 1e-9, "clear glass stays clear: {dark_bg}");
        assert!(bright_bg > dark_bg + 0.2, "{bright_bg}");
        // Whatever the backdrop, the result meets the plane limit.
        for lum in [0.0, 0.05, 0.2, 0.5, 0.9, 1.0] {
            let a = t.glass_alpha(lum, 0.0, false);
            let c = t.film.over(Rgba::new(t.glass_tint, a).over(grey_of_luminance(lum)));
            assert!(t.plane_limit().satisfied(c.luminance()), "lum {lum} a {a}");
        }
        let l = LensTokens::new(&MonetPreset::PixelBlue.roles(false), GlassLevel::Glass);
        assert!(l.glass_alpha(0.0, 0.0, false) > l.glass_alpha(0.8, 0.0, false));
        assert!(t.scrim_alpha(0.9) > t.scrim_alpha(0.01));
        assert_eq!(LensTokens::new(&MonetPreset::PixelBlue.roles(true), GlassLevel::Solid).scrim_alpha(0.0), 1.0);
    }

    #[test]
    fn concentric_and_worst_case() {
        assert_eq!(concentric(28.0, 16.0, 4.0), 12.0);
        assert_eq!(concentric(10.0, 16.0, 4.0), 4.0);
        assert!((worst_luminance(0.2, 0.1, true) - 0.35).abs() < 1e-9);
        assert!((worst_luminance(0.2, 0.1, false) - 0.05).abs() < 1e-9);
        assert_eq!(worst_luminance(0.9, 0.2, true), 1.0);
    }
}
