//! Pure geometry for the wireless viewer: aspect fit, pointer -> normalized phone coordinates,
//! gesture classification and CPU rotation of decoded RGBA pictures. No GTK, no GStreamer.
//!
//! Port of `VideoGeometry` (`macos/Conduit/Helpers/AnnexB.swift`) and the gesture rules of
//! `WirelessVideoView` (`macos/Conduit/WirelessVideoWindowController.swift`).

/// Where the video sits inside the viewer and how a pointer position maps to phone coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoGeometry {
    /// Decoded picture size before rotation.
    pub video_width: f64,
    pub video_height: f64,
    /// Clockwise display rotation (0 / 90 / 180 / 270).
    pub rotation: u16,
}

/// An axis-aligned rectangle, origin top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Normalizes any rotation to 0 / 90 / 180 / 270 (anything else becomes 0).
pub fn normalize_rotation(rotation: i64) -> u16 {
    match rotation.rem_euclid(360) {
        90 => 90,
        180 => 180,
        270 => 270,
        _ => 0,
    }
}

impl VideoGeometry {
    pub fn new(video_width: f64, video_height: f64, rotation: i64) -> VideoGeometry {
        let sane = |v: f64| if v.is_finite() { v.max(1.0) } else { 1.0 };
        VideoGeometry { video_width: sane(video_width), video_height: sane(video_height), rotation: normalize_rotation(rotation) }
    }

    pub fn is_quarter_turn(&self) -> bool {
        self.rotation == 90 || self.rotation == 270
    }

    /// Upright size as the user sees it.
    pub fn display_width(&self) -> f64 {
        if self.is_quarter_turn() {
            self.video_height
        } else {
            self.video_width
        }
    }

    pub fn display_height(&self) -> f64 {
        if self.is_quarter_turn() {
            self.video_width
        } else {
            self.video_height
        }
    }

    pub fn aspect(&self) -> f64 {
        self.display_width() / self.display_height()
    }

    /// Aspect-fit rectangle inside a `bw` x `bh` view (what `gtk::ContentFit::Contain` draws).
    pub fn fitted(&self, bw: f64, bh: f64) -> Rect {
        if !(bw > 0.0 && bh > 0.0) {
            return Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        }
        let scale = (bw / self.display_width()).min(bh / self.display_height());
        let w = self.display_width() * scale;
        let h = self.display_height() * scale;
        Rect { x: (bw - w) / 2.0, y: (bh - h) / 2.0, width: w, height: h }
    }

    /// Maps a view point (origin top-left) to normalized 0..=1 coordinates of the un-rotated
    /// phone picture. `None` outside the picture.
    pub fn normalized_point(&self, x: f64, y: f64, bw: f64, bh: f64) -> Option<(f64, f64)> {
        let r = self.fitted(bw, bh);
        if !(r.width > 0.0 && r.height > 0.0) {
            return None;
        }
        let u = (x - r.x) / r.width;
        let v = (y - r.y) / r.height;
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        // Undo the clockwise display rotation.
        Some(match self.rotation {
            90 => (v, 1.0 - u),
            180 => (1.0 - u, 1.0 - v),
            270 => (1.0 - v, u),
            _ => (u, v),
        })
    }

    /// Like [`normalized_point`](Self::normalized_point) but clamps a point outside the picture
    /// to its edge (the end of a drag that left the picture).
    pub fn clamped_point(&self, x: f64, y: f64, bw: f64, bh: f64) -> Option<(f64, f64)> {
        let r = self.fitted(bw, bh);
        if !(r.width > 0.0 && r.height > 0.0) {
            return None;
        }
        let cx = x.clamp(r.x, r.x + r.width);
        let cy = y.clamp(r.y, r.y + r.height);
        self.normalized_point(cx, cy, bw, bh)
    }

    /// `"1080×2400"` (upright size).
    pub fn resolution_label(&self) -> String {
        format!("{}×{}", self.display_width().round() as u32, self.display_height().round() as u32)
    }
}

/// A phone gesture in normalized un-rotated coordinates (maps 1:1 onto `WirelessInputEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureKind {
    Tap,
    LongPress,
    Swipe,
    Back,
    Home,
    Recents,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gesture {
    pub kind: GestureKind,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub duration_ms: u16,
}

impl Gesture {
    pub fn navigation(kind: GestureKind) -> Gesture {
        Gesture { kind, x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0, duration_ms: 0 }
    }
}

/// Held at least this long without moving: long press.
pub const LONG_PRESS_MS: u64 = 500;
/// Movement below this (normalized) is a tap, not a swipe.
const TAP_SLOP: f64 = 0.01;

fn clamp01(v: f64) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Classifies a primary-button press/release: tap (40 ms), long press (>= 600 ms) or swipe
/// (80..=1500 ms), as the macOS viewer does.
pub fn classify_press(start: (f64, f64), end: (f64, f64), held_ms: u64) -> Gesture {
    let dist = (end.0 - start.0).hypot(end.1 - start.1);
    let ms = u16::try_from(held_ms).unwrap_or(u16::MAX);
    if dist < TAP_SLOP {
        let long = held_ms >= LONG_PRESS_MS;
        Gesture {
            kind: if long { GestureKind::LongPress } else { GestureKind::Tap },
            x0: clamp01(start.0),
            y0: clamp01(start.1),
            x1: clamp01(start.0),
            y1: clamp01(start.1),
            duration_ms: if long { ms.max(600) } else { 40 },
        }
    } else {
        Gesture {
            kind: GestureKind::Swipe,
            x0: clamp01(start.0),
            y0: clamp01(start.1),
            x1: clamp01(end.0),
            y1: clamp01(end.1),
            duration_ms: ms.clamp(80, 1500),
        }
    }
}

/// Turns accumulated scroll (in view pixels, GTK sign: positive = scroll down/right) at
/// `origin` into one swipe. Content follows the wheel like it does on a desktop: scrolling down
/// moves the finger up on the phone. `None` when the movement is too small.
pub fn scroll_swipe(origin: (f64, f64), dx_px: f64, dy_px: f64, view_w: f64, view_h: f64) -> Option<Gesture> {
    let dx = -dx_px / view_w.max(1.0);
    let dy = -dy_px / view_h.max(1.0);
    let end = ((origin.0 + dx).clamp(0.0, 1.0), (origin.1 + dy).clamp(0.0, 1.0));
    if (end.0 - origin.0).hypot(end.1 - origin.1) <= TAP_SLOP {
        return None;
    }
    Some(Gesture {
        kind: GestureKind::Swipe,
        x0: clamp01(origin.0),
        y0: clamp01(origin.1),
        x1: clamp01(end.0),
        y1: clamp01(end.1),
        duration_ms: 250,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn rotation_normalizes() {
        assert_eq!(VideoGeometry::new(1.0, 1.0, -90).rotation, 270);
        assert_eq!(VideoGeometry::new(1.0, 1.0, 450).rotation, 90);
        assert_eq!(VideoGeometry::new(1.0, 1.0, 45).rotation, 0);
        let g = VideoGeometry::new(0.0, f64::NAN, 0);
        assert_eq!((g.video_width, g.video_height), (1.0, 1.0));
    }

    #[test]
    fn display_size_swaps_on_quarter_turns() {
        let g = VideoGeometry::new(1920.0, 1080.0, 90);
        assert_eq!((g.display_width(), g.display_height()), (1080.0, 1920.0));
        assert_eq!(g.resolution_label(), "1080×1920");
        assert!((g.aspect() - 0.5625).abs() < 1e-9);
    }

    #[test]
    fn fit_letterboxes_and_pillarboxes() {
        let g = VideoGeometry::new(100.0, 200.0, 0);
        assert_eq!(g.fitted(200.0, 200.0), Rect { x: 50.0, y: 0.0, width: 100.0, height: 200.0 });
        assert_eq!(g.fitted(100.0, 400.0), Rect { x: 0.0, y: 100.0, width: 100.0, height: 200.0 });
        assert_eq!(g.fitted(0.0, 10.0).width, 0.0);
    }

    #[test]
    fn maps_points_through_each_rotation() {
        // A 100x200 upright display in a 200x400 view fills it exactly.
        let g0 = VideoGeometry::new(100.0, 200.0, 0);
        assert!(close(g0.normalized_point(50.0, 100.0, 200.0, 400.0).expect("in"), (0.25, 0.25)));
        assert_eq!(g0.normalized_point(-1.0, 100.0, 200.0, 400.0), None);
        // Unrotated 200x100, shown at 90 cw -> display 100x200.
        let g90 = VideoGeometry::new(200.0, 100.0, 90);
        assert!(close(g90.normalized_point(50.0, 100.0, 200.0, 400.0).expect("in"), (0.25, 0.75)));
        let g180 = VideoGeometry::new(100.0, 200.0, 180);
        assert!(close(g180.normalized_point(50.0, 100.0, 200.0, 400.0).expect("in"), (0.75, 0.75)));
        let g270 = VideoGeometry::new(200.0, 100.0, 270);
        assert!(close(g270.normalized_point(50.0, 100.0, 200.0, 400.0).expect("in"), (0.75, 0.25)));
        // Top-left of the display after a 90 cw turn is the bottom-left of the source.
        assert!(close(g90.normalized_point(0.0, 0.0, 200.0, 400.0).expect("in"), (0.0, 1.0)));
    }

    #[test]
    fn clamps_drag_end_to_picture_edge() {
        let g = VideoGeometry::new(100.0, 100.0, 0);
        // 300x100 view: picture spans x 100..200.
        assert_eq!(g.normalized_point(250.0, 50.0, 300.0, 100.0), None);
        assert!(close(g.clamped_point(250.0, 50.0, 300.0, 100.0).expect("edge"), (1.0, 0.5)));
    }

    #[test]
    fn classifies_taps_long_presses_and_swipes() {
        let t = classify_press((0.5, 0.5), (0.502, 0.5), 120);
        assert_eq!((t.kind, t.duration_ms), (GestureKind::Tap, 40));
        assert_eq!((t.x0, t.x1), (0.5, 0.5));
        let l = classify_press((0.5, 0.5), (0.5, 0.5), 700);
        assert_eq!((l.kind, l.duration_ms), (GestureKind::LongPress, 700));
        let l2 = classify_press((0.5, 0.5), (0.5, 0.5), 500);
        assert_eq!((l2.kind, l2.duration_ms), (GestureKind::LongPress, 600));
        let s = classify_press((0.5, 0.8), (0.5, 0.2), 30);
        assert_eq!((s.kind, s.duration_ms), (GestureKind::Swipe, 80));
        assert_eq!(classify_press((0.0, 0.0), (1.0, 1.0), 100_000).duration_ms, 1500);
    }

    #[test]
    fn scroll_down_swipes_finger_up() {
        let g = scroll_swipe((0.5, 0.5), 0.0, 100.0, 400.0, 400.0).expect("swipe");
        assert_eq!(g.kind, GestureKind::Swipe);
        assert!(g.y1 < g.y0);
        assert!((g.y1 - 0.25).abs() < 1e-6);
        assert!(scroll_swipe((0.5, 0.5), 0.0, 1.0, 400.0, 400.0).is_none());
        let far = scroll_swipe((0.5, 0.1), 0.0, 10_000.0, 400.0, 400.0).expect("clamped");
        assert_eq!(far.y1, 0.0);
    }
}
