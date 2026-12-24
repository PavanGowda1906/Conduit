//! The app launcher: search, categories, recently opened and all apps. Typing anywhere searches;
//! the best match is selected, arrows move, Enter opens. Lists are recycled, so hundreds of apps
//! open at once.

use super::model::{match_range, search, AppEntry, AppsState, Category, ShellAction, ShellModel};
use super::shell::Cx;
use super::style::{self, app_icon, column, icon_button, line, row, set_class};
use super::taskbar::app_menu;
use crate::design::icon::sym;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The grid gets six columns of 96.
pub const WIDTH: i32 = 756;
pub const HEIGHT: i32 = 628;
/// Most search results shown.
const HITS: usize = 24;
const COLUMNS: u32 = 6;
/// A panel narrower than this has one column less.
const NARROW: i32 = 680;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Pinned,
    Only(Category),
}

impl Filter {
    fn title(self) -> &'static str {
        match self {
            Filter::All => "All apps",
            Filter::Pinned => "Pinned",
            Filter::Only(c) => c.title(),
        }
    }
}

/// The icon, name and category widgets of a recycled tile or row (as `factory` built it).
fn parts(root: &gtk::Widget) -> Option<(gtk::Box, gtk::Label, Option<gtk::Label>)> {
    let face = root.first_child()?;
    let name = face.next_sibling()?;
    let more = name.next_sibling().and_downcast::<gtk::Label>();
    Some((face.downcast().ok()?, name.downcast().ok()?, more))
}

/// What the lists were built from: apps, pinned, recents, state.
type Shown = (Rc<[AppEntry]>, Vec<String>, Vec<String>, AppsState);

/// An icon on screen: where it is drawn, and what for.
struct Face {
    holder: gtk::Box,
    package: String,
    label: String,
    px: i32,
}

/// The icons, and where they show. New ones are drawn in place: the lists, their scroll position and
/// the selection stay as they are.
#[derive(Default)]
struct IconSet {
    all: RefCell<Rc<HashMap<String, gdk::Texture>>>,
    shown: RefCell<Vec<Face>>,
}

impl IconSet {
    fn draw(&self, f: &Face) {
        style::clear(&f.holder);
        f.holder.append(&app_icon(&f.label, self.all.borrow().get(&f.package), f.px));
    }

    /// `holder` shows this app from now on.
    fn show(&self, holder: &gtk::Box, app: &AppEntry, px: i32) {
        self.hide(holder);
        let f = Face { holder: holder.clone(), package: app.package.clone(), label: app.label.clone(), px };
        self.draw(&f);
        self.shown.borrow_mut().push(f);
    }

    fn hide(&self, holder: &gtk::Box) {
        self.shown.borrow_mut().retain(|f| f.holder != *holder);
    }

    fn set(&self, new: &Rc<HashMap<String, gdk::Texture>>) {
        if Rc::ptr_eq(&self.all.borrow(), new) {
            return;
        }
        let old = self.all.replace(Rc::clone(new));
        for f in self.shown.borrow().iter().filter(|f| old.get(&f.package) != new.get(&f.package)) {
            self.draw(f);
        }
    }
}

type Icons = Rc<IconSet>;

pub struct Launcher {
    pub root: gtk::Box,
    cx: Cx,
    search: gtk::SearchEntry,
    nav: gtk::Box,
    side: gtk::Widget,
    filter: Cell<Filter>,
    filters: RefCell<Vec<(Filter, gtk::Button)>>,
    pages: gtk::Stack,
    recent_box: gtk::Box,
    recent: gtk::Box,
    title: gtk::Label,
    grid: gtk::GridView,
    apps: gio::ListStore,
    hits: gio::ListStore,
    hit_sel: gtk::SingleSelection,
    hit_list: gtk::ListView,
    note: gtk::Label,
    spinner: gtk::Spinner,
    phone: gtk::Label,
    icons: Icons,
    query: Rc<RefCell<String>>,
    columns: Cell<u32>,
    shown: RefCell<Option<Shown>>,
}

fn entry_of(item: &gtk::ListItem) -> Option<AppEntry> {
    let b = item.item().and_downcast::<glib::BoxedAnyObject>()?;
    let e = b.try_borrow::<AppEntry>().ok()?;
    Some(e.clone())
}

fn factory(cx: &Cx, icons: &Icons, query: &Rc<RefCell<String>>, rows: bool) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let cx = cx.clone();
    f.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let face = row(0);
        face.set_halign(gtk::Align::Center);
        let name = gtk::Label::new(None);
        name.add_css_class("pc-name");
        name.set_ellipsize(pango::EllipsizeMode::End);
        let root = if rows {
            let r = row(12);
            r.add_css_class("pc-hit");
            name.set_xalign(0.0);
            name.set_hexpand(true);
            r.append(&face);
            r.append(&name);
            r.append(&style::label("", &["pc-muted", "pc-small"]));
            r
        } else {
            let c = column(8);
            c.add_css_class("pc-app");
            name.set_max_width_chars(12);
            c.append(&face);
            c.append(&name);
            c
        };
        let g = gtk::GestureClick::new();
        g.set_button(gdk::BUTTON_SECONDARY);
        let (cx, weak) = (cx.clone(), item.downgrade());
        g.connect_pressed(move |g, _, x, y| {
            let (Some(item), Some(w)) = (weak.upgrade(), g.widget()) else { return };
            if let Some(e) = entry_of(&item) {
                g.set_state(gtk::EventSequenceState::Claimed);
                app_menu(&cx, &w, Some((x, y)), &e.package);
            }
        });
        root.add_controller(g);
        item.set_child(Some(&root));
    });
    let i2 = Rc::clone(icons);
    f.connect_unbind(move |_, item| {
        let child = item.downcast_ref::<gtk::ListItem>().and_then(|i| i.child());
        if let Some((face, ..)) = child.as_ref().and_then(parts) {
            i2.hide(&face);
        }
    });
    let (icons, query) = (Rc::clone(icons), Rc::clone(query));
    f.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(e), Some(child)) = (entry_of(item), item.child()) else { return };
        let Some((face, name, more)) = parts(&child) else { return };
        icons.show(&face, &e, if rows { 32 } else { 46 });
        name.set_text(&e.label);
        child.set_tooltip_text((!rows).then_some(e.label.as_str()));
        style::name_for_a11y(&child, &e.label);
        if let Some(m) = more {
            m.set_text(e.category.title());
            let attrs = pango::AttrList::new();
            if let Some((a, b)) = match_range(&e.label, &query.borrow()) {
                let mut w = pango::AttrInt::new_weight(pango::Weight::Bold);
                w.set_start_index(a as u32);
                w.set_end_index(b as u32);
                attrs.insert(w);
            }
            name.set_attributes(Some(&attrs));
        }
    });
    f
}

fn fill(store: &gio::ListStore, apps: impl Iterator<Item = AppEntry>) {
    let new: Vec<glib::BoxedAnyObject> = apps.map(glib::BoxedAnyObject::new).collect();
    store.splice(0, store.n_items(), &new);
}

impl Launcher {
    pub fn new(cx: &Cx) -> Rc<Launcher> {
        let root = column(0);
        root.add_css_class("pc-panel");
        root.set_halign(gtk::Align::Start);
        root.set_valign(gtk::Align::End);

        let entry = gtk::SearchEntry::new();
        entry.add_css_class("pc-search");
        entry.set_placeholder_text(Some("Search apps"));
        entry.set_search_delay(0);
        entry.set_margin_top(14);
        entry.set_margin_start(14);
        entry.set_margin_end(14);
        root.append(&entry);

        let body = row(0);
        body.set_vexpand(true);
        body.set_margin_top(10);
        let nav = column(2);
        nav.add_css_class("pc-nav");
        nav.set_margin_start(14);
        nav.set_margin_end(8);
        nav.set_margin_bottom(10);
        let nav_scroll = gtk::ScrolledWindow::new();
        nav_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        nav_scroll.set_child(Some(&nav));
        nav_scroll.set_size_request(172, -1);
        body.append(&nav_scroll);

        let icons: Icons = Rc::default();
        let query: Rc<RefCell<String>> = Rc::default();
        let apps = gio::ListStore::new::<glib::BoxedAnyObject>();
        let sel = gtk::NoSelection::new(Some(apps.clone()));
        let grid = gtk::GridView::new(Some(sel), Some(factory(cx, &icons, &query, false)));
        grid.set_min_columns(3);
        grid.set_max_columns(COLUMNS);
        grid.set_single_click_activate(true);
        let grid_scroll = gtk::ScrolledWindow::new();
        grid_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        grid_scroll.set_vexpand(true);
        grid_scroll.set_child(Some(&grid));

        let recent_box = column(4);
        let recent_title = style::label("Recent", &["pc-section"]);
        recent_title.set_margin_start(8);
        let recent = row(0);
        recent.set_homogeneous(true);
        recent_box.append(&recent_title);
        recent_box.append(&recent);
        let title = style::label("", &["pc-section"]);
        title.set_margin_start(8);
        title.set_margin_top(6);
        title.set_margin_bottom(4);
        let browse = column(0);
        browse.append(&recent_box);
        browse.append(&title);
        browse.append(&grid_scroll);

        let hits = gio::ListStore::new::<glib::BoxedAnyObject>();
        let hit_sel = gtk::SingleSelection::new(Some(hits.clone()));
        let hit_list = gtk::ListView::new(Some(hit_sel.clone()), Some(factory(cx, &icons, &query, true)));
        hit_list.set_single_click_activate(true);
        let hit_scroll = gtk::ScrolledWindow::new();
        hit_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        hit_scroll.set_child(Some(&hit_list));
        hit_scroll.set_margin_start(14);
        hit_scroll.set_margin_end(6);
        hit_scroll.set_margin_bottom(6);

        let note_box = column(14);
        note_box.set_valign(gtk::Align::Center);
        let spinner = gtk::Spinner::new();
        spinner.set_size_request(24, 24);
        spinner.set_halign(gtk::Align::Center);
        let note = gtk::Label::new(None);
        note.add_css_class("pc-muted");
        note.set_wrap(true);
        note.set_justify(gtk::Justification::Center);
        note.set_max_width_chars(40);
        note_box.append(&spinner);
        note_box.append(&note);

        let pages = gtk::Stack::new();
        pages.set_hexpand(true);
        pages.set_margin_end(8);
        pages.add_named(&browse, Some("browse"));
        pages.add_named(&hit_scroll, Some("hits"));
        pages.add_named(&note_box, Some("note"));
        body.append(&pages);
        root.append(&body);

        let line_ = row(0);
        line_.add_css_class("pc-line");
        root.append(&line_);
        let foot = row(8);
        foot.set_margin_top(8);
        foot.set_margin_bottom(8);
        foot.set_margin_start(16);
        foot.set_margin_end(10);
        foot.append(&style::glyph(sym::PHONE, 18));
        let phone = line("", &["pc-strong"]);
        phone.set_hexpand(true);
        foot.append(&phone);
        let open = style::pill("Open Conduit", &[]);
        let leave = icon_button("power_settings_new", "Leave PC Mode", 18);
        foot.append(&open);
        foot.append(&leave);
        root.append(&foot);

        let l = Rc::new(Launcher {
            root,
            cx: cx.clone(),
            search: entry,
            nav,
            side: nav_scroll.upcast(),
            filter: Cell::new(Filter::All),
            filters: RefCell::default(),
            pages,
            recent_box,
            recent,
            title,
            grid,
            apps,
            hits,
            hit_sel,
            hit_list,
            note,
            spinner,
            phone,
            icons,
            query,
            columns: Cell::new(COLUMNS),
            shown: RefCell::default(),
        });
        l.wire(&open, &leave);
        l
    }

    fn wire(self: &Rc<Self>, open: &gtk::Button, leave: &gtk::Button) {
        for (b, a) in [(open, ShellAction::OpenConduit), (leave, ShellAction::Exit)] {
            let cx = self.cx.clone();
            b.connect_clicked(move |_| {
                cx.close_panels();
                cx.send(a.clone());
            });
        }
        let run = |cx: &Cx, model: Option<gtk::SelectionModel>, at: u32| {
            let e = model.and_then(|m| m.item(at)).and_downcast::<glib::BoxedAnyObject>();
            let package = e.and_then(|e| e.try_borrow::<AppEntry>().ok().map(|e| e.package.clone()));
            if let Some(p) = package {
                cx.close_panels();
                cx.launch(&p);
            }
        };
        let cx = self.cx.clone();
        self.grid.connect_activate(move |g, at| run(&cx, g.model(), at));
        let cx = self.cx.clone();
        self.hit_list.connect_activate(move |g, at| run(&cx, g.model(), at));
        let (cx, weak) = (self.cx.clone(), Rc::downgrade(self));
        self.search.connect_activate(move |_| {
            if let Some(l) = weak.upgrade() {
                let at = l.hit_sel.selected();
                run(&cx, Some(l.hit_sel.clone().upcast()), at);
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |s| {
            if let Some(l) = weak.upgrade() {
                l.query.replace(s.text().to_string());
                l.find();
            }
        });
        // Typing in the grid or on a category goes on searching.
        self.search.set_key_capture_widget(Some(&self.root));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(l) = weak.upgrade() else { return glib::Propagation::Proceed };
            let searching = !l.query.borrow().trim().is_empty();
            let n = l.hits.n_items();
            match key {
                gdk::Key::Down if searching && n > 0 => l.select((l.hit_sel.selected() + 1).min(n - 1)),
                gdk::Key::Up if searching && n > 0 => l.select(l.hit_sel.selected().saturating_sub(1)),
                gdk::Key::Down if !searching => {
                    let first = l.recent_box.is_visible().then(|| l.recent.first_child()).flatten();
                    match first {
                        Some(b) => b.grab_focus(),
                        None => l.grid.child_focus(gtk::DirectionType::TabForward),
                    };
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.search.add_controller(keys);
    }

    fn select(&self, at: u32) {
        self.hit_sel.set_selected(at);
        self.hit_list.scroll_to(at, gtk::ListScrollFlags::NONE, None);
    }

    /// Runs the query, or shows the apps again when it is empty.
    fn find(&self) {
        let m = self.cx.model().clone();
        let q = self.query.borrow().clone();
        let searching = !q.trim().is_empty();
        self.side.set_visible(!searching);
        if searching {
            fill(&self.hits, search(&m.apps, &m.recents, &q, HITS).into_iter());
            if self.hits.n_items() > 0 {
                self.select(0);
            }
        }
        self.page(&m);
    }

    fn page(&self, m: &ShellModel) {
        let searching = !self.query.borrow().trim().is_empty();
        let (page, text, wait) = match (m.apps.is_empty(), m.apps_state) {
            (true, AppsState::Loading) => ("note", "Reading the apps of your phone", true),
            (true, AppsState::Unavailable) => ("note", "The app list needs Conduit's connection to the phone. It loads by itself once the phone is back.", false),
            (true, AppsState::Ready) => ("note", "The phone reported no apps", false),
            _ if searching && self.hits.n_items() == 0 => ("note", "No app matches", false),
            _ if searching => ("hits", "", false),
            _ if self.apps.n_items() == 0 => ("note", "Right-click an app to pin it", false),
            _ => ("browse", "", false),
        };
        self.note.set_text(text);
        self.spinner.set_visible(wait);
        self.spinner.set_spinning(wait);
        self.pages.set_visible_child_name(page);
    }

    #[cfg(test)]
    pub fn query(&self) -> String {
        self.search.text().into()
    }

    pub fn update(self: &Rc<Self>, m: &ShellModel) {
        self.phone.set_text(&m.phone);
        self.icons.set(&m.icons);
        let same = self.shown.borrow().as_ref().is_some_and(|(a, p, r, s)| Rc::ptr_eq(a, &m.apps) && *p == m.pinned && *r == m.recents && *s == m.apps_state);
        if same {
            return;
        }
        self.shown.replace(Some((Rc::clone(&m.apps), m.pinned.clone(), m.recents.clone(), m.apps_state)));
        self.draw_nav(m);
        self.draw_recent(m);
        self.show_filter(m);
        self.find();
    }

    fn draw_nav(self: &Rc<Self>, m: &ShellModel) {
        let mut want = vec![Filter::All, Filter::Pinned];
        want.extend(Category::ALL.into_iter().filter(|c| m.apps.iter().any(|a| a.category == *c)).map(Filter::Only));
        if self.filters.borrow().iter().map(|(f, _)| *f).eq(want.iter().copied()) {
            return;
        }
        style::clear(&self.nav);
        if !want.contains(&self.filter.get()) {
            self.filter.set(Filter::All);
        }
        let made = want.into_iter().map(|f| {
            let b = style::button(&line(f.title(), &[]), f.title(), &[]);
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(l) = weak.upgrade() {
                    l.filter.set(f);
                    let m = l.cx.model().clone();
                    l.show_filter(&m);
                    l.page(&m);
                }
            });
            self.nav.append(&b);
            (f, b)
        });
        let made: Vec<_> = made.collect();
        self.filters.replace(made);
    }

    fn draw_recent(&self, m: &ShellModel) {
        for old in std::iter::successors(self.recent.first_child(), |c| c.next_sibling()) {
            if let Some(face) = old.first_child().and_then(|c| c.first_child()).and_downcast::<gtk::Box>() {
                self.icons.hide(&face);
            }
        }
        style::clear(&self.recent);
        let known: Vec<&AppEntry> = m.recents.iter().filter_map(|p| m.apps.iter().find(|a| a.package == *p)).take(self.columns.get() as usize).collect();
        for a in &known {
            let c = column(8);
            c.add_css_class("pc-app");
            let face = row(0);
            face.set_halign(gtk::Align::Center);
            self.icons.show(&face, a, 46);
            c.append(&face);
            let n = gtk::Label::new(Some(&a.label));
            n.add_css_class("pc-name");
            n.set_ellipsize(pango::EllipsizeMode::End);
            n.set_max_width_chars(12);
            c.append(&n);
            let b = style::button(&c, &a.label, &["pc-recent"]);
            b.set_tooltip_text(Some(&a.label));
            let (cx, p) = (self.cx.clone(), a.package.clone());
            b.connect_clicked(move |_| {
                cx.close_panels();
                cx.launch(&p);
            });
            let g = gtk::GestureClick::new();
            g.set_button(gdk::BUTTON_SECONDARY);
            let (cx, p) = (self.cx.clone(), a.package.clone());
            g.connect_pressed(move |g, _, x, y| {
                if let Some(w) = g.widget() {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    app_menu(&cx, &w, Some((x, y)), &p);
                }
            });
            b.add_controller(g);
            self.recent.append(&b);
        }
        // Same columns as the grid below.
        for _ in known.len()..self.columns.get() as usize {
            self.recent.append(&row(0));
        }
    }

    fn show_filter(&self, m: &ShellModel) {
        let f = self.filter.get();
        for (k, b) in self.filters.borrow().iter() {
            set_class(b, "pc-on", *k == f);
        }
        self.title.set_text(f.title());
        let has_recent = m.recents.iter().any(|p| m.apps.iter().any(|a| a.package == *p));
        self.recent_box.set_visible(f == Filter::All && has_recent);
        match f {
            Filter::All => fill(&self.apps, m.apps.iter().cloned()),
            Filter::Pinned => fill(&self.apps, m.pinned.iter().filter_map(|p| m.apps.iter().find(|a| a.package == *p)).cloned()),
            Filter::Only(c) => fill(&self.apps, m.apps.iter().filter(|a| a.category == c).cloned()),
        }
        if self.apps.n_items() > 0 {
            self.grid.scroll_to(0, gtk::ListScrollFlags::NONE, None);
        }
    }

    pub fn set_space(&self, width: i32, height: i32) {
        self.root.set_size_request(width, height);
        let n = if width < NARROW { COLUMNS - 1 } else { COLUMNS };
        if self.columns.replace(n) != n {
            self.grid.set_max_columns(n);
            let m = self.cx.model().clone();
            self.draw_recent(&m);
        }
    }

    /// Before it shows: an empty search over all apps.
    pub fn prepare(self: &Rc<Self>) {
        self.search.set_text("");
        self.query.borrow_mut().clear();
        let m = self.cx.model().clone();
        self.filter.set(Filter::All);
        self.show_filter(&m);
        self.find();
        if m.apps.is_empty() {
            self.cx.send(ShellAction::LoadApps);
        }
    }

    pub fn focus(&self) {
        self.search.grab_focus();
    }

    /// Escape: `true` when it only cleared the search.
    pub fn escape(&self) -> bool {
        if self.search.text().is_empty() {
            return false;
        }
        self.search.set_text("");
        self.search.grab_focus();
        true
    }

    #[cfg(test)]
    pub fn type_query(&self, q: &str) {
        self.search.set_text(q);
        self.search.set_position(-1);
    }

    /// (selected result, scroll position of all apps)
    #[cfg(test)]
    pub fn place(&self) -> (u32, f64) {
        (self.hit_sel.selected(), self.grid.vadjustment().map_or(0.0, |a| a.value()))
    }

    #[cfg(test)]
    pub fn go(&self, selected: u32, scroll: f64) {
        self.select(selected);
        if let Some(a) = self.grid.vadjustment() {
            a.set_value(scroll);
        }
    }

    /// The icons on screen, by package.
    #[cfg(test)]
    pub fn drawn(&self) -> Vec<(String, Option<gdk::Paintable>)> {
        let picture = |f: &Face| f.holder.first_child().and_downcast::<gtk::Image>().and_then(|i| i.paintable());
        self.icons.shown.borrow().iter().map(|f| (f.package.clone(), picture(f))).collect()
    }
}
