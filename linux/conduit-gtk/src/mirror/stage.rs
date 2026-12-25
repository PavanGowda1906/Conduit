//! [`Stage`]: the whole Mirror page as one widget, driven by a [`StageModel`].
//!
//! `StageView` (private) places the parts with [`layout::arrange`]; `ScreenView` draws the phone
//! over the full area and receives the pointer; the cover holds the few words and the one button
//! that belong on the phone while there is no picture.

use super::info::{Info, InfoActions};
use super::input_map::{scroll, turned_aspect, Rect, Touch, TouchPhase};
use super::layout::{arrange, Arranged, AutoHide, Needs, Shape};
use super::mac::chrome::Chrome;
use super::mac::layout::{self as pane, Case, Style};
use super::model::{
    active_stop, clock, zoom_label, zoom_stops, Control, KeyInput, Phase, StageActions, StageMode, StageModel,
};
use super::popovers::{ConnectionPanel, Kind, MoreMenu, Open, OptionsPanel, Panel, WebcamPanel};
use super::quality::QualityPanel;
use super::rail::{control_for_key, editable, set_class, shortcut, Rail, SHORTCUTS, THICKNESS};
use super::screen::{Body, ScreenView};
use crate::design::{mac, motion};
use crate::design::widgets::lens::{action_pill, link_button, PillKind};
use crate::design::widgets::{set_accessible_label, text};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Fade of the rail and the words.
const FADE_MS: u32 = 180;
/// The picture size is reported once it stopped changing for this long.
const SETTLE: Duration = Duration::from_millis(300);

fn now_ms() -> u64 {
    u64::try_from(glib::monotonic_time() / 1000).unwrap_or(0)
}

// ---- The layout widget --------------------------------------------------------------------------

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct StageView {
        pub stage: RefCell<Weak<Stage>>,
        pub children: RefCell<Vec<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StageView {
        const NAME: &'static str = "ConduitStageView";
        type Type = super::StageView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("stage-view");
        }
    }

    impl ObjectImpl for StageView {
        fn constructed(&self) {
            self.parent_constructed();
            let o = self.obj();
            o.set_hexpand(true);
            o.set_vexpand(true);
            o.set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            for c in self.children.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for StageView {
        fn measure(&self, o: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            match o {
                gtk::Orientation::Horizontal => (160, 1100, -1, -1),
                _ => (160, 760, -1, -1),
            }
        }

        fn size_allocate(&self, w: i32, h: i32, _: i32) {
            let stage = self.stage.borrow().upgrade();
            if let Some(s) = stage {
                s.place(w, h);
            }
        }

        fn unmap(&self) {
            let stage = self.stage.borrow().upgrade();
            if let Some(s) = stage {
                s.lift_all();
            }
            self.parent_unmap();
        }
    }
}

glib::wrapper! {
    pub struct StageView(ObjectSubclass<imp::StageView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl StageView {
    fn add(&self, w: &impl IsA<gtk::Widget>) {
        w.as_ref().set_parent(self);
        self.imp().children.borrow_mut().push(w.as_ref().clone());
    }
}

/// Gives `w` the rectangle, or at least its minimum size around the same centre.
fn allocate(w: &gtk::Widget, r: &Rect) {
    if !w.should_layout() {
        return;
    }
    let (min_w, _, _, _) = w.measure(gtk::Orientation::Horizontal, -1);
    let width = (r.w.round() as i32).max(min_w).max(1);
    let (min_h, _, _, _) = w.measure(gtk::Orientation::Vertical, width);
    let height = (r.h.round() as i32).max(min_h).max(1);
    let x = r.x + (r.w - f64::from(width)) / 2.0;
    let y = r.y + (r.h - f64::from(height)) / 2.0;
    w.size_allocate(&gdk::Rectangle::new(x.round() as i32, y.round() as i32, width, height), -1);
}

// ---- What lies on the phone while there is no picture ------------------------------------------------

struct Cover {
    root: gtk::Stack,
    start: gtk::Button,
    /// Under "Starting" and "Reconnecting".
    notes: [gtk::Label; 2],
    elsewhere: gtk::Label,
    ended_text: gtk::Label,
    ended_title: gtk::Label,
}

fn centred() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.set_valign(gtk::Align::Center);
    b.set_halign(gtk::Align::Fill);
    b
}

fn pill(label: &str) -> gtk::Button {
    let b = if mac::enabled() { mac::primary(label, None) } else {
        action_pill(None, label, PillKind::Primary)
    };
    b.set_halign(gtk::Align::Center);
    b
}

fn middle(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_xalign(0.5);
    l.set_justify(gtk::Justification::Center);
    l.set_wrap(true);
    l.set_halign(gtk::Align::Center);
    l.set_max_width_chars(24);
    l
}

fn spinner() -> gtk::Spinner {
    let s = gtk::Spinner::new();
    s.set_size_request(28, 28);
    s.set_halign(gtk::Align::Center);
    s.start();
    s
}

impl Cover {
    fn new(stage: &Weak<Stage>) -> Cover {
        let root = gtk::Stack::new();
        if mac::enabled() {
            // The words stand on the phone's dark glass, by day too.
            root.add_css_class("cm-on-picture");
        }
        root.set_hhomogeneous(false);
        root.set_vhomogeneous(false);
        motion::configure_stack(&root);
        let act = |f: fn(&Rc<Stage>)| {
            let s = stage.clone();
            move |_: &gtk::Button| {
                if let Some(s) = s.upgrade() {
                    f(&s);
                }
            }
        };
        let start_now = |s: &Rc<Stage>| {
            let mode = s.model.borrow().mode;
            let f = Rc::clone(&s.actions.borrow().start);
            f(mode);
        };

        root.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("none"));

        let nophone = centred();
        let connect = pill("Connect a phone");
        connect.connect_clicked(act(|s| {
            let f = Rc::clone(&s.actions.borrow().connect_phone);
            f(());
        }));
        nophone.append(&connect);
        root.add_named(&nophone, Some("nophone"));

        let idle = centred();
        let start = pill("Start mirroring");
        start.connect_clicked(act(start_now));
        idle.append(&start);
        root.add_named(&idle, Some("idle"));

        let starting = centred();
        starting.append(&spinner());
        let l = middle("Starting", &["cg-label", "cg-ink-body"]);
        l.set_margin_top(14);
        starting.append(&l);
        let note = |to: &gtk::Box, classes: &[&str]| {
            let l = middle("", classes);
            l.set_margin_top(6);
            l.set_margin_start(20);
            l.set_margin_end(20);
            to.append(&l);
            l
        };
        let note1 = note(&starting, &["cg-label", "cg-ink-muted"]);
        let cancel = link_button("Cancel");
        cancel.set_halign(gtk::Align::Center);
        cancel.set_margin_top(4);
        cancel.connect_clicked(act(|s| s.press(Control::Stop)));
        starting.append(&cancel);
        root.add_named(&starting, Some("starting"));

        let back = centred();
        back.add_css_class("cm-on-picture");
        back.append(&spinner());
        let l = middle("Reconnecting", &["cg-label"]);
        l.set_margin_top(14);
        back.append(&l);
        let note2 = note(&back, &["cg-label"]);
        root.add_named(&back, Some("reconnecting"));

        let away = centred();
        away.set_margin_start(20);
        away.set_margin_end(20);
        let elsewhere = middle("", &["cg-label", "cg-ink-body"]);
        away.append(&elsewhere);
        let stop = pill("Stop");
        stop.set_margin_top(18);
        stop.connect_clicked(act(|s| s.press(Control::Stop)));
        away.append(&stop);
        root.add_named(&away, Some("elsewhere"));

        let ended = centred();
        ended.set_margin_start(20);
        ended.set_margin_end(20);
        let ended_title = middle("Mirroring stopped", &["cg-section-title", "cg-ink-strong"]);
        ended.append(&ended_title);
        let ended_text = middle("", &["cg-label", "cg-ink-muted"]);
        ended_text.set_margin_top(6);
        ended.append(&ended_text);
        let again = pill("Start again");
        again.set_margin_top(18);
        again.connect_clicked(act(start_now));
        ended.append(&again);
        let close = link_button("Close");
        close.set_halign(gtk::Align::Center);
        close.set_margin_top(4);
        close.connect_clicked(act(|s| s.press(Control::Stop)));
        ended.append(&close);
        root.add_named(&ended, Some("ended"));

        Cover { root, start, notes: [note1, note2], elsewhere, ended_text, ended_title }
    }

    fn update(&self, m: &StageModel, has_picture: bool) {
        let camera = m.mode == StageMode::Camera;
        let page = match &m.phase {
            Phase::NoPhone => "nophone",
            Phase::Idle => "idle",
            Phase::Starting => "starting",
            Phase::Live if has_picture => "none",
            Phase::Live => "starting",
            Phase::Reconnecting => "reconnecting",
            Phase::Elsewhere(_) => "elsewhere",
            Phase::Ended(_) => "ended",
        };
        for l in &self.notes {
            l.set_text(m.note.as_deref().unwrap_or(""));
            l.set_visible(m.note.is_some());
        }
        if let Phase::Elsewhere(what) = &m.phase {
            self.elsewhere.set_text(what);
        }
        let label = if camera { "Start camera" } else { "Start mirroring" };
        if let Some(l) = self.start.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>() {
            l.set_text(label);
        }
        set_accessible_label(&self.start, label, false);
        if let Phase::Ended(why) = &m.phase {
            self.ended_text.set_text(why);
            self.ended_text.set_visible(!why.is_empty());
            self.ended_title.set_text(if camera { "Camera stopped" } else { "Mirroring stopped" });
        }
        self.root.set_visible_child_name(page);
        self.root.set_can_target(page != "none" && page != "reconnecting");
    }
}

// ---- Zoom (camera) --------------------------------------------------------------------------------

struct Zoom {
    root: gtk::Box,
    buttons: RefCell<Vec<(f64, gtk::Button)>>,
}

impl Zoom {
    fn new() -> Zoom {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        root.add_css_class("cm-zoom");
        root.set_accessible_role(gtk::AccessibleRole::Group);
        set_accessible_label(&root, "Zoom", false);
        Zoom { root, buttons: RefCell::default() }
    }

    fn update(&self, m: &StageModel, stage: &Weak<Stage>) {
        let stops = zoom_stops(m.camera.zoom_range);
        let have: Vec<f64> = self.buttons.borrow().iter().map(|b| b.0).collect();
        if have != stops {
            while let Some(w) = self.root.first_child() {
                self.root.remove(&w);
            }
            let mut v = Vec::new();
            for z in &stops {
                let b = gtk::Button::with_label(&zoom_label(*z));
                b.add_css_class("cm-zoom-stop");
                b.set_focus_on_click(false);
                let (s, z2) = (stage.clone(), *z);
                b.connect_clicked(move |_| {
                    if let Some(s) = s.upgrade() {
                        let f = Rc::clone(&s.actions.borrow().zoom);
                        f(z2);
                    }
                });
                self.root.append(&b);
                v.push((*z, b));
            }
            self.buttons.replace(v);
        }
        let active = active_stop(&stops, m.camera.zoom);
        for (i, (z, b)) in self.buttons.borrow().iter().enumerate() {
            let on = i == active;
            set_class(b, "on", on);
            // The active stop reads the exact zoom, like a camera's own dial.
            let label = zoom_label(if on { m.camera.zoom } else { *z });
            b.set_label(&label);
            b.set_tooltip_text(Some(&format!("Zoom {}", zoom_label(*z))));
        }
        self.root.set_visible(!stops.is_empty() && m.mode == StageMode::Camera && m.phase == Phase::Live);
    }
}

// ---- The stage -------------------------------------------------------------------------------------

/// The Mirror page. Keep the `Rc` alive as long as [`Stage::root`] is shown.
///
/// See the [module docs](super) for how to drive it.
pub struct Stage {
    view: StageView,
    screen: ScreenView,
    cover: Cover,
    zoom: Zoom,
    /// Recording time over the picture where the info is not shown (full screen), and the measured
    /// numbers when asked for.
    rec: gtk::Box,
    rec_dot: gtk::Box,
    rec_time: gtk::Label,
    rec_stats: gtk::Label,
    column: Info,
    rail: Rail,
    /// The new look has these instead of `column` and `rail`.
    chrome: Option<Chrome>,
    /// The pointer is over the pane.
    inside: Cell<bool>,
    fitted: Cell<bool>,
    model: RefCell<StageModel>,
    actions: RefCell<StageActions>,
    arranged: Cell<Option<Arranged>>,
    size: Cell<(i32, i32)>,
    /// The finger that is down in the basic view, where it was last.
    finger: Cell<Option<super::input_map::Frac>>,
    pointer: Cell<(f64, f64)>,
    zoom_start: Cell<f64>,
    open: RefCell<Option<Open>>,
    hide: RefCell<AutoHide>,
    hide_timer: RefCell<Option<glib::SourceId>>,
    rail_shown: Cell<Option<bool>>,
    rail_fade: RefCell<Option<adw::TimedAnimation>>,
    reported_px: Cell<(u32, u32)>,
    px_timer: RefCell<Option<glib::SourceId>>,
    /// The aspect the pane was last sized for.
    aspect: Cell<f64>,
}

impl Stage {
    /// Builds the stage. Set the model next; until then it shows "no phone".
    pub fn new(actions: StageActions) -> Rc<Stage> {
        super::install_css();
        let stage = Rc::new_cyclic(|weak: &Weak<Stage>| {
            let info = {
                let (a, b, c) = (weak.clone(), weak.clone(), weak.clone());
                Info::new(InfoActions {
                    mode: Rc::new(move |m| {
                        if let Some(s) = a.upgrade() {
                            let f = Rc::clone(&s.actions.borrow().mode);
                            f(m);
                        }
                    }),
                    open: Rc::new(move |k, w| {
                        if let Some(s) = b.upgrade() {
                            s.open_panel(k, &w);
                        }
                    }),
                    improve: Rc::new(move |w| {
                        if let Some(s) = c.upgrade() {
                            let f = s.actions.borrow().improve_route.clone();
                            if !f.is_some_and(|f| f()) {
                                s.open_panel(Kind::Connection, &w);
                            }
                        }
                    }),
                })
            };
            let r = weak.clone();
            let rail = Rail::new(move |c| {
                if let Some(s) = r.upgrade() {
                    s.press(c);
                }
            });
            let rec = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            rec.add_css_class("cm-rec");
            rec.set_can_target(false);
            let d = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            d.add_css_class("cm-dot");
            d.add_css_class("rec");
            d.set_valign(gtk::Align::Center);
            let rec_time = text("", &["cg-label", "cm-tnum"]);
            let rec_stats = text("", &["cg-label", "cm-tnum"]);
            rec.append(&d);
            rec.append(&rec_time);
            rec.append(&rec_stats);
            Stage {
                view: glib::Object::new(),
                screen: ScreenView::new(),
                cover: Cover::new(weak),
                zoom: Zoom::new(),
                rec,
                rec_dot: d,
                rec_time,
                rec_stats,
                column: info,
                rail,
                chrome: mac::enabled().then(|| {
                    let (a, b) = (weak.clone(), weak.clone());
                    Chrome::new(
                        move |c| {
                            if let Some(s) = a.upgrade() {
                                s.press(c);
                            }
                        },
                        move || {
                            if let Some(s) = b.upgrade() {
                                let f = Rc::clone(&s.actions.borrow().hide);
                                f(());
                            }
                        },
                    )
                }),
                inside: Cell::new(false),
                fitted: Cell::new(false),
                model: RefCell::default(),
                actions: RefCell::new(actions),
                arranged: Cell::new(None),
                size: Cell::new((0, 0)),
                finger: Cell::new(None),
                pointer: Cell::new((0.0, 0.0)),
                zoom_start: Cell::new(1.0),
                open: RefCell::new(None),
                hide: RefCell::default(),
                hide_timer: RefCell::new(None),
                rail_shown: Cell::new(None),
                rail_fade: RefCell::new(None),
                reported_px: Cell::new((0, 0)),
                px_timer: RefCell::new(None),
                aspect: Cell::new(0.0),
            }
        });
        let v = &stage.view;
        v.imp().stage.replace(Rc::downgrade(&stage));
        for w in [
            stage.screen.upcast_ref::<gtk::Widget>(),
            stage.cover.root.upcast_ref(),
            stage.zoom.root.upcast_ref(),
            stage.rec.upcast_ref(),
            stage.column.root.upcast_ref(),
            stage.rail.root.upcast_ref(),
        ] {
            v.add(w);
        }
        if let Some(c) = &stage.chrome {
            v.add(&c.head);
            v.add(&c.bar.root);
        }
        stage.connect_input();
        let weak = Rc::downgrade(&stage);
        stage.more().connect_clicked(move |b| {
            if let Some(s) = weak.upgrade() {
                s.open_panel(Kind::More, b.upcast_ref());
            }
        });
        stage.follow(true);
        stage
    }

    /// The widget to put into the page. It wants all the space it can get.
    pub fn root(&self) -> gtk::Widget {
        self.view.clone().upcast()
    }

    /// The widget that draws the picture and takes the pointer and the keys (for `embed::Input`).
    pub fn screen(&self) -> &ScreenView {
        &self.screen
    }

    /// Replaces the callbacks.
    pub fn set_actions(&self, actions: StageActions) {
        self.actions.replace(actions);
    }

    /// Shows a new state. Cheap when nothing changed; call it on every change and for every new
    /// set of measured numbers.
    pub fn set_model(self: &Rc<Self>, m: StageModel) {
        if *self.model.borrow() == m {
            return;
        }
        let was = self.model.replace(m);
        if was.is_bare() != self.model.borrow().is_bare() {
            self.hide.borrow_mut().enter(now_ms());
        }
        self.follow(false);
    }

    /// Changes the current model in place.
    pub fn edit_model(self: &Rc<Self>, f: impl FnOnce(&mut StageModel)) {
        let mut m = self.model.borrow().clone();
        f(&mut m);
        self.set_model(m);
    }

    pub fn model(&self) -> StageModel {
        self.model.borrow().clone()
    }

    /// The picture: any paintable, e.g. `video::Screen`. Set it once per pipeline; it may change
    /// its contents and size by itself. Keep it set while reconnecting (it is shown dimmed) and
    /// clear it (`None`) when the session is over.
    pub fn set_picture(self: &Rc<Self>, picture: Option<&impl IsA<gdk::Paintable>>) {
        let new = picture.map(|p| p.as_ref());
        if self.screen.picture().as_ref() == new {
            return;
        }
        self.screen.set_picture(new);
        self.follow(false);
        self.view.queue_allocate();
    }

    /// Size of the drawn picture in device pixels, as the stream carries it (before the view's
    /// own turn). See [`StageActions::picture_px`].
    pub fn picture_px(&self) -> Option<(u32, u32)> {
        let a = self.arranged.get()?;
        let s = self.scale();
        let (w, h) = ((a.picture.w * s).round() as u32, (a.picture.h * s).round() as u32);
        let turn = self.model.borrow().turn;
        Some(if turn == 90 || turn == 270 { (h, w) } else { (w, h) })
    }

    /// Gives the picture the keyboard focus (after starting, after a popover).
    pub fn grab_focus(&self) {
        self.screen.grab_focus();
    }

    /// Runs the shortcut for this key, if there is one that can run now. The stage calls it for
    /// keys anywhere in its window while it is visible; call it yourself from other windows.
    pub fn handle_key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        control_for_key(key, state).is_some_and(|c| self.shortcut(c))
    }

    /// Full screen is the app's shortcut (it works on every page); while every key belongs to the
    /// phone there are none.
    fn shortcut(&self, c: Control) -> bool {
        let ok = c != Control::FullScreen && {
            let m = self.model.borrow();
            let here = super::rail::items(m.mode).contains(&super::rail::Item::Button(c));
            here && m.enabled(c) && !m.toggles.capture
        };
        if ok {
            self.press(c);
        }
        ok
    }

    /// Opens one of the settings popovers at its usual place.
    pub fn open(self: &Rc<Self>, kind: Kind) {
        let anchor = self.more().clone();
        self.open_panel(kind, anchor.upcast_ref());
    }

    /// The same next to `anchor`, for a page.
    pub fn open_at(self: &Rc<Self>, kind: Kind, anchor: &gtk::Widget) {
        self.open_panel(kind, anchor);
    }

    fn more(&self) -> &gtk::Button {
        self.chrome.as_ref().map_or(&self.rail.more, |c| &c.more)
    }

    /// The buttons beside, below or over the phone.
    fn bar(&self) -> gtk::Widget {
        self.chrome.as_ref().map_or_else(|| self.rail.root.clone().upcast(), |c| c.bar.root.clone().upcast())
    }

    /// Where the buttons are in the pane, and whether the pane has the window to itself or is
    /// its right end.
    pub fn set_pane_style(self: &Rc<Self>, style: Style, alone: bool, end: bool) {
        let Some(c) = &self.chrome else { return };
        let other = c.style() != style;
        c.set_style(style);
        c.set_place(alone, end);
        self.fit_head();
        if other {
            self.view.queue_resize();
            self.show_rail(false);
        }
    }

    pub fn pane_style(&self) -> Style {
        self.chrome.as_ref().map(|c| c.style()).unwrap_or_default()
    }

    pub fn case(&self) -> Case {
        if self.model.borrow().mode == StageMode::Camera { Case::Finder } else { Case::Phone }
    }

    fn fit_head(&self) {
        let Some(c) = &self.chrome else { return };
        let m = self.model.borrow();
        c.fit(f64::from(self.size.get().0), &m);
        // The header without words leaves the time to the picture.
        let time = m.recording.is_some() && (m.is_bare() || !c.tells());
        self.rec_dot.set_visible(time);
        self.rec_time.set_visible(time);
        self.rec.set_visible(time || self.rec_stats.is_visible());
    }

    fn press(&self, c: Control) {
        let f = Rc::clone(&self.actions.borrow().control);
        f(c);
    }

    fn scale(&self) -> f64 {
        self.view.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale())
    }

    // ---- Following the model ---------------------------------------------------------------------

    fn follow(self: &Rc<Self>, first: bool) {
        let m = self.model.borrow().clone();
        let has_picture = self.screen.picture().is_some();
        let full = m.is_bare();
        self.screen.set_body(match (full, self.chrome.is_some()) {
            (true, _) => Body::Bare,
            (false, true) => Body::Cased(self.case()),
            (false, false) => Body::Pane,
        });
        self.screen.set_turn(m.turn);
        self.screen.set_typing(m.toggles.keyboard && m.phase == Phase::Live && m.mode == StageMode::Screen);
        self.screen.set_lit(has_picture && matches!(m.phase, Phase::Live | Phase::Reconnecting));
        self.screen.set_dimmed(m.phase == Phase::Reconnecting);
        let what = if m.mode == StageMode::Camera { "Phone camera" } else { "Phone screen" };
        set_accessible_label(&self.screen, &format!("{what}. {}", m.status().1), false);
        self.cover.update(&m, has_picture);
        self.zoom.update(&m, &Rc::downgrade(self));
        // The toolbar leaves no room for the time.
        let recording = m.recording.filter(|_| full || self.chrome.as_ref().is_some_and(|c| !c.tells()));
        let numbers: Vec<String> = if m.toggles.stats { m.stat_rows().into_iter().map(|r| r.1).collect() } else { Vec::new() };
        self.rec.set_visible(recording.is_some() || !numbers.is_empty());
        self.rec_dot.set_visible(recording.is_some());
        self.rec_time.set_visible(recording.is_some());
        self.rec_time.set_text(&recording.map(|r| clock(r.seconds)).unwrap_or_default());
        self.rec_stats.set_visible(!numbers.is_empty());
        self.rec_stats.set_text(&numbers.join("   "));
        self.column.update(&m);
        match &self.chrome {
            Some(c) => {
                c.update(&m);
                self.fit_head();
            }
            None => {
                self.rail.update(&m);
            }
        }
        self.show_rail(!first);
        if m.phase != Phase::Live || m.mode != StageMode::Screen {
            self.lift_all();
        }
        if let Some(o) = &*self.open.borrow() {
            o.panel.update(&m);
        }
        // Another shape is another pane; anything else only changes what is in it.
        if self.aspect.replace(self.aspect()) != self.aspect() {
            self.view.queue_resize();
        } else {
            self.view.queue_allocate();
        }
    }

    /// Width / height of what the stage shows or is about to show, as the user sees it.
    pub fn aspect(&self) -> f64 {
        let m = self.model.borrow();
        if m.flexible {
            // The display follows the view, not the other way round.
            return m.outline_aspect();
        }
        let stream = self.screen.picture_aspect().filter(|_| self.shows_picture(&m));
        stream.map_or_else(|| m.outline_aspect(), |a| turned_aspect(a, m.turn))
    }

    /// The bar is part of the pane; over a bare picture it hides by itself.
    fn show_rail(self: &Rc<Self>, animate: bool) {
        let (running, full) = {
            let m = self.model.borrow();
            (matches!(m.phase, Phase::Live | Phase::Reconnecting), m.is_bare())
        };
        let now = now_ms();
        let on = match (self.chrome.is_some() && !full, self.pane_style()) {
            (false, _) => !full || !running || self.hide.borrow().visible(now),
            (true, Style::Toolbar) => false,
            (true, Style::Bar) => running,
            (true, Style::Hover) => running && (self.inside.get() || self.open.borrow().is_some()),
        };
        if let Some(t) = self.hide_timer.take() {
            t.remove();
        }
        if running && full {
            if let Some(ms) = self.hide.borrow().hides_in(now) {
                let weak = Rc::downgrade(self);
                let id = glib::timeout_add_local_once(Duration::from_millis(ms + 8), move || {
                    if let Some(s) = weak.upgrade() {
                        s.hide_timer.take();
                        s.show_rail(true);
                    }
                });
                self.hide_timer.replace(Some(id));
            }
        }
        if self.rail_shown.replace(Some(on)) == Some(on) {
            return;
        }
        let w = self.bar();
        w.set_can_target(on);
        if let Some(a) = self.rail_fade.take() {
            a.pause();
        }
        let to = if on { 1.0 } else { 0.0 };
        if !animate || !w.is_mapped() || !motion::enabled(&w) {
            w.set_opacity(to);
            w.set_child_visible(on);
            return;
        }
        w.set_child_visible(true);
        let weak = w.downgrade();
        let a = motion::timed(&w, w.opacity(), to, FADE_MS, move |v| {
            if let Some(w) = weak.upgrade() {
                w.set_opacity(v);
            }
        });
        if !on {
            let weak = Rc::downgrade(self);
            a.connect_done(move |_| {
                if let Some(s) = weak.upgrade().filter(|s| s.rail_shown.get() == Some(false)) {
                    s.bar().set_child_visible(false);
                }
            });
        }
        self.rail_fade.replace(Some(a));
    }

    // ---- Placing ---------------------------------------------------------------------------------

    /// The view's place on its surface, for edges on whole pixels.
    fn origin(&self) -> (f64, f64) {
        let on = |n: gtk::Native| {
            let (tx, ty) = n.surface_transform();
            let p = self.view.compute_point(&n, &gtk::graphene::Point::new(0.0, 0.0))?;
            Some((f64::from(p.x()) + tx, f64::from(p.y()) + ty))
        };
        self.view.native().and_then(on).unwrap_or((0.0, 0.0))
    }

    /// The new look: header, phone, bar.
    fn place_cased(self: &Rc<Self>, c: &Chrome, w: i32, h: i32) {
        let bare = self.model.borrow().is_bare();
        let (fw, fh) = (f64::from(w), f64::from(h));
        let all = Rect::new(0.0, 0.0, fw, fh);
        let (picture, bar_y) = if bare {
            (super::input_map::fit_picture(all, self.aspect(), self.scale(), self.origin()), fh - pane::BAR - pane::BAR_FOOT)
        } else {
            let p = pane::place(fw, fh, self.aspect(), c.style(), self.case(), self.scale(), self.origin());
            (p.picture, p.bar_y)
        };
        let resized = self.size.replace((w, h)) != (w, h);
        if resized && !self.fitted.replace(true) {
            // Buttons can't come and go while sizes are given out.
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(s) = weak.upgrade() {
                    s.fitted.set(false);
                    s.fit_head();
                }
            });
        }
        let measure = |w: &gtk::Widget, o| f64::from(w.measure(o, -1).1);
        let bar: &gtk::Widget = c.bar.root.upcast_ref();
        let bar_w = measure(bar, gtk::Orientation::Horizontal).min(fw);
        let bar_at = Rect::new(((fw - bar_w) / 2.0).round(), bar_y.max(0.0), bar_w, pane::BAR);
        let shape = if bare { Shape::Immersive } else { Shape::Pane };
        let now = Arranged { shape, picture, info: Rect::default(), rail: Some(bar_at), rail_vertical: false };
        let before = self.arranged.replace(Some(now));
        let glide = !resized && !bare && before.is_some_and(|b| b.shape == Shape::Pane);
        allocate(self.screen.upcast_ref(), &all);
        self.screen.set_frame(picture, glide);
        allocate(self.cover.root.upcast_ref(), &picture);
        self.column.root.set_child_visible(false);
        self.rail.root.set_child_visible(false);
        c.head.set_child_visible(!bare);
        if !bare {
            allocate(c.head.upcast_ref(), &Rect::new(0.0, 0.0, fw, pane::HEAD));
        }
        allocate(bar, &bar_at);
        bar.set_child_visible(bar.opacity() > 0.0 && self.rail_shown.get() == Some(true));
        self.place_words(&picture, bare);
    }

    fn place(self: &Rc<Self>, w: i32, h: i32) {
        if let Some(c) = &self.chrome {
            return self.place_cased(c, w, h);
        }
        let (immersive, flexible) = (self.model.borrow().is_bare(), self.model.borrow().flexible);
        let mut aspect = self.aspect();
        if flexible {
            aspect = super::window_rows::flex_aspect(immersive, aspect, f64::from(w), f64::from(h));
        }
        let origin = self.origin();
        let (full_len, least) = self.rail.lengths();
        let (info_w, _, _, _) = self.column.root.measure(gtk::Orientation::Horizontal, -1);
        let (info_h, _, _, _) = self.column.root.measure(gtk::Orientation::Vertical, info_w.max(super::layout::INFO_W as i32));
        let a = arrange(&Needs {
            w: f64::from(w),
            h: f64::from(h),
            aspect,
            info_min: (f64::from(info_w), f64::from(info_h)),
            rail: (f64::from(THICKNESS), f64::from(full_len), f64::from(least)),
            immersive,
            scale: self.scale(),
            origin,
        });
        let resized = self.size.replace((w, h)) != (w, h);
        let before = self.arranged.replace(Some(a));
        // A new shape glides; a window being resized is followed exactly.
        let glide = !resized && before.is_some_and(|b| b.shape != Shape::Immersive && a.shape != Shape::Immersive);
        allocate(self.screen.upcast_ref(), &Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
        self.screen.set_frame(a.picture, glide);
        allocate(self.cover.root.upcast_ref(), &a.picture);

        let beside = a.shape == Shape::Beside;
        self.column.root.set_child_visible(beside);
        if beside {
            allocate(self.column.root.upcast_ref(), &a.info);
        }
        match a.rail {
            Some(mut r) => {
                // Dropped buttons leave no empty end: the rail closes up around its middle.
                if a.rail_vertical {
                    let len = f64::from(self.rail.snug(r.h as i32));
                    r = Rect::new(r.x, r.y + ((r.h - len) / 2.0).floor(), r.w, len);
                } else {
                    let len = f64::from(self.rail.snug(r.w as i32));
                    r = Rect::new(r.x + ((r.w - len) / 2.0).floor(), r.y, len, r.h);
                }
                self.rail.set_vertical(a.rail_vertical);
                allocate(self.rail.root.upcast_ref(), &r);
                self.rail.root.set_child_visible(self.rail.root.opacity() > 0.0);
            }
            None => self.rail.root.set_child_visible(false),
        }
        self.place_words(&a.picture, a.shape == Shape::Immersive);
    }

    /// What lies over the picture: zoom stops, the time of a recording, the numbers.
    fn place_words(self: &Rc<Self>, picture: &Rect, bare: bool) {
        if self.zoom.root.should_layout() {
            let (_, zw, _, _) = self.zoom.root.measure(gtk::Orientation::Horizontal, -1);
            let (_, zh, _, _) = self.zoom.root.measure(gtk::Orientation::Vertical, -1);
            let (zw, zh) = (f64::from(zw), f64::from(zh));
            let r = Rect::new(picture.x + (picture.w - zw) / 2.0, picture.bottom() - zh - 18.0, zw, zh);
            allocate(self.zoom.root.upcast_ref(), &r);
        }
        if self.rec.should_layout() {
            let (_, rw, _, _) = self.rec.measure(gtk::Orientation::Horizontal, -1);
            let (_, rh, _, _) = self.rec.measure(gtk::Orientation::Vertical, -1);
            // In the black corner when there is one, else in the picture's own; never across its edge.
            let corner = bare && picture.x >= f64::from(rw) + 32.0;
            let (x, y) = if corner { (16.0, 16.0) } else { (picture.x + (picture.w - f64::from(rw)) / 2.0, picture.y + 14.0) };
            allocate(self.rec.upcast_ref(), &Rect::new(x, y, f64::from(rw), f64::from(rh)));
        }
        if let Some(o) = &*self.open.borrow() {
            o.popover.present();
        }
        self.report_px();
    }

    /// The picture (not the outline) decides the shape.
    fn shows_picture(&self, m: &StageModel) -> bool {
        matches!(m.phase, Phase::Live | Phase::Reconnecting)
    }

    fn report_px(self: &Rc<Self>) {
        let Some(px) = self.picture_px().filter(|p| *p != self.reported_px.get()) else { return };
        if let Some(t) = self.px_timer.take() {
            t.remove();
        }
        let weak = Rc::downgrade(self);
        self.px_timer.replace(Some(glib::timeout_add_local_once(SETTLE, move || {
            if let Some(s) = weak.upgrade() {
                s.px_timer.take();
                s.reported_px.set(px);
                let f = Rc::clone(&s.actions.borrow().picture_px);
                f(px);
            }
        })));
    }

    // ---- Popovers --------------------------------------------------------------------------------

    fn open_panel(self: &Rc<Self>, kind: Kind, anchor: &gtk::Widget) {
        let already = self.open.borrow().as_ref().map(|o| (o.kind, o.popover.clone()));
        if let Some((k, p)) = already {
            p.popdown();
            if k == kind {
                return;
            }
        }
        let m = self.model.borrow().clone();
        let a = self.actions.borrow().clone();
        let panel: Box<dyn Panel> = match kind {
            Kind::Quality => Box::new(QualityPanel::new(&m, &a)),
            Kind::Connection => Box::new(ConnectionPanel::new(&m, &a)),
            Kind::Webcam => Box::new(WebcamPanel::new(&m, &a)),
            Kind::Options => Box::new(OptionsPanel::new(&m, &a)),
            Kind::More => {
                let mut settings = Vec::new();
                // Without the details and their chips the menu leads there.
                if self.arranged.get().is_none_or(|a| a.shape != Shape::Beside) {
                    settings.extend([Kind::Quality, Kind::Connection]);
                }
                if m.mode == StageMode::Camera {
                    settings.push(Kind::Webcam);
                }
                if !m.options.is_empty() {
                    settings.push(Kind::Options);
                }
                let (w1, w2) = (Rc::downgrade(self), Rc::downgrade(self));
                let close = Rc::new(move || {
                    if let Some(p) = w1.upgrade().and_then(|s| s.open.borrow().as_ref().map(|o| o.popover.clone())) {
                        p.popdown();
                    }
                });
                let open = Rc::new(move |k| {
                    if let Some(s) = w2.upgrade() {
                        // After the menu has let go of the pointer.
                        glib::idle_add_local_once(move || s.open(k));
                    }
                });
                Box::new(MoreMenu::new(&m, &a, &self.chrome.as_ref().map_or_else(|| self.rail.overflow(), |c| c.overflow(&m)), &settings, close, open))
            }
        };
        let on_rail = anchor.is_ancestor(&self.bar());
        let position = match self.arranged.get() {
            // From a page: below what was pressed.
            _ if self.chrome.is_some() && !on_rail => gtk::PositionType::Bottom,
            Some(a) if on_rail && a.rail_vertical => {
                // Away from the picture.
                if a.shape == Shape::Immersive { gtk::PositionType::Right } else { gtk::PositionType::Left }
            }
            Some(a) if on_rail || a.shape == Shape::Beside => gtk::PositionType::Top,
            _ => gtk::PositionType::Bottom,
        };
        self.hide.borrow_mut().hold(true, now_ms());
        self.show_rail(true);
        let weak = Rc::downgrade(self);
        let id = Rc::new(Cell::new(None::<glib::WeakRef<gtk::Popover>>));
        let id2 = Rc::clone(&id);
        let o = Open::show(kind, anchor, position, panel, move || {
            let Some(s) = weak.upgrade() else { return };
            let me = id2.take().and_then(|w| w.upgrade());
            let current = s.open.borrow().as_ref().map(|o| o.popover.clone());
            if me.is_some() && me == current {
                s.open.take();
                s.hide.borrow_mut().hold(false, now_ms());
                s.show_rail(true);
                if s.model.borrow().phase == Phase::Live {
                    s.screen.grab_focus();
                }
            }
        });
        id.set(Some(o.popover.downgrade()));
        self.open.replace(Some(o));
    }

    /// The popover that is open, if any (design QA renders it).
    #[cfg(feature = "demo")]
    pub(super) fn open_popover(&self) -> Option<gtk::Popover> {
        self.open.borrow().as_ref().map(|o| o.popover.clone())
    }

    // ---- Input -------------------------------------------------------------------------------------

    /// The stage's own touches: only in the basic view.
    fn live_basic(&self) -> bool {
        let m = self.model.borrow();
        m.phase == Phase::Live && m.is_basic() && self.screen.picture().is_some()
    }

    fn live_camera(&self) -> bool {
        let m = self.model.borrow();
        m.phase == Phase::Live && m.mode == StageMode::Camera
    }

    fn touch(&self, phase: TouchPhase, at: super::input_map::Frac) {
        self.finger.set(matches!(phase, TouchPhase::Down | TouchPhase::Move).then_some(at));
        let f = Rc::clone(&self.actions.borrow().touch);
        f(Touch { phase, at });
    }

    fn lift_all(&self) {
        if let Some(at) = self.finger.get() {
            self.touch(TouchPhase::Cancel, at);
        }
    }

    fn zoom_by(&self, factor: f64, from: f64) {
        let (range, now) = {
            let m = self.model.borrow();
            (m.camera.zoom_range, m.camera.zoom)
        };
        let to = (from * factor).clamp(range.0, range.1.max(range.0));
        if (to - now).abs() > 1e-3 {
            let f = Rc::clone(&self.actions.borrow().zoom);
            f(to);
        }
    }

    fn connect_input(self: &Rc<Self>) {
        let screen = &self.screen;

        // One finger for the basic view: primary button or touch.
        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |g, x, y| {
            let Some(s) = weak.upgrade() else { return };
            s.screen.grab_focus();
            if !s.live_basic() {
                return;
            }
            if let Some(at) = s.screen.map_now().grab(x, y) {
                g.set_state(gtk::EventSequenceState::Claimed);
                s.touch(TouchPhase::Down, at);
            }
        });
        for end in [false, true] {
            let weak = Rc::downgrade(self);
            let f = move |g: &gtk::GestureDrag, dx: f64, dy: f64| {
                let (Some(s), Some((x, y))) = (weak.upgrade(), g.start_point()) else { return };
                let Some(last) = s.finger.get() else { return };
                let at = s.screen.map_now().clamped(x + dx, y + dy).unwrap_or(last);
                if end {
                    s.touch(TouchPhase::Up, at);
                } else if at != last {
                    s.touch(TouchPhase::Move, at);
                }
            };
            if end {
                drag.connect_drag_end(f);
            } else {
                drag.connect_drag_update(f);
            }
        }
        let weak = Rc::downgrade(self);
        drag.connect_cancel(move |_, _| {
            if let Some(s) = weak.upgrade() {
                s.lift_all();
            }
        });
        screen.add_controller(drag);

        // Right click goes back, the middle button goes home, as in the full view.
        for (button, control) in [(gdk::BUTTON_SECONDARY, Control::Back), (gdk::BUTTON_MIDDLE, Control::Home)] {
            let click = gtk::GestureClick::new();
            click.set_button(button);
            let weak = Rc::downgrade(self);
            click.connect_pressed(move |_, _, x, y| {
                let Some(s) = weak.upgrade() else { return };
                let on = s.live_basic() && s.screen.map_now().at(x, y).is_some() && s.model.borrow().enabled(control);
                if on {
                    s.press(control);
                }
            });
            screen.add_controller(click);
        }

        let motion_ctl = gtk::EventControllerMotion::new();
        motion_ctl.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        motion_ctl.connect_motion(move |c, x, y| {
            let Some(s) = weak.upgrade() else { return };
            s.pointer.set((x, y));
            if !s.model.borrow().is_bare() {
                return;
            }
            if let Some(r) = s.arranged.get().and_then(|a| a.rail) {
                let dragging = c.current_event_state().contains(gdk::ModifierType::BUTTON1_MASK);
                let before = s.hide.borrow().hides_in(now_ms());
                s.hide.borrow_mut().pointer(x, y, &r, dragging, now_ms());
                if s.hide.borrow().hides_in(now_ms()) != before {
                    s.show_rail(true);
                }
            }
        });
        for inside in [true, false] {
            let weak = Rc::downgrade(self);
            let f = move || {
                if let Some(s) = weak.upgrade() {
                    if s.inside.replace(inside) != inside && s.pane_style() == Style::Hover {
                        s.show_rail(true);
                    }
                }
            };
            if inside {
                motion_ctl.connect_enter(move |_, _, _| f());
            } else {
                motion_ctl.connect_leave(move |_| f());
            }
        }
        self.view.add_controller(motion_ctl);

        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = Rc::downgrade(self);
        wheel.connect_scroll(move |c, dx, dy| {
            let Some(s) = weak.upgrade() else { return glib::Propagation::Proceed };
            let pixels = c.unit() == gdk::ScrollUnit::Surface;
            if s.live_camera() {
                let step = if pixels { dy / super::input_map::PX_PER_NOTCH } else { dy };
                let from = s.model.borrow().camera.zoom;
                s.zoom_by(1.12f64.powf(-step), from);
                return glib::Propagation::Stop;
            }
            if !s.live_basic() {
                return glib::Propagation::Proceed;
            }
            let (x, y) = s.pointer.get();
            match scroll(&s.screen.map_now(), x, y, dx, dy, pixels) {
                Some(e) => {
                    let f = Rc::clone(&s.actions.borrow().scroll);
                    f(e);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        screen.add_controller(wheel);

        // Pinching the camera picture zooms.
        let zoom = gtk::GestureZoom::new();
        let weak = Rc::downgrade(self);
        zoom.connect_begin(move |_, _| {
            if let Some(s) = weak.upgrade() {
                s.zoom_start.set(s.model.borrow().camera.zoom);
            }
        });
        let weak = Rc::downgrade(self);
        zoom.connect_scale_changed(move |_, scale| {
            if let Some(s) = weak.upgrade().filter(|s| s.live_camera()) {
                s.zoom_by(scale, s.zoom_start.get());
            }
        });
        screen.add_controller(zoom);

        // Typing. Shortcuts win; what is left goes on to `embed::Input` in the full view.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(s) = weak.upgrade() else { return glib::Propagation::Proceed };
            if s.handle_key(key, state) || s.type_key(key, state) {
                return glib::Propagation::Stop;
            }
            let leave = {
                let m = s.model.borrow();
                m.toggles.full_screen && !(m.toggles.keyboard && m.mode == StageMode::Screen && m.phase == Phase::Live)
            };
            if key == gdk::Key::Escape && leave {
                s.press(Control::FullScreen);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        screen.add_controller(keys);

        // The same shortcuts wherever the focus is in this window.
        let global = gtk::ShortcutController::new();
        global.set_scope(gtk::ShortcutScope::Global);
        for (c, _) in SHORTCUTS {
            let weak = Rc::downgrade(self);
            let trigger = move || shortcut(c).and_then(|a| gtk::ShortcutTrigger::parse_string(&a));
            let one = gtk::Shortcut::new(
                trigger(),
                Some(gtk::CallbackAction::new(move |_, _| {
                    let done = weak.upgrade().is_some_and(|s| s.view.is_mapped() && s.shortcut(c));
                    if done { glib::Propagation::Stop } else { glib::Propagation::Proceed }
                })),
            );
            global.add_shortcut(one.clone());
            if let Some(a) = editable(c) {
                let weak = Rc::downgrade(self);
                crate::shortcuts::follow(&self.view, a, move |v, _| {
                    one.set_trigger(trigger());
                    // The tooltips beside the picture name the keys.
                    if let Some(s) = weak.upgrade().filter(|_| v.is_mapped()) {
                        s.follow(false);
                    }
                });
            }
        }
        self.view.add_controller(global);
    }

    /// Sends a key to the phone in the basic view; false when it is not for it.
    fn type_key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        if !self.live_basic() || !self.model.borrow().toggles.keyboard {
            return false;
        }
        let f = Rc::clone(&self.actions.borrow().key);
        f(KeyInput { key, modifiers });
        true
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        for t in [self.hide_timer.take(), self.px_timer.take()].into_iter().flatten() {
            t.remove();
        }
    }
}
