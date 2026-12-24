//! [`AmbientLayer`]: the window-root widget that paints the Lens backdrop plane and drives the
//! glass light physics. Put it at the root of the window content:
//!
//! ```ignore
//! let ambient = design::ambient::AmbientLayer::new();
//! ambient.set_child(Some(&toolbar_view));
//! window.set_content(Some(&ambient));
//! ```
//!
//! What it paints depends on the resolved glass level:
//!
//! * **Glass, compositor blurs the window** (Hyprland, or "Liquid glass" on a compositor with
//!   blur): only the Lens scrim at the solved window alpha, so the real, compositor-blurred
//!   desktop shows through. Glass surfaces still refract the wallpaper texture (when the
//!   wallpaper was found it is what sits behind the window; otherwise the procedural scene).
//! * **Glass, no compositor blur**: the frosted backdrop (wallpaper or procedural scene, heavily
//!   blurred and saturated) under the Lens scrim, whose alpha is solved against the brightest
//!   region so the faintest ink keeps 4.5:1.
//! * **Reduced**: the same plane under a much denser scrim; surfaces are tonal.
//! * **Solid**: the plain Lens base colour.
//!
//! It also owns the pointer: one motion controller (capture phase) feeds every glass surface
//! inside it, and one frame-clock tick callback steps their light springs, stopping as soon as
//! everything settles (no idle wakeups). With the card fallback ([`material::refraction`] off)
//! there is no pointer light, so no tick runs at all; quiet glass ([`material::quiet_glass`],
//! while video plays) stops it as well.
//!
//! Sizing: the layer reports no minimum and gives its child at least the child's own minimum,
//! clipping any overflow. A tiling compositor that forces the window smaller than the content
//! (Hyprland does) therefore clips instead of tripping GTK's "allocation too small" warnings.

use super::backdrop::{self, BackdropKey, Rect};
use super::glass::GlassLevel;
use super::material;
use super::motion;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};

/// Window class added while an ambient layer is the window's content.
pub const WINDOW_CLASS: &str = "cg-has-ambient";

thread_local! {
    static AMBIENTS: RefCell<Vec<glib::WeakRef<AmbientLayer>>> = const { RefCell::new(Vec::new()) };
    static LAYOUT_WATCHERS: RefCell<Vec<glib::WeakRef<gtk::Widget>>> = const { RefCell::new(Vec::new()) };
    static HOOKED: Cell<bool> = const { Cell::new(false) };
}

/// Redraws `w` after every relayout of any ambient layer (for overlays that draw from other
/// widgets' bounds, such as callouts: moving widgets are not re-snapshotted by GTK).
pub fn track_layout(w: &impl IsA<gtk::Widget>) {
    LAYOUT_WATCHERS.with(|l| l.borrow_mut().push(w.as_ref().downgrade()));
}

fn relayout_notify() {
    if material::refraction() {
        material::redraw_moved();
    }
    notify_watchers();
}

fn notify_watchers() {
    LAYOUT_WATCHERS.with(|l| {
        let mut v = l.borrow_mut();
        v.retain(|w| match w.upgrade() {
            Some(w) => {
                w.queue_draw();
                true
            }
            None => false,
        });
    });
}

fn ambients() -> Vec<AmbientLayer> {
    AMBIENTS.with(|a| {
        let mut v = a.borrow_mut();
        v.retain(|w| w.upgrade().is_some());
        v.iter().filter_map(|w| w.upgrade()).collect()
    })
}

/// Redraws every ambient layer and glass surface (theme, level or backdrop changed).
pub fn redraw_everything() {
    for a in ambients() {
        a.queue_draw();
        a.ensure_backdrop();
    }
    material::redraw_all();
    notify_watchers();
}

/// How the plane is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaneMode {
    /// Scrim only; the compositor blurs the real desktop behind the window.
    Compositor,
    /// Frosted backdrop + scrim, opaque.
    Painted,
    /// Frosted backdrop + dense scrim.
    Reduced,
    /// Base colour.
    Solid,
}

/// Picks the plane mode for a level and the compositor facts.
pub fn plane_mode(level: GlassLevel, compositor_blurs: bool) -> PlaneMode {
    match level {
        GlassLevel::Glass if compositor_blurs => PlaneMode::Compositor,
        GlassLevel::Glass => PlaneMode::Painted,
        GlassLevel::Reduced => PlaneMode::Reduced,
        GlassLevel::Solid => PlaneMode::Solid,
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct AmbientLayer {
        pub child: RefCell<Option<gtk::Widget>>,
        pub pointer: Cell<Option<(f64, f64)>>,
        pub ticking: Cell<bool>,
        pub last_us: Cell<i64>,
        pub idle: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AmbientLayer {
        const NAME: &'static str = "ConduitAmbientLayer";
        type Type = super::AmbientLayer;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("ambient-layer");
        }
    }

    impl ObjectImpl for AmbientLayer {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_overflow(gtk::Overflow::Hidden);
            AMBIENTS.with(|a| a.borrow_mut().push(obj.downgrade()));
            HOOKED.with(|h| {
                if !h.replace(true) {
                    // The design store calls `redraw_everything` itself on theme changes.
                    backdrop::connect_changed(redraw_everything);
                }
            });
            let motion_ctl = gtk::EventControllerMotion::new();
            motion_ctl.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = obj.downgrade();
            motion_ctl.connect_motion(move |_, x, y| {
                if let Some(a) = weak.upgrade() {
                    a.imp().pointer.set(Some((x, y)));
                    a.kick();
                }
            });
            let weak = obj.downgrade();
            motion_ctl.connect_leave(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.imp().pointer.set(None);
                    a.kick();
                }
            });
            obj.add_controller(motion_ctl);
        }

        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for AmbientLayer {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.child
                .borrow()
                .as_ref()
                .map(|c| c.request_mode())
                .unwrap_or(gtk::SizeRequestMode::ConstantSize)
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match self.child.borrow().as_ref().filter(|c| c.should_layout()) {
                Some(c) => {
                    // The natural size is the child's; the minimum is not enforced on the
                    // window (see the module docs), the child is clipped instead.
                    let (min, nat, _, _) = c.measure(orientation, for_size);
                    (0, nat.max(min), -1, -1)
                }
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(c) = self.child.borrow().as_ref().filter(|c| c.should_layout()) {
                let (min_w, _, _, _) = c.measure(gtk::Orientation::Horizontal, -1);
                let w = width.max(min_w);
                let (min_h, _, _, _) = c.measure(gtk::Orientation::Vertical, w);
                let h = height.max(min_h);
                c.size_allocate(&gtk::Allocation::new(0, 0, w, h), if h == height { baseline } else { -1 });
            }
            relayout_notify();
        }

        fn map(&self) {
            self.parent_map();
            let obj = self.obj();
            obj.ensure_backdrop();
            if let Some(root) = obj.root() {
                root.add_css_class(WINDOW_CLASS);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            obj.paint_plane(snapshot);
            if let Some(c) = self.child.borrow().as_ref() {
                obj.snapshot_child(c, snapshot);
            }
        }
    }
}

glib::wrapper! {
    /// The window-root backdrop plane (see the module docs).
    pub struct AmbientLayer(ObjectSubclass<imp::AmbientLayer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AmbientLayer {
    fn default() -> Self {
        Self::new()
    }
}

fn rgba(c: crate::theme::color::Rgb, a: f64) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, a.clamp(0.0, 1.0) as f32)
}

/// The light theme's thinnest scrim: over a dark wallpaper a thinner one turns the page a muddy
/// grey that dark text is hard to read on.
fn light_floor(is_dark: bool) -> f64 {
    if is_dark { 0.0 } else { 0.88 }
}

impl AmbientLayer {
    pub fn new() -> AmbientLayer {
        glib::Object::new()
    }

    /// An ambient layer around `child`.
    pub fn wrap(child: &impl IsA<gtk::Widget>) -> AmbientLayer {
        let a = AmbientLayer::new();
        a.set_child(Some(child));
        a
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

    /// Where the backdrop image lands in this widget's coordinates (cover-fit).
    pub fn cover(&self) -> Rect {
        let aspect = backdrop::current().map(|b| b.aspect).unwrap_or(1.6);
        backdrop::cover_rect(aspect, f64::from(self.width()), f64::from(self.height()))
    }

    /// The plane mode right now.
    pub fn mode(&self) -> PlaneMode {
        let level = material::level();
        let blurs = super::store()
            .map(|s| {
                let env = s.environment();
                env.compositor.blurs_by_default()
                    || (s.mode() == super::glass::GlassMode::On && env.compositor.can_blur())
            })
            .unwrap_or(false);
        plane_mode(level, blurs)
    }

    /// Requests the backdrop for the current palette (no-op when it is already built).
    pub fn ensure_backdrop(&self) {
        let t = material::lens();
        backdrop::ensure(BackdropKey::new(t.hue, t.is_dark));
    }

    fn paint_plane(&self, snap: &gtk::Snapshot) {
        let (w, h) = (self.width() as f32, self.height() as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let t = material::lens();
        let bounds = graphene::Rect::new(0.0, 0.0, w, h);
        let mode = self.mode();
        let bd = backdrop::current();
        match mode {
            PlaneMode::Solid => {
                snap.append_color(&rgba(t.base, 1.0), &bounds);
                return;
            }
            PlaneMode::Compositor => {
                let a = super::store().map(|s| s.tokens().window.a).unwrap_or(0.74);
                // A desktop we cannot see: keep the solved window alpha, Lens tint.
                snap.append_color(&rgba(t.glass_tint, a.max(t.scrim.a).max(light_floor(t.is_dark))), &bounds);
            }
            PlaneMode::Painted | PlaneMode::Reduced => {
                snap.append_color(&rgba(t.base, 1.0), &bounds);
                let mut max_lum = 0.05;
                if let Some(bd) = bd.as_ref() {
                    let c = self.cover();
                    let r = graphene::Rect::new(c.x as f32, c.y as f32, c.w as f32, c.h as f32);
                    snap.append_scaled_texture(&bd.frost, gsk::ScalingFilter::Linear, &r);
                    max_lum = bd.luma.max();
                }
                let mut a = t.scrim_alpha(max_lum).max(light_floor(t.is_dark));
                if mode == PlaneMode::Reduced {
                    a = a.max(0.88);
                }
                snap.append_color(&rgba(t.glass_tint, a), &bounds);
            }
        }
        if !material::refraction() {
            return;
        }
        // Window light: a soft top glow and a bottom falloff (elevation by light).
        let glow = t.glow;
        snap.append_linear_gradient(
            &graphene::Rect::new(0.0, 0.0, w, 160.0f32.min(h)),
            &graphene::Point::new(0.0, 0.0),
            &graphene::Point::new(0.0, 160.0f32.min(h)),
            &[
                gsk::ColorStop::new(0.0, rgba(glow.rgb, glow.a * if t.is_dark { 0.30 } else { 0.5 })),
                gsk::ColorStop::new(1.0, rgba(glow.rgb, 0.0)),
            ],
        );
        let fall = 220.0f32.min(h);
        snap.append_linear_gradient(
            &graphene::Rect::new(0.0, h - fall, w, fall),
            &graphene::Point::new(0.0, h - fall),
            &graphene::Point::new(0.0, h),
            &[
                gsk::ColorStop::new(0.0, rgba(crate::theme::color::Rgb::BLACK, 0.0)),
                gsk::ColorStop::new(1.0, rgba(crate::theme::color::Rgb::BLACK, if t.is_dark { 0.22 } else { 0.04 })),
            ],
        );
    }

    /// Starts the light tick if anything may move.
    fn kick(&self) {
        let imp = self.imp();
        if !material::refraction()
            || material::is_quiet()
            || material::level() != GlassLevel::Glass
            || !motion::enabled(self)
        {
            return;
        }
        imp.idle.set(0);
        if imp.ticking.replace(true) {
            return;
        }
        imp.last_us.set(0);
        self.add_tick_callback(|amb, clock| {
            let imp = amb.imp();
            let now = clock.frame_time();
            let last = imp.last_us.replace(now);
            let dt = if last == 0 { 1.0 / 60.0 } else { (now - last) as f64 / 1e6 };
            let pointer = imp.pointer.get();
            let mut moving = false;
            let me: &gtk::Widget = amb.upcast_ref();
            for s in material::surfaces() {
                if s.is_mapped() && s.is_ancestor(me) {
                    moving |= s.step_light(amb, pointer, dt);
                }
            }
            if moving {
                imp.idle.set(0);
            } else {
                imp.idle.set(imp.idle.get() + 1);
            }
            if imp.idle.get() > 1 || material::is_quiet() {
                imp.ticking.set(false);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// Puts every surface's light at rest (used when animations are switched off).
    pub fn rest(&self) {
        let me: &gtk::Widget = self.upcast_ref();
        for s in material::surfaces() {
            if s.is_ancestor(me) {
                s.rest_light();
            }
        }
    }
}

/// The nearest ambient layer above `w`.
pub fn ambient_of(w: &impl IsA<gtk::Widget>) -> Option<AmbientLayer> {
    w.as_ref()
        .ancestor(AmbientLayer::static_type())
        .and_then(|a| a.downcast::<AmbientLayer>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_modes() {
        assert_eq!(plane_mode(GlassLevel::Glass, true), PlaneMode::Compositor);
        assert_eq!(plane_mode(GlassLevel::Glass, false), PlaneMode::Painted);
        assert_eq!(plane_mode(GlassLevel::Reduced, true), PlaneMode::Reduced);
        assert_eq!(plane_mode(GlassLevel::Solid, true), PlaneMode::Solid);
    }
}
