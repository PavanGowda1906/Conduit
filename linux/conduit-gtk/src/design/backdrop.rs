//! The Lens BACKDROP: the image every glass surface refracts.
//!
//! Source, in order: `$CONDUIT_WALLPAPER` (a path, or `none`), then the user's real wallpaper
//! when a read-only lookup finds it (Caelestia `wallpaper/path.txt`, `swww query`,
//! `hyprpaper.conf`, GNOME `org.gnome.desktop.background`, KDE Plasma's applets file), else a
//! procedural night scene in the accent hue (sky light field, layered ridgelines, fine grain; no
//! gradient blobs). Discovery and decoding run on a worker thread ([`gio::spawn_blocking`]);
//! nothing here touches the phone, the network or logs a path.
//!
//! One decode produces four cached products, each built once per source (the window size only
//! changes how they are mapped, see [`cover_rect`]):
//!
//! * `sharp`: the source, area-downscaled to at most 1920 px wide (lensing rings sample it);
//! * `soft`: half size with a ~2 px box blur (the clear glass centre: "low blur, refraction does
//!   the work");
//! * `frost`: 1/8 size, heavily blurred (the window plane behind the content);
//! * [`LumaGrid`]: summed-area tables of luminance and luminance² on a ~120 px grid, so every
//!   glass surface reads the mean and spread of what is under it in O(1) (adaptive tint).

use gtk::{gdk, gio, glib};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Override: an absolute image path, or `none` for the procedural scene.
pub const ENV_WALLPAPER: &str = "CONDUIT_WALLPAPER";
/// Largest wallpaper file we decode.
const MAX_FILE_BYTES: u64 = 96 * 1024 * 1024;
/// Largest side of the `sharp` product.
const SHARP_MAX_W: usize = 1920;
const SHARP_MAX_H: usize = 1200;
/// Procedural scene size (16:10; cover-fit to any window).
const SCENE_W: usize = 1600;
const SCENE_H: usize = 1000;
/// Image extensions the loader accepts.
const IMAGE_EXTS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "tif", "tiff", "jxl", "avif"];

// MARK: Pixels

/// An opaque RGBA8 image (alpha is always 255).
#[derive(Debug, Clone, PartialEq)]
pub struct Pixels {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

impl Pixels {
    pub fn new(w: usize, h: usize) -> Pixels {
        let mut rgba = vec![0u8; w * h * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Pixels { w, h, rgba }
    }

    fn get(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.w + x) * 4;
        [
            f32::from(self.rgba[i]),
            f32::from(self.rgba[i + 1]),
            f32::from(self.rgba[i + 2]),
        ]
    }

    fn put(&mut self, x: usize, y: usize, c: [f32; 3]) {
        let i = (y * self.w + x) * 4;
        for k in 0..3 {
            self.rgba[i + k] = c[k].round().clamp(0.0, 255.0) as u8;
        }
        self.rgba[i + 3] = 255;
    }

    /// An immutable GDK texture of these pixels.
    pub fn texture(&self) -> gdk::Texture {
        let bytes = glib::Bytes::from(&self.rgba[..]);
        gdk::MemoryTexture::new(
            i32::try_from(self.w).unwrap_or(1),
            i32::try_from(self.h).unwrap_or(1),
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            self.w * 4,
        )
        .upcast()
    }
}

use gtk::prelude::*;

/// Area-average downscale to `nw` x `nh` (each target pixel averages its source block).
pub fn downscale(src: &Pixels, nw: usize, nh: usize) -> Pixels {
    let nw = nw.clamp(1, src.w.max(1));
    let nh = nh.clamp(1, src.h.max(1));
    let mut out = Pixels::new(nw, nh);
    if src.w == 0 || src.h == 0 {
        return out;
    }
    for ty in 0..nh {
        let y0 = ty * src.h / nh;
        let y1 = ((ty + 1) * src.h / nh).max(y0 + 1).min(src.h);
        for tx in 0..nw {
            let x0 = tx * src.w / nw;
            let x1 = ((tx + 1) * src.w / nw).max(x0 + 1).min(src.w);
            let mut acc = [0f32; 3];
            for y in y0..y1 {
                for x in x0..x1 {
                    let c = src.get(x, y);
                    acc[0] += c[0];
                    acc[1] += c[1];
                    acc[2] += c[2];
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            out.put(tx, ty, [acc[0] / n, acc[1] / n, acc[2] / n]);
        }
    }
    out
}

/// Fits `w` x `h` inside `max_w` x `max_h` keeping the aspect ratio (never upscales).
pub fn fit_within(w: usize, h: usize, max_w: usize, max_h: usize) -> (usize, usize) {
    if w <= max_w && h <= max_h {
        return (w.max(1), h.max(1));
    }
    let s = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    (
        ((w as f64 * s).round() as usize).max(1),
        ((h as f64 * s).round() as usize).max(1),
    )
}

/// Separable box blur, `passes` times (three passes approximate a Gaussian). Edges clamp.
pub fn box_blur(img: &mut Pixels, radius: usize, passes: usize) {
    if radius == 0 || img.w == 0 || img.h == 0 {
        return;
    }
    let (w, h) = (img.w, img.h);
    let mut line: Vec<[f32; 3]> = Vec::with_capacity(w.max(h));
    for _ in 0..passes {
        for y in 0..h {
            line.clear();
            line.extend((0..w).map(|x| img.get(x, y)));
            blur_line(&line, radius, |x, c| img.put(x, y, c));
        }
        for x in 0..w {
            line.clear();
            line.extend((0..h).map(|y| img.get(x, y)));
            blur_line(&line, radius, |y, c| img.put(x, y, c));
        }
    }
}

fn blur_line(line: &[[f32; 3]], r: usize, mut put: impl FnMut(usize, [f32; 3])) {
    let n = line.len();
    if n == 0 {
        return;
    }
    let at = |i: isize| line[i.clamp(0, n as isize - 1) as usize];
    let ri = r as isize;
    let mut acc = [0f32; 3];
    for i in -ri..=ri {
        let c = at(i);
        for k in 0..3 {
            acc[k] += c[k];
        }
    }
    let d = (2 * r + 1) as f32;
    for i in 0..n {
        put(i, [acc[0] / d, acc[1] / d, acc[2] / d]);
        let add = at(i as isize + ri + 1);
        let sub = at(i as isize - ri);
        for k in 0..3 {
            acc[k] += add[k] - sub[k];
        }
    }
}

/// Saturation and brightness in sRGB space (`s` 1 = unchanged). Used to bake the frost plane.
pub fn grade(img: &mut Pixels, saturation: f32, brightness: f32) {
    for px in img.rgba.as_chunks_mut::<4>().0 {
        let c = [f32::from(px[0]), f32::from(px[1]), f32::from(px[2])];
        let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for k in 0..3 {
            px[k] = ((l + (c[k] - l) * saturation) * brightness).round().clamp(0.0, 255.0) as u8;
        }
    }
}

fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

// MARK: Luminance statistics

/// Summed-area tables of relative luminance on a coarse grid; [`LumaGrid::stats`] answers
/// "how bright, and how busy, is the backdrop under this rectangle" in O(1).
#[derive(Debug, Clone, PartialEq)]
pub struct LumaGrid {
    pub w: usize,
    pub h: usize,
    sat: Vec<f64>,
    sat2: Vec<f64>,
    max: f64,
}

impl LumaGrid {
    pub fn from_pixels(p: &Pixels) -> LumaGrid {
        let (w, h) = (p.w, p.h);
        let mut sat = vec![0.0; (w + 1) * (h + 1)];
        let mut sat2 = vec![0.0; (w + 1) * (h + 1)];
        let mut max: f64 = 0.0;
        for y in 0..h {
            let mut row = 0.0;
            let mut row2 = 0.0;
            for x in 0..w {
                let c = p.get(x, y);
                let l = 0.2126 * srgb_to_linear(f64::from(c[0]) / 255.0)
                    + 0.7152 * srgb_to_linear(f64::from(c[1]) / 255.0)
                    + 0.0722 * srgb_to_linear(f64::from(c[2]) / 255.0);
                max = max.max(l);
                row += l;
                row2 += l * l;
                let i = (y + 1) * (w + 1) + (x + 1);
                sat[i] = sat[i - (w + 1)] + row;
                sat2[i] = sat2[i - (w + 1)] + row2;
            }
        }
        LumaGrid { w, h, sat, sat2, max }
    }

    /// The brightest grid cell's luminance (the frost plane's honest worst case).
    pub fn max(&self) -> f64 {
        if self.w == 0 { 0.2 } else { self.max }
    }

    /// Mean and standard deviation of luminance over a rectangle in normalised image
    /// coordinates (`0..1`, clamped). An empty or missing grid reads as mid-grey.
    pub fn stats(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> (f64, f64) {
        if self.w == 0 || self.h == 0 {
            return (0.2, 0.0);
        }
        let cx = |v: f64| ((v.clamp(0.0, 1.0) * self.w as f64).round() as usize).min(self.w);
        let cy = |v: f64| ((v.clamp(0.0, 1.0) * self.h as f64).round() as usize).min(self.h);
        let (mut ax, mut bx) = (cx(x0.min(x1)), cx(x0.max(x1)));
        let (mut ay, mut by) = (cy(y0.min(y1)), cy(y0.max(y1)));
        if bx == ax {
            if bx < self.w {
                bx += 1;
            } else {
                ax -= 1;
            }
        }
        if by == ay {
            if by < self.h {
                by += 1;
            } else {
                ay -= 1;
            }
        }
        let s = |t: &Vec<f64>| {
            let row = self.w + 1;
            t[by * row + bx] - t[ay * row + bx] - t[by * row + ax] + t[ay * row + ax]
        };
        let n = ((bx - ax) * (by - ay)) as f64;
        let mean = s(&self.sat) / n;
        let var = (s(&self.sat2) / n - mean * mean).max(0.0);
        (mean, var.sqrt())
    }
}

// MARK: Geometry

/// A rectangle in widget pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Where an image of aspect `aspect` (w / h) lands when it covers a `w` x `h` area (centred,
/// cropped, never letterboxed).
pub fn cover_rect(aspect: f64, w: f64, h: f64) -> Rect {
    if !(aspect.is_finite() && aspect > 0.0) || w <= 0.0 || h <= 0.0 {
        return Rect { x: 0.0, y: 0.0, w, h };
    }
    let (cw, ch) = if w / h > aspect { (w, w / aspect) } else { (h * aspect, h) };
    Rect {
        x: (w - cw) / 2.0,
        y: (h - ch) / 2.0,
        w: cw,
        h: ch,
    }
}

// MARK: Procedural scene

fn hash(i: i64, seed: u32) -> f32 {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(seed).wrapping_mul(0xD1B5_4A32_D192_ED03);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

fn noise1(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash(i as i64, seed);
    let b = hash(i as i64 + 1, seed);
    a + (b - a) * u
}

/// Fractal value noise in `0..1`.
pub fn fbm(x: f32, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..octaves {
        sum += amp * noise1(x * freq, seed.wrapping_add(o * 101));
        norm += amp;
        amp *= 0.5;
        freq *= 2.03;
    }
    sum / norm
}

fn hsb(h: f64, s: f64, b: f64) -> [f32; 3] {
    let c = crate::theme::color::Rgb::from_hsb(h, s, b);
    [(c.r * 255.0) as f32, (c.g * 255.0) as f32, (c.b * 255.0) as f32]
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Sky top, middle and low colours, the light colour, four ridge colours and grain strength.
type ScenePalette = ([f32; 3], [f32; 3], [f32; 3], [f32; 3], [[f32; 3]; 4], f32);

/// The procedural Lens scene: a low-chroma night (or overcast morning, `dark = false`) in the
/// accent `hue` (`0..1`): sky light field from the upper right, a faint light source, four
/// layered ridgelines with atmospheric perspective and fine film grain (which also dithers the
/// gradients). Deterministic for a given `seed`.
pub fn procedural_scene(w: usize, h: usize, hue: f64, dark: bool, seed: u32) -> Pixels {
    let mut img = Pixels::new(w, h);
    let (wf, hf) = (w as f32, h as f32);
    let (sky_top, sky_mid, sky_low, light, ridges, grain): ScenePalette = if dark {
        (
            hsb(hue, 0.62, 0.085),
            hsb(hue, 0.50, 0.175),
            hsb(hue, 0.52, 0.125),
            hsb(hue, 0.16, 0.92),
            [
                hsb(hue, 0.48, 0.215),
                hsb(hue, 0.50, 0.165),
                hsb(hue, 0.52, 0.112),
                hsb(hue, 0.55, 0.068),
            ],
            5.0,
        )
    } else {
        (
            hsb(hue, 0.16, 0.90),
            hsb(hue, 0.08, 0.97),
            hsb(hue, 0.10, 0.93),
            hsb(hue, 0.04, 1.0),
            [
                hsb(hue, 0.13, 0.86),
                hsb(hue, 0.17, 0.78),
                hsb(hue, 0.21, 0.68),
                hsb(hue, 0.26, 0.56),
            ],
            4.0,
        )
    };
    // Light source (upper right), as in the Lens mockup's desktop.
    let (lx, ly) = (wf * 0.875, hf * 0.145);
    // Ridge baselines (fraction of height) and amplitudes, back to front.
    let layers: [(f32, f32, f32, u32); 4] = [
        (0.60, 0.085, 3.2, 11),
        (0.69, 0.065, 4.1, 23),
        (0.80, 0.045, 2.6, 37),
        (0.89, 0.030, 1.8, 51),
    ];
    let ridge_y: Vec<[f32; 4]> = (0..w)
        .map(|x| {
            let fx = x as f32 / wf;
            let mut out = [0f32; 4];
            for (i, (base, amp, freq, s)) in layers.iter().enumerate() {
                let n = fbm(fx * freq + seed as f32 * 0.37, seed.wrapping_add(*s), 5);
                // Sharpen the noise into peaks for the two distant layers, keep the front soft.
                let shaped = if i < 2 { (n - 0.5) * 2.0 } else { (n - 0.5) * 1.6 };
                out[i] = hf * (base - amp * shaped);
            }
            out
        })
        .collect();
    for y in 0..h {
        let fy = y as f32 / hf;
        #[allow(clippy::needless_range_loop)] // x also drives noise and pixel offsets
        for x in 0..w {
            let fx = x as f32;
            // Sky: vertical field, brightest at ~62% height (city/horizon glow), then the light.
            let mut c = if fy < 0.62 {
                mix3(sky_top, sky_mid, smoothstep(0.0, 0.62, fy))
            } else {
                mix3(sky_mid, sky_low, smoothstep(0.62, 1.0, fy))
            };
            let d = ((fx - lx).powi(2) + (y as f32 - ly).powi(2)).sqrt();
            let glow = (1.0 - d / (hf * 0.95)).max(0.0).powf(2.2) * if dark { 0.16 } else { 0.22 };
            c = mix3(c, light, glow);
            // No hard light disc: the glass rims magnified it into a fixed smudge on every page.
            // Only the soft glow reaches the panels (the rim's specular is drawn by the material).
            // Sparse stars in the upper sky (fine detail for the lens to bend), dark only.
            if dark && fy < 0.55 {
                let hsh = hash((y * w + x) as i64, seed ^ 0x5151);
                if hsh > 0.9985 {
                    let tw = (hsh - 0.9985) / 0.0015;
                    c = mix3(c, light, (0.25 + 0.55 * tw) * (1.0 - fy / 0.55));
                }
            }
            // Ridges with 1px antialiased crests and a faint rim light on each crest.
            let ry = &ridge_y[x];
            for (i, col) in ridges.iter().enumerate() {
                let edge = ry[i];
                let cover = ((y as f32 + 0.5) - edge + 0.5).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let depth = ((y as f32 - edge) / (hf * 0.25)).clamp(0.0, 1.0);
                    let shade = mix3(*col, mix3(*col, sky_top, 0.35), depth * 0.6);
                    let rim = (1.0 - ((y as f32 - edge) / 2.5).clamp(0.0, 1.0)) * if dark { 0.10 } else { 0.18 };
                    let lit = mix3(shade, light, rim);
                    c = mix3(c, lit, cover);
                }
            }
            // Horizon hairline.
            let hz = hf * 0.909;
            let hl = 1.0 - ((y as f32 - hz).abs() / 0.8).clamp(0.0, 1.0);
            c = mix3(c, sky_mid, hl * 0.35);
            // Film grain (also dithers every gradient).
            let g = (hash((y * w + x) as i64, seed ^ 0xA5A5) - 0.5) * grain;
            img.put(x, y, [c[0] + g, c[1] + g, c[2] + g]);
        }
    }
    img
}

// MARK: Wallpaper discovery (read-only, pure parsers)

/// Where the wallpaper path came from (logged without the path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallpaperOrigin {
    Override,
    Caelestia,
    Swww,
    Hyprpaper,
    Gnome,
    Plasma,
}

/// `swww query`: `eDP-1: 1920x1080, scale: 1, currently displaying: image: /path/img.png`.
pub fn parse_swww(out: &str) -> Option<String> {
    out.lines()
        .find_map(|l| l.rfind("image: ").map(|i| l[i + 7..].trim().to_owned()))
        .filter(|p| !p.is_empty())
}

/// `hyprpaper.conf`: `wallpaper = MONITOR,PATH` (first one wins), the block syntax's
/// `path = PATH`, or else the first `preload = PATH`.
pub fn parse_hyprpaper(conf: &str) -> Option<String> {
    let mut preload = None;
    for raw in conf.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "wallpaper" => {
                let p = v.split_once(',').map_or(v, |(_, p)| p).trim();
                if !p.is_empty() {
                    return Some(p.to_owned());
                }
            }
            "path" if !v.is_empty() => return Some(v.to_owned()),
            "preload" if preload.is_none() && !v.is_empty() => preload = Some(v.to_owned()),
            _ => {}
        }
    }
    preload
}

/// GNOME `gsettings get org.gnome.desktop.background picture-uri[-dark]`: `'file:///a%20b.jpg'`.
pub fn parse_gsettings_uri(out: &str) -> Option<String> {
    let v = out.trim().trim_matches('\'').trim_matches('"').trim();
    file_uri_to_path(v)
}

/// KDE Plasma `plasma-org.kde.plasma.desktop-appletsrc`: the first `Image=` under a
/// `[...][Wallpaper][org.kde.image][General]` section.
pub fn parse_plasma(conf: &str) -> Option<String> {
    let mut in_image = false;
    for raw in conf.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_image = line.contains("[Wallpaper][org.kde.image][General]");
            continue;
        }
        if in_image {
            if let Some(v) = line.strip_prefix("Image=") {
                let v = v.trim();
                return file_uri_to_path(v).or_else(|| (!v.is_empty()).then(|| v.to_owned()));
            }
        }
    }
    None
}

/// `file:///x%20y` -> `/x y`; plain absolute paths pass through; anything else is `None`.
pub fn file_uri_to_path(v: &str) -> Option<String> {
    let rest = if let Some(r) = v.strip_prefix("file://") {
        r
    } else if v.starts_with('/') {
        return Some(v.to_owned());
    } else {
        return None;
    };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().filter(|p| p.starts_with('/'))
}

/// `~/x` with `home`.
pub fn expand_home(p: &str, home: Option<&str>) -> String {
    match (p.strip_prefix("~/"), home) {
        (Some(rest), Some(h)) => format!("{}/{rest}", h.trim_end_matches('/')),
        _ => p.to_owned(),
    }
}

/// Environment access for [`discover`] (real or faked in tests).
pub struct DiscoverEnv<'a> {
    pub var: &'a dyn Fn(&str) -> Option<String>,
    pub read: &'a dyn Fn(&Path) -> Option<String>,
    /// Runs a program (argv) with a short timeout and returns its stdout.
    pub run: &'a dyn Fn(&[&str]) -> Option<String>,
    /// Whether a path is a readable image file we accept.
    pub usable: &'a dyn Fn(&Path) -> bool,
    /// The files in a folder; empty for anything else.
    pub list: &'a dyn Fn(&Path) -> Vec<PathBuf>,
}

/// Finds the user's wallpaper, read-only. `Err(())` means "explicitly none" (the override).
pub fn discover(e: &DiscoverEnv) -> Result<Option<(PathBuf, WallpaperOrigin)>, ()> {
    let home = (e.var)("HOME");
    let ok = |p: String, o: WallpaperOrigin| {
        let p = PathBuf::from(expand_home(&p, home.as_deref()));
        (p.is_absolute() && (e.usable)(&p)).then_some((p, o))
    };
    if let Some(v) = (e.var)(ENV_WALLPAPER) {
        let v = v.trim();
        if v.eq_ignore_ascii_case("none") {
            return Err(());
        }
        if let Some(found) = ok(v.to_owned(), WallpaperOrigin::Override) {
            return Ok(Some(found));
        }
    }
    let state = (e.var)("XDG_STATE_HOME")
        .filter(|s| s.starts_with('/'))
        .or_else(|| home.as_ref().map(|h| format!("{h}/.local/state")));
    let config = (e.var)("XDG_CONFIG_HOME")
        .filter(|s| s.starts_with('/'))
        .or_else(|| home.as_ref().map(|h| format!("{h}/.config")));
    if let Some(s) = &state {
        let f = Path::new(s).join("caelestia/wallpaper/path.txt");
        if let Some(found) = (e.read)(&f).and_then(|t| ok(t.trim().to_owned(), WallpaperOrigin::Caelestia)) {
            return Ok(Some(found));
        }
    }
    if let Some(found) = (e.run)(&["swww", "query"])
        .and_then(|o| parse_swww(&o))
        .and_then(|p| ok(p, WallpaperOrigin::Swww))
    {
        return Ok(Some(found));
    }
    if let Some(c) = &config {
        let f = Path::new(c).join("hypr/hyprpaper.conf");
        if let Some(found) = (e.read)(&f)
            .and_then(|t| parse_hyprpaper(&t))
            .and_then(|p| ok(p, WallpaperOrigin::Hyprpaper))
        {
            return Ok(Some(found));
        }
    }
    let desktop = (e.var)("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_lowercase();
    let gnome_like = ["gnome", "ubuntu", "unity", "budgie", "pop"]
        .iter()
        .any(|d| desktop.split(':').any(|p| p == *d));
    if gnome_like {
        // GNOME has a picture for each of its styles.
        let dark = (e.run)(&["gsettings", "get", "org.gnome.desktop.interface", "color-scheme"])
            .is_some_and(|o| o.contains("prefer-dark"));
        let keys = if dark { ["picture-uri-dark", "picture-uri"] } else { ["picture-uri", "picture-uri-dark"] };
        for key in keys {
            if let Some(found) = (e.run)(&["gsettings", "get", "org.gnome.desktop.background", key])
                .and_then(|o| parse_gsettings_uri(&o))
                .and_then(|p| ok(p, WallpaperOrigin::Gnome))
            {
                return Ok(Some(found));
            }
        }
    }
    if desktop.split(':').any(|p| p == "kde") {
        if let Some(found) = config.as_ref().and_then(|c| plasma_picture(e, home.as_deref(), Path::new(c))) {
            return Ok(Some((found, WallpaperOrigin::Plasma)));
        }
    }
    Ok(None)
}

/// Plasma names a picture, a folder with one picture in many sizes, or, for its own wallpapers, only that folder's
/// name. Nothing at all is written while the wallpaper of the global theme shows.
fn plasma_picture(e: &DiscoverEnv, home: Option<&str>, config: &Path) -> Option<PathBuf> {
    let chosen = (e.read)(&config.join("plasma-org.kde.plasma.desktop-appletsrc")).and_then(|t| parse_plasma(&t));
    let image = chosen.or_else(|| {
        let theme = ["kdeglobals", "kdedefaults/kdeglobals"]
            .into_iter()
            .find_map(|f| key_under(&(e.read)(&config.join(f))?, "[KDE]", "LookAndFeelPackage"))
            .filter(|t| !t.contains('/'))
            .unwrap_or_else(|| "org.kde.breeze.desktop".to_owned());
        let defaults = format!("/usr/share/plasma/look-and-feel/{theme}/contents/defaults");
        key_under(&(e.read)(Path::new(&defaults))?, "[Wallpaper]", "Image")
    })?;
    let places = if image.starts_with('/') {
        vec![PathBuf::from(&image)]
    } else if image.contains('/') {
        return None;
    } else {
        let own = home.map(|h| Path::new(h).join(".local/share/wallpapers").join(&image));
        own.into_iter().chain([Path::new("/usr/share/wallpapers").join(&image)]).collect()
    };
    places.into_iter().find_map(|p| {
        if (e.usable)(&p) {
            return Some(p);
        }
        // Large enough to look sharp; the largest ones only take longer to read.
        let size = |p: &PathBuf| {
            let (w, h) = p.file_stem()?.to_str()?.split_once('x')?;
            Some(w.parse::<u64>().ok()? * h.parse::<u64>().ok()?)
        };
        let mut all: Vec<(u64, PathBuf)> = (e.list)(&p.join("contents/images"))
            .into_iter()
            .filter(|p| (e.usable)(p))
            .map(|p| (size(&p).unwrap_or(0), p))
            .collect();
        all.sort();
        let at = all.iter().position(|(s, _)| *s >= 1920 * 1080).unwrap_or(all.len().saturating_sub(1));
        (at < all.len()).then(|| all.swap_remove(at).1)
    })
}

/// The value of `key` in one `[section]` of an ini file.
fn key_under(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    text.lines().map(str::trim).find_map(|l| {
        if l.starts_with('[') {
            inside = l == section;
        }
        let v = l.strip_prefix(key)?.strip_prefix('=')?.trim();
        (inside && !v.is_empty()).then(|| v.to_owned())
    })
}

fn usable_image(p: &Path) -> bool {
    let ext_ok = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)));
    ext_ok
        && std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() <= MAX_FILE_BYTES)
}

fn read_small(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > 1024 * 1024 {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

/// Runs `argv` (no shell) with a 1.5 s timeout; stdout on success.
fn run_quiet(argv: &[&str]) -> Option<String> {
    let (prog, args) = argv.split_first()?;
    let mut child = std::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                use std::io::Read;
                child.stdout.take()?.take(64 * 1024).read_to_string(&mut out).ok()?;
                return Some(out);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The real-process discovery (worker thread).
pub fn discover_from_process() -> Option<(PathBuf, WallpaperOrigin)> {
    let var = |k: &str| std::env::var(k).ok();
    let env = DiscoverEnv {
        var: &var,
        read: &read_small,
        run: &run_quiet,
        usable: &usable_image,
        list: &|p| std::fs::read_dir(p).map(|d| d.flatten().map(|f| f.path()).collect()).unwrap_or_default(),
    };
    discover(&env).ok().flatten()
}

// MARK: Products

/// What the ambient layer and glass surfaces draw.
#[derive(Debug)]
pub struct Backdrop {
    pub sharp: gdk::Texture,
    pub soft: gdk::Texture,
    pub frost: gdk::Texture,
    pub luma: LumaGrid,
    /// Width / height of the source.
    pub aspect: f64,
    /// True for the user's wallpaper, false for the procedural scene.
    pub wallpaper: bool,
}

/// Plain-data products (built on the worker; textures are made from them there too).
struct Products {
    sharp: Pixels,
    soft: Pixels,
    frost: Pixels,
    luma: LumaGrid,
}

fn products(src: Pixels) -> Products {
    let (sw, sh) = fit_within(src.w, src.h, SHARP_MAX_W, SHARP_MAX_H);
    let sharp = if (sw, sh) == (src.w, src.h) { src } else { downscale(&src, sw, sh) };
    let mut soft = downscale(&sharp, (sharp.w / 2).max(1), (sharp.h / 2).max(1));
    box_blur(&mut soft, 1, 2);
    let mut frost = downscale(&sharp, (sharp.w / 8).max(1), (sharp.h / 8).max(1));
    box_blur(&mut frost, 3, 3);
    grade(&mut frost, 1.35, 0.96);
    let grid = downscale(&sharp, (sharp.w / 16).max(1), (sharp.h / 16).max(1));
    let luma = LumaGrid::from_pixels(&grid);
    Products { sharp, soft, frost, luma }
}

/// Decodes `path` into RGBA8 (worker thread).
pub fn decode(path: &Path) -> Option<Pixels> {
    let tex = gdk::Texture::from_filename(path).ok()?;
    let (w, h) = (usize::try_from(tex.width()).ok()?, usize::try_from(tex.height()).ok()?);
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let mut dl = gdk::TextureDownloader::new(&tex);
    dl.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = dl.download_bytes();
    let mut px = Pixels::new(w, h);
    for y in 0..h {
        let row = bytes.get(y * stride..y * stride + w * 4)?;
        px.rgba[y * w * 4..(y + 1) * w * 4].copy_from_slice(row);
    }
    for p in px.rgba.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    Some(px)
}

/// What to build.
#[derive(Debug, Clone, PartialEq)]
pub struct BackdropKey {
    pub hue_bucket: u16,
    pub dark: bool,
}

impl BackdropKey {
    pub fn new(hue: f64, dark: bool) -> BackdropKey {
        BackdropKey {
            hue_bucket: ((hue.rem_euclid(1.0) * 360.0).round() as u16) % 360,
            dark,
        }
    }

    fn hue(&self) -> f64 {
        f64::from(self.hue_bucket) / 360.0
    }
}

type Sent = (Option<(gdk::Texture, gdk::Texture, gdk::Texture)>, Option<LumaGrid>, f64, bool);

/// Builds a backdrop on a worker thread: the user's wallpaper when found, else the scene.
fn build_blocking(key: BackdropKey) -> Sent {
    let found = discover_from_process();
    let (src, wallpaper) = match found.as_ref().and_then(|(p, _)| decode(p)) {
        Some(px) => (px, true),
        None => (procedural_scene(SCENE_W, SCENE_H, key.hue(), key.dark, 7), false),
    };
    if let Some((_, origin)) = &found {
        log::info!("lens backdrop: wallpaper via {origin:?} (decoded: {wallpaper})");
    } else {
        log::info!("lens backdrop: procedural scene");
    }
    let aspect = src.w as f64 / src.h.max(1) as f64;
    let p = products(src);
    (
        Some((p.sharp.texture(), p.soft.texture(), p.frost.texture())),
        Some(p.luma),
        aspect,
        wallpaper,
    )
}

// MARK: Shared cache

#[derive(Default)]
struct Cache {
    key: Option<BackdropKey>,
    current: Option<Rc<Backdrop>>,
    pending: Option<BackdropKey>,
    listeners: Vec<Box<dyn Fn()>>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// The current backdrop, if one has been built: the playing picture's colours while they cover the windows.
pub fn current() -> Option<Rc<Backdrop>> {
    super::picture::backdrop().or_else(wallpaper)
}

/// The wallpaper, or the scene.
pub fn wallpaper() -> Option<Rc<Backdrop>> {
    CACHE.with(|c| c.borrow().current.clone())
}

/// Runs `f` (main thread) whenever a new backdrop is ready.
pub fn connect_changed(f: impl Fn() + 'static) {
    CACHE.with(|c| c.borrow_mut().listeners.push(Box::new(f)));
}

/// Ensures a backdrop for `key` is built (or building). Main thread. A wallpaper source does
/// not depend on the key, but the procedural scene does, so a key change rebuilds.
pub fn ensure(key: BackdropKey) {
    let skip = CACHE.with(|c| {
        let c = c.borrow();
        c.pending.as_ref() == Some(&key) || (c.pending.is_none() && c.key.as_ref() == Some(&key))
    });
    if skip {
        return;
    }
    CACHE.with(|c| c.borrow_mut().pending = Some(key.clone()));
    glib::spawn_future_local(async move {
        let k = key.clone();
        let Ok(sent) = gio::spawn_blocking(move || build_blocking(k)).await else {
            CACHE.with(|c| c.borrow_mut().pending = None);
            return;
        };
        let (textures, luma, aspect, wallpaper) = sent;
        let still_wanted = CACHE.with(|c| c.borrow().pending.as_ref() == Some(&key));
        if !still_wanted {
            return;
        }
        let (Some((sharp, soft, frost)), Some(luma)) = (textures, luma) else { return };
        let b = Rc::new(Backdrop { sharp, soft, frost, luma, aspect, wallpaper });
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            c.current = Some(b);
            c.key = Some(key);
            c.pending = None;
        });
        // Listeners may register more listeners; take them out while calling.
        let ls = CACHE.with(|c| std::mem::take(&mut c.borrow_mut().listeners));
        for f in &ls {
            f();
        }
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            let added = std::mem::take(&mut c.listeners);
            c.listeners = ls;
            c.listeners.extend(added);
        });
    });
}

/// Builds a small procedural texture synchronously (the hero phone's own lock-screen scene).
pub fn scene_texture(w: usize, h: usize, hue: f64, dark: bool, seed: u32) -> gdk::Texture {
    procedural_scene(w, h, hue, dark, seed).texture()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn solid(w: usize, h: usize, v: u8) -> Pixels {
        let mut p = Pixels::new(w, h);
        for px in p.rgba.as_chunks_mut::<4>().0 {
            px[0] = v;
            px[1] = v;
            px[2] = v;
        }
        p
    }

    #[test]
    fn downscale_averages_blocks() {
        let mut p = Pixels::new(4, 2);
        for x in 0..4 {
            for y in 0..2 {
                let v = if x < 2 { 0.0 } else { 200.0 };
                p.put(x, y, [v, v, v]);
            }
        }
        let d = downscale(&p, 2, 1);
        assert_eq!((d.w, d.h), (2, 1));
        assert_eq!(d.get(0, 0)[0], 0.0);
        assert_eq!(d.get(1, 0)[0], 200.0);
        let d = downscale(&p, 1, 1);
        assert_eq!(d.get(0, 0)[0], 100.0);
    }

    #[test]
    fn fit_never_upscales() {
        assert_eq!(fit_within(800, 600, 1920, 1200), (800, 600));
        assert_eq!(fit_within(3840, 2160, 1920, 1200), (1920, 1080));
        assert_eq!(fit_within(1000, 4000, 1920, 1200), (300, 1200));
    }

    #[test]
    fn blur_keeps_flat_images_flat_and_spreads_edges() {
        let mut p = solid(9, 9, 120);
        box_blur(&mut p, 2, 3);
        assert!(p.rgba.as_chunks::<4>().0.iter().all(|c| c[0] == 120 && c[3] == 255));
        let mut q = Pixels::new(9, 1);
        q.put(4, 0, [255.0, 255.0, 255.0]);
        box_blur(&mut q, 1, 1);
        assert_eq!(q.get(4, 0)[0], 85.0);
        assert_eq!(q.get(3, 0)[0], 85.0);
        assert_eq!(q.get(0, 0)[0], 0.0);
    }

    #[test]
    fn luma_stats_mean_and_spread() {
        let mut p = solid(10, 10, 0);
        for y in 0..10 {
            for x in 5..10 {
                p.put(x, y, [255.0, 255.0, 255.0]);
            }
        }
        let g = LumaGrid::from_pixels(&p);
        let (m, s) = g.stats(0.0, 0.0, 1.0, 1.0);
        assert!((m - 0.5).abs() < 1e-9, "{m}");
        assert!((s - 0.5).abs() < 1e-9, "{s}");
        let (m, s) = g.stats(0.6, 0.0, 1.0, 1.0);
        assert!((m - 1.0).abs() < 1e-9 && s < 1e-6);
        let (m, _) = g.stats(0.0, 0.0, 0.4, 0.5);
        assert!(m.abs() < 1e-9);
        // Degenerate and out-of-range rectangles still answer.
        let (m, _) = g.stats(1.2, 1.2, 1.5, 1.5);
        assert!(m > 0.99);
        assert_eq!(LumaGrid::from_pixels(&Pixels::new(0, 0)).stats(0.0, 0.0, 1.0, 1.0), (0.2, 0.0));
    }

    #[test]
    fn cover_fills_and_centres() {
        let r = cover_rect(16.0 / 9.0, 1000.0, 1000.0);
        assert!((r.h - 1000.0).abs() < 1e-9 && r.w > 1000.0 && (r.x + r.w / 2.0 - 500.0).abs() < 1e-9);
        let r = cover_rect(1.0, 1600.0, 900.0);
        assert!((r.w - 1600.0).abs() < 1e-9 && (r.y + r.h / 2.0 - 450.0).abs() < 1e-9);
        assert_eq!(cover_rect(f64::NAN, 10.0, 20.0), Rect { x: 0.0, y: 0.0, w: 10.0, h: 20.0 });
    }

    #[test]
    fn procedural_scene_is_deterministic_dark_and_structured() {
        let a = procedural_scene(160, 100, 0.6, true, 7);
        let b = procedural_scene(160, 100, 0.6, true, 7);
        assert_eq!(a, b);
        let g = LumaGrid::from_pixels(&a);
        let (mean, spread) = g.stats(0.0, 0.0, 1.0, 1.0);
        assert!(mean < 0.06, "dark scene mean {mean}");
        assert!(spread > 0.002, "ridges give structure {spread}");
        // Sky above the ridges is brighter than the foreground ridge.
        let (sky, _) = g.stats(0.0, 0.45, 1.0, 0.5);
        let (front, _) = g.stats(0.0, 0.95, 1.0, 1.0);
        assert!(sky > front, "{sky} {front}");
        let light = procedural_scene(160, 100, 0.6, false, 7);
        let (lm, _) = LumaGrid::from_pixels(&light).stats(0.0, 0.0, 1.0, 1.0);
        assert!(lm > 0.4, "light scene mean {lm}");
    }

    #[test]
    fn parsers() {
        assert_eq!(
            parse_swww("eDP-1: 1920x1080, scale: 1, currently displaying: image: /w/a b.png\n").as_deref(),
            Some("/w/a b.png")
        );
        assert_eq!(parse_swww("eDP-1: color: 000000"), None);
        let conf = "# hi\npreload = ~/p/first.jpg\nwallpaper = eDP-1,~/p/main.jpg\n";
        assert_eq!(parse_hyprpaper(conf).as_deref(), Some("~/p/main.jpg"));
        assert_eq!(parse_hyprpaper("preload = /x.png\n").as_deref(), Some("/x.png"));
        assert_eq!(parse_hyprpaper("wallpaper {\n monitor = DP-1\n path = /y.png\n}\n").as_deref(), Some("/y.png"));
        assert_eq!(parse_hyprpaper("wallpaper = ,/z.png").as_deref(), Some("/z.png"));
        assert_eq!(
            parse_gsettings_uri("'file:///usr/share/backgrounds/a%20b.jpg'\n").as_deref(),
            Some("/usr/share/backgrounds/a b.jpg")
        );
        assert_eq!(parse_gsettings_uri("'https://x/y.jpg'"), None);
        let kde = "[Containments][1][General]\nImage=nope\n[Containments][1][Wallpaper][org.kde.image][General]\nImage=file:///home/u/w.png\n";
        assert_eq!(parse_plasma(kde).as_deref(), Some("/home/u/w.png"));
        assert_eq!(file_uri_to_path("file:///a%2"), Some("/a%2".to_owned()));
        assert_eq!(expand_home("~/x.png", Some("/home/u/")), "/home/u/x.png");
        assert_eq!(expand_home("/abs", Some("/home/u")), "/abs");
    }

    #[test]
    fn discovery_order_and_override() {
        let vars: HashMap<&str, &str> = [("HOME", "/h"), ("XDG_CURRENT_DESKTOP", "Hyprland")].into();
        let files: HashMap<PathBuf, &str> = [
            (PathBuf::from("/h/.local/state/caelestia/wallpaper/path.txt"), "/w/cael.png\n"),
            (PathBuf::from("/h/.config/hypr/hyprpaper.conf"), "wallpaper = ,~/w/hp.jpg"),
        ]
        .into();
        let var = |k: &str| vars.get(k).map(|v| (*v).to_owned());
        let read = |p: &Path| files.get(p).map(|v| (*v).to_owned());
        let run = |_: &[&str]| None;
        let usable = |_: &Path| true;
        let no_files = |_: &Path| Vec::new();
        let env = DiscoverEnv { var: &var, read: &read, run: &run, usable: &usable, list: &no_files };
        assert_eq!(
            discover(&env),
            Ok(Some((PathBuf::from("/w/cael.png"), WallpaperOrigin::Caelestia)))
        );
        // Not usable -> falls through to hyprpaper with ~ expanded.
        let usable2 = |p: &Path| !p.ends_with("cael.png");
        let env = DiscoverEnv { var: &var, read: &read, run: &run, usable: &usable2, list: &no_files };
        assert_eq!(
            discover(&env),
            Ok(Some((PathBuf::from("/h/w/hp.jpg"), WallpaperOrigin::Hyprpaper)))
        );
        // GNOME is only consulted on GNOME-like desktops.
        let calls = RefCell::new(Vec::new());
        let run_rec = |a: &[&str]| {
            calls.borrow_mut().push(a.join(" "));
            None
        };
        let nothing = |_: &Path| None;
        let env = DiscoverEnv { var: &var, read: &nothing, run: &run_rec, usable: &usable, list: &no_files };
        assert_eq!(discover(&env), Ok(None));
        assert!(calls.borrow().iter().all(|c| !c.starts_with("gsettings")));
        // Override "none".
        let var_none = |k: &str| if k == ENV_WALLPAPER { Some("none".to_owned()) } else { var(k) };
        let env = DiscoverEnv { var: &var_none, read: &read, run: &run, usable: &usable, list: &no_files };
        assert_eq!(discover(&env), Err(()));
    }

    /// Finds Plasma's wallpaper with these files on the disk (path, text) and these pictures.
    fn plasma(texts: &[(&str, &str)], pictures: &[&str]) -> Option<String> {
        let var = |k: &str| match k {
            "HOME" => Some("/h".to_owned()),
            "XDG_CURRENT_DESKTOP" => Some("KDE".to_owned()),
            _ => None,
        };
        let read = |p: &Path| texts.iter().find(|(f, _)| Path::new(f) == p).map(|(_, t)| (*t).to_owned());
        let run = |_: &[&str]| None;
        let usable = |p: &Path| pictures.iter().any(|f| Path::new(f) == p);
        let list = |p: &Path| pictures.iter().map(PathBuf::from).filter(|f| f.parent() == Some(p)).collect();
        let env = DiscoverEnv { var: &var, read: &read, run: &run, usable: &usable, list: &list };
        discover(&env).ok().flatten().map(|(p, _)| p.to_string_lossy().into_owned())
    }

    #[test]
    fn plasmas_wallpapers() {
        const APPLETS: &str = "/h/.config/plasma-org.kde.plasma.desktop-appletsrc";
        const GLOBALS: &str = "/h/.config/kdeglobals";
        let image = |v: &str| format!("[Containments][1][Wallpaper][org.kde.image][General]\nImage={v}\n");
        let next = [
            "/usr/share/wallpapers/Next/contents/images/1024x768.png",
            "/usr/share/wallpapers/Next/contents/images/5120x2880.png",
            "/usr/share/wallpapers/Next/contents/images/1920x1080.png",
        ];
        assert_eq!(plasma(&[(APPLETS, &image("file:///p/a.jpg"))], &["/p/a.jpg"]).as_deref(), Some("/p/a.jpg"));
        // A folder with every size: the one a screen needs, not the largest.
        assert_eq!(plasma(&[(APPLETS, &image("file:///usr/share/wallpapers/Next/"))], &next).as_deref(), Some(next[2]));
        assert_eq!(plasma(&[(APPLETS, &image("/usr/share/wallpapers/Next"))], &next[..1]).as_deref(), Some(next[0]));
        // Never changed: the global theme's own.
        let defaults = "[kdeglobals][General]\nImage=no\n[Wallpaper]\nImage=Next\n";
        let dark = "/usr/share/plasma/look-and-feel/org.kde.breezedark.desktop/contents/defaults";
        let light = "/usr/share/plasma/look-and-feel/org.kde.breeze.desktop/contents/defaults";
        let globals = "[KDE]\nLookAndFeelPackage=org.kde.breezedark.desktop\n";
        assert_eq!(plasma(&[(GLOBALS, globals), (dark, defaults)], &next).as_deref(), Some(next[2]));
        assert_eq!(plasma(&[(light, defaults)], &next).as_deref(), Some(next[2]));
        // Nothing usable, or a name that leads somewhere else.
        assert_eq!(plasma(&[(light, defaults)], &[]), None);
        assert_eq!(plasma(&[(APPLETS, &image("../../etc"))], &next), None);
    }

    #[test]
    fn key_buckets_hue() {
        assert_eq!(BackdropKey::new(0.5, true).hue_bucket, 180);
        assert_eq!(BackdropKey::new(1.0, true).hue_bucket, 0);
        assert_eq!(BackdropKey::new(-0.25, false).hue_bucket, 270);
    }
}
