//! The paintable a `gtk::Picture` shows. It stays the same object for the whole life of a
//! pipeline, whatever happens behind it (decoder fallback, new stream, rotation), so views set it
//! once. Rotation is a render transform; pictures are never copied here.

use super::VideoFormat;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};

/// Below this scale linear filtering skips source pixels (thin lines vanish, text breaks up), so
/// mipmaps are used. At or above it linear is as complete and crisper.
const MIPMAP_BELOW: f64 = 0.5;

/// Quarter turns of a clockwise rotation in degrees.
fn quarters(rotation: u16) -> u16 {
    (rotation / 90) % 4
}

/// Turns the snapshot so that a picture drawn at `(0, 0, w, h)` lands upright in the
/// `width x height` area. Returns the size to draw at.
fn turn(snapshot: &gtk::Snapshot, rotation: u16, width: f64, height: f64) -> (f64, f64) {
    let q = quarters(rotation);
    if q == 0 {
        return (width, height);
    }
    let (w, h) = if q % 2 == 1 { (height, width) } else { (width, height) };
    snapshot.translate(&graphene::Point::new((width / 2.0) as f32, (height / 2.0) as f32));
    snapshot.rotate(f32::from(q) * 90.0);
    snapshot.translate(&graphene::Point::new((-w / 2.0) as f32, (-h / 2.0) as f32));
    (w, h)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Screen {
        /// What the current sink draws into (or a memory texture).
        pub source: RefCell<Option<gdk::Paintable>>,
        pub handlers: RefCell<Vec<glib::SignalHandlerId>>,
        /// The source does not rotate by itself: turn it by this much.
        pub rotation: Cell<u16>,
        /// The last picture, shown while `source` has none of the current stream yet.
        pub held: RefCell<Option<gdk::Paintable>>,
        /// `source` still shows nothing, or a picture of an earlier stream.
        pub waiting: Cell<bool>,
        pub format: Cell<Option<VideoFormat>>,
        /// The new stream's format, announced before its first picture reached `source`.
        pub announced: Cell<Option<(VideoFormat, u16)>>,
        /// A picture arrived that was not drawn yet.
        pub fresh: Cell<bool>,
        /// Called when a new picture is really drawn.
        pub drawn: RefCell<Option<Box<dyn Fn()>>>,
        /// Called when a new picture reached the main thread.
        pub taken: RefCell<Option<Box<dyn Fn()>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Screen {
        const NAME: &'static str = "ConduitVideoScreen";
        type Type = super::Screen;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for Screen {}

    impl PaintableImpl for Screen {
        fn intrinsic_width(&self) -> i32 {
            self.format.get().map_or(0, |f| i32::try_from(f.upright().0).unwrap_or(0))
        }

        fn intrinsic_height(&self) -> i32 {
            self.format.get().map_or(0, |f| i32::try_from(f.upright().1).unwrap_or(0))
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            self.format.get().map_or(0.0, |f| {
                let (w, h) = f.upright();
                f64::from(w) / f64::from(h.max(1))
            })
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            if self.waiting.get() {
                if let Some(h) = &*self.held.borrow() {
                    h.snapshot(snapshot, width, height);
                }
                return;
            }
            let source = self.source.borrow();
            let Some(source) = &*source else { return };
            if self.fresh.replace(false) {
                if let Some(f) = &*self.drawn.borrow() {
                    f();
                }
            }
            let filter = self.filter(width);
            let Some(snapshot) = snapshot.downcast_ref::<gtk::Snapshot>() else { return };
            if let Some(texture) = source.downcast_ref::<gdk::Texture>() {
                snapshot.save();
                let (w, h) = turn(snapshot, self.rotation.get(), width, height);
                let bounds = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
                if filter == gsk::ScalingFilter::Linear {
                    snapshot.append_texture(texture, &bounds);
                } else {
                    snapshot.append_scaled_texture(texture, filter, &bounds);
                }
                snapshot.restore();
                return;
            }
            if source.find_property("scaling-filter").is_some() && source.find_property("use-scaling-filter").is_some() {
                // A filter of its own costs a pass more per picture; linear is what GTK does anyway.
                source.set_property("scaling-filter", filter);
                source.set_property("use-scaling-filter", filter != gsk::ScalingFilter::Linear);
            }
            snapshot.save();
            let (w, h) = turn(snapshot, self.rotation.get(), width, height);
            source.snapshot(snapshot, w, h);
            snapshot.restore();
        }
    }

    impl Screen {
        /// The filter for drawing `width` logical pixels wide.
        fn filter(&self, width: f64) -> gsk::ScalingFilter {
            let native = f64::from(self.intrinsic_width().max(1));
            if width * super::display_scale() / native < MIPMAP_BELOW {
                gsk::ScalingFilter::Trilinear
            } else {
                gsk::ScalingFilter::Linear
            }
        }
    }
}

/// The largest scale of the connected monitors (a paintable is not told which one it is on).
fn display_scale() -> f64 {
    let Some(display) = gdk::Display::default() else { return 1.0 };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| f64::from(m.scale_factor()))
        .fold(1.0, f64::max)
}

glib::wrapper! {
    pub struct Screen(ObjectSubclass<imp::Screen>) @implements gdk::Paintable;
}

impl Default for Screen {
    fn default() -> Screen {
        glib::Object::new()
    }
}

impl Screen {
    pub(super) fn connect_drawn(&self, f: impl Fn() + 'static) {
        *self.imp().drawn.borrow_mut() = Some(Box::new(f));
    }

    pub(super) fn connect_taken(&self, f: impl Fn() + 'static) {
        *self.imp().taken.borrow_mut() = Some(Box::new(f));
    }

    /// Draws `source` from now on. It rotates by itself when `rotates` (then `set_format` does not
    /// turn it again).
    pub(super) fn set_source(&self, source: Option<&gdk::Paintable>) {
        let imp = self.imp();
        let old = imp.source.take();
        if let Some(old) = old {
            for h in imp.handlers.take() {
                old.disconnect(h);
            }
        }
        if let Some(s) = source {
            let weak = self.downgrade();
            let h = s.connect_invalidate_contents(move |_| {
                if let Some(me) = weak.upgrade() {
                    me.arrived();
                }
            });
            imp.handlers.borrow_mut().push(h);
        }
        *imp.source.borrow_mut() = source.cloned();
    }

    /// Shows a picture from main memory.
    pub(super) fn set_texture(&self, texture: gdk::Texture) {
        let imp = self.imp();
        if !imp.handlers.borrow().is_empty() {
            self.set_source(None);
        }
        *imp.source.borrow_mut() = Some(texture.upcast());
        self.arrived();
    }

    /// `source` has a new picture.
    fn arrived(&self) {
        let imp = self.imp();
        imp.fresh.set(true);
        if let Some(f) = &*imp.taken.borrow() {
            f();
        }
        if let Some((format, turn)) = imp.announced.take() {
            return self.apply_format(format, turn);
        }
        if !imp.waiting.get() {
            self.invalidate_contents();
        }
    }

    /// Nothing of the next stream arrived yet: keep showing the last picture, or nothing.
    pub(super) fn wait(&self, keep_picture: bool) {
        let imp = self.imp();
        let held = if keep_picture {
            // Already waiting: the held picture is still the newest one.
            if imp.waiting.get() { imp.held.take() } else { self.freeze() }
        } else {
            None
        };
        let blank = held.is_none();
        *imp.held.borrow_mut() = held;
        imp.waiting.set(true);
        imp.fresh.set(false);
        imp.announced.set(None);
        if blank {
            imp.format.set(None);
            self.invalidate_size();
        }
        self.invalidate_contents();
    }

    /// The stream's picture is here. `turn` is what this paintable must rotate by itself.
    pub(super) fn set_format(&self, format: VideoFormat, turn: u16) {
        let imp = self.imp();
        if imp.waiting.get() && !imp.fresh.get() {
            // On its way: until `source` has it, the held picture is better than an empty one.
            imp.announced.set(Some((format, turn)));
            return;
        }
        self.apply_format(format, turn);
    }

    fn apply_format(&self, format: VideoFormat, turn: u16) {
        let imp = self.imp();
        imp.rotation.set(turn);
        let resized = imp.format.replace(Some(format)).map(|f| f.upright()) != Some(format.upright());
        let started = imp.waiting.replace(false);
        imp.held.take();
        if resized {
            self.invalidate_size();
        }
        if started || resized {
            self.invalidate_contents();
        }
    }

    pub fn format(&self) -> Option<VideoFormat> {
        self.imp().format.get()
    }

    /// The current picture as a still paintable (keeps the GPU buffer, copies nothing).
    fn freeze(&self) -> Option<gdk::Paintable> {
        let imp = self.imp();
        imp.source.borrow().as_ref()?;
        let (w, h) = imp.format.get()?.upright();
        let snapshot = gtk::Snapshot::new();
        let fresh = imp.fresh.get();
        imp.snapshot(snapshot.upcast_ref(), f64::from(w), f64::from(h));
        imp.fresh.set(fresh);
        snapshot.to_paintable(Some(&graphene::Size::new(w as f32, h as f32)))
    }

    /// The picture on screen, upright and at full size, in main memory. `None` without a picture.
    pub fn texture(&self) -> Option<gdk::Texture> {
        let imp = self.imp();
        let (w, h) = imp.format.get()?.upright();
        if imp.rotation.get() == 0 && !imp.waiting.get() {
            if let Some(t) = imp.source.borrow().as_ref()?.downcast_ref::<gdk::MemoryTexture>() {
                return Some(t.clone().upcast());
            }
        }
        let snapshot = gtk::Snapshot::new();
        let fresh = imp.fresh.get();
        imp.snapshot(snapshot.upcast_ref(), f64::from(w), f64::from(h));
        imp.fresh.set(fresh);
        let node = snapshot.to_node()?;
        let area = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
        render(&node, &area)
    }
}

/// Renders off screen (GL, or cairo where there is none) and copies the result to main memory, so
/// it can go to the clipboard and to a file from any thread.
fn render(node: &gsk::RenderNode, area: &graphene::Rect) -> Option<gdk::Texture> {
    let draw = |r: &gsk::Renderer| -> Option<gdk::Texture> {
        r.realize(None::<&gdk::Surface>).ok()?;
        let t = r.render_texture(node, Some(area));
        let (w, h) = (usize::try_from(t.width()).ok()?, t.height());
        let stride = w * 4;
        let mut pixels = vec![0u8; stride * usize::try_from(h).ok()?];
        t.download(&mut pixels, stride);
        drop(t);
        r.unrealize();
        let bytes = glib::Bytes::from_owned(pixels);
        let format = if cfg!(target_endian = "little") {
            gdk::MemoryFormat::B8g8r8a8Premultiplied
        } else {
            gdk::MemoryFormat::A8r8g8b8Premultiplied
        };
        Some(gdk::MemoryTexture::new(t_width(w), h, format, &bytes, stride).upcast())
    };
    draw(gsk::GLRenderer::new().upcast_ref()).or_else(|| draw(gsk::CairoRenderer::new().upcast_ref()))
}

fn t_width(w: usize) -> i32 {
    i32::try_from(w).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_maps_corners_clockwise() {
        // A picture 4 wide and 2 high, turned 90 degrees clockwise, fills a 2 x 4 area.
        let map = |rotation: u16, w: f32, h: f32, x: f32, y: f32| {
            let q = quarters(rotation);
            let (pw, ph) = if q % 2 == 1 { (h, w) } else { (w, h) };
            let t = gsk::Transform::new()
                .translate(&graphene::Point::new(w / 2.0, h / 2.0))
                .rotate(f32::from(q) * 90.0)
                .translate(&graphene::Point::new(-pw / 2.0, -ph / 2.0));
            let p = t.transform_point(&graphene::Point::new(x, y));
            (p.x().round() as i32, p.y().round() as i32)
        };
        // The picture's top left corner goes to the top right, bottom right, bottom left.
        assert_eq!(map(90, 2.0, 4.0, 0.0, 0.0), (2, 0));
        assert_eq!(map(180, 4.0, 2.0, 0.0, 0.0), (4, 2));
        assert_eq!(map(270, 2.0, 4.0, 0.0, 0.0), (0, 4));
        assert_eq!(quarters(360), 0);
    }
}
