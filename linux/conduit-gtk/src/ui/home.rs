//! Home, laid out as in the Mac app (`HomeView.swift`): the phone's name and how it is connected, Now
//! Playing ([`crate::ui::now_playing`], across the top or tall at the side), six Quick Controls (the
//! phone's own switches under "More"), Recent Alerts, and the Screenshot Handoff, Clipboard and
//! Storage cards. [`layout`] holds where everything goes.
//!
//! Every control is bound to live state and does what it says; controls that need something missing
//! are disabled with a tooltip saying what. Ringer, Do Not Disturb and Screenshot use adb, so they
//! need USB or the wireless adb bridge; without one they say so instead of failing.
//!
//! Content (titles, artists, notification text) is shown, never logged.

mod layout;

use crate::client::error_text;
use crate::design::icon::{self, sym};
use crate::design::widgets::pixel::{self, HomeCard, PillButton, Role, Tile};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::handoff::Handoff;
use crate::features::mount::MountStatus;
use crate::features::{self, notifications, policy, Features};
use crate::scrcpy_ui::{self, Scrcpy, StreamRoute};
use crate::session;
use crate::state::{ago, battery_line, state_label, Changes, NextStep, StateData};
use crate::ui::alerts::app_avatar;
use crate::ui::now_playing::{self, NowPlaying, Shape};
use crate::ui::{pairing, Ctx, Section};
use crate::wireless_video::controller::Phase as Stream;
use adw::prelude::*;
use conduit_adb::Serial;
use conduit_ffi::{ActiveRoute, ConnState, NotificationItem, StorageInfo, TransportMode, WirelessStreamKind};
use conduit_scrcpy::quick::PhoneQuickActions;
use conduit_scrcpy::system::SystemToggle;
use gtk::{gdk, glib};
use layout::{Alerts, Arrangement, Player};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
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

pub const ADB_HINT: &str = "Needs USB, or the wireless adb bridge (start Mirror over Wi-Fi once)";

/// The Alerts badge for a design run: the same count the Alerts page shows.
pub fn demo_unread() -> u32 {
    let n = notifications::sample_items(policy::now_ms()).into_iter().filter(|i| !notifications::is_quiet(i)).count();
    u32::try_from(n).unwrap_or(u32::MAX)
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

fn loading_line(d: &StateData) -> &'static str {
    if d.keyring_asks {
        "Your keyring is locked. Enter its password in the window that asks for it, maybe behind this one."
    } else {
        "Reading this computer's pairing…"
    }
}

/// What the link is doing while it is not up (`None` when there is nothing to say). The phone
/// pill in the window header names the phone, its route and its state on every page.
pub fn link_line(d: &StateData, now_ms: i64) -> Option<String> {
    let name = d.phone_name();
    match phase(d) {
        Phase::Live | Phase::NotPaired => None,
        Phase::Loading => Some(loading_line(d).to_owned()),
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

/// The phone's battery beside its route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryView {
    pub charging: bool,
    pub level: String,
    /// "(USB) · 31.0 °C".
    pub more: String,
}

/// What the head of Home says and offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadView {
    pub title: String,
    pub status: String,
    pub live: bool,
    /// Icon and "USB · 3 ms".
    pub route: Option<(&'static str, String)>,
    /// That is a link through adb, not over a network.
    pub over_adb: bool,
    pub battery: Option<BatteryView>,
    /// "Pair via QR", and how strongly it is offered.
    pub pair: Option<Role>,
    /// Connect / Disconnect: icon, word, role.
    pub link: Option<(&'static str, String, Role)>,
    /// More than one phone is paired: the name opens the switcher.
    pub several: bool,
}

pub fn head_view(d: &StateData, now_ms: i64) -> HeadView {
    let ph = phase(d);
    let live = ph == Phase::Live;
    let title = match ph {
        Phase::Loading => "No Device Connected".to_owned(),
        Phase::NotPaired => "Welcome to Conduit".to_owned(),
        _ => d.phone_name(),
    };
    let status = match ph {
        Phase::Loading => loading_line(d).to_owned(),
        Phase::NotPaired => "Your phone and this computer, together. No account, no server".to_owned(),
        Phase::Live => match &d.session.peer {
            Some(p) => match android_release(p.sdk_int) {
                Some(r) => format!("Android {r}"),
                None => format!("Android API {}", p.sdk_int),
            },
            None => "Connected".to_owned(),
        },
        Phase::Offline | Phase::Connecting => match d.problem_label() {
            Some(p) => p.to_owned(),
            None if ph == Phase::Connecting && !d.had_session && d.client_alive => state_label(d.session.state).to_owned(),
            None => link_line(d, now_ms).unwrap_or_default(),
        },
    };
    let running = live || ph == Phase::Connecting;
    HeadView {
        title,
        status,
        live,
        route: d.route_badge().map(|b| (d.route_symbol(), b)),
        over_adb: matches!(d.session.route, ActiveRoute::Usb),
        battery: d.telemetry.as_ref().filter(|_| live && !d.telemetry_stale).map(|t| {
            let line = battery_line(&t.battery);
            let (level, rest) = line.split_once(" · ").unwrap_or((&line, ""));
            BatteryView {
                charging: t.battery.is_charging,
                level: level.to_owned(),
                more: rest.trim_start_matches("Charging").trim_start_matches([' ', '·']).to_owned(),
            }
        }),
        pair: match ph {
            // The guide below has its own ways to pair.
            Phase::Live | Phase::Loading | Phase::NotPaired => None,
            _ => Some(Role::Tonal),
        },
        link: match ph {
            Phase::Loading | Phase::NotPaired => None,
            _ if running => Some((sym::LINK_OFF, "Disconnect".to_owned(), Role::Tonal)),
            _ => Some((sym::LINK, d.connect_label().to_owned(), Role::Primary)),
        },
        several: d.phones.len() > 1,
    }
}

/// The line under Mirror Screen and Phone Camera: what would carry the picture, or does. `wireless` is what the
/// stream over the encrypted link does, while there is one. `air`: what carries that link ("Wi-Fi", "Ethernet").
pub fn stream_line(wireless: Option<Stream>, running: bool, live: bool, usb: bool, adb: bool, air: &str) -> String {
    match wireless {
        Some(Stream::AwaitingConsent) => return "Allow on phone…".to_owned(),
        Some(Stream::Starting) => return "Starting…".to_owned(),
        Some(Stream::Reconnecting) => return "Reconnecting…".to_owned(),
        Some(Stream::Streaming) => return format!("Encrypted {air} H.264 · live"),
        Some(Stream::Idle) | None => {}
    }
    let route = match (usb, adb, live) {
        (true, ..) => "USB scrcpy".to_owned(),
        (_, true, _) => format!("Encrypted {air} scrcpy"),
        (_, _, true) => format!("Encrypted {air} H.264"),
        _ if running => return "Starting…".to_owned(),
        _ => return "Connect your phone".to_owned(),
    };
    if running { format!("{route} · live") } else { route }
}

/// The line under PC Mode: its state, or the route it would take, or what a start still needs.
pub fn pc_line(on: bool, starting: bool, live: bool, route: Option<StreamRoute>, needs_rearm: bool, air: &str) -> String {
    match route {
        Some(StreamRoute::Bridge) if !starting && !on => return format!("Encrypted {air} · desktop window"),
        _ if starting => "Starting…",
        _ if on => "Virtual display active",
        Some(_) => "USB · desktop window",
        None if needs_rearm => "Phone restarted · re-arm with the cable once",
        None if live => "Arm Wireless scrcpy, or connect a cable",
        None => "Connect your phone",
    }
    .to_owned()
}

/// "2 active", or how many there are; `more`: with those behind "More".
pub fn controls_text(active: usize, more: bool) -> String {
    if active > 0 { format!("{active} active") } else { format!("{} controls", if more { 9 } else { 6 }) }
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
    switcher: gtk::Button,
    dot: gtk::Box,
    status: gtk::Label,
    route: gtk::Box,
    route_icon: gtk::Widget,
    route_text: gtk::Label,
    battery: gtk::Box,
    batt_icon: gtk::Widget,
    batt_level: gtk::Label,
    batt_more: gtk::Label,
    batt_trend: Cell<Option<BatteryTrend>>,
    pair_qr: PillButton,
    link: PillButton,
    gear: gtk::Button,
    /// What needs attention, most important first (hidden when nothing does).
    notices: gtk::Box,
    shown_notices: RefCell<Vec<Notice>>,
    media: Rc<NowPlaying>,
    place: Rc<Dashboard>,
    /// Stands in the dashboard's place until a phone is paired.
    guide: gtk::Widget,
    // Quick controls.
    count: gtk::Label,
    t_mount: Tile,
    t_mirror: Tile,
    t_pc: Tile,
    t_camera: Tile,
    t_ring: Tile,
    t_send: Tile,
    /// Those the Mac has elsewhere, shown by "More".
    t_shot: Tile,
    t_ringer: Tile,
    t_dnd: Tile,
    more: gtk::Button,
    more_tiles: gtk::FlowBox,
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
    clip_push: gtk::Button,
    clip_pull: gtk::Button,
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

fn hbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, gap)
}

fn vbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, gap)
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    let f = features::start(ctx);

    // ---- Head: the phone, how it is connected, and what to do about it ----
    let title = text("", &["cg-hero-title", "cg-ink"]);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    let switcher = pixel::round_button("expand_more", 18, "Switch phone (Ctrl+P)");
    switcher.add_css_class("px-head");
    let name = hbox(8);
    name.append(&title);
    name.append(&switcher);
    let dot = hbox(0);
    dot.add_css_class("cg-dot");
    dot.set_valign(gtk::Align::Center);
    let status = text("", &["cg-body", "cg-ink-muted"]);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let route = hbox(5);
    route.add_css_class("px-route");
    route.set_valign(gtk::Align::Center);
    let route_icon = icon::icon(sym::USB, 14, true);
    let route_text = text("", &["cg-numeric"]);
    route.append(&route_icon);
    route.append(&route_text);
    let battery = hbox(4);
    battery.append(&text("·", &["cg-ink-muted"]));
    let batt_icon = icon::icon(sym::BATTERY, 15, true);
    batt_icon.add_css_class("px-ink-accent");
    let batt_level = text("", &["cg-row-title", "cg-numeric", "cg-ink"]);
    let batt_more = text("", &["cg-label", "cg-numeric", "cg-ink-muted"]);
    battery.append(&batt_icon);
    battery.append(&batt_level);
    battery.append(&batt_more);
    let line = hbox(10);
    line.append(&dot);
    line.append(&status);
    line.append(&route);
    line.append(&battery);
    let who = vbox(2);
    who.set_hexpand(true);
    who.set_valign(gtk::Align::Center);
    who.append(&name);
    who.append(&line);
    let pair_qr = PillButton::new("qr_code_2", "Pair via QR", Role::Primary);
    pair_qr.button.set_tooltip_text(Some("Show a QR code to pair your phone over encrypted Wi-Fi"));
    let link = PillButton::new(sym::LINK, "Connect", Role::Primary);
    let gear = pixel::round_button(sym::SETTINGS, 19, "Settings (Ctrl+,)");
    gear.add_css_class("px-head");
    let actions = hbox(12);
    for b in [&pair_qr.button, &link.button, &gear] {
        actions.append(b);
    }
    let head = hbox(12);
    head.set_size_request(-1, layout::HEADER_HEIGHT as i32);
    head.append(&who);
    head.append(&actions);

    let notices = vbox(8);
    notices.set_visible(false);
    // Ongoing or ringing call (opt-in Call alerts); hidden otherwise.
    let call = f.calls.home_card();

    let media = NowPlaying::new(ctx, &f);

    // ---- Quick controls ----
    let t_mount = Tile::new("folder_shared", "Mount in Files");
    let t_mirror = Tile::new(sym::SCREEN, "Mirror Screen");
    let t_pc = Tile::new(sym::DESKTOP, "PC Mode");
    let t_camera = Tile::new(sym::CAMERA, "Phone Camera");
    let t_ring = Tile::new(sym::RING, "Ring Phone");
    let t_send = Tile::new("upload_file", "Send to Phone");
    let t_shot = Tile::new("screenshot", "Screenshot");
    let t_ringer = Tile::new("vibration", "Ringer Mode");
    let t_dnd = Tile::new("do_not_disturb_on", "Do Not Disturb");
    let tiles = pixel::tile_grid(&[&t_mount, &t_mirror, &t_pc, &t_camera, &t_ring, &t_send]);
    let more_tiles = pixel::tile_grid(&[&t_shot, &t_ringer, &t_dnd]);
    more_tiles.set_visible(false);
    let count = text("", &["cg-label", "cg-numeric", "cg-ink-muted"]);
    let more = pixel::link("More", false);
    let quick_head = pixel::section_head("Quick Controls");
    quick_head.append(&count);
    quick_head.append(&text("·", &["cg-ink-muted"]));
    quick_head.append(&more);
    let quick = vbox(12);
    quick.set_hexpand(true);
    quick.append(&quick_head);
    quick.append(&tiles);
    quick.append(&more_tiles);

    // ---- Cards ----
    let shots_on = crate::design::widgets::controls::pixel_switch();
    set_accessible_label(&shots_on, "Screenshot Handoff", false);
    let c_shots = HomeCard::new("screenshot", "Screenshot Handoff", &shots_on);
    let pair = |a: &gtk::Button, b: &gtk::Button| {
        let r = hbox(8);
        r.append(a);
        r.append(b);
        r
    };
    let clip_push = pixel::round_button("arrow_upward", 18, "Push: send this computer's clipboard to the phone");
    let clip_pull = pixel::round_button("arrow_downward", 18, "Pull: copy the phone's clipboard to this computer");
    let clip_recent = pixel::round_button("history", 18, "Recent Clips: what went over the clipboard in the last hour");
    let clip_buttons = pair(&clip_push, &clip_pull);
    clip_buttons.append(&clip_recent);
    let c_clip = HomeCard::new(sym::CLIPBOARD, "Clipboard", &clip_buttons);
    let store_open = pixel::round_button("open_in_new", 18, "Open the mounted phone storage in the file manager");
    let store_browse = pixel::round_button(sym::FILES, 18, "Browse the phone's files");
    let c_store = HomeCard::new("storage", "Storage", &pair(&store_open, &store_browse));

    // ---- Alerts ----
    let see_all = pixel::link("See all", false);
    let see_dot = text("·", &["cg-ink-muted"]);
    let clear_all = pixel::link("Clear all", true);
    let alerts_head = pixel::section_head("Recent Alerts");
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
    let body = vbox(gap);
    body.set_margin_top(layout::TOP_PADDING as i32);
    body.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    body.append(&head);
    body.append(&notices);
    body.append(&call);
    body.append(&crate::ui::phone_ready::build(ctx));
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
    let place = Dashboard::new(ctx, &media, &body, &head, &quick, &tiles, &more_tiles, &alerts, cards);
    place.follow(&bin, &scroll);
    let guide = crate::ui::first_steps::build(ctx);
    body.append(&guide);

    let home = Rc::new(Home {
        root: bin.upcast_ref::<gtk::Widget>().downgrade(),
        ctx: ctx.clone(),
        f: Rc::clone(&f),
        demo: crate::design::demo::enabled(),
        title,
        switcher,
        dot,
        status,
        route,
        route_icon,
        route_text,
        battery,
        batt_icon,
        batt_level,
        batt_more,
        batt_trend: Cell::new(None),
        pair_qr,
        link,
        gear,
        notices,
        shown_notices: RefCell::default(),
        media,
        place,
        guide,
        count,
        t_mount,
        t_mirror,
        t_pc,
        t_camera,
        t_ring,
        t_send,
        t_shot,
        t_ringer,
        t_dnd,
        more,
        more_tiles,
        dnd: Cell::new(None),
        had_adb: Cell::new(false),
        ringer: RefCell::new(None),
        shot_busy: Cell::new(false),
        c_shots,
        shots_on,
        c_clip,
        clip_push,
        clip_pull,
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
        go(&self.switcher, |h| h.ctx.run_surface(crate::ui::SurfaceCommand::PhoneSwitcher));
        go(&self.pair_qr.button, |h| pairing::present_qr(&h.ctx));
        go(&self.link.button, |h| session::toggle_connection(&h.ctx));
        go(&self.gear, |h| h.ctx.navigate(Section::Settings));

        go(&self.t_mount.button, |h| {
            if h.f.mount.mountpoint().is_some() {
                h.f.mount.unmount_by_user();
            } else {
                h.f.mount.mount();
            }
        });
        go(&self.t_mirror.button, |h| {
            scrcpy_ui::toggle_mirror(&h.ctx);
            h.hook_scrcpy();
            h.settle();
        });
        go(&self.t_camera.button, |h| {
            // Over adb, or in this app over the encrypted link: the camera picks.
            scrcpy_ui::get(&h.ctx).camera.toggle();
            h.hook_scrcpy();
            h.settle();
        });
        go(&self.t_pc.button, |h| {
            if h.demo {
                return crate::ui::window::show_mirror_page(&h.ctx, "pcmode");
            }
            scrcpy_ui::get(&h.ctx).pcmode.toggle();
            h.hook_scrcpy();
            h.settle();
        });
        go(&self.t_ring.button, |h| session::toggle_ring(&h.ctx));
        go(&self.t_send.button, |h| crate::ui::send_sheet::present(&h.ctx));
        go(&self.t_shot.button, Home::screenshot);
        go(&self.t_ringer.button, Home::cycle_ringer);
        go(&self.t_dnd.button, Home::toggle_dnd);
        go(&self.more, |h| {
            let on = !h.more_tiles.is_visible();
            h.more_tiles.set_visible(on);
            h.more.set_label(if on { "Less" } else { "More" });
            h.place.arrange();
            h.render_controls();
            if on {
                h.read_dnd();
            }
        });

        go(&self.clip_push, |h| h.f.clipboard.push_to_phone());
        go(&self.clip_pull, |h| h.f.clipboard.pull_from_phone());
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
        go(&self.clear_all, |h| h.f.notifications.clear_all());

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
                if !active {
                    h.media.forget();
                }
            }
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
            &self.f.mount.changed,
            &self.f.phone_sound.changed,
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

    fn screenshot(self: &Rc<Self>) {
        let Some((_, q, serial)) = adb_target(&self.ctx, true) else {
            self.ctx.toast(ADB_HINT);
            return;
        };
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
        let new = !self.demo && self.ctx.state.with(|d| phase(d) == Phase::NotPaired);
        self.guide.set_visible(new);
        self.place.root.set_visible(!new);
        self.render_head();
        self.render_notices();
        self.media.render();
        self.place.arrange();
        self.render_controls();
        self.render_cards();
        self.render_alerts();
        self.syncing.set(false);
        if self.live() && policy::now_ms() - self.storage_at.get() >= 60_000 {
            self.load_storage(false);
        }
    }

    fn render_head(&self) {
        let v = if self.demo {
            HeadView {
                title: crate::design::demo::DEVICE_NAME.to_owned(),
                status: "Android 16 · sample".to_owned(),
                live: true,
                route: Some((sym::USB, "USB · 3 ms".to_owned())),
                over_adb: true,
                battery: Some(BatteryView { charging: true, level: "82%".into(), more: "(USB) · 31.0 °C".into() }),
                pair: None,
                link: Some((sym::LINK_OFF, "Disconnect".to_owned(), Role::Tonal)),
                several: false,
            }
        } else {
            self.ctx.state.with(|d| head_view(d, policy::now_ms()))
        };
        self.title.set_text(&v.title);
        self.title.set_tooltip_text(Some(&v.title));
        self.switcher.set_visible(v.several);
        pixel::toggle_class(&self.dot, "cg-route-usb", v.live);
        pixel::toggle_class(&self.dot, "cg-offline", !v.live);
        self.status.set_text(&v.status);
        // How to get it connected, when nothing below says so already.
        let help = (!v.live && !self.demo).then(|| {
            self.ctx.state.with(|d| {
                let stopped = !d.client_alive || d.session.state == ConnState::Disconnected;
                d.is_paired().then(|| guide_text(d.transport_mode, stopped))
            })
        });
        self.status.set_tooltip_text(Some(help.flatten().unwrap_or(&v.status)));
        self.route.set_visible(v.route.is_some());
        if let Some((symbol, badge)) = &v.route {
            icon::set_symbol(&self.route_icon, symbol);
            self.route_text.set_text(badge);
            self.route.set_tooltip_text(Some(if v.over_adb {
                "USB tunnel via adb forward"
            } else {
                "Encrypted network tunnel (Protocol v3 PFS + AEAD)"
            }));
        }
        self.battery.set_visible(v.battery.is_some());
        if let Some(b) = &v.battery {
            icon::set_symbol(&self.batt_icon, if b.charging { "battery_charging_full" } else { sym::BATTERY });
            self.batt_level.set_text(&b.level);
            self.batt_more.set_text(&b.more);
            let est = self.batt_trend.get().and_then(|t| t.estimate());
            self.battery.set_tooltip_text(Some(est.as_deref().unwrap_or("The phone's battery")));
        }
        self.pair_qr.button.set_visible(v.pair.is_some());
        if let Some(role) = v.pair {
            self.pair_qr.set("qr_code_2", "Pair via QR", role);
        }
        self.link.button.set_visible(v.link.is_some());
        if let Some((symbol, word, role)) = &v.link {
            self.link.set(symbol, word, *role);
        }
    }

    fn render_notices(self: &Rc<Self>) {
        let next = if self.demo {
            Vec::new()
        } else {
            // Notification access has its own line under Recent Alerts.
            let mut n = self.ctx.state.with(|d| notices(d, false));
            n.extend(self.f.phone_sound.problem().map(|text| Notice { symbol: sym::INFO, text, action: None }));
            n
        };
        if *self.shown_notices.borrow() == next {
            return;
        }
        clear(&self.notices);
        self.notices.set_visible(!next.is_empty());
        for n in &next {
            let row = pixel::banner(n.symbol, &n.text);
            if let Some((title, fix)) = n.action {
                let b = PillButton::new("", title, Role::Tonal).button;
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

    fn render_controls(self: &Rc<Self>) {
        let live = self.live();
        let paired = self.demo || self.ctx.state.with(|d| d.is_paired());
        let adb = !self.demo && adb_available(&self.ctx);
        let usb = self.demo || (adb && self.ctx.phone_serial().is_some());
        let (mirror_on, camera_on) = (mirror_on(), camera_on());
        let scrcpy = scrcpy_ui::existing();
        let pc_on = scrcpy.as_ref().is_some_and(|s| s.pcmode.is_active());
        let pc_starting = scrcpy.as_ref().is_some_and(|s| s.pcmode.is_starting());
        let pc_route = if self.demo {
            Some(StreamRoute::Usb)
        } else {
            scrcpy.as_ref().and_then(|s| s.stream_target()).map(|t| StreamRoute::of(&t))
        };
        let pc_blocker = scrcpy.as_ref().and_then(|s| s.blocker()).filter(|_| !self.demo && !pc_on && !pc_starting);
        let needs_rearm = scrcpy.as_ref().is_some_and(|s| s.wireless.status().needs_rearm());
        // The screen and the camera need the encrypted link or an adb route.
        let video = paired && (live || adb);
        let ringing = live && self.ctx.state.with(|d| d.is_ringing());
        let need_live = (!live).then_some("Connect the phone first");
        let need_link = (!paired).then_some("Needs a paired phone").or((!video).then_some("Connect the phone first"));

        let m = &self.f.mount;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let (mounted, busy, line) = match m.status() {
            MountStatus::Mounted(p) => (true, false, tilde(&p, home.as_deref())),
            MountStatus::Mounting => (false, true, "Mounting…".to_owned()),
            MountStatus::Unmounting => (false, true, "Ejecting…".to_owned()),
            MountStatus::Unmounted => {
                (false, false, m.error().unwrap_or_else(|| if live { "Ready to mount" } else { "Connect phone" }.to_owned()))
            }
        };
        let no_fuse = self.ctx.state.with(|d| d.caps.as_ref().is_some_and(|c| !c.fuse));
        self.t_mount.set_title(if mounted { "Mounted in Files" } else { "Mount in Files" });
        self.t_mount.set(mounted, mounted || (live && !busy && !no_fuse), &line, no_fuse.then_some("FUSE is missing on this computer"));
        let wireless =
            |kind| crate::wireless_video::existing().filter(|v| v.is_active(kind)).map(|v| v.phase());
        let air = self.ctx.state.with(|d| d.link_name());
        let line = stream_line(wireless(WirelessStreamKind::Mirror), mirror_on, live, usb, adb, air);
        self.t_mirror.set(mirror_on, video || mirror_on, &line, need_link.filter(|_| !mirror_on));
        let line = stream_line(wireless(WirelessStreamKind::Camera), camera_on, live, usb, adb, air);
        self.t_camera.set(camera_on, video || camera_on, &line, need_link.filter(|_| !camera_on));
        self.t_pc.set(
            pc_on || pc_starting,
            pc_on || pc_starting || (paired && pc_blocker.is_none() && pc_route.is_some()),
            &pc_line(pc_on, pc_starting, live, pc_route, needs_rearm, air),
            if paired { pc_blocker.as_deref() } else { need_link },
        );
        self.t_ring.set_title(if ringing { "Ringing Phone" } else { "Ring Phone" });
        self.t_ring.set(ringing, live, if ringing { "Tap to silence" } else { "Play alarm tone" }, need_live);
        let sending = self.f.handoff.is_sending();
        let can_send = self.demo || self.f.handoff.is_connected();
        let send = self.f.handoff.status().unwrap_or_else(|| {
            if can_send { "Link or file, or drop one here" } else { "Connect to send" }.to_owned()
        });
        self.t_send.set(sending, can_send, &send, None);
        let active = [mounted, mirror_on, pc_on, camera_on, ringing].into_iter().filter(|on| *on).count();
        self.count.set_text(&controls_text(active, self.more_tiles.is_visible()));

        // A cable or bridge that just came: read what the tiles show. Without one nothing is known.
        if self.had_adb.replace(adb) != adb && !self.demo {
            if adb {
                self.read_dnd();
            } else {
                self.dnd.set(None);
                self.ringer.replace(None);
            }
        }
        let need_adb = (!adb).then_some(ADB_HINT);
        let shot = self.shot_busy.get();
        self.t_shot.set(shot, live && adb && !shot, if shot { "Capturing…" } else { "Copy the phone's screen" }, need_adb);
        let ringer = self.ringer.borrow().clone().unwrap_or_else(|| "Ring · Vibrate · Mute".to_owned());
        self.t_ringer.set(false, live && adb, &ringer, need_adb);
        let dnd = self.dnd.get();
        self.t_dnd.set_symbol(if dnd == Some(true) { "do_not_disturb_on" } else { "do_not_disturb_off" });
        let state = match dnd {
            Some(true) => "On",
            Some(false) => "Off",
            None => "On the phone",
        };
        self.t_dnd.set(dnd == Some(true), live && adb, state, need_adb);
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
            (true, true) => "Preview and auto-copy",
            (true, false) => "Floating preview",
            _ => "Show phone screenshots here",
        });

        let clip = &self.f.clipboard;
        let busy = clip.is_busy();
        let backend = clip.has_backend();
        self.c_clip.set(false, &clip.status().unwrap_or_else(|| {
            if busy {
                "Working…"
            } else if backend {
                "Copy across once"
            } else {
                "Install wl-clipboard (Wayland) or xclip (X11)"
            }
            .to_owned()
        }));
        self.clip_push.set_sensitive(live && backend && !busy);
        self.clip_pull.set_sensitive(live && !busy);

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
        self.c_store.set_warning(known.filter(|s| !s.all_files_access).map(|_| "All Files Access is off"));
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
        self.shown_alerts.replace(Some(key));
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
            if cards {
                w.add_css_class("px-card");
                w.add_css_class("px-alert");
                self.alerts_box.append(&pixel::card(&w, pixel::CARD_RADIUS));
            } else {
                w.add_css_class("px-row");
                self.alerts_box.append(&w);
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

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// Home's parts and where they stand now ([`Arrangement`]).
struct Dashboard {
    ctx: Ctx,
    media: Rc<NowPlaying>,
    root: gtk::Box,
    page: gtk::Box,
    head: gtk::Box,
    player: gtk::Box,
    quick: gtk::Box,
    tiles: [gtk::FlowBox; 2],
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
    #[allow(clippy::too_many_arguments)]
    fn new(
        ctx: &Ctx,
        media: &Rc<NowPlaying>,
        page: &gtk::Box,
        head: &gtk::Box,
        quick: &gtk::Box,
        tiles: &gtk::FlowBox,
        more: &gtk::FlowBox,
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
            head: head.clone(),
            player,
            quick: quick.clone(),
            tiles: [tiles.clone(), more.clone()],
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
        let head = if step == 2 { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
        self.head.set_orientation(head);
        for t in &self.tiles {
            let columns = if step == 2 { 1 } else { a.tile_columns };
            t.set_min_children_per_line(columns);
            t.set_max_children_per_line(columns);
        }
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
    use conduit_ffi::ConnectionProblem;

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
        assert!(head_view(&d, 0).status.starts_with("Reading"));
        d.keyring_asks = true;
        assert!(head_view(&d, 0).status.contains("Enter its password"));
        assert_eq!(link_line(&d, 0), Some(head_view(&d, 0).status));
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
    fn codes_read_as_they_came_unless_privacy_blur_is_on() {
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
    fn the_head_offers_what_helps() {
        // A new user: the guide under the head has the buttons.
        let v = head_view(&StateData { paired: Some(None), ..Default::default() }, 0);
        assert_eq!((v.title.as_str(), v.pair, v.link), ("Welcome to Conduit", None, None));
        assert_eq!(head_view(&StateData::default(), 0).title, "No Device Connected", "nobody knows yet");

        let v = head_view(&paired(), 0);
        assert_eq!((v.pair, v.live), (Some(Role::Tonal), false));
        assert_eq!(v.link.map(|l| l.2), Some(Role::Primary));

        let mut d = live();
        d.latency_ms = Some(3);
        let v = head_view(&d, 0);
        assert_eq!((v.pair, v.route), (None, Some((sym::USB, "USB · 3 ms".to_owned()))));
        assert_eq!(v.link.map(|l| (l.1, l.2)), Some(("Disconnect".to_owned(), Role::Tonal)));
    }

    #[test]
    fn the_battery_reads_as_on_the_mac() {
        let mut d = live();
        let mut t = crate::state::empty_telemetry();
        t.battery.level_pct = 82;
        t.battery.is_charging = true;
        t.battery.charge_source = conduit_ffi::ChargeSource::Usb;
        t.battery.temp_tenths_c = 310;
        d.telemetry = Some(t.clone());
        let b = head_view(&d, 0).battery.unwrap();
        assert_eq!((b.charging, b.level.as_str(), b.more.as_str()), (true, "82%", "(USB) · 31.0 °C"));
        t.battery.is_charging = false;
        d.telemetry = Some(t);
        assert_eq!(head_view(&d, 0).battery.unwrap().more, "31.0 °C");
        // A reading from before the link dropped is not shown as current.
        d.telemetry_stale = true;
        assert_eq!(head_view(&d, 0).battery, None);
    }

    #[test]
    fn the_tiles_name_what_carries_the_picture() {
        let line = |w, running, live, usb, adb| stream_line(w, running, live, usb, adb, "Wi-Fi");
        assert_eq!(line(None, false, true, true, true), "USB scrcpy");
        assert_eq!(line(None, true, true, true, true), "USB scrcpy · live");
        assert_eq!(line(None, false, true, false, true), "Encrypted Wi-Fi scrcpy");
        assert_eq!(line(None, true, true, false, false), "Encrypted Wi-Fi H.264 · live");
        assert_eq!(line(None, false, false, false, false), "Connect your phone");
        // The stream over the encrypted link says what it waits for.
        assert_eq!(line(Some(Stream::AwaitingConsent), true, true, false, false), "Allow on phone…");
        assert_eq!(line(Some(Stream::Streaming), true, true, true, true), "Encrypted Wi-Fi H.264 · live");

        assert_eq!(stream_line(None, false, true, false, true, "Ethernet"), "Encrypted Ethernet scrcpy");

        // PC Mode needs an adb route, so the in-app video link alone is not one.
        let idle = |live, route, rearm| pc_line(false, false, live, route, rearm, "Wi-Fi");
        assert_eq!(idle(true, Some(StreamRoute::Usb), false), "USB · desktop window");
        assert_eq!(idle(true, Some(StreamRoute::Bridge), false), "Encrypted Wi-Fi · desktop window");
        assert_eq!(idle(true, None, false), "Arm Wireless scrcpy, or connect a cable");
        assert_eq!(idle(true, None, true), "Phone restarted · re-arm with the cable once");
        assert_eq!(idle(false, None, false), "Connect your phone");
        assert_eq!(pc_line(true, false, true, Some(StreamRoute::Bridge), false, "Wi-Fi"), "Virtual display active");
        assert_eq!(pc_line(false, true, true, Some(StreamRoute::Bridge), false, "Wi-Fi"), "Starting…");
        let counts = [controls_text(0, false), controls_text(0, true), controls_text(2, true)];
        assert_eq!(counts, ["6 controls", "9 controls", "2 active"]);
    }

    #[test]
    fn a_path_at_home_is_short() {
        let home = Some(Path::new("/home/me"));
        assert_eq!(tilde(Path::new("/home/me/Phone"), home), "~/Phone");
        assert_eq!(tilde(Path::new("/mnt/x"), home), "/mnt/x");
        assert_eq!(tilde(Path::new("/mnt/x"), None), "/mnt/x");
    }
}
