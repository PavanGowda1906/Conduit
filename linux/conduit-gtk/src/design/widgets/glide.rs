//! [`GlideTrack`]: a container that draws a liquid glass indicator ([`GlassSurface`], stadium)
//! under one of its content's descendants and springs it to another on [`motion::GLIDE`]. In
//! flight the indicator stretches along the direction of travel and thins a little, then
//! settles: the liquid "drop moving between wells" feel. Used by the top navigation and the
//! segmented control.

use crate::design::material::{GlassSurface, GlassVariant};
use crate::design::motion;
use crate::design::tokens::shape;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A rectangle in the track's coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GlideRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Liquid stretch along the travel at mid-flight.
pub const GLIDE_STRETCH: f64 = 0.22;
/// Thinning at mid-flight.
pub const GLIDE_THIN: f64 = 0.08;

/// The indicator rectangle at spring progress `t` (may overshoot 1) from `a` to `b`: linear
/// interpolation plus a liquid stretch of up to 22% of the travel at mid-flight.
pub fn glide_rect(a: GlideRect, b: GlideRect, t: f64) -> GlideRect {
    let lerp = |p: f64, q: f64| p + (q - p) * t;
    let mid = (std::f64::consts::PI * t.clamp(0.0, 1.0)).sin();
    let travel = (b.x + b.w / 2.0 - (a.x + a.w / 2.0)).abs();
    let stretch = travel * GLIDE_STRETCH * mid;
    let w = lerp(a.w, b.w).max(b.h.min(a.h)) + stretch;
    let h = lerp(a.h, b.h) * (1.0 - GLIDE_THIN * mid);
    let cx = lerp(a.x + a.w / 2.0, b.x + b.w / 2.0);
    let cy = lerp(a.y + a.h / 2.0, b.y + b.h / 2.0);
    GlideRect { x: cx - w / 2.0, y: cy - h / 2.0, w, h }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GlideTrack {
        pub content: RefCell<Option<gtk::Widget>>,
        pub indicator: RefCell<Option<GlassSurface>>,
        pub target: RefCell<Option<gtk::Widget>>,
        pub from: Cell<Option<GlideRect>>,
        pub last: Cell<Option<GlideRect>>,
        pub progress: Rc<Cell<f64>>,
        pub anim: RefCell<Option<adw::SpringAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GlideTrack {
        const NAME: &'static str = "ConduitGlideTrack";
        type Type = super::GlideTrack;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("glide-track");
        }
    }

    impl ObjectImpl for GlideTrack {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            self.progress.set(1.0);
            let ind = GlassSurface::new();
            ind.set_radius(shape::FULL);
            ind.set_elevation(1);
            ind.set_variant(GlassVariant::Clear);
            ind.set_can_target(false);
            ind.set_parent(&*obj);
            ind.set_child_visible(false);
            self.indicator.replace(Some(ind));
        }

        fn dispose(&self) {
            if let Some(i) = self.indicator.take() {
                i.unparent();
            }
            if let Some(c) = self.content.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for GlideTrack {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.content
                .borrow()
                .as_ref()
                .map(|c| c.request_mode())
                .unwrap_or(gtk::SizeRequestMode::ConstantSize)
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if let Some(i) = self.indicator.borrow().as_ref() {
                let _ = i.measure(o, -1);
            }
            match self.content.borrow().as_ref() {
                Some(c) => {
                    let (a, b, _, _) = c.measure(o, for_size);
                    (a, b, -1, -1)
                }
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(c) = self.content.borrow().as_ref() {
                c.size_allocate(&gtk::Allocation::new(0, 0, width, height), baseline);
            }
            self.obj().place_indicator();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            if let Some(i) = self.indicator.borrow().as_ref() {
                obj.snapshot_child(i, snapshot);
            }
            if let Some(c) = self.content.borrow().as_ref() {
                obj.snapshot_child(c, snapshot);
            }
        }
    }
}

glib::wrapper! {
    /// Content with a gliding liquid glass indicator underneath (see the module docs).
    pub struct GlideTrack(ObjectSubclass<imp::GlideTrack>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for GlideTrack {
    fn default() -> Self {
        Self::new()
    }
}

impl GlideTrack {
    pub fn new() -> GlideTrack {
        glib::Object::new()
    }

    pub fn set_content(&self, content: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        if let Some(old) = imp.content.take() {
            old.unparent();
        }
        let c = content.as_ref().clone();
        c.set_parent(self);
        imp.content.replace(Some(c));
        self.queue_resize();
    }

    /// The indicator surface (to change its variant or elevation).
    pub fn indicator(&self) -> Option<GlassSurface> {
        self.imp().indicator.borrow().clone()
    }

    fn target_rect(&self) -> Option<GlideRect> {
        let t = self.imp().target.borrow().clone()?;
        if !t.is_visible() {
            return None;
        }
        let b = t.compute_bounds(self)?;
        (b.width() > 0.0).then(|| GlideRect {
            x: f64::from(b.x()),
            y: f64::from(b.y()),
            w: f64::from(b.width()),
            h: f64::from(b.height()),
        })
    }

    fn place_indicator(&self) {
        let imp = self.imp();
        let Some(ind) = imp.indicator.borrow().clone() else { return };
        let Some(to) = self.target_rect() else {
            ind.set_child_visible(false);
            return;
        };
        let r = match imp.from.get() {
            Some(from) => glide_rect(from, to, imp.progress.get()),
            None => to,
        };
        imp.last.set(Some(r));
        ind.set_child_visible(true);
        let tr = gsk::Transform::new().translate(&graphene::Point::new(r.x as f32, r.y as f32));
        ind.allocate(r.w.round().max(1.0) as i32, r.h.round().max(1.0) as i32, -1, Some(tr));
        // A moved (not resized) widget keeps its old render node; the glass under it changed.
        ind.queue_draw();
    }

    /// Moves the indicator under `target` (a descendant of the content), gliding when mapped
    /// and animations are on.
    pub fn move_to(&self, target: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let from = imp.last.get();
        imp.target.replace(Some(target.as_ref().clone()));
        if let Some(a) = imp.anim.take() {
            a.pause();
        }
        if from.is_none() || !self.is_mapped() || !motion::enabled(self) {
            imp.from.set(None);
            imp.progress.set(1.0);
            self.queue_allocate();
            return;
        }
        imp.from.set(from);
        imp.progress.set(0.0);
        let cell = Rc::clone(&imp.progress);
        let weak = self.downgrade();
        let a = motion::spring(self, 0.0, 1.0, motion::GLIDE, move |v| {
            cell.set(v);
            if let Some(t) = weak.upgrade() {
                t.queue_allocate();
            }
        });
        let weak = self.downgrade();
        a.connect_done(move |_| {
            if let Some(t) = weak.upgrade() {
                t.imp().from.set(None);
                t.queue_allocate();
            }
        });
        imp.anim.replace(Some(a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glide_ends_exactly_and_stretches_mid_flight() {
        let a = GlideRect { x: 0.0, y: 0.0, w: 80.0, h: 44.0 };
        let b = GlideRect { x: 200.0, y: 0.0, w: 120.0, h: 44.0 };
        let end = glide_rect(a, b, 1.0);
        assert!((end.x - b.x).abs() < 1e-9 && (end.w - b.w).abs() < 1e-9 && (end.h - b.h).abs() < 1e-9);
        let start = glide_rect(a, b, 0.0);
        assert!((start.x - a.x).abs() < 1e-9 && (start.w - a.w).abs() < 1e-9);
        let mid = glide_rect(a, b, 0.5);
        assert!(mid.w > 100.0 + 40.0, "stretched {}", mid.w);
        assert!(mid.h < 44.0, "thinned {}", mid.h);
        // Overshoot keeps a sane shape.
        let over = glide_rect(a, b, 1.15);
        assert!(over.w >= 44.0 && over.h > 0.0);
    }
}
