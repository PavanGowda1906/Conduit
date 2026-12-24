//! [`HeroPhone`]: the phone as the hero object of a page, drawn with GSK (no images): a
//! brushed-metal frame with side keys, a black bezel, a 37 px-radius screen with its own
//! wallpaper scene, a punch-hole camera, a diagonal glass glare, a ground shadow, and
//! expanding ring waves while the phone rings.
//!
//! The screen is a slot: [`HeroPhone::set_screen`] takes any widget, laid out in the screen's
//! native 254 x 574 coordinates and scaled with the phone. [`LockScreen`] is the standard live
//! content (status bar, clock, date, a state pill, the latest alert, "N more", keys);
//! [`offline_screen`] is the honest "no phone" content for a dark screen.
//!
//! The body is 272 x 592 at scale 1; it shrinks to [`MIN_SCALE`] when space is short and keeps
//! its aspect ratio, centred in its allocation.

use super::material;
use super::motion;
use super::widgets::set_accessible_label;
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};

pub const BODY_W: f32 = 272.0;
pub const BODY_H: f32 = 592.0;
pub const SCREEN_W: i32 = 254;
pub const SCREEN_H: i32 = 574;
const SCREEN_X: f32 = 9.0;
const SCREEN_Y: f32 = 9.0;
const SCREEN_R: f32 = 37.0;
/// Top of the clock's first line box in the lock screen (the face's line box is taller than
/// the 82 px line pitch).
const CLOCK_TOP: f64 = 38.0;
const BODY_R: f32 = 46.0;
/// Smallest scale the phone shrinks to.
pub const MIN_SCALE: f32 = 0.62;
/// Ring wave period (s) and phase offset of the second wave.
const WAVE_PERIOD: f64 = 1.8;
const WAVE_OFFSET: f64 = 0.6;

/// Screen on (live content over the phone wallpaper) or off (dark glass).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhonePower {
    #[default]
    Off,
    On,
}

/// Scale that fits the body in `w` x `h` (never above 1, never below [`MIN_SCALE`]).
pub fn fit_scale(w: f32, h: f32) -> f32 {
    (w / BODY_W).min(h / BODY_H).clamp(MIN_SCALE, 1.0)
}

/// Ring wave `(scale, opacity)` at time `t` seconds for a wave with phase `offset`.
pub fn wave_at(t: f64, offset: f64) -> (f64, f64) {
    let p = ((t - offset) / WAVE_PERIOD).rem_euclid(1.0);
    // cubic-bezier(.2,.6,.3,1)-like ease-out.
    let e = 1.0 - (1.0 - p).powi(3);
    (0.97 + 0.13 * e, 0.7 * (1.0 - e))
}

/// The start and end points of a CSS `angle`-degree linear gradient across a `w` x `h` box.
pub fn css_gradient_line(angle_deg: f32, w: f32, h: f32) -> ((f32, f32), (f32, f32)) {
    let a = angle_deg.to_radians();
    let (dx, dy) = (a.sin(), -a.cos());
    let len = (w * dx).abs() + (h * dy).abs();
    let (cx, cy) = (w / 2.0, h / 2.0);
    (
        (cx - dx * len / 2.0, cy - dy * len / 2.0),
        (cx + dx * len / 2.0, cy + dy * len / 2.0),
    )
}

fn hex(v: u32, a: f32) -> gdk::RGBA {
    gdk::RGBA::new(
        ((v >> 16) & 0xFF) as f32 / 255.0,
        ((v >> 8) & 0xFF) as f32 / 255.0,
        (v & 0xFF) as f32 / 255.0,
        a,
    )
}

fn white(a: f32) -> gdk::RGBA {
    gdk::RGBA::new(1.0, 1.0, 1.0, a)
}

fn black(a: f32) -> gdk::RGBA {
    gdk::RGBA::new(0.0, 0.0, 0.0, a)
}

fn rr(x: f32, y: f32, w: f32, h: f32, r: f32) -> gsk::RoundedRect {
    material::rounded(x, y, w, h, [r; 4], 0.0)
}

thread_local! {
    static SCENE: RefCell<Option<(u16, bool, gdk::Texture)>> = const { RefCell::new(None) };
}

/// The phone's own lock-screen wallpaper (procedural, accent hue), cached.
fn screen_scene() -> gdk::Texture {
    let t = material::lens();
    let key = ((t.hue * 360.0).round() as u16, t.is_dark);
    SCENE.with(|s| {
        if let Some((h, d, tex)) = s.borrow().as_ref() {
            if (*h, *d) == key {
                return tex.clone();
            }
        }
        // The lock screen is always the dark scene (phones dim at night; it also keeps the
        // screen text legible in both app themes).
        let tex = super::backdrop::scene_texture(381, 861, t.hue, true, 21);
        s.replace(Some((key.0, key.1, tex.clone())));
        tex
    })
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct HeroPhone {
        pub screen: RefCell<Option<gtk::Widget>>,
        pub power: Cell<PhonePower>,
        pub ringing: Cell<bool>,
        pub ring_t: Cell<f64>,
        pub ring_start: Cell<i64>,
        pub ring_tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HeroPhone {
        const NAME: &'static str = "ConduitHeroPhone";
        type Type = super::HeroPhone;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("hero-phone");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for HeroPhone {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_overflow(gtk::Overflow::Visible);
            set_accessible_label(&*obj, "Phone", false);
        }

        fn dispose(&self) {
            if let Some(t) = self.ring_tick.take() {
                t.remove();
            }
            if let Some(c) = self.screen.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for HeroPhone {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (nat, min) = match orientation {
                gtk::Orientation::Horizontal => (BODY_W, BODY_W * MIN_SCALE),
                _ => (BODY_H, BODY_H * MIN_SCALE),
            };
            if let Some(c) = self.screen.borrow().as_ref() {
                let _ = c.measure(orientation, -1);
            }
            (min.ceil() as i32, nat.ceil() as i32, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let obj = self.obj();
            let (s, ox, oy) = obj.geometry(width as f32, height as f32);
            if let Some(c) = self.screen.borrow().as_ref() {
                let tr = gsk::Transform::new()
                    .translate(&graphene::Point::new(ox + SCREEN_X * s, oy + SCREEN_Y * s))
                    .scale(s, s);
                c.allocate(SCREEN_W, SCREEN_H, -1, Some(tr));
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    /// The hero phone object (see the module docs).
    pub struct HeroPhone(ObjectSubclass<imp::HeroPhone>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for HeroPhone {
    fn default() -> Self {
        Self::new()
    }
}

impl HeroPhone {
    pub fn new() -> HeroPhone {
        glib::Object::new()
    }

    /// Scale and top-left of the body inside a `w` x `h` allocation (centred).
    fn geometry(&self, w: f32, h: f32) -> (f32, f32, f32) {
        let s = fit_scale(w, h);
        (s, ((w - BODY_W * s) / 2.0).max(0.0).floor(), ((h - BODY_H * s) / 2.0).max(0.0).floor())
    }

    /// The body rectangle in this widget's coordinates (for callouts).
    pub fn body_bounds(&self) -> graphene::Rect {
        let (s, x, y) = self.geometry(self.width() as f32, self.height() as f32);
        graphene::Rect::new(x, y, BODY_W * s, BODY_H * s)
    }

    /// Screen content, laid out at 254 x 574 and scaled with the phone.
    pub fn set_screen(&self, content: Option<&impl IsA<gtk::Widget>>) {
        let imp = self.imp();
        if let Some(old) = imp.screen.take() {
            old.unparent();
        }
        if let Some(c) = content {
            let c = c.as_ref().clone();
            c.set_parent(self);
            imp.screen.replace(Some(c));
        }
        self.queue_resize();
    }

    pub fn screen(&self) -> Option<gtk::Widget> {
        self.imp().screen.borrow().clone()
    }

    pub fn set_power(&self, p: PhonePower) {
        self.imp().power.set(p);
        self.queue_draw();
    }

    pub fn power(&self) -> PhonePower {
        self.imp().power.get()
    }

    /// The accessible description (what the screen shows; never notification text).
    pub fn set_description(&self, text: &str) {
        set_accessible_label(self, text, false);
    }

    /// Expanding ring waves (animated; one static ring when animations are off).
    pub fn set_ringing(&self, on: bool) {
        let imp = self.imp();
        if imp.ringing.replace(on) == on {
            return;
        }
        if let Some(t) = imp.ring_tick.take() {
            t.remove();
        }
        if on && motion::enabled(self) {
            imp.ring_start.set(0);
            let id = self.add_tick_callback(|p, clock| {
                let imp = p.imp();
                let now = clock.frame_time();
                if imp.ring_start.get() == 0 {
                    imp.ring_start.set(now);
                }
                imp.ring_t.set((now - imp.ring_start.get()) as f64 / 1e6);
                p.queue_draw();
                glib::ControlFlow::Continue
            });
            imp.ring_tick.replace(Some(id));
        }
        self.queue_draw();
    }

    pub fn is_ringing(&self) -> bool {
        self.imp().ringing.get()
    }

    fn draw(&self, snap: &gtk::Snapshot) {
        let imp = self.imp();
        let (w, h) = (self.width() as f32, self.height() as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (s, ox, oy) = self.geometry(w, h);
        let t = material::lens();
        snap.save();
        snap.translate(&graphene::Point::new(ox, oy));
        snap.scale(s, s);
        let (bw, bh) = (BODY_W, BODY_H);

        // Ground shadow (contact with the "table").
        let ground = graphene::Rect::new(bw / 2.0 - 130.0, bh + 2.0, 260.0, 44.0);
        snap.append_radial_gradient(
            &ground,
            &graphene::Point::new(bw / 2.0, bh + 16.0),
            118.0,
            16.0,
            0.0,
            1.0,
            &[gsk::ColorStop::new(0.0, black(0.55)), gsk::ColorStop::new(1.0, black(0.0))],
        );

        // Ring waves.
        if imp.ringing.get() {
            let accent = t.accent;
            let col = |a: f64| gdk::RGBA::new(accent.r as f32, accent.g as f32, accent.b as f32, a as f32);
            let waves: Vec<(f64, f64)> = if motion::enabled(self) {
                vec![wave_at(imp.ring_t.get(), 0.0), wave_at(imp.ring_t.get(), WAVE_OFFSET)]
            } else {
                vec![(1.03, 0.45)]
            };
            for (sc, op) in waves {
                if op <= 0.01 {
                    continue;
                }
                snap.save();
                snap.translate(&graphene::Point::new(bw / 2.0, bh / 2.0));
                snap.scale(sc as f32, sc as f32);
                snap.translate(&graphene::Point::new(-bw / 2.0, -bh / 2.0));
                let ring = rr(-18.0, -18.0, bw + 36.0, bh + 36.0, 62.0);
                snap.append_border(&ring, &[1.5; 4], &[col(op * 0.8); 4]);
                snap.restore();
            }
        }

        // Side keys (right edge): volume, power.
        for (y, kh) in [(104.0, 52.0), (176.0, 34.0)] {
            let r = graphene::Rect::new(bw - 3.0, y, 4.0, kh);
            let key = gsk::RoundedRect::new(
                r,
                graphene::Size::new(0.0, 0.0),
                graphene::Size::new(3.0, 3.0),
                graphene::Size::new(3.0, 3.0),
                graphene::Size::new(0.0, 0.0),
            );
            snap.push_rounded_clip(&key);
            snap.append_linear_gradient(
                &r,
                &graphene::Point::new(bw - 3.0, 0.0),
                &graphene::Point::new(bw + 1.0, 0.0),
                &[gsk::ColorStop::new(0.0, hex(0x1E232B, 1.0)), gsk::ColorStop::new(1.0, hex(0x4A515E, 1.0))],
            );
            snap.pop();
        }

        // Frame.
        let body = rr(0.0, 0.0, bw, bh, BODY_R);
        snap.append_outset_shadow(&body, &black(0.6), 0.0, 44.0, 0.0, 90.0);
        snap.append_outset_shadow(&body, &black(0.45), 0.0, 14.0, 0.0, 28.0);
        snap.push_rounded_clip(&body);
        let full = graphene::Rect::new(0.0, 0.0, bw, bh);
        let (a, b) = css_gradient_line(160.0, bw, bh);
        snap.append_linear_gradient(
            &full,
            &graphene::Point::new(a.0, a.1),
            &graphene::Point::new(b.0, b.1),
            &[
                gsk::ColorStop::new(0.0, hex(0x4C5361, 1.0)),
                gsk::ColorStop::new(0.20, hex(0x1C2028, 1.0)),
                gsk::ColorStop::new(0.55, hex(0x2B303A, 1.0)),
                gsk::ColorStop::new(0.82, hex(0x13161C, 1.0)),
                gsk::ColorStop::new(1.0, hex(0x3C424E, 1.0)),
            ],
        );
        snap.append_inset_shadow(&body, &white(0.14), 0.0, 0.0, 1.0, 0.0);
        snap.append_inset_shadow(&body, &white(0.32), 0.0, 1.5, 0.0, 1.0);
        snap.append_inset_shadow(&body, &black(0.6), 0.0, -2.0, 0.0, 3.0);
        snap.pop();

        // Bezel.
        let bezel = rr(3.0, 3.0, bw - 6.0, bh - 6.0, BODY_R - 3.0);
        snap.push_rounded_clip(&bezel);
        snap.append_color(&hex(0x040508, 1.0), bezel.bounds());
        snap.append_inset_shadow(&bezel, &white(0.04), 0.0, 0.0, 1.0, 0.0);
        snap.pop();

        // Screen.
        let (sw, sh) = (SCREEN_W as f32, SCREEN_H as f32);
        let screen = rr(SCREEN_X, SCREEN_Y, sw, sh, SCREEN_R);
        let on = imp.power.get() == PhonePower::On;
        snap.push_rounded_clip(&screen);
        let sr = screen.bounds();
        if on {
            snap.append_color(&hex(0x0E1828, 1.0), sr);
            snap.append_scaled_texture(&screen_scene(), gsk::ScalingFilter::Linear, sr);
        } else {
            // Off: deep glass with the faintest memory of the wallpaper.
            snap.append_color(&hex(0x05070B, 1.0), sr);
            snap.push_opacity(0.10);
            snap.append_scaled_texture(&screen_scene(), gsk::ScalingFilter::Linear, sr);
            snap.pop();
        }
        snap.pop();
        snap.restore();

        // Content, clipped to the screen in widget coordinates (the child carries its own
        // scale transform from size_allocate).
        let screen_w = material::rounded(ox + SCREEN_X * s, oy + SCREEN_Y * s, sw * s, sh * s, [SCREEN_R * s; 4], 0.0);
        snap.push_rounded_clip(&screen_w);
        if let Some(c) = imp.screen.borrow().as_ref() {
            self.snapshot_child(c, snap);
        }
        snap.save();
        snap.translate(&graphene::Point::new(ox, oy));
        snap.scale(s, s);
        // Punch-hole camera.
        let cam = rr(SCREEN_X + 122.0, SCREEN_Y + 11.0, 10.0, 10.0, 5.0);
        snap.push_rounded_clip(&cam);
        snap.append_color(&black(1.0), cam.bounds());
        snap.pop();
        snap.append_inset_shadow(&cam, &hex(0x1A1F28, 1.0), 0.0, 0.0, 1.5, 0.0);
        // Glass glare: a sharp-edged diagonal sheen.
        let (a, b) = css_gradient_line(118.0, sw, sh);
        snap.append_linear_gradient(
            &graphene::Rect::new(SCREEN_X, SCREEN_Y, sw, sh),
            &graphene::Point::new(SCREEN_X + a.0, SCREEN_Y + a.1),
            &graphene::Point::new(SCREEN_X + b.0, SCREEN_Y + b.1),
            &[
                gsk::ColorStop::new(0.0, white(if on { 0.085 } else { 0.11 })),
                gsk::ColorStop::new(0.33, white(if on { 0.025 } else { 0.04 })),
                gsk::ColorStop::new(0.335, white(0.0)),
                gsk::ColorStop::new(1.0, white(0.0)),
            ],
        );
        // Screen-edge rim (the glass meets the bezel).
        snap.append_inset_shadow(&screen, &white(0.05), 0.0, 0.0, 1.0, 0.0);
        snap.restore();
        snap.pop();
    }
}

/// The standard live lock screen (all text comes from the caller's live state).
pub struct LockScreen {
    pub root: gtk::Fixed,
    pub status_left: gtk::Widget,
    pub status_right: gtk::Label,
    pub hours: gtk::Label,
    pub minutes: gtk::Label,
    pub date: gtk::Label,
    pub pill: gtk::Box,
    pill_label: gtk::Label,
    pub card: gtk::Box,
    card_app: gtk::Label,
    card_title: gtk::Label,
    card_body: gtk::Label,
    pub more: gtk::Label,
}

fn centred(child: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.set_size_request(SCREEN_W, -1);
    child.as_ref().set_halign(gtk::Align::Center);
    child.as_ref().set_hexpand(true);
    b.append(child);
    b
}

fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class(class);
    l
}

impl Default for LockScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl LockScreen {
    pub fn new() -> LockScreen {
        use super::icon::sym;
        let root = gtk::Fixed::new();
        root.add_css_class("cg-phone-screen");
        root.set_size_request(SCREEN_W, SCREEN_H);

        // Status bar.
        let bar = gtk::CenterBox::new();
        bar.set_size_request(SCREEN_W - 44, 30);
        let status_left = super::icon(sym::LINK, 13, false);
        status_left.add_css_class("cg-phone-status");
        let right = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        right.append(&{
            let i = super::icon(sym::WIFI, 13, true);
            i.add_css_class("cg-phone-status");
            i
        });
        let status_right = label("", "cg-phone-status");
        status_right.add_css_class("cg-numeric");
        right.append(&status_right);
        bar.set_start_widget(Some(&status_left));
        bar.set_end_widget(Some(&right));
        root.put(&bar, 22.0, 0.0);

        // Clock (two stacked lines) and date.
        // Two stacked lines 82 px apart (glyph boxes may overlap; Fixed allows it).
        let hours = label("", "cg-phone-clock");
        let minutes = label("", "cg-phone-clock");
        root.put(&centred(&hours), 0.0, CLOCK_TOP);
        root.put(&centred(&minutes), 0.0, CLOCK_TOP + 82.0);
        let date = label("", "cg-phone-date");
        root.put(&centred(&date), 0.0, 230.0);

        // State pill ("Ringing from your desktop").
        let pill = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        pill.add_css_class("cg-phone-pill");
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.set_size_request(6, 6);
        dot.set_valign(gtk::Align::Center);
        dot.add_css_class("cg-phone-pill-dot");
        let pill_label = gtk::Label::new(None);
        pill.append(&dot);
        pill.append(&pill_label);
        pill.set_visible(false);
        root.put(&centred(&pill), 0.0, 258.0);

        // Latest alert card.
        let card = gtk::Box::new(gtk::Orientation::Vertical, 2);
        card.add_css_class("cg-phone-card");
        card.set_size_request(230, -1);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        let badge = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        badge.add_css_class("cg-phone-badge");
        badge.set_size_request(18, 18);
        badge.set_valign(gtk::Align::Center);
        let badge_icon = super::icon(sym::ALERTS, 11, true);
        badge.append(&badge_icon);
        super::widgets::lens::centre_in_tile(&badge, &badge_icon);
        let card_app = label("", "cg-phone-app");
        card_app.set_xalign(0.0);
        card_app.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&badge);
        head.append(&card_app);
        let card_title = label("", "cg-phone-title");
        card_title.set_xalign(0.0);
        card_title.set_margin_top(5);
        card_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let card_body = label("", "cg-phone-body");
        card_body.set_xalign(0.0);
        card_body.set_wrap(true);
        card_body.set_lines(2);
        card_body.set_ellipsize(gtk::pango::EllipsizeMode::End);
        card_body.set_max_width_chars(30);
        card.append(&head);
        card.append(&card_title);
        card.append(&card_body);
        card.set_visible(false);
        root.put(&card, 12.0, 302.0);
        let more = label("", "cg-phone-more");
        more.set_visible(false);
        root.put(&centred(&more), 0.0, 416.0);

        // Lock-screen keys and home bar (decorative).
        for (x, sym_name) in [(20.0, sym::FLASHLIGHT), (SCREEN_W as f64 - 64.0, sym::CAMERA)] {
            let k = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            k.add_css_class("cg-phone-key");
            k.set_size_request(44, 44);
            let i = super::icon(sym_name, 18, false);
            k.append(&i);
            super::widgets::lens::centre_in_tile(&k, &i);
            root.put(&k, x, 500.0);
        }
        let lock = super::icon(sym::LOCK, 22, false);
        lock.add_css_class("cg-phone-status");
        root.put(&centred(&lock), 0.0, 511.0);
        let home = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        home.set_size_request(96, 4);
        home.add_css_class("cg-phone-homebar");
        root.put(&home, 79.0, 556.0);

        LockScreen {
            root,
            status_left,
            status_right,
            hours,
            minutes,
            date,
            pill,
            pill_label,
            card,
            card_app,
            card_title,
            card_body,
            more,
        }
    }

    /// `"21"`, `"47"`.
    pub fn set_time(&self, hours: &str, minutes: &str) {
        self.hours.set_text(hours);
        self.minutes.set_text(minutes);
    }

    pub fn set_date(&self, date: &str) {
        self.date.set_text(date);
    }

    /// Battery reading in the status bar; `None` hides it.
    pub fn set_battery(&self, level: Option<u8>) {
        self.status_right
            .set_text(&level.map(|l| format!("{}%", l.min(100))).unwrap_or_default());
    }

    /// The latest alert (app, title, body). Show only what the user already allowed to mirror.
    pub fn set_alert(&self, alert: Option<(&str, &str, &str)>) {
        match alert {
            Some((app, title, body)) => {
                self.card_app.set_text(app);
                self.card_title.set_text(title);
                self.card_body.set_text(body);
                self.card_body.set_visible(!body.is_empty());
                self.card.set_visible(true);
            }
            None => self.card.set_visible(false),
        }
    }

    /// "2 more from Chat and Calendar"; `None` hides it.
    pub fn set_more(&self, text: Option<&str>) {
        self.more.set_text(text.unwrap_or(""));
        self.more.set_visible(text.is_some());
    }

    /// A state pill under the date ("Ringing from your desktop"); `None` hides it.
    pub fn set_pill(&self, text: Option<&str>) {
        self.pill_label.set_text(text.unwrap_or(""));
        self.pill.set_visible(text.is_some());
    }
}

/// Screen content for a phone that is not connected: a quiet centred mark and two lines.
pub fn offline_screen(title: &str, body: &str) -> gtk::Box {
    use super::icon::sym;
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.add_css_class("cg-phone-screen");
    root.set_size_request(SCREEN_W, SCREEN_H);
    root.set_valign(gtk::Align::Center);
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 8);
    inner.set_valign(gtk::Align::Center);
    inner.set_vexpand(true);
    inner.set_margin_start(28);
    inner.set_margin_end(28);
    let mark = super::icon(sym::LINK_OFF, 28, false);
    mark.add_css_class("cg-phone-offline-body");
    mark.set_margin_bottom(6);
    let t = gtk::Label::new(Some(title));
    t.add_css_class("cg-phone-offline-title");
    t.set_wrap(true);
    t.set_justify(gtk::Justification::Center);
    let b = gtk::Label::new(Some(body));
    b.add_css_class("cg-phone-offline-body");
    b.set_wrap(true);
    b.set_justify(gtk::Justification::Center);
    b.set_max_width_chars(24);
    inner.append(&mark);
    inner.append(&t);
    inner.append(&b);
    root.append(&inner);
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_fits_and_is_bounded() {
        assert_eq!(fit_scale(1000.0, 1000.0), 1.0);
        assert!((fit_scale(272.0, 296.0) - MIN_SCALE).abs() < 1e-6);
        assert!((fit_scale(204.0, 900.0) - 0.75).abs() < 1e-6);
    }

    #[test]
    fn waves_expand_and_fade() {
        let (s0, o0) = wave_at(0.0, 0.0);
        let (s1, o1) = wave_at(1.7, 0.0);
        assert!((s0 - 0.97).abs() < 1e-9 && (o0 - 0.7).abs() < 1e-9);
        assert!(s1 > 1.09 && o1 < 0.01);
        // Periodic, and the second wave is phase-shifted.
        let (a, b) = (wave_at(0.3, 0.0), wave_at(0.3 + WAVE_PERIOD, 0.0));
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        assert_ne!(wave_at(0.3, 0.0), wave_at(0.3, WAVE_OFFSET));
    }

    #[test]
    fn gradient_line_matches_css() {
        // 180deg runs top to bottom through the centre.
        let ((x0, y0), (x1, y1)) = css_gradient_line(180.0, 100.0, 200.0);
        assert!((x0 - 50.0).abs() < 1e-3 && y0.abs() < 1e-3 && (x1 - 50.0).abs() < 1e-3 && (y1 - 200.0).abs() < 1e-3);
        // 90deg runs left to right.
        let ((x0, _), (x1, _)) = css_gradient_line(90.0, 100.0, 200.0);
        assert!(x0.abs() < 1e-3 && (x1 - 100.0).abs() < 1e-3);
    }
}
