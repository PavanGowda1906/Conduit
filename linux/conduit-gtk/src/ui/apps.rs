//! Apps: the phone's apps, laid out as in the Mac app (`UI/AppsView.swift`): the page's head with
//! what is installed and what runs, a search pill with Install APK beside it, the chips All / User
//! Apps / System Apps / Running, and the apps as cards (icon, name, version, Open in Window or Stop,
//! and Phone).
//!
//! What this computer has on top stays out of the way: pinned apps come first and carry a pin, the
//! button at the end of the chips sorts by name, recent use or size, and a card's menu (its More
//! button, a right click or the menu key) has Show window, a landscape window, Open in PC Mode (only
//! while PC Mode runs), Pin, App info, Details, Close window and Uninstall. Typing anywhere searches;
//! Enter opens the first match, and Enter on a focused card opens that app. The details sheet shows
//! version, dates, source, Android target, storage (app / data / cache, as Android last measured it),
//! granted permission groups and the manage actions (App info on the phone, Force stop, Clear cache,
//! Uninstall).
//!
//! The cards are a [`gtk::GridView`]: only those near the screen exist, so hundreds of apps cost no
//! more than a screenful. Search, filter, sort and pins only change the list of package names.
//!
//! App Windows open seamlessly: a floating, phone-shaped, focused window (see
//! `features::app_windows`), never a tiled or fullscreen one.
//!
//! The list, the icons and every action live in [`catalog`]; this file draws them.
//!
//! Phone commands run over adb to the paired phone's USB serial or the armed encrypted Wi-Fi
//! bridge only ([`Catalog::phone_target`]); with neither they refuse instead of running a plain
//! `adb`. Phone shell lines come only from the vetted builders (`conduit_scrcpy::shell` and
//! `conduit_scrcpy::shell::apps`): App info, Uninstall (`pm uninstall --user 0`, always confirmed
//! first, naming the app), Force stop, Clear cache (`pm clear --cache-only`), `dumpsys package`
//! and `dumpsys diskstats`. Install is `adb -s <serial> install -r <path>` as an argument vector,
//! after the file was checked to be a readable, regular `.apk` (ZIP) file; APKs come from the
//! file chooser (several at once) or by dropping them on the page, and install one after the
//! other. Progress and results show in a banner under the chips; adb output stays in memory and
//! only a short reason is shown, never logged.
//!
//! Settings (`Settings::extra`): pins in [`KEY_PINNED`] (at most [`MAX_PINNED`]), recently opened
//! apps in [`KEY_RECENT`] (package and time, at most [`MAX_RECENT`]), the sort in [`KEY_SORT`] and
//! the filter in [`KEY_FILTER`]. Package names only; never labels.
//!
//! Icons are cached under `$XDG_CACHE_HOME/conduit/AppIcons/<device>/<package>.png` (folders
//! `0700`). Each file's mtime is set to the app's `last_update_ms`, so an app update on the phone
//! invalidates exactly that icon. Device and package names are validated before they become path
//! components; cache I/O and decoding run off the main thread and missing icons are fetched in
//! batches of [`ICON_BATCH`], the ones on screen first. Only the newest load may land.
//!
//! Demo: with `CONDUIT_DEMO=1` (screenshot runs) the page shows labelled `com.example.*` sample
//! apps as if a phone were linked, and never calls the phone, adb or scrcpy.

pub(crate) mod catalog;

use crate::design::icon::{self, sym};
use crate::design::motion;
use crate::design::tokens::space;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::app_windows::Orientation;
use crate::ui::alerts::{confirm, one_phone, Link, OfflineView};
use crate::ui::Ctx;
use adw::prelude::*;
use catalog::*;
pub use catalog::{KEY_PINNED, KEY_RECENT};
use conduit_ffi::AppInfo;
use conduit_scrcpy::shell;
use conduit_scrcpy::shell::apps::PackageDetails;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

/// Icon sizes: cards, the confirm dialog, the details sheet.
const CARD_ICON: i32 = 52;
const ROW_ICON: i32 = 40;
const SHEET_ICON: i32 = 72;
/// Page margins, and half the space between two cards (it surrounds every card).
const MARGIN: i32 = 28;
const NARROW_MARGIN: i32 = 16;
const HALF_GAP: i32 = 7;

/// The chips, in the order of `FILTER_*`: name and tooltip.
const CHIPS: [(&str, &str); 4] = [
    ("All", "Every app that can be opened"),
    ("User Apps", "Apps you installed"),
    ("System Apps", "Preinstalled apps such as Settings, Camera and Files"),
    ("Running", "Apps open in a window on this computer"),
];

/// A button action on the page.
type PageAction = Box<dyn Fn(&Rc<Page>)>;

/// One app's card. The grid reuses a card for another app as it scrolls.
struct Card {
    package: RefCell<String>,
    root: gtk::Box,
    icon: gtk::Box,
    /// Whether `icon` holds the real launcher icon.
    real: Cell<bool>,
    running: gtk::Box,
    system: gtk::Label,
    pin: gtk::Widget,
    title: gtk::Label,
    line: gtk::Label,
    open: PillButton,
    more: gtk::Button,
}

struct Chip {
    button: gtk::ToggleButton,
    count: gtk::Label,
}

struct Page {
    /// The list and every action on the phone.
    cat: Rc<Catalog>,
    /// The search text, lower-cased and trimmed.
    query: RefCell<String>,
    head: PageHead,
    busy: gtk::Spinner,
    refresh: gtk::Button,
    search: gtk::SearchEntry,
    chips: Vec<Chip>,
    sort: gtk::Button,
    sort_label: gtk::Label,
    notices: gtk::Box,
    notice_key: RefCell<String>,
    job: JobBanner,
    /// "grid", "status" or "offline".
    body: gtk::Stack,
    status: gtk::Box,
    status_key: RefCell<String>,
    offline: OfflineView,
    grid: gtk::GridView,
    list: gtk::StringList,
    cards: RefCell<HashMap<gtk::ListItem, Rc<Card>>>,
    drop: gtk::Label,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    ensure_css();
    let cat = catalog::shared(ctx);

    // ---- Head: what is installed and what runs ----
    let head = PageHead::new("Apps", "");
    let busy = gtk::Spinner::new();
    busy.set_valign(gtk::Align::Center);
    let refresh = PillButton::new("refresh", "Refresh", Role::Tonal).button;
    refresh.set_tooltip_text(Some("Reload the app list (F5)"));
    head.actions.append(&busy);
    head.actions.append(&refresh);

    // ---- Search and Install APK ----
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search installed apps or packages…"));
    search.set_hexpand(true);
    search.set_width_chars(6);
    search.set_tooltip_text(Some("Enter opens the first match"));
    set_accessible_label(&search, "Search apps", false);
    let hint = text("", &["ap-key", "cg-numeric"]);
    crate::shortcuts::follow(&hint, crate::shortcuts::ShortcutAction::FocusSearch, |l, keys| {
        l.set_visible(keys.is_some());
        l.set_text(keys.unwrap_or_default());
    });
    hint.set_valign(gtk::Align::Center);
    let field = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    field.add_css_class("ap-search");
    field.set_hexpand(true);
    field.append(&search);
    field.append(&hint);
    let install = PillButton::new("upload_file", "Install APK", Role::Primary).button;
    install.set_tooltip_text(Some(
        "Install or update an .apk on the phone (needs USB or Wireless scrcpy). You can also drop .apk files anywhere on this page.",
    ));
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    tools.add_css_class("ap-tools");
    tools.append(&field);
    tools.append(&install);

    // ---- Chips, and the order at their end ----
    let chip_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let mut chips: Vec<Chip> = Vec::new();
    for (name, tip) in CHIPS {
        let c = chip(name, tip);
        if let Some(first) = chips.first() {
            c.button.set_group(Some(&first.button));
        }
        chip_row.append(&c.button);
        chips.push(c);
    }
    // Narrower than the chips: they scroll sideways.
    let chip_scroll = gtk::ScrolledWindow::new();
    chip_scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
    chip_scroll.set_hexpand(true);
    chip_scroll.set_child(Some(&chip_row));
    let sort = gtk::Button::new();
    sort.add_css_class("cg-chip");
    sort.set_valign(gtk::Align::Center);
    let sort_label = text("", &[]);
    let sort_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    sort_row.append(&symbol_icon("sort", 16));
    sort_row.append(&sort_label);
    sort.set_child(Some(&sort_row));
    let filters = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    filters.append(&chip_scroll);
    filters.append(&sort);

    let notices = gtk::Box::new(gtk::Orientation::Vertical, 8);
    notices.set_visible(false);
    let job = JobBanner::new();

    let bar = gtk::Box::new(gtk::Orientation::Vertical, 12);
    bar.append(&tools);
    bar.append(&filters);
    let top = gtk::Box::new(gtk::Orientation::Vertical, 18);
    top.set_margin_top(12);
    for w in [head.root.upcast_ref::<gtk::Widget>(), bar.upcast_ref(), notices.upcast_ref(), job.root.upcast_ref()] {
        top.append(w);
    }

    // ---- The cards ----
    let list = gtk::StringList::new(&[]);
    let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(list.clone()))), None::<gtk::SignalListItemFactory>);
    grid.add_css_class("ap-grid");
    grid.set_max_columns(12);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&grid));
    let status = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let offline = OfflineView::new(ctx, sym::LINK_OFF, "apps");
    for w in [&status, &offline.root] {
        w.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
        w.set_vexpand(true);
    }
    let body = gtk::Stack::new();
    body.set_vhomogeneous(false);
    body.set_hhomogeneous(false);
    body.set_vexpand(true);
    body.set_margin_top(18 - HALF_GAP);
    body.add_named(&scroll, Some("grid"));
    body.add_named(&status, Some("status"));
    body.add_named(&offline.root, Some("offline"));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&top);
    root.append(&body);
    let drop = gtk::Label::new(None);
    drop.add_css_class("px-drop");
    drop.set_can_target(false);
    drop.set_visible(false);
    for side in ["top", "start", "end", "bottom"] {
        drop.set_property(&format!("margin-{side}"), 8);
    }
    let over = gtk::Overlay::new();
    over.set_child(Some(&root));
    over.add_overlay(&drop);

    let bin = adw::BreakpointBin::new();
    bin.set_size_request(320, 240);
    bin.set_child(Some(&over));
    let edges = |w: &gtk::Widget, at: i32| {
        w.set_margin_start(at);
        w.set_margin_end(at);
    };
    edges(top.upcast_ref(), MARGIN);
    edges(grid.upcast_ref(), MARGIN - HALF_GAP);
    if let Ok(cond) = adw::BreakpointCondition::parse("max-width: 640px") {
        let bp = adw::Breakpoint::new(cond);
        for side in ["margin-start", "margin-end"] {
            bp.add_setter(&top, side, Some(&NARROW_MARGIN.to_value()));
            bp.add_setter(&grid, side, Some(&(NARROW_MARGIN - HALF_GAP).to_value()));
        }
        bp.add_setter(&hint, "visible", Some(&false.to_value()));
        bp.add_setter(&sort_label, "visible", Some(&false.to_value()));
        bin.add_breakpoint(bp);
    }
    search.set_key_capture_widget(Some(&bin));

    let page = Rc::new(Page {
        cat: Rc::clone(&cat),
        query: RefCell::default(),
        head,
        busy,
        refresh,
        search,
        chips,
        sort,
        sort_label,
        notices,
        notice_key: RefCell::default(),
        job,
        body,
        status,
        status_key: RefCell::default(),
        offline,
        grid,
        list,
        cards: RefCell::default(),
        drop,
    });
    page.grid.set_factory(Some(&page.factory()));
    page.wire(&install);
    page.add_keys(&bin);
    add_apk_drop(&bin, &page);
    page.render();
    // The page owns its controls through its struct; keep the page alive with the widget.
    bin.connect_destroy(move |_| {
        let _ = &page;
    });
    bin.upcast()
}

/// A filter chip: a check mark while chosen, its name and how many apps it holds.
fn chip(name: &str, tip: &str) -> Chip {
    let button = gtk::ToggleButton::new();
    button.add_css_class("cg-chip");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let check = icon::icon(sym::CHECK, 15, false);
    button.bind_property("active", &check, "visible").sync_create().build();
    let count = text("", &["ap-count", "cg-numeric"]);
    count.set_valign(gtk::Align::Center);
    row.append(&check);
    row.append(&text(name, &[]));
    row.append(&count);
    button.set_child(Some(&row));
    button.set_tooltip_text(Some(tip));
    set_accessible_label(&button, name, false);
    Chip { button, count }
}

impl std::ops::Deref for Page {
    type Target = Catalog;

    fn deref(&self) -> &Catalog {
        &self.cat
    }
}

impl Page {
    fn wire(self: &Rc<Self>, install: &gtk::Button) {
        let click = |b: &gtk::Button, f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
        };
        click(install, |p| p.cat.choose_apks());
        click(&self.refresh, |p| p.cat.refresh());
        click(&self.job.close, |p| p.cat.dismiss_job());
        click(&self.sort, |p| popup(&p.sort_menu(), p.sort.upcast_ref(), None));
        for (i, c) in self.chips.iter().enumerate() {
            let weak = Rc::downgrade(self);
            c.button.connect_toggled(move |b| {
                if let Some(p) = weak.upgrade().filter(|p| b.is_active() && p.cat.filter.get() != i) {
                    p.cat.set_filter(i);
                }
            });
        }

        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |s| {
            if let Some(p) = weak.upgrade() {
                *p.query.borrow_mut() = s.text().trim().to_lowercase();
                p.render();
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_activate(move |_| {
            let Some(p) = weak.upgrade() else { return };
            // The list follows typing after a pause; Enter does not wait for it.
            *p.query.borrow_mut() = p.search.text().trim().to_lowercase();
            p.render();
            let first = p.shown.borrow().first().and_then(|pkg| p.app(pkg));
            match first {
                Some(a) => p.cat.open_or_show(&a),
                None => p.ctx.toast("No app matches the search"),
            }
        });
        self.search.connect_stop_search(|s| s.set_text(""));
        let weak = Rc::downgrade(self);
        self.grid.connect_activate(move |_, at| {
            let Some(p) = weak.upgrade() else { return };
            let app = p.shown.borrow().get(at as usize).and_then(|pkg| p.app(pkg));
            if let Some(a) = app {
                p.cat.open_or_show(&a);
            }
        });

        let follow = |o: &crate::features::Observers, f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            o.add(move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
        };
        follow(&self.cat.changed, Page::render);
        follow(&self.cat.forgotten, |p| p.search.set_text(""));
        follow(&self.cat.job_changed, |p| p.render_job());
        let weak = Rc::downgrade(self);
        self.cat.connect_icons(move |fresh| {
            let Some(p) = weak.upgrade() else { return };
            for c in p.cards.borrow().values().filter(|c| fresh.contains(&*c.package.borrow())) {
                c.real.set(false);
                p.update_card(c);
            }
        });
        let weak = self.job.root.downgrade();
        *self.cat.job_seen.borrow_mut() = Some(Box::new(move || weak.upgrade().is_some_and(|w| w.is_mapped())));
    }

    // MARK: Rendering

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let known = !self.apps.borrow().is_empty();
        let loading = self.loading.get();
        let query = self.query.borrow().clone();
        let Listing { packages, total, system, running, .. } = self.listing(&query);

        self.head.subtitle.set_text(&subtitle(total, running, link, self.cat.sort.get(), self.sizes_state.get()));
        self.busy.set_visible(loading);
        self.busy.set_spinning(loading);
        self.refresh.set_sensitive(link == Link::Live && !loading);
        for (i, (c, n)) in self.chips.iter().zip([total, total - system, system, running]).enumerate() {
            c.count.set_text(&n.to_string());
            c.count.set_visible(known);
            c.button.set_active(self.cat.filter.get() == i);
        }
        self.sort_label.set_text(sort_name(self.cat.sort.get()));
        self.sort.set_tooltip_text(Some(&format!("Sorted by {}", sort_name(self.cat.sort.get()).to_lowercase())));
        self.offline.update(link);
        self.render_notice(known);
        self.render_job();

        // The grid is not touched unless the list changed.
        let packages = pinned_first(packages, &self.pinned());
        if *self.shown.borrow() != packages {
            let names: Vec<&str> = packages.iter().map(String::as_str).collect();
            let was = self.list.n_items();
            self.shown.replace(packages.clone());
            self.list.splice(0, was, &names);
        }
        for c in self.cards.borrow().values() {
            self.update_card(c);
        }

        if !packages.is_empty() {
            return self.body.set_visible_child_name("grid");
        }
        if !known {
            if link != Link::Live && link != Link::Waiting {
                return self.body.set_visible_child_name("offline");
            }
            if let Some(e) = self.error.borrow().as_deref() {
                return self.show_status("warning", "Couldn't Load Apps", e, Some("Try again"));
            }
            if loading || self.loaded_for.borrow().is_none() {
                return self.show_status("", "", "Loading phone apps…", None);
            }
            return self.show_status(sym::APPS, "No Apps Found", "Tap Refresh to load phone apps.", None);
        }
        if query.is_empty() {
            let running = self.cat.filter.get() == FILTER_RUNNING;
            let (title, body) = if running {
                ("No App Windows Open", "Open an app from the list in its own window, and it shows up here.")
            } else {
                ("No Apps Found", "Choose All to see every app.")
            };
            return self.show_status(sym::APPS, title, body, None);
        }
        if self.hidden_by_filter(&query) {
            self.show_status(sym::SEARCH, "No Matching Apps", "Another app on the phone matches.", Some("Search all apps"));
        } else {
            self.show_status(sym::SEARCH, "No Matching Apps", "Try a different search term.", None);
        }
    }

    /// Replaces the grid with a message; without a symbol, with a spinner and the message.
    fn show_status(self: &Rc<Self>, symbol: &str, title: &str, body: &str, action: Option<&str>) {
        let key = format!("{title}\n{body}\n{action:?}");
        if self.status_key.replace(key.clone()) != key {
            clear_box(&self.status);
            let e = if symbol.is_empty() {
                let b = loading_row(body);
                b.set_halign(gtk::Align::Center);
                b.set_vexpand(true);
                b
            } else {
                pixel::empty(symbol, title, body)
            };
            if let Some(label) = action {
                let b = PillButton::new("", label, Role::Tonal).button;
                b.set_halign(gtk::Align::Center);
                b.set_margin_top(6);
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    let Some(p) = weak.upgrade() else { return };
                    if p.apps.borrow().is_empty() {
                        p.cat.refresh();
                    } else {
                        p.cat.set_filter(FILTER_ALL);
                    }
                });
                e.append(&b);
            }
            self.status.append(&e);
        }
        self.body.set_visible_child_name("status");
    }

    /// A refresh that failed while the last list is still on screen.
    fn render_notice(self: &Rc<Self>, known: bool) {
        let text = self.error.borrow().clone().filter(|_| known).unwrap_or_default();
        if self.notice_key.replace(text.clone()) == text {
            return;
        }
        clear_box(&self.notices);
        if !text.is_empty() {
            let row = pixel::banner("warning", &format!("Couldn't refresh, this is the last known list. {text}"));
            let again = PillButton::new("", "Try again", Role::Surface).button;
            let weak = Rc::downgrade(self);
            again.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.cat.refresh();
                }
            });
            row.append(&again);
            self.notices.append(&row);
        }
        self.notices.set_visible(!text.is_empty());
    }

    /// The banner follows the running install or uninstall.
    fn render_job(&self) {
        let job = self.cat.job.borrow().clone();
        self.job.root.set_visible(job.is_some());
        if let Some(j) = job {
            self.job.show(&j);
        }
    }

    // MARK: Cards

    fn factory(self: &Rc<Self>) -> gtk::SignalListItemFactory {
        let f = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        f.connect_setup(move |_, obj| {
            let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
            let card = p.new_card();
            li.set_child(Some(&card.root));
            p.cards.borrow_mut().insert(li.clone(), card);
        });
        let weak = Rc::downgrade(self);
        f.connect_bind(move |_, obj| {
            let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
            let Some(package) = li.item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string()) else { return };
            let Some(card) = p.cards.borrow().get(li).map(Rc::clone) else { return };
            if let Some(a) = p.app(&package) {
                li.set_accessible_label(display_name(&a));
            }
            if card.package.replace(package.clone()) != package {
                card.real.set(false);
                clear_box(&card.icon);
            }
            p.update_card(&card);
        });
        let weak = Rc::downgrade(self);
        f.connect_teardown(move |_, obj| {
            if let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
                p.cards.borrow_mut().remove(li);
            }
        });
        f
    }

    fn new_card(self: &Rc<Self>) -> Rc<Card> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 16);
        root.add_css_class("ap-card");
        // Columns are as many as fit at this width.
        root.set_size_request(250, -1);

        let icon = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        icon.set_size_request(CARD_ICON, CARD_ICON);
        let running = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        running.add_css_class("ap-tag");
        running.add_css_class("ap-running");
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("ap-dot");
        dot.set_valign(gtk::Align::Center);
        running.append(&dot);
        running.append(&text("Running", &[]));
        let system = text("System", &["ap-tag"]);
        let pin = symbol_icon("push_pin", 16);
        pin.add_css_class("px-ink-accent");
        pin.set_tooltip_text(Some("Pinned to the top"));
        let more = pixel::round_button(sym::MORE, 18, "More for this app");
        more.add_css_class("ap-more");
        let tags = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        tags.set_hexpand(true);
        tags.set_halign(gtk::Align::End);
        tags.set_valign(gtk::Align::Start);
        for w in [&pin, running.upcast_ref::<gtk::Widget>(), system.upcast_ref(), more.upcast_ref()] {
            w.set_valign(gtk::Align::Center);
            tags.append(w);
        }
        let first = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        first.append(&icon);
        first.append(&tags);

        let title = text("", &["cg-section-title", "cg-ink"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let line = text("", &["cg-caption", "cg-ink-muted"]);
        line.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 3);
        names.append(&title);
        names.append(&line);

        let (symbol, label, role, _) = open_action(false, false);
        let open = PillButton::new(symbol, label, role);
        open.button.set_hexpand(true);
        let phone = PillButton::new(sym::PHONE, "Phone", Role::Surface).button;
        phone.set_tooltip_text(Some("Open it on the phone's own screen"));
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.append(&open.button);
        actions.append(&phone);
        for w in [&first, &names, &actions] {
            root.append(w);
        }

        let card = Rc::new(Card {
            package: RefCell::default(),
            root,
            icon,
            real: Cell::new(false),
            running,
            system,
            pin,
            title,
            line,
            open,
            more,
        });
        let click = |b: &gtk::Button, f: fn(&Rc<Page>, &Card, &AppInfo)| {
            let (page, card) = (Rc::downgrade(self), Rc::downgrade(&card));
            b.connect_clicked(move |_| {
                let (Some(p), Some(c)) = (page.upgrade(), card.upgrade()) else { return };
                let app = p.app(&c.package.borrow());
                if let Some(a) = app {
                    f(&p, &c, &a);
                }
            });
        };
        click(&card.open.button, |p, _, a| {
            if p.is_open(&a.package) {
                p.close_window(&a.package);
            } else {
                p.cat.open_window(&a.package, display_name(a), Orientation::Portrait);
            }
        });
        click(&phone, |p, _, a| p.cat.open_on_phone(&a.package));
        click(&card.more, |p, c, a| popup(&p.menu(&a.package), c.more.upcast_ref(), None));
        let right = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let (page, weak) = (Rc::downgrade(self), Rc::downgrade(&card));
        right.connect_pressed(move |g, _, x, y| {
            if let (Some(p), Some(c)) = (page.upgrade(), weak.upgrade()) {
                g.set_state(gtk::EventSequenceState::Claimed);
                popup(&p.menu(&c.package.borrow()), c.root.upcast_ref(), Some((x, y)));
            }
        });
        card.root.add_controller(right);
        card
    }

    /// What a card says about its app now.
    fn update_card(&self, c: &Card) {
        let package = c.package.borrow();
        let Some(app) = self.app(&package) else { return };
        let name = display_name(&app);
        if !c.real.get() {
            let icons = self.icons.borrow();
            let tex = icons.get(&*package).map(|(t, _)| t);
            c.real.set(tex.is_some());
            fill_icon(&c.icon, tex, CARD_ICON, self.sample_symbol(&package));
        }
        let (open, launching) = (self.is_open(&package), self.is_launching(&package));
        c.running.set_visible(open);
        c.system.set_visible(app.is_system);
        c.pin.set_visible(self.pinned().contains(&*package));
        if c.title.text() != name {
            c.title.set_text(name);
            set_accessible_label(&c.more, &format!("More actions for {name}"), false);
        }
        let size = self.sizes.borrow().get(&*package).map(|s| s.total());
        let line = card_line(&app, self.cat.sort.get(), size, now_ms());
        if c.line.text() != line {
            c.line.set_text(&line);
            c.line.set_tooltip_text(Some(&line));
        }
        let (symbol, label, role, enabled) = open_action(open, launching);
        c.open.set(symbol, label, role);
        c.open.button.set_sensitive(enabled);
        set_accessible_label(&c.open.button, &format!("{label}: {name}"), false);
        // Enter in the search field opens the first one.
        let first = !self.query.borrow().is_empty() && self.shown.borrow().first() == Some(&*package);
        pixel::toggle_class(&c.root, "ap-first", first);
    }

    // MARK: Menu and keys

    fn add_keys(self: &Rc<Self>, on: &impl IsA<gtk::Widget>) {
        let c = gtk::ShortcutController::new();
        c.set_scope(gtk::ShortcutScope::Managed);
        let key = |trigger: &str, f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            c.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::CallbackAction::new(move |_, _| match weak.upgrade().filter(|p| p.search.is_mapped()) {
                    Some(p) => {
                        f(&p);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                })),
            ));
        };
        key("F5", |p| p.cat.refresh());
        on.add_controller(c);
        let hook = |f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            }
        };
        crate::ui::page_keys::on_search(crate::ui::Section::Apps, hook(|p| {
            p.search.grab_focus();
        }));
        crate::ui::page_keys::on_refresh(crate::ui::Section::Apps, hook(|p| {
            if !p.cat.loading.get() {
                p.cat.refresh();
            }
        }));

        // The menu of the card that has the focus, or holds the button that has it.
        let keys = gtk::ShortcutController::new();
        for trigger in ["Menu", "<Shift>F10"] {
            let weak = Rc::downgrade(self);
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::CallbackAction::new(move |grid, _| {
                    let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
                    let focus = grid.root().and_then(|r| r.focus());
                    let card = focus.and_then(|f| {
                        p.cards.borrow().values().find(|c| f.is_ancestor(&c.root) || c.root.is_ancestor(&f)).map(Rc::clone)
                    });
                    match card {
                        Some(c) => {
                            popup(&p.menu(&c.package.borrow()), c.more.upcast_ref(), None);
                            glib::Propagation::Stop
                        }
                        None => glib::Propagation::Proceed,
                    }
                })),
            ));
        }
        self.grid.add_controller(keys);
    }

    /// Name, recent use or size.
    fn sort_menu(self: &Rc<Self>) -> gtk::Popover {
        let pop = gtk::Popover::new();
        pop.add_css_class("cg-apps-menu");
        let v = gtk::Box::new(gtk::Orientation::Vertical, 2);
        for (mode, tip) in [
            (SortMode::Name, "From A to Z"),
            (SortMode::Recent, "Apps opened from Conduit first, then recently updated"),
            (SortMode::Size, "App and data, as Android last measured it"),
        ] {
            let on = self.cat.sort.get() == mode;
            let b = menu_item(if on { sym::CHECK } else { "" }, sort_name(mode));
            b.set_tooltip_text(Some(tip));
            let (weak, po) = (Rc::downgrade(self), pop.clone());
            b.connect_clicked(move |_| {
                po.popdown();
                if let Some(p) = weak.upgrade() {
                    p.cat.set_sort(mode);
                }
            });
            v.append(&b);
        }
        pop.set_child(Some(&v));
        pop
    }

    fn menu(self: &Rc<Self>, package: &str) -> gtk::Popover {
        let pop = gtk::Popover::new();
        pop.add_css_class("cg-apps-menu");
        let v = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let Some(app) = self.app(package) else {
            pop.set_child(Some(&v));
            return pop;
        };
        let label = display_name(&app).to_owned();
        let head = gtk::Box::new(gtk::Orientation::Vertical, 1);
        head.set_margin_start(12);
        head.set_margin_end(12);
        head.set_margin_top(6);
        head.set_margin_bottom(8);
        let t = text(&label, &["cg-row-title", "cg-ink-strong"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        t.set_max_width_chars(28);
        head.append(&t);
        let sub = if app.version_name.trim().is_empty() {
            package.to_owned()
        } else {
            format!("{package} · {}", app.version_name.trim())
        };
        let pk = text(&sub, &["cg-mono", "cg-caption", "cg-ink-faint"]);
        pk.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        pk.set_max_width_chars(34);
        head.append(&pk);
        v.append(&head);

        let is_open = self.is_open(package);
        let add = |b: &gtk::Button, f: PageAction| {
            let weak = Rc::downgrade(self);
            let po = pop.clone();
            b.connect_clicked(move |_| {
                po.popdown();
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
            v.append(b);
        };
        let (pk, lb) = (package.to_owned(), label.clone());
        if is_open {
            let b = menu_item("open_in_new", "Show window");
            b.add_css_class("cg-apps-menu-primary");
            let pk2 = pk.clone();
            add(&b, Box::new(move |p| p.cat.show_window(&pk2)));
        } else {
            let b = menu_item("open_in_new", "Open in window");
            b.add_css_class("cg-apps-menu-primary");
            b.set_tooltip_text(Some("A floating, phone-shaped window on this computer"));
            let (pk2, lb2) = (pk.clone(), lb.clone());
            add(&b, Box::new(move |p| p.cat.open_window(&pk2, &lb2, Orientation::Portrait)));
            let b = menu_item("screen_rotation", "Open in landscape window");
            b.set_tooltip_text(Some("For games, video and tablet layouts"));
            let (pk2, lb2) = (pk.clone(), lb.clone());
            add(&b, Box::new(move |p| p.cat.open_window(&pk2, &lb2, Orientation::Landscape)));
        }
        let b = menu_item(sym::PHONE, "Open on phone");
        let pk2 = pk.clone();
        add(&b, Box::new(move |p| p.cat.open_on_phone(&pk2)));
        if self.pc_mode_running() {
            let b = menu_item(sym::DESKTOP, "Open in PC Mode");
            let pk2 = pk.clone();
            add(&b, Box::new(move |p| p.cat.open_in_pc_mode(&pk2)));
        }
        v.append(&menu_sep());
        let pinned = self.pinned().iter().any(|p| p == package);
        let b = menu_item("push_pin", if pinned { "Unpin" } else { "Pin to top" });
        let pk2 = pk.clone();
        add(&b, Box::new(move |p| p.cat.toggle_pin(&pk2)));
        let b = menu_item(sym::INFO, "App Info");
        b.set_tooltip_text(Some("Opens Android's App info page for this app on the phone's screen"));
        let (pk2, lb2) = (pk.clone(), lb.clone());
        add(&b, Box::new(move |p| p.cat.open_app_info(&pk2, &lb2)));
        let b = menu_item("tune", "Details…");
        b.set_tooltip_text(Some("Version, storage, permissions, Force stop, Clear cache"));
        let pk2 = pk.clone();
        add(&b, Box::new(move |p| p.show_details(&pk2)));
        v.append(&menu_sep());
        if is_open {
            let b = menu_item(sym::CLOSE, "Close window");
            let pk2 = pk.clone();
            add(&b, Box::new(move |p| p.close_window(&pk2)));
        }
        let b = menu_item(sym::DELETE, uninstall_title(package, app.is_system));
        b.add_css_class("cg-apps-menu-danger");
        b.set_sensitive(shell::can_uninstall(package, app.is_system));
        let (pk2, lb2) = (pk.clone(), lb.clone());
        add(&b, Box::new(move |p| p.ask_uninstall(&pk2, &lb2)));
        pop.set_child(Some(&v));
        pop
    }

    // MARK: Details sheet

    /// The app's details sheet: what it is, what it holds, what it may do, and what to do with it.
    fn show_details(self: &Rc<Self>, package: &str) {
        let Some(app) = self.app(package) else { return };
        let name = display_name(&app).to_owned();
        let dialog = adw::Dialog::new();
        dialog.set_title(&name);
        dialog.set_content_width(560);
        dialog.set_width_request(340);
        dialog.set_height_request(420);
        dialog.add_css_class("cg-apps-sheet");
        let toolbar = adw::ToolbarView::new();
        toolbar.set_top_bar_style(adw::ToolbarStyle::Flat);
        let header = adw::HeaderBar::new();
        header.set_show_title(false);
        toolbar.add_top_bar(&header);
        let body = gtk::Box::new(gtk::Orientation::Vertical, space::L);
        body.set_margin_top(space::XS);
        body.set_margin_bottom(space::XL);
        body.set_margin_start(space::XL);
        body.set_margin_end(space::XL);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(760);
        scroll.set_child(Some(&body));
        toolbar.set_content(Some(&scroll));
        dialog.set_child(Some(&toolbar));

        // Identity.
        let head = gtk::Box::new(gtk::Orientation::Horizontal, space::M);
        let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        holder.set_size_request(SHEET_ICON, SHEET_ICON);
        holder.set_valign(gtk::Align::Center);
        let symbol = self.sample_symbol(package);
        fill_icon(&holder, self.icons.borrow().get(package).map(|(t, _)| t), SHEET_ICON, symbol);
        head.append(&holder);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let t = text(&name, &["cg-headline", "cg-ink-strong"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        t.set_accessible_role(gtk::AccessibleRole::Heading);
        col.append(&t);
        let pk = text(package, &["cg-mono", "cg-caption", "cg-ink-muted"]);
        pk.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        pk.set_selectable(true);
        col.append(&pk);
        let badges = gtk::Box::new(gtk::Orientation::Horizontal, space::XXS);
        badges.set_margin_top(6);
        badges.append(&badge(if app.is_system { "System app" } else { "Downloaded" }, false));
        if !app.version_name.trim().is_empty() {
            badges.append(&badge(&format!("v{}", app.version_name.trim()), false));
        }
        if self.is_open(package) {
            badges.append(&badge("In a window", true));
        }
        col.append(&badges);
        head.append(&col);
        body.append(&head);

        // Open.
        let open_row = gtk::FlowBox::new();
        open_row.set_selection_mode(gtk::SelectionMode::None);
        open_row.set_max_children_per_line(4);
        open_row.set_column_spacing(space::XS as u32);
        open_row.set_row_spacing(space::XS as u32);
        let close_dialog = {
            let d = dialog.downgrade();
            move || {
                if let Some(d) = d.upgrade() {
                    d.close();
                }
            }
        };
        let weak = Rc::downgrade(self);
        let pill = |sym_name: &str, label: &str, role: Role, f: PageAction| {
            let b = PillButton::new(&symbol_name(sym_name), label, role).button;
            let w = weak.clone();
            let close = close_dialog.clone();
            b.connect_clicked(move |_| {
                if let Some(p) = w.upgrade() {
                    f(&p);
                }
                close();
            });
            open_row.append(&b);
        };
        let (pk, lb) = (package.to_owned(), name.clone());
        if self.is_open(package) {
            let pk2 = pk.clone();
            pill("open_in_new", "Show window", Role::Primary, Box::new(move |p| p.cat.show_window(&pk2)));
        } else {
            let (pk2, lb2) = (pk.clone(), lb.clone());
            pill("open_in_new", "Open in window", Role::Primary, Box::new(move |p| p.cat.open_window(&pk2, &lb2, Orientation::Portrait)));
            let (pk2, lb2) = (pk.clone(), lb.clone());
            pill("screen_rotation", "Landscape", Role::Tonal, Box::new(move |p| p.cat.open_window(&pk2, &lb2, Orientation::Landscape)));
        }
        let pk2 = pk.clone();
        pill(sym::PHONE, "On phone", Role::Tonal, Box::new(move |p| p.cat.open_on_phone(&pk2)));
        if self.pc_mode_running() {
            let pk2 = pk.clone();
            pill(sym::DESKTOP, "In PC Mode", Role::Tonal, Box::new(move |p| p.cat.open_in_pc_mode(&pk2)));
        }
        for c in children(&open_row) {
            c.set_focusable(false);
        }
        body.append(&open_row);
        // Enter does the obvious thing (and the selectable package name is not taken for input).
        if let Some(first) = open_row.first_child().and_then(|c| c.first_child()) {
            adw::prelude::AdwDialogExt::set_focus(&dialog, Some(&first));
        }

        // About, storage, permissions: filled in once the phone answers.
        let about = sheet_card(&body, "About");
        let storage = sheet_card(&body, "Storage");
        let perms = sheet_card(&body, "Permissions");
        fill_about(&about, &app, None, DetailState::Loading);
        self.fill_storage(&storage, package);
        perms.append(&loading_row("Reading permissions…"));

        // Manage.
        let manage = sheet_card(&body, "Manage");
        let mrow = gtk::FlowBox::new();
        mrow.set_selection_mode(gtk::SelectionMode::None);
        mrow.set_max_children_per_line(3);
        mrow.set_column_spacing(space::XS as u32);
        mrow.set_row_spacing(space::XS as u32);
        let manage_btn = |sym_name: &str, label: &str, tip: &str, f: PageAction| -> gtk::Button {
            let b = PillButton::new(&symbol_name(sym_name), label, Role::Surface).button;
            b.set_tooltip_text(Some(tip));
            let w = weak.clone();
            b.connect_clicked(move |_| {
                if let Some(p) = w.upgrade() {
                    f(&p);
                }
            });
            mrow.append(&b);
            b
        };
        let (pk2, lb2) = (pk.clone(), lb.clone());
        manage_btn(sym::INFO, "App info on phone", "Opens Android's App info page for this app on the phone's screen", Box::new(move |p| p.cat.open_app_info(&pk2, &lb2)));
        let (pk2, lb2) = (pk.clone(), lb.clone());
        manage_btn("block", "Force stop…", "Stops every process of the app. Its data stays.", Box::new(move |p| p.ask_force_stop(&pk2, &lb2)));
        let (pk2, lb2) = (pk.clone(), lb.clone());
        let storage_w = storage.downgrade();
        manage_btn(
            "cleaning_services",
            "Clear cache…",
            "Deletes only cached files the app can download again. Accounts, settings and data stay.",
            Box::new(move |p| {
                let storage = storage_w.clone();
                p.ask_clear_cache(&pk2, &lb2, move |_| {
                    if let Some(s) = storage.upgrade() {
                        clear_box(&s);
                        s.append(&wrapped("Cache cleared. Android updates its size figures on its own schedule.", &["cg-body", "cg-ink-body"]));
                    }
                });
            }),
        );
        let pinned = self.pinned().iter().any(|p| p == package);
        let pk2 = pk.clone();
        let pin_btn = manage_btn("push_pin", if pinned { "Unpin" } else { "Pin to top" }, "Keeps the app in the Pinned row", Box::new(move |p| p.cat.toggle_pin(&pk2)));
        {
            let weak = Rc::downgrade(self);
            let pk2 = pk.clone();
            pin_btn.connect_clicked(move |b| {
                let Some(p) = weak.upgrade() else { return };
                let now_pinned = p.pinned().contains(&pk2);
                if let Some(l) = b.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>() {
                    l.set_text(if now_pinned { "Unpin" } else { "Pin to top" });
                }
            });
        }
        if shell::can_uninstall(package, app.is_system) {
            let (pk2, lb2) = (pk.clone(), lb.clone());
            let close = close_dialog.clone();
            let b = manage_btn("delete", "Uninstall…", "Removes the app and its data from the phone, after asking", Box::new(move |p| {
                close();
                p.ask_uninstall(&pk2, &lb2);
            }));
            b.remove_css_class("px-surface");
            b.add_css_class("px-danger");
        }
        for c in children(&mrow) {
            c.set_focusable(false);
        }
        manage.append(&mrow);

        one_phone(&self.ctx, &dialog);
        dialog.present(self.ctx.window().as_ref());
        motion::stagger_in(&body);

        // The phone's own view of the app.
        let (about_w, perms_w) = (about.downgrade(), perms.downgrade());
        let shown = app.clone();
        self.load_details(&app, move |r| {
            let (Some(about), Some(perms)) = (about_w.upgrade(), perms_w.upgrade()) else { return };
            let state = match r {
                Ok(_) => DetailState::Loaded,
                Err(why) => DetailState::Unavailable(why),
            };
            fill_about(&about, &shown, r.as_ref().ok(), state);
            fill_permissions(&perms, r.as_ref().ok(), state);
        });
    }

    /// Storage rows (from the shared `dumpsys diskstats` load).
    fn fill_storage(self: &Rc<Self>, card: &gtk::Box, package: &str) {
        clear_box(card);
        card.append(&loading_row("Measuring…"));
        let weak_card = card.downgrade();
        let pkg = package.to_owned();
        self.cat.load_sizes(Some(Box::new(move |p: &Rc<Catalog>| {
            let Some(card) = weak_card.upgrade() else { return };
            clear_box(&card);
            match (p.sizes_state.get(), p.sizes.borrow().get(&pkg)) {
                (SizesState::Loaded, Some(s)) => {
                    card.append(&kv_row("App", &human_size(s.app)));
                    card.append(&kv_row("Data", &human_size(s.data)));
                    card.append(&kv_row("Cache", &human_size(s.cache)));
                    card.append(&kv_row("Total", &human_size(s.total())));
                    let note = wrapped("As Android last measured it; figures refresh on the phone's own schedule.", &["cg-caption", "cg-ink-muted"]);
                    note.set_margin_top(4);
                    card.append(&note);
                }
                (SizesState::Loaded, None) => {
                    card.append(&wrapped("Android hasn't measured this app yet.", &["cg-body", "cg-ink-body"]));
                }
                _ => {
                    card.append(&wrapped("Sizes are unavailable: the phone didn't report them.", &["cg-body", "cg-ink-body"]));
                }
            }
        })));
    }

    fn ask_force_stop(self: &Rc<Self>, package: &str, label: &str) {
        let name = name_or_package(label, package).to_owned();
        let (cat, package, label) = (Rc::clone(&self.cat), package.to_owned(), label.to_owned());
        confirm(
            &self.cat.ctx,
            &format!("Force stop {name}?"),
            &format!(
                "This ends everything {name} is doing on the phone, and what isn't saved there is lost. Its data stays. \
                 It may not notify you until it is opened again."
            ),
            "Force stop",
            move || cat.force_stop(&package, &label),
        );
    }

    fn ask_clear_cache(self: &Rc<Self>, package: &str, label: &str, done: impl FnOnce(&Rc<Catalog>) + 'static) {
        let name = name_or_package(label, package).to_owned();
        let (cat, package, label) = (Rc::clone(&self.cat), package.to_owned(), label.to_owned());
        confirm(
            &self.cat.ctx,
            &format!("Clear {name}'s cache?"),
            &format!("This deletes only cached files that {name} can download again. Accounts, settings and data stay."),
            "Clear cache",
            move || cat.clear_cache(&package, &label, done),
        );
    }

    fn ask_uninstall(self: &Rc<Self>, package: &str, label: &str) {
        self.cat.confirm_uninstall(package, label, |name| self.confirm_card(package, name).upcast());
    }

    /// The app being removed, as the dialog shows it: icon, name and package.
    fn confirm_card(&self, package: &str, name: &str) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        row.add_css_class("cg-apps-confirm-app");
        let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        holder.set_size_request(ROW_ICON, ROW_ICON);
        holder.set_valign(gtk::Align::Center);
        let symbol = self.sample_symbol(package);
        fill_icon(&holder, self.icons.borrow().get(package).map(|(t, _)| t), ROW_ICON, symbol);
        row.append(&holder);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let t = text(name, &["cg-row-title", "cg-ink-strong"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&t);
        let pk = text(package, &["cg-mono", "cg-caption", "cg-ink-muted"]);
        pk.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        col.append(&pk);
        row.append(&col);
        row
    }

}

/// Asks, then installs `paths` (APK files dropped on the mirrored phone) through this page's queue.
/// The user stays where they are; the result comes as a message.
pub fn install_apks(ctx: &Ctx, paths: Vec<PathBuf>) {
    let phone = ctx.state.with(|d| d.phone_name());
    let what = match paths.as_slice() {
        [] => return,
        [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "this app".into()),
        many => count_text(many.len(), "app", "apps"),
    };
    let dialog = adw::AlertDialog::new(Some(&format!("Install on {phone}?")), Some(&what));
    dialog.add_responses(&[("cancel", "Cancel"), ("install", "Install")]);
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("install"));
    dialog.set_close_response("cancel");
    let c = ctx.clone();
    let paths = RefCell::new(paths);
    dialog.connect_response(Some("install"), move |_, _| {
        c.toast("Installing. If the phone asks, confirm it there.");
        catalog::shared(&c).queue_apks(paths.take());
    });
    dialog.present(ctx.window().as_ref());
}

/// APK files dropped on the page install on the phone.
fn add_apk_drop(widget: &impl IsA<gtk::Widget>, page: &Rc<Page>) {
    let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let weak = Rc::downgrade(page);
    target.connect_accept(move |_, drop| {
        let f = drop.formats();
        let files = f.contain_mime_type("text/uri-list") || f.contains_type(gdk::FileList::static_type());
        // Refused while there is no phone to install on: no hint that cannot be kept.
        files && weak.upgrade().is_some_and(|p| p.connected() && !p.demo)
    });
    let weak = Rc::downgrade(page);
    target.connect_enter(move |_, _, _| {
        if let Some(p) = weak.upgrade() {
            p.drop.set_text(&format!("Drop .apk files to install them on {}", p.phone_name()));
            p.drop.set_visible(true);
        }
        gdk::DragAction::COPY
    });
    let weak = Rc::downgrade(page);
    target.connect_leave(move |_| {
        if let Some(p) = weak.upgrade() {
            p.drop.set_visible(false);
        }
    });
    let weak = Rc::downgrade(page);
    target.connect_drop(move |_, value, _, _| {
        let (Some(p), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
        p.drop.set_visible(false);
        p.cat.queue_apks(list.files().iter().filter_map(|f| f.path()).collect());
        true
    });
    widget.add_controller(target);
}

// MARK: Details sheet helpers

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailState {
    Loading,
    Loaded,
    Unavailable(&'static str),
}

/// A titled card in the details sheet; returns its body.
fn sheet_card(parent: &gtk::Box, title: &str) -> gtk::Box {
    let wrap = gtk::Box::new(gtk::Orientation::Vertical, 10);
    wrap.append(&pixel::section_head(title));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.add_css_class("ap-sheet-card");
    wrap.append(&pixel::card(&body, pixel::CARD_RADIUS));
    parent.append(&wrap);
    body
}

fn clear_box(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn loading_row(label: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    let sp = gtk::Spinner::new();
    sp.start();
    row.append(&sp);
    row.append(&text(label, &["cg-body", "cg-ink-muted"]));
    row
}

/// A key on the left, its value on the right.
fn kv_row(key: &str, value: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    let k = text(key, &["cg-body", "cg-ink-muted"]);
    k.set_hexpand(true);
    k.set_halign(gtk::Align::Start);
    row.append(&k);
    let v = text(value, &["cg-body", "cg-ink-strong"]);
    v.set_halign(gtk::Align::End);
    v.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    v.set_max_width_chars(34);
    v.set_selectable(true);
    row.append(&v);
    row
}

fn badge(label: &str, accent: bool) -> gtk::Label {
    let l = text(label, &["cg-caption", "cg-apps-badge"]);
    if accent {
        l.add_css_class("cg-apps-badge-accent");
    }
    l
}

fn fill_about(card: &gtk::Box, app: &AppInfo, d: Option<&PackageDetails>, state: DetailState) {
    clear_box(card);
    for (key, value) in catalog::about_rows(app, d) {
        card.append(&kv_row(key, &value));
    }
    match state {
        DetailState::Loading => card.append(&loading_row("Asking the phone…")),
        DetailState::Unavailable(why) => card.append(&wrapped(why, &["cg-caption", "cg-ink-muted"])),
        DetailState::Loaded => {}
    }
}

fn fill_permissions(card: &gtk::Box, d: Option<&PackageDetails>, state: DetailState) {
    clear_box(card);
    let Some(d) = d else {
        let why = match state {
            DetailState::Unavailable(why) => why,
            _ => "Permissions are unavailable.",
        };
        card.append(&wrapped(why, &["cg-body", "cg-ink-muted"]));
        return;
    };
    let groups = d.granted_groups();
    if groups.is_empty() {
        card.append(&wrapped("No sensitive permissions are allowed.", &["cg-body", "cg-ink-body"]));
    } else {
        card.append(&text("Allowed", &["cg-label", "cg-ink-muted"]));
        let chips = gtk::FlowBox::new();
        chips.set_selection_mode(gtk::SelectionMode::None);
        chips.set_max_children_per_line(6);
        chips.set_column_spacing(6);
        chips.set_row_spacing(6);
        for g in groups {
            chips.append(&badge(g, true));
        }
        for c in children(&chips) {
            c.set_focusable(false);
        }
        card.append(&chips);
    }
    let mut parts = vec![count_text(d.requested.len(), "permission requested", "permissions requested")];
    let denied = d.denied_count();
    if denied > 0 {
        parts.push(format!("{denied} not allowed"));
    }
    let note = text(&parts.join(" · "), &["cg-caption", "cg-ink-muted"]);
    note.set_halign(gtk::Align::Start);
    note.set_margin_top(4);
    card.append(&note);
}

// MARK: Install and uninstall

/// Progress and result of an install or uninstall, under the chips.
struct JobBanner {
    root: gtk::Box,
    spinner: gtk::Spinner,
    icon: gtk::Widget,
    title: gtk::Label,
    body: gtk::Label,
    elapsed: gtk::Label,
    close: gtk::Button,
}

impl JobBanner {
    fn new() -> JobBanner {
        let root =
            gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(10).accessible_role(gtk::AccessibleRole::Status).build();
        root.add_css_class("px-banner");
        root.set_visible(false);
        let spinner = gtk::Spinner::new();
        spinner.set_valign(gtk::Align::Center);
        let icon = icon::icon(sym::INFO, 18, true);
        icon.set_valign(gtk::Align::Center);
        let title = text("", &["cg-row-title"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let body = wrapped("", &["cg-body"]);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        words.append(&title);
        words.append(&body);
        let elapsed = text("", &["cg-label", "cg-numeric"]);
        elapsed.set_valign(gtk::Align::Center);
        let close = PillButton::new("", "Dismiss", Role::Surface).button;
        for w in [spinner.upcast_ref::<gtk::Widget>(), &icon, words.upcast_ref(), elapsed.upcast_ref(), close.upcast_ref()] {
            root.append(w);
        }
        JobBanner { root, spinner, icon, title, body, elapsed, close }
    }

    fn show(&self, job: &Job) {
        let running = matches!(job.state, JobState::Running(_));
        self.spinner.set_visible(running);
        self.spinner.set_spinning(running);
        self.icon.set_visible(!running);
        icon::set_symbol(&self.icon, if job.state == JobState::Failed { "warning" } else { sym::CHECK });
        pixel::toggle_class(&self.root, "px-note", job.state != JobState::Failed);
        self.title.set_text(&job.title);
        self.body.set_text(&job.body);
        self.body.set_visible(!job.body.is_empty());
        self.elapsed.set_text(&format!("{}:{:02}", job.elapsed / 60, job.elapsed % 60));
        self.elapsed.set_visible(running);
        self.close.set_visible(!running);
    }
}

// MARK: Pure helpers (tested)

/// The line under the page's title.
fn subtitle(total: usize, running: usize, link: Link, sort: SortMode, sizes: SizesState) -> String {
    let mut s = format!("{total} installed · {running} running");
    match link {
        Link::Waiting => s.push_str(" · reconnecting"),
        Link::Offline | Link::Unpaired if total > 0 => s.push_str(" · not connected"),
        _ => {}
    }
    match (sort, sizes) {
        (SortMode::Size, SizesState::Loading) => s.push_str(" · measuring sizes…"),
        (SortMode::Size, SizesState::Failed) => s.push_str(" · sizes unavailable"),
        _ => {}
    }
    s
}

fn sort_name(mode: SortMode) -> &'static str {
    match mode {
        SortMode::Name => "Name",
        SortMode::Recent => "Recent",
        SortMode::Size => "Size",
    }
}

/// Pinned apps before the others; both keep the order they came in.
fn pinned_first(packages: Vec<String>, pins: &[String]) -> Vec<String> {
    let (mut first, rest): (Vec<_>, Vec<_>) = packages.into_iter().partition(|p| pins.contains(p));
    first.extend(rest);
    first
}

/// A card's main button: symbol, label, role, and whether it does anything now.
fn open_action(open: bool, launching: bool) -> (&'static str, &'static str, Role, bool) {
    match (open, launching) {
        (true, _) => (sym::CLOSE, "Stop", Role::Danger, true),
        (_, true) => (sym::DESKTOP, "Opening…", Role::Primary, false),
        _ => (sym::DESKTOP, "Open in Window", Role::Primary, true),
    }
}

/// The menu says why an app can't go.
fn uninstall_title(package: &str, system: bool) -> &'static str {
    match (package == shell::COMPANION_PACKAGE, system) {
        (true, _) => "Uninstall (Conduit companion)",
        (_, true) => "Uninstall (system app)",
        _ => "Uninstall…",
    }
}

/// The line under an app's name: its version, or what the order goes by, then its package.
fn card_line(app: &AppInfo, sort: SortMode, size: Option<u64>, now_ms: i64) -> String {
    let version = app.version_name.trim();
    let first = match (sort, size) {
        (SortMode::Size, Some(bytes)) => human_size(bytes),
        (SortMode::Recent, _) if app.last_update_ms > 0 => {
            format!("Updated {}", ago_text(app.last_update_ms, now_ms).to_lowercase())
        }
        _ if !version.is_empty() => format!("v{version}"),
        _ => return app.package.clone(),
    };
    format!("{first} · {}", app.package)
}

// MARK: Small local primitives

fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

fn children(w: &impl IsA<gtk::Widget>) -> Vec<gtk::Widget> {
    let mut out = Vec::new();
    let mut c = w.as_ref().first_child();
    while let Some(x) = c {
        c = x.next_sibling();
        out.push(x);
    }
    out
}

/// A symbol name usable without the symbols font: one that has no stand-in becomes a similar one.
fn symbol_name(name: &str) -> String {
    let known = match name {
        _ if crate::design::fonts::status().symbols => name,
        "screen_rotation" => sym::DESKTOP,
        "push_pin" => sym::ADD,
        "sort" | "tune" => "more_horiz",
        "refresh" => "replay_10",
        "block" | "cleaning_services" => sym::INFO,
        _ => name,
    };
    known.to_owned()
}

fn symbol_icon(name: &str, size: i32) -> gtk::Widget {
    icon::icon(&symbol_name(name), size, false)
}

/// Opens `pop` on `on` and lets go of it once it closed.
fn popup(pop: &gtk::Popover, on: &gtk::Widget, at: Option<(f64, f64)>) {
    pop.set_parent(on);
    pop.set_has_arrow(false);
    if let Some((x, y)) = at {
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    }
    pop.connect_closed(|pop| {
        let pop = pop.clone();
        glib::idle_add_local_once(move || pop.unparent());
    });
    pop.popup();
}

/// A popover menu row: symbol (or its room) and label.
fn menu_item(symbol: &str, label: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cg-apps-menu-item");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let glyph = symbol_icon(if symbol.is_empty() { sym::CHECK } else { symbol }, 20);
    glyph.set_opacity(if symbol.is_empty() { 0.0 } else { 1.0 });
    row.append(&glyph);
    let l = text(label, &[]);
    row.append(&l);
    b.set_child(Some(&row));
    set_accessible_label(&b, label, false);
    b
}

fn menu_sep() -> gtk::Separator {
    let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    sep.add_css_class("cg-apps-sep");
    sep
}

/// Puts the launcher icon into `holder`, or a plain square with a symbol until it is here.
fn fill_icon(holder: &gtk::Box, tex: Option<&gdk::Texture>, size: i32, symbol: Option<&str>) {
    clear_box(holder);
    let place = gtk::CenterBox::new();
    place.add_css_class("ap-icon");
    place.set_size_request(size, size);
    place.set_valign(gtk::Align::Center);
    place.set_overflow(gtk::Overflow::Hidden);
    match tex {
        Some(t) => {
            let img = gtk::Image::from_paintable(Some(t));
            img.set_pixel_size(size);
            img.set_accessible_role(gtk::AccessibleRole::Presentation);
            place.set_center_widget(Some(&img));
        }
        None => {
            place.add_css_class("ap-blank");
            place.set_center_widget(Some(&icon::icon(symbol.unwrap_or(sym::APPS), size * 6 / 13, true)));
        }
    }
    holder.append(&place);
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

/// Page-local styles; the colours are the design system's named ones (`@cg_*`).
const CSS: &str = r#"
.ap-search { min-height: 44px; padding: 0 16px 0 12px; border-radius: 999px; background-color: @cg_tile; color: @cg_ink; }
.ap-search:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
window .ap-search > entry, window.cg-glass-window .ap-search > entry, window.cg-glass-window .ap-search > entry:focus-within {
  min-height: 40px; padding: 0 4px; background: none; border: none; box-shadow: none; outline: none; font-size: 14px;
}
.ap-key { padding: 4px 8px; border-radius: 8px; background-color: @cg_card; color: @cg_ink_muted; font-size: 11px; font-weight: 600; }
.ap-tools button.px-btn { min-height: 44px; }
.ap-count { padding: 2px 6px; border-radius: 999px; background-color: @cg_raised; color: @cg_ink_muted; font-size: 11px; font-weight: 600; }
button.cg-chip:checked .ap-count { background-color: alpha(@cg_on_accent, 0.14); color: @cg_on_accent; }

/* The grid's own padding at the end: cards still show under the pills, and the last ones clear them. */
gridview.ap-grid { padding: 0 0 80px 0; background: none; }
gridview.ap-grid > child { padding: 7px; border-radius: 31px; background: none; outline: none; }
gridview.ap-grid > child:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -4px; }
.ap-card { padding: 18px; border-radius: 24px; background-color: @cg_quiet; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink; }
.ap-card.ap-first { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
/* Three cards fit beside each other from 960 px on, as on the Mac. */
.ap-card button.px-btn { min-height: 34px; padding: 0 11px; }
.ap-card button.px-icon.ap-more { min-width: 30px; min-height: 30px; background-color: @cg_card; }
.ap-card button.px-icon.ap-more:hover { background-color: @cg_raised; }
.ap-card button.px-btn.px-surface { background-color: @cg_card; }
.ap-card button.px-btn.px-surface:hover { background-color: @cg_raised; }
.ap-tag { padding: 4px 8px; border-radius: 999px; background-color: @cg_raised; color: @cg_ink_muted; font-size: 11px; font-weight: 500; }
.ap-tag.ap-running { background-color: @cg_tile; color: @cg_accent_ink; }
.ap-dot { min-width: 7px; min-height: 7px; border-radius: 999px; background-color: @cg_lens_accent; }
.ap-icon { border-radius: 14px; }
.ap-icon.ap-blank { background-color: @cg_tile; color: @cg_ink_muted; }

/* The menus. */
popover.cg-apps-menu > contents { padding: 6px; border-radius: 20px; }
button.cg-apps-menu-item {
  min-height: 40px; padding: 0 12px; border-radius: 12px; background: none; border: none; box-shadow: none;
  color: @cg_ink; font-weight: 500;
}
button.cg-apps-menu-item:hover { background-color: alpha(@cg_ink, 0.07); }
button.cg-apps-menu-item.cg-apps-menu-primary { font-weight: 600; }
button.cg-apps-menu-item:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
separator.cg-apps-sep { margin: 4px 8px; background-color: alpha(@cg_ink, 0.08); }
button.cg-apps-menu-item.cg-apps-menu-danger { color: @cg_error; }
button.cg-apps-menu-item:disabled { opacity: 0.45; }
button.cg-apps-menu-item.cg-apps-menu-danger:hover { background-color: alpha(@cg_error, 0.10); }

/* The details sheet and the question before an uninstall. */
.ap-sheet-card { padding: 14px 18px; }
.cg-apps-confirm-app { margin-top: 6px; padding: 12px 14px; border-radius: 18px; background-color: @cg_tile; color: @cg_ink; }
.cg-apps-badge { padding: 3px 10px; border-radius: 999px; background-color: @cg_raised; color: @cg_ink; }
.cg-apps-badge.cg-apps-badge-accent { background-color: @cg_lens_accent; color: @cg_on_accent; }
"#;

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let p = gtk::CssProvider::new();
    p.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_says_why_an_app_cannot_go() {
        assert_eq!(uninstall_title("com.example.a", false), "Uninstall…");
        assert_eq!(uninstall_title("com.example.a", true), "Uninstall (system app)");
        assert_eq!(uninstall_title(shell::COMPANION_PACKAGE, false), "Uninstall (Conduit companion)");
    }

    fn app(version: &str, updated: i64) -> AppInfo {
        AppInfo {
            package: "com.example.a".into(),
            label: "A".into(),
            version_name: version.into(),
            is_system: false,
            last_update_ms: updated,
            is_game: false,
        }
    }

    #[test]
    fn pins_come_first_and_keep_the_order() {
        let v = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(pinned_first(v(&["a", "b", "c", "d"]), &v(&["d", "b"])), v(&["b", "d", "a", "c"]));
        // A pin that the search or the filter left out does not come back.
        assert_eq!(pinned_first(v(&["a", "c"]), &v(&["b"])), v(&["a", "c"]));
    }

    #[test]
    fn a_card_opens_stops_or_waits() {
        assert_eq!(open_action(false, false), (sym::DESKTOP, "Open in Window", Role::Primary, true));
        assert_eq!(open_action(false, true), (sym::DESKTOP, "Opening…", Role::Primary, false));
        assert_eq!(open_action(true, false), (sym::CLOSE, "Stop", Role::Danger, true));
        assert_eq!(open_action(true, true).1, "Stop");
    }

    #[test]
    fn a_cards_line_says_what_the_order_goes_by() {
        let now = 1_800_000_000_000;
        let a = app(" 1.2 ", now - 3 * 86_400_000);
        assert_eq!(card_line(&a, SortMode::Name, Some(5), now), "v1.2 · com.example.a");
        assert_eq!(card_line(&app("", 0), SortMode::Name, None, now), "com.example.a");
        assert_eq!(card_line(&a, SortMode::Size, Some(48_230_000), now), "48.2 MB · com.example.a");
        assert_eq!(card_line(&a, SortMode::Size, None, now), "v1.2 · com.example.a");
        assert_eq!(card_line(&a, SortMode::Recent, None, now), "Updated 3 days ago · com.example.a");
        assert_eq!(card_line(&app("", 0), SortMode::Recent, None, now), "com.example.a");
    }

    #[test]
    fn the_head_says_what_is_installed_and_running() {
        let s = |total, link, sort, sizes| subtitle(total, 2, link, sort, sizes);
        assert_eq!(s(22, Link::Live, SortMode::Name, SizesState::Failed), "22 installed · 2 running");
        assert_eq!(s(22, Link::Waiting, SortMode::Name, SizesState::Loaded), "22 installed · 2 running · reconnecting");
        assert_eq!(s(22, Link::Offline, SortMode::Name, SizesState::Loaded), "22 installed · 2 running · not connected");
        assert_eq!(subtitle(0, 0, Link::Offline, SortMode::Name, SizesState::Loaded), "0 installed · 0 running");
        assert_eq!(s(22, Link::Live, SortMode::Size, SizesState::Loading), "22 installed · 2 running · measuring sizes…");
        assert_eq!(s(22, Link::Live, SortMode::Size, SizesState::Failed), "22 installed · 2 running · sizes unavailable");
    }
}
