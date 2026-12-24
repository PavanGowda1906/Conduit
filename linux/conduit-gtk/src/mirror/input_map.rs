//! Pure pointer mapping for the stage: where the phone's picture sits in the widget, what a
//! pointer position means on the phone, and which touches a mouse produces. No GTK here.
//!
//! Positions sent to the phone are [`Frac`]: fractions of the picture as the *stream* carries it
//! (0 = left / top edge, 1 = right / bottom edge), so they stay exact when the picture is scaled,
//! letterboxed, turned on this side ([`PictureMap::turn`]) or shown on a fractionally scaled
//! monitor. Turning a fraction into phone pixels is the engine's job (it knows the current size);
//! [`Frac::to_px`] does it the same way for tests and simple callers.

/// An axis-aligned rectangle in logical pixels, origin top-left.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    /// Grown by `d` on every side (negative shrinks).
    pub fn grown(&self, d: f64) -> Rect {
        Rect::new(self.x - d, self.y - d, (self.w + 2.0 * d).max(0.0), (self.h + 2.0 * d).max(0.0))
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    pub fn lerp(&self, to: &Rect, t: f64) -> Rect {
        let f = |a: f64, b: f64| a + (b - a) * t;
        Rect::new(f(self.x, to.x), f(self.y, to.y), f(self.w, to.w).max(0.0), f(self.h, to.h).max(0.0))
    }
}

/// Normalizes any angle to 0 / 90 / 180 / 270 (clockwise); other angles become 0.
pub fn quarter(turn: i64) -> u16 {
    match turn.rem_euclid(360) {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    }
}

/// The aspect (width / height) of a picture after a clockwise turn.
pub fn turned_aspect(aspect: f64, turn: u16) -> f64 {
    let a = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
    if turn == 90 || turn == 270 {
        1.0 / a
    } else {
        a
    }
}

/// The largest rectangle of `aspect` centred in `area`, with every edge on a whole device pixel.
///
/// `scale` is the surface scale (1.25 on a 125 percent monitor) and `origin` the position of the
/// coordinate system `area` is given in, relative to the surface. Snapping to device pixels
/// instead of logical ones is what keeps the picture sharp at fractional scales: a half-covered
/// edge or a 0.4 px offset would smear every column of it.
pub fn fit_picture(area: Rect, aspect: f64, scale: f64, origin: (f64, f64)) -> Rect {
    if area.is_empty() {
        return Rect::new(area.x, area.y, 0.0, 0.0);
    }
    let aspect = turned_aspect(aspect, 0);
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let (aw, ah) = (area.w * s, area.h * s);
    // Whole device pixels, never larger than the area.
    let (w, h) = if aw / aspect <= ah {
        let w = aw.floor();
        (w, (w / aspect).round().min(ah.floor()))
    } else {
        let h = ah.floor();
        ((h * aspect).round().min(aw.floor()), h)
    };
    let (w, h) = (w.max(1.0), h.max(1.0));
    let place = |start: f64, free: f64, org: f64| ((start + org) * s + free / 2.0).round() / s - org;
    Rect::new(place(area.x, aw - w, origin.0), place(area.y, ah - h, origin.1), w / s, h / s)
}

/// A point on the phone's picture: fractions of its width and height, 0..=1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Frac {
    pub x: f64,
    pub y: f64,
}

impl Frac {
    pub fn new(x: f64, y: f64) -> Frac {
        let c = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Frac { x: c(x), y: c(y) }
    }

    /// The pixel of a `width` x `height` picture this point falls on.
    pub fn to_px(self, width: u32, height: u32) -> (u32, u32) {
        let px = |f: f64, n: u32| ((f * f64::from(n)).floor() as u32).min(n.saturating_sub(1));
        (px(self.x, width), px(self.y, height))
    }
}

/// A press this close outside the picture still counts, at its edge: the thin bezel is where the
/// phone's edge gestures (back, notification shade) start.
pub const EDGE_GRAB: f64 = 10.0;

/// Where the picture is drawn and how it is turned.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PictureMap {
    /// The drawn picture, in the coordinates pointer events use.
    pub rect: Rect,
    /// Clockwise degrees (0 / 90 / 180 / 270) the view adds on top of the stream's picture.
    pub turn: u16,
}

impl PictureMap {
    pub fn new(rect: Rect, turn: u16) -> PictureMap {
        PictureMap { rect, turn: quarter(i64::from(turn)) }
    }

    fn unturn(&self, u: f64, v: f64) -> Frac {
        match self.turn {
            90 => Frac::new(v, 1.0 - u),
            180 => Frac::new(1.0 - u, 1.0 - v),
            270 => Frac::new(1.0 - v, u),
            _ => Frac::new(u, v),
        }
    }

    /// The point under `(x, y)`, clamped to the picture's edge (moves of a drag that left it).
    pub fn clamped(&self, x: f64, y: f64) -> Option<Frac> {
        if self.rect.is_empty() || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let u = ((x - self.rect.x) / self.rect.w).clamp(0.0, 1.0);
        let v = ((y - self.rect.y) / self.rect.h).clamp(0.0, 1.0);
        Some(self.unturn(u, v))
    }

    /// The point under `(x, y)`; `None` on the letterbox around the picture.
    pub fn at(&self, x: f64, y: f64) -> Option<Frac> {
        if self.rect.contains(x, y) {
            self.clamped(x, y)
        } else {
            None
        }
    }

    /// The point a press at `(x, y)` starts at: like [`at`](Self::at), plus the [`EDGE_GRAB`] rim.
    pub fn grab(&self, x: f64, y: f64) -> Option<Frac> {
        if !self.rect.is_empty() && self.rect.grown(EDGE_GRAB).contains(x, y) {
            self.clamped(x, y)
        } else {
            None
        }
    }

    /// The inverse: where a point of the phone's picture is drawn.
    pub fn view_of(&self, p: Frac) -> (f64, f64) {
        let (u, v) = match self.turn {
            90 => (1.0 - p.y, p.x),
            180 => (1.0 - p.x, 1.0 - p.y),
            270 => (p.y, 1.0 - p.x),
            _ => (p.x, p.y),
        };
        (self.rect.x + u * self.rect.w, self.rect.y + v * self.rect.h)
    }
}

/// What a finger does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    /// The gesture was taken away (another gesture claimed it, the page went away): lift the finger.
    Cancel,
}

/// One finger event for the phone, in the basic view (the full view has `embed::Input`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub phase: TouchPhase,
    pub at: Frac,
}

/// A wheel or two-finger scroll over the picture. Units are wheel notches; `h` positive scrolls
/// right and `v` positive scrolls **up**, as Android's scroll axes (and scrcpy) count them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    pub at: Frac,
    pub h: f32,
    pub v: f32,
}

/// Touchpad distance (logical px) that equals one wheel notch.
pub const PX_PER_NOTCH: f64 = 40.0;

/// Converts GTK's scroll deltas (positive = right / down; `pixels` for touchpads) at a point.
pub fn scroll(map: &PictureMap, x: f64, y: f64, dx: f64, dy: f64, pixels: bool) -> Option<Scroll> {
    let at = map.at(x, y)?;
    let unit = if pixels { PX_PER_NOTCH } else { 1.0 };
    let (dx, dy) = match map.turn {
        90 => (dy, -dx),
        180 => (-dx, -dy),
        270 => (-dy, dx),
        _ => (dx, dy),
    };
    let f = |v: f64| if v.is_finite() { (v / unit).clamp(-16.0, 16.0) as f32 } else { 0.0 };
    let (h, v) = (f(dx), f(-dy));
    (h != 0.0 || v != 0.0).then_some(Scroll { at, h, v })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Frac, x: f64, y: f64) -> bool {
        (a.x - x).abs() < 1e-9 && (a.y - y).abs() < 1e-9
    }

    #[test]
    fn letterbox_and_pillarbox() {
        // A tall phone in a wide area: full height, centred.
        let r = fit_picture(Rect::new(0.0, 0.0, 1000.0, 800.0), 0.45, 1.0, (0.0, 0.0));
        assert_eq!(r, Rect::new(320.0, 0.0, 360.0, 800.0));
        // Landscape in the same area: full width.
        let r = fit_picture(Rect::new(0.0, 0.0, 1000.0, 800.0), 2.0, 1.0, (0.0, 0.0));
        assert_eq!(r, Rect::new(0.0, 150.0, 1000.0, 500.0));
        assert!(fit_picture(Rect::default(), 0.5, 1.0, (0.0, 0.0)).is_empty());
        let r = fit_picture(Rect::new(0.0, 0.0, 100.0, 100.0), f64::NAN, 1.0, (0.0, 0.0));
        assert_eq!(r, Rect::new(0.0, 0.0, 100.0, 100.0));
    }

    #[test]
    fn picture_edges_land_on_device_pixels() {
        let aspect = 1260.0 / 2800.0;
        for scale in [1.0, 1.25, 1.5, 1.6, 1.75, 2.0] {
            for (w, h, ox, oy) in [(1516.0, 713.0, 10.0, 46.0), (757.0, 611.0, 3.2, 45.6), (411.0, 803.0, 0.8, 0.0)] {
                let r = fit_picture(Rect::new(0.0, 0.0, w, h), aspect, scale, (ox, oy));
                for edge in [r.x + ox, r.right() + ox, r.y + oy, r.bottom() + oy] {
                    let px = edge * scale;
                    assert!((px - px.round()).abs() < 1e-6, "scale {scale}: edge at {px} px");
                }
                assert!(r.w <= w + 1e-9 && r.h <= h + 1e-9);
                // The aspect is kept to within one device pixel.
                assert!((r.w - r.h * aspect).abs() * scale <= 1.0, "{r:?}");
            }
        }
    }

    #[test]
    fn maps_fractional_scale_to_exact_phone_pixels() {
        // The user's monitor: 125 percent. Every phone pixel's centre maps back to that pixel.
        let (pw, ph) = (1260u32, 2800u32);
        let rect = fit_picture(Rect::new(0.0, 0.0, 1516.0, 713.0), 0.45, 1.25, (10.0, 46.0));
        let m = PictureMap::new(rect, 0);
        for (px, py) in [(0u32, 0u32), (1, 1), (629, 1399), (630, 1400), (1258, 2798), (1259, 2799)] {
            let f = Frac::new((f64::from(px) + 0.5) / f64::from(pw), (f64::from(py) + 0.5) / f64::from(ph));
            let (x, y) = m.view_of(f);
            assert_eq!(m.at(x, y).expect("inside").to_px(pw, ph), (px, py));
        }
        assert_eq!(m.at(rect.right(), rect.bottom()).expect("edge").to_px(pw, ph), (1259, 2799));
    }

    #[test]
    fn every_turn_round_trips() {
        for turn in [0u16, 90, 180, 270] {
            let m = PictureMap::new(Rect::new(37.0, 11.0, 300.0, 620.0), turn);
            for (x, y) in [(0.0, 0.0), (0.25, 0.75), (0.5, 0.5), (1.0, 0.1)] {
                let (vx, vy) = m.view_of(Frac::new(x, y));
                assert!(near(m.at(vx, vy).expect("inside"), x, y), "{turn}: {x} {y}");
            }
        }
        // Turned a quarter clockwise, the picture's top-left corner is drawn top-right.
        let m = PictureMap::new(Rect::new(0.0, 0.0, 200.0, 100.0), 90);
        assert_eq!(m.view_of(Frac::new(0.0, 0.0)), (200.0, 0.0));
        assert_eq!(quarter(-90), 270);
        assert_eq!(quarter(45), 0);
        assert_eq!(turned_aspect(0.5, 270), 2.0);
    }

    #[test]
    fn letterbox_clicks_are_ignored_but_the_bezel_starts_edge_gestures() {
        let m = PictureMap::new(Rect::new(100.0, 0.0, 200.0, 400.0), 0);
        assert_eq!(m.grab(40.0, 200.0), None);
        assert!(near(m.grab(94.0, 200.0).expect("bezel"), 0.0, 0.5));
        assert_eq!(m.at(94.0, 200.0), None);
        // A drag that left the picture follows its edge.
        assert!(near(m.clamped(900.0, 100.0).expect("edge"), 1.0, 0.25));
    }

    #[test]
    fn scroll_signs_and_units() {
        let m = PictureMap::new(Rect::new(0.0, 0.0, 100.0, 200.0), 0);
        let s = scroll(&m, 50.0, 100.0, 0.0, 1.0, false).expect("scroll");
        assert_eq!((s.h, s.v), (0.0, -1.0));
        let s = scroll(&m, 50.0, 100.0, 80.0, 0.0, true).expect("scroll");
        assert_eq!((s.h, s.v), (2.0, 0.0));
        assert!(scroll(&m, 150.0, 100.0, 0.0, 1.0, false).is_none());
        assert!(scroll(&m, 50.0, 100.0, 0.0, 0.0, false).is_none());
        // On a picture turned upside down, scrolling down on screen is up on the phone.
        let m = PictureMap::new(Rect::new(0.0, 0.0, 100.0, 200.0), 180);
        assert_eq!(scroll(&m, 50.0, 100.0, 0.0, 1.0, false).expect("scroll").v, 1.0);
    }
}
