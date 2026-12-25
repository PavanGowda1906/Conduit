//! [`ScreenView`]: draws the phone, its picture and the empty outline, and nothing else.
//!
//! It fills the whole stage and is told where the picture goes ([`ScreenView::set_frame`]); it
//! glides there on the `LIQUID` spring when the phone is turned. The picture is any
//! [`gdk::Paintable`]: it is drawn into a rectangle that ends on whole device pixels and is never
//! copied. Lighting up, dimming and turning are render effects, so nothing relayouts.

use super::input_map::{quarter, PictureMap, Rect};
use super::mac::layout::{bezel, radius, Case};
use crate::design::material;
use crate::design::motion;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How dark the last picture gets while the link recovers.
const DIM: f64 = 0.62;

/// What kind of object the picture sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Body {
    /// In the pane: gently rounded, nothing around it.
    #[default]
    Pane,
    /// Full screen or its own window: the bare picture on black.
    Bare,
    /// The new look: a phone with a black edge, or a camera view with round corners.
    Cased(Case),
}

/// Corner radius of a picture of this size.
pub fn picture_radius(body: Body, w: f64, h: f64) -> f64 {
    let side = w.min(h);
    match body {
        Body::Pane => (side * 0.05).clamp(8.0, 18.0),
        Body::Bare => 0.0,
        Body::Cased(c) => radius(c, side),
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ScreenView {
        pub picture: RefCell<Option<gdk::Paintable>>,
        pub handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub from: Cell<Rect>,
        pub to: Cell<Rect>,
        pub placed: Cell<bool>,
        pub glide: Rc<Cell<f64>>,
        pub glide_anim: RefCell<Option<adw::SpringAnimation>>,
        pub body: Cell<Body>,
        pub turn: Cell<u16>,
        /// 0 = outline, 1 = picture.
        pub lit: Rc<Cell<f64>>,
        pub lit_target: Cell<f64>,
        pub lit_anim: RefCell<Option<adw::TimedAnimation>>,
        pub dim: Rc<Cell<f64>>,
        pub dim_target: Cell<f64>,
        pub dim_anim: RefCell<Option<adw::TimedAnimation>>,
        /// Typing goes to the phone: the body shows the focus ring.
        pub typing: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ScreenView {
        const NAME: &'static str = "ConduitStageScreen";
        type Type = super::ScreenView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("stage-screen");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for ScreenView {
        fn constructed(&self) {
            self.parent_constructed();
            self.glide.set(1.0);
            self.obj().set_focusable(true);
        }

        fn dispose(&self) {
            self.obj().set_picture(None);
        }
    }

    impl WidgetImpl for ScreenView {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn state_flags_changed(&self, old: &gtk::StateFlags) {
            self.parent_state_flags_changed(old);
            if self.typing.get() {
                self.obj().queue_draw();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    /// See the module docs.
    pub struct ScreenView(ObjectSubclass<imp::ScreenView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ScreenView {
    fn default() -> Self {
        glib::Object::new()
    }
}

fn round(r: &Rect, radius: f64) -> gsk::RoundedRect {
    let b = graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32);
    gsk::RoundedRect::from_rect(b, radius as f32)
}

fn black(a: f64) -> gdk::RGBA {
    gdk::RGBA::new(0.0, 0.0, 0.0, a as f32)
}

impl ScreenView {
    pub fn new() -> ScreenView {
        ScreenView::default()
    }

    /// The picture to show; its contents may keep changing. `None` keeps nothing.
    pub fn set_picture(&self, picture: Option<&gdk::Paintable>) {
        let imp = self.imp();
        if imp.picture.borrow().as_ref() == picture {
            return;
        }
        if let Some(old) = imp.picture.take() {
            for h in imp.handlers.take() {
                old.disconnect(h);
            }
        }
        if let Some(p) = picture {
            let weak = self.downgrade();
            let contents = p.connect_invalidate_contents(move |_| {
                if let Some(me) = weak.upgrade() {
                    me.queue_draw();
                }
            });
            let weak = self.downgrade();
            let size = p.connect_invalidate_size(move |_| {
                // The stage arranges itself around the new shape.
                if let Some(parent) = weak.upgrade().and_then(|me| me.parent()) {
                    parent.queue_resize();
                }
            });
            imp.handlers.replace(vec![contents, size]);
            imp.picture.replace(Some(p.clone()));
        }
        self.queue_draw();
    }

    pub fn picture(&self) -> Option<gdk::Paintable> {
        self.imp().picture.borrow().clone()
    }

    /// Width / height of the picture as the stream carries it (before [`turn`](Self::set_turn)).
    pub fn picture_aspect(&self) -> Option<f64> {
        let p = self.imp().picture.borrow();
        let p = p.as_ref()?;
        let a = p.intrinsic_aspect_ratio();
        let (w, h) = (p.intrinsic_width(), p.intrinsic_height());
        if a > 0.0 && a.is_finite() {
            Some(a)
        } else if w > 0 && h > 0 {
            Some(f64::from(w) / f64::from(h))
        } else {
            None
        }
    }

    /// Clockwise degrees added to the picture.
    pub fn set_turn(&self, turn: u16) {
        self.imp().turn.set(quarter(i64::from(turn)));
        self.queue_draw();
    }

    pub fn set_body(&self, body: Body) {
        if self.imp().body.replace(body) != body {
            self.queue_draw();
        }
    }

    /// Shows whether keys go to the phone (the ring appears while the picture has the focus).
    pub fn set_typing(&self, on: bool) {
        if self.imp().typing.replace(on) != on {
            self.queue_draw();
        }
    }

    /// Where the picture belongs. `glide`: move there on a spring (a turn, a new shape), else jump
    /// (window resizes must track the window exactly).
    pub fn set_frame(&self, to: Rect, glide: bool) {
        let imp = self.imp();
        if imp.placed.get() && imp.to.get() == to {
            return;
        }
        let now = self.frame();
        if let Some(a) = imp.glide_anim.take() {
            a.pause();
        }
        let first = !imp.placed.replace(true);
        imp.to.set(to);
        if first || !glide || !self.is_mapped() || !motion::enabled(self) {
            imp.from.set(to);
            imp.glide.set(1.0);
            self.queue_draw();
            return;
        }
        imp.from.set(now);
        imp.glide.set(0.0);
        let cell = Rc::clone(&imp.glide);
        let weak = self.downgrade();
        let a = motion::spring(self, 0.0, 1.0, motion::LIQUID, move |v| {
            cell.set(v);
            if let Some(s) = weak.upgrade() {
                s.queue_draw();
            }
        });
        imp.glide_anim.replace(Some(a));
    }

    /// Where the picture is drawn right now.
    pub fn frame(&self) -> Rect {
        let imp = self.imp();
        let t = imp.glide.get();
        if (t - 1.0).abs() < 1e-4 {
            imp.to.get()
        } else {
            imp.from.get().lerp(&imp.to.get(), t)
        }
    }

    /// Pointer mapping for the picture as drawn right now.
    pub fn map_now(&self) -> PictureMap {
        PictureMap::new(self.frame(), self.imp().turn.get())
    }

    /// Fades between the empty outline and the picture.
    pub fn set_lit(&self, on: bool) {
        let imp = self.imp();
        let to = if on { 1.0 } else { 0.0 };
        if imp.lit_target.replace(to) == to {
            return;
        }
        let a = self.fade(&imp.lit, to, 260);
        if let Some(old) = imp.lit_anim.replace(a) {
            old.pause();
        }
    }

    /// Dims the picture (the link is recovering).
    pub fn set_dimmed(&self, on: bool) {
        let imp = self.imp();
        let to = if on { 1.0 } else { 0.0 };
        if imp.dim_target.replace(to) == to {
            return;
        }
        let a = self.fade(&imp.dim, to, 320);
        if let Some(old) = imp.dim_anim.replace(a) {
            old.pause();
        }
    }

    fn fade(&self, cell: &Rc<Cell<f64>>, to: f64, ms: u32) -> Option<adw::TimedAnimation> {
        if !self.is_mapped() || !motion::enabled(self) {
            cell.set(to);
            self.queue_draw();
            return None;
        }
        let c = Rc::clone(cell);
        let weak = self.downgrade();
        Some(motion::timed(self, cell.get(), to, ms, move |v| {
            c.set(v);
            if let Some(s) = weak.upgrade() {
                s.queue_draw();
            }
        }))
    }

    fn draw(&self, snap: &gtk::Snapshot) {
        let imp = self.imp();
        let r = self.frame();
        if r.is_empty() {
            return;
        }
        let kind = imp.body.get();
        let radius = picture_radius(kind, r.w, r.h);
        let has_picture = imp.picture.borrow().is_some();
        let lit = if has_picture { imp.lit.get().clamp(0.0, 1.0) } else { 0.0 };
        if kind == Body::Bare {
            let all = graphene::Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32);
            snap.append_color(&gdk::RGBA::BLACK, &all);
        }
        if let Body::Cased(c) = kind {
            self.draw_case(snap, &r, radius, c);
        } else if lit < 1.0 {
            self.draw_outline(snap, &r, radius, 1.0 - lit);
        }
        if lit > 0.0 {
            snap.push_opacity(lit);
            self.draw_picture(snap, &r, radius);
            if kind != Body::Bare {
                let edge = if let Body::Cased(c) = kind { bezel(c, r.w.min(r.h)) } else { 0.0 };
                self.draw_focus(snap, &r.grown(edge), radius + edge);
            }
            snap.pop();
        }
    }

    /// Nothing to show yet: a quiet sheet where the picture will be.
    fn draw_outline(&self, snap: &gtk::Snapshot, r: &Rect, radius: f64, a: f64) {
        let t = material::lens();
        let ink = |alpha: f64| gdk::RGBA::new(t.ink.r as f32, t.ink.g as f32, t.ink.b as f32, (alpha * a) as f32);
        let shape = round(r, radius);
        snap.push_rounded_clip(&shape);
        snap.append_color(&ink(0.05), shape.bounds());
        snap.pop();
        snap.append_border(&shape, &[1.0; 4], &[ink(0.16); 4]);
    }

    /// The phone itself: a thin black edge with a fine line around it, and its dark glass.
    fn draw_case(&self, snap: &gtk::Snapshot, r: &Rect, radius: f64, case: Case) {
        let edge = bezel(case, r.w.min(r.h));
        let body = round(&r.grown(edge), radius + edge);
        if edge > 0.0 {
            snap.append_outset_shadow(&body, &black(0.22), 0.0, 10.0, 0.0, 26.0);
            snap.append_outset_shadow(&body, &gdk::RGBA::new(0.502, 0.502, 0.518, 0.55), 0.0, 0.0, 1.0, 0.0);
        }
        snap.push_rounded_clip(&body);
        snap.append_color(&gdk::RGBA::new(0.039, 0.039, 0.043, 1.0), body.bounds());
        if edge > 0.0 {
            let glass = round(r, radius);
            snap.push_rounded_clip(&glass);
            snap.append_color(&gdk::RGBA::new(0.086, 0.086, 0.094, 1.0), glass.bounds());
            snap.pop();
        }
        snap.pop();
    }

    /// The keyboard goes to the phone: a ring around the picture says so.
    fn draw_focus(&self, snap: &gtk::Snapshot, r: &Rect, radius: f64) {
        if self.imp().typing.get() && self.has_focus() {
            let t = material::lens();
            let c = gdk::RGBA::new(t.accent.r as f32, t.accent.g as f32, t.accent.b as f32, 1.0);
            snap.append_border(&round(&r.grown(3.0), radius + 3.0), &[2.0; 4], &[c; 4]);
        }
    }

    fn draw_picture(&self, snap: &gtk::Snapshot, r: &Rect, radius: f64) {
        let imp = self.imp();
        let picture = imp.picture.borrow();
        let Some(p) = &*picture else { return };
        let dim = imp.dim.get().clamp(0.0, 1.0);
        let bounds = graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let clip = radius > 0.0;
        if clip {
            snap.push_rounded_clip(&round(r, radius));
        }
        snap.append_color(&gdk::RGBA::BLACK, &bounds);
        if dim > 0.0 {
            // Toward grey as it darkens: clearly not live any more, still readable.
            let s = (1.0 - 0.75 * dim) as f32;
            let (lr, lg, lb) = (0.2126 * (1.0 - s), 0.7152 * (1.0 - s), 0.0722 * (1.0 - s));
            #[rustfmt::skip]
            let m = graphene::Matrix::from_float([
                lr + s, lr, lr, 0.0,
                lg, lg + s, lg, 0.0,
                lb, lb, lb + s, 0.0,
                0.0, 0.0, 0.0, 1.0,
            ]);
            snap.push_color_matrix(&m, &graphene::Vec4::zero());
        }
        let turn = imp.turn.get();
        snap.save();
        if turn == 0 {
            snap.translate(&graphene::Point::new(r.x as f32, r.y as f32));
            p.snapshot(snap, r.w, r.h);
        } else {
            let (w, h) = if turn == 180 { (r.w, r.h) } else { (r.h, r.w) };
            snap.translate(&graphene::Point::new((r.x + r.w / 2.0) as f32, (r.y + r.h / 2.0) as f32));
            snap.rotate(f32::from(turn));
            snap.translate(&graphene::Point::new((-w / 2.0) as f32, (-h / 2.0) as f32));
            p.snapshot(snap, w, h);
        }
        snap.restore();
        if dim > 0.0 {
            snap.pop();
            snap.append_color(&black(DIM * dim), &bounds);
        }
        if clip {
            snap.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_scale_with_the_picture() {
        assert_eq!(picture_radius(Body::Bare, 300.0, 600.0), 0.0);
        assert_eq!(picture_radius(Body::Pane, 300.0, 660.0), 15.0);
        assert_eq!(picture_radius(Body::Pane, 660.0, 300.0), picture_radius(Body::Pane, 300.0, 660.0));
        assert_eq!(picture_radius(Body::Pane, 4000.0, 4000.0), 18.0);
    }
}
