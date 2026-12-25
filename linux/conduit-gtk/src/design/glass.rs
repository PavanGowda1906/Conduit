//! Compositor detection and glass-mode resolution. Pure and unit-tested: the environment is
//! passed in as a lookup function, so tests never touch the real process environment.
//!
//! GTK has no `backdrop-filter`, so the app never fakes blur. The only translucent layer is the
//! window background; whether the desktop behind it is blurred is the compositor's job:
//!
//! * **Hyprland** blurs every translucent client by default (`decoration:blur:enabled`): the
//!   desktop itself shows through there.
//! * Everywhere else a GTK window gets no blur without extra setup, and a translucent window would
//!   show a sharp, noisy desktop. There the window paints a blurred copy of the wallpaper itself.
//!
//! High contrast and a non-compositing X11 display always resolve to fully opaque.

/// The look, chosen in Settings and stored as `glass_mode` in `Settings::extra`. It changes the
/// surfaces only: layout, text and order are the same in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlassMode {
    /// Solid, tonal surfaces: the Mac app's look.
    #[default]
    Off,
    /// Translucent surfaces over the wallpaper, as strong as the tint slider says.
    On,
}

impl GlassMode {
    pub const ALL: [GlassMode; 2] = [GlassMode::Off, GlassMode::On];

    pub fn id(self) -> &'static str {
        match self {
            GlassMode::Off => "off",
            GlassMode::On => "on",
        }
    }

    /// Earlier versions also stored `auto` and `reduced`; both were kinds of glass. Unknown or
    /// missing values mean Pixel.
    pub fn from_id(id: &str) -> GlassMode {
        match id.trim() {
            "on" | "auto" | "reduced" => GlassMode::On,
            _ => GlassMode::Off,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            GlassMode::Off => "Pixel",
            GlassMode::On => "Liquid Glass",
        }
    }
}

/// How tinted the glass is: 0 is the clearest, 1 almost solid.
pub const DEFAULT_TINT: f64 = 0.5;

/// The tint from the saved slider value (0..=100). Without one, an earlier "reduced" choice is the
/// strongest tint and everything else the middle.
pub fn tint_from(saved: Option<f64>, mode_id: Option<&str>) -> f64 {
    match saved {
        Some(v) if v.is_finite() => (v / 100.0).clamp(0.0, 1.0),
        _ if mode_id.map(str::trim) == Some("reduced") => 1.0,
        _ => DEFAULT_TINT,
    }
}

/// `clear` at 0, `middle` at [`DEFAULT_TINT`], `tinted` at 1, straight lines between.
pub fn by_tint(tint: f64, clear: f64, middle: f64, tinted: f64) -> f64 {
    let t = if tint.is_finite() { tint.clamp(0.0, 1.0) } else { DEFAULT_TINT };
    if t <= DEFAULT_TINT {
        clear + (middle - clear) * t / DEFAULT_TINT
    } else {
        middle + (tinted - middle) * (t - DEFAULT_TINT) / (1.0 - DEFAULT_TINT)
    }
}

/// The desktop compositor, as far as the environment tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compositor {
    Hyprland,
    Kwin,
    Wayfire,
    Mutter,
    Sway,
    Other,
}

impl Compositor {
    pub fn display_name(self) -> &'static str {
        match self {
            Compositor::Hyprland => "Hyprland",
            Compositor::Kwin => "KDE Plasma",
            Compositor::Wayfire => "Wayfire",
            Compositor::Mutter => "GNOME",
            Compositor::Sway => "sway",
            Compositor::Other => "this desktop",
        }
    }

    /// Whether translucent GTK windows get their backdrop blurred without extra setup.
    pub fn blurs_by_default(self) -> bool {
        matches!(self, Compositor::Hyprland)
    }
}

/// Detects the compositor from environment variables. `env` returns a variable's value.
pub fn detect(env: impl Fn(&str) -> Option<String>) -> Compositor {
    let set = |k: &str| env(k).is_some_and(|v| !v.trim().is_empty());
    if set("HYPRLAND_INSTANCE_SIGNATURE") {
        return Compositor::Hyprland;
    }
    if set("SWAYSOCK") {
        return Compositor::Sway;
    }
    if set("WAYFIRE_SOCKET") {
        return Compositor::Wayfire;
    }
    let desktops = [
        env("XDG_CURRENT_DESKTOP"),
        env("XDG_SESSION_DESKTOP"),
        env("DESKTOP_SESSION"),
    ];
    for value in desktops.into_iter().flatten() {
        for part in value.split(':') {
            match part.trim().to_ascii_lowercase().as_str() {
                "hyprland" => return Compositor::Hyprland,
                "kde" | "plasma" | "plasmawayland" | "plasmax11" => return Compositor::Kwin,
                "wayfire" => return Compositor::Wayfire,
                "gnome" | "gnome-classic" | "ubuntu" | "pop" | "unity" => {
                    return Compositor::Mutter
                }
                "sway" => return Compositor::Sway,
                _ => {}
            }
        }
    }
    if env("KDE_FULL_SESSION").is_some_and(|v| v.trim() == "true") {
        return Compositor::Kwin;
    }
    Compositor::Other
}

/// Detects the compositor from the real process environment.
pub fn detect_from_process() -> Compositor {
    detect(|k| std::env::var(k).ok())
}

/// How translucent the window actually is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassLevel {
    /// Translucent window and glass fills (the contrast solver may make them denser).
    Glass,
    /// Opaque window, tonal Material surfaces.
    Solid,
}

/// Facts about the display that force a level, independent of the user's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Environment {
    pub compositor: Compositor,
    /// `gdk::Display::is_composited()`; false on X11 without a compositing manager.
    pub composited: bool,
    /// libadwaita high-contrast preference.
    pub high_contrast: bool,
}

/// Resolves the user's look against the environment.
pub fn resolve(mode: GlassMode, env: Environment) -> GlassLevel {
    if mode == GlassMode::Off || env.high_contrast || !env.composited {
        GlassLevel::Solid
    } else {
        GlassLevel::Glass
    }
}

/// One honest sentence for Settings about what the look does here.
pub fn explain(env: Environment, mode: GlassMode) -> &'static str {
    match mode {
        GlassMode::Off => "Solid surfaces in your theme's colours.",
        GlassMode::On if env.high_contrast => "High contrast is on, so everything stays solid.",
        GlassMode::On if !env.composited => "This desktop can't show translucent windows, so everything stays solid.",
        GlassMode::On if env.compositor.blurs_by_default() => "Your desktop shows through, blurred.",
        GlassMode::On => "Your wallpaper shows through, blurred.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn a_new_install_is_pixel_and_earlier_glass_stays_glass() {
        for m in GlassMode::ALL {
            assert_eq!(GlassMode::from_id(m.id()), m);
        }
        assert_eq!(GlassMode::default(), GlassMode::Off);
        for (saved, mode) in [("", GlassMode::Off), ("blurry", GlassMode::Off), (" off ", GlassMode::Off),
                              ("auto", GlassMode::On), ("reduced", GlassMode::On)] {
            assert_eq!(GlassMode::from_id(saved), mode, "{saved:?}");
        }
    }

    #[test]
    fn the_tint_slider_is_clamped_and_keeps_an_earlier_choice() {
        assert_eq!(tint_from(None, None), DEFAULT_TINT);
        assert_eq!(tint_from(None, Some("auto")), DEFAULT_TINT);
        assert_eq!(tint_from(None, Some("reduced")), 1.0);
        assert_eq!(tint_from(Some(20.0), Some("reduced")), 0.2);
        assert_eq!(tint_from(Some(-5.0), None), 0.0);
        assert_eq!(tint_from(Some(900.0), None), 1.0);
        assert_eq!(tint_from(Some(f64::NAN), None), DEFAULT_TINT);
    }

    #[test]
    fn tint_runs_from_clear_over_the_middle_to_tinted() {
        for (tint, want) in [(0.0, 0.1), (0.5, 0.3), (1.0, 0.9), (7.0, 0.9)] {
            let got = by_tint(tint, 0.1, 0.3, 0.9);
            assert!((got - want).abs() < 1e-9, "{tint}: {got}");
        }
        let mut last = 0.0;
        for i in 0..=20 {
            let v = by_tint(f64::from(i) / 20.0, 0.1, 0.3, 0.9);
            assert!(v > last);
            last = v;
        }
    }

    #[test]
    fn detects_compositors() {
        assert_eq!(
            detect(env_of(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc_123")])),
            Compositor::Hyprland
        );
        assert_eq!(
            detect(env_of(&[("XDG_CURRENT_DESKTOP", "Hyprland")])),
            Compositor::Hyprland
        );
        assert_eq!(detect(env_of(&[("XDG_CURRENT_DESKTOP", "KDE")])), Compositor::Kwin);
        assert_eq!(detect(env_of(&[("KDE_FULL_SESSION", "true")])), Compositor::Kwin);
        assert_eq!(
            detect(env_of(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")])),
            Compositor::Mutter
        );
        assert_eq!(detect(env_of(&[("SWAYSOCK", "/run/sway.sock")])), Compositor::Sway);
        assert_eq!(
            detect(env_of(&[("XDG_CURRENT_DESKTOP", "wayfire")])),
            Compositor::Wayfire
        );
        assert_eq!(detect(env_of(&[("XDG_CURRENT_DESKTOP", "niri")])), Compositor::Other);
        assert_eq!(detect(env_of(&[])), Compositor::Other);
        // An empty signature is not Hyprland.
        assert_eq!(
            detect(env_of(&[("HYPRLAND_INSTANCE_SIGNATURE", " ")])),
            Compositor::Other
        );
    }

    fn env(c: Compositor) -> Environment {
        Environment {
            compositor: c,
            composited: true,
            high_contrast: false,
        }
    }

    #[test]
    fn glass_shows_unless_the_desktop_or_accessibility_forbids_it() {
        for c in [Compositor::Hyprland, Compositor::Kwin, Compositor::Mutter, Compositor::Other] {
            assert_eq!(resolve(GlassMode::On, env(c)), GlassLevel::Glass, "{c:?}");
            assert_eq!(resolve(GlassMode::Off, env(c)), GlassLevel::Solid, "{c:?}");
        }
        let hc = Environment { high_contrast: true, ..env(Compositor::Hyprland) };
        let flat = Environment { composited: false, ..env(Compositor::Hyprland) };
        for e in [hc, flat] {
            assert_eq!(resolve(GlassMode::On, e), GlassLevel::Solid);
            assert!(explain(e, GlassMode::On).contains("stays solid"));
        }
    }

    #[test]
    fn explanations_are_honest() {
        assert!(explain(env(Compositor::Hyprland), GlassMode::On).contains("desktop shows through"));
        assert!(explain(env(Compositor::Kwin), GlassMode::On).contains("wallpaper shows through"));
        assert!(explain(env(Compositor::Kwin), GlassMode::Off).contains("Solid"));
    }
}
