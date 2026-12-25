//! The phone beside the app: [`MirrorHost`] wraps everything in the main window and, while a phone is
//! shown, gives it a pane of its own next to the pages. The pane is exactly as wide as the phone's
//! picture at the window's full height (plus the control bar), so nothing around it is wasted, and the
//! pages keep the rest and stay usable. [`split`] decides, as a pure function of the space.
//!
//! `ui/window.rs` only wraps its content in the host and puts its breakpoints there, so the frame
//! follows the room the pages really have. `page.rs` fills the pane.

use super::layout::{pane_height, pane_width};
use super::mac::layout::{self as mac, Case, Style};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The pages need this much; with less, only the phone is shown while it is open.
const PAGE_W: f64 = 560.0;
const PAGE_H: f64 = 460.0;

/// Who gets what of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Split {
    /// The pages left, the phone right, this wide, at full height.
    Side(f64),
    /// The phone on top, this high, at full width.
    Top(f64),
    /// No room for both.
    Only,
}

/// What the pane shows, for its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Want {
    pub aspect: f64,
    /// The new look's pane.
    pub cased: Option<(Style, Case)>,
    pub left: bool,
}

impl Want {
    pub fn plain(aspect: f64) -> Want {
        Want { aspect, cased: None, left: false }
    }

    /// Width of an upright phone's pane beside pages in `room`.
    pub fn width(&self, room: f64, h: f64) -> f64 {
        match self.cased {
            Some((style, case)) => mac::pane_width(room, h, self.aspect, style, case),
            None => pane_width(h, self.aspect),
        }
    }
}

/// The least the pages of the new look need, and what they get beside a wide picture.
const CASED_PAGE_W: f64 = 334.0;
const CASED_BESIDE_WIDE: f64 = 400.0;
const CASED_BESIDE_WIDEST: f64 = 520.0;

/// [`split`] for the new look: pages work in a narrow column, so there is nearly always room for both.
pub fn split_cased(w: f64, h: f64, aspect: f64, style: Style, case: Case) -> Split {
    let want = mac::pane_width(w, h, aspect, style, case);
    let area = |pw: f64, ph: f64| {
        let p = mac::picture_in(pw, ph, aspect, style, case);
        p.0 * p.1
    };
    if aspect < 1.0 {
        // Up to a fifth smaller rather than without its page.
        let side = want.min(w - CASED_PAGE_W);
        return if side > 0.0 && area(side, h) >= 0.64 * area(want, h) { Split::Side(side) } else { Split::Only };
    }
    let side = want.min(w - (w * 0.38).clamp(CASED_BESIDE_WIDE, CASED_BESIDE_WIDEST)).max(0.0);
    let top = mac::pane_height(w, aspect, style, case).min(h - PAGE_H).max(0.0);
    let (on_side, on_top, alone) = (area(side, h), area(w, top), area(w, h));
    if on_side.max(on_top) <= 0.3 * alone {
        Split::Only
    } else if on_top > 1.3 * on_side {
        Split::Top(top)
    } else {
        Split::Side(side)
    }
}

/// Shares a `w` x `h` window with a picture of `aspect` (width / height).
pub fn split(w: f64, h: f64, aspect: f64) -> Split {
    let side = pane_width(h, aspect);
    if aspect < 1.0 {
        return if w - side >= PAGE_W { Split::Side(side) } else { Split::Only };
    }
    // Landscape: the arrangement that draws it largest; on top nothing beside it stays empty.
    let side = side.min(w - PAGE_W);
    let top = pane_height(w, aspect).min(h - PAGE_H);
    let area = |pw: f64, ph: f64| {
        let p = super::layout::picture_in(pw, ph, aspect);
        p.0 * p.1
    };
    let (on_side, on_top, alone) = (area(side, h), area(w, top), area(w, h));
    if on_side.max(on_top) < 0.3 * alone {
        Split::Only
    } else if on_top * 1.2 >= on_side {
        Split::Top(top)
    } else {
        Split::Side(side)
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MirrorHost {
        pub pages: RefCell<Option<adw::BreakpointBin>>,
        pub pane: RefCell<Option<gtk::Widget>>,
        pub want: RefCell<Option<Box<dyn Fn() -> Want>>>,
        /// The phone has the window to itself, and who wants to know.
        pub alone: Cell<bool>,
        pub on_alone: RefCell<Option<Rc<dyn Fn(bool)>>>,
        pub open: Cell<bool>,
        /// Full screen: only the phone, whatever the size.
        pub whole: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MirrorHost {
        const NAME: &'static str = "ConduitMirrorHost";
        type Type = super::MirrorHost;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for MirrorHost {
        fn dispose(&self) {
            for w in [self.pages.take().map(|p| p.upcast()), self.pane.take()].into_iter().flatten() {
                w.unparent();
            }
        }
    }

    impl WidgetImpl for MirrorHost {
        fn measure(&self, o: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            // The pane follows the window, it never asks for more of it.
            let pages = self.pages.borrow().as_ref().map_or((0, 0), |p| {
                let m = p.measure(o, -1);
                (m.0, m.1)
            });
            (pages.0, pages.1, -1, -1)
        }

        fn size_allocate(&self, w: i32, h: i32, _: i32) {
            let (pages, pane) = (self.pages.borrow().clone(), self.pane.borrow().clone());
            let Some(pages) = pages else { return };
            let pane = pane.filter(|_| self.open.get());
            let share = match &pane {
                None => None,
                Some(_) if self.whole.get() => Some(Split::Only),
                Some(_) => {
                    let (w, h) = (f64::from(w), f64::from(h));
                    let want = self.want.borrow().as_ref().map_or(Want::plain(0.45), |f| f());
                    Some(match want.cased {
                        Some((style, case)) => split_cased(w, h, want.aspect, style, case),
                        None => split(w, h, want.aspect),
                    })
                }
            };
            let left = self.want.borrow().as_ref().is_some_and(|f| f().left);
            let alone = share == Some(Split::Only);
            if self.alone.replace(alone) != alone {
                if let Some(f) = self.on_alone.borrow().clone() {
                    // Widgets can't come and go while sizes are given out.
                    glib::idle_add_local_once(move || f(alone));
                }
            }
            let px = |v: f64| v.round() as i32;
            let (for_pages, for_pane) = match share {
                None => (Some((0, 0, w, h)), None),
                Some(Split::Side(s)) if left => (Some((px(s), 0, w - px(s), h)), Some((0, 0, px(s), h))),
                Some(Split::Side(s)) => (Some((0, 0, w - px(s), h)), Some((w - px(s), 0, px(s), h))),
                Some(Split::Top(t)) => (Some((0, px(t), w, h - px(t))), Some((0, 0, w, px(t)))),
                Some(Split::Only) => (None, Some((0, 0, w, h))),
            };
            pages.set_child_visible(for_pages.is_some());
            if let Some((x, y, w, h)) = for_pages {
                pages.size_allocate(&gdk::Rectangle::new(x, y, w, h), -1);
            }
            if let (Some(p), Some((x, y, w, h))) = (pane, for_pane) {
                p.size_allocate(&gdk::Rectangle::new(x, y, w, h), -1);
            }
        }
    }
}

glib::wrapper! {
    /// See the module docs.
    pub struct MirrorHost(ObjectSubclass<imp::MirrorHost>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

thread_local!(static HOST: glib::WeakRef<MirrorHost> = glib::WeakRef::new());

/// The main window's host, once the window is built.
pub fn host() -> Option<MirrorHost> {
    HOST.with(|h| h.upgrade())
}

impl MirrorHost {
    /// Wraps the window's content. `least` is the smallest size it can take.
    pub fn wrap(content: &impl IsA<gtk::Widget>, least: (i32, i32)) -> MirrorHost {
        let h: MirrorHost = glib::Object::new();
        let pages = adw::BreakpointBin::new();
        pages.set_size_request(least.0, least.1);
        pages.set_child(Some(content));
        pages.set_parent(&h);
        h.imp().pages.replace(Some(pages));
        h.set_overflow(gtk::Overflow::Hidden);
        HOST.with(|w| w.set(Some(&h)));
        h
    }

    /// Like the window's own, but for the room the pages have.
    pub fn add_breakpoint(&self, b: adw::Breakpoint) {
        if let Some(p) = &*self.imp().pages.borrow() {
            p.add_breakpoint(b);
        }
    }

    /// What the pane shows (`None`: nothing, e.g. while it is in a window of its own) and
    /// how it wants to be shown.
    pub fn set_pane(&self, pane: Option<&gtk::Widget>, want: impl Fn() -> Want + 'static) {
        let imp = self.imp();
        if imp.pane.borrow().as_ref() == pane {
            return;
        }
        let old = imp.pane.take();
        if let Some(o) = old {
            o.unparent();
        }
        // A widget that still hangs elsewhere can't be taken: the next call may get it.
        let pane = pane.filter(|p| p.parent().is_none());
        if let Some(p) = pane {
            p.set_child_visible(imp.open.get());
            p.set_parent(self);
        }
        imp.want.replace(Some(Box::new(want)));
        imp.pane.replace(pane.cloned());
        self.queue_resize();
    }

    pub fn set_open(&self, on: bool) {
        if self.imp().open.replace(on) != on {
            let pane = self.imp().pane.borrow().clone();
            if let Some(p) = pane {
                p.set_child_visible(on);
            }
            self.queue_resize();
        }
    }

    /// Only the phone, whatever the size (full screen).
    pub fn set_whole(&self, on: bool) {
        if self.imp().whole.replace(on) != on {
            self.queue_allocate();
        }
    }

    /// `f` runs when the phone gets the window to itself or shares it again.
    pub fn connect_alone(&self, f: impl Fn(bool) + 'static) {
        self.imp().on_alone.replace(Some(Rc::new(f)));
    }

    pub fn is_alone(&self) -> bool {
        self.imp().alone.get()
    }

    pub fn is_whole(&self) -> bool {
        self.imp().whole.get()
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::picture_in;
    use super::*;

    #[test]
    fn an_upright_phone_takes_its_own_width_at_full_height() {
        for (w, h) in [(1516.0, 844.0), (1280.0, 820.0), (1920.0, 1080.0)] {
            let Split::Side(s) = split(w, h, 0.45) else { panic!("{w}x{h}") };
            let (pw, ph) = picture_in(s, h, 0.45);
            assert!(ph >= h - 17.0, "the picture has the window's height: {ph} of {h}");
            // Nothing beside it but the bar and the margins.
            assert!(s - pw <= 77.0, "{s} for {pw}");
            assert!(w - s >= PAGE_W);
        }
    }

    #[test]
    fn a_narrow_window_shows_only_the_phone() {
        assert_eq!(split(716.0, 822.0, 0.45), Split::Only);
        assert_eq!(split(400.0, 800.0, 0.45), Split::Only);
        // As soon as both fit, both are there.
        let need = pane_width(822.0, 0.45) + PAGE_W;
        assert!(matches!(split(need, 822.0, 0.45), Split::Side(_)));
        assert_eq!(split(need - 1.0, 822.0, 0.45), Split::Only);
    }

    #[test]
    fn landscape_goes_where_it_is_bigger() {
        // A tall window: on top. A flat, wide one: beside the pages.
        assert!(matches!(split(716.0, 822.0, 2.22), Split::Top(_)));
        assert!(matches!(split(1280.0, 820.0, 2.22), Split::Top(_)));
        assert!(matches!(split(1536.0, 864.0, 16.0 / 9.0), Split::Side(_)));
        assert!(matches!(split(1900.0, 600.0, 2.22), Split::Side(_)));
        for (w, h) in [(716.0, 822.0), (1536.0, 864.0), (1900.0, 600.0), (360.0, 480.0)] {
            match split(w, h, 16.0 / 9.0) {
                Split::Side(s) => assert!(s > 0.0 && w - s >= PAGE_W - 0.5),
                Split::Top(t) => assert!(t > 0.0 && h - t >= PAGE_H - 0.5),
                Split::Only => {}
            }
        }
    }

    #[test]
    fn the_new_look_keeps_a_page_beside_the_phone() {
        let of = |w, h, a, style, case| split_cased(w, h, a, style, case);
        // 716 px, as drawn: a page of 334 and the phone.
        for style in [Style::Toolbar, Style::Bar, Style::Hover] {
            let Split::Side(s) = of(716.0, 822.0, 0.45, style, Case::Phone) else { panic!("{style:?}") };
            assert!(716.0 - s >= 333.5, "{style:?}: {s}");
        }
        // 1280 and 1536 px less the sidebar: the phone at full size.
        for (w, h) in [(1060.0, 820.0), (1316.0, 864.0)] {
            assert_eq!(of(w, h, 0.45, Style::Toolbar, Case::Phone), Split::Side(mac::pane_width(w, h, 0.45, Style::Toolbar, Case::Phone)));
            // A camera or a turned phone too, with room to work left.
            let Split::Side(s) = of(w, h, 16.0 / 9.0, Style::Toolbar, Case::Finder) else { panic!("{w}") };
            assert!(w - s >= CASED_BESIDE_WIDE - 0.5);
        }
        assert_eq!(of(400.0, 800.0, 0.45, Style::Bar, Case::Phone), Split::Only);
        for w in (0..900).step_by(30) {
            for a in [0.3, 0.45, 1.0, 2.4] {
                match of(f64::from(w), 300.0, a, Style::Bar, Case::Phone) {
                    Split::Side(s) => assert!(s > 0.0 && s < f64::from(w)),
                    Split::Top(t) => assert!(t > 0.0),
                    Split::Only => {}
                }
            }
        }
    }

    #[test]
    fn tiny_windows_do_not_break_it() {
        for aspect in [0.3, 0.45, 1.0, 2.4] {
            for w in (0..500).step_by(50) {
                let _ = split(f64::from(w), 40.0, aspect);
            }
        }
    }
}
