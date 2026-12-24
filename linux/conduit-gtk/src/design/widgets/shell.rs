//! The app frame: [`AppFrame`] gives the header, the floating dock and the page each their own
//! space, fades scrolled content softly at the page's
//! edges ([`EdgeFade`]), keeps keyboard focus clear of that fade, and hands the whole window to a
//! page's video on request ([`Immersion`]).
//!
//! Also [`BarAction`]: a page's quick actions, shown as small buttons in the dock. Exported to
//! pages as `crate::ui::PageAction`; set with `Ctx::set_page_actions`.

use crate::design::material::{self, QuietGlass};
use crate::design::{motion, tokens};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// One page quick action (exported to pages as `crate::ui::PageAction`).
#[derive(Clone)]
pub struct BarAction {
    pub symbol: String,
    pub label: String,
    pub tooltip: Option<String>,
    /// Shown as on (a toggle that is currently active).
    pub active: bool,
    pub sensitive: bool,
    pub run: Rc<dyn Fn()>,
}

impl BarAction {
    /// An action with a Material symbol name (`crate::design::icon::sym::*`) and a short label.
    pub fn new(symbol: &str, label: &str, run: impl Fn() + 'static) -> BarAction {
        BarAction {
            symbol: symbol.to_owned(),
            label: label.to_owned(),
            tooltip: None,
            active: false,
            sensitive: true,
            run: Rc::new(run),
        }
    }

    pub fn tooltip(mut self, tip: &str) -> BarAction {
        self.tooltip = Some(tip.to_owned());
        self
    }

    pub fn active(mut self, on: bool) -> BarAction {
        self.active = on;
        self
    }

    pub fn sensitive(mut self, on: bool) -> BarAction {
        self.sensitive = on;
        self
    }
}

// MARK: Immersion and layout

/// How much of the window the visible page's video owns (`Ctx::set_immersion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Immersion {
    /// The normal frame: header and navigation have their own space beside the page.
    #[default]
    Off,
    /// Video on stage: the page fills the window; the header and the navigation are hidden and
    /// come back over it while the pointer rests at their edge. Quiet glass is on.
    Stage,
    /// [`Immersion::Stage`] with the window full screen.
    Fullscreen,
}

impl Immersion {
    pub fn is_on(self) -> bool {
        self != Immersion::Off
    }
}

/// Where the navigation sits, by window width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameLayout {
    /// The floating dock in its own lane under the page: sections, connection, page actions.
    #[default]
    Dock,
    /// Narrow windows: the dock without the page's actions.
    Narrow,
    /// Very narrow windows: the dock without labels too, the header without its search text.
    Compact,
}

/// Up to this width (sp) the frame is [`FrameLayout::Narrow`].
pub const NARROW_MAX_SP: f64 = 860.0;
/// Up to this width (sp) the frame is [`FrameLayout::Compact`].
pub const COMPACT_MAX_SP: f64 = 560.0;
/// Header height.
pub const HEADER_H: i32 = 48;
/// Height of the dock's lane, margins included.
pub const DOCK_H: i32 = 84;

/// Space the frame keeps free of page content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Insets {
    pub top: i32,
    pub bottom: i32,
}

/// What the header and the dock take while they are shown.
pub const INSETS: Insets = Insets { top: HEADER_H, bottom: DOCK_H };

/// Which hidden parts of the frame are revealed over the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reveal {
    pub header: bool,
    pub nav: bool,
}

/// Distance from a window edge that calls a hidden part back.
const EDGE: f64 = 14.0;
/// A revealed part stays until the pointer is this far off it.
const LINGER: f64 = 28.0;

/// What the pointer at `p` in a `size` window asks for, given what is revealed now.
pub fn reveal_for(p: (f64, f64), size: (f64, f64), now: Reveal) -> Reveal {
    let i = INSETS;
    let zone = |shown: bool, inset: i32| if shown { f64::from(inset) + LINGER } else { EDGE };
    Reveal {
        header: p.1 < zone(now.header, i.top),
        nav: p.1 > size.1 - zone(now.nav, i.bottom),
    }
}

// MARK: EdgeFade

/// Height of the soft fade where scrolled content meets the edge of its area.
pub const FADE: f32 = 28.0;

/// How strongly the top and bottom edges fade (0..1) for a scroll position: nothing at the
/// ends, so the first and last rows are always fully drawn.
pub fn fade_amounts(value: f64, page: f64, upper: f64) -> (f32, f32) {
    let ramp = |d: f64| (d / f64::from(FADE)).clamp(0.0, 1.0) as f32;
    (ramp(value), ramp(upper - page - value))
}

/// How far to scroll so that `[top, bottom]` keeps `FADE` clear of both edges of a view `h` high.
pub fn clear_of_fade(top: f64, bottom: f64, h: f64) -> f64 {
    let pad = f64::from(FADE) + 4.0;
    if bottom > h - pad {
        // Never push the top of a tall widget out at the other end.
        (bottom - (h - pad)).min(top - pad).max(0.0)
    } else if top < pad {
        top - pad
    } else {
        0.0
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct EdgeFade {
        pub child: RefCell<Option<gtk::Widget>>,
        pub off: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EdgeFade {
        const NAME: &'static str = "ConduitEdgeFade";
        type Type = super::EdgeFade;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("edge-fade");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for EdgeFade {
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

    impl WidgetImpl for EdgeFade {
        fn snapshot(&self, snap: &gtk::Snapshot) {
            let obj = self.obj();
            let Some(child) = self.child.borrow().clone() else { return };
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            let (top, bottom) = if self.off.get() || h < FADE * 4.0 {
                (0.0, 0.0)
            } else {
                obj.page_scroller()
                    .map(|s| {
                        let a = s.vadjustment();
                        fade_amounts(a.value(), a.page_size(), a.upper())
                    })
                    .unwrap_or((0.0, 0.0))
            };
            if top <= 0.0 && bottom <= 0.0 {
                obj.snapshot_child(&child, snap);
                return;
            }
            // Only the strips go through a mask (an offscreen); the rest is a plain clip.
            // Snapped to device pixels so the seams stay invisible at fractional scales.
            let scale = obj.native().and_then(|n| n.surface()).map(|s| s.scale() as f32).unwrap_or(1.0).max(1.0);
            let snapped = |v: f32| (v * scale).round() / scale;
            let y0 = if top > 0.0 { snapped(FADE) } else { 0.0 };
            let y1 = if bottom > 0.0 { snapped(h - FADE) } else { h };
            snap.push_clip(&graphene::Rect::new(0.0, y0, w, y1 - y0));
            obj.snapshot_child(&child, snap);
            snap.pop();
            for (y, len, amount, edge, inner) in [(0.0, y0, top, 0.0, y0), (y1, h - y1, bottom, h, y1)] {
                if amount <= 0.0 || len <= 0.0 {
                    continue;
                }
                let strip = graphene::Rect::new(0.0, y, w, len);
                let ink = |a: f32| gdk::RGBA::new(0.0, 0.0, 0.0, a);
                snap.push_mask(gsk::MaskMode::Alpha);
                snap.append_linear_gradient(
                    &strip,
                    &graphene::Point::new(0.0, edge),
                    &graphene::Point::new(0.0, inner),
                    &[
                        gsk::ColorStop::new(0.0, ink(1.0 - amount)),
                        gsk::ColorStop::new(0.45, ink(1.0 - amount * 0.62)),
                        gsk::ColorStop::new(1.0, ink(1.0)),
                    ],
                );
                snap.pop();
                snap.push_clip(&strip);
                obj.snapshot_child(&child, snap);
                snap.pop();
                snap.pop();
            }
        }
    }
}

glib::wrapper! {
    /// The page area: content scrolled past its top or bottom edge fades out over [`FADE`] px
    /// (a mask, so it works over the translucent window). Finds the page's scroller by itself.
    pub struct EdgeFade(ObjectSubclass<imp::EdgeFade>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl EdgeFade {
    pub fn new(child: &impl IsA<gtk::Widget>) -> EdgeFade {
        let e: EdgeFade = glib::Object::new();
        child.as_ref().set_parent(&e);
        e.imp().child.replace(Some(child.as_ref().clone()));
        e
    }

    /// Turns the fade off (video on stage is never masked).
    pub fn set_enabled(&self, on: bool) {
        if self.imp().off.replace(!on) == on {
            self.queue_draw();
        }
    }

    /// The visible page's vertical scroller: the first mapped one, nearest the top of the tree.
    fn page_scroller(&self) -> Option<gtk::ScrolledWindow> {
        let mut queue: VecDeque<gtk::Widget> = self.first_child().into_iter().collect();
        let mut budget = 80;
        while let Some(w) = queue.pop_front() {
            budget -= 1;
            if budget == 0 {
                return None;
            }
            if !w.is_mapped() {
                continue;
            }
            if let Some(s) = w.downcast_ref::<gtk::ScrolledWindow>() {
                if s.vscrollbar_policy() != gtk::PolicyType::Never {
                    return Some(s.clone());
                }
            }
            let mut c = w.first_child();
            while let Some(ch) = c {
                c = ch.next_sibling();
                queue.push_back(ch);
            }
        }
        None
    }

    /// Scrolls the page so the focused widget is fully drawn, not under the fade.
    fn reveal(&self, focus: &gtk::Widget) {
        let Some(s) = self.page_scroller() else { return };
        if !focus.is_ancestor(&s) || focus.ancestor(gtk::Popover::static_type()).is_some() {
            return;
        }
        let Some(b) = focus.compute_bounds(&s) else { return };
        let (top, h) = (f64::from(b.y()), f64::from(s.height()));
        let by = clear_of_fade(top, top + f64::from(b.height()), h);
        if by != 0.0 {
            let a = s.vadjustment();
            a.set_value(a.value() + by);
        }
    }
}

// MARK: AppFrame

/// One part of the frame around the page (header, dock): shown or hidden with a short
/// fade. Hidden parts are unmapped, so they hold no focus stop.
struct Chrome {
    widget: gtk::Widget,
    shown: Cell<bool>,
    anim: RefCell<Option<adw::TimedAnimation>>,
}

impl Chrome {
    fn new(widget: &gtk::Widget) -> Chrome {
        Chrome { widget: widget.clone(), shown: Cell::new(widget.is_visible()), anim: RefCell::new(None) }
    }

    fn show(&self, on: bool, animate: bool) {
        if self.shown.replace(on) == on {
            return;
        }
        if let Some(a) = self.anim.take() {
            a.pause();
        }
        let w = &self.widget;
        w.set_can_focus(on);
        w.set_can_target(on);
        if on {
            w.set_visible(true);
        }
        if !(animate && w.is_mapped() && motion::enabled(w)) {
            w.set_opacity(1.0);
            w.set_visible(on);
            return;
        }
        let from = if on && w.opacity() >= 1.0 { 0.0 } else { w.opacity() };
        let weak = w.downgrade();
        let a = motion::timed(w, from, if on { 1.0 } else { 0.0 }, CHROME_FADE_MS, move |v| {
            if let Some(w) = weak.upgrade() {
                w.set_opacity(v.clamp(0.0, 1.0));
            }
        });
        let weak = w.downgrade();
        a.connect_done(move |a| {
            if let Some(w) = weak.upgrade().filter(|_| a.value_to() <= 0.0) {
                w.set_visible(false);
                w.set_opacity(1.0);
            }
        });
        self.anim.replace(Some(a));
    }

    fn contains(&self, w: &gtk::Widget) -> bool {
        *w == self.widget || w.is_ancestor(&self.widget)
    }

    /// Whether hiding would take something away from under the user: an open popover, or the
    /// keyboard focus while it is shown.
    fn in_use(&self) -> bool {
        let Some(win) = self.widget.root().and_downcast::<gtk::Window>() else { return false };
        let Some(f) = gtk::prelude::GtkWindowExt::focus(&win) else { return false };
        self.contains(&f) && (win.gets_focus_visible() || f.ancestor(gtk::Popover::static_type()).is_some())
    }
}

const CHROME_FADE_MS: u32 = 160;
/// The pointer rests this long at an edge before a hidden part appears.
const SHOW_DWELL: Duration = Duration::from_millis(120);
/// And this long away from it before it goes again.
const HIDE_DWELL: Duration = Duration::from_millis(500);

/// The window's frame: the page, the header above it and the dock under it, each in its own
/// space. Nothing ever covers the page except while
/// [`Immersion`] is on, when the page owns the window and the frame visits on demand.
///
/// Pages reach it through `Ctx::set_immersion`.
pub struct AppFrame {
    pub root: gtk::Overlay,
    content: EdgeFade,
    header: Chrome,
    dock: Chrome,
    immersion: Cell<Immersion>,
    reveal: Cell<Reveal>,
    dwell: RefCell<Option<(Reveal, glib::SourceId)>>,
    quiet: RefCell<Option<QuietGlass>>,
    /// The window left full screen on its own (compositor, window key).
    left_fullscreen: RefCell<Option<Rc<dyn Fn()>>>,
}

impl AppFrame {
    pub fn new(
        page: &impl IsA<gtk::Widget>,
        header: &impl IsA<gtk::Widget>,
        dock: &impl IsA<gtk::Widget>,
    ) -> Rc<AppFrame> {
        let content = EdgeFade::new(page);
        let root = gtk::Overlay::new();
        root.set_child(Some(&content));
        let (header, dock) = (header.as_ref(), dock.as_ref());
        header.set_valign(gtk::Align::Start);
        dock.set_halign(gtk::Align::Center);
        dock.set_valign(gtk::Align::End);
        for w in [header, dock] {
            root.add_overlay(w);
        }
        let f = Rc::new(AppFrame {
            root,
            content,
            header: Chrome::new(header),
            dock: Chrome::new(dock),
            immersion: Cell::new(Immersion::Off),
            reveal: Cell::new(Reveal::default()),
            dwell: RefCell::new(None),
            quiet: RefCell::new(None),
            left_fullscreen: RefCell::new(None),
        });
        f.apply(false);

        let motion_ctl = gtk::EventControllerMotion::new();
        motion_ctl.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&f);
        motion_ctl.connect_motion(move |_, x, y| {
            if let Some(f) = weak.upgrade().filter(|f| f.immersion.get().is_on()) {
                let size = (f64::from(f.root.width()), f64::from(f.root.height()));
                f.want(reveal_for((x, y), size, f.reveal.get()));
            }
        });
        let weak = Rc::downgrade(&f);
        motion_ctl.connect_leave(move |_| {
            if let Some(f) = weak.upgrade().filter(|f| f.immersion.get().is_on()) {
                f.want(Reveal::default());
            }
        });
        f.root.add_controller(motion_ctl);
        f
    }

    /// Follows the window: keyboard focus stays clear of the fade, and a full screen left from
    /// outside is reported (`f`). Call once, after `root` is in `win`.
    pub fn attach(self: &Rc<Self>, win: &impl IsA<gtk::Window>, left_fullscreen: impl Fn() + 'static) {
        self.left_fullscreen.replace(Some(Rc::new(left_fullscreen)));
        let win = win.as_ref();
        let weak = Rc::downgrade(self);
        win.connect_focus_widget_notify(move |w| {
            if !w.gets_focus_visible() {
                return; // pointer clicks never scroll the page
            }
            let weak = weak.clone();
            // After the viewport's own scroll-to-focus.
            glib::idle_add_local_once(move || {
                let Some(f) = weak.upgrade() else { return };
                let focus = f.root.root().and_then(|r| r.focus());
                if let Some(focus) = focus {
                    f.content.reveal(&focus);
                }
            });
        });
        let weak = Rc::downgrade(self);
        win.connect_fullscreened_notify(move |w| {
            let Some(f) = weak.upgrade() else { return };
            if !w.is_fullscreen() && f.immersion.get() == Immersion::Fullscreen {
                let cb = f.left_fullscreen.borrow().clone();
                if let Some(cb) = cb {
                    cb();
                }
            }
        });
    }

    pub fn immersion(&self) -> Immersion {
        self.immersion.get()
    }

    /// Applies a mode (see [`Immersion`]); pages use `Ctx::set_immersion`, which remembers it
    /// per section.
    pub fn set_immersion(&self, mode: Immersion) {
        let was = self.immersion.replace(mode);
        if was == mode {
            return;
        }
        if mode.is_on() && self.quiet.borrow().is_none() {
            self.quiet.replace(Some(material::quiet_glass()));
        } else if !mode.is_on() {
            self.quiet.take();
        }
        self.cancel_dwell();
        self.reveal.set(Reveal::default());
        self.content.set_enabled(!mode.is_on());
        self.apply(true);
        if let Some(win) = self.root.root().and_downcast::<gtk::Window>() {
            if mode == Immersion::Fullscreen {
                win.fullscreen();
            } else if was == Immersion::Fullscreen && win.is_fullscreen() {
                win.unfullscreen();
            }
        }
    }

    fn cancel_dwell(&self) {
        if let Some((_, id)) = self.dwell.take() {
            id.remove();
        }
    }

    /// Moves to `want` once the pointer has asked for it long enough.
    fn want(self: &Rc<Self>, want: Reveal) {
        let now = self.reveal.get();
        if self.dwell.borrow().as_ref().is_some_and(|(w, _)| *w == want) {
            return;
        }
        self.cancel_dwell();
        if want == now {
            return;
        }
        let showing = (want.header && !now.header) || (want.nav && !now.nav);
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(if showing { SHOW_DWELL } else { HIDE_DWELL }, move || {
            let Some(f) = weak.upgrade() else { return };
            f.dwell.take();
            let now = f.reveal.get();
            f.reveal.set(Reveal {
                header: want.header || (now.header && f.header.in_use()),
                nav: want.nav || (now.nav && f.dock.in_use()),
            });
            f.apply(true);
        });
        self.dwell.replace(Some((want, id)));
    }

    fn apply(&self, animate: bool) {
        let on = self.immersion.get().is_on();
        let r = self.reveal.get();
        let i = if on { Insets::default() } else { INSETS };
        self.content.set_margin_top(i.top);
        self.content.set_margin_bottom(i.bottom);
        let (header, nav) = (!on || r.header, !on || r.nav);
        // Focus inside a part that goes away moves to the page.
        let focus = self.root.root().and_then(|r| r.focus());
        let lost = focus.is_some_and(|f| {
            (!header && self.header.contains(&f)) || (!nav && self.dock.contains(&f))
        });
        if lost {
            self.content.child_focus(gtk::DirectionType::TabForward);
        }
        self.header.show(header, animate);
        self.dock.show(nav, animate);
        for c in [&self.header, &self.dock] {
            if on {
                c.widget.add_css_class("cg-over-video");
            } else {
                c.widget.remove_css_class("cg-over-video");
            }
        }
    }
}

/// Bottom margin of a page's scrolled content inside the frame.
pub const PAGE_END: i32 = 32;

/// Pages still leave [`tokens::PAGE_BOTTOM`] free for the dock that used to float over them; the
/// frame has its own lane for it, so that margin becomes [`PAGE_END`]. A no-op once the token
/// itself is that small.
pub fn trim_page_bottom(page: &gtk::Widget) {
    if tokens::PAGE_BOTTOM <= PAGE_END {
        return;
    }
    if page.margin_bottom() == tokens::PAGE_BOTTOM {
        page.set_margin_bottom(PAGE_END);
        return;
    }
    let mut c = page.first_child();
    while let Some(w) = c {
        c = w.next_sibling();
        trim_page_bottom(&w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_call_the_frame_back_and_let_it_go() {
        let size = (1536.0, 864.0);
        let none = Reveal::default();
        assert_eq!(reveal_for((700.0, 400.0), size, none), none);
        assert!(reveal_for((700.0, 2.0), size, none).header);
        let nav = reveal_for((700.0, 862.0), size, none);
        assert!(nav.nav && !nav.header);
        // Stays while the pointer is on it, goes once it is well away.
        assert!(reveal_for((700.0, 790.0), size, nav).nav);
        assert!(!reveal_for((700.0, 700.0), size, nav).nav);
        assert!(!reveal_for((1.0, 400.0), size, none).nav);
    }

    #[test]
    fn fades_only_where_there_is_more() {
        assert_eq!(fade_amounts(0.0, 700.0, 700.0), (0.0, 0.0));
        assert_eq!(fade_amounts(0.0, 700.0, 2000.0), (0.0, 1.0));
        assert_eq!(fade_amounts(1300.0, 700.0, 2000.0), (1.0, 0.0));
        let (t, b) = fade_amounts(14.0, 700.0, 2000.0);
        assert!((t - 0.5).abs() < 1e-6 && b == 1.0);
    }

    #[test]
    fn focus_is_scrolled_clear_of_the_fade() {
        let h = 700.0;
        assert_eq!(clear_of_fade(300.0, 340.0, h), 0.0);
        // Flush with the bottom edge: 32 px further.
        assert_eq!(clear_of_fade(660.0, 700.0, h), 32.0);
        assert_eq!(clear_of_fade(0.0, 40.0, h), -32.0);
        // Taller than the view: its top stays visible.
        assert_eq!(clear_of_fade(40.0, 900.0, h), 8.0);
        assert_eq!(clear_of_fade(10.0, 900.0, h), 0.0);
    }
}
