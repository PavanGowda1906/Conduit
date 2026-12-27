//! Now Playing on Home: the whole card is the picture of what plays, with the controls on it. One set of widgets
//! serves both arrangements, across the top and as a tall card at the side (Settings, "Now Playing on Home").
//! The rules live in [`crate::features::player::rules`]. Titles and pictures are shown, never logged or saved.

mod art;
#[cfg(test)]
mod click_tests;
mod draw;
mod output;
pub mod store;

use crate::client::error_text;
use crate::design::icon::{self, sym};
use crate::design::widgets::pixel::{PillButton, Role};
use crate::design::widgets::set_accessible_label;
use crate::features::player::icons::Icon;
use crate::features::player::rules::{self, speed_label, time_text, Change, Item, Playing, Slots};
use crate::features::phone_sound::{Output, View};
use crate::features::player::{clock_ms, PhonePlayer};
use crate::features::Features;
use crate::state::{apply_telemetry, Changes, StateData};
use crate::theme::store::DynamicSource;
use crate::ui::apps::catalog::{self, Catalog};
use crate::ui::home::{adb_available, adb_target, media_app_name, ADB_HINT};
use crate::ui::Ctx;
use adw::prelude::*;
use art::Art;
use conduit_ffi::{MediaAction, MediaInfo, PlayerRating, TelemetryUpdate};
use draw::{Mask, Sleeve};
use gtk::{gdk, glib};
use output::SoundOutputButton;
use serde_json::{Map, Value};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

// MARK: The setting

/// How Home shows Now Playing. The Mac app has the same choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Across,
    Side,
}

impl Style {
    pub const ALL: [Style; 2] = [Style::Across, Style::Side];
    const KEY: &'static str = "conduit.home.playerStyle";

    pub fn title(self) -> &'static str {
        match self {
            Style::Across => "Across the top",
            Style::Side => "Tall, at the side",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Style::Across => "horizontal",
            Style::Side => "vertical",
        }
    }

    fn read(extra: &Map<String, Value>) -> Style {
        let saved = extra.get(Style::KEY).and_then(Value::as_str);
        Style::ALL.into_iter().find(|s| Some(s.id()) == saved).unwrap_or_default()
    }

    pub fn get(ctx: &Ctx) -> Style {
        Style::read(&ctx.settings.borrow().extra)
    }

    pub fn set(self, ctx: &Ctx) {
        if Style::get(ctx) != self {
            ctx.update_settings(|s| {
                s.extra.insert(Style::KEY.into(), self.id().into());
            });
        }
    }
}

/// The card's form: tall or wide, and whether the wide one has room for the words of buttons without an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub tall: bool,
    pub roomy: bool,
}

// MARK: What plays

#[derive(Clone, Debug, PartialEq)]
struct Track {
    package: String,
    title: String,
    line: String,
    playing: bool,
    can_prev: bool,
    can_next: bool,
}

impl Track {
    fn new(m: &MediaInfo) -> Option<Track> {
        let clean = |s: &str| s.trim().to_owned();
        let line: Vec<String> = [&m.artist, &m.album].map(|s| clean(s)).into_iter().filter(|s| !s.is_empty()).collect();
        (m.available && !m.title.trim().is_empty()).then(|| Track {
            package: m.package.clone(),
            title: clean(&m.title),
            line: line.join(" — "),
            playing: m.is_playing,
            can_prev: m.can_prev,
            can_next: m.can_next,
        })
    }

    fn is_same_as(&self, other: &Track) -> bool {
        (&self.package, &self.title, &self.line) == (&other.package, &other.title, &other.line)
    }
}

/// A picture is decoded once.
fn fingerprint(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ bytes.len() as u64;
    for b in bytes {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    h | 1
}

// MARK: Buttons

const ITEM: i32 = 38;

/// What a button of the playing app shows.
#[derive(Clone, PartialEq)]
enum Face {
    Symbol(&'static str, bool),
    Image(gdk::Texture),
    Word(String),
    Blank,
}

impl Face {
    fn widget(&self) -> gtk::Widget {
        match self {
            Face::Symbol(name, filled) => icon::icon(name, 20, *filled),
            Face::Image(t) => Mask::new(t, 20).upcast(),
            Face::Word(w) => gtk::Label::new(Some(w)).upcast(),
            Face::Blank => gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast(),
        }
    }
}

struct ItemButton {
    id: String,
    /// A button, or a menu button for the speed.
    widget: gtk::Widget,
    face: RefCell<Option<Face>>,
}

impl ItemButton {
    fn show(&self, face: Face, label: &str, on: bool) {
        if self.face.borrow().as_ref() != Some(&face) {
            let child = face.widget();
            if let Some(b) = self.widget.downcast_ref::<gtk::Button>() {
                b.set_child(Some(&child));
            } else if let Some(b) = self.widget.downcast_ref::<gtk::MenuButton>() {
                b.set_child(Some(&child));
            }
            toggle_class(&self.widget, "np-word", matches!(face, Face::Word(_)));
            toggle_class(&self.widget, "np-letter", matches!(&face, Face::Word(w) if w.chars().count() == 1));
            self.face.replace(Some(face));
        }
        toggle_class(&self.widget, "np-on", on);
        if self.widget.tooltip_text().as_deref() != Some(label) {
            set_accessible_label(&self.widget, label, true);
        }
    }
}

fn toggle_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

fn round(symbol: &str, label: &str, px: i32, side: i32, classes: &[&str]) -> (gtk::Button, gtk::Widget) {
    let b = gtk::Button::new();
    let i = icon::icon(symbol, px, true);
    b.set_child(Some(&i));
    b.set_size_request(side, side);
    b.set_valign(gtk::Align::Center);
    b.add_css_class("np-btn");
    for c in classes {
        b.add_css_class(c);
    }
    set_accessible_label(&b, label, true);
    (b, i)
}

fn chip(children: &[&gtk::Widget]) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.add_css_class("np-chip");
    b.set_valign(gtk::Align::Center);
    for c in children {
        b.append(*c);
    }
    b
}

fn line_label(classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(None);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A slider the page can be scrolled over: the wheel would change it by accident.
fn slider(max: f64, step: f64, label: &str) -> gtk::Scale {
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, max, step);
    s.set_draw_value(false);
    s.set_valign(gtk::Align::Center);
    s.add_css_class("np-scale");
    let wheels = s.observe_controllers();
    let found: Vec<gtk::EventController> = (0..wheels.n_items())
        .filter_map(|i| wheels.item(i).and_downcast::<gtk::EventControllerScroll>().map(Cast::upcast))
        .collect();
    for c in found {
        s.remove_controller(&c);
    }
    set_accessible_label(&s, label, false);
    s
}

// MARK: The card

/// Where the pointer holds the time line, and in which track it began.
struct Drag {
    title: String,
}

pub struct NowPlaying {
    ctx: Ctx,
    f: Rc<Features>,
    demo: bool,
    /// The host Home puts into its layout: a glass card without padding.
    pub root: gtk::Box,
    empty: gtk::Box,
    empty_text: gtk::Label,
    /// "Open Settings", while the phone does not let Conduit see what plays.
    empty_fix: gtk::Button,
    /// One on the card, one in the slim line.
    outputs: [Rc<SoundOutputButton>; 2],
    sleeve: Sleeve,
    app: gtk::Label,
    paused: gtk::Box,
    /// When the pause began that shows, or is about to: every song change passes through a short one.
    paused_at: Cell<Option<Instant>>,
    volume: gtk::Box,
    volume_icon: gtk::Widget,
    mute: gtk::Button,
    volume_scale: gtk::Scale,
    /// Before there was a volume to read: one step up or down over adb.
    steps: gtk::Box,
    steps_label: gtk::Label,
    title: gtk::Label,
    line: gtk::Label,
    timeline: gtk::Box,
    elapsed: gtk::Label,
    scale: gtk::Scale,
    total: gtk::Label,
    controls: gtk::Box,
    left: gtk::Box,
    prev: gtk::Button,
    play: gtk::Button,
    play_icon: gtk::Widget,
    next: gtk::Button,
    right: gtk::Box,
    /// The wide card's second group.
    beside: gtk::Box,
    /// The tall card's second line.
    below: gtk::Box,
    items: RefCell<Vec<ItemButton>>,
    /// What the buttons were last made for.
    made_for: RefCell<Option<(Shape, [Vec<String>; 4])>>,
    shape: Cell<Shape>,
    height: Cell<Option<i32>>,
    shown: RefCell<Option<Track>>,
    drag: RefCell<Option<Drag>>,
    /// The play state the user asked for, until the phone confirms it.
    pending_play: Cell<Option<(bool, i64)>>,
    /// Before muting.
    loud: Cell<u16>,
    /// The phone's app list, from the first track on.
    apps: OnceCell<Rc<Catalog>>,
    tick: Cell<Option<glib::SourceId>>,
}

/// How long a click on play may wait for the phone to agree.
const PLAY_PATIENCE: i64 = 4_000;
/// How long a pause lasts before the card says so.
const PAUSE_LASTS: Duration = Duration::from_millis(1_500);

impl NowPlaying {
    pub fn new(ctx: &Ctx, f: &Rc<Features>) -> Rc<NowPlaying> {
        install_css();
        let row = |gap| gtk::Box::new(gtk::Orientation::Horizontal, gap);
        let col = |gap| gtk::Box::new(gtk::Orientation::Vertical, gap);

        // ---- Nothing plays: one slim line ----
        let empty = row(14);
        empty.add_css_class("np-empty");
        empty.append(&crate::design::widgets::pixel::circle(sym::MUSIC, 40, 20, false).0);
        let words = col(2);
        words.set_valign(gtk::Align::Center);
        words.append(&crate::design::widgets::text("Nothing playing", &["cg-row-title", "cg-ink"]));
        let empty_text = crate::design::widgets::text("", &["cg-caption", "cg-ink-muted"]);
        empty_text.set_wrap(true);
        empty_text.set_hexpand(true);
        words.append(&empty_text);
        empty.append(&words);
        let empty_fix = PillButton::new("", "Open Settings", Role::Surface).button;
        {
            let ctx = ctx.clone();
            empty_fix.connect_clicked(move |_| crate::ui::settings::show_category(&ctx, "permissions"));
        }
        empty.append(&empty_fix);
        let outputs = [(); 2].map(|()| SoundOutputButton::new(ctx, &f.phone_sound));
        empty.append(&outputs[1].button);

        // ---- What it plays from, and how loud ----
        let app = line_label(&[]);
        app.set_max_width_chars(22);
        let app_chip = chip(&[&icon::icon(sym::MUSIC, 15, true), app.upcast_ref()]);
        let paused = chip(&[gtk::Label::new(Some("Paused")).upcast_ref()]);
        let (mute, volume_icon) = round(sym::VOLUME_UP, "Mute", 17, 28, &["np-flat"]);
        let volume_scale = slider(1.0, 1.0, "Phone volume");
        volume_scale.set_size_request(104, -1);
        let volume = chip(&[mute.upcast_ref(), volume_scale.upcast_ref()]);
        volume.add_css_class("np-tight");
        let (down, _) = round(sym::VOLUME_DOWN, "Phone volume down", 17, 28, &["np-flat"]);
        let steps_label = gtk::Label::new(None);
        steps_label.set_width_chars(5);
        let (up, _) = round(sym::VOLUME_UP, "Phone volume up", 17, 28, &["np-flat"]);
        let steps = chip(&[down.upcast_ref(), steps_label.upcast_ref(), up.upcast_ref()]);
        steps.add_css_class("np-tight");
        let chips = row(8);
        let gap = row(0);
        gap.set_hexpand(true);
        for w in [&app_chip, &gap, &paused, &volume, &steps] {
            chips.append(w);
        }
        chips.insert_child_after(&outputs[0].button, Some(&app_chip));

        // ---- Title, time, controls ----
        let title = line_label(&["np-title"]);
        let line = line_label(&["np-line"]);
        let time = || {
            let l = gtk::Label::new(None);
            l.add_css_class("np-time");
            l.add_css_class("numeric");
            l
        };
        let (elapsed, total) = (time(), time());
        let scale = slider(1.0, 0.01, "Position");
        scale.set_hexpand(true);
        let timeline = row(10);
        timeline.append(&elapsed);
        timeline.append(&scale);
        timeline.append(&total);
        let (prev, _) = round(sym::PREVIOUS, "Previous track", 24, 44, &[]);
        let (play, play_icon) = round(sym::PLAY, "Play", 30, 60, &["np-play"]);
        let (next, _) = round(sym::NEXT, "Next track", 24, 44, &[]);
        let (left, right, beside) = (row(0), row(0), row(8));
        beside.set_valign(gtk::Align::Center);
        beside.add_css_class("np-beside");
        let controls = row(12);
        for w in [left.upcast_ref::<gtk::Widget>(), prev.upcast_ref(), play.upcast_ref(), next.upcast_ref(), right.upcast_ref(), beside.upcast_ref()] {
            controls.append(w);
        }
        let below = row(10);
        below.set_halign(gtk::Align::Center);
        let text = col(0);
        line.set_margin_top(4);
        timeline.set_margin_top(12);
        controls.set_margin_top(12);
        below.set_margin_top(12);
        for w in [title.upcast_ref::<gtk::Widget>(), line.upcast_ref(), timeline.upcast_ref(), controls.upcast_ref(), below.upcast_ref()] {
            text.append(w);
        }

        let content = col(0);
        content.add_css_class("np-content");
        let space = col(0);
        space.set_vexpand(true);
        space.set_size_request(-1, 12);
        content.append(&chips);
        content.append(&space);
        content.append(&text);
        let sleeve = Sleeve::new(&content, &text);
        sleeve.set_hexpand(true);
        set_accessible_label(&sleeve, "Now Playing", false);

        let root = col(0);
        root.add_css_class("hm-card");
        root.add_css_class("np-host");
        root.append(&empty);
        root.append(&sleeve);

        let card = Rc::new(NowPlaying {
            ctx: ctx.clone(),
            f: Rc::clone(f),
            demo: crate::design::demo::enabled(),
            root,
            empty,
            empty_text,
            empty_fix,
            outputs,
            sleeve,
            app,
            paused,
            paused_at: Cell::new(None),
            volume,
            volume_icon,
            mute,
            volume_scale,
            steps,
            steps_label,
            title,
            line,
            timeline,
            elapsed,
            scale,
            total,
            controls,
            left,
            prev,
            play,
            play_icon,
            next,
            right,
            beside,
            below,
            items: RefCell::default(),
            made_for: RefCell::default(),
            shape: Cell::new(Shape { tall: false, roomy: true }),
            height: Cell::new(None),
            shown: RefCell::default(),
            drag: RefCell::default(),
            pending_play: Cell::default(),
            loud: Cell::new(0),
            apps: OnceCell::new(),
            tick: Cell::default(),
        });
        card.lay_out();
        card.wire(&down, &up);
        card.sleeve.set_art(f.art.art());
        let weak = Rc::downgrade(&card);
        f.art.connect(move || {
            if let Some(c) = weak.upgrade() {
                c.sleeve.set_art(c.f.art.art());
            }
        });
        card
    }

    fn player(&self) -> &Rc<PhonePlayer> {
        &self.f.player
    }

    fn wire(self: &Rc<Self>, down: &gtk::Button, up: &gtk::Button) {
        let on = |b: &gtk::Button, f: fn(&Rc<NowPlaying>)| {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    f(&c);
                }
            });
        };
        on(&self.play, |c| c.toggle_play());
        on(&self.prev, |c| c.command(MediaAction::Prev));
        on(&self.next, |c| c.command(MediaAction::Next));
        on(down, |c| c.step_volume(false));
        on(up, |c| c.step_volume(true));
        on(&self.mute, |c| c.toggle_mute());

        let weak = Rc::downgrade(self);
        self.volume_scale.connect_change_value(move |_, _, v| {
            if let Some(c) = weak.upgrade() {
                c.set_volume(v);
            }
            // The level the phone is asked for is shown at once, in whole steps.
            glib::Propagation::Stop
        });

        // A press holds the line still; the release seeks once. The range's own gestures claim the press, so this
        // listens before them and takes nothing away.
        let press = gtk::EventControllerLegacy::new();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        press.connect_event(move |_, ev| {
            if let Some(c) = weak.upgrade() {
                match ev.event_type() {
                    gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => c.grab(),
                    gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd => c.let_go(),
                    gdk::EventType::TouchCancel | gdk::EventType::GrabBroken => {
                        c.drag.replace(None);
                        c.show_time();
                    }
                    _ => {}
                }
            }
            glib::Propagation::Proceed
        });
        self.scale.add_controller(press);
        let weak = Rc::downgrade(self);
        self.scale.connect_change_value(move |_, how, v| {
            let Some(c) = weak.upgrade() else { return glib::Propagation::Stop };
            if c.drag.borrow().is_some() {
                c.show_elapsed(v.clamp(0.0, 1.0));
                return glib::Propagation::Proceed;
            }
            use gtk::ScrollType as S;
            match how {
                S::StepBackward | S::PageBackward | S::StepLeft | S::PageLeft | S::StepDown | S::PageDown => c.player().skip(-10),
                S::StepForward | S::PageForward | S::StepRight | S::PageRight | S::StepUp | S::PageUp => c.player().skip(10),
                S::Start => c.player().change(Change::Seek(0)),
                _ => {}
            }
            glib::Propagation::Stop
        });

        let weak = Rc::downgrade(self);
        self.player().changed.add(move || {
            if let Some(c) = weak.upgrade() {
                c.render();
            }
        });
        let weak = Rc::downgrade(self);
        self.f.phone_sound.changed.add(move || {
            if let Some(c) = weak.upgrade() {
                c.outputs.iter().for_each(|o| o.render());
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_map(move |_| {
            if let Some(c) = weak.upgrade() {
                c.show_time();
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_unmap(move |_| {
            if let Some(c) = weak.upgrade() {
                c.stop_clock();
            }
        });
        if self.demo {
            self.sample_picture();
        }
    }

    // MARK: Form

    pub fn set_shape(self: &Rc<Self>, shape: Shape) {
        if self.shape.replace(shape) != shape {
            self.lay_out();
            self.render();
        }
    }

    /// How high the card stands; `None`: what its form needs.
    pub fn set_height(&self, height: Option<i32>) {
        if self.height.replace(height) != height {
            self.apply_height();
        }
    }

    fn apply_height(&self) {
        let own = if self.shape.get().tall { 432 } else { 238 };
        self.sleeve.set_size_request(-1, self.height.get().unwrap_or(own));
    }

    pub fn has_media(&self) -> bool {
        self.shown.borrow().is_some()
    }

    fn lay_out(&self) {
        let tall = self.shape.get().tall;
        toggle_class(&self.root, "np-tall", tall);
        self.sleeve.set_tall(tall);
        self.apply_height();
        self.title.set_wrap(tall);
        self.title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        self.title.set_lines(if tall { 3 } else { 1 });
        // Keeps a long title out of the part of the wide card where the fade eases off.
        self.title.set_halign(if tall { gtk::Align::Fill } else { gtk::Align::Start });
        self.title.set_max_width_chars(if tall { 20 } else { 44 });
        self.line.set_max_width_chars(if tall { 30 } else { 60 });
        self.app.set_max_width_chars(if tall { 14 } else { 22 });
        self.controls.set_halign(if tall { gtk::Align::Center } else { gtk::Align::Fill });
        self.volume_scale.set_size_request(if tall { 84 } else { 104 }, -1);
    }

    // MARK: Content

    fn track(&self, d: &StateData) -> Option<Track> {
        let t = d.telemetry.as_ref().filter(|_| d.is_active())?;
        Track::new(&t.media)
    }

    fn sample() -> Track {
        Track {
            package: crate::design::demo::PLAYER_PACKAGE.into(),
            title: "Night Drive".into(),
            line: "Sample Artist — Late Hours".into(),
            playing: true,
            can_prev: true,
            can_next: true,
        }
    }

    /// Shows what the state says now. Returns whether something plays.
    pub fn render(self: &Rc<Self>) -> bool {
        let track = if self.demo {
            (!DEMO_SILENT.get()).then(NowPlaying::sample)
        } else {
            self.ctx.state.with(|d| self.track(d))
        };
        let live = self.demo || self.ctx.state.with(StateData::is_active);
        self.empty.set_visible(track.is_none());
        self.sleeve.set_visible(track.is_some());
        self.shown.replace(track.clone());
        let Some(t) = track else {
            self.drag.replace(None);
            self.stop_clock();
            let blocked = live && self.access_is_off();
            self.empty_fix.set_visible(blocked);
            self.empty_text.set_text(if blocked {
                "Notification access is off on the phone."
            } else if live {
                "Play something on your phone and it appears here."
            } else {
                "Connect your phone to control its music and videos."
            });
            return false;
        };
        let player = self.player().playing(&t.package);

        set_text(&self.app, &self.app_name(&t.package));
        set_text(&self.title, &t.title);
        self.title.set_tooltip_text(Some(&t.title));
        set_text(&self.line, &t.line);
        self.line.set_visible(!t.line.is_empty());
        let playing = self.shown_playing(t.playing);
        icon::set_symbol(&self.play_icon, if playing { sym::PAUSE } else { sym::PLAY });
        let word = if playing { "Pause" } else { "Play" };
        if self.play.tooltip_text().as_deref() != Some(word) {
            set_accessible_label(&self.play, word, true);
        }
        self.prev.set_sensitive(t.can_prev);
        self.next.set_sensitive(t.can_next);

        let shape = self.shape.get();
        let max = player.as_ref().map_or(0, |p| p.info.volume_max);
        // The narrow card has no room for both; its play button says the same.
        self.paused.set_visible(self.pause_lasts(playing) && (!shape.tall || max == 0));
        self.volume.set_visible(max > 0);
        self.steps.set_visible(max == 0 && !self.demo && adb_available(&self.ctx));
        if let Some(p) = player.as_ref().filter(|_| max > 0) {
            let level = p.info.volume.min(max);
            self.volume_scale.set_range(0.0, max.into());
            self.volume_scale.set_value(level.into());
            icon::set_symbol(&self.volume_icon, if level == 0 { sym::VOLUME_OFF } else { sym::VOLUME_UP });
            let word = if level == 0 { "Unmute" } else { "Mute" };
            if self.mute.tooltip_text().as_deref() != Some(word) {
                set_accessible_label(&self.mute, word, true);
            }
        }
        self.show_items(player.as_ref(), shape);
        self.show_time();
        true
    }

    /// Media is read through the phone's notification access.
    fn access_is_off(&self) -> bool {
        if self.demo {
            return DEMO_NO_ACCESS.get();
        }
        let granted = self.ctx.state.with(|d| d.permissions.map(|p| p.notification_listener_granted));
        access_is_off(self.f.notifications.listener_bound(), granted)
    }

    fn app_name(self: &Rc<Self>, package: &str) -> String {
        if self.demo {
            return "Music · sample".into();
        }
        let apps = self.apps.get_or_init(|| {
            let apps = catalog::shared(&self.ctx);
            let weak = Rc::downgrade(self);
            apps.changed.add(move || {
                let Some(c) = weak.upgrade() else { return };
                let package = c.shown.borrow().as_ref().map(|t| t.package.clone());
                if let Some(p) = package {
                    set_text(&c.app, &c.app_name(&p));
                }
            });
            apps
        });
        media_app_name(apps.app(package).as_ref().map(|a| a.label.as_str())).to_owned()
    }

    // MARK: Time

    fn playing(&self) -> Option<Playing> {
        let package = self.shown.borrow().as_ref().map(|t| t.package.clone())?;
        self.player().playing(&package)
    }

    fn show_time(self: &Rc<Self>) {
        self.stop_clock();
        let now = clock_ms();
        // Only a phone app without player controls has no line at all.
        let Some(p) = self.playing() else {
            return self.timeline.set_visible(false);
        };
        // A live stream has no length: its time runs beside a line that stands still.
        let fraction = p.fraction(now);
        if fraction.is_none() {
            self.drag.replace(None);
        }
        self.timeline.set_visible(true);
        self.total.set_visible(fraction.is_some());
        set_text(&self.total, &time_text(p.info.duration_ms));
        self.scale.set_sensitive(p.info.can_seek && fraction.is_some());
        toggle_class(&self.timeline, "np-endless", fraction.is_none());
        if self.drag.borrow().is_none() {
            self.scale.set_value(fraction.unwrap_or(0.0));
            set_text(&self.elapsed, &time_text(p.position(now)));
        }
        // Test pictures: a display nobody watches draws once a second, and each tick would leave it unfinished.
        if !self.root.is_mapped() || crate::design::snapshot::dir().is_some() {
            return;
        }
        if let Some(wait) = p.next_second_in(now) {
            let weak = Rc::downgrade(self);
            self.tick.set(Some(glib::timeout_add_local_once(Duration::from_millis(wait), move || {
                if let Some(c) = weak.upgrade() {
                    c.tick.set(None);
                    c.show_time();
                }
            })));
        }
    }

    fn stop_clock(&self) {
        if let Some(t) = self.tick.take() {
            t.remove();
        }
    }

    fn show_elapsed(&self, fraction: f64) {
        if let Some(p) = self.playing() {
            set_text(&self.elapsed, &time_text((p.info.duration_ms as f64 * fraction) as i64));
        }
    }

    fn grab(&self) {
        let title = self.shown.borrow().as_ref().map(|t| t.title.clone());
        if let Some(title) = title.filter(|_| self.scale.is_sensitive()) {
            self.drag.replace(Some(Drag { title }));
        }
    }

    /// Seeks, unless another track began meanwhile: the place meant the old one.
    fn let_go(self: &Rc<Self>) {
        let Some(drag) = self.drag.take() else { return };
        let same = self.shown.borrow().as_ref().is_some_and(|t| t.title == drag.title);
        match self.playing().filter(|_| same) {
            Some(p) => self.player().change(Change::Seek((p.info.duration_ms as f64 * self.scale.value()) as i64)),
            None => self.show_time(),
        }
    }

    // MARK: The playing app's own buttons

    fn show_items(self: &Rc<Self>, player: Option<&Playing>, shape: Shape) {
        let slots = Slots::new(player.map(|p| &p.info), shape.tall);
        let ids = |v: &[Item]| v.iter().map(Item::id).collect::<Vec<_>>();
        let left: Vec<Item> = slots.left.into_iter().collect();
        let right: Vec<Item> = slots.right.into_iter().collect();
        let key = (shape, [ids(&left), ids(&right), ids(&slots.row), ids(&slots.menu)]);
        // Made anew only when others are there: a click keeps the keyboard's place.
        if self.made_for.borrow().as_ref() != Some(&key) {
            for b in [&self.left, &self.right, &self.beside, &self.below] {
                while let Some(c) = b.first_child() {
                    b.remove(&c);
                }
            }
            let mut made = Vec::new();
            let row = if shape.tall { &self.below } else { &self.beside };
            for (into, items) in [(&self.left, &left), (&self.right, &right), (row, &slots.row)] {
                for i in items {
                    let b = self.make(i);
                    into.append(&b.widget);
                    made.push(b);
                }
            }
            if !slots.menu.is_empty() {
                let b = gtk::MenuButton::new();
                b.set_child(Some(&icon::icon(sym::MORE_ACROSS, 20, true)));
                style_item(&b);
                set_accessible_label(&b, "More", true);
                let pop = gtk::Popover::new();
                pop.set_child(Some(&self.menu(&slots.menu)));
                b.set_popover(Some(&pop));
                row.append(&b);
            }
            self.left.set_visible(!left.is_empty());
            self.right.set_visible(!right.is_empty());
            self.beside.set_visible(!shape.tall && !slots.row.is_empty());
            self.below.set_visible(shape.tall && !slots.row.is_empty());
            self.items.replace(made);
            self.made_for.replace(Some(key));
        }
        let Some(p) = player else { return };
        for i in left.iter().chain(&right).chain(&slots.row) {
            let id = i.id();
            if let Some(b) = self.items.borrow().iter().find(|b| b.id == id) {
                let (face, label, on) = self.look(i, p, shape);
                b.show(face, &label, on);
            }
        }
    }

    fn look(&self, item: &Item, p: &Playing, shape: Shape) -> (Face, String, bool) {
        let liked = p.info.rating == PlayerRating::Up;
        let like = if liked { "Remove like" } else { "Like" };
        match item {
            Item::Back => (Face::Symbol(sym::REPLAY_10, true), "Back 10 seconds".into(), false),
            Item::Forward => (Face::Symbol(sym::FORWARD_10, true), "Forward 10 seconds".into(), false),
            Item::Speed => (Face::Word(speed_label(p.info.speed_milli)), "Speed".into(), p.info.speed_milli != 1000),
            Item::Heart => (Face::Symbol(sym::FAVORITE, liked), like.into(), liked),
            Item::ThumbUp => (Face::Symbol(sym::THUMB_UP, liked), like.into(), liked),
            Item::ThumbDown => {
                let on = p.info.rating == PlayerRating::Down;
                (Face::Symbol(sym::THUMB_DOWN, on), if on { "Remove dislike" } else { "Dislike" }.into(), on)
            }
            Item::Own(b) => {
                let face = match self.player().icons.get(&p.info.package, b) {
                    Icon::Image(t) => Face::Image(t),
                    Icon::Coming => Face::Blank,
                    Icon::Missing if shape.roomy && !shape.tall => Face::Word(b.label.chars().take(14).collect()),
                    Icon::Missing => Face::Word(b.label.chars().take(1).flat_map(char::to_uppercase).collect()),
                };
                (face, b.label.clone(), false)
            }
        }
    }

    fn make(self: &Rc<Self>, item: &Item) -> ItemButton {
        let widget: gtk::Widget = if *item == Item::Speed {
            let b = gtk::MenuButton::new();
            let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let pop = gtk::Popover::new();
            for milli in rules::SPEEDS {
                let choice = menu_row(&speed_label(milli));
                let (weak, over) = (Rc::downgrade(self), pop.downgrade());
                choice.connect_clicked(move |_| {
                    if let Some(p) = over.upgrade() {
                        p.popdown();
                    }
                    if let Some(c) = weak.upgrade() {
                        c.player().change(Change::Speed(milli));
                    }
                });
                list.append(&choice);
            }
            pop.set_child(Some(&list));
            b.set_popover(Some(&pop));
            b.upcast()
        } else {
            let b = gtk::Button::new();
            let (weak, id) = (Rc::downgrade(self), item.id());
            b.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.press(&id);
                }
            });
            b.upcast()
        };
        style_item(&widget);
        ItemButton { id: item.id(), widget, face: RefCell::default() }
    }

    fn menu(self: &Rc<Self>, items: &[Item]) -> gtk::Box {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for i in items {
            // Skips, ratings and the speed always have a place in the line.
            let Item::Own(b) = i else { continue };
            let row = menu_row(&b.label);
            let (weak, id) = (Rc::downgrade(self), i.id());
            row.connect_clicked(move |row| {
                if let Some(p) = row.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
                    p.popdown();
                }
                if let Some(c) = weak.upgrade() {
                    c.press(&id);
                }
            });
            list.append(&row);
        }
        list
    }

    /// The button may have a new label and icon since it was made: what it does is looked up now.
    fn press(self: &Rc<Self>, id: &str) {
        let Some(p) = self.playing() else { return };
        let slots = Slots::new(Some(&p.info), self.shape.get().tall);
        let all = slots.left.iter().chain(&slots.right).chain(&slots.row).chain(&slots.menu);
        let Some(item) = all.into_iter().find(|i| i.id() == id) else { return };
        let rate = |to: PlayerRating| Change::Rate(if p.info.rating == to { PlayerRating::None } else { to });
        match item {
            Item::Back => self.player().skip(-10),
            Item::Forward => self.player().skip(10),
            Item::Heart | Item::ThumbUp => self.player().change(rate(PlayerRating::Up)),
            Item::ThumbDown => self.player().change(rate(PlayerRating::Down)),
            Item::Own(b) => self.player().press(b),
            Item::Speed => {}
        }
    }

    // MARK: Play, previous, next

    /// Another phone, or none: nothing asked of the last one counts.
    pub fn forget(&self) {
        self.pending_play.set(None);
        self.steps_label.set_text("");
    }

    fn toggle_play(self: &Rc<Self>) {
        let Some(playing) = self.shown.borrow().as_ref().map(|t| t.playing) else { return };
        let want = !self.shown_playing(playing);
        self.pending_play.set(Some((want, clock_ms())));
        self.render();
        self.command(if want { MediaAction::Play } else { MediaAction::Pause });
    }

    /// "Paused" is for a pause that lasts, not for the one between two songs.
    fn pause_lasts(self: &Rc<Self>, playing: bool) -> bool {
        if playing {
            self.paused_at.set(None);
            return false;
        }
        if let Some(at) = self.paused_at.get() {
            return self.demo || at.elapsed() + Duration::from_millis(20) >= PAUSE_LASTS;
        }
        self.paused_at.set(Some(Instant::now()));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(PAUSE_LASTS, move || {
            if let Some(card) = weak.upgrade().filter(|c| c.paused_at.get().is_some()) {
                card.render();
            }
        });
        self.demo
    }

    /// The click wins until the phone agrees, for some seconds at most.
    fn shown_playing(&self, reported: bool) -> bool {
        match self.pending_play.get() {
            Some((want, at)) if want != reported && (self.demo || clock_ms() - at < PLAY_PATIENCE) => want,
            _ => {
                self.pending_play.set(None);
                reported
            }
        }
    }

    fn command(self: &Rc<Self>, action: MediaAction) {
        if self.demo {
            return;
        }
        #[cfg(test)]
        if self.player().note(format!("{action:?}")) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.media_control(action).await },
            move |r| {
                let Some(c) = weak.upgrade() else { return };
                match r {
                    Ok(()) => c.ask_again(matches!(action, MediaAction::Next | MediaAction::Prev)),
                    Err(e) => {
                        c.pending_play.set(None);
                        c.ctx.toast(&format!("Media control didn't reach the phone: {}", error_text(&e)));
                        c.render();
                    }
                }
            },
        );
    }

    /// Asks for the media state shortly after a command, in case no push follows (some players report late).
    /// A phone app with player controls sends the full-size picture itself; asking would bring the small one.
    fn ask_again(self: &Rc<Self>, new_track: bool) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(900), move || {
            let Some(c) = weak.upgrade() else { return };
            let picture = new_track && !c.player().is_supported();
            let weak = Rc::downgrade(&c);
            c.ctx.hub.call(
                move |client| async move { client.get_telemetry(picture).await },
                move |r| {
                    if let (Some(c), Ok(t)) = (weak.upgrade(), r) {
                        let media = t.media;
                        c.ctx.state.update(Changes::TELEMETRY, move |d| {
                            apply_telemetry(&mut d.telemetry, &mut d.telemetry_stale, TelemetryUpdate::Media { media });
                        });
                    }
                },
            );
        });
    }

    // MARK: Volume

    fn set_volume(&self, value: f64) {
        let Some(p) = self.playing() else { return };
        let level = value.round().clamp(0.0, p.info.volume_max.into()) as u16;
        if level != p.info.volume {
            self.player().change(Change::Volume(level));
        }
    }

    fn toggle_mute(&self) {
        let Some(p) = self.playing() else { return };
        let level = if p.info.volume > 0 {
            self.loud.set(p.info.volume);
            0
        } else {
            match self.loud.get() {
                0 => p.info.volume_max.div_ceil(3),
                was => was.min(p.info.volume_max),
            }
        };
        self.player().change(Change::Volume(level));
    }

    fn step_volume(self: &Rc<Self>, up: bool) {
        let Some((_, q, serial)) = adb_target(&self.ctx, true) else {
            return self.ctx.toast(ADB_HINT);
        };
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async move {
                q.volume(&serial, up).await?;
                q.media_volume(&serial).await
            },
            move |r| {
                let Some(c) = weak.upgrade() else { return };
                match r {
                    Ok(Some(v)) => c.steps_label.set_text(&format!("{}/{}", v.level, v.max)),
                    Ok(None) => {}
                    Err(e) => c.ctx.toast(&format!("Volume didn't reach the phone: {}", crate::scrcpy_ui::tasks::error_text(&e))),
                }
            },
        );
    }

    // MARK: Sample pictures

    /// The open picker as a part of the page: a real menu has a surface of its own, which pictures don't get.
    fn sample_picker(&self) {
        let sample = self.outputs[0].sample.get();
        self.take_sample_picker();
        for o in &self.outputs {
            o.sample.set(sample);
            o.render();
        }
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("np-out-sample");
        frame.set_widget_name("np-out-sample");
        frame.set_halign(gtk::Align::Start);
        frame.append(&self.outputs[0].picker());
        self.root.append(&frame);
    }

    fn take_sample_picker(&self) {
        if let Some(old) = self.root.last_child().filter(|w| w.widget_name() == "np-out-sample") {
            self.root.remove(&old);
        }
        for o in &self.outputs {
            o.sample.set(None);
            o.render();
        }
    }

    fn sample_picture(self: &Rc<Self>) {
        let scene = crate::design::backdrop::procedural_scene(600, 600, 0.58, true, 11);
        self.f.art.show_sample(Art::new(&scene));
        use crate::design::snapshot::scene as state;
        let page = crate::ui::Section::Home;
        let style = |c: &NowPlaying, s: Style| s.set(&c.ctx);
        let weak = Rc::downgrade(self);
        let run = move |f: &dyn Fn(&Rc<NowPlaying>)| {
            if let Some(c) = weak.upgrade() {
                f(&c);
            }
        };
        let (a, b, c, d) = (run.clone(), run.clone(), run.clone(), run.clone());
        let e = run.clone();
        state(page, "no-access", move || {
            e(&|c| {
                DEMO_SILENT.set(true);
                DEMO_NO_ACCESS.set(true);
                c.render();
            })
        });
        for (name, output, carried, available) in [
            ("sound-phone", Output::Phone, false, false),
            ("sound-here", Output::Computer, true, true),
        ] {
            let run = run.clone();
            state(page, name, move || {
                run(&|c| {
                    DEMO_SILENT.set(false);
                    DEMO_NO_ACCESS.set(false);
                    c.outputs.iter().for_each(|o| {
                        o.sample.set(Some(View { output, carried, available }));
                    });
                    c.sample_picker();
                    c.render();
                })
            });
        }
        state(page, "side", move || {
            a(&|c| {
                c.take_sample_picker();
                style(c, Style::Side);
            })
        });
        state(page, "side-silent", move || {
            b(&|c| {
                DEMO_SILENT.set(true);
                style(c, Style::Across);
                style(c, Style::Side);
            })
        });
        state(page, "no-picture", move || {
            c(&|c| {
                DEMO_SILENT.set(false);
                c.sleeve.set_art(None);
                style(c, Style::Across);
            })
        });
        // The theme and the whole window follow the picture.
        state(page, "colors", move || {
            if let Some(t) = crate::theme::store() {
                t.set_dynamic_source(DynamicSource::NowPlaying);
            }
        });
        state(page, "again", move || {
            d(&|c| {
                let scene = crate::design::backdrop::procedural_scene(600, 338, 0.08, false, 3);
                c.f.art.show_sample(Art::new(&scene));
                c.render();
            })
        });
    }
}

thread_local! {
    /// Sample content only: nothing plays.
    static DEMO_SILENT: Cell<bool> = const { Cell::new(false) };
    /// Sample content only: the phone's notification access is off.
    static DEMO_NO_ACCESS: Cell<bool> = const { Cell::new(false) };
}

/// The phone said its notification access is off, and nothing says it works all the same.
fn access_is_off(listener_bound: Option<bool>, granted: Option<bool>) -> bool {
    listener_bound != Some(true) && granted == Some(false)
}

fn set_text(l: &gtk::Label, text: &str) {
    if l.text() != text {
        l.set_text(text);
    }
}

fn style_item(w: &impl IsA<gtk::Widget>) {
    w.set_size_request(ITEM, ITEM);
    w.set_valign(gtk::Align::Center);
    w.add_css_class("np-btn");
    w.add_css_class("np-item");
}

fn menu_row(text: &str) -> gtk::Button {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    let b = gtk::Button::new();
    b.set_child(Some(&l));
    b.add_css_class("flat");
    b
}

/// Without a picture the card wears the theme's colours; on one it is white on dark chips.
const CSS: &str = r"
.hm-card.np-host { padding: 0; }
.np-empty { padding: 12px 14px; min-height: 40px; }
sleeve { border-radius: 24px; color: @cg_ink; }
sleeve.np-art { color: white; }
.np-content { padding: 18px 24px; }
.np-tall .np-content { padding: 18px 20px; }
.np-title { font-size: 28px; font-weight: 700; letter-spacing: -0.4px; }
.np-tall .np-title { font-size: 24px; letter-spacing: -0.3px; }
.np-line { font-size: 14px; opacity: 0.82; }
.np-time { font-size: 12.5px; font-weight: 600; opacity: 0.9; }
.np-chip {
  min-height: 28px; padding: 0 12px; border-radius: 999px; font-size: 12.5px; font-weight: 600;
  background-color: alpha(@cg_ink, 0.08);
}
.np-chip.np-tight { padding: 0 10px 0 2px; }
.np-art .np-chip { background-color: alpha(black, 0.52); }
.np-btn, .np-btn > button {
  padding: 0; border-radius: 999px; border: none; box-shadow: none; background-image: none; color: inherit;
}
button.np-btn, menubutton.np-btn > button {
  min-width: 0; min-height: 0; background-color: alpha(@cg_ink, 0.08); transition: background-color 150ms ease-out;
}
button.np-btn:hover, menubutton.np-btn > button:hover { background-color: alpha(@cg_ink, 0.15); }
button.np-btn:disabled { opacity: 0.45; }
.np-art button.np-btn, .np-art menubutton.np-btn > button { background-color: alpha(black, 0.46); }
.np-art button.np-btn:hover, .np-art menubutton.np-btn > button:hover { background-color: alpha(black, 0.62); }
/* A black button on a night picture still has an edge. */
.np-art .np-chip, .np-art button.np-btn, .np-art menubutton.np-btn > button { box-shadow: inset 0 0 0 1px alpha(white, 0.14); }
button.np-btn.np-flat, .np-art button.np-btn.np-flat { background-color: transparent; box-shadow: none; }
button.np-btn.np-play { background-color: @cg_lens_accent; color: @cg_on_accent; }
button.np-btn.np-play:hover { background-color: @cg_accent_hover; }
.np-art button.np-btn.np-play { background-color: white; color: black; }
.np-art button.np-btn.np-play:hover { background-color: alpha(white, 0.88); }
.np-item.np-word { font-size: 12px; font-weight: 500; }
.np-item.np-letter { font-size: 14px; font-weight: 600; }
button.np-item.np-word, menubutton.np-item.np-word > button { padding: 0 12px; }
button.np-item.np-on, menubutton.np-item.np-on > button { background-color: alpha(@cg_lens_accent, 0.22); color: @cg_lens_accent; }
.np-art button.np-item.np-on, .np-art menubutton.np-item.np-on > button { background-color: alpha(white, 0.92); color: black; }
.np-beside { margin-left: 10px; }
scale.np-scale { padding: 0; min-height: 28px; }
scale.np-scale trough { min-height: 5px; border-radius: 999px; border: none; box-shadow: none; background-color: alpha(currentColor, 0.24); }
scale.np-scale highlight { min-height: 5px; border-radius: 999px; border: none; background-color: @cg_lens_accent; background-image: none; }
scale.np-scale slider {
  min-width: 13px; min-height: 13px; margin: -4px; border-radius: 999px; border: none; box-shadow: none;
  background-color: @cg_lens_accent; background-image: none;
}
.np-art scale.np-scale highlight, .np-art scale.np-scale slider { background-color: white; }
scale.np-scale:disabled slider { opacity: 0; }
";

fn install_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.replace(true) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&format!("{CSS}{}", output::CSS));
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_remembered_and_unknown_words_mean_across() {
        let mut extra = Map::new();
        assert_eq!(Style::read(&extra), Style::Across);
        for s in Style::ALL {
            extra.insert(Style::KEY.into(), s.id().into());
            assert_eq!(Style::read(&extra), s);
        }
        for odd in [Value::from("diagonal"), Value::from(3), Value::Null] {
            extra.insert(Style::KEY.into(), odd);
            assert_eq!(Style::read(&extra), Style::Across);
        }
    }

    #[test]
    fn access_is_off_only_when_the_phone_says_so() {
        assert!(access_is_off(None, Some(false)));
        assert!(access_is_off(Some(false), Some(false)));
        // Alerts arrive: an older answer about the permission is out of date.
        assert!(!access_is_off(Some(true), Some(false)));
        // Granted, and Android has not started the listener yet.
        assert!(!access_is_off(Some(false), Some(true)));
        assert!(!access_is_off(Some(false), None) && !access_is_off(None, None));
    }

    #[test]
    fn a_track_needs_a_title_and_joins_artist_and_album() {
        let m = |title: &str, artist: &str, album: &str| MediaInfo {
            available: true,
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            package: "com.example.music".into(),
            is_playing: true,
            can_next: true,
            can_prev: true,
            artwork_jpeg: None,
        };
        assert_eq!(Track::new(&m("  ", "A", "B")), None);
        let line = |artist, album| Track::new(&m("T", artist, album)).map(|t| t.line);
        assert_eq!(line("A", "B").as_deref(), Some("A — B"));
        assert_eq!(line("A", " ").as_deref(), Some("A"));
        assert_eq!(line("", "B").as_deref(), Some("B"));
        assert_eq!(line("", "").as_deref(), Some(""));
        assert_eq!(Track::new(&MediaInfo { available: false, ..m("T", "A", "B") }), None);
    }

    #[test]
    fn pictures_are_told_apart_beyond_their_first_bytes() {
        let a = vec![7u8; 9000];
        let mut b = a.clone();
        b[8999] = 8;
        assert_ne!(fingerprint(&a), fingerprint(&b));
        assert_eq!(fingerprint(&a), fingerprint(&a.clone()));
        assert_ne!(fingerprint(&[]), 0);
    }
}
