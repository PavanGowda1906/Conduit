//! The simple taskbar under a PC Mode that runs in a scrcpy window (the fallback for when Conduit
//! cannot show the desktop in its own window, see `crate::pcmode`).
//!
//! Left to right: the app list, Back, Home, the app strip (pinned apps and apps with open windows;
//! a click opens, focuses or minimizes, a right click gives window controls and pinning), a message
//! line, the window layout, connection and battery, the clock and Exit PC Mode.
//!
//! Wayland gives clients no positioning, so this is an ordinary window titled
//! "Conduit · PC Mode Taskbar". On Hyprland the PC Mode tiler docks it. Closing it leaves PC Mode
//! running; the PC Mode page can show it again.

use super::pcmode::desktop_model::{self as model, DockClick, DockItem};
use super::Scrcpy;
use conduit_scrcpy::tasks::PhoneTask;
use conduit_scrcpy::tile::{TileLayout, TileSnap};
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const TITLE: &str = super::pcmode::tiling::TASKBAR_TITLE;

/// How long a taskbar message stays.
const FLASH: Duration = Duration::from_secs(4);

const CSS: &str = r#"
window.dx-shell-window, window.dx-shell-window.background { background: transparent; background-color: transparent; }
.dx-taskbar { background-color: rgba(14, 16, 22, 0.80); color: #f1f3f8; border-top: 1px solid rgba(255, 255, 255, 0.07); padding: 0 6px; }
.dx-taskbar label { color: #f1f3f8; }
button.dx-btn, menubutton.dx-btn > button { min-width: 40px; min-height: 40px; padding: 0 6px; margin: 0; border-radius: 10px; background: none; background-image: none; border: none; box-shadow: none; color: #f1f3f8; }
button.dx-btn:hover, menubutton.dx-btn > button:hover { background-color: rgba(255, 255, 255, 0.10); }
button.dx-btn:active, menubutton.dx-btn > button:active, menubutton.dx-btn > button:checked { background-color: rgba(255, 255, 255, 0.17); }
button.dx-btn.dx-on { background-color: alpha(@accent_bg_color, 0.45); }
button.dx-btn:focus-visible, menubutton.dx-btn > button:focus-visible { outline: 2px solid @accent_color; outline-offset: -2px; }
.dx-sep { min-width: 1px; margin: 12px 6px; background-color: rgba(255, 255, 255, 0.16); }
button.dx-dock { min-width: 44px; min-height: 44px; padding: 0; border-radius: 10px; background: none; background-image: none; border: none; box-shadow: none; transition: background-color 120ms ease-out; }
button.dx-dock:hover { background-color: rgba(255, 255, 255, 0.10); }
button.dx-dock.dx-focused { background-color: rgba(255, 255, 255, 0.14); }
button.dx-dock.dx-min image, button.dx-dock.dx-min .dx-mono { opacity: 0.55; }
.dx-ind { min-height: 3px; min-width: 0; border-radius: 2px; background-color: transparent; transition: min-width 160ms ease-out, background-color 160ms ease-out; }
.dx-ind.dx-running { min-width: 6px; background-color: rgba(255, 255, 255, 0.55); }
.dx-ind.dx-focused { min-width: 18px; background-color: @accent_bg_color; }
.dx-mono { border-radius: 10px; background-color: alpha(@accent_bg_color, 0.55); color: #ffffff; font-weight: 700; }
.dx-mono.dx-big { border-radius: 16px; font-size: 22px; }
.dx-clock { font-weight: 600; font-feature-settings: "tnum"; }
.dx-clock-date { font-size: 11px; opacity: 0.75; font-feature-settings: "tnum"; }
.dx-flash { background-color: rgba(255, 255, 255, 0.12); border-radius: 999px; padding: 4px 12px; font-size: 12.5px; }
.dx-taskbar .dx-dim { opacity: 0.68; }
"#;

fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    if !DONE.with(|d| d.replace(true)) {
        let p = gtk::CssProvider::new();
        p.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 4);
    }
}

/// A symbol for the shell (Material Symbols, with fallbacks).
fn glyph(name: &str, px: i32) -> gtk::Widget {
    crate::ui::pcmode::glyph(name, px)
}

/// A flat icon button of the taskbar.
fn icon_button(symbol: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("dx-btn");
    b.set_child(Some(&glyph(symbol, 20)));
    b.set_tooltip_text(Some(tip));
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    b.set_valign(gtk::Align::Center);
    b
}

/// An app icon: the launcher texture, else a monogram tile.
fn app_icon(label: &str, texture: Option<&gtk::gdk::Texture>, px: i32) -> gtk::Widget {
    match texture {
        Some(t) => {
            let img = gtk::Image::from_paintable(Some(t));
            img.set_pixel_size(px);
            img.set_accessible_role(gtk::AccessibleRole::Presentation);
            img.upcast()
        }
        None => {
            let l = gtk::Label::new(Some(&model::monogram(label)));
            l.add_css_class("dx-mono");
            if px >= 40 {
                l.add_css_class("dx-big");
            }
            l.set_size_request(px, px);
            l.set_accessible_role(gtk::AccessibleRole::Presentation);
            l.upcast()
        }
    }
}

/// What one app button shows; the strip is rebuilt only when this changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ItemKey {
    item: DockItem,
    label: String,
    has_icon: bool,
    maximized: bool,
}

pub struct Taskbar {
    window: gtk::Window,
    owner: Weak<Scrcpy>,
    listeners: RefCell<Vec<u64>>,
    state_listener: Cell<Option<crate::state::ListenerId>>,
    clock_timer: RefCell<Option<glib::SourceId>>,
    flash_label: gtk::Label,
    flash: gtk::Revealer,
    flash_token: Rc<Cell<u64>>,
    closing: Rc<Cell<bool>>,
}

/// The widgets that are filled or wired later.
struct Ui {
    window: gtk::Window,
    launcher: gtk::MenuButton,
    back: gtk::Button,
    home: gtk::Button,
    strip: gtk::Box,
    flash: gtk::Revealer,
    flash_label: gtk::Label,
    layouts: gtk::MenuButton,
    link_icon: gtk::Box,
    battery: gtk::Label,
    time: gtk::Label,
    date: gtk::Label,
    exit: gtk::Button,
}

fn separator() -> gtk::Box {
    let s = gtk::Box::new(gtk::Orientation::Vertical, 0);
    s.add_css_class("dx-sep");
    s.set_accessible_role(gtk::AccessibleRole::Presentation);
    s
}

fn menu_button(symbol: &str, tip: &str) -> gtk::MenuButton {
    let b = gtk::MenuButton::new();
    b.add_css_class("dx-btn");
    b.set_child(Some(&glyph(symbol, 20)));
    b.set_tooltip_text(Some(tip));
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    b.set_valign(gtk::Align::Center);
    b
}

fn build_ui(app: &adw::Application, width: i32) -> Ui {
    install_css();
    let window = gtk::Window::builder().title(TITLE).decorated(false).build();
    window.set_application(Some(app));
    window.set_icon_name(Some("io.conduit.Conduit"));
    window.add_css_class("dx-shell-window");
    window.set_default_size(width, super::pcmode::tiling::DOCK_HEIGHT);

    let bar = gtk::CenterBox::new();
    bar.add_css_class("dx-taskbar");
    bar.set_size_request(-1, super::pcmode::tiling::DOCK_HEIGHT);

    let left = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    left.set_valign(gtk::Align::Center);
    let launcher = menu_button(crate::design::icon::sym::APPS, "Apps");
    let back = icon_button("arrow_back", "Back");
    let home = icon_button("home", "Show the desktop");
    left.append(&launcher);
    left.append(&back);
    left.append(&home);
    left.append(&separator());

    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    strip.set_valign(gtk::Align::Center);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
    scroll.set_hexpand(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_child(Some(&strip));
    left.append(&scroll);
    left.set_hexpand(true);
    bar.set_start_widget(Some(&left));

    let right = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    right.set_valign(gtk::Align::Center);
    let flash_label = gtk::Label::new(None);
    flash_label.add_css_class("dx-flash");
    flash_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    flash_label.set_max_width_chars(48);
    let flash = gtk::Revealer::new();
    flash.set_transition_type(gtk::RevealerTransitionType::Crossfade);
    flash.set_transition_duration(200);
    flash.set_child(Some(&flash_label));
    flash.set_margin_end(6);
    right.append(&flash);

    let layouts = menu_button("space_dashboard", "Window layout");
    right.append(&layouts);
    right.append(&separator());

    let status = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    status.set_margin_start(6);
    status.set_margin_end(10);
    let link_icon = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    status.append(&link_icon);
    let battery = gtk::Label::new(None);
    battery.add_css_class("dx-clock");
    status.append(&battery);
    right.append(&status);

    let clock = gtk::Box::new(gtk::Orientation::Vertical, 0);
    clock.set_valign(gtk::Align::Center);
    clock.set_margin_end(6);
    let time = gtk::Label::new(None);
    time.add_css_class("dx-clock");
    let date = gtk::Label::new(None);
    date.add_css_class("dx-clock-date");
    clock.append(&time);
    clock.append(&date);
    right.append(&clock);

    let exit = icon_button("power_settings_new", "Exit PC Mode");
    right.append(&exit);
    bar.set_end_widget(Some(&right));

    window.set_child(Some(&bar));
    Ui { window, launcher, back, home, strip, flash, flash_label, layouts, link_icon, battery, time, date, exit }
}

fn set_clock(time: &gtk::Label, date: &gtk::Label) {
    if let Ok(now) = glib::DateTime::now_local() {
        time.set_text(&now.format("%H:%M").map(|s| s.to_string()).unwrap_or_default());
        date.set_text(&now.format("%a %e %b").map(|s| s.to_string()).unwrap_or_default());
    }
}

impl Taskbar {
    pub fn open(owner: &Rc<Scrcpy>) -> Rc<Taskbar> {
        let width = owner
            .pcmode
            .plan()
            .map(|p| p.taskbar_frame.width.round() as i32)
            .filter(|w| *w >= 480)
            .unwrap_or(1280);
        let ui = build_ui(&owner.ctx.app, width);
        let weak = Rc::downgrade(owner);
        let on = |b: &gtk::Button, f: fn(&Rc<Scrcpy>)| {
            let weak = weak.clone();
            b.connect_clicked(move |_| {
                if let Some(o) = weak.upgrade() {
                    f(&o);
                }
            });
        };
        on(&ui.back, |o| o.pcmode.back());
        on(&ui.home, |o| o.pcmode.show_desktop());
        on(&ui.exit, |o| o.pcmode.stop());
        fill_layouts(&ui.layouts, owner);
        fill_apps(&ui.launcher, owner);

        let t = Rc::new(Taskbar {
            window: ui.window.clone(),
            owner: weak.clone(),
            listeners: RefCell::new(Vec::new()),
            state_listener: Cell::new(None),
            clock_timer: RefCell::new(None),
            flash_label: ui.flash_label.clone(),
            flash: ui.flash.clone(),
            flash_token: Rc::new(Cell::new(0)),
            closing: Rc::new(Cell::new(false)),
        });

        // The app strip.
        let shown: Rc<RefCell<Vec<ItemKey>>> = Rc::default();
        let refresh_strip = {
            let weak = weak.clone();
            let strip = ui.strip.downgrade();
            move || {
                let (Some(o), Some(strip)) = (weak.upgrade(), strip.upgrade()) else { return };
                let windows = o.pcmode.windows();
                let prefs = o.pcmode.desktop_prefs();
                let items = model::dock_items(&prefs.pinned, &windows);
                let keys: Vec<ItemKey> = items
                    .iter()
                    .map(|i| ItemKey {
                        item: i.clone(),
                        label: o.pcmode.label_for(&i.package),
                        has_icon: o.pcmode.icon_for(&i.package).is_some(),
                        maximized: i
                            .windows
                            .first()
                            .and_then(|id| windows.iter().find(|w| w.task_id == *id))
                            .is_some_and(|w| o.pcmode.is_maximized(w)),
                    })
                    .collect();
                if *shown.borrow() == keys {
                    return;
                }
                while let Some(c) = strip.first_child() {
                    strip.remove(&c);
                }
                for k in &keys {
                    strip.append(&dock_button(&o, k, &windows));
                }
                if keys.is_empty() {
                    let l = gtk::Label::new(Some("Open an app from the Apps button"));
                    l.add_css_class("dx-dim");
                    l.add_css_class("caption");
                    l.set_margin_start(8);
                    strip.append(&l);
                }
                *shown.borrow_mut() = keys;
            }
        };
        // Connection and battery.
        let refresh_status = {
            let weak = weak.clone();
            let link_icon = ui.link_icon.downgrade();
            let battery = ui.battery.downgrade();
            let last_link: Rc<RefCell<String>> = Rc::default();
            move || {
                let (Some(o), Some(link_icon), Some(battery)) = (weak.upgrade(), link_icon.upgrade(), battery.upgrade())
                else {
                    return;
                };
                let symbol = o.pcmode.link_symbol();
                if *last_link.borrow() != symbol {
                    while let Some(c) = link_icon.first_child() {
                        link_icon.remove(&c);
                    }
                    link_icon.append(&glyph(symbol, 18));
                    *last_link.borrow_mut() = symbol.to_owned();
                }
                let level = o.ctx.state.with(|d| d.telemetry.as_ref().map(|t| (t.battery.level_pct, t.battery.is_charging)));
                battery.set_text(&match level {
                    Some((pct, true)) => format!("{pct}% ⚡"),
                    Some((pct, false)) => format!("{pct}%"),
                    None => String::new(),
                });
                link_icon.set_tooltip_text(Some(&o.pcmode.link_text()));
            }
        };
        refresh_strip();
        refresh_status();
        let rs = Rc::new(refresh_strip);
        let rt = Rc::new(refresh_status);
        {
            let (rs, rt) = (Rc::clone(&rs), Rc::clone(&rt));
            t.listeners.borrow_mut().push(owner.changed.add(move || {
                rs();
                rt();
            }));
        }
        {
            let rt = Rc::clone(&rt);
            let id = owner.ctx.state.listen(move |_, _| rt());
            t.state_listener.set(Some(id));
        }
        // Clock: now, then every 10 s.
        set_clock(&ui.time, &ui.date);
        {
            let time = ui.time.downgrade();
            let date = ui.date.downgrade();
            let id = glib::timeout_add_seconds_local(10, move || match (time.upgrade(), date.upgrade()) {
                (Some(t), Some(d)) => {
                    set_clock(&t, &d);
                    glib::ControlFlow::Continue
                }
                _ => glib::ControlFlow::Break,
            });
            *t.clock_timer.borrow_mut() = Some(id);
        }

        let tw = Rc::downgrade(&t);
        ui.window.connect_close_request(move |_| {
            if let Some(t) = tw.upgrade() {
                if !t.closing.get() {
                    t.detach();
                    if let Some(o) = t.owner.upgrade() {
                        o.pcmode.taskbar_closed();
                    }
                }
            }
            glib::Propagation::Proceed
        });
        ui.window.present();
        t
    }

    pub fn window(&self) -> &gtk::Window {
        &self.window
    }

    /// Shows `text` on the taskbar for a few seconds (the main window's toasts are hidden
    /// behind PC Mode).
    pub fn flash(&self, text: &str) {
        let token = self.flash_token.get().wrapping_add(1);
        self.flash_token.set(token);
        self.flash_label.set_text(text);
        self.flash_label.set_tooltip_text(Some(text));
        self.flash.set_reveal_child(true);
        let rev = self.flash.downgrade();
        let current = Rc::downgrade(&self.flash_token);
        glib::timeout_add_local_once(FLASH, move || {
            if current.upgrade().is_some_and(|c| c.get() == token) {
                if let Some(r) = rev.upgrade() {
                    r.set_reveal_child(false);
                }
            }
        });
    }

    fn detach(&self) {
        let ids: Vec<u64> = self.listeners.borrow_mut().drain(..).collect();
        if let Some(o) = self.owner.upgrade() {
            for id in ids {
                o.changed.remove(id);
            }
            if let Some(id) = self.state_listener.take() {
                o.ctx.state.unlisten(id);
            }
        }
        if let Some(id) = self.clock_timer.borrow_mut().take() {
            id.remove();
        }
    }

    pub fn destroy(&self) {
        self.closing.set(true);
        self.detach();
        self.window.destroy();
    }
}

/// The app list: a search field and one button per app.
fn fill_apps(button: &gtk::MenuButton, o: &Rc<Scrcpy>) {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search apps"));
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("navigation-sidebar");
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_size_request(300, 380);
    scroll.set_child(Some(&list));
    col.append(&search);
    col.append(&scroll);
    pop.set_child(Some(&col));
    button.set_popover(Some(&pop));

    let query = search.clone();
    list.set_filter_func(move |row| {
        let want = query.text().trim().to_lowercase();
        want.is_empty() || row.tooltip_text().is_some_and(|label| label.to_lowercase().contains(&want))
    });
    let l = list.clone();
    search.connect_search_changed(move |_| l.invalidate_filter());
    let first = list.clone();
    search.connect_activate(move |_| {
        let mut rows = std::iter::successors(first.row_at_index(0), |r| first.row_at_index(r.index() + 1));
        if let Some(r) = rows.find(|r| r.is_child_visible()) {
            r.activate();
        }
    });
    let packages: Rc<RefCell<Vec<String>>> = Rc::default();
    let (weak, p, popw) = (Rc::downgrade(o), Rc::clone(&packages), pop.downgrade());
    list.connect_row_activated(move |_, row| {
        let package = usize::try_from(row.index()).ok().and_then(|i| p.borrow().get(i).cloned());
        if let (Some(o), Some(package)) = (weak.upgrade(), package) {
            o.pcmode.launch_app(&package);
        }
        if let Some(pop) = popw.upgrade() {
            pop.popdown();
        }
    });
    let weak = Rc::downgrade(o);
    pop.connect_show(move |_| {
        let Some(o) = weak.upgrade() else { return };
        search.set_text("");
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        let apps = o.pcmode.apps();
        for a in &apps {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.append(&app_icon(&a.label, o.pcmode.icon_for(&a.package).as_ref(), 24));
            let name = gtk::Label::new(Some(&a.label));
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.append(&name);
            let item = gtk::ListBoxRow::new();
            item.set_child(Some(&row));
            item.set_tooltip_text(Some(&a.label));
            list.append(&item);
        }
        *packages.borrow_mut() = apps.into_iter().map(|a| a.package).collect();
        search.grab_focus();
    });
}

/// The layout menu: Floating and every tiling layout.
fn fill_layouts(button: &gtk::MenuButton, o: &Rc<Scrcpy>) {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    pop.set_child(Some(&col));
    button.set_popover(Some(&pop));
    let weak = Rc::downgrade(o);
    let mut options: Vec<(Option<TileLayout>, &str)> = vec![(None, "Floating windows")];
    options.extend(TileLayout::ALL.iter().map(|l| (Some(*l), l.short_label())));
    let mut buttons: Vec<(Option<TileLayout>, gtk::CheckButton)> = Vec::new();
    let syncing = Rc::new(Cell::new(false));
    let mut group: Option<gtk::CheckButton> = None;
    for (layout, label) in options {
        let c = gtk::CheckButton::with_label(label);
        if let Some(g) = &group {
            c.set_group(Some(g));
        } else {
            group = Some(c.clone());
        }
        let weak = weak.clone();
        let popw = pop.downgrade();
        let syncing = Rc::clone(&syncing);
        c.connect_toggled(move |c| {
            if !c.is_active() || syncing.get() {
                return;
            }
            if let Some(o) = weak.upgrade() {
                o.pcmode.set_layout(layout);
            }
            if let Some(p) = popw.upgrade() {
                p.popdown();
            }
        });
        col.append(&c);
        buttons.push((layout, c));
    }
    let weak = Rc::downgrade(o);
    pop.connect_show(move |_| {
        let Some(o) = weak.upgrade() else { return };
        let current = o.pcmode.layout();
        syncing.set(true);
        for (l, c) in &buttons {
            if *l == current {
                c.set_active(true);
            }
        }
        syncing.set(false);
    });
}

type MenuAction = Box<dyn Fn(&Rc<Scrcpy>)>;

/// One app on the strip: icon over a running indicator. Left click opens / focuses / minimizes,
/// right click shows window controls and pinning.
fn dock_button(o: &Rc<Scrcpy>, k: &ItemKey, windows: &[PhoneTask]) -> gtk::Widget {
    let b = gtk::Button::new();
    b.add_css_class("dx-dock");
    if k.item.focused {
        b.add_css_class("dx-focused");
    }
    if k.item.minimized {
        b.add_css_class("dx-min");
    }
    let col = gtk::Box::new(gtk::Orientation::Vertical, 3);
    col.set_valign(gtk::Align::Center);
    col.set_halign(gtk::Align::Center);
    let icon = if k.has_icon { o.pcmode.icon_for(&k.item.package) } else { None };
    col.append(&app_icon(&k.label, icon.as_ref(), 28));
    let ind = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    ind.add_css_class("dx-ind");
    ind.set_halign(gtk::Align::Center);
    if k.item.running() {
        ind.add_css_class("dx-running");
    }
    if k.item.focused {
        ind.add_css_class("dx-focused");
    }
    col.append(&ind);
    b.set_child(Some(&col));
    let state = match (k.item.running(), k.item.minimized, k.item.windows.len()) {
        (false, _, _) => "pinned".to_owned(),
        (true, true, _) => "minimized".to_owned(),
        (true, false, 1) => "open".to_owned(),
        (true, false, n) => format!("{n} windows"),
    };
    b.set_tooltip_text(Some(&k.label));
    b.update_property(&[gtk::accessible::Property::Label(&format!("{}, {state}", k.label))]);

    let weak = Rc::downgrade(o);
    let item = k.item.clone();
    let top: Option<PhoneTask> = k.item.windows.first().and_then(|id| windows.iter().find(|w| w.task_id == *id)).cloned();
    {
        let weak = weak.clone();
        let item = item.clone();
        let top = top.clone();
        b.connect_clicked(move |_| {
            let Some(o) = weak.upgrade() else { return };
            match (model::dock_click(&item), &top) {
                (DockClick::Launch, _) => o.pcmode.launch_app(&item.package),
                (DockClick::Minimize(_), Some(w)) => o.pcmode.minimize(w),
                (DockClick::Focus(_), Some(w)) => o.pcmode.focus(w),
                _ => {}
            }
        });
    }
    let menu = gtk::GestureClick::new();
    menu.set_button(3);
    let maximized = k.maximized;
    let label = k.label.clone();
    menu.connect_pressed(move |g, _, _, _| {
        let Some(w) = g.widget() else { return };
        let Some(o) = weak.upgrade() else { return };
        let pop = gtk::Popover::new();
        pop.set_parent(&w);
        pop.set_position(gtk::PositionType::Top);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let head = gtk::Label::new(Some(&label));
        head.add_css_class("heading");
        head.set_margin_top(4);
        head.set_margin_bottom(4);
        col.append(&head);
        let popw = pop.downgrade();
        let add = |text: &str, f: MenuAction| {
            let btn = gtk::Button::with_label(text);
            btn.add_css_class("flat");
            let weak = Rc::downgrade(&o);
            let popw = popw.clone();
            btn.connect_clicked(move |_| {
                if let Some(p) = popw.upgrade() {
                    p.popdown();
                }
                if let Some(o) = weak.upgrade() {
                    f(&o);
                }
            });
            col.append(&btn);
        };
        let pkg = item.package.clone();
        match &top {
            None => {
                let p = pkg.clone();
                add("Open", Box::new(move |o| o.pcmode.launch_app(&p)));
            }
            Some(win) => {
                let w1 = win.clone();
                if item.minimized {
                    add("Restore", Box::new(move |o| o.pcmode.focus(&w1)));
                } else {
                    add("Minimize", Box::new(move |o| o.pcmode.minimize(&w1)));
                }
                let w2 = win.clone();
                if maximized {
                    add("Restore Size", Box::new(move |o| o.pcmode.restore_size(&w2)));
                } else {
                    add("Maximize", Box::new(move |o| o.pcmode.maximize(&w2)));
                }
                let w3 = win.clone();
                add("Snap Left", Box::new(move |o| o.pcmode.snap(&w3, TileSnap::Left)));
                let w4 = win.clone();
                add("Snap Right", Box::new(move |o| o.pcmode.snap(&w4, TileSnap::Right)));
                let ids = item.windows.clone();
                add(
                    if ids.len() > 1 { "Close All Windows" } else { "Close" },
                    Box::new(move |o| {
                        for w in o.pcmode.windows().iter().filter(|w| ids.contains(&w.task_id)) {
                            o.pcmode.close(w);
                        }
                    }),
                );
            }
        }
        let p = pkg.clone();
        add(if item.pinned { "Unpin from Taskbar" } else { "Pin to Taskbar" }, Box::new(move |o| o.pcmode.toggle_pin(&p)));
        pop.set_child(Some(&col));
        pop.connect_closed(|p| p.unparent());
        pop.popup();
    });
    b.add_controller(menu);
    b.upcast()
}
