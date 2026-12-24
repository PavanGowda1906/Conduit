//! The desktop picture that Conduit's app on the phone draws below its windows. The phone's display is
//! always shown in full, so this is PC Mode's wallpaper: one desktop, whatever is open on it. Drawn here
//! too for the screens around it (starting, closing) and the samples to choose from.
//!
//! Mirrors `DesktopPicture.kt` and, for [`draw_first`], `DesktopWallpaper.kt` of the Android companion.

use gtk::cairo::{Context, Error, LinearGradient};
use std::f64::consts::PI;

fn rgb(c: u32) -> (f64, f64, f64) {
    let part = |shift: u32| f64::from(c >> shift & 0xFF) / 255.0;
    (part(16), part(8), part(0))
}

fn gradient(line: (f64, f64, f64, f64), stops: &[(f64, u32)]) -> LinearGradient {
    let g = LinearGradient::new(line.0, line.1, line.2, line.3);
    for (at, c) in stops {
        let (r, gr, b) = rgb(*c);
        g.add_color_stop_rgb(*at, r, gr, b);
    }
    g
}

/// The picture is drawn on this area, which covers the desktop and keeps its shape.
const AREA: (f64, f64) = (1200.0, 800.0);
/// The crests: start height, the first curve's two control points and end, the second curve's.
type Crest = (f64, [f64; 6], [f64; 6]);
const CRESTS: [Crest; 3] = [
    (560.0, [240.0, 260.0, 520.0, 700.0, 820.0, 380.0], [1120.0, 60.0, 1120.0, 120.0, 1220.0, 130.0]),
    (640.0, [260.0, 380.0, 520.0, 800.0, 840.0, 500.0], [1160.0, 200.0, 1120.0, 260.0, 1220.0, 270.0]),
    (730.0, [260.0, 540.0, 560.0, 860.0, 860.0, 640.0], [1160.0, 420.0, 1130.0, 440.0, 1220.0, 440.0]),
];

/// The picture in [`super::model::Wallpaper::colors`].
pub fn draw(cr: &Context, w: f64, h: f64, colors: [u32; 5]) -> Result<(), Error> {
    let [sky, light, back, front, glow] = colors;
    let s = (w / AREA.0).max(h / AREA.1);
    cr.save()?;
    cr.translate((w - AREA.0 * s) / 2.0, (h - AREA.1 * s) / 2.0);
    cr.scale(s, s);
    // The gradients run over the box of what they fill.
    let fill = |(x, y, w, h): (f64, f64, f64, f64), g: LinearGradient| -> Result<(), Error> {
        let was = cr.matrix();
        cr.translate(x, y);
        cr.scale(w, h);
        cr.set_source(&g)?;
        cr.set_matrix(was);
        cr.fill()
    };
    cr.rectangle(0.0, 0.0, AREA.0, AREA.1);
    fill((0.0, 0.0, AREA.0, AREA.1), gradient((0.0, 0.0, 1.0, 1.0), &[(0.0, sky), (1.0, light)]))?;
    for (i, (start, a, b)) in CRESTS.into_iter().enumerate() {
        cr.move_to(-20.0, start);
        cr.curve_to(a[0], a[1], a[2], a[3], a[4], a[5]);
        cr.curve_to(b[0], b[1], b[2], b[3], b[4], b[5]);
        cr.line_to(1220.0, 820.0);
        cr.line_to(-20.0, 820.0);
        cr.close_path();
        let all = (-20.0, b[5], 1240.0, 820.0 - b[5]);
        match i {
            0 => fill(all, gradient((0.0, 0.0, 1.0, 0.6), &[(0.0, back), (0.7, light), (1.0, glow)]))?,
            1 => fill(all, gradient((0.0, 0.0, 1.0, 0.8), &[(0.0, front), (1.0, back)]))?,
            _ => {
                let (r, g, b) = rgb(front);
                cr.set_source_rgb(r, g, b);
                cr.fill()?;
            }
        }
    }
    cr.restore()
}

const BASE: u32 = 0x0C0C0E;
const SCRIM: f64 = 0.4;
const OVERSHOOT: f64 = 0.08;
const SEGMENTS: usize = 8;

/// Crest line and swing (fractions of the height), waves across, phase, lit crest, body.
const LAYERS: [(f64, f64, f64, f64, u32, u32); 5] = [
    (0.40, 0.060, 0.90, 0.3, 0x2E2E34, 0x222226),
    (0.50, 0.055, 1.20, 2.1, 0x2A2A30, 0x1E1E22),
    (0.60, 0.050, 0.80, 4.0, 0x26262B, 0x1A1A1E),
    (0.70, 0.050, 1.40, 1.2, 0x212125, 0x161619),
    (0.80, 0.045, 1.00, 3.3, 0x1C1C20, 0x141417),
];

/// The only picture of the first versions of the app, without the clock they draw on it.
pub fn draw_first(cr: &Context, w: f64, h: f64) -> Result<(), Error> {
    let (r, g, b) = rgb(BASE);
    cr.set_source_rgb(r, g, b);
    cr.paint()?;
    let (left, span) = (-w * OVERSHOOT, w * (1.0 + 2.0 * OVERSHOOT));
    for (base, swing, cycles, phase, lit, body) in LAYERS {
        let knot = |i: usize| {
            let t = (i as f64 - 1.0) / SEGMENTS as f64;
            let a = 2.0 * PI * cycles * t + phase;
            let wave = (a.sin() + 0.35 * (2.3 * a + 1.7 * phase).sin()) / 1.35;
            (left + span * t, h * (base + swing * wave))
        };
        let start = knot(1);
        let (mut top, mut low) = (start.1, start.1);
        cr.new_path();
        cr.move_to(start.0, start.1);
        for s in 0..SEGMENTS {
            let (p0, p1, p2, p3) = (knot(s), knot(s + 1), knot(s + 2), knot(s + 3));
            let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
            let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);
            cr.curve_to(c1.0, c1.1, c2.0, c2.1, p2.0, p2.1);
            for y in [c1.1, c2.1, p2.1] {
                (top, low) = (top.min(y), low.max(y));
            }
        }
        cr.line_to(knot(SEGMENTS + 1).0, h);
        cr.line_to(start.0, h);
        cr.close_path();
        cr.set_source(gradient((0.0, top, 0.0, low + h * 0.06), &[(0.0, lit), (1.0, body)]))?;
        cr.fill()?;
    }
    cr.set_source_rgba(r, g, b, SCRIM);
    cr.paint()
}

#[cfg(test)]
mod tests {
    use super::super::model::Wallpaper;
    use super::super::wallpaper::paint;

    fn at(p: &crate::design::backdrop::Pixels, x: usize, y: usize) -> [u8; 3] {
        p.rgba[(y * p.w + x) * 4..][..3].try_into().expect("a pixel")
    }

    fn near(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
    }

    #[test]
    fn it_is_the_companions_first_picture() {
        let p = paint(None, 640, 360).expect("painted");
        // Above every crest: the base. At the bottom: the lowest band's body below the scrim.
        assert!(near(at(&p, 320, 10), [0x0C, 0x0C, 0x0E]));
        assert!(near(at(&p, 320, 355), [0x11, 0x11, 0x13]), "{:?}", at(&p, 320, 355));
        // Nothing is brighter than a lit crest.
        assert!(p.rgba.as_chunks::<4>().0.iter().all(|c| c[0] <= 0x21 && c[2] <= 0x26 && c[0] >= 0x0B));
        assert!(p.rgba.as_chunks::<4>().0.iter().any(|c| c[0] >= 0x1D));
        assert!(paint(None, 0, 10).is_none());
    }

    /// The same points as in `DesktopPictureTest.kt`.
    #[test]
    fn it_is_the_companions_picture() {
        let p = paint(Some(Wallpaper::Blue), 1200, 800).expect("painted");
        assert!(near(at(&p, 0, 0), [0x0E, 0x22, 0x38]), "sky {:?}", at(&p, 0, 0));
        assert!(near(at(&p, 1199, 799), [0x08, 0x16, 0x26]), "front {:?}", at(&p, 1199, 799));
        assert!(at(&p, 1190, 200)[0] > 0x40, "the light on the back wave {:?}", at(&p, 1190, 200));
        // It covers a wide desktop and keeps its shape: the middle stays the middle.
        let wide = paint(Some(Wallpaper::Blue), 1200, 400).expect("painted");
        assert!(near(at(&wide, 300, 200), at(&p, 300, 400)));
    }
}
