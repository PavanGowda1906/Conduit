//! Home: the phone's name and how it is connected, and below that one of three things ([`face`]): the guide for a new
//! user, one card that leads back to a phone that is away, or the phone. That is Now Playing while something plays
//! ([`crate::ui::now_playing`], across the top or tall at the side), six quick controls (the phone's own switches
//! under "More"), recent alerts, and the cards for screenshots, the clipboard and storage. [`layout`] holds where
//! everything goes.
//!
//! Every control does what it says. One that can't yet stays readable, names the next step and explains it on a click
//! ([`tiles`]). PC Mode, the ringer, Do Not Disturb and Screenshot use adb: the cable, or the wireless bridge.
//!
//! Content (titles, artists, notification text) is shown, never logged.

pub mod face;
mod layout;
mod running;
mod tiles;

use crate::client::error_text;
use crate::design::icon::{self, sym};
use crate::design::widgets::pixel::{self, HomeCard, PillButton, Role, Tile, TileGrid};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::handoff::Handoff;
use crate::features::mount::MountStatus;
use crate::features::{self, notifications, policy, Features};
use crate::scrcpy_ui::{self, Scrcpy};
use crate::session;
use crate::state::{Changes, StateData};
use crate::ui::alerts::app_avatar;
use crate::ui::now_playing::{self, NowPlaying, Shape};
use crate::ui::{pairing, phones, Ctx, Section};
use adw::prelude::*;
use conduit_adb::Serial;
use conduit_ffi::{ConnState, NotificationItem, StorageInfo, WirelessStreamKind};
use conduit_scrcpy::config::CameraFacing;
use conduit_scrcpy::continue_here;
use conduit_scrcpy::dial::OwnCall;
use conduit_scrcpy::phone_app_update::Action;
use conduit_scrcpy::quick::PhoneQuickActions;
use conduit_scrcpy::system::SystemToggle;
use face::{Face, Step};
use gtk::{gdk, glib};
use layout::{Alerts, Arrangement, Player};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiles::{stream_line, Need, ON, OPENING};

// MARK: Pure helpers (tested)

/// Where the link stands, as Home presents it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The secret store has not answered yet.
    Loading,
    NotPaired,
    /// Paired, and the client is stopped or idle.
    Offline,
    /// Paired, and the tunnel is being set up again.
    Connecting,
    Live,
}

pub fn phase(d: &StateData) -> Phase {
    match &d.paired {
        None => Phase::Loading,
        Some(None) => Phase::NotPaired,
        Some(Some(_)) if d.is_active() => Phase::Live,
        Some(Some(_)) if d.client_alive && d.session.state != ConnState::Disconnected => Phase::Connecting,
        Some(Some(_)) if d.just_paired() => Phase::Connecting,
        Some(Some(_)) => Phase::Offline,
    }
}

/// Marketing version for an Android API level (`36` -> `16`).
pub fn android_release(sdk: u32) -> Option<&'static str> {
    Some(match sdk {
        28 => "9",
        29 => "10",
        30 => "11",
        31 => "12",
        32 => "12L",
        33 => "13",
        34 => "14",
        35 => "15",
        36 => "16",
        37 => "17",
        _ => return None,
    })
}

/// `now`, `4 min`, `2 h`, `3 d` (an alert's age; future times read as `now`).
pub fn age_text(now_ms: i64, then_ms: i64) -> String {
    policy::relative_time(then_ms, now_ms)
}

/// `45 min`, `2 h 10 min`, `1 d 3 h`.
pub fn duration_text(minutes: i64) -> String {
    let m = minutes.max(1);
    match m {
        0..=59 => format!("{m} min"),
        60..=1439 if m % 60 == 0 => format!("{} h", m / 60),
        60..=1439 => format!("{} h {} min", m / 60, m % 60),
        _ => format!("{} d {} h", m / 1440, (m % 1440) / 60),
    }
}

/// Battery readings over this session, for a time estimate (memory only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryTrend {
    pub charging: bool,
    pub first: (i64, u8),
    pub last: (i64, u8),
}

impl BatteryTrend {
    /// Folds a reading in. A change of charging state, or a level moving against the trend,
    /// restarts the measurement.
    pub fn observe(trend: Option<BatteryTrend>, now_ms: i64, level: u8, charging: bool) -> BatteryTrend {
        match trend {
            Some(t)
                if t.charging == charging
                    && ((charging && level >= t.last.1) || (!charging && level <= t.last.1)) =>
            {
                if level == t.last.1 {
                    t
                } else {
                    BatteryTrend { last: (now_ms, level), ..t }
                }
            }
            _ => BatteryTrend { charging, first: (now_ms, level), last: (now_ms, level) },
        }
    }

    /// `About 5 h 20 min left` / `Full in about 45 min`, once at least 2 points moved over at
    /// least 5 minutes; `None` before that.
    pub fn estimate(&self) -> Option<String> {
        let span = self.last.0 - self.first.0;
        let moved = if self.charging {
            i32::from(self.last.1) - i32::from(self.first.1)
        } else {
            i32::from(self.first.1) - i32::from(self.last.1)
        };
        if span < 5 * 60_000 || moved < 2 {
            return None;
        }
        let per_ms = f64::from(moved) / span as f64;
        let remaining = if self.charging { 100 - i32::from(self.last.1) } else { i32::from(self.last.1) };
        if remaining <= 0 {
            return None;
        }
        let minutes = (f64::from(remaining) / per_ms / 60_000.0).round() as i64;
        if minutes > 7 * 1440 {
            return None;
        }
        Some(if self.charging {
            format!("Full in about {}", duration_text(minutes))
        } else {
            format!("About {} left", duration_text(minutes))
        })
    }
}

/// The player's name, by its label in the phone's app list. That list arrives some seconds after the
/// connection.
pub fn media_app_name(label: Option<&str>) -> &str {
    label.map(str::trim).filter(|l| !l.is_empty()).unwrap_or("Now Playing")
}

/// `41.2 GB free of 128 GB`.
pub fn storage_line(s: &StorageInfo) -> String {
    format!("{} free of {}", policy::format_bytes(s.free_bytes), policy::format_bytes(s.total_bytes))
}

// MARK: adb-backed phone controls (shared with Alerts)

fn adb_need(ctx: &Ctx) -> Option<Need> {
    if adb_available(ctx) {
        None
    } else if ctx.adb().is_none() {
        Some(Need::Missing(NO_ADB.to_owned()))
    } else {
        Some(Need::of(&scrcpy_ui::get(ctx).wireless.status()))
    }
}

fn pc_need(ctx: &Ctx) -> Option<Need> {
    adb_need(ctx).or_else(|| scrcpy_ui::get(ctx).blocker().map(Need::Missing))
}

/// The next step for what goes through adb, in a few words, as on the tiles.
pub fn adb_waits(ctx: &Ctx) -> Option<&'static str> {
    pc_need(ctx).map(|n| n.line())
}

/// Whether an adb route to the paired phone exists right now (USB, or the verified wireless
/// bridge), so volume, ringer, Do Not Disturb and Screenshot can work.
pub fn adb_available(ctx: &Ctx) -> bool {
    if ctx.adb().is_none() {
        return false;
    }
    ctx.phone_serial().is_some() || scrcpy_ui::existing().is_some_and(|s| s.stream_target().is_some())
}

/// The quick-action runner and the phone's serial (USB first, else the verified bridge).
/// `create` builds the scrcpy controller when it does not exist yet.
pub fn adb_target(ctx: &Ctx, create: bool) -> Option<(Rc<Scrcpy>, Arc<PhoneQuickActions>, Serial)> {
    ctx.adb()?;
    let s = match scrcpy_ui::existing() {
        Some(s) => s,
        None if create || ctx.phone_serial().is_some() => scrcpy_ui::get(ctx),
        None => return None,
    };
    let serial = s.stream_target()?;
    let q = s.quick()?;
    Some((s, q, serial))
}

pub const ADB_HINT: &str = "Plug in the cable once. After that this also works over Wi-Fi.";

/// The Alerts badge for a design run: the same count the Alerts page shows.
pub fn demo_unread() -> u32 {
    let n = notifications::sample_items(policy::now_ms()).into_iter().filter(|i| !notifications::is_quiet(i)).count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

// MARK: What needs attention

/// What a notice's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Settings, scrolled to the phone's permissions.
    Permissions,
    /// Settings, scrolled to Screen over Wi-Fi.
    Wireless,
    /// The phone app is older than this one.
    PhoneApp(Action),
}

/// The mark of the line about the phone app.
const PHONE_APP: &str = sym::UPLOAD;

/// One thing that needs the user. Shown only while it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub symbol: &'static str,
    pub text: String,
    pub action: Option<(&'static str, Fix)>,
}

/// What needs attention while the phone is connected, most important first. `alerts_blocked`: the phone reported that
/// its notification listener is off.
pub fn notices(d: &StateData, alerts_blocked: bool) -> Vec<Notice> {
    let mut out = Vec::new();
    let mut add = |symbol, text: String, action| out.push(Notice { symbol, text, action });
    if let Some(note) = d.cable_note() {
        add(sym::USB, note, None);
    }
    if alerts_blocked {
        add(
            sym::ALERTS_OFF,
            "Notification access is off on the phone, so alerts and codes don't arrive.".to_owned(),
            Some(("How to fix", Fix::Permissions)),
        );
    }
    if d.permissions.is_some_and(|p| !p.all_files_access) {
        add(
            sym::FILES,
            "All files access is off on the phone, so its storage can't be opened here.".to_owned(),
            Some(("How to fix", Fix::Permissions)),
        );
    }
    out
}

/// An alert's title and text as Home shows them: hidden content says so, a one-time code reads as it came
/// (masked while Privacy Blur is on).
pub fn alert_texts(n: &NotificationItem) -> (String, String) {
    alert_texts_when(n, crate::features::transfers::is_private())
}

fn alert_texts_when(n: &NotificationItem, private: bool) -> (String, String) {
    if n.redacted {
        return ("Hidden for privacy".to_owned(), String::new());
    }
    let code = notifications::otp_for(n);
    let clean = |s: &str| {
        let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
        notifications::drawn_text(&one_line, code.as_deref(), private)
    };
    let (title, text) = (clean(&n.title), clean(&n.text));
    if title.is_empty() {
        (text, String::new())
    } else {
        (title, text)
    }
}

/// `/home/me/Phone` as `~/Phone`.
fn tilde(p: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

// MARK: The head of the page

/// What the head of Home says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeadView {
    title: String,
    status: String,
    live: bool,
    /// The name opens the phone's panel.
    panel: bool,
}

/// `lost` as in [`face::face`].
fn head_view(d: &StateData, now_ms: i64, lost: Option<Duration>) -> HeadView {
    let ph = phase(d);
    HeadView {
        title: match ph {
            Phase::Loading => "Conduit".to_owned(),
            Phase::NotPaired => "Welcome to Conduit".to_owned(),
            _ => d.phone_name(),
        },
        status: face::status_line(d, now_ms, lost),
        live: ph == Phase::Live,
        panel: d.is_paired(),
    }
}

// MARK: The page

#[derive(Debug, Clone, PartialEq)]
struct AlertLine {
    key: String,
    package: String,
    app: String,
    title: String,
    text: String,
    time: String,
    code: Option<String>,
    ongoing: bool,
}

/// What the list of alerts was built from.
type AlertsKey = (bool, bool, String, Vec<AlertLine>);

struct Home {
    root: glib::WeakRef<gtk::Widget>,
    ctx: Ctx,
    f: Rc<Features>,
    demo: bool,
    // Head.
    title: gtk::Label,
    name: gtk::MenuButton,
    name_mark: gtk::Widget,
    dot: gtk::Box,
    status: gtk::Label,
    batt_trend: Cell<Option<BatteryTrend>>,
    gear: gtk::Button,
    /// What needs attention, most important first (out when nothing does).
    notices: gtk::Box,
    notices_slide: gtk::Revealer,
    shown_notices: RefCell<Vec<Notice>>,
    media: Rc<NowPlaying>,
    place: Rc<Dashboard>,
    /// Stands in the dashboard's place until a phone is paired.
    guide: gtk::Widget,
    away: Away,
    running: Rc<running::RunningSection>,
    /// The card after a pairing.
    setup: gtk::Box,
    shown_face: Cell<Option<Face>>,
    /// When the running connection broke off.
    lost: Cell<Option<Instant>>,
    // Quick controls.
    t_mirror: Tile,
    t_pc: Tile,
    t_camera: Tile,
    t_send: Tile,
    t_mount: Tile,
    t_ring: Tile,
    /// The folder is opened once it is there: a click asked to see it.
    open_mount: Cell<bool>,
    /// Those the Mac has elsewhere, shown by "More".
    t_shot: Tile,
    t_continue: Tile,
    t_call: Tile,
    t_ringer: Tile,
    t_dnd: Tile,
    more: gtk::Button,
    more_slide: gtk::Revealer,
    dnd: Cell<Option<bool>>,
    /// The phone could be asked over adb when this was last drawn.
    had_adb: Cell<bool>,
    /// The ringer mode last read from the phone.
    ringer: RefCell<Option<String>>,
    shot_busy: Cell<bool>,
    // Cards.
    c_shots: HomeCard,
    shots_on: gtk::Switch,
    c_clip: HomeCard,
    clip_send: gtk::Button,
    clip_get: gtk::Button,
    clip_recent: gtk::Button,
    c_store: HomeCard,
    store_open: gtk::Button,
    store_browse: gtk::Button,
    storage: RefCell<Option<Result<StorageInfo, String>>>,
    storage_at: Cell<i64>,
    storage_loading: Cell<bool>,
    // Alerts.
    see_all: gtk::Button,
    see_dot: gtk::Label,
    clear_all: gtk::Button,
    alerts_box: gtk::Box,
    alerts_note: gtk::Label,
    shown_alerts: RefCell<Option<AlertsKey>>,
    drop: gtk::Label,
    syncing: Cell<bool>,
    pending: Cell<bool>,
    hooked_scrcpy: Cell<bool>,
}

/// What Home shows while the phone is away.
struct Away {
    root: gtk::Box,
    card: gtk::Widget,
    title: gtk::Label,
    text: gtk::Label,
    step: PillButton,
    clips: Tile,
    activity: Tile,
}

impl Away {
    fn new() -> (Away, TileGrid) {
        let line = |classes: &[&str]| {
            let l = text("", classes);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l
        };
        let title = line(&["cg-section-title", "cg-ink"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        let words = line(&["cg-body", "cg-ink-muted"]);
        words.set_max_width_chars(64);
        let step = PillButton::new("", "Try now", Role::Primary);
        step.button.set_halign(gtk::Align::Start);
        step.button.set_margin_top(10);
        let col = vbox(4);
        col.set_hexpand(true);
        col.append(&title);
        col.append(&words);
        col.append(&step.button);
        let row = hbox(14);
        row.add_css_class("px-card");
        let mark = pixel::circle(sym::PHONE, 40, 20, false).0;
        mark.set_valign(gtk::Align::Start);
        row.append(&mark);
        row.append(&col);
        let card = pixel::card(&row, pixel::CARD_RADIUS);
        let clips = Tile::new("history", "Recent clips");
        clips.set(false, true, "What was copied in the last hour", None);
        let activity = Tile::new("list_alt", "Activity");
        activity.set(false, true, "Files sent, calls and more", None);
        let grid = TileGrid::new(&[&clips, &activity], 2);
        let root = vbox(layout::SECTION_SPACING as i32);
        root.append(&card);
        root.append(&grid.root);
        root.set_visible(false);
        (Away { root, card: card.upcast(), title, text: words, step, clips, activity }, grid)
    }
}

fn hbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, gap)
}

fn vbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, gap)
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    let f = features::start(ctx);

    // ---- Head: the phone and how it is connected ----
    let title = text("", &["cg-hero-title", "cg-ink"]);
    title.set_wrap(true);
    title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    title.set_lines(2);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    let name_mark = icon::icon("expand_more", 18, false);
    name_mark.set_valign(gtk::Align::Center);
    let named = hbox(8);
    named.append(&title);
    named.append(&name_mark);
    let name = gtk::MenuButton::new();
    name.add_css_class("px-name");
    name.set_halign(gtk::Align::Start);
    name.set_child(Some(&named));
    name.set_popover(Some(&phones::popover(ctx)));
    let dot = hbox(0);
    dot.add_css_class("cg-dot");
    dot.set_valign(gtk::Align::Center);
    let status = text("", &["cg-body", "cg-numeric", "cg-ink-muted"]);
    status.set_wrap(true);
    let line = hbox(10);
    line.append(&dot);
    line.append(&status);
    let who = vbox(2);
    who.set_hexpand(true);
    who.set_valign(gtk::Align::Center);
    who.append(&name);
    who.append(&line);
    let gear = pixel::round_button(sym::SETTINGS, 19, "Settings (Ctrl+,)");
    gear.add_css_class("px-head");
    let head = hbox(12);
    head.set_size_request(-1, layout::HEADER_HEIGHT as i32);
    head.append(&who);
    head.append(&gear);

    let notices = vbox(8);
    let notices_slide = pixel::slide(&notices);
    // Ongoing or ringing call (opt-in Call alerts); hidden otherwise.
    let call = f.calls.home_card();

    let media = NowPlaying::new(ctx, &f);

    // ---- Quick controls ----
    let t_mirror = Tile::new(sym::PHONE, "Phone screen");
    let t_pc = Tile::new(sym::DESKTOP, "PC Mode");
    let t_camera = Tile::with_end(sym::CAMERA, "Phone camera", "cameraswitch");
    let t_send = Tile::new("upload_file", "Send to phone");
    let t_mount = Tile::new("folder_shared", "Show in Files");
    let t_ring = Tile::new(sym::RING, "Ring phone");
    let t_continue = Tile::new("open_in_new", continue_here::TITLE);
    let t_call = Tile::new("call", OwnCall::TITLE);
    let t_shot = Tile::new("screenshot", "Screenshot");
    let t_ringer = Tile::new("vibration", "Ringer");
    let t_dnd = Tile::new("do_not_disturb_on", "Do Not Disturb");
    let tiles = TileGrid::new(&[&t_mirror, &t_pc, &t_camera, &t_send, &t_mount, &t_ring], 3);
    let more_tiles = TileGrid::new(&[&t_continue, &t_call, &t_shot, &t_ringer, &t_dnd], 3);
    more_tiles.root.set_margin_top(12);
    let more_slide = pixel::slide(&more_tiles.root);
    let more = pixel::link("More", false);
    let quick_head = pixel::section_head("Quick controls");
    quick_head.set_margin_bottom(12);
    quick_head.append(&more);
    let quick = vbox(0);
    quick.set_hexpand(true);
    quick.append(&quick_head);
    quick.append(&tiles.root);
    quick.append(&more_slide);

    // ---- Cards ----
    let shots_on = crate::design::widgets::controls::pixel_switch();
    set_accessible_label(&shots_on, "Photos and screenshots", false);
    let c_shots = HomeCard::new("screenshot", "Photos and screenshots", &shots_on);
    let pair = |a: &gtk::Button, b: &gtk::Button| {
        let r = hbox(8);
        r.append(a);
        r.append(b);
        r
    };
    let clip_send = PillButton::new("", "Send", Role::Surface).button;
    set_accessible_label(&clip_send, "Send this computer's clipboard to the phone", true);
    let clip_get = PillButton::new("", "Get", Role::Surface).button;
    set_accessible_label(&clip_get, "Get the phone's clipboard", true);
    let clip_recent = pixel::round_button("history", 18, "Recent clips");
    let clip_buttons = pair(&clip_send, &clip_get);
    clip_buttons.append(&clip_recent);
    let c_clip = HomeCard::new(sym::CLIPBOARD, "Clipboard", &clip_buttons);
    let store_open = pixel::round_button("open_in_new", 18, "Open the phone's folder");
    let store_browse = pixel::round_button(sym::FILES, 18, "Browse the phone's files");
    let c_store = HomeCard::new("storage", "Storage", &pair(&store_open, &store_browse));

    // ---- Alerts ----
    let see_all = pixel::link("See all", false);
    let see_dot = text("·", &["cg-ink-muted"]);
    let clear_all = pixel::link("Clear all", true);
    let alerts_head = pixel::section_head("Recent alerts");
    alerts_head.append(&see_all);
    alerts_head.append(&see_dot);
    alerts_head.append(&clear_all);
    let alerts_box = vbox(2);
    let alerts_note = text("", &["cg-caption", "cg-ink-muted"]);
    let alerts = vbox(10);
    alerts.append(&alerts_head);
    alerts.append(&alerts_box);
    alerts.append(&alerts_note);

    // ---- Layout ----
    let gap = layout::SECTION_SPACING as i32;
    let body = vbox(0);
    body.set_margin_top(layout::TOP_PADDING as i32);
    body.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    body.append(&head);
    // Each has the space above it inside, so nothing jumps when it slides.
    notices.set_margin_top(gap);
    body.append(&notices_slide);
    call.set_margin_top(gap);
    body.append(&call);
    let setup = crate::ui::phone_ready::build(ctx, gap);
    let setup_room = vbox(0);
    setup_room.append(&setup);
    body.append(&setup_room);
    let running = running::RunningSection::new(ctx, &f);
    running.root.set_margin_top(gap);
    body.append(&running.root);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&body));
    let drop = gtk::Label::new(None);
    drop.add_css_class("px-drop");
    drop.set_can_target(false);
    drop.set_visible(false);
    for m in ["top", "start", "end", "bottom"] {
        drop.set_property(&format!("margin-{m}"), 8);
    }
    let over = gtk::Overlay::new();
    over.set_child(Some(&scroll));
    over.add_overlay(&drop);
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(360, 320);
    bin.set_child(Some(&over));
    let cards = [&c_shots.root, &c_clip.root, &c_store.root];
    let (away, away_tiles) = Away::new();
    let place = Dashboard::new(ctx, &media, &body, &quick, [tiles, more_tiles, away_tiles], &alerts, cards);
    place.follow(&bin, &scroll);
    let guide = crate::ui::first_steps::build(ctx);
    for w in [place.root.upcast_ref::<gtk::Widget>(), away.root.upcast_ref(), &guide] {
        w.set_margin_top(gap);
    }
    body.append(&away.root);
    body.append(&guide);

    let home = Rc::new(Home {
        root: bin.upcast_ref::<gtk::Widget>().downgrade(),
        ctx: ctx.clone(),
        f: Rc::clone(&f),
        demo: crate::design::demo::enabled(),
        title,
        name,
        name_mark,
        dot,
        status,
        batt_trend: Cell::new(None),
        gear,
        notices,
        notices_slide,
        shown_notices: RefCell::default(),
        media,
        place,
        guide,
        away,
        running,
        setup: setup_room,
        shown_face: Cell::new(None),
        lost: Cell::new(None),
        t_mirror,
        t_pc,
        t_camera,
        t_send,
        t_mount,
        t_ring,
        open_mount: Cell::new(false),
        t_shot,
        t_continue,
        t_call,
        t_ringer,
        t_dnd,
        more,
        more_slide,
        dnd: Cell::new(None),
        had_adb: Cell::new(false),
        ringer: RefCell::new(None),
        shot_busy: Cell::new(false),
        c_shots,
        shots_on,
        c_clip,
        clip_send,
        clip_get,
        clip_recent,
        c_store,
        store_open,
        store_browse,
        storage: RefCell::new(None),
        storage_at: Cell::new(0),
        storage_loading: Cell::new(false),
        see_all,
        see_dot,
        clear_all,
        alerts_box,
        alerts_note,
        shown_alerts: RefCell::new(None),
        drop,
        syncing: Cell::new(false),
        pending: Cell::new(false),
        hooked_scrcpy: Cell::new(false),
    });
    home.wire();
    add_send_drop(&home.f.handoff, &home.drop, &bin);
    {
        // For the design pictures: Recent Clips over the page, and gone again.
        let (ctx, clipboard) = (ctx.clone(), Rc::clone(&home.f.clipboard));
        crate::design::snapshot::scene(Section::Home, "clips", move || {
            // Nothing drives the opening animation in a picture run.
            crate::design::snapshot::freeze_motion();
            crate::ui::recent_clips::present(&ctx, &clipboard);
        });
        let ctx = home.ctx.clone();
        let close = move || {
            if let Some(d) = ctx.window().and_then(|w| w.visible_dialog()) {
                d.close();
            }
        };
        crate::design::snapshot::scene(Section::Home, "after-clips", close.clone());
        let ctx = home.ctx.clone();
        crate::design::snapshot::scene(Section::Home, "send", move || crate::ui::send_sheet::present(&ctx));
        crate::design::snapshot::scene(Section::Home, "after-send", close);
    }
    {
        let weak = Rc::downgrade(&home);
        home.place.changed.replace(Some(Box::new(move || {
            if let Some(h) = weak.upgrade() {
                h.schedule();
            }
        })));
    }
    {
        let weak = Rc::downgrade(&home);
        bin.connect_map(move |_| {
            if let Some(h) = weak.upgrade() {
                h.on_shown();
            }
        });
    }
    {
        let keep = Rc::clone(&home);
        bin.connect_destroy(move |_| {
            let _ = &keep;
        });
    }
    home.render();
    bin.upcast()
}

impl Home {
    fn wire(self: &Rc<Self>) {
        let ctx = &self.ctx;
        let go = |b: &gtk::Button, f: fn(&Rc<Home>)| {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    f(&h);
                }
            });
        };
        go(&self.gear, |h| h.ctx.navigate(Section::Settings));
        go(&self.away.step.button, |h| match h.ctx.state.with(face::away).and_then(|a| a.button) {
            Some((_, Step::Connect)) => session::toggle_connection(&h.ctx),
            Some((_, Step::TryNow)) => session::try_now(&h.ctx),
            Some((_, Step::PairAgain)) => {
                if let Some(p) = h.ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone())) {
                    pairing::present_again(&h.ctx, &p);
                }
            }
            None => {}
        });
        go(&self.away.clips.button, |h| crate::ui::recent_clips::present(&h.ctx, &h.f.clipboard));
        go(&self.away.activity.button, |h| h.ctx.navigate(Section::Activity));

        go(&self.t_mirror.button, |h| {
            scrcpy_ui::toggle_mirror(&h.ctx);
            h.hook_scrcpy();
            h.settle();
        });
        go(&self.t_pc.button, |h| {
            if h.demo {
                return crate::ui::window::show_mirror_page(&h.ctx, "pcmode");
            }
            let pc = &scrcpy_ui::get(&h.ctx).pcmode;
            if let Some(need) = h.pc_need().filter(|_| !pc.is_active() && !pc.is_starting()) {
                return h.explain(&need, "PC Mode");
            }
            pc.toggle();
            h.hook_scrcpy();
            h.settle();
        });
        go(&self.t_camera.button, |h| {
            // Over adb, or in this app over the encrypted link: the camera picks.
            scrcpy_ui::get(&h.ctx).camera.toggle();
            h.hook_scrcpy();
            h.settle();
        });
        if let Some(b) = &self.t_camera.end {
            go(b, |_| {
                if let Some(front) = switchable_lens() {
                    switch_camera(!front);
                }
            });
        }
        go(&self.t_send.button, |h| crate::ui::send_sheet::present(&h.ctx));
        go(&self.t_mount.button, |h| {
            if h.f.mount.mountpoint().is_some() {
                h.f.mount.unmount_by_user();
            } else if h.no_fuse() {
                h.explain(&Need::Missing(NO_FUSE.to_owned()), "The phone's folder");
            } else {
                h.open_mount.set(true);
                h.f.mount.mount();
            }
        });
        go(&self.t_ring.button, |h| session::toggle_ring(&h.ctx));
        go(&self.t_continue.button, |h| {
            if h.demo || h.quick(continue_here::TITLE).is_some() {
                h.f.app_windows.continue_here();
            }
        });
        go(&self.t_call.button, |h| {
            if h.demo || h.quick("Calling a number").is_some() {
                crate::ui::call_sheet::present(&h.ctx, None);
            }
        });
        go(&self.t_shot.button, Home::screenshot);
        go(&self.t_ringer.button, Home::cycle_ringer);
        go(&self.t_dnd.button, Home::toggle_dnd);
        go(&self.more, |h| {
            let on = !h.more_slide.reveals_child();
            pixel::set_open(&h.more_slide, on);
            h.more.set_label(if on { "Less" } else { "More" });
            h.render_notices();
            h.render_controls();
            if on {
                h.read_dnd();
            }
        });

        go(&self.clip_send, |h| h.f.clipboard.push_to_phone());
        go(&self.clip_get, |h| h.f.clipboard.pull_from_phone());
        go(&self.clip_recent, |h| crate::ui::recent_clips::present(&h.ctx, &h.f.clipboard));
        go(&self.store_browse, |h| h.ctx.navigate(Section::Files));
        go(&self.store_open, |h| {
            if let Some(at) = h.f.mount.mountpoint() {
                h.f.handoff.open_local(&at, false);
            }
        });
        {
            let weak = Rc::downgrade(self);
            self.shots_on.connect_active_notify(move |s| {
                let Some(h) = weak.upgrade().filter(|h| !h.syncing.get()) else { return };
                let on = s.is_active();
                h.ctx.update_settings(move |s| s.screenshot_popups = on);
            });
        }
        go(&self.see_all, |h| h.ctx.navigate(Section::Alerts));
        go(&self.clear_all, |h| h.f.notifications.clear_all_undoable());

        // Live sources.
        if self.demo {
            // Where the player stands is a setting, with sample data too.
            let weak = Rc::downgrade(self);
            ctx.state.listen(move |_, ch| {
                if let Some(h) = weak.upgrade().filter(|_| ch.contains(Changes::SETTINGS)) {
                    h.schedule();
                }
            });
            return;
        }
        let weak = Rc::downgrade(self);
        let was_active = Cell::new(ctx.state.with(|d| d.is_active()));
        ctx.hub.subscribe(move |ev| {
            if let (crate::client::HubEvent::PhoneChanged, Some(h)) = (ev, weak.upgrade()) {
                // Another phone: nothing measured on the previous one counts.
                h.batt_trend.set(None);
                h.storage.replace(None);
                h.storage_at.set(0);
                h.dnd.set(None);
                h.ringer.replace(None);
                h.media.forget();
            }
        });
        let weak = Rc::downgrade(self);
        ctx.state.listen(move |d: &StateData, ch: Changes| {
            let Some(h) = weak.upgrade() else { return };
            let active = d.is_active();
            if was_active.replace(active) != active {
                h.storage_at.set(0);
                h.dnd.set(None);
                h.ringer.replace(None);
                h.lost.set((!active).then(Instant::now));
                if !active {
                    h.media.forget();
                    let weak = Rc::downgrade(&h);
                    glib::timeout_add_local_once(face::SHORT_LOSS, move || {
                        if let Some(h) = weak.upgrade() {
                            h.schedule();
                        }
                    });
                }
            }
            if phase(d) == Phase::Offline {
                // Ended on purpose: it is not on its way back.
                h.lost.set(None);
            }
            h.media.keep(h.lost.get().is_some());
            if ch.contains(Changes::TELEMETRY) {
                if let Some(t) = d.telemetry.as_ref().filter(|_| active && !d.telemetry_stale) {
                    let b = &t.battery;
                    h.batt_trend.set(Some(BatteryTrend::observe(
                        h.batt_trend.get(),
                        policy::now_ms(),
                        b.level_pct.min(100),
                        b.is_charging,
                    )));
                }
            }
            h.schedule();
        });
        for obs in [
            &self.f.notifications.changed,
            &self.f.clipboard.changed,
            &self.f.handoff.changed,
            &self.f.phone_sound.changed,
        ] {
            let weak = Rc::downgrade(self);
            obs.add(move || {
                if let Some(h) = weak.upgrade() {
                    h.schedule();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.f.mount.changed.add(move || {
            let Some(h) = weak.upgrade() else { return };
            if h.f.mount.status() != MountStatus::Mounting && h.open_mount.take() {
                if let Some(at) = h.f.mount.mountpoint() {
                    h.f.handoff.open_local(&at, false);
                }
            }
            h.schedule();
        });
        let weak = Rc::downgrade(self);
        self.f.app_windows.changed.add(move || {
            if let Some(h) = weak.upgrade() {
                h.schedule();
            }
        });
        // Each step of it at once, and only its own line.
        let weak = Rc::downgrade(self);
        self.f.notifications.running_changed.add(move || {
            if let Some(h) = weak.upgrade().filter(|h| h.shown_face.get() == Some(Face::Connected) && h.live()) {
                h.render_running();
            }
        });
        // An app icon arrived: the rows are rebuilt with it.
        let weak = Rc::downgrade(self);
        self.f.notifications.icons_changed.add(move || {
            if let Some(h) = weak.upgrade() {
                h.shown_alerts.replace(None);
                h.running.forget_rows();
                h.schedule();
            }
        });
        self.hook_scrcpy();
        // Ages, the pending-play timeout and storage freshness.
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(20, move || match weak.upgrade() {
            Some(h) => {
                h.schedule();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    fn hook_scrcpy(self: &Rc<Self>) {
        if self.hooked_scrcpy.get() {
            return;
        }
        if let Some(s) = scrcpy_ui::existing() {
            self.hooked_scrcpy.set(true);
            let weak = Rc::downgrade(self);
            s.changed.add(move || {
                if let Some(h) = weak.upgrade() {
                    h.schedule();
                }
            });
        }
    }

    /// Re-renders after an action settles (a refused start shows its real state).
    fn settle(self: &Rc<Self>) {
        for ms in [300, 1200] {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                if let Some(h) = weak.upgrade() {
                    h.schedule();
                }
            });
        }
    }

    /// Renders on the next idle turn; not at all while Home is off screen (it renders when shown).
    fn schedule(self: &Rc<Self>) {
        if !self.root.upgrade().is_some_and(|r| r.is_mapped()) || self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(h) = weak.upgrade() {
                h.pending.set(false);
                h.render();
            }
        });
    }

    fn on_shown(self: &Rc<Self>) {
        self.hook_scrcpy();
        self.load_storage(false);
        self.read_dnd();
        self.render();
    }

    fn live(&self) -> bool {
        self.demo || self.ctx.state.with(|d| d.is_active())
    }

    /// What Screenshot, the ringer and Do Not Disturb wait for.
    fn adb_need(&self) -> Option<Need> {
        adb_need(&self.ctx).filter(|_| !self.demo)
    }

    fn pc_need(&self) -> Option<Need> {
        pc_need(&self.ctx).filter(|_| !self.demo)
    }

    fn no_fuse(&self) -> bool {
        self.ctx.state.with(|d| d.caps.as_ref().is_some_and(|c| !c.fuse))
    }

    // MARK: Actions

    /// What `what` waits for, and how to get it.
    fn explain(&self, need: &Need, what: &str) {
        let (title, words) = need.explain(what);
        let alert = adw::AlertDialog::new(Some(&title), Some(&words));
        alert.add_response("close", "Close");
        alert.set_close_response("close");
        if need.in_settings() {
            alert.add_response("settings", "Open Settings");
            alert.set_response_appearance("settings", adw::ResponseAppearance::Suggested);
            let ctx = self.ctx.clone();
            alert.connect_response(Some("settings"), move |_, _| crate::ui::settings::show_category(&ctx, "wireless"));
        }
        alert.present(self.ctx.front_window().as_ref());
    }

    /// The runner of a quick action, else says what it waits for.
    fn quick(&self, what: &str) -> Option<(Rc<Scrcpy>, Arc<PhoneQuickActions>, Serial)> {
        let target = adb_target(&self.ctx, true);
        if target.is_none() {
            self.explain(&self.adb_need().unwrap_or(Need::Cable), what);
        }
        target
    }

    fn screenshot(self: &Rc<Self>) {
        if self.shot_busy.get() {
            return;
        }
        let Some((_, q, serial)) = self.quick("Screenshot") else { return };
        self.shot_busy.set(true);
        self.render_controls();
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(async move { q.screenshot(&serial, None).await }, move |r| {
            let Some(h) = weak.upgrade() else { return };
            h.shot_busy.set(false);
            h.schedule();
            match r {
                Ok(Some(mut png)) => {
                    let Ok(picture) = gdk::Texture::from_bytes(&glib::Bytes::from(&png[..])) else {
                        png.fill(0);
                        h.ctx.toast("The phone did not return a usable image");
                        return;
                    };
                    let bytes = png.len();
                    // Through the clipboard sync so its echo guard keeps Auto-Sync from sending it back.
                    let (ctx, handoff) = (h.ctx.clone(), Rc::clone(&h.f.handoff));
                    h.f.clipboard.copy_image_then("image/png", png, move |there| {
                        if there {
                            handoff.record_screen_copy(&picture, bytes);
                        }
                        ctx.toast(if there { "Phone screenshot copied to the clipboard" } else { "Could not copy the phone's screenshot" });
                    });
                }
                Ok(None) => {}
                Err(e) => h.ctx.toast(&format!(
                    "Could not capture the phone screen: {}",
                    crate::scrcpy_ui::tasks::error_text(&e)
                )),
            }
        });
    }

    fn cycle_ringer(self: &Rc<Self>) {
        let Some((_, q, serial)) = self.quick("The ringer") else { return };
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(async move { q.cycle_ringer(&serial).await }, move |r| {
            let Some(h) = weak.upgrade() else { return };
            match r {
                Ok(m) => {
                    h.ringer.replace(Some(m.title.trim_start_matches("Ringer: ").to_owned()));
                    h.schedule();
                    h.ctx.toast(&m.title);
                }
                Err(e) => h.ctx.toast(&format!(
                    "Could not change the ringer: {}",
                    crate::scrcpy_ui::tasks::error_text(&e)
                )),
            }
        });
    }

    fn read_dnd(self: &Rc<Self>) {
        if self.demo || !self.live() {
            return;
        }
        let Some((_, q, serial)) = adb_target(&self.ctx, false) else { return };
        let weak = Rc::downgrade(self);
        let gen = self.ctx.hub.generation();
        self.ctx.hub.spawn(async move { q.system_state(&serial).await }, move |r| {
            let Some(h) = weak.upgrade().filter(|h| h.ctx.hub.generation() == gen) else { return };
            if let Ok(s) = r {
                h.dnd.set(s.do_not_disturb);
                h.ringer.replace(s.ringer.map(|r| r.title().to_owned()));
                h.schedule();
            }
        });
    }

    fn toggle_dnd(self: &Rc<Self>) {
        let Some((s, q, serial)) = self.quick("Do Not Disturb") else { return };
        let link = s.pcmode.link_context(&serial);
        let weak = Rc::downgrade(self);
        self.t_dnd.set(false, true, "Asking the phone…", None);
        self.ctx.hub.spawn(
            async move {
                let r = q.toggle_system(&serial, SystemToggle::DoNotDisturb, link).await;
                let state = q.system_state(&serial).await.ok().and_then(|s| s.do_not_disturb);
                (r, state)
            },
            move |(r, state)| {
                let Some(h) = weak.upgrade() else { return };
                match r {
                    Ok(m) => h.ctx.toast(&m.title),
                    Err(e) => h.ctx.toast(&format!(
                        "Do Not Disturb not changed: {}",
                        crate::scrcpy_ui::tasks::error_text(&e)
                    )),
                }
                h.dnd.set(state);
                h.schedule();
            },
        );
    }

    fn load_storage(self: &Rc<Self>, force: bool) {
        if self.demo || !self.live() || self.storage_loading.get() {
            return;
        }
        let now = policy::now_ms();
        if !force && now - self.storage_at.get() < 60_000 {
            return;
        }
        self.storage_loading.set(true);
        let gen = self.ctx.hub.generation();
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            |c| async move { c.vfs_storage_summary().await },
            move |r| {
                let Some(h) = weak.upgrade() else { return };
                h.storage_loading.set(false);
                // An answer from the phone that was active before counts for nothing.
                if h.ctx.hub.generation() != gen {
                    return;
                }
                h.storage_at.set(policy::now_ms());
                h.storage.replace(Some(r.map_err(|e| error_text(&e))));
                h.schedule();
            },
        );
    }

    // MARK: Rendering

    fn render(self: &Rc<Self>) {
        self.syncing.set(true);
        let lost = self.lost.get().map(|t| t.elapsed());
        let face = if self.demo { Face::Connected } else { self.ctx.state.with(|d| face::face(d, lost)) };
        self.show_face(face);
        // One card leads back to a phone that is away, unless the setup goes on over the cable.
        self.setup.set_visible(face != Face::Away || crate::ui::phone_ready::in_reach(&self.ctx));
        self.render_head(lost);
        match face {
            Face::Guide => {}
            Face::Away => {
                self.media.keep(false);
                self.render_away();
            }
            Face::Connected if self.live() => {
                self.render_running();
                self.media.render();
                self.render_controls();
                self.render_cards();
                self.render_alerts();
            }
            // A short loss: all of it stays as it was.
            Face::Connected => {}
        }
        self.render_notices();
        self.place.arrange();
        self.running.set_narrow(self.place.size().2 == 2);
        self.syncing.set(false);
        if self.live() && policy::now_ms() - self.storage_at.get() >= 60_000 {
            self.load_storage(false);
        }
    }

    fn show_face(&self, face: Face) {
        if face != Face::Connected {
            self.running.show(&[]);
        }
        let was = self.shown_face.replace(Some(face));
        if was == Some(face) {
            return;
        }
        for (w, on) in [
            (&self.guide, face == Face::Guide),
            (self.away.root.upcast_ref(), face == Face::Away),
            (self.place.root.upcast_ref(), face == Face::Connected),
        ] {
            w.set_visible(on);
            if on && was.is_some() {
                crate::design::motion::enter(w, Duration::ZERO);
            }
        }
    }

    fn render_away(&self) {
        let v = self.ctx.state.with(face::away);
        self.away.card.set_visible(v.is_some());
        let Some(v) = v else { return };
        self.away.title.set_text(&v.title);
        self.away.text.set_text(&v.text);
        self.away.step.button.set_visible(v.button.is_some());
        if let Some((word, _)) = v.button {
            self.away.step.set("", word, Role::Primary);
        }
    }

    fn render_head(&self, lost: Option<Duration>) {
        let v = if self.demo {
            HeadView {
                title: crate::design::demo::DEVICE_NAME.to_owned(),
                status: "Connected by cable · 82%, charging".to_owned(),
                live: true,
                panel: true,
            }
        } else {
            self.ctx.state.with(|d| head_view(d, policy::now_ms(), lost))
        };
        self.title.set_text(&v.title);
        self.name.set_sensitive(v.panel);
        self.name_mark.set_visible(v.panel);
        let said = if v.panel { format!("{}. Phones and connection", v.title) } else { v.title.clone() };
        set_accessible_label(&self.name, &said, false);
        pixel::toggle_class(&self.dot, "cg-route-usb", v.live);
        pixel::toggle_class(&self.dot, "cg-offline", !v.live);
        self.dot.set_visible(v.panel);
        self.status.set_text(&v.status);
        let left = self.batt_trend.get().filter(|_| v.live).and_then(|t| t.estimate());
        self.status.set_tooltip_text(left.as_deref());
    }

    fn render_notices(self: &Rc<Self>) {
        let live = !self.demo && self.live();
        let update = crate::phone_app_update::line(&self.ctx).filter(|_| !self.demo);
        let busy = update.as_ref().is_some_and(|u| u.1);
        let mut next = Vec::new();
        if let Some((l, _)) = update {
            next.push(Notice { symbol: PHONE_APP, text: l.text, action: l.button.map(|(word, a)| (word, Fix::PhoneApp(a))) });
        }
        if live {
            // Notification access has its own line under Recent alerts.
            next.extend(self.ctx.state.with(|d| notices(d, false)));
            next.extend(self.f.phone_sound.problem().map(|text| Notice { symbol: sym::INFO, text, action: None }));
            // One tile says it by itself; for all of them the sentence stands above.
            if let Some(need) = self.adb_need().filter(|_| self.more_slide.reveals_child()) {
                let action = need.in_settings().then_some(("Open Settings", Fix::Wireless));
                let text = need.notice(&phones::listed(&["PC Mode", "Screenshot", "Ringer", "Do Not Disturb"]));
                next.extend(text.map(|text| Notice { symbol: sym::USB, text, action }));
            }
        } else if self.shown_face.get() == Some(Face::Connected) && !self.demo {
            // A short loss: all of it stays as it was, but the phone app's update causes one and goes on.
            next.extend(self.shown_notices.borrow().iter().filter(|n| n.symbol != PHONE_APP).cloned());
        }
        if *self.shown_notices.borrow() == next {
            return;
        }
        pixel::set_open(&self.notices_slide, !next.is_empty());
        if next.is_empty() {
            // They go with the slide.
            self.shown_notices.replace(next);
            return;
        }
        clear(&self.notices);
        for n in &next {
            let row = pixel::banner(n.symbol, &n.text);
            row.add_css_class("px-note");
            if busy && n.symbol == PHONE_APP {
                row.append(&gtk::Spinner::builder().spinning(true).valign(gtk::Align::Center).build());
            }
            if let Some((title, fix)) = n.action {
                let b = PillButton::new("", title, Role::Tonal).button;
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    let Some(h) = weak.upgrade() else { return };
                    match fix {
                        Fix::PhoneApp(what) => crate::phone_app_update::run(what),
                        Fix::Permissions => crate::ui::settings::show_category(&h.ctx, "permissions"),
                        Fix::Wireless => crate::ui::settings::show_category(&h.ctx, "wireless"),
                    }
                });
                row.append(&b);
            }
            self.notices.append(&row);
        }
        self.shown_notices.replace(next);
    }

    /// Only while the phone is connected.
    fn render_controls(self: &Rc<Self>) {
        let adb = !self.demo && adb_available(&self.ctx);
        let wireless =
            |kind| crate::wireless_video::existing().filter(|v| v.is_active(kind)).map(|v| v.phase());

        let on = mirror_on();
        let opening = crate::mirror::is_screen_opening();
        let line = stream_line(wireless(WirelessStreamKind::Mirror), on, on && opening, "See and use it here");
        self.t_mirror.set(on, true, line, None);

        let pc = scrcpy_ui::existing().filter(|_| !self.demo);
        let (on, starting) = pc.map_or((false, false), |s| (s.pcmode.is_active(), s.pcmode.is_starting()));
        let need = self.pc_need().filter(|_| !on && !starting);
        self.t_pc.set_waiting(need.is_some());
        self.t_pc.set(on || starting, true, match &need {
            _ if starting => OPENING,
            _ if on => ON,
            Some(n) => n.line(),
            None => "Phone apps on a desktop",
        }, None);

        let on = camera_on();
        let line = stream_line(wireless(WirelessStreamKind::Camera), on, false, "As a picture or webcam");
        self.t_camera.set(on, true, line, None);
        // A tour's picture has no camera behind it.
        let lens = switchable_lens().filter(|_| !self.demo);
        self.t_camera.set_end(lens.map(|front| if front { "Switch to back camera" } else { "Switch to front camera" }));

        let send = self.f.handoff.status().unwrap_or_else(|| "A file or a link".to_owned());
        self.t_send.set(self.f.handoff.is_sending(), true, &send, None);

        let m = &self.f.mount;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let (on, line, at) = match m.status() {
            MountStatus::Mounted(p) => (true, "On, click to hide".to_owned(), Some(tilde(&p, home.as_deref()))),
            MountStatus::Mounting => (false, OPENING.to_owned(), None),
            MountStatus::Unmounting => (false, "Hiding…".to_owned(), None),
            MountStatus::Unmounted if self.no_fuse() => (false, "Something is missing here".to_owned(), None),
            MountStatus::Unmounted => (false, m.error().unwrap_or_else(|| "The phone as a folder".to_owned()), None),
        };
        self.t_mount.set_waiting(!on && self.no_fuse());
        self.t_mount.set(on, true, &line, at.as_deref());

        let ringing = self.ctx.state.with(|d| d.is_ringing());
        self.t_ring.set_title(if ringing { "Stop ringing" } else { "Ring phone" });
        self.t_ring.set(ringing, true, if ringing { "The phone is ringing" } else { "Find it by its sound" }, None);

        // A cable or bridge that just came: read what the tiles show. Without one nothing is known.
        if self.had_adb.replace(adb) != adb && !self.demo {
            if adb {
                self.read_dnd();
            } else {
                self.dnd.set(None);
                self.ringer.replace(None);
            }
        }
        let need = self.adb_need();
        let words = |ready: &'static str| need.as_ref().map_or(ready, Need::line);
        let moves = self.f.app_windows.moves_apps();
        self.t_continue.set_waiting(need.is_some());
        let (ready, line) = match self.f.app_windows.is_bringing() {
            true => (false, continue_here::MOVING),
            false => (true, words(continue_here::LINE)),
        };
        self.t_continue.set(false, ready, line, Some(if moves { continue_here::DETAIL } else { continue_here::WHOLE_SCREEN_LINE }));
        for t in [&self.t_call, &self.t_shot, &self.t_ringer, &self.t_dnd] {
            t.set_waiting(need.is_some());
        }
        self.t_call.set(false, true, words("The phone dials it"), None);
        let shot = self.shot_busy.get();
        self.t_shot.set(shot, true, if shot { "Taking it…" } else { words("Copy the phone's screen") }, None);
        let ringer = self.ringer.borrow().clone();
        self.t_ringer.set(false, true, ringer.as_deref().unwrap_or(words("Ring, vibrate or silent")), None);
        let dnd = self.dnd.get();
        self.t_dnd.set_symbol(if dnd == Some(true) { "do_not_disturb_on" } else { "do_not_disturb_off" });
        self.t_dnd.set(dnd == Some(true), true, match dnd {
            Some(true) => "On",
            Some(false) => "Off",
            None => words("Turn it on or off"),
        }, None);
    }

    fn render_cards(&self) {
        let live = self.live();
        let (shots, copy) = {
            let s = self.ctx.settings.borrow();
            (s.screenshot_popups, s.auto_copy_screenshots)
        };
        if self.shots_on.is_active() != shots {
            self.shots_on.set_active(shots);
        }
        self.c_shots.set(shots, match (shots, copy) {
            (true, true) => "Appear here, ready to paste",
            (true, false) => "Appear here",
            _ => "Off",
        });

        let clip = &self.f.clipboard;
        let busy = clip.is_busy();
        let backend = clip.has_backend();
        self.c_clip.set(false, &clip.status().unwrap_or_else(|| {
            if busy {
                "Working…"
            } else if backend {
                "Between the phone and here"
            } else {
                "Install wl-clipboard (Wayland) or xclip (X11)"
            }
            .to_owned()
        }));
        self.clip_send.set_sensitive(live && backend && !busy);
        self.clip_get.set_sensitive(live && !busy);

        let storage = if self.demo {
            Some(Ok(StorageInfo { total_bytes: 128_000_000_000, used_bytes: 87_000_000_000, free_bytes: 41_000_000_000, all_files_access: true }))
        } else {
            self.storage.borrow().clone()
        };
        let known = storage.as_ref().and_then(|s| s.as_ref().ok()).filter(|s| s.total_bytes > 0);
        self.c_store.set(known.is_some(), &match (&storage, known) {
            (_, Some(s)) => storage_line(s),
            (Some(Err(e)), _) => e.clone(),
            _ if live => "Loading…".to_owned(),
            _ => "Connect your phone".to_owned(),
        });
        self.c_store.set_warning(known.filter(|s| !s.all_files_access).map(|_| "All files access is off"));
        self.c_store.set_progress(known.map(|s| s.used_bytes as f64 / s.total_bytes as f64));
        self.store_open.set_visible(self.f.mount.mountpoint().is_some());
    }

    fn alert_items(&self) -> Vec<NotificationItem> {
        let (a, _) = self.f.notifications.sections();
        if self.demo && a.is_empty() {
            let items = notifications::sample_items(policy::now_ms());
            return policy::split_sections(items, notifications::is_quiet, |i| i.post_time_ms, |i| i.key.clone()).0;
        }
        a
    }

    fn render_running(&self) {
        let mut all = self.f.notifications.running();
        if self.demo && all.is_empty() {
            all = features::running::list(notifications::sample_items(policy::now_ms()).iter());
        }
        self.running.show(&all);
    }

    fn render_alerts(self: &Rc<Self>) {
        let live = self.live();
        let row = self.place.alerts_side_by_side();
        let items = self.alert_items();
        let lines: Vec<AlertLine> = items
            .iter()
            .take(3)
            .map(|n| {
                // Without a title the text stands alone, as text.
                let (title, body) = match alert_texts(n) {
                    (only, none) if n.redacted || n.title.trim().is_empty() => (none, only),
                    both => both,
                };
                AlertLine {
                    key: n.key.clone(),
                    package: n.package.clone(),
                    app: notifications::app_name(n).to_owned(),
                    title,
                    text: body,
                    time: clock(n.post_time_ms),
                    code: notifications::otp_for(n).filter(|_| !n.redacted),
                    ongoing: n.is_ongoing,
                }
            })
            .collect();
        // Silent ones are not listed here, but there is something to see and to clear.
        let any = !lines.is_empty() || self.f.notifications.count() > 0;
        for w in [self.see_all.upcast_ref::<gtk::Widget>(), self.see_dot.upcast_ref()] {
            w.set_visible(any);
        }
        let clearable = if self.demo { any } else { self.f.notifications.has_clearable() };
        self.clear_all.set_sensitive(live && clearable);
        let blocked = !self.demo && self.f.notifications.needs_access();
        let fresh = live && !blocked && self.f.notifications.stale_banner().is_none();
        let note = if fresh { String::new() } else { self.f.notifications.status_line() };
        let key = (row, live, note.clone(), lines);
        if self.shown_alerts.borrow().as_ref() == Some(&key) {
            return;
        }
        let lines = key.3.clone();
        let before = self.shown_alerts.replace(Some(key));
        // What came while the list stood here shows itself.
        let is_new = |l: &AlertLine| before.as_ref().is_some_and(|b| b.3.iter().all(|o| o.key != l.key));
        clear(&self.alerts_box);
        let cards = row && !lines.is_empty();
        self.alerts_box.set_orientation(if cards { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical });
        self.alerts_box.set_spacing(if cards { 12 } else { 2 });
        self.alerts_box.set_homogeneous(cards);
        self.alerts_box.set_opacity(if fresh || lines.is_empty() { 1.0 } else { 0.55 });
        self.alerts_note.set_text(&note);
        self.alerts_note.set_visible(!note.is_empty() && !lines.is_empty());
        if lines.is_empty() {
            let why = if live {
                self.f.notifications.no_alerts_line()
            } else {
                "Connect your phone to receive live alerts".to_owned()
            };
            let r = pixel::row(sym::ALERTS_OFF, "No recent alerts", &why);
            if blocked {
                let b = PillButton::new("", "How to fix", Role::Surface).button;
                let ctx = self.ctx.clone();
                b.connect_clicked(move |_| crate::ui::settings::show_category(&ctx, "permissions"));
                r.append(&b);
            }
            self.alerts_box.append(&r);
            pixel::mark_ends(&self.alerts_box);
            return;
        }
        for l in &lines {
            let w = self.alert_row(l);
            let shown: gtk::Widget = if cards {
                w.add_css_class("px-card");
                w.add_css_class("px-alert");
                pixel::card(&w, pixel::CARD_RADIUS).upcast()
            } else {
                w.add_css_class("px-row");
                w.upcast()
            };
            self.alerts_box.append(&shown);
            if is_new(l) {
                crate::design::motion::enter(&shown, Duration::ZERO);
            }
        }
        if !cards {
            pixel::mark_ends(&self.alerts_box);
        }
    }

    fn alert_row(self: &Rc<Self>, l: &AlertLine) -> gtk::Box {
        let store = &self.f.notifications;
        let w = hbox(12);
        let avatar = app_avatar(Some(store), &l.package, &l.app, 36);
        avatar.set_valign(gtk::Align::Start);
        w.append(&avatar);
        let col = vbox(4);
        col.set_hexpand(true);
        let head = hbox(6);
        let app = text(&l.app, &["cg-row-title", "cg-ink"]);
        app.set_ellipsize(gtk::pango::EllipsizeMode::End);
        head.append(&app);
        let time = text(&l.time, &["cg-caption", "cg-numeric", "cg-ink-muted"]);
        time.set_hexpand(true);
        head.append(&time);
        let close = pixel::round_button(sym::CLOSE, 15, "Dismiss on the phone");
        close.add_css_class("px-bare");
        close.set_sensitive(!l.ongoing && !self.demo);
        let (s, key) = (Rc::clone(store), l.key.clone());
        close.connect_clicked(move |_| s.dismiss(&key));
        head.append(&close);
        col.append(&head);
        let title = text(&l.title, &["cg-label", "cg-ink"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_visible(!l.title.is_empty());
        col.append(&title);
        if !l.text.is_empty() {
            let t = text(&l.text, &["cg-body", "cg-ink-muted"]);
            t.set_wrap(true);
            t.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            t.set_lines(2);
            t.set_ellipsize(gtk::pango::EllipsizeMode::End);
            col.append(&t);
        }
        let click = gtk::GestureClick::new();
        let ctx = self.ctx.clone();
        click.connect_released(move |_, _, _, _| ctx.navigate(Section::Alerts));
        title.add_controller(click);
        if let Some(code) = l.code.clone() {
            col.append(&self.copy_code_button(code));
        }
        w.append(&col);
        w
    }

    /// "Copy 482913", then "Copied" for a moment.
    fn copy_code_button(&self, code: String) -> gtk::Button {
        let words = format!("Copy {}", notifications::drawn_code(&code, crate::features::transfers::is_private()));
        let mark = icon::icon(sym::COPY, 14, false);
        let label = text(&words, &["cg-numeric"]);
        let inner = hbox(6);
        inner.append(&mark);
        inner.append(&label);
        let b = gtk::Button::builder().child(&inner).halign(gtk::Align::Start).margin_top(4).build();
        b.add_css_class("px-chip");
        b.add_css_class("px-primary");
        let s = Rc::clone(&self.f.notifications);
        b.connect_clicked(move |_| {
            s.copy_code(&code);
            icon::set_symbol(&mark, sym::CHECK);
            label.set_text("Copied");
            let (mark, label, words) = (mark.downgrade(), label.downgrade(), words.clone());
            glib::timeout_add_local_once(std::time::Duration::from_millis(1_600), move || {
                if let (Some(mark), Some(label)) = (mark.upgrade(), label.upgrade()) {
                    icon::set_symbol(&mark, sym::COPY);
                    label.set_text(&words);
                }
            });
        });
        b
    }
}

/// Files dropped on `widget` are sent to the phone; a dropped link opens there. `hint` says so meanwhile.
pub(crate) fn add_send_drop(handoff: &Rc<Handoff>, hint: &gtk::Label, widget: &impl IsA<gtk::Widget>) {
    let target = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    target.set_types(&[gdk::FileList::static_type(), glib::GString::static_type()]);
    let (weak, line) = (Rc::downgrade(handoff), hint.downgrade());
    target.connect_enter(move |_, _, _| {
        if let (Some(h), Some(line)) = (weak.upgrade(), line.upgrade()) {
            line.set_text(if h.is_connected() { "Drop to send to your phone" } else { "Connect your phone to send" });
            line.set_visible(true);
        }
        gdk::DragAction::COPY
    });
    let line = hint.downgrade();
    target.connect_leave(move |_| {
        if let Some(line) = line.upgrade() {
            line.set_visible(false);
        }
    });
    let (weak, line) = (Rc::downgrade(handoff), hint.downgrade());
    target.connect_drop(move |_, value, _, _| {
        if let Some(line) = line.upgrade() {
            line.set_visible(false);
        }
        let Some(h) = weak.upgrade() else { return false };
        if let Ok(list) = value.get::<gdk::FileList>() {
            let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            if paths.is_empty() {
                return false;
            }
            h.send_files(paths);
            return true;
        }
        value.get::<String>().is_ok_and(|text| h.send_url(text.trim()))
    });
    widget.add_controller(target);
}

/// `14:05`, in local time.
pub(crate) fn clock(ms: i64) -> String {
    glib::DateTime::from_unix_local(ms / 1000).and_then(|t| t.format("%H:%M")).map(|s| s.to_string()).unwrap_or_default()
}

/// Whether the phone's screen is being shown, in the app or in a scrcpy window.
pub fn mirror_on() -> bool {
    scrcpy_ui::existing().is_some_and(|s| s.mirror_running())
        || crate::wireless_video::existing().is_some_and(|v| v.is_active(WirelessStreamKind::Mirror))
}

/// The same for the phone's camera.
pub fn camera_on() -> bool {
    scrcpy_ui::existing().is_some_and(|s| s.camera.is_running())
        || crate::mirror::shaped_camera_on()
        || crate::wireless_video::existing().is_some_and(|v| v.is_active(WirelessStreamKind::Camera))
}

/// Whether the running camera shows the front lens; `None` when it can't be switched now.
pub fn switchable_lens() -> Option<bool> {
    let s = scrcpy_ui::existing().filter(|_| camera_on() && crate::mirror::only_lens().is_none())?;
    (!s.camera.is_recording()).then(|| s.camera.facing() == CameraFacing::Front)
}

/// Names the lens: asked twice, it switches once.
pub fn switch_camera(front: bool) {
    if let Some(s) = scrcpy_ui::existing().filter(|_| switchable_lens() == Some(!front)) {
        s.camera.set_facing(if front { CameraFacing::Front } else { CameraFacing::Back });
    }
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

const NO_ADB: &str = "Conduit needs adb for this. Install it: android-tools on Arch and Fedora, adb on Ubuntu.";
const NO_FUSE: &str = "This computer needs FUSE for this. Install fuse3 and start Conduit again. Until then the phone's files are \
                       under Files here.";

/// Home's parts and where they stand now ([`Arrangement`]).
struct Dashboard {
    ctx: Ctx,
    media: Rc<NowPlaying>,
    root: gtk::Box,
    page: gtk::Box,
    player: gtk::Box,
    quick: gtk::Box,
    /// Quick controls, those behind "More", and the two of a phone that is away.
    tiles: [TileGrid; 3],
    alerts: gtk::Box,
    cards: gtk::Box,
    /// Two columns: the controls and cards, and the side column.
    columns: gtk::Box,
    left: gtk::Box,
    side: gtk::Box,
    view: RefCell<Option<View>>,
    shown: Cell<Option<Arrangement>>,
    pending: Cell<bool>,
    /// Runs after the parts moved.
    changed: RefCell<Option<Box<dyn Fn()>>>,
}

/// What the page's size is read from.
struct View {
    bin: glib::WeakRef<adw::BreakpointBin>,
    /// Narrower than two columns, and as narrow as a phone.
    steps: [adw::Breakpoint; 2],
    across: gtk::Adjustment,
    down: gtk::Adjustment,
}

const MARGIN: i32 = 28;
const NARROW_MARGIN: i32 = 16;
const COLUMN_GAP: i32 = 20;

impl Dashboard {
    fn new(
        ctx: &Ctx,
        media: &Rc<NowPlaying>,
        page: &gtk::Box,
        quick: &gtk::Box,
        tiles: [TileGrid; 3],
        alerts: &gtk::Box,
        cards: [&crate::design::GlassSurface; 3],
    ) -> Rc<Dashboard> {
        let gap = layout::SECTION_SPACING as i32;
        let player = vbox(0);
        player.append(&media.root);
        let row = hbox(12);
        for c in cards {
            row.append(c);
        }
        let left = vbox(gap);
        left.set_hexpand(true);
        let d = Dashboard {
            ctx: ctx.clone(),
            media: Rc::clone(media),
            root: vbox(gap),
            page: page.clone(),
            player,
            quick: quick.clone(),
            tiles,
            alerts: alerts.clone(),
            cards: row,
            columns: hbox(COLUMN_GAP),
            left,
            side: vbox(gap),
            view: RefCell::default(),
            shown: Cell::new(None),
            pending: Cell::new(false),
            changed: RefCell::default(),
        };
        d.columns.append(&d.left);
        d.columns.append(&d.side);
        page.append(&d.root);
        crate::design::material::glassify(d.player.upcast_ref(), "hm-card", pixel::CARD_RADIUS, crate::design::GlassVariant::Tinted);
        let d = Rc::new(d);
        d.arrange();
        d
    }

    /// Follows the page's size, after the layout pass that noticed the change.
    fn follow(self: &Rc<Self>, bin: &adw::BreakpointBin, scroll: &gtk::ScrolledWindow) {
        // They change nothing by themselves; without them the wide form would not let go.
        let steps = [layout::TWO_COLUMN_WIDTH + f64::from(2 * MARGIN) - 1.0, 640.0].map(|w| {
            let b = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                w,
                adw::LengthUnit::Px,
            ));
            bin.add_breakpoint(b.clone());
            b
        });
        let soon = {
            let weak = Rc::downgrade(self);
            move || {
                let Some(d) = weak.upgrade().filter(|d| !d.pending.replace(true)) else { return };
                glib::idle_add_local_once(move || {
                    d.pending.set(false);
                    d.arrange();
                });
            }
        };
        let (a, b, c) = (soon.clone(), soon.clone(), soon);
        bin.connect_current_breakpoint_notify(move |_| a());
        let (across, down) = (scroll.hadjustment(), scroll.vadjustment());
        across.connect_page_size_notify(move |_| b());
        down.connect_page_size_notify(move |_| c());
        self.view.replace(Some(View { bin: bin.downgrade(), steps, across, down }));
    }

    /// Whether alerts are cards beside each other.
    fn alerts_side_by_side(&self) -> bool {
        self.shown.get().is_some_and(|a| a.alerts == Alerts::Row)
    }

    /// Page width inside its margins, the scrolled height, and how narrow the page is (0, 1, 2).
    fn size(&self) -> (f64, f64, usize) {
        let view = self.view.borrow();
        let Some(v) = view.as_ref().filter(|v| v.across.page_size() > 1.0) else { return (1064.0, 740.0, 0) };
        let now = v.bin.upgrade().and_then(|b| b.current_breakpoint());
        let step = v.steps.iter().position(|b| Some(b) == now.as_ref()).map_or(0, |i| i + 1);
        let margin = if step == 2 { NARROW_MARGIN } else { MARGIN };
        let most = [f64::MAX, layout::TWO_COLUMN_WIDTH - 1.0, 640.0 - f64::from(2 * NARROW_MARGIN)][step];
        ((v.across.page_size() - f64::from(2 * margin)).min(most), v.down.page_size(), step)
    }

    fn arrange(&self) {
        let (width, viewport, step) = self.size();
        let a = Arrangement::new(now_playing::Style::get(&self.ctx), width, self.media.has_media());
        let margin = if step == 2 { NARROW_MARGIN } else { MARGIN };
        self.page.set_margin_start(margin);
        self.page.set_margin_end(margin);
        let [quick, more, away] = &self.tiles;
        let columns = if step == 2 { 1 } else { a.tile_columns as i32 };
        quick.set_columns(columns);
        more.set_columns(columns);
        away.set_columns(columns.min(2));
        // Nothing plays: no empty card, and in the side column the alerts move up.
        self.player.set_visible(self.media.is_shown());
        let was = self.shown.replace(Some(a));
        let kind = |a: Arrangement| (a.player, a.alerts);
        let moved = was.map(kind) != Some(kind(a));
        if moved {
            self.put(&a);
        }
        let side = a.side_width.is_some();
        self.media.set_shape(Shape { tall: a.player == Player::Side || width < 700.0, roomy: !side && width >= 884.0 });
        self.side.set_size_request(a.side_width.map_or(-1, |w| w as i32), -1);
        self.media.set_height(match a.player {
            Player::Side => {
                // As tall as the column beside it, if that fits above the pill.
                let left = (width as i32 - self.side.width_request() - COLUMN_GAP).max(1);
                let beside = f64::from(self.left.measure(gtk::Orientation::Vertical, left).1);
                Some(beside.clamp(layout::MIN_TALL_PLAYER_HEIGHT, layout::tall_player_height(viewport)) as i32)
            }
            Player::Top if width >= 700.0 => Some(layout::player_height(viewport) as i32),
            _ => None,
        });
        if moved {
            if let Some(f) = &*self.changed.borrow() {
                f();
            }
        }
    }

    fn put(&self, a: &Arrangement) {
        let focus = self.root.root().and_then(|r| r.focus()).filter(|f| f.is_ancestor(&self.root));
        for w in [&self.player, &self.quick, &self.alerts, &self.cards, &self.columns] {
            if let Some(b) = w.parent().and_downcast::<gtk::Box>() {
                b.remove(w);
            }
        }
        let beside = a.side_width.is_none() && a.alerts == Alerts::Row;
        self.cards.set_orientation(if beside { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical });
        self.cards.set_homogeneous(beside);
        if a.side_width.is_some() {
            self.left.append(&self.quick);
            self.left.append(&self.cards);
            self.side.append(&self.player);
            if a.alerts == Alerts::Side {
                self.side.append(&self.alerts);
            }
            self.root.append(&self.columns);
            if a.alerts != Alerts::Side {
                self.root.append(&self.alerts);
            }
        } else {
            for w in [&self.player, &self.quick, &self.alerts, &self.cards] {
                self.root.append(w);
            }
        }
        if let Some(f) = focus {
            f.grab_focus();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PairedSummary;

    fn paired() -> StateData {
        StateData {
            paired: Some(Some(PairedSummary { peer_id: "p".into(), name: "V2437".into(), last_lan_host: None })),
            ..Default::default()
        }
    }

    #[test]
    fn phases_follow_state() {
        let mut d = StateData::default();
        assert_eq!(phase(&d), Phase::Loading);
        d.paired = Some(None);
        assert_eq!(phase(&d), Phase::NotPaired);
        let mut d = paired();
        assert_eq!(phase(&d), Phase::Offline);
        d.paired_at = Some(std::time::Instant::now());
        assert_eq!(phase(&d), Phase::Connecting, "paired a moment ago");
        d.paired_at = None;
        d.client_alive = true;
        d.session.state = ConnState::Connecting;
        assert_eq!(phase(&d), Phase::Connecting);
        d.session.state = ConnState::Active;
        assert_eq!(phase(&d), Phase::Live);
    }

    #[test]
    fn releases_and_ages() {
        assert_eq!(android_release(36), Some("16"));
        assert_eq!(android_release(32), Some("12L"));
        assert_eq!(android_release(99), None);
        assert_eq!(age_text(10_000, 9_000), "now");
        assert_eq!(age_text(10_000, 20_000), "now");
        assert_eq!(age_text(4 * 60_000 + 5, 0), "4 min");
        assert_eq!(age_text(2 * 3_600_000, 0), "2 h");
        assert_eq!(age_text(3 * 86_400_000, 0), "3 d");
    }

    #[test]
    fn durations_read_plainly() {
        assert_eq!(duration_text(0), "1 min");
        assert_eq!(duration_text(45), "45 min");
        assert_eq!(duration_text(120), "2 h");
        assert_eq!(duration_text(130), "2 h 10 min");
        assert_eq!(duration_text(1500), "1 d 1 h");
    }

    #[test]
    fn battery_estimate_needs_time_and_movement() {
        let min = 60_000;
        let t = BatteryTrend::observe(None, 0, 80, false);
        assert_eq!(t.estimate(), None);
        // One point in 10 minutes: not enough movement.
        let t = BatteryTrend::observe(Some(t), 10 * min, 79, false);
        assert_eq!(t.estimate(), None);
        // 4 points in 20 minutes: 5 min per point, 76 points left = 380 min.
        let t = BatteryTrend::observe(Some(t), 20 * min, 76, false);
        assert_eq!(t.estimate().as_deref(), Some("About 6 h 20 min left"));
        // The same level again keeps the last reading's time.
        let same = BatteryTrend::observe(Some(t), 25 * min, 76, false);
        assert_eq!(same, t);
        // Plugging in restarts the measurement.
        let c = BatteryTrend::observe(Some(t), 30 * min, 76, true);
        assert_eq!(c.first, (30 * min, 76));
        assert_eq!(c.estimate(), None);
        // Charging 10 points in 10 minutes: 14 points to go = 14 min.
        let c = BatteryTrend::observe(Some(c), 40 * min, 86, true);
        assert_eq!(c.estimate().as_deref(), Some("Full in about 14 min"));
        // A drop while charging restarts.
        let c2 = BatteryTrend::observe(Some(c), 41 * min, 85, true);
        assert_eq!(c2.first, (41 * min, 85));
    }

    #[test]
    fn media_app_names() {
        assert_eq!(media_app_name(Some("Spotify")), "Spotify");
        assert_eq!(media_app_name(Some(" ")), "Now Playing");
        assert_eq!(media_app_name(None), "Now Playing");
    }

    #[test]
    fn storage_reads_free_of_total() {
        let s = StorageInfo { total_bytes: 128 << 30, used_bytes: 100 << 30, free_bytes: 28 << 30, all_files_access: true };
        let line = storage_line(&s);
        assert!(line.contains("free of"), "{line}");
    }

    fn live() -> StateData {
        let mut d = paired();
        d.client_alive = true;
        d.session.state = ConnState::Active;
        d.session.route = conduit_ffi::ActiveRoute::Usb;
        d
    }

    #[test]
    fn nothing_needs_attention_when_all_is_well() {
        assert_eq!(notices(&live(), false), vec![]);
    }

    #[test]
    fn notices_say_what_to_do() {
        let n = notices(&live(), true);
        assert_eq!(n.iter().map(|n| n.action).collect::<Vec<_>>(), vec![Some(("How to fix", Fix::Permissions))]);
        let mut d = live();
        d.permissions = Some(conduit_ffi::PermissionsState {
            notification_listener_granted: true,
            notification_listener_bound: true,
            post_notifications_granted: true,
            all_files_access: false,
        });
        assert!(notices(&d, false)[0].text.starts_with("All files access is off"));

    }

    #[test]
    fn two_cables_are_explained() {
        let mut d = live();
        d.usb_cable = conduit_ffi::UsbCable::Several(2);
        let n = notices(&d, false);
        assert_eq!(n.len(), 1);
        assert!(n[0].text.starts_with("Two phones are plugged in"), "{}", n[0].text);
    }

    #[test]
    fn codes_read_as_they_came_unless_privacy_blur_is_on() {
        let mut n = NotificationItem {
            key: "k".into(),
            package: "com.example.bank".into(),
            app_label: "Bank".into(),
            post_time_ms: 0,
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title: "Bank".into(),
            text: "482913 is your\ncode".into(),
            otp: Some("482913".into()),
            actions: vec![],
        };
        let both = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(alert_texts_when(&n, false), both("Bank", "482913 is your code"));
        assert_eq!(alert_texts_when(&n, true), both("Bank", "48•••• is your code"));
        // Without a title the text is the headline.
        n.title.clear();
        assert_eq!(alert_texts_when(&n, false), both("482913 is your code", ""));
        n.redacted = true;
        assert_eq!(alert_texts_when(&n, false), both("Hidden for privacy", ""));
    }

    #[test]
    fn the_head_names_the_phone_and_opens_its_panel() {
        let head = |d: &StateData| {
            let v = head_view(d, 0, None);
            (v.title, v.live, v.panel)
        };
        assert_eq!(head(&StateData::default()), ("Conduit".to_owned(), false, false), "nobody knows yet");
        // A new user: the guide under the head has the buttons.
        assert_eq!(head(&StateData { paired: Some(None), ..Default::default() }), ("Welcome to Conduit".to_owned(), false, false));
        assert_eq!(head(&paired()), ("V2437".to_owned(), false, true));
        assert_eq!(head(&live()), ("V2437".to_owned(), true, true));
    }

    #[test]
    fn a_path_at_home_is_short() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(tilde(Path::new("/home/me/Phone"), home), "~/Phone");
        assert_eq!(tilde(Path::new("/mnt/x"), home), "/mnt/x");
        assert_eq!(tilde(Path::new("/mnt/x"), None), "/mnt/x");
    }
}
