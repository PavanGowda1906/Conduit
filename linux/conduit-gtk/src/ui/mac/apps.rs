//! Apps: the phone's apps as icons, like a Finder folder. Pinned and recent apps and the open app
//! windows on top, then everything, in one virtualised list: only the rows on screen exist, so
//! hundreds of apps cost nothing.
//!
//! This file only draws. The list, icons, pins, recents and every action on the phone, with the
//! wrong-phone protection, are [`crate::ui::apps::catalog`]'s, shared with the old page.
//!
//! A click or Enter opens the app in its window (or brings that window to the front); a right click,
//! the menu key or the tile's "…" lists the rest. Typing anywhere searches, Enter then opens the
//! first match, the arrow keys walk over the icons. `.apk` files dropped on the page are installed.

use super::app_info;
use super::offline::Offline;
use crate::design::mac::{
    app_label, button, card_padded, ic, icon, icon_button, menu_popover, search_field, section, small, strong,
    AppTile, Kind, List, MenuItem, Notice, NoticeKind, Page, Plate, Row, Section as Part, Segmented, ToolGroup,
};
use crate::design::widgets::set_accessible_label;
use crate::features::app_windows::Orientation;
use crate::features::phone_apps;
use crate::ui::alerts::Link;
use crate::ui::apps::catalog::{
    self, display_name, human_size, recently_updated, Catalog, JobState, Listing, SizesState, SortMode,
    FILTER_ALL,
};
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_ffi::AppInfo;
use conduit_scrcpy::continue_here::BACK_TO_PHONE;
use conduit_scrcpy::shell;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

const TILE: i32 = 56;
/// Least width of a cell; the row shares what is left.
const CELL_W: i32 = 100;
/// Under this width the head takes two lines.
const STACK_W: i32 = 500;
/// Space around the list for the focus rings and the scroll bar.
const GAP: i32 = 16;

/// What one row of the list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// App windows, pinned and recent apps.
    Top,
    Head,
    /// Apps `at..at + n` of the listing.
    Tiles { at: usize, n: usize },
    /// Why there are no tiles.
    Nothing,
}

/// The rows for `apps` tiles in `cols` columns.
fn lines(top: bool, apps: usize, cols: usize) -> Vec<Line> {
    let cols = cols.max(1);
    let mut v = Vec::new();
    if top {
        v.push(Line::Top);
    }
    v.push(Line::Head);
    if apps == 0 {
        v.push(Line::Nothing);
    }
    v.extend((0..apps.div_ceil(cols)).map(|r| Line::Tiles { at: r * cols, n: cols.min(apps - r * cols) }));
    v
}

/// How many columns fit in `w`.
fn columns(w: i32) -> usize {
    usize::try_from(w / CELL_W).unwrap_or(1).clamp(3, 14)
}

/// Where the arrow keys lead from icon `at` of `len`.
fn step(at: usize, len: usize, cols: usize, key: gdk::Key) -> Option<usize> {
    let to = match key {
        gdk::Key::Left => at.checked_sub(1)?,
        gdk::Key::Right => at + 1,
        gdk::Key::Up => at.checked_sub(cols)?,
        // The last row may be shorter: end on its last icon.
        gdk::Key::Down if at / cols < len.saturating_sub(1) / cols => (at + cols).min(len - 1),
        gdk::Key::Home => 0,
        gdk::Key::End => len.checked_sub(1)?,
        _ => return None,
    };
    (to < len && to != at).then_some(to)
}

// ---- One icon -------------------------------------------------------------------------------------

/// An icon with its name. Cells are reused for other apps while the list scrolls.
pub(super) struct AppCell {
    root: gtk::Overlay,
    button: gtk::Button,
    tile: AppTile,
    name: gtk::Label,
    size: gtk::Label,
    dot: gtk::Box,
    app: RefCell<Option<AppInfo>>,
    /// The icon on the tile belongs to this app and update.
    real: RefCell<Option<(String, i64)>>,
}

impl AppCell {
    fn new(view: &Weak<View>) -> Rc<AppCell> {
        let tile = AppTile::new(TILE);
        let inner = app_label(&tile, "");
        let name = inner.last_child().and_downcast::<gtk::Label>().unwrap_or_default();
        name.set_max_width_chars(11);
        let size = gtk::Label::new(None);
        size.add_css_class("mac-tiny");
        size.set_visible(false);
        inner.append(&size);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        for c in ["mac-dot", "tiny", "live"] {
            dot.add_css_class(c);
        }
        dot.set_halign(gtk::Align::Center);
        dot.set_opacity(0.0);
        inner.append(&dot);
        let button = gtk::Button::builder().child(&inner).build();
        button.add_css_class("mac-app-cell");
        let more = icon_button(ic::MORE, "More for this app");
        more.add_css_class("mac-app-more");
        more.set_halign(gtk::Align::End);
        more.set_valign(gtk::Align::Start);
        // Reached with the menu key instead, so Tab does not stop twice on every icon.
        more.set_focusable(false);
        let root = gtk::Overlay::new();
        root.set_child(Some(&button));
        root.add_overlay(&more);
        root.set_hexpand(true);
        let c = Rc::new(AppCell { root, button, tile, name, size, dot, app: RefCell::new(None), real: RefCell::new(None) });

        let (v, me) = (view.clone(), Rc::downgrade(&c));
        c.button.connect_clicked(move |_| {
            if let Some((v, a)) = v.upgrade().zip(me.upgrade().and_then(|c| c.app())) {
                v.cat.open_or_show(&a);
            }
        });
        let (v, me) = (view.clone(), Rc::downgrade(&c));
        let menu = Rc::new(move |at: Option<(f64, f64)>| {
            let Some((v, c)) = v.upgrade().zip(me.upgrade()) else { return };
            if let Some(a) = c.app() {
                v.popup(&a, c.button.upcast_ref(), at);
            }
        });
        let m = Rc::clone(&menu);
        more.connect_clicked(move |b| m(Some((f64::from(b.parent().map_or(0, |p| p.width()) - 16), 30.0))));
        let right = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let m = Rc::clone(&menu);
        right.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            m(Some((x, y)));
        });
        c.button.add_controller(right);
        let keys = gtk::ShortcutController::new();
        for t in ["Menu", "<Shift>F10"] {
            let m = Rc::clone(&menu);
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(t),
                Some(gtk::CallbackAction::new(move |_, _| {
                    m(None);
                    glib::Propagation::Stop
                })),
            ));
        }
        c.button.add_controller(keys);
        c
    }

    fn app(&self) -> Option<AppInfo> {
        self.app.borrow().clone()
    }

    fn package(&self) -> Option<String> {
        self.app.borrow().as_ref().map(|a| a.package.clone())
    }

    /// Shows `app`, or an empty place at the end of a row.
    fn show(&self, cat: &Catalog, app: Option<&AppInfo>, first_match: bool) {
        self.root.set_opacity(if app.is_some() { 1.0 } else { 0.0 });
        self.root.set_sensitive(app.is_some());
        let new = *self.app.borrow() != app.cloned();
        if new {
            self.app.replace(app.cloned());
        }
        let Some(a) = app else { return };
        if new {
            let name = display_name(a);
            self.name.set_text(name);
            self.button.set_tooltip_text(Some(&format!("{name}\n{}", a.package)));
            set_accessible_label(&self.button, &format!("Open {name} in a window"), false);
        }
        let stamp = (a.package.clone(), a.last_update_ms);
        if self.real.borrow().as_ref() != Some(&stamp) {
            let real = dress(&self.tile, cat, a);
            self.real.replace(real.then_some(stamp));
        }
        let size = (cat.sort.get() == SortMode::Size).then(|| cat.sizes.borrow().get(&a.package).map(|s| human_size(s.total()))).flatten();
        self.size.set_visible(size.is_some());
        self.size.set_text(size.as_deref().unwrap_or_default());
        let (open, starting) = (cat.is_open(&a.package), cat.is_launching(&a.package));
        self.dot.set_opacity(if open || starting { 1.0 } else { 0.0 });
        set_class(&self.dot, "busy", starting && !open);
        // Enter in the search field opens this one.
        set_class(&self.button, "first", first_match);
        self.button.update_property(&[gtk::accessible::Property::Description(match (open, starting) {
            (true, _) => "Open in a window",
            (_, true) => "Starting",
            _ => "",
        })]);
    }
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.as_ref().add_css_class(class);
    } else {
        w.as_ref().remove_css_class(class);
    }
}

/// The app's own icon, or its letter until it is known. `true`: the real one.
pub(super) fn dress(tile: &AppTile, cat: &Catalog, a: &AppInfo) -> bool {
    if let Some(t) = cat.icon(&a.package) {
        tile.set_picture(&t);
        return true;
    }
    match cat.sample_symbol(&a.package).and_then(|_| sample_tile(&a.package)) {
        Some((path, colour)) => tile.set_symbol(path, colour),
        None => tile.set_letter(display_name(a)),
    }
    false
}

/// Icon and plate of a sample app in a demo run.
pub(super) fn sample_tile(package: &str) -> Option<(&'static str, Plate)> {
    Some(match package.strip_prefix("com.example.")? {
        "chat" => (ic::CHAT, Plate::Green),
        "mail" => (ic::MAIL, Plate::Blue),
        "browser" => (ic::BROWSER, Plate::Sky),
        "photos" => (ic::PHOTO, Plate::Orange),
        "music" => (ic::MUSIC, Plate::Pink),
        "podcasts" => (ic::MIC, Plate::Pink),
        "maps" => (ic::MAP, Plate::Teal),
        "notes" => (ic::NOTE, Plate::Yellow),
        "calendar" => (ic::CALENDAR, Plate::Red),
        "camera" => (ic::CAMERA, Plate::Gray),
        "settings" => (ic::SETTINGS, Plate::Gray),
        "clock" => (ic::CLOCK, Plate::Gray),
        "recorder" => (ic::MIC, Plate::Red),
        "files" => (ic::FOLDER, Plate::Sky),
        "weather" => (ic::SUN, Plate::Sky),
        "translate" => (ic::TEXT, Plate::Blue),
        "reader" => (ic::DOC, Plate::Orange),
        "bank" | "wallet" => (ic::SHIELD, Plate::Blue),
        _ => return None,
    })
}

/// A row of cells, all equally wide.
struct Strip {
    root: gtk::Box,
    cells: RefCell<Vec<Rc<AppCell>>>,
}

impl Strip {
    fn new() -> Strip {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.set_homogeneous(true);
        root.set_hexpand(true);
        Strip { root, cells: RefCell::default() }
    }

    fn fill(&self, view: &Rc<View>, apps: &[AppInfo], cols: usize, first_match: bool) {
        let mut cells = self.cells.borrow_mut();
        while cells.len() > cols {
            if let Some(c) = cells.pop() {
                self.root.remove(&c.root);
            }
        }
        while cells.len() < cols {
            let c = AppCell::new(&Rc::downgrade(view));
            self.root.append(&c.root);
            cells.push(c);
        }
        for (i, c) in cells.iter().enumerate() {
            c.show(&view.cat, apps.get(i), first_match && i == 0);
        }
    }
}

/// Several rows of cells on a card.
struct Shelf {
    part: Part,
    card: gtk::Box,
    strips: RefCell<Vec<Strip>>,
}

impl Shelf {
    fn new(title: &str) -> Shelf {
        let part = section(title);
        let card = card_padded(0);
        card.add_css_class("mac-shelf");
        part.add(&card);
        Shelf { part, card, strips: RefCell::default() }
    }

    fn fill(&self, view: &Rc<View>, apps: &[AppInfo], cols: usize) {
        self.part.root.set_visible(!apps.is_empty());
        let rows: Vec<&[AppInfo]> = apps.chunks(cols.max(1)).collect();
        let mut strips = self.strips.borrow_mut();
        while strips.len() > rows.len() {
            if let Some(s) = strips.pop() {
                self.card.remove(&s.root);
            }
        }
        while strips.len() < rows.len() {
            let s = Strip::new();
            self.card.append(&s.root);
            strips.push(s);
        }
        for (s, r) in strips.iter().zip(rows) {
            s.fill(view, r, cols, false);
        }
    }
}

/// A row of the list: holds the shared parts or a strip of its own.
struct Held {
    root: gtk::Box,
    strip: Strip,
    line: RefCell<Option<Line>>,
}

/// An open or starting app window.
struct WindowRow {
    name: String,
    row: Row,
    tile: AppTile,
    show: gtk::Button,
    close: gtk::Button,
    spinner: gtk::Spinner,
}

pub(super) struct View {
    pub(super) cat: Rc<Catalog>,
    query: RefCell<String>,
    cols: Cell<usize>,
    /// Too narrow for the head's title and choices in one line.
    stacked: Cell<bool>,
    search: gtk::SearchEntry,
    tools: gtk::Box,
    menu: gtk::Popover,
    refresh_notice: Notice,
    job: JobBar,
    offline: Offline,
    body: gtk::Overlay,
    drop: gtk::Box,
    drop_label: gtk::Label,
    // The list.
    list: gtk::ListView,
    model: gio::ListStore,
    rows: RefCell<Vec<Line>>,
    held: RefCell<HashMap<gtk::ListItem, Rc<Held>>>,
    // Shared rows.
    top: gtk::Box,
    windows: Part,
    window_list: List,
    window_rows: RefCell<HashMap<String, Rc<WindowRow>>>,
    pinned: Shelf,
    recent: Shelf,
    head: gtk::Box,
    head_count: gtk::Label,
    filter: Rc<Segmented>,
    nothing: gtk::Box,
    nothing_said: RefCell<String>,
}

/// The running or last install or uninstall, under the toolbar.
struct JobBar {
    root: gtk::Box,
    spinner: gtk::Spinner,
    title: gtk::Label,
    body: gtk::Label,
    time: gtk::Label,
    close: gtk::Button,
}

impl JobBar {
    fn new() -> JobBar {
        let root = gtk::Box::builder().spacing(12).accessible_role(gtk::AccessibleRole::Status).visible(false).build();
        root.add_css_class("mac-notice");
        let spinner = gtk::Spinner::new();
        spinner.add_css_class("mac-spin");
        spinner.set_valign(gtk::Align::Center);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
        words.set_hexpand(true);
        let (title, body) = (strong(""), small(""));
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        body.set_wrap(true);
        words.append(&title);
        words.append(&body);
        let time = gtk::Label::new(None);
        time.add_css_class("mac-tiny");
        time.add_css_class("mac-tnum");
        let close = icon_button(ic::CLOSE, "Dismiss");
        root.append(&spinner);
        root.append(&words);
        root.append(&time);
        root.append(&close);
        JobBar { root, spinner, title, body, time, close }
    }

    fn follow(&self, cat: &Catalog) {
        let job = cat.job.borrow().clone();
        self.root.set_visible(job.is_some());
        let Some(j) = job else { return };
        let running = matches!(j.state, JobState::Running(_));
        set_class(&self.root, "bad", j.state == JobState::Failed);
        self.spinner.set_visible(running);
        self.spinner.set_spinning(running);
        self.title.set_text(&j.title);
        self.body.set_text(&j.body);
        self.body.set_visible(!j.body.is_empty());
        self.time.set_visible(running);
        self.time.set_text(&format!("{}:{:02}", j.elapsed / 60, j.elapsed % 60));
        self.close.set_visible(!running);
    }
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    super::apps_css::install();
    let cat = catalog::shared(ctx);
    let list = gtk::ListView::new(None::<gtk::NoSelection>, None::<gtk::SignalListItemFactory>);
    list.add_css_class("mac-app-list");
    set_accessible_label(&list, "Apps on the phone", false);
    let scroll = gtk::ScrolledWindow::new();
    scroll.add_css_class("mac-scroll");
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&list));
    let body = gtk::Overlay::new();
    body.set_child(Some(&scroll));
    body.set_vexpand(true);

    let offline = Offline::new(ctx, ic::APPS, "apps");
    let stack = gtk::Box::new(gtk::Orientation::Vertical, 0);
    stack.append(&body);
    stack.append(&offline.root);
    let page = Page::fill("Apps", &stack, true);

    // ---- Toolbar ----
    let search = search_field("Search apps");
    search.set_width_chars(1);
    search.set_max_width_chars(18);
    page.add_tool(&search);
    let tools = ToolGroup::new();
    let menu = menu_popover(&[]);
    tools.menu(ic::SORT, "Sort", &menu);
    let add = {
        let c = Rc::clone(&cat);
        tools.button(ic::PLUS, "Install .apk files on the phone", move || c.choose_apks())
    };
    add.set_tooltip_text(Some("Install .apk files on the phone. You can also drop them on this page."));
    page.add_group(&tools);

    // ---- What stays above the list ----
    let refresh_notice = {
        let c = Rc::clone(&cat);
        Notice::new(move || c.refresh())
    };
    let job = JobBar::new();
    {
        let c = Rc::clone(&cat);
        job.close.connect_clicked(move |_| c.dismiss_job());
    }
    page.add_top(&refresh_notice.root);
    page.add_top(&job.root);

    // ---- The shared rows ----
    let top = gtk::Box::new(gtk::Orientation::Vertical, GAP);
    top.set_margin_bottom(GAP);
    let windows = section("In their own window");
    let window_list = List::new();
    windows.add(&window_list.root);
    top.append(&windows.root);
    let (pinned, recent) = (Shelf::new("Pinned"), Shelf::new("Recent"));
    top.append(&pinned.part.root);
    top.append(&recent.part.root);

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    head.set_margin_bottom(6);
    let title = gtk::Label::builder().label("All apps").accessible_role(gtk::AccessibleRole::Heading).build();
    title.add_css_class("mac-h2");
    title.set_margin_start(4);
    let head_count = gtk::Label::new(None);
    head_count.add_css_class("mac-small");
    head_count.set_hexpand(true);
    head_count.set_xalign(0.0);
    head_count.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let filter = Segmented::new(&["All", "Downloaded", "System"], cat.filter.get());
    filter.root.update_property(&[gtk::accessible::Property::Label("Show")]);
    let words = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    words.set_hexpand(true);
    words.append(&title);
    words.append(&head_count);
    head.append(&words);
    filter.root.set_halign(gtk::Align::Start);
    head.append(&filter.root);
    let nothing = gtk::Box::new(gtk::Orientation::Vertical, 0);

    let (drop, drop_label) = drop_hint();
    body.add_overlay(&drop);

    let model = gio::ListStore::new::<glib::BoxedAnyObject>();
    let view = Rc::new(View {
        cat: Rc::clone(&cat),
        query: RefCell::default(),
        cols: Cell::new(columns(1012)),
        stacked: Cell::new(false),
        search: search.clone(),
        tools: tools.root.clone(),
        menu,
        refresh_notice,
        job,
        offline,
        body,
        drop,
        drop_label,
        list: list.clone(),
        model: model.clone(),
        rows: RefCell::default(),
        held: RefCell::default(),
        top,
        windows,
        window_list,
        window_rows: RefCell::default(),
        pinned,
        recent,
        head,
        head_count,
        filter: Rc::clone(&filter),
        nothing,
        nothing_said: RefCell::default(),
    });
    list.set_factory(Some(&factory(&Rc::downgrade(&view))));
    list.set_model(Some(&gtk::NoSelection::new(Some(model))));

    // ---- Input ----
    search.set_key_capture_widget(Some(&stack));
    let weak = Rc::downgrade(&view);
    search.connect_search_changed(move |s| {
        if let Some(v) = weak.upgrade() {
            v.query.replace(s.text().trim().to_lowercase());
            v.render();
            v.to_top();
        }
    });
    let weak = Rc::downgrade(&view);
    search.connect_activate(move |_| {
        if let Some(v) = weak.upgrade() {
            v.open_first_match();
        }
    });
    let weak = Rc::downgrade(&view);
    search.connect_stop_search(move |s| {
        s.set_text("");
        if let Some(v) = weak.upgrade() {
            v.focus(0);
        }
    });
    let weak = Rc::downgrade(&cat);
    filter.connect_changed(move |i| {
        if let Some(c) = weak.upgrade() {
            c.set_filter(i);
        }
    });
    // A list at its top stays there when rows above change their height, the window is resized or a
    // notice appears; GTK would keep some row in the middle in place instead.
    if let Some(a) = list.vadjustment() {
        let (top, moving) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
        let (t, m) = (Rc::clone(&top), Rc::clone(&moving));
        a.connect_value_changed(move |a| {
            if !m.get() {
                t.set(a.value() < 1.0);
            }
        });
        a.connect_changed(move |a| {
            if !top.get() || moving.replace(true) {
                return;
            }
            let (a, moving) = (a.downgrade(), Rc::clone(&moving));
            glib::idle_add_local_once(move || {
                if let Some(a) = a.upgrade() {
                    a.set_value(0.0);
                }
                moving.set(false);
            });
        });
    }
    let weak = Rc::downgrade(&view);
    // The list knows its width only once it is laid out.
    scroll.hadjustment().connect_page_size_notify(move |a| {
        let w = a.page_size() as i32;
        let cols = columns(w);
        if let Some(v) = weak.upgrade().filter(|v| v.cols.get() != cols) {
            v.cols.set(cols);
            v.stacked.set(w < STACK_W);
            let weak = Rc::downgrade(&v);
            glib::idle_add_local_once(move || {
                if let Some(v) = weak.upgrade() {
                    v.render();
                }
            });
        }
    });
    let weak = Rc::downgrade(&view);
    page.connect_narrow(move |on| {
        if let Some(v) = weak.upgrade() {
            set_class(&v.list, "narrow", on);
        }
    });
    view.add_keys(&stack);
    view.add_drop(&stack);

    // ---- Live sources ----
    let weak = Rc::downgrade(&view);
    cat.changed.add(move || {
        if let Some(v) = weak.upgrade() {
            v.render();
        }
    });
    let weak = Rc::downgrade(&view);
    cat.connect_icons(move |_| {
        if let Some(v) = weak.upgrade() {
            v.repaint();
        }
    });
    let weak = Rc::downgrade(&view);
    cat.job_changed.add(move || {
        if let Some(v) = weak.upgrade() {
            v.job.follow(&v.cat);
        }
    });
    let seen = view.job.root.downgrade();
    cat.job_seen.replace(Some(Box::new(move || seen.upgrade().is_some_and(|w| w.is_mapped()))));
    let weak = Rc::downgrade(&view);
    cat.forgotten.add(move || {
        if let Some(v) = weak.upgrade() {
            v.search.set_text("");
        }
    });
    view.job.follow(&cat);
    view.render();
    let keep = RefCell::new(Some(view));
    stack.connect_destroy(move |_| {
        keep.take();
    });
    page
}

fn factory(view: &Weak<View>) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let weak = view.clone();
    f.connect_setup(move |_, item| {
        let (Some(v), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
        item.set_activatable(false);
        item.set_selectable(false);
        // The icons take the keyboard, not the rows.
        item.set_focusable(false);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let h = Rc::new(Held { root: root.clone(), strip: Strip::new(), line: RefCell::new(None) });
        item.set_child(Some(&root));
        v.held.borrow_mut().insert(item.clone(), h);
    });
    let weak = view.clone();
    f.connect_bind(move |_, item| {
        let (Some(v), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
        let line = item.item().and_downcast::<glib::BoxedAnyObject>().map(|o| o.borrow::<Line>().clone());
        let held = v.held.borrow().get(item).map(Rc::clone);
        if let (Some(line), Some(h)) = (line, held) {
            v.bind(&h, line);
        }
    });
    let weak = view.clone();
    f.connect_unbind(move |_, item| {
        let (Some(v), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
        let held = v.held.borrow().get(item).map(Rc::clone);
        if let Some(h) = held {
            h.line.replace(None);
        }
    });
    let weak = view.clone();
    f.connect_teardown(move |_, item| {
        let (Some(v), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>()) else { return };
        v.held.borrow_mut().remove(item);
    });
    f
}

impl View {
    /// Puts what `line` says into the row.
    fn bind(self: &Rc<Self>, h: &Rc<Held>, line: Line) {
        let want: gtk::Widget = match &line {
            Line::Top => self.top.clone().upcast(),
            Line::Head => self.head.clone().upcast(),
            Line::Nothing => self.nothing.clone().upcast(),
            Line::Tiles { at, n } => {
                self.fill(h, *at, *n);
                h.strip.root.clone().upcast()
            }
        };
        if h.root.first_child().as_ref() != Some(&want) {
            while let Some(c) = h.root.first_child() {
                h.root.remove(&c);
            }
            // The shared parts may still be in the row that showed them before.
            if let Some(p) = want.parent().and_downcast::<gtk::Box>() {
                p.remove(&want);
            }
            h.root.append(&want);
        }
        h.line.replace(Some(line));
    }

    fn fill(self: &Rc<Self>, h: &Held, at: usize, n: usize) {
        let apps: Vec<AppInfo> =
            self.cat.shown.borrow().iter().skip(at).take(n).filter_map(|p| self.cat.app(p)).collect();
        let first = at == 0 && !self.query.borrow().is_empty();
        h.strip.fill(self, &apps, self.cols.get(), first);
    }

    /// New icons, sizes or window states in the rows on screen.
    fn repaint(self: &Rc<Self>) {
        let rows: Vec<Rc<Held>> = self.held.borrow().values().map(Rc::clone).collect();
        for h in rows {
            let line = h.line.borrow().clone();
            if let Some(Line::Tiles { at, n }) = line {
                self.fill(&h, at, n);
            }
        }
        self.fill_top();
    }

    fn render(self: &Rc<Self>) {
        let cat = &self.cat;
        let link = cat.link.get();
        let known = !cat.apps.borrow().is_empty();
        let page = match link {
            Link::Live => true,
            Link::Waiting => known,
            Link::Starting | Link::Unpaired | Link::Offline => false,
        };
        self.offline.update(link);
        self.offline.root.set_visible(!page);
        self.body.set_visible(page);
        self.search.set_visible(page);
        self.tools.set_visible(page);
        let error = cat.error.borrow().clone().filter(|_| known && page);
        match (&error, link) {
            (Some(e), _) => self.refresh_notice.show(NoticeKind::Bad, &format!("Couldn't refresh, this is the last known list. {e}"), "Try again"),
            (None, Link::Waiting) if page => {
                self.refresh_notice.show(NoticeKind::Wait, &format!("Reconnecting to {}", cat.phone_name()), "");
            }
            _ => self.refresh_notice.hide(),
        }
        if !page {
            return;
        }
        let query = self.query.borrow().clone();
        let Listing { packages, total, in_filter, .. } = cat.listing(&query);
        let n = packages.len();
        self.head_count.set_text(&match (cat.sort.get(), cat.sizes_state.get()) {
            (SortMode::Size, SizesState::Loading) => "Measuring…".to_owned(),
            (SortMode::Size, SizesState::Failed) => "Sizes unavailable".to_owned(),
            _ if total == 0 => String::new(),
            _ if n == in_filter => n.to_string(),
            _ => format!("{n} of {in_filter}"),
        });
        self.filter.select(cat.filter.get());
        self.head.set_orientation(if self.stacked.get() { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        let same = *cat.shown.borrow() == packages;
        if !same {
            cat.shown.replace(packages);
        }
        self.fill_menu();
        let top = self.fill_top() && query.is_empty();
        if n == 0 {
            self.say_nothing(known, &query);
        }
        self.set_lines(lines(top, n, self.cols.get()));
        self.repaint();
    }

    fn to_top(&self) {
        let list = self.list.downgrade();
        glib::idle_add_local_full(glib::Priority::LOW, move || {
            if let Some(a) = list.upgrade().and_then(|l| l.vadjustment()) {
                a.set_value(0.0);
            }
            glib::ControlFlow::Break
        });
    }

    /// Changes only the rows that differ, so the list keeps its place.
    fn set_lines(&self, want: Vec<Line>) {
        let old = self.rows.replace(want.clone());
        if old == want {
            return;
        }
        // What comes or goes above must not leave the page scrolled into its middle.
        if old.first() != want.first() {
            self.to_top();
        }
        let head = old.iter().zip(&want).take_while(|(a, b)| a == b).count();
        let tail = old.iter().skip(head).rev().zip(want.iter().skip(head).rev()).take_while(|(a, b)| a == b).count();
        let new: Vec<glib::BoxedAnyObject> =
            want.iter().take(want.len() - tail).skip(head).cloned().map(glib::BoxedAnyObject::new).collect();
        self.model.splice(head as u32, (old.len() - tail - head) as u32, &new);
    }

    /// App windows, pinned and recent apps. `false` when there is none of them.
    fn fill_top(self: &Rc<Self>) -> bool {
        let cat = &self.cat;
        let cols = self.cols.get();
        let open: Vec<AppInfo> =
            cat.apps.borrow().iter().filter(|a| cat.is_open(&a.package) || cat.is_launching(&a.package)).cloned().collect();
        let pins: Vec<AppInfo> = cat.pinned().iter().filter_map(|p| cat.app(p)).collect();
        let opened: Vec<AppInfo> = cat.recent().iter().filter_map(|(p, _)| cat.app(p)).take(cols).collect();
        let was_opened = !opened.is_empty();
        let recent = if was_opened { opened } else { recently_updated(&cat.apps.borrow(), cols) };
        self.fill_windows(&open);
        self.pinned.fill(self, &pins, cols);
        self.recent.part.title.set_text(if was_opened { "Recent" } else { "Recently updated" });
        self.recent.fill(self, &recent, cols);
        !(open.is_empty() && pins.is_empty() && recent.is_empty())
    }

    fn fill_windows(self: &Rc<Self>, open: &[AppInfo]) {
        self.windows.root.set_visible(!open.is_empty());
        let mut rows = self.window_rows.borrow_mut();
        rows.retain(|p, r| {
            let stays = open.iter().any(|a| a.package == *p && display_name(a) == r.name);
            if !stays {
                self.window_list.remove(&r.row);
            }
            stays
        });
        for a in open {
            let r = rows.entry(a.package.clone()).or_insert_with(|| {
                let r = Rc::new(self.window_row(a));
                self.window_list.add(&r.row);
                r
            });
            dress(&r.tile, &self.cat, a);
            let starting = !self.cat.is_open(&a.package);
            r.row.set_subtitle(if starting { "Starting…" } else { "Open on this computer" });
            r.spinner.set_visible(starting);
            r.spinner.set_spinning(starting);
            r.show.set_visible(!starting);
            r.close.set_visible(!starting);
        }
    }

    fn window_row(self: &Rc<Self>, a: &AppInfo) -> WindowRow {
        let name = display_name(a).to_owned();
        let tile = AppTile::new(34);
        let show = button("Show", None, Kind::Normal);
        set_accessible_label(&show, &format!("Bring the {name} window to the front"), true);
        let close = icon_button(ic::CLOSE, &format!("Close the {name} window"));
        let spinner = gtk::Spinner::new();
        spinner.add_css_class("mac-spin");
        for (b, closes) in [(&show, false), (&close, true)] {
            let (weak, p) = (Rc::downgrade(&self.cat), a.package.clone());
            b.connect_clicked(move |_| match weak.upgrade() {
                Some(c) if closes => c.close_window(&p),
                Some(c) => c.show_window(&p),
                None => {}
            });
        }
        let row = Row::new(&name).strong().leading(&tile).trailing(&spinner).trailing(&show).trailing(&close);
        WindowRow { name, row, tile, show, close, spinner }
    }

    /// Why no icon is shown, and what helps.
    fn say_nothing(self: &Rc<Self>, known: bool, query: &str) {
        let cat = &self.cat;
        let (path, title, line, action) = if !known {
            let error = cat.error.borrow().clone();
            match error {
                Some(e) => (ic::WARN, "Couldn't load apps", e, "Try again"),
                None if cat.loading.get() || cat.loaded_for.borrow().is_none() => {
                    (ic::APPS, "Loading apps…", "Asking the phone for its apps.".to_owned(), "")
                }
                None => (ic::APPS, "No apps", "The phone reported no apps that can be opened.".to_owned(), ""),
            }
        } else if query.is_empty() {
            (ic::APPS, "Nothing in this filter", "Choose All to see every app.".to_owned(), "")
        } else if cat.hidden_by_filter(query) {
            (ic::SEARCH, "Not in this filter", "Another app on the phone matches.".to_owned(), "Search all apps")
        } else {
            (ic::SEARCH, "No matching apps", "Try part of the name, or of the package.".to_owned(), "")
        };
        let key = format!("{title}\n{line}\n{action}");
        if self.nothing_said.replace(key.clone()) == key {
            return;
        }
        while let Some(c) = self.nothing.first_child() {
            self.nothing.remove(&c);
        }
        let b = (!action.is_empty()).then(|| {
            let b = button(action, None, Kind::Normal);
            let weak = Rc::downgrade(cat);
            b.connect_clicked(move |_| {
                let Some(c) = weak.upgrade() else { return };
                if c.apps.borrow().is_empty() {
                    c.refresh();
                } else {
                    c.set_filter(FILTER_ALL);
                }
            });
            b
        });
        self.nothing.append(&crate::design::mac::empty(path, title, &line, b));
    }

    fn open_first_match(&self) {
        let first = self.cat.shown.borrow().first().and_then(|p| self.cat.app(p));
        match first {
            Some(a) => self.cat.open_or_show(&a),
            None => self.cat.ctx.toast("No app matches the search"),
        }
    }

    // ---- Menus ----

    fn fill_menu(&self) {
        let by = |label: &str, mode: SortMode| {
            let weak = Rc::downgrade(&self.cat);
            MenuItem::new(label, None, move || {
                if let Some(c) = weak.upgrade() {
                    c.set_sort(mode);
                }
            })
            .checked(self.cat.sort.get() == mode)
        };
        let weak = Rc::downgrade(&self.cat);
        let reload = MenuItem::new("Reload the list", Some(ic::ROTATE), move || {
            if let Some(c) = weak.upgrade() {
                c.refresh();
            }
        })
        .enabled(!self.cat.loading.get());
        // A menu that is open keeps its entries.
        if !self.menu.is_visible() {
            crate::design::mac::menu(
                &self.menu,
                &[
                    by("By name", SortMode::Name),
                    by("Recently used first", SortMode::Recent),
                    by("Largest first", SortMode::Size),
                    MenuItem::Separator,
                    reload,
                ],
            );
        }
    }

    /// Everything one can do with an app.
    pub(super) fn items(self: &Rc<Self>, a: &AppInfo) -> Vec<MenuItem> {
        let act = |label: &str, path: &'static str, f: fn(&Rc<View>, &AppInfo)| {
            let (weak, a) = (Rc::downgrade(self), a.clone());
            MenuItem::new(label, Some(path), move || {
                if let Some(v) = weak.upgrade() {
                    f(&v, &a);
                }
            })
        };
        let open = self.cat.is_open(&a.package);
        let mut m = if open {
            vec![
                act("Show its window", ic::WINDOW, |v, a| v.cat.show_window(&a.package)),
                act(if self.cat.goes_back_to_phone(&a.package) { BACK_TO_PHONE } else { "Close its window" }, ic::CLOSE, |v, a| v.cat.close_window(&a.package)),
            ]
        } else {
            vec![
                act("Open in a window", ic::WINDOW, |v, a| v.cat.open_window(&a.package, display_name(a), Orientation::Portrait)),
                act("Open in a wide window", ic::ROTATE, |v, a| v.cat.open_window(&a.package, display_name(a), Orientation::Landscape)),
            ]
        };
        m.push(act("Open on the phone", ic::PHONE, |v, a| v.cat.open_on_phone(&a.package)));
        if self.cat.pc_mode_running() {
            m.push(act("Open in PC Mode", ic::DESKTOP, |v, a| v.cat.open_in_pc_mode(&a.package)));
        }
        m.push(MenuItem::Separator);
        let pinned = self.cat.pinned().contains(&a.package);
        m.push(act(if pinned { "Unpin" } else { "Pin" }, ic::PIN, |v, a| v.cat.toggle_pin(&a.package)));
        if self.cat.f.phone_apps.has(&a.package) {
            m.push(act(phone_apps::REMOVE, ic::COMPUTER, |v, a| v.cat.f.phone_apps.remove(&a.package)));
        } else if self.cat.f.phone_apps.phone_can() {
            m.push(act(phone_apps::ADD, ic::COMPUTER, |v, a| v.cat.add_to_menu(&a.package, display_name(a))));
        } else {
            m.push(act(phone_apps::NEEDS_ANDROID, ic::COMPUTER, |v, _| v.cat.ctx.toast("App windows need Android 10 or later on the phone")));
        }
        m.push(act("Details", ic::INFO, app_info::present));
        if shell::can_uninstall(&a.package, a.is_system) {
            m.push(MenuItem::Separator);
            m.push(act("Uninstall…", ic::TRASH, |v, a| v.ask_uninstall(a)).destructive());
        }
        m
    }

    fn popup(self: &Rc<Self>, a: &AppInfo, on: &gtk::Widget, at: Option<(f64, f64)>) {
        let p = menu_popover(&self.items(a));
        // Not on the icon: that may be recycled while the menu is open.
        p.set_parent(&self.body);
        let (x, y) = at.unwrap_or((f64::from(on.width()) / 2.0, 40.0));
        let from = gtk::graphene::Point::new(x as f32, y as f32);
        if let Some(to) = on.compute_point(&self.body, &from) {
            p.set_pointing_to(Some(&gdk::Rectangle::new(to.x() as i32, to.y() as i32, 1, 1)));
        }
        p.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        p.popup();
    }

    pub(super) fn ask_uninstall(self: &Rc<Self>, a: &AppInfo) {
        self.cat.confirm_uninstall(&a.package, display_name(a), |name| {
            let tile = AppTile::new(40);
            dress(&tile, &self.cat, a);
            let l = List::new();
            l.add(&Row::new(name).strong().subtitle(&a.package).leading(&tile));
            l.root.upcast()
        });
    }

    // ---- Keys and drops ----

    /// Puts the keyboard on icon `at` of the listing, scrolling it into view.
    fn focus(self: &Rc<Self>, at: usize) {
        let row = self.rows.borrow().iter().position(|l| matches!(l, Line::Tiles { at: a, n } if (*a..*a + *n).contains(&at)));
        let (Some(row), Some(package)) = (row, self.cat.shown.borrow().get(at).cloned()) else { return };
        self.list.scroll_to(row as u32, gtk::ListScrollFlags::NONE, None);
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(v) = weak.upgrade() else { return };
            if let Some(b) = v.cell_of(&package).map(|c| c.button.clone()) {
                b.grab_focus();
            }
        });
    }

    /// The icon of `package` in the list, if its row is on screen.
    fn cell_of(&self, package: &str) -> Option<Rc<AppCell>> {
        self.held.borrow().values().filter(|h| matches!(*h.line.borrow(), Some(Line::Tiles { .. }))).find_map(|h| {
            h.strip.cells.borrow().iter().find(|c| c.package().as_deref() == Some(package)).map(Rc::clone)
        })
    }

    /// The icon that has the keyboard, as its place in the listing.
    fn focused(&self) -> Option<usize> {
        self.held.borrow().values().find_map(|h| {
            let Some(Line::Tiles { at, .. }) = *h.line.borrow() else { return None };
            h.strip.cells.borrow().iter().position(|c| c.button.has_focus()).map(|i| at + i)
        })
    }

    fn add_keys(self: &Rc<Self>, on: &gtk::Box) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(v) = weak.upgrade().filter(|_| mods.is_empty()) else { return glib::Propagation::Proceed };
            let len = v.cat.shown.borrow().len();
            match v.focused().and_then(|at| step(at, len, v.cols.get(), key)) {
                Some(to) => {
                    v.focus(to);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        on.add_controller(keys);
        let c = gtk::ShortcutController::new();
        c.set_scope(gtk::ShortcutScope::Managed);
        let key = |trigger: &str, f: fn(&Rc<View>)| {
            let weak = Rc::downgrade(self);
            c.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::CallbackAction::new(move |_, _| match weak.upgrade().filter(|v| v.body.is_mapped()) {
                    Some(v) => {
                        f(&v);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                })),
            ));
        };
        key("<Control>f", |v| {
            v.search.grab_focus();
        });
        key("F5", |v| v.cat.refresh());
        key("<Control>r", |v| v.cat.refresh());
        on.add_controller(c);
    }

    fn add_drop(self: &Rc<Self>, on: &gtk::Box) {
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        target.connect_accept(move |_, drop| {
            let f = drop.formats();
            let files = f.contain_mime_type("text/uri-list") || f.contains_type(gdk::FileList::static_type());
            // Refused while there is no phone to install on: no hint that cannot be kept.
            files && weak.upgrade().is_some_and(|v| v.cat.connected() && !v.cat.demo)
        });
        let weak = Rc::downgrade(self);
        target.connect_enter(move |_, _, _| {
            if let Some(v) = weak.upgrade() {
                v.drop_label.set_text(&format!("Drop .apk files to install them on {}", v.cat.phone_name()));
                v.drop.set_visible(true);
            }
            gdk::DragAction::COPY
        });
        let weak = Rc::downgrade(self);
        target.connect_leave(move |_| {
            if let Some(v) = weak.upgrade() {
                v.drop.set_visible(false);
            }
        });
        let weak = Rc::downgrade(self);
        target.connect_drop(move |_, value, _, _| {
            let (Some(v), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
            v.drop.set_visible(false);
            v.cat.queue_apks(list.files().iter().filter_map(|f| f.path()).collect());
            true
        });
        on.add_controller(target);
    }
}

fn drop_hint() -> (gtk::Box, gtk::Label) {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.add_css_class("mac-drop-over");
    b.set_can_target(false);
    b.set_visible(false);
    let i = icon(ic::DOWNLOAD, 34).weight(1.4);
    i.set_valign(gtk::Align::End);
    i.set_halign(gtk::Align::Center);
    i.set_vexpand(true);
    let label = strong("");
    label.set_xalign(0.5);
    let line = small("They install one after the other. Confirm on the phone if it asks.");
    line.set_xalign(0.5);
    line.set_valign(gtk::Align::Start);
    line.set_vexpand(true);
    b.append(&i);
    b.append(&label);
    b.append(&line);
    (b, label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_has_a_row_per_line_of_icons() {
        assert_eq!(
            lines(true, 23, 10),
            vec![
                Line::Top,
                Line::Head,
                Line::Tiles { at: 0, n: 10 },
                Line::Tiles { at: 10, n: 10 },
                Line::Tiles { at: 20, n: 3 },
            ]
        );
        assert_eq!(lines(false, 0, 10), vec![Line::Head, Line::Nothing]);
        assert_eq!(lines(false, 10, 10).len(), 2);
        assert_eq!(lines(false, 2, 0).len(), 3, "never divides by nothing");
    }

    #[test]
    fn columns_follow_the_width() {
        assert_eq!(columns(1012), 10);
        assert_eq!(columns(668), 6);
        assert_eq!(columns(120), 3);
        assert_eq!(columns(5000), 14);
    }

    #[test]
    fn arrows_walk_the_grid_and_stop_at_its_edges() {
        use gdk::Key;
        // 23 icons, 10 per row: 0..9, 10..19, 20..22.
        let go = |at, k| step(at, 23, 10, k);
        assert_eq!(go(0, Key::Left), None);
        assert_eq!(go(9, Key::Right), Some(10));
        assert_eq!(go(22, Key::Right), None);
        assert_eq!(go(5, Key::Up), None);
        assert_eq!(go(12, Key::Up), Some(2));
        assert_eq!(go(11, Key::Down), Some(21));
        assert_eq!(go(18, Key::Down), Some(22), "the last row is shorter");
        assert_eq!(go(21, Key::Down), None);
        assert_eq!(go(12, Key::Home), Some(0));
        assert_eq!(go(12, Key::End), Some(22));
        assert_eq!(step(0, 0, 10, Key::End), None);
    }
}
