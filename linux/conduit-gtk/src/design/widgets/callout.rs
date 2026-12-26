//! [`CalloutLayer`]: thin accent lines that tie controls to the edge of the [`HeroPhone`], each
//! starting at a small dot just off the phone's frame (the Lens mockup's "this control acts on
//! that part of the phone"). Put the layer in an overlay above the dashboard; it never takes
//! input and redraws after every relayout.
//!
//! ```ignore
//! let overlay = gtk::Overlay::new();
//! overlay.set_child(Some(&grid));
//! let callouts = CalloutLayer::new(&phone);
//! callouts.add_target(&link_orb);
//! overlay.add_overlay(&callouts);
//! ```
//!
//! A line is drawn only when the target sits beside the phone (at least 24 px of gap) and its
//! vertical centre is within the phone body; in stacked (compact) layouts nothing is drawn.

use crate::design::ambient;
use crate::design::material;
use crate::design::phone::HeroPhone;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::RefCell;

/// Gap between the phone frame and the dot, and between the line end and the target.
const DOT_GAP: f32 = 8.0;
const END_GAP: f32 = 6.0;
const MIN_GAP: f32 = 24.0;

/// One callout segment in layer coordinates: dot centre `(x0, y)` to `x1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

/// The segment from a phone body to a target, or `None` if the target is not beside it.
pub fn segment(phone: &graphene::Rect, target: &graphene::Rect) -> Option<Segment> {
    let y = target.y() + target.height() / 2.0;
    if y < phone.y() + 24.0 || y > phone.y() + phone.height() - 24.0 {
        return None;
    }
    let right = phone.x() + phone.width();
    if target.x() - right >= MIN_GAP {
        return Some(Segment { x0: right + DOT_GAP, x1: target.x() - END_GAP, y });
    }
    let tr = target.x() + target.width();
    if phone.x() - tr >= MIN_GAP {
        return Some(Segment { x0: phone.x() - DOT_GAP, x1: tr + END_GAP, y });
    }
    None
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CalloutLayer {
        pub phone: RefCell<Option<glib::WeakRef<HeroPhone>>>,
        pub targets: RefCell<Vec<glib::WeakRef<gtk::Widget>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CalloutLayer {
        const NAME: &'static str = "ConduitCalloutLayer";
        type Type = super::CalloutLayer;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for CalloutLayer {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_can_target(false);
            obj.set_can_focus(false);
            obj.set_accessible_role(gtk::AccessibleRole::Presentation);
            ambient::track_layout(&*obj);
        }
    }

    impl WidgetImpl for CalloutLayer {
        fn snapshot(&self, snap: &gtk::Snapshot) {
            let obj = self.obj();
            let Some(phone) = self.phone.borrow().as_ref().and_then(|w| w.upgrade()) else { return };
            if !phone.is_mapped() {
                return;
            }
            let body = phone.body_bounds();
            let Some(origin) = phone.compute_point(&*obj, &graphene::Point::new(body.x(), body.y())) else { return };
            let body = graphene::Rect::new(origin.x(), origin.y(), body.width(), body.height());
            let t = material::lens();
            let line = gdk::RGBA::new(t.accent.r as f32, t.accent.g as f32, t.accent.b as f32, t.accent_line.a as f32);
            let dot = gdk::RGBA::new(t.accent.r as f32, t.accent.g as f32, t.accent.b as f32, 1.0);
            for w in self.targets.borrow().iter() {
                let Some(target) = w.upgrade() else { continue };
                if !target.is_mapped() {
                    continue;
                }
                let Some(b) = target.compute_bounds(&*obj) else { continue };
                let Some(s) = segment(&body, &b) else { continue };
                let (a, z) = (s.x0.min(s.x1), s.x0.max(s.x1));
                snap.append_color(&line, &graphene::Rect::new(a, s.y.round() - 0.5, z - a, 1.0));
                let d = material::rounded(s.x0 - 2.5, s.y.round() - 2.5, 5.0, 5.0, [2.5; 4], 0.0);
                snap.push_rounded_clip(&d);
                snap.append_color(&dot, d.bounds());
                snap.pop();
            }
        }
    }
}

glib::wrapper! {
    /// Accent callout lines from the hero phone to controls (see the module docs).
    pub struct CalloutLayer(ObjectSubclass<imp::CalloutLayer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl CalloutLayer {
    pub fn new(phone: &HeroPhone) -> CalloutLayer {
        let l: CalloutLayer = glib::Object::new();
        l.imp().phone.replace(Some(phone.downgrade()));
        l
    }

    /// Draws a callout to `target` whenever it sits beside the phone.
    pub fn add_target(&self, target: &impl IsA<gtk::Widget>) {
        self.imp().targets.borrow_mut().push(target.as_ref().downgrade());
        self.queue_draw();
    }

    pub fn clear(&self) {
        self.imp().targets.borrow_mut().clear();
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_only_beside_the_phone() {
        let phone = graphene::Rect::new(540.0, 92.0, 272.0, 592.0);
        let right = graphene::Rect::new(864.0, 108.0, 216.0, 64.0);
        let s = segment(&phone, &right).expect("beside");
        assert_eq!((s.x0, s.x1, s.y), (820.0, 858.0, 140.0));
        let left = graphene::Rect::new(56.0, 300.0, 380.0, 72.0);
        let s = segment(&phone, &left).expect("left");
        assert_eq!((s.x0, s.x1), (532.0, 442.0));
        // Below the phone (stacked layout), or touching it: nothing.
        assert!(segment(&phone, &graphene::Rect::new(0.0, 700.0, 300.0, 50.0)).is_none());
        assert!(segment(&phone, &graphene::Rect::new(820.0, 200.0, 100.0, 40.0)).is_none());
    }
}
