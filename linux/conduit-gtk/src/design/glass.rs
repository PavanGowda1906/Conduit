//! Compositor detection and glass-mode resolution. Pure and unit-tested: the environment is
//! passed in as a lookup function, so tests never touch the real process environment.
//!
//! GTK has no `backdrop-filter`, so the app never fakes blur. The only translucent layer is the
//! window background; whether the desktop behind it is blurred is the compositor's job:
//!
//! * **Hyprland** blurs every translucent client by default (`decoration:blur:enabled`), so
//!   `auto` picks full glass there.
//! * **KDE Plasma (KWin)** and **Wayfire** can blur, but only for windows that ask through
//!   KDE's blur protocol (GTK does not) or with an opt-in plugin/effect. Without blur a
//!   translucent window shows a sharp, noisy desktop, so `auto` stays at "reduced" there and the
//!   user can pick `on` after enabling blur (KWin "Force Blur" effect, Wayfire `blur` plugin).
//! * **GNOME (Mutter)**, sway, X11 without a known compositor and anything unknown: no blur, so
//!   `auto` resolves to "reduced".
//!
//! High contrast and a non-compositing X11 display always resolve to fully opaque.

/// The user's choice, stored as `glass_mode` in `Settings::extra`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlassMode {
    /// Glass where the compositor is known to blur, reduced transparency elsewhere.
    #[default]
    Auto,
    /// Glass everywhere (the user has blur configured, or accepts an unblurred desktop).
    On,
    /// "Reduce transparency": an almost opaque window, glass fills kept.
    Reduced,
    /// Fully opaque, tonal Material surfaces (no sheen, no translucency).
    Off,
}

impl GlassMode {
    pub const ALL: [GlassMode; 4] = [
        GlassMode::Auto,
        GlassMode::On,
        GlassMode::Reduced,
        GlassMode::Off,
    ];

    pub fn id(self) -> &'static str {
        match self {
            GlassMode::Auto => "auto",
            GlassMode::On => "on",
            GlassMode::Reduced => "reduced",
            GlassMode::Off => "off",
        }
    }

    /// Unknown or missing values mean `Auto`.
    pub fn from_id(id: &str) -> GlassMode {
        GlassMode::ALL
            .into_iter()
            .find(|m| m.id() == id.trim())
            .unwrap_or_default()
    }

    pub fn display_name(self) -> &'static str {
        match self {
            GlassMode::Auto => "Automatic",
            GlassMode::On => "Liquid glass",
            GlassMode::Reduced => "Reduce transparency",
            GlassMode::Off => "Solid",
        }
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

    /// Whether the compositor can blur GTK windows once the user enables it.
    pub fn can_blur(self) -> bool {
        matches!(
            self,
            Compositor::Hyprland | Compositor::Kwin | Compositor::Wayfire
        )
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
    /// Window surface at ~0.62-0.72 alpha (the contrast solver may raise it), glass fills.
    Glass,
    /// Window surface at ~0.96 alpha, glass fills.
    Reduced,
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

/// Resolves the user's mode against the environment.
pub fn resolve(mode: GlassMode, env: Environment) -> GlassLevel {
    if env.high_contrast {
        return GlassLevel::Solid;
    }
    match mode {
        GlassMode::Off => GlassLevel::Solid,
        _ if !env.composited => GlassLevel::Solid,
        GlassMode::Reduced => GlassLevel::Reduced,
        GlassMode::On => GlassLevel::Glass,
        GlassMode::Auto if env.compositor.blurs_by_default() => GlassLevel::Glass,
        GlassMode::Auto => GlassLevel::Reduced,
    }
}

/// One honest sentence for Settings about what `auto` does here.
pub fn explain(env: Environment, level: GlassLevel) -> String {
    if env.high_contrast {
        return "High contrast is on, so windows stay opaque.".to_owned();
    }
    if !env.composited {
        return "No compositor is running, so windows stay opaque.".to_owned();
    }
    let name = env.compositor.display_name();
    match (level, env.compositor) {
        (GlassLevel::Glass, c) if c.blurs_by_default() => {
            format!("{name} blurs the desktop behind the window.")
        }
        (GlassLevel::Glass, c) if c.can_blur() => {
            format!("Glass is on. {name} blurs it only when its blur effect is enabled for this window.")
        }
        (GlassLevel::Glass, _) => {
            format!("Glass is on, but {name} does not blur windows, so the desktop shows through sharply.")
        }
        (GlassLevel::Reduced, c) if c.can_blur() => {
            format!("Transparency is reduced. Enable blur in {name}, then choose Liquid glass.")
        }
        (GlassLevel::Reduced, _) => {
            format!("Transparency is reduced because {name} does not blur windows.")
        }
        (GlassLevel::Solid, _) => "Windows are opaque.".to_owned(),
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
    fn mode_ids_round_trip_and_default_to_auto() {
        for m in GlassMode::ALL {
            assert_eq!(GlassMode::from_id(m.id()), m);
        }
        assert_eq!(GlassMode::from_id(""), GlassMode::Auto);
        assert_eq!(GlassMode::from_id("blurry"), GlassMode::Auto);
        assert_eq!(GlassMode::from_id(" off "), GlassMode::Off);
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
    fn auto_is_glass_only_where_blur_is_default() {
        assert_eq!(resolve(GlassMode::Auto, env(Compositor::Hyprland)), GlassLevel::Glass);
        for c in [
            Compositor::Kwin,
            Compositor::Wayfire,
            Compositor::Mutter,
            Compositor::Sway,
            Compositor::Other,
        ] {
            assert_eq!(resolve(GlassMode::Auto, env(c)), GlassLevel::Reduced, "{c:?}");
        }
    }

    #[test]
    fn explicit_modes_win_except_for_accessibility_and_no_compositor() {
        assert_eq!(resolve(GlassMode::On, env(Compositor::Mutter)), GlassLevel::Glass);
        assert_eq!(resolve(GlassMode::Reduced, env(Compositor::Hyprland)), GlassLevel::Reduced);
        assert_eq!(resolve(GlassMode::Off, env(Compositor::Hyprland)), GlassLevel::Solid);
        let hc = Environment {
            high_contrast: true,
            ..env(Compositor::Hyprland)
        };
        assert_eq!(resolve(GlassMode::On, hc), GlassLevel::Solid);
        let flat = Environment {
            composited: false,
            ..env(Compositor::Hyprland)
        };
        assert_eq!(resolve(GlassMode::On, flat), GlassLevel::Solid);
        assert_eq!(resolve(GlassMode::Reduced, flat), GlassLevel::Solid);
    }

    #[test]
    fn explanations_are_honest() {
        let e = env(Compositor::Mutter);
        assert!(explain(e, resolve(GlassMode::Auto, e)).contains("does not blur"));
        let k = env(Compositor::Kwin);
        assert!(explain(k, resolve(GlassMode::Auto, k)).contains("Enable blur"));
        let h = env(Compositor::Hyprland);
        assert!(explain(h, GlassLevel::Glass).contains("blurs the desktop"));
    }
}
