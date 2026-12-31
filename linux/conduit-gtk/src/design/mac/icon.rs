//! Line icons on a 24 x 24 grid, drawn from paths, so they are sharp at every size and take the
//! colour CSS gives the widget (`color`), the inactive window's too.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// The icons. Each is an SVG path; use them with [`icon`].
pub mod ic {
    pub const HOME: &str = "M3 11l9-7 9 7v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z";
    pub const FOLDER: &str = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z";
    pub const APPS: &str = "M5 5h4v4H5zM15 5h4v4h-4zM5 15h4v4H5zM15 15h4v4h-4z";
    pub const BELL: &str = "M6 9a6 6 0 1 1 12 0c0 6 2 7 2 7H4s2-1 2-7M10 20a2 2 0 0 0 4 0";
    pub const PHONE: &str = "M8 2h8a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2M11 18h2";
    pub const SETTINGS: &str = "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6M12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M5 19l2-2M17 7l2-2";
    pub const CAMERA: &str = "M4 7h3l2-3h6l2 3h3a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1M12 10a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7";
    pub const DESKTOP: &str = "M3 4h18v12H3zM8 21h8M12 16v5";
    pub const SEARCH: &str = "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14M20 20l-4-4";
    pub const BACK: &str = "M15 5l-7 7 7 7";
    pub const CIRCLE: &str = "M12 5a7 7 0 1 0 0 14 7 7 0 0 0 0-14";
    pub const SQUARE: &str = "M6 6h12v12H6z";
    pub const SOUND: &str = "M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6";
    pub const ROTATE: &str = "M4 12a8 8 0 0 1 14-5l2 2M20 4v5h-5M20 12a8 8 0 0 1-14 5l-2-2M4 20v-5h5";
    pub const RECORD: &str = "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6";
    pub const POP_OUT: &str = "M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5";
    pub const FULL_SCREEN: &str = "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5";
    pub const CLOSE: &str = "M6 6l12 12M18 6L6 18";
    pub const MINUS: &str = "M6 12h12";
    pub const PLAY: &str = "M7 4l13 8-13 8z";
    pub const PAUSE: &str = "M8 5v14M16 5v14";
    pub const NEXT: &str = "M5 5l10 7-10 7zM19 5v14";
    pub const PREV: &str = "M19 5L9 12l10 7zM5 5v14";
    pub const CLIPBOARD: &str = "M9 4h6v3H9zM7 5H5v16h14V5h-2";
    pub const SEND: &str = "M4 12l16-8-6 16-3-6z";
    pub const UP: &str = "M12 19V5M6 11l6-6 6 6";
    pub const RING: &str = "M5 4h4l2 5-3 2a11 11 0 0 0 5 5l2-3 5 2v4a2 2 0 0 1-2 2A16 16 0 0 1 3 6a2 2 0 0 1 2-2";
    pub const WIFI: &str = "M2 9a15 15 0 0 1 20 0M5 13a10 10 0 0 1 14 0M9 17a4 4 0 0 1 6 0";
    pub const LOCK: &str = "M6 11h12v9H6zM8 11V8a4 4 0 0 1 8 0v3";
    pub const GAMEPAD: &str = "M7 8h10a5 5 0 0 1 5 5v2a3 3 0 0 1-5 2l-1-1H8l-1 1a3 3 0 0 1-5-2v-2a5 5 0 0 1 5-5M7 11v4M5 13h4M16 12v.1M18 14v.1";
    pub const MOUSE: &str = "M12 3a5 5 0 0 0-5 5v8a5 5 0 0 0 10 0V8a5 5 0 0 0-5-5M12 7v4";
    pub const KEYBOARD: &str = "M3 7h18v10H3zM7 11v.1M11 11v.1M15 11v.1M8 14h8";
    pub const CHAT: &str = "M4 5h16v11H9l-5 4z";
    pub const MAIL: &str = "M3 6h18v12H3zM3 7l9 7 9-7";
    pub const MUSIC: &str = "M9 18V6l11-2v12M9 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0M20 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0";
    pub const MAP: &str = "M12 21s7-6 7-12a7 7 0 1 0-14 0c0 6 7 12 7 12M12 7a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5";
    pub const BROWSER: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18";
    pub const NOTE: &str = "M5 4h14v16H5zM8 9h8M8 13h5";
    pub const CALENDAR: &str = "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4";
    pub const PHOTO: &str = "M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4";
    pub const SUN: &str = "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1 1M18 18l1 1M5 19l1-1M18 6l1-1";
    pub const POWER: &str = "M12 3v9M6 6a8 8 0 1 0 12 0";
    pub const DOWN: &str = "M6 9l6 6 6-6";
    pub const FILM: &str = "M4 5h16v14H4zM8 5v14M16 5v14M4 12h4M16 12h4";
    pub const PLUS: &str = "M12 5v14M5 12h14";
    pub const SIDEBAR: &str = "M4 5h16v14H4zM9 5v14";
    pub const PANE: &str = "M4 5h16v14H4zM15 5v14";
    pub const CHECK: &str = "M5 12l5 5 9-10";
    pub const CHEVRON: &str = "M9 6l6 6-6 6";
    pub const BOLT: &str = "M13 3L5 14h6l-1 7 8-11h-6z";
    pub const STORAGE: &str = "M4 14h16v5H4zM6 5h12l2 9H4zM16 16.5h.1";
    pub const DOC: &str = "M6 3h8l4 4v14H6zM14 3v4h4";
    pub const MORE: &str = "M5 12h.1M12 12h.1M19 12h.1";
    pub const SCREENSHOT: &str = "M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6";
    pub const REPLY: &str = "M9 7L4 12l5 5M4 12h10a6 6 0 0 1 6 6";
    pub const TRASH: &str = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6";
    pub const DOWNLOAD: &str = "M12 4v11M7 10l5 5 5-5M5 20h14";
    pub const COPY: &str = "M9 9h11v11H9zM5 15H4V4h11v1";
    pub const EDIT: &str = "M4 20l1-4L16 5l3 3L8 19zM14 7l3 3";
    pub const LINK: &str = "M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1";
    pub const INFO: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M12 11v5M12 8v.1";
    pub const WARN: &str = "M12 4L2.5 20h19zM12 10v4M12 17v.1";
    pub const USB: &str = "M12 21V4M9 7l3-3 3 3M12 17l-5-3v-3M12 15l5-3V9M12 21v.1";
    pub const LIST: &str = "M9 6h11M9 12h11M9 18h11M4 6h.1M4 12h.1M4 18h.1";
    pub const GRID: &str = "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z";
    pub const PIN: &str = "M12 21v-6M7 15h10l-2-4V5h1V3H8v2h1v6z";
    pub const EYE: &str = "M2 12c3-5 6-7 10-7s7 2 10 7c-3 5-6 7-10 7s-7-2-10-7M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6";
    pub const EYE_OFF: &str = "M4 4l16 16M9 6a9 9 0 0 1 3-1c4 0 7 2 10 7a18 18 0 0 1-3 4M15 18a9 9 0 0 1-3 1c-4 0-7-2-10-7a18 18 0 0 1 4-5";
    pub const STOP: &str = "M7 7h10v10H7z";
    pub const FORWARD: &str = "M9 5l7 7-7 7";
    pub const FLIP_CAMERA: &str = "M4 7h3l2-3h6l2 3h3a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1M8 13a4 4 0 0 1 7-2M16 14a4 4 0 0 1-7 2M15 8v3h-3M9 19v-3h3";
    pub const TORCH: &str = "M8 3h8v4l-2 3v11h-4V10L8 7zM8 7h8M12 13v2";
    pub const MIC: &str = "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3M6 11a6 6 0 0 0 12 0M12 17v4";
    pub const MUTE: &str = "M4 9v6h4l5 4V5L8 9zM17 9l4 6M21 9l-4 6";
    pub const SPEED: &str = "M4 18a9 9 0 1 1 16 0M12 15l4-5M12 15v.1";
    pub const SHIELD: &str = "M12 3l8 3v6c0 5-4 8-8 9-4-1-8-4-8-9V6zM9 12l2 2 4-4";
    pub const MOON: &str = "M20 14A8 8 0 0 1 10 4a8 8 0 1 0 10 10";
    pub const COMPUTER: &str = "M5 5h14v10H5zM2 19h20";
    pub const ZIP: &str = "M6 3h8l4 4v14H6zM14 3v4h4M10 8v.1M10 11v.1M10 14v3";
    pub const CLOCK: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M12 7v5l3 3";
    pub const SORT: &str = "M7 4v16M4 17l3 3 3-3M13 6h7M13 12h5M13 18h3";
    pub const FILTER: &str = "M4 6h16M7 12h10M10 18h4";
    pub const SWAP: &str = "M7 7h13M16 3l4 4-4 4M17 17H4M8 13l-4 4 4 4";
    pub const LOGOUT: &str = "M10 4H5v16h5M14 8l4 4-4 4M18 12H9";
    pub const PERSON: &str = "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8M4 20.5a8 8 0 0 1 16 0";
    pub const STAR: &str = "M12 3.5l2.7 5.5 6 .9-4.4 4.2 1.1 6L12 17.3 6.6 20.1l1.1-6L3.3 9.9l6-.9z";
    pub const CALL: &str = "M5 3h4l2 5-3 2a12 12 0 0 0 6 6l2-3 5 2v4a2 2 0 0 1-2 2A16 16 0 0 1 3 5a2 2 0 0 1 2-2";
    pub const BATTERY: &str = "M3 8h16v8H3zM21 11v2";
    pub const WINDOW: &str = "M4 5h16v14H4zM4 9h16";
    pub const TEXT: &str = "M5 6V4h14v2M12 4v16M9 20h6";

    /// Name and path of every icon.
    pub const ALL: [(&str, &str); 88] = [
        ("HOME", HOME), ("FOLDER", FOLDER), ("APPS", APPS), ("BELL", BELL), ("PHONE", PHONE),
        ("SETTINGS", SETTINGS), ("CAMERA", CAMERA), ("DESKTOP", DESKTOP), ("SEARCH", SEARCH), ("BACK", BACK),
        ("CIRCLE", CIRCLE), ("SQUARE", SQUARE), ("SOUND", SOUND), ("ROTATE", ROTATE), ("RECORD", RECORD),
        ("POP_OUT", POP_OUT), ("FULL_SCREEN", FULL_SCREEN), ("CLOSE", CLOSE), ("MINUS", MINUS),
        ("PLAY", PLAY), ("PAUSE", PAUSE), ("NEXT", NEXT), ("PREV", PREV), ("CLIPBOARD", CLIPBOARD),
        ("SEND", SEND), ("UP", UP), ("RING", RING), ("WIFI", WIFI), ("LOCK", LOCK), ("GAMEPAD", GAMEPAD),
        ("MOUSE", MOUSE), ("KEYBOARD", KEYBOARD), ("CHAT", CHAT), ("MAIL", MAIL), ("MUSIC", MUSIC),
        ("MAP", MAP), ("BROWSER", BROWSER), ("NOTE", NOTE), ("CALENDAR", CALENDAR), ("PHOTO", PHOTO),
        ("SUN", SUN), ("POWER", POWER), ("DOWN", DOWN), ("FILM", FILM), ("PLUS", PLUS), ("SIDEBAR", SIDEBAR),
        ("PANE", PANE), ("CHECK", CHECK), ("CHEVRON", CHEVRON), ("BOLT", BOLT), ("STORAGE", STORAGE),
        ("DOC", DOC), ("MORE", MORE), ("SCREENSHOT", SCREENSHOT), ("REPLY", REPLY), ("TRASH", TRASH),
        ("DOWNLOAD", DOWNLOAD), ("COPY", COPY), ("EDIT", EDIT), ("LINK", LINK), ("INFO", INFO),
        ("WARN", WARN), ("USB", USB), ("LIST", LIST), ("GRID", GRID), ("PIN", PIN), ("EYE", EYE),
        ("EYE_OFF", EYE_OFF), ("STOP", STOP), ("FORWARD", FORWARD), ("FLIP_CAMERA", FLIP_CAMERA),
        ("TORCH", TORCH), ("MIC", MIC), ("MUTE", MUTE), ("SPEED", SPEED), ("SHIELD", SHIELD), ("MOON", MOON),
        ("COMPUTER", COMPUTER), ("ZIP", ZIP), ("CLOCK", CLOCK), ("SORT", SORT), ("FILTER", FILTER),
        ("SWAP", SWAP), ("LOGOUT", LOGOUT), ("CALL", CALL), ("BATTERY", BATTERY), ("WINDOW", WINDOW),
        ("TEXT", TEXT),
    ];
}

/// The colours an icon can have (class `mac-t-*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tint {
    /// Whatever colour the text around it has.
    #[default]
    Inherit,
    Muted,
    /// The primary colour, as the seven after it.
    Link,
    Home,
    Phone,
    Camera,
    Desktop,
    Files,
    Photos,
    Apps,
    Red,
    Green,
    Orange,
    White,
}

impl Tint {
    pub const ALL: [Tint; 14] = [
        Tint::Inherit, Tint::Muted, Tint::Link, Tint::Home, Tint::Phone, Tint::Camera, Tint::Desktop, Tint::Files,
        Tint::Photos, Tint::Apps, Tint::Red, Tint::Green, Tint::Orange, Tint::White,
    ];

    pub fn class(self) -> &'static str {
        match self {
            Tint::Inherit => "mac-t-ink",
            Tint::Muted => "mac-t-mut",
            Tint::Link => "mac-t-link",
            Tint::Home => "mac-t-home",
            Tint::Phone => "mac-t-phone",
            Tint::Camera => "mac-t-camera",
            Tint::Desktop => "mac-t-desktop",
            Tint::Files => "mac-t-files",
            Tint::Photos => "mac-t-photos",
            Tint::Apps => "mac-t-apps",
            Tint::Red => "mac-t-red",
            Tint::Green => "mac-t-green",
            Tint::Orange => "mac-t-orange",
            Tint::White => "mac-t-white",
        }
    }
}

fn path(d: &'static str) -> Option<gsk::Path> {
    thread_local!(static PATHS: RefCell<HashMap<&'static str, Option<gsk::Path>>> = RefCell::default());
    PATHS.with(|p| p.borrow_mut().entry(d).or_insert_with(|| gsk::Path::parse(d).ok()).clone())
}

mod imp {
    use super::*;

    pub struct Icon {
        pub path: Cell<&'static str>,
        pub px: Cell<i32>,
        pub weight: Cell<f32>,
        pub filled: Cell<bool>,
    }

    impl Default for Icon {
        fn default() -> Icon {
            Icon { path: Cell::new(""), px: Cell::new(18), weight: Cell::new(1.8), filled: Cell::new(false) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Icon {
        const NAME: &'static str = "ConduitMacIcon";
        type Type = super::Icon;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("mac-icon");
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Icon {}

    impl WidgetImpl for Icon {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (self.px.get(), self.px.get(), -1, -1)
        }

        fn snapshot(&self, snap: &gtk::Snapshot) {
            let o = self.obj();
            let Some(p) = path(self.path.get()) else { return };
            let px = self.px.get() as f32;
            let (x, y) = ((o.width() as f32 - px) / 2.0, (o.height() as f32 - px) / 2.0);
            snap.save();
            snap.translate(&graphene::Point::new(x, y));
            snap.scale(px / 24.0, px / 24.0);
            let color = o.color();
            if self.filled.get() {
                snap.append_fill(&p, gsk::FillRule::Winding, &color);
            }
            // Three dots of a thin line would hardly be seen.
            let dots = self.path.get() == ic::MORE;
            let stroke = gsk::Stroke::new(if dots { 2.8 } else { self.weight.get() });
            stroke.set_line_cap(gsk::LineCap::Round);
            stroke.set_line_join(gsk::LineJoin::Round);
            snap.append_stroke(&p, &stroke, &color);
            snap.restore();
        }
    }
}

glib::wrapper! {
    pub struct Icon(ObjectSubclass<imp::Icon>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// An icon of `px` pixels in the colour of the text around it. Decorative: name the control.
pub fn icon(path: &'static str, px: i32) -> Icon {
    let i: Icon = glib::Object::new();
    i.imp().path.set(path);
    i.imp().px.set(px);
    i.set_halign(gtk::Align::Center);
    i.set_valign(gtk::Align::Center);
    i
}

/// The same in one of the design's colours.
pub fn tinted(path: &'static str, px: i32, tint: Tint) -> Icon {
    let i = icon(path, px);
    i.set_tint(tint);
    i
}

impl Icon {
    pub fn set_path(&self, path: &'static str) {
        if self.imp().path.replace(path) != path {
            self.queue_draw();
        }
    }

    pub fn set_tint(&self, tint: Tint) {
        for t in Tint::ALL {
            self.remove_css_class(t.class());
        }
        self.add_css_class(tint.class());
    }

    /// Line width on the 24 grid (1.8 unless set).
    pub fn weight(self, w: f64) -> Icon {
        self.imp().weight.set(w as f32);
        self
    }

    pub fn set_weight(&self, w: f64) {
        self.imp().weight.set(w as f32);
        self.queue_draw();
    }

    /// Fills the shape too (play).
    pub fn filled(self) -> Icon {
        self.imp().filled.set(true);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_path_inside_its_box() {
        for (name, d) in ic::ALL {
            let p = gsk::Path::parse(d).unwrap_or_else(|_| panic!("{name}"));
            let b = p.bounds().unwrap_or_else(|| panic!("{name}"));
            assert!(b.x() >= 0.0 && b.y() >= 0.0 && b.x() + b.width() <= 24.0 && b.y() + b.height() <= 24.0, "{name}: {b:?}");
        }
    }

    #[test]
    fn tints_have_their_own_class() {
        let mut c: Vec<_> = Tint::ALL.iter().map(|t| t.class()).collect();
        c.sort_unstable();
        c.dedup();
        assert_eq!(c.len(), Tint::ALL.len());
    }
}
