//! The list's recycled rows: the head of a day, or squares side by side; and an album's cover.

use crate::design::mac::{ic, icon, link, small, tinted, Icon, Tint};
use crate::design::widgets::{set_accessible_label, text};
use crate::ui::phonefs::group_digits;
use crate::ui::phonefs::library::{is_video, Album};
use crate::ui::phonefs::thumbs::{ThumbKey, ThumbSlot, Thumbs, THUMB_TILE_PX};
use conduit_ffi::FileItem;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One row of the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// `first` names the day's first picture.
    Day { title: String, first: String, len: usize },
    Tiles(Vec<Rc<FileItem>>),
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Squares {
        pub cols: Cell<i32>,
        pub gap: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Squares {
        const NAME: &'static str = "ConduitMacSquares";
        type Type = super::Squares;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Squares {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl Squares {
        fn edge(&self, w: i32) -> i32 {
            let n = self.cols.get().max(1);
            ((w - self.gap.get() * (n - 1)) / n).max(1)
        }
    }

    impl WidgetImpl for Squares {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if o == gtk::Orientation::Horizontal {
                // Whatever the list has: the number of columns follows the width.
                return (1, 1, -1, -1);
            }
            let h = if for_size > 0 { self.edge(for_size) + self.gap.get() } else { 1 };
            (h, h, -1, -1)
        }

        fn size_allocate(&self, w: i32, _: i32, _: i32) {
            let (edge, gap) = (self.edge(w), self.gap.get());
            let rtl = self.obj().direction() == gtk::TextDirection::Rtl;
            let mut n = 0;
            let mut next = self.obj().first_child();
            while let Some(c) = next {
                next = c.next_sibling();
                if !c.should_layout() {
                    continue;
                }
                // Asked before it is given a size, as GTK wants it.
                let _ = c.measure(gtk::Orientation::Horizontal, -1);
                let x = n * (edge + gap);
                let x = if rtl { w - x - edge } else { x };
                c.size_allocate(&gdk::Rectangle::new(x, 0, edge, edge), -1);
                n += 1;
            }
        }
    }
}

glib::wrapper! {
    /// Equal squares side by side, as large as `cols` of them can be.
    pub struct Squares(ObjectSubclass<imp::Squares>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Squares {
    fn new(gap: i32) -> Squares {
        let s: Squares = glib::Object::new();
        s.imp().gap.set(gap);
        s.imp().cols.set(1);
        s.set_hexpand(true);
        s
    }

    fn set_cols(&self, n: usize) {
        let n = n as i32;
        if self.imp().cols.replace(n) != n {
            self.queue_resize();
        }
    }
}

/// One picture.
pub struct Tile {
    pub root: gtk::Overlay,
    picture: gtk::Picture,
    blank: Icon,
    film: gtk::Box,
    tick: gtk::Box,
    pub item: RefCell<Option<Rc<FileItem>>>,
    key: RefCell<Option<ThumbKey>>,
}

impl ThumbSlot for Tile {
    fn key(&self) -> Option<ThumbKey> {
        self.key.borrow().clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        self.picture.set_paintable(t);
        self.blank.set_visible(t.is_none());
    }
}

impl Tile {
    fn new() -> Rc<Tile> {
        let root = gtk::Overlay::new();
        root.add_css_class("mp-shot");
        root.set_overflow(gtk::Overflow::Hidden);
        // Its own size would push the squares apart.
        root.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
        let blank = tinted(ic::PHOTO, 20, Tint::Muted).weight(1.4);
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        let film = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        film.add_css_class("mp-film");
        film.set_halign(gtk::Align::Start);
        film.set_valign(gtk::Align::End);
        film.append(&icon(ic::PLAY, 11).weight(2.0).filled());
        let ring = gtk::Box::new(gtk::Orientation::Vertical, 0);
        ring.add_css_class("mp-ring");
        ring.set_can_target(false);
        let tick = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tick.add_css_class("mp-tick");
        tick.set_halign(gtk::Align::End);
        tick.set_valign(gtk::Align::End);
        let i = icon(ic::CHECK, 12).weight(3.0);
        i.set_hexpand(true);
        tick.append(&i);
        tick.set_visible(false);
        for o in [blank.upcast_ref::<gtk::Widget>(), picture.upcast_ref(), film.upcast_ref(), ring.upcast_ref(), tick.upcast_ref()] {
            root.add_overlay(o);
        }
        Rc::new(Tile { root, picture, blank, film, tick, item: RefCell::new(None), key: RefCell::new(None) })
    }

    fn bind(self: &Rc<Self>, item: &Rc<FileItem>, thumbs: &Rc<Thumbs>) {
        self.film.set_visible(is_video(item));
        self.blank.set_path(if is_video(item) { ic::FILM } else { ic::PHOTO });
        set_accessible_label(&self.root, &item.name, false);
        self.root.set_tooltip_text(Some(&item.name));
        self.set_thumb(None);
        self.item.replace(Some(Rc::clone(item)));
        let key = ThumbKey::of(item, THUMB_TILE_PX);
        self.key.replace(key.clone());
        if let Some(k) = key {
            thumbs.want(k, self);
        }
    }

    fn unbind(self: &Rc<Self>, thumbs: &Rc<Thumbs>) {
        if let Some(k) = self.key.take() {
            thumbs.drop_wish(&k, self);
        }
        self.item.replace(None);
        self.picture.set_paintable(gdk::Paintable::NONE);
    }
}

/// A row that can be either kind.
pub struct RowCell {
    pub root: gtk::Box,
    day: gtk::Box,
    title: gtk::Label,
    count: gtk::Label,
    /// Picks the whole day.
    pub pick_all: gtk::Button,
    /// Of the day this head is for.
    pub first: RefCell<String>,
    squares: Squares,
    tiles: RefCell<Vec<Rc<Tile>>>,
}

impl RowCell {
    pub fn new(gap: i32) -> Rc<RowCell> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let day = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        day.add_css_class("mp-day");
        let title = text("", &["mac-h2"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        let count = small("");
        count.add_css_class("mac-tnum");
        count.set_hexpand(true);
        let pick_all = link("Select");
        for w in [title.upcast_ref::<gtk::Widget>(), count.upcast_ref(), pick_all.upcast_ref()] {
            w.set_valign(gtk::Align::Baseline);
            day.append(w);
        }
        let squares = Squares::new(gap);
        root.append(&day);
        root.append(&squares);
        Rc::new(RowCell { root, day, title, count, pick_all, first: RefCell::default(), squares, tiles: RefCell::default() })
    }

    /// `wire` is called once for every picture widget that is made.
    pub fn bind(&self, row: &Row, top: bool, cols: usize, thumbs: &Rc<Thumbs>, wire: impl Fn(&Rc<Tile>)) {
        let is_day = matches!(row, Row::Day { .. });
        self.day.set_visible(is_day);
        self.squares.set_visible(!is_day);
        if top {
            self.root.add_css_class("mp-first");
        } else {
            self.root.remove_css_class("mp-first");
        }
        match row {
            Row::Day { title, first, len } => {
                self.title.set_text(title);
                self.count.set_text(&group_digits(*len));
                self.first.replace(first.clone());
                set_accessible_label(&self.pick_all, &format!("Select all of {title}"), false);
            }
            Row::Tiles(items) => {
                self.squares.set_cols(cols);
                let mut tiles = self.tiles.borrow_mut();
                while tiles.len() < items.len() {
                    let t = Tile::new();
                    wire(&t);
                    t.root.set_parent(&self.squares);
                    tiles.push(t);
                }
                for (n, t) in tiles.iter().enumerate() {
                    t.root.set_visible(n < items.len());
                    if let Some(i) = items.get(n) {
                        t.bind(i, thumbs);
                    }
                }
            }
        }
    }

    pub fn unbind(&self, thumbs: &Rc<Thumbs>) {
        for t in self.tiles.borrow().iter() {
            t.unbind(thumbs);
        }
    }

    /// The first picture of this row, or of the day it heads.
    pub fn first_path(&self) -> Option<String> {
        if self.day.is_visible() {
            return Some(self.first.borrow().clone());
        }
        self.tiles.borrow().first()?.item.borrow().as_ref().map(|i| i.path.clone())
    }

    /// `f(path)` says whether a picture is picked and whether the keyboard is on it.
    pub fn mark(&self, f: impl Fn(&str) -> (bool, bool)) {
        for t in self.tiles.borrow().iter() {
            let (on, at) = t.item.borrow().as_ref().map(|i| f(&i.path)).unwrap_or_default();
            for (class, yes) in [("on", on), ("at", at)] {
                if yes {
                    t.root.add_css_class(class);
                } else {
                    t.root.remove_css_class(class);
                }
            }
            t.tick.set_visible(on);
            t.root.update_state(&[gtk::accessible::State::Selected(Some(on))]);
        }
    }
}

/// An album: its newest picture, its name, how many.
pub struct AlbumCell {
    pub root: gtk::Box,
    picture: gtk::Picture,
    blank: Icon,
    name: gtk::Label,
    count: gtk::Label,
    key: RefCell<Option<ThumbKey>>,
}

impl ThumbSlot for AlbumCell {
    fn key(&self) -> Option<ThumbKey> {
        self.key.borrow().clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        self.picture.set_paintable(t);
        self.blank.set_visible(t.is_none());
    }
}

impl AlbumCell {
    pub fn new() -> Rc<AlbumCell> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let cover = gtk::Overlay::new();
        cover.add_css_class("mp-cover");
        cover.set_overflow(gtk::Overflow::Hidden);
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let frame = gtk::AspectFrame::new(0.5, 0.5, 1.0, false);
        base.set_size_request(128, 128);
        cover.set_child(Some(&base));
        let blank = tinted(ic::PHOTO, 26, Tint::Muted).weight(1.4);
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        cover.add_overlay(&blank);
        cover.add_overlay(&picture);
        frame.set_child(Some(&cover));
        frame.set_margin_bottom(6);
        let name = text("", &["mac-strong"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let count = text("", &["mac-tiny", "mac-tnum"]);
        root.append(&frame);
        root.append(&name);
        root.append(&count);
        Rc::new(AlbumCell { root, picture, blank, name, count, key: RefCell::new(None) })
    }

    pub fn bind(self: &Rc<Self>, a: &Album, thumbs: &Rc<Thumbs>) {
        self.name.set_text(&a.name);
        self.count.set_text(&group_digits(a.count));
        self.set_thumb(None);
        let key = ThumbKey::of(&a.cover, THUMB_TILE_PX);
        self.key.replace(key.clone());
        if let Some(k) = key {
            thumbs.want(k, self);
        }
    }

    pub fn unbind(self: &Rc<Self>, thumbs: &Rc<Thumbs>) {
        if let Some(k) = self.key.take() {
            thumbs.drop_wish(&k, self);
        }
        self.picture.set_paintable(gdk::Paintable::NONE);
    }
}
