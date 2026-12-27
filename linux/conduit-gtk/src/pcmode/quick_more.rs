//! The rest of Quick Settings, as in the Mac's panel: what plays on the phone, Clipboard Sync, Mount
//! in Files, Auto-Tile, the QR scanner and floating alerts. [`Extras`] is what it shows and
//! [`ExtraAction`] what it asks for; both are part of the shell's own model and actions.

use super::model::{AppEntry, ShellAction};
use super::quick::{act, Act};
use super::shell::Cx;
use super::style::{self, column, icon_button, line, row, set_class};
use crate::design::icon::sym;
use crate::features::choices::Choice;
use crate::features::mount::MountStatus;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Phone apps the QR Scanner opens, best first: Google Lens, then common camera apps (most have a scan
/// mode). Only what the phone lists is used.
const SCANNERS: [&str; 7] = [
    "com.google.ar.lens",
    "com.google.android.GoogleCamera",
    "com.android.camera",
    "com.sec.android.app.camera",
    "com.oplus.camera",
    "com.motorola.camera3",
    "com.android.camera2",
];

/// The scanner on this phone.
pub fn scanner(apps: &[AppEntry]) -> Option<AppEntry> {
    SCANNERS.iter().find_map(|p| apps.iter().find(|a| a.package == *p)).cloned()
}

/// What plays on the phone. No `Debug`: a title must never reach a log.
#[derive(Clone, PartialEq, Eq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mount {
    /// Not mounted, and no phone to mount.
    #[default]
    Unavailable,
    Unmounted,
    Busy,
    Mounted,
}

impl Mount {
    pub fn of(status: &MountStatus, connected: bool) -> Mount {
        match status {
            MountStatus::Mounting | MountStatus::Unmounting => Mount::Busy,
            MountStatus::Mounted(_) => Mount::Mounted,
            MountStatus::Unmounted if connected => Mount::Unmounted,
            MountStatus::Unmounted => Mount::Unavailable,
        }
    }

    fn help(self) -> &'static str {
        match self {
            Mount::Unavailable => "Connect to the phone to mount it in Files",
            Mount::Unmounted => "Mount the phone in Files",
            Mount::Busy => "Working…",
            Mount::Mounted => "Eject the phone from Files",
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Extras {
    pub track: Option<Track>,
    pub clipboard_sync: bool,
    pub mount: Mount,
    pub auto_tile: bool,
    pub scanner: Option<AppEntry>,
    pub alerts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraAction {
    PlayPause,
    Previous,
    Next,
    Mount,
    AutoTile,
    Toggle(Choice),
}

/// A click on Play or Pause counts until the phone says the same, for this long at most.
pub const PLAY_PATIENCE: Duration = Duration::from_secs(4);

pub fn shown_playing(wish: Option<(bool, Instant)>, phone: bool, now: Instant) -> bool {
    wish.filter(|(_, at)| now.duration_since(*at) < PLAY_PATIENCE).map_or(phone, |(on, _)| on)
}

/// The widgets. The rows go where the panel wants them.
pub struct More {
    pub pill: gtk::Box,
    pub acts: [gtk::Box; 2],
    play: gtk::Button,
    title: gtk::Label,
    artist: gtk::Label,
    previous: gtk::Button,
    next: gtk::Button,
    clipboard: Act,
    mount: Act,
    auto_tile: Act,
    scanner: Act,
    alerts: Act,
    /// The app the scanner button opens.
    opens: Rc<RefCell<Option<String>>>,
    playing: Cell<bool>,
    seen: RefCell<Option<Extras>>,
}

impl More {
    pub fn new(cx: &Cx) -> More {
        let send = |b: &gtk::Button, a: ExtraAction| {
            let cx = cx.clone();
            b.connect_clicked(move |_| cx.send(ShellAction::Extra(a)));
        };
        let pill = row(10);
        pill.add_css_class("pc-playing");
        let play = icon_button("play_arrow", "Play", 20);
        play.add_css_class("pc-play");
        let words = column(0);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let title = line("Nothing playing", &["pc-strong"]);
        let artist = line("", &["pc-muted", "pc-small"]);
        words.append(&title);
        words.append(&artist);
        let previous = icon_button(sym::PREVIOUS, "Previous", 18);
        let next = icon_button(sym::NEXT, "Next", 18);
        pill.append(&play);
        pill.append(&words);
        for b in [&play, &previous, &next] {
            b.set_valign(gtk::Align::Center);
        }
        pill.append(&previous);
        pill.append(&next);
        send(&play, ExtraAction::PlayPause);
        send(&previous, ExtraAction::Previous);
        send(&next, ExtraAction::Next);

        let extra = |symbol: &str, text: &str, a: ExtraAction| act(cx, symbol, text, ShellAction::Extra(a), false);
        let clipboard = extra("content_paste", "Clipboard Sync", ExtraAction::Toggle(Choice::ClipboardSync));
        let mount = extra("folder", "Mount in Files", ExtraAction::Mount);
        let auto_tile = extra("auto_awesome_mosaic", "Auto-Tile", ExtraAction::AutoTile);
        auto_tile
            .button
            .set_tooltip_text(Some("Re-tile when a window opens, closes or is minimized while a layout is active"));
        let alerts = extra("notifications_active", "Alerts", ExtraAction::Toggle(Choice::FloatingAlerts));
        let opens: Rc<RefCell<Option<String>>> = Rc::default();
        let (c, app) = (cx.clone(), Rc::clone(&opens));
        let scanner = Act::new("qr_code_scanner", "QR Scanner", move || {
            let package = app.borrow().clone();
            if let Some(p) = package {
                c.close_panels();
                c.launch(&p);
            }
        });

        let rows = [row(8), row(8)];
        for (r, acts) in rows.iter().zip([&[&clipboard, &mount, &auto_tile][..], &[&scanner, &alerts][..]]) {
            r.set_homogeneous(true);
            for a in acts {
                r.append(&a.button);
            }
        }
        let more = More {
            pill,
            acts: rows,
            play,
            title,
            artist,
            previous,
            next,
            clipboard,
            mount,
            auto_tile,
            scanner,
            alerts,
            opens,
            playing: Cell::new(false),
            seen: RefCell::new(None),
        };
        more.update(&Extras::default());
        more
    }

    pub fn update(&self, e: &Extras) {
        if self.seen.borrow().as_ref() == Some(e) {
            return;
        }
        let t = e.track.as_ref();
        let playing = t.is_some_and(|t| t.playing);
        if self.playing.replace(playing) != playing {
            let (symbol, word) = if playing { ("pause", "Pause") } else { ("play_arrow", "Play") };
            self.play.set_child(Some(&style::glyph(symbol, 20)));
            self.play.set_tooltip_text(Some(word));
            style::name_for_a11y(&self.play, word);
        }
        self.play.set_sensitive(t.is_some());
        self.title.set_text(t.map_or("Nothing playing", |t| if t.title.is_empty() { "Unknown title" } else { &t.title }));
        self.artist.set_text(t.map_or("", |t| &t.artist));
        self.artist.set_visible(t.is_some_and(|t| !t.artist.is_empty()));
        for (b, can) in [(&self.previous, t.map(|t| t.can_previous)), (&self.next, t.map(|t| t.can_next))] {
            b.set_visible(can.is_some());
            b.set_sensitive(can == Some(true));
        }

        let state = |a: &Act, name: &str, on: bool, help: &str| {
            set_class(&a.button, "pc-on", on);
            a.button.set_tooltip_text(Some(help));
            style::name_for_a11y(&a.button, &format!("{name}, {help}"));
        };
        let clip = if e.clipboard_sync { "Clipboard Sync is on" } else { "Clipboard Sync is off" };
        state(&self.clipboard, "Clipboard Sync", e.clipboard_sync, clip);
        let mounted = e.mount == Mount::Mounted;
        state(&self.mount, "Mount in Files", mounted, e.mount.help());
        self.mount.set_symbol(if mounted { "eject" } else { "folder" });
        self.mount.button.set_sensitive(!matches!(e.mount, Mount::Unavailable | Mount::Busy));
        set_class(&self.mount.button, "pc-busy", e.mount == Mount::Busy);
        set_class(&self.auto_tile.button, "pc-on", e.auto_tile);
        style::name_for_a11y(&self.auto_tile.button, if e.auto_tile { "Auto-Tile, on" } else { "Auto-Tile, off" });
        let scan = match &e.scanner {
            Some(a) => format!("Open {} on the PC Mode desktop", a.label),
            None => "No QR scanner or camera app found on the phone".to_owned(),
        };
        state(&self.scanner, "QR Scanner", false, &scan);
        self.scanner.button.set_sensitive(e.scanner.is_some());
        *self.opens.borrow_mut() = e.scanner.as_ref().map(|a| a.package.clone());
        let alerts = if e.alerts { "Floating phone alerts are on" } else { "Floating phone alerts are off" };
        state(&self.alerts, "Alerts", e.alerts, alerts);
        self.alerts.set_symbol(if e.alerts { "notifications_active" } else { "notifications_off" });
        *self.seen.borrow_mut() = Some(e.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_scanner_the_phone_has() {
        let app = |p: &str| AppEntry::new(p, p, false);
        let pick = |list: &[&str]| scanner(&list.iter().map(|p| app(p)).collect::<Vec<_>>()).map(|a| a.package);
        assert_eq!(pick(&["com.android.camera", "com.google.ar.lens"]).as_deref(), Some("com.google.ar.lens"));
        assert_eq!(pick(&["com.example.mail", "com.android.camera2"]).as_deref(), Some("com.android.camera2"));
        assert_eq!(pick(&["com.example.mail"]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn the_mount_button_follows_the_mount_and_the_phone() {
        assert_eq!(Mount::of(&MountStatus::Unmounted, true), Mount::Unmounted);
        assert_eq!(Mount::of(&MountStatus::Unmounted, false), Mount::Unavailable);
        assert_eq!(Mount::of(&MountStatus::Mounting, true), Mount::Busy);
        assert_eq!(Mount::of(&MountStatus::Unmounting, false), Mount::Busy);
        // It can be ejected after the phone left.
        assert_eq!(Mount::of(&MountStatus::Mounted("/x".into()), false), Mount::Mounted);
    }

    #[test]
    fn a_click_on_play_shows_at_once_and_not_for_ever() {
        let now = Instant::now();
        assert!(!shown_playing(None, false, now));
        assert!(shown_playing(Some((true, now)), false, now));
        assert!(!shown_playing(Some((true, now)), false, now + PLAY_PATIENCE));
    }
}
