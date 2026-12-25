//! The playing picture's colours behind a whole window, as on the Mac (`AmbientBackground.swift`): very soft, held to
//! a brightness that keeps text readable, cross-faded from one track to the next and slowly drifting.
//!
//! [`super::ambient::AmbientLayer`] paints it over its own plane in both looks. While it shows, the Pixel look's
//! cards let it through ([`super::tokens::LensTokens::over_picture`]) and glass refracts it instead of the wallpaper.

use super::backdrop::{box_blur, downscale, fit_within, Backdrop, LumaGrid, Pixels};
use super::{ambient, material, motion};
use crate::theme::color::{linear_to_srgb, srgb_to_linear};
use gtk::{gdk, glib, graphene};
use std::cell::RefCell;
use std::rc::Rc;

/// Longest side of the copy the colours are worked out on, and of the picture made from it.
const SAMPLE: usize = 40;
const SIDE: usize = 240;
/// Relative luminance the dark theme's picture never exceeds, and the light theme's never goes below.
pub const DARK_CEILING: f64 = 0.045;
pub const LIGHT_FLOOR: f64 = 0.72;
const FADE_US: i64 = 1_200_000;
/// One round of the drift.
const DRIFT_US: i64 = 75_000_000;

// MARK: Colours

/// The picture for one theme, made on a worker.
#[derive(Clone)]
pub struct Tone {
    texture: gdk::Texture,
    luma: LumaGrid,
}

/// Both themes' pictures.
#[derive(Clone)]
pub struct Colours {
    dark: Tone,
    light: Tone,
    aspect: f64,
}

impl Colours {
    pub fn new(p: &Pixels) -> Colours {
        let (w, h) = fit_within(p.w, p.h, SAMPLE, SAMPLE);
        let small = downscale(p, w, h);
        let tone = |dark| {
            let soft = softened(&small, dark);
            Tone { texture: soft.texture(), luma: LumaGrid::from_pixels(&soft) }
        };
        Colours { dark: tone(true), light: tone(false), aspect: p.w as f64 / p.h.max(1) as f64 }
    }
}

/// Very soft, a little richer, and held to the theme's brightness.
fn softened(small: &Pixels, dark: bool) -> Pixels {
    let mut p = small.clone();
    box_blur(&mut p, (small.w / 5).max(1), 3);
    for px in p.rgba.as_chunks_mut::<4>().0 {
        let c = held(enriched([px[0], px[1], px[2]].map(|v| f64::from(v) / 255.0)), dark);
        for (v, c) in px.iter_mut().zip(c) {
            *v = (c * 255.0).round() as u8;
        }
    }
    // Large and smooth here, once, so the screen only has to stretch it a little.
    let mut out = enlarged(&p, SIDE);
    box_blur(&mut out, SIDE / SAMPLE / 2, 2);
    out
}

fn enriched(c: [f64; 3]) -> [f64; 3] {
    let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    c.map(|v| (grey + (v - grey) * 1.3).clamp(0.0, 1.0))
}

/// Scales towards black or white in linear light, which keeps the hue.
fn held(c: [f64; 3], dark: bool) -> [f64; 3] {
    let line = c.map(srgb_to_linear);
    let l = 0.2126 * line[0] + 0.7152 * line[1] + 0.0722 * line[2];
    if dark && l > DARK_CEILING {
        line.map(|v| linear_to_srgb(v * DARK_CEILING / l))
    } else if !dark && l < LIGHT_FLOOR {
        let t = (LIGHT_FLOOR - l) / (1.0 - l);
        line.map(|v| linear_to_srgb(v + (1.0 - v) * t))
    } else {
        c
    }
}

/// `p` with its longest side at `side`, blended between its pixels.
fn enlarged(p: &Pixels, side: usize) -> Pixels {
    let long = p.w.max(p.h).max(1);
    let (w, h) = ((p.w * side / long).max(1), (p.h * side / long).max(1));
    let mut out = Pixels::new(w, h);
    let place = |i: usize, n: usize, of: usize| {
        let at = ((i as f64 + 0.5) / n as f64 * of as f64 - 0.5).clamp(0.0, (of - 1) as f64);
        let low = at.floor() as usize;
        (low, (low + 1).min(of - 1), at - low as f64)
    };
    for y in 0..h {
        let (y0, y1, fy) = place(y, h, p.h);
        for x in 0..w {
            let (x0, x1, fx) = place(x, w, p.w);
            let i = (y * w + x) * 4;
            for k in 0..3 {
                let at = |x: usize, y: usize| f64::from(p.rgba[(y * p.w + x) * 4 + k]);
                let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
                let low = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
                out.rgba[i + k] = (top * (1.0 - fy) + low * fy).round() as u8;
            }
        }
    }
    out
}

// MARK: What shows

struct Picture {
    dark: Rc<Backdrop>,
    light: Rc<Backdrop>,
}

impl Picture {
    fn new(c: Colours) -> Picture {
        let side = |t: Tone| {
            Rc::new(Backdrop {
                sharp: t.texture.clone(),
                soft: t.texture.clone(),
                frost: t.texture,
                luma: t.luma,
                aspect: c.aspect,
                wallpaper: true,
            })
        };
        Picture { dark: side(c.dark), light: side(c.light) }
    }

    fn side(&self) -> &Rc<Backdrop> {
        if material::lens().is_dark { &self.dark } else { &self.light }
    }
}

#[derive(Clone, Copy)]
struct Fade {
    from: f32,
    to: f32,
    since: i64,
}

impl Fade {
    fn progress(&self, now: i64) -> f32 {
        ((now - self.since) as f32 / FADE_US as f32).clamp(0.0, 1.0)
    }

    fn at(&self, now: i64) -> f32 {
        let t = self.progress(now);
        self.from + (self.to - self.from) * t * t * (3.0 - 2.0 * t)
    }

    fn is_over(&self, now: i64) -> bool {
        self.from == self.to || self.progress(now) >= 1.0
    }
}

/// One layer per picture, more only during a cross-fade, and a fade over all of them. Every fade starts from what is
/// on screen, so a skip or a pause in the middle of one never jumps.
struct Stage<P> {
    layers: Vec<(Rc<P>, Fade)>,
    all: Fade,
    shown: bool,
}

impl<P> Stage<P> {
    const fn new() -> Stage<P> {
        Stage { layers: Vec::new(), all: Fade { from: 0.0, to: 0.0, since: 0 }, shown: false }
    }

    fn show(&mut self, picture: Option<Rc<P>>, now: i64, animated: bool) {
        self.settle(now);
        let since = if animated { now } else { now - FADE_US };
        let to = if picture.is_some() { 1.0 } else { 0.0 };
        self.all = Fade { from: self.all.at(now), to, since };
        self.shown = picture.is_some();
        // The same picture again, in the middle of its fade-out: only the fade turns round.
        if let Some(p) = picture.filter(|p| self.layers.last().is_none_or(|(top, _)| !Rc::ptr_eq(top, p))) {
            let from = if self.layers.is_empty() { 1.0 } else { 0.0 };
            self.layers.push((p, Fade { from, to: 1.0, since }));
        }
        self.settle(now);
    }

    /// Lets go of what no longer shows; whether anything still fades.
    fn settle(&mut self, now: i64) -> bool {
        if !self.shown && self.all.is_over(now) {
            self.layers.clear();
        }
        if let Some(top) = self.layers.iter().rposition(|(_, f)| f.is_over(now)) {
            self.layers.drain(..top);
        }
        !self.all.is_over(now) || self.layers.iter().any(|(_, f)| !f.is_over(now))
    }
}

thread_local! {
    static STAGE: RefCell<Stage<Picture>> = const { RefCell::new(Stage::new()) };
    static GRAIN: RefCell<Option<gdk::Texture>> = const { RefCell::new(None) };
}

/// Shows a picture behind every window, or fades out to the theme's own surface.
pub fn show(colours: Option<Colours>) {
    if colours.is_none() && !is_shown() {
        return;
    }
    let next = colours.map(|c| Rc::new(Picture::new(c)));
    STAGE.with_borrow_mut(|s| s.show(next, glib::monotonic_time(), motion::enabled_globally()));
    if let Some(s) = super::store() {
        s.refresh();
    }
    ambient::redraw_everything();
    ambient::picture_changed();
}

/// Whether a picture is behind the windows (a fading one is already gone).
pub fn is_shown() -> bool {
    STAGE.with_borrow(|s| s.shown)
}

/// What glass refracts instead of the wallpaper.
pub(super) fn backdrop() -> Option<Rc<Backdrop>> {
    STAGE.with_borrow(|s| s.layers.last().filter(|_| s.shown).map(|(p, _)| Rc::clone(p.side())))
}

/// Whether there is anything to draw, and whether it still fades.
pub(super) fn state(now: i64) -> (bool, bool) {
    STAGE.with_borrow_mut(|s| {
        let fades = s.settle(now);
        (!s.layers.is_empty(), fades)
    })
}

/// Paints the picture and its grain over the plane of a `w` x `h` window.
pub(super) fn paint(snap: &gtk::Snapshot, w: f32, h: f32, drifts: bool) {
    use gtk::prelude::*;
    let now = glib::monotonic_time();
    if !state(now).0 {
        return;
    }
    let bounds = graphene::Rect::new(0.0, 0.0, w, h);
    let (scale, x, y) = if drifts { drift(now, w, h) } else { (1.0, 0.0, 0.0) };
    STAGE.with_borrow(|s| {
        snap.push_opacity(f64::from(s.all.at(now)));
        for (p, fade) in &s.layers {
            let b = p.side();
            let c = super::backdrop::cover_rect(b.aspect, f64::from(w), f64::from(h));
            let (cw, ch) = (c.w as f32 * scale, c.h as f32 * scale);
            let at = graphene::Rect::new((w - cw) / 2.0 + x, (h - ch) / 2.0 + y, cw, ch);
            snap.push_opacity(f64::from(fade.at(now)));
            snap.append_scaled_texture(&b.frost, gtk::gsk::ScalingFilter::Linear, &at);
            snap.pop();
        }
        let grain = GRAIN.with_borrow_mut(|g| g.get_or_insert_with(grain).clone());
        // Half a point per dot.
        let tile = graphene::Rect::new(0.0, 0.0, GRAIN_SIDE as f32 / 2.0, GRAIN_SIDE as f32 / 2.0);
        snap.push_repeat(&bounds, Some(&tile));
        snap.append_texture(&grain, &tile);
        snap.pop();
        snap.pop();
    });
}

/// Scale and offset of the drift: about two points a second. Never so far that an edge of the picture shows.
fn drift(now: i64, w: f32, h: f32) -> (f32, f32, f32) {
    const POSES: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [1.14, 36.0, -20.0], [1.18, -30.0, 26.0]];
    let at = now.rem_euclid(DRIFT_US) as f32 / DRIFT_US as f32 * POSES.len() as f32;
    let (i, t) = (at as usize % POSES.len(), at.fract());
    let pose = |k: usize| POSES[(i + k + POSES.len() - 1) % POSES.len()];
    let [a, b, c, d] = [0, 1, 2, 3].map(pose);
    let [scale, x, y] = [0, 1, 2].map(|k| {
        // Through every pose without a stop.
        let (a, b, c, d) = (a[k], b[k], c[k], d[k]);
        b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
    });
    let scale = scale.max(1.0);
    let room = |side: f32| (scale - 1.0) / 2.0 * side;
    (scale, x.clamp(-room(w), room(w)), y.clamp(-room(h), room(h)))
}

const GRAIN_SIDE: usize = 128;

/// A fine, still grain. The soft pictures span only a few of the screen's brightness steps across a whole window,
/// which shows as wide bands without it.
fn grain() -> gdk::Texture {
    use gtk::prelude::*;
    let mut seed: u32 = 0x9E37_79B9;
    let mut bytes = Vec::with_capacity(GRAIN_SIDE * GRAIN_SIDE * 4);
    for _ in 0..GRAIN_SIDE * GRAIN_SIDE {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        // Black or white at up to 2 percent, premultiplied.
        let alpha = ((seed >> 8) % 6) as u8;
        let value = if seed & 1 == 0 { 0 } else { alpha };
        bytes.extend([value, value, value, alpha]);
    }
    let side = GRAIN_SIDE as i32;
    let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
    gdk::MemoryTexture::new(side, side, format, &glib::Bytes::from_owned(bytes), GRAIN_SIDE * 4).upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: usize, h: usize, color: impl Fn(usize, usize) -> [u8; 3]) -> Pixels {
        let mut p = Pixels::new(w, h);
        for (i, px) in p.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[..3].copy_from_slice(&color(i % w, i / w));
        }
        p
    }

    fn luminances(p: &Pixels) -> impl Iterator<Item = f64> + '_ {
        p.rgba.as_chunks::<4>().0.iter().map(|px| {
            let [r, g, b] = [px[0], px[1], px[2]].map(|c| f64::from(c) / 255.0);
            crate::theme::color::Rgb::new(r, g, b).luminance()
        })
    }

    #[test]
    fn text_stays_readable_over_any_picture() {
        let pictures = [
            picture(40, 40, |_, _| [255; 3]),
            picture(40, 40, |_, _| [0; 3]),
            picture(40, 23, |x, _| if x < 20 { [255, 230, 0] } else { [0, 40, 255] }),
            picture(23, 40, |_, y| if y % 2 == 0 { [255, 0, 0] } else { [0, 255, 255] }),
            picture(40, 1, |x, _| [(x * 6) as u8, 200, 90]),
        ];
        for p in &pictures {
            let (dark, light) = (softened(p, true), softened(p, false));
            assert_eq!(dark.w.max(dark.h), SIDE);
            assert!(luminances(&dark).all(|l| l <= DARK_CEILING + 0.003));
            assert!(luminances(&light).all(|l| l >= LIGHT_FLOOR - 0.02));
        }
    }

    #[test]
    fn a_red_picture_stays_red() {
        for dark in [true, false] {
            let p = softened(&picture(40, 40, |_, _| [200, 30, 30]), dark);
            assert!(p.rgba[0] > p.rgba[1] + 20, "{dark} {:?}", &p.rgba[..3]);
        }
    }

    fn alphas(s: &Stage<u8>, now: i64) -> Vec<(u8, f32)> {
        s.layers.iter().map(|(p, f)| (**p, f.at(now))).collect()
    }

    #[test]
    fn the_first_picture_fades_in_and_the_next_one_over_it() {
        let mut s = Stage::new();
        s.show(Some(Rc::new(1)), 0, true);
        assert_eq!((s.all.at(0), alphas(&s, 0)), (0.0, vec![(1, 1.0)]));
        assert!(s.settle(FADE_US / 2));
        assert!((s.all.at(FADE_US / 2) - 0.5).abs() < 1e-3);
        assert!(!s.settle(FADE_US));
        s.show(Some(Rc::new(2)), FADE_US * 2, true);
        assert_eq!(alphas(&s, FADE_US * 2), vec![(1, 1.0), (2, 0.0)]);
        assert_eq!(s.all.at(FADE_US * 2), 1.0);
        assert!(!s.settle(FADE_US * 3));
        assert_eq!(alphas(&s, FADE_US * 3), vec![(2, 1.0)]);
    }

    #[test]
    fn a_pause_in_the_middle_of_a_fade_turns_it_round() {
        let mut s = Stage::new();
        let p = Rc::new(1);
        s.show(Some(Rc::clone(&p)), 0, true);
        s.show(None, FADE_US / 2, true);
        assert!((s.all.at(FADE_US / 2) - 0.5).abs() < 1e-3 && !s.shown);
        s.show(Some(p), FADE_US * 3 / 4, true);
        assert_eq!(s.layers.len(), 1);
        assert!(!s.settle(FADE_US * 2));
        assert_eq!(s.all.at(FADE_US * 2), 1.0);
        s.show(None, FADE_US * 2, true);
        s.settle(FADE_US * 3);
        assert!(s.layers.is_empty());
    }

    #[test]
    fn without_animations_it_is_there_at_once() {
        let mut s = Stage::new();
        s.show(Some(Rc::new(1)), 5, false);
        assert_eq!((s.all.at(5), s.settle(5)), (1.0, false));
        s.show(Some(Rc::new(2)), 6, false);
        assert_eq!(alphas(&s, 6), vec![(2, 1.0)]);
        s.show(None, 7, false);
        assert!(s.layers.is_empty());
    }

    #[test]
    fn the_drift_never_shows_an_edge_or_jumps() {
        for (w, h) in [(1100.0, 760.0), (360.0, 294.0)] {
            let mut last = drift(0, w, h);
            for step in 1..=750 {
                let (s, x, y) = drift(DRIFT_US / 750 * step, w, h);
                assert!((1.0..1.25).contains(&s));
                assert!(x.abs() <= (s - 1.0) / 2.0 * w + 1e-3 && y.abs() <= (s - 1.0) / 2.0 * h + 1e-3);
                assert!((x - last.1).abs() < 1.0 && (y - last.2).abs() < 1.0 && (s - last.0).abs() < 0.01);
                last = (s, x, y);
            }
        }
    }
}
