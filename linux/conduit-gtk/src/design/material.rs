//! The Lens glass material: [`GlassSurface`], a single-child container that renders a liquid
//! glass slab over the window's [`super::ambient::AmbientLayer`].
//!
//! Per frame it snapshots, inside its rounded shape:
//!
//! 1. **Lensing.** The shared backdrop's clear (`soft`) texture, mapped exactly where the ambient
//!    layer draws it, saturated ×1.5. The centre is the backdrop at scale 1.0 (barely blurred);
//!    toward the rim, [`RINGS`] concentric rounded-rect rings draw progressively magnified copies
//!    (displacement `REFRACT_PX · (1 - t)²` over a [`REFRACT_BAND`]-px band), so straight edges in
//!    the backdrop bend as they cross the rim, like light through a thick convex edge. GTK has no
//!    public displacement-map shader on 4.12–4.16 (`GskGLShader` is deprecated and GL-only), so
//!    the distance field is approximated by these clipped layers; it works on every renderer.
//! 2. **Adaptive tint.** The backdrop's mean and spread under the surface (O(1) from the
//!    luminance tables) choose the tint alpha so text keeps 4.5:1 ([`LensTokens::glass_alpha`]):
//!    light backdrop, denser tint; dark backdrop, clearer glass.
//! 3. **Light.** A thin specular rim on the light-facing edge and a dimmer counter-highlight
//!    opposite (a radial gradient masked to a 1 px ring), a soft face glow under the pointer, a
//!    top inner glow, a bottom inner shade, a darker refraction rim band, and outside the shape a
//!    wide soft low-opacity shadow. No hard borders.
//!    The rim is painted *under* the slab body, which covers everything but its outer pixel, so
//!    no mask or offscreen is needed.
//! 4. **Physics.** The light direction follows the pointer (anywhere in the window, falling off
//!    with distance) on the [`motion::LIGHT`] spring, stepped on the frame clock by the ambient
//!    layer; interactive surfaces squish on press ([`motion::PRESS`]) and corner radii morph on
//!    [`motion::LIQUID`].
//!
//! # Cost
//!
//! Everything that does not follow the pointer (shadow, lensing, tint, shading) is kept as two
//! render nodes per surface ([`Slab`]) and rebuilt only when the surface moves, resizes or the
//! theme changes; a pointer frame redraws the rim light and the glow alone. The saturated lens
//! texture is baked once per backdrop on a worker, and no layer needs an offscreen: no colour
//! matrix, no mask, only clips nested inside each other. A relayout redraws only the surfaces that moved ([`redraw_moved`]). While video plays,
//! hold a [`quiet_glass`] guard: no lensing rings, no pointer light, no tick callbacks.
//!
//! Glass level `Solid`, or no ambient ancestor: a tonal surface with a static rim
//! (no refraction, no pointer light). `gtk-enable-animations = false`: no pointer light, no
//! spring motion (values jump).
//!
//! # Card material (opt-in fallback)
//!
//! With [`ENV_REFRACTION`] set to `0`, a surface draws as a calm *card*: one flat fill
//! ([`card_fill`]) over the window's single translucent layer, a 1 px hairline
//! ([`card_hairline`]) and a short soft shadow per elevation. No refraction, no pointer light,
//! no press squish and no redraw on scroll or relayout, so nothing is repainted per frame and
//! there is only one translucent layer (the window). The Lens glass above is the default look.

use super::ambient::AmbientLayer;
use super::backdrop;
use super::glass::GlassLevel;
use super::motion;
use super::tokens::{shape, LensTokens, Rgba, ELEVATION};
use crate::theme::roles::MonetPreset;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Width of the refraction band (px).
pub const REFRACT_BAND: f32 = 14.0;
/// Saturation of the refracted backdrop.
const LENS_SATURATION: f32 = 1.5;
/// Displacement at the very rim (px). At most half of [`REFRACT_BAND`]: beyond that the image
/// folds over itself and neighbouring rings show as a comb on bright spots.
pub const REFRACT_PX: f32 = 7.0;
/// Concentric lensing rings (2 px each: a step of at most 2 px, inside the backdrop's blur).
pub const RINGS: usize = 7;
/// Pointer influence radius around a surface (px).
const LIGHT_REACH: f64 = 200.0;
/// Light changes smaller than this are invisible: no redraw, and the spring counts as settled.
const LIGHT_EPS: f64 = 4e-3;
/// Light direction with no pointer: from above, slightly left.
const DEFAULT_LIGHT: (f64, f64) = (-0.32, -0.95);

/// Set to `0` to draw the flat card material instead of the refracting Lens glass.
pub const ENV_REFRACTION: &str = "CONDUIT_LENS_REFRACTION";

thread_local! {
    static REFRACTION: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether surfaces draw the refracting Lens glass (the default; `0` in [`ENV_REFRACTION`]
/// switches to cards).
pub fn refraction() -> bool {
    REFRACTION.with(|r| match r.get() {
        Some(v) => v,
        None => {
            let v = std::env::var(ENV_REFRACTION).map(|v| v.trim() != "0").unwrap_or(true);
            r.set(Some(v));
            v
        }
    })
}

thread_local! {
    static QUIET: Cell<u32> = const { Cell::new(0) };
    /// Bumped by [`redraw_all`]: cached slabs from an older palette or backdrop are rebuilt.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static LENS_TEXTURE: RefCell<LensTexture> = RefCell::new(LensTexture::default());
}

/// Holds quiet glass on (see [`quiet_glass`]); dropping the last guard restores the full material.
#[must_use = "quiet glass ends when the guard is dropped"]
pub struct QuietGlass(());

impl Drop for QuietGlass {
    fn drop(&mut self) {
        let n = QUIET.with(|q| {
            q.set(q.get().saturating_sub(1));
            q.get()
        });
        if n == 0 {
            redraw_all();
        }
    }
}

/// Quiet glass while video plays: surfaces keep their shape, tint and shadow but drop the lensing
/// rings and the pointer light, and no light tick runs, so the frame budget goes to the video.
/// Keep the guard for as long as frames arrive:
///
/// ```ignore
/// self.quiet.replace(Some(design::material::quiet_glass())); // first frame
/// self.quiet.replace(None);                                  // stopped
/// ```
///
/// `Ctx::set_immersion` holds one by itself for the stage and full screen.
pub fn quiet_glass() -> QuietGlass {
    let first = QUIET.with(|q| q.replace(q.get() + 1) == 0);
    if first {
        for s in surfaces() {
            s.rest_light();
        }
        redraw_all();
    }
    QuietGlass(())
}

/// Whether a [`QuietGlass`] guard is held.
pub fn is_quiet() -> bool {
    QUIET.with(|q| q.get() > 0)
}

/// The saturated copy of the backdrop's clear texture that slabs refract.
#[derive(Default)]
struct LensTexture {
    source: Option<gdk::Texture>,
    baked: Option<gdk::Texture>,
}

/// The texture to refract and whether it already carries the saturation. The bake runs once per
/// backdrop on a worker; until it lands the plain texture is returned.
fn lens_texture(soft: &gdk::Texture) -> (gdk::Texture, bool) {
    let known = LENS_TEXTURE.with(|t| {
        let t = t.borrow();
        (t.source.as_ref() == Some(soft)).then(|| t.baked.clone())
    });
    match known {
        Some(Some(baked)) => return (baked, true),
        Some(None) => return (soft.clone(), false), // baking
        None => {}
    }
    LENS_TEXTURE.with(|t| *t.borrow_mut() = LensTexture { source: Some(soft.clone()), baked: None });
    let src = soft.clone();
    glib::spawn_future_local(async move {
        let input = src.clone();
        let Ok(Some(out)) = gtk::gio::spawn_blocking(move || bake_saturation(&input)).await else { return };
        let current = LENS_TEXTURE.with(|t| {
            let mut t = t.borrow_mut();
            let current = t.source.as_ref() == Some(&src);
            if current {
                t.baked = Some(out);
            }
            current
        });
        if current {
            redraw_all();
        }
    });
    (soft.clone(), false)
}

fn bake_saturation(tex: &gdk::Texture) -> Option<gdk::Texture> {
    let (w, h) = (usize::try_from(tex.width()).ok()?, usize::try_from(tex.height()).ok()?);
    let mut dl = gdk::TextureDownloader::new(tex);
    dl.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = dl.download_bytes();
    let mut px = backdrop::Pixels::new(w, h);
    for y in 0..h {
        px.rgba[y * w * 4..(y + 1) * w * 4].copy_from_slice(bytes.get(y * stride..y * stride + w * 4)?);
    }
    backdrop::grade(&mut px, LENS_SATURATION, 1.0);
    Some(px.texture())
}

/// The parts of a `w` x `h` slab (as draw bounds, not clips) within `band` px of its edge: top and bottom strips over the
/// full width, then the sides between them. One full rectangle when the strips would meet.
pub fn edge_strips(w: f32, h: f32, band: f32) -> Vec<graphene::Rect> {
    if band <= 0.0 {
        return Vec::new();
    }
    if band * 2.0 >= w.min(h) {
        return vec![graphene::Rect::new(0.0, 0.0, w, h)];
    }
    let mid = h - 2.0 * band;
    vec![
        graphene::Rect::new(0.0, 0.0, w, band),
        graphene::Rect::new(0.0, h - band, w, band),
        graphene::Rect::new(0.0, band, band, mid),
        graphene::Rect::new(w - band, band, band, mid),
    ]
}

/// How far from the edges a rim ring of thickness `band` reaches on a corner of radius `r`: the
/// inner arc cuts the corner's diagonal, so strips must be a little deeper than the band.
pub fn ring_reach(r: f32, band: f32) -> f32 {
    band + (r - band).max(0.0) * 0.293
}

/// The card fill for `variant` (shared with the CSS `.cg-card` so CSS and drawn cards match).
pub fn card_fill(t: &LensTokens, variant: GlassVariant, level: GlassLevel) -> Rgba {
    let white = crate::theme::color::Rgb::WHITE;
    if level == GlassLevel::Solid {
        return solid_fill(t, variant);
    }
    let a = match (t.is_dark, variant) {
        (true, GlassVariant::Tinted) => 0.075,
        (true, _) => 0.06,
        (false, GlassVariant::Tinted) => 0.78,
        (false, _) => 0.66,
    };
    Rgba::new(white, a)
}

/// A card's own fill in the Pixel look.
fn solid_fill(t: &LensTokens, variant: GlassVariant) -> Rgba {
    match variant {
        // The high surface is for what floats; with a picture behind the window, cards are cards.
        GlassVariant::Tinted if t.solidity.card >= 1.0 => Rgba::opaque(t.solid_high),
        _ => Rgba::new(t.solid, t.solidity.card),
    }
}

/// The 1 px card outline.
pub fn card_hairline(t: &LensTokens) -> Rgba {
    Rgba::new(t.ink, if t.is_dark { 0.10 } else { 0.09 })
}

/// How much the glass covers what is behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlassVariant {
    /// Clear glass: low tint, refraction does the work (controls, orbs, the nav indicator).
    #[default]
    Clear,
    /// Denser tint for long text (lists, panels with paragraphs).
    Tinted,
    /// Accent-tinted glass (selected states).
    Accent,
}

/// Rim displacement of lensing ring `i` of `n` (0 = outermost).
pub fn ring_displacement(i: usize, n: usize, max_px: f32) -> f32 {
    if n == 0 {
        return 0.0;
    }
    let t = (i as f32 / n as f32).clamp(0.0, 1.0);
    max_px * (1.0 - t) * (1.0 - t)
}

/// Scale factors about the centre that displace the rim of a `w` x `h` shape by `d` px.
pub fn ring_scale(w: f32, h: f32, d: f32) -> (f32, f32) {
    (1.0 + 2.0 * d / w.max(1.0), 1.0 + 2.0 * d / h.max(1.0))
}

/// Corner radii clamped so they never exceed half the short side.
pub fn clamp_radii(r: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let m = (w.min(h) / 2.0).max(0.0);
    r.map(|v| v.clamp(0.0, m))
}

/// The point on the shape's rim facing direction `(dx, dy)` (normalised in the shape's own
/// half-extents), in local coordinates.
pub fn rim_point(w: f64, h: f64, dir: (f64, f64)) -> (f64, f64) {
    let len = (dir.0 * dir.0 + dir.1 * dir.1).sqrt().max(1e-6);
    (w / 2.0 + dir.0 / len * w / 2.0, h / 2.0 + dir.1 / len * h / 2.0)
}

/// Sets `[r, g, b]` saturation and brightness as a GSK colour matrix (row = input channel).
fn saturation_matrix(s: f32, b: f32) -> graphene::Matrix {
    let l = [0.2126f32, 0.7152, 0.0722];
    let mut m = [0f32; 16];
    for j in 0..3 {
        for r in 0..3 {
            m[j * 4 + r] = (l[j] * (1.0 - s) + if j == r { s } else { 0.0 }) * b;
        }
    }
    m[15] = 1.0;
    graphene::Matrix::from_float(m)
}

fn rgba(c: Rgba) -> gdk::RGBA {
    gdk::RGBA::new(c.rgb.r as f32, c.rgb.g as f32, c.rgb.b as f32, c.a as f32)
}

fn rgba_a(c: crate::theme::color::Rgb, a: f64) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, a.clamp(0.0, 1.0) as f32)
}

/// A rounded rect inset by `d` with concentric corners.
pub fn rounded(x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], d: f32) -> gsk::RoundedRect {
    let (w2, h2) = ((w - 2.0 * d).max(0.0), (h - 2.0 * d).max(0.0));
    let r = clamp_radii(radii.map(|v| (v - d).max(0.0)), w2, h2);
    let sz = |v: f32| graphene::Size::new(v, v);
    gsk::RoundedRect::new(
        graphene::Rect::new(x + d, y + d, w2, h2),
        sz(r[0]),
        sz(r[1]),
        sz(r[2]),
        sz(r[3]),
    )
}

/// The current Lens tokens (Pixel Blue dark when no design store is installed).
pub fn lens() -> Rc<LensTokens> {
    super::store().map(|s| s.lens()).unwrap_or_else(|| {
        Rc::new(LensTokens::new(&MonetPreset::PixelBlue.roles(true), GlassLevel::Glass))
    })
}

/// The resolved glass level (Glass when no store is installed).
pub fn level() -> GlassLevel {
    super::store().map(|s| s.level()).unwrap_or(GlassLevel::Glass)
}

thread_local! {
    static SURFACES: RefCell<Vec<glib::WeakRef<GlassSurface>>> = const { RefCell::new(Vec::new()) };
}

/// Puts every widget under `root` that carries CSS class `class` (and sits in a `gtk::Box`)
/// inside a [`GlassSurface`] in its place, so a page built from plain CSS cards gets the Lens
/// glass without restructuring. The wrapper takes over the card's layout properties (expand,
/// align, margins) and follows its visibility; the card keeps its content and padding (its CSS
/// background should be transparent). Returns the surfaces made.
pub fn glassify(root: &gtk::Widget, class: &str, radius: f32, variant: GlassVariant) -> Vec<GlassSurface> {
    let mut found = Vec::new();
    collect_class(root, class, &mut found);
    let mut out = Vec::new();
    for w in found {
        let Some(parent) = w.parent().and_downcast::<gtk::Box>() else { continue };
        let prev = w.prev_sibling();
        parent.remove(&w);
        let g = GlassSurface::new();
        g.set_radius(radius);
        g.set_variant(variant);
        g.set_padding_all(0);
        g.set_hexpand(w.compute_expand(gtk::Orientation::Horizontal));
        g.set_vexpand(w.compute_expand(gtk::Orientation::Vertical));
        g.set_halign(w.halign());
        g.set_valign(w.valign());
        g.set_margin_top(w.margin_top());
        g.set_margin_bottom(w.margin_bottom());
        g.set_margin_start(w.margin_start());
        g.set_margin_end(w.margin_end());
        for m in ["top", "bottom", "start", "end"] {
            w.set_property(&format!("margin-{m}"), 0i32);
        }
        w.set_hexpand(true);
        w.set_vexpand(true);
        w.set_halign(gtk::Align::Fill);
        w.set_valign(gtk::Align::Fill);
        w.bind_property("visible", &g, "visible").sync_create().build();
        g.set_child(Some(&w));
        parent.insert_child_after(&g, prev.as_ref());
        out.push(g);
    }
    out
}

fn collect_class(w: &gtk::Widget, class: &str, out: &mut Vec<gtk::Widget>) {
    if w.has_css_class(class) {
        out.push(w.clone());
        return;
    }
    let mut c = w.first_child();
    while let Some(ch) = c {
        collect_class(&ch, class, out);
        c = ch.next_sibling();
    }
}

/// Every live surface (pruned as it goes).
pub(crate) fn surfaces() -> Vec<GlassSurface> {
    SURFACES.with(|s| {
        let mut v = s.borrow_mut();
        v.retain(|w| w.upgrade().is_some());
        v.iter().filter_map(|w| w.upgrade()).collect()
    })
}

/// Rebuilds and redraws every glass surface (backdrop, theme or quiet-mode change).
pub fn redraw_all() {
    GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
    for s in surfaces() {
        s.queue_draw();
    }
}

/// After a relayout: redraws the visible surfaces whose place in the window changed. GTK keeps
/// the render node of a widget that only moved, but the backdrop under it is another one.
pub(crate) fn redraw_moved() {
    for s in surfaces() {
        if !s.is_mapped() {
            continue;
        }
        let now = s
            .ancestor(AmbientLayer::static_type())
            .and_then(|a| s.compute_bounds(&a))
            .map(|b| (b.x(), b.y()));
        if now != s.imp().drawn_at.get() {
            s.queue_draw();
        }
    }
}

/// What a cached [`Slab`] depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlabKey {
    size: (f32, f32),
    radii: [f32; 4],
    /// Position in the ambient layer and the backdrop's cover rectangle there.
    at: Option<(f32, f32)>,
    cover: Option<backdrop::Rect>,
    variant: GlassVariant,
    elevation: u8,
    level: GlassLevel,
    quiet: bool,
    generation: u64,
}

/// The pointer-independent layers of a surface.
#[derive(Debug, Clone)]
pub struct Slab {
    key: SlabKey,
    /// Shadows and the outermost pixel (what the rim light is painted on).
    under: Option<gsk::RenderNode>,
    /// Lensing, tint and shading, inset by the rim width.
    body: Option<gsk::RenderNode>,
}

mod imp {
    use super::*;

    pub struct GlassSurface {
        pub child: RefCell<Option<gtk::Widget>>,
        /// top, right, bottom, left.
        pub padding: Cell<[i32; 4]>,
        pub radii_from: Cell<[f32; 4]>,
        pub radii_to: Cell<[f32; 4]>,
        pub morph: Rc<Cell<f64>>,
        pub morph_anim: RefCell<Option<adw::SpringAnimation>>,
        pub variant: Cell<GlassVariant>,
        pub elevation: Cell<u8>,
        pub interactive: Cell<bool>,
        pub clip_content: Cell<bool>,
        pub press: Rc<Cell<f64>>,
        pub press_anim: RefCell<Option<adw::SpringAnimation>>,
        /// Specular direction (normalised), velocity, and face glow position (0..1) + hover.
        pub light: Cell<[f64; 2]>,
        pub light_v: Cell<[f64; 2]>,
        pub glow: Cell<[f64; 3]>,
        pub glow_v: Cell<[f64; 3]>,
        pub scrolled: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
        pub slab: RefCell<Option<Slab>>,
        /// Position in the ambient layer at the last draw.
        pub drawn_at: Cell<Option<(f32, f32)>>,
    }

    impl Default for GlassSurface {
        fn default() -> Self {
            let r = [shape::XL; 4];
            GlassSurface {
                child: RefCell::new(None),
                padding: Cell::new([0; 4]),
                radii_from: Cell::new(r),
                radii_to: Cell::new(r),
                morph: Rc::new(Cell::new(1.0)),
                morph_anim: RefCell::new(None),
                variant: Cell::new(GlassVariant::Clear),
                elevation: Cell::new(2),
                interactive: Cell::new(false),
                clip_content: Cell::new(true),
                press: Rc::new(Cell::new(0.0)),
                press_anim: RefCell::new(None),
                light: Cell::new([DEFAULT_LIGHT.0, DEFAULT_LIGHT.1]),
                light_v: Cell::new([0.0; 2]),
                glow: Cell::new([0.5, 0.0, 0.0]),
                glow_v: Cell::new([0.0; 3]),
                scrolled: RefCell::new(Vec::new()),
                slab: RefCell::new(None),
                drawn_at: Cell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GlassSurface {
        const NAME: &'static str = "ConduitGlassSurface";
        type Type = super::GlassSurface;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("glass-surface");
        }
    }

    impl ObjectImpl for GlassSurface {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.add_css_class("cg-glass");
            obj.set_overflow(gtk::Overflow::Visible);
            SURFACES.with(|s| s.borrow_mut().push(obj.downgrade()));

            let click = gtk::GestureClick::new();
            click.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = obj.downgrade();
            click.connect_pressed(move |_, _, _, _| {
                if let Some(o) = weak.upgrade() {
                    if o.imp().interactive.get() {
                        o.press();
                    }
                }
            });
            let weak = obj.downgrade();
            click.connect_released(move |_, _, _, _| {
                if let Some(o) = weak.upgrade() {
                    o.release();
                }
            });
            let weak = obj.downgrade();
            click.connect_cancel(move |_, _| {
                if let Some(o) = weak.upgrade() {
                    o.release();
                }
            });
            let weak = obj.downgrade();
            click.connect_stopped(move |_| {
                if let Some(o) = weak.upgrade() {
                    if o.imp().press.get() > 0.0 {
                        o.release();
                    }
                }
            });
            obj.add_controller(click);
        }

        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
            for (adj, id) in self.scrolled.take() {
                adj.disconnect(id);
            }
        }
    }

    impl WidgetImpl for GlassSurface {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.child
                .borrow()
                .as_ref()
                .map(|c| c.request_mode())
                .unwrap_or(gtk::SizeRequestMode::ConstantSize)
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let [t, r, b, l] = self.padding.get();
            let (along, across) = match orientation {
                gtk::Orientation::Horizontal => (l + r, t + b),
                _ => (t + b, l + r),
            };
            let Some(c) = self.child.borrow().clone().filter(|c| c.should_layout()) else {
                return (along, along, -1, -1);
            };
            // Never ask the child about a size below its own minimum on the other axis (GTK warns
            // "Trying to measure … but it needs at least …").
            let fs = if for_size >= 0 {
                let other = match orientation {
                    gtk::Orientation::Horizontal => gtk::Orientation::Vertical,
                    _ => gtk::Orientation::Horizontal,
                };
                let (other_min, _, _, _) = c.measure(other, -1);
                (for_size - across).max(other_min).max(0)
            } else {
                -1
            };
            let (min, nat, _, _) = c.measure(orientation, fs);
            (min + along, nat + along, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let [t, r, b, l] = self.padding.get();
            if let Some(c) = self.child.borrow().as_ref().filter(|c| c.should_layout()) {
                let w = (width - l - r).max(0);
                let h = (height - t - b).max(0);
                c.size_allocate(&gtk::Allocation::new(l, t, w, h), -1);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.obj().watch_scrolling();
        }

        fn unmap(&self) {
            for (adj, id) in self.scrolled.take() {
                adj.disconnect(id);
            }
            // Hidden pages keep no render nodes.
            self.slab.replace(None);
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    /// A liquid glass container (see the module docs). Children inherit `cg-glass` styling.
    pub struct GlassSurface(ObjectSubclass<imp::GlassSurface>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for GlassSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl GlassSurface {
    pub fn new() -> GlassSurface {
        glib::Object::new()
    }

    /// A surface around `child`.
    pub fn with_child(child: &impl IsA<gtk::Widget>) -> GlassSurface {
        let g = GlassSurface::new();
        g.set_child(Some(child));
        g
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk::Widget>>) {
        let imp = self.imp();
        if let Some(old) = imp.child.take() {
            old.unparent();
        }
        if let Some(c) = child {
            let c = c.as_ref().clone();
            c.set_parent(self);
            imp.child.replace(Some(c));
        }
        self.queue_resize();
    }

    pub fn child(&self) -> Option<gtk::Widget> {
        self.imp().child.borrow().clone()
    }

    /// Inner padding in px (top, right, bottom, left).
    pub fn set_padding(&self, top: i32, right: i32, bottom: i32, left: i32) {
        self.imp().padding.set([top, right, bottom, left].map(|v| v.max(0)));
        self.queue_resize();
    }

    pub fn set_padding_all(&self, p: i32) {
        self.set_padding(p, p, p, p);
    }

    /// The padding on the left edge (for concentric inner radii).
    pub fn padding(&self) -> [i32; 4] {
        self.imp().padding.get()
    }

    /// All four corners; morphs on [`motion::LIQUID`] when mapped and animations are on.
    /// Use [`shape::FULL`] for a stadium or circle.
    pub fn set_radius(&self, r: f32) {
        self.set_corners([r; 4]);
    }

    /// Corner radii (top-left, top-right, bottom-right, bottom-left), morphing.
    pub fn set_corners(&self, r: [f32; 4]) {
        let imp = self.imp();
        if imp.radii_to.get() == r {
            return;
        }
        let current = self.current_radii();
        imp.radii_to.set(r);
        if let Some(a) = imp.morph_anim.take() {
            a.pause();
        }
        let w = self.width().max(1) as f32;
        let h = self.height().max(1) as f32;
        if !(self.is_mapped() && motion::enabled(self)) {
            imp.radii_from.set(r);
            imp.morph.set(1.0);
            self.queue_draw();
            return;
        }
        // Morph between the clamped shapes, so a stadium <-> squircle morph starts at once.
        imp.radii_from.set(clamp_radii(current, w, h));
        imp.morph.set(0.0);
        let cell = Rc::clone(&imp.morph);
        let weak = self.downgrade();
        let spring = if refraction() { motion::LIQUID } else { motion::LIQUID.reduced() };
        let a = motion::spring(self, 0.0, 1.0, spring, move |v| {
            cell.set(v);
            if let Some(s) = weak.upgrade() {
                s.queue_draw();
            }
        });
        imp.morph_anim.replace(Some(a));
    }

    /// Target corner radii.
    pub fn corners(&self) -> [f32; 4] {
        self.imp().radii_to.get()
    }

    /// The top-left target radius.
    pub fn radius(&self) -> f32 {
        self.imp().radii_to.get()[0]
    }

    /// The concentric radius for content inset by this surface's left padding.
    pub fn inner_radius(&self) -> f32 {
        super::tokens::concentric(self.radius(), self.imp().padding.get()[3] as f32, 4.0)
    }

    fn current_radii(&self) -> [f32; 4] {
        let imp = self.imp();
        let (a, b, t) = (imp.radii_from.get(), imp.radii_to.get(), imp.morph.get() as f32);
        let w = self.width().max(1) as f32;
        let h = self.height().max(1) as f32;
        let (a, b) = (clamp_radii(a, w, h), clamp_radii(b, w, h));
        [0, 1, 2, 3].map(|i| (a[i] + (b[i] - a[i]) * t).max(0.0))
    }

    pub fn set_variant(&self, v: GlassVariant) {
        self.imp().variant.set(v);
        self.queue_draw();
    }

    pub fn variant(&self) -> GlassVariant {
        self.imp().variant.get()
    }

    /// 0 (flat) .. 3 (floating window); default 2.
    pub fn set_elevation(&self, level: u8) {
        self.imp().elevation.set(level.min(3));
        self.queue_draw();
    }

    /// Interactive surfaces squish on press and get a stronger pointer glow.
    pub fn set_interactive(&self, on: bool) {
        self.imp().interactive.set(on);
    }

    pub fn is_interactive(&self) -> bool {
        self.imp().interactive.get()
    }

    /// Clip the child to the glass shape (default true).
    pub fn set_clip_content(&self, on: bool) {
        self.imp().clip_content.set(on);
        self.queue_draw();
    }

    /// Press physics: squish in. Call [`GlassSurface::release`] after.
    pub fn press(&self) {
        self.animate_press(1.0);
    }

    pub fn release(&self) {
        self.animate_press(0.0);
    }

    fn animate_press(&self, to: f64) {
        let imp = self.imp();
        if let Some(a) = imp.press_anim.take() {
            a.pause();
        }
        if !refraction() || !(self.is_mapped() && motion::enabled(self)) {
            imp.press.set(0.0);
            self.queue_draw();
            return;
        }
        let cell = Rc::clone(&imp.press);
        let weak = self.downgrade();
        let a = motion::spring(self, imp.press.get(), to, motion::PRESS, move |v| {
            cell.set(v);
            if let Some(s) = weak.upgrade() {
                s.queue_draw();
            }
        });
        imp.press_anim.replace(Some(a));
    }

    /// Redraw while any scrolled-window ancestor (up to the ambient layer) scrolls: moving
    /// without resizing does not re-snapshot a widget, but the backdrop under it changed.
    fn watch_scrolling(&self) {
        let imp = self.imp();
        for (adj, id) in imp.scrolled.take() {
            adj.disconnect(id);
        }
        // Cards do not depend on what is behind them: no redraw per scroll step.
        if !refraction() {
            return;
        }
        let mut w = self.parent();
        let mut out = Vec::new();
        while let Some(p) = w {
            if p.is::<AmbientLayer>() {
                break;
            }
            if let Some(sw) = p.downcast_ref::<gtk::ScrolledWindow>() {
                for adj in [sw.vadjustment(), sw.hadjustment()] {
                    let weak = self.downgrade();
                    let id = adj.connect_value_changed(move |_| {
                        if let Some(s) = weak.upgrade() {
                            s.queue_draw();
                        }
                    });
                    out.push((adj, id));
                }
            }
            w = p.parent();
        }
        imp.scrolled.replace(out);
    }

    /// One frame of light physics toward the pointer (`None` = pointer away), in the
    /// ambient layer's coordinates. Returns true while still moving. Called by the ambient
    /// layer's tick callback.
    pub(crate) fn step_light(&self, ambient: &AmbientLayer, pointer: Option<(f64, f64)>, dt: f64) -> bool {
        let imp = self.imp();
        if !refraction() || is_quiet() {
            return false;
        }
        let Some(b) = self.compute_bounds(ambient) else { return false };
        let (bx, by, w, h) = (
            f64::from(b.x()),
            f64::from(b.y()),
            f64::from(b.width()).max(1.0),
            f64::from(b.height()).max(1.0),
        );
        let (cx, cy) = (bx + w / 2.0, by + h / 2.0);
        // Target direction and glow.
        let (dir, glow) = match pointer {
            Some((px, py)) => {
                let dx = (px - cx) / (w / 2.0);
                let dy = (py - cy) / (h / 2.0);
                let gap_x = (px - bx).max(bx + w - px).max(0.0) - w;
                let gap_y = (py - by).max(by + h - py).max(0.0) - h;
                let dist = gap_x.max(0.0).hypot(gap_y.max(0.0));
                let near = (1.0 - dist / LIGHT_REACH).clamp(0.0, 1.0);
                let inside = px >= bx && px <= bx + w && py >= by && py <= by + h;
                // Blend between the resting light and the pointer by proximity.
                let len = dx.hypot(dy).max(1e-6);
                let pd = (dx / len, dy / len);
                let rd = DEFAULT_LIGHT;
                let mix = near * near;
                let d = (rd.0 + (pd.0 - rd.0) * mix, rd.1 + (pd.1 - rd.1) * mix);
                let gx = ((px - bx) / w).clamp(-0.2, 1.2);
                let gy = ((py - by) / h).clamp(-0.2, 1.2);
                (d, [gx, gy, if inside { 1.0 } else { near * 0.35 }])
            }
            None => (DEFAULT_LIGHT, {
                let g = imp.glow.get();
                [g[0], g[1], 0.0]
            }),
        };
        let spring = motion::LIGHT;
        let (l, lv) = (imp.light.get(), imp.light_v.get());
        let (x0, v0) = spring.step(l[0], lv[0], dir.0, dt);
        let (x1, v1) = spring.step(l[1], lv[1], dir.1, dt);
        let (g, gv) = (imp.glow.get(), imp.glow_v.get());
        let mut ng = [0.0; 3];
        let mut ngv = [0.0; 3];
        for i in 0..3 {
            (ng[i], ngv[i]) = spring.step(g[i], gv[i], glow[i], dt);
        }
        let near = |p: f64, q: f64| (p - q).abs() <= LIGHT_EPS;
        let settled = near(x0, dir.0)
            && near(x1, dir.1)
            && near(v0, 0.0)
            && near(v1, 0.0)
            && (0..3).all(|i| near(ng[i], glow[i]) && near(ngv[i], 0.0));
        let moving = !settled;
        let changed = (x0 - l[0]).abs() + (x1 - l[1]).abs() > LIGHT_EPS * 0.25
            || (0..3).any(|i| (ng[i] - g[i]).abs() > LIGHT_EPS * 0.25);
        if moving {
            imp.light.set([x0, x1]);
            imp.light_v.set([v0, v1]);
            imp.glow.set(ng);
            imp.glow_v.set(ngv);
        } else {
            imp.light.set([dir.0, dir.1]);
            imp.light_v.set([0.0; 2]);
            imp.glow.set(glow);
            imp.glow_v.set([0.0; 3]);
        }
        if changed {
            self.queue_draw();
        }
        moving
    }

    /// Resets the light to rest (animations off).
    pub(crate) fn rest_light(&self) {
        let imp = self.imp();
        imp.light.set([DEFAULT_LIGHT.0, DEFAULT_LIGHT.1]);
        imp.light_v.set([0.0; 2]);
        let g = imp.glow.get();
        imp.glow.set([g[0], g[1], 0.0]);
        self.queue_draw();
    }

    fn draw(&self, snap: &gtk::Snapshot) {
        let imp = self.imp();
        let (w, h) = (self.width() as f32, self.height() as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let t = lens();
        let level = level();
        let radii = self.current_radii();
        let press = imp.press.get() as f32;
        let elev = ELEVATION[usize::from(imp.elevation.get().min(3))];
        let variant = imp.variant.get();
        if !refraction() {
            self.draw_card(snap, w, h, radii, &t, level, variant);
            return;
        }

        let ambient = self
            .ancestor(AmbientLayer::static_type())
            .and_then(|a| a.downcast::<AmbientLayer>().ok());
        let at = ambient.as_ref().and_then(|amb| self.compute_bounds(amb));
        imp.drawn_at.set(at.map(|b| (b.x(), b.y())));
        // Scrolled out of the window: nothing of the slab shows.
        if let (Some(amb), Some(b)) = (ambient.as_ref(), at.as_ref()) {
            let m = elev.shadow_blur + elev.shadow_y;
            if b.y() - m > amb.height() as f32 || b.y() + b.height() + m < 0.0 {
                self.draw_content(snap, w, h, radii);
                return;
            }
        }
        let glassy = level == GlassLevel::Glass;
        let quiet = is_quiet();
        let lit = level != GlassLevel::Solid;
        let key = SlabKey {
            size: (w, h),
            radii,
            at: at.map(|b| (b.x(), b.y())).filter(|_| glassy),
            cover: ambient.as_ref().filter(|_| glassy).map(|a| a.cover()),
            variant,
            elevation: imp.elevation.get(),
            level,
            quiet,
            generation: GENERATION.with(Cell::get),
        };
        let cached = imp.slab.borrow().as_ref().filter(|s| s.key == key).cloned();
        let slab = cached.unwrap_or_else(|| {
            let s = self.build_slab(key, &t);
            imp.slab.replace(Some(s.clone()));
            s
        });

        snap.save();
        if press.abs() > 1e-4 {
            // Squish: shrink a little more along the short side, stay centred.
            let s = 1.0 - 0.035 * press;
            let sy = 1.0 - 0.05 * press;
            snap.translate(&graphene::Point::new(w / 2.0, h / 2.0));
            snap.scale(s, if h < w { sy } else { s });
            snap.translate(&graphene::Point::new(-w / 2.0, -h / 2.0));
        }
        let outline = rounded(0.0, 0.0, w, h, radii, 0.0);
        if let Some(n) = &slab.under {
            snap.append_node(n);
        }
        if lit {
            snap.push_rounded_clip(&outline);
            self.draw_rim_light(snap, w, h, radii, &t, elev.rim_alpha, glassy && !quiet);
            snap.pop();
        }
        if let Some(n) = &slab.body {
            snap.append_node(n);
        }

        let bounds = graphene::Rect::new(0.0, 0.0, w, h);
        let white = crate::theme::color::Rgb::WHITE;
        let g = imp.glow.get();
        let glowing = g[2] > 0.01 && glassy && !quiet;
        if press > 0.0 || glowing {
            snap.push_rounded_clip(&outline);
            if press > 0.0 {
                snap.append_color(&rgba_a(white, f64::from(0.05 * press.clamp(0.0, 1.2))), &bounds);
            }
            if glowing {
                // Pointer glow on the face.
                let gx = (g[0] as f32) * w;
                let gy = (g[1] as f32) * h;
                let rad = (w.max(h) * 0.7).clamp(60.0, 320.0);
                let a = (if imp.interactive.get() { 0.10 } else { 0.06 }) * g[2] * if t.is_dark { 1.0 } else { 1.8 };
                let area = graphene::Rect::new(gx - rad, gy - rad, rad * 2.0, rad * 2.0);
                if let Some(area) = area.intersection(&bounds) {
                    snap.append_radial_gradient(
                        &area,
                        &graphene::Point::new(gx, gy),
                        rad,
                        rad,
                        0.0,
                        1.0,
                        &[
                            gsk::ColorStop::new(0.0, rgba_a(white, a)),
                            gsk::ColorStop::new(1.0, rgba_a(white, 0.0)),
                        ],
                    );
                }
            }
            snap.pop();
        }
        self.draw_content(snap, w, h, radii);
        snap.restore();
    }

    fn draw_content(&self, snap: &gtk::Snapshot, w: f32, h: f32, radii: [f32; 4]) {
        let imp = self.imp();
        if let Some(c) = imp.child.borrow().as_ref() {
            if imp.clip_content.get() {
                snap.push_rounded_clip(&rounded(0.0, 0.0, w, h, radii, 0.0));
                self.snapshot_child(c, snap);
                snap.pop();
            } else {
                self.snapshot_child(c, snap);
            }
        }
    }

    /// Builds the layers that do not depend on the pointer.
    fn build_slab(&self, key: SlabKey, t: &LensTokens) -> Slab {
        let (w, h) = key.size;
        let radii = key.radii;
        let elev = ELEVATION[usize::from(key.elevation.min(3))];
        let lit = key.level != GlassLevel::Solid;
        let glassy = key.level == GlassLevel::Glass;
        let bounds = graphene::Rect::new(0.0, 0.0, w, h);
        let outline = rounded(0.0, 0.0, w, h, radii, 0.0);
        let white = crate::theme::color::Rgb::WHITE;

        // What is refracted: the baked texture, where it lands in local coordinates, and the
        // backdrop's luminance under the slab.
        let lens = match (key.at, key.cover, backdrop::current()) {
            (Some((bx, by)), Some(cover), Some(bd)) => {
                let tex = graphene::Rect::new(
                    cover.x as f32 - bx,
                    cover.y as f32 - by,
                    cover.w as f32,
                    cover.h as f32,
                );
                let nx = |x: f32| (f64::from(x) - cover.x) / cover.w.max(1.0);
                let ny = |y: f32| (f64::from(y) - cover.y) / cover.h.max(1.0);
                let stats = bd.luma.stats(nx(bx), ny(by), nx(bx + w), ny(by + h));
                let (texture, saturated) = lens_texture(&bd.soft);
                Some((texture, saturated, tex, stats))
            }
            _ => None,
        };
        // Tint over the refraction, or the tonal fill.
        let fill = |snap: &gtk::Snapshot| {
            match &lens {
                Some((_, _, _, stats)) => {
                    let a = t.glass_alpha(stats.0, stats.1, key.variant == GlassVariant::Tinted);
                    // One node for tint and film: the film sits on the tint.
                    let film = t.film.a;
                    let out = a + film * (1.0 - a);
                    if out > 0.0 && key.variant != GlassVariant::Accent {
                        snap.append_color(&rgba_a(t.glass_tint.mix(t.film.rgb, film / out), out), &bounds);
                    } else {
                        snap.append_color(&rgba_a(t.glass_tint, a), &bounds);
                        snap.append_color(&rgba(t.accent_soft), &bounds);
                        snap.append_color(&rgba(t.film), &bounds);
                    }
                }
                None => {
                    // The highest one lies over other content.
                    let base = if key.elevation >= 3 { Rgba::opaque(t.solid_high) } else { solid_fill(t, key.variant) };
                    snap.append_color(&rgba(base), &bounds);
                    if key.variant == GlassVariant::Accent {
                        snap.append_color(&rgba(t.accent_soft), &bounds);
                    }
                }
            }
        };
        let centre = graphene::Point::new(w / 2.0, h / 2.0);
        // The backdrop, magnified so its rim is displaced by `d` px.
        let refract = |snap: &gtk::Snapshot, d: f32| {
            let Some((texture, saturated, tex, _)) = &lens else { return };
            if !saturated {
                snap.push_color_matrix(&saturation_matrix(LENS_SATURATION, 1.0), &graphene::Vec4::new(0.0, 0.0, 0.0, 0.0));
            }
            let (sx, sy) = ring_scale(w, h, d);
            snap.save();
            snap.translate(&centre);
            snap.scale(sx, sy);
            snap.translate(&graphene::Point::new(-centre.x(), -centre.y()));
            snap.append_scaled_texture(texture, gsk::ScalingFilter::Linear, tex);
            snap.restore();
            if !saturated {
                snap.pop();
            }
        };
        let band = REFRACT_BAND.min(w.min(h) * 0.3);
        let max_px = REFRACT_PX * (band / REFRACT_BAND);
        let rings = if band < 4.0 || key.quiet || lens.is_none() { 0 } else { RINGS };
        let rim_w = if !lit { 0.0 } else if t.is_dark { 1.0 } else { 1.25 };

        // ---- Under: depth and the outermost pixel ----
        let snap = gtk::Snapshot::new();
        if elev.shadow_alpha > 0.0 && lit {
            let a = t.shadow.a * f64::from(elev.shadow_alpha / 0.34);
            snap.append_outset_shadow(&outline, &rgba_a(t.shadow.rgb, a), 0.0, elev.shadow_y, 0.0, elev.shadow_blur);
            snap.append_outset_shadow(&outline, &rgba_a(t.shadow.rgb, a * 1.1), 0.0, 1.0, 0.0, 2.0);
        } else if elev.shadow_alpha > 0.0 {
            snap.append_outset_shadow(&outline, &rgba_a(t.shadow.rgb, 0.18), 0.0, 2.0, 0.0, 6.0);
        }
        if lit {
            let a = f64::from(elev.rim_alpha) / 0.26 * t.rim_light.a;
            snap.push_rounded_clip(&outline);
            refract(&snap, if rings == 0 { 0.0 } else { max_px });
            fill(&snap);
            // Base rim everywhere (very faint); the lit part is drawn per frame.
            snap.append_color(&rgba_a(white, a * 0.22), &bounds);
            snap.pop();
        }
        let under = snap.to_node();

        // ---- Body ----
        let snap = gtk::Snapshot::new();
        snap.push_rounded_clip(&rounded(0.0, 0.0, w, h, radii, rim_w));
        // Concentric rings, each magnified a little less, down to the undistorted centre. Every
        // clip lies inside the one before it, which renderers apply without an offscreen (a
        // rectangular cut through a rounded corner would need one).
        for i in 0..rings {
            let inset = (band * i as f32 / rings as f32).max(rim_w);
            snap.push_rounded_clip(&rounded(0.0, 0.0, w, h, radii, inset));
            refract(&snap, ring_displacement(i, rings, max_px));
        }
        if rings > 0 {
            snap.push_rounded_clip(&rounded(0.0, 0.0, w, h, radii, band));
        }
        refract(&snap, 0.0);
        for _ in 0..if rings > 0 { rings + 1 } else { 0 } {
            snap.pop();
        }
        fill(&snap);
        if lit {
            // The slab's thickness darkens the edge a touch.
            if glassy && !key.quiet {
                let a = if t.is_dark { 0.20 } else { 0.06 };
                snap.append_inset_shadow(&outline, &rgba_a(crate::theme::color::Rgb::BLACK, a), 0.0, 0.0, 0.0, 10.0);
            }
            // Top inner glow and bottom inner shade, as gradients over their own strips (the
            // profile of a 28 px and a 22 px blurred inset shadow, without blurring the slab).
            let glow = t.glow.a * f64::from(elev.glow_alpha / 0.22);
            let depth = 26.0f32.min(h);
            snap.append_linear_gradient(
                &graphene::Rect::new(0.0, 0.0, w, depth),
                &graphene::Point::new(0.0, 0.0),
                &graphene::Point::new(0.0, depth),
                &falloff(t.glow.rgb, glow, [0.39, 0.23, 0.09]),
            );
            snap.append_linear_gradient(
                &graphene::Rect::new(0.0, h - depth, w, depth),
                &graphene::Point::new(0.0, h),
                &graphene::Point::new(0.0, h - depth),
                &falloff(t.shade.rgb, t.shade.a * 0.35, [0.57, 0.30, 0.10]),
            );
            snap.append_inset_shadow(&outline, &rgba(t.shade), 0.0, -1.0 - rim_w, 0.0, 0.0);
        }
        snap.pop();
        Slab { key, under, body: snap.to_node() }
    }

    /// The card material (see the module docs): soft shadow, flat fill, hairline, content.
    #[allow(clippy::too_many_arguments)]
    fn draw_card(
        &self,
        snap: &gtk::Snapshot,
        w: f32,
        h: f32,
        radii: [f32; 4],
        t: &LensTokens,
        level: GlassLevel,
        variant: GlassVariant,
    ) {
        let imp = self.imp();
        let outline = rounded(0.0, 0.0, w, h, radii, 0.0);
        let black = crate::theme::color::Rgb::BLACK;
        let (dy, blur, a) = match imp.elevation.get() {
            0 => (0.0, 0.0, 0.0),
            1 => (1.0, 3.0, 0.5),
            2 => (2.0, 8.0, 0.75),
            _ => (10.0, 28.0, 1.0),
        };
        if a > 0.0 {
            let base = if t.is_dark { 0.30 } else { 0.10 };
            snap.append_outset_shadow(&outline, &rgba_a(black, base * a), 0.0, dy, 0.0, blur);
            snap.append_outset_shadow(&outline, &rgba_a(black, base * 0.5), 0.0, 0.5, 0.0, 1.0);
        }
        let bounds = graphene::Rect::new(0.0, 0.0, w, h);
        snap.push_rounded_clip(&outline);
        // Elevation 3 floats over other content (command bar, sheets): always opaque.
        let fill = if imp.elevation.get() >= 3 {
            Rgba::opaque(if t.is_dark { t.solid_high } else { crate::theme::color::Rgb::WHITE })
        } else {
            card_fill(t, variant, level)
        };
        snap.append_color(&rgba(fill), &bounds);
        if variant == GlassVariant::Accent {
            snap.append_color(&rgba(t.accent_soft), &bounds);
        }
        snap.pop();
        if level != GlassLevel::Solid || !t.is_dark {
            let line = rgba(card_hairline(t));
            snap.append_border(&outline, &[1.0; 4], &[line; 4]);
        }
        if let Some(c) = imp.child.borrow().as_ref() {
            if imp.clip_content.get() {
                snap.push_rounded_clip(&outline);
                self.snapshot_child(c, snap);
                snap.pop();
            } else {
                self.snapshot_child(c, snap);
            }
        }
    }

    /// The specular light on the rim: a radial highlight at the light-facing rim point and a
    /// dimmer one opposite. Painted under the body, so only the outer pixel shows, and only in
    /// the strips that hold the rim.
    #[allow(clippy::too_many_arguments)]
    fn draw_rim_light(&self, snap: &gtk::Snapshot, w: f32, h: f32, radii: [f32; 4], t: &LensTokens, rim_alpha: f32, follows: bool) {
        let imp = self.imp();
        let l = imp.light.get();
        let dir = if follows { (l[0], l[1]) } else { DEFAULT_LIGHT };
        let (hx, hy) = rim_point(f64::from(w), f64::from(h), dir);
        let (ox, oy) = (f64::from(w) - hx, f64::from(h) - hy);
        let white = crate::theme::color::Rgb::WHITE;
        let a = f64::from(rim_alpha) / 0.26 * t.rim_light.a;
        let glow = if follows { imp.glow.get()[2] } else { 0.0 };
        let peak = (a * (2.6 + 0.8 * glow)).min(1.0);
        let reach = (w.max(h) * 0.62).clamp(40.0, 520.0);
        let radius = radii.iter().copied().fold(0.0f32, f32::max);
        for strip in edge_strips(w, h, ring_reach(radius, 2.0)) {
            snap.append_radial_gradient(
                &strip,
                &graphene::Point::new(hx as f32, hy as f32),
                reach,
                reach,
                0.0,
                1.0,
                &[
                    gsk::ColorStop::new(0.0, rgba_a(white, peak)),
                    gsk::ColorStop::new(0.35, rgba_a(white, peak * 0.45)),
                    gsk::ColorStop::new(1.0, rgba_a(white, 0.0)),
                ],
            );
            snap.append_radial_gradient(
                &strip,
                &graphene::Point::new(ox as f32, oy as f32),
                reach * 0.55,
                reach * 0.55,
                0.0,
                1.0,
                &[
                    gsk::ColorStop::new(0.0, rgba_a(white, peak * 0.38)),
                    gsk::ColorStop::new(1.0, rgba_a(white, 0.0)),
                ],
            );
        }
    }
}

/// Gradient stops that fall off like a blurred edge: `k` at 0, 0.27 and 0.57 of the way, then 0.
fn falloff(c: crate::theme::color::Rgb, a: f64, k: [f64; 3]) -> [gsk::ColorStop; 4] {
    [
        gsk::ColorStop::new(0.0, rgba_a(c, a * k[0])),
        gsk::ColorStop::new(0.27, rgba_a(c, a * k[1])),
        gsk::ColorStop::new(0.57, rgba_a(c, a * k[2])),
        gsk::ColorStop::new(1.0, rgba_a(c, 0.0)),
    ]
}

/// `design::glass_surface(&child)`: a clear glass surface around `child` (elevation 2,
/// 28 px corners, no padding).
pub fn glass_surface(child: &impl IsA<gtk::Widget>) -> GlassSurface {
    GlassSurface::with_child(child)
}

/// A glass panel with a box inside: `(surface, box)`. `padding` px all round, corners
/// `radius`; the box's children use [`super::tokens::concentric`] radii.
pub fn glass_panel(orientation: gtk::Orientation, spacing: i32, padding: i32, radius: f32) -> (GlassSurface, gtk::Box) {
    let b = gtk::Box::new(orientation, spacing);
    let g = GlassSurface::with_child(&b);
    g.set_padding_all(padding);
    g.set_radius(radius);
    (g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refraction_is_strongest_at_the_rim_and_zero_in_the_centre() {
        assert_eq!(ring_displacement(0, 8, 12.0), 12.0);
        assert_eq!(ring_displacement(8, 8, 12.0), 0.0);
        let mut last = f32::MAX;
        for i in 0..=8 {
            let d = ring_displacement(i, 8, 12.0);
            assert!(d <= last);
            last = d;
        }
        // Steps shrink toward the centre (quadratic falloff).
        assert!(ring_displacement(0, 8, 12.0) - ring_displacement(1, 8, 12.0) > ring_displacement(6, 8, 12.0) - ring_displacement(7, 8, 12.0));
        assert_eq!(ring_displacement(3, 0, 12.0), 0.0);
    }

    #[test]
    fn rings_never_fold_the_backdrop() {
        let step = REFRACT_BAND / RINGS as f32;
        for i in 0..RINGS {
            let d = ring_displacement(i, RINGS, REFRACT_PX) - ring_displacement(i + 1, RINGS, REFRACT_PX);
            assert!(d <= step, "ring {i}: {d} px over {step} px");
        }
    }

    #[test]
    fn ring_scale_displaces_each_edge_by_d() {
        let (sx, sy) = ring_scale(200.0, 100.0, 10.0);
        assert!((sx - 1.1).abs() < 1e-6 && (sy - 1.2).abs() < 1e-6);
        // Rim point x=200 maps to texture x = 100 + 100 / 1.1, i.e. ~9.1 px inward.
        let shown = 100.0 + 100.0 / sx;
        assert!((200.0 - shown - 9.09).abs() < 0.01);
    }

    #[test]
    fn radii_clamp_to_half_the_short_side() {
        assert_eq!(clamp_radii([shape::FULL; 4], 120.0, 44.0), [22.0; 4]);
        assert_eq!(clamp_radii([8.0, -2.0, 30.0, 0.0], 100.0, 100.0), [8.0, 0.0, 30.0, 0.0]);
        let r = rounded(0.0, 0.0, 100.0, 40.0, [20.0; 4], 6.0);
        assert_eq!(r.bounds().width(), 88.0);
        assert_eq!(r.corner()[0].width(), 14.0);
    }

    #[test]
    fn rim_point_faces_the_light() {
        let (x, y) = rim_point(200.0, 100.0, (0.0, -1.0));
        assert!((x - 100.0).abs() < 1e-9 && y.abs() < 1e-9);
        let (x, y) = rim_point(200.0, 100.0, (3.0, 0.0));
        assert!((x - 200.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
    }

    #[test]
    fn saturation_matrix_keeps_greys_and_alpha() {
        let m = saturation_matrix(1.5, 1.0);
        let grey = graphene::Vec4::new(0.4, 0.4, 0.4, 0.7);
        let out = m.transform_vec4(&grey);
        assert!((out.x() - 0.4).abs() < 1e-5 && (out.y() - 0.4).abs() < 1e-5 && (out.w() - 0.7).abs() < 1e-6);
        // A reddish colour gets redder.
        let c = m.transform_vec4(&graphene::Vec4::new(0.6, 0.4, 0.4, 1.0));
        assert!(c.x() > 0.6 && c.y() < 0.4);
    }
}
