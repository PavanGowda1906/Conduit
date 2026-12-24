//! Motion primitives: the PixelMotion spring tokens from `macos/DESIGN.md` section 6 as
//! `adw::SpringParams`, plus helpers for springs, timed tweens, staggered page entry and stack
//! transitions.
//!
//! Everything respects `gtk-enable-animations`: libadwaita animations jump straight to their end
//! value when it is off, and the helpers here skip the work entirely ([`enabled`]).

use adw::prelude::*;
use std::time::Duration;

/// A damped spring `mass 1, stiffness k, damping 2 * zeta * sqrt(k)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub stiffness: f64,
    pub damping_ratio: f64,
}

impl Spring {
    pub const fn new(stiffness: f64, damping_ratio: f64) -> Spring {
        Spring { stiffness, damping_ratio }
    }

    /// Absolute damping `c = 2 * zeta * sqrt(k)` (mass 1).
    pub fn damping(&self) -> f64 {
        2.0 * self.damping_ratio * self.stiffness.sqrt()
    }

    /// The Reduce Motion variant: critically damped, no overshoot.
    pub fn reduced(&self) -> Spring {
        Spring { damping_ratio: self.damping_ratio.max(1.0), ..*self }
    }

    pub fn params(&self) -> adw::SpringParams {
        adw::SpringParams::new(self.damping_ratio, 1.0, self.stiffness)
    }

    /// A spring from a perceptual `response` (seconds per undamped period) and damping ratio,
    /// the way fluid-interface springs are usually specified: `k = (2π / response)²`.
    pub fn from_response(response: f64, damping_ratio: f64) -> Spring {
        let w = std::f64::consts::TAU / response.max(0.01);
        Spring { stiffness: w * w, damping_ratio }
    }

    /// One semi-implicit Euler step of `x` toward `target` (mass 1). Returns the new
    /// `(x, velocity)`. `dt` is clamped to 1/30 s so a stalled frame never explodes.
    pub fn step(&self, x: f64, v: f64, target: f64, dt: f64) -> (f64, f64) {
        let dt = dt.clamp(0.0, 1.0 / 30.0);
        let a = -self.stiffness * (x - target) - self.damping() * v;
        let v = v + a * dt;
        (x + v * dt, v)
    }
}

/// Liquid glass shape morphs and merges: response 0.35 s, damping 0.8.
pub const LIQUID: Spring = Spring::new(322.27, 0.8);
/// Press squish (in fast, out with a little overshoot): response 0.22 s, damping 0.62.
pub const PRESS: Spring = Spring::new(815.7, 0.62);
/// Specular light following the pointer: response 0.5 s, critically damped.
pub const LIGHT: Spring = Spring::new(157.9, 1.0);
/// Nav and segment indicator glide (slight liquid stretch): response 0.42 s, damping 0.74.
pub const GLIDE: Spring = Spring::new(223.8, 0.74);

/// Tile morph, switch thumb, chips, pill expansion, play/pause morph.
pub const FAST_SPATIAL: Spring = Spring::new(800.0, 0.6);
/// Nav pill glide, alert insertion and recoil, FAB appear, rolling digits.
pub const DEFAULT_SPATIAL: Spring = Spring::new(380.0, 0.8);
/// Tab (page) content transitions.
pub const SLOW_SPATIAL: Spring = Spring::new(200.0, 0.8);
/// Hover overlays, outlined <-> filled icons.
pub const FAST_EFFECTS: Spring = Spring::new(3800.0, 1.0);
/// Active fills, palette transitions.
pub const DEFAULT_EFFECTS: Spring = Spring::new(1600.0, 1.0);
/// Artwork scrim cross-fades.
pub const SLOW_EFFECTS: Spring = Spring::new(800.0, 1.0);

/// Page entry: per-child delay, travel and duration. Entry is opacity-only: animating a margin
/// relayouts the whole page every frame, which is what made page switches stutter.
pub const STAGGER_STEP_MS: u64 = 18;
/// Children after this index share the last delay so long pages do not trickle in.
pub const STAGGER_MAX_STEPS: usize = 4;
/// Kept for callers; entry no longer moves widgets (see [`enter`]).
pub const ENTRY_TRAVEL_PX: f64 = 0.0;
pub const ENTRY_DURATION_MS: u32 = 200;
/// Marks a widget whose entry animation is running.
const ENTERING: &str = "cg-entering";
/// Stack cross-fade for section switches.
pub const PAGE_FADE_MS: u32 = 180;
/// Hover / press feedback (CSS).
pub const HOVER_MS: u32 = 120;
/// Toggles, selection and colour changes (CSS).
pub const STATE_MS: u32 = 200;

/// Whether animations are on for `widget` (`gtk-enable-animations`).
pub fn enabled(widget: &impl IsA<gtk::Widget>) -> bool {
    adw::is_animations_enabled(widget)
}

/// Whether animations are on for the default display (no widget at hand).
pub fn enabled_globally() -> bool {
    gtk::Settings::default()
        .map(|s| s.is_gtk_enable_animations())
        .unwrap_or(true)
}

/// Plays a spring from `from` to `to`, calling `f` with each value (values overshoot `to` for
/// underdamped springs). Returns the animation so callers can keep, skip or retarget it.
pub fn spring(
    widget: &impl IsA<gtk::Widget>,
    from: f64,
    to: f64,
    spring: Spring,
    f: impl Fn(f64) + 'static,
) -> adw::SpringAnimation {
    let target = adw::CallbackAnimationTarget::new(f);
    let a = adw::SpringAnimation::new(widget, from, to, spring.params(), target);
    a.set_clamp(false);
    a.play();
    a
}

/// Plays a timed tween with Material's emphasized-decelerate feel (`EaseOutCubic`).
pub fn timed(
    widget: &impl IsA<gtk::Widget>,
    from: f64,
    to: f64,
    duration_ms: u32,
    f: impl Fn(f64) + 'static,
) -> adw::TimedAnimation {
    let target = adw::CallbackAnimationTarget::new(f);
    let a = adw::TimedAnimation::new(widget, from, to, duration_ms, target);
    a.set_easing(adw::Easing::EaseOutCubic);
    a.play();
    a
}

/// Stagger delay for child `i`.
pub fn stagger_delay(i: usize) -> Duration {
    Duration::from_millis(STAGGER_STEP_MS * i.min(STAGGER_MAX_STEPS) as u64)
}

/// Fades `w` in after `delay` (opacity only: no margin or size change, so nothing relayouts
/// while it plays). Safe to call again while it runs.
pub fn enter(w: &gtk::Widget, delay: Duration) {
    if !enabled(w) {
        w.set_opacity(1.0);
        return;
    }
    if w.has_css_class(ENTERING) {
        return;
    }
    w.add_css_class(ENTERING);
    w.set_opacity(0.0);
    let weak = w.downgrade();
    gtk::glib::timeout_add_local_once(delay, move || {
        let Some(w) = weak.upgrade() else { return };
        let ww = w.downgrade();
        let a = timed(&w, 0.0, 1.0, ENTRY_DURATION_MS, move |v| {
            if let Some(w) = ww.upgrade() {
                w.set_opacity(v.clamp(0.0, 1.0));
            }
        });
        let ww = w.downgrade();
        a.connect_done(move |_| {
            if let Some(w) = ww.upgrade() {
                w.set_opacity(1.0);
                w.remove_css_class(ENTERING);
            }
        });
    });
}

/// Staggered fade-in for the direct children of `container` (a page's content box).
/// Call it when a page is shown; no-op without animations.
pub fn stagger_in(container: &impl IsA<gtk::Widget>) {
    let mut child = container.as_ref().first_child();
    let mut i = 0;
    while let Some(c) = child {
        if c.is_visible() {
            enter(&c, stagger_delay(i));
            i += 1;
        }
        child = c.next_sibling();
    }
}

/// Section switches: a short cross-fade (GTK drops it when animations are off).
pub fn configure_stack(stack: &gtk::Stack) {
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(PAGE_FADE_MS);
}

/// Linear interpolation (also used for overshooting spring values).
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round1(x: f64) -> f64 {
        (x * 10.0).round() / 10.0
    }

    #[test]
    fn damping_matches_design_md() {
        assert_eq!(round1(FAST_SPATIAL.damping()), 33.9);
        assert_eq!(round1(DEFAULT_SPATIAL.damping()), 31.2);
        assert_eq!(round1(SLOW_SPATIAL.damping()), 22.6);
        assert_eq!(round1(FAST_EFFECTS.damping()), 123.3);
        assert_eq!(round1(DEFAULT_EFFECTS.damping()), 80.0);
        assert_eq!(round1(SLOW_EFFECTS.damping()), 56.6);
    }

    #[test]
    fn reduced_is_critically_damped() {
        assert_eq!(FAST_SPATIAL.reduced().damping_ratio, 1.0);
        assert_eq!(FAST_EFFECTS.reduced(), FAST_EFFECTS);
    }

    #[test]
    fn response_springs() {
        let s = Spring::from_response(0.35, 0.8);
        assert!((s.stiffness - LIQUID.stiffness).abs() < 0.1, "{}", s.stiffness);
        assert!((Spring::from_response(0.22, 0.62).stiffness - PRESS.stiffness).abs() < 0.1);
        assert!((Spring::from_response(0.5, 1.0).stiffness - LIGHT.stiffness).abs() < 0.1);
        assert!((Spring::from_response(0.42, 0.74).stiffness - GLIDE.stiffness).abs() < 0.1);
        // Stepping converges on the target.
        let (mut x, mut v) = (0.0, 0.0);
        for _ in 0..240 {
            (x, v) = LIQUID.step(x, v, 1.0, 1.0 / 120.0);
        }
        assert!((x - 1.0).abs() < 1e-3 && v.abs() < 1e-2, "{x} {v}");
        // A huge dt is clamped, not integrated blindly.
        let (x, _) = LIGHT.step(0.0, 0.0, 1.0, 10.0);
        assert!(x.is_finite() && x < 1.5);
    }

    #[test]
    fn stagger_is_capped() {
        assert_eq!(stagger_delay(0), Duration::ZERO);
        assert_eq!(stagger_delay(2), Duration::from_millis(36));
        assert_eq!(stagger_delay(50), stagger_delay(STAGGER_MAX_STEPS));
        assert_eq!(lerp(10.0, 20.0, 1.2), 22.0);
    }
}
