//! Where the movable transfer panel sits in the window. Port of the Mac's `Helpers/FloatingPanelPlacement.swift`,
//! with its axes: `y` grows upwards from the bottom edge.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq)]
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

    pub fn top(&self) -> f64 {
        self.y + self.h
    }

    fn mid(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    fn grown(&self, by: f64) -> Rect {
        Rect::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }

    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.top() && o.y < self.top()
    }
}

/// The centre of the panel's bottom edge, or of its top edge when it was dropped in the upper half: it grows away
/// from the edge it was put against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub from_top: bool,
}

impl Anchor {
    pub const KEY: &'static str = "transfer_panel_anchor";

    pub fn read(v: Option<&Value>) -> Option<Anchor> {
        let v = v?;
        let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
        Some(Anchor { x: n("x")?, y: n("y")?, from_top: v.get("from_top")?.as_bool()? })
    }

    pub fn write(&self) -> Value {
        json!({ "x": self.x, "y": self.y, "from_top": self.from_top })
    }

    /// Whether a remembered spot is still inside.
    pub fn is_in(&self, bounds: &Rect) -> bool {
        let b = bounds.grown(1.0);
        (b.x..=b.right()).contains(&self.x) && (b.y..=b.top()).contains(&self.y)
    }
}

/// The place of a panel of `size` hanging from `anchor`, fully inside `bounds`.
pub fn frame((w, h): (f64, f64), anchor: Anchor, bounds: &Rect) -> Rect {
    let y = if anchor.from_top { anchor.y - h } else { anchor.y };
    clamp(Rect::new(anchor.x - w / 2.0, y, w, h), bounds)
}

/// The anchor for a panel dropped at `frame`.
pub fn anchor_for(frame: Rect, bounds: &Rect) -> Anchor {
    let f = clamp(frame, bounds);
    let from_top = f.mid().1 > bounds.mid().1;
    Anchor { x: f.mid().0, y: if from_top { f.top() } else { f.y }, from_top }
}

/// Moves `f` inside `bounds`; it shrinks only when it is larger than that.
pub fn clamp(f: Rect, bounds: &Rect) -> Rect {
    let (w, h) = (f.w.min(bounds.w), f.h.min(bounds.h));
    Rect::new(f.x.max(bounds.x).min(bounds.right() - w), f.y.max(bounds.y).min(bounds.top() - h), w, h)
}

/// Moves `f` clear of `obstacle` when they come within `gap`: above it when `prefer_above`, else below; the other
/// side if the preferred one has no room.
pub fn avoiding(f: Rect, obstacle: Option<Rect>, gap: f64, prefer_above: bool, bounds: &Rect) -> Rect {
    let Some(o) = obstacle.filter(|o| f.overlaps(&o.grown(gap))) else { return f };
    let (above, below) = (o.top() + gap, o.y - gap - f.h);
    let (fits_above, fits_below) = (above + f.h <= bounds.top(), below >= bounds.y);
    let up = if prefer_above { fits_above || !fits_below } else { fits_above && !fits_below };
    clamp(Rect { y: if up { above } else { below }, ..f }, bounds)
}

/// The Mac's `FloatingPanelPlacementTests`.
#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1000.0, 800.0);

    fn at(x: f64, y: f64, from_top: bool) -> Anchor {
        Anchor { x, y, from_top }
    }

    #[test]
    fn a_bottom_anchor_grows_upwards() {
        let a = at(500.0, 14.0, false);
        let pill = frame((320.0, 60.0), a, &SCREEN);
        let full = frame((380.0, 300.0), a, &SCREEN);
        assert_eq!(pill, Rect::new(340.0, 14.0, 320.0, 60.0));
        assert_eq!((full.y, full.mid().0), (14.0, 500.0));
        // The open panel covers the pill, so hovering can't flicker.
        assert!(full.x <= pill.x && full.right() >= pill.right() && full.top() >= pill.top());
    }

    #[test]
    fn a_top_anchor_grows_downwards() {
        assert_eq!(frame((380.0, 300.0), at(500.0, 780.0, true), &SCREEN).top(), 780.0);
    }

    #[test]
    fn frames_stay_inside() {
        let f = frame((380.0, 300.0), at(990.0, 790.0, false), &SCREEN);
        assert_eq!(f, Rect::new(620.0, 500.0, 380.0, 300.0));
        let huge = clamp(Rect::new(-50.0, -50.0, 2000.0, 10.0), &SCREEN);
        assert_eq!(huge, Rect::new(0.0, 0.0, 1000.0, 10.0));
    }

    #[test]
    fn a_dropped_panel_anchors_the_nearer_edge() {
        let drop = |x, y| anchor_for(Rect::new(x, y, 320.0, 60.0), &SCREEN);
        assert_eq!(drop(100.0, 100.0), at(260.0, 100.0, false));
        assert_eq!(drop(100.0, 600.0), at(260.0, 660.0, true));
        assert_eq!(drop(-200.0, -30.0), at(160.0, 0.0, false));
    }

    #[test]
    fn a_remembered_spot_must_be_inside() {
        assert!(at(500.0, 0.0, false).is_in(&SCREEN));
        assert!(!at(1500.0, 10.0, false).is_in(&SCREEN));
    }

    #[test]
    fn panels_step_around_another_one() {
        let other = Rect::new(630.0, 14.0, 356.0, 392.0);
        let pill = Rect::new(666.0, 14.0, 320.0, 60.0);
        let step = |f, o, above| avoiding(f, Some(o), 10.0, above, &SCREEN);
        assert_eq!(step(pill, other, true), Rect::new(666.0, 416.0, 320.0, 60.0));
        // It fits on neither side: the preferred one, pulled back inside.
        let tall = Rect::new(666.0, 14.0, 320.0, 500.0);
        assert_eq!(step(tall, other, true), Rect::new(666.0, 300.0, 320.0, 500.0));
        // One that hangs from the top steps below when there is room.
        let under = step(Rect::new(666.0, 380.0, 320.0, 60.0), Rect::new(630.0, 420.0, 356.0, 300.0), false);
        assert_eq!(under.top(), 410.0);
        let far = Rect::new(0.0, 14.0, 320.0, 60.0);
        assert_eq!(step(far, other, true), far);
        assert_eq!(avoiding(pill, None, 10.0, true, &SCREEN), pill);
    }

    #[test]
    fn the_spot_is_remembered_and_odd_values_mean_the_corner() {
        let a = at(260.0, 100.5, true);
        assert_eq!(Anchor::read(Some(&a.write())), Some(a));
        for odd in [json!(null), json!("left"), json!({"x": 1.0, "y": "a", "from_top": true}), json!({"x": 1.0})] {
            assert_eq!(Anchor::read(Some(&odd)), None);
        }
        assert_eq!(Anchor::read(None), None);
    }
}
