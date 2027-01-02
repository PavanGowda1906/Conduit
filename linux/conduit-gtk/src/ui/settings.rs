//! The content of the Settings window, in the groups and the order the Mac has (`UI/SettingsView.swift`): one
//! page with a list of the groups ([`GROUPS`]) at its side, or above it in a narrow window. In a group are
//! parts with a small name over rows: an icon in a circle, a title, a line and the control at the end.
//!
//! Every switch writes the setting and applies it live (directly, or through
//! `session::sync_live_settings`); switches whose effect needs something missing say so in
//! their subtitle instead of pretending.
//!
//! Every row and part has an id (its widget name). [`show_category`] and the search beside the title
//! ([`INDEX`]) open what it is folded into, scroll to it and mark it for a moment.
//!
//! `CONDUIT_DEMO=1` (the screenshot harness) fills the phones and permissions with labelled sample
//! data; every control stays wired to the real state.

use crate::embed::meter;
use crate::design::fonts;
use crate::design::icon::sym;
use crate::design::mac;
use crate::design::tokens::space;
use crate::design::widgets::controls::pixel_switch;
use crate::design::widgets::lens::SegmentedControl;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::mirror::parts::{fold, unfold};
use crate::scrcpy_ui::{mirror_prefs, pc_sizes, pcmode, prefs};
use crate::session;
use crate::state::{state_label, Changes, PairingActivity, SecretLocation, StateData};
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

pub(crate) mod mirror_part;
pub(crate) mod phone_setup;
#[cfg(test)]
mod reach_tests;
mod row;

pub(crate) const MODES: [TransportMode; 3] = [TransportMode::Auto, TransportMode::UsbOnly, TransportMode::WifiOnly];
pub(crate) const MODE_LABELS: [&str; 3] = ["Auto", "Cable", "Wi-Fi"];

/// The groups in page order, each with its symbol.
pub const GROUPS: [(&str, &str); 8] = [
    (PHONE, sym::PHONE),
    (ALERTS, sym::ALERTS),
    (SHARING, sym::CLIPBOARD),
    (MIRROR, sym::SCREEN),
    (LOOK, sym::PALETTE),
    (SHORTCUTS, sym::KEYBOARD),
    (COMPUTER, sym::DESKTOP),
    (ABOUT, sym::INFO),
];
const PHONE: &str = "Phone";
const ALERTS: &str = "Alerts and calls";
const SHARING: &str = "Clipboard and files";
const MIRROR: &str = "Mirror and PC Mode";
const LOOK: &str = "Look";
const SHORTCUTS: &str = "Shortcuts";
const COMPUTER: &str = "This computer";
const ABOUT: &str = "About";

/// One thing the search finds: the group it is in, its title, further words people look for, and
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

/// The setting rows and parts the search finds, in page order. `words` keeps what a setting was called before.
pub const INDEX: &[Entry] = &[
    entry(PHONE, "phone", "Your phones", "paired device rename unpair forget switch add pair qr code"),
    entry(PHONE, "auto_switch_phone", "Switch phones by itself", "automatically nearby other phone"),
    entry(PHONE, "connection", "Connect over", "connection mode usb cable wi-fi wifi only automatic transport route"),
    entry(PHONE, "auto_pair_over_usb", "Pair by itself over the cable", "automatically usb plug in zero click trust"),
    entry(PHONE, "find_phone_behind_router", "Find the phone behind a router", "tether ethernet network extender hop"),
    entry(PHONE, "phone_setup", "Set up your phone", "permissions grant automatic accessibility notification access keep allowed call hold keypad speaker broken cracked dead dark black screen display mirror opens by itself"),
    entry(PHONE, "permissions", "What the phone reports", "phone permissions notification access all files restricted settings grant"),
    entry(PHONE, "remote", "Let this phone control this computer", "remote touchpad keyboard mouse input allow"),
    entry(PHONE, "link_facts", "Details", "link encryption keys pairing keyring latency address lan wi-fi wifi android version model peer"),
    entry(ALERTS, "floating_alerts", "Floating alerts", "notifications desktop toast popup"),
    entry(ALERTS, "hide_sensitive_apps", "Hide sensitive apps", "bank wallet authenticator privacy redact"),
    entry(ALERTS, "calls", "Call alerts", "incoming answer decline ringing awareness"),
    entry(ALERTS, "call_sound", "Record calls, talk through this computer", "recording calls voice hands-free folder where saved turn off disable"),
    entry(ALERTS, "call_devices", "Sound of calls on this computer", "microphone speaker headphones headset input output device choose"),
    entry(ALERTS, "test_alert", "Test alert", "try notification sample"),
    entry(SHARING, "clipboard_autosync", "Shared clipboard", "copy paste auto-sync"),
    entry(SHARING, "screenshot_popups", "Photos and screenshots", "phone screenshots handoff camera photo preview picture popup"),
    entry(SHARING, "auto_copy_screenshots", "Copy photos and screenshots by itself", "auto-copy clipboard photo picture image"),
    entry(SHARING, "save_new_pictures", "Save new photos and screenshots by itself", "backup folder pictures camera automatic keep import"),
    entry(MIRROR, "wireless", "Screen over Wi-Fi", "wireless scrcpy adb arm disarm bridge wi-fi wifi"),
    entry(MIRROR, "idle_disarm", "Turn off when unused", "idle auto-disarm timer bridge"),
    entry(MIRROR, "mirror_when_app_opens", "Turn on Mirror when app opens", "automatic start launch login by itself screen phone"),
    entry(MIRROR, "mirror_quality", "Picture quality", "mirror preset resolution sharp data saver balanced"),
    entry(MIRROR, "mirror_fps", "Frame rate", "fps hz smooth 120 60"),
    entry(MIRROR, "mirror_bit_rate", "Bit rate (Mbit/s)", "mbps bandwidth"),
    entry(MIRROR, "mirror_view", "Open the phone's screen in", "show the mirror scrcpy window app"),
    entry(MIRROR, "stay_awake", "Stay awake", "sleep screen timeout"),
    entry(MIRROR, "turn_screen_off", "Turn the phone's screen off", "dark display"),
    entry(MIRROR, "camera_view", "Open the camera in", "show scrcpy window app"),
    entry(MIRROR, "webcam", "Webcam device", "v4l2loopback video call camera"),
    entry(MIRROR, "game_controllers", "Game controllers", "gamepad joystick controller play"),
    entry(MIRROR, "stream_meter", "Show stream numbers", "meter latency delay lag statistics"),
    entry(MIRROR, "pc_resolution", "Display resolution", "pc mode desktop size match screen 4k 1080p"),
    entry(MIRROR, "pc_density", "Text and window size", "density scale dpi compact large"),
    entry(MIRROR, "pc_style", "Window", "full screen windowed borderless"),
    entry(MIRROR, "pc_monitor", "Screen", "monitor display"),
    entry(MIRROR, "pc_audio", "Phone sound here", "play audio passthrough speakers pc mode"),
    entry(MIRROR, "pc_right_click", "Right click goes back", "right-click mouse context menu"),
    entry(MIRROR, "pc_move_apps", "Keep apps open on the phone when PC Mode ends", "move apps to phone closes"),
    entry(LOOK, "appearance", "Theme and look", "dark mode light colour color accent wallpaper & style glass pixel transparency blur opacity tint terminal"),
    entry(LOOK, "home_player", "Now playing on Home", "music player media tall side top artwork horizontal vertical"),
    entry(LOOK, "font", "Interface font", "typeface text inter"),
    entry(SHORTCUTS, "keyboard", "Keyboard shortcuts", "keys bindings hotkey global hyprland"),
    entry(COMPUTER, "autostart", "Open at login", "autostart start boot"),
    entry(COMPUTER, "start_hidden", "Start in the background", "tray hidden"),
    entry(COMPUTER, "computer", "What works here", "health missing install tray keyring fuse clipboard tools webcam"),
    entry(COMPUTER, "firewall", "Firewall", "ufw firewalld port blocked pairing"),
    entry(COMPUTER, "tools", "Tool paths", "local adb scrcpy path program location"),
    entry(ABOUT, "about", "About Conduit", "version privacy telemetry account what's new changelog help"),
];

/// Ids that stand for more than one row ([`show_category`] also takes any row's id).
pub const PANELS: [&str; 17] = [
    "phone", "phone_setup", "connection", "wireless", "firewall", "permissions", "computer", "remote", "alerts", "appearance", "font", "keyboard",
    "mirroring", "mirror", "pcmode", "tools", "about",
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

/// Opens Settings scrolled to the part or row `id` (see [`PANELS`] and [`INDEX`]).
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

/// Scrolls to the row or group `id`, focuses it and marks it for a moment.
pub(crate) fn scroll_to(scroll: &gtk::ScrolledWindow, id: &str) {
    let Some(w) = find_named(scroll.upcast_ref(), id) else {
        log::warn!("settings: nothing named {id}");
        return;
    };
    unfold(&w);
    // Focus first: the viewport follows it, and the position below has the last word.
    if !w.grab_focus() {
        w.child_focus(gtk::DirectionType::TabForward);
    }
    // What was just unfolded has its place after the next frame.
    let first = Cell::new(true);
    let id = id.to_owned();
    scroll.add_tick_callback(move |scroll, _| {
        if first.replace(false) {
            return glib::ControlFlow::Continue;
        }
        bring_up(scroll, &w, PANELS.contains(&id.as_str()));
        glib::ControlFlow::Break
    });
}

/// Scrolls `w` to the top and marks it for a moment.
fn bring_up(scroll: &gtk::ScrolledWindow, w: &gtk::Widget, whole: bool) {
    // Measured in the content: a viewport moves it, so there the place depends on the scrolling.
    let Some(child) = scroll.child() else { return };
    let child = child.downcast_ref::<gtk::Viewport>().and_then(|v| v.child()).unwrap_or(child);
    if let Some(p) = w.compute_point(&child, &gtk::graphene::Point::zero()) {
        let adj = scroll.vadjustment();
        // A row lands below the top edge with some of its group above it.
        let top = f64::from(p.y()) - f64::from(if whole { space::L } else { space::XXL * 2 });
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

/// The quiet search beside the page's title: matches drop down under it, a click or Enter goes to
/// the setting on this same page.
fn search_box() -> gtk::SearchEntry {
    let entry = gtk::SearchEntry::new();
    entry.add_css_class("cs-entry");
    entry.add_css_class("cs-on-page");
    entry.add_css_class("cs-find");
    entry.set_placeholder_text(Some("Search settings"));
    entry.set_width_chars(8);
    entry.set_max_width_chars(24);
    entry.set_valign(gtk::Align::Center);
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
    pop.set_hexpand(false);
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
    let field = entry.downgrade();
    crate::ui::page_keys::on_search(crate::ui::Section::Settings, move || {
        if let Some(e) = field.upgrade() {
            e.grab_focus();
        }
    });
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

/// A group of the page: its name over its parts, which keep their ids.
fn group(title: &str, id: &str, parts: &[(&str, gtk::Widget)]) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, space::L);
    root.set_widget_name(id);
    let name = text(title, &["cg-title", "cg-ink"]);
    name.set_accessible_role(gtk::AccessibleRole::Heading);
    root.append(&name);
    for (id, w) in parts {
        if !id.is_empty() {
            w.set_widget_name(id);
        }
        root.append(w);
    }
    root
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    ensure_css();
    crate::mirror::parts::install_css();
    let head = PageHead::new("Settings", "");
    head.subtitle.set_visible(false);
    head.actions.append(&search_box());
    head.root.set_margin_top(12);

    let page = gtk::Box::new(gtk::Orientation::Vertical, space::XXL);
    page.set_margin_top(4);
    page.set_margin_bottom(MARGIN);
    let shortcuts = match crate::shortcuts::coordinator() {
        Some(coord) => crate::shortcuts::editor::panel_widget(&coord),
        None => shortcuts_unavailable(),
    };
    shortcuts.set_widget_name("keyboard");
    let shortcuts = fold(ctx, "shortcuts", ["Show all shortcuts", "Hide shortcuts"], "Show all shortcuts", &shortcuts);
    let groups = [
        group(PHONE, "", &[
            ("", pairing_group(ctx)),
            ("phone_setup", phone_setup::group(ctx)),
            ("permissions", permissions_group(ctx)),
            ("remote", remote_group(ctx)),
            ("", details(ctx)),
        ]),
        group(ALERTS, "alerts", &[("", alerts_group(ctx))]),
        group(SHARING, "", &[("", sharing_group(ctx))]),
        group(MIRROR, "mirror", &[
            ("wireless", wireless_group(ctx)),
            ("mirroring", mirror_group(ctx)),
            ("pcmode", pc_mode_group(ctx)),
        ]),
        group(LOOK, "", &[
            ("appearance", crate::theme::studio::card(ctx, &crate::theme::install(ctx))),
            ("", home_group(ctx)),
            ("font", font_group(ctx)),
        ]),
        group(SHORTCUTS, "", &[("", shortcuts.upcast())]),
        group(COMPUTER, "", &[
            ("", startup_group(ctx)),
            ("computer", computer_group(ctx)),
            ("tools", tools_group(ctx)),
        ]),
        group(ABOUT, "about", &[("", about_card(ctx))]),
    ];
    for g in &groups {
        page.append(g);
    }

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);
    scroll.set_child(Some(&page));
    PAGE.with(|p| p.borrow().set(Some(&scroll)));
    let (side, list) = group_list(&scroll, groups);

    let below = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    below.append(&side);
    below.append(&scroll);
    let all = gtk::Box::new(gtk::Orientation::Vertical, space::M);
    all.append(&head.root);
    all.append(&below);
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(320, 240);
    bin.set_child(Some(&all));
    // Before the setters, which go back to what they find now.
    for w in [head.root.upcast_ref::<gtk::Widget>(), page.upcast_ref(), side.upcast_ref()] {
        w.set_margin_start(MARGIN);
    }
    for w in [&head.root, &page] {
        w.set_margin_end(MARGIN);
    }
    for (width, margin) in [(SIDE_PX, MARGIN), (NARROW_PX, MARGIN_NARROW)] {
        let b = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            width,
            adw::LengthUnit::Px,
        ));
        for w in [below.upcast_ref::<gtk::Widget>(), side.upcast_ref()] {
            b.add_setter(w, "margin-start", Some(&0.to_value()));
        }
        b.add_setter(&below, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        b.add_setter(&below, "spacing", Some(&space::M.to_value()));
        b.add_setter(&list, "orientation", Some(&gtk::Orientation::Horizontal.to_value()));
        b.add_setter(&list, "margin-start", Some(&margin.to_value()));
        b.add_setter(&list, "margin-end", Some(&margin.to_value()));
        b.add_setter(&side, "hscrollbar-policy", Some(&gtk::PolicyType::External.to_value()));
        b.add_setter(&side, "vscrollbar-policy", Some(&gtk::PolicyType::Never.to_value()));
        for w in [&head.root, &page] {
            b.add_setter(w, "margin-start", Some(&margin.to_value()));
            b.add_setter(w, "margin-end", Some(&margin.to_value()));
        }
        if width == NARROW_PX {
            let weak = page.downgrade();
            b.connect_apply(move |_| set_narrow(&weak, true));
            let weak = page.downgrade();
            b.connect_unapply(move |_| set_narrow(&weak, false));
        }
        bin.add_breakpoint(b);
    }
    bin.upcast()
}

/// The names of the groups, each leading to its own; the one in view is marked.
fn group_list(scroll: &gtk::ScrolledWindow, groups: [gtk::Box; GROUPS.len()]) -> (gtk::ScrolledWindow, gtk::Box) {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let side = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).build();
    side.set_propagate_natural_width(true);
    side.set_propagate_natural_height(true);
    for (title, symbol) in GROUPS {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.append(&crate::design::icon(symbol, 18, false));
        line.append(&text(title, &["cg-label"]));
        let b = gtk::ToggleButton::builder().child(&line).build();
        b.add_css_class("cs-tab");
        set_accessible_label(&b, title, false);
        b.set_group(list.first_child().and_downcast::<gtk::ToggleButton>().as_ref());
        list.append(&b);
    }
    let mark = {
        let (side, list) = (side.downgrade(), list.downgrade());
        move |i: usize| {
            let (Some(side), Some(list)) = (side.upgrade(), list.upgrade()) else { return };
            let Some(tab) = tabs(&list).nth(i) else { return };
            tab.set_active(true);
            // In a strip it may be out of sight.
            if let Some(b) = tab.compute_bounds(&list) {
                let x = f64::from(b.x());
                side.hadjustment().clamp_page(x, x + f64::from(b.width()) + f64::from(2 * list.margin_start()));
            }
        }
    };
    let tops = {
        let groups = groups.map(|g| g.downgrade());
        // In the page, which the viewport moves only after the scroll position has changed.
        move || -> Vec<f64> {
            let top = |g: &gtk::Box| Some(f64::from(g.compute_bounds(&g.parent()?)?.y()));
            groups.iter().map(|g| g.upgrade().as_ref().and_then(top).unwrap_or(f64::MAX)).collect()
        }
    };
    for (i, b) in tabs(&list).enumerate() {
        let (scroll, tops, mark) = (scroll.downgrade(), tops.clone(), mark.clone());
        b.connect_clicked(move |_| {
            if let Some(s) = scroll.upgrade() {
                s.vadjustment().set_value(tops()[i]);
            }
            // The last ones are too short to get to the top.
            mark(i);
        });
    }
    let follow = move |v: &gtk::Adjustment| mark(group_at(&tops(), v.value(), v.upper() - v.page_size()));
    scroll.vadjustment().connect_value_changed(follow.clone());
    scroll.vadjustment().connect_changed(move |v| {
        // Not while the page is being laid out.
        let (follow, v) = (follow.clone(), v.clone());
        glib::idle_add_local_once(move || follow(&v));
    });
    if let Some(first) = tabs(&list).next() {
        first.set_active(true);
    }
    (side, list)
}

fn tabs(list: &gtk::Box) -> impl Iterator<Item = gtk::ToggleButton> {
    std::iter::successors(list.first_child(), |w| w.next_sibling()).filter_map(|w| w.downcast().ok())
}

/// The group in view when the page is scrolled to `at` of `most`.
fn group_at(tops: &[f64], at: f64, most: f64) -> usize {
    if at > 0.0 && at >= most - 1.0 {
        return tops.len() - 1;
    }
    tops.iter().rposition(|top| *top <= at + f64::from(space::XXL)).unwrap_or(0)
}

// ---- Narrow pages -----------------------------------------------------------------------------

/// Up to this width the list of groups is above them, not at the side.
const SIDE_PX: f64 = 859.0;
/// Up to this width a row's control stands under its text.
const NARROW_PX: f64 = 680.0;
const MARGIN: i32 = 28;
const MARGIN_NARROW: i32 = 16;

thread_local!(static NARROW: Cell<bool> = const { Cell::new(false) });

/// A box whose parts stand under each other on a narrow page.
pub(crate) fn flow(b: &gtk::Box) {
    b.add_css_class("cs-flow");
    stand(b.upcast_ref(), NARROW.with(Cell::get));
}

fn stand(w: &gtk::Widget, narrow: bool) {
    // A row's control is a box too, but moves as a whole.
    if let Some(line) = w.parent().and_downcast::<gtk::Grid>() {
        // Beside the text, or in a line of its own.
        let place = line.layout_manager().map(|m| m.layout_child(w)).and_downcast::<gtk::GridLayoutChild>();
        if let Some(p) = place {
            p.set_column(if narrow { 0 } else { 2 });
            p.set_row(i32::from(narrow));
            p.set_column_span(if narrow { 4 } else { 1 });
        }
    } else if let Some(b) = w.downcast_ref::<gtk::Box>() {
        b.set_orientation(if narrow { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
    }
}

fn set_narrow(page: &glib::WeakRef<gtk::Box>, narrow: bool) {
    fn walk(w: &gtk::Widget, narrow: bool) {
        if w.has_css_class("cs-flow") {
            stand(w, narrow);
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            walk(&c, narrow);
            child = c.next_sibling();
        }
    }
    NARROW.with(|n| n.set(narrow));
    if let Some(p) = page.upgrade() {
        walk(p.upcast_ref(), narrow);
    }
}

// ---- Pairing and the link ------------------------------------------------------------------------

/// What the first group says about the phone in use, derived from the state (pure, tested).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroView {
    pub meta: String,
    pub lead: String,
    pub paired: bool,
    pub route: String,
    pub wifi: String,
}

/// [`HeroView`] for the real state.
pub fn hero_view(d: &StateData) -> HeroView {
    let route = match d.is_active() {
        true => way(d).to_owned(),
        false if d.session.state == ConnState::Disconnected => "Offline".to_owned(),
        false => state_label(d.session.state).to_owned(),
    };
    let wifi = lan_line(d);
    let busy = d.pairing != PairingActivity::Idle;
    match (&d.paired, d.paired_summary()) {
        (None, _) => HeroView {
            meta: "Checking pairing…".to_owned(),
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
                match way(d) {
                    CABLE => "Connected by cable.".to_owned(),
                    air => format!("Connected over {air}, encrypted from end to end."),
                }
            } else if let Some(problem) = d.problem_text() {
                problem
            } else {
                "Not connected. Plug in the cable, or bring the phone onto the same Wi-Fi. It connects by itself."
                    .to_owned()
            };
            HeroView {
                meta: format!("{name} · paired"),
                lead,
                paired: true,
                route,
                wifi,
            }
        }
        (Some(_), None) => HeroView {
            meta: "No phone paired".to_owned(),
            lead: if busy {
                "Pairing in progress. Follow the steps on the phone.".to_owned()
            } else {
                "Set it up once. After that it connects by itself, by cable or over Wi-Fi, with no account and no server."
                    .to_owned()
            },
            paired: false,
            route,
            wifi,
        },
    }
}

const CABLE: &str = "Cable";

/// What carries the link: the cable, "Wi-Fi" or "Ethernet".
pub(crate) fn way(d: &StateData) -> &'static str {
    match d.session.route {
        conduit_ffi::ActiveRoute::Usb => CABLE,
        _ => d.air_name(),
    }
}

/// Labelled sample for demo runs (`CONDUIT_DEMO=1`).
pub fn demo_hero_view() -> HeroView {
    use crate::design::demo;
    HeroView {
        meta: format!("{} · paired · sample data", demo::LENS_MODEL),
        lead: "Connected by cable.".to_owned(),
        paired: true,
        route: CABLE.to_owned(),
        wifi: "On, listening. Dialing: 192.0.2.24 (sample)".to_owned(),
    }
}

/// The phone's Wireless Mode and the addresses dialed.
pub fn lan_line(d: &StateData) -> String {
    let dial = if d.lan_hosts.is_empty() { "none known".to_owned() } else { d.lan_hosts.join(", ") };
    match &d.phone_lan {
        Some(l) if !l.wireless_enabled => {
            format!("Wi-Fi is off in the phone's Conduit app. Dialing: {dial}")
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

/// The phones, how they are reached, and pairing.
fn pairing_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("Your phones");
    let list = switch_list();
    root.append(&list);

    let none = SettingRow::new(Some(sym::PHONE), "", "");
    none.row.set_widget_name("phone");
    none.row.set_activatable(false);
    list.append(&none.row);
    crate::ui::phones::setting_rows(ctx, &list);
    let auto = ctx.settings.borrow().auto_switch_phone;
    let auto = switch_row(
        ctx,
        "auto_switch_phone",
        sym::DEVICES,
        "Switch phones by itself",
        "When this phone is gone and another one is nearby",
        auto,
        |s, v| s.auto_switch_phone = v,
        |_, _| {},
    );
    list.append(&auto);

    let current = ctx.state.with(|d| d.transport_mode);
    let at = |m: TransportMode| MODES.iter().position(|x| *x == m).unwrap_or(0);
    let mode = segment_row("connection", "sync_alt", "Connect over", mode_note(current), &MODE_LABELS);
    mode.row.light(true);
    mode.set(at(current));
    mode.on_change(ctx, |ctx, i| {
        if let Some(m) = MODES.get(i).filter(|m| ctx.state.with(|d| d.transport_mode) != **m) {
            session::set_transport_mode(ctx, *m);
        }
    });
    list.append(&mode.row.row);

    list.append(&auto_pair_row(ctx));
    list.append(&behind_router_row(ctx));

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    flow(&buttons);
    let qr = PillButton::new("qr_code_2", "", Role::Primary);
    let code = PillButton::new("key", "Pair with a code", Role::Surface);
    let unpair = PillButton::new(sym::LINK_OFF, "Unpair", Role::Danger);
    unpair.button.set_hexpand(true);
    unpair.button.set_halign(gtk::Align::End);
    for b in [&qr, &code, &unpair] {
        buttons.append(&b.button);
    }
    list.append(&bare_row(&buttons));
    let state = note("");
    state.add_css_class("cg-label");
    root.append(&state);

    let c = ctx.clone();
    qr.button.connect_clicked(move |_| pairing::present_qr(&c));
    let c = ctx.clone();
    code.button.connect_clicked(move |_| pairing::present_code(&c));
    let c = ctx.clone();
    unpair.button.connect_clicked(move |_| {
        if let Some(peer) = c.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone())) {
            pairing::confirm_unpair(&c, &peer);
        }
    });

    let demo = crate::design::demo::enabled();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::PAIRING | Changes::SESSION | Changes::PHONE_INFO | Changes::LATENCY | Changes::PHONES) {
            return;
        }
        let v = if demo { demo_hero_view() } else { hero_view(d) };
        none.row.set_visible(!v.paired);
        none.set_title(&v.meta);
        none.set_subtitle(&v.lead);
        state.set_visible(v.paired);
        state.set_text(&v.lead);
        pixel::toggle_class(&state, "cs-warn-text", !demo && d.problem_text().is_some());
        auto.set_visible(demo || d.phones.len() > 1);
        mode.set(at(d.transport_mode));
        mode.row.set_subtitle(mode_note(d.transport_mode));

        let idle = d.pairing == PairingActivity::Idle;
        qr.set("qr_code_2", "Pair a phone", if v.paired { Role::Surface } else { Role::Primary });
        // Nothing to press while the keyring is being read.
        for b in [&qr, &code] {
            b.button.set_sensitive(idle && d.paired.is_some());
        }
        unpair.button.set_visible(v.paired);
        unpair.button.set_sensitive(idle);
    });
    root.upcast()
}

/// What only somebody who looks for a fault wants to know, folded away.
fn details(ctx: &Ctx) -> gtk::Widget {
    let facts = Facts::new();
    facts.root.set_widget_name("link_facts");
    facts.root.add_css_class("cs-cell");
    let phone = facts.add("Phone");
    let route = facts.add("Route");
    let id = facts.add("Phone's id");
    facts.add("Session keys").set_text("New for every connection (P-256, forward secrecy)");
    let storage = facts.add("Pairing key");
    let wifi = facts.add("Phone's Wi-Fi");
    let demo = crate::design::demo::enabled();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::PAIRING | Changes::SESSION | Changes::PHONE_INFO | Changes::LATENCY | Changes::PHONES) {
            return;
        }
        let v = if demo { demo_hero_view() } else { hero_view(d) };
        phone.set_text(&if demo { format!("{} · Android 16 (sample)", crate::design::demo::LENS_MODEL) } else { phone_line(d) });
        route.set_text(&d.route_badge().unwrap_or(v.route));
        id.set_text(&d.paired_summary().map_or_else(|| "None".to_owned(), |p| short_id(&p.peer_id)));
        storage.set_text(key_storage_line(d.secret_location));
        wifi.set_text(&v.wifi);
    });
    fold(ctx, "phone_details", ["Details"; 2], "Details of the connection", &facts.root).upcast()
}

pub(crate) fn mode_note(m: TransportMode) -> &'static str {
    match m {
        TransportMode::Auto => "By cable when it is plugged in, else over Wi-Fi",
        TransportMode::UsbOnly => "Only by cable, never over Wi-Fi",
        TransportMode::WifiOnly => "Only over the local network, also with the cable plugged in",
    }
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

/// The release this is, as its download is named. A build of one's own has the crate's version.
pub const VERSION: &str = match option_env!("CONDUIT_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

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
                None => "Not in this copy of Conduit. App windows and recordings need it; Conduit's downloads bring it.".to_owned(),
            },
        },
        Capability {
            chip: "adb",
            title: "adb",
            symbol: sym::DEVELOPER,
            ok: c.adb.is_some(),
            detail: match &c.adb {
                Some(p) => p.display().to_string(),
                None => "Not found: install android-tools (Arch, Fedora) or adb (Debian, Ubuntu). The cable needs it.".to_owned(),
            },
        },
        Capability {
            chip: "Clipboard",
            title: "Clipboard tools",
            symbol: sym::CLIPBOARD,
            ok: clip_ok,
            detail: match (c.wayland, c.wl_clipboard, c.xclip) {
                (true, true, _) => "wl-clipboard (Wayland)".to_owned(),
                (true, false, _) => "Install wl-clipboard for the shared clipboard on Wayland.".to_owned(),
                (false, _, true) => "xclip (X11)".to_owned(),
                (false, _, false) => "Install xclip for the shared clipboard on X11.".to_owned(),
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
        _ => "What to install is below. Features that need it say so where you use them.",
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

fn computer_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("What works here");
    let list = plain_list();
    let sum = SettingRow::new(Some(sym::DESKTOP), "Checking this computer…", "");
    let count = StatusChip::plain();
    count.set("Checking", Health::Unknown);
    sum.set_trailing(&count.root);
    list.append(&sum.row);
    // The same things in the same order, whatever is installed.
    let rows: Vec<(SettingRow, StatusChip)> = capabilities(&Capabilities::default())
        .iter()
        .map(|c| {
            let r = SettingRow::new(Some(c.symbol), c.title, "Checking…");
            let chip = StatusChip::new();
            chip.set("Unknown", Health::Unknown);
            r.set_trailing(&chip.root);
            list.append(&r.row);
            (r, chip)
        })
        .collect();
    let wall = firewall_row(ctx);
    list.append(&wall);
    for r in rows.iter().map(|(r, _)| &r.row).chain([&sum.row, &wall]) {
        r.set_activatable(false);
    }
    root.append(&list);
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        let Some(caps) = d.caps.as_ref().filter(|_| ch.contains(Changes::CAPS)) else { return };
        let items = capabilities(caps);
        let ok = items.iter().filter(|c| c.ok).count();
        let all = ok == items.len();
        sum.set_title(&health_summary(&items));
        sum.set_subtitle(&format!("{}. {}", session_line(caps), health_detail(&items)));
        sum.light(all);
        count.set(&format!("{ok} of {} ready", items.len()), if all { Health::Ok } else { Health::Unknown });
        for ((r, chip), c) in rows.iter().zip(&items) {
            r.set_subtitle(&c.detail);
            r.light(c.ok);
            chip.set(if c.ok { "Ready" } else { "Missing" }, if c.ok { Health::Ok } else { Health::Attention });
        }
    });
    root.upcast()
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
        subtitle: "The phone's alerts and codes show up here",
        state: |d| d.permissions.as_ref().map(|p| p.notification_listener_granted),
        adb_fix: Some(&["cmd", "notification", "allow_listener", "com.conduit.companion/com.conduit.companion.NotificationRelayService"]),
        on_phone: "On the phone, open Conduit › Setup › Notification access. If Android calls it a restricted setting, the same page says how to allow it.",
    },
    PermissionSpec {
        id: "listener_bound",
        symbol: sym::LINK,
        title: "Alerts service is running",
        subtitle: "Android started it, so alerts arrive",
        state: |d| d.permissions.as_ref().map(|p| p.notification_listener_bound),
        adb_fix: None,
        on_phone: "Android starts it once access is on. If it stays off, turn Notification access off and on again for Conduit, or reopen the Conduit app on the phone.",
    },
    PermissionSpec {
        id: "post_notifications",
        symbol: sym::CHAT,
        title: "Show notifications",
        subtitle: "Keeps Conduit running on the phone",
        state: |d| d.permissions.as_ref().map(|p| p.post_notifications_granted),
        adb_fix: Some(&["pm", "grant", "com.conduit.companion", "android.permission.POST_NOTIFICATIONS"]),
        on_phone: "On the phone, open Conduit › Setup › Show notifications.",
    },
    PermissionSpec {
        id: "all_files",
        symbol: "folder_shared",
        title: "All files access",
        subtitle: "Browse, send and get the phone's files",
        state: |d| d.permissions.as_ref().map(|p| p.all_files_access),
        adb_fix: Some(&["appops", "set", "--uid", "com.conduit.companion", "MANAGE_EXTERNAL_STORAGE", "allow"]),
        on_phone: "On the phone, open Conduit › Setup › All files access.",
    },
];

/// `3 of 4 granted`, or `None` before the phone reported.
pub fn permissions_summary(values: &[Option<bool>]) -> Option<String> {
    if values.iter().all(Option::is_none) {
        return None;
    }
    let ok = values.iter().filter(|v| **v == Some(true)).count();
    Some(if ok == values.len() { "All allowed".to_owned() } else { format!("{ok} of {} allowed", values.len()) })
}

/// Runs a permission's adb fix on the paired phone over USB (`adb -s <serial> shell <argv>`),
/// then asks the phone to report again. Says honestly what happened; the checklist only turns
/// green when the phone itself reports the permission.
pub(crate) fn run_permission_fix(ctx: &Ctx, spec: &'static PermissionSpec, button: &gtk::Button) {
    let (Some(argv), Some(adb), Some(serial)) = (spec.adb_fix, ctx.adb(), ctx.phone_serial()) else {
        ctx.toast("Plug in the cable to fix this from here");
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
                    ctx2.toast("The phone can't be reached. Check the cable and USB debugging");
                }
            }
        },
    );
}

fn permissions_group(ctx: &Ctx) -> gtk::Widget {
    let (root, head) = section("What the phone reports");
    let meta = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    let refresh = PillButton::new("refresh", "Refresh", Role::Tonal).button;
    refresh.set_tooltip_text(Some("Ask the phone again"));
    head.append(&meta);
    head.append(&refresh);
    let c = ctx.clone();
    refresh.connect_clicked(move |_| session::refresh_phone_info_now(&c));
    let list = switch_list();
    permission_rows(ctx, &list, &meta, &refresh);
    root.append(&list);
    root.append(&note(
        "Android may call Notification access a restricted setting: Conduit › Setup on the phone says how to allow it.",
    ));
    root.upcast()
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
        let fix = small_button("Fix by cable", true);
        fix.set_visible(false);
        set_accessible_label(&fix, &format!("Fix {} by cable", spec.title), false);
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
            row.light(v == Some(true));
            let missing = v == Some(false);
            row.set_subtitle(if missing { spec.on_phone } else { spec.subtitle });
            fix.set_visible(missing && spec.adb_fix.is_some());
            fix.set_sensitive(usb_ready && !demo);
            fix.set_tooltip_text(Some(if usb_ready {
                "Allows it on the paired phone"
            } else {
                "Plug in the cable, with USB debugging allowed, to fix this from here"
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

// ---- Screen over Wi-Fi, firewall --------------------------------------------------------

fn wireless_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("Without the cable");
    let list = switch_list();
    let error = note("");
    for c in ["cg-label", "cs-warn-text"] {
        error.add_css_class(c);
    }
    let arm = PillButton::new("", "Turn on", Role::Primary).button;
    let disarm = PillButton::new("", "Pause", Role::Surface).button;
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    flow(&buttons);
    for b in [&arm, &disarm] {
        buttons.append(b);
    }
    list.append(&bare_row(&buttons));
    wireless_rows(ctx, &list, error.clone(), arm, disarm);
    list.append(&idle_row(ctx));
    root.append(&list);
    root.append(&error);
    root.append(&note(
        "The phone's screen, PC Mode, apps in windows and the camera without the cable, over Conduit's encrypted link. Android's \
         debugging port on the phone (5555) is shared with Shizuku.",
    ));
    root.upcast()
}

/// The same choice as in the Mirror page's connection panel.
fn idle_row(ctx: &Ctx) -> gtk::ListBoxRow {
    use crate::scrcpy_ui::{prefs::IDLE_CHOICES, wireless::idle_labels};
    let r = segment_row(
        "idle_disarm",
        "timer",
        "Turn off when unused",
        "After this long without the phone's screen, PC Mode or camera. The cable turns it on again.",
        &idle_labels(),
    );
    let sc = crate::scrcpy_ui::get(ctx);
    r.on_change(ctx, |ctx, i| {
        if let Some(v) = IDLE_CHOICES.get(i) {
            crate::scrcpy_ui::get(ctx).wireless.set_idle_auto_disarm(*v);
        }
    });
    let row = r.row.row.clone();
    let weak = Rc::downgrade(&sc);
    let update = move || {
        let Some(sc) = weak.upgrade() else { return };
        let now = sc.wireless.idle_auto_disarm();
        r.set(IDLE_CHOICES.iter().position(|v| *v == now).unwrap_or(0));
        r.row.light(now != IDLE_CHOICES[0]);
    };
    update();
    sc.changed.add(update);
    row
}

/// Puts the switch with its status first in `list` and drives them, the error line and the two buttons.
pub(crate) fn wireless_rows(ctx: &Ctx, list: &gtk::ListBox, error: gtk::Label, arm: gtk::Button, disarm: gtk::Button) {
    let (row, sw) = plain_switch_row("wireless_switch", "wifi_tethering", "Screen over Wi-Fi", "", false);
    let status = StatusChip::plain();
    row.append_trailing(&status.root);
    list.prepend(&row.row);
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
            row.set_subtitle(st.detail());
            let health = if st.bridge_ready || st.is_armed() {
                Health::Ok
            } else if st.needs_rearm() || st.port_may_be_open() {
                Health::Attention
            } else {
                Health::Unknown
            };
            status.set(&st.label(), health);
            for (b, words) in [(&arm, st.arm_label()), (&disarm, st.disarm_label())] {
                match b.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>() {
                    Some(l) => l.set_text(words),
                    None => b.set_label(words),
                }
            }
            arm.set_visible(st.can_arm() && !st.is_armed());
            disarm.set_visible(st.can_disarm());
            if let Some(row) = arm.ancestor(gtk::ListBoxRow::static_type()) {
                row.set_visible(arm.get_visible() || disarm.get_visible());
            }
            let e = sc.wireless.last_error();
            error.set_visible(e.is_some());
            error.set_text(&e.unwrap_or_default());
        })
    };
    let weak = Rc::downgrade(&sc);
    sw.connect_active_notify(move |s| {
        if let Some(sc) = weak.upgrade().filter(|_| !updating.get()) {
            sc.wireless.set_enabled(s.is_active());
        }
    });
    let weak = Rc::downgrade(&sc);
    arm.connect_clicked(move |_| {
        if let Some(sc) = weak.upgrade() {
            sc.wireless.arm();
        }
    });
    let weak = Rc::downgrade(&sc);
    disarm.connect_clicked(move |_| {
        if let Some(sc) = weak.upgrade() {
            sc.wireless.disarm(false);
        }
    });
    let u = Rc::clone(&update);
    sc.changed.add(move || u());
    let u = Rc::clone(&update);
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SESSION | Changes::USB) {
            u();
        }
    });
    update();
}

/// The firewall row's text for a detection result (pure, tested).
pub fn firewall_view(fw: Option<conduit_platform::firewall::Firewall>) -> (String, String, Option<String>) {
    let port = conduit_ffi::PREFERRED_PAIRING_PORT;
    match fw {
        Some(f) => (
            format!("{} blocks incoming connections", f.name()),
            format!(
                "QR pairing can't reach this computer until port {port}/tcp is open. Run this once in a terminal (pairing with a code over the cable works either way):"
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

/// Whether QR pairing can reach this computer, and the command that lets it.
fn firewall_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let r = SettingRow::new(Some(sym::SHIELD), "Checking the host firewall…", "");
    r.row.set_widget_name("firewall");
    let status = StatusChip::new();
    status.set("Checking", Health::Unknown);
    r.set_trailing(&status.root);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(6);
    line.set_visible(false);
    let command = wrap_label("", &["cs-path", "cg-ink"]);
    command.set_selectable(true);
    let copy = pixel::round_button(sym::COPY, 16, "Copy the firewall command");
    line.append(&command);
    line.append(&copy);
    r.add_under(&line);
    let (c, words) = (ctx.clone(), command.clone());
    copy.connect_clicked(move |_| {
        crate::toasts::copy_text(&words.text());
        c.toast("Command copied");
    });
    let row = r.row.clone();
    ctx.hub.spawn(conduit_platform::firewall::detect(), move |fw| {
        let (title, sub, cmd) = firewall_view(fw);
        r.set_title(&title);
        r.set_subtitle(&sub);
        r.light(cmd.is_none());
        status.set(if cmd.is_some() { "Blocks pairing" } else { "OK" }, if cmd.is_some() { Health::Attention } else { Health::Ok });
        line.set_visible(cmd.is_some());
        command.set_text(&cmd.unwrap_or_default());
    });
    row
}

// ---- Remote control -------------------------------------------------------------------------------

/// The phone as this computer's touchpad and keyboard: the feature's own row (`features::remote_pc`).
fn remote_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("The phone as a touchpad");
    let list = switch_list();
    let service = crate::features::start(ctx).remote_pc.clone();
    list.append(&crate::features::remote_pc::remote_pc_row(ctx, &service));
    root.append(&list);
    root.append(&note(
        "Only your paired phone can do this, over the encrypted link. No port is opened.",
    ));
    root.upcast()
}

/// Reported state only: "Unknown" until the phone answered.
pub fn status_word(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "Allowed",
        Some(false) => "Not allowed",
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

// ---- Alerts, sharing, startup -----------------------------------------------------------------------------------

fn alerts_group(ctx: &Ctx) -> gtk::Widget {
    let s = ctx.settings.borrow().clone();
    let list = switch_list();
    list.append(&floating_row(ctx, s.floating_alerts));
    list.append(&sensitive_row(ctx, s.hide_sensitive_apps));
    let calls = crate::features::calls::call_alerts_row(ctx);
    calls.set_widget_name("calls");
    list.append(&calls);
    call_sound_rows(ctx, &list);
    let test = SettingRow::new(Some("notifications_active"), "Test alert", "Shows a sample here. Nothing is sent to the phone");
    test.row.set_widget_name("test_alert");
    let show = small_button("Show", false);
    set_accessible_label(&show, "Show a test alert", false);
    let c = ctx.clone();
    show.connect_clicked(move |_| crate::features::start(&c).notifications.show_test_alert());
    test.set_trailing(&show);
    list.append(&test.row);
    list.upcast()
}

/// The call's sound on this computer: the switch, then the devices.
pub(crate) fn call_sound_rows(ctx: &Ctx, list: &gtk::ListBox) {
    use crate::features::calls::sound;
    let s = &crate::features::start(ctx).calls.sound;
    list.append(&sound::settings_row(ctx, s));
    list.append(&sound::devices_row(ctx, s));
}

fn sharing_group(ctx: &Ctx) -> gtk::Widget {
    let s = ctx.settings.borrow().clone();
    let list = switch_list();
    list.append(&autosync_row(ctx, s.clipboard_autosync));
    list.append(&screenshot_row(ctx, s.screenshot_popups));
    list.append(&copy_screenshots_row(ctx, s.auto_copy_screenshots));
    list.append(&save_pictures_row(ctx, s.save_new_pictures));
    list.upcast()
}

fn home_group(ctx: &Ctx) -> gtk::Widget {
    let list = plain_list();
    list.append(&home_player_row(ctx).row);
    list.upcast()
}

fn startup_group(ctx: &Ctx) -> gtk::Widget {
    let list = switch_list();
    startup_rows(ctx, &list);
    list.upcast()
}

fn auto_pair_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let on = ctx.settings.borrow().auto_pair_over_usb;
    live_switch_row(ctx, "auto_pair_over_usb", "usb", "Pair by itself over the cable", |_| crate::auto_pair::status(), on, |s, v| s.auto_pair_over_usb = v)
}

fn behind_router_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let on = ctx.settings.borrow().find_phone_behind_router;
    live_switch_row(ctx, "find_phone_behind_router", "router", "Find the phone behind a router", crate::behind_router::status, on, |s, v| s.find_phone_behind_router = v)
}

pub(crate) fn autosync_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "clipboard_autosync", sym::CLIPBOARD, "Auto-sync clipboard", "What you copy here can be pasted on the phone, and the other way round", on, |s, v| s.clipboard_autosync = v, |ctx, v| ctx.hub.set_clipboard_autosync(v))
}

pub(crate) fn floating_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "floating_alerts", "flip_to_front", "Floating alerts", "The phone's alerts also show up on this desktop", on, |s, v| s.floating_alerts = v, |_, _| {})
}

pub(crate) fn sensitive_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "hide_sensitive_apps", "visibility_off", "Hide sensitive apps", "Alerts of banking, wallet, authenticator and password apps show no text", on, |s, v| s.hide_sensitive_apps = v, |ctx, v| ctx.hub.set_hide_sensitive_apps(v))
}

pub(crate) fn screenshot_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "screenshot_popups", "screenshot", "Photos and screenshots", "New ones of the phone appear here as a preview", on, |s, v| s.screenshot_popups = v, |_, _| {})
}

pub(crate) fn copy_screenshots_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "auto_copy_screenshots", sym::COPY, "Copy photos and screenshots by itself", "Each one is in this computer's clipboard at once, in full size", on, |s, v| s.auto_copy_screenshots = v, |_, _| {})
}

pub(crate) fn save_pictures_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "save_new_pictures", sym::DOWNLOAD, "Save new photos and screenshots by itself", "Each one taken while the phone is connected also goes into Pictures › Conduit", on, |s, v| s.save_new_pictures = v, |_, _| {})
}

/// An empty group of rows in the look that runs.
pub(crate) fn plain_list() -> gtk::ListBox {
    if mac::enabled() {
        return mac::List::new().root;
    }
    ensure_css();
    let list = gtk::ListBox::new();
    list.add_css_class("cs-group");
    list.set_selection_mode(gtk::SelectionMode::None);
    list
}

/// A switch in the look that runs. It takes the keyboard, not its row: a row can't say whether it is on.
pub(crate) fn row_switch(on: bool, label: &str) -> gtk::Switch {
    if mac::enabled() {
        return mac::switch(on, label);
    }
    let sw = pixel_switch();
    sw.set_active(on);
    set_accessible_label(&sw, label, false);
    sw
}

/// A small button in a row.
pub(crate) fn small_button(label: &str, accent: bool) -> gtk::Button {
    if mac::enabled() {
        mac::button(label, None, mac::Kind::Normal)
    } else {
        PillButton::new("", label, if accent { Role::Primary } else { Role::Surface }).button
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
/// client. A click anywhere on the row toggles it.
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
    follow_setting(ctx, &sw, set);
    let ctx = ctx.clone();
    sw.connect_active_notify(move |s| {
        let v = s.is_active();
        ctx.update_settings(|s| set(s, v));
        apply(&ctx, v);
    });
    r.row
}

/// A switch whose second line says what is going on.
fn live_switch_row(ctx: &Ctx, id: &str, symbol: &str, title: &str, line: fn(&Ctx) -> String, value: bool, set: fn(&mut Settings, bool)) -> gtk::ListBoxRow {
    let (r, sw) = plain_switch_row(id, symbol, title, &line(ctx), value);
    let c = ctx.clone();
    sw.connect_active_notify(move |s| {
        let v = s.is_active();
        c.update_settings(|s| set(s, v));
    });
    let (c, label) = (ctx.clone(), r.subtitle.downgrade());
    let id = ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SETTINGS | Changes::SESSION | Changes::PAIRING) {
            if let Some(l) = label.upgrade() {
                l.set_label(&line(&c));
            }
        }
    });
    let (state, id) = (Rc::clone(&ctx.state), Cell::new(Some(id)));
    r.row.connect_destroy(move |_| {
        if let Some(id) = id.take() {
            state.unlisten(id);
        }
    });
    r.row
}

/// Keeps a switch right when the tray or PC Mode's Quick Settings changes the same choice.
fn follow_setting(ctx: &Ctx, sw: &gtk::Switch, set: fn(&mut Settings, bool)) {
    let (c, sw) = (ctx.clone(), sw.downgrade());
    ctx.state.listen(move |_, ch| {
        let Some(sw) = sw.upgrade().filter(|_| ch.contains(Changes::SETTINGS)) else { return };
        let now = c.settings.borrow().clone();
        // On already when turning it on changes nothing.
        let mut turned_on = now.clone();
        set(&mut turned_on, true);
        sw.set_active(turned_on == now);
    });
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
        fonts::UiFont::System(f) => format!("{f} is not installed here, so the interface uses Plus Jakarta Sans"),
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

/// A bundled face: "Aa" in the face, its name and a short tag.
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
    t.set_ellipsize(gtk::pango::EllipsizeMode::End);
    t.add_css_class("cg-caption");
    t.add_css_class("cg-ink-muted");
    col.append(&glyph);
    col.append(&spacer);
    col.append(&name);
    col.append(&t);
    b.set_child(Some(&col));
    b.set_tooltip_text(Some(font.display_name()));
    set_accessible_label(&b, &format!("Interface font: {}", font.display_name()), false);
    b
}

/// The interface font: the bundled faces, a live specimen, and a searchable list of the families
/// fontconfig knows.
fn font_group(ctx: &Ctx) -> gtk::Widget {
    ensure_font_css();
    let (root, head) = section("Interface font");
    let families = pickable_families(fonts::installed_families());
    head.append(&text(&format!("{} installed", families.len()), &["cg-caption", "cg-ink-muted"]));

    let columns = gtk::Box::new(gtk::Orientation::Horizontal, space::L);
    flow(&columns);
    columns.set_homogeneous(true);

    // ---- Bundled faces + specimen ----
    let left = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let bundled_title = gtk::Label::new(Some("Bundled with Conduit"));
    bundled_title.set_xalign(0.0);
    bundled_title.add_css_class("cg-label");
    bundled_title.add_css_class("cg-ink-muted");
    left.append(&bundled_title);
    let card_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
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
    let current = wrap_label("", &["cg-caption", "cg-ink-muted"]);
    current.set_margin_top(6);
    specimen.append(&head);
    specimen.append(&body);
    specimen.append(&current);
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
        item.set_accessible_label(&name);
        // Each family previews in itself.
        l.set_attributes(Some(&family_attrs(&name, None)));
    });
    let list = gtk::ListView::new(Some(selection.clone()), Some(factory));
    list.add_css_class("cs-font-list");
    // Up and Down go through the fonts, Tab goes on to what follows.
    list.set_tab_behavior(gtk::ListTabBehavior::Item);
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
    root.append(&page_card(&columns));
    root.append(&note("The face for every label and heading. Numbers and codes stay in Google Sans Code. Changes apply at once."));

    let picker = Rc::new(FontPicker {
        ctx: ctx.clone(),
        cards,
        selection: selection.clone(),
        note: current,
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
    root.upcast()
}

// ---- Mirror and camera -----------------------------------------------------------------------------

/// Bit rates offered, in Mbit/s; a value set with the Mirror page's slider is added when it is
/// not one of these.
const BIT_RATES: [u32; 9] = [2, 4, 6, 8, 12, 16, 20, 24, 32];
const VIEWS: [&str; 2] = ["Conduit", "A separate window"];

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
    let now = format!("Now: up to {} px, {} fps, {} Mbit/s.", in_app.max_edge, in_app.fps, in_app.mbps);
    if in_app.fps_wanted.is_some() || in_app.mbps_wanted.is_some() {
        format!(
            "{now} The basic view stops at {MAX_FPS} fps and {MAX_MBPS} Mbit/s. By cable or with Screen over Wi-Fi you get \
             your choice of {fps} fps and {mbps} Mbit/s."
        )
    } else if in_app.slow_link {
        format!("{now} This link carries no more right now.")
    } else {
        now
    }
}

fn mirror_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("Phone screen and camera");
    let s = ctx.settings.borrow().clone();
    let list = switch_list();
    let says = note("");
    list.append(&mirror_part::when_app_opens_row(ctx));
    mirror_rows(ctx, &list, says.clone());
    list.append(&stay_awake_row(ctx, s.stay_awake));
    list.append(&screen_off_row(ctx, s.turn_screen_off));
    camera_rows(ctx, &list);
    mirror_part::rows(ctx, &list);
    root.append(&list);
    root.append(&says);
    root.upcast()
}

pub(crate) fn stay_awake_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "stay_awake", sym::BATTERY, "Stay awake", "The phone doesn't sleep while it is plugged in", on, |s, v| s.stay_awake = v, |_, _| {})
}

pub(crate) fn screen_off_row(ctx: &Ctx, on: bool) -> gtk::ListBoxRow {
    switch_row(ctx, "turn_screen_off", sym::DARK_MODE, "Turn the phone's screen off", "While you use it here. The phone stays unlocked", on, |s, v| s.turn_screen_off = v, |_, _| {})
}

/// What the picture is asked for and where it is shown; `note` says what that really gives.
pub(crate) fn mirror_rows(ctx: &Ctx, list: &gtk::ListBox, note: gtk::Label) {
    let preset = choice_row("mirror_quality", "tune", "Picture quality", "", &Preset::USER_CHOICES.map(Preset::title));
    let mut fps_labels = vec![mirror_prefs::AUTO_FPS.to_owned()];
    fps_labels.extend(prefs::FPS_CHOICES.iter().map(|f| format!("{f} fps")));
    let fps = choice_row("mirror_fps", sym::SPEED, "Frame rate", "", &refs(&fps_labels));
    let rate = choice_row("mirror_bit_rate", sym::BOLT, "Bit rate (Mbit/s)", "", &[]);
    let view = segment_row("mirror_view", sym::PHONE, "Open the phone's screen in", "", &VIEWS);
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
                mirror_prefs::forget_own(&mut s.extra);
            });
        }
    });
    fps.on_change(ctx, |ctx, i| {
        let picked = i.checked_sub(1).and_then(|i| prefs::FPS_CHOICES.get(i)).copied();
        ctx.update_settings(move |s| {
            mirror_prefs::write_auto_fps(&mut s.extra, picked.is_none());
            s.mirror_fps = picked.unwrap_or(s.mirror_fps);
        });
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
        preset.set(Preset::USER_CHOICES.iter().position(|p| *p == picked).unwrap_or(0));
        let f = prefs::nearest_fps(s.mirror_fps);
        let at = prefs::FPS_CHOICES.iter().position(|x| *x == f).unwrap_or(1) + 1;
        fps.set(if mirror_prefs::auto_fps(&s.extra) { 0 } else { at });
        let choices = bit_rate_choices(s.mirror_bit_rate_mbps);
        if *rates.borrow() != choices {
            let labels: Vec<String> = choices.iter().map(u32::to_string).collect();
            rates.replace(choices);
            rate.set_choices(&refs(&labels));
        }
        rate.set(rates.borrow().iter().position(|m| *m == s.mirror_bit_rate_mbps).unwrap_or(0));
        view.set(usize::from(wireless_video::prefers_scrcpy(&s.extra)));
        let q = match wireless_video::existing() {
            Some(v) => v.mirror_quality(),
            None => {
                let usb = !matches!(d.session.route, conduit_ffi::ActiveRoute::Wifi { .. });
                let fps = mirror_prefs::basic_fps(&s);
                let mut q = wireless_video::mirror_quality(picked, s.mirror_bit_rate_mbps, fps, usb, None);
                q.max_edge = mirror_prefs::basic_edge(&s, q.max_edge);
                q
            }
        };
        note.set_text(&quality_note(&q, mirror_prefs::basic_fps(&s), s.mirror_bit_rate_mbps));
    });
}

const WEBCAM_NOTE: &str = "The phone's camera as a webcam for any app";

/// The camera's rows, at the end of the mirror's, after what belongs to both.
pub(crate) fn camera_rows(ctx: &Ctx, list: &gtk::ListBox) {
    let view = segment_row("camera_view", sym::CAMERA, "Open the camera in", "", &VIEWS);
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
        sink.set_sensitive(!list.is_empty());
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

const DENSITIES: [DesktopDensity; 3] = [DesktopDensity::Compact, DesktopDensity::Standard, DesktopDensity::Large];
const STYLES: [DesktopWindowStyle; 2] = [DesktopWindowStyle::FullScreen, DesktopWindowStyle::Windowed];

/// Labels for the resolution menu and the chosen entry, the same as on the PC Mode card. A size set by hand
/// gets its own entry at the end.
pub fn resolution_choices(r: Resolution) -> (Vec<String>, usize) {
    let all = pc_sizes::choices(r);
    let at = all.iter().position(|c| *c == r).unwrap_or(0);
    (all.into_iter().map(|c| pc_sizes::label(c, None)).collect(), at)
}

/// Why "Match screen" would be better than the chosen size.
pub fn oversize_note(o: &Oversize) -> String {
    format!(
        "{} × {} is more than this screen can show ({} × {}). It looks no sharper and costs {:.1} times the work.",
        o.width, o.height, o.available_width, o.available_height, o.pixel_ratio
    )
}

fn pc_mode_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("PC Mode");
    let offer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    for c in ["px-banner", "px-note"] {
        offer.add_css_class(c);
    }
    flow(&offer);
    let words = wrap_label("", &["cg-body"]);
    words.set_hexpand(true);
    let button = PillButton::new(sym::DESKTOP, "Match screen", Role::Primary).button;
    button.set_halign(gtk::Align::Start);
    offer.append(&words);
    offer.append(&button);
    let list = switch_list();
    let says = note("");
    for w in [offer.upcast_ref::<gtk::Widget>(), list.upcast_ref(), says.upcast_ref()] {
        root.append(w);
    }
    pc_mode_rows(ctx, &list, &list, PcOffer { root: offer.upcast(), text: words, button }, says);
    root.upcast()
}

/// The offer to match the screen, shown while the chosen size is more than it can show.
pub(crate) struct PcOffer {
    pub root: gtk::Widget,
    pub text: gtk::Label,
    pub button: gtk::Button,
}

/// What the right button does, and how to get the other one.
fn click_note(c: PcModeRightClick) -> &'static str {
    match c {
        PcModeRightClick::ContextMenu => "Off opens the app's menu. With Shift it goes back",
        PcModeRightClick::Back => "The middle button goes Home. With Shift the app's menu opens",
    }
}

/// PC Mode's settings: the desktop's size and place in `list`, what it does in `more`.
pub(crate) fn pc_mode_rows(ctx: &Ctx, list: &gtk::ListBox, more: &gtk::ListBox, offer: PcOffer, note: gtk::Label) {
    let sc = crate::scrcpy_ui::get(ctx);
    let PcOffer { root: offer, text: offer_text, button: use_screen } = offer;
    let res = choice_row("pc_resolution", sym::DESKTOP, "Display resolution", "", &[]);
    let density = segment_row("pc_density", sym::APPS, "Text and window size", "", &["Compact", "Standard", "Large"]);
    let style = segment_row("pc_style", sym::SCREEN, "Window", "", &["Full screen", "Window"]);
    let monitor = choice_row("pc_monitor", sym::DEVICES, "Screen", "", &[]);
    let (audio_row, audio) = plain_switch_row("pc_audio", sym::VOLUME_UP, "Phone sound here", "PC Mode's sound plays on this computer", true);
    let (move_row, move_apps) = plain_switch_row("pc_move_apps", sym::PHONE, "Keep apps open on the phone when PC Mode ends", "Off closes them with the desktop", false);
    let (click_row, click) = plain_switch_row("pc_right_click", "mouse", "Right click goes back", "", false);
    for r in [&res, &density, &style, &monitor] {
        list.append(&r.row.row);
    }
    for r in [&audio_row, &click_row, &move_row] {
        more.append(&r.row);
    }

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
        // The entry after those is the size in use already.
        move |_, i| {
            if let Some(r) = pc_sizes::choices(Resolution::MatchScreen).get(i).copied() {
                edit(&|v| v.resolution = r);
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
    click.connect_active_notify({
        let edit = edit.clone();
        move |s| {
            let to = if s.is_active() { PcModeRightClick::Back } else { PcModeRightClick::ContextMenu };
            edit(&|v| v.right_click = to);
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
            density.set_sensitive(v.resolution == Resolution::MatchScreen);
            density.row.set_subtitle(if v.resolution == Resolution::MatchScreen { "" } else { "Set by the resolution" });
            click_row.set_subtitle(click_note(v.right_click));
            style.set(STYLES.iter().position(|x| *x == v.style).unwrap_or(0));
            click.set_active(v.right_click == PcModeRightClick::Back);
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
            note.set_text(if s.pcmode.is_active() { "Works from the next time you open PC Mode" } else { "" });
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

    let (auto_row, auto) = plain_switch_row("autostart", "power_settings_new", "Open at login", "Starts with your desktop and connects to the phone by itself", s.autostart);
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
                    Ok(()) => ctx2.update_settings(|s| crate::features::open_at_login::choose(s, on)),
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
    list.append(&hidden_row.row);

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

/// What the autostart entry starts: the AppImage this runs from, or the program.
pub(crate) fn startup_file() -> std::io::Result<PathBuf> {
    appimage_file(std::env::var_os("APPIMAGE")).map_or_else(std::env::current_exe, Ok)
}

pub(crate) fn set_autostart(on: bool) -> std::io::Result<()> {
    let path = autostart_path(std::env::var_os("XDG_CONFIG_HOME"), std::env::var_os("HOME"))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no config dir"))?;
    if !on {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = startup_file()?;
    let exe = exe.to_str().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "non-UTF-8 path"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, autostart_entry(exe))
}

/// Every release of the AppImage has another file name. Started from a newer one, "Open at Login" follows it.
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

fn tools_group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("Tool paths");
    tool_fields(ctx, &root);
    root.append(&note("Leave a path empty to find the tool on PATH. A new adb path applies to new actions and the next start."));
    root.upcast()
}

/// Where adb and scrcpy are, one field each.
pub(crate) fn tool_fields(ctx: &Ctx, fields: &gtk::Box) {
    let s = ctx.settings.borrow().clone();
    let adb = path_field("adb", sym::USB, s.adb_path.as_deref());
    {
        let ctx = ctx.clone();
        adb.on_apply(move |v| {
            ctx.update_settings(|s| s.adb_path = v);
            // The running client keeps its adb; the new path applies to new actions and the next start.
            session::locate_adb(&ctx, || {});
        });
    }
    let scrcpy = path_field("scrcpy", sym::SCREEN, s.scrcpy_path.as_deref());
    {
        let ctx = ctx.clone();
        scrcpy.on_apply(move |v| ctx.update_settings(|s| s.scrcpy_path = v));
    }
    if mac::enabled() {
        fields.append(&adb.root);
        fields.append(&scrcpy.root);
    } else {
        let list = plain_list();
        list.append(&scrcpy.root);
        list.append(&adb.root);
        fields.append(&list);
    }

    let ctx2 = ctx.clone();
    ctx.state.listen(move |_d: &StateData, ch: Changes| {
        if !ch.contains(Changes::CAPS | Changes::SETTINGS) {
            return;
        }
        adb.say(
            ctx2.adb().map(|a| a.path().as_path().display().to_string()),
            "Not found. Install android-tools (Arch, Fedora) or adb (Debian, Ubuntu).",
        );
        scrcpy.say(ctx2.scrcpy_program().map(|p| p.display().to_string()), "Not in this copy of Conduit. App windows and recordings need it.");
    });
}

/// A path entry with an Apply button (Enter applies too) and the path in use. The button wakes up
/// only when the text differs from the saved value.
struct PathField {
    root: gtk::Widget,
    /// The row it is in, and whether the tool was found; not in the new look.
    row: Option<(SettingRow, StatusChip)>,
    entry: gtk::Entry,
    apply: gtk::Button,
    in_use: gtk::Label,
    saved: Rc<RefCell<String>>,
}

impl PathField {
    fn say(&self, path: Option<String>, missing: &str) {
        if let Some((row, chip)) = &self.row {
            row.light(path.is_some());
            chip.set(if path.is_some() { "Found" } else { "Not found" }, health_of(Some(path.is_some())));
        }
        self.in_use.set_text(&path.map_or_else(|| missing.to_owned(), |p| format!("In use: {p}")));
    }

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

fn path_field(tool: &str, symbol: &str, value: Option<&str>) -> PathField {
    let new = mac::enabled();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    line.set_margin_top(8);
    let entry = gtk::Entry::new();
    entry.set_hexpand(true);
    entry.add_css_class(if new { "mac-field" } else { "cs-entry" });
    entry.set_text(value.unwrap_or(""));
    entry.set_placeholder_text(Some("Found on PATH"));
    set_accessible_label(&entry, &format!("{tool} path"), false);
    let apply = small_button("Apply", false);
    apply.set_sensitive(false);
    set_accessible_label(&apply, &format!("Apply the {tool} path"), false);
    line.append(&entry);
    line.append(&apply);
    let (root, row, in_use): (gtk::Widget, _, _) = if new {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&wrap_label(tool, &["mac-text"]));
        let in_use = wrap_label("", &["mac-small"]);
        in_use.set_margin_top(8);
        root.append(&line);
        root.append(&in_use);
        (root.upcast(), None, in_use)
    } else {
        let r = SettingRow::new(Some(symbol), tool, " ");
        r.row.set_activatable(false);
        r.row.set_focusable(false);
        r.subtitle.add_css_class("cs-path");
        let chip = StatusChip::new();
        r.set_trailing(&chip.root);
        r.add_under(&line);
        (r.row.clone().upcast(), Some((r.clone(), chip)), r.subtitle.clone())
    };
    in_use.set_selectable(true);
    let saved = Rc::new(RefCell::new(value.unwrap_or("").to_owned()));
    {
        let apply = apply.clone();
        let saved = Rc::clone(&saved);
        entry.connect_changed(move |e| apply.set_sensitive(e.text().trim() != saved.borrow().as_str()));
    }
    PathField { root, row, entry, apply, in_use, saved }
}

// ---- About ---------------------------------------------------------------------------------------

fn shortcuts_unavailable() -> gtk::Widget {
    let (root, _) = section("Keyboard shortcuts");
    let list = plain_list();
    let r = SettingRow::new(
        Some(sym::KEYBOARD),
        "Shortcuts could not be loaded",
        "They can't be edited in this session. Restart Conduit to try again.",
    );
    r.row.set_activatable(false);
    list.append(&r.row);
    root.append(&list);
    root.upcast()
}

fn about_card(ctx: &Ctx) -> gtk::Widget {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let only = StatusChip::new();
    only.set("Local only", Health::Unknown);
    crate::design::icon::set_symbol(&only.icon, sym::LOCK);
    only.icon.set_visible(true);
    let head = card_head(sym::PHONE, "About Conduit", "Your phone on this computer. No account, no server, no tracking", &only.root);
    col.append(&head);

    let cells = gtk::FlowBox::new();
    cells.add_css_class("px-tiles");
    cells.set_selection_mode(gtk::SelectionMode::None);
    cells.set_homogeneous(true);
    cells.set_row_spacing(12);
    cells.set_column_spacing(12);
    cells.set_max_children_per_line(4);
    let cell = |label: &str, value: &str| {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
        b.add_css_class("cs-cell");
        b.set_size_request(190, -1);
        b.append(&text(label, &["cg-caption", "cg-ink-muted"]));
        let v = text(value, &["cg-section-title", "cg-ink"]);
        v.set_ellipsize(gtk::pango::EllipsizeMode::End);
        v.set_tooltip_text(Some(value));
        b.append(&v);
        cells.append(&b);
        v
    };
    cell("Version", VERSION);
    let connection = cell("Connection", "Not connected");
    let peer = cell("Phone", "Not connected");
    // Nothing to press in here, and Tab would stay in it.
    cells.set_can_focus(false);
    col.append(&cells);
    col.append(&wrap_label(
        "Conduit talks only to your paired phone, by cable or over an encrypted link. Alerts, codes and what you copy \
         are shown here and never written to a log or a file.",
        &["cg-body", "cg-ink-muted"],
    ));
    let news = PillButton::new("auto_awesome", "What's new", Role::Tonal).button;
    news.set_halign(gtk::Align::Start);
    let c = ctx.clone();
    news.connect_clicked(move |_| crate::ui::whats_new::present(&c));
    col.append(&news);
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if ch.contains(Changes::SESSION) {
            let who = d.session.peer.as_ref().filter(|_| d.is_active()).map_or("Not connected", |p| p.device_model.as_str());
            peer.set_text(who);
            peer.set_tooltip_text(Some(who));
            let how = if d.is_active() { way(d) } else { "Not connected" };
            connection.set_text(how);
            connection.set_tooltip_text(Some(how));
        }
    });
    page_card(&col).upcast()
}

// ---- Building blocks --------------------------------------------------------------------------------
// Shared with the theme studio and the shortcut editor (`pub(crate)`), styled by [`ensure_css`].

/// Settings-only styles on top of the design system's `cg-*` classes (named colours only).
const CSS: &str = r#"
/* A group of rows: 24 px outer corners, 6 px inner ones, 2 px apart. */
list.cs-group { background: none; border: none; box-shadow: none; }
list.cs-group > row { margin-bottom: 2px; }
list.cs-group > row:first-child { border-top-left-radius: 24px; border-top-right-radius: 24px; }
list.cs-group > row:last-child { margin-bottom: 0; border-bottom-left-radius: 24px; border-bottom-right-radius: 24px; }
list.cs-group > row.activatable:hover { background-color: @cg_raised; }
list.cs-group > row:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
.cs-card { padding: 22px; }
.cs-well { border-radius: 20px; background-color: @cg_tile; }
.cs-cell { padding: 14px; border-radius: 16px; background-color: @cg_tile; }
.cs-hero { background-color: @cg_lens_accent; color: @cg_on_accent; }
.cs-fact-key { min-width: 96px; }
.cs-path { font-family: "Google Sans Code", monospace; font-size: 12px; }
.cs-status {
  padding: 6px 12px;
  border-radius: 999px;
  background-color: @cg_tile;
  color: @cg_ink_muted;
  font-size: 11px;
  font-weight: 500;
}
.cs-status.cs-ok { background-color: @cg_lens_accent; color: @cg_on_accent; }
.cs-status.cs-attention { background-color: @cg_error_bg; color: @cg_error_fg; }
dropdown.cs-dropdown > button, button.cs-keycap {
  min-height: 34px;
  padding: 0 12px 0 14px;
  border-radius: 999px;
  background-color: @cg_tile;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_ink;
  font-size: 13px;
  font-weight: 500;
}
dropdown.cs-dropdown > button:hover, button.cs-keycap:hover { background-color: @cg_raised; }
button.cs-keycap { min-width: 84px; padding: 0 14px; }
button.cs-keycap, button.cs-keycap .keycap { font-family: "Google Sans Code", monospace; font-size: 13px; font-weight: 600; }
button.cs-keycap .keycap { min-width: 0; min-height: 0; padding: 0; margin: 0; border: none; border-radius: 0; background: none; box-shadow: none; color: inherit; }
button.cs-keycap.cs-warn-text .keycap { color: @cg_error; }
button.cs-keycap.cs-recording { background-color: @cg_lens_accent; color: @cg_on_accent; }
entry.cs-entry, searchentry.cs-entry {
  min-height: 38px;
  padding: 0 14px;
  border-radius: 999px;
  background-color: @cg_tile;
  box-shadow: none;
  border: none;
  outline: none;
  font-size: 14px;
  color: @cg_ink;
}
entry.cs-entry > text > placeholder { color: @cg_ink_muted; opacity: 1; }
entry.cs-entry:focus-within, searchentry.cs-entry:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
/* On the page itself. */
entry.cs-entry.cs-on-page { background-color: @cg_card; }
.cs-warn-text { color: @cg_error; }
/* It has the focus when the page opens: a thin line, not a full ring. */
entry.cs-entry.cs-find { min-height: 36px; }
entry.cs-entry.cs-find:focus-within { box-shadow: inset 0 0 0 1px alpha(@cg_ink, 0.22); }
list.cs-results { background: none; }
list.cs-results > row { min-height: 40px; padding: 6px 12px; border-radius: 12px; }
list.cs-results > row:hover { background-color: alpha(@cg_ink, 0.07); }
list.cs-results > row:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
/* The list of the groups. */
button.cs-tab { min-height: 36px; padding: 0 16px 0 12px; border: none; border-radius: 999px; background: none; box-shadow: none; color: @cg_ink_body; }
button.cs-tab:hover { background-color: @cg_card; }
button.cs-tab:checked { background-color: @cg_card; color: @cg_ink; }
button.cs-tab:checked .cg-icon, button.cs-tab:checked label { color: @cg_accent_ink; font-weight: 600; }
/* Just looked for: marked for a moment. */
.cs-found { outline: 2px solid @cg_lens_accent; outline-offset: -2px; border-radius: 24px; }
button.cs-keycap:focus-visible, dropdown.cs-dropdown > button:focus-visible {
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

/// A part of the page: its name in capitals, with room at the end, over what belongs to it.
pub(crate) fn section(title: &str) -> (gtk::Box, gtk::Box) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let t = text(&title.to_uppercase(), &["cg-caption", "cg-ink-muted"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    t.set_wrap(true);
    t.set_hexpand(true);
    set_accessible_label(&t, title, false);
    head.append(&t);
    root.append(&head);
    (root, head)
}

/// What should be known about a group, under it.
pub(crate) fn note(s: &str) -> gtk::Label {
    let l = wrap_label(s, &["cg-caption", "cg-ink-muted"]);
    l.set_margin_start(4);
    l.set_margin_end(4);
    l
}

/// The Mac's larger cards (Wallpaper & Style, About).
pub(crate) fn page_card(child: &gtk::Box) -> crate::design::GlassSurface {
    child.add_css_class("cg-card");
    child.add_css_class("cs-card");
    pixel::card(child, 28.0)
}

/// The head of such a card: a filled circle, title and line, and `end` at the end.
pub(crate) fn card_head(symbol: &str, title: &str, line: &str, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let (circle, _) = pixel::circle(symbol, 48, 24, true);
    circle.add_css_class("cs-hero");
    circle.set_valign(gtk::Align::Start);
    let words = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    flow(&words);
    words.set_hexpand(true);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_hexpand(true);
    let t = wrap_label(title, &["cg-title", "cg-ink"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    col.append(&t);
    col.append(&wrap_label(line, &["cg-body", "cg-ink-muted"]));
    end.set_halign(gtk::Align::Start);
    end.set_valign(gtk::Align::Center);
    words.append(&col);
    words.append(end);
    row.append(&circle);
    row.append(&words);
    row
}

/// A row of a group with anything in it.
fn bare_row(child: &impl IsA<gtk::Widget>) -> gtk::ListBoxRow {
    let row = row::new();
    row.add_css_class("px-row");
    row.set_child(Some(child));
    row.set_activatable(false);
    row.set_focusable(false);
    row
}

/// A row of a group: icon in a circle, title, wrapping line, and what belongs to it at the end (under the
/// text on a narrow page; a switch stays at the end).
#[derive(Clone)]
pub(crate) struct SettingRow {
    pub row: gtk::ListBoxRow,
    pub title: gtk::Label,
    pub subtitle: gtk::Label,
    /// The circle and its symbol; not in the new look.
    badge: Option<(gtk::CenterBox, gtk::Widget)>,
    trailing: gtk::Box,
    end: gtk::Box,
}

impl SettingRow {
    /// The symbol is only drawn in the old look.
    pub(crate) fn new(symbol: Option<&str>, title: &str, subtitle: &str) -> SettingRow {
        if mac::enabled() {
            let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let r = mac::Row::new(title).subtitle(subtitle).wrap().trailing(&trailing);
            return SettingRow { row: r.root, badge: None, title: r.title, subtitle: r.subtitle, end: trailing.clone(), trailing };
        }
        let line = gtk::Grid::new();
        line.set_column_spacing(14);
        line.set_row_spacing(12);
        let badge = symbol.map(|s| pixel::circle(s, 40, 19, false));
        if let Some((circle, _)) = &badge {
            line.attach(circle, 0, 0, 1, 1);
        }
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let t = wrap_label(title, &["cg-section-title", "cg-ink"]);
        let s = wrap_label(subtitle, &["cg-body", "cg-ink-muted"]);
        s.set_visible(!subtitle.is_empty());
        col.append(&t);
        col.append(&s);
        line.attach(&col, 1, 0, 1, 1);
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        trailing.add_css_class("cs-flow");
        trailing.set_visible(false);
        line.attach(&trailing, 2, 0, 1, 1);
        let end = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        end.set_visible(false);
        line.attach(&end, 3, 0, 1, 1);
        for b in [&trailing, &end] {
            b.set_valign(gtk::Align::Center);
        }
        stand(trailing.upcast_ref(), NARROW.with(Cell::get));
        SettingRow { row: bare_row(&line), badge, title: t, subtitle: s, trailing, end }
    }

    pub(crate) fn set_trailing(&self, w: &impl IsA<gtk::Widget>) {
        for b in [&self.trailing, &self.end] {
            while let Some(c) = b.first_child() {
                b.remove(&c);
            }
        }
        self.append_trailing(w);
    }

    /// A switch also lights the circle while it is on.
    pub(crate) fn append_trailing(&self, w: &impl IsA<gtk::Widget>) {
        let Some(sw) = w.upcast_ref::<gtk::Widget>().downcast_ref::<gtk::Switch>() else {
            self.trailing.set_visible(true);
            return self.trailing.append(w);
        };
        self.append_end(sw);
        self.light(sw.is_active());
        if let Some(badge) = self.badge.clone() {
            sw.connect_active_notify(move |s| light(&badge, s.is_active()));
        }
    }

    /// At the end of the row, however narrow the page is.
    pub(crate) fn append_end(&self, w: &impl IsA<gtk::Widget>) {
        self.end.set_visible(true);
        self.end.append(w);
    }

    /// Under the text.
    pub(crate) fn add_under(&self, w: &impl IsA<gtk::Widget>) {
        if let Some(col) = self.title.parent().and_downcast::<gtk::Box>() {
            col.append(w);
        }
        // While it shows, the row is tall: the circle and the control stay beside the title.
        let sides: Vec<gtk::Widget> =
            self.badge.iter().map(|(c, _)| c.clone().upcast()).chain([self.trailing.clone().upcast()]).collect();
        let place = move |shown: bool| {
            for s in &sides {
                s.set_valign(if shown { gtk::Align::Start } else { gtk::Align::Center });
            }
        };
        place(w.get_visible());
        w.connect_visible_notify(move |w| place(w.get_visible()));
    }

    /// The circle's symbol filled and in the accent: on, granted or in use.
    pub(crate) fn light(&self, on: bool) {
        if let Some(b) = &self.badge {
            light(b, on);
        }
    }

    pub(crate) fn set_title(&self, s: &str) {
        self.title.set_text(s);
        set_accessible_label(&self.row, s, false);
    }

    /// Sets the subtitle and hides it when empty.
    pub(crate) fn set_subtitle(&self, s: &str) {
        self.subtitle.set_text(s);
        self.subtitle.set_visible(!s.is_empty());
    }
}

fn light((circle, icon): &(gtk::CenterBox, gtk::Widget), on: bool) {
    pixel::toggle_class(circle, "px-lit", on);
    crate::design::icon::set_fill(icon, if on { 1.0 } else { 0.0 });
}

fn refs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// A menu, or all choices side by side.
enum Picker {
    Menu(gtk::DropDown),
    Segments(Rc<SegmentedControl>),
}

/// A row with one choice of a few at its end.
pub(crate) struct ChoiceRow {
    pub row: SettingRow,
    picker: Picker,
    syncing: Rc<Cell<bool>>,
}

/// How Home shows Now Playing.
fn home_player_row(ctx: &Ctx) -> SettingRow {
    use crate::ui::now_playing::Style;
    let r = segment_row(
        "home_player",
        sym::MUSIC,
        "Now playing on Home",
        "Horizontal: across the top. Vertical: a tall card at the side, in a wide window.",
        &["Horizontal", "Vertical"],
    );
    r.row.light(true);
    r.set(Style::ALL.iter().position(|s| *s == Style::get(ctx)).unwrap_or(0));
    r.on_change(ctx, |ctx, i| {
        if let Some(s) = Style::ALL.get(i) {
            s.set(ctx);
        }
    });
    r.row
}

fn picker_row(id: &str, symbol: &str, title: &str, subtitle: &str, picker: Picker) -> ChoiceRow {
    let row = SettingRow::new(Some(symbol), title, subtitle);
    row.row.set_widget_name(id);
    row.row.set_activatable(false);
    row.row.set_focusable(false);
    match &picker {
        Picker::Menu(d) => {
            set_accessible_label(d, title, false);
            row.set_trailing(d);
        }
        Picker::Segments(s) => {
            set_accessible_label(&s.root, title, false);
            row.set_trailing(&s.root);
        }
    }
    ChoiceRow { row, picker, syncing: Rc::default() }
}

/// The choices in a menu, for many or changing ones.
pub(crate) fn choice_row(id: &str, symbol: &str, title: &str, subtitle: &str, choices: &[&str]) -> ChoiceRow {
    let menu = gtk::DropDown::from_strings(choices);
    menu.add_css_class(if mac::enabled() { "ms-choice" } else { "cs-dropdown" });
    menu.set_valign(gtk::Align::Center);
    picker_row(id, symbol, title, subtitle, Picker::Menu(menu))
}

/// Two or three fixed choices side by side; a menu in the new look.
fn segment_row(id: &str, symbol: &str, title: &str, subtitle: &str, choices: &[&str]) -> ChoiceRow {
    if mac::enabled() {
        return choice_row(id, symbol, title, subtitle, choices);
    }
    picker_row(id, symbol, title, subtitle, Picker::Segments(SegmentedControl::new(choices, 0)))
}

impl ChoiceRow {
    /// Calls `f` with the picked entry; not for [`set`](Self::set).
    fn on_change(&self, ctx: &Ctx, f: impl Fn(&Ctx, usize) + 'static) {
        let (ctx, syncing) = (ctx.clone(), Rc::clone(&self.syncing));
        let picked = move |i: usize| {
            if !syncing.get() {
                f(&ctx, i);
            }
        };
        match &self.picker {
            Picker::Menu(d) => {
                d.connect_selected_notify(move |d| {
                    if d.selected() != gtk::INVALID_LIST_POSITION {
                        picked(d.selected() as usize);
                    }
                });
            }
            Picker::Segments(s) => s.connect_changed(picked),
        }
    }

    fn set(&self, i: usize) {
        let was = self.syncing.replace(true);
        match &self.picker {
            Picker::Menu(d) if d.selected() as usize != i => d.set_selected(i as u32),
            Picker::Segments(s) if s.selected() != Some(i) => s.set_selected(i),
            _ => {}
        }
        self.syncing.set(was);
    }

    fn set_sensitive(&self, on: bool) {
        match &self.picker {
            Picker::Menu(d) => d.set_sensitive(on),
            Picker::Segments(s) => s.root.set_sensitive(on),
        }
    }

    /// Replaces the entries of a menu when they differ.
    fn set_choices(&self, choices: &[&str]) {
        let Picker::Menu(d) = &self.picker else { return };
        let same = d.model().and_downcast::<gtk::StringList>().is_some_and(|m| {
            m.n_items() as usize == choices.len()
                && choices.iter().enumerate().all(|(i, c)| m.string(i as u32).is_some_and(|s| s == *c))
        });
        if !same {
            let was = self.syncing.replace(true);
            d.set_model(Some(&gtk::StringList::new(choices)));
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

/// A word about how something is; it is not a button.
pub(crate) struct StatusChip {
    pub root: gtk::Box,
    icon: gtk::Widget,
    label: gtk::Label,
    /// Without a symbol before the word.
    plain: bool,
}

impl StatusChip {
    pub(crate) fn plain() -> StatusChip {
        StatusChip { plain: true, ..StatusChip::new() }
    }

    /// With a tick or a warning sign while it is one or the other.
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
            return StatusChip { root, icon: dot.upcast(), label, plain: false };
        }
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        root.add_css_class("cs-status");
        root.set_valign(gtk::Align::Center);
        root.set_halign(gtk::Align::Start);
        let icon = crate::design::icon("check_circle", 15, true);
        icon.set_valign(gtk::Align::Center);
        icon.set_visible(false);
        let label = gtk::Label::new(None);
        label.set_valign(gtk::Align::Center);
        root.append(&icon);
        root.append(&label);
        StatusChip { root, icon, label, plain: false }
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
        pixel::toggle_class(&self.root, "cs-ok", h == Health::Ok);
        pixel::toggle_class(&self.root, "cs-attention", h == Health::Attention);
        crate::design::icon::set_symbol(&self.icon, if h == Health::Ok { "check_circle" } else { "warning" });
        self.icon.set_visible(!self.plain && h != Health::Unknown);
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
        assert!(font_note(&sys, false).contains("uses Plus Jakarta Sans"));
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
        assert!(lan_line(&d).contains("off in the phone"));
        assert_eq!(short_id("abcdef0123456789"), "abcdef01");
    }

    #[test]
    fn the_first_group_is_honest_about_pairing() {
        let mut d = StateData::default();
        let v = hero_view(&d);
        assert!(!v.paired);
        assert_eq!(v.route, "Offline");

        d.paired = Some(None);
        let v = hero_view(&d);
        assert_eq!(v.meta, "No phone paired");
        assert!(!v.paired);

        d.paired = Some(Some(crate::state::PairedSummary {
            peer_id: "0123456789abcdef".into(),
            name: String::new(),
            last_lan_host: None,
        }));
        let v = hero_view(&d);
        assert!(v.paired);
        assert_eq!(v.meta, "Unnamed phone · paired");
        assert!(v.lead.starts_with("Not connected."));
    }

    #[test]
    fn the_demo_is_labelled() {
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
    fn the_search_follows_the_groups() {
        let mut places: Vec<_> = INDEX.iter().map(|e| e.place).collect();
        places.dedup();
        assert_eq!(places, GROUPS.map(|g| g.0), "every group, each once and in page order");
        assert_eq!(group_at(&[0.0, 400.0, 900.0], 0.0, 1000.0), 0);
        assert_eq!(group_at(&[0.0, 400.0, 900.0], 400.0, 1000.0), 1);
        assert_eq!(group_at(&[0.0, 400.0, 1200.0], 1000.0, 1000.0), 2, "the last ones are too short to reach the top");
    }

    #[test]
    fn the_quality_note_tells_the_truth() {
        let q = wireless_video::mirror_quality(Preset::Balanced, 8, 60, false, None);
        assert_eq!(quality_note(&q, 60, 8), "Now: up to 1600 px, 60 fps, 8 Mbit/s.");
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
        // One size, several densities: the saved one is the one that shows.
        for (i, (width, height, dpi)) in pc_sizes::FIXED.into_iter().enumerate() {
            assert_eq!(resolution_choices(Resolution::Fixed { width, height, dpi }).1, i + 1);
        }
        let (labels, at) = resolution_choices(Resolution::Fixed { width: 1600, height: 900, dpi: 130 });
        assert_eq!(labels[at], "1600 × 900 · 130 dpi");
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
        assert_eq!(status_word(Some(false)), "Not allowed");
        assert_eq!(status_word(Some(true)), "Allowed");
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
        assert_eq!(permissions_summary(&[Some(true), Some(true)]).as_deref(), Some("All allowed"));
        assert_eq!(permissions_summary(&[Some(true), Some(false), None]).as_deref(), Some("1 of 3 allowed"));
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
