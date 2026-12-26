//! Where the phone, its header and its buttons go in the pane of the new look, as pure functions.
//!
//! The phone is as high as the pane lets it be under the 52 px header; the pane is as wide as that
//! phone and a margin, so the page beside it keeps everything else.

use super::super::input_map::{fit_picture, Rect};
use crate::design::mac::tokens;

/// Height of the header, the same as the window's toolbar.
pub const HEAD: f64 = tokens::TOOLBAR_H as f64;
/// The bar with the phone's buttons, and its distance from the pane's lower edge.
pub const BAR: f64 = 48.0;
pub const BAR_FOOT: f64 = 16.0;
/// The phone starts here under a header without its buttons.
const TOP: f64 = 60.0;
/// Least width of the header with all three groups of buttons.
pub const HEAD_FULL: f64 = 373.0;
/// Free space the phone keeps at the sides in any case.
const SIDE: f64 = 14.0;
/// A window narrower than this has thin margins.
const NARROW: f64 = 860.0;

/// What is under and over the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    /// The buttons are in the header.
    Toolbar,
    /// They are in a bar below the phone.
    #[default]
    Bar,
    /// The bar lies over the phone's lower end while the pointer is there.
    Hover,
}

/// What the picture sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Case {
    /// A phone: a black edge with round corners.
    #[default]
    Phone,
    /// The camera's view: only round corners.
    Finder,
}

impl Style {
    /// Room above and below the phone.
    fn ends(self) -> (f64, f64) {
        match self {
            Style::Toolbar => (HEAD, 20.0),
            Style::Bar => (TOP.max(HEAD), BAR_FOOT + BAR + 16.0),
            Style::Hover => (TOP.max(HEAD), 20.0),
        }
    }
}

/// Edge around a picture whose short side is `short`.
pub fn bezel(case: Case, short: f64) -> f64 {
    match case {
        Case::Phone => (short * 8.0 / 360.0).round().clamp(3.0, 14.0),
        Case::Finder => 0.0,
    }
}

/// Corner radius of the picture itself.
pub fn radius(case: Case, short: f64) -> f64 {
    match case {
        Case::Phone => (short * 40.0 / 360.0).round(),
        Case::Finder => f64::from(tokens::RADIUS_CARD),
    }
}

fn sane(a: f64) -> f64 {
    if a.is_finite() && a > 0.05 { a } else { 0.45 }
}

/// The largest picture of `aspect` that fits with its edge into `w` x `h`.
fn largest(case: Case, w: f64, h: f64, aspect: f64) -> (f64, f64) {
    let a = sane(aspect);
    let one = |w: f64, h: f64| if w / a <= h { (w, w / a) } else { (h * a, h) };
    let (w0, h0) = one(w.max(0.0), h.max(0.0));
    let e = 2.0 * bezel(case, w0.min(h0));
    one((w - e).max(0.0), (h - e).max(0.0))
}

/// Width of a pane `h` high in a window with `room` for the page and the pane.
pub fn pane_width(room: f64, h: f64, aspect: f64, style: Style, case: Case) -> f64 {
    let (top, foot) = style.ends();
    let p = largest(case, f64::MAX, h - top - foot, aspect);
    let phone = p.0 + 2.0 * bezel(case, p.0.min(p.1));
    let side = match style {
        _ if room < NARROW => 20.0,
        Style::Toolbar => 39.0,
        _ => 18.0,
    };
    let least = if style == Style::Toolbar { HEAD_FULL } else { 280.0 };
    (phone + 2.0 * side).max(least).round()
}

/// Height of a pane over the page that is `w` wide.
pub fn pane_height(w: f64, aspect: f64, style: Style, case: Case) -> f64 {
    let (top, foot) = style.ends();
    let p = largest(case, w - 2.0 * SIDE, f64::MAX, aspect);
    (p.1 + 2.0 * bezel(case, p.0.min(p.1)) + top + foot).round()
}

/// The picture in a pane of this size, not yet on whole pixels.
pub fn picture_in(w: f64, h: f64, aspect: f64, style: Style, case: Case) -> (f64, f64) {
    let (top, foot) = style.ends();
    largest(case, w - 2.0 * SIDE, h - top - foot, aspect)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub picture: Rect,
    /// Top of the bar with the buttons; it is centred.
    pub bar_y: f64,
}

/// Places everything in a pane of `w` x `h`; `scale` and `origin` as in [`fit_picture`].
pub fn place(w: f64, h: f64, aspect: f64, style: Style, case: Case, scale: f64, origin: (f64, f64)) -> Placed {
    let (top, foot) = style.ends();
    let (pw, ph) = largest(case, w - 2.0 * SIDE, h - top - foot, aspect);
    let edge = bezel(case, pw.min(ph));
    // A phone starts right under the header; what is wider than high stands in the middle.
    let free = (h - top - foot - ph - 2.0 * edge).max(0.0);
    let y = top + edge + if ph > pw { (free / 2.0).min(24.0) } else { free / 2.0 };
    let area = Rect::new((w - pw) / 2.0, y, pw.max(1.0), ph.max(1.0));
    let bar_y = match style {
        Style::Hover => (area.bottom() - BAR - 14.0).min(h - BAR - BAR_FOOT),
        _ => h - BAR - BAR_FOOT,
    };
    Placed { picture: fit_picture(area, aspect, scale, origin), bar_y: bar_y.round() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: f64 = 0.45;

    // The drawings changed after these numbers and the work on this look was stopped (`design::mac::DEFAULT_ON`).
    #[test]
    #[ignore = "the new look is unfinished and switched off; its sizes no longer match the drawings"]
    fn the_sizes_of_the_drawings() {
        // MacPhone: a 1060 px wide content at 820 high, the phone 330 px wide in a pane of 422.
        let w = pane_width(1060.0, 820.0, PHONE, Style::Toolbar, Case::Phone);
        assert!((w - 422.0).abs() <= 4.0, "{w}");
        let p = place(w, 820.0, PHONE, Style::Toolbar, Case::Phone, 1.0, (0.0, 0.0));
        assert!((p.picture.w - 330.0).abs() <= 3.0 && (p.picture.y - 59.0).abs() <= 1.0, "{p:?}");
        // MacNarrow: 716 wide, a phone of 342 with its edge.
        let w = pane_width(716.0, 822.0, PHONE, Style::Toolbar, Case::Phone);
        assert!((w - 384.0).abs() <= 6.0 && w >= HEAD_FULL, "{w}");
        // MacHomePhone: the bar below, a pane of about 344.
        let w = pane_width(1060.0, 820.0, PHONE, Style::Bar, Case::Phone);
        assert!((w - 350.0).abs() <= 8.0, "{w}");
    }

    #[test]
    fn nothing_overlaps_in_any_size() {
        for style in [Style::Toolbar, Style::Bar, Style::Hover] {
            for case in [Case::Phone, Case::Finder] {
                for aspect in [0.42, 0.5625, 0.75, 1.0, 1.78, 2.3] {
                    for (w, h) in [(300.0, 500.0), (422.0, 820.0), (716.0, 822.0), (900.0, 400.0), (1500.0, 1000.0)] {
                        let p = place(w, h, aspect, style, case, 1.0, (0.0, 0.0));
                        let e = bezel(case, p.picture.w.min(p.picture.h));
                        assert!(p.picture.y - e >= HEAD - 1.0 && p.picture.x >= SIDE - 1.0, "{style:?} {aspect} {w}x{h}: {p:?}");
                        assert!(p.picture.right() <= w - SIDE + 1.0);
                        let floor = if style == Style::Bar { p.bar_y } else { h };
                        assert!(p.picture.bottom() + e <= floor, "{style:?} {aspect} {w}x{h}: {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_pane_is_no_wider_than_the_phone_needs() {
        for style in [Style::Toolbar, Style::Bar, Style::Hover] {
            let w = pane_width(1300.0, 864.0, PHONE, style, Case::Phone);
            let (pw, _) = picture_in(w, 864.0, PHONE, style, Case::Phone);
            let (wider, _) = picture_in(w + 200.0, 864.0, PHONE, style, Case::Phone);
            assert!((pw - wider).abs() < 0.5, "{style:?}");
        }
        let h = pane_height(1060.0, 2.2, Style::Bar, Case::Phone);
        assert!((picture_in(1060.0, h, 2.2, Style::Bar, Case::Phone).0 - 1032.0).abs() < 30.0);
    }
}
