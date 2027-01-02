//! One recycled file: a table row, a tile, or a line of a column.

use crate::design::mac::{ic, icon, Icon, Tint};
use crate::design::widgets::text;
use crate::features::policy;
use crate::ui::phonefs::preview::kind_text;
use crate::ui::phonefs::thumbs::{ThumbKey, ThumbSlot, Thumbs, THUMB_ROW_PX, THUMB_TILE_PX};
use crate::ui::phonefs::{format_date, place_trail, tick};
use conduit_ffi::FileItem;
use gtk::{gdk, prelude::*};
use std::cell::{Cell as StdCell, RefCell};
use std::rc::Rc;

/// Widths of the table's columns, shared by its head and its rows.
pub const COL_DATE: i32 = 132;
pub const COL_SIZE: i32 = 80;
pub const COL_KIND: i32 = 128;
/// A folder in a column view.
pub const COLUMN_W: i32 = 224;

/// Icon and colour of a file.
pub fn look_of(i: &FileItem) -> (&'static str, Tint) {
    let m = i.mime.as_str();
    if i.is_dir {
        (ic::FOLDER, Tint::Files)
    } else if m.starts_with("image/") {
        (ic::PHOTO, Tint::Muted)
    } else if m.starts_with("video/") {
        (ic::FILM, Tint::Muted)
    } else if m.starts_with("audio/") {
        (ic::MUSIC, Tint::Muted)
    } else if m == "application/vnd.android.package-archive" {
        (ic::APPS, Tint::Muted)
    } else if m.contains("zip") || m.contains("tar") || m.contains("7z") || m.contains("rar") {
        (ic::ZIP, Tint::Muted)
    } else {
        (ic::DOC, Tint::Muted)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Name, kind or place, date, size.
    Row,
    /// A picture over the name.
    Tile,
    /// Small icon, name, and an arrow behind folders.
    Line,
}

pub struct FileCell {
    pub root: gtk::Box,
    /// The circle that selects; a line of a column has none.
    pub tick: Option<gtk::CheckButton>,
    shape: Shape,
    pic: gtk::Overlay,
    thumb: gtk::Picture,
    glyph: Icon,
    /// A folder's solid icon (tiles only).
    solid: Icon,
    play: gtk::Widget,
    name: gtk::Label,
    pub kind: gtk::Label,
    pub place: gtk::Label,
    pub date: gtk::Label,
    size: gtk::Label,
    arrow: Icon,
    pub item: RefCell<Option<FileItem>>,
    key: RefCell<Option<ThumbKey>>,
    folder: StdCell<bool>,
}

fn dim(xalign: f32) -> gtk::Label {
    let l = text("", &["mac-small", "mac-tnum"]);
    l.set_xalign(xalign);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

impl FileCell {
    pub fn new(shape: Shape) -> Rc<FileCell> {
        let tile = shape == Shape::Tile;
        let root = gtk::Box::new(
            if tile { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal },
            if tile { 6 } else { 10 },
        );
        root.add_css_class(match shape {
            Shape::Row => "mf-row",
            Shape::Tile => "mf-tile",
            Shape::Line => "mf-line",
        });
        let (w, h, px) = match shape {
            Shape::Row => (28, 28, 20),
            Shape::Tile => (104, 84, 52),
            Shape::Line => (20, 20, 17),
        };
        let pic = gtk::Overlay::new();
        pic.add_css_class("mf-pic");
        pic.set_overflow(gtk::Overflow::Hidden);
        pic.set_halign(gtk::Align::Center);
        pic.set_valign(gtk::Align::Center);
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        base.set_size_request(w, h);
        pic.set_child(Some(&base));
        let glyph = icon(ic::DOC, px).weight(if tile { 1.1 } else { 1.6 });
        let solid = icon(ic::FOLDER, 62).weight(1.2).filled();
        solid.set_tint(Tint::Files);
        solid.set_visible(false);
        let thumb = gtk::Picture::new();
        thumb.set_content_fit(gtk::ContentFit::Cover);
        thumb.set_can_shrink(true);
        let play = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        play.add_css_class("mf-play");
        play.set_halign(gtk::Align::Center);
        play.set_valign(gtk::Align::Center);
        let sign = icon(ic::PLAY, 11).weight(2.0).filled();
        sign.set_hexpand(true);
        play.append(&sign);
        for o in [glyph.upcast_ref::<gtk::Widget>(), solid.upcast_ref(), thumb.upcast_ref(), play.upcast_ref()] {
            pic.add_overlay(o);
        }
        let tick = match shape {
            Shape::Row => {
                let t = tick::new();
                root.append(&t);
                Some(t)
            }
            Shape::Tile => {
                let t = tick::on_picture();
                pic.add_overlay(&t);
                Some(t)
            }
            Shape::Line => None,
        };
        root.append(&pic);

        let name = text("", &["mac-text", "mf-name"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let (kind, date, size) = (dim(0.0), dim(0.0), dim(1.0));
        let place = dim(0.0);
        place.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        let arrow = icon(ic::CHEVRON, 12).weight(2.2);
        arrow.set_tint(Tint::Muted);
        match shape {
            Shape::Tile => {
                name.set_xalign(0.5);
                name.set_justify(gtk::Justification::Center);
                name.set_wrap(true);
                name.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                name.set_lines(2);
                name.set_width_chars(1);
                name.set_max_width_chars(1);
                name.set_hexpand(true);
                size.set_xalign(0.5);
                let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
                words.append(&name);
                words.append(&size);
                root.append(&words);
            }
            Shape::Row => {
                name.set_hexpand(true);
                root.append(&name);
                for (l, w) in [(&place, COL_KIND), (&kind, COL_KIND), (&date, COL_DATE), (&size, COL_SIZE)] {
                    l.set_size_request(w, -1);
                    l.set_width_chars(1);
                    l.set_max_width_chars(1);
                    root.append(l);
                }
            }
            Shape::Line => {
                name.set_hexpand(true);
                root.append(&name);
                root.append(&arrow);
            }
        }
        Rc::new(FileCell {
            root,
            tick,
            shape,
            pic,
            thumb,
            glyph,
            solid,
            play: play.upcast(),
            name,
            kind,
            place,
            date,
            size,
            arrow,
            item: RefCell::new(None),
            key: RefCell::new(None),
            folder: StdCell::new(false),
        })
    }

    pub fn bind(self: &Rc<Self>, item: &FileItem, now: i64, thumbs: &Rc<Thumbs>) {
        let tile = self.shape == Shape::Tile;
        self.name.set_text(&item.name);
        if let Some(t) = &self.tick {
            tick::name(t, &item.name);
        }
        if self.shape != Shape::Line {
            self.size.set_text(&match (item.is_dir, tile) {
                (true, true) => String::new(),
                (true, false) => "–".to_owned(),
                _ => policy::format_bytes(item.size),
            });
            self.size.set_visible(!tile || !item.is_dir);
            self.kind.set_text(&kind_text(item));
            self.date.set_text(&format_date(item.mtime_ms, now));
            self.place.set_text(&place_trail(&policy::parent_path(&item.path)));
        }
        let (path, tint) = look_of(item);
        self.glyph.set_path(path);
        self.glyph.set_tint(tint);
        self.folder.set(item.is_dir);
        self.arrow.set_visible(item.is_dir);
        self.play.set_visible(tile && item.mime.starts_with("video/"));
        if item.is_dir || !(item.mime.starts_with("image/") || item.mime.starts_with("video/")) {
            self.pic.remove_css_class("filled");
        } else {
            self.pic.add_css_class("filled");
        }
        self.set_thumb(None);
        self.item.replace(Some(item.clone()));
        let key = ThumbKey::of(item, if tile { THUMB_TILE_PX } else { THUMB_ROW_PX });
        self.key.replace(key.clone());
        if let Some(k) = key {
            thumbs.want(k, self);
        }
    }

    pub fn unbind(self: &Rc<Self>, thumbs: &Rc<Thumbs>) {
        if let Some(k) = self.key.take() {
            thumbs.drop_wish(&k, self);
        }
        self.item.replace(None);
        self.thumb.set_paintable(gdk::Paintable::NONE);
    }

    /// The picture for a drag, small ones only: a drag icon has the picture's own size.
    pub fn drag_icon(&self) -> Option<gdk::Paintable> {
        self.thumb.paintable().filter(|p| p.intrinsic_width() <= 96)
    }
}

impl ThumbSlot for FileCell {
    fn key(&self) -> Option<ThumbKey> {
        self.key.borrow().clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        let solid = self.shape == Shape::Tile && self.folder.get();
        self.thumb.set_paintable(t);
        self.thumb.set_visible(t.is_some());
        self.solid.set_visible(t.is_none() && solid);
        self.glyph.set_visible(t.is_none() && !solid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_has_its_icon() {
        let f = |mime: &str, dir: bool| FileItem {
            path: "/x".into(), name: "x".into(), is_dir: dir, size: 1, mtime_ms: 0, mime: mime.into(),
        };
        assert_eq!(look_of(&f("", true)), (ic::FOLDER, Tint::Files));
        assert_eq!(look_of(&f("image/png", false)).0, ic::PHOTO);
        assert_eq!(look_of(&f("video/mp4", false)).0, ic::FILM);
        assert_eq!(look_of(&f("application/zip", false)).0, ic::ZIP);
        assert_eq!(look_of(&f("application/pdf", false)).0, ic::DOC);
    }
}
