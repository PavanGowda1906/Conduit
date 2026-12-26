//! The part of the shell that shows the phone's desktop: any [`gdk::Paintable`], drawn 1:1 on the
//! monitor's own pixels.
//!
//! The area reports its exact size in physical pixels (125 % and other fractional scales
//! included), rounded down to what the phone's encoder can deliver. A phone display of that size
//! is drawn without any scaling. The few rows an encoder cannot use look like part of the taskbar.
//! A picture of another size (while the phone follows a resize, or a display that cannot be
//! resized) is fitted instead.

use super::model::{Bounds, DisplaySize};
use super::style;
use crate::embed::Placement;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Encoders of the phones seen so far take sizes in steps of 2 to 16.
pub const DEFAULT_ALIGNMENT: u32 = 8;
/// A resize is reported once the size was stable this long; the phone rebuilds its display for each.
const SETTLE: Duration = Duration::from_millis(140);

/// The area's physical pixels: how far its first whole pixel is from its corner (logical), and how
/// many whole pixels it has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PixelArea {
    offset: (f64, f64),
    size: (i32, i32),
}

/// `origin` is the widget's corner on the surface; all logical.
fn pixel_area(origin: (f64, f64), size: (f64, f64), scale: f64) -> PixelArea {
    let axis = |o: f64, len: f64| {
        let (start, end) = (o * scale, (o + len) * scale);
        // A hair of tolerance: 45.000000001 is pixel 45.
        let first = (start - 1e-6).ceil();
        let last = (end + 1e-6).floor();
        ((first - start) / scale, (last - first).max(0.0) as i32)
    };
    let (x, w) = axis(origin.0, size.0);
    let (y, h) = axis(origin.1, size.1);
    PixelArea { offset: (x, y), size: (w, h) }
}

/// Where the picture goes, in physical pixels of the area.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// One picture pixel is one monitor pixel.
    exact: bool,
}

fn place(area: (i32, i32), picture: (i32, i32), alignment: u32) -> Option<Place> {
    let ((aw, ah), (pw, ph)) = (area, picture);
    if aw <= 0 || ah <= 0 || pw <= 0 || ph <= 0 {
        return None;
    }
    let slack = i32::try_from(alignment.max(16)).unwrap_or(16);
    if pw <= aw && ph <= ah && aw - pw < slack && ah - ph < slack {
        return Some(Place { x: f64::from((aw - pw) / 2), y: 0.0, w: f64::from(pw), h: f64::from(ph), exact: true });
    }
    let s = (f64::from(aw) / f64::from(pw)).min(f64::from(ah) / f64::from(ph));
    let (w, h) = ((f64::from(pw) * s).round(), (f64::from(ph) * s).round());
    Some(Place { x: ((f64::from(aw) - w) / 2.0).floor(), y: ((f64::from(ah) - h) / 2.0).floor(), w, h, exact: false })
}

fn aligned(size: (i32, i32), alignment: u32, scale: f64) -> Option<DisplaySize> {
    let a = alignment.max(1);
    let down = |v: i32| u32::try_from(v).ok().map(|v| v / a * a).filter(|v| *v >= 64);
    Some(DisplaySize { width: down(size.0)?, height: down(size.1)?, scale })
}

mod imp {
    use super::*;

    type Listener<F> = RefCell<Option<Rc<F>>>;

    #[derive(Default)]
    pub struct DisplayArea {
        pub paintable: RefCell<Option<gdk::Paintable>>,
        pub handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub alignment: Cell<u32>,
        pub reported: Cell<Option<DisplaySize>>,
        pub settle: RefCell<Option<glib::SourceId>>,
        pub on_size: Listener<dyn Fn(DisplaySize)>,
        /// Every allocation (logical), for panels that follow the area.
        pub on_layout: Listener<dyn Fn()>,
        pub surface: RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DisplayArea {
        const NAME: &'static str = "ConduitPcDisplay";
        type Type = super::DisplayArea;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("pc-display");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for DisplayArea {
        fn constructed(&self) {
            self.parent_constructed();
            self.alignment.set(DEFAULT_ALIGNMENT);
            let o = self.obj();
            o.set_focusable(true);
            o.set_hexpand(true);
            o.set_vexpand(true);
            o.set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            self.obj().set_paintable(None);
            if let Some(id) = self.settle.take() {
                id.remove();
            }
        }
    }

    impl WidgetImpl for DisplayArea {
        fn measure(&self, orientation: gtk::Orientation, _for: i32) -> (i32, i32, i32, i32) {
            let min = if orientation == gtk::Orientation::Horizontal { 320 } else { 200 };
            (min, min, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.obj().check_size();
            let f = self.on_layout.borrow().clone();
            if let Some(f) = f {
                f();
            }
        }

        fn realize(&self) {
            self.parent_realize();
            let obj = self.obj();
            if let Some(s) = obj.native().and_then(|n| n.surface()) {
                let weak = obj.downgrade();
                let id = s.connect_scale_notify(move |_| {
                    if let Some(o) = weak.upgrade() {
                        o.check_size();
                        o.queue_draw();
                    }
                });
                *self.surface.borrow_mut() = Some((s, id));
            }
        }

        fn unrealize(&self) {
            if let Some((s, id)) = self.surface.take() {
                s.disconnect(id);
            }
            self.parent_unrealize();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let Some((area, scale)) = obj.pixels() else { return };
            let paintable = self.paintable.borrow();
            let Some((p, at)) = paintable.as_ref().and_then(|p| {
                place(area.size, (p.intrinsic_width(), p.intrinsic_height()), self.alignment.get()).map(|at| (p, at))
            }) else {
                return;
            };
            let x = area.offset.0 + at.x / scale;
            let y = area.offset.1 + at.y / scale;
            let (w, h) = (at.w / scale, at.h / scale);
            if at.exact {
                // What the encoder could not fill belongs to the taskbar below.
                let rest = f64::from(obj.height()) - (y + h);
                if rest > 0.01 {
                    snapshot.append_color(
                        &style::bar_rgba(),
                        &graphene::Rect::new(0.0, (y + h) as f32, obj.width() as f32, rest as f32),
                    );
                }
            }
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x as f32, y as f32));
            p.snapshot(snapshot, w, h);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    /// See the module docs. Focusable: add the key, pointer and scroll controllers that feed the
    /// phone to this widget, and release every held key and button when its focus leaves.
    pub struct DisplayArea(ObjectSubclass<imp::DisplayArea>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for DisplayArea {
    fn default() -> DisplayArea {
        glib::Object::new()
    }
}

impl DisplayArea {
    /// The live picture. It may change its size and contents at any time.
    pub fn set_paintable(&self, paintable: Option<&gdk::Paintable>) {
        let imp = self.imp();
        if imp.paintable.borrow().as_ref() == paintable {
            return;
        }
        if let Some(old) = imp.paintable.replace(paintable.cloned()) {
            for id in imp.handlers.take() {
                old.disconnect(id);
            }
        }
        if let Some(p) = paintable {
            let (a, b) = (self.downgrade(), self.downgrade());
            let ids = vec![
                p.connect_invalidate_contents(move |_| {
                    if let Some(o) = a.upgrade() {
                        o.queue_draw();
                    }
                }),
                p.connect_invalidate_size(move |_| {
                    if let Some(o) = b.upgrade() {
                        o.queue_draw();
                    }
                }),
            ];
            *imp.handlers.borrow_mut() = ids;
        }
        self.queue_draw();
    }

    pub fn paintable(&self) -> Option<gdk::Paintable> {
        self.imp().paintable.borrow().clone()
    }

    /// The encoder's size step (a power of two). The reported size is a multiple of it.
    pub fn set_alignment(&self, step: u32) {
        self.imp().alignment.set(step.max(1));
        self.check_size();
    }

    /// The size a 1:1 phone display must have now. `None` before the first layout.
    pub fn display_size(&self) -> Option<DisplaySize> {
        let (area, scale) = self.pixels()?;
        aligned(area.size, self.imp().alignment.get(), scale)
    }

    /// Where the picture is drawn now, for the input that goes to the phone.
    pub fn placement(&self) -> Placement {
        let find = || {
            let (area, scale) = self.pixels()?;
            let p = self.imp().paintable.borrow();
            let p = p.as_ref()?;
            let at = place(area.size, (p.intrinsic_width(), p.intrinsic_height()), self.imp().alignment.get())?;
            Some(Placement {
                x: area.offset.0 + at.x / scale,
                y: area.offset.1 + at.y / scale,
                width: at.w / scale,
                height: at.h / scale,
                turn: 0,
            })
        };
        find().unwrap_or_default()
    }

    /// The picture's own pixel at a point of this widget.
    pub fn to_phone(&self, x: f64, y: f64) -> Option<(i32, i32)> {
        let (w, h) = self.picture_size()?;
        let (fx, fy) = self.placement().fraction(x, y)?;
        Some(((fx * f64::from(w)) as i32, (fy * f64::from(h)) as i32))
    }

    /// A rectangle of this widget in the picture's own pixels; it may reach beyond the picture.
    pub fn area_to_phone(&self, x: f64, y: f64, width: f64, height: f64) -> Option<Bounds> {
        let (w, h) = self.picture_size()?;
        let p = self.placement();
        if p.width <= 0.0 || p.height <= 0.0 {
            return None;
        }
        let (sx, sy) = (f64::from(w) / p.width, f64::from(h) / p.height);
        Some(Bounds {
            x: ((x - p.x) * sx) as i32,
            y: ((y - p.y) * sy) as i32,
            width: (width * sx) as i32,
            height: (height * sy) as i32,
        })
    }

    fn picture_size(&self) -> Option<(i32, i32)> {
        let p = self.imp().paintable.borrow();
        p.as_ref().map(|p| (p.intrinsic_width(), p.intrinsic_height()))
    }

    pub(super) fn connect_size(&self, f: impl Fn(DisplaySize) + 'static) {
        *self.imp().on_size.borrow_mut() = Some(Rc::new(f));
    }

    pub(super) fn connect_layout(&self, f: impl Fn() + 'static) {
        *self.imp().on_layout.borrow_mut() = Some(Rc::new(f));
    }

    fn pixels(&self) -> Option<(PixelArea, f64)> {
        let native = self.native()?;
        let scale = native.surface().map(|s| s.scale()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        let at = self.compute_point(&native, &graphene::Point::new(0.0, 0.0))?;
        let (tx, ty) = native.surface_transform();
        let size = (f64::from(self.width()), f64::from(self.height()));
        Some((pixel_area((f64::from(at.x()) + tx, f64::from(at.y()) + ty), size, scale), scale))
    }

    /// Reports a changed size: the first at once, later ones when they settled.
    fn check_size(&self) {
        let imp = self.imp();
        if let Some(id) = imp.settle.take() {
            id.remove();
        }
        let wait = if imp.reported.get().is_none() { Duration::ZERO } else { SETTLE };
        let weak = self.downgrade();
        // Never inside an allocation: the receiver may change widgets.
        let id = glib::timeout_add_local_once(wait, move || {
            let Some(o) = weak.upgrade() else { return };
            let imp = o.imp();
            imp.settle.take();
            let Some(size) = o.display_size().filter(|_| o.is_mapped()) else { return };
            if imp.reported.get() != Some(size) {
                imp.reported.set(Some(size));
                let f = imp.on_size.borrow().clone();
                if let Some(f) = f {
                    f(size);
                }
            }
        });
        *imp.settle.borrow_mut() = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_pixels_at_fractional_scales() {
        // Full screen on 1920x1080 at 125 %, above a 48 px taskbar.
        let a = pixel_area((0.0, 0.0), (1536.0, 816.0), 1.25);
        assert_eq!(a, PixelArea { offset: (0.0, 0.0), size: (1920, 1020) });
        let s = aligned(a.size, 8, 1.25).unwrap();
        assert_eq!((s.width, s.height), (1920, 1016));
        // A corner between two pixels: start at the next whole one.
        let a = pixel_area((10.0, 34.0), (1001.0, 601.0), 1.25);
        assert!((a.offset.0 - 0.4).abs() < 1e-9 && (a.offset.1 - 0.4).abs() < 1e-9, "{a:?}");
        assert_eq!(a.size, (1250, 750));
        let a = pixel_area((0.0, 36.0), (1280.0, 700.0), 1.0);
        assert_eq!(a, PixelArea { offset: (0.0, 0.0), size: (1280, 700) });
        assert_eq!(aligned((40, 900), 8, 1.0), None);
    }

    #[test]
    fn one_to_one_when_it_fits_else_contained() {
        let p = place((1920, 1020), (1920, 1016), 8).unwrap();
        assert!(p.exact);
        assert_eq!((p.x, p.y, p.w, p.h), (0.0, 0.0, 1920.0, 1016.0));
        let p = place((1003, 700), (1000, 696), 8).unwrap();
        assert!(p.exact && p.x == 1.0);
        // The window grew; the phone still sends the old size.
        let p = place((1920, 1020), (1280, 720), 8).unwrap();
        assert!(!p.exact);
        assert_eq!((p.w, p.h), (1813.0, 1020.0));
        // Too large by one pixel is never cropped.
        let p = place((1000, 700), (1001, 700), 8).unwrap();
        assert!(!p.exact && p.w <= 1000.0);
        assert_eq!(place((0, 700), (10, 10), 8), None);
        assert_eq!(place((100, 700), (0, 0), 8), None);
    }
}
