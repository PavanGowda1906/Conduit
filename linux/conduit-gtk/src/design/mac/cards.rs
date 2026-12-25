//! Cards and what is on them.

use super::controls::{button, small, strong, Kind, Listeners};
use super::icon::{ic, icon, tinted, Tint};
use super::tokens::Palette;
use crate::design::widgets::{set_accessible_label, text};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

/// A vertical card with 16 px padding.
pub fn card() -> gtk::Box {
    card_padded(16)
}

/// A vertical card; paddings are classes `mac-p-0`, `-12`, `-14`, `-16`, `-18`.
pub fn card_padded(p: i32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("mac-card");
    b.set_overflow(gtk::Overflow::Hidden);
    b.add_css_class(match p {
        i32::MIN..=5 => "mac-p-0",
        6..=12 => "mac-p-12",
        13..=14 => "mac-p-14",
        15..=16 => "mac-p-16",
        _ => "mac-p-18",
    });
    b
}

/// Draws `w` again when light and dark change, for as long as it lives.
fn redraw_with_dark(w: &gtk::Widget) {
    let (weak, id) = (w.downgrade(), Rc::new(Cell::new(None::<glib::SignalHandlerId>)));
    let slot = Rc::clone(&id);
    id.set(Some(adw::StyleManager::default().connect_dark_notify(move |sm| match weak.upgrade() {
        Some(w) => w.queue_draw(),
        None => {
            if let Some(id) = slot.take() {
                sm.disconnect(id);
            }
        }
    })));
}

// ---- Bar -----------------------------------------------------------------------------------------------

/// Colours of a [`Bar`]'s parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Blue,
    Green,
    Orange,
    Red,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Bar {
        pub parts: RefCell<Vec<(f64, Fill)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Bar {
        const NAME: &'static str = "ConduitMacBar";
        type Type = super::Bar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Bar {
        fn constructed(&self) {
            self.parent_constructed();
            redraw_with_dark(self.obj().upcast_ref());
        }
    }

    impl WidgetImpl for Bar {
        fn measure(&self, o: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            if o == gtk::Orientation::Vertical { (12, 12, -1, -1) } else { (40, 120, -1, -1) }
        }

        fn snapshot(&self, snap: &gtk::Snapshot) {
            let p = Palette::of(adw::StyleManager::default().is_dark());
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            let paint = |x: f32, w: f32, c: u32| {
                if w <= 0.0 {
                    return;
                }
                let r = graphene::Rect::new(x, 0.0, w, h);
                snap.push_rounded_clip(&gsk::RoundedRect::from_rect(r, (h / 2.0).min(w / 2.0)));
                snap.append_color(&rgba(c), &r);
                snap.pop();
            };
            let color = |f: Fill| match f {
                Fill::Blue => p.fill,
                Fill::Green => p.green,
                Fill::Orange => p.orange,
                Fill::Red => p.red,
            };
            let parts = self.parts.borrow();
            if let [(v, f)] = parts.as_slice() {
                paint(0.0, w, p.track);
                paint(0.0, w * *v as f32, color(*f));
                return;
            }
            for (x, len, f) in layout(&parts, w) {
                paint(x, len, f.map_or(p.track, color));
            }
        }
    }
}

/// Parts of a bar `w` wide, 3 px apart, and what is left as the last one: `(x, width, fill)`.
fn layout(parts: &[(f64, Fill)], w: f32) -> Vec<(f32, f32, Option<Fill>)> {
    const GAP: f32 = 3.0;
    let used: f64 = parts.iter().map(|p| p.0.max(0.0)).sum();
    let rest = (1.0 - used).max(0.0);
    let all: Vec<(f64, Option<Fill>)> =
        parts.iter().map(|p| (p.0.max(0.0), Some(p.1))).chain([(rest, None)]).filter(|p| p.0 > 1e-6).collect();
    let total = used.max(1.0);
    let room = w - GAP * (all.len() as f32 - 1.0);
    let mut x = 0.0;
    all.into_iter()
        .map(|(v, f)| {
            let len = (room * (v / total) as f32).max(0.0);
            let r = (x, len, f);
            x += len + GAP;
            r
        })
        .collect()
}

glib::wrapper! {
    /// A 12 px bar of one or more coloured parts on a grey track.
    pub struct Bar(ObjectSubclass<imp::Bar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Bar {
    pub fn new() -> Bar {
        let b: Bar = glib::Object::new();
        b.set_hexpand(true);
        b.set_valign(gtk::Align::Center);
        b
    }

    /// Shares of the whole, 0 to 1 each.
    pub fn set(&self, parts: &[(f64, Fill)]) {
        let parts: Vec<(f64, Fill)> = parts.iter().map(|p| (p.0.clamp(0.0, 1.0), p.1)).collect();
        if *self.imp().parts.borrow() != parts {
            self.imp().parts.replace(parts);
            self.queue_draw();
        }
    }
}

impl Default for Bar {
    fn default() -> Bar {
        Bar::new()
    }
}

fn rgba(c: u32) -> gdk::RGBA {
    let f = |v: u32| (v & 255) as f32 / 255.0;
    gdk::RGBA::new(f(c >> 16), f(c >> 8), f(c), 1.0)
}

// ---- Widget card ------------------------------------------------------------------------------------------

/// A small card: icon and label, a big number, a bar, a note. Parts without a value are hidden; put
/// anything else into `body` (now playing).
#[derive(Clone)]
pub struct Stat {
    pub root: gtk::Box,
    pub number: gtk::Label,
    pub bar: Bar,
    pub note: gtk::Label,
    /// Between the head and the number, empty at first.
    pub body: gtk::Box,
}

impl Stat {
    pub fn new(path: &'static str, tint: Tint, label: &str) -> Stat {
        let root = card_padded(18);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        head.append(&tinted(path, 17, tint).weight(1.9));
        let l = text(label, &["mac-widget-label"]);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&l);
        let number = text("", &["mac-num"]);
        number.set_ellipsize(gtk::pango::EllipsizeMode::End);
        number.set_margin_top(8);
        number.set_visible(false);
        let bar = Bar::new();
        bar.set_margin_top(8);
        bar.set_visible(false);
        let note = small("");
        note.set_ellipsize(gtk::pango::EllipsizeMode::End);
        note.set_margin_top(9);
        note.set_visible(false);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&head);
        root.append(&body);
        root.append(&number);
        root.append(&bar);
        root.append(&note);
        Stat { root, number, bar, note, body }
    }

    pub fn set_number(&self, s: &str) {
        self.number.set_text(s);
        self.number.set_visible(!s.is_empty());
    }

    /// Empty hides the bar.
    pub fn set_bar(&self, parts: &[(f64, Fill)]) {
        self.bar.set(parts);
        self.bar.set_visible(!parts.is_empty());
    }

    pub fn set_note(&self, s: &str) {
        self.note.set_text(s);
        self.note.set_visible(!s.is_empty());
    }
}

// ---- Quick Settings tile ---------------------------------------------------------------------------------

/// A Quick Settings tile: icon, label, state. On, it is a pill in the primary colour. It shows what it
/// is told: a click changes nothing by itself, `connect_clicked` asks and [`Tile::set_on`] answers.
///
/// Put tiles into `Columns::new(200, 4, 12)`.
#[derive(Clone)]
pub struct Tile {
    pub root: gtk::Button,
    icon: super::Icon,
    label: gtk::Label,
    state: gtk::Label,
}

impl Tile {
    pub fn new(path: &'static str, label: &str, state: &str) -> Tile {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 13);
        let icon = icon(path, 24);
        row.append(&icon);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
        words.set_valign(gtk::Align::Center);
        let l = text(label, &["mac-qs-label"]);
        let s = text("", &["mac-qs-state"]);
        for w in [&l, &s] {
            w.set_ellipsize(gtk::pango::EllipsizeMode::End);
            words.append(w);
        }
        row.append(&words);
        let root = gtk::Button::builder().child(&row).build();
        root.add_css_class("mac-qs");
        let t = Tile { root, icon, label: l, state: s };
        t.set_state(state);
        t
    }

    /// 64 high on the control colour, for a panel.
    pub fn compact(self) -> Tile {
        self.root.add_css_class("compact");
        self
    }

    /// A tile that switches something: screen readers hear whether it is on.
    pub fn set_on(&self, on: bool) {
        if on {
            self.root.add_css_class("on");
        } else {
            self.root.remove_css_class("on");
        }
        let pressed = if on { gtk::AccessibleTristate::True } else { gtk::AccessibleTristate::False };
        self.root.update_state(&[gtk::accessible::State::Pressed(pressed)]);
    }

    pub fn is_on(&self) -> bool {
        self.root.has_css_class("on")
    }

    /// The second line ("In step", "Tap to open"); empty hides it.
    pub fn set_state(&self, s: &str) {
        self.state.set_text(s);
        self.state.set_visible(!s.is_empty());
        self.name();
    }

    pub fn set_label(&self, s: &str) {
        self.label.set_text(s);
        self.name();
    }

    pub fn set_icon(&self, path: &'static str) {
        self.icon.set_path(path);
    }

    /// Not now, with the reason as its tooltip.
    pub fn set_blocked(&self, why: Option<&str>) {
        self.root.set_sensitive(why.is_none());
        self.root.set_tooltip_text(why);
    }

    pub fn connect_clicked(&self, f: impl Fn() + 'static) {
        self.root.connect_clicked(move |_| f());
    }

    fn name(&self) {
        let (l, s) = (self.label.text(), self.state.text());
        let name = if s.is_empty() { l.to_string() } else { format!("{l}, {s}") };
        set_accessible_label(&self.root, &name, false);
    }
}

// ---- App tiles and thumbnails ---------------------------------------------------------------------------------

/// The coloured plates, for apps and people without a picture of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plate {
    Green,
    Blue,
    Sky,
    Orange,
    Pink,
    Teal,
    Yellow,
    Red,
    Gray,
}

/// The last one is not given to names.
const PLATES: [(Plate, u32, u32); 9] = [
    (Plate::Green, 0x34C759, 0x1E9E43),
    (Plate::Blue, 0x3DA5FF, 0x0A63D8),
    (Plate::Sky, 0x5AC8FA, 0x1C7FD6),
    (Plate::Orange, 0xFF9F5A, 0xE4552E),
    (Plate::Pink, 0xFF6B81, 0xD92646),
    (Plate::Teal, 0x5BD08A, 0x2489C5),
    (Plate::Yellow, 0xFFD45A, 0xE89A0C),
    (Plate::Red, 0xFF7A70, 0xD93A32),
    (Plate::Gray, 0x8E8E93, 0x4A4A4E),
];

/// The plate a name always gets.
pub fn plate(name: &str) -> Plate {
    let sum = name.chars().fold(7u32, |a, c| a.wrapping_mul(31).wrapping_add(u32::from(c)));
    PLATES.get(sum as usize % (PLATES.len() - 1)).map_or(Plate::Gray, |p| p.0)
}

mod tile_imp {
    use super::*;

    pub struct TileFace {
        pub px: Cell<i32>,
        pub plate: Cell<Plate>,
        pub picture: RefCell<Option<gdk::Paintable>>,
        pub child: RefCell<Option<gtk::Widget>>,
    }

    impl Default for TileFace {
        fn default() -> TileFace {
            TileFace { px: Cell::new(34), plate: Cell::new(Plate::Gray), picture: RefCell::default(), child: RefCell::default() }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileFace {
        const NAME: &'static str = "ConduitMacTile";
        type Type = super::AppTile;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for TileFace {
        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for TileFace {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (self.px.get(), self.px.get(), -1, -1)
        }

        fn size_allocate(&self, w: i32, h: i32, _: i32) {
            if let Some(c) = &*self.child.borrow() {
                // A letter may ask for more than a tiny tile has.
                let need = |o| c.measure(o, -1).0;
                let (cw, ch) = (w.max(need(gtk::Orientation::Horizontal)), h.max(need(gtk::Orientation::Vertical)));
                c.size_allocate(&gdk::Rectangle::new((w - cw) / 2, (h - ch) / 2, cw, ch), -1);
            }
        }

        fn snapshot(&self, snap: &gtk::Snapshot) {
            let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
            let s = w.min(h);
            let r = graphene::Rect::new((w - s) / 2.0, (h - s) / 2.0, s, s);
            snap.push_rounded_clip(&gsk::RoundedRect::from_rect(r, (s * 0.25).round()));
            if let Some(p) = &*self.picture.borrow() {
                snap.save();
                snap.translate(&graphene::Point::new(r.x(), r.y()));
                p.snapshot(snap, f64::from(s), f64::from(s));
                snap.restore();
            } else {
                let (a, b) = PLATES.iter().find(|p| p.0 == self.plate.get()).map_or((0x8E8E93, 0x4A4A4E), |p| (p.1, p.2));
                snap.append_linear_gradient(
                    &r,
                    &graphene::Point::new(0.0, r.y()),
                    &graphene::Point::new(0.0, r.y() + s),
                    &[gsk::ColorStop::new(0.0, rgba(a)), gsk::ColorStop::new(1.0, rgba(b))],
                );
            }
            snap.pop();
            if let Some(c) = &*self.child.borrow() {
                self.obj().snapshot_child(c, snap);
            }
        }
    }
}

glib::wrapper! {
    /// A rounded square: an app's icon, or a white line icon or letter on a coloured plate.
    pub struct AppTile(ObjectSubclass<tile_imp::TileFace>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl AppTile {
    /// 34 in lists, 40 in the row of apps on Home, 52 and more in grids.
    pub fn new(px: i32) -> AppTile {
        let t: AppTile = glib::Object::new();
        t.imp().px.set(px);
        t.add_css_class("mac-tile");
        t.set_halign(gtk::Align::Center);
        t.set_valign(gtk::Align::Center);
        t
    }

    fn set_child(&self, w: Option<gtk::Widget>) {
        if let Some(old) = self.imp().child.take() {
            old.unparent();
        }
        if let Some(w) = w {
            w.set_halign(gtk::Align::Center);
            w.set_valign(gtk::Align::Center);
            w.set_parent(self);
            self.imp().child.replace(Some(w));
        }
        self.queue_resize();
    }

    /// The app's own icon.
    pub fn set_picture(&self, p: &impl IsA<gdk::Paintable>) {
        self.imp().picture.replace(Some(p.as_ref().clone()));
        self.set_child(None);
    }

    pub fn set_symbol(&self, path: &'static str, plate: Plate) {
        self.imp().picture.replace(None);
        self.imp().plate.set(plate);
        let px = (f64::from(self.imp().px.get()) * 0.56).round() as i32;
        self.set_child(Some(icon(path, px).weight(1.9).upcast()));
    }

    /// The first letter of `name` on the plate it always gets.
    pub fn set_letter(&self, name: &str) {
        self.imp().picture.replace(None);
        self.imp().plate.set(plate(name));
        let c: String = name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let l = gtk::Label::new(Some(&c));
        let attrs = gtk::pango::AttrList::new();
        attrs.insert(gtk::pango::AttrSize::new_size_absolute(self.imp().px.get() * gtk::pango::SCALE / 2));
        attrs.insert(gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Semibold));
        l.set_attributes(Some(&attrs));
        self.set_child(Some(l.upcast()));
    }
}

/// A tile with its name under it, as in "Pinned apps".
pub fn app_label(tile: &AppTile, name: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 5);
    b.append(tile);
    let l = gtk::Label::new(Some(name));
    l.add_css_class("mac-app-label");
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_max_width_chars(12);
    b.append(&l);
    b
}

/// A picture that fills its box, cropped, with round corners; a play sign for videos.
#[derive(Clone)]
pub struct Thumb {
    pub root: gtk::Overlay,
    pub picture: gtk::Picture,
    play: gtk::Box,
    blank: super::Icon,
}

impl Thumb {
    /// `w` < 0: as wide as there is room.
    pub fn new(w: i32, h: i32) -> Thumb {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        // A big picture must not ask for its own size.
        let holder = gtk::Overlay::new();
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        base.set_size_request(w.max(-1), h);
        holder.set_child(Some(&base));
        holder.add_overlay(&picture);
        holder.set_overflow(gtk::Overflow::Hidden);
        holder.add_css_class("mac-thumb");
        let blank = tinted(ic::PHOTO, 22, Tint::Muted);
        holder.add_overlay(&blank);
        let play = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        play.add_css_class("mac-thumb-play");
        play.set_halign(gtk::Align::Center);
        play.set_valign(gtk::Align::Center);
        let i = icon(ic::PLAY, 15).weight(2.0).filled();
        i.set_hexpand(true);
        play.append(&i);
        play.set_visible(false);
        holder.add_overlay(&play);
        Thumb { root: holder, picture, play, blank }
    }

    /// `None`: a quiet placeholder while it loads.
    pub fn set(&self, p: Option<&gdk::Paintable>) {
        self.picture.set_paintable(p);
        self.blank.set_visible(p.is_none() && !self.play.is_visible());
    }

    pub fn set_video(&self, on: bool) {
        self.play.set_visible(on);
        self.blank.set_visible(!on && self.picture.paintable().is_none());
    }
}

/// A thumbnail's two lines: what and when.
pub fn caption(what: &str, when: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 1);
    for l in [text(what, &["mac-cap"]), text(when, &["mac-tiny"])] {
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        b.append(&l);
    }
    b
}

// ---- Drop zone ------------------------------------------------------------------------------------------------

/// A dashed place for files. A click opens the desktop's file chooser.
#[derive(Clone)]
pub struct DropZone {
    pub root: gtk::Button,
    pub label: gtk::Label,
}

impl DropZone {
    /// `height`: 84 on a page, 62 in a narrow column. `run` gets the files.
    pub fn new(label: &str, height: i32, run: impl Fn(Vec<PathBuf>) + 'static) -> DropZone {
        let run: Rc<dyn Fn(Vec<PathBuf>)> = Rc::new(run);
        let root = gtk::Button::new();
        root.add_css_class("mac-drop");
        root.set_size_request(-1, height);
        set_accessible_label(&root, label, false);
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        inner.set_halign(gtk::Align::Center);
        inner.append(&tinted(ic::UP, 20, Tint::Link));
        let l = gtk::Label::new(Some(label));
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        inner.append(&l);
        root.set_child(Some(&inner));

        let choose = Rc::clone(&run);
        root.connect_clicked(move |b| {
            let win = b.root().and_downcast::<gtk::Window>();
            let run = Rc::clone(&choose);
            let dialog = gtk::FileDialog::builder().title("Send to the phone").build();
            dialog.open_multiple(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| {
                let Ok(list) = r else { return };
                let files: Vec<PathBuf> =
                    list.iter::<gtk::gio::File>().filter_map(|f| f.ok()).filter_map(|f| f.path()).collect();
                if !files.is_empty() {
                    run(files);
                }
            });
        });

        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = root.downgrade();
        target.connect_enter(move |_, _, _| {
            if let Some(w) = weak.upgrade() {
                w.add_css_class("over");
            }
            gdk::DragAction::COPY
        });
        let weak = root.downgrade();
        target.connect_leave(move |_| {
            if let Some(w) = weak.upgrade() {
                w.remove_css_class("over");
            }
        });
        let weak = root.downgrade();
        target.connect_drop(move |_, v, _, _| {
            if let Some(w) = weak.upgrade() {
                w.remove_css_class("over");
            }
            let Ok(list) = v.get::<gdk::FileList>() else { return false };
            let files: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            if files.is_empty() {
                return false;
            }
            run(files);
            true
        });
        root.add_controller(target);
        DropZone { root, label: l }
    }
}

// ---- Empty states and notices --------------------------------------------------------------------------------------

/// "Nothing here": an icon, a line, a sentence, and perhaps what to do.
pub fn empty(path: &'static str, heading: &str, body: &str, action: Option<gtk::Button>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
    b.set_halign(gtk::Align::Center);
    b.set_valign(gtk::Align::Center);
    b.set_margin_top(28);
    b.set_margin_bottom(28);
    b.set_margin_start(20);
    b.set_margin_end(20);
    let i = tinted(path, 34, Tint::Muted).weight(1.4);
    i.set_margin_bottom(8);
    b.append(&i);
    let h = strong(heading);
    let t = small(body);
    for l in [&h, &t] {
        l.set_xalign(0.5);
        l.set_justify(gtk::Justification::Center);
        l.set_wrap(true);
        l.set_max_width_chars(46);
        b.append(l);
    }
    t.set_visible(!body.is_empty());
    if let Some(a) = action {
        a.set_halign(gtk::Align::Center);
        a.set_margin_top(12);
        b.append(&a);
    }
    b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoticeKind {
    #[default]
    Info,
    /// Paused, waiting, not answering.
    Wait,
    Bad,
}

/// One line across the page with one button ("Paused", "The phone is not answering").
#[derive(Clone)]
pub struct Notice {
    pub root: gtk::Box,
    pub text: gtk::Label,
    pub button: gtk::Button,
    dot: gtk::Box,
}

impl Notice {
    /// Hidden until [`Notice::show`].
    pub fn new(run: impl Fn() + 'static) -> Notice {
        let root = gtk::Box::builder().spacing(10).accessible_role(gtk::AccessibleRole::Status).build();
        root.add_css_class("mac-notice");
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("mac-dot");
        dot.set_valign(gtk::Align::Center);
        let l = text("", &["mac-text"]);
        l.set_wrap(true);
        l.set_hexpand(true);
        let b = button("", None, Kind::Normal);
        b.connect_clicked(move |_| run());
        root.append(&dot);
        root.append(&l);
        root.append(&b);
        root.set_visible(false);
        Notice { root, text: l, button: b, dot }
    }

    /// An empty `action` leaves the button out.
    pub fn show(&self, kind: NoticeKind, s: &str, action: &str) {
        for (class, dot, on) in [("wait", "busy", kind == NoticeKind::Wait), ("bad", "bad", kind == NoticeKind::Bad)] {
            for (w, c) in [(&self.root, class), (&self.dot, dot)] {
                if on {
                    w.add_css_class(c);
                } else {
                    w.remove_css_class(c);
                }
            }
        }
        self.text.set_text(s);
        super::set_button(&self.button, action, None);
        self.button.set_visible(!action.is_empty());
        self.root.set_visible(true);
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }
}

// ---- Picture choice --------------------------------------------------------------------------------------------------

/// Two or three pictures with a radio button each, as "Where to show the phone" in the settings. It
/// works as long as its `root` lives.
pub struct PictureChoice {
    pub root: super::Columns,
    state: Rc<Choice>,
}

/// Owned by the buttons, so it holds them weakly.
struct Choice {
    buttons: RefCell<Vec<glib::WeakRef<gtk::Button>>>,
    selected: Cell<usize>,
    changed: Listeners,
}

impl Choice {
    fn select(&self, i: usize) {
        if self.selected.replace(i) == i {
            return;
        }
        for (n, b) in self.buttons.borrow().iter().enumerate() {
            let Some(b) = b.upgrade() else { continue };
            if n == i {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
            let on = if n == i { gtk::AccessibleTristate::True } else { gtk::AccessibleTristate::False };
            b.update_state(&[gtk::accessible::State::Checked(on)]);
        }
    }
}

impl PictureChoice {
    /// `(title, sentence, picture)`; the picture is 140 high ([`phone_art`]).
    pub fn new(items: &[(&str, &str, gtk::Widget)], selected: usize) -> Rc<PictureChoice> {
        let root = super::Columns::new(200, items.len() as i32, 22);
        let state = Rc::new(Choice {
            buttons: RefCell::default(),
            selected: Cell::new(usize::MAX),
            changed: Listeners::default(),
        });
        for (i, (name, line, art)) in items.iter().enumerate() {
            let b = gtk::Button::builder().accessible_role(gtk::AccessibleRole::Radio).build();
            b.add_css_class("mac-choice");
            b.set_valign(gtk::Align::Start);
            set_accessible_label(&b, name, false);
            let col = gtk::Box::new(gtk::Orientation::Vertical, 11);
            let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
            frame.add_css_class("mac-art");
            art.set_size_request(-1, 140);
            art.set_hexpand(true);
            frame.append(art);
            col.append(&frame);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
            let radio = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            radio.add_css_class("mac-radio");
            radio.set_valign(gtk::Align::Start);
            let check = icon(ic::CHECK, 12).weight(3.0);
            check.set_hexpand(true);
            radio.append(&check);
            row.append(&radio);
            let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
            words.append(&strong(name));
            let l = small(line);
            l.set_wrap(true);
            words.append(&l);
            words.set_hexpand(true);
            row.append(&words);
            col.append(&row);
            b.set_child(Some(&col));
            root.add(&b);
            state.buttons.borrow_mut().push(b.downgrade());
            let st = Rc::clone(&state);
            b.connect_clicked(move |_| {
                if st.selected.get() != i {
                    st.select(i);
                    st.changed.tell(i);
                }
            });
        }
        state.select(selected);
        Rc::new(PictureChoice { root, state })
    }

    pub fn selected(&self) -> usize {
        self.state.selected.get()
    }

    /// Chooses without telling the listeners.
    pub fn select(&self, i: usize) {
        self.state.select(i);
    }

    pub fn connect_changed(&self, f: impl Fn(usize) + 'static) {
        self.state.changed.add(f);
    }
}

/// The three pictures of "Where to show the phone".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneArt {
    WhenOpened,
    Beside,
    OwnWindow,
}

mod art_imp {
    use super::*;

    #[derive(Default)]
    pub struct Art {
        pub kind: Cell<Option<PhoneArt>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Art {
        const NAME: &'static str = "ConduitMacPhoneArt";
        type Type = super::Art;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Art {
        fn constructed(&self) {
            self.parent_constructed();
            redraw_with_dark(self.obj().upcast_ref());
        }
    }

    impl WidgetImpl for Art {
        fn snapshot(&self, snap: &gtk::Snapshot) {
            let Some(kind) = self.kind.get() else { return };
            let p = Palette::of(adw::StyleManager::default().is_dark());
            let left = ((self.obj().width() as f32 - 230.0) / 2.0).max(0.0);
            snap.translate(&graphene::Point::new(left, 0.0));
            let block = |x: f32, y: f32, w: f32, h: f32, r: f32, c: u32| {
                let rect = graphene::Rect::new(x, y, w, h);
                snap.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, r));
                snap.append_color(&rgba(c), &rect);
                snap.pop();
            };
            let window = |x: f32, y: f32, w: f32, h: f32, lines: &[f32]| {
                block(x - 1.0, y - 1.0, w + 2.0, h + 2.0, 7.0, p.track);
                let all = graphene::Rect::new(x, y, w, h);
                snap.push_rounded_clip(&gsk::RoundedRect::from_rect(all, 6.0));
                snap.append_color(&rgba(p.bg), &all);
                snap.append_color(&rgba(p.side), &graphene::Rect::new(x, y, 34.0, h));
                snap.pop();
                for (i, l) in lines.iter().enumerate() {
                    block(x + 46.0, y + 16.0 + 14.0 * i as f32, *l, 6.0, 3.0, p.track);
                }
            };
            let phone = |x: f32, y: f32, h: f32| {
                let w = (h * 0.46).round();
                block(x - 2.0, y - 2.0, w + 4.0, h + 4.0, 8.0, 0x0A0A0B);
                let r = graphene::Rect::new(x, y, w, h);
                snap.push_rounded_clip(&gsk::RoundedRect::from_rect(r, 6.0));
                snap.append_linear_gradient(
                    &r,
                    &graphene::Point::new(x, y),
                    &graphene::Point::new(x + w, y + h),
                    &[gsk::ColorStop::new(0.0, rgba(0x0E2238)), gsk::ColorStop::new(1.0, rgba(0x2C6C9E))],
                );
                // The dunes of the sample wallpaper, on a 100 x 100 grid.
                for (d, c) in [
                    ("M0 62C30 72 70 66 100 50V100H0Z", 0x2C6C9E),
                    ("M0 72C30 84 70 78 100 64V100H0Z", 0x154A78),
                    ("M0 88C30 96 70 92 100 84V100H0Z", 0x081626),
                ] {
                    if let Ok(path) = gsk::Path::parse(d) {
                        snap.save();
                        snap.translate(&graphene::Point::new(x, y));
                        snap.scale(w / 100.0, h / 100.0);
                        snap.append_fill(&path, gsk::FillRule::Winding, &rgba(c));
                        snap.restore();
                    }
                }
                snap.pop();
            };
            match kind {
                PhoneArt::WhenOpened => {
                    window(22.0, 18.0, 186.0, 104.0, &[120.0, 90.0, 104.0]);
                    block(184.0, 26.0, 16.0, 16.0, 8.0, p.blue);
                }
                PhoneArt::Beside => {
                    window(22.0, 18.0, 186.0, 104.0, &[70.0, 54.0, 64.0]);
                    phone(160.0, 28.0, 84.0);
                }
                PhoneArt::OwnWindow => {
                    window(16.0, 22.0, 130.0, 96.0, &[64.0, 50.0]);
                    phone(164.0, 16.0, 108.0);
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Art(ObjectSubclass<art_imp::Art>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

pub fn phone_art(kind: PhoneArt) -> gtk::Widget {
    let a: Art = glib::Object::new();
    a.imp().kind.set(Some(kind));
    a.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_shares_its_width() {
        let l = layout(&[(0.34, Fill::Blue), (0.2, Fill::Orange), (0.14, Fill::Red)], 309.0);
        assert_eq!(l.len(), 4);
        assert_eq!(l[3].2, None);
        assert!((l.iter().map(|p| p.1).sum::<f32>() - 300.0).abs() < 0.1);
        // Full: no empty rest; too much: still inside.
        assert_eq!(layout(&[(0.5, Fill::Blue), (0.5, Fill::Red)], 100.0).len(), 2);
        let over = layout(&[(0.9, Fill::Blue), (0.9, Fill::Red)], 100.0);
        assert!(over.iter().map(|p| p.1).sum::<f32>() <= 97.1);
    }

    #[test]
    fn a_name_keeps_its_plate() {
        assert_eq!(plate("Messages"), plate("Messages"));
        assert_ne!(plate("Messages"), Plate::Gray);
    }
}
