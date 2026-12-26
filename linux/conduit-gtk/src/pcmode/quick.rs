//! Quick Settings: the phone's switches, volume and brightness, its screen, ringer and a
//! screenshot, and PC Mode's own few options. Unknown phone state shows as unavailable, a change
//! the phone has not confirmed yet shows as asked for, and pulses.

use super::model::{Level, RingerMode, ShellAction, ShellModel, SystemToggle, Wallpaper};
use super::osd::Kind;
use super::quick_more::More;
use super::shell::Cx;
use super::style::{self, column, icon_button, line, row, set_class};
use super::wallpaper::swatch;
use crate::design::icon::sym;
use gtk::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const WIDTH: i32 = 372;
/// A dragged slider sends at most one value per this time (and always the last one).
const SLIDER: Duration = Duration::from_millis(120);

fn symbol(t: SystemToggle) -> &'static str {
    match t {
        SystemToggle::Wifi => sym::WIFI,
        SystemToggle::MobileData => "signal_cellular_alt",
        SystemToggle::Bluetooth => "bluetooth",
        SystemToggle::Airplane => "flight",
        SystemToggle::DoNotDisturb => "do_not_disturb_on",
        SystemToggle::Location => "location_on",
    }
}

fn name(t: SystemToggle) -> &'static str {
    match t {
        SystemToggle::MobileData => "Mobile data",
        SystemToggle::Airplane => "Airplane mode",
        SystemToggle::DoNotDisturb => "Do not disturb",
        t => t.title(),
    }
}

struct Tile {
    toggle: SystemToggle,
    button: gtk::Button,
    state: gtk::Label,
}

pub(super) struct Act {
    pub button: gtk::Button,
    symbol: gtk::Box,
    text: gtk::Label,
    shown: Cell<&'static str>,
}

impl Act {
    pub fn new(symbol: &str, text: &str, click: impl Fn() + 'static) -> Act {
        let c = column(5);
        c.set_valign(gtk::Align::Center);
        let face = row(0);
        face.add_css_class("pc-face");
        face.set_halign(gtk::Align::Center);
        face.append(&style::glyph(symbol, 20));
        let t = gtk::Label::new(Some(text));
        c.append(&face);
        c.append(&t);
        let b = style::button(&c, text, &["pc-act"]);
        b.connect_clicked(move |_| click());
        Act { button: b, symbol: face, text: t, shown: Cell::new("") }
    }

    pub fn set_symbol(&self, symbol: &'static str) {
        if self.shown.replace(symbol) != symbol {
            style::clear(&self.symbol);
            self.symbol.append(&style::glyph(symbol, 20));
        }
    }
}

pub(super) fn act(cx: &Cx, symbol: &str, text: &str, a: ShellAction, close: bool) -> Act {
    let cx = cx.clone();
    Act::new(symbol, text, move || {
        if close {
            cx.close_panels();
        }
        cx.send(a.clone());
    })
}

struct Slider {
    root: gtk::Box,
    scale: gtk::Scale,
    /// The value came from the phone, not from the user.
    syncing: Rc<Cell<bool>>,
    /// Being changed by the user: the phone's older answer must not pull it back.
    held: Rc<Cell<bool>>,
}

impl Slider {
    fn new(symbol: &str, title: &str, send: impl Fn(u32) + 'static) -> Slider {
        let root = row(12);
        root.append(&style::glyph(symbol, 20));
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 1.0);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        style::name_for_a11y(&scale, title);
        scale.set_tooltip_text(Some(title));
        root.append(&scale);
        let syncing: Rc<Cell<bool>> = Rc::default();
        let held: Rc<Cell<bool>> = Rc::default();
        let waiting: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let release: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let (s2, h2, send) = (Rc::clone(&syncing), Rc::clone(&held), Rc::new(send));
        scale.connect_value_changed(move |s| {
            if s2.get() {
                return;
            }
            h2.set(true);
            if let Some(id) = release.take() {
                id.remove();
            }
            let (h3, r2) = (Rc::clone(&h2), Rc::clone(&release));
            *release.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(900), move || {
                r2.take();
                h3.set(false);
            }));
            if waiting.borrow().is_some() {
                return;
            }
            let (weak, w2, send) = (s.downgrade(), Rc::clone(&waiting), Rc::clone(&send));
            *waiting.borrow_mut() = Some(glib::timeout_add_local_once(SLIDER, move || {
                w2.take();
                if let Some(s) = weak.upgrade() {
                    send(s.value().round().max(0.0) as u32);
                }
            }));
        });
        Slider { root, scale, syncing, held }
    }

    fn show(&self, level: Option<Level>) {
        self.scale.set_sensitive(level.is_some());
        let Some(l) = level.filter(|_| !self.held.get()) else { return };
        self.syncing.set(true);
        self.scale.set_range(f64::from(l.min), f64::from(l.max.max(l.min + 1)));
        self.scale.set_value(f64::from(l.value));
        self.syncing.set(false);
    }
}

pub struct Quick {
    pub root: gtk::Box,
    cx: Cx,
    phone: gtk::Label,
    status: gtk::Label,
    window: gtk::Button,
    tiles: Vec<Tile>,
    screen: Act,
    ringer: Act,
    more: More,
    ringer_now: Cell<Option<RingerMode>>,
    volume: Slider,
    brightness: Slider,
    wall_row: gtk::Box,
    walls: Vec<(Wallpaper, gtk::Button)>,
    capture: gtk::Switch,
    mouse: gtk::Switch,
    syncing: Rc<Cell<bool>>,
}

impl Quick {
    pub fn new(cx: &Cx) -> Quick {
        let root = column(0);
        root.add_css_class("pc-panel");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::End);
        root.set_overflow(gtk::Overflow::Hidden);

        let head = row(2);
        head.set_margin_start(18);
        head.set_margin_end(12);
        head.set_margin_top(12);
        let names = column(1);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let phone = line("", &["pc-h"]);
        let status = line("", &["pc-muted", "pc-small"]);
        names.append(&phone);
        names.append(&status);
        head.append(&names);
        let window = icon_button("fullscreen_exit", "Use a window", 18);
        let app = icon_button("open_in_new", "Open Conduit", 18);
        let leave = icon_button("power_settings_new", "Leave PC Mode", 18);
        head.append(&window);
        head.append(&app);
        head.append(&leave);
        root.append(&head);
        {
            let cx = cx.clone();
            window.connect_clicked(move |_| {
                cx.close_panels();
                cx.toggle_fullscreen();
            });
        }
        for (b, a) in [(&app, ShellAction::OpenConduit), (&leave, ShellAction::Exit)] {
            let cx = cx.clone();
            b.connect_clicked(move |_| {
                cx.close_panels();
                cx.send(a.clone());
            });
        }

        let body = column(8);
        body.set_margin_start(14);
        body.set_margin_end(14);
        body.set_margin_top(12);
        body.set_margin_bottom(16);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&body));
        root.append(&scroll);
        let more = More::new(cx);
        body.append(&more.pill);

        let grid = gtk::Grid::new();
        grid.set_row_spacing(8);
        grid.set_column_spacing(8);
        grid.set_column_homogeneous(true);
        let mut tiles = Vec::new();
        for (i, t) in SystemToggle::ALL.into_iter().enumerate() {
            let r = row(12);
            let face = style::glyph(symbol(t), 20);
            face.add_css_class("pc-face");
            r.append(&face);
            let words = column(1);
            words.set_valign(gtk::Align::Center);
            let title = line(name(t), &["pc-tt"]);
            let state = line("", &["pc-ts"]);
            words.append(&title);
            words.append(&state);
            r.append(&words);
            let b = style::button(&r, name(t), &["pc-tile"]);
            let cx = cx.clone();
            b.connect_clicked(move |_| cx.send(ShellAction::Toggle(t)));
            let i = i as i32;
            grid.attach(&b, i % 2, i / 2, 1, 1);
            tiles.push(Tile { toggle: t, button: b, state });
        }
        body.append(&grid);

        let acts = row(8);
        acts.set_homogeneous(true);
        let screen = act(cx, "mobile_off", "Screen off", ShellAction::ToggleScreen, false);
        let ringer = act(cx, "volume_up", "Ringer", ShellAction::CycleRinger, false);
        let shot = act(cx, "screenshot_monitor", "Screenshot", ShellAction::Screenshot, true);
        shot.button.set_tooltip_text(Some("Copies a picture of the desktop"));
        for a in [&screen, &ringer, &shot] {
            acts.append(&a.button);
        }
        body.append(&acts);
        for r in &more.acts {
            body.append(r);
        }

        let c1 = cx.clone();
        let volume = Slider::new("volume_up", "Media volume", move |v| c1.slid(Kind::Volume, v));
        let c2 = cx.clone();
        let brightness = Slider::new("brightness_6", "Phone brightness", move |v| c2.slid(Kind::Brightness, v));
        volume.root.set_margin_top(6);
        for s in [&volume.root, &brightness.root] {
            s.set_margin_start(6);
            s.set_margin_end(8);
            body.append(s);
        }

        let rule = row(0);
        rule.add_css_class("pc-line");
        rule.set_margin_top(6);
        rule.set_margin_bottom(6);
        body.append(&rule);

        let keys = row(12);
        keys.set_margin_start(6);
        keys.set_margin_end(4);
        let words = column(1);
        words.set_hexpand(true);
        words.append(&line("Desktop shortcuts", &["pc-strong"]));
        words.append(&line("Alt+Tab and Super work in PC Mode", &["pc-muted", "pc-small"]));
        keys.append(&words);
        let all = style::icon_button("keyboard", "All shortcuts (Super+/)", 18);
        all.set_valign(gtk::Align::Center);
        let sheet = cx.clone();
        all.connect_clicked(move |_| sheet.toggle(super::shell::Panel::Keys));
        keys.append(&all);
        let capture = gtk::Switch::new();
        capture.set_valign(gtk::Align::Center);
        style::name_for_a11y(&capture, "Desktop shortcuts in PC Mode");
        keys.append(&capture);
        body.append(&keys);
        let syncing: Rc<Cell<bool>> = Rc::default();
        {
            let (cx, syncing) = (cx.clone(), Rc::clone(&syncing));
            capture.connect_active_notify(move |s| {
                if !syncing.get() {
                    cx.capture_setting(s.is_active());
                }
            });
        }

        let setting = |title: &str, about: &gtk::Label| {
            let r = row(12);
            r.set_margin_start(6);
            r.set_margin_end(4);
            r.set_margin_top(6);
            let words = column(1);
            words.set_hexpand(true);
            words.append(&line(title, &["pc-strong"]));
            words.append(about);
            r.append(&words);
            r
        };
        let about = line("", &["pc-muted", "pc-small"]);
        crate::shortcuts::follow(&about, crate::shortcuts::ShortcutAction::MirrorGameMode, |l, _| {
            l.set_text(&format!("Mouse and keys play the game. {}", crate::embed::game::shortcut_text()));
        });
        let game = setting("Game mode", &about);
        let start = icon_button("sports_esports", "Start game mode", 18);
        start.set_valign(gtk::Align::Center);
        game.append(&start);
        body.append(&game);
        let c = cx.clone();
        start.connect_clicked(move |_| {
            c.close_panels();
            c.send(ShellAction::GameMode);
        });
        let real = setting("True mouse", &line("Dragging selects text. From the next start", &["pc-muted", "pc-small"]));
        let mouse = gtk::Switch::new();
        mouse.set_valign(gtk::Align::Center);
        style::name_for_a11y(&mouse, "True mouse in PC Mode, from the next start");
        real.append(&mouse);
        real.set_visible(conduit_mirror::true_mouse::is_built_in());
        body.append(&real);
        {
            let (cx, syncing) = (cx.clone(), Rc::clone(&syncing));
            mouse.connect_active_notify(move |s| {
                if !syncing.get() {
                    cx.send(ShellAction::SetTrueMouse(s.is_active()));
                }
            });
        }

        let wall_row = row(4);
        wall_row.set_margin_start(6);
        wall_row.set_margin_top(4);
        let t = line("Wallpaper", &["pc-strong"]);
        t.set_hexpand(true);
        wall_row.append(&t);
        let mut walls = Vec::new();
        for w in Wallpaper::ALL {
            let b = style::button(&swatch(w), &format!("{} wallpaper", w.title()), &["pc-swatch"]);
            b.set_tooltip_text(Some(w.title()));
            let cx = cx.clone();
            b.connect_clicked(move |_| cx.send(ShellAction::SetWallpaper(w)));
            wall_row.append(&b);
            walls.push((w, b));
        }
        body.append(&wall_row);

        Quick {
            root,
            cx: cx.clone(),
            phone,
            status,
            window,
            tiles,
            screen,
            ringer,
            more,
            ringer_now: Cell::new(Some(RingerMode::Normal)),
            volume,
            brightness,
            wall_row,
            walls,
            capture,
            mouse,
            syncing,
        }
    }

    pub fn prepare(&self) {
        self.cx.send(ShellAction::ReadQuick);
    }

    /// The first tile gets the keyboard, or the panel until the phone told how its switches stand.
    pub fn focus(&self) {
        if !self.tiles.first().is_some_and(|t| t.button.grab_focus()) {
            style::hold_focus(&self.root);
        }
    }

    pub fn set_fullscreen(&self, on: bool) {
        let (s, t) = if on { ("fullscreen_exit", "Use a window") } else { ("fullscreen", "Full screen") };
        self.window.set_child(Some(&style::glyph(s, 18)));
        self.window.set_tooltip_text(Some(t));
        style::name_for_a11y(&self.window, t);
    }

    pub fn update(&self, m: &ShellModel) {
        self.phone.set_text(&m.phone);
        let battery = m.battery.map(|b| format!("Battery {}%{}", b.percent, if b.charging { ", charging" } else { "" }));
        let parts: Vec<String> = [Some(m.link.detail.clone()), battery].into_iter().flatten().filter(|s| !s.is_empty()).collect();
        self.status.set_text(&parts.join("  ·  "));
        self.status.set_visible(!parts.is_empty());

        self.more.update(&m.extras);
        let q = &m.quick;
        for t in &self.tiles {
            let v = q.system.get(t.toggle);
            let busy = q.busy.contains(&t.toggle);
            t.button.set_sensitive(v.is_some());
            set_class(&t.button, "pc-on", v == Some(true));
            set_class(&t.button, "pc-busy", busy);
            let say = match (busy, v) {
                (true, Some(true)) => "Turning on",
                (true, _) => "Turning off",
                (_, Some(true)) => "On",
                (_, Some(false)) => "Off",
                _ => "Unavailable",
            };
            if t.state.text() != say {
                t.state.set_text(say);
                style::name_for_a11y(&t.button, &format!("{}, {say}", name(t.toggle)));
            }
        }
        if self.root.is_focus() {
            self.focus();
        }
        set_class(&self.screen.button, "pc-on", q.screen_off);
        self.screen.text.set_text(if q.screen_off { "Screen is off" } else { "Screen off" });
        self.screen.button.set_tooltip_text(Some(if q.screen_off { "Turn the phone's own screen on" } else { "Turn the phone's own screen off" }));
        if self.ringer_now.replace(q.system.ringer) != q.system.ringer {
            let (s, t) = match q.system.ringer {
                Some(RingerMode::Vibrate) => ("vibration", "Vibrate"),
                Some(RingerMode::Silent) => ("volume_off", "Silent"),
                Some(RingerMode::Normal) => ("volume_up", "Ring"),
                None => ("volume_up", "Ringer"),
            };
            self.ringer.set_symbol(s);
            self.ringer.text.set_text(t);
        }
        self.volume.show(q.volume);
        self.brightness.show(q.brightness);
        self.brightness.scale.set_tooltip_text(Some(if q.adaptive_brightness {
            "Phone brightness (adaptive; moving this sets it by hand)"
        } else {
            "Phone brightness"
        }));
        self.wall_row.set_visible(m.wallpaper.is_some());
        for (w, b) in &self.walls {
            set_class(b, "pc-on", Some(*w) == m.wallpaper);
        }
        self.syncing.set(true);
        self.capture.set_active(m.capture_keys);
        self.mouse.set_active(m.true_mouse);
        self.syncing.set(false);
    }
}
