//! The picture of what plays: where it lies on the card, its soft copy, and how dark the fade under the text must
//! be (the Mac's `Helpers/NowPlayingArt.swift`, tested with the same cases). In memory only.

use crate::design::backdrop::{box_blur, downscale, fit_within, LumaGrid, Pixels};
use crate::design::picture::Colours;
use crate::theme::color::linear_to_srgb;
use crate::theme::seed::Seed;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::sync::atomic::{AtomicU64, Ordering};

/// Longest side of the copy the text's contrast is measured on. In a smaller one thin lettering has already
/// faded into grey.
const DETAIL: usize = 256;
/// Of the copy that is blurred.
const SOFT: usize = 96;
/// Of the sharp picture.
const SHARP: usize = 1200;

#[derive(Clone)]
pub struct Art {
    /// Tells one picture from the next.
    pub id: u64,
    pub sharp: gdk::Texture,
    pub soft: gdk::Texture,
    /// Black opacity that keeps white text readable over this picture.
    pub scrim: f64,
    pub aspect: f64,
    /// For behind the whole app.
    pub ambient: Colours,
    /// The colour the theme follows; `None` when the picture has none.
    pub seed: Option<Seed>,
}

impl Art {
    pub fn decode(jpeg: Vec<u8>) -> Option<Art> {
        let t = gdk::Texture::from_bytes(&glib::Bytes::from_owned(jpeg)).ok()?;
        let (w, h) = (usize::try_from(t.width()).ok()?, usize::try_from(t.height()).ok()?);
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            return None;
        }
        let mut dl = gdk::TextureDownloader::new(&t);
        dl.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = dl.download_bytes();
        let mut px = Pixels::new(w, h);
        for (y, row) in px.rgba.chunks_exact_mut(w * 4).enumerate() {
            row.copy_from_slice(bytes.get(y * stride..y * stride + w * 4)?);
        }
        for p in px.rgba.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        Some(Art::new(&px))
    }

    pub fn new(px: &Pixels) -> Art {
        let within = |side| {
            let (w, h) = fit_within(px.w, px.h, side, side);
            downscale(px, w, h)
        };
        let sharp = if px.w.max(px.h) > SHARP { within(SHARP).texture() } else { px.texture() };
        let detail = within(DETAIL);
        let mut soft = downscale(&detail, detail.w * SOFT / DETAIL, detail.h * SOFT / DETAIL);
        let radius = (soft.w / 10).max(1);
        box_blur(&mut soft, radius, 2);
        // The text lies on the sharp picture in one place and on its soft copy in another.
        let brightest = text_luminance(&detail).max(LumaGrid::from_pixels(&soft).max());
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Art {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            sharp,
            soft: soft.texture(),
            scrim: scrim(brightest),
            aspect: px.w as f64 / px.h.max(1) as f64,
            ambient: Colours::new(&detail),
            seed: Seed::from_pixels(&detail),
        }
    }
}

/// The brightest place text may cross, from a quarter of the height down. Each block counts with its 90th
/// percentile, so thin lines and lettering count but a stray dot does not.
fn text_luminance(p: &Pixels) -> f64 {
    const BLOCK: usize = 16;
    let mut brightest = 0f64;
    for y0 in (p.h / 4..p.h).step_by(BLOCK) {
        for x0 in (0..p.w).step_by(BLOCK) {
            let mut v: Vec<f64> = Vec::with_capacity(BLOCK * BLOCK);
            for y in y0..(y0 + BLOCK).min(p.h) {
                v.extend((x0..(x0 + BLOCK).min(p.w)).map(|x| luminance(p, x, y)));
            }
            v.sort_by(f64::total_cmp);
            brightest = brightest.max(v[(v.len() - 1) * 9 / 10]);
        }
    }
    brightest
}

fn luminance(p: &Pixels, x: usize, y: usize) -> f64 {
    let i = (y * p.w + x) * 4;
    let c = |k: usize| f64::from(p.rgba[i + k]) / 255.0;
    crate::theme::color::Rgb::new(c(0), c(1), c(2)).luminance()
}

/// Keeps white text at 4.5:1 or better over a picture whose brightest parts have luminance `brightest`.
pub fn scrim(brightest: f64) -> f64 {
    // Luminance 0.183 gives 4.5:1 against white; that is sRGB 0.466.
    let value = linear_to_srgb(brightest.clamp(0.0, 1.0));
    let needed = if value > 0.0 { 1.0 - 0.466 / value } else { 0.0 };
    (needed + 0.06).clamp(0.34, 0.9)
}

/// The sharp picture on a card. A soft copy fills the rest, so the card has no empty part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub width: f64,
    pub height: f64,
    /// Length of the fade into the soft copy; 0 when the picture fills the card.
    pub fade: f64,
}

impl Placement {
    /// The picture may grow past its natural fit by this much, cropping at most a third.
    const ZOOM: f64 = 1.45;

    /// On a tall card across its top, else at full height at the right.
    pub fn new(width: f64, height: f64, aspect: f64, tall: bool) -> Placement {
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect.clamp(0.2, 5.0) } else { 1.0 };
        let (along, natural) = if tall { (height, width / aspect) } else { (width, height * aspect) };
        let wanted = natural * Self::ZOOM;
        let length = if wanted >= along * 0.96 { along } else { wanted };
        Placement {
            width: if tall { width } else { length },
            height: if tall { length } else { height },
            fade: if length < along { length * 0.45 } else { 0.0 },
        }
    }
}

#[cfg(test)]
mod tests {
    //! The cases of `NowPlayingArtTests.swift`.
    use super::*;
    use crate::theme::color::Rgb;

    type Rgb8 = [u8; 3];
    const WHITE: Rgb8 = [255; 3];
    const BLACK: Rgb8 = [0; 3];

    fn picture(w: usize, h: usize, color: impl Fn(usize, usize) -> Rgb8) -> Pixels {
        let mut p = Pixels::new(w, h);
        for (i, px) in p.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[..3].copy_from_slice(&color(i % w, i / w));
        }
        p
    }

    #[test]
    fn large_but_never_cropped_by_more_than_a_third() {
        for (w, h, tall) in [(1064.0, 252.0, false), (410.0, 534.0, true)] {
            for aspect in [1.0, 16.0 / 9.0, 4.0 / 3.0, 0.7] {
                let p = Placement::new(w, h, aspect, tall);
                assert!(p.width <= w && p.height <= h);
                assert_eq!(if tall { p.width } else { p.height }, if tall { w } else { h });
                let shown = p.width / p.height;
                assert!(shown.min(aspect) / shown.max(aspect) >= 0.66, "{aspect} {tall}");
            }
        }
    }

    #[test]
    fn a_picture_that_nearly_fills_the_card_fills_it() {
        let p = Placement::new(420.0, 440.0, 1.0, true);
        assert_eq!((p.height, p.fade), (440.0, 0.0));
        let wide = Placement::new(1064.0, 252.0, 1.0, false);
        assert!(wide.width < 1064.0 && wide.fade > 0.0);
    }

    #[test]
    fn odd_sizes_do_not_break_it() {
        for aspect in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let p = Placement::new(400.0, 300.0, aspect, true);
            assert!(p.width > 0.0 && p.height > 0.0 && p.width.is_finite() && p.height.is_finite());
        }
        let empty = Placement::new(0.0, 0.0, 1.0, true);
        assert_eq!((empty.width, empty.height), (0.0, 0.0));
    }

    #[test]
    fn white_text_is_readable_on_every_picture() {
        let hard: [(&str, Pixels); 8] = [
            ("white", picture(16, 9, |_, _| WHITE)),
            ("black", picture(16, 9, |_, _| BLACK)),
            ("checks", picture(16, 9, |x, y| if (x + y) % 2 == 0 { WHITE } else { BLACK })),
            ("yellow", picture(16, 9, |_, _| [255, 235, 0])),
            ("cyan", picture(16, 9, |_, _| [0, 255, 255])),
            ("blue", picture(16, 9, |_, _| [0, 0, 255])),
            ("red", picture(16, 9, |_, _| [230, 13, 13])),
            ("stripes", picture(16, 9, |x, _| if x < 8 { [255, 128, 26] } else { [26, 51, 153] })),
        ];
        for (name, p) in hard {
            let light = 1.0 - scrim(LumaGrid::from_pixels(&p).max());
            for px in p.rgba.as_chunks::<4>().0 {
                let [r, g, b] = [px[0], px[1], px[2]].map(|c| f64::from(c) / 255.0 * light);
                assert!(Rgb::WHITE.contrast(Rgb::new(r, g, b)) >= 4.5, "{name}");
            }
        }
    }

    /// Thin white lines or lettering on black: averaged away in a small copy, still under the title.
    #[test]
    fn thin_bright_lines_count() {
        for line in [2, 3, 4] {
            let cover = picture(256, 256, |_, y| if y % 16 < line { WHITE } else { BLACK });
            assert!(text_luminance(&cover) > 0.99, "{line}");
        }
    }

    #[test]
    fn bright_parts_away_from_the_text_do_not() {
        assert!(text_luminance(&picture(256, 256, |_, y| if y < 48 { WHITE } else { [26; 3] })) < 0.05);
        assert!(text_luminance(&picture(256, 256, |x, y| if x % 16 == 0 && y % 16 == 0 { WHITE } else { BLACK })) < 0.05);
        // Smaller than one block still gives an answer.
        assert!(text_luminance(&picture(3, 2, |_, _| WHITE)) > 0.99);
        assert!(scrim(0.02) < scrim(1.0) && scrim(1.0) < 0.75);
    }

    #[test]
    fn a_very_flat_picture_still_has_a_soft_copy() {
        let a = Art::new(&picture(600, 3, |_, _| WHITE));
        assert!(a.soft.width() > 0 && a.soft.height() > 0);
        assert!(a.scrim > 0.5);
    }
}
