//! Home: a working dashboard for the linked phone.
//!
//! Top to bottom: the connection card (route, latency, encryption, Connect / Disconnect, the
//! transport mode, the honest reason when the link is down, or pairing actions), three stat
//! tiles (battery with a session-measured time estimate, storage, notifications), then two
//! columns: Now Playing (artwork, title / artist, previous / play-pause / next, phone volume when an
//! adb route exists) and Quick actions on the left; recent notifications, recent handoffs and the
//! device facts on the right. The columns stack on narrow windows through an `adw::Breakpoint`
//! (applied outside allocation, so the layout never jumps mid-frame).
//!
//! Every control is bound to live state and does what it says: Mirror and Camera reflect their
//! running sessions, Ring shows ringing, media buttons update at once (optimistically) and settle
//! on the phone's next report, and controls that need something missing are disabled with a
//! tooltip saying what. Phone volume, ringer, Do Not Disturb and Screenshot use adb, so they need
//! USB or the wireless adb bridge; without one they say so instead of failing.
//!
//! Content (titles, artists, notification text) is shown, never logged.

use crate::client::error_text;
use crate::design::icon::{self, sym};
use crate::design::widgets::set_accessible_label;
use crate::features::handoff::{Activity, ActivityEntry, Handoff};
use crate::features::{self, notifications, policy, Features};
use crate::scrcpy_ui::{self, Scrcpy};
use crate::session;
use crate::state::{ago, apply_telemetry, battery_line, state_label, Changes, NextStep, StateData};
use crate::ui::alerts::{app_avatar, files_of};
use crate::ui::{pairing, Ctx, Section};
use adw::prelude::*;
use conduit_adb::Serial;
use conduit_ffi::{
    ActiveRoute, ConnState, MediaAction, NotificationItem, StorageInfo, TelemetryUpdate, TransportMode,
    UsbPhoneState, WirelessStreamKind,
};
use conduit_scrcpy::quick::PhoneQuickActions;
use conduit_scrcpy::system::SystemToggle;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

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
        Some(Some(_)) => Phase::Offline,
    }
}

/// Marketing version for an Android API level (`36` -> `16`).
pub fn android_release(sdk: u32) -> Option<&'static str> {
    Some(match sdk {
        29 => "10",
        30 => "11",
        31 => "12",
        32 => "12L",
        33 => "13",
        34 => "14",
        35 => "15",
        36 => "16",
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

/// The app name for a media package: a notification's label for it, else the last package part.
pub fn media_app_name(package: &str, items: &[NotificationItem]) -> String {
    if let Some(i) = items.iter().find(|i| i.package == package && !i.app_label.trim().is_empty()) {
        return i.app_label.clone();
    }
    let last = package.rsplit('.').find(|s| !s.is_empty() && *s != "android" && *s != "music" && *s != "app");
    let last = last.or_else(|| package.rsplit('.').next()).unwrap_or("");
    let mut c = last.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "the phone".to_owned(),
    }
}

/// `41.2 GB free of 128 GB`.
pub fn storage_line(s: &StorageInfo) -> String {
    format!("{} free of {}", policy::format_bytes(s.free_bytes), policy::format_bytes(s.total_bytes))
}

// MARK: adb-backed phone controls (shared with Alerts)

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

const ADB_HINT: &str = "Needs USB, or the wireless adb bridge (start Mirror over Wi-Fi once)";

/// The Alerts badge for a design run: the same count the Alerts page shows.
pub fn demo_unread() -> u32 {
    let n = notifications::sample_items(policy::now_ms()).into_iter().filter(|i| !notifications::is_quiet(i)).count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

// MARK: Greeting

/// Part of the day the Home greeting speaks to (local time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayPeriod {
    /// 00:00–04:59.
    LateNight,
    /// 05:00–07:59.
    EarlyMorning,
    /// 08:00–11:59.
    Morning,
    /// 12:00–16:59.
    Afternoon,
    /// 17:00–20:59.
    Evening,
    /// 21:00–23:59.
    Night,
}

/// The period for a local hour (0–23; anything larger counts as late night).
pub fn day_period(hour: u32) -> DayPeriod {
    match hour {
        5..=7 => DayPeriod::EarlyMorning,
        8..=11 => DayPeriod::Morning,
        12..=16 => DayPeriod::Afternoon,
        17..=20 => DayPeriod::Evening,
        21..=23 => DayPeriod::Night,
        _ => DayPeriod::LateNight,
    }
}

/// The hour at which the period containing `hour` ends (24: midnight).
pub fn period_end(hour: u32) -> u32 {
    match day_period(hour) {
        DayPeriod::LateNight => 5,
        DayPeriod::EarlyMorning => 8,
        DayPeriod::Morning => 12,
        DayPeriod::Afternoon => 17,
        DayPeriod::Evening => 21,
        DayPeriod::Night => 24,
    }
}

/// Seconds from `h:m:s` to the next period boundary (always at least 1).
pub fn secs_to_next_period(h: u32, m: u32, s: u32) -> u32 {
    let now = h * 3600 + m * 60 + s;
    (period_end(h) * 3600).saturating_sub(now).max(1)
}

/// The Home greeting: warm, varied by day (stable within a period), with `name` when known.
/// `weekday` is 1 = Monday … 7 = Sunday; `day_of_year` varies the line from day to day.
pub fn greeting(period: DayPeriod, weekday: u32, day_of_year: u32, name: Option<&str>) -> String {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    // Day-of-week specials first; a known name always wins.
    let special = match (period, weekday) {
        _ if name.is_some() => None,
        (DayPeriod::Morning, 1) => Some("Happy Monday"),
        (DayPeriod::Afternoon | DayPeriod::Evening, 5) => Some("Happy Friday"),
        (DayPeriod::Morning, 6 | 7) => Some("Slow weekend morning?"),
        _ => None,
    };
    let lines: &[(&str, bool)] = match period {
        DayPeriod::LateNight => &[
            ("Hello, night owl", false),
            ("Burning the midnight oil?", false),
            ("Up late, {}?", true),
            ("The quiet hours", false),
        ],
        DayPeriod::EarlyMorning => &[
            ("Up with the sun", false),
            ("Early start, {}?", true),
            ("Good morning, early bird", false),
        ],
        DayPeriod::Morning => &[("Good morning", false), ("Morning, {}", true), ("Hello, sunshine", false)],
        DayPeriod::Afternoon => &[("Good afternoon", false), ("Afternoon, {}", true), ("Hope the day is going well", false)],
        DayPeriod::Evening => &[("Good evening", false), ("Evening, {}", true), ("Winding down?", false)],
        DayPeriod::Night => &[
            ("Evening, {}", true),
            ("Still up, {}?", true),
            ("Good evening", false),
            ("Night falls", false),
        ],
    };
    let usable: Vec<&(&str, bool)> = lines.iter().filter(|(_, needs)| *needs == name.is_some()).collect();
    let pick = (weekday + day_of_year) as usize;
    if let Some(s) = special {
        if pick.is_multiple_of(2) {
            return s.to_owned();
        }
    }
    match usable.get(pick % usable.len().max(1)) {
        Some((line, true)) => line.replacen("{}", name.unwrap_or_default(), 1),
        Some((line, false)) => (*line).to_owned(),
        None => "Hello".to_owned(),
    }
}

/// The user's first name from the account (none when the system does not know it).
fn first_name() -> Option<String> {
    let real = glib::real_name();
    let real = real.to_string_lossy();
    let first = real.split_whitespace().next()?.to_owned();
    (first != "Unknown" && first.chars().all(|c| c.is_alphabetic() || c == '-' || c == '\'')).then_some(first)
}

// MARK: What needs attention

/// What a notice's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fix {
    /// Pair the active phone again (it refuses this computer's key).
    PairAgain,
    /// Ask the phone again without waiting for the next try.
    TryNow,
    /// Settings, scrolled to the phone's permissions.
    Permissions,
}

/// One thing that needs the user. Shown only while it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub symbol: &'static str,
    pub text: String,
    pub action: Option<(&'static str, Fix)>,
}

/// What needs attention now, most important first. `alerts_blocked`: the phone reported that its
/// notification listener is off.
pub fn notices(d: &StateData, alerts_blocked: bool) -> Vec<Notice> {
    let mut out = Vec::new();
    let mut add = |symbol, text: String, action| out.push(Notice { symbol, text, action });
    if !d.is_active() {
        if let Some(text) = d.problem_text().or_else(|| d.cable_note()).or_else(|| d.last_error.clone()) {
            let action = match d.next_step() {
                NextStep::PairAgain => Some(("Pair again", Fix::PairAgain)),
                NextStep::TryNow => Some(("Try now", Fix::TryNow)),
                _ => None,
            };
            add(sym::INFO, text, action);
        }
        return out;
    }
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

/// What the link is doing while it is not up (`None` when there is nothing to say). The phone
/// pill in the window header names the phone, its route and its state on every page.
pub fn link_line(d: &StateData, now_ms: i64) -> Option<String> {
    let name = d.phone_name();
    match phase(d) {
        Phase::Live | Phase::NotPaired => None,
        Phase::Loading => Some("Reading this computer's pairing…".to_owned()),
        Phase::Connecting if d.had_session => Some(format!("Reconnecting to {name}")),
        Phase::Connecting => Some(match d.active_phone() {
            Some(p) if p.nearby || p.on_cable => format!("Found {name}, connecting…"),
            _ => format!("Looking for {name}…"),
        }),
        Phase::Offline => Some(match d.active_phone().and_then(|p| p.last_seen_ms) {
            Some(t) => format!("{name} is not connected · last seen {}", ago(now_ms.saturating_sub(t))),
            None => format!("{name} is not connected"),
        }),
    }
}

/// How to get the link up, for the current connection mode. `stopped`: the user (or a failure)
/// ended the client, so nothing is looking for the phone.
pub fn guide_text(mode: TransportMode, stopped: bool) -> &'static str {
    match (mode, stopped) {
        (_, true) => "Conduit is not looking for the phone. Connect starts it again.",
        (TransportMode::Auto, _) => {
            "Plug in the USB cable, or bring the phone onto the same Wi-Fi with Conduit open. It connects by itself."
        }
        (TransportMode::UsbOnly, _) => {
            "The connection is set to USB only. Plug in the cable and allow USB debugging on the phone."
        }
        (TransportMode::WifiOnly, _) => {
            "The connection is set to Wi-Fi only. Bring the phone onto the same Wi-Fi with Conduit open."
        }
    }
}

/// An alert's title and text as Home shows them: hidden content says so, and a one-time code is
/// masked wherever it appears.
pub fn alert_texts(n: &NotificationItem) -> (String, String) {
    if n.redacted {
        return ("Content hidden".to_owned(), String::new());
    }
    let code = notifications::otp_for(n);
    let clean = |s: &str| {
        let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
        match &code {
            Some(c) => notifications::mask_code_in(&one_line, c),
            None => one_line,
        }
    };
    let (title, text) = (clean(&n.title), clean(&n.text));
    if title.is_empty() {
        (text, String::new())
    } else {
        (title, text)
    }
}

fn transport_mode_label(m: TransportMode) -> &'static str {
    match m {
        TransportMode::Auto => "Auto",
        TransportMode::UsbOnly => "USB only",
        TransportMode::WifiOnly => "Wi-Fi only",
    }
}

// MARK: Widgets

/// `/home/me/Phone` as `~/Phone`.
fn tilde(p: &std::path::Path) -> String {
    match std::env::var_os("HOME").map(PathBuf::from) {
        Some(home) => match p.strip_prefix(&home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => p.display().to_string(),
        },
        None => p.display().to_string(),
    }
}

fn label(s: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn card() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    b.add_css_class("hm-card");
    b
}

/// A card heading: title, a meta label and an optional trailing widget.
fn card_head(title: &str, trailing: Option<&gtk::Widget>) -> (gtk::Box, gtk::Label) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let t = label(title, &["hm-card-title"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    t.set_valign(gtk::Align::Center);
    row.append(&t);
    let meta = label("", &["hm-meta", "dim-label"]);
    meta.set_valign(gtk::Align::Center);
    meta.set_hexpand(true);
    row.append(&meta);
    if let Some(w) = trailing {
        row.append(w);
    }
    (row, meta)
}

fn link_button(text: &str) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("flat");
    b.add_css_class("hm-link");
    b.set_valign(gtk::Align::Center);
    b
}

fn round_button(symbol: &str, a11y: &str, px: i32, classes: &[&str]) -> (gtk::Button, gtk::Widget) {
    let b = gtk::Button::new();
    let ic = icon::icon(symbol, px, true);
    b.set_child(Some(&ic));
    b.add_css_class("circular");
    for c in classes {
        b.add_css_class(c);
    }
    b.set_valign(gtk::Align::Center);
    set_accessible_label(&b, a11y, true);
    (b, ic)
}

fn glyph(symbol: &str, px: i32) -> (gtk::Box, gtk::Widget) {
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("hm-glyph");
    tile.set_size_request(px, px);
    tile.set_valign(gtk::Align::Center);
    let ic = icon::icon(symbol, px / 2, true);
    ic.set_hexpand(true);
    ic.set_halign(gtk::Align::Center);
    tile.append(&ic);
    // The icon expands inside the tile only: the tile itself keeps its square size.
    tile.set_hexpand(false);
    tile.set_halign(gtk::Align::Start);
    (tile, ic)
}

/// One Quick actions button: icon, title and a status line, all fixed size.
struct Tile {
    button: gtk::Button,
    icon: gtk::Widget,
    sub: gtk::Label,
}

impl Tile {
    fn new(symbol: &str, title: &str) -> Tile {
        let button = gtk::Button::new();
        button.add_css_class("hm-tile");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_valign(gtk::Align::Center);
        let icon = icon::icon(symbol, 22, true);
        icon.set_halign(gtk::Align::Start);
        col.append(&icon);
        let t = label(title, &["hm-tile-title"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&t);
        let sub = label("", &["hm-tile-sub"]);
        sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&sub);
        button.set_child(Some(&col));
        button.set_size_request(132, 86);
        Tile { button, icon, sub }
    }

    fn set(&self, on: bool, enabled: bool, sub: &str, tooltip: Option<&str>) {
        if on {
            self.button.add_css_class("hm-on");
        } else {
            self.button.remove_css_class("hm-on");
        }
        self.button.set_sensitive(enabled);
        if self.sub.text() != sub {
            self.sub.set_text(sub);
        }
        self.button.set_tooltip_text(tooltip);
    }
}

// MARK: View model

#[derive(Debug, Clone, PartialEq)]
struct MediaView {
    title: String,
    artist: String,
    app: String,
    playing: bool,
    can_prev: bool,
    can_next: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct AlertLine {
    package: String,
    app: String,
    title: String,
    age: String,
    code: Option<String>,
}

struct Home {
    root: glib::WeakRef<gtk::Widget>,
    ctx: Ctx,
    f: Rc<Features>,
    demo: bool,
    /// The large Lens page header (brand, phone chip, the phone's name, a lead line).
    header: crate::design::widgets::header::PageHeader,
    // Connection.
    conn_glyph: gtk::Widget,
    conn_glyph_box: gtk::Box,
    conn_title: gtk::Label,
    conn_detail: gtk::Label,
    conn_secure: gtk::Box,
    /// What needs attention, most important first (hidden when nothing does).
    notices: gtk::Box,
    shown_notices: RefCell<Vec<Notice>>,
    /// The other paired phones, one click away (hidden with a single phone).
    others: gtk::Box,
    shown_others: RefCell<Vec<(String, String)>>,
    conn_btn: gtk::Button,
    pair_qr: gtk::Button,
    pair_code: gtk::Button,
    mode: gtk::DropDown,
    // Stats.
    batt_value: gtk::Label,
    batt_bar: gtk::LevelBar,
    batt_caption: gtk::Label,
    batt_estimate: gtk::Label,
    batt_trend: Cell<Option<BatteryTrend>>,
    store_value: gtk::Label,
    store_bar: gtk::LevelBar,
    store_caption: gtk::Label,
    storage: RefCell<Option<Result<StorageInfo, String>>>,
    storage_at: Cell<i64>,
    storage_loading: Cell<bool>,
    alerts_value: gtk::Label,
    alerts_caption: gtk::Label,
    // Media.
    media_stack: gtk::Stack,
    media_empty: gtk::Label,
    art_stack: gtk::Stack,
    art: gtk::Picture,
    art_key: Cell<u64>,
    m_title: gtk::Label,
    m_artist: gtk::Label,
    m_app: gtk::Label,
    prev: gtk::Button,
    play: gtk::Button,
    play_icon: gtk::Widget,
    next: gtk::Button,
    vol_row: gtk::Box,
    vol_label: gtk::Label,
    /// The play state the user asked for, until the phone confirms it (`(playing, at_ms)`).
    pending_play: Cell<Option<(bool, i64)>>,
    // Quick actions.
    t_mirror: Tile,
    t_camera: Tile,
    t_pc: Tile,
    t_ring: Tile,
    t_clip_send: Tile,
    t_clip_get: Tile,
    t_files: Tile,
    t_link: Tile,
    t_shot: Tile,
    t_ringer: Tile,
    t_dnd: Tile,
    dnd: Cell<Option<bool>>,
    /// The ringer mode last read from the phone.
    ringer: RefCell<Option<String>>,
    shot_busy: Cell<bool>,
    activity_line: gtk::Label,
    // Lists.
    alerts_list: gtk::Box,
    alerts_meta: gtk::Label,
    shown_alerts: RefCell<Option<(bool, bool, Vec<AlertLine>)>>,
    handoff_list: gtk::Box,
    shown_handoff: RefCell<Option<Vec<i64>>>,
    device_grid: gtk::Grid,
    shown_device: RefCell<Vec<(String, String)>>,
    syncing: Cell<bool>,
    pending: Cell<bool>,
    hooked_scrcpy: Cell<bool>,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css();
    let f = features::start(ctx);
    let demo = crate::design::demo::enabled();

    // ---- Connection ----
    let conn = card();
    conn.add_css_class("hm-conn");
    let conn_row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let (conn_glyph_box, conn_glyph) = glyph(sym::LINK_OFF, 48);
    conn_row.append(&conn_glyph_box);
    let ccol = gtk::Box::new(gtk::Orientation::Vertical, 3);
    ccol.set_hexpand(true);
    ccol.set_valign(gtk::Align::Center);
    let conn_title = label("", &["hm-conn-title"]);
    conn_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let conn_detail = label("", &["hm-conn-detail", "dim-label", "numeric"]);
    conn_detail.set_wrap(true);
    conn_detail.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    conn_detail.set_lines(2);
    conn_detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let conn_secure = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    conn_secure.add_css_class("hm-secure");
    conn_secure.append(&icon::icon(sym::LOCK, 14, true));
    let secure = label("End-to-end encrypted", &[]);
    secure.set_ellipsize(gtk::pango::EllipsizeMode::End);
    conn_secure.append(&secure);
    conn_secure.set_tooltip_text(Some(
        "Paired key only · P-256 key exchange with forward secrecy · ChaCha20-Poly1305 · no server",
    ));
    conn_secure.set_halign(gtk::Align::Start);
    ccol.append(&conn_title);
    ccol.append(&conn_detail);
    ccol.append(&conn_secure);
    conn_row.append(&ccol);
    let conn_actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    conn_actions.set_valign(gtk::Align::Center);
    let mode = gtk::DropDown::from_strings(&["Auto", "USB only", "Wi-Fi only"]);
    mode.add_css_class("hm-mode");
    set_accessible_label(&mode, "Connection mode", true);
    let conn_btn = gtk::Button::with_label("Connect");
    conn_btn.add_css_class("pill");
    conn_btn.add_css_class("hm-pill");
    let pair_qr = gtk::Button::with_label("Pair via QR");
    pair_qr.add_css_class("pill");
    pair_qr.add_css_class("hm-pill");
    pair_qr.add_css_class("suggested-action");
    let pair_code = gtk::Button::with_label("Pair via code");
    pair_code.add_css_class("pill");
    pair_code.add_css_class("hm-pill");
    for w in [mode.upcast_ref::<gtk::Widget>(), pair_code.upcast_ref(), pair_qr.upcast_ref(), conn_btn.upcast_ref()] {
        w.set_valign(gtk::Align::Center);
        conn_actions.append(w);
    }
    conn_row.append(&conn_actions);
    conn.append(&conn_row);
    let notices = gtk::Box::new(gtk::Orientation::Vertical, 8);
    notices.set_visible(false);
    conn.append(&notices);
    let others = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    others.set_visible(false);
    conn.append(&others);
    // Ongoing or ringing call (opt-in Call alerts); hidden otherwise.
    let call_pill = f.calls.indicator();
    call_pill.set_halign(gtk::Align::Start);
    conn.append(&call_pill);

    // ---- Stat tiles ----
    let stats = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    stats.set_homogeneous(true);
    let stat = |symbol: &str, title: &str| -> (gtk::Button, gtk::Box) {
        let b = gtk::Button::new();
        b.add_css_class("hm-stat");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        head.append(&icon::icon(symbol, 16, true));
        head.append(&label(title, &["hm-stat-title"]));
        col.append(&head);
        b.set_child(Some(&col));
        b.set_size_request(-1, 118);
        (b, col)
    };
    let (batt_btn, bcol) = stat(sym::BATTERY, "Battery");
    let batt_value = label("–", &["hm-big", "numeric"]);
    let batt_bar = gtk::LevelBar::for_interval(0.0, 100.0);
    for o in ["low", "high", "full"] {
        batt_bar.remove_offset_value(Some(o));
    }
    batt_bar.add_offset_value("hm-low", 15.0);
    batt_bar.add_offset_value("hm-mid", 40.0);
    batt_bar.add_offset_value("hm-full", 100.0);
    batt_bar.add_css_class("hm-bar");
    let batt_caption = label("", &["hm-caption", "dim-label"]);
    batt_caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let batt_estimate = label("", &["hm-caption", "dim-label"]);
    batt_estimate.set_ellipsize(gtk::pango::EllipsizeMode::End);
    bcol.append(&batt_value);
    bcol.append(&batt_bar);
    bcol.append(&batt_caption);
    bcol.append(&batt_estimate);
    let (store_btn, scol) = stat(sym::STORAGE, "Storage");
    let store_value = label("–", &["hm-big", "numeric"]);
    let store_bar = gtk::LevelBar::for_interval(0.0, 1.0);
    for o in ["low", "high", "full"] {
        store_bar.remove_offset_value(Some(o));
    }
    // Accent while there is room; red once more than 90 % is used.
    store_bar.add_offset_value("hm-st", 0.9);
    store_bar.add_offset_value("hm-low", 1.0);
    store_bar.add_css_class("hm-bar");
    let store_caption = label("", &["hm-caption", "dim-label"]);
    store_caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    scol.append(&store_value);
    scol.append(&store_bar);
    scol.append(&store_caption);
    let (alerts_btn, acol) = stat(sym::ALERTS, "Notifications");
    let alerts_value = label("–", &["hm-big", "numeric"]);
    let alerts_caption = label("", &["hm-caption", "dim-label"]);
    alerts_caption.set_wrap(true);
    alerts_caption.set_lines(2);
    alerts_caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
    acol.append(&alerts_value);
    acol.append(&alerts_caption);
    stats.append(&batt_btn);
    stats.append(&store_btn);
    stats.append(&alerts_btn);
    set_accessible_label(&batt_btn, "Battery details", false);
    set_accessible_label(&store_btn, "Open Files", false);
    set_accessible_label(&alerts_btn, "Open Alerts", false);

    // ---- Now Playing ----
    let media = card();
    let (media_head, _) = card_head("Now Playing", None);
    media.append(&media_head);
    let media_stack = gtk::Stack::new();
    media_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    media_stack.set_transition_duration(160);
    media_stack.set_vhomogeneous(true);
    media_stack.set_interpolate_size(false);
    let empty = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    empty.set_valign(gtk::Align::Center);
    let (empty_glyph, _) = glyph(sym::MUSIC, 64);
    empty.append(&empty_glyph);
    let media_empty = label("", &["dim-label"]);
    media_empty.set_wrap(true);
    media_empty.set_hexpand(true);
    empty.append(&media_empty);
    let playing = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    let art_stack = gtk::Stack::new();
    art_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    art_stack.set_transition_duration(200);
    art_stack.set_size_request(104, 104);
    art_stack.set_valign(gtk::Align::Center);
    art_stack.set_hexpand(false);
    art_stack.set_halign(gtk::Align::Start);
    let art = gtk::Picture::new();
    art.set_content_fit(gtk::ContentFit::Cover);
    art.set_size_request(104, 104);
    art.add_css_class("hm-art");
    art.set_overflow(gtk::Overflow::Hidden);
    let (art_ph, _) = glyph(sym::MUSIC, 104);
    art_ph.add_css_class("hm-art");
    art_stack.add_named(&art_ph, Some("none"));
    art_stack.add_named(&art, Some("art"));
    playing.append(&art_stack);
    let mcol = gtk::Box::new(gtk::Orientation::Vertical, 2);
    mcol.set_hexpand(true);
    mcol.set_valign(gtk::Align::Center);
    let m_app = label("", &["hm-meta", "dim-label"]);
    m_app.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let m_title = label("", &["hm-media-title"]);
    m_title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let m_artist = label("", &["dim-label"]);
    m_artist.set_ellipsize(gtk::pango::EllipsizeMode::End);
    mcol.append(&m_app);
    mcol.append(&m_title);
    mcol.append(&m_artist);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    controls.set_margin_top(10);
    let (prev, _) = round_button(sym::PREVIOUS, "Previous track", 22, &["flat", "hm-ctl"]);
    let (play, play_icon) = round_button(sym::PLAY, "Play", 26, &["hm-play"]);
    let (next, _) = round_button(sym::NEXT, "Next track", 22, &["flat", "hm-ctl"]);
    controls.append(&prev);
    controls.append(&play);
    controls.append(&next);
    let vol_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    vol_row.set_margin_start(12);
    let (vol_down, _) = round_button("volume_down", "Phone volume down", 18, &["flat", "hm-ctl-small"]);
    let vol_label = label("", &["hm-caption", "dim-label", "numeric"]);
    vol_label.set_width_chars(5);
    vol_label.set_xalign(0.5);
    let (vol_up, _) = round_button("volume_up", "Phone volume up", 18, &["flat", "hm-ctl-small"]);
    vol_row.append(&vol_down);
    vol_row.append(&vol_label);
    vol_row.append(&vol_up);
    vol_row.set_valign(gtk::Align::Center);
    controls.append(&vol_row);
    mcol.append(&controls);
    playing.append(&mcol);
    media_stack.add_named(&empty, Some("empty"));
    media_stack.add_named(&playing, Some("playing"));
    media.append(&media_stack);

    // ---- Quick actions ----
    let actions = card();
    let (actions_head, _) = card_head("Quick actions", None);
    actions.append(&actions_head);
    let grid = gtk::FlowBox::new();
    grid.set_selection_mode(gtk::SelectionMode::None);
    grid.set_homogeneous(true);
    // A wide card across the page: two rows of six, fewer a row in narrower windows (below).
    grid.set_min_children_per_line(6);
    grid.set_max_children_per_line(6);
    grid.set_row_spacing(10);
    grid.set_column_spacing(10);
    let t_mirror = Tile::new(sym::SCREEN, "Mirror");
    let t_camera = Tile::new(sym::CAMERA, "Camera");
    let t_pc = Tile::new(sym::DESKTOP, "PC Mode");
    let t_ring = Tile::new(sym::RING, "Find phone");
    let t_clip_send = Tile::new("content_paste_go", "Send clipboard");
    let t_clip_get = Tile::new(sym::CLIPBOARD, "Get clipboard");
    let t_files = Tile::new(sym::UPLOAD, "Send files");
    let t_link = Tile::new(sym::LINK, "Send link");
    let t_shot = Tile::new("screenshot", "Screenshot");
    let t_ringer = Tile::new("vibration", "Ringer mode");
    let t_dnd = Tile::new("do_not_disturb_on", "Do Not Disturb");
    for t in [&t_mirror, &t_camera, &t_pc, &t_ring, &t_clip_send, &t_clip_get, &t_files, &t_link, &t_shot, &t_ringer, &t_dnd] {
        grid.append(&t.button);
    }
    let mut c = grid.first_child();
    while let Some(child) = c {
        child.set_focusable(false);
        c = child.next_sibling();
    }
    actions.append(&grid);
    let activity_line = label("", &["hm-caption", "dim-label"]);
    activity_line.set_wrap(true);
    activity_line.set_visible(false);
    actions.append(&activity_line);

    // ---- Recent notifications ----
    let alerts_card = card();
    let see_all = link_button("See all");
    let (alerts_head, alerts_meta) = card_head("Notifications", Some(see_all.upcast_ref()));
    alerts_card.append(&alerts_head);
    let alerts_list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    alerts_card.append(&alerts_list);

    // ---- Handoff ----
    let handoff_card = card();
    let send_btn = link_button("Send files…");
    let handoff_actions = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let clear_handoff = link_button("Clear");
    set_accessible_label(&clear_handoff, "Clear the list of recent handoffs", true);
    handoff_actions.append(&clear_handoff);
    handoff_actions.append(&send_btn);
    let (handoff_head, _) = card_head("Shared recently", Some(handoff_actions.upcast_ref()));
    handoff_card.append(&handoff_head);
    let handoff_list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    handoff_card.append(&handoff_list);

    // ---- Device ----
    let device_card = card();
    let (device_head, _) = card_head("This phone", None);
    device_card.append(&device_head);
    let device_grid = gtk::Grid::new();
    device_grid.set_column_spacing(16);
    device_grid.set_row_spacing(6);
    device_card.append(&device_grid);

    // ---- Layout ----
    let left = gtk::Box::new(gtk::Orientation::Vertical, 16);
    left.set_hexpand(true);
    left.append(&media);
    left.append(&device_card);
    let right = gtk::Box::new(gtk::Orientation::Vertical, 16);
    right.set_hexpand(true);
    right.append(&alerts_card);
    right.append(&handoff_card);
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    columns.set_homogeneous(true);
    columns.append(&left);
    columns.append(&right);

    let header = crate::design::widgets::header::PageHeader::new(true);
    header.root.set_margin_bottom(14);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    body.set_margin_top(8);
    body.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    body.set_margin_start(28);
    body.set_margin_end(28);
    body.append(&header.root);
    body.append(&conn);
    body.append(&stats);
    body.append(&actions);
    body.append(&columns);
    // Lens glass for the cards and stat tiles (one ambient layer: the window's).
    let lens = crate::design::tokens::shape::XL;
    crate::design::material::glassify(body.upcast_ref(), "hm-card", lens, crate::design::GlassVariant::Tinted);
    crate::design::material::glassify(body.upcast_ref(), "hm-stat", lens, crate::design::GlassVariant::Clear);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(1180);
    clamp.set_tightening_threshold(900);
    clamp.set_child(Some(&body));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));

    let bin = adw::BreakpointBin::new();
    bin.set_size_request(360, 320);
    bin.set_child(Some(&scroll));
    let medium = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        940.0,
        adw::LengthUnit::Px,
    ));
    medium.add_setter(&columns, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    medium.add_setter(&columns, "homogeneous", Some(&false.to_value()));
    medium.add_setter(&grid, "min-children-per-line", Some(&4u32.to_value()));
    medium.add_setter(&grid, "max-children-per-line", Some(&4u32.to_value()));
    bin.add_breakpoint(medium);
    // Only the last matching breakpoint applies, so each narrower one repeats the wider setters.
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        760.0,
        adw::LengthUnit::Px,
    ));
    narrow.add_setter(&columns, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    narrow.add_setter(&columns, "homogeneous", Some(&false.to_value()));
    narrow.add_setter(&conn_row, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    narrow.add_setter(&conn_actions, "halign", Some(&gtk::Align::Start.to_value()));
    narrow.add_setter(&body, "margin-start", Some(&16.to_value()));
    narrow.add_setter(&body, "margin-end", Some(&16.to_value()));
    narrow.add_setter(&grid, "min-children-per-line", Some(&3u32.to_value()));
    narrow.add_setter(&grid, "max-children-per-line", Some(&3u32.to_value()));
    bin.add_breakpoint(narrow);
    let tiny = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        560.0,
        adw::LengthUnit::Px,
    ));
    tiny.add_setter(&columns, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    tiny.add_setter(&columns, "homogeneous", Some(&false.to_value()));
    tiny.add_setter(&conn_row, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    tiny.add_setter(&conn_actions, "halign", Some(&gtk::Align::Start.to_value()));
    tiny.add_setter(&stats, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    tiny.add_setter(&body, "margin-start", Some(&12.to_value()));
    tiny.add_setter(&body, "margin-end", Some(&12.to_value()));
    tiny.add_setter(&grid, "min-children-per-line", Some(&2u32.to_value()));
    tiny.add_setter(&grid, "max-children-per-line", Some(&2u32.to_value()));
    bin.add_breakpoint(tiny);

    let home = Rc::new(Home {
        root: bin.upcast_ref::<gtk::Widget>().downgrade(),
        ctx: ctx.clone(),
        f: Rc::clone(&f),
        demo,
        header,
        conn_glyph,
        conn_glyph_box,
        conn_title,
        conn_detail,
        conn_secure,
        notices,
        shown_notices: RefCell::new(Vec::new()),
        others,
        shown_others: RefCell::new(Vec::new()),
        conn_btn,
        pair_qr,
        pair_code,
        mode,
        batt_value,
        batt_bar,
        batt_caption,
        batt_estimate,
        batt_trend: Cell::new(None),
        store_value,
        store_bar,
        store_caption,
        storage: RefCell::new(None),
        storage_at: Cell::new(0),
        storage_loading: Cell::new(false),
        alerts_value,
        alerts_caption,
        media_stack,
        media_empty,
        art_stack,
        art,
        art_key: Cell::new(0),
        m_title,
        m_artist,
        m_app,
        prev,
        play,
        play_icon,
        next,
        vol_row,
        vol_label,
        pending_play: Cell::new(None),
        t_mirror,
        t_camera,
        t_pc,
        t_ring,
        t_clip_send,
        t_clip_get,
        t_files,
        t_link,
        t_shot,
        t_ringer,
        t_dnd,
        dnd: Cell::new(None),
        ringer: RefCell::new(None),
        shot_busy: Cell::new(false),
        activity_line,
        alerts_list,
        alerts_meta,
        shown_alerts: RefCell::new(None),
        handoff_list,
        shown_handoff: RefCell::new(None),
        device_grid,
        shown_device: RefCell::new(Vec::new()),
        syncing: Cell::new(false),
        pending: Cell::new(false),
        hooked_scrcpy: Cell::new(false),
    });
    home.wire(&batt_btn, &store_btn, &alerts_btn, &see_all, &send_btn, &vol_down, &vol_up);
    {
        let handoff = Rc::clone(&f.handoff);
        clear_handoff.connect_clicked(move |_| handoff.clear_activity());
    }
    add_send_drop(&bin, &f.handoff);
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
    schedule_greeting(&home);
    bin.upcast()
}

impl Home {
    #[allow(clippy::too_many_arguments)]
    fn wire(
        self: &Rc<Self>,
        batt_btn: &gtk::Button,
        store_btn: &gtk::Button,
        alerts_btn: &gtk::Button,
        see_all: &gtk::Button,
        send_btn: &gtk::Button,
        vol_down: &gtk::Button,
        vol_up: &gtk::Button,
    ) {
        let ctx = &self.ctx;
        // Connection.
        {
            let ctx = ctx.clone();
            self.conn_btn.connect_clicked(move |_| session::toggle_connection(&ctx));
        }
        {
            let ctx = ctx.clone();
            self.pair_qr.connect_clicked(move |_| pairing::present_qr(&ctx));
        }
        {
            let ctx = ctx.clone();
            self.pair_code.connect_clicked(move |_| pairing::present_code(&ctx));
        }
        {
            let weak = Rc::downgrade(self);
            self.mode.connect_selected_notify(move |d| {
                let Some(h) = weak.upgrade() else { return };
                if h.syncing.get() {
                    return;
                }
                let m = match d.selected() {
                    1 => TransportMode::UsbOnly,
                    2 => TransportMode::WifiOnly,
                    _ => TransportMode::Auto,
                };
                if h.ctx.state.with(|d| d.transport_mode) != m {
                    session::set_transport_mode(&h.ctx, m);
                    h.ctx.toast(&format!("Connection mode: {}", transport_mode_label(m)));
                }
            });
        }
        // Stats.
        {
            let weak = Rc::downgrade(self);
            batt_btn.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    let line = h.ctx.state.with(|d| d.telemetry.as_ref().map(|t| battery_line(&t.battery)));
                    h.ctx.toast(&line.unwrap_or_else(|| "No battery reading yet".to_owned()));
                }
            });
        }
        {
            let ctx = ctx.clone();
            store_btn.connect_clicked(move |_| ctx.navigate(Section::Files));
        }
        for b in [alerts_btn, see_all] {
            let ctx = ctx.clone();
            b.connect_clicked(move |_| ctx.navigate(Section::Alerts));
        }
        {
            let ctx = ctx.clone();
            let handoff = Rc::clone(&self.f.handoff);
            send_btn.connect_clicked(move |_| choose_and_send(&ctx, &handoff));
        }

        // Media.
        {
            let weak = Rc::downgrade(self);
            self.play.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    h.toggle_play();
                }
            });
        }
        for (b, action) in [(&self.prev, MediaAction::Prev), (&self.next, MediaAction::Next)] {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    h.media(action);
                }
            });
        }
        for (b, up) in [(vol_down, false), (vol_up, true)] {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    h.volume(up);
                }
            });
        }

        // Quick actions.
        {
            let weak = Rc::downgrade(self);
            self.t_mirror.button.connect_clicked(move |_| {
                let Some(h) = weak.upgrade() else { return };
                scrcpy_ui::toggle_mirror(&h.ctx);
                h.hook_scrcpy();
                h.settle();
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.t_camera.button.connect_clicked(move |_| {
                let Some(h) = weak.upgrade() else { return };
                // Over adb, or in this app over the encrypted link: the camera picks.
                scrcpy_ui::get(&h.ctx).camera.toggle();
                h.hook_scrcpy();
                h.settle();
            });
        }
        {
            let ctx = ctx.clone();
            self.t_pc.button.connect_clicked(move |_| crate::ui::window::show_mirror_page(&ctx, "pcmode"));
        }
        {
            let ctx = ctx.clone();
            self.t_ring.button.connect_clicked(move |_| session::toggle_ring(&ctx));
        }
        {
            let clip = Rc::clone(&self.f.clipboard);
            self.t_clip_send.button.connect_clicked(move |_| clip.push_to_phone());
        }
        {
            let clip = Rc::clone(&self.f.clipboard);
            self.t_clip_get.button.connect_clicked(move |_| clip.pull_from_phone());
        }
        {
            let ctx = ctx.clone();
            let handoff = Rc::clone(&self.f.handoff);
            self.t_files.button.connect_clicked(move |_| choose_and_send(&ctx, &handoff));
        }
        {
            let ctx = ctx.clone();
            let handoff = Rc::clone(&self.f.handoff);
            self.t_link.button.connect_clicked(move |_| ask_link(&ctx, &handoff));
        }
        {
            let weak = Rc::downgrade(self);
            self.t_shot.button.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    h.screenshot();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.t_ringer.button.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    h.cycle_ringer();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            self.t_dnd.button.connect_clicked(move |_| {
                if let Some(h) = weak.upgrade() {
                    h.toggle_dnd();
                }
            });
        }

        // Live sources.
        if self.demo {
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
                h.vol_label.set_text("");
                h.pending_play.set(None);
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
                if !active {
                    h.pending_play.set(None);
                }
            }
            if ch.contains(Changes::TELEMETRY) {
                if let Some(t) = d.telemetry.as_ref().filter(|_| active && !d.telemetry_stale) {
                    // The phone answered: a pending play state is settled once it matches.
                    if h.pending_play.get().is_some_and(|(want, _)| want == t.media.is_playing) {
                        h.pending_play.set(None);
                    }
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
            &self.f.mount.changed,
        ] {
            let weak = Rc::downgrade(self);
            obs.add(move || {
                if let Some(h) = weak.upgrade() {
                    h.schedule();
                }
            });
        }
        // An app icon arrived: the rows are rebuilt with it.
        let weak = Rc::downgrade(self);
        self.f.notifications.icons_changed.add(move || {
            if let Some(h) = weak.upgrade() {
                h.shown_alerts.replace(None);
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

    // MARK: Actions

    fn toggle_play(self: &Rc<Self>) {
        let playing = self.shown_playing();
        let want = !playing;
        self.pending_play.set(Some((want, policy::now_ms())));
        self.render_media();
        if self.demo {
            return;
        }
        self.media(if want { MediaAction::Play } else { MediaAction::Pause });
    }

    /// Whether the play button currently shows "playing" (the pending request wins for 4 s).
    fn shown_playing(&self) -> bool {
        if let Some((want, at)) = self.pending_play.get() {
            if policy::now_ms() - at < 4000 {
                return want;
            }
        }
        self.ctx.state.with(|d| d.telemetry.as_ref().is_some_and(|t| t.media.is_playing))
    }

    fn media(self: &Rc<Self>, action: MediaAction) {
        if self.demo {
            return;
        }
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move { c.media_control(action).await },
            move |r| {
                let Some(h) = weak.upgrade() else { return };
                match r {
                    Ok(()) => h.resync_media(matches!(action, MediaAction::Next | MediaAction::Prev)),
                    Err(e) => {
                        h.pending_play.set(None);
                        h.ctx.toast(&format!("Media control didn't reach the phone: {}", error_text(&e)));
                        h.schedule();
                    }
                }
            },
        );
    }

    /// Asks the phone for its media state shortly after a command, in case no push follows
    /// (some players report late). Artwork is fetched after a track change.
    fn resync_media(self: &Rc<Self>, artwork: bool) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(900), move || {
            let Some(h) = weak.upgrade() else { return };
            let weak = Rc::downgrade(&h);
            h.ctx.hub.call(
                move |c| async move { c.get_telemetry(artwork).await },
                move |r| {
                    let Some(h) = weak.upgrade() else { return };
                    if let Ok(t) = r {
                        let media = t.media;
                        if h.pending_play.get().is_some_and(|(want, _)| want == media.is_playing) {
                            h.pending_play.set(None);
                        }
                        h.ctx.state.update(Changes::TELEMETRY, move |d| {
                            apply_telemetry(&mut d.telemetry, &mut d.telemetry_stale, TelemetryUpdate::Media { media });
                        });
                    }
                },
            );
        });
    }

    fn volume(self: &Rc<Self>, up: bool) {
        let Some((_, q, serial)) = adb_target(&self.ctx, true) else {
            self.ctx.toast(ADB_HINT);
            return;
        };
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(
            async move {
                q.volume(&serial, up).await?;
                q.media_volume(&serial).await
            },
            move |r| {
                let Some(h) = weak.upgrade() else { return };
                match r {
                    Ok(Some(v)) => h.vol_label.set_text(&format!("{}/{}", v.level, v.max)),
                    Ok(None) => {}
                    Err(e) => h.ctx.toast(&format!(
                        "Volume didn't reach the phone: {}",
                        crate::scrcpy_ui::tasks::error_text(&e)
                    )),
                }
            },
        );
    }

    fn screenshot(self: &Rc<Self>) {
        let Some((_, q, serial)) = adb_target(&self.ctx, true) else {
            self.ctx.toast(ADB_HINT);
            return;
        };
        self.shot_busy.set(true);
        self.render_actions();
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(async move { q.screenshot(&serial, None).await }, move |r| {
            let Some(h) = weak.upgrade() else { return };
            h.shot_busy.set(false);
            h.schedule();
            match r {
                Ok(Some(mut png)) => {
                    if gdk::Texture::from_bytes(&glib::Bytes::from(&png[..])).is_err() {
                        png.fill(0);
                        h.ctx.toast("The phone did not return a usable image");
                        return;
                    }
                    // Through the clipboard sync so its echo guard keeps Auto-Sync from sending it back.
                    h.f.clipboard.copy_image("image/png", png);
                    h.ctx.toast("Phone screenshot copied to the clipboard");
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
        let Some((_, q, serial)) = adb_target(&self.ctx, true) else {
            self.ctx.toast(ADB_HINT);
            return;
        };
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
        let Some((s, q, serial)) = adb_target(&self.ctx, true) else {
            self.ctx.toast(ADB_HINT);
            return;
        };
        let link = s.pcmode.link_context(&serial);
        let weak = Rc::downgrade(self);
        self.t_dnd.button.set_sensitive(false);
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
        self.render_connection();
        self.render_notices();
        self.render_others();
        self.render_stats();
        self.render_media();
        self.render_actions();
        self.render_alerts();
        self.render_handoff();
        self.render_device();
        self.syncing.set(false);
        if self.live() && policy::now_ms() - self.storage_at.get() >= 60_000 {
            self.load_storage(false);
        }
    }

    /// The page header: brand, `Phone · Android 16` chip, the phone's name and what is linked.
    fn render_header(&self, ph: Phase) {
        if self.demo {
            let (a, path, b) = crate::design::demo::LENS_LEAD;
            self.header.set_chip(crate::design::demo::LENS_META);
            self.header.set_lead(&format!("{a}{path}{b}"));
            self.render_greeting();
            return;
        }
        let (returning, problem) = self.ctx.state.with(|d| (d.had_session, d.problem_label().is_some()));
        let (name, android, wifi, mount, clip) = self.ctx.state.with(|d| {
            let android = d.session.peer.as_ref().map(|p| match android_release(p.sdk_int) {
                Some(r) => format!("Android {r}"),
                None => format!("Android API {}", p.sdk_int),
            });
            (
                d.phone_name(),
                android,
                matches!(d.session.route, ActiveRoute::Wifi { .. }),
                self.f.mount.mountpoint(),
                self.ctx.settings.borrow().clipboard_autosync,
            )
        });
        let chip = match (&android, ph) {
            (Some(a), Phase::Live) => format!("{name} · {a}"),
            (_, Phase::NotPaired) | (_, Phase::Loading) => String::new(),
            _ => name.clone(),
        };
        self.header.set_chip(&chip);
        let (_title, lead) = match ph {
            Phase::Loading => ("Conduit".to_owned(), String::new()),
            Phase::NotPaired => (
                "Conduit".to_owned(),
                "Plug your phone in over USB, or pair it once to link over Wi-Fi. Everything stays between this computer and your phone.".to_owned(),
            ),
            Phase::Offline => (name, "Not connected. Conduit links by itself when the phone is reachable.".to_owned()),
            Phase::Connecting if problem => (name, "Not connected right now.".to_owned()),
            Phase::Connecting if returning => (name, "Reconnecting. What you see is from a moment ago.".to_owned()),
            Phase::Connecting => (name, "Looking for the phone…".to_owned()),
            Phase::Live => {
                let mut lead = format!("Linked over {} and end-to-end encrypted.", if wifi { "Wi-Fi" } else { "USB" });
                if let Some(m) = mount {
                    lead.push_str(&format!(" Phone storage is mounted at {}.", tilde(&m)));
                }
                if clip {
                    lead.push_str(" Your clipboard follows you both ways.");
                }
                (name, lead)
            }
        };
        self.header.set_lead(&lead);
        self.render_greeting();
    }

    /// The greeting and the date line (local time).
    fn render_greeting(&self) {
        let Ok(now) = glib::DateTime::now_local() else { return };
        let period = day_period(u32::try_from(now.hour()).unwrap_or(0));
        let weekday = u32::try_from(now.day_of_week()).unwrap_or(1);
        let doy = u32::try_from(now.day_of_year()).unwrap_or(1);
        self.header.set_title(&greeting(period, weekday, doy, first_name().as_deref()));
        self.header.set_meta(&now.format("%A, %e %B").map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default());
    }

    fn render_connection(&self) {
        let (ph, title, detail, symbol, connect, mode) = self.ctx.state.with(|d| {
            let ph = phase(d);
            let wifi = matches!(d.session.route, ActiveRoute::Wifi { .. });
            let model = d.phone_name();
            let mut parts: Vec<String> = Vec::new();
            let title = match ph {
                Phase::Connecting if d.problem_label().is_some() => {
                    format!("{model} · {}", d.problem_label().unwrap_or_default().to_lowercase())
                }
                Phase::Loading => "Starting…".to_owned(),
                Phase::NotPaired => "No phone paired".to_owned(),
                Phase::Offline => format!("{model} · not connected"),
                Phase::Connecting if d.had_session => format!("{model} · Reconnecting"),
                Phase::Connecting => format!("{model} · {}", state_label(d.session.state).trim_end_matches('…')),
                Phase::Live => format!("{model} · connected over {}", if wifi { "Wi-Fi" } else { "USB" }),
            };
            match ph {
                Phase::Live => {
                    if let Some(p) = &d.session.peer {
                        parts.push(match android_release(p.sdk_int) {
                            Some(r) => format!("Android {r}"),
                            None => format!("Android API {}", p.sdk_int),
                        });
                    }
                    if let ActiveRoute::Wifi { host, .. } = &d.session.route {
                        parts.push(host.clone());
                    }
                    parts.push(match d.latency_ms {
                        Some(ms) => format!("{ms} ms"),
                        None => "measuring latency".to_owned(),
                    });
                    parts.push(format!("{} mode", transport_mode_label(d.transport_mode)));
                }
                Phase::NotPaired if d.usb.state == UsbPhoneState::Present => {
                    parts.push("A phone with Conduit is plugged in over USB. Pair it once and it links by itself.".into())
                }
                Phase::NotPaired => parts.push(
                    "Link this computer to your Android phone over USB or encrypted Wi-Fi. No account, no server.".into(),
                ),
                Phase::Connecting if d.next_step() == NextStep::PairAgain => {
                    parts.push("It no longer knows this computer.".to_owned());
                }
                Phase::Connecting if d.problem_label().is_some() => {
                    parts.push("Conduit keeps trying and connects by itself.".to_owned());
                }
                Phase::Offline | Phase::Connecting => {
                    parts.extend(link_line(d, policy::now_ms()));
                    // While a notice says why it does not connect, other advice would be wrong.
                    if d.needs_keyring().is_none() && notices(d, false).is_empty() {
                        let stopped = !d.client_alive || d.session.state == ConnState::Disconnected;
                        parts.push(guide_text(d.transport_mode, stopped).to_owned());
                    }
                }
                Phase::Loading => parts.push("Reading this computer's pairing…".into()),
            }
            let symbol = match ph {
                Phase::Live if wifi => sym::WIFI,
                Phase::Live => sym::USB,
                Phase::Connecting => sym::LINK,
                Phase::NotPaired => sym::PHONE,
                _ => sym::LINK_OFF,
            };
            (ph, title, parts.join(" · "), symbol, d.connect_label(), d.transport_mode)
        });
        let (ph, title, detail) = if self.demo {
            (Phase::Live, "Sample phone · connected over USB".to_owned(), "Android 16 · 3 ms · Auto mode · sample".to_owned())
        } else {
            (ph, title, detail)
        };
        icon::set_symbol(&self.conn_glyph, symbol);
        for (c, on) in [("hm-live", ph == Phase::Live), ("hm-wait", ph == Phase::Connecting)] {
            if on {
                self.conn_glyph_box.add_css_class(c);
            } else {
                self.conn_glyph_box.remove_css_class(c);
            }
        }
        self.render_header(ph);
        self.conn_title.set_text(&title);
        self.conn_detail.set_text(&detail);
        self.conn_detail.set_tooltip_text(Some(&detail));
        self.conn_secure.set_visible(ph == Phase::Live);
        let paired = matches!(ph, Phase::Live | Phase::Offline | Phase::Connecting);
        self.pair_qr.set_visible(ph == Phase::NotPaired);
        self.pair_code.set_visible(ph == Phase::NotPaired);
        self.mode.set_visible(paired);
        self.conn_btn.set_visible(paired);
        let running = ph == Phase::Live || ph == Phase::Connecting;
        self.conn_btn.set_label(if running { "Disconnect" } else { connect });
        if running {
            self.conn_btn.remove_css_class("suggested-action");
        } else {
            self.conn_btn.add_css_class("suggested-action");
        }
        let idx = match mode {
            TransportMode::Auto => 0,
            TransportMode::UsbOnly => 1,
            TransportMode::WifiOnly => 2,
        };
        if self.mode.selected() != idx {
            self.mode.set_selected(idx);
        }
    }

    fn render_notices(self: &Rc<Self>) {
        let next = if self.demo {
            Vec::new()
        } else {
            // Notification access has its own line in the Notifications card.
            self.ctx.state.with(|d| notices(d, false))
        };
        if *self.shown_notices.borrow() == next {
            return;
        }
        clear(&self.notices);
        self.notices.set_visible(!next.is_empty());
        for n in &next {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.add_css_class("hm-problem");
            let ic = icon::icon(n.symbol, 20, false);
            ic.set_valign(gtk::Align::Center);
            row.append(&ic);
            let l = label(&n.text, &[]);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_hexpand(true);
            row.append(&l);
            if let Some((title, fix)) = n.action {
                let b = link_button(title);
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    let Some(h) = weak.upgrade() else { return };
                    match fix {
                        Fix::TryNow => session::try_now(&h.ctx),
                        Fix::Permissions => crate::ui::settings::show_category(&h.ctx, "permissions"),
                        Fix::PairAgain => {
                            if let Some(p) = h.ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone())) {
                                pairing::present_again(&h.ctx, &p);
                            }
                        }
                    }
                });
                row.append(&b);
            }
            self.notices.append(&row);
        }
        self.shown_notices.replace(next);
    }

    /// `Other phones  [Work · Nearby] [Old phone]`: a click switches.
    fn render_others(&self) {
        let next = if self.demo {
            vec![("work".to_owned(), "Work (sample) · Nearby".to_owned())]
        } else {
            self.ctx.state.with(super::phones::tray_entries)
        };
        if *self.shown_others.borrow() == next {
            return;
        }
        clear(&self.others);
        self.others.set_visible(!next.is_empty());
        self.others.append(&label("Other phones", &["dim-label", "hm-conn-detail"]));
        for (peer, text) in next.iter().take(3) {
            let b = crate::design::widgets::lens::chip(text, false);
            if let Some(l) = b.child().and_downcast::<gtk::Label>() {
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            }
            b.set_tooltip_text(Some("Switch to this phone"));
            let (ctx, peer, demo) = (self.ctx.clone(), peer.clone(), self.demo);
            b.connect_clicked(move |_| {
                if !demo {
                    super::phones::switch(&ctx, &peer);
                }
            });
            self.others.append(&b);
        }
        if next.len() > 3 {
            let more = crate::design::widgets::lens::chip("All phones", false);
            let ctx = self.ctx.clone();
            more.connect_clicked(move |_| super::phones::present(&ctx));
            self.others.append(&more);
        }
        self.shown_others.replace(next);
    }

    fn render_stats(&self) {
        let live = self.live();
        // Battery.
        let reading = if self.demo {
            Some((82u8, true, "82% · Charging (USB) · sample".to_owned(), false))
        } else {
            self.ctx.state.with(|d| {
                d.telemetry
                    .as_ref()
                    .filter(|_| d.is_paired())
                    .map(|t| (t.battery.level_pct.min(100), t.battery.is_charging, battery_line(&t.battery), d.telemetry_stale || !d.is_active()))
            })
        };
        match reading {
            Some((level, charging, line, stale)) => {
                self.batt_value.set_text(&format!("{level}%"));
                self.batt_bar.set_value(f64::from(level));
                let caption = line.split_once(" · ").map(|(_, rest)| rest.to_owned()).unwrap_or_else(|| {
                    if charging { "Charging".to_owned() } else { "On battery".to_owned() }
                });
                self.batt_caption.set_text(&if stale { format!("Last known · {caption}") } else { caption });
                let est = if self.demo {
                    Some("Full in about 35 min".to_owned())
                } else {
                    self.batt_trend.get().and_then(|t| t.estimate())
                };
                self.batt_estimate.set_text(&est.unwrap_or_else(|| {
                    if stale { String::new() } else { "Estimating time from this session…".to_owned() }
                }));
            }
            None => {
                self.batt_value.set_text("–");
                self.batt_bar.set_value(0.0);
                self.batt_caption.set_text(if live { "Waiting for the phone" } else { "Connect to read" });
                self.batt_estimate.set_text("");
            }
        }
        // Storage.
        let storage = if self.demo {
            Some(Ok(StorageInfo { total_bytes: 128_000_000_000, used_bytes: 87_000_000_000, free_bytes: 41_000_000_000, all_files_access: true }))
        } else {
            self.storage.borrow().clone()
        };
        match storage {
            Some(Ok(s)) if s.total_bytes > 0 => {
                let used = s.used_bytes as f64 / s.total_bytes as f64;
                self.store_value.set_text(&format!("{:.0}%", used * 100.0));
                self.store_bar.set_value(used.clamp(0.0, 1.0));
                self.store_caption.set_text(&if s.all_files_access {
                    storage_line(&s)
                } else {
                    format!("{} · All Files Access is off on the phone", storage_line(&s))
                });
            }
            Some(Err(e)) => {
                self.store_value.set_text("–");
                self.store_bar.set_value(0.0);
                self.store_caption.set_text(&e);
            }
            _ => {
                self.store_value.set_text("–");
                self.store_bar.set_value(0.0);
                self.store_caption.set_text(if live { "Reading…" } else { "Connect to read" });
            }
        }
        // Notifications.
        let (alerting, _) = self.alert_items();
        let apps: Vec<&str> = {
            let mut v: Vec<&str> = Vec::new();
            for i in &alerting {
                let n = notifications::app_name(i);
                if !v.contains(&n) {
                    v.push(n);
                }
            }
            v
        };
        let needs = !self.demo && self.f.notifications.needs_access();
        self.alerts_value.set_text(&if live || !alerting.is_empty() { alerting.len().to_string() } else { "–".to_owned() });
        self.alerts_caption.set_text(&if needs {
            "Notification access is off on the phone".to_owned()
        } else if !live && alerting.is_empty() {
            "Connect to see them".to_owned()
        } else {
            match apps.as_slice() {
                [] => "All caught up".to_owned(),
                [a] => format!("from {a}"),
                [a, b] => format!("from {a} and {b}"),
                [a, b, rest @ ..] => format!("from {a}, {b} and {} more", rest.len()),
            }
        });
    }

    fn alert_items(&self) -> (Vec<NotificationItem>, Vec<NotificationItem>) {
        let (a, q) = self.f.notifications.sections();
        if self.demo && a.is_empty() {
            let items = notifications::sample_items(policy::now_ms());
            return policy::split_sections(items, notifications::is_quiet, |i| i.post_time_ms, |i| i.key.clone());
        }
        (a, q)
    }

    fn render_media(&self) {
        let live = self.live();
        let view = if self.demo {
            Some(MediaView {
                title: "Night Drive".into(),
                artist: "Sample Artist".into(),
                app: "Playing on Music · sample".into(),
                playing: true,
                can_prev: true,
                can_next: true,
            })
        } else {
            let (alerting, quiet) = self.alert_items();
            let all: Vec<NotificationItem> = alerting.into_iter().chain(quiet).collect();
            self.ctx.state.with(|d| {
                let t = d.telemetry.as_ref().filter(|_| d.is_active())?;
                let m = &t.media;
                (m.available && !m.title.trim().is_empty()).then(|| MediaView {
                    title: m.title.clone(),
                    artist: match (m.artist.trim().is_empty(), m.album.trim().is_empty()) {
                        (false, false) => format!("{} — {}", m.artist, m.album),
                        (false, true) => m.artist.clone(),
                        (true, false) => m.album.clone(),
                        (true, true) => String::new(),
                    },
                    app: format!("Playing on {}", media_app_name(&m.package, &all)),
                    playing: m.is_playing,
                    can_prev: m.can_prev,
                    can_next: m.can_next,
                })
            })
        };
        match view {
            Some(v) => {
                if self.m_title.text() != v.title {
                    self.m_title.set_text(&v.title);
                }
                self.m_title.set_tooltip_text(Some(&v.title));
                self.m_artist.set_text(&v.artist);
                self.m_artist.set_visible(!v.artist.is_empty());
                let playing = if self.demo { v.playing } else { self.shown_playing() };
                let app = if playing { v.app.clone() } else { v.app.replacen("Playing on", "Paused on", 1) };
                self.m_app.set_text(&app);
                icon::set_symbol(&self.play_icon, if playing { sym::PAUSE } else { sym::PLAY });
                set_accessible_label(&self.play, if playing { "Pause" } else { "Play" }, true);
                self.prev.set_sensitive(v.can_prev);
                self.next.set_sensitive(v.can_next);
                self.vol_row.set_visible(!self.demo && adb_available(&self.ctx));
                self.show_artwork();
                if self.media_stack.visible_child_name().as_deref() != Some("playing") {
                    self.media_stack.set_visible_child_name("playing");
                }
            }
            None => {
                self.media_empty.set_text(if live {
                    "Nothing playing on the phone. Start music or a podcast there and the controls appear here."
                } else {
                    "Connect your phone to see and control what it plays."
                });
                if self.media_stack.visible_child_name().as_deref() != Some("empty") {
                    self.media_stack.set_visible_child_name("empty");
                }
            }
        }
    }

    fn show_artwork(&self) {
        if self.demo {
            self.art_stack.set_visible_child_name("none");
            return;
        }
        let jpeg = self.ctx.state.with(|d| d.telemetry.as_ref().and_then(|t| t.media.artwork_jpeg.clone()));
        match jpeg {
            Some(jpeg) => {
                let k = art_fingerprint(&jpeg);
                if k != self.art_key.get() {
                    self.art_key.set(k);
                    match gdk::Texture::from_bytes(&glib::Bytes::from_owned(jpeg)) {
                        Ok(t) => {
                            self.art.set_paintable(Some(&t));
                            self.art_stack.set_visible_child_name("art");
                        }
                        Err(_) => self.art_stack.set_visible_child_name("none"),
                    }
                }
            }
            None => {
                if self.art_key.replace(0) != 0 {
                    self.art_stack.set_visible_child_name("none");
                    self.art.set_paintable(gdk::Paintable::NONE);
                }
            }
        }
    }

    fn render_actions(&self) {
        let live = self.live();
        let paired = self.demo || self.ctx.state.with(|d| d.is_paired());
        let adb = !self.demo && adb_available(&self.ctx);
        let (mirror_on, camera_on) = (mirror_on(), camera_on());
        let pc_on = scrcpy_ui::existing().is_some_and(|s| s.pcmode.is_active());
        // The screen and the camera need the encrypted link or an adb route.
        let video = paired && (live || adb);
        let ringing = live && self.ctx.state.with(|d| d.is_ringing());
        let need_pair = (!paired).then_some("Needs a paired phone");
        let need_live = (!live).then_some("Connect the phone first");
        let clip_backend = self.f.clipboard.has_backend();

        let need_link = need_pair.or((!video).then_some("Connect the phone first"));
        self.t_mirror.set(mirror_on, video || mirror_on, if mirror_on { "Live · click to stop" } else { "Show the screen here" }, need_link.filter(|_| !mirror_on));
        self.t_camera.set(camera_on, video || camera_on, if camera_on { "Live · click to stop" } else { "Use as a camera here" }, need_link.filter(|_| !camera_on));
        self.t_pc.set(pc_on, paired, if pc_on { "Running" } else { "Desktop on a display" }, need_pair);
        self.t_ring.set(ringing, live, if ringing { "Ringing · click to stop" } else { "Ring at full volume" }, need_live);
        let clip_busy = self.f.clipboard.is_busy();
        self.t_clip_send.set(
            false,
            live && clip_backend && !clip_busy,
            if clip_busy { "Working…" } else { "This computer → phone" },
            need_live.or((!clip_backend).then_some("Install wl-clipboard (Wayland) or xclip (X11)")),
        );
        self.t_clip_get.set(false, live && !clip_busy, if clip_busy { "Working…" } else { "Phone → this computer" }, need_live);
        let sending = self.f.handoff.is_sending();
        let can_send = self.demo || self.f.handoff.is_connected();
        self.t_files.set(
            sending,
            can_send && !sending,
            if sending { "Sending…" } else { "To Download/Conduit" },
            need_live.or(Some("Or drop files anywhere on Home")),
        );
        self.t_link.set(false, can_send, "Opens on the phone", need_live);
        let busy = self.shot_busy.get();
        self.t_shot.set(busy, live && adb && !busy, if busy { "Capturing…" } else { "Copy phone screen" }, (!adb).then_some(ADB_HINT));
        let ringer_sub = self.ringer.borrow().clone().unwrap_or_else(|| "Ring · Vibrate · Mute".to_owned());
        self.t_ringer.set(false, live && adb, &ringer_sub, (!adb).then_some(ADB_HINT));
        let dnd = self.dnd.get();
        self.t_dnd.set(
            dnd == Some(true),
            live && adb,
            match dnd {
                Some(true) => "On",
                Some(false) => "Off",
                None => "Phone focus mode",
            },
            (!adb).then_some(ADB_HINT),
        );
        icon::set_symbol(&self.t_dnd.icon, if dnd == Some(true) { "do_not_disturb_on" } else { "do_not_disturb_off" });
        self.publish_bar(live, ringing, clip_backend, can_send);
        let line = self.f.handoff.status().or_else(|| self.f.clipboard.status()).unwrap_or_default();
        if self.activity_line.text() != line {
            self.activity_line.set_text(&line);
            self.activity_line.set_visible(!line.is_empty());
        }
    }

    /// Status-bar quick actions: Ring / Stop, Send clipboard, Send files.
    fn publish_bar(&self, live: bool, ringing: bool, clip_backend: bool, can_send: bool) {
        use crate::ui::PageAction;
        let (c1, c3) = (self.ctx.clone(), self.ctx.clone());
        let clip = Rc::clone(&self.f.clipboard);
        let handoff = Rc::clone(&self.f.handoff);
        self.ctx.set_page_actions(
            Section::Home,
            vec![
                PageAction::new(sym::RING, if ringing { "Stop ringing" } else { "Find phone" }, move || session::toggle_ring(&c1))
                    .active(ringing)
                    .sensitive(live),
                PageAction::new("content_paste_go", "Send clipboard", move || clip.push_to_phone())
                    .sensitive(live && clip_backend),
                PageAction::new(sym::UPLOAD, "Send files", move || choose_and_send(&c3, &handoff)).sensitive(can_send),
            ],
        );
    }

    fn render_alerts(self: &Rc<Self>) {
        let live = self.live();
        let (alerting, _) = self.alert_items();
        let now = policy::now_ms();
        let lines: Vec<AlertLine> = alerting
            .iter()
            .take(4)
            .map(|n| {
                let code = notifications::otp_for(n).filter(|_| !n.redacted);
                let (title, _) = alert_texts(n);
                AlertLine {
                    package: n.package.clone(),
                    app: notifications::app_name(n).to_owned(),
                    title,
                    age: age_text(now, n.post_time_ms),
                    code,
                }
            })
            .collect();
        let extra = alerting.len().saturating_sub(lines.len());
        self.alerts_meta.set_text(&if extra > 0 { format!("+{extra} more") } else { String::new() });
        let needs = !self.demo && self.f.notifications.needs_access();
        let key = (live, needs, lines.clone());
        if self.shown_alerts.borrow().as_ref() == Some(&key) {
            return;
        }
        self.shown_alerts.replace(Some(key));
        clear(&self.alerts_list);
        if needs {
            self.alerts_list.append(&note_row(
                sym::ALERTS_OFF,
                "Notification access is off on the phone",
                Some(("How to fix", Section::Alerts)),
                &self.ctx,
            ));
            return;
        }
        if lines.is_empty() {
            self.alerts_list.append(&note_row(
                if live { sym::CHECK } else { sym::LINK_OFF },
                if live { "You're all caught up" } else { "Connect your phone to see its notifications" },
                None,
                &self.ctx,
            ));
            return;
        }
        let store = Rc::clone(&self.f.notifications);
        for l in &lines {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.add_css_class("hm-row");
            row.append(&app_avatar(Some(&store), &l.package, &l.app, 28));
            let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
            col.set_hexpand(true);
            let meta = label(&format!("{} · {}", l.app, l.age), &["hm-meta", "dim-label"]);
            meta.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let t = label(&l.title, &["hm-row-title"]);
            t.set_ellipsize(gtk::pango::EllipsizeMode::End);
            col.append(&meta);
            col.append(&t);
            row.append(&col);
            if let Some(code) = &l.code {
                let b = gtk::Button::with_label("Copy code");
                b.add_css_class("pill");
                b.add_css_class("hm-chip");
                b.add_css_class("suggested-action");
                b.set_valign(gtk::Align::Center);
                let store = Rc::clone(&store);
                let code = code.clone();
                b.connect_clicked(move |b| {
                    store.copy_code(&code);
                    b.set_label("Copied");
                });
                row.append(&b);
            }
            let click = gtk::GestureClick::new();
            let ctx = self.ctx.clone();
            click.connect_released(move |_, _, _, _| ctx.navigate(Section::Alerts));
            col.add_controller(click);
            set_accessible_label(&row, &format!("{}, {}, {}", l.app, l.title, l.age), false);
            self.alerts_list.append(&row);
        }
    }

    fn render_handoff(self: &Rc<Self>) {
        let entries: Vec<ActivityEntry> = self.f.handoff.activity().into_iter().take(4).collect();
        let key: Vec<i64> = entries.iter().map(|e| e.at_ms).collect();
        let minute = policy::now_ms() / 60_000;
        let mut full_key = key.clone();
        full_key.push(minute);
        if self.shown_handoff.borrow().as_ref() == Some(&full_key) {
            return;
        }
        self.shown_handoff.replace(Some(full_key));
        clear(&self.handoff_list);
        if entries.is_empty() {
            self.handoff_list.append(&note_row(
                sym::DEVICES,
                "Screenshots, links and files shared between the phone and this computer show up here. Drop files on Home to send them.",
                None,
                &self.ctx,
            ));
            return;
        }
        let now = policy::now_ms();
        for e in &entries {
            self.handoff_list.append(&activity_row(&self.f.handoff, e, now));
        }
    }

    fn render_device(&self) {
        let rows: Vec<(String, String)> = if self.demo {
            vec![
                ("Model".into(), "Sample phone".into()),
                ("Android".into(), "16 (API 36)".into()),
                ("Conduit on phone".into(), "2.0 · sample".into()),
            ]
        } else {
            let mount = self.f.mount.mountpoint().map(|p| p.display().to_string());
            self.ctx.state.with(|d| {
                let mut v: Vec<(String, String)> = Vec::new();
                if let Some(p) = d.paired_summary() {
                    let own = d.active_phone().and_then(|a| a.model.clone()).unwrap_or_else(|| p.name.clone());
                    v.push(("Paired as".into(), own));
                }
                if let Some(peer) = &d.session.peer {
                    if !peer.device_model.trim().is_empty() {
                        v.push(("Model".into(), peer.device_model.clone()));
                    }
                    v.push((
                        "Android".into(),
                        match android_release(peer.sdk_int) {
                            Some(r) => format!("{r} (API {})", peer.sdk_int),
                            None => format!("API {}", peer.sdk_int),
                        },
                    ));
                    v.push(("Conduit on phone".into(), format!("{} · protocol v{}", peer.app_version, peer.protocol_version)));
                }
                v.push((
                    "USB".into(),
                    match d.usb.state {
                        UsbPhoneState::Present => "Plugged in".into(),
                        UsbPhoneState::Unknown => "Unknown".into(),
                        _ => "Not plugged in".into(),
                    },
                ));
                if let Some(lan) = &d.phone_lan {
                    v.push((
                        "Wireless".into(),
                        if lan.wireless_enabled && lan.listening { format!("On · port {}", lan.port) } else { "Off on the phone".into() },
                    ));
                }
                if let Some(p) = d.permissions {
                    v.push(("Notification access".into(), if p.notification_listener_granted { "On".into() } else { "Off".into() }));
                    v.push(("All Files Access".into(), if p.all_files_access { "On".into() } else { "Off".into() }));
                }
                if let Some(m) = mount {
                    v.push(("Files mounted at".into(), m));
                }
                v
            })
        };
        if *self.shown_device.borrow() == rows {
            return;
        }
        while let Some(c) = self.device_grid.first_child() {
            self.device_grid.remove(&c);
        }
        for (i, (k, v)) in rows.iter().enumerate() {
            let row = i32::try_from(i).unwrap_or(0);
            let kl = label(k, &["dim-label", "hm-kv-key"]);
            kl.set_valign(gtk::Align::Start);
            let vl = label(v, &["hm-kv-value"]);
            vl.set_hexpand(true);
            vl.set_wrap(true);
            vl.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            vl.set_selectable(true);
            self.device_grid.attach(&kl, 0, row, 1, 1);
            self.device_grid.attach(&vl, 1, row, 1, 1);
        }
        self.shown_device.replace(rows);
    }
}

/// Whether the phone's screen is being shown, in the app or in a scrcpy window.
fn mirror_on() -> bool {
    scrcpy_ui::existing().is_some_and(|s| s.mirror_running())
        || crate::wireless_video::existing().is_some_and(|v| v.is_active(WirelessStreamKind::Mirror))
}

/// The same for the phone's camera.
fn camera_on() -> bool {
    scrcpy_ui::existing().is_some_and(|s| s.camera.is_running())
        || crate::wireless_video::existing().is_some_and(|v| v.is_active(WirelessStreamKind::Camera))
}

/// Re-renders the greeting at the next period boundary (05, 08, 12, 17, 21 and midnight, which
/// also turns the date), then schedules the next one. One timer, no polling.
fn schedule_greeting(home: &Rc<Home>) {
    let Ok(now) = glib::DateTime::now_local() else { return };
    let (h, m, s) = (now.hour(), now.minute(), now.second());
    let secs = secs_to_next_period(
        u32::try_from(h).unwrap_or(0),
        u32::try_from(m).unwrap_or(0),
        u32::try_from(s).unwrap_or(0),
    );
    let weak = Rc::downgrade(home);
    glib::timeout_add_seconds_local_once(secs + 1, move || {
        if let Some(home) = weak.upgrade() {
            home.render_greeting();
            schedule_greeting(&home);
        }
    });
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// A quiet one-line note with an optional "go there" link.
fn note_row(symbol: &str, text: &str, link: Option<(&str, Section)>, ctx: &Ctx) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("hm-note");
    let ic = icon::icon(symbol, 18, false);
    ic.set_valign(gtk::Align::Center);
    row.append(&ic);
    let l = label(text, &["dim-label"]);
    l.set_wrap(true);
    l.set_hexpand(true);
    row.append(&l);
    if let Some((t, section)) = link {
        let b = link_button(t);
        let ctx = ctx.clone();
        b.connect_clicked(move |_| ctx.navigate(section));
        row.append(&b);
    }
    row
}

/// One handoff: what, where / when, and what can be done with it.
fn activity_row(h: &Rc<Handoff>, e: &ActivityEntry, now: i64) -> gtk::Box {
    let when = age_text(now, e.at_ms);
    let (symbol, title, meta): (&str, String, String) = match &e.what {
        Activity::Screenshot(s) => (
            sym::CAMERA,
            "Screenshot from phone".to_owned(),
            format!("{}×{} · {} · {when}", s.width, s.height, policy::format_bytes(s.size_bytes)),
        ),
        Activity::LinkIn(url) => (sym::LINK, "Link from phone".to_owned(), format!("{} · {when}", policy::url_host(url))),
        Activity::LinkOut(url) => (sym::SEND, "Link sent to phone".to_owned(), format!("{} · {when}", policy::url_host(url))),
        Activity::TextIn(text) => (sym::CLIPBOARD, "Text from phone".to_owned(), format!("{} · {when}", policy::preview(text, 48))),
        Activity::ClipboardIn { chars } => (sym::CLIPBOARD, "Phone clipboard copied".to_owned(), format!("{chars} characters · {when}")),
        Activity::FilesIn { saved, total, failure, .. } => (
            sym::DOWNLOAD,
            match (saved.len(), *total) {
                (1, 1) => saved[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                (n, t) if n == t => format!("{n} files from phone"),
                (n, t) => format!("{n} of {t} files from phone"),
            },
            match failure {
                Some(f) => format!("{f} · {when}"),
                None => format!("Downloads/Conduit · {when}"),
            },
        ),
        Activity::FileOut { name } => (sym::UPLOAD, name.clone(), format!("Sent to Download/Conduit · {when}")),
    };
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("hm-row");
    let lead: gtk::Widget = match &e.what {
        Activity::Screenshot(s) => match gdk::Texture::from_bytes(&glib::Bytes::from(&s.preview_jpeg)) {
            Ok(tex) => {
                let pic = gtk::Picture::for_paintable(&tex);
                pic.set_size_request(28, 28);
                pic.set_content_fit(gtk::ContentFit::Cover);
                pic.add_css_class("hm-thumb");
                pic.set_overflow(gtk::Overflow::Hidden);
                pic.upcast()
            }
            Err(_) => glyph(symbol, 28).0.upcast(),
        },
        _ => glyph(symbol, 28).0.upcast(),
    };
    row.append(&lead);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    let t = label(&title, &["hm-row-title"]);
    t.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let m = label(&meta, &["hm-meta", "dim-label"]);
    m.set_ellipsize(gtk::pango::EllipsizeMode::End);
    col.append(&t);
    col.append(&m);
    row.append(&col);
    let chip = |text: &str| {
        let b = gtk::Button::with_label(text);
        b.add_css_class("pill");
        b.add_css_class("hm-chip");
        b.set_valign(gtk::Align::Center);
        b
    };
    match &e.what {
        Activity::Screenshot(s) => {
            let copy = chip("Copy");
            let (h1, s1) = (Rc::clone(h), s.clone());
            copy.connect_clicked(move |_| h1.copy_screenshot(&s1));
            let save = chip("Save");
            let (h2, s2) = (Rc::clone(h), s.clone());
            save.connect_clicked(move |_| h2.save_screenshot(&s2));
            row.append(&copy);
            row.append(&save);
        }
        Activity::LinkIn(url) => {
            let open = chip("Open");
            let (h1, u1) = (Rc::clone(h), url.clone());
            open.connect_clicked(move |_| h1.open_url(&u1));
            row.append(&open);
        }
        Activity::TextIn(text) => {
            let copy = chip("Copy");
            let (h1, t1) = (Rc::clone(h), text.clone());
            copy.connect_clicked(move |_| h1.copy_text_from_activity(&t1));
            row.append(&copy);
        }
        Activity::FilesIn { saved, can_open, .. } => {
            if let Some(first) = saved.first().cloned() {
                if saved.len() == 1 && *can_open {
                    let open = chip("Open");
                    let (h1, p1) = (Rc::clone(h), first.clone());
                    open.connect_clicked(move |_| h1.open_local(&p1, false));
                    row.append(&open);
                }
                let show = chip("Show");
                let h2 = Rc::clone(h);
                show.connect_clicked(move |_| h2.open_local(&first, true));
                row.append(&show);
            }
        }
        Activity::LinkOut(_) | Activity::ClipboardIn { .. } | Activity::FileOut { .. } => {}
    }
    row
}

/// A file chooser for sending files to the phone.
fn choose_and_send(ctx: &Ctx, handoff: &Rc<Handoff>) {
    if !ctx.state.with(|d| d.is_active()) {
        ctx.toast("Connect the phone first");
        return;
    }
    let dialog = gtk::FileDialog::new();
    dialog.set_title("Send to phone");
    dialog.set_accept_label(Some("Send"));
    let window = ctx.window();
    let handoff = Rc::clone(handoff);
    ctx.hub.for_this_phone().when(async move { dialog.open_multiple_future(window.as_ref()).await }, move |picked| {
        if let Ok(model) = picked {
            handoff.send_files(files_of(&model));
        }
    });
}

/// Asks for an http(s) link and opens it on the phone.
fn ask_link(ctx: &Ctx, handoff: &Rc<Handoff>) {
    let dialog = adw::AlertDialog::new(Some("Open a link on the phone"), Some("Only http and https links are sent."));
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some("https://"));
    entry.set_activates_default(true);
    // Prefill from this computer's clipboard when it holds a link (read locally, never logged).
    if let Some(display) = gdk::Display::default() {
        let entry2 = entry.clone();
        display.clipboard().read_text_async(None::<&gio::Cancellable>, move |r| {
            if let Ok(Some(t)) = r {
                if entry2.text().is_empty() && policy::validated_url(t.trim()).is_some() {
                    entry2.set_text(t.trim());
                }
            }
        });
    }
    dialog.set_extra_child(Some(&entry));
    dialog.add_responses(&[("cancel", "Cancel"), ("send", "Send")]);
    dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("send"));
    dialog.set_close_response("cancel");
    let window = ctx.window();
    let handoff = Rc::clone(handoff);
    crate::ui::alerts::one_phone(ctx, &dialog);
    let phone = ctx.hub.for_this_phone();
    let ctx = ctx.clone();
    phone.when(async move { dialog.choose_future(window.as_ref()).await }, move |answer| {
        if answer == "send" {
            let text = entry.text().to_string();
            if !handoff.send_url(text.trim()) {
                ctx.toast("That isn't an http or https link (or the phone isn't connected)");
            }
        }
    });
}

/// Drops of files on Home are sent to the phone; a dropped link opens there.
fn add_send_drop(widget: &impl IsA<gtk::Widget>, handoff: &Rc<Handoff>) {
    let target = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    target.set_types(&[gdk::FileList::static_type(), glib::GString::static_type()]);
    let handoff = Rc::clone(handoff);
    target.connect_drop(move |_, value, _, _| {
        if let Ok(list) = value.get::<gdk::FileList>() {
            let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            if paths.is_empty() {
                return false;
            }
            handoff.send_files(paths);
            return true;
        }
        if let Ok(text) = value.get::<String>() {
            return handoff.send_url(text.trim());
        }
        false
    });
    widget.add_controller(target);
}

/// A cheap fingerprint of artwork bytes so an unchanged image is not decoded again.
fn art_fingerprint(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ bytes.len() as u64;
    for b in bytes.iter().take(4096) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h | 1
}

/// Page-local styles. Colours are libadwaita's named colours, so they follow the theme. No
/// transforms or size changes on hover: only colour transitions, so nothing moves.
const CSS: &str = r#"
.hm-card {
  background-color: transparent;
  color: @cg_ink;
  padding: 18px 20px;
}
.hm-card-title { font-weight: 600; font-size: 17px; letter-spacing: -0.17px; color: @cg_ink_strong; }
.hm-meta { font-size: 12px; }
.hm-conn-title { font-size: 19px; font-weight: 700; letter-spacing: -0.2px; }
.hm-conn-detail { font-size: 13px; }
.hm-secure { font-size: 12px; color: @success_color; margin-top: 2px; }
.hm-problem {
  padding: 10px 12px; border-radius: 12px; font-size: 13px;
  background-color: alpha(@warning_color, 0.14); color: @cg_ink;
}
.hm-glyph {
  border-radius: 14px;
  background-color: alpha(currentColor, 0.07);
  color: alpha(currentColor, 0.75);
  transition: background-color 200ms ease-out, color 200ms ease-out;
}
.hm-glyph.hm-live { background-color: alpha(@accent_bg_color, 0.16); color: @accent_color; }
.hm-glyph.hm-wait { background-color: alpha(@warning_color, 0.16); color: @warning_color; }
button.hm-pill {
  min-height: 40px; padding: 0 20px; font-weight: 600; border-radius: 999px;
  background-color: alpha(@cg_ink, 0.08); background-image: none; border: none;
  box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink;
}
button.hm-pill:hover { background-color: alpha(@cg_ink, 0.13); }
button.hm-pill.suggested-action { background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: inset 0 1px alpha(white, 0.55); }
.hm-mode > button {
  min-height: 40px; border-radius: 999px; padding: 0 14px;
  background-color: alpha(@cg_ink, 0.08); background-image: none; border: none;
  box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink;
}
button.hm-stat {
  border-radius: 18px; padding: 16px 18px;
  background-color: transparent; background-image: none; border: none; box-shadow: none;
  color: @cg_ink;
  transition: background-color 160ms ease-out;
}
button.hm-stat:hover { background-color: alpha(@cg_ink, 0.04); }
button.hm-stat:active { background-color: alpha(@cg_ink, 0.08); }
.hm-stat-title { font-size: 13px; font-weight: 600; opacity: 0.8; }
.hm-big { font-size: 28px; font-weight: 700; letter-spacing: -0.5px; }
.hm-caption { font-size: 12px; }
levelbar.hm-bar trough { min-height: 6px; border-radius: 999px; background-color: alpha(currentColor, 0.08); border: none; box-shadow: none; }
levelbar.hm-bar block { min-height: 6px; border-radius: 999px; border: none; }
levelbar.hm-bar block.filled { background-color: @cg_lens_accent; }
levelbar.hm-bar block.hm-low { background-color: @error_color; }
levelbar.hm-bar block.hm-mid { background-color: @warning_color; }
levelbar.hm-bar block.hm-full { background-color: @success_color; }
levelbar.hm-bar block.hm-st { background-color: @cg_lens_accent; }
levelbar.hm-bar block.empty { background-color: transparent; }
.hm-art { border-radius: 14px; }
.hm-media-title { font-size: 17px; font-weight: 700; }
button.hm-play {
  min-width: 48px; min-height: 48px; padding: 0;
  background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: inset 0 1px alpha(white, 0.55);
  transition: background-color 150ms ease-out;
}
button.hm-play:hover { background-color: mix(@accent_bg_color, white, 0.1); }
button.hm-play:active { background-color: mix(@accent_bg_color, black, 0.1); }
button.hm-ctl { min-width: 40px; min-height: 40px; padding: 0; }
button.hm-ctl-small { min-width: 32px; min-height: 32px; padding: 0; }
button.hm-tile {
  border-radius: 16px; padding: 12px 14px;
  background-color: @cg_card_inner; background-image: none; border: none;
  box-shadow: inset 0 1px @cg_rim_soft;
  transition: background-color 160ms ease-out, color 160ms ease-out;
}
button.hm-tile:hover { background-color: alpha(@cg_ink, 0.10); }
button.hm-tile:active { background-color: alpha(@cg_ink, 0.14); }
button.hm-tile.hm-on { background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: inset 0 1px alpha(white, 0.52); }
button.hm-tile.hm-on:hover { background-color: @cg_accent_hover; }
button.hm-tile:disabled { opacity: 0.5; }
.hm-tile-title { font-weight: 700; font-size: 13.5px; }
.hm-tile-sub { font-size: 11.5px; opacity: 0.72; }
.hm-row { padding: 6px 2px; min-height: 40px; }
.hm-row-title { font-size: 13.5px; font-weight: 600; }
.hm-note { padding: 6px 2px; }
button.hm-chip { min-height: 26px; padding: 0 12px; font-size: 12.5px; font-weight: 600; }
button.hm-link { min-height: 26px; padding: 0 8px; font-size: 13px; font-weight: 600; color: @accent_color; }
.hm-thumb { border-radius: 8px; }
.hm-kv-key { font-size: 13px; }
.hm-kv-value { font-size: 13px; }
"#;

fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::ConnectionProblem;

    #[test]
    fn day_period_boundaries() {
        for (h, p) in [
            (0, DayPeriod::LateNight),
            (4, DayPeriod::LateNight),
            (5, DayPeriod::EarlyMorning),
            (7, DayPeriod::EarlyMorning),
            (8, DayPeriod::Morning),
            (11, DayPeriod::Morning),
            (12, DayPeriod::Afternoon),
            (16, DayPeriod::Afternoon),
            (17, DayPeriod::Evening),
            (20, DayPeriod::Evening),
            (21, DayPeriod::Night),
            (23, DayPeriod::Night),
            (99, DayPeriod::LateNight),
        ] {
            assert_eq!(day_period(h), p, "{h}");
        }
        assert_eq!(period_end(0), 5);
        assert_eq!(period_end(23), 24);
        assert_eq!(secs_to_next_period(4, 59, 59), 1);
        assert_eq!(secs_to_next_period(5, 0, 0), 3 * 3600);
        assert_eq!(secs_to_next_period(23, 30, 0), 1800);
        assert_eq!(secs_to_next_period(16, 59, 0), 60);
    }

    #[test]
    fn greetings_fit_the_hour_and_the_name() {
        let late: Vec<String> = (1..=7).map(|d| greeting(DayPeriod::LateNight, d, 0, None)).collect();
        assert!(late.iter().any(|g| g == "Hello, night owl"));
        assert!(late.iter().any(|g| g == "Burning the midnight oil?"));
        assert!(late.iter().all(|g| !g.contains("{}")));
        // Name lines only with a name, and the name is filled in.
        for d in 1..=7 {
            for doy in 0..5 {
                for p in [
                    DayPeriod::LateNight,
                    DayPeriod::EarlyMorning,
                    DayPeriod::Morning,
                    DayPeriod::Afternoon,
                    DayPeriod::Evening,
                    DayPeriod::Night,
                ] {
                    let g = greeting(p, d, doy, None);
                    assert!(!g.contains("{}") && !g.ends_with(", ") && !g.is_empty(), "{g}");
                    let n = greeting(p, d, doy, Some("Ada"));
                    assert!(!n.contains("{}") && n.contains("Ada"), "{n}");
                }
            }
        }
        assert!((0..10).any(|doy| greeting(DayPeriod::Evening, 2, doy, Some("Ada")) == "Evening, Ada"));
        assert!((0..10).any(|doy| greeting(DayPeriod::Morning, 1, doy, None) == "Happy Monday"));
        // Morning never says good evening.
        assert!((0..10).all(|doy| !greeting(DayPeriod::Morning, 3, doy, None).contains("evening")));
    }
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
        assert_eq!(media_app_name("com.spotify.music", &[]), "Spotify");
        assert_eq!(media_app_name("com.google.android.youtube", &[]), "Youtube");
        assert_eq!(media_app_name("", &[]), "the phone");
        let item = NotificationItem {
            key: "k".into(),
            package: "com.spotify.music".into(),
            app_label: "Spotify Premium".into(),
            post_time_ms: 0,
            is_ongoing: true,
            is_silent: false,
            is_sensitive: false,
            redacted: false,
            title: String::new(),
            text: String::new(),
            otp: None,
            actions: vec![],
        };
        assert_eq!(media_app_name("com.spotify.music", &[item]), "Spotify Premium");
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
        // Still looking for the phone is not a problem either.
        let mut d = paired();
        d.client_alive = true;
        d.session.state = ConnState::Connecting;
        assert_eq!(notices(&d, false), vec![]);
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

        let mut d = paired();
        d.client_alive = true;
        d.session.state = ConnState::Reconnecting;
        for (p, action) in [
            (ConnectionProblem::PausedOnPhone, None),
            (ConnectionProblem::ConnectionRefused, Some(("Try now", Fix::TryNow))),
        ] {
            d.session.problem = Some(p);
            let n = notices(&d, true);
            assert_eq!(n.iter().map(|n| n.action).collect::<Vec<_>>(), vec![action]);
            assert!(n[0].text.contains("No QR code needed"));
        }
        d.session.problem = Some(ConnectionProblem::AuthRejected);
        assert_eq!(notices(&d, true).iter().map(|n| n.action).collect::<Vec<_>>(), vec![Some(("Pair again", Fix::PairAgain))]);
    }

    #[test]
    fn two_cables_are_explained_connected_or_not() {
        for mut d in [live(), paired()] {
            d.usb_cable = conduit_ffi::UsbCable::Several(2);
            let n = notices(&d, false);
            assert_eq!(n.len(), 1);
            assert!(n[0].text.starts_with("Two phones are plugged in"), "{}", n[0].text);
        }
    }

    #[test]
    fn the_link_line_tells_first_contact_from_a_reconnect() {
        let mut d = live();
        let line = |d: &StateData, now| link_line(d, now).unwrap_or_default();
        assert_eq!(link_line(&d, 0), None);
        d.session.state = ConnState::Reconnecting;
        assert!(line(&d, 0).starts_with("Looking for "));
        d.had_session = true;
        assert!(line(&d, 0).starts_with("Reconnecting to "));
        let mut d = paired();
        assert!(line(&d, 0).ends_with(" is not connected"));
        d.phones = vec![crate::state::PhoneInfo { peer_id: "p".into(), last_seen_ms: Some(0), ..Default::default() }];
        assert!(line(&d, 2 * 3_600_000).ends_with("last seen 2 h ago"), "{}", line(&d, 2 * 3_600_000));
        assert!(guide_text(TransportMode::UsbOnly, false).contains("USB only"));
        assert!(guide_text(TransportMode::UsbOnly, true).contains("not looking"));
    }

    #[test]
    fn codes_are_masked_in_title_and_text() {
        let mut n = NotificationItem {
            key: "k".into(),
            package: "com.example.bank".into(),
            app_label: "Bank".into(),
            post_time_ms: 0,
            is_ongoing: false,
            is_silent: false,
            is_sensitive: false,
            redacted: false,
            title: "Bank".into(),
            text: "482913 is your\ncode".into(),
            otp: Some("482913".into()),
            actions: vec![],
        };
        let (title, text) = alert_texts(&n);
        assert_eq!(title, "Bank");
        assert!(!text.contains("482913") && text.contains("is your code"), "{text}");
        // Without a title the text is the headline, still masked.
        n.title.clear();
        let (title, text) = alert_texts(&n);
        assert!(!title.contains("482913") && title.contains("your code"));
        assert!(text.is_empty());
        n.redacted = true;
        assert_eq!(alert_texts(&n).0, "Content hidden");
    }

    #[test]
    fn local_css_has_balanced_braces() {
        assert_eq!(CSS.matches('{').count(), CSS.matches('}').count());
    }

    #[test]
    fn fingerprint_differs_and_is_nonzero() {
        assert_ne!(art_fingerprint(&[1, 2, 3]), art_fingerprint(&[1, 2, 4]));
        assert_ne!(art_fingerprint(&[]), 0);
    }
}
