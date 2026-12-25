//! Settings, as a Lens dashboard: the paired phone as the hero (pairing, route, session keys,
//! unpair), the connection mode, Wireless scrcpy, the host firewall for QR pairing, an honest
//! health report for this computer with fix-it guidance, phone permissions (reported by the
//! phone, never assumed, with one-click fixes over `adb -s <serial>` where Android allows them),
//! alert and clipboard preferences, remote control of this computer, mirror, camera and PC Mode
//! defaults, appearance (glass, theme studio), keyboard shortcuts, startup, local tool paths, the privacy
//! statement and about. Ports `UI/SettingsView.swift`.
//!
//! Every switch writes the setting and applies it live (directly, or through
//! `session::sync_live_settings`); switches whose effect needs something missing say so in
//! their subtitle instead of pretending.
//!
//! Every row and panel has an id (its widget name). [`show_category`] and the header's search
//! ([`INDEX`]) scroll to one and mark it for a moment.
//!
//! `CONDUIT_DEMO=1` (the screenshot harness) fills the hero and permissions with labelled sample
//! data; every control stays wired to the real state.

use crate::embed::meter;
use crate::design::fonts;
use crate::design::icon::sym;
use crate::design::mac;
use crate::design::material::{GlassSurface, GlassVariant};
use crate::design::tokens::{shape, space};
use crate::design::widgets::controls::pixel_switch;
use crate::design::widgets::dashboard::{DashboardGrid, Tier, Track};
use crate::design::widgets::lens::{action_pill, centre_in_tile, chip, glass_list_lens, PillKind, SegmentedControl};
use crate::design::widgets::set_accessible_label;
use crate::scrcpy_ui::{pcmode, prefs};
use crate::session;
use crate::state::{route_badge, state_label, Changes, PairingActivity, SecretLocation, StateData};
use crate::ui::{pairing, Ctx};
use crate::wireless_video::{self, MirrorQuality, MAX_FPS, MAX_MBPS};
use adw::prelude::*;
use conduit_ffi::{ConnState, TransportMode};
use conduit_platform::caps::Capabilities;
use conduit_platform::settings::Settings;
use conduit_scrcpy::config::Preset;
use conduit_scrcpy::pcmode::{DesktopDensity, DesktopWindowStyle, Oversize, PcModeRightClick, PcModeSettings, Resolution};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub(crate) const MODES: [TransportMode; 3] = [TransportMode::Auto, TransportMode::UsbOnly, TransportMode::WifiOnly];
pub(crate) const MODE_LABELS: [&str; 3] = ["Automatic", "USB only", "Wi-Fi only"];

/// One thing the search finds: the panel it is in, its title, further words people look for, and
/// the id (widget name) of its row or panel.
pub struct Entry {
    pub place: &'static str,
    pub title: &'static str,
    pub words: &'static str,
    pub id: &'static str,
}

pub(crate) const fn entry(place: &'static str, id: &'static str, title: &'static str, words: &'static str) -> Entry {
    Entry { place, title, words, id }
}

/// The setting rows and panels the search finds, in page order.
pub const INDEX: &[Entry] = &[
    entry("Phones", "phone", "Your phones", "paired device rename unpair forget switch add pair qr code"),
    entry("Phones", "auto_switch_phone", "Switch automatically", "nearby other phone"),
    entry("Connection", "connection", "Connection mode", "usb cable wi-fi wifi wireless automatic transport route"),
    entry("Connection", "link_facts", "Link and encryption", "keys pairing keyring latency address wi-fi wifi android version model"),
    entry("Connection", "wireless", "Wireless scrcpy", "adb arm disarm bridge wi-fi wifi"),
    entry("Connection", "firewall", "Firewall", "ufw firewalld port blocked pairing"),
    entry("Phones", "permissions", "Phone permissions", "notification access all files restricted settings grant"),
    entry("Alerts and clipboard", "clipboard_autosync", "Clipboard auto-sync", "copy paste"),
    entry("Alerts and clipboard", "floating_alerts", "Floating alerts", "notifications desktop toast popup"),
    entry("Alerts and clipboard", "calls", "Call alerts", "incoming answer decline ringing"),
    entry("Alerts and clipboard", "hide_sensitive_apps", "Hide sensitive apps", "bank wallet authenticator privacy redact"),
    entry("Alerts and clipboard", "screenshot_popups", "Screenshot popups", "preview picture"),
    entry("Alerts and clipboard", "auto_copy_screenshots", "Auto-copy screenshots", "clipboard picture image"),
    entry("This computer", "remote", "Control this computer from the phone", "remote touchpad keyboard mouse input allow"),
    entry("Appearance", "appearance", "Theme and glass", "dark light colour color accent wallpaper transparency blur opacity terminal"),
    entry("Appearance", "home_player", "Now Playing on Home", "music player media tall side top artwork"),
    entry("Appearance", "font", "Interface font", "typeface text inter"),
    entry("Shortcuts", "keyboard", "Keyboard shortcuts", "keys bindings hotkey global hyprland"),
    entry("Mirror and camera", "mirror_quality", "Mirror quality", "preset resolution sharp data saver balanced"),
    entry("Mirror and camera", "mirror_fps", "Frame rate", "fps hz smooth 120 60"),
    entry("Mirror and camera", "mirror_bit_rate", "Bit rate", "mbit bandwidth"),
    entry("Mirror and camera", "mirror_view", "Show the mirror in", "scrcpy window app"),
    entry("Mirror and camera", "stream_meter", "Show stream numbers", "meter latency delay lag statistics"),
    entry("Mirror and camera", "stay_awake", "Stay awake", "sleep screen timeout"),
    entry("Mirror and camera", "turn_screen_off", "Turn phone screen off", "dark display"),
    entry("Mirror and camera", "camera_view", "Show the camera in", "scrcpy window app"),
    entry("Mirror and camera", "webcam", "Webcam device", "v4l2loopback video call camera"),
    entry("PC Mode", "pc_resolution", "Resolution", "desktop display size match screen 4k 1080p"),
    entry("PC Mode", "pc_density", "Text and window size", "density scale dpi compact large"),
    entry("PC Mode", "pc_style", "Window", "full screen windowed borderless"),
    entry("PC Mode", "pc_monitor", "Monitor", "display screen"),
    entry("PC Mode", "pc_audio", "Play sound here", "audio speakers"),
    entry("PC Mode", "pc_move_apps", "Keep apps when it ends", "move apps to phone close"),
    entry("PC Mode", "pc_right_click", "Right click", "mouse context menu back"),
    entry("Startup", "start_hidden", "Start in the background", "tray hidden"),
    entry("Startup", "autostart", "Start at login", "autostart boot"),
    entry("This computer", "computer", "This computer", "health missing install tray keyring fuse clipboard tools webcam"),
    entry("Local tools", "tools", "Tool paths", "adb scrcpy path program location"),
    entry("Conduit", "about", "About Conduit", "version privacy telemetry account"),
];

/// Ids of whole panels other parts of the app open ([`show_category`] also takes any row's id).
pub const PANELS: [&str; 16] = [
    "phone", "connection", "wireless", "firewall", "permissions", "computer", "remote", "alerts", "appearance", "font", "keyboard",
    "mirroring", "pcmode", "startup", "tools", "about",
];

/// The settings that match every word of `query`, those whose title starts with it first.
pub fn search(query: &str) -> Vec<&'static Entry> {
    search_in(INDEX, query)
}

/// [`search`] in another list of settings (the new look has its own).
pub fn search_in(index: &'static [Entry], query: &str) -> Vec<&'static Entry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, &Entry)> = index
        .iter()
        .filter_map(|e| {
            let title = e.title.to_lowercase();
            let all = format!("{title} {} {}", e.words, e.place.to_lowercase());
            q.split_whitespace().all(|w| all.contains(w)).then(|| {
                let rank = if title.starts_with(&q) {
                    0
                } else if title.contains(&q) {
                    1
                } else {
                    2
                };
                (rank, e)
            })
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter().map(|(_, e)| e).collect()
}

thread_local! {
    /// The page's scroller, for [`show_category`].
    static PAGE: RefCell<glib::WeakRef<gtk::ScrolledWindow>> = RefCell::new(glib::WeakRef::new());
}

/// Opens Settings scrolled to the panel or row `id` (see [`PANELS`] and [`INDEX`]).
pub fn show_category(ctx: &Ctx, id: &str) {
    if mac::enabled() {
        return crate::ui::mac::settings::show(ctx, id);
    }
    ctx.navigate(crate::ui::Section::Settings);
    let id = id.to_owned();
    // After the section switch has built and laid out the page.
    glib::timeout_add_local_once(Duration::from_millis(60), move || {
        if let Some(scroll) = PAGE.with(|p| p.borrow().upgrade()) {
            scroll_to(&scroll, &id);
        }
    });
}

/// Every setting in Ctrl+K, in the new look.
pub fn register_commands(ctx: &Ctx, bar: &crate::design::widgets::command::CommandBar) {
    if mac::enabled() {
        crate::ui::mac::settings::register_commands(ctx, bar);
    }
}

/// How long a row stays marked after it was looked for.
const FOUND_MS: u64 = 1600;

/// Scrolls to the row or panel `id`, focuses it and marks it for a moment.
pub(crate) fn scroll_to(scroll: &gtk::ScrolledWindow, id: &str) {
    let Some(w) = find_named(scroll.upcast_ref(), id) else {
        log::warn!("settings: nothing named {id}");
        return;
    };
    // Focus first: the viewport follows it, and the position below has the last word.
    if !w.grab_focus() {
        w.child_focus(gtk::DirectionType::TabForward);
    }
    // Measured in the content: a viewport moves it, so there the place depends on the scrolling.
    let Some(child) = scroll.child() else { return };
    let child = child.downcast_ref::<gtk::Viewport>().and_then(|v| v.child()).unwrap_or(child);
    if let Some(p) = w.compute_point(&child, &gtk::graphene::Point::zero()) {
        let adj = scroll.vadjustment();
        // A row lands below the top edge with some of its panel above it.
        let top = f64::from(p.y()) - f64::from(if PANELS.contains(&id) { space::L } else { space::XXL * 2 });
        adj.set_value(top.clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower())));
    }
    w.add_css_class("cs-found");
    let weak = w.downgrade();
    glib::timeout_add_local_once(Duration::from_millis(FOUND_MS), move || {
        if let Some(w) = weak.upgrade() {
            w.remove_css_class("cs-found");
        }
    });
}

/// The first descendant of `root` (depth first) with the widget name `name`.
pub(crate) fn find_named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(w) = find_named(&c, name) {
            return Some(w);
        }
        child = c.next_sibling();
    }
    None
}

/// The quiet search in the page's header: matches drop down under it, a click or Enter goes to
/// the setting on this same page.
fn search_box() -> gtk::SearchEntry {
    let entry = gtk::SearchEntry::new();
    entry.add_css_class("cs-entry");
    entry.add_css_class("cs-find");
    entry.set_placeholder_text(Some("Search settings"));
    entry.set_width_chars(16);
    entry.set_max_width_chars(24);
    entry.set_valign(gtk::Align::Center);
    entry.set_halign(gtk::Align::End);
    set_accessible_label(&entry, "Search settings", false);

    let results = gtk::ListBox::new();
    results.add_css_class("cs-results");
    results.set_selection_mode(gtk::SelectionMode::None);
    let empty = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    empty.set_margin_top(space::S);
    empty.set_margin_bottom(space::S);
    empty.set_margin_start(space::S);
    empty.set_margin_end(space::S);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&results);
    col.append(&empty);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(340);
    scroll.set_child(Some(&col));
    let pop = gtk::Popover::new();
    pop.set_child(Some(&scroll));
    pop.set_size_request(300, -1);
    pop.set_has_arrow(false);
    pop.set_halign(gtk::Align::End);
    pop.set_position(gtk::PositionType::Bottom);
    pop.set_offset(0, 6);
    // The entry keeps the keyboard while typing.
    pop.set_autohide(false);
    pop.set_parent(&entry);
    entry.connect_destroy({
        let pop = pop.downgrade();
        move |_| {
            if let Some(p) = pop.upgrade() {
                p.unparent();
            }
        }
    });

    let go: Rc<dyn Fn(&str)> = {
        let entry = entry.downgrade();
        Rc::new(move |id: &str| {
            if let Some(e) = entry.upgrade() {
                e.set_text("");
            }
            if let Some(scroll) = PAGE.with(|p| p.borrow().upgrade()) {
                scroll_to(&scroll, id);
            }
        })
    };
    {
        let (results, pop) = (results.downgrade(), pop.downgrade());
        entry.connect_search_changed(move |e| {
            let (Some(results), Some(pop)) = (results.upgrade(), pop.upgrade()) else { return };
            let q = e.text();
            if q.trim().is_empty() {
                pop.popdown();
                return;
            }
            let hits = search(&q);
            results.remove_all();
            results.set_visible(!hits.is_empty());
            empty.set_visible(hits.is_empty());
            empty.set_text(&format!("No setting matches \u{201c}{}\u{201d}.", q.trim()));
            for h in hits {
                let line = gtk::Box::new(gtk::Orientation::Vertical, 0);
                line.append(&wrap_label(h.title, &["cg-row-title", "cg-ink-strong"]));
                line.append(&wrap_label(h.place, &["cg-caption", "cg-ink-muted"]));
                let row = gtk::ListBoxRow::new();
                row.set_child(Some(&line));
                row.set_widget_name(h.id);
                set_accessible_label(&row, &format!("{}, {}", h.title, h.place), false);
                results.append(&row);
            }
            pop.popup();
        });
    }
    entry.connect_stop_search(|e| e.set_text(""));
    {
        let go = Rc::clone(&go);
        entry.connect_activate(move |e| {
            if let Some(first) = search(&e.text()).first() {
                go(first.id);
            }
        });
    }
    // Down moves into the matches.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (results, pop) = (results.downgrade(), pop.downgrade());
        keys.connect_key_pressed(move |_, key, _, _| {
            let open = pop.upgrade().is_some_and(|p| p.is_visible());
            let first = results.upgrade().filter(|_| open).and_then(|r| r.row_at_index(0));
            match first {
                Some(r) if key == gtk::gdk::Key::Down && !r.parent().is_some_and(|l| l.focus_child().is_some()) => {
                    r.grab_focus();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    entry.add_controller(keys);
    let focus = gtk::EventControllerFocus::new();
    {
        let pop = pop.downgrade();
        focus.connect_contains_focus_notify(move |f| {
            if let Some(p) = pop.upgrade().filter(|_| !f.contains_focus()) {
                p.popdown();
            }
        });
    }
    entry.add_controller(focus);
    results.connect_row_activated(move |_, r| go(&r.widget_name()));
    entry
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    ensure_css();
    let grid = DashboardGrid::new();
    grid.set_gaps(28, 28);
    grid.set_layout(
        Tier::Compact,
        &[Track::Fr(1.0)],
        &[
            "hero", "link", "wireless", "firewall", "health", "perms", "alerts", "remote", "mirror", "pcmode", "look",
            "font", "keys", "startup", "tools",
        ],
    );
    grid.set_layout(
        Tier::Medium,
        &[Track::Fr(1.0), Track::Fr(1.0)],
        &[
            "hero hero",
            "link wireless",
            "health health",
            "alerts perms",
            "firewall remote",
            "mirror pcmode",
            "look look",
            "font font",
            "keys keys",
            "startup tools",
        ],
    );
    grid.set_layout(
        Tier::Large,
        &[Track::Fr(1.3), Track::Fr(1.0)],
        &[
            "hero link",
            "wireless firewall",
            "health health",
            "alerts perms",
            "remote remote",
            "mirror pcmode",
            "look look",
            "font font",
            "keys keys",
            "startup tools",
        ],
    );

    let put = |area: &str, id: &str, w: &gtk::Widget| {
        w.set_widget_name(id);
        grid.attach(area, w);
    };
    put("hero", "hero", &hero(ctx));
    put("link", "connection", &link_card(ctx));
    put("wireless", "wireless", &wireless_panel(ctx));
    put("firewall", "firewall", &firewall_panel(ctx));
    put("health", "computer", &health_panel(ctx));
    put("perms", "permissions", &permissions_panel(ctx));
    put("alerts", "alerts", &alerts_panel(ctx));
    put("remote", "remote", &remote_panel(ctx));
    put("mirror", "mirroring", &mirror_panel(ctx));
    put("pcmode", "pcmode", &pc_mode_panel(ctx));
    let (look, look_columns) = crate::theme::studio::panel_widget(ctx, &crate::theme::install(ctx));
    put("look", "appearance", &look);
    let (font, font_columns) = font_panel(ctx);
    put("font", "font", &font);
    match crate::shortcuts::coordinator() {
        Some(coord) => put("keys", "keyboard", &crate::shortcuts::editor::panel_widget(&coord)),
        None => put("keys", "keyboard", &shortcuts_unavailable()),
    }
    put("startup", "startup", &startup_panel(ctx));
    put("tools", "tools", &tools_panel(ctx));

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_top(space::XL);
    body.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    body.set_margin_start(space::PAGE);
    body.set_margin_end(space::PAGE);
    body.append(&grid);
    let about = about_footer();
    about.set_widget_name("about");
    body.append(&about);

    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(1320);
    clamp.set_tightening_threshold(1320);
    clamp.set_child(Some(&body));

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(&clamp));
    PAGE.with(|p| p.borrow().set(Some(&scroll)));

    // Narrow pages use the compact gutter (measured on the page itself, so it works inside a
    // split view as well as a full-width window).
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(320, 240);
    bin.set_child(Some(&scroll));
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        820.0,
        adw::LengthUnit::Px,
    ));
    narrow.add_setter(&body, "margin-start", Some(&space::PAGE_COMPACT.to_value()));
    narrow.add_setter(&body, "margin-end", Some(&space::PAGE_COMPACT.to_value()));
    narrow.add_setter(&body, "margin-top", Some(&space::L.to_value()));
    for b in [&look_columns, &font_columns] {
        narrow.add_setter(b, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        narrow.add_setter(b, "spacing", Some(&space::L.to_value()));
    }
    bin.add_breakpoint(narrow);
    bin.upcast()
}

// ---- Hero: the paired phone ----------------------------------------------------------------------

/// What the hero and the connection card show, derived from the state (pure, tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroView {
    pub meta: String,
    pub title: String,
    pub lead: String,
    pub paired: bool,
    pub route: String,
    pub wifi: String,
}

/// The hero for the real state.
pub fn hero_view(d: &StateData) -> HeroView {
    let route = match route_badge(d.session.state, &d.session.route, d.latency_ms) {
        Some(r) => r,
        None if d.session.state == ConnState::Disconnected => "Offline".to_owned(),
        None => state_label(d.session.state).to_owned(),
    };
    let wifi = lan_line(d);
    let busy = d.pairing != PairingActivity::Idle;
    match (&d.paired, d.paired_summary()) {
        (None, _) => HeroView {
            meta: "Checking pairing…".to_owned(),
            title: "Settings".to_owned(),
            lead: "Reading the pairing key from your keyring.".to_owned(),
            paired: false,
            route,
            wifi,
        },
        (Some(_), Some(p)) => {
            let name = if d.is_active() || d.active_phone().is_some() {
                d.phone_name()
            } else if p.name.trim().is_empty() {
                "Unnamed phone".to_owned()
            } else {
                p.name.clone()
            };
            let lead = if busy {
                "Pairing in progress. Follow the steps on the phone.".to_owned()
            } else if d.is_active() {
                format!(
                    "Linked over {}, end-to-end encrypted. Session keys are new for every connection.",
                    crate::state::route_label(&d.session.route)
                )
            } else if let Some(problem) = d.problem_text() {
                problem
            } else {
                "Paired, not linked right now. Plug in USB or join the phone's Wi-Fi and Conduit reconnects by itself."
                    .to_owned()
            };
            HeroView {
                meta: format!("{name} · paired · id {}", short_id(&p.peer_id)),
                title: "Settings".to_owned(),
                lead,
                paired: true,
                route,
                wifi,
            }
        }
        (Some(_), None) => HeroView {
            meta: "No phone paired".to_owned(),
            title: "Settings".to_owned(),
            lead: if busy {
                "Pairing in progress. Follow the steps on the phone.".to_owned()
            } else {
                "Pair once with a QR code or a short code. After that Conduit links over USB or encrypted Wi-Fi by \
                 itself, with no account and no server."
                    .to_owned()
            },
            paired: false,
            route,
            wifi,
        },
    }
}

/// Labelled sample hero for demo runs (`CONDUIT_DEMO=1`).
pub fn demo_hero_view() -> HeroView {
    use crate::design::demo;
    HeroView {
        meta: format!("{} · paired · sample data", demo::LENS_MODEL),
        title: "Settings".to_owned(),
        lead: "Linked over USB, end-to-end encrypted. Session keys are new for every connection.".to_owned(),
        paired: true,
        route: format!("USB · {} ms", demo::LENS_LATENCY_MS),
        wifi: "On, listening. Dialing: 192.0.2.24 (sample)".to_owned(),
    }
}

/// The phone's Wireless Mode and the addresses dialed.
pub fn lan_line(d: &StateData) -> String {
    let dial = if d.lan_hosts.is_empty() { "none known".to_owned() } else { d.lan_hosts.join(", ") };
    match &d.phone_lan {
        Some(l) if !l.wireless_enabled => {
            format!("Encrypted Wi-Fi is off on the phone (USB only). Dialing: {dial}")
        }
        Some(l) if l.listening => format!("On, listening. Dialing: {dial}"),
        Some(_) => format!("On, not listening on a network yet. Dialing: {dial}"),
        None => format!("Dialing: {dial}"),
    }
}

/// First 8 characters of a peer id.
pub fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// Where the pairing key lives, in one line.
pub fn key_storage_line(loc: Option<SecretLocation>) -> &'static str {
    match loc {
        Some(SecretLocation::SecretService) => "Secret Service (your desktop keyring)",
        Some(SecretLocation::File) => {
            "Stored in a private file only you can read, because no keyring answered. Install and unlock \
             gnome-keyring, KWallet or KeePassXC for stronger storage."
        }
        None => "Checking…",
    }
}

fn hero(ctx: &Ctx) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_valign(gtk::Align::Start);
    col.set_margin_top(space::XS);
    col.set_margin_bottom(space::XS);
    let meta = wrap_label("", &["cg-label", "cg-ink-muted"]);
    let title = wrap_label("", &["cg-hero-title", "cg-ink-strong"]);
    title.set_lines(2);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    title.set_hexpand(true);
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, space::L);
    title_row.set_margin_top(10);
    title_row.append(&title);
    title_row.append(&search_box());
    let lead = wrap_label("", &["cg-body-large", "cg-ink-body"]);
    lead.set_max_width_chars(44);
    lead.set_margin_top(14);
    col.append(&meta);
    col.append(&title_row);
    col.append(&lead);

    let actions = gtk::FlowBox::new();
    actions.set_selection_mode(gtk::SelectionMode::None);
    actions.set_column_spacing(10);
    actions.set_row_spacing(10);
    actions.set_max_children_per_line(3);
    actions.set_homogeneous(false);
    actions.set_halign(gtk::Align::Start);
    actions.set_margin_top(space::L + 4);
    let qr = action_pill(Some(sym::LINK), "Pair via QR", PillKind::Primary);
    let code = action_pill(Some(sym::KEYBOARD), "Pair via code", PillKind::Glass);
    let unpair = action_pill(Some(sym::LINK_OFF), "Unpair", PillKind::Glass);
    unpair.add_css_class("cs-danger");
    // Already paired: pairing again is a quiet text action next to Unpair, not a hero action.
    let another = crate::design::widgets::lens::link_button("Pair another phone");
    for b in [&qr, &code, &unpair, &another] {
        actions.append(b);
    }
    // FlowBox children are focusable by default; only the buttons should take focus.
    let mut child = actions.first_child();
    while let Some(c) = child {
        c.set_focusable(false);
        child = c.next_sibling();
    }
    col.append(&actions);
    let (phones, auto_switch) = phones_panel(ctx);
    phones.set_margin_top(space::L + 4);
    phones.set_widget_name("phone");
    col.append(&phones);
    col.append(&privacy_note());
    {
        let ctx = ctx.clone();
        qr.connect_clicked(move |_| pairing::present_qr(&ctx));
    }
    {
        let ctx = ctx.clone();
        code.connect_clicked(move |_| pairing::present_code(&ctx));
    }
    {
        let ctx = ctx.clone();
        unpair.connect_clicked(move |_| {
            let peer = ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()));
            if let Some(peer) = peer {
                pairing::confirm_unpair(&ctx, &peer);
            }
        });
    }
    {
        let ctx = ctx.clone();
        another.connect_clicked(move |_| pairing::present_qr(&ctx));
    }
    let slots: Vec<(Option<gtk::Widget>, bool)> =
        vec![(qr.parent(), false), (code.parent(), false), (unpair.parent(), true), (another.parent(), true)];

    let demo = crate::design::demo::enabled();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::PAIRING | Changes::SESSION | Changes::PHONE_INFO | Changes::LATENCY | Changes::PHONES) {
            return;
        }
        let v = if demo { demo_hero_view() } else { hero_view(d) };
        meta.set_text(&v.meta);
        title.set_text(&v.title);
        lead.set_text(&v.lead);
        // Not paired: the QR pill is the one primary action. Paired: Unpair plus a quiet "Pair
        // another phone"; with several phones both are in their list, where each has its own menu.
        // Nothing to press while the keyring is being read.
        actions.set_visible(if v.paired { demo || d.phones.len() < 2 } else { d.paired.is_some() });
        for (slot, when_paired) in &slots {
            if let Some(c) = slot {
                c.set_visible(*when_paired == v.paired);
            }
        }
        phones.set_visible(v.paired);
        auto_switch.set_visible(demo || d.phones.len() > 1);
        let busy = d.pairing != PairingActivity::Idle;
        qr.set_sensitive(!busy);
        code.set_sensitive(!busy);
        unpair.set_sensitive(!busy);
        another.set_sensitive(!busy);
    });
    col.upcast()
}

/// The paired phones (switch, rename, unpair, add) and, once there are two, whether Conduit may
/// switch by itself. The second widget is that switch's list, shown and hidden by the caller.
fn phones_panel(ctx: &Ctx) -> (GlassSurface, gtk::Widget) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&crate::ui::phones::list(ctx));
    let auto = ctx.settings.borrow().auto_switch_phone;
    let list = switch_list();
    list.append(&switch_row(
        ctx,
        "auto_switch_phone",
        sym::DEVICES,
        "Switch automatically",
        "When this phone is gone and another one is nearby",
        auto,
        |s, v| s.auto_switch_phone = v,
        |_, _| {},
    ));
    let extra = gtk::Box::new(gtk::Orientation::Vertical, 0);
    extra.append(&divider(space::XS));
    extra.append(&list);
    col.append(&extra);
    let root = GlassSurface::with_child(&col);
    root.set_variant(GlassVariant::Clear);
    root.set_radius(shape::XL);
    root.set_padding(8, 8, 8, 8);
    (root, extra.upcast())
}

pub(crate) fn mode_note(m: TransportMode) -> &'static str {
    match m {
        TransportMode::Auto => "USB whenever the cable is in, encrypted Wi-Fi otherwise. Switches by itself.",
        TransportMode::UsbOnly => "Only over the cable. Conduit never dials the phone over Wi-Fi.",
        TransportMode::WifiOnly => "Only over the paired, encrypted Wi-Fi link, even with a cable plugged in.",
    }
}

fn link_card(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Connection", None);
    p.root.set_variant(GlassVariant::Clear);
    p.root.set_valign(gtk::Align::Start);
    let current = ctx.state.with(|d| d.transport_mode);
    let seg = SegmentedControl::new(&MODE_LABELS, MODES.iter().position(|m| *m == current).unwrap_or(0));
    seg.root.set_margin_top(space::S);
    set_accessible_label(&seg.root, "Connection mode", false);
    p.body.append(&seg.root);
    let note = wrap_label(mode_note(current), &["cg-caption", "cg-ink-muted"]);
    note.set_margin_top(10);
    p.body.append(&note);
    {
        let ctx = ctx.clone();
        let note = note.clone();
        seg.connect_changed(move |i| {
            if let Some(m) = MODES.get(i) {
                note.set_text(mode_note(*m));
                if ctx.state.with(|d| d.transport_mode) != *m {
                    session::set_transport_mode(&ctx, *m);
                }
            }
        });
    }

    let facts = Facts::new();
    facts.root.set_margin_top(space::L - 4);
    facts.root.set_widget_name("link_facts");
    let phone = facts.add("Phone");
    let route = facts.add("Route");
    let keys = facts.add("Session keys");
    keys.set_text("New for every connection (P-256, forward secrecy)");
    let storage = facts.add("Pairing key");
    let wifi = facts.add("Phone Wi-Fi");
    p.body.append(&divider(space::L - 4));
    p.body.append(&facts.root);

    let demo = crate::design::demo::enabled();
    let meta = p.meta.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::PAIRING | Changes::SESSION | Changes::PHONE_INFO | Changes::LATENCY) {
            return;
        }
        if let Some(i) = MODES.iter().position(|m| *m == d.transport_mode) {
            if seg.selected() != Some(i) {
                seg.set_selected(i);
            }
        }
        let v = if demo { demo_hero_view() } else { hero_view(d) };
        phone.set_text(&if demo {
            format!("{} · Android 16 (sample)", crate::design::demo::LENS_MODEL)
        } else {
            phone_line(d)
        });
        route.set_text(&v.route);
        wifi.set_text(&v.wifi);
        storage.set_text(key_storage_line(d.secret_location));
        meta.set_text(if demo || d.is_active() { "Live" } else { "" });
        meta.set_visible(demo || d.is_active());
    });
    p.root.upcast()
}

/// `V2437 · Android 16 · companion 2.1`, as the phone said it.
pub(crate) fn phone_line(d: &StateData) -> String {
    match &d.session.peer {
        Some(p) => {
            let android = super::home::android_release(p.sdk_int).map(str::to_owned).unwrap_or_else(|| format!("API {}", p.sdk_int));
            format!("{} · Android {android} · Conduit {}", p.device_model, p.app_version)
        }
        None => "Known once it connects".to_owned(),
    }
}

// ---- This computer ------------------------------------------------------------------------------

/// One line of the capability report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capability {
    /// Short chip name.
    pub chip: &'static str,
    pub title: &'static str,
    pub symbol: &'static str,
    pub ok: bool,
    /// What works, or how to fix it.
    pub detail: String,
}

/// The capability report, in display order.
pub fn capabilities(c: &Capabilities) -> Vec<Capability> {
    let clip_ok = if c.wayland { c.wl_clipboard } else { c.xclip };
    vec![
        Capability {
            chip: "Notifications",
            title: "Notification daemon",
            symbol: sym::ALERTS,
            ok: c.notification_daemon,
            detail: if c.notification_daemon {
                "Phone alerts appear as desktop notifications with actions and replies".to_owned()
            } else {
                "None running: alerts show inside the Conduit window only. Install and start swaync, mako or dunst \
                 (or use a desktop that ships one)."
                    .to_owned()
            },
        },
        Capability {
            chip: "Tray",
            title: "Tray",
            symbol: sym::APPS,
            ok: c.tray_host,
            detail: if c.tray_host {
                "Conduit keeps running in the tray when you close the window".to_owned()
            } else {
                "No StatusNotifier host: closing the window quits Conduit. Enable a tray (waybar's tray module, KDE, \
                 or GNOME with the AppIndicator extension)."
                    .to_owned()
            },
        },
        Capability {
            chip: "Keyring",
            title: "Keyring",
            symbol: sym::LOCK,
            ok: c.secret_service,
            detail: if c.secret_service {
                "The pairing key is kept in the Secret Service".to_owned()
            } else {
                "No keyring answered, so the pairing key is stored in a private file only you can read. Install \
                 gnome-keyring, KWallet or KeePassXC."
                    .to_owned()
            },
        },
        Capability {
            chip: "Files mount",
            title: "Phone files mount (FUSE)",
            symbol: sym::FILES,
            ok: c.fuse,
            detail: if c.fuse {
                "Phone files can be mounted in your file manager".to_owned()
            } else {
                "FUSE unavailable: install fuse3 (and make sure /dev/fuse exists).".to_owned()
            },
        },
        Capability {
            chip: "Webcam",
            title: "Phone as webcam (v4l2loopback)",
            symbol: sym::VIDEOCAM,
            ok: !c.v4l2loopback_devices.is_empty(),
            detail: if c.v4l2loopback_devices.is_empty() {
                "No loopback device: install v4l2loopback-dkms and load the module (modprobe v4l2loopback).".to_owned()
            } else {
                format!("{} device(s) ready", c.v4l2loopback_devices.len())
            },
        },
        Capability {
            chip: "scrcpy",
            title: "scrcpy",
            symbol: sym::SCREEN,
            ok: c.scrcpy.is_some(),
            detail: match &c.scrcpy {
                Some(v) => format!("Version {v}"),
                None => "Not found: install scrcpy for App windows and the camera.".to_owned(),
            },
        },
        Capability {
            chip: "adb",
            title: "adb",
            symbol: sym::DEVELOPER,
            ok: c.adb.is_some(),
            detail: match &c.adb {
                Some(p) => p.display().to_string(),
                None => "Not found: install android-tools (Arch, Fedora) or adb (Debian, Ubuntu). USB needs it.".to_owned(),
            },
        },
        Capability {
            chip: "Clipboard",
            title: "Clipboard tools",
            symbol: sym::CLIPBOARD,
            ok: clip_ok,
            detail: match (c.wayland, c.wl_clipboard, c.xclip) {
                (true, true, _) => "wl-clipboard (Wayland)".to_owned(),
                (true, false, _) => "Install wl-clipboard for clipboard sync on Wayland.".to_owned(),
                (false, _, true) => "xclip (X11)".to_owned(),
                (false, _, false) => "Install xclip for clipboard sync on X11.".to_owned(),
            },
        },
    ]
}

/// The headline over the capability chips: ready, or how many need attention.
pub fn health_summary(items: &[Capability]) -> String {
    let missing: Vec<&str> = items.iter().filter(|c| !c.ok).map(|c| c.chip).collect();
    match missing.as_slice() {
        [] => "Ready for every feature".to_owned(),
        [one] => format!("{one} needs attention"),
        many => format!("{} things need attention", many.len()),
    }
}

/// The line under the headline.
pub fn health_detail(items: &[Capability]) -> &'static str {
    match items.iter().filter(|c| !c.ok).count() {
        0 => "Everything Conduit uses is installed and answering.",
        1 => "The fix is below. Everything else is installed and answering.",
        _ => "Fixes are below. Features that need them say so where you use them.",
    }
}

/// `Wayland · Hyprland`, for the panel's meta line.
pub fn session_line(c: &Capabilities) -> String {
    let display = if c.wayland {
        "Wayland"
    } else if c.x11 {
        "X11"
    } else {
        "Headless session"
    };
    match c.desktop.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(desk) => format!("{display} · {desk}"),
        None => display.to_owned(),
    }
}

fn health_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("This computer", None);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, space::L);
    top.set_margin_top(space::S);
    let score = Rc::new(Cell::new(None::<f64>));
    let ring = ring_gauge(Rc::clone(&score), 112);
    let ring_over = gtk::Overlay::new();
    ring_over.set_child(Some(&ring));
    let centre = gtk::Box::new(gtk::Orientation::Vertical, 0);
    centre.set_halign(gtk::Align::Center);
    centre.set_valign(gtk::Align::Center);
    let count = gtk::Label::new(Some("–"));
    count.add_css_class("cg-stat");
    count.add_css_class("cg-ink-strong");
    let count_caption = gtk::Label::new(Some("ready"));
    count_caption.add_css_class("cg-caption");
    count_caption.add_css_class("cg-ink-muted");
    centre.append(&count);
    centre.append(&count_caption);
    ring_over.add_overlay(&centre);
    ring_over.set_valign(gtk::Align::Start);
    top.append(&ring_over);

    let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
    right.set_hexpand(true);
    right.set_valign(gtk::Align::Center);
    let summary = wrap_label("Checking this computer…", &["cg-title", "cg-ink-strong"]);
    let detail = wrap_label("", &["cg-body", "cg-ink-muted"]);
    detail.set_margin_top(4);
    detail.set_visible(false);
    let chips = gtk::FlowBox::new();
    chips.set_selection_mode(gtk::SelectionMode::None);
    chips.set_column_spacing(8);
    chips.set_row_spacing(8);
    chips.set_max_children_per_line(8);
    chips.set_homogeneous(false);
    // Natural width, so chips sit tight and wrap instead of being spread across the row.
    chips.set_halign(gtk::Align::Start);
    chips.set_margin_top(14);
    right.append(&summary);
    right.append(&detail);
    right.append(&chips);
    top.append(&right);
    p.body.append(&top);

    let fixes = glass_list_lens();
    fixes.set_margin_top(space::M);
    p.body.append(&fixes);

    let meta = p.meta.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::CAPS) {
            return;
        }
        while let Some(c) = chips.first_child() {
            chips.remove(&c);
        }
        fixes.remove_all();
        let Some(caps) = &d.caps else {
            score.set(None);
            ring.queue_draw();
            count.set_text("–");
            summary.set_text("Checking this computer…");
            detail.set_visible(false);
            meta.set_visible(false);
            fixes.set_visible(false);
            return;
        };
        let items = capabilities(caps);
        let ok = items.iter().filter(|c| c.ok).count();
        score.set(Some(ok as f64 / items.len().max(1) as f64));
        ring.queue_draw();
        count.set_text(&format!("{ok}/{}", items.len()));
        set_accessible_label(&ring_over, &format!("{ok} of {} ready", items.len()), false);
        summary.set_text(&health_summary(&items));
        detail.set_text(health_detail(&items));
        detail.set_visible(true);
        meta.set_text(&session_line(caps));
        meta.set_visible(true);
        let mut any = false;
        let mut fix_rows: Vec<(&'static str, gtk::ListBoxRow)> = Vec::new();
        for c in items.iter().filter(|c| !c.ok) {
            let r = SettingRow::new(Some(c.symbol), c.title, &c.detail);
            r.tile_class("cs-attention");
            r.row.set_activatable(false);
            fixes.append(&r.row);
            fix_rows.push((c.chip, r.row.clone()));
            any = true;
        }
        fixes.set_visible(any);
        for c in &items {
            let fix = fix_rows.iter().find(|(name, _)| *name == c.chip).map(|(_, r)| r.clone());
            chips.append(&capability_chip(c, fix));
        }
        let mut child = chips.first_child();
        while let Some(c) = child {
            c.set_focusable(false);
            child = c.next_sibling();
        }
    });
    p.root.upcast()
}

/// A neutral glass chip with a 6 px status dot (the dot alone carries the error colour). A chip
/// whose capability is missing is a button that scrolls to its fix row and focuses it.
fn capability_chip(c: &Capability, fix: Option<gtk::ListBoxRow>) -> gtk::Widget {
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("cs-cap-dot");
    if !c.ok {
        dot.add_css_class("cs-attention");
    }
    dot.set_size_request(6, 6);
    dot.set_valign(gtk::Align::Center);
    let label = gtk::Label::new(Some(c.chip));
    label.set_valign(gtk::Align::Center);
    inner.append(&dot);
    inner.append(&label);
    let state = if c.ok { "ready" } else { "needs attention" };
    match fix {
        Some(row) => {
            let b = gtk::Button::new();
            b.add_css_class("cs-cap");
            b.set_child(Some(&inner));
            b.set_halign(gtk::Align::Start);
            b.set_valign(gtk::Align::Center);
            b.set_tooltip_text(Some("Show the fix"));
            set_accessible_label(&b, &format!("{}: {state}. Show the fix", c.chip), true);
            b.connect_clicked(move |_| {
                // The page's viewport scrolls to the focused row.
                row.grab_focus();
            });
            b.upcast()
        }
        None => {
            inner.add_css_class("cs-cap");
            inner.set_halign(gtk::Align::Start);
            inner.set_valign(gtk::Align::Center);
            inner.set_tooltip_text(Some(&c.detail));
            set_accessible_label(&inner, &format!("{}: {state}", c.chip), false);
            inner.upcast()
        }
    }
}

// ---- Phone permissions ----------------------------------------------------------------------------

/// The companion's package.
pub const COMPANION: &str = "com.conduit.companion";

/// One phone permission in the checklist. To add one the companion reports, append a
/// [`PermissionSpec`] to [`PERMISSIONS`]: `state` reads it from [`StateData`] (`None` = not
/// reported yet), `adb_fix` is the fixed argv after `adb -s <serial> shell` that grants it when
/// Android allows that from adb (never built from untrusted input), and `on_phone` says what to
/// do on the phone otherwise.
pub struct PermissionSpec {
    pub id: &'static str,
    pub symbol: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub state: fn(&StateData) -> Option<bool>,
    pub adb_fix: Option<&'static [&'static str]>,
    pub on_phone: &'static str,
}

/// The checklist, in display order.
pub const PERMISSIONS: &[PermissionSpec] = &[
    PermissionSpec {
        id: "notification_access",
        symbol: sym::ALERTS,
        title: "Notification access",
        subtitle: "Read posted alerts and verification codes",
        state: |d| d.permissions.as_ref().map(|p| p.notification_listener_granted),
        adb_fix: Some(&["cmd", "notification", "allow_listener", "com.conduit.companion/com.conduit.companion.NotificationRelayService"]),
        on_phone: "On the phone: Settings › Apps › Conduit › ⋮ › Allow restricted settings, then turn on Notification access for Conduit.",
    },
    PermissionSpec {
        id: "listener_bound",
        symbol: sym::LINK,
        title: "Notification listener running",
        subtitle: "Android's listener service bound to Conduit",
        state: |d| d.permissions.as_ref().map(|p| p.notification_listener_bound),
        adb_fix: None,
        on_phone: "Android starts it once access is on. If it stays off, turn Notification access off and on again for Conduit, or reopen the Conduit app on the phone.",
    },
    PermissionSpec {
        id: "post_notifications",
        symbol: sym::PHONE,
        title: "Post notifications",
        subtitle: "Lets the companion's background service stay visible and alive",
        state: |d| d.permissions.as_ref().map(|p| p.post_notifications_granted),
        adb_fix: Some(&["pm", "grant", "com.conduit.companion", "android.permission.POST_NOTIFICATIONS"]),
        on_phone: "On the phone: Settings › Apps › Conduit › Notifications › Allow notifications.",
    },
    PermissionSpec {
        id: "all_files",
        symbol: sym::FILES,
        title: "All files access",
        subtitle: "Browse, upload and mount shared storage",
        state: |d| d.permissions.as_ref().map(|p| p.all_files_access),
        adb_fix: Some(&["appops", "set", "--uid", "com.conduit.companion", "MANAGE_EXTERNAL_STORAGE", "allow"]),
        on_phone: "On the phone: Settings › Apps › Conduit › Permissions › Files › Allow management of all files.",
    },
];

/// `3 of 4 granted`, or `None` before the phone reported.
pub fn permissions_summary(values: &[Option<bool>]) -> Option<String> {
    if values.iter().all(Option::is_none) {
        return None;
    }
    let ok = values.iter().filter(|v| **v == Some(true)).count();
    Some(if ok == values.len() { "All granted".to_owned() } else { format!("{ok} of {} granted", values.len()) })
}

/// Runs a permission's adb fix on the paired phone over USB (`adb -s <serial> shell <argv>`),
/// then asks the phone to report again. Says honestly what happened; the checklist only turns
/// green when the phone itself reports the permission.
pub(crate) fn run_permission_fix(ctx: &Ctx, spec: &'static PermissionSpec, button: &gtk::Button) {
    let (Some(argv), Some(adb), Some(serial)) = (spec.adb_fix, ctx.adb(), ctx.phone_serial()) else {
        ctx.toast("Plug the phone in over USB to fix this from here");
        return;
    };
    // Only fixed commands for the companion itself ever run.
    if !argv.contains(&COMPANION) && !argv.iter().any(|a| a.starts_with(COMPANION)) {
        return;
    }
    button.set_sensitive(false);
    let mut args: Vec<&'static str> = vec!["shell"];
    args.extend_from_slice(argv);
    let ctx2 = ctx.clone();
    let button = button.downgrade();
    ctx.hub.spawn(
        async move { adb.run(Some(&serial), &args, std::time::Duration::from_secs(10)).await.map(|o| o.success()) },
        move |r| {
            if let Some(b) = button.upgrade() {
                b.set_sensitive(true);
            }
            match r {
                Ok(true) => {
                    ctx2.toast(&format!("{}: asked the phone. Waiting for it to confirm", spec.title));
                    session::refresh_phone_info(&ctx2);
                    let ctx3 = ctx2.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                        session::refresh_phone_info(&ctx3)
                    });
                }
                Ok(false) => {
                    log::warn!("permission fix {} was refused by the phone", spec.id);
                    ctx2.toast(&format!("The phone refused that. {}", spec.on_phone));
                }
                Err(e) => {
                    log::warn!("permission fix {} failed: {e}", spec.id);
                    ctx2.toast("adb couldn't reach the phone. Check the cable and USB debugging");
                }
            }
        },
    );
}

fn permissions_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel(
        "Phone permissions",
        Some("As the phone reports them; Conduit never assumes. On Android 15 and 16, allow restricted settings first: Settings › Apps › Conduit › ⋮ › Allow restricted settings. Fix over USB runs one adb command on the paired phone only."),
    );
    let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh.add_css_class("cg-ibtn");
    set_accessible_label(&refresh, "Ask the phone again", true);
    p.trailing.append(&refresh);
    {
        let ctx = ctx.clone();
        refresh.connect_clicked(move |_| session::refresh_phone_info(&ctx));
    }
    let list = plain_list();
    list.set_margin_top(space::S);
    permission_rows(ctx, &list, &p.meta, &refresh);
    p.body.append(&list);
    p.root.upcast()
}

/// Adds the checklist to `list`, keeps it and the summary in `meta` up to date, and lets `refresh`
/// be pressed only while the phone is there.
pub(crate) fn permission_rows(ctx: &Ctx, list: &gtk::ListBox, meta: &gtk::Label, refresh: &gtk::Button) {
    let mut rows = Vec::new();
    for spec in PERMISSIONS {
        let r = SettingRow::new(Some(spec.symbol), spec.title, spec.subtitle);
        r.row.set_activatable(false);
        let chip_w = StatusChip::new();
        chip_w.set("Unknown", Health::Unknown);
        let fix = small_button("Fix over USB", true);
        fix.set_visible(false);
        set_accessible_label(&fix, &format!("Fix {} over USB", spec.title), false);
        {
            let ctx = ctx.clone();
            fix.connect_clicked(move |b| run_permission_fix(&ctx, spec, b));
        }
        r.append_trailing(&fix);
        r.append_trailing(&chip_w.root);
        list.append(&r.row);
        rows.push((spec, r, chip_w, fix));
    }
    let demo = crate::design::demo::enabled();
    let (meta, refresh) = (meta.clone(), refresh.clone());
    let ctx2 = ctx.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::PHONE_INFO | Changes::SESSION | Changes::USB) {
            return;
        }
        refresh.set_sensitive(d.is_active());
        let usb_ready = ctx2.adb().is_some() && d.usb_serial().is_some();
        let mut values = Vec::new();
        for (i, (spec, row, chip_w, fix)) in rows.iter().enumerate() {
            let v = if demo { Some(i != 3) } else { (spec.state)(d) };
            values.push(v);
            chip_w.set(status_word(v), health_of(v));
            let missing = v == Some(false);
            row.set_subtitle(if missing { spec.on_phone } else { spec.subtitle });
            fix.set_visible(missing && spec.adb_fix.is_some());
            fix.set_sensitive(usb_ready && !demo);
            fix.set_tooltip_text(Some(if usb_ready {
                "Grant it with one adb command on the paired phone"
            } else {
                "Plug the phone in over USB (USB debugging allowed) to fix this from here"
            }));
        }
        let meta_text = if demo {
            "Sample".to_owned()
        } else {
            permissions_summary(&values).unwrap_or_else(|| "Connect the phone to read these".to_owned())
        };
        meta.set_text(&meta_text);
        meta.set_visible(true);
    });
}

// ---- Connection: Wireless scrcpy, firewall --------------------------------------------------------

fn wireless_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel(
        "Wireless scrcpy",
        Some("Mirror, PC Mode, App windows and Camera over encrypted Wi-Fi through Conduit's own bridge. adb listens on port 5555, shared with Shizuku."),
    );
    let list = switch_list();
    list.set_margin_top(space::XS);
    p.body.append(&list);
    let error = wrap_label("", &["cg-caption", "cs-warn-text"]);
    error.set_margin_top(space::XS);
    p.body.append(&error);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_margin_top(space::S);
    let arm = action_pill(Some(sym::USB), "Arm via USB", PillKind::Glass);
    arm.add_css_class("cg-small");
    let disarm = action_pill(Some(sym::LINK_OFF), "Disarm", PillKind::Glass);
    disarm.add_css_class("cg-small");
    let open = crate::design::widgets::lens::link_button("Open Mirror & Camera");
    actions.append(&arm);
    actions.append(&disarm);
    actions.append(&open);
    p.body.append(&actions);
    {
        let ctx = ctx.clone();
        open.connect_clicked(move |_| crate::ui::window::show_mirror_page(&ctx, "mirror"));
    }
    wireless_rows(ctx, &list, error, arm, disarm);
    p.root.upcast()
}

/// Adds the switch and the status to `list` and drives them, the error line and the two buttons.
pub(crate) fn wireless_rows(ctx: &Ctx, list: &gtk::ListBox, error: gtk::Label, arm: gtk::Button, disarm: gtk::Button) {
    let (row, sw) = plain_switch_row("wireless_switch", sym::WIFI, "Wireless scrcpy", "", false);
    list.append(&row.row);
    let status_row = SettingRow::new(Some(sym::SCREEN), "Status", "");
    status_row.row.set_activatable(false);
    let status_chip = StatusChip::new();
    status_row.set_trailing(&status_chip.root);
    list.append(&status_row.row);
    error.set_visible(false);

    let sc = crate::scrcpy_ui::get(ctx);
    let updating = Rc::new(Cell::new(false));
    let update: Rc<dyn Fn()> = {
        let weak = Rc::downgrade(&sc);
        let sw = sw.clone();
        let updating = Rc::clone(&updating);
        let arm = arm.clone();
        let disarm = disarm.clone();
        Rc::new(move || {
            let Some(sc) = weak.upgrade() else { return };
            let st = sc.wireless.status();
            updating.set(true);
            sw.set_active(st.enabled);
            updating.set(false);
            sw.set_sensitive(st.can_toggle());
            row.set_subtitle(if st.can_toggle() || st.enabled {
                "Turns on the phone side; arming needs the cable (or Wireless debugging) once"
            } else {
                "Connect the phone to change this"
            });
            let health = if st.bridge_ready || st.is_armed() {
                Health::Ok
            } else if st.needs_rearm() || st.port_may_be_open() {
                Health::Attention
            } else {
                Health::Unknown
            };
            status_chip.set(&st.label(), health);
            status_row.set_subtitle(st.detail());
            if let Some(l) = arm.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>() {
                l.set_text(st.arm_label());
            }
            arm.set_visible(st.enabled && !st.bridge_ready && !st.is_armed());
            arm.set_sensitive(st.can_arm());
            arm.set_tooltip_text(st.arm_tooltip());
            disarm.set_visible(st.is_armed() || st.port_may_be_open());
            disarm.set_sensitive(st.can_disarm());
            match sc.wireless.last_error() {
                Some(e) => {
                    error.set_text(&e);
                    error.set_visible(true);
                }
                None => error.set_visible(false),
            }
        })
    };
    {
        let weak = Rc::downgrade(&sc);
        let updating = Rc::clone(&updating);
        sw.connect_active_notify(move |s| {
            if updating.get() {
                return;
            }
            if let Some(sc) = weak.upgrade() {
                sc.wireless.set_enabled(s.is_active());
            }
        });
    }
    {
        let weak = Rc::downgrade(&sc);
        arm.connect_clicked(move |_| {
            if let Some(sc) = weak.upgrade() {
                sc.wireless.arm();
            }
        });
    }
    {
        let weak = Rc::downgrade(&sc);
        disarm.connect_clicked(move |_| {
            if let Some(sc) = weak.upgrade() {
                sc.wireless.disarm(false);
            }
        });
    }
    {
        let update = Rc::clone(&update);
        sc.changed.add(move || update());
    }
    {
        let update = Rc::clone(&update);
        ctx.state.listen(move |_, ch| {
            if ch.contains(Changes::SESSION | Changes::USB) {
                update();
            }
        });
    }
    update();
}

/// The firewall row's text for a detection result (pure, tested).
pub fn firewall_view(fw: Option<conduit_platform::firewall::Firewall>) -> (String, String, Option<String>) {
    let port = conduit_ffi::PREFERRED_PAIRING_PORT;
    match fw {
        Some(f) => (
            format!("{} blocks incoming connections", f.name()),
            format!(
                "QR pairing can't reach this computer until port {port}/tcp is open. Run this once in a terminal (pairing with a code over USB works either way):"
            ),
            Some(f.allow_command(port)),
        ),
        None => (
            "Nothing blocks QR pairing".to_owned(),
            format!(
                "Neither ufw nor firewalld blocks incoming connections, so the phone can reach port {port}/tcp while a QR code is shown. Other firewalls are not checked. After pairing, this computer always dials the phone; nothing listens."
            ),
            None,
        ),
    }
}

fn firewall_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Firewall", None);
    let status = StatusChip::new();
    status.set("Checking", Health::Unknown);
    p.trailing.append(&status.root);
    let title = wrap_label("Checking the host firewall…", &["cg-row-title", "cg-ink-strong"]);
    title.set_margin_top(space::S);
    p.body.append(&title);
    let detail = wrap_label("", &["cg-body", "cg-ink-muted"]);
    detail.set_margin_top(space::XS);
    p.body.append(&detail);
    let cmd_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    cmd_row.set_margin_top(space::S);
    cmd_row.set_visible(false);
    let cmd_label = wrap_label("", &["cs-path", "cg-ink"]);
    cmd_label.set_selectable(true);
    cmd_label.set_hexpand(true);
    cmd_label.set_valign(gtk::Align::Center);
    let copy = chip("Copy", false);
    copy.set_valign(gtk::Align::Center);
    set_accessible_label(&copy, "Copy the firewall command", false);
    cmd_row.append(&cmd_label);
    cmd_row.append(&copy);
    p.body.append(&cmd_row);
    let command: Rc<RefCell<Option<String>>> = Rc::default();
    {
        let ctx = ctx.clone();
        let command = Rc::clone(&command);
        copy.connect_clicked(move |_| {
            if let Some(c) = command.borrow().as_deref() {
                crate::toasts::copy_text(c);
                ctx.toast("Command copied");
            }
        });
    }
    ctx.hub.spawn(conduit_platform::firewall::detect(), move |fw| {
        let (t, sub, cmd) = firewall_view(fw);
        title.set_text(&t);
        detail.set_text(&sub);
        status.set(if cmd.is_some() { "Blocks pairing" } else { "OK" }, if cmd.is_some() { Health::Attention } else { Health::Ok });
        cmd_label.set_text(cmd.as_deref().unwrap_or(""));
        cmd_row.set_visible(cmd.is_some());
        *command.borrow_mut() = cmd;
    });
    p.root.upcast()
}

// ---- Remote control -------------------------------------------------------------------------------

/// "Allow this phone to control this computer": the Remote PC feature's own row
/// (`features::remote_pc`), on a card.
fn remote_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Allow this phone to control this computer", Some("Off by default. Input arrives only over the encrypted link from the paired phone; no port is opened. Turning it off removes the virtual input devices at once."));
    let list = glass_list_lens();
    list.set_margin_top(space::XS);
    let service = crate::features::start(ctx).remote_pc.clone();
    list.append(&crate::features::remote_pc::remote_pc_row(ctx, &service));
    p.body.append(&list);
    p.root.upcast()
}

/// Reported state only: "Unknown" until the phone answered.
pub fn status_word(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "Granted",
        Some(false) => "Missing",
        None => "Unknown",
    }
}

pub(crate) fn health_of(v: Option<bool>) -> Health {
    match v {
        Some(true) => Health::Ok,
        Some(false) => Health::Attention,
        None => Health::Unknown,
    }
}

// ---- Preferences -----------------------------------------------------------------------------------

fn alerts_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Alerts and clipboard", None);
    let s = ctx.settings.borrow().clone();
    let list = switch_list();
    list.set_margin_top(space::XS);
    list.append(&autosync_row(ctx, s.clipboard_autosync));
    list.append(&floating_row(ctx, s.floating_alerts));
    let calls = crate::features::calls::call_alerts_row(ctx);
    calls.set_widget_name("calls");
    list.append(&calls);
    list.append(&sensitive_row(ctx, s.hide_sensitive_apps));
    list.append(&screenshot_row(ctx, s.screenshot_popups));
    list.append(&copy_screenshots_row(ctx, s.auto_copy_screenshots));
    p.body.append(&list);
    p.root.upcast()
}

pub(crate) fn autosync_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "clipboard_autosync", sym::CLIPBOARD, "Clipboard auto-sync", "Both ways between this computer and the phone while connected", on, |s, v| s.clipboard_autosync = v, |ctx, v| ctx.hub.set_clipboard_autosync(v))
}

pub(crate) fn floating_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "floating_alerts", sym::ALERTS, "Floating alerts", "Phone notifications as desktop notifications, or in-app toasts without a notification daemon", on, |s, v| s.floating_alerts = v, |_, _| {})
}

pub(crate) fn sensitive_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "hide_sensitive_apps", sym::SHIELD, "Hide sensitive apps", "Redact banking, wallet, authenticator and password-manager alerts", on, |s, v| s.hide_sensitive_apps = v, |ctx, v| ctx.hub.set_hide_sensitive_apps(v))
}

pub(crate) fn screenshot_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "screenshot_popups", sym::CAMERA, "Screenshot popups", "A preview when you take a screenshot on the phone", on, |s, v| s.screenshot_popups = v, |_, _| {})
}

pub(crate) fn copy_screenshots_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "auto_copy_screenshots", sym::COPY, "Auto-copy screenshots", "Full-resolution phone screenshots go to this computer's clipboard", on, |s, v| s.auto_copy_screenshots = v, |_, _| {})
}

/// An empty list in the look that runs.
pub(crate) fn plain_list() -> gtk::ListBox {
    if mac::enabled() {
        mac::List::new().root
    } else {
        glass_list_lens()
    }
}

/// A switch in the look that runs. In the old look its row is the focus stop, in the new one it is.
pub(crate) fn row_switch(on: bool, label: &str) -> gtk::Switch {
    if mac::enabled() {
        return mac::switch(on, label);
    }
    let sw = pixel_switch();
    sw.set_active(on);
    sw.set_focusable(false);
    set_accessible_label(&sw, label, false);
    sw
}

/// A small button in a row.
fn small_button(label: &str, accent: bool) -> gtk::Button {
    if mac::enabled() {
        mac::button(label, None, mac::Kind::Normal)
    } else {
        chip(label, accent)
    }
}

/// A list whose activated rows toggle their switch.
pub(crate) fn switch_list() -> gtk::ListBox {
    let list = plain_list();
    list.connect_row_activated(|_, row| toggle_in(row));
    list
}

/// Turns the switch in `row`, if it has one that can be used.
fn toggle_in(row: &gtk::ListBoxRow) {
    if let Some(sw) = find_switch(row.upcast_ref()).filter(|s| s.is_sensitive()) {
        sw.set_active(!sw.is_active());
    }
}

fn find_switch(w: &gtk::Widget) -> Option<gtk::Switch> {
    if let Some(s) = w.downcast_ref::<gtk::Switch>() {
        return Some(s.clone());
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(s) = find_switch(&c) {
            return Some(s);
        }
        child = c.next_sibling();
    }
    None
}

/// A row (widget name `id`) with a switch bound to one `Settings` field; `apply` pushes the value to the live
/// client. The whole row toggles it (click, Enter or Space).
#[allow(clippy::too_many_arguments)]
pub(crate) fn switch_row(
    ctx: &Ctx,
    id: &str,
    symbol: &str,
    title: &str,
    subtitle: &str,
    value: bool,
    set: fn(&mut Settings, bool),
    apply: fn(&Ctx, bool),
) -> gtk::ListBoxRow {
    let (r, sw) = plain_switch_row(id, symbol, title, subtitle, value);
    let ctx = ctx.clone();
    sw.connect_active_notify(move |s| {
        let v = s.is_active();
        ctx.update_settings(|s| set(s, v));
        apply(&ctx, v);
    });
    r.row
}

pub(crate) fn plain_switch_row(id: &str, symbol: &str, title: &str, subtitle: &str, value: bool) -> (SettingRow, gtk::Switch) {
    let r = SettingRow::new(Some(symbol), title, subtitle);
    r.row.set_widget_name(id);
    let sw = row_switch(value, title);
    r.set_trailing(&sw);
    r.row.set_activatable(true);
    set_accessible_label(&r.row, title, false);
    (r, sw)
}

// ---- Appearance: interface font ------------------------------------------------------------------

/// Styles for the interface-font picker (named colours only), loaded once by [`font_panel`].
const FONT_CSS: &str = r#"
button.cs-font-card {
  min-height: 112px;
  padding: 14px 16px 12px 16px;
  border-radius: 20px;
  background-color: @cg_tile;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px alpha(white, 0.06);
  color: @cg_ink;
}
button.cs-font-card:hover { background-color: alpha(@cg_ink, 0.10); }
button.cs-font-card:active { background-color: alpha(@cg_ink, 0.14); }
button.cs-font-card.cs-selected { background-color: @cg_accent_soft; box-shadow: inset 0 0 0 2px @cg_lens_accent; }
button.cs-font-card.cs-selected .cs-font-name { color: @cg_accent_soft_ink; }
button.cs-font-card:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
.cs-font-glyph { font-size: 34px; line-height: 1.0; color: @cg_ink_strong; }
.cs-font-tag {
  min-height: 20px;
  padding: 0 8px;
  border-radius: 999px;
  background-color: alpha(@cg_ink, 0.08);
  color: @cg_ink_muted;
  font-size: 11px;
  font-weight: 600;
}
.cs-font-specimen { margin-top: 20px; padding: 18px 20px; border-radius: 20px; background-color: alpha(@cg_ink, 0.04); }
scrolledwindow.cs-font-scroller { border-radius: 18px; background-color: @cg_tile; box-shadow: inset 0 1px 2px alpha(black, 0.14); }
listview.cs-font-list { background-color: transparent; padding: 6px; }
listview.cs-font-list > row { min-height: 40px; padding: 0 12px; border-radius: 12px; color: @cg_ink; }
listview.cs-font-list > row:hover { background-color: alpha(@cg_ink, 0.06); }
listview.cs-font-list > row:selected { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
listview.cs-font-list > row:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
.cs-font-row-label { font-size: 15px; }
"#;

fn ensure_font_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(Cell::get) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(FONT_CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
    DONE.with(|d| d.set(true));
}

/// Pango attributes that render a label in `family` (CSS keeps size and colour).
fn family_attrs(family: &str, weight: Option<gtk::pango::Weight>) -> gtk::pango::AttrList {
    let mut d = gtk::pango::FontDescription::new();
    d.set_family(family);
    if let Some(w) = weight {
        d.set_weight(w);
    }
    let attrs = gtk::pango::AttrList::new();
    attrs.insert(gtk::pango::AttrFontDesc::new(&d));
    attrs
}

/// One line about the face in use (pure, tested).
pub fn font_note(font: &fonts::UiFont, installed: bool) -> String {
    match font {
        fonts::UiFont::Inter => "Inter · bundled · variable weight and optical size".to_owned(),
        fonts::UiFont::GoogleSansFlex => "Google Sans Flex · bundled · variable width, weight and roundness".to_owned(),
        fonts::UiFont::PlusJakartaSans => "Plus Jakarta Sans · bundled".to_owned(),
        fonts::UiFont::System(f) if installed => format!("{f} · installed on this computer"),
        fonts::UiFont::System(f) => format!("{f} is not installed here, so the interface falls back to Inter"),
    }
}

/// The installed families offered in the list: every fontconfig family except the bundled
/// faces (they have their own cards) and icon fonts.
pub fn pickable_families(all: Vec<String>) -> Vec<String> {
    let bundled = [fonts::INTER_FAMILY, fonts::UI_FAMILY, fonts::TEXT_FAMILY, fonts::CODE_FAMILY, fonts::SYMBOLS_FAMILY];
    fonts::clean_families(all)
        .into_iter()
        .filter(|f| !bundled.iter().any(|b| b.eq_ignore_ascii_case(f)))
        .collect()
}

struct FontPicker {
    ctx: Ctx,
    cards: Vec<(fonts::UiFont, gtk::Button)>,
    selection: gtk::SingleSelection,
    note: gtk::Label,
    families: Vec<String>,
    syncing: Cell<bool>,
}

impl FontPicker {
    /// Saves and applies `font`, then refreshes the picker.
    fn choose(&self, font: fonts::UiFont) {
        if fonts::ui_font() == font {
            self.sync();
            return;
        }
        let id = font.id();
        self.ctx.update_settings(|s| {
            s.extra.insert(fonts::KEY_UI_FONT.to_owned(), id.into());
        });
        fonts::set_ui_font(font);
        self.sync();
    }

    /// Marks the current face on the cards and in the list.
    fn sync(&self) {
        let current = fonts::ui_font();
        for (f, b) in &self.cards {
            if *f == current {
                b.add_css_class("cs-selected");
            } else {
                b.remove_css_class("cs-selected");
            }
        }
        let installed = match &current {
            fonts::UiFont::System(f) => self.families.iter().any(|x| x.eq_ignore_ascii_case(f)),
            _ => true,
        };
        self.note.set_text(&font_note(&current, installed));
        self.syncing.set(true);
        let pos = match &current {
            fonts::UiFont::System(f) => (0..self.selection.n_items()).find(|&i| {
                self.selection
                    .item(i)
                    .and_downcast::<gtk::StringObject>()
                    .is_some_and(|o| o.string().eq_ignore_ascii_case(f))
            }),
            _ => None,
        };
        self.selection.set_selected(pos.unwrap_or(gtk::INVALID_LIST_POSITION));
        self.syncing.set(false);
    }
}

/// A bundled-face card: "Aa" in the face, its name and a short tag.
fn font_card(font: &fonts::UiFont, tag: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cs-font-card");
    b.set_hexpand(true);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let glyph = gtk::Label::new(Some("Aa"));
    glyph.set_xalign(0.0);
    glyph.add_css_class("cs-font-glyph");
    glyph.set_attributes(Some(&family_attrs(font.family(), Some(gtk::pango::Weight::Semibold))));
    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    let name = gtk::Label::new(Some(font.display_name()));
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.add_css_class("cg-row-title");
    name.add_css_class("cs-font-name");
    name.set_margin_top(space::S);
    let t = gtk::Label::new(Some(tag));
    t.set_xalign(0.0);
    t.add_css_class("cg-caption");
    t.add_css_class("cg-ink-muted");
    col.append(&glyph);
    col.append(&spacer);
    col.append(&name);
    col.append(&t);
    b.set_child(Some(&col));
    set_accessible_label(&b, &format!("Interface font: {}", font.display_name()), false);
    b
}

/// Settings > Appearance: the interface font. Bundled faces as cards, a live specimen, and a
/// searchable list of the families fontconfig knows. Returns the panel and its two-column box
/// (stacked on narrow pages).
fn font_panel(ctx: &Ctx) -> (gtk::Widget, gtk::Box) {
    ensure_font_css();
    let p = panel(
        "Interface font",
        Some("The face for every label and heading. Numbers and codes stay in Google Sans Code. Changes apply at once."),
    );
    let families = pickable_families(fonts::installed_families());
    p.meta.set_text(&format!("{} installed", families.len()));
    p.meta.set_visible(true);

    let columns = gtk::Box::new(gtk::Orientation::Horizontal, space::XL);
    columns.set_margin_top(space::M);
    columns.set_homogeneous(true);

    // ---- Bundled faces + specimen ----
    let left = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let bundled_title = gtk::Label::new(Some("Bundled with Conduit"));
    bundled_title.set_xalign(0.0);
    bundled_title.add_css_class("cg-label");
    bundled_title.add_css_class("cg-ink-muted");
    left.append(&bundled_title);
    let card_row = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    card_row.set_homogeneous(true);
    card_row.set_margin_top(10);
    let tags = ["Default", "Expressive", "Geometric"];
    let cards: Vec<(fonts::UiFont, gtk::Button)> = fonts::UiFont::BUNDLED
        .into_iter()
        .zip(tags)
        .map(|(f, tag)| {
            let b = font_card(&f, tag);
            card_row.append(&b);
            (f, b)
        })
        .collect();
    left.append(&card_row);

    let specimen = gtk::Box::new(gtk::Orientation::Vertical, 6);
    specimen.add_css_class("cs-font-specimen");
    let head = wrap_label("Your phone, right here.", &["cg-headline", "cg-ink-strong"]);
    let body = wrap_label(
        "Alerts, clipboard and files move between your phone and this computer over a cable or a paired, encrypted link.",
        &["cg-body", "cg-ink-body"],
    );
    let note = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    note.set_margin_top(6);
    specimen.append(&head);
    specimen.append(&body);
    specimen.append(&note);
    left.append(&specimen);

    // ---- Installed families ----
    let right = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let installed_title = gtk::Label::new(Some("Installed on this computer"));
    installed_title.set_xalign(0.0);
    installed_title.add_css_class("cg-label");
    installed_title.add_css_class("cg-ink-muted");
    right.append(&installed_title);
    let search = gtk::SearchEntry::new();
    search.add_css_class("cs-entry");
    search.set_placeholder_text(Some("Search fonts"));
    search.set_margin_top(10);
    set_accessible_label(&search, "Search installed fonts", false);
    right.append(&search);

    let refs: Vec<&str> = families.iter().map(String::as_str).collect();
    let strings = gtk::StringList::new(&refs);
    let filter = gtk::StringFilter::new(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    filter.set_ignore_case(true);
    filter.set_match_mode(gtk::StringFilterMatchMode::Substring);
    let filtered = gtk::FilterListModel::new(Some(strings), Some(filter.clone()));
    let selection = gtk::SingleSelection::new(Some(filtered));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);

    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let l = gtk::Label::new(None);
        l.set_xalign(0.0);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        l.add_css_class("cs-font-row-label");
        item.set_child(Some(&l));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(l), Some(o)) = (
            item.child().and_downcast::<gtk::Label>(),
            item.item().and_downcast::<gtk::StringObject>(),
        ) else {
            return;
        };
        let name = o.string();
        l.set_text(&name);
        // Each family previews in itself.
        l.set_attributes(Some(&family_attrs(&name, None)));
    });
    let list = gtk::ListView::new(Some(selection.clone()), Some(factory));
    list.add_css_class("cs-font-list");
    set_accessible_label(&list, "Installed fonts", false);
    let scroller = gtk::ScrolledWindow::new();
    scroller.add_css_class("cs-font-scroller");
    scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroller.set_min_content_height(236);
    scroller.set_max_content_height(236);
    scroller.set_margin_top(space::S);
    scroller.set_vexpand(true);
    scroller.set_child(Some(&list));
    right.append(&scroller);
    let empty = wrap_label("No installed font matches.", &["cg-caption", "cg-ink-muted"]);
    empty.set_margin_top(space::XS);
    empty.set_visible(families.is_empty());
    if families.is_empty() {
        empty.set_text("fontconfig lists no other font families.");
    }
    right.append(&empty);

    columns.append(&left);
    columns.append(&right);
    p.body.append(&columns);

    let picker = Rc::new(FontPicker {
        ctx: ctx.clone(),
        cards,
        selection: selection.clone(),
        note,
        families,
        syncing: Cell::new(false),
    });
    for (f, b) in &picker.cards {
        let w = Rc::downgrade(&picker);
        let f = f.clone();
        b.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.choose(f.clone());
            }
        });
    }
    {
        let w = Rc::downgrade(&picker);
        selection.connect_selected_item_notify(move |sel| {
            let Some(p) = w.upgrade() else { return };
            if p.syncing.get() {
                return;
            }
            if let Some(o) = sel.selected_item().and_downcast::<gtk::StringObject>() {
                p.choose(fonts::UiFont::from_family(&o.string()));
            }
        });
    }
    {
        let w = Rc::downgrade(&picker);
        let filtered_model = selection.model().and_downcast::<gtk::FilterListModel>();
        search.connect_search_changed(move |e| {
            let text = e.text();
            filter.set_search(Some(text.trim()));
            let Some(p) = w.upgrade() else { return };
            let n = filtered_model.as_ref().map_or(0, |m| m.n_items());
            empty.set_visible(n == 0);
            p.sync();
        });
    }
    picker.sync();
    (p.root.upcast(), columns)
}

// ---- Mirror and camera -----------------------------------------------------------------------------

/// Bit rates offered, in Mbit/s; a value set with the Mirror page's slider is added when it is
/// not one of these.
const BIT_RATES: [u32; 9] = [2, 4, 6, 8, 12, 16, 20, 24, 32];
const VIEWS: [&str; 2] = ["This app", "A scrcpy window"];

/// The bit rates to offer when `current` is the setting.
pub fn bit_rate_choices(current: u32) -> Vec<u32> {
    let mut v = BIT_RATES.to_vec();
    if prefs::BIT_RATE_MBPS.contains(&current) && !v.contains(&current) {
        v.push(current);
        v.sort_unstable();
    }
    v
}

/// What the choices above it really give: `in_app` is what the encrypted stream asks the phone
/// for with them; scrcpy uses them as they are.
pub fn quality_note(in_app: &MirrorQuality, fps: u32, mbps: u32) -> String {
    let now = format!("In this app: up to {} px, {} fps, {} Mbit/s.", in_app.max_edge, in_app.fps, in_app.mbps);
    if in_app.fps_wanted.is_some() || in_app.mbps_wanted.is_some() {
        format!(
            "{now} Conduit's encrypted stream stops at {MAX_FPS} fps and {MAX_MBPS} Mbit/s. A scrcpy window, over USB or \
             Wireless scrcpy, uses your choice of {fps} fps and {mbps} Mbit/s."
        )
    } else if in_app.slow_link {
        format!("{now} This link carries no more right now.")
    } else {
        now
    }
}

fn mirror_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Mirror and camera", None);
    let s = ctx.settings.borrow().clone();
    let list = switch_list();
    list.set_margin_top(space::XS);
    p.body.append(&list);
    let note = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    note.set_margin_top(space::XS);
    note.set_margin_bottom(space::XS);
    p.body.append(&note);
    mirror_rows(ctx, &list, note);
    let list = switch_list();
    list.append(&stay_awake_row(ctx, s.stay_awake));
    list.append(&screen_off_row(ctx, s.turn_screen_off));
    camera_rows(ctx, &list);
    p.body.append(&list);
    p.root.upcast()
}

pub(crate) fn stay_awake_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "stay_awake", sym::BATTERY, "Stay awake", "Keep the phone awake while mirroring over USB", on, |s, v| s.stay_awake = v, |_, _| {})
}

pub(crate) fn screen_off_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "turn_screen_off", sym::DARK_MODE, "Turn phone screen off", "Mirror with the phone's own screen off", on, |s, v| s.turn_screen_off = v, |_, _| {})
}

/// What the picture is asked for and where it is shown; `note` says what that really gives.
pub(crate) fn mirror_rows(ctx: &Ctx, list: &gtk::ListBox, note: gtk::Label) {
    let preset = choice_row("mirror_quality", sym::MIRROR, "Quality", "", &Preset::USER_CHOICES.map(Preset::title));
    let fps_labels: Vec<String> = prefs::FPS_CHOICES.iter().map(|f| format!("{f} fps")).collect();
    let fps = choice_row("mirror_fps", sym::SPEED, "Frame rate", "", &refs(&fps_labels));
    let rate = choice_row("mirror_bit_rate", sym::BOLT, "Bit rate", "", &[]);
    let view = choice_row("mirror_view", sym::SCREEN, "Show the mirror in", "", &VIEWS);
    for r in [&preset, &fps, &rate, &view] {
        list.append(&r.row.row);
    }

    let rates: Rc<RefCell<Vec<u32>>> = Rc::default();
    preset.on_change(ctx, |ctx, i| {
        // A preset brings its own frame rate and bit rate, as on the Mirror page.
        if let Some(p) = Preset::USER_CHOICES.get(i).copied() {
            let (mbps, fps) = prefs::preset_values(p);
            ctx.update_settings(move |s| {
                s.mirror_preset = prefs::preset_key(p).to_owned();
                s.mirror_bit_rate_mbps = mbps;
                s.mirror_fps = fps;
            });
        }
    });
    fps.on_change(ctx, |ctx, i| {
        if let Some(f) = prefs::FPS_CHOICES.get(i).copied() {
            ctx.update_settings(move |s| s.mirror_fps = f);
        }
    });
    {
        let rates = Rc::clone(&rates);
        rate.on_change(ctx, move |ctx, i| {
            let picked = rates.borrow().get(i).copied();
            if let Some(m) = picked {
                ctx.update_settings(move |s| s.mirror_bit_rate_mbps = m);
            }
        });
    }
    view.on_change(ctx, |ctx, i| {
        ctx.update_settings(move |s| wireless_video::write_prefers_scrcpy(&mut s.extra, i == 1));
    });
    let ctx2 = ctx.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::SETTINGS | Changes::SESSION) {
            return;
        }
        let s = ctx2.settings.borrow().clone();
        let picked = prefs::preset_from_key(&s.mirror_preset);
        preset.set(Preset::USER_CHOICES.iter().position(|p| *p == picked).unwrap_or(1));
        let f = prefs::nearest_fps(s.mirror_fps);
        fps.set(prefs::FPS_CHOICES.iter().position(|x| *x == f).unwrap_or(1));
        let choices = bit_rate_choices(s.mirror_bit_rate_mbps);
        if *rates.borrow() != choices {
            let labels: Vec<String> = choices.iter().map(|m| format!("{m} Mbit/s")).collect();
            rates.replace(choices);
            rate.set_choices(&refs(&labels));
        }
        rate.set(rates.borrow().iter().position(|m| *m == s.mirror_bit_rate_mbps).unwrap_or(0));
        view.set(usize::from(wireless_video::prefers_scrcpy(&s.extra)));
        let q = match wireless_video::existing() {
            Some(v) => v.mirror_quality(),
            None => {
                let usb = !matches!(d.session.route, conduit_ffi::ActiveRoute::Wifi { .. });
                wireless_video::mirror_quality(picked, s.mirror_bit_rate_mbps, s.mirror_fps, usb, None)
            }
        };
        note.set_text(&quality_note(&q, s.mirror_fps, s.mirror_bit_rate_mbps));
    });
}

const WEBCAM_NOTE: &str = "The phone's camera as a webcam for any app";

/// The camera's rows, at the end of the mirror's, after what belongs to both.
pub(crate) fn camera_rows(ctx: &Ctx, list: &gtk::ListBox) {
    let on = meter::wanted(&ctx.settings.borrow().extra);
    list.append(&switch_row(ctx, "stream_meter", sym::SPEED, "Show stream numbers", "Frame rate, delay, bit rate and route over the picture, also in PC Mode", on, |s, v| meter::set_wanted(&mut s.extra, v), |_, _| {}));
    let view = choice_row("camera_view", sym::CAMERA, "Show the camera in", "", &VIEWS);
    list.append(&view.row.row);
    let sink = choice_row("webcam", sym::VIDEOCAM, "Webcam device", WEBCAM_NOTE, &["None"]);
    list.append(&sink.row.row);
    view.on_change(ctx, |ctx, i| {
        ctx.update_settings(move |s| prefs::write_camera_prefers_scrcpy(&mut s.extra, i == 1));
    });
    // Device paths; the first entry is "None".
    let devices: Rc<RefCell<Vec<String>>> = Rc::default();
    {
        let devices = Rc::clone(&devices);
        sink.on_change(ctx, move |ctx, i| {
            let choice = i.checked_sub(1).and_then(|i| devices.borrow().get(i).cloned());
            ctx.update_settings(move |s| s.camera_v4l2_sink = choice);
        });
    }
    let ctx2 = ctx.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::CAPS | Changes::SETTINGS) {
            return;
        }
        let s = ctx2.settings.borrow().clone();
        view.set(usize::from(prefs::camera_prefers_scrcpy(&s.extra)));
        let Some(caps) = &d.caps else { return };
        let (list, at) = webcam_choices(
            caps.v4l2loopback_devices.iter().map(|p| p.display().to_string()).collect(),
            s.camera_v4l2_sink.as_deref(),
        );
        let mut labels = vec!["None"];
        labels.extend(list.iter().map(String::as_str));
        sink.set_choices(&labels);
        sink.set(at);
        sink.dropdown.set_sensitive(!list.is_empty());
        sink.row.set_subtitle(if caps.v4l2loopback_devices.is_empty() {
            "Needs a v4l2loopback device: install v4l2loopback-dkms and load the module"
        } else {
            WEBCAM_NOTE
        });
        devices.replace(list);
    });
}

/// The webcam devices to offer and which entry is chosen (0 = none). A chosen device that is not
/// there now stays in the list, so opening Settings does not hide what is set.
pub fn webcam_choices(mut found: Vec<String>, chosen: Option<&str>) -> (Vec<String>, usize) {
    let Some(c) = chosen else { return (found, 0) };
    if !found.iter().any(|f| f == c) {
        found.push(c.to_owned());
    }
    let at = found.iter().position(|f| f == c).map_or(0, |i| i + 1);
    (found, at)
}

// ---- PC Mode -----------------------------------------------------------------------------------------

/// Fixed resolutions next to "Match screen": width, height and the density that suits them (the
/// same as on the PC Mode page).
const FIXED: [(u32, u32, u32); 4] = [(1280, 800, 120), (1920, 1080, 140), (2560, 1440, 180), (3840, 2160, 240)];
const DENSITIES: [DesktopDensity; 3] = [DesktopDensity::Compact, DesktopDensity::Standard, DesktopDensity::Large];
const STYLES: [DesktopWindowStyle; 2] = [DesktopWindowStyle::FullScreen, DesktopWindowStyle::Windowed];
const CLICKS: [PcModeRightClick; 2] = [PcModeRightClick::ContextMenu, PcModeRightClick::Back];

/// Labels for the resolution menu and the chosen entry. A size that is not one of [`FIXED`]
/// (set by hand) gets its own entry at the end.
pub fn resolution_choices(r: Resolution) -> (Vec<String>, usize) {
    let mut labels = vec!["Match screen".to_owned()];
    labels.extend(FIXED.iter().map(|(w, h, _)| format!("{w} × {h}")));
    match r {
        Resolution::MatchScreen => (labels, 0),
        Resolution::Fixed { width, height, .. } => match FIXED.iter().position(|(w, h, _)| (*w, *h) == (width, height)) {
            Some(i) => (labels, i + 1),
            None => {
                labels.push(format!("{width} × {height}"));
                let at = labels.len() - 1;
                (labels, at)
            }
        },
    }
}

/// Why "Match screen" would be better than the chosen size.
pub fn oversize_note(o: &Oversize) -> String {
    format!(
        "{} × {} is more than this screen can show ({} × {}). It looks no sharper and costs {:.1} times the work.",
        o.width, o.height, o.available_width, o.available_height, o.pixel_ratio
    )
}

fn pc_mode_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("PC Mode", None);

    let offer = gtk::Box::new(gtk::Orientation::Horizontal, space::M);
    offer.add_css_class("cs-offer");
    let offer_text = wrap_label("", &["cg-label", "cg-ink"]);
    offer_text.set_hexpand(true);
    offer_text.set_valign(gtk::Align::Center);
    let use_screen = chip("Match screen", true);
    use_screen.set_valign(gtk::Align::Center);
    offer.append(&offer_text);
    offer.append(&use_screen);
    offer.set_margin_top(space::XS);
    p.body.append(&offer);

    let list = switch_list();
    list.set_margin_top(space::XS);
    p.body.append(&list);
    let note = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    note.set_margin_top(space::XS);
    p.body.append(&note);
    pc_mode_rows(ctx, &list, &list, PcOffer { root: offer.upcast(), text: offer_text, button: use_screen }, note);
    p.root.upcast()
}

/// The offer to match the screen, shown while the chosen size is more than it can show.
pub(crate) struct PcOffer {
    pub root: gtk::Widget,
    pub text: gtk::Label,
    pub button: gtk::Button,
}

/// PC Mode's settings: the desktop's size and place in `list`, what it does in `more`.
pub(crate) fn pc_mode_rows(ctx: &Ctx, list: &gtk::ListBox, more: &gtk::ListBox, offer: PcOffer, note: gtk::Label) {
    let sc = crate::scrcpy_ui::get(ctx);
    let PcOffer { root: offer, text: offer_text, button: use_screen } = offer;
    let res = choice_row("pc_resolution", sym::DESKTOP, "Resolution", "", &[]);
    let density = choice_row("pc_density", sym::APPS, "Text and window size", "", &["Compact", "Standard", "Large"]);
    let style = choice_row("pc_style", sym::SCREEN, "Window", "", &["Full screen", "Windowed"]);
    let monitor = choice_row("pc_monitor", sym::DEVICES, "Monitor", "", &[]);
    for r in [&res, &density, &style, &monitor] {
        list.append(&r.row.row);
    }
    let (audio_row, audio) = plain_switch_row("pc_audio", sym::MUSIC, "Play sound here", "Off keeps it on the phone", true);
    let (move_row, move_apps) = plain_switch_row("pc_move_apps", sym::PHONE, "Keep apps when it ends", "They move to the phone's screen instead of closing", false);
    more.append(&audio_row.row);
    more.append(&move_row.row);
    let click = choice_row("pc_right_click", sym::MORE, "Right click", "", &CLICKS.map(PcModeRightClick::title));
    more.append(&click.row.row);

    // Every control edits the settings as they are at that moment.
    let edit = {
        let weak = Rc::downgrade(&sc);
        move |f: &dyn Fn(&mut PcModeSettings)| {
            if let Some(s) = weak.upgrade() {
                let mut v = s.pcmode.settings();
                f(&mut v);
                s.pcmode.set_settings(v);
            }
        }
    };
    let connectors: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    res.on_change(ctx, {
        let edit = edit.clone();
        move |_, i| match i.checked_sub(1) {
            None => edit(&|v| v.resolution = Resolution::MatchScreen),
            Some(i) => {
                if let Some((width, height, dpi)) = FIXED.get(i).copied() {
                    edit(&|v| v.resolution = Resolution::Fixed { width, height, dpi });
                }
            }
        }
    });
    density.on_change(ctx, {
        let edit = edit.clone();
        move |_, i| {
            if let Some(d) = DENSITIES.get(i).copied() {
                edit(&|v| v.density = d);
            }
        }
    });
    style.on_change(ctx, {
        let edit = edit.clone();
        move |_, i| {
            if let Some(s) = STYLES.get(i).copied() {
                edit(&|v| v.style = s);
            }
        }
    });
    click.on_change(ctx, {
        let edit = edit.clone();
        move |_, i| {
            if let Some(c) = CLICKS.get(i).copied() {
                edit(&|v| v.right_click = c);
            }
        }
    });
    monitor.on_change(ctx, {
        let (edit, connectors) = (edit.clone(), Rc::clone(&connectors));
        move |_, i| {
            let picked = connectors.borrow().get(i).cloned();
            if let Some(c) = picked {
                edit(&|v| v.monitor.clone_from(&c));
            }
        }
    });
    audio.connect_active_notify({
        let edit = edit.clone();
        move |s| edit(&|v| v.audio_enabled = s.is_active())
    });
    move_apps.connect_active_notify(move |s| edit(&|v| v.move_apps_to_phone_on_close = s.is_active()));
    use_screen.connect_clicked({
        let weak = Rc::downgrade(&sc);
        move |_| {
            if let Some(s) = weak.upgrade() {
                s.pcmode.match_screen();
            }
        }
    });

    let update: Rc<dyn Fn()> = {
        let weak = Rc::downgrade(&sc);
        Rc::new(move || {
            let Some(s) = weak.upgrade() else { return };
            let v = s.pcmode.settings();
            let (labels, at) = resolution_choices(v.resolution);
            res.set_choices(&refs(&labels));
            res.set(at);
            density.set(DENSITIES.iter().position(|d| *d == v.density).unwrap_or(1));
            // A fixed size brings its own density.
            density.dropdown.set_sensitive(v.resolution == Resolution::MatchScreen);
            density.row.set_subtitle(if v.resolution == Resolution::MatchScreen { "" } else { "Set by the resolution" });
            style.set(STYLES.iter().position(|x| *x == v.style).unwrap_or(0));
            click.set(CLICKS.iter().position(|x| *x == v.right_click).unwrap_or(0));
            let found = pcmode::monitors();
            let mut names = vec!["Current".to_owned()];
            let mut ids = vec![None];
            for m in found.iter().filter(|m| m.connector.is_some()) {
                names.push(m.label.clone());
                ids.push(m.connector.clone());
            }
            if v.monitor.is_some() && !ids.contains(&v.monitor) {
                names.push(format!("{} (not connected)", v.monitor.as_deref().unwrap_or_default()));
                ids.push(v.monitor.clone());
            }
            monitor.set_choices(&refs(&names));
            monitor.set(ids.iter().position(|c| *c == v.monitor).unwrap_or(0));
            monitor.row.row.set_visible(ids.len() > 2);
            connectors.replace(ids);
            audio.set_active(v.audio_enabled);
            move_apps.set_active(v.move_apps_to_phone_on_close);
            let over = s.pcmode.oversize();
            offer.set_visible(over.is_some());
            if let Some(o) = over {
                offer_text.set_text(&oversize_note(&o));
            }
            note.set_text(if s.pcmode.is_active() { "Changes apply the next time PC Mode starts." } else { "" });
            note.set_visible(s.pcmode.is_active());
        })
    };
    update();
    {
        let update = Rc::clone(&update);
        sc.changed.add(move || update());
    }
    // Monitors come and go while the page is closed.
    list.connect_map(move |_| update());
}

// ---- Startup ------------------------------------------------------------------------------------

fn startup_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Startup", None);
    let list = switch_list();
    list.set_margin_top(space::XS);
    startup_rows(ctx, &list);
    p.body.append(&list);
    p.root.upcast()
}

pub(crate) fn startup_rows(ctx: &Ctx, list: &gtk::ListBox) {
    let s = ctx.settings.borrow().clone();
    let (hidden_row, hidden) = plain_switch_row("start_hidden", sym::DARK_MODE, "Start in the background", "", s.start_hidden);
    {
        let ctx = ctx.clone();
        hidden.connect_active_notify(move |r| {
            let v = r.is_active();
            ctx.update_settings(|s| s.start_hidden = v);
        });
    }
    list.append(&hidden_row.row);

    let (auto_row, auto) = plain_switch_row("autostart", sym::BOLT, "Start at login", "Adds Conduit to your desktop's autostart (XDG autostart)", s.autostart);
    {
        let ctx = ctx.clone();
        let reverting = Rc::new(Cell::new(false));
        auto.connect_active_notify(move |r| {
            if reverting.get() {
                return;
            }
            let on = r.is_active();
            let row = r.clone();
            let ctx2 = ctx.clone();
            let reverting = Rc::clone(&reverting);
            ctx.hub.spawn_blocking(
                move || set_autostart(on),
                move |res: std::io::Result<()>| match res {
                    Ok(()) => ctx2.update_settings(|s| s.autostart = on),
                    Err(e) => {
                        log::warn!("autostart not changed: {:?}", e.kind());
                        ctx2.toast("Couldn't change the autostart entry");
                        reverting.set(true);
                        row.set_active(!on);
                        reverting.set(false);
                    }
                },
            );
        });
    }
    list.append(&auto_row.row);

    let subtitle = hidden_row.subtitle.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::CAPS) {
            return;
        }
        subtitle.set_visible(true);
        subtitle.set_text(if d.tray_active {
            "Opens to the tray icon; click it to show the window"
        } else {
            "Needs a tray host (for example waybar's tray, KDE, or GNOME with AppIndicator). Without one Conduit \
             always opens its window"
        });
    });
}

/// `$XDG_CONFIG_HOME/autostart/io.conduit.Conduit.desktop` (or `~/.config/...`).
pub fn autostart_path(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let base = match xdg_config_home.filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(p) => p,
        None => PathBuf::from(home.filter(|h| !h.is_empty())?).join(".config"),
    };
    Some(base.join("autostart").join("io.conduit.Conduit.desktop"))
}

/// Quotes an `Exec=` argument per the Desktop Entry spec.
pub fn desktop_exec_quote(arg: &str) -> String {
    let needs = arg.chars().any(|c| matches!(c, ' ' | '\t' | '"' | '\'' | '\\' | '>' | '<' | '~' | '|' | '&' | ';' | '$' | '*' | '?' | '#' | '(' | ')' | '`' | '%'));
    if !needs {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The autostart entry for `exe`.
pub fn autostart_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Conduit\nComment=Your phone, on this computer\nExec={} --hidden\n\
         Icon=io.conduit.Conduit\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        desktop_exec_quote(exe)
    )
}

/// The AppImage this runs from. What it holds is mounted at another place every time, so only the file
/// itself can be started at login.
fn appimage_file(var: Option<std::ffi::OsString>) -> Option<std::path::PathBuf> {
    var.map(std::path::PathBuf::from).filter(|p| p.is_absolute() && p.is_file())
}

fn set_autostart(on: bool) -> std::io::Result<()> {
    let path = autostart_path(std::env::var_os("XDG_CONFIG_HOME"), std::env::var_os("HOME"))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no config dir"))?;
    if !on {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = match appimage_file(std::env::var_os("APPIMAGE")) {
        Some(file) => file,
        None => std::env::current_exe()?,
    };
    let exe = exe.to_str().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "non-UTF-8 path"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, autostart_entry(exe))
}

/// Every release of the AppImage has another file name. Started from a newer one, "Start at login" follows it.
/// An entry of an installed Conduit stays as it is.
pub fn refresh_autostart() {
    let Some(file) = appimage_file(std::env::var_os("APPIMAGE")) else { return };
    let Some(path) = autostart_path(std::env::var_os("XDG_CONFIG_HOME"), std::env::var_os("HOME")) else { return };
    let Ok(old) = std::fs::read_to_string(&path) else { return };
    if !file.to_str().is_some_and(|f| follows_appimage(&old, f)) {
        return;
    }
    if let Err(e) = set_autostart(true) {
        log::warn!("autostart not updated: {:?}", e.kind());
    }
}

/// Whether this autostart entry starts another AppImage than `file`.
fn follows_appimage(entry: &str, file: &str) -> bool {
    entry != autostart_entry(file) && entry.lines().any(|l| l.starts_with("Exec=") && l.contains(".AppImage"))
}

// ---- Local tools ------------------------------------------------------------------------------------

fn tools_panel(ctx: &Ctx) -> gtk::Widget {
    let p = panel("Local tools", Some("Leave a path empty to find the tool on PATH. A new adb path applies to new actions and the next start."));
    let fields = gtk::Box::new(gtk::Orientation::Vertical, space::XS);
    tool_fields(ctx, &fields);
    p.body.append(&fields);
    p.root.upcast()
}

/// Where adb and scrcpy are, one field each.
pub(crate) fn tool_fields(ctx: &Ctx, fields: &gtk::Box) {
    let s = ctx.settings.borrow().clone();
    let adb = path_field("adb", s.adb_path.as_deref());
    {
        let ctx = ctx.clone();
        adb.on_apply(move |v| {
            ctx.update_settings(|s| s.adb_path = v);
            // The running client keeps its adb; the new path applies to new actions and the next start.
            session::locate_adb(&ctx, || {});
        });
    }
    let scrcpy = path_field("scrcpy", s.scrcpy_path.as_deref());
    {
        let ctx = ctx.clone();
        scrcpy.on_apply(move |v| ctx.update_settings(|s| s.scrcpy_path = v));
    }
    fields.append(&adb.root);
    fields.append(&scrcpy.root);

    let adb_in_use = adb.in_use.clone();
    let scrcpy_in_use = scrcpy.in_use.clone();
    let ctx2 = ctx.clone();
    ctx.state.listen(move |_d: &StateData, ch: Changes| {
        if !ch.contains(Changes::CAPS | Changes::SETTINGS) {
            return;
        }
        let adb = ctx2.adb().map(|a| a.path().as_path().display().to_string());
        let scrcpy = ctx2.scrcpy_program().map(|p| p.display().to_string());
        adb_in_use.set_text(&match adb {
            Some(p) => format!("In use: {p}"),
            None => "Not found. Install android-tools (Arch, Fedora) or adb (Debian, Ubuntu).".to_owned(),
        });
        scrcpy_in_use.set_text(&match scrcpy {
            Some(p) => format!("In use: {p}"),
            None => "Not found. App windows and the camera need it.".to_owned(),
        });
    });
}

/// A labelled path entry with an Apply chip (Enter applies too) and the path in use. The chip
/// wakes up only when the text differs from the saved value.
struct PathField {
    root: gtk::Box,
    entry: gtk::Entry,
    apply: gtk::Button,
    in_use: gtk::Label,
    saved: Rc<RefCell<String>>,
}

impl PathField {
    fn on_apply(&self, f: impl Fn(Option<String>) + 'static) {
        let f: Rc<dyn Fn(Option<String>)> = Rc::new(f);
        let commit = {
            let entry = self.entry.clone();
            let apply = self.apply.clone();
            let saved = Rc::clone(&self.saved);
            move || {
                let text = entry.text().trim().to_owned();
                saved.replace(text.clone());
                apply.set_sensitive(false);
                f(Some(text).filter(|s| !s.is_empty()));
            }
        };
        let commit = Rc::new(commit);
        {
            let commit = Rc::clone(&commit);
            self.entry.connect_activate(move |_| commit());
        }
        self.apply.connect_clicked(move |_| commit());
    }
}

fn path_field(tool: &str, value: Option<&str>) -> PathField {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let new = mac::enabled();
    let label = gtk::Label::new(Some(&if new { tool.to_owned() } else { format!("{tool} path") }));
    label.set_xalign(0.0);
    for c in if new { ["mac-text", "mac-text"] } else { ["cg-label", "cg-ink-muted"] } {
        label.add_css_class(c);
    }
    label.set_margin_top(if new { 0 } else { space::S });
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(8);
    let entry = gtk::Entry::new();
    entry.set_hexpand(true);
    entry.add_css_class(if new { "mac-field" } else { "cs-entry" });
    entry.set_text(value.unwrap_or(""));
    entry.set_placeholder_text(Some("Found on PATH"));
    set_accessible_label(&entry, &format!("{tool} path"), false);
    let apply = small_button("Apply", true);
    apply.set_sensitive(false);
    set_accessible_label(&apply, &format!("Apply the {tool} path"), false);
    line.append(&entry);
    line.append(&apply);
    let in_use = wrap_label("", if new { &["mac-small"] } else { &["cg-caption", "cg-ink-muted", "cs-path"] });
    in_use.set_selectable(true);
    in_use.set_margin_top(8);
    root.append(&label);
    root.append(&line);
    root.append(&in_use);
    let saved = Rc::new(RefCell::new(value.unwrap_or("").to_owned()));
    {
        let apply = apply.clone();
        let saved = Rc::clone(&saved);
        entry.connect_changed(move |e| apply.set_sensitive(e.text().trim() != saved.borrow().as_str()));
    }
    PathField { root, entry, apply, in_use, saved }
}

// ---- Privacy, shortcuts fallback, about -------------------------------------------------------------

/// The privacy statement, set on the backdrop under the hero (not a card: it is a promise, not
/// a control).
fn privacy_note() -> gtk::Box {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.set_margin_top(space::XXL + 8);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let tile = icon_tile(sym::SHIELD, true);
    head.append(&tile);
    let title = wrap_label("Private by design", &["cg-section-title", "cg-ink-strong"]);
    title.set_valign(gtk::Align::Center);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    head.append(&title);
    col.append(&head);
    let body = wrap_label(
        "Conduit talks only to your paired phone, over USB or an encrypted, paired Wi-Fi link. No account, no \
         server, no telemetry. Notification text, codes and clipboard contents are shown here and never written \
         to logs or disk.",
        &["cg-body", "cg-ink-muted"],
    );
    body.set_max_width_chars(58);
    body.set_margin_top(space::S);
    col.append(&body);
    col
}

fn shortcuts_unavailable() -> gtk::Widget {
    let p = panel("Keyboard shortcuts", None);
    let l = wrap_label(
        "Shortcuts could not be loaded, so they can't be edited in this session. Restart Conduit to try again.",
        &["cg-body", "cg-ink-muted"],
    );
    l.set_margin_top(space::S);
    p.body.append(&l);
    p.root.upcast()
}

fn about_footer() -> gtk::Widget {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
    b.set_margin_top(space::XXL);
    b.set_halign(gtk::Align::Center);
    let name = gtk::Label::new(Some(&format!("Conduit {}", env!("CARGO_PKG_VERSION"))));
    name.add_css_class("cg-row-title");
    name.add_css_class("cg-ink-strong");
    let line = wrap_label("Local continuity suite · Zero accounts · Zero telemetry", &["cg-caption", "cg-ink-muted"]);
    line.set_justify(gtk::Justification::Center);
    line.set_xalign(0.5);
    b.append(&name);
    b.append(&line);
    b.upcast()
}

// ---- Local Lens building blocks ---------------------------------------------------------------------
// Shared with the theme studio and the shortcut editor (`pub(crate)`), styled by [`ensure_css`].

/// Settings-only styles on top of the design system's `cg-*` classes (named colours only).
const CSS: &str = r#"
.cs-row { min-height: 44px; padding: 10px 10px; }
.cs-row .cs-subtitle { margin-top: 2px; }
.cs-divider { min-height: 1px; background-color: alpha(@cg_ink, 0.09); }
.cs-fact-key { min-width: 104px; }
.cs-path { font-family: "Google Sans Code", monospace; font-size: 13px; }
.cs-status {
  min-height: 30px;
  padding: 0 12px 0 10px;
  border-radius: 999px;
  background-color: @cg_tile;
  color: @cg_ink_muted;
  font-size: 13px;
  font-weight: 600;
}
.cs-status.cs-ok { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
.cs-status.cs-attention { background-color: alpha(@cg_error, 0.14); color: @cg_error; }
button.cs-cap, box.cs-cap {
  min-height: 32px;
  padding: 0 14px 0 12px;
  border-radius: 999px;
  background-color: alpha(@cg_ink, 0.07);
  background-image: none;
  border: none;
  box-shadow: inset 0 1px alpha(white, 0.10), inset 0 0 0 1px alpha(@cg_ink, 0.06);
  color: @cg_ink;
  font-size: 13px;
  font-weight: 600;
}
button.cs-cap:hover { background-color: alpha(@cg_ink, 0.12); }
button.cs-cap:active { background-color: alpha(@cg_ink, 0.16); }
button.cs-cap:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
.cs-cap-dot { min-width: 6px; min-height: 6px; border-radius: 999px; background-color: @cg_lens_accent; }
.cs-cap-dot.cs-attention { background-color: @cg_error; }
list.cg-glass-list > row:focus-visible .cg-icon-tile.cs-attention { box-shadow: inset 0 0 0 2px @cg_error; }
.cs-status.cs-unknown { padding: 0 12px; }
.cg-icon-tile.cs-attention { background-color: alpha(@cg_error, 0.14); color: @cg_error; }
button.cg-action.cs-danger { color: @cg_error; }
dropdown.cs-dropdown > button, button.cs-keycap {
  min-height: 40px;
  padding: 0 12px 0 14px;
  border-radius: 14px;
  background-color: @cg_tile;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px alpha(white, 0.06);
  color: @cg_ink;
  font-weight: 500;
}
dropdown.cs-dropdown > button:hover, button.cs-keycap:hover { background-color: alpha(@cg_ink, 0.11); }
button.cs-keycap { padding: 0 6px; background-color: transparent; box-shadow: none; }
button.cs-keycap:hover { background-color: alpha(@cg_ink, 0.06); }
button.cs-keycap .keycap {
  min-width: 18px;
  min-height: 26px;
  padding: 0 8px;
  margin: 0;
  border: none;
  border-radius: 8px;
  background-color: @cg_tile;
  box-shadow: inset 0 1px alpha(white, 0.08), 0 1px 0 alpha(black, 0.25);
  color: @cg_ink_strong;
  font-family: "Google Sans Code", monospace;
  font-size: 12.5px;
  font-weight: 500;
}
button.cs-keycap shortcut > label:not(.keycap), button.cs-keycap shortcuts-shortcut label { color: @cg_ink_faint; }
button.cs-keycap.cs-recording { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; box-shadow: inset 0 0 0 1px @cg_accent_line; }
entry.cs-entry, searchentry.cs-entry {
  min-height: 42px;
  padding: 0 14px;
  border-radius: 14px;
  background-color: @cg_tile;
  box-shadow: inset 0 1px 2px alpha(black, 0.18);
  border: none;
  color: @cg_ink;
}
entry.cs-entry:focus-within, searchentry.cs-entry:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
button.cs-swatch {
  min-width: 52px;
  min-height: 52px;
  padding: 4px;
  border-radius: 999px;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
}
button.cs-swatch:hover { background-color: alpha(@cg_ink, 0.08); }
button.cs-swatch.cs-selected { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
button.cs-disclosure {
  min-height: 56px;
  padding: 6px 10px;
  border-radius: 18px;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_ink;
}
button.cs-disclosure:hover { background-color: alpha(@cg_ink, 0.05); }
list.cs-theme-list > row { min-height: 44px; }
list.cs-theme-list > row.cs-selected { background-color: @cg_accent_soft; }
.cs-warn-text { color: @cg_error; }
/* It has the focus when the page opens: a thin line, not a full ring. */
entry.cs-entry.cs-find { border-radius: 999px; }
entry.cs-entry.cs-find:focus-within { box-shadow: inset 0 0 0 1px alpha(@cg_ink, 0.22); }
.cs-offer { padding: 12px 12px 12px 16px; border-radius: 18px; background-color: @cg_accent_soft; }
list.cs-results { background: none; }
list.cs-results > row { min-height: 40px; padding: 6px 12px; border-radius: 12px; }
list.cs-results > row:hover { background-color: alpha(@cg_ink, 0.07); }
list.cs-results > row:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
/* Just looked for: marked for a moment. */
.cs-found { outline: 2px solid @cg_lens_accent; outline-offset: -2px; border-radius: 20px; }
button.cs-swatch:focus-visible, button.cs-disclosure:focus-visible, button.cs-keycap:focus-visible,
dropdown.cs-dropdown > button:focus-visible {
  outline: 2px solid @cg_lens_accent;
  outline-offset: 2px;
}
"#;

/// Installs the Settings stylesheet once per process (main thread).
pub(crate) fn ensure_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(Cell::get) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
    DONE.with(|d| d.set(true));
}

/// A left-aligned wrapping label.
pub(crate) fn wrap_label(s: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_natural_wrap_mode(gtk::NaturalWrapMode::Word);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A glass panel: title, quiet meta, a trailing slot and an optional one-line blurb; content
/// goes into `body`.
pub(crate) struct Panel {
    pub root: GlassSurface,
    pub body: gtk::Box,
    pub meta: gtk::Label,
    pub trailing: gtk::Box,
}

pub(crate) fn panel(title: &str, blurb: Option<&str>) -> Panel {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.set_size_request(-1, 44);
    let t = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .accessible_role(gtk::AccessibleRole::Heading)
        .valign(gtk::Align::Center)
        .build();
    t.add_css_class("cg-section-title");
    t.add_css_class("cg-ink-strong");
    let meta = gtk::Label::new(None);
    meta.add_css_class("cg-section-meta");
    meta.set_valign(gtk::Align::Center);
    meta.set_margin_top(2);
    meta.set_ellipsize(gtk::pango::EllipsizeMode::End);
    meta.set_visible(false);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    trailing.set_valign(gtk::Align::Center);
    head.append(&t);
    head.append(&meta);
    head.append(&spacer);
    head.append(&trailing);
    col.append(&head);
    if let Some(b) = blurb {
        let l = wrap_label(b, &["cg-caption", "cg-ink-muted"]);
        l.set_margin_top(2);
        col.append(&l);
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&body);
    let root = GlassSurface::with_child(&col);
    root.set_variant(GlassVariant::Tinted);
    root.set_radius(shape::XL);
    root.set_padding(18, 24, 22, 24);
    Panel { root, body, meta, trailing }
}

/// A 40 px icon tile with a centred symbol; `accent` gives the tonal accent.
pub(crate) fn icon_tile(symbol: &str, accent: bool) -> gtk::Box {
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    if accent {
        tile.add_css_class("cg-accent");
    }
    tile.set_size_request(40, 40);
    tile.set_valign(gtk::Align::Center);
    let ic = crate::design::icon(symbol, 19, false);
    tile.append(&ic);
    centre_in_tile(&tile, &ic);
    tile
}

/// A settings row on a glass list: icon tile, title, wrapping subtitle, trailing control.
pub(crate) struct SettingRow {
    pub row: gtk::ListBoxRow,
    pub tile: Option<gtk::Box>,
    pub title: gtk::Label,
    pub subtitle: gtk::Label,
    trailing: gtk::Box,
}

impl SettingRow {
    /// The symbol is only drawn in the old look.
    pub(crate) fn new(symbol: Option<&str>, title: &str, subtitle: &str) -> SettingRow {
        if mac::enabled() {
            let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let r = mac::Row::new(title).subtitle(subtitle).wrap().trailing(&trailing);
            return SettingRow { row: r.root, tile: None, title: r.title, subtitle: r.subtitle, trailing };
        }
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        line.add_css_class("cs-row");
        let tile = symbol.map(|s| {
            let t = icon_tile(s, false);
            line.append(&t);
            t
        });
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let t = wrap_label(title, &["cg-row-title", "cg-ink-strong"]);
        let s = wrap_label(subtitle, &["cg-caption", "cg-ink-muted", "cs-subtitle"]);
        s.set_visible(!subtitle.is_empty());
        col.append(&t);
        col.append(&s);
        line.append(&col);
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        trailing.set_valign(gtk::Align::Center);
        line.append(&trailing);
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&line));
        SettingRow { row, tile, title: t, subtitle: s, trailing }
    }

    pub(crate) fn set_trailing(&self, w: &impl IsA<gtk::Widget>) {
        while let Some(c) = self.trailing.first_child() {
            self.trailing.remove(&c);
        }
        self.trailing.append(w);
    }

    pub(crate) fn append_trailing(&self, w: &impl IsA<gtk::Widget>) {
        self.trailing.append(w);
    }

    pub(crate) fn set_title(&self, s: &str) {
        self.title.set_text(s);
        set_accessible_label(&self.row, s, false);
    }

    pub(crate) fn tile_class(&self, class: &str) {
        if let Some(t) = &self.tile {
            t.add_css_class(class);
        }
    }

    /// Sets the subtitle and hides it when empty.
    pub(crate) fn set_subtitle(&self, s: &str) {
        self.subtitle.set_text(s);
        self.subtitle.set_visible(!s.is_empty());
    }
}

fn refs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// A row with a menu of choices at its end.
pub(crate) struct ChoiceRow {
    pub row: SettingRow,
    dropdown: gtk::DropDown,
    syncing: Rc<Cell<bool>>,
}

/// How Home shows Now Playing.
pub(crate) fn home_player_row(ctx: &Ctx) -> SettingRow {
    use crate::ui::now_playing::Style;
    let r = choice_row("home_player", sym::MUSIC, "Now Playing on Home", "The tall card needs a wide window.", &Style::ALL.map(Style::title));
    r.set(Style::ALL.iter().position(|s| *s == Style::get(ctx)).unwrap_or(0));
    r.on_change(ctx, |ctx, i| {
        if let Some(s) = Style::ALL.get(i) {
            s.set(ctx);
        }
    });
    r.row
}

pub(crate) fn choice_row(id: &str, symbol: &str, title: &str, subtitle: &str, choices: &[&str]) -> ChoiceRow {
    let row = SettingRow::new(Some(symbol), title, subtitle);
    row.row.set_widget_name(id);
    row.row.set_activatable(false);
    row.row.set_focusable(false);
    let dropdown = gtk::DropDown::from_strings(choices);
    dropdown.add_css_class(if mac::enabled() { "ms-choice" } else { "cs-dropdown" });
    dropdown.set_valign(gtk::Align::Center);
    set_accessible_label(&dropdown, title, false);
    row.set_trailing(&dropdown);
    ChoiceRow { row, dropdown, syncing: Rc::default() }
}

impl ChoiceRow {
    /// Calls `f` with the picked entry; not for [`set`](Self::set).
    fn on_change(&self, ctx: &Ctx, f: impl Fn(&Ctx, usize) + 'static) {
        let (ctx, syncing) = (ctx.clone(), Rc::clone(&self.syncing));
        self.dropdown.connect_selected_notify(move |d| {
            if !syncing.get() && d.selected() != gtk::INVALID_LIST_POSITION {
                f(&ctx, d.selected() as usize);
            }
        });
    }

    fn set(&self, i: usize) {
        if self.dropdown.selected() as usize != i {
            let was = self.syncing.replace(true);
            self.dropdown.set_selected(i as u32);
            self.syncing.set(was);
        }
    }

    /// Replaces the entries when they differ.
    fn set_choices(&self, choices: &[&str]) {
        let same = self.dropdown.model().and_downcast::<gtk::StringList>().is_some_and(|m| {
            m.n_items() as usize == choices.len()
                && choices.iter().enumerate().all(|(i, c)| m.string(i as u32).is_some_and(|s| s == *c))
        });
        if !same {
            let was = self.syncing.replace(true);
            self.dropdown.set_model(Some(&gtk::StringList::new(choices)));
            self.syncing.set(was);
        }
    }
}

/// Status of a reported or detected thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Health {
    Ok,
    Attention,
    Unknown,
}

/// A non-interactive status chip (symbol + word).
pub(crate) struct StatusChip {
    pub root: gtk::Box,
    icon: gtk::Widget,
    label: gtk::Label,
}

impl StatusChip {
    pub(crate) fn new() -> StatusChip {
        if mac::enabled() {
            let root = gtk::Box::new(gtk::Orientation::Horizontal, 7);
            root.set_valign(gtk::Align::Center);
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("mac-dot");
            dot.set_valign(gtk::Align::Center);
            let label = mac::small("");
            root.append(&dot);
            root.append(&label);
            return StatusChip { root, icon: dot.upcast(), label };
        }
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        root.add_css_class("cs-status");
        root.set_valign(gtk::Align::Center);
        root.set_halign(gtk::Align::Start);
        let icon = crate::design::icon(sym::CHECK, 16, false);
        icon.set_valign(gtk::Align::Center);
        let label = gtk::Label::new(None);
        label.set_valign(gtk::Align::Center);
        root.append(&icon);
        root.append(&label);
        StatusChip { root, icon, label }
    }

    pub(crate) fn set(&self, text: &str, h: Health) {
        self.label.set_text(text);
        if mac::enabled() {
            for (c, on) in [("live", h == Health::Ok), ("bad", h == Health::Attention)] {
                if on {
                    self.icon.add_css_class(c);
                } else {
                    self.icon.remove_css_class(c);
                }
            }
            self.icon.set_visible(h != Health::Unknown);
            return;
        }
        for c in ["cs-ok", "cs-attention", "cs-unknown"] {
            self.root.remove_css_class(c);
        }
        match h {
            Health::Ok => {
                self.root.add_css_class("cs-ok");
                crate::design::icon::set_symbol(&self.icon, sym::CHECK);
                self.icon.set_visible(true);
            }
            Health::Attention => {
                self.root.add_css_class("cs-attention");
                crate::design::icon::set_symbol(&self.icon, sym::INFO);
                self.icon.set_visible(true);
            }
            Health::Unknown => {
                self.root.add_css_class("cs-unknown");
                self.icon.set_visible(false);
            }
        }
    }
}

/// Two-column key/value facts.
pub(crate) struct Facts {
    pub root: gtk::Grid,
    rows: Cell<i32>,
}

impl Facts {
    pub(crate) fn new() -> Facts {
        let root = gtk::Grid::new();
        root.set_column_spacing(space::M as u32);
        root.set_row_spacing(space::S as u32);
        Facts { root, rows: Cell::new(0) }
    }

    /// Adds a fact row; returns the value label.
    pub(crate) fn add(&self, key: &str) -> gtk::Label {
        let k = gtk::Label::new(Some(key));
        k.set_xalign(0.0);
        k.set_yalign(0.0);
        k.set_valign(gtk::Align::Start);
        k.add_css_class("cg-caption");
        k.add_css_class("cg-ink-muted");
        k.add_css_class("cs-fact-key");
        k.set_margin_top(2);
        let v = wrap_label("", &["cg-body", "cg-ink"]);
        v.set_hexpand(true);
        let r = self.rows.get();
        self.root.attach(&k, 0, r, 1, 1);
        self.root.attach(&v, 1, r, 1, 1);
        self.rows.set(r + 1);
        v
    }
}

/// A 1 px hairline with `gap` above and below.
pub(crate) fn divider(gap: i32) -> gtk::Box {
    let d = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    d.add_css_class("cs-divider");
    d.set_margin_top(gap);
    d
}

/// A ring gauge (0..1, `None` = empty track) in the accent.
fn ring_gauge(value: Rc<Cell<Option<f64>>>, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    a.add_css_class("cg-battery-ring");
    a.set_accessible_role(gtk::AccessibleRole::Presentation);
    a.set_draw_func(move |a, cr, w, h| {
        let c = a.color();
        let (r, g, b) = (f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()));
        let stroke = 6.0;
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let rad = cx.min(cy) - stroke;
        cr.set_line_width(stroke);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        let dark = adw::StyleManager::default().is_dark();
        let track = if dark { (1.0, 1.0, 1.0, 0.10) } else { (0.0, 0.0, 0.0, 0.08) };
        cr.set_source_rgba(track.0, track.1, track.2, track.3);
        cr.arc(cx, cy, rad, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        if let Some(v) = value.get().filter(|v| *v > 0.0) {
            let start = -std::f64::consts::FRAC_PI_2;
            cr.set_source_rgba(r, g, b, 1.0);
            cr.arc(cx, cy, rad, start, start + v.clamp(0.0, 1.0) * std::f64::consts::TAU);
            let _ = cr.stroke();
        }
    });
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_path_prefers_absolute_xdg() {
        assert_eq!(
            autostart_path(Some("/x/cfg".into()), Some("/home/u".into())),
            Some(PathBuf::from("/x/cfg/autostart/io.conduit.Conduit.desktop"))
        );
        assert_eq!(
            autostart_path(Some("relative".into()), Some("/home/u".into())),
            Some(PathBuf::from("/home/u/.config/autostart/io.conduit.Conduit.desktop"))
        );
        assert_eq!(autostart_path(None, None), None);
    }

    #[test]
    fn font_picker_lists_and_notes() {
        let all = ["Noto Sans", "Inter Variable", "Google Sans Flex", "Material Symbols Rounded", "cantarell", "Google Sans Code"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(pickable_families(all), ["cantarell", "Noto Sans"].map(str::to_owned).to_vec());
        assert!(font_note(&fonts::UiFont::Inter, true).starts_with("Inter · bundled"));
        let sys = fonts::UiFont::System("Noto Sans".to_owned());
        assert_eq!(font_note(&sys, true), "Noto Sans · installed on this computer");
        assert!(font_note(&sys, false).contains("falls back to Inter"));
    }

    #[test]
    fn exec_quoting() {
        assert_eq!(desktop_exec_quote("/usr/bin/conduit"), "/usr/bin/conduit");
        assert_eq!(desktop_exec_quote("/opt/my apps/conduit"), "\"/opt/my apps/conduit\"");
        assert_eq!(desktop_exec_quote("/a$b"), "\"/a\\$b\"");
        assert!(autostart_entry("/usr/bin/conduit").contains("Exec=/usr/bin/conduit --hidden\n"));
        let (old, new) = ("/home/a/Conduit-1.AppImage", "/home/a/Conduit-2.AppImage");
        assert!(follows_appimage(&autostart_entry(old), new));
        assert!(!follows_appimage(&autostart_entry(new), new), "already right");
        assert!(!follows_appimage(&autostart_entry("/usr/bin/conduit"), new), "the installed one stays");
    }

    #[test]
    fn lan_line_reports_wireless_mode() {
        let mut d = StateData::default();
        assert_eq!(lan_line(&d), "Dialing: none known");
        d.lan_hosts = vec!["192.168.1.9".into()];
        d.phone_lan = Some(conduit_ffi::PhoneLanStatus { wireless_enabled: false, listening: false, port: 27777, hosts: vec![] });
        assert!(lan_line(&d).contains("off on the phone"));
        assert_eq!(short_id("abcdef0123456789"), "abcdef01");
    }

    #[test]
    fn hero_is_honest_about_pairing() {
        let mut d = StateData::default();
        let v = hero_view(&d);
        assert_eq!(v.title, "Settings");
        assert!(!v.paired);
        assert_eq!(v.route, "Offline");

        d.paired = Some(None);
        let v = hero_view(&d);
        assert_eq!(v.title, "Settings");
        assert_eq!(v.meta, "No phone paired");
        assert!(!v.paired);

        d.paired = Some(Some(crate::state::PairedSummary {
            peer_id: "0123456789abcdef".into(),
            name: String::new(),
            last_lan_host: None,
        }));
        let v = hero_view(&d);
        assert!(v.paired);
        assert_eq!(v.title, "Settings");
        assert_eq!(v.meta, "Unnamed phone · paired · id 01234567");
        assert!(v.lead.starts_with("Paired, not linked"));
    }

    #[test]
    fn demo_hero_is_labelled() {
        let v = demo_hero_view();
        assert!(v.meta.contains("sample"));
        assert!(v.wifi.contains("sample"));
    }

    #[test]
    fn a_missing_webcam_device_stays_chosen() {
        assert_eq!(webcam_choices(vec!["/dev/video9".into()], None), (vec!["/dev/video9".to_owned()], 0));
        assert_eq!(webcam_choices(vec!["/dev/video9".into()], Some("/dev/video9")).1, 1);
        let (list, at) = webcam_choices(vec!["/dev/video9".into()], Some("/dev/video4"));
        assert_eq!((list.len(), at), (2, 2));
    }

    #[test]
    fn search_finds_settings_by_what_people_call_them() {
        let ids = |q: &str| search(q).iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(""), Vec::<&str>::new());
        assert_eq!(ids("fps"), ["mirror_fps"]);
        assert_eq!(ids("Frame  rate"), ["mirror_fps"]);
        assert!(ids("wi-fi").contains(&"wireless") && ids("wifi").contains(&"connection"));
        // Every word has to match, in any field.
        assert_eq!(ids("mirror awake"), ["stay_awake"]);
        assert!(ids("zzz").is_empty());
        // A title that starts with the words comes first.
        assert_eq!(ids("webcam").first(), Some(&"webcam"));
    }

    #[test]
    fn ids_are_unambiguous() {
        for (i, e) in INDEX.iter().enumerate() {
            assert!(!INDEX[..i].iter().any(|x| x.id == e.id), "{} twice", e.id);
        }
        // Ids other parts of the app open.
        for id in ["connection", "permissions", "wireless", "keyboard", "alerts", "mirroring", "pcmode"] {
            assert!(PANELS.contains(&id), "{id}");
        }
    }

    #[test]
    fn the_quality_note_tells_the_truth() {
        let q = wireless_video::mirror_quality(Preset::Balanced, 8, 60, false, None);
        assert_eq!(quality_note(&q, 60, 8), "In this app: up to 1600 px, 60 fps, 8 Mbit/s.");
        let q = wireless_video::mirror_quality(Preset::Max, 32, 120, false, None);
        let n = quality_note(&q, 120, 32);
        assert!(n.contains("60 fps, 20 Mbit/s.") && n.contains("stops at 60 fps") && n.contains("120 fps and 32 Mbit/s"), "{n}");
        let q = wireless_video::mirror_quality(Preset::Balanced, 8, 60, false, Some(3_000_000));
        assert!(quality_note(&q, 60, 8).contains("no more right now"));
    }

    #[test]
    fn a_hand_set_value_keeps_its_place_in_the_menus() {
        assert_eq!(bit_rate_choices(8), BIT_RATES);
        assert_eq!(bit_rate_choices(9).iter().position(|m| *m == 9), Some(4));
        assert_eq!(bit_rate_choices(900), BIT_RATES);
        assert_eq!(resolution_choices(Resolution::MatchScreen).1, 0);
        assert_eq!(resolution_choices(Resolution::Fixed { width: 1920, height: 1080, dpi: 140 }).1, 2);
        let (labels, at) = resolution_choices(Resolution::Fixed { width: 1600, height: 900, dpi: 130 });
        assert_eq!(labels[at], "1600 × 900");
    }

    #[test]
    fn oversize_is_explained_in_pixels() {
        let o = Oversize { width: 3840, height: 2160, available_width: 1920, available_height: 1080, shown_scale: 0.5, pixel_ratio: 4.0 };
        let n = oversize_note(&o);
        assert!(n.contains("3840 × 2160") && n.contains("(1920 × 1080)") && n.contains("4.0 times"), "{n}");
    }

    #[test]
    fn css_is_balanced() {
        assert_eq!(CSS.matches('{').count(), CSS.matches('}').count());
        assert_eq!(FONT_CSS.matches('{').count(), FONT_CSS.matches('}').count());
    }

    #[test]
    fn status_words_never_claim_a_grant() {
        assert_eq!(status_word(None), "Unknown");
        assert_eq!(status_word(Some(false)), "Missing");
        assert_eq!(status_word(Some(true)), "Granted");
        assert_eq!(health_of(None), Health::Unknown);
    }

    #[test]
    fn capability_report_and_summary() {
        let c = Capabilities { wayland: true, desktop: Some("Hyprland".into()), wl_clipboard: true, ..Default::default() };
        let items = capabilities(&c);
        assert_eq!(items.len(), 8);
        assert!(items.iter().any(|i| i.chip == "Clipboard" && i.ok));
        assert!(items.iter().any(|i| i.chip == "adb" && !i.ok && i.detail.contains("android-tools")));
        assert_eq!(session_line(&c), "Wayland · Hyprland");
        assert_eq!(session_line(&Capabilities::default()), "Headless session");
        assert!(!key_storage_line(Some(SecretLocation::File)).contains("0600"));
        let s = health_summary(&items);
        assert_eq!(s, format!("{} things need attention", items.iter().filter(|i| !i.ok).count()));
        let one: Vec<Capability> = items.iter().filter(|i| i.chip == "Tray" || i.ok).cloned().collect();
        assert_eq!(health_summary(&one), "Tray needs attention");
        assert!(health_detail(&one).starts_with("The fix is below"));
        let ok: Vec<Capability> = items.iter().filter(|i| i.ok).cloned().collect();
        assert_eq!(health_summary(&ok), "Ready for every feature");
        assert!(health_detail(&ok).starts_with("Everything"));
    }

    #[test]
    fn permission_checklist_is_honest() {
        assert_eq!(permissions_summary(&[None, None]), None);
        assert_eq!(permissions_summary(&[Some(true), Some(true)]).as_deref(), Some("All granted"));
        assert_eq!(permissions_summary(&[Some(true), Some(false), None]).as_deref(), Some("1 of 3 granted"));
        // Nothing is reported before the phone answers.
        let d = StateData::default();
        assert!(PERMISSIONS.iter().all(|p| (p.state)(&d).is_none()));
        // Fixes are fixed argv for the companion only, never port 5555 or `settings put`.
        for p in PERMISSIONS {
            if let Some(argv) = p.adb_fix {
                let line = argv.join(" ");
                assert!(line.contains(COMPANION), "{line}");
                assert!(!line.contains("5555") && !line.contains("settings put"), "{line}");
            }
        }
    }

    #[test]
    fn firewall_text_names_the_port() {
        use conduit_platform::firewall::Firewall;
        let (title, sub, cmd) = firewall_view(Some(Firewall::Ufw));
        assert!(title.starts_with("ufw"));
        assert!(sub.contains("27778/tcp"));
        assert!(cmd.as_deref().is_some_and(|c| c.contains("27778")));
        let (title, _, cmd) = firewall_view(None);
        assert_eq!(title, "Nothing blocks QR pairing");
        assert_eq!(cmd, None);
    }
}
