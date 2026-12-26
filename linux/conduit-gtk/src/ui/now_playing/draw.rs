//! What GTK has no widget for: the card that is the picture itself ([`Sleeve`]), and an icon that takes the colour
//! of the text ([`Mask`]).

use super::art::{Art, Placement};
use crate::design::motion;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};

/// How far above the text its dark fade begins.
const RAMP: f32 = 56.0;
const CROSS_FADE_MS: u32 = 320;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Sleeve {
        pub child: RefCell<Option<gtk::Widget>>,
        /// White text lies here: the picture is darkened from its top edge down.
        pub text: RefCell<Option<gtk::Widget>>,
        pub art: RefCell<Option<Art>>,
        /// Stays whole under the new one until that covers it.
        pub before: RefCell<Option<Art>>,
        /// How much of the new one is there.
        pub shown: Cell<f64>,
        pub fade: RefCell<Option<adw::TimedAnimation>>,
        pub tall: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sleeve {
        const NAME: &'static str = "ConduitSleeve";
        type Type = super::Sleeve;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("sleeve");
            klass.set_accessible_role(gtk::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for Sleeve {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Sleeve {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.child.borrow().as_ref().map_or(gtk::SizeRequestMode::ConstantSize, |c| c.request_mode())
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (min, nat) = self.child.borrow().as_ref().map_or((0, 0), |c| {
                let m = c.measure(orientation, for_size);
                (m.0, m.1)
            });
            (min, nat, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            if let Some(c) = &*self.child.borrow() {
                c.size_allocate(&gtk::Allocation::new(0, 0, width, height), -1);
            }
            // A longer title moves the fade.
            self.obj().queue_draw();
        }

        fn snapshot(&self, snap: &gtk::Snapshot) {
            let shown = self.shown.get();
            if let Some(a) = self.before.borrow().as_ref().filter(|_| shown < 1.0) {
                let gone = self.art.borrow().is_none();
                snap.push_opacity(if gone { 1.0 - shown } else { 1.0 });
                self.picture(snap, a);
                snap.pop();
            }
            if let Some(a) = &*self.art.borrow() {
                snap.push_opacity(shown);
                self.picture(snap, a);
                snap.pop();
            }
            if let Some(c) = &*self.child.borrow() {
                self.obj().snapshot_child(c, snap);
            }
        }
    }

    impl Sleeve {
        fn picture(&self, snap: &gtk::Snapshot, a: &Art) {
            let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let all = graphene::Rect::new(0.0, 0.0, w, h);
            let at = graphene::Point::new;
            let dark = |a: f64| gdk::RGBA::new(0.0, 0.0, 0.0, a as f32);
            cover(snap, &a.soft, a.aspect as f32, &all);

            let tall = self.tall.get();
            let p = Placement::new(w.into(), h.into(), a.aspect, tall);
            let (pw, ph, fade) = (p.width as f32, p.height as f32, p.fade as f32);
            let place = graphene::Rect::new(if tall { 0.0 } else { w - pw }, 0.0, pw, ph);
            if fade > 0.0 {
                let (from, to) = if tall { (at(0.0, ph), at(0.0, ph - fade)) } else { (at(w - pw, 0.0), at(w - pw + fade, 0.0)) };
                snap.push_mask(gsk::MaskMode::Alpha);
                snap.append_linear_gradient(&place, &from, &to, &eased(8, 1.0, dark));
                snap.pop();
            }
            cover(snap, &a.sharp, a.aspect as f32, &place);
            if fade > 0.0 {
                snap.pop();
            }

            // A touch of shade for what lies at the top.
            let shade = [gsk::ColorStop::new(0.0, dark(0.20)), gsk::ColorStop::new(1.0, dark(0.06))];
            snap.append_linear_gradient(&all, &at(0.0, 0.0), &at(0.0, h / 2.0), &shade);

            let text = self.text.borrow().as_ref().and_then(|t| t.compute_bounds(&*self.obj()));
            let top = text.map_or(h, |t| t.y()) - RAMP;
            let below = graphene::Rect::new(0.0, top, w, h - top);
            // The wide card keeps its text left of the sharp picture, which may stay brighter.
            if !tall {
                snap.push_mask(gsk::MaskMode::Alpha);
                let ease = [gsk::ColorStop::new(0.70, dark(1.0)), gsk::ColorStop::new(1.0, dark(0.45))];
                snap.append_linear_gradient(&below, &at(0.0, 0.0), &at(w, 0.0), &ease);
                snap.pop();
            }
            let reach = (RAMP / below.height().max(1.0)).min(1.0);
            let mut stops: Vec<gsk::ColorStop> =
                eased(6, a.scrim, dark).into_iter().map(|s| gsk::ColorStop::new(s.offset() * reach, *s.color())).collect();
            stops.push(gsk::ColorStop::new(1.0, dark((a.scrim + 0.16).min(0.92))));
            snap.append_linear_gradient(&below, &at(0.0, top), &at(0.0, h), &stops);
            if !tall {
                snap.pop();
            }
        }
    }

    /// Eased at both ends: a straight ramp shows where it starts.
    fn eased(steps: u8, strength: f64, color: impl Fn(f64) -> gdk::RGBA) -> Vec<gsk::ColorStop> {
        (0..=steps)
            .map(|i| {
                let t = f64::from(i) / f64::from(steps);
                gsk::ColorStop::new(t as f32, color(strength * t * t * (3.0 - 2.0 * t)))
            })
            .collect()
    }

    /// `t` over all of `r`, cropped at its longer sides.
    fn cover(snap: &gtk::Snapshot, t: &gdk::Texture, aspect: f32, r: &graphene::Rect) {
        let (w, h) = (r.width().max(r.height() * aspect), r.height().max(r.width() / aspect));
        let whole = graphene::Rect::new(r.x() + (r.width() - w) / 2.0, r.y() + (r.height() - h) / 2.0, w, h);
        snap.push_clip(r);
        snap.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &whole);
        snap.pop();
    }

    #[derive(Default)]
    pub struct Mask {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub side: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Mask {
        const NAME: &'static str = "ConduitMaskIcon";
        type Type = super::Mask;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Mask {}

    impl WidgetImpl for Mask {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (self.side.get(), self.side.get(), -1, -1)
        }

        fn snapshot(&self, snap: &gtk::Snapshot) {
            let Some(t) = &*self.texture.borrow() else { return };
            let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
            let scale = (w / t.width().max(1) as f32).min(h / t.height().max(1) as f32);
            let (tw, th) = (t.width() as f32 * scale, t.height() as f32 * scale);
            let r = graphene::Rect::new((w - tw) / 2.0, (h - th) / 2.0, tw, th);
            snap.push_mask(gsk::MaskMode::Alpha);
            snap.append_scaled_texture(t, gsk::ScalingFilter::Trilinear, &r);
            snap.pop();
            snap.append_color(&self.obj().color(), &r);
            snap.pop();
        }
    }
}

glib::wrapper! {
    pub struct Sleeve(ObjectSubclass<imp::Sleeve>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    pub struct Mask(ObjectSubclass<imp::Mask>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Sleeve {
    pub fn new(child: &impl IsA<gtk::Widget>, text: &impl IsA<gtk::Widget>) -> Sleeve {
        let s: Sleeve = glib::Object::new();
        child.as_ref().set_parent(&s);
        s.imp().child.replace(Some(child.as_ref().clone()));
        s.imp().text.replace(Some(text.as_ref().clone()));
        s.imp().shown.set(1.0);
        s
    }

    pub fn set_tall(&self, tall: bool) {
        self.imp().tall.set(tall);
        self.queue_draw();
    }

    pub fn set_art(&self, art: Option<Art>) {
        let imp = self.imp();
        if let Some(running) = imp.fade.take() {
            running.pause();
        }
        if art.is_some() {
            self.add_css_class("np-art");
        } else {
            self.remove_css_class("np-art");
        }
        imp.before.replace(imp.art.replace(art));
        if !motion::enabled(self) || !self.is_mapped() {
            return self.settled();
        }
        imp.shown.set(0.0);
        let weak = self.downgrade();
        let step = adw::CallbackAnimationTarget::new(move |v| {
            if let Some(s) = weak.upgrade() {
                s.imp().shown.set(v);
                s.queue_draw();
            }
        });
        let fade = adw::TimedAnimation::new(self, 0.0, 1.0, CROSS_FADE_MS, step);
        let weak = self.downgrade();
        fade.connect_done(move |_| {
            if let Some(s) = weak.upgrade() {
                s.settled();
            }
        });
        fade.play();
        imp.fade.replace(Some(fade));
    }

    fn settled(&self) {
        self.imp().shown.set(1.0);
        self.imp().before.replace(None);
        self.queue_draw();
    }
}

impl Mask {
    pub fn new(texture: &gdk::Texture, side: i32) -> Mask {
        let m: Mask = glib::Object::new();
        m.imp().texture.replace(Some(texture.clone()));
        m.imp().side.set(side);
        m.set_halign(gtk::Align::Center);
        m.set_valign(gtk::Align::Center);
        m
    }
}
