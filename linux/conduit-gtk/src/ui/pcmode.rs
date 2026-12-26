//! The PC Mode page: one Start, the few choices that matter before it, and while the desktop is up
//! its state with Stop and Show window. When PC Mode cannot start, one line says why and offers the
//! next step.
//!
//! Driven by a plain [`Model`] (from the controller, or labelled sample data when `CONDUIT_DEMO=1`);
//! what the user does goes out through [`Actions`], so the page renders without a phone. The session
//! is `crate::scrcpy_ui::pcmode`, its window `crate::pcmode`.

use crate::design::icon::sym;
use crate::design::material::GlassVariant;
use crate::design::tokens::{shape, space};
use crate::design::widgets::controls::pixel_switch;
use crate::design::widgets::dashboard::{DashboardGrid, Tier, Track};
use crate::design::widgets::lens::{centre_in_tile, section_title, SegmentedControl};
use crate::design::widgets::{set_accessible_label, text};
use crate::design::{self, GlassSurface};
use crate::scrcpy_ui::wireless::StatusInputs;
use crate::scrcpy_ui::{self, pcmode, Scrcpy};
use crate::state::{Changes, StateData};
use crate::ui::Ctx;
use adw::prelude::*;
use adw::subclass::prelude::*;
use conduit_scrcpy::pcmode::{
    DesktopDensity, DesktopDisplayPlan, DesktopWindowStyle, Oversize, PcModePhase, PcModeRightClick, PcModeSettings,
    PictureQuality, Resolution,
};
#[cfg(test)]
use conduit_scrcpy::output::VirtualDisplayInfo;
use conduit_scrcpy::tasks::PixelRect;
use conduit_scrcpy::tile::{self, TileLayout};
use gtk::{gdk, glib, graphene, pango};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

// MARK: Choices

/// Fixed sizes offered next to "Match screen", with the density of a desktop on a typical monitor.
const FIXED: [(u32, u32, u32); 4] = [(1280, 800, 120), (1920, 1080, 140), (2560, 1440, 180), (3840, 2160, 240)];
const DENSITIES: [DesktopDensity; 3] = [DesktopDensity::Compact, DesktopDensity::Standard, DesktopDensity::Large];
const QUALITIES: [PictureQuality; 4] =
    [PictureQuality::Light, PictureQuality::Standard, PictureQuality::Sharp, PictureQuality::Game];

/// The sizes to choose from; one set by hand in the settings file is listed too.
fn sizes(current: Resolution) -> Vec<Resolution> {
    let mut v = vec![Resolution::MatchScreen];
    v.extend(FIXED.iter().map(|&(width, height, dpi)| Resolution::Fixed { width, height, dpi }));
    if !v.contains(&current) {
        v.push(current);
    }
    v
}

fn size_name(r: Resolution) -> String {
    match r {
        Resolution::MatchScreen => "Match screen".to_owned(),
        Resolution::Fixed { width, height, .. } => format!("{width} × {height}"),
    }
}

/// How many sample windows a layout preview shows when there are no live windows.
fn sample_count(l: Option<TileLayout>) -> usize {
    match l {
        None => 2,
        Some(TileLayout::Split50 | TileLayout::Split60) => 2,
        Some(TileLayout::MasterStack) => 3,
        Some(TileLayout::Grid2x2) => 4,
        Some(TileLayout::Monocle) => 1,
    }
}

/// Window frames in a `w` x `h` area for the preview: the tiler's own frames, or a cascade for
/// Floating. Coordinates are in the area's units.
pub fn preview_frames(layout: Option<TileLayout>, count: usize, w: i32, h: i32, gap: i32) -> Vec<PixelRect> {
    if count == 0 || w <= 0 || h <= 0 {
        return Vec::new();
    }
    match layout {
        Some(l) => PixelRect::new(0, 0, w, h).map(|a| tile::frames(l, count, a, gap)).unwrap_or_default(),
        None => {
            let n = count.min(3) as i32;
            let (fw, fh) = (w * 58 / 100, h * 64 / 100);
            let step_x = (w - fw) / 2.max(n);
            let step_y = (h - fh) / 2.max(n);
            (0..n)
                .filter_map(|i| {
                    let x = w / 14 + i * step_x;
                    let y = h / 12 + i * step_y;
                    PixelRect::new(x, y, (x + fw).min(w), (y + fh).min(h))
                })
                .collect()
        }
    }
}

// MARK: Model

/// Everything the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub phase: PcModePhase,
    /// Start was clicked and the phone is still as it was.
    pub starting: bool,
    /// Why no session can start (scrcpy / adb missing, no phone).
    pub blocker: Option<String>,
    /// The blocker is only "no phone to stream from".
    pub needs_phone: bool,
    /// A phone is paired with this computer.
    pub paired: bool,
    pub over_bridge: bool,
    pub last_error: Option<String>,
    pub pending_restore: bool,
    pub recovering: bool,
    /// Why the desktop opens in a scrcpy window instead of Conduit's own.
    pub fallback: Option<String>,
    pub settings: PcModeSettings,
    /// `(connector, name)` of every monitor.
    pub monitors: Vec<(String, String)>,
    pub oversize: Option<Oversize>,
    /// The running plan, else the plan for the current settings.
    pub plan: Option<DesktopDisplayPlan>,
    pub layout: Option<TileLayout>,
    /// Names of the open windows that are not minimized, the front one first.
    pub windows: Vec<String>,
    /// Wireless scrcpy's state, to say what a start without a cable still needs.
    pub wireless: StatusInputs,
}

impl Model {
    pub fn live(s: &Scrcpy, paired: bool) -> Model {
        let p = &s.pcmode;
        let blocker = s.blocker();
        let target = s.stream_target();
        Model {
            phase: p.phase(),
            starting: p.is_starting(),
            needs_phone: blocker.is_some() && target.is_none(),
            blocker,
            paired,
            over_bridge: matches!(
                target.map(|t| scrcpy_ui::StreamRoute::of(&t)),
                Some(scrcpy_ui::StreamRoute::Bridge)
            ),
            last_error: p.last_error(),
            pending_restore: p.pending_restore().is_some(),
            recovering: p.is_recovering(),
            fallback: p.fallback(),
            settings: p.settings(),
            monitors: pcmode::monitors().into_iter().filter_map(|m| Some((m.connector?, m.label))).collect(),
            oversize: p.oversize(),
            plan: p.plan().or_else(|| p.preview_plan()),
            layout: p.layout(),
            windows: p.windows().iter().filter(|w| w.is_visible).map(|w| p.label_for(w.package())).collect(),
            wireless: s.wireless.status(),
        }
    }

    /// Labelled sample: ready to start over USB.
    pub fn sample() -> Model {
        Model {
            phase: PcModePhase::Idle,
            starting: false,
            blocker: None,
            needs_phone: false,
            paired: true,
            over_bridge: false,
            last_error: None,
            pending_restore: false,
            recovering: false,
            fallback: None,
            settings: PcModeSettings::default(),
            monitors: vec![("DP-1".into(), "Sample monitor".into())],
            oversize: None,
            plan: Some(DesktopDisplayPlan {
                width: 1920,
                height: 1024,
                dpi: 120,
                is_pixel_exact: true,
                window_x: 0,
                window_y: 0,
                window_width: 1920,
                window_height: 1024,
                borderless: true,
                taskbar_frame: conduit_scrcpy::pcmode::LogicalRect { x: 0.0, y: 1024.0, width: 1920.0, height: 56.0 },
            }),
            layout: None,
            windows: Vec::new(),
            wireless: StatusInputs::default(),
        }
    }

    fn running(&self) -> bool {
        matches!(self.phase, PcModePhase::Running(_))
    }

    fn busy(&self) -> bool {
        self.starting || self.phase.is_active()
    }
}

// MARK: Words

/// What a button on the page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Toggle,
    Pair,
    PairCode,
    Show,
    Restore,
    Arm,
    Wireless,
    MatchScreen,
}

/// The status line and the one main button.
#[derive(Debug, Clone, PartialEq)]
pub struct Hero {
    pub status: String,
    pub main: (&'static str, Go),
    pub enabled: bool,
    /// The session's dot: `Some(true)` it is up, `Some(false)` on its way.
    pub live: Option<bool>,
}

pub fn hero(m: &Model) -> Hero {
    let new = |status: String, main, enabled, live| Hero { status, main, enabled, live };
    let start = ("Start PC Mode", Go::Toggle);
    match m.phase {
        PcModePhase::Running(d) => {
            let n = m.windows.len();
            let apps = match n {
                0 => String::new(),
                1 => ", 1 window".to_owned(),
                _ => format!(", {n} windows"),
            };
            let route = if m.over_bridge { "Wi-Fi" } else { "USB" };
            new(format!("Running over {route}, {} × {}{apps}", d.width, d.height), ("Stop PC Mode", Go::Toggle), true, Some(true))
        }
        PcModePhase::Stopping => new("Putting the phone back as it was".into(), ("Stopping", Go::Toggle), false, Some(false)),
        PcModePhase::Preparing | PcModePhase::Launching => {
            new("Starting the desktop".into(), ("Cancel", Go::Toggle), true, Some(false))
        }
        PcModePhase::Idle if m.starting => new("Starting the desktop".into(), ("Cancel", Go::Toggle), true, Some(false)),
        PcModePhase::Idle if m.recovering => {
            new("Putting the phone back as it was".into(), start, false, Some(false))
        }
        PcModePhase::Idle if m.needs_phone && !m.paired => {
            new("No phone paired yet".into(), ("Pair a phone", Go::Pair), true, None)
        }
        PcModePhase::Idle if m.blocker.is_some() => new("Not ready to start".into(), start, false, None),
        PcModePhase::Idle => {
            new(if m.over_bridge { "Ready over Wi-Fi" } else { "Ready over USB" }.into(), start, true, None)
        }
    }
}

/// The one thing to know or do now.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub problem: bool,
    pub title: String,
    pub body: String,
    pub action: Option<(&'static str, Go)>,
}

pub fn note(m: &Model) -> Option<Note> {
    let some = |problem, title: &str, body: &str, action| {
        Some(Note { problem, title: title.to_owned(), body: body.to_owned(), action })
    };
    if m.pending_restore {
        let why = m.last_error.as_deref().unwrap_or("Some of the phone's own settings are still changed.");
        let action = (!m.recovering && !m.busy()).then_some(("Restore now", Go::Restore));
        return some(true, "Phone settings not put back yet", why, action);
    }
    if m.busy() || m.recovering {
        return None;
    }
    if let Some(e) = &m.last_error {
        return some(true, "PC Mode stopped", e, None);
    }
    match &m.blocker {
        Some(_) if m.needs_phone && !m.paired => None,
        Some(_) if m.needs_phone => Some(link_note(&m.wireless)),
        Some(b) => some(false, "Can't start yet", b, None),
        None => match &m.fallback {
            Some(why) => some(false, "Opens in a scrcpy window", why, None),
            None => None,
        },
    }
}

/// What a start still needs, for a paired phone with neither a cable nor the encrypted bridge.
fn link_note(w: &StatusInputs) -> Note {
    let new = |title: &str, body: &str, action| Note {
        problem: false,
        title: title.to_owned(),
        body: body.to_owned(),
        action,
    };
    let setup = Some(("Set up Wi-Fi", Go::Wireless));
    if w.busy.is_some() || (w.enabled && w.is_armed() && w.tunnel_active && !w.needs_rearm()) {
        return new("Connecting over Wi-Fi", "PC Mode can start as soon as the phone answers.", None);
    }
    if !w.tunnel_active {
        return new("Phone not connected", "Plug it in, or connect it with Wireless scrcpy.", setup);
    }
    if !w.supported && w.peer_known {
        return new("Update Conduit on the phone", "Or plug the phone in to start now.", None);
    }
    if w.can_arm() && w.arms_over_wifi() && !w.bridge_ready {
        return new(
            "Turn on Wireless scrcpy",
            "PC Mode uses it when there is no cable.",
            Some(("Turn on", Go::Arm)),
        );
    }
    if w.needs_rearm() {
        return new("Plug the phone in once", "It restarted, so Wireless scrcpy has to be set up again.", setup);
    }
    new("Plug the phone in", "Or set up Wireless scrcpy once, then no cable is needed.", setup)
}

// MARK: Actions

/// What the page asks for.
pub trait Actions {
    fn go(&self, go: Go);
    fn edit(&self, f: &dyn Fn(&mut PcModeSettings));
}

struct Live(Weak<Scrcpy>, Ctx);

impl Actions for Live {
    fn go(&self, go: Go) {
        let Some(s) = self.0.upgrade() else { return };
        match go {
            Go::Toggle => s.pcmode.toggle(),
            Go::Pair => crate::ui::pairing::present_qr(&self.1),
            Go::PairCode => crate::ui::pairing::present_code(&self.1),
            Go::Show => s.pcmode.show_window(),
            Go::Restore => s.pcmode.restore_now(),
            Go::Arm => s.wireless.arm(),
            Go::Wireless => crate::ui::window::show_mirror_page(&self.1, "mirror"),
            Go::MatchScreen => s.pcmode.match_screen(),
        }
    }

    fn edit(&self, f: &dyn Fn(&mut PcModeSettings)) {
        if let Some(s) = self.0.upgrade() {
            let mut v = s.pcmode.settings();
            f(&mut v);
            s.pcmode.set_settings(v);
        }
    }
}

// MARK: Entry point

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css();
    let s = scrcpy_ui::get(ctx);
    let page = Page::new(Rc::new(Live(Rc::downgrade(&s), ctx.clone())));
    if design::demo::enabled() {
        // Labelled sample content for screenshots; the controller is left alone.
        page.render(&Model::sample());
        return page.root.clone().upcast();
    }
    let root = page.root.clone();
    let weak = Rc::downgrade(&s);
    let state = Rc::clone(&ctx.state);
    let render: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(s) = weak.upgrade() {
            let paired = state.with(|d| d.is_paired());
            page.render(&Model::live(&s, paired));
        }
    });
    render();
    let r = Rc::clone(&render);
    s.changed.add(move || r());
    let r = Rc::clone(&render);
    ctx.state.listen(move |_: &StateData, ch: Changes| {
        if ch.contains(Changes::SESSION | Changes::USB | Changes::CAPS | Changes::PAIRING) {
            r();
        }
    });
    // Monitors come and go.
    if let Some(display) = gdk::Display::default() {
        display.monitors().connect_items_changed(move |_, _, _, _| render());
    }
    root.upcast()
}

// MARK: Page

struct Page {
    root: gtk::ScrolledWindow,
    actions: Rc<dyn Actions>,
    /// The controls are being set from the model.
    syncing: Rc<Cell<bool>>,
    dot: gtk::Box,
    status: gtk::Label,
    main: Pill,
    second: Pill,
    note: gtk::Box,
    note_tile: gtk::Box,
    note_icon: gtk::Widget,
    note_title: gtk::Label,
    note_body: gtk::Label,
    note_button: gtk::Button,
    note_go: Rc<Cell<Option<Go>>>,
    stage: DesktopPreview,
    stage_line: gtk::Label,
    choices: gtk::Box,
    monitor_row: gtk::Box,
    monitor: gtk::DropDown,
    monitor_ids: RefCell<Vec<String>>,
    size: gtk::DropDown,
    sizes: RefCell<Vec<Resolution>>,
    match_row: gtk::Box,
    match_text: gtk::Label,
    scale: Rc<SegmentedControl>,
    scale_row: gtk::Box,
    quality: Rc<SegmentedControl>,
    sound: gtk::Switch,
    windowed: gtk::Switch,
    back: gtk::Switch,
    move_apps: gtk::Switch,
}

/// A pill button whose words and action change with the state.
struct Pill {
    button: gtk::Button,
    label: gtk::Label,
    icon: gtk::Widget,
    go: Rc<Cell<Option<Go>>>,
}

impl Pill {
    fn new(classes: &[&str], actions: &Rc<dyn Actions>) -> Pill {
        let button = gtk::Button::new();
        button.add_css_class("cg-action");
        for c in classes {
            button.add_css_class(c);
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_halign(gtk::Align::Center);
        let icon = glyph(sym::DESKTOP, 18);
        let label = gtk::Label::new(None);
        row.append(&icon);
        row.append(&label);
        button.set_child(Some(&row));
        let go = on_click(&button, actions);
        Pill { button, label, icon, go }
    }

    fn set(&self, what: Option<(&str, Go)>) {
        self.button.set_visible(what.is_some());
        self.go.set(what.map(|w| w.1));
        let Some((words, go)) = what else { return };
        self.label.set_text(words);
        set_accessible_label(&self.button, words, false);
        let symbol = match (go, words) {
            (Go::Toggle, "Start PC Mode") => sym::DESKTOP,
            (Go::Toggle, _) => "stop_circle",
            (Go::Pair, _) => sym::LINK,
            (Go::PairCode, _) => sym::KEYBOARD,
            _ => "open_in_new",
        };
        design::icon::set_symbol(&self.icon, symbol);
    }
}

/// The button does whatever the returned cell holds.
fn on_click(b: &gtk::Button, actions: &Rc<dyn Actions>) -> Rc<Cell<Option<Go>>> {
    let go = Rc::new(Cell::new(None));
    let (a, g) = (Rc::clone(actions), Rc::clone(&go));
    b.connect_clicked(move |_| {
        if let Some(go) = g.get() {
            a.go(go);
        }
    });
    go
}

fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l
}

/// One choice: its name (and a short hint) on the left, the control on the right.
fn choice(name: &str, hint: Option<&str>, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.add_css_class("pcm-choice");
    let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Center);
    words.append(&wrapped(name, &["cg-row-title", "cg-ink-strong"]));
    if let Some(h) = hint {
        words.append(&wrapped(h, &["cg-caption", "cg-ink-muted"]));
    }
    row.append(&words);
    control.set_valign(gtk::Align::Center);
    control.set_halign(gtk::Align::End);
    set_accessible_label(control.upcast_ref::<gtk::Widget>(), name, false);
    row.append(control);
    row
}

fn dropdown() -> gtk::DropDown {
    let d = gtk::DropDown::from_strings(&[]);
    d.add_css_class("pcm-dropdown");
    d
}

fn set_choices(d: &gtk::DropDown, names: &[String]) {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    d.set_model(Some(&gtk::StringList::new(&names)));
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

impl Page {
    fn new(actions: Rc<dyn Actions>) -> Rc<Page> {
        // What it is, how it stands, and Start.
        let intro = gtk::Box::new(gtk::Orientation::Vertical, 0);
        intro.set_valign(gtk::Align::Center);
        let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        status_row.set_margin_bottom(12);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("cg-live-dot");
        dot.set_size_request(7, 7);
        dot.set_valign(gtk::Align::Center);
        let status = wrapped("", &["cg-label", "cg-ink-muted", "pcm-num"]);
        status_row.append(&dot);
        status_row.append(&status);
        intro.append(&status_row);
        let title = wrapped("PC Mode", &["cg-hero-title", "cg-ink-strong"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        intro.append(&title);
        let lead = wrapped("Your phone's apps on a desktop of their own.", &["cg-body-large", "cg-ink-body"]);
        lead.set_margin_top(10);
        intro.append(&lead);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        buttons.set_margin_top(24);
        let main = Pill::new(&[], &actions);
        let second = Pill::new(&["cg-glassy"], &actions);
        buttons.append(&main.button);
        buttons.append(&second.button);
        intro.append(&buttons);

        // The one thing to know, with its next step.
        let note = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        note.set_margin_top(26);
        let note_tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        note_tile.add_css_class("cg-icon-tile");
        note_tile.set_size_request(40, 40);
        note_tile.set_valign(gtk::Align::Start);
        let note_icon = glyph(sym::LINK_OFF, 19);
        note_tile.append(&note_icon);
        centre_in_tile(&note_tile, &note_icon);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let note_title = wrapped("", &["cg-row-title", "cg-ink-strong"]);
        let note_body = wrapped("", &["cg-caption", "cg-ink-muted"]);
        note_body.set_max_width_chars(46);
        let note_button = gtk::Button::new();
        note_button.add_css_class("cg-action");
        note_button.add_css_class("cg-small");
        note_button.add_css_class("cg-glassy");
        note_button.set_halign(gtk::Align::Start);
        note_button.set_margin_top(10);
        let note_go = on_click(&note_button, &actions);
        for w in [note_title.upcast_ref::<gtk::Widget>(), note_body.upcast_ref(), note_button.upcast_ref()] {
            words.append(w);
        }
        note.append(&note_tile);
        note.append(&words);
        intro.append(&note);

        // The display as it will be, or as it is.
        let stage = DesktopPreview::new();
        stage.set_hexpand(true);
        let stage_line = text("", &["pcm-num", "cg-caption", "cg-ink-muted"]);
        stage_line.set_halign(gtk::Align::Center);
        let picture = gtk::Box::new(gtk::Orientation::Vertical, 10);
        picture.set_valign(gtk::Align::Center);
        picture.append(&stage);
        picture.append(&stage_line);

        // Choices for the next start.
        let monitor = dropdown();
        let monitor_row = choice("Monitor", None, &monitor);
        let size = dropdown();
        let size_row = choice("Resolution", None, &size);
        let match_text = wrapped("", &["cg-caption", "cg-ink-muted"]);
        match_text.set_hexpand(true);
        match_text.set_valign(gtk::Align::Center);
        let match_button = gtk::Button::with_label("Match screen");
        match_button.add_css_class("cg-action");
        match_button.add_css_class("cg-small");
        match_button.set_valign(gtk::Align::Center);
        on_click(&match_button, &actions).set(Some(Go::MatchScreen));
        let match_row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        match_row.add_css_class("pcm-match");
        match_row.append(&match_text);
        match_row.append(&match_button);
        let scale = SegmentedControl::new(&["Small", "Medium", "Large"], 1);
        let scale_row = choice("Text and icons", None, &scale.root);
        let quality = SegmentedControl::new(&["Light", "Standard", "Sharp", "Game"], 1);
        let quality_row = choice("Picture quality", None, &quality.root);
        let sound = pixel_switch();
        let windowed = pixel_switch();
        let back = pixel_switch();
        let move_apps = pixel_switch();

        let group = |title: &str, rows: &[&gtk::Box]| {
            let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
            for r in rows {
                list.append(*r);
            }
            let glass = GlassSurface::with_child(&list);
            glass.set_variant(GlassVariant::Clear);
            glass.set_radius(shape::XL);
            glass.set_padding(8, 20, 8, 20);
            glass.set_elevation(1);
            let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
            col.set_valign(gtk::Align::Start);
            col.set_hexpand(true);
            col.append(&section_title(title, None, None).0);
            col.append(&glass);
            col
        };
        let display = group("Display", &[&monitor_row, &size_row, &match_row, &scale_row, &quality_row]);
        let options = group(
            "Options",
            &[
                &choice("Sound on this computer", None, &sound),
                &choice("In a window", Some("Instead of full screen"), &windowed),
                &choice("Right click goes back", Some("Instead of the app's menu"), &back),
                &choice("Keep apps open at the end", Some("They move to the phone"), &move_apps),
            ],
        );
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 40);
        choices.append(&display);
        choices.append(&options);

        let grid = DashboardGrid::new();
        grid.set_gaps(48, 36);
        grid.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["intro", "stage", "choices"]);
        for t in [Tier::Medium, Tier::Large, Tier::Wide] {
            grid.set_layout(t, &[Track::Fr(1.0), Track::Fr(1.1)], &["intro stage", "choices choices"]);
        }
        grid.attach("intro", &intro);
        grid.attach("stage", &picture);
        grid.attach("choices", &choices);
        let gutter = Gutter::new();
        gutter.set_margin_top(20);
        gutter.set_child(Some(&grid));
        let root = gtk::ScrolledWindow::new();
        root.set_hscrollbar_policy(gtk::PolicyType::Never);
        root.set_vexpand(true);
        root.set_child(Some(&gutter));
        {
            let (title, choices) = (title.downgrade(), choices.downgrade());
            grid.connect_tier_changed(move |t| {
                let narrow = t == Tier::Compact;
                if let Some(c) = choices.upgrade() {
                    c.set_orientation(if narrow { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
                    c.set_spacing(if narrow { 24 } else { 40 });
                }
                if let Some(t) = title.upgrade() {
                    set_class(&t, "cg-hero-title", !narrow);
                    set_class(&t, "cg-display", narrow);
                }
            });
        }

        let page = Rc::new(Page {
            root,
            actions,
            syncing: Rc::new(Cell::new(false)),
            dot,
            status,
            main,
            second,
            note,
            note_tile,
            note_icon,
            note_title,
            note_body,
            note_button,
            note_go,
            stage,
            stage_line,
            choices,
            monitor_row,
            monitor,
            monitor_ids: RefCell::default(),
            size,
            sizes: RefCell::default(),
            match_row,
            match_text,
            scale,
            scale_row,
            quality,
            sound,
            windowed,
            back,
            move_apps,
        });
        page.wire();
        page
    }

    fn wire(self: &Rc<Self>) {
        let edit = {
            let (a, syncing) = (Rc::clone(&self.actions), Rc::clone(&self.syncing));
            Rc::new(move |f: &dyn Fn(&mut PcModeSettings)| {
                if !syncing.get() {
                    a.edit(f);
                }
            })
        };
        let (e, weak) = (Rc::clone(&edit), Rc::downgrade(self));
        self.monitor.connect_selected_notify(move |d| {
            let id = weak.upgrade().and_then(|p| p.monitor_ids.borrow().get(d.selected() as usize).cloned());
            if id.is_some() {
                e(&|v| v.monitor = id.clone());
            }
        });
        let (e, weak) = (Rc::clone(&edit), Rc::downgrade(self));
        self.size.connect_selected_notify(move |d| {
            let r = weak.upgrade().and_then(|p| p.sizes.borrow().get(d.selected() as usize).copied());
            if let Some(r) = r {
                e(&|v| v.resolution = r);
            }
        });
        let e = Rc::clone(&edit);
        self.scale.connect_changed(move |i| {
            if let Some(d) = DENSITIES.get(i).copied() {
                e(&|v| v.density = d);
            }
        });
        let e = Rc::clone(&edit);
        self.quality.connect_changed(move |i| {
            if let Some(q) = QUALITIES.get(i).copied() {
                e(&|v| v.quality = q);
            }
        });
        let switch = |s: &gtk::Switch, f: fn(&mut PcModeSettings, bool)| {
            let e = Rc::clone(&edit);
            s.connect_active_notify(move |s| {
                let on = s.is_active();
                e(&|v| f(v, on));
            });
        };
        switch(&self.sound, |v, on| v.audio_enabled = on);
        switch(&self.windowed, |v, on| {
            v.style = if on { DesktopWindowStyle::Windowed } else { DesktopWindowStyle::FullScreen }
        });
        switch(&self.back, |v, on| v.right_click = if on { PcModeRightClick::Back } else { PcModeRightClick::ContextMenu });
        switch(&self.move_apps, |v, on| v.move_apps_to_phone_on_close = on);
    }

    fn render(&self, m: &Model) {
        self.syncing.set(true);
        let h = hero(m);
        self.status.set_text(&h.status);
        self.dot.set_visible(h.live.is_some());
        set_class(&self.dot, "cg-connecting", h.live == Some(false));
        self.main.set(Some(h.main));
        self.main.button.set_sensitive(h.enabled);
        set_class(&self.main.button, "cg-tonal", m.busy());
        // A disabled accent fill reads as broken.
        set_class(&self.main.button, "pcm-blocked", !h.enabled);
        self.second.set(match h.main.1 {
            Go::Pair => Some(("Use a code", Go::PairCode)),
            _ if m.running() => Some(("Show window", Go::Show)),
            _ => None,
        });

        let n = note(m);
        self.note.set_visible(n.is_some());
        if let Some(n) = n {
            self.note_title.set_text(&n.title);
            self.note_body.set_text(&n.body);
            design::icon::set_symbol(&self.note_icon, if n.problem { "warning" } else { sym::LINK_OFF });
            set_class(&self.note_tile, "pcm-warn", n.problem);
            self.note_button.set_visible(n.action.is_some());
            self.note_go.set(n.action.map(|a| a.1));
            if let Some((words, _)) = n.action {
                self.note_button.set_label(words);
            }
        }

        // The picture.
        let shown = match m.phase {
            PcModePhase::Running(d) => Some((d.width, d.height)),
            _ => m.plan.map(|p| (p.width, p.height)),
        };
        self.stage.set_state(StageState {
            aspect: shown.filter(|(w, h)| *w > 0 && *h > 0).map_or(1.6, |(w, h)| w as f32 / h as f32),
            layout: m.layout,
            labels: m.windows.clone(),
            mode: if m.running() {
                StageMode::Live
            } else if m.blocker.is_some() {
                StageMode::Offline
            } else {
                StageMode::Idle
            },
        });
        self.stage_line.set_text(&match shown {
            Some((w, h)) => format!("{w} × {h}"),
            None => "This screen is too small for PC Mode".to_owned(),
        });

        // The choices count for the next start, so they are out of the way while it runs.
        self.choices.set_visible(!m.busy());
        let v = &m.settings;
        let ids: Vec<String> = m.monitors.iter().map(|x| x.0.clone()).collect();
        self.monitor_row.set_visible(ids.len() > 1);
        if *self.monitor_ids.borrow() != ids {
            // The list comes last: a new model reports a selection.
            let names: Vec<String> = m.monitors.iter().map(|x| x.1.clone()).collect();
            self.monitor_ids.replace(ids.clone());
            set_choices(&self.monitor, &names);
        }
        let at = |id: &String| ids.iter().position(|i| i == id);
        self.monitor.set_selected(v.monitor.as_ref().and_then(at).unwrap_or(0) as u32);
        let sizes = sizes(v.resolution);
        if *self.sizes.borrow() != sizes {
            let names: Vec<String> = sizes.iter().map(|r| size_name(*r)).collect();
            self.sizes.replace(sizes.clone());
            set_choices(&self.size, &names);
        }
        self.size.set_selected(sizes.iter().position(|r| *r == v.resolution).unwrap_or(0) as u32);
        self.match_row.set_visible(m.oversize.is_some());
        if let Some(o) = m.oversize {
            self.match_text.set_text(&format!(
                "More than this screen's {} × {}: softer and slower.",
                o.available_width, o.available_height
            ));
        }
        self.scale.set_selected(DENSITIES.iter().position(|d| *d == v.density).unwrap_or(1));
        self.scale_row.set_visible(v.resolution == Resolution::MatchScreen);
        self.quality.set_selected(QUALITIES.iter().position(|q| *q == v.quality).unwrap_or(1));
        self.sound.set_active(v.audio_enabled);
        self.windowed.set_active(v.style == DesktopWindowStyle::Windowed);
        self.back.set_active(v.right_click == PcModeRightClick::Back);
        self.move_apps.set_active(v.move_apps_to_phone_on_close);
        self.syncing.set(false);
    }
}

// MARK: Symbols and styles

/// A decorative symbol: the Material Symbols ligature, with an Adwaita fallback for the extra
/// names this page uses when the symbol font is missing.
pub(crate) fn glyph(name: &str, px: i32) -> gtk::Widget {
    if !design::fonts::status().symbols {
        if let Some(f) = local_fallback(name) {
            let img = gtk::Image::builder()
                .icon_name(f)
                .pixel_size(px)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            img.add_css_class(design::icon::CLASS);
            return img.upcast();
        }
    }
    design::icon(name, px, false)
}

fn local_fallback(name: &str) -> Option<&'static str> {
    Some(match name {
        "dock_to_bottom" => "view-dual-symbolic",
        "mobile_off" => "phone-symbolic",
        "screenshot_monitor" => "applets-screenshooter-symbolic",
        "volume_down" => "audio-volume-low-symbolic",
        "volume_up" => "audio-volume-high-symbolic",
        "signal_cellular_alt" => "network-cellular-signal-excellent-symbolic",
        "bluetooth" => "bluetooth-active-symbolic",
        "flight" => "airplane-mode-symbolic",
        "do_not_disturb_on" => "notifications-disabled-symbolic",
        "location_on" => "find-location-symbolic",
        "select_window" => "focus-windows-symbolic",
        "minimize" => "window-minimize-symbolic",
        "open_in_new" => "go-up-symbolic",
        "stop_circle" => "media-playback-stop-symbolic",
        "warning" => "dialog-warning-symbolic",
        "history" => "document-revert-symbolic",
        "arrow_back" => "go-previous-symbolic",
        "tune" => "emblem-system-symbolic",
        "space_dashboard" => "view-grid-symbolic",
        "home" => "go-home-symbolic",
        "layers" => "view-paged-symbolic",
        "wifi" => "network-wireless-symbolic",
        "apps" => "view-app-grid-symbolic",
        _ => return None,
    })
}

/// Page-local styles (on top of the Lens sheet; colours are the Lens named colours).
const CSS: &str = r#"
.cg-icon-tile.pcm-warn { background-color: alpha(@cg_error, 0.16); color: @cg_error; }
button.cg-action.pcm-blocked:disabled { opacity: 1; background-color: alpha(@cg_ink, 0.06); background-image: none; box-shadow: inset 0 0 0 1px alpha(@cg_ink, 0.12); color: alpha(@cg_ink, 0.52); }
button.cg-action.pcm-blocked:disabled label, button.cg-action.pcm-blocked:disabled image { opacity: 1; filter: none; }
.pcm-num { font-feature-settings: "tnum"; }
.pcm-choice { min-height: 56px; }
.pcm-match { padding: 0 0 10px 0; }
dropdown.pcm-dropdown > button { min-height: 40px; padding: 0 12px 0 16px; border-radius: 14px; background-color: @cg_tile; background-image: none; border: none; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink_strong; font-weight: 600; }
dropdown.pcm-dropdown > button:hover { background-color: alpha(@cg_ink, 0.11); }
dropdown.pcm-dropdown > button:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
"#;

/// Installs the page-local stylesheet once per process.
fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    let Some(display) = gdk::Display::default() else { return };
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let p = gtk::CssProvider::new();
    p.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

// MARK: Gutter

fn set_rgba(cr: &gtk::cairo::Context, c: crate::theme::color::Rgb, a: f64) {
    cr.set_source_rgba(c.r, c.g, c.b, a);
}

fn rounded_path(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    use std::f64::consts::{FRAC_PI_2, PI};
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

mod gutter_imp {
    use super::*;

    #[derive(Default)]
    pub struct Gutter {
        pub child: RefCell<Option<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Gutter {
        const NAME: &'static str = "ConduitPcModeGutter";
        type Type = super::Gutter;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Gutter {
        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Gutter {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(c) = self.child.borrow().clone() else { return (0, 0, -1, -1) };
            match o {
                gtk::Orientation::Horizontal => {
                    let (min, nat, _, _) = c.measure(o, -1);
                    (min + 2 * space::PAGE_COMPACT, nat + 2 * space::PAGE, -1, -1)
                }
                _ => {
                    let fs = if for_size >= 0 { (for_size - 2 * inset(for_size)).max(0) } else { -1 };
                    let (min, nat, _, _) = c.measure(o, fs);
                    (min, nat, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            if let Some(c) = self.child.borrow().as_ref() {
                let i = inset(width);
                c.size_allocate(&gtk::Allocation::new(i, 0, (width - 2 * i).max(0), height), -1);
            }
        }
    }
}

/// Widest content column; wider windows centre it.
const MAX_CONTENT: i32 = 1400;

/// Side margin for a page `width` wide: compact below 900 px, the page gutter above, and
/// centring past [`MAX_CONTENT`].
pub fn inset(width: i32) -> i32 {
    if width < 900 {
        space::PAGE_COMPACT
    } else {
        space::PAGE.max((width - MAX_CONTENT) / 2)
    }
}

glib::wrapper! {
    /// A single-child container with responsive side margins (no feedback with the grid's tiers).
    pub struct Gutter(ObjectSubclass<gutter_imp::Gutter>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Gutter {
    pub fn new() -> Gutter {
        glib::Object::new()
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk::Widget>>) {
        if let Some(old) = self.imp().child.take() {
            old.unparent();
        }
        if let Some(c) = child {
            c.as_ref().set_parent(self);
            self.imp().child.replace(Some(c.as_ref().clone()));
        }
        self.queue_resize();
    }
}

impl Default for Gutter {
    fn default() -> Self {
        Self::new()
    }
}

// MARK: Desktop preview

fn layout_title(l: Option<TileLayout>) -> &'static str {
    match l {
        None => "Floating",
        Some(TileLayout::Split50) => "50 / 50",
        Some(TileLayout::Split60) => "60 / 40",
        Some(TileLayout::MasterStack) => "Master + stack",
        Some(TileLayout::Grid2x2) => "2 × 2 grid",
        Some(TileLayout::Monocle) => "Monocle",
    }
}

/// What the stage draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StageMode {
    /// PC Mode runs: the live windows with their names.
    Live,
    /// Ready: the chosen layout with sample windows.
    #[default]
    Idle,
    /// No phone (or a missing tool): outlines only.
    Offline,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StageState {
    /// Width / height of the virtual display.
    pub aspect: f32,
    pub layout: Option<TileLayout>,
    /// Visible window names in focus order (Live).
    pub labels: Vec<String>,
    pub mode: StageMode,
}

mod preview_imp {
    use super::*;

    #[derive(Default)]
    pub struct DesktopPreview {
        pub state: RefCell<StageState>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DesktopPreview {
        const NAME: &'static str = "ConduitPcModeDesktopPreview";
        type Type = super::DesktopPreview;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for DesktopPreview {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl WidgetImpl for DesktopPreview {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let aspect = self.state.borrow().aspect.max(0.5);
            match o {
                gtk::Orientation::Horizontal => (240, 640, -1, -1),
                _ => {
                    let w = if for_size > 0 { for_size } else { 640 };
                    let h = (w as f32 / aspect).round() as i32;
                    (h, h, -1, -1)
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }
    }
}

glib::wrapper! {
    /// The virtual display drawn at the display's aspect ratio.
    pub struct DesktopPreview(ObjectSubclass<preview_imp::DesktopPreview>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for DesktopPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopPreview {
    pub fn new() -> DesktopPreview {
        let p: DesktopPreview = glib::Object::new();
        p.imp().state.replace(StageState { aspect: 1.6, ..StageState::default() });
        p
    }

    pub fn set_state(&self, s: StageState) {
        if *self.imp().state.borrow() == s {
            return;
        }
        let resize = self.imp().state.borrow().aspect != s.aspect;
        let desc = match s.mode {
            StageMode::Live => format!("Virtual display with {} windows, {}", s.labels.len(), layout_title(s.layout)),
            StageMode::Idle => format!("Virtual display preview, {} layout", layout_title(s.layout)),
            StageMode::Offline => "Virtual display preview, waiting for a phone".to_owned(),
        };
        set_accessible_label(self, &desc, false);
        self.imp().state.replace(s);
        if resize {
            self.queue_resize();
        }
        self.queue_draw();
    }

    fn text_layout(&self, s: &str, px: f64, weight: pango::Weight, width: f64) -> pango::Layout {
        let l = self.create_pango_layout(Some(s));
        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrSize::new_size_absolute((px * f64::from(pango::SCALE)) as i32));
        attrs.insert(pango::AttrInt::new_weight(weight));
        l.set_attributes(Some(&attrs));
        l.set_width((width.max(1.0) * f64::from(pango::SCALE)) as i32);
        l.set_ellipsize(pango::EllipsizeMode::End);
        l.set_single_paragraph_mode(true);
        l
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let (w, h) = (self.width() as f64, self.height() as f64);
        if w < 8.0 || h < 8.0 {
            return;
        }
        let st = self.imp().state.borrow().clone();
        let lens = design::material::lens();
        let dark = lens.is_dark;
        let offline = st.mode == StageMode::Offline;
        let radius = 16.0;

        // Screen and wallpaper (a quiet dusk ridgeline in the accent hue, never blobs).
        let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
        rounded_path(&cr, 0.0, 0.0, w, h, radius);
        cr.clip();
        let black = crate::theme::color::Rgb::BLACK;
        let white = crate::theme::color::Rgb::WHITE;
        let (top, bottom) = if dark {
            (lens.base.mix(lens.accent, 0.10), lens.base.mix(black, 0.35))
        } else {
            (lens.accent.mix(white, 0.72), lens.accent.mix(white, 0.52))
        };
        let g = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        g.add_color_stop_rgb(0.0, top.r, top.g, top.b);
        g.add_color_stop_rgb(1.0, bottom.r, bottom.g, bottom.b);
        let _ = cr.set_source(&g);
        let _ = cr.paint();
        let ridge = |cr: &gtk::cairo::Context, base_y: f64, pts: &[(f64, f64)], c: crate::theme::color::Rgb, a: f64| {
            cr.move_to(0.0, h);
            cr.line_to(0.0, h * base_y);
            for (x, y) in pts {
                cr.line_to(w * x, h * y);
            }
            cr.line_to(w, h);
            cr.close_path();
            set_rgba(cr, c, a);
            let _ = cr.fill();
        };
        let (r1, r2) = if dark {
            (lens.accent.mix(lens.base, 0.78), lens.base.mix(black, 0.2))
        } else {
            (lens.accent.mix(white, 0.30), lens.accent.mix(black, 0.10))
        };
        let dim = if offline { 0.4 } else { 1.0 };
        ridge(&cr, 0.70, &[(0.14, 0.62), (0.27, 0.67), (0.43, 0.56), (0.58, 0.64), (0.74, 0.55), (0.88, 0.63), (1.0, 0.58)], r1, 0.9 * dim);
        ridge(&cr, 0.82, &[(0.18, 0.76), (0.36, 0.81), (0.55, 0.74), (0.77, 0.82), (1.0, 0.76)], r2, if dark { 0.95 } else { 0.55 } * dim);

        // Taskbar strip.
        let tb_h = (h * 0.075).clamp(16.0, 34.0);
        let tb_w = (w * 0.44).clamp(120.0, 420.0);
        let tb_x = (w - tb_w) / 2.0;
        let tb_y = h - tb_h - (h * 0.028).clamp(6.0, 14.0);
        rounded_path(&cr, tb_x, tb_y, tb_w, tb_h, tb_h / 2.0);
        set_rgba(&cr, white, if dark { 0.12 } else { 0.55 });
        let _ = cr.fill_preserve();
        set_rgba(&cr, white, if dark { 0.16 } else { 0.7 });
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let dot_r = (tb_h * 0.17).clamp(2.5, 5.0);
        let n_dots = 6;
        let span = tb_w * 0.62;
        for i in 0..n_dots {
            let cx = tb_x + (tb_w - span) / 2.0 + span * f64::from(i) / f64::from(n_dots - 1);
            cr.arc(cx, tb_y + tb_h / 2.0, dot_r, 0.0, std::f64::consts::TAU);
            if i == 0 || (st.mode == StageMode::Live && i == 1) {
                set_rgba(&cr, lens.accent, if offline { 0.35 } else { 0.95 });
            } else {
                set_rgba(&cr, if dark { white } else { lens.ink_body }, if offline { 0.18 } else { 0.38 });
            }
            let _ = cr.fill();
        }

        // Windows.
        let pad = (w * 0.03).clamp(8.0, 22.0);
        let (ax, ay) = (pad, pad);
        let (aw, ah) = (w - 2.0 * pad, tb_y - pad * 0.8 - ay);
        let n = match st.mode {
            StageMode::Live => st.labels.len(),
            _ => sample_count(st.layout),
        };
        let scale = 1000.0 / aw.max(1.0);
        let frames = preview_frames(st.layout, n, 1000, (ah * scale).round() as i32, (10.0 * scale).round() as i32);
        let bar_h = (h * 0.055).clamp(12.0, 26.0);
        let win_r = (w * 0.012).clamp(5.0, 10.0);
        let mut titles: Vec<(f64, f64, f64, String, bool)> = Vec::new();
        for (i, f) in frames.iter().enumerate().rev() {
            let fx = ax + f64::from(f.left) / scale;
            let fy = ay + f64::from(f.top) / scale;
            let fw = f64::from(f.width()) / scale;
            let fh = f64::from(f.height()) / scale;
            let focused = i == 0;
            if offline {
                rounded_path(&cr, fx + 0.5, fy + 0.5, fw - 1.0, fh - 1.0, win_r);
                set_rgba(&cr, if dark { white } else { lens.ink_body }, 0.05);
                let _ = cr.fill_preserve();
                cr.set_dash(&[5.0, 5.0], 0.0);
                set_rgba(&cr, if dark { white } else { lens.ink_body }, if dark { 0.28 } else { 0.35 });
                cr.set_line_width(1.2);
                let _ = cr.stroke();
                cr.set_dash(&[], 0.0);
                continue;
            }
            // Soft shadow.
            for k in 1..=3 {
                let k = f64::from(k);
                rounded_path(&cr, fx - k, fy + k * 1.5, fw + 2.0 * k, fh + k, win_r + k);
                set_rgba(&cr, black, if dark { 0.07 } else { 0.035 });
                let _ = cr.fill();
            }
            rounded_path(&cr, fx, fy, fw, fh, win_r);
            let body = if dark { lens.base.mix(white, 0.10) } else { white };
            set_rgba(&cr, body, if dark { 0.94 } else { 0.92 });
            let _ = cr.fill();
            // Title bar.
            cr.save().ok();
            rounded_path(&cr, fx, fy, fw, fh, win_r);
            cr.clip();
            cr.rectangle(fx, fy, fw, bar_h);
            let bar = if dark { lens.base.mix(white, 0.16) } else { lens.accent.mix(white, 0.86) };
            set_rgba(&cr, bar, 1.0);
            let _ = cr.fill();
            cr.restore().ok();
            // Content skeleton.
            let line_h = (bar_h * 0.32).max(3.0);
            let mut ly = fy + bar_h + line_h * 2.0;
            let mut k = 0;
            while ly + line_h < fy + fh - line_h * 1.5 && k < 6 {
                let lw = (fw - line_h * 4.0) * [0.82, 0.64, 0.74, 0.5, 0.7, 0.58][k];
                rounded_path(&cr, fx + line_h * 2.0, ly, lw.max(0.0), line_h, line_h / 2.0);
                set_rgba(&cr, if dark { white } else { lens.ink_body }, if dark { 0.09 } else { 0.10 });
                let _ = cr.fill();
                ly += line_h * 2.6;
                k += 1;
            }
            // Focus ring on the master / focused window.
            if focused && frames.len() > 1 {
                rounded_path(&cr, fx - 1.5, fy - 1.5, fw + 3.0, fh + 3.0, win_r + 1.5);
                set_rgba(&cr, lens.accent, 0.9);
                cr.set_line_width(2.0);
                let _ = cr.stroke();
            }
            let name = match st.mode {
                StageMode::Live => st.labels.get(i).cloned().unwrap_or_default(),
                _ => String::new(),
            };
            titles.push((fx, fy, fw, name, focused));
            // Title placeholder pill for sample windows.
            if st.mode != StageMode::Live {
                let pw = (fw * 0.32).min(90.0);
                let ph = (bar_h * 0.34).max(3.0);
                rounded_path(&cr, fx + bar_h * 0.5, fy + (bar_h - ph) / 2.0, pw, ph, ph / 2.0);
                set_rgba(&cr, if focused { lens.accent } else if dark { white } else { lens.ink_body }, if focused { 0.8 } else { 0.22 });
                let _ = cr.fill();
            }
            // Window controls (three quiet dots, right).
            let dr = (bar_h * 0.13).clamp(1.5, 3.0);
            for j in 0..3 {
                cr.arc(fx + fw - bar_h * 0.5 - f64::from(j) * dr * 3.4, fy + bar_h / 2.0, dr, 0.0, std::f64::consts::TAU);
                set_rgba(&cr, if dark { white } else { lens.ink_body }, 0.3);
                let _ = cr.fill();
            }
        }
        drop(cr);

        // Window names (Live).
        let ink = if dark { white.mix(lens.ink_strong, 0.5) } else { lens.ink_strong };
        for (fx, fy, fw, name, focused) in titles {
            if name.is_empty() {
                continue;
            }
            let px = (bar_h * 0.5).clamp(8.0, 12.5);
            let layout = self.text_layout(&name, px, if focused { pango::Weight::Semibold } else { pango::Weight::Medium }, fw - bar_h * 2.6);
            let (_, lh) = layout.pixel_size();
            snapshot.save();
            snapshot.translate(&graphene::Point::new((fx + bar_h * 0.5) as f32, (fy + (bar_h - f64::from(lh)) / 2.0) as f32));
            let c = if focused { lens.accent_soft_ink.mix(ink, if dark { 0.0 } else { 0.3 }) } else { ink };
            snapshot.append_layout(&layout, &gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, if focused { 1.0 } else { 0.78 }));
            snapshot.restore();
        }

        // Offline: a centred note.
        if offline {
            let px = (h * 0.045).clamp(11.0, 15.0);
            let layout = self.text_layout("Waiting for a phone", px, pango::Weight::Semibold, w * 0.8);
            layout.set_width(-1);
            layout.set_ellipsize(pango::EllipsizeMode::None);
            let (lw, lh) = layout.pixel_size();
            let (pw, ph) = (f64::from(lw) + px * 2.4, f64::from(lh) + px * 1.2);
            let (cx, cy) = ((w - pw) / 2.0, (tb_y - ph) / 2.0);
            let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
            rounded_path(&cr, cx, cy, pw, ph, ph / 2.0);
            set_rgba(&cr, if dark { lens.base } else { white }, if dark { 0.82 } else { 0.85 });
            let _ = cr.fill_preserve();
            set_rgba(&cr, if dark { white } else { lens.ink_body }, 0.16);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            drop(cr);
            snapshot.save();
            snapshot.translate(&graphene::Point::new(((w - f64::from(lw)) / 2.0) as f32, (cy + (ph - f64::from(lh)) / 2.0) as f32));
            let c = lens.ink_body;
            snapshot.append_layout(&layout, &gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, 1.0));
            snapshot.restore();
        }

        // Inner hairline so the screen reads as glass-in-glass.
        let cr = snapshot.append_cairo(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
        rounded_path(&cr, 0.5, 0.5, w - 1.0, h - 1.0, radius);
        set_rgba(&cr, white, if dark { 0.10 } else { 0.5 });
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Model {
        let d = VirtualDisplayInfo { width: 1920, height: 1024, dpi: 120, display_id: 7 };
        Model {
            phase: PcModePhase::Running(d),
            windows: vec!["Sample Browser".into(), "Sample Notes".into(), "Sample Chat".into()],
            layout: Some(TileLayout::MasterStack),
            ..Model::sample()
        }
    }

    fn no_phone(paired: bool) -> Model {
        Model { blocker: Some("Plug the phone in.".into()), needs_phone: true, paired, ..Model::sample() }
    }

    /// 3840 x 2160 saved for a 1920 x 1080 monitor.
    fn oversize() -> Model {
        let mut m = Model::sample();
        m.settings.resolution = Resolution::Fixed { width: 3840, height: 2160, dpi: 240 };
        m.oversize = Some(Oversize {
            width: 3840,
            height: 2160,
            available_width: 1920,
            available_height: 1080,
            shown_scale: 0.5,
            pixel_ratio: 4.0,
        });
        m.monitors.push(("HDMI-A-1".into(), "Second sample monitor".into()));
        if let Some(p) = &mut m.plan {
            (p.width, p.height) = (3840, 2160);
        }
        m
    }

    #[test]
    fn a_size_set_by_hand_stays_selectable() {
        assert_eq!(sizes(Resolution::MatchScreen).len(), FIXED.len() + 1);
        let own = Resolution::Fixed { width: 1000, height: 1000, dpi: 160 };
        assert_eq!(sizes(own).last(), Some(&own));
        assert_eq!(size_name(own), "1000 × 1000");
    }

    #[test]
    fn there_is_one_main_button_for_every_state() {
        let h = |m: &Model| hero(m);
        let ready = h(&Model::sample());
        assert_eq!((ready.main.0, ready.enabled, ready.status.as_str()), ("Start PC Mode", true, "Ready over USB"));
        assert_eq!(h(&Model { over_bridge: true, ..Model::sample() }).status, "Ready over Wi-Fi");
        // The click shows at once, and a start can be taken back.
        let starting = h(&Model { starting: true, ..Model::sample() });
        assert_eq!((starting.main, starting.enabled), (("Cancel", Go::Toggle), true));
        assert_eq!(h(&Model { phase: PcModePhase::Launching, ..Model::sample() }).main.0, "Cancel");
        let up = h(&running());
        assert_eq!((up.main.0, up.live), ("Stop PC Mode", Some(true)));
        assert_eq!(up.status, "Running over USB, 1920 × 1024, 3 windows");
        assert!(!h(&Model { phase: PcModePhase::Stopping, ..Model::sample() }).enabled);
        assert!(!h(&Model { recovering: true, ..Model::sample() }).enabled);
        // Nothing paired: pairing is the way on, not a dead Start.
        assert_eq!(h(&no_phone(false)).main.1, Go::Pair);
        assert!(!h(&no_phone(true)).enabled);
        // A missing tool is not a pairing problem.
        assert_eq!(h(&Model { needs_phone: false, ..no_phone(false) }).main.1, Go::Toggle);
    }

    #[test]
    fn the_note_says_what_is_wrong_and_what_to_do() {
        assert_eq!(note(&Model::sample()), None);
        assert_eq!(note(&running()), None);
        assert_eq!(note(&no_phone(false)), None, "the button already says it");
        let n = note(&no_phone(true)).expect("a paired phone that is away");
        assert_eq!((n.title.as_str(), n.action), ("Phone not connected", Some(("Set up Wi-Fi", Go::Wireless))));
        let tool = Model { needs_phone: false, blocker: Some("scrcpy is not installed.".into()), ..no_phone(true) };
        assert_eq!(note(&tool).expect("a tool is missing").body, "scrcpy is not installed.");
        let old = Model { fallback: Some("scrcpy 2.0 is not supported.".into()), ..Model::sample() };
        assert_eq!(note(&old).expect("another window").title, "Opens in a scrcpy window");
    }

    #[test]
    fn a_pending_restore_comes_first() {
        let mut m = Model { pending_restore: true, last_error: Some("No answer.".into()), ..no_phone(true) };
        let n = note(&m).expect("left over");
        assert!(n.problem);
        assert_eq!((n.body.as_str(), n.action), ("No answer.", Some(("Restore now", Go::Restore))));
        m.recovering = true;
        assert_eq!(note(&m).expect("still left over").action, None);
        let run = Model { pending_restore: true, ..running() };
        assert_eq!(note(&run).expect("another phone's").action, None, "not while a session is up");
        // An error alone is about the session, with nothing to put back.
        let e = Model { last_error: Some("The display closed.".into()), ..Model::sample() };
        assert_eq!(note(&e).expect("why it stopped").title, "PC Mode stopped");
    }

    #[test]
    fn a_start_without_a_cable_says_what_it_needs() {
        let wifi = StatusInputs { tunnel_active: true, supported: true, peer_known: true, ..StatusInputs::default() };
        assert_eq!(link_note(&wifi).action, Some(("Set up Wi-Fi", Go::Wireless)));
        let debug = StatusInputs { wifi_adb: true, enabled: true, ..wifi.clone() };
        assert_eq!(link_note(&debug).action, Some(("Turn on", Go::Arm)));
        let armed = StatusInputs { enabled: true, armed_port: Some(50123), ..wifi.clone() };
        assert_eq!((link_note(&armed).title.as_str(), link_note(&armed).action), ("Connecting over Wi-Fi", None));
        let rearm = StatusInputs { enabled: true, remembered_port: true, ..wifi.clone() };
        assert_eq!(link_note(&rearm).title, "Plug the phone in once");
        let old = StatusInputs { supported: false, ..wifi };
        assert_eq!(link_note(&old).title, "Update Conduit on the phone");
    }

    #[test]
    fn preview_frames_match_the_tiler() {
        for l in TileLayout::ALL {
            let n = sample_count(Some(l));
            let f = preview_frames(Some(l), n, 1000, 600, 10);
            assert_eq!(f.len(), n.min(l.capacity()), "{l:?}");
            assert!(f.iter().all(|r| r.left >= 0 && r.top >= 0 && r.right <= 1000 && r.bottom <= 600));
        }
        let floating = preview_frames(None, 2, 1000, 600, 10);
        assert_eq!(floating.len(), 2);
        assert!(preview_frames(None, 0, 1000, 600, 10).is_empty());
        assert!(preview_frames(Some(TileLayout::Split50), 2, 0, 600, 10).is_empty());
    }

    /// Design QA on a private display: the page in its states, at three window sizes. Run with
    /// `CONDUIT_SNAPSHOT_DIR=/abs/dir cargo test -p conduit-gtk pcmode_snapshots -- --ignored`.
    #[test]
    #[ignore = "design QA: needs a display and CONDUIT_SNAPSHOT_DIR"]
    fn pcmode_snapshots() {
        struct Noop;
        impl Actions for Noop {
            fn go(&self, _: Go) {}
            fn edit(&self, _: &dyn Fn(&mut PcModeSettings)) {}
        }
        fn pump(ms: u64) {
            let ctx = glib::MainContext::default();
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            while std::time::Instant::now() < end {
                while ctx.iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        }
        let Some(dir) = design::snapshot::dir() else { return };
        adw::init().expect("adw init");
        std::fs::create_dir_all(&dir).expect("snapshot dir");
        design::snapshot::freeze_motion();
        let dark = !std::env::var("CONDUIT_SNAPSHOT_SCHEMES").is_ok_and(|v| v.trim() == "light");
        let scheme = if dark { adw::ColorScheme::ForceDark } else { adw::ColorScheme::ForceLight };
        adw::StyleManager::default().set_color_scheme(scheme);
        design::install_standalone(crate::theme::roles::MonetPreset::PixelBlue);
        install_css();
        let problem = Model {
            pending_restore: true,
            last_error: Some("The phone was unplugged. Plug it in and restore them.".into()),
            ..Model::sample()
        };
        let states = [
            ("ready", Model::sample()),
            ("oversize", oversize()),
            ("running", running()),
            ("nophone", no_phone(true)),
            ("unpaired", no_phone(false)),
            ("problem", problem),
        ];
        for (state, model) in states {
            for (w, h) in [(1536, 864), (1280, 820), (716, 822)] {
                let win = adw::Window::new();
                design::style_window(&win);
                let page = Page::new(Rc::new(Noop));
                page.render(&model);
                win.set_content(Some(&design::AmbientLayer::wrap(&page.root)));
                win.set_size_request(w, h);
                win.set_default_size(w, h);
                win.present();
                pump(1500);
                let adj = page.root.vadjustment();
                for shot in 0..2 {
                    let name = format!("pcmode-{state}-{w}x{h}-{}-{shot}.png", if dark { "dark" } else { "light" });
                    if let Err(e) = design::snapshot::save(&win, &dir.join(&name), None) {
                        eprintln!("{name}: {e}");
                    }
                    if adj.value() + adj.page_size() >= adj.upper() - 1.0 {
                        break;
                    }
                    adj.set_value(adj.upper() - adj.page_size());
                    pump(900);
                }
                win.destroy();
                pump(100);
            }
        }
    }
}
