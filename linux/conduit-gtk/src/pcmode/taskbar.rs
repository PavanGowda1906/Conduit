//! The taskbar: launcher, Back, desktop and task view on the left; pinned and open apps in the
//! middle; layout, link and battery, notifications, clock and leave on the right. A normal row of
//! the window's layout: the phone's display ends where it begins.
//!
//! Buttons are updated in place; only an app that comes or goes adds or removes one.

use super::model::{badge, dock_click, dock_items, Clock, DockClick, DockItem, LinkKind, ShellAction, ShellModel, TileLayout, TileSnap, WindowInfo, DesktopIcon, MAX_ICONS};
use super::layouts::{route_text, title, LayoutSwitcher};
use super::shell::{Cx, Panel};
use super::style::{self, app_icon, column, icon_button, item, menu, row, set_class, MenuItem};
use crate::design::icon::sym;
use conduit_scrcpy::tile::frames;
use conduit_scrcpy::tasks::PixelRect;
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const ICON: i32 = 28;
/// An app that shows no window after this long is no longer marked as starting.
const STARTING: Duration = Duration::from_secs(8);

struct DockButton {
    button: gtk::Button,
    face: gtk::Box,
    ind: gtk::Box,
    item: RefCell<DockItem>,
    icon: RefCell<Option<gdk::Texture>>,
    label: RefCell<String>,
}

pub struct Taskbar {
    pub root: gtk::CenterBox,
    cx: Cx,
    start: gtk::Button,
    back: gtk::Button,
    home: gtk::Button,
    tasks: gtk::Button,
    strip: gtk::Box,
    empty: gtk::Label,
    dock: RefCell<Vec<Rc<DockButton>>>,
    layouts: gtk::Button,
    layout_glyph: gtk::DrawingArea,
    layout: Rc<Cell<Option<TileLayout>>>,
    switcher: LayoutSwitcher,
    game: gtk::Button,
    released: gtk::Button,
    tray: gtk::Button,
    link: gtk::Box,
    route: gtk::Label,
    link_symbol: Cell<&'static str>,
    battery: gtk::Label,
    battery_icon: gtk::Box,
    battery_symbol: Cell<&'static str>,
    bell: gtk::Button,
    count: gtk::Label,
    clock: gtk::Button,
    time: gtk::Label,
    date: gtk::Label,
    clock_mode: RefCell<Clock>,
    timer: RefCell<Option<glib::SourceId>>,
    /// Apps opened a moment ago, until their window shows.
    starting: RefCell<Vec<String>>,
    seen: RefCell<Vec<DockItem>>,
}

fn separator() -> gtk::Box {
    let s = row(0);
    s.add_css_class("pc-line");
    s.set_margin_top(14);
    s.set_margin_bottom(14);
    s.set_margin_start(5);
    s.set_margin_end(5);
    s
}

/// Draws the tiles of a layout in the widget's text colour.
pub fn draw_layout(area: &gtk::DrawingArea, cr: &gtk::cairo::Context, w: i32, h: i32, layout: Option<TileLayout>) {
    let c = area.color();
    let boxes: Vec<PixelRect> = match layout {
        None => [(0, 0, w * 7 / 10, h * 7 / 10), (w * 3 / 10, h * 3 / 10, w, h)]
            .into_iter()
            .filter_map(|(l, t, r, b)| PixelRect::new(l, t, r, b))
            .collect(),
        Some(l) => {
            let n = match l {
                TileLayout::Split50 | TileLayout::Split60 => 2,
                TileLayout::MasterStack => 3,
                TileLayout::Grid2x2 => 4,
                TileLayout::Monocle => 1,
            };
            // The tiler leaves a gap around everything as well; here only between tiles.
            let gap = 2;
            PixelRect::new(-gap, -gap, w + gap, h + gap).map(|a| frames(l, n, a, gap)).unwrap_or_default()
        }
    };
    for (i, b) in boxes.iter().enumerate() {
        if layout.is_none() && i == 1 {
            // A gap where the front window covers the one behind.
            cr.set_operator(gtk::cairo::Operator::Clear);
            cr.rectangle(f64::from(b.left) - 2.0, f64::from(b.top) - 2.0, f64::from(w), f64::from(h));
            let _ = cr.fill();
            cr.set_operator(gtk::cairo::Operator::Over);
        }
        let (x, y) = (f64::from(b.left), f64::from(b.top));
        let (bw, bh) = (f64::from(b.right - b.left), f64::from(b.bottom - b.top));
        let r = 2.0_f64.min(bw / 2.0).min(bh / 2.0);
        cr.new_sub_path();
        for (cx, cy, a) in [(x + bw - r, y + r, -90.0_f64), (x + bw - r, y + bh - r, 0.0), (x + r, y + bh - r, 90.0), (x + r, y + r, 180.0)] {
            cr.arc(cx, cy, r, a.to_radians(), (a + 90.0).to_radians());
        }
        cr.close_path();
        let strong = i == 0 || layout == Some(TileLayout::Split50) || layout == Some(TileLayout::Grid2x2);
        let alpha = match (layout, i) {
            (None, 0) => 0.55,
            (None, _) => 0.95,
            _ if strong => 0.95,
            _ => 0.5,
        };
        cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), alpha);
        let _ = cr.fill();
    }
}

/// `(time, date)` of this computer.
fn now(hours_24: bool) -> (String, String) {
    let Ok(t) = glib::DateTime::now_local() else { return Default::default() };
    let f = |s: &str| t.format(s).map(|g| g.trim().to_owned()).unwrap_or_default();
    (f(if hours_24 { "%H:%M" } else { "%l:%M %p" }), f("%a %-e %b"))
}

fn battery_symbol(percent: u8, charging: bool) -> &'static str {
    match (charging, percent) {
        (true, _) => "battery_charging_full",
        (_, 0..=10) => "battery_alert",
        (_, 11..=35) => "battery_2_bar",
        (_, 36..=65) => "battery_4_bar",
        (_, 66..=90) => "battery_6_bar",
        _ => "battery_full",
    }
}

fn swap(holder: &gtk::Box, shown: &Cell<&'static str>, symbol: &'static str, px: i32) {
    if shown.replace(symbol) != symbol || holder.first_child().is_none() {
        style::clear(holder);
        holder.append(&style::glyph(symbol, px));
    }
}

impl Taskbar {
    pub fn new(cx: &Cx) -> Rc<Taskbar> {
        let root = gtk::CenterBox::new();
        root.add_css_class("pc-bar");
        root.set_size_request(-1, style::BAR_HEIGHT);

        let left = row(2);
        left.set_valign(gtk::Align::Center);
        let start = icon_button(sym::APPS, "Apps", 22);
        start.add_css_class("pc-start");
        let back = icon_button("arrow_back", "Back", 20);
        let home = icon_button(sym::HOME, "Show desktop", 20);
        let tasks = icon_button("select_window", "Task view", 20);
        for b in [&start, &back, &home, &tasks] {
            left.append(b);
        }
        root.set_start_widget(Some(&left));

        let strip = row(2);
        strip.set_valign(gtk::Align::Center);
        let empty = style::label("Open an app to begin", &["pc-muted"]);
        let middle = row(0);
        middle.append(&empty);
        middle.append(&strip);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        scroll.set_propagate_natural_width(true);
        scroll.set_child(Some(&middle));
        // The wheel moves through a strip that does not fit.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let adj = scroll.hadjustment();
        wheel.connect_scroll(move |_, _, dy| {
            adj.set_value(adj.value() + dy * 46.0);
            glib::Propagation::Stop
        });
        scroll.add_controller(wheel);
        root.set_center_widget(Some(&scroll));

        let right = row(2);
        right.set_valign(gtk::Align::Center);
        let released = style::button(&gtk::Label::new(Some("Shortcuts off")), "Use shortcuts in PC Mode", &["pc-released", "pc-icon"]);
        released.set_tooltip_text(Some("Alt+Tab and Super go to this computer. Click to send them to PC Mode."));
        released.set_valign(gtk::Align::Center);
        released.set_visible(false);
        released.set_margin_end(4);
        let layout: Rc<Cell<Option<TileLayout>>> = Rc::default();
        let layout_glyph = gtk::DrawingArea::new();
        layout_glyph.set_content_width(20);
        layout_glyph.set_content_height(14);
        layout_glyph.set_halign(gtk::Align::Center);
        layout_glyph.set_valign(gtk::Align::Center);
        let l2 = Rc::clone(&layout);
        layout_glyph.set_draw_func(move |a, cr, w, h| draw_layout(a, cr, w, h, l2.get()));
        let layouts = style::button(&layout_glyph, "Window layout", &["pc-icon"]);
        layouts.set_tooltip_text(Some("Window layout"));
        layouts.set_valign(gtk::Align::Center);
        layouts.set_visible(false);
        let switcher = LayoutSwitcher::new(cx);

        let inside = row(6);
        let link = row(0);
        let route = style::label("", &["pc-num"]);
        route.set_margin_end(4);
        let battery_icon = row(0);
        let battery = style::label("", &["pc-num"]);
        inside.append(&link);
        inside.append(&route);
        inside.append(&battery_icon);
        inside.append(&battery);
        let tray = style::button(&inside, "Quick Settings", &["pc-tray"]);
        tray.set_valign(gtk::Align::Center);

        let bell_face = gtk::Overlay::new();
        bell_face.set_child(Some(&style::glyph(sym::ALERTS, 20)));
        let count = gtk::Label::new(None);
        count.add_css_class("pc-badge");
        count.set_halign(gtk::Align::End);
        count.set_valign(gtk::Align::Start);
        count.set_margin_start(11);
        count.set_visible(false);
        bell_face.add_overlay(&count);
        bell_face.set_measure_overlay(&count, false);
        let bell = style::button(&bell_face, "Notifications", &["pc-icon"]);
        bell.set_valign(gtk::Align::Center);

        let time = gtk::Label::new(None);
        time.add_css_class("pc-num");
        time.set_xalign(1.0);
        let date = gtk::Label::new(None);
        date.add_css_class("pc-date");
        date.set_xalign(1.0);
        let stack = column(0);
        stack.set_valign(gtk::Align::Center);
        stack.append(&time);
        stack.append(&date);
        let clock = style::button(&stack, "Calendar", &["pc-tray"]);
        clock.set_valign(gtk::Align::Center);

        let leave = icon_button("power_settings_new", "Leave PC Mode", 20);
        let game = icon_button("sports_esports", "Game mode", 20);
        game.set_visible(false);
        let c = cx.clone();
        game.connect_clicked(move |_| {
            c.close_panels();
            c.send(ShellAction::GameMode);
        });
        right.append(&released);
        right.append(&game);
        right.append(&layouts);
        right.append(&switcher.root);
        right.append(&separator());
        right.append(&tray);
        right.append(&bell);
        right.append(&clock);
        right.append(&leave);
        root.set_end_widget(Some(&right));

        for (b, p) in [(&start, Panel::Launcher), (&tasks, Panel::Tasks), (&tray, Panel::Quick), (&bell, Panel::Notifications), (&clock, Panel::Notifications)] {
            let cx = cx.clone();
            b.connect_clicked(move |_| cx.toggle(p));
        }
        for (b, a) in [(&back, ShellAction::Back), (&home, ShellAction::ShowDesktop), (&leave, ShellAction::Exit)] {
            let cx = cx.clone();
            b.connect_clicked(move |_| {
                cx.close_panels();
                cx.send(a.clone());
            });
        }
        {
            let cx = cx.clone();
            released.connect_clicked(move |_| cx.capture(true));
        }

        let t = Rc::new(Taskbar {
            root,
            cx: cx.clone(),
            start,
            back,
            home,
            tasks,
            strip,
            empty,
            dock: RefCell::default(),
            layouts: layouts.clone(),
            layout_glyph,
            layout,
            switcher,
            game,
            released,
            tray,
            link,
            route,
            link_symbol: Cell::new(""),
            battery,
            battery_icon,
            battery_symbol: Cell::new(""),
            bell,
            count,
            clock,
            time,
            date,
            clock_mode: RefCell::new(Clock::Fixed { time: String::new(), date: String::new() }),
            timer: RefCell::default(),
            starting: RefCell::default(),
            seen: RefCell::default(),
        });
        let weak = Rc::downgrade(&t);
        layouts.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                t.choose_layout();
            }
        });
        t
    }

    /// 0: everything. 1: one button for the layouts, the route as a symbol. 2: no date and no desktop
    /// button. 3: only what a narrow window needs.
    pub fn set_density(&self, level: u8) {
        self.switcher.root.set_visible(level < 1);
        self.route.set_visible(level < 1);
        self.layouts.set_visible((1..3).contains(&level));
        self.date.set_visible(level < 2);
        self.home.set_visible(level < 2);
        self.battery_icon.set_visible(level < 2);
        self.tasks.set_visible(level < 3);
    }

    /// Marks the button of the open panel.
    pub fn set_open(&self, open: Option<Panel>) {
        for (b, p) in [(&self.start, Panel::Launcher), (&self.tasks, Panel::Tasks), (&self.tray, Panel::Quick), (&self.bell, Panel::Notifications)] {
            set_class(b, "pc-open", open == Some(p));
        }
    }

    /// None of them came.
    pub fn forget_starting(self: &Rc<Self>) {
        self.starting.borrow_mut().clear();
        self.refresh_dock();
    }

    /// The user wants shortcuts here, but the compositor keeps them.
    pub fn set_released(&self, released: bool) {
        self.released.set_visible(released);
    }

    /// `package` was just opened: show it right away.
    pub fn mark_starting(self: &Rc<Self>, package: &str) {
        let running = self.cx.model().windows.iter().any(|w| w.package == package);
        if running || self.starting.borrow().iter().any(|p| p == package) {
            return;
        }
        self.starting.borrow_mut().push(package.to_owned());
        self.refresh_dock();
        let weak = Rc::downgrade(self);
        let p = package.to_owned();
        glib::timeout_add_local_once(STARTING, move || {
            if let Some(t) = weak.upgrade() {
                t.starting.borrow_mut().retain(|q| *q != p);
                t.refresh_dock();
            }
        });
    }

    pub fn update(self: &Rc<Self>, m: &ShellModel) {
        self.starting.borrow_mut().retain(|p| !m.windows.iter().any(|w| w.package == *p));
        self.draw_dock(m);
        self.back.set_sensitive(!m.windows.is_empty());
        self.game.set_visible(m.game.is_some());
        set_class(&self.game, "pc-open", m.game == Some(true));
        let tip = if m.game == Some(true) { "Game mode is on" } else { "Game mode: mouse and keys play the game" };
        self.game.set_tooltip_text(Some(tip));
        if self.layout.replace(m.layout) != m.layout {
            self.layout_glyph.queue_draw();
            self.layouts.set_tooltip_text(Some(&format!("Window layout: {}", title(m.layout))));
        }
        self.switcher.set(m.layout);

        let symbol = match m.link.kind {
            LinkKind::Usb => sym::USB,
            LinkKind::Wifi => sym::WIFI,
            LinkKind::Lost => sym::LINK_OFF,
        };
        swap(&self.link, &self.link_symbol, symbol, 18);
        set_class(&self.link, "pc-lost", m.link.kind == LinkKind::Lost);
        self.route.set_text(&route_text(&m.link).unwrap_or_default());
        self.battery.set_visible(m.battery.is_some());
        if let Some(b) = m.battery {
            swap(&self.battery_icon, &self.battery_symbol, battery_symbol(b.percent, b.charging), 18);
            self.battery.set_text(&format!("{}%", b.percent));
            set_class(&self.battery, "pc-lost", b.percent <= 15 && !b.charging);
        } else {
            style::clear(&self.battery_icon);
        }
        let tip = if m.link.detail.is_empty() { "Quick Settings".to_owned() } else { format!("Quick Settings: {}", m.link.detail) };
        if self.tray.tooltip_text().as_deref() != Some(tip.as_str()) {
            self.tray.set_tooltip_text(Some(&tip));
        }

        let n = m.notifications.len();
        let text = badge(n);
        self.count.set_visible(text.is_some());
        self.count.set_text(text.as_deref().unwrap_or_default());
        let say = match n {
            0 => "Notifications".to_owned(),
            1 => "1 notification".to_owned(),
            n => format!("{n} notifications"),
        };
        if self.bell.tooltip_text().as_deref() != Some(say.as_str()) {
            style::name_for_a11y(&self.bell, &say);
            self.bell.set_tooltip_text(Some(&say));
        }

        if *self.clock_mode.borrow() != m.clock || self.time.text().is_empty() {
            self.clock_mode.replace(m.clock.clone());
            self.tick();
        }
    }

    /// Shows the time and wakes up again when the minute changes.
    fn tick(self: &Rc<Self>) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        let (time, date) = match &*self.clock_mode.borrow() {
            Clock::Fixed { time, date } => (time.clone(), date.clone()),
            Clock::System { hours_24 } => {
                let left = glib::DateTime::now_local().map(|t| 60 - t.second().clamp(0, 59)).unwrap_or(30);
                let weak = Rc::downgrade(self);
                let id = glib::timeout_add_seconds_local_once(left.max(1) as u32, move || {
                    if let Some(t) = weak.upgrade() {
                        t.timer.take();
                        t.tick();
                    }
                });
                *self.timer.borrow_mut() = Some(id);
                now(*hours_24)
            }
        };
        style::name_for_a11y(&self.clock, &format!("{time}, {date}. Calendar"));
        self.time.set_text(&time);
        self.date.set_text(&date);
    }

    fn refresh_dock(self: &Rc<Self>) {
        let m = self.cx.model().clone();
        self.draw_dock(&m);
    }

    fn draw_dock(self: &Rc<Self>, m: &ShellModel) {
        let items = dock_items(&m.pinned, &m.windows, &self.starting.borrow());
        self.empty.set_visible(items.is_empty());
        let mut dock = self.dock.borrow_mut();
        // Gone apps leave, new ones come, and the order follows the items.
        dock.retain(|d| {
            let stays = items.iter().any(|i| i.package == d.item.borrow().package);
            if !stays {
                self.strip.remove(&d.button);
            }
            stays
        });
        let mut next: Vec<Rc<DockButton>> = Vec::with_capacity(items.len());
        let mut before: Option<gtk::Widget> = None;
        for i in &items {
            let have = dock.iter().find(|d| d.item.borrow().package == i.package).cloned();
            let d = have.unwrap_or_else(|| {
                let d = self.dock_button(i);
                self.strip.append(&d.button);
                d
            });
            if d.button.prev_sibling() != before {
                self.strip.reorder_child_after(&d.button, before.as_ref());
            }
            d.show(i, m);
            before = Some(d.button.clone().upcast());
            next.push(d);
        }
        *dock = next;
        self.seen.replace(items);
    }

    fn dock_button(self: &Rc<Self>, i: &DockItem) -> Rc<DockButton> {
        let col = column(3);
        col.set_valign(gtk::Align::Center);
        let face = row(0);
        face.set_halign(gtk::Align::Center);
        let ind = row(0);
        ind.add_css_class("pc-ind");
        ind.set_halign(gtk::Align::Center);
        col.append(&face);
        col.append(&ind);
        let button = style::button(&col, "", &["pc-dock"]);
        // The first `show` must see a change.
        let blank = DockItem { package: i.package.clone(), pinned: false, windows: vec![u32::MAX], focused: false, minimized: false, starting: false };
        let d = Rc::new(DockButton { button: button.clone(), face, ind, item: RefCell::new(blank), icon: RefCell::default(), label: RefCell::default() });
        let (t, w) = (Rc::downgrade(self), Rc::downgrade(&d));
        button.connect_clicked(move |_| {
            if let (Some(t), Some(d)) = (t.upgrade(), w.upgrade()) {
                t.click(&d);
            }
        });
        let g = gtk::GestureClick::new();
        g.set_button(0);
        let (t, w) = (Rc::downgrade(self), Rc::downgrade(&d));
        g.connect_pressed(move |g, _, _, _| {
            let (Some(t), Some(d)) = (t.upgrade(), w.upgrade()) else { return };
            let package = d.item.borrow().package.clone();
            match g.current_button() {
                gdk::BUTTON_SECONDARY => {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    app_menu(&t.cx, &d.button, None, &package);
                }
                gdk::BUTTON_MIDDLE => {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    let top = d.item.borrow().windows.first().copied();
                    if let Some(id) = top {
                        t.cx.send(ShellAction::Close(id));
                    }
                }
                _ => {}
            }
        });
        button.add_controller(g);
        d
    }

    fn click(&self, d: &DockButton) {
        let i = d.item.borrow().clone();
        self.cx.close_panels();
        match dock_click(&i) {
            DockClick::Launch => self.cx.launch(&i.package),
            DockClick::Focus(id) => self.cx.send(ShellAction::Focus(id)),
            DockClick::Minimize(id) => self.cx.send(ShellAction::Minimize(id)),
            DockClick::Choose => {
                let m = self.cx.model().clone();
                let list = m.windows.iter().filter(|w| w.package == i.package).map(|w| {
                    let (cx, id) = (self.cx.clone(), w.id);
                    let symbol = if w.minimized { "minimize" } else { "select_window" };
                    Some(item(symbol, &m.window_title(w), move || cx.send(ShellAction::Focus(id))))
                });
                let cx = self.cx.clone();
                menu(&d.button, None, list.collect(), move || cx.focus_display());
            }
        }
    }

    /// Super+1 to 9.
    pub fn activate(&self, index: usize) {
        let d = self.dock.borrow().get(index).cloned();
        if let Some(d) = d {
            self.click(&d);
        }
    }

    fn choose_layout(&self) {
        let cx = self.cx.clone();
        self.cx.close_panels();
        let pop = style::popover(&self.layouts, None, move || cx.focus_display());
        let grid = gtk::Grid::new();
        grid.set_row_spacing(2);
        grid.set_column_spacing(2);
        grid.set_column_homogeneous(true);
        let all = std::iter::once(None).chain(TileLayout::ALL.into_iter().map(Some));
        for (n, l) in all.enumerate() {
            let pic = gtk::DrawingArea::new();
            pic.set_content_width(72);
            pic.set_content_height(42);
            pic.set_halign(gtk::Align::Center);
            pic.set_draw_func(move |a, cr, w, h| draw_layout(a, cr, w, h, l));
            let col = column(7);
            col.append(&pic);
            col.append(&gtk::Label::new(Some(title(l))));
            let b = style::button(&col, title(l), &["pc-layout"]);
            set_class(&b, "pc-on", self.layout.get() == l);
            let (cx, weak) = (self.cx.clone(), pop.downgrade());
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.popdown();
                }
                cx.send(ShellAction::SetLayout(l));
            });
            let n = i32::try_from(n).unwrap_or(0);
            grid.attach(&b, n % 3, n / 3, 1, 1);
        }
        pop.set_child(Some(&grid));
        pop.popup();
    }

    #[cfg(test)]
    pub fn layouts_button(&self) -> &gtk::Button {
        &self.layouts
    }

    #[cfg(test)]
    pub fn dock_widget(&self, i: usize) -> gtk::Widget {
        self.dock.borrow()[i].button.clone().upcast()
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
    }
}

impl DockButton {
    fn show(&self, i: &DockItem, m: &ShellModel) {
        let label = m.label(&i.package);
        let icon = m.icon(&i.package).cloned();
        let named = *self.label.borrow() == label;
        if !named || *self.icon.borrow() != icon || self.face.first_child().is_none() {
            style::clear(&self.face);
            self.face.append(&app_icon(&label, icon.as_ref(), ICON));
            self.icon.replace(icon);
        }
        if named && *self.item.borrow() == *i {
            return;
        }
        let n = i.windows.len();
        set_class(&self.button, "pc-focused", i.focused);
        set_class(&self.button, "pc-min", i.minimized);
        set_class(&self.button, "pc-starting", i.starting);
        set_class(&self.ind, "pc-running", n > 0);
        set_class(&self.ind, "pc-many", n > 1);
        set_class(&self.ind, "pc-focused", i.focused);
        let state = match (i.starting, n, i.focused, i.minimized) {
            (true, ..) => "opening".to_owned(),
            (_, 0, ..) => "not open".to_owned(),
            (_, 1, true, _) => "in front".to_owned(),
            (_, 1, _, true) => "minimized".to_owned(),
            (_, 1, ..) => "open".to_owned(),
            (_, n, ..) => format!("{n} windows"),
        };
        style::name_for_a11y(&self.button, &format!("{label}, {state}"));
        self.button.set_tooltip_text(Some(&label));
        self.label.replace(label);
        self.item.replace(i.clone());
    }
}

fn window_items(cx: &Cx, w: &WindowInfo) -> Vec<Option<MenuItem>> {
    let act = |symbol, text: &str, a: ShellAction| {
        let cx = cx.clone();
        Some(item(symbol, text, move || cx.send(a.clone())))
    };
    let id = w.id;
    let mut v = Vec::new();
    if w.maximized && !w.minimized {
        v.push(act("close_fullscreen", "Restore size", ShellAction::Restore(id)));
    } else {
        v.push(act("open_in_full", "Maximize", ShellAction::Maximize(id)));
    }
    v.push(act("splitscreen_left", "Left half", ShellAction::Snap(id, TileSnap::Left)));
    v.push(act("splitscreen_right", "Right half", ShellAction::Snap(id, TileSnap::Right)));
    if !w.minimized {
        v.push(act("minimize", "Minimize", ShellAction::Minimize(id)));
    }
    v
}

/// The right-click menu of an app, on the taskbar and in the launcher.
pub fn app_menu(cx: &Cx, parent: &impl IsA<gtk::Widget>, at: Option<(f64, f64)>, package: &str) {
    let m = cx.model().clone();
    let own: Vec<&WindowInfo> = m.windows.iter().filter(|w| w.package == package).collect();
    let mut items: Vec<Option<MenuItem>> = Vec::new();
    if let Some(top) = own.first() {
        items.extend(window_items(cx, top));
        items.push(None);
    } else {
        let (cx, p) = (cx.clone(), package.to_owned());
        items.push(Some(item("open_in_new", "Open", move || {
            cx.close_panels();
            cx.launch(&p);
        })));
    }
    let (c2, p) = (cx.clone(), package.to_owned());
    let pinned = m.is_pinned(package);
    items.push(Some(item(if pinned { "keep_off" } else { "keep" }, if pinned { "Unpin from taskbar" } else { "Pin to taskbar" }, move || {
        c2.send(ShellAction::TogglePin(p.clone()));
    })));
    let (c3, p) = (cx.clone(), package.to_owned());
    let here = m.is_on_desktop(package);
    items.push(Some(item(if here { "remove" } else { "add" }, if here { "Remove from desktop" } else { "Add to desktop" }, move || {
        let mut icons = c3.model().desktop.clone();
        if here {
            icons.retain(|i| i.package != p);
        } else if icons.len() < MAX_ICONS {
            icons.push(DesktopIcon::new(&p));
        }
        c3.send(ShellAction::SetDesktop(icons));
    })));
    if !own.is_empty() {
        let ids: Vec<u32> = own.iter().map(|w| w.id).collect();
        let cx = cx.clone();
        let text = if ids.len() > 1 { format!("Close {} windows", ids.len()) } else { "Close".to_owned() };
        let mut close = item("close", &text, move || {
            for id in &ids {
                cx.send(ShellAction::Close(*id));
            }
        });
        close.warn = true;
        items.push(Some(close));
    }
    let cx = cx.clone();
    menu(parent, at, items, move || cx.focus_display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_symbols() {
        assert_eq!(battery_symbol(5, false), "battery_alert");
        assert_eq!(battery_symbol(5, true), "battery_charging_full");
        assert_eq!(battery_symbol(100, false), "battery_full");
    }

    #[test]
    fn the_clock_has_no_padding() {
        let (t, d) = now(false);
        assert!(!t.starts_with(' ') && !t.is_empty() && !d.contains("  "));
    }
}
