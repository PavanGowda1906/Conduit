//! The widget that shows a [`Session`]: the picture at its true aspect or pixel for pixel, exact sizes
//! under fractional scaling, and the way back from a pointer position to a point on the phone.

use super::input::{Input, InputOptions};
use super::session::Session;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// The view's size has to stay the same this long before a flexible display is asked to follow. The
/// server waits another 300 ms by itself.
const RESIZE_AFTER: Duration = Duration::from_millis(120);
/// How long the old picture is stretched over the new size while the phone's answer is on its way.
const RESIZE_ANSWER: Duration = Duration::from_secs(2);
/// An encoder may round the asked size to its block size: up to this much less is still "that size".
const BLOCK: f64 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    /// The whole picture at its own aspect, centred.
    #[default]
    Contain,
    /// The display takes the view's size: pixel for pixel once it has, the last picture stretched
    /// until then. For [`Session`]s with a flexible virtual display.
    Fill,
}

/// Where the picture is drawn, in the widget's own (logical) coordinates. Views that draw the
/// picture themselves describe it with this for [`Input`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Clockwise degrees (0, 90, 180, 270) the view turned the picture by; [`Surface`] never does.
    pub turn: u16,
}

impl Placement {
    /// The point as fractions of the picture; `None` outside of it.
    pub fn fraction(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (u, v) = self.unbounded(x, y)?;
        ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then(|| self.unturned(u, v))
    }

    /// The nearest point of the picture: a drag that left it goes on along the edge.
    pub fn clamped(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        self.unbounded(x, y).map(|(u, v)| self.unturned(u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)))
    }

    fn unturned(&self, u: f64, v: f64) -> (f64, f64) {
        match self.turn {
            90 => (v, 1.0 - u),
            180 => (1.0 - u, 1.0 - v),
            270 => (1.0 - v, u),
            _ => (u, v),
        }
    }

    /// A movement in the view as a movement on the phone.
    pub fn unturned_delta(&self, dx: f64, dy: f64) -> (f64, f64) {
        match self.turn {
            90 => (dy, -dx),
            180 => (-dx, -dy),
            270 => (-dy, dx),
            _ => (dx, dy),
        }
    }

    fn unbounded(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        (self.width > 0.0 && self.height > 0.0 && x.is_finite() && y.is_finite())
            .then(|| ((x - self.x) / self.width, (y - self.y) / self.height))
    }
}

/// Whole device pixels in a logical size.
pub fn pixels(width: f64, height: f64, scale: f64) -> (u32, u32) {
    // The tolerance absorbs 1/120 steps of the scale; the casts are in range for any real window.
    let px = |v: f64| (v * scale + 0.01).floor().clamp(0.0, 65_535.0) as u32;
    (px(width), px(height))
}

/// Places a picture of `picture` pixels in a view of `view` logical size whose top left corner is at
/// `origin` in its window. Edges fall on device pixels, so nothing is blurred by half a pixel.
/// `stretch`: the display is changing its size and the old picture fills in ([`Fit::Fill`] only).
pub fn place(
    view: (f64, f64),
    origin: (f64, f64),
    scale: f64,
    picture: (u32, u32),
    fit: Fit,
    stretch: bool,
) -> Placement {
    let (vw, vh) = (view.0 * scale, view.1 * scale);
    let (pw, ph) = (f64::from(picture.0), f64::from(picture.1));
    if !(vw >= 1.0 && vh >= 1.0 && pw >= 1.0 && ph >= 1.0) {
        return Placement::default();
    }
    let near = |a: f64, b: f64, less: f64| b <= a + 0.5 && a - b < less;
    let native = match fit {
        Fit::Fill => near(vw, pw, BLOCK) && near(vh, ph, BLOCK),
        // A window made for the picture's size: don't resample it for a rounding error.
        Fit::Contain => near(vw, pw, 1.5) && near(vh, ph, 1.5),
    };
    let (w, h) = if native {
        (pw, ph)
    } else if fit == Fit::Fill && stretch {
        (vw, vh)
    } else {
        let s = (vw / pw).min(vh / ph);
        ((pw * s).round().max(1.0), (ph * s).round().max(1.0))
    };
    // Centred, then moved to the window's device pixel grid.
    let snap = |free: f64, at: f64| {
        let at = at * scale;
        ((at + free / 2.0).round() - at) / scale
    };
    Placement { x: snap(vw - w, origin.0), y: snap(vh - h, origin.1), width: w / scale, height: h / scale, turn: 0 }
}

/// Turns a stream of view sizes into few display sizes. Pure: the caller runs the timers.
#[derive(Debug, Default)]
struct Resizer {
    wanted: Option<(u32, u32)>,
    sent: Option<(u32, u32)>,
    token: u64,
}

impl Resizer {
    /// The view has this many pixels now. `Some(token)`: call [`Resizer::due`] with it after
    /// [`RESIZE_AFTER`].
    fn wants(&mut self, (w, h): (u32, u32)) -> Option<u64> {
        // Video encoders take even sizes only.
        let size = (w & !1, h & !1);
        if size.0 == 0 || size.1 == 0 || self.wanted == Some(size) {
            return None;
        }
        self.wanted = Some(size);
        self.token += 1;
        (self.sent != Some(size)).then_some(self.token)
    }

    /// The size to send, unless a newer one came meanwhile.
    fn due(&mut self, token: u64) -> Option<(u32, u32)> {
        if token != self.token || self.sent == self.wanted {
            return None;
        }
        self.sent = self.wanted;
        self.sent
    }
}

/// How a [`Surface`] behaves.
pub struct SurfaceOptions {
    pub fit: Fit,
    pub input: InputOptions,
}

impl SurfaceOptions {
    /// The phone's own screen: true aspect, right click is Back, typing follows the desktop's layout.
    pub fn mirror() -> SurfaceOptions {
        SurfaceOptions { fit: Fit::Contain, input: InputOptions::phone() }
    }

    /// PC Mode on a flexible display: pixel for pixel, all mouse buttons and a hardware keyboard.
    pub fn desktop(right_click: conduit_scrcpy::pcmode::PcModeRightClick) -> SurfaceOptions {
        SurfaceOptions { fit: Fit::Fill, input: InputOptions::desktop(right_click) }
    }
}

type OnPixels = Rc<dyn Fn(u32, u32)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Surface {
        pub session: RefCell<Option<Rc<Session>>>,
        pub session_handler: Cell<u64>,
        pub paintable: RefCell<Option<(gdk::Paintable, Vec<glib::SignalHandlerId>)>>,
        pub fit: Cell<Fit>,
        pub input: RefCell<Option<Rc<Input>>>,
        pub pixels: Cell<(u32, u32)>,
        pub on_pixels: RefCell<Vec<OnPixels>>,
        pub(super) resizer: RefCell<Resizer>,
        /// The phone was asked for another size and has not answered yet (or the view is still moving).
        pub stretch: Cell<bool>,
        pub scale_watch: RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Surface {
        const NAME: &'static str = "ConduitPhoneSurface";
        type Type = super::Surface;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("phonesurface");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for Surface {
        fn constructed(&self) {
            self.parent_constructed();
            let w = self.obj();
            w.set_focusable(true);
            w.set_overflow(gtk::Overflow::Hidden);
            w.set_hexpand(true);
            w.set_vexpand(true);
        }

        fn dispose(&self) {
            self.input.take();
            self.obj().set_paintable(None);
            if let Some(s) = self.session.take() {
                s.disconnect_changed(self.session_handler.get());
            }
        }
    }

    impl WidgetImpl for Surface {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            match self.fit.get() {
                Fit::Contain => gtk::SizeRequestMode::HeightForWidth,
                Fit::Fill => gtk::SizeRequestMode::ConstantSize,
            }
        }

        /// The natural size keeps the picture's aspect; any size is fine.
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let natural = self.obj().picture().filter(|_| self.fit.get() == Fit::Contain).map_or(0.0, |(w, h)| {
                let (w, h) = (f64::from(w), f64::from(h));
                let across = f64::from(for_size);
                match (orientation, for_size > 0) {
                    (gtk::Orientation::Horizontal, true) => across * w / h,
                    (gtk::Orientation::Horizontal, false) => w / self.obj().scale(),
                    (_, true) => across * h / w,
                    (_, false) => h / self.obj().scale(),
                }
            });
            // In range: pictures are at most 65535 pixels wide.
            (0, natural.round().clamp(0.0, 100_000.0) as i32, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.obj().size_changed();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let Some(p) = self.paintable.borrow().as_ref().map(|(p, _)| p.clone()) else { return };
            let at = obj.placement();
            if at.width <= 0.0 {
                return;
            }
            snapshot.save();
            snapshot.translate(&graphene::Point::new(at.x as f32, at.y as f32));
            p.snapshot(snapshot.upcast_ref::<gdk::Snapshot>(), at.width, at.height);
            snapshot.restore();
        }

        fn realize(&self) {
            self.parent_realize();
            let obj = self.obj();
            if let Some(s) = obj.native().and_then(|n| n.surface()) {
                // Moved to a monitor with another scale: the same logical size has other pixels.
                let weak = obj.downgrade();
                let id = s.connect_scale_notify(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.size_changed();
                        w.queue_draw();
                    }
                });
                *self.scale_watch.borrow_mut() = Some((s, id));
            }
        }

        fn unrealize(&self) {
            if let Some((s, id)) = self.scale_watch.take() {
                s.disconnect(id);
            }
            self.parent_unrealize();
        }
    }
}

glib::wrapper! {
    pub struct Surface(ObjectSubclass<imp::Surface>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Surface {
    /// A view of `session` that also sends input to it. Focus it (a click does) for the keyboard.
    pub fn new(session: &Rc<Session>, options: SurfaceOptions) -> Surface {
        let w: Surface = glib::Object::new();
        let imp = w.imp();
        imp.fit.set(options.fit);
        *imp.session.borrow_mut() = Some(Rc::clone(session));
        let weak = w.downgrade();
        imp.session_handler.set(session.connect_changed(move || {
            if let Some(w) = weak.upgrade() {
                w.session_changed();
            }
        }));
        let weak = w.downgrade();
        let place = move || weak.upgrade().map(|w| w.placement()).unwrap_or_default();
        let input = Input::attach(&w, session, options.input, place);
        input.take_drops();
        *imp.input.borrow_mut() = Some(input);
        w.session_changed();
        w
    }

    pub fn session(&self) -> Option<Rc<Session>> {
        self.imp().session.borrow().clone()
    }

    pub fn input(&self) -> Option<Rc<Input>> {
        self.imp().input.borrow().clone()
    }

    /// Game mode ([`super::Game`] has the rest, by way of [`Input::game`]).
    pub fn set_game(&self, on: bool) {
        if let Some(i) = self.input() {
            i.game().set(on);
        }
    }

    pub fn is_game(&self) -> bool {
        self.input().is_some_and(|i| i.game().is_on())
    }

    /// Why game mode can't work now, ready to show.
    pub fn game_available(&self) -> Result<(), String> {
        self.input().map_or_else(|| Err("Nothing is shown.".into()), |i| i.game().available())
    }

    /// The view's size in device pixels, exact under fractional scaling. (0, 0) before the first
    /// layout. PC Mode starts its display with it.
    pub fn pixel_size(&self) -> (u32, u32) {
        self.imp().pixels.get()
    }

    /// Calls `f` with every new [`Surface::pixel_size`].
    pub fn connect_pixel_size(&self, f: impl Fn(u32, u32) + 'static) {
        self.imp().on_pixels.borrow_mut().push(Rc::new(f));
    }

    /// Where the picture is, for overlays that follow its edge.
    pub fn placement(&self) -> Placement {
        let Some(picture) = self.picture() else { return Placement::default() };
        let view = (f64::from(self.width()), f64::from(self.height()));
        place(view, self.origin(), self.scale(), picture, self.imp().fit.get(), self.imp().stretch.get())
    }

    fn picture(&self) -> Option<(u32, u32)> {
        let p = self.imp().paintable.borrow();
        let p = &p.as_ref()?.0;
        let side = |v: i32| u32::try_from(v).ok().filter(|v| *v > 0);
        Some((side(p.intrinsic_width())?, side(p.intrinsic_height())?))
    }

    /// Device pixels per logical pixel; GTK's rounded number before the window exists.
    fn scale(&self) -> f64 {
        let s = self.native().and_then(|n| n.surface()).map(|s| s.scale());
        s.filter(|s| s.is_finite() && *s > 0.0).unwrap_or_else(|| f64::from(self.scale_factor().max(1)))
    }

    /// The top left corner in the window's surface.
    fn origin(&self) -> (f64, f64) {
        let Some(native) = self.native() else { return (0.0, 0.0) };
        let (dx, dy) = native.surface_transform();
        self.compute_point(&native, &graphene::Point::zero())
            .map_or((0.0, 0.0), |p| (f64::from(p.x()) + dx, f64::from(p.y()) + dy))
    }

    fn set_paintable(&self, new: Option<gdk::Paintable>) {
        let slot = &self.imp().paintable;
        if slot.borrow().as_ref().map(|(p, _)| p) == new.as_ref() {
            return;
        }
        if let Some((old, handlers)) = slot.take() {
            for h in handlers {
                old.disconnect(h);
            }
        }
        if let Some(p) = new {
            let weak = self.downgrade();
            let contents = p.connect_invalidate_contents(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.queue_draw();
                }
            });
            let weak = self.downgrade();
            let size = p.connect_invalidate_size(move |_| {
                if let Some(w) = weak.upgrade() {
                    // The answer to a resize, or the phone turned.
                    w.imp().stretch.set(false);
                    w.queue_resize();
                }
            });
            *slot.borrow_mut() = Some((p, vec![contents, size]));
        }
        self.queue_resize();
    }

    fn session_changed(&self) {
        let session = self.session();
        self.set_paintable(session.as_ref().and_then(|s| s.paintable()));
    }

    fn size_changed(&self) {
        let imp = self.imp();
        let size = pixels(f64::from(self.width()), f64::from(self.height()), self.scale());
        if size.0 == 0 || size.1 == 0 || imp.pixels.replace(size) == size {
            return;
        }
        let fs = imp.on_pixels.borrow().clone();
        for f in fs {
            f(size.0, size.1);
        }
        if imp.fit.get() != Fit::Fill {
            return;
        }
        let Some(token) = imp.resizer.borrow_mut().wants(size) else { return };
        imp.stretch.set(true);
        let weak = self.downgrade();
        glib::timeout_add_local_once(RESIZE_AFTER, move || {
            let Some(w) = weak.upgrade() else { return };
            let due = w.imp().resizer.borrow_mut().due(token);
            let (Some((x, y)), Some(s)) = (due, w.session()) else { return };
            s.resize_display(x, y);
            let weak = w.downgrade();
            glib::timeout_add_local_once(RESIZE_ANSWER, move || {
                let Some(w) = weak.upgrade() else { return };
                // The phone kept its size: show the truth instead of a distorted picture.
                if w.imp().resizer.borrow().token == token && w.imp().stretch.replace(false) {
                    w.queue_draw();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALES: [f64; 3] = [1.0, 1.25, 1.5];

    fn on_grid(v: f64) -> bool {
        (v - v.round()).abs() < 1e-6
    }

    #[test]
    fn letterbox_mapping_at_fractional_scales_and_after_rotation() {
        for scale in SCALES {
            for picture in [(1080, 2400), (2400, 1080)] {
                let (view, origin) = ((800.0, 600.0), (13.0, 47.0));
                let p = place(view, origin, scale, picture, Fit::Contain, false);
                // Centred at the true aspect (within the rounding to whole pixels) and on the grid.
                let aspect = f64::from(picture.0) / f64::from(picture.1);
                assert!((p.width / p.height - aspect).abs() < 0.01, "{scale} {p:?}");
                assert!((p.x * 2.0 + p.width - view.0).abs() <= 1.0 / scale + 1e-9, "{scale} {p:?}");
                for edge in [(origin.0 + p.x), (origin.0 + p.x + p.width), (origin.1 + p.y), (origin.1 + p.y + p.height)] {
                    assert!(on_grid(edge * scale), "{scale} {p:?}");
                }
                // Corners and centre map to themselves, whatever the scale.
                assert_eq!(p.fraction(p.x, p.y), Some((0.0, 0.0)));
                let mid = p.fraction(p.x + p.width / 2.0, p.y + p.height / 2.0).expect("centre");
                assert!((mid.0 - 0.5).abs() < 1e-9 && (mid.1 - 0.5).abs() < 1e-9);
                // The bars are not part of the phone, but a drag slides along the edge.
                let bar = if picture.0 < picture.1 { (1.0, 300.0) } else { (400.0, 1.0) };
                assert_eq!(p.fraction(bar.0, bar.1), None);
                let edge = p.clamped(bar.0, bar.1).expect("clamped");
                assert!(edge.0 == 0.0 || edge.1 == 0.0);
            }
        }
    }

    #[test]
    fn a_view_may_turn_the_picture() {
        // The phone's top left corner is drawn top right, bottom right, bottom left.
        let at = |turn, x, y| Placement { x: 0.0, y: 0.0, width: 200.0, height: 100.0, turn }.fraction(x, y);
        assert_eq!(at(90, 200.0, 0.0), Some((0.0, 0.0)));
        assert_eq!(at(180, 200.0, 100.0), Some((0.0, 0.0)));
        assert_eq!(at(270, 0.0, 100.0), Some((0.0, 0.0)));
        // From that corner along the phone's x axis.
        assert_eq!(at(90, 200.0, 50.0), Some((0.5, 0.0)));
        let p = Placement { turn: 90, ..Placement::default() };
        assert_eq!(p.unturned_delta(0.0, 1.0), (1.0, 0.0), "down in the view is right on the phone");
    }

    #[test]
    fn a_display_of_the_views_size_is_drawn_pixel_for_pixel() {
        for scale in SCALES {
            let view = (1001.0, 700.0);
            let px = pixels(view.0, view.1, scale);
            assert_eq!(px.0, (1001.0 * scale).floor() as u32);
            // Even sizes, and an encoder that wants blocks of 16.
            for picture in [(px.0 & !1, px.1 & !1), (px.0 & !15, px.1 & !15)] {
                let p = place(view, (10.0, 3.0), scale, picture, Fit::Fill, false);
                assert!((p.width * scale - f64::from(picture.0)).abs() < 1e-6, "{scale} {picture:?} {p:?}");
                assert!((p.height * scale - f64::from(picture.1)).abs() < 1e-6);
                assert!(on_grid((10.0 + p.x) * scale) && on_grid((3.0 + p.y) * scale));
            }
        }
        // 1.5 at an odd width: 1501.5 device pixels hold 1501 whole ones.
        assert_eq!(pixels(1001.0, 700.0, 1.5), (1501, 1050));
        assert_eq!(pixels(800.0, 600.0, 1.25), (1000, 750));
    }

    #[test]
    fn while_the_display_follows_the_last_picture_fills_the_view() {
        let p = place((900.0, 500.0), (0.0, 0.0), 1.0, (1280, 720), Fit::Fill, true);
        assert_eq!((p.x, p.y, p.width, p.height), (0.0, 0.0, 900.0, 500.0));
        // No answer: true aspect again.
        let p = place((900.0, 500.0), (0.0, 0.0), 1.0, (1280, 720), Fit::Fill, false);
        assert_eq!((p.width, p.height), (889.0, 500.0));
        assert_eq!(place((0.0, 0.0), (0.0, 0.0), 1.0, (1, 1), Fit::Fill, false).fraction(0.0, 0.0), None);
        assert_eq!(p.fraction(f64::NAN, 1.0), None);
    }

    #[test]
    fn many_sizes_become_one_request() {
        let mut r = Resizer::default();
        let tokens: Vec<u64> = (0..30).filter_map(|n| r.wants((1000 + n * 4, 701))).collect();
        assert_eq!(tokens.len(), 30);
        let sent: Vec<_> = tokens.iter().filter_map(|t| r.due(*t)).collect();
        assert_eq!(sent, vec![(1116, 700)], "the last one only, and even");
        // The same size again, or back to it before the timer: nothing.
        assert_eq!(r.wants((1117, 700)), None);
        let away = r.wants((900, 700)).expect("token");
        assert_eq!(r.wants((1116, 700)), None);
        assert_eq!(r.due(away), None);
        assert_eq!(r.wants((0, 0)), None);
    }
}
