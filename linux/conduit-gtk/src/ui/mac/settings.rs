//! Settings of the new look: one page for each group, "Phone and appearance" first (the approved
//! picture). Every group is one click away under "All settings" in the toolbar, where one can also
//! search, and in the list at the end of the first page. The rows and what they do are shared with
//! the old page (`ui/settings.rs`); [`groups`] arranges them.
//!
//! Every row has an id (its widget name). [`show`] opens the group it is in, scrolls to it and marks
//! it for a moment; [`INDEX`] is what the search and Ctrl+K know.

mod groups;
mod look;

use crate::design::icon::sym;
use crate::design::mac::{self, ic, tokens, Page, Tint, ToolGroup};
use crate::design::widgets::command::CommandBar;
use crate::design::widgets::{set_accessible_label, text};
use crate::ui::settings::{entry, scroll_to, search_in, Entry};
use crate::ui::{Ctx, Section};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Look,
    Connection,
    Mirror,
    PcMode,
    Notifications,
    Clipboard,
    Files,
    Shortcuts,
    General,
    About,
}

impl Group {
    pub const ALL: [Group; 10] = [
        Group::Look,
        Group::Connection,
        Group::Mirror,
        Group::PcMode,
        Group::Notifications,
        Group::Clipboard,
        Group::Files,
        Group::Shortcuts,
        Group::General,
        Group::About,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Group::Look => "look",
            Group::Connection => "phones",
            Group::Mirror => "mirror",
            Group::PcMode => "pc",
            Group::Notifications => "notifications",
            Group::Clipboard => "clipboard",
            Group::Files => "files",
            Group::Shortcuts => "shortcuts",
            Group::General => "general",
            Group::About => "about",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Group::Look => LOOK,
            Group::Connection => CONNECTION,
            Group::Mirror => MIRROR,
            Group::PcMode => PC_MODE,
            Group::Notifications => NOTIFICATIONS,
            Group::Clipboard => CLIPBOARD,
            Group::Files => FILES,
            Group::Shortcuts => SHORTCUTS,
            Group::General => GENERAL,
            Group::About => ABOUT,
        }
    }

    fn about(self) -> &'static str {
        match self {
            Group::Look => "Where the phone is shown, light and dark, motion.",
            Group::Connection => "Pairing, USB and Wi-Fi, permissions, control from the phone.",
            Group::Mirror => "Picture quality, screen and sleep, webcam.",
            Group::PcMode => "Resolution, window, sound and mouse.",
            Group::Notifications => "Alerts, calls and private apps.",
            Group::Clipboard => "Copy on one device, paste on the other.",
            Group::Files => "The phone in your file manager.",
            Group::Shortcuts => "Every key, in the app and everywhere else.",
            Group::General => "Starting Conduit, this computer, programs it uses.",
            Group::About => "Version and privacy.",
        }
    }

    fn icon(self) -> (&'static str, &'static str) {
        match self {
            Group::Look => (ic::PANE, sym::SETTINGS),
            Group::Connection => (ic::PHONE, sym::PHONE),
            Group::Mirror => (ic::CAMERA, sym::CAMERA),
            Group::PcMode => (ic::DESKTOP, sym::DESKTOP),
            Group::Notifications => (ic::BELL, sym::ALERTS),
            Group::Clipboard => (ic::CLIPBOARD, sym::CLIPBOARD),
            Group::Files => (ic::FOLDER, sym::FILES),
            Group::Shortcuts => (ic::KEYBOARD, sym::KEYBOARD),
            Group::General => (ic::SETTINGS, sym::SETTINGS),
            Group::About => (ic::INFO, sym::INFO),
        }
    }

    /// The group a setting, a panel of the old page or a group's own id belongs to.
    pub fn of(id: &str) -> Option<Group> {
        if let Some(g) = Group::ALL.into_iter().find(|g| g.id() == id) {
            return Some(g);
        }
        if let Some(e) = INDEX.iter().find(|e| e.id == id) {
            return Group::ALL.into_iter().find(|g| g.title() == e.place);
        }
        Some(match id {
            "hero" | "idle_disarm" | "phone_setup" | "link_facts" => Group::Connection,
            "font" => Group::Look,
            "keyboard" => Group::Shortcuts,
            "alerts" | "test_alert" => Group::Notifications,
            "mirroring" | "mirror" | "game_controllers" => Group::Mirror,
            "pcmode" => Group::PcMode,
            "startup" => Group::General,
            _ => return None,
        })
    }
}

const LOOK: &str = "Phone and appearance";
const CONNECTION: &str = "Connection and phones";
const MIRROR: &str = "Mirror and camera";
const PC_MODE: &str = "PC Mode";
const NOTIFICATIONS: &str = "Notifications";
const CLIPBOARD: &str = "Clipboard";
const FILES: &str = "Files";
const SHORTCUTS: &str = "Shortcuts";
const GENERAL: &str = "General";
const ABOUT: &str = "About";

/// Every setting the search finds, in page order.
const INDEX: &[Entry] = &[
    entry(LOOK, "phone_place", "Where to show the phone", "pane beside own window open hide always visible"),
    entry(LOOK, "pane_side", "Side of the phone pane", "left right"),
    entry(LOOK, "pane_per_page", "Remember for each page", "phone pane shown hidden"),
    entry(LOOK, "pane_buttons", "Phone buttons", "back home recents hover always toolbar"),
    entry(LOOK, "pane_on_top", "Keep its own window on top", "phone above others"),
    entry(LOOK, "appearance", "Appearance", "dark light automatic theme colour color night"),
    entry(LOOK, "home_player", "Now Playing on Home", "music player media tall side top artwork"),
    entry(LOOK, "reduce_motion", "Reduce motion", "animation effects accessibility"),
    entry(CONNECTION, "phone", "Your phones", "paired device rename unpair forget switch add pair qr code"),
    entry(CONNECTION, "auto_switch_phone", "Switch automatically", "nearby other phone"),
    entry(CONNECTION, "auto_pair_over_usb", "Pair automatically over USB", "cable plug in zero click trust"),
    entry(CONNECTION, "find_phone_behind_router", "Find phone behind a router", "tether ethernet network extender hop"),
    entry(CONNECTION, "connection", "Connection mode", "usb cable wi-fi wifi wireless automatic transport route"),
    entry(CONNECTION, "link_facts", "Link and encryption", "keys pairing keyring latency address wi-fi wifi android version model"),
    entry(CONNECTION, "wireless", "Screen over Wi-Fi", "wireless scrcpy adb arm disarm bridge wi-fi wifi"),
    entry(CONNECTION, "permissions", "Phone permissions", "notification access all files restricted settings grant"),
    entry(CONNECTION, "remote", "Let this phone control this computer", "remote touchpad keyboard mouse input allow"),
    entry(CONNECTION, "firewall", "Firewall", "ufw firewalld port blocked pairing"),
    entry(MIRROR, "mirror_when_app_opens", "Turn on Mirror when app opens", "automatic start launch login by itself screen phone"),
    entry(MIRROR, "broken_screen", "This phone's screen is broken", "cracked dead dark black touch display damaged mirror opens by itself"),
    entry(MIRROR, "mirror_quality", "Mirror quality", "preset resolution sharp data saver balanced picture"),
    entry(MIRROR, "mirror_fps", "Frame rate", "fps hz smooth 120 60"),
    entry(MIRROR, "mirror_bit_rate", "Bit rate", "mbit bandwidth"),
    entry(MIRROR, "mirror_view", "Show the mirror in", "scrcpy window app"),
    entry(MIRROR, "stream_meter", "Show stream numbers", "meter latency delay lag statistics"),
    entry(MIRROR, "stay_awake", "Stay awake", "sleep screen timeout"),
    entry(MIRROR, "turn_screen_off", "Turn the phone's screen off", "dark display"),
    entry(MIRROR, "camera_view", "Show the camera in", "scrcpy window app"),
    entry(MIRROR, "webcam", "Webcam device", "v4l2loopback video call camera"),
    entry(PC_MODE, "pc_resolution", "Resolution", "desktop display size match screen 4k 1080p"),
    entry(PC_MODE, "pc_density", "Text and window size", "density scale dpi compact large"),
    entry(PC_MODE, "pc_style", "Window", "full screen windowed borderless"),
    entry(PC_MODE, "pc_monitor", "Monitor", "display screen"),
    entry(PC_MODE, "pc_audio", "Play sound here", "audio speakers"),
    entry(PC_MODE, "pc_move_apps", "Keep apps when it ends", "move apps to phone close"),
    entry(PC_MODE, "pc_right_click", "Right click", "mouse context menu back"),
    entry(NOTIFICATIONS, "floating_alerts", "Floating alerts", "notifications desktop toast popup"),
    entry(NOTIFICATIONS, "calls", "Call alerts", "incoming answer decline ringing"),
    entry(NOTIFICATIONS, "call_sound", "Record calls, talk through this computer", "recording calls voice hands-free folder where saved turn off disable"),
    entry(NOTIFICATIONS, "call_devices", "Sound of calls on this computer", "microphone speaker headphones headset input output device choose"),
    entry(NOTIFICATIONS, "hide_sensitive_apps", "Hide sensitive apps", "bank wallet authenticator privacy redact"),
    entry(NOTIFICATIONS, "screenshot_popups", "Screenshot popups", "preview picture"),
    entry(NOTIFICATIONS, "muted_apps", "Muted apps", "silence quiet block"),
    entry(CLIPBOARD, "clipboard_autosync", "Clipboard auto-sync", "copy paste"),
    entry(CLIPBOARD, "auto_copy_screenshots", "Auto-copy photos and screenshots", "clipboard picture image"),
    entry(CLIPBOARD, "save_new_pictures", "Save new photos and screenshots by itself", "backup folder pictures camera keep"),
    entry(FILES, "mount", "Phone in your file manager", "mount fuse folder browse unmount"),
    entry(SHORTCUTS, "keyboard", "Keyboard shortcuts", "keys bindings hotkey global hyprland"),
    entry(GENERAL, "start_hidden", "Start in the background", "tray hidden"),
    entry(GENERAL, "autostart", "Start at login", "autostart boot"),
    entry(GENERAL, "computer", "This computer", "health missing install tray keyring fuse clipboard tools webcam"),
    entry(GENERAL, "tools", "Tool paths", "adb scrcpy path program location"),
    entry(ABOUT, "about", "About Conduit", "version privacy telemetry account"),
];

/// A row whose control moves under its words when there is little room.
type Line = glib::WeakRef<gtk::Box>;

/// The lines of the page and whether it is narrow now.
#[derive(Default)]
pub(super) struct Room {
    lines: RefCell<Vec<Line>>,
    tight: Cell<bool>,
}

/// Below this the wide controls stand under their words.
const TIGHT_W: f64 = 520.0;

impl Room {
    pub(super) fn add(&self, line: &gtk::Box) {
        self.lines.borrow_mut().push(line.downgrade());
        turn(line, self.tight.get());
    }

    fn set(&self, tight: bool) {
        if self.tight.replace(tight) != tight {
            for l in self.lines.borrow().iter().filter_map(|l| l.upgrade()) {
                turn(&l, tight);
            }
        }
    }
}

fn turn(line: &gtk::Box, tight: bool) {
    line.set_orientation(if tight { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
    line.set_spacing(if tight { 8 } else { 12 });
    // The control starts at the left, under the words.
    if let Some(last) = line.last_child() {
        last.set_halign(if tight { gtk::Align::Start } else { gtk::Align::Fill });
    }
}

struct Settings {
    ctx: Ctx,
    page: Weak<Page>,
    stack: gtk::Stack,
    built: RefCell<HashMap<&'static str, gtk::Widget>>,
    current: Cell<Group>,
    room: Rc<Room>,
    back: gtk::Widget,
}

thread_local!(static OPEN: RefCell<Weak<Settings>> = const { RefCell::new(Weak::new()) });

impl Settings {
    fn open(self: &Rc<Self>, g: Group) {
        let Some(page) = self.page.upgrade() else { return };
        let new = !self.built.borrow().contains_key(g.id());
        if new {
            let w = match g {
                Group::Look => {
                    let me = Rc::downgrade(self);
                    look::build(&self.ctx, &self.room, move |g| {
                        if let Some(s) = me.upgrade() {
                            s.open(g);
                        }
                    })
                }
                _ => groups::build(&self.ctx, g, &self.room),
            };
            self.stack.add_named(&w, Some(g.id()));
            self.built.borrow_mut().insert(g.id(), w.upcast());
        }
        let changed = self.current.replace(g) != g;
        self.stack.set_visible_child_name(g.id());
        page.set_title(g.title());
        page.set_leading((g != Group::Look).then_some(&self.back));
        if let Some(s) = page.scroller.as_ref().filter(|_| changed) {
            s.vadjustment().set_value(0.0);
        }
    }

    fn find(self: &Rc<Self>, id: &str) {
        let Some(g) = Group::of(id) else {
            log::warn!("settings: nothing named {id}");
            return;
        };
        self.open(g);
        if g.id() == id {
            return;
        }
        let (me, id) = (Rc::downgrade(self), id.to_owned());
        // After the group has been laid out.
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            let page = me.upgrade().and_then(|s| s.page.upgrade());
            if let Some(s) = page.and_then(|p| p.scroller.clone()) {
                scroll_to(&s, &id);
            }
        });
    }
}

/// Opens Settings at a group or a setting.
pub fn show(ctx: &Ctx, id: &str) {
    ctx.navigate(Section::Settings);
    if let Some(s) = OPEN.with(|o| o.borrow().upgrade()) {
        s.find(id);
    }
}

/// Every group and setting for Ctrl+K; they are listed once something is typed.
pub fn register_commands(ctx: &Ctx, bar: &CommandBar) {
    for g in Group::ALL {
        let c = ctx.clone();
        // "Notifications" alone is the page.
        bar.add_quiet(g.icon().1, &format!("{} settings", g.title()), "Settings", "preferences options", move || show(&c, g.id()));
    }
    for e in INDEX {
        let symbol = Group::of(e.id).map_or(sym::SETTINGS, |g| g.icon().1);
        let c = ctx.clone();
        bar.add_quiet(symbol, e.title, &format!("Settings, {}", e.place), &format!("settings {}", e.words), move || show(&c, e.id));
    }
}

/// "All settings": a search field over the list of groups, which gives way to what is found.
fn finder(me: &Rc<Settings>) -> gtk::Popover {
    let field = mac::search_field("Search settings");
    let list = gtk::ListBox::new();
    list.add_css_class("ms-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let nothing = mac::wrapped(mac::small(""));
    nothing.set_margin_start(10);
    nothing.set_margin_bottom(6);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.append(&list);
    col.append(&nothing);
    let scroll = gtk::ScrolledWindow::new();
    scroll.add_css_class("mac-scroll");
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(420);
    scroll.set_child(Some(&col));
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_size_request(340, -1);
    root.append(&field);
    root.append(&scroll);
    let pop = mac::tool_popover(&root);
    pop.add_css_class("ms-find");
    pop.set_halign(gtk::Align::End);
    pop.update_property(&[gtk::accessible::Property::Label("All settings")]);

    let fill: Rc<dyn Fn(&str)> = {
        let (list, nothing, me) = (list.downgrade(), nothing.downgrade(), Rc::downgrade(me));
        Rc::new(move |q: &str| {
            let (Some(list), Some(nothing), Some(me)) = (list.upgrade(), nothing.upgrade(), me.upgrade()) else { return };
            list.remove_all();
            let row = |id: &str, path: &'static str, title: &str, place: &str, on: bool| {
                let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                b.append(&mac::tinted(path, 18, Tint::Muted));
                let t = mac::value(title);
                t.set_ellipsize(gtk::pango::EllipsizeMode::End);
                t.set_hexpand(true);
                b.append(&t);
                if !place.is_empty() {
                    let p = text(place, &["mac-tiny"]);
                    p.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    b.append(&p);
                }
                if on {
                    b.append(&mac::icon(ic::CHECK, 14).weight(2.4));
                }
                let r = gtk::ListBoxRow::new();
                r.set_child(Some(&b));
                r.set_widget_name(id);
                set_accessible_label(&r, &if place.is_empty() { title.to_owned() } else { format!("{title}, {place}") }, false);
                list.append(&r);
            };
            if q.trim().is_empty() {
                for g in Group::ALL {
                    row(g.id(), g.icon().0, g.title(), "", g == me.current.get());
                }
                nothing.set_visible(false);
                return;
            }
            let hits = search_in(INDEX, q);
            for e in &hits {
                row(e.id, Group::of(e.id).map_or(ic::SETTINGS, |g| g.icon().0), e.title, e.place, false);
            }
            nothing.set_visible(hits.is_empty());
            nothing.set_text(&format!("No setting matches \u{201c}{}\u{201d}.", q.trim()));
        })
    };
    let go: Rc<dyn Fn(&str)> = {
        let (pop, me) = (pop.downgrade(), Rc::downgrade(me));
        Rc::new(move |id: &str| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            if let Some(s) = me.upgrade() {
                s.find(id);
            }
        })
    };
    let f = Rc::clone(&fill);
    field.connect_search_changed(move |e| f(&e.text()));
    let l = list.downgrade();
    let g = Rc::clone(&go);
    field.connect_activate(move |e| {
        if let Some(r) = l.upgrade().and_then(|l| l.row_at_index(0)).filter(|_| !e.text().trim().is_empty()) {
            g(&r.widget_name());
        }
    });
    let p = pop.downgrade();
    field.connect_stop_search(move |_| {
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
    });
    // Down goes from the field into the list.
    let keys = gtk::EventControllerKey::new();
    let l = list.downgrade();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, _| match l.upgrade().and_then(|l| l.row_at_index(0)) {
        Some(r) if key == gdk::Key::Down => {
            r.grab_focus();
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    });
    field.add_controller(keys);
    list.connect_row_activated(move |_, r| go(&r.widget_name()));
    let e = field.downgrade();
    fill("");
    pop.connect_show(move |_| {
        if let Some(e) = e.upgrade() {
            e.set_text("");
            fill("");
            e.grab_focus();
        }
    });
    pop
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    super::style::install();
    let page = Page::with_width(Group::Look.title(), tokens::SETTINGS_W);
    let stack = gtk::Stack::new();
    stack.set_vhomogeneous(false);
    stack.set_hhomogeneous(false);
    stack.set_margin_top(8);
    page.add(&stack);
    let back = ToolGroup::new();
    back.button(ic::BACK, "Back to Phone and appearance", || {
        if let Some(s) = OPEN.with(|o| o.borrow().upgrade()) {
            s.open(Group::Look);
        }
    });
    let me = Rc::new(Settings {
        ctx: ctx.clone(),
        page: Rc::downgrade(&page),
        stack,
        built: RefCell::default(),
        current: Cell::new(Group::Look),
        room: Rc::default(),
        back: back.root.upcast(),
    });
    OPEN.with(|o| *o.borrow_mut() = Rc::downgrade(&me));

    let all = gtk::MenuButton::new();
    all.add_css_class("ms-all");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    row.append(&mac::icon(ic::SEARCH, 16));
    let words = gtk::Label::new(Some("All settings"));
    row.append(&words);
    all.set_child(Some(&row));
    all.set_popover(Some(&finder(&me)));
    set_accessible_label(&all, "All settings", false);
    all.set_tooltip_text(Some("Every group, and search"));
    let tools = ToolGroup::new();
    tools.add(&all);
    page.add_group(&tools);
    let w = words.downgrade();
    page.connect_narrow(move |narrow| {
        if let Some(w) = w.upgrade() {
            w.set_visible(!narrow);
        }
    });

    // The width of the page itself counts: the phone may be beside it.
    if let Some(s) = &page.scroller {
        let room = Rc::downgrade(&me.room);
        s.hadjustment().connect_page_size_notify(move |a| {
            let (room, tight) = (room.clone(), a.page_size() < TIGHT_W);
            // Not while the page is being laid out.
            glib::idle_add_local_once(move || {
                if let Some(r) = room.upgrade() {
                    r.set(tight);
                }
            });
        });
    }
    me.open(Group::Look);
    // It lives as long as the page.
    let keep = RefCell::new(Some(me));
    page.root.connect_destroy(move |_| {
        keep.take();
    });
    page
}

/// "All settings", as it opens or with something typed, for pictures.
#[cfg(test)]
pub(super) fn sample_finder(q: &str) -> Option<gtk::Widget> {
    let me = OPEN.with(|o| o.borrow().upgrade())?;
    let p = finder(&me);
    let w = p.child()?;
    p.set_child(None::<&gtk::Widget>);
    let e = w.first_child().and_downcast::<gtk::SearchEntry>()?;
    e.set_text(q);
    e.emit_by_name::<()>("search-changed", &[]);
    Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::{INDEX as OLD, PANELS};

    #[test]
    fn every_setting_is_in_a_group_and_ids_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for e in INDEX {
            assert!(seen.insert(e.id), "{} twice", e.id);
            assert!(Group::of(e.id).is_some_and(|g| g.title() == e.place), "{}", e.id);
        }
    }

    #[test]
    fn links_made_for_the_old_page_still_lead_somewhere() {
        for id in PANELS.into_iter().chain(OLD.iter().map(|e| e.id)) {
            assert!(Group::of(id).is_some(), "{id}");
        }
        // The interface font is gone (the new look has one); Idle Auto-Disarm is on the Mirror page only, and
        // that look has no "Set up your phone", no "Game Controllers", no "Details" and no "Test alert".
        for e in OLD.iter().filter(|e| !["font", "idle_disarm", "phone_setup", "game_controllers", "link_facts", "test_alert"].contains(&e.id)) {
            assert!(INDEX.iter().any(|n| n.id == e.id), "{} is missing", e.id);
        }
        assert_eq!(Group::of("nothing"), None);
    }

    #[test]
    fn the_search_knows_plain_words() {
        let first = |q: &str| search_in(INDEX, q).first().map(|e| e.id);
        assert_eq!(first("dark"), Some("appearance"));
        assert_eq!(first("own window"), Some("pane_on_top"));
        assert_eq!(first("animation"), Some("reduce_motion"));
        assert_eq!(first("ufw"), Some("firewall"));
        assert_eq!(first("zzz"), None);
    }
}
