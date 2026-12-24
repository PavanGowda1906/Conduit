//! Where everything on the stage goes, as a pure function of the space ([`arrange`]), and the
//! full-screen auto-hide ([`AutoHide`]).
//!
//! The picture is the pane: it gets all of it but a narrow margin and the control bar. Room that is
//! left over (a window too narrow for the pages, a wide pane above them) goes to the details.

use super::input_map::{fit_picture, Rect};
use super::rail::THICKNESS;

/// Space around the picture and the bar in the pane, and between the two.
pub const PAD: f64 = 8.0;
/// Space between the details and what stands next to them.
pub const GAP: f64 = 20.0;
/// Space around a floating rail in full screen.
pub const MARGIN: f64 = 16.0;
/// Width the details column likes to have.
pub const INFO_W: f64 = 264.0;

const BAR: f64 = THICKNESS as f64;

fn sane(aspect: f64) -> f64 {
    if aspect.is_finite() && aspect > 0.05 { aspect } else { 0.45 }
}

/// Width of a pane `h` high that holds nothing but the bar and a picture of `aspect`.
pub fn pane_width(h: f64, aspect: f64) -> f64 {
    ((h - 2.0 * PAD).max(1.0) * sane(aspect)).round() + 3.0 * PAD + BAR
}

/// The same for a pane `w` wide.
pub fn pane_height(w: f64, aspect: f64) -> f64 {
    ((w - 3.0 * PAD - BAR).max(1.0) / sane(aspect)).round() + 2.0 * PAD
}

/// Size of the picture in a pane of this size.
pub fn picture_in(w: f64, h: f64, aspect: f64) -> (f64, f64) {
    let a = sane(aspect);
    let (w, h) = ((w - 3.0 * PAD - BAR).max(0.0), (h - 2.0 * PAD).max(0.0));
    if w / a <= h { (w, w / a) } else { (h * a, h) }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Needs {
    /// The widget's size.
    pub w: f64,
    pub h: f64,
    /// Upright aspect of the picture.
    pub aspect: f64,
    /// The least size the details column can live with.
    pub info_min: (f64, f64),
    /// Thickness of the rail and its full and smallest length.
    pub rail: (f64, f64, f64),
    /// Full screen or a window of its own: only the picture and a rail that floats.
    pub immersive: bool,
    /// Surface scale and the widget's position on the surface (for pixel-exact edges).
    pub scale: f64,
    pub origin: (f64, f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The bar and the picture.
    Pane,
    /// The details, the bar and the picture.
    Beside,
    Immersive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arranged {
    pub shape: Shape,
    pub picture: Rect,
    /// The details column ([`Shape::Beside`]).
    pub info: Rect,
    pub rail: Option<Rect>,
    pub rail_vertical: bool,
}

/// Lays the stage out. See the module docs.
pub fn arrange(n: &Needs) -> Arranged {
    if n.immersive {
        return immersive(n);
    }
    let area = Rect::new(PAD, PAD, (n.w - 2.0 * PAD).max(1.0), (n.h - 2.0 * PAD).max(1.0));
    let (thick, full, least) = n.rail;
    let side = |vertical: bool| {
        let room = if vertical {
            Rect::new(area.x + thick + PAD, area.y, area.w - thick - PAD, area.h)
        } else {
            Rect::new(area.x, area.y, area.w, area.h - thick - PAD)
        };
        let fits = least <= if vertical { area.h } else { area.w };
        (fits && room.w >= 60.0 && room.h >= 60.0).then(|| (vertical, fit_picture(room, n.aspect, n.scale, n.origin)))
    };
    let size = |p: &(bool, Rect)| p.1.w * p.1.h;
    let best = match (side(true), side(false)) {
        (Some(a), Some(b)) => Some(if size(&b) > size(&a) * 1.02 { b } else { a }),
        (a, b) => a.or(b),
    };
    let Some((vertical, mut picture)) = best else {
        // Smaller than anything sensible: just the picture.
        let picture = fit_picture(area, n.aspect, n.scale, n.origin);
        return Arranged { shape: Shape::Pane, picture, info: Rect::default(), rail: None, rail_vertical: true };
    };
    let on_pixel = |x: f64| ((x + n.origin.0) * n.scale).round() / n.scale - n.origin.0;
    if !vertical {
        let len = full.min(area.w).floor();
        let used = picture.h + PAD + thick;
        let y = area.y + ((area.h - used) / 2.0).max(0.0);
        picture.y = ((y + n.origin.1) * n.scale).round() / n.scale - n.origin.1;
        let rail = Rect::new(((n.w - len) / 2.0).round(), (picture.bottom() + PAD).round(), len, thick);
        return Arranged { shape: Shape::Pane, picture, info: Rect::default(), rail: Some(rail), rail_vertical: false };
    }
    let free = area.w - thick - PAD - picture.w;
    let with_info = free >= n.info_min.0 + GAP && area.h >= n.info_min.1;
    let info_w = if with_info { INFO_W.max(n.info_min.0).min(free - GAP).floor() } else { 0.0 };
    let used = thick + PAD + picture.w + if with_info { info_w + GAP } else { 0.0 };
    let x = area.x + ((area.w - used) / 2.0).max(0.0).floor();
    let bar = if with_info { x + info_w + GAP } else { x };
    picture.x = on_pixel(bar + thick + PAD);
    let len = full.min(area.h).floor();
    let rail = Rect::new(bar.round(), (area.y + (area.h - len) / 2.0).round(), thick, len);
    Arranged {
        shape: if with_info { Shape::Beside } else { Shape::Pane },
        picture,
        info: if with_info { Rect::new(x, area.y, info_w, area.h) } else { Rect::default() },
        rail: Some(rail),
        rail_vertical: true,
    }
}

fn immersive(n: &Needs) -> Arranged {
    let area = Rect::new(0.0, 0.0, n.w.max(1.0), n.h.max(1.0));
    let picture = fit_picture(area, n.aspect, n.scale, n.origin);
    let (thick, full, _) = n.rail;
    let rail = Some({
        let vertical = n.w >= n.h;
        if vertical {
            let len = full.min(n.h - 2.0 * MARGIN).max(1.0);
            // Beside the picture when there is room, else over its edge.
            let x = (picture.right() + MARGIN).min(n.w - thick - MARGIN);
            Rect::new(x.round(), ((n.h - len) / 2.0).round(), thick, len.floor())
        } else {
            let len = full.min(n.w - 2.0 * MARGIN).max(1.0);
            let y = (picture.bottom() + MARGIN).min(n.h - thick - MARGIN);
            Rect::new(((n.w - len) / 2.0).round(), y.round(), len.floor(), thick)
        }
    });
    Arranged { shape: Shape::Immersive, picture, info: Rect::default(), rail, rail_vertical: n.w >= n.h }
}

/// Decides when the floating rail shows in full screen: at first, whenever the pointer comes near
/// it, and while something (an open menu, keyboard focus) holds it.
#[derive(Debug, Clone, Default)]
pub struct AutoHide {
    until_ms: u64,
    held: bool,
}

/// How long the rail stays after it was last needed.
pub const LINGER_MS: u64 = 1800;
/// How long it stays when full screen begins, so it is found once.
pub const INTRO_MS: u64 = 3200;
/// How near the pointer must come.
pub const REVEAL_PX: f64 = 72.0;

impl AutoHide {
    pub fn enter(&mut self, now_ms: u64) {
        self.until_ms = now_ms + INTRO_MS;
    }

    pub fn hold(&mut self, on: bool, now_ms: u64) {
        if self.held && !on {
            self.until_ms = self.until_ms.max(now_ms + LINGER_MS);
        }
        self.held = on;
    }

    /// The pointer moved to `(x, y)`; `rail` is where the rail is (or would be).
    pub fn pointer(&mut self, x: f64, y: f64, rail: &Rect, dragging: bool, now_ms: u64) {
        // A swipe across the phone must not pull the controls out under the finger.
        if !dragging && rail.grown(REVEAL_PX).contains(x, y) {
            self.until_ms = self.until_ms.max(now_ms + LINGER_MS);
        }
    }

    pub fn visible(&self, now_ms: u64) -> bool {
        self.held || now_ms < self.until_ms
    }

    /// Milliseconds until it hides by itself (`None` when held or hidden).
    pub fn hides_in(&self, now_ms: u64) -> Option<u64> {
        (!self.held && now_ms < self.until_ms).then(|| self.until_ms - now_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needs(w: f64, h: f64, aspect: f64) -> Needs {
        Needs {
            w,
            h,
            aspect,
            info_min: (214.0, 260.0),
            rail: (BAR, 620.0, 260.0),
            immersive: false,
            scale: 1.25,
            origin: (0.0, 0.0),
        }
    }

    fn inside(a: &Arranged, n: &Needs) {
        let p = a.picture;
        assert!(p.x >= -0.9 && p.right() <= n.w + 0.9 && p.y >= -0.9 && p.bottom() <= n.h + 0.9, "{n:?} {a:?}");
        if let Some(r) = a.rail {
            assert!(r.x >= -0.9 && r.right() <= n.w + 0.9 && r.y >= -0.9 && r.bottom() <= n.h + 0.9, "{n:?} {a:?}");
            let apart = r.right() <= p.x + 1.0 || r.y + 1.0 >= p.bottom();
            assert!(apart, "the bar covers the phone: {n:?} {a:?}");
            assert!(a.info.is_empty() || a.info.right() <= r.x + 1.0, "{a:?}");
        }
        assert_eq!(a.info.is_empty(), a.shape != Shape::Beside);
    }

    #[test]
    fn a_pane_made_for_the_phone_has_no_empty_space() {
        for (h, aspect) in [(844.0, 0.45), (822.0, 0.4615), (1080.0, 0.5625)] {
            let n = needs(pane_width(h, aspect), h, aspect);
            let a = arrange(&n);
            inside(&a, &n);
            assert_eq!(a.shape, Shape::Pane);
            assert!((a.picture.h - (h - 2.0 * PAD)).abs() < 1.5, "full height: {a:?}");
            assert!(n.w - a.picture.right() <= PAD + 1.5, "{a:?}");
            assert!((a.rail.expect("bar").x - PAD).abs() < 1.5);
        }
        let n = needs(716.0, pane_height(716.0, 2.22), 2.22);
        let a = arrange(&n);
        inside(&a, &n);
        assert!((a.picture.w - (716.0 - 3.0 * PAD - BAR)).abs() < 2.0, "{a:?}");
    }

    #[test]
    fn a_window_for_the_phone_alone_uses_the_rest_for_details() {
        // The user's tile: too narrow for the pages, wider than the phone.
        let n = needs(716.0, 822.0, 0.45);
        let a = arrange(&n);
        inside(&a, &n);
        assert_eq!(a.shape, Shape::Beside);
        assert!(a.picture.h > 822.0 - 2.0 * PAD - 1.5, "{a:?}");
        // Hardly wider than the phone: only the bar next to it.
        assert_eq!(arrange(&needs(560.0, 822.0, 0.45)).shape, Shape::Pane);
        // Narrower than the phone is at full height: the bar goes where the picture stays larger.
        let n = needs(360.0, 822.0, 0.45);
        let a = arrange(&n);
        inside(&a, &n);
        assert!(!a.rail_vertical && a.picture.w > 330.0, "{a:?}");
    }

    #[test]
    fn every_size_keeps_the_parts_apart() {
        for w in (300..2000).step_by(83) {
            for h in (240..1300).step_by(71) {
                for aspect in [0.42, 0.75, 1.0, 1.78, 2.3] {
                    let n = needs(f64::from(w), f64::from(h), aspect);
                    let a = arrange(&n);
                    inside(&a, &n);
                    assert!(!a.picture.is_empty());
                }
            }
        }
        // Absurdly small: no panic, no negative sizes.
        let a = arrange(&needs(40.0, 30.0, 0.45));
        assert!(a.picture.w >= 0.0 && a.rail.is_none());
    }

    #[test]
    fn full_screen_fills_the_monitor() {
        let n = Needs { immersive: true, ..needs(1536.0, 864.0, 0.45) };
        let a = arrange(&n);
        assert_eq!(a.picture.h, 864.0);
        let r = a.rail.expect("rail");
        assert!(r.x > a.picture.right());
        // A picture as wide as the monitor: the rail floats over its edge.
        let a = arrange(&Needs { immersive: true, ..needs(1536.0, 864.0, 16.0 / 9.0) });
        assert!(a.rail.expect("rail").right() <= 1536.0 - MARGIN + 0.5);
    }

    #[test]
    fn the_rail_hides_until_the_pointer_comes_near() {
        let rail = Rect::new(1000.0, 200.0, 52.0, 400.0);
        let mut a = AutoHide::default();
        assert!(!a.visible(0));
        a.enter(0);
        assert!(a.visible(INTRO_MS - 1) && !a.visible(INTRO_MS));
        a.pointer(500.0, 400.0, &rail, false, 5000);
        assert!(!a.visible(5000));
        a.pointer(940.0, 400.0, &rail, true, 5000);
        assert!(!a.visible(5000), "a drag does not reveal it");
        a.pointer(940.0, 400.0, &rail, false, 5000);
        assert!(a.visible(5000));
        assert_eq!(a.hides_in(5000), Some(LINGER_MS));
        a.hold(true, 6000);
        assert!(a.visible(99_000) && a.hides_in(6000).is_none());
        a.hold(false, 100_000);
        assert!(a.visible(100_000 + LINGER_MS - 1) && !a.visible(100_000 + LINGER_MS));
    }
}
