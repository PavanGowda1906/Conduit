//! Apps: every launchable app of the phone, one click from a window of its own. Ports
//! `macos/Conduit/AppCatalogStore.swift` and `UI/AppsView.swift`, and goes further.
//!
//! Regions ([`DashboardGrid`]): `intro` (headline, live counts, search and Install APK), `side`
//! (the App windows panel: every app running in its own window, with Show and Close), `hero`
//! (pinned apps as large glass tiles, then a Recent row: apps opened from Conduit, or recently
//! updated ones) and `catalog` (the full grid with All / Downloaded / System filters and Name /
//! Recent / Size sorting).
//!
//! One tile exists per app and it is kept: search, filter, sort, a reload and a reconnect only
//! re-filter, re-sort or change what differs. The first tiles are built at once, the rest in idle
//! time ([`TILE_CHUNK`]), so opening the page stays quick with hundreds of apps.
//!
//! A click or Enter opens the app in its window (or brings that window to the front). A right
//! click, the menu key or the tile's own menu button lists the rest: landscape window, Open on
//! phone, Open in PC Mode (only while PC Mode runs), Pin, Details, Close window and Uninstall.
//! Typing anywhere searches; Enter then opens the first match. The details sheet shows version,
//! dates, source, Android target, storage (app / data / cache, as Android last measured it),
//! granted permission groups and the manage actions (App info on the phone, Force stop, Clear
//! cache, Uninstall).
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
//! other. Progress and results show in a status panel under the search field; adb output stays
//! in memory and only a short reason is shown, never logged.
//!
//! Settings (`Settings::extra`): pins in [`KEY_PINNED`] (at most [`MAX_PINNED`]), recently opened
//! apps in [`KEY_RECENT`] (package and time, at most [`MAX_RECENT`]), the sort in [`KEY_SORT`] and
//! the filter in [`KEY_FILTER`]. Package names only; never labels.
//!
//! Icons are cached under `$XDG_CACHE_HOME/conduit/AppIcons/<device>/<package>.png` (folders
//! `0700`). Each file's mtime is set to the app's `last_update_ms`, so an app update on the phone
//! invalidates exactly that icon. Device and package names are validated before they become path
//! components; cache I/O and decoding run off the main thread and missing icons are fetched in
//! batches of [`ICON_BATCH`], the ones on screen first. Only the newest load may land. Apps
//! without an icon get a neutral glass monogram with an accent glyph; real colour comes only from
//! real launcher icons.
//!
//! Demo: with `CONDUIT_DEMO=1` (screenshot runs) the page shows labelled `com.example.*` sample
//! apps as if a phone were linked, and never calls the phone, adb or scrcpy.

pub(crate) mod catalog;

use crate::design::icon::sym;
use crate::design::material::{GlassSurface, GlassVariant};
use crate::design::motion;
use crate::design::tokens::{shape, space};
use crate::design::widgets::dashboard::{DashboardGrid, Tier, Track};
use crate::design::widgets::lens::{action_pill, centre_in_tile, icon_btn, section_title, PillKind, SegmentedControl};
use crate::design::widgets::surface::EmptyState;
use crate::design::widgets::{set_accessible_label, text};
use crate::features::app_windows::Orientation;
use crate::ui::alerts::{notice, one_phone, sync_children, Link, OfflineView};
use crate::ui::{Ctx, Section};
use adw::prelude::*;
use catalog::*;
pub use catalog::{KEY_PINNED, KEY_RECENT};
use conduit_ffi::AppInfo;
use conduit_scrcpy::shell;
use conduit_scrcpy::shell::apps::PackageDetails;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// Icon sizes: tiles, rail rows, confirm dialog, details sheet.
const HERO_ICON: i32 = 64;
const TILE_ICON: i32 = 56;
const RECENT_ICON: i32 = 44;
const ROW_ICON: i32 = 40;
const SHEET_ICON: i32 = 72;
/// Width of a pinned tile.
const HERO_TILE_W: i32 = 120;
/// Recent apps shown.
const RECENT_SHOWN: usize = 8;
/// Catalogue tiles built at once; the next ones follow in idle time.
const TILE_CHUNK: usize = 48;
/// Tiles that glide in when the list first appears.
const ANIMATED_TILES: usize = 36;

/// A button action on the page.
type PageAction = Box<dyn Fn(&Rc<Page>)>;

/// One app in the catalogue.
struct Tile {
    /// What the tile shows, to notice a renamed app.
    name: String,
    child: gtk::FlowBoxChild,
    root: gtk::Overlay,
    button: gtk::Button,
    icon: gtk::Box,
    /// Whether `icon` holds the real launcher icon.
    real: Cell<bool>,
    meta: gtk::Label,
    dot: gtk::DrawingArea,
}

/// One app outside the catalogue: pinned, recent, or a row of the App windows panel.
struct Shortcut {
    name: String,
    root: gtk::Widget,
    icon: gtk::Box,
    real: Cell<bool>,
    size: i32,
    /// Pinned tiles: "In a window", "3 days ago". Window rows: "Starting…".
    caption: Option<gtk::Label>,
    /// Window rows: shown while the window starts, and once it is open.
    starting: Option<gtk::Spinner>,
    actions: Vec<gtk::Button>,
}

struct Page {
    /// The list and every action on the phone.
    cat: Rc<Catalog>,
    /// The search text, lower-cased and trimmed.
    query: RefCell<String>,
    /// The same as package -> position (the grid's filter and sort read it).
    rank: RefCell<HashMap<String, usize>>,
    tiles: RefCell<HashMap<String, Rc<Tile>>>,
    filling: Cell<bool>,
    /// "pin:", "recent:" and "window:" + package.
    shortcuts: RefCell<HashMap<String, Rc<Shortcut>>>,
    // Intro.
    meta: gtk::Label,
    lead: gtk::Label,
    search: gtk::SearchEntry,
    tools: gtk::Box,
    notices: gtk::Box,
    notice_key: RefCell<String>,
    job: JobPanel,
    refresh_btn: gtk::Button,
    offline: OfflineView,
    offline_panel: GlassSurface,
    offline_how: gtk::Box,
    drop_hint: gtk::Box,
    drop_label: gtk::Label,
    // Side.
    windows_panel: GlassSurface,
    windows_meta: gtk::Label,
    windows_list: gtk::Box,
    windows_none: gtk::Box,
    // Hero: pinned, then recent.
    hero: gtk::Box,
    pinned_box: gtk::Box,
    hero_meta: gtk::Label,
    hero_flow: gtk::FlowBox,
    recent_box: gtk::Box,
    recent_title: gtk::Label,
    recent_meta: gtk::Label,
    recent_flow: gtk::FlowBox,
    // Catalogue.
    catalog: gtk::Box,
    count: gtk::Label,
    filter: Rc<SegmentedControl>,
    /// Kept: its callbacks hold it weakly.
    _sort: Rc<SegmentedControl>,
    sort_note: gtk::Label,
    body: gtk::Stack,
    status: gtk::Box,
    status_key: RefCell<String>,
    grid: gtk::FlowBox,
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    ensure_css();
    let cat = catalog::shared(ctx);

    let dash = DashboardGrid::new();
    dash.set_gaps(40, 40);
    dash.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["intro", "hero", "side", "catalog"]);
    dash.set_layout(
        Tier::Medium,
        &[Track::Fr(1.0), Track::Px(320)],
        &["intro side", "hero hero", "catalog catalog"],
    );
    dash.set_layout(
        Tier::Large,
        &[Track::Fr(1.0), Track::Px(380)],
        &["intro side", "hero hero", "catalog catalog"],
    );

    // ---- Intro: meta, headline, lead, search ----
    let intro = gtk::Box::new(gtk::Orientation::Vertical, 0);
    intro.set_valign(gtk::Align::Start);
    intro.set_margin_top(space::XS);
    let meta = wrapped("", &["cg-label", "cg-ink-muted"]);
    intro.append(&meta);
    let h = text("Apps", &["cg-hero-title", "cg-ink-strong"]);
    h.set_accessible_role(gtk::AccessibleRole::Heading);
    h.set_margin_top(10);
    intro.append(&h);
    let refresh_btn = icon_btn("refresh", "Reload the app list (F5)", false);
    refresh_btn.set_valign(gtk::Align::Center);
    let lead = wrapped("", &["cg-body-large", "cg-ink-body"]);
    lead.set_max_width_chars(46);
    lead.set_halign(gtk::Align::Start);
    lead.set_margin_top(14);
    intro.append(&lead);

    let search = gtk::SearchEntry::new();
    search.add_css_class("cg-cmd-entry");
    search.add_css_class("cg-apps-search");
    search.set_placeholder_text(Some("Search apps · Enter opens the first match"));
    search.set_hexpand(true);
    set_accessible_label(&search, "Search apps", false);
    let search_pill = GlassSurface::with_child(&search);
    search_pill.set_radius(shape::FULL);
    search_pill.set_padding(0, 20, 0, 18);
    search_pill.set_hexpand(true);
    search_pill.set_halign(gtk::Align::Fill);
    search_pill.set_size_request(-1, 56);
    {
        let focus = gtk::EventControllerFocus::new();
        let pill = search_pill.downgrade();
        focus.connect_enter(move |_| {
            if let Some(p) = pill.upgrade() {
                p.add_css_class("cg-apps-focus");
            }
        });
        let pill = search_pill.downgrade();
        focus.connect_leave(move |_| {
            if let Some(p) = pill.upgrade() {
                p.remove_css_class("cg-apps-focus");
            }
        });
        search.add_controller(focus);
    }
    // Search and Install APK share one toolbar row.
    let tools = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    tools.set_margin_top(28);
    tools.append(&search_pill);
    let install_btn = action_pill(Some(&install_symbol()), "Install APK", PillKind::Glass);
    install_btn.set_valign(gtk::Align::Center);
    install_btn.set_tooltip_text(Some(
        "Install or update apps on the phone from .apk files on this computer. You can also drop .apk files anywhere on this page.",
    ));
    tools.append(&install_btn);
    intro.append(&tools);
    let notices = gtk::Box::new(gtk::Orientation::Vertical, 8);
    notices.set_visible(false);
    intro.append(&notices);
    let job = JobPanel::new();
    job.root.set_margin_top(space::M);
    intro.append(&job.root);

    // Without a phone: what is missing and the one step that helps.
    let offline = OfflineView::new(ctx, sym::APPS, "apps");
    let offline_panel = GlassSurface::with_child(&offline.root);
    offline_panel.set_variant(GlassVariant::Tinted);
    offline_panel.set_radius(shape::WINDOW);
    offline_panel.set_padding(12, 24, 28, 24);
    offline_panel.set_margin_top(28);
    offline_panel.set_visible(false);
    intro.append(&offline_panel);
    dash.attach("intro", &intro);

    // Offline: what the page does once a phone is linked.
    let offline_how = gtk::Box::new(gtk::Orientation::Vertical, 2);
    offline_how.set_visible(false);
    let (t, _) = section_title("Once your phone is linked", None, None);
    offline_how.append(&t);
    for (symbol, title, body) in [
        ("open_in_new", "Open in a window", "Each app gets a phone-shaped window of its own here, on a private virtual display."),
        (sym::PHONE, "Open on phone", "Starts the app on the phone's own screen."),
        ("push_pin", "Pin and find", "Pin favourites, see recent apps, sort by name, use or size."),
        (sym::UPLOAD, "Install and manage", "Drop an .apk to install it; check versions, storage and permissions; force stop or clear the cache."),
    ] {
        offline_how.append(&explain_row(symbol, title, body));
    }

    // ---- Side: app windows, or the offline panel ----
    let side = gtk::Box::new(gtk::Orientation::Vertical, space::L);
    side.set_valign(gtk::Align::Start);
    let wbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (wt, _) = section_title("App windows", None, None);
    let windows_meta = text("", &["cg-section-meta"]);
    windows_meta.set_valign(gtk::Align::Center);
    windows_meta.set_margin_top(2);
    if let Some(first) = wt.first_child() {
        wt.insert_child_after(&windows_meta, Some(&first));
    }
    wbox.append(&wt);
    let windows_list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    windows_list.set_margin_top(4);
    wbox.append(&windows_list);
    let windows_none = no_windows_row();
    wbox.append(&windows_none);
    wt.set_tooltip_text(Some(
        "Each app runs in scrcpy on its own virtual display, in a floating, phone-shaped window. The phone's screen stays free.",
    ));
    let windows_panel = GlassSurface::with_child(&wbox);
    windows_panel.set_variant(GlassVariant::Tinted);
    windows_panel.set_radius(shape::WINDOW);
    windows_panel.set_padding(16, 24, 22, 24);
    side.append(&windows_panel);

    side.append(&offline_how);
    dash.attach("side", &side);

    // ---- Hero: pinned, then recent ----
    let hero = gtk::Box::new(gtk::Orientation::Vertical, space::L);
    hero.set_valign(gtk::Align::Start);
    let pinned_box = gtk::Box::new(gtk::Orientation::Vertical, space::S);
    let (hrow, _) = section_title("Pinned", None, None);
    let hero_meta = text("", &["cg-section-meta"]);
    hero_meta.set_valign(gtk::Align::Center);
    hero_meta.set_margin_top(2);
    if let Some(first) = hrow.first_child() {
        hrow.insert_child_after(&hero_meta, Some(&first));
    }
    pinned_box.append(&hrow);
    let hero_flow = flow(MAX_PINNED as u32, 8, 8);
    hero_flow.set_homogeneous(true);
    hero_flow.set_halign(gtk::Align::Start);
    pinned_box.append(&hero_flow);
    hero.append(&pinned_box);

    let recent_box = gtk::Box::new(gtk::Orientation::Vertical, space::XS);
    let (rrow, _) = section_title("Recent", None, None);
    let recent_title = rrow.first_child().and_downcast::<gtk::Label>().unwrap_or_default();
    let recent_meta = text("", &["cg-section-meta"]);
    recent_meta.set_valign(gtk::Align::Center);
    recent_meta.set_margin_top(2);
    if let Some(first) = rrow.first_child() {
        rrow.insert_child_after(&recent_meta, Some(&first));
    }
    recent_box.append(&rrow);
    let recent_flow = flow(RECENT_SHOWN as u32, 2, 2);
    recent_flow.set_homogeneous(true);
    recent_flow.set_halign(gtk::Align::Start);
    recent_box.append(&recent_flow);
    hero.append(&recent_box);
    dash.attach("hero", &hero);

    // ---- Catalogue ----
    let catalog = gtk::Box::new(gtk::Orientation::Vertical, space::S);
    let crow = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
    let ct = text("All apps", &["cg-section-title", "cg-ink-strong"]);
    ct.set_accessible_role(gtk::AccessibleRole::Heading);
    ct.set_valign(gtk::Align::Center);
    crow.append(&ct);
    let count = text("", &["cg-section-meta"]);
    count.set_valign(gtk::Align::Center);
    count.set_margin_top(2);
    count.set_hexpand(true);
    crow.append(&count);
    crow.append(&refresh_btn);
    catalog.append(&crow);

    let controls = gtk::Box::new(gtk::Orientation::Horizontal, space::S);
    controls.add_css_class("cg-apps-controls");
    let filter = SegmentedControl::new(&["All", "Downloaded", "System"], cat.filter.get());
    filter.root.set_valign(gtk::Align::Center);
    filter.root.update_property(&[gtk::accessible::Property::Label("Show")]);
    filter.root.set_tooltip_text(Some("Downloaded: apps you installed. System: preinstalled apps such as Settings, Camera and Files."));
    controls.append(&filter.root);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    controls.append(&spacer);
    let sort_note = text("", &["cg-caption", "cg-ink-muted"]);
    sort_note.set_valign(gtk::Align::Center);
    sort_note.set_ellipsize(gtk::pango::EllipsizeMode::End);
    controls.append(&sort_note);
    let sort = SegmentedControl::new(&["Name", "Recent", "Size"], cat.sort.get().index());
    sort.root.set_valign(gtk::Align::Center);
    sort.root.update_property(&[gtk::accessible::Property::Label("Sort by")]);
    sort.root.set_tooltip_text(Some(
        "Recent: apps opened from Conduit first, then recently updated. Size: app and data, as Android last measured it.",
    ));
    controls.append(&sort.root);
    catalog.append(&controls);

    let grid = flow(14, 4, space::XS);
    grid.set_homogeneous(true);
    grid.set_min_children_per_line(3);
    let status = gtk::Box::new(gtk::Orientation::Vertical, 0);
    status.set_margin_top(space::XL);
    status.set_margin_bottom(space::XL);
    let body = gtk::Stack::new();
    body.set_vhomogeneous(false);
    body.set_hhomogeneous(false);
    body.set_transition_type(gtk::StackTransitionType::Crossfade);
    body.set_transition_duration(180);
    body.add_named(&status, Some("status"));
    body.add_named(&grid, Some("grid"));
    let cpanel = GlassSurface::with_child(&body);
    cpanel.set_variant(GlassVariant::Tinted);
    cpanel.set_radius(shape::WINDOW);
    cpanel.set_padding(18, 18, 18, 18);
    cpanel.set_margin_top(4);
    catalog.append(&cpanel);
    dash.attach("catalog", &catalog);

    // ---- Page frame: gutter, clamp, scroll, drop hint, breakpoint ----
    let gutter = gtk::Box::new(gtk::Orientation::Vertical, 0);
    gutter.set_margin_start(space::PAGE);
    gutter.set_margin_end(space::PAGE);
    gutter.set_margin_top(space::XL);
    gutter.set_margin_bottom(crate::design::tokens::PAGE_BOTTOM);
    gutter.append(&dash);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(1400);
    clamp.set_tightening_threshold(1400);
    clamp.set_child(Some(&gutter));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));
    search.set_key_capture_widget(Some(&scroll));

    let (drop_hint, drop_label) = drop_hint_card();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&scroll));
    overlay.add_overlay(&drop_hint);

    let bin = adw::BreakpointBin::new();
    bin.set_size_request(320, 240);
    bin.set_child(Some(&overlay));
    if let Ok(cond) = adw::BreakpointCondition::parse("max-width: 860sp") {
        let bp = adw::Breakpoint::new(cond);
        let compact = space::PAGE_COMPACT.to_value();
        bp.add_setter(&gutter, "margin-start", Some(&compact));
        bp.add_setter(&gutter, "margin-end", Some(&compact));
        bp.add_setter(&gutter, "margin-top", Some(&space::L.to_value()));
        bin.add_breakpoint(bp);
    }
    // Only the last matching breakpoint applies, so this one repeats the wider one's setters.
    if let Ok(cond) = adw::BreakpointCondition::parse("max-width: 600sp") {
        let bp = adw::Breakpoint::new(cond);
        let compact = space::PAGE_COMPACT.to_value();
        bp.add_setter(&gutter, "margin-start", Some(&compact));
        bp.add_setter(&gutter, "margin-end", Some(&compact));
        bp.add_setter(&gutter, "margin-top", Some(&space::L.to_value()));
        bp.add_setter(&tools, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        bp.add_setter(&controls, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        for w in [install_btn.upcast_ref::<gtk::Widget>(), filter.root.upcast_ref(), sort.root.upcast_ref()] {
            bp.add_setter(w, "halign", Some(&gtk::Align::Start.to_value()));
        }
        bin.add_breakpoint(bp);
    }

    let page = Rc::new(Page {
        cat: Rc::clone(&cat),
        query: RefCell::default(),
        rank: RefCell::default(),
        tiles: RefCell::default(),
        filling: Cell::new(false),
        shortcuts: RefCell::default(),
        meta,
        lead,
        search: search.clone(),
        tools,
        notices,
        notice_key: RefCell::default(),
        job,
        refresh_btn: refresh_btn.clone(),
        offline,
        offline_panel,
        offline_how,
        drop_hint,
        drop_label,
        windows_panel,
        windows_meta,
        windows_list,
        windows_none,
        hero,
        pinned_box,
        hero_meta,
        hero_flow,
        recent_box,
        recent_title,
        recent_meta,
        recent_flow,
        catalog,
        count,
        filter: Rc::clone(&filter),
        _sort: Rc::clone(&sort),
        sort_note,
        body,
        status,
        status_key: RefCell::default(),
        grid: grid.clone(),
    });
    // The grid's filter and sort only read what `render` ranked.
    {
        let weak = Rc::downgrade(&page);
        grid.set_filter_func(move |c| weak.upgrade().is_none_or(|p| p.rank.borrow().contains_key(c.widget_name().as_str())));
        let weak = Rc::downgrade(&page);
        grid.set_sort_func(move |a, b| {
            let Some(p) = weak.upgrade() else { return gtk::Ordering::Equal };
            let rank = p.rank.borrow();
            let at = |c: &gtk::FlowBoxChild| rank.get(c.widget_name().as_str()).copied().unwrap_or(usize::MAX);
            at(a).cmp(&at(b)).into()
        });
    }
    {
        let weak = Rc::downgrade(&page);
        filter.connect_changed(move |i| {
            let Some(p) = weak.upgrade() else { return };
            p.cat.set_filter(i);
        });
    }
    {
        let weak = Rc::downgrade(&page);
        install_btn.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.cat.choose_apks();
            }
        });
        let weak = Rc::downgrade(&page);
        page.job.close.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.cat.dismiss_job();
            }
        });
        let weak = Rc::downgrade(&page);
        refresh_btn.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.cat.refresh();
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        search.connect_search_changed(move |s| {
            if let Some(p) = weak.upgrade() {
                *p.query.borrow_mut() = s.text().trim().to_lowercase();
                p.render();
            }
        });
        let weak = Rc::downgrade(&page);
        search.connect_activate(move |_| {
            if let Some(p) = weak.upgrade() {
                p.open_first_match();
            }
        });
        search.connect_stop_search(|s| s.set_text(""));
    }
    {
        let weak = Rc::downgrade(&page);
        sort.connect_changed(move |i| {
            if let Some(p) = weak.upgrade() {
                p.cat.set_sort(SortMode::from_index(i));
            }
        });
    }
    page.add_keys(&bin);
    {
        let weak = Rc::downgrade(&page);
        cat.changed.add(move || {
            if let Some(p) = weak.upgrade() {
                p.render();
            }
        });
    }
    add_apk_drop(&bin, &page);
    {
        let weak = Rc::downgrade(&page);
        cat.forgotten.add(move || {
            if let Some(p) = weak.upgrade() {
                p.shortcuts.borrow_mut().clear();
                p.search.set_text("");
            }
        });
        let weak = Rc::downgrade(&page);
        cat.connect_icons(move |fresh| {
            if let Some(p) = weak.upgrade() {
                p.icons_landed(fresh);
            }
        });
        let weak = Rc::downgrade(&page);
        cat.job_changed.add(move || {
            if let Some(p) = weak.upgrade() {
                p.render_job();
            }
        });
        let weak = page.job.root.downgrade();
        *cat.job_seen.borrow_mut() = Some(Box::new(move || weak.upgrade().is_some_and(|w| w.is_mapped())));
    }
    page.render();
    // No third dock pill: every action is on the page itself.
    ctx.clear_page_actions(Section::Apps);
    // The page owns its controls through its struct; keep the page alive with the widget.
    bin.connect_destroy(move |_| {
        let _ = &page;
    });
    bin.upcast()
}

impl std::ops::Deref for Page {
    type Target = Catalog;

    fn deref(&self) -> &Catalog {
        &self.cat
    }
}

impl Page {
    /// Enter in the search field: the first app shown opens in a window.
    fn open_first_match(self: &Rc<Self>) {
        let first = self.shown.borrow().first().and_then(|p| self.app(p));
        match first {
            Some(a) => self.cat.open_or_show(&a),
            None => self.ctx.toast("No app matches the search"),
        }
    }

    fn icons_landed(&self, fresh: &HashSet<String>) {
        for pkg in fresh {
            let Some(a) = self.app(pkg) else { continue };
            if let Some(t) = self.tiles.borrow().get(pkg) {
                t.real.set(false);
                self.set_icon(&t.icon, &t.real, &a, TILE_ICON);
            }
            for kind in ["pin", "recent", "window"] {
                if let Some(s) = self.shortcuts.borrow().get(&format!("{kind}:{pkg}")) {
                    s.real.set(false);
                    self.set_icon(&s.icon, &s.real, &a, s.size);
                }
            }
        }
    }

    /// Fills `holder` unless it already shows the real icon.
    fn set_icon(&self, holder: &gtk::Box, real: &Cell<bool>, app: &AppInfo, size: i32) {
        if real.get() {
            return;
        }
        let icons = self.icons.borrow();
        let tex = icons.get(&app.package).map(|(t, _)| t);
        real.set(tex.is_some());
        let symbol = self.sample_symbol(&app.package);
        fill_icon(holder, tex, size, symbol, display_name(app));
    }

    // MARK: Rendering

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let known = !self.apps.borrow().is_empty();
        self.offline.update(link);
        let page = match link {
            Link::Live => true,
            Link::Waiting => known,
            Link::Starting | Link::Unpaired | Link::Offline => false,
        };
        let searching = !self.query.borrow().is_empty();
        self.tools.set_visible(page);
        self.windows_panel.set_visible(page);
        self.catalog.set_visible(page);
        self.offline_panel.set_visible(!page && link != Link::Starting);
        self.offline_how.set_visible(!page && link != Link::Starting);
        self.lead.set_text(if page {
            "Open any app in a window of its own, right here, or on the phone. Pin the ones you reach for most."
        } else {
            "Everything installed on your phone, one click from this computer: in a window here, or on the phone's screen."
        });
        self.render_notice(known && page);
        if !page {
            self.meta.set_text(match link {
                Link::Starting => "",
                Link::Unpaired => "No phone paired",
                Link::Waiting => "Reconnecting",
                _ => "Paired · not connected",
            });
            if !self.busy.get() {
                self.job.root.set_visible(false);
            }
            self.hero.set_visible(false);
            return;
        }
        let mode = self.cat.sort.get();
        let query = self.query.borrow().clone();
        let Listing { packages: wanted, total, system, in_filter } = self.listing(&query);

        // Intro.
        let mut parts = vec![self.phone_name()];
        if total > 0 {
            parts.push(count_text(total, "app", "apps"));
        }
        if system > 0 {
            parts.push(format!("{system} from the system"));
        }
        if link == Link::Waiting {
            parts.push("reconnecting".to_owned());
        }
        self.meta.set_text(&parts.join(" · "));
        self.refresh_btn.set_sensitive(!self.loading.get());
        let count = match wanted.len() {
            _ if total == 0 => String::new(),
            n if n == in_filter => n.to_string(),
            n => format!("{n} of {in_filter}"),
        };
        self.count.set_text(&count);
        let note = match (mode, self.sizes_state.get()) {
            (SortMode::Size, SizesState::Loading) => "Measuring…",
            (SortMode::Size, SizesState::Failed) => "Sizes unavailable",
            (SortMode::Recent, _) => "Opened here, then updated",
            _ => "",
        };
        self.sort_note.set_text(note);
        self.sort_note.set_visible(!note.is_empty());

        // Pinned and recent hide while searching, so results sit right under the field.
        self.render_shortcuts(!searching);

        // The grid: nothing is touched unless the ranking changed.
        let empty = wanted.is_empty();
        if *self.shown.borrow() != wanted {
            self.rank.replace(wanted.iter().enumerate().map(|(i, p)| (p.clone(), i)).collect());
            self.shown.replace(wanted);
            self.grid.invalidate_filter();
            self.grid.invalidate_sort();
        }
        self.fill_grid();
        for (pkg, t) in self.tiles.borrow().iter() {
            self.update_tile(pkg, t);
        }

        if !empty {
            return self.body.set_visible_child_name("grid");
        }
        if !known {
            if let Some(e) = self.error.borrow().as_deref() {
                return self.show_status("dialog-warning-symbolic", "Couldn't load apps", e, Some("Try again"));
            }
            if self.loading.get() || self.loaded_for.borrow().is_none() {
                return self.show_status(sym::APPS, "Loading apps…", "Asking the phone for its launchable apps.", None);
            }
            return self.show_status(sym::APPS, "No apps", "The phone reported no launchable apps.", None);
        }
        if !searching {
            return self.show_status(sym::APPS, "Nothing in this filter", "Choose All to see every app.", None);
        }
        if self.hidden_by_filter(&query) {
            self.show_status(sym::SEARCH, "Not in this filter", "Another app on the phone matches.", Some("Search all apps"));
        } else {
            self.show_status(sym::SEARCH, "No matching apps", "Try part of the name, or of the package.", None);
        }
    }

    // MARK: Catalogue grid

    /// Makes the tiles match the app list: gone or renamed ones leave, missing ones are built in
    /// the order they show, a chunk now and the rest when idle.
    fn fill_grid(self: &Rc<Self>) {
        self.tiles.borrow_mut().retain(|pkg, t| {
            let stays = self
                .index
                .borrow()
                .get(pkg)
                .and_then(|i| self.apps.borrow().get(*i).map(|a| display_name(a) == t.name))
                .unwrap_or(false);
            if !stays {
                self.grid.remove(&t.child);
            }
            stays
        });
        if !self.filling.get() {
            self.fill_chunk();
        }
    }

    fn fill_chunk(self: &Rc<Self>) {
        let first = self.tiles.borrow().is_empty();
        let next: Vec<AppInfo> = {
            let (tiles, shown, apps, index) = (self.tiles.borrow(), self.shown.borrow(), self.apps.borrow(), self.index.borrow());
            let missing = |a: &&AppInfo| !tiles.contains_key(&a.package);
            let mut seen: HashSet<&str> = HashSet::new();
            shown
                .iter()
                .filter_map(|p| index.get(p).and_then(|i| apps.get(*i)))
                .filter(missing)
                .chain(apps.iter().filter(missing))
                .filter(|a| seen.insert(a.package.as_str()))
                .take(TILE_CHUNK)
                .cloned()
                .collect()
        };
        let more = next.len() == TILE_CHUNK;
        for (i, app) in next.iter().enumerate() {
            let t = self.new_tile(app);
            self.update_tile(&app.package, &t);
            self.grid.append(&t.child);
            // The list's first appearance glides in, one tile after the other.
            if first && i < ANIMATED_TILES {
                motion::enter(t.child.upcast_ref(), motion::stagger_delay(i / 3));
            }
            self.tiles.borrow_mut().insert(app.package.clone(), t);
        }
        self.filling.set(more);
        if more {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_full(glib::Priority::LOW, move || {
                if let Some(p) = weak.upgrade() {
                    p.fill_chunk();
                }
                glib::ControlFlow::Break
            });
        }
    }

    fn new_tile(self: &Rc<Self>, app: &AppInfo) -> Rc<Tile> {
        let v = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let icon = icon_holder(TILE_ICON);
        icon.set_margin_bottom(4);
        v.append(&icon);
        let label = gtk::Label::new(Some(display_name(app)));
        label.add_css_class("cg-apps-tile-label");
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_lines(2);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_justify(gtk::Justification::Center);
        label.set_max_width_chars(12);
        label.set_width_chars(10);
        label.set_valign(gtk::Align::Start);
        v.append(&label);
        let meta = text("", &["cg-caption", "cg-ink-muted", "cg-apps-tile-meta"]);
        meta.set_visible(false);
        meta.set_halign(gtk::Align::Center);
        v.append(&meta);
        // Running indicator: a small accent dot under the name, like a dock (pulses while
        // starting).
        let dot = gtk::DrawingArea::new();
        dot.add_css_class("cg-apps-dot");
        dot.set_content_width(6);
        dot.set_content_height(6);
        dot.set_halign(gtk::Align::Center);
        dot.set_accessible_role(gtk::AccessibleRole::Presentation);
        dot.set_draw_func(|a, cr, w, h| {
            let c = a.color();
            cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha()));
            let (w, h) = (f64::from(w), f64::from(h));
            cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        });
        dot.set_opacity(0.0);
        v.append(&dot);
        let button = self.app_button(app, &v);
        button.add_css_class("cg-apps-tile");
        let root = gtk::Overlay::new();
        root.set_child(Some(&button));
        let more = icon_btn(sym::MORE, "More for this app", false);
        more.add_css_class("nf-icon-btn");
        more.add_css_class("cg-apps-more");
        more.set_halign(gtk::Align::End);
        more.set_valign(gtk::Align::Start);
        // Reached with the menu key instead, so Tab does not stop twice on every tile.
        more.set_focusable(false);
        let (weak, pkg) = (Rc::downgrade(self), app.package.clone());
        more.connect_clicked(move |b| {
            if let Some(p) = weak.upgrade() {
                p.popup_on(b.upcast_ref(), &pkg, None);
            }
        });
        root.add_overlay(&more);
        let child = gtk::FlowBoxChild::new();
        child.set_widget_name(&app.package);
        child.set_focusable(false);
        child.set_child(Some(&root));
        let t = Tile { name: display_name(app).to_owned(), child, root, button, icon, real: Cell::new(false), meta, dot };
        self.set_icon(&t.icon, &t.real, app, TILE_ICON);
        Rc::new(t)
    }

    /// A button for one app: a click opens it, a right click or the menu key lists the rest.
    fn app_button(self: &Rc<Self>, app: &AppInfo, child: &impl IsA<gtk::Widget>) -> gtk::Button {
        let button = gtk::Button::new();
        button.set_child(Some(child));
        button.set_tooltip_text(Some(&format!("{}\n{}\nRight-click for more", display_name(app), app.package)));
        set_accessible_label(&button, &format!("Open {} in a window", display_name(app)), false);
        let (weak, pkg) = (Rc::downgrade(self), app.package.clone());
        button.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            if let Some(a) = p.app(&pkg) {
                p.cat.open_or_show(&a);
            }
        });
        let right = gtk::GestureClick::new();
        right.set_button(gdk::BUTTON_SECONDARY);
        let (weak, pkg) = (Rc::downgrade(self), app.package.clone());
        right.connect_pressed(move |g, _, x, y| {
            if let (Some(p), Some(w)) = (weak.upgrade(), g.widget()) {
                g.set_state(gtk::EventSequenceState::Claimed);
                p.popup_on(&w, &pkg, Some((x, y)));
            }
        });
        button.add_controller(right);
        let keys = gtk::ShortcutController::new();
        for t in ["Menu", "<Shift>F10"] {
            let (weak, pkg) = (Rc::downgrade(self), app.package.clone());
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(t),
                Some(gtk::CallbackAction::new(move |w, _| {
                    if let Some(p) = weak.upgrade() {
                        p.popup_on(w, &pkg, None);
                    }
                    glib::Propagation::Stop
                })),
            ));
        }
        button.add_controller(keys);
        button
    }

    /// The parts of a tile that follow the app's state.
    fn update_tile(&self, pkg: &str, t: &Tile) {
        let size = if self.cat.sort.get() == SortMode::Size {
            self.sizes.borrow().get(pkg).map(|s| human_size(s.total()))
        } else {
            None
        };
        t.meta.set_visible(size.is_some());
        t.meta.set_text(size.as_deref().unwrap_or_default());
        let (open, launching) = (self.is_open(pkg), self.is_launching(pkg));
        t.dot.set_opacity(if open || launching { 1.0 } else { 0.0 });
        // Enter in the search field opens the first one.
        let first = !self.query.borrow().is_empty() && self.rank.borrow().get(pkg) == Some(&0);
        for (w, class, on) in [
            (t.dot.upcast_ref::<gtk::Widget>(), "cg-apps-launching", launching && !open),
            (t.root.upcast_ref(), "cg-apps-first", first),
        ] {
            if on {
                w.add_css_class(class);
            } else {
                w.remove_css_class(class);
            }
        }
        t.button.update_property(&[gtk::accessible::Property::Description(match (open, launching) {
            (true, _) => "Open in a window",
            (_, true) => "Starting",
            _ => "",
        })]);
    }

    /// Replaces the grid with a message.
    fn show_status(self: &Rc<Self>, symbol: &str, title: &str, body: &str, action: Option<&str>) {
        let key = format!("{title}\n{body}\n{action:?}");
        if self.status_key.replace(key.clone()) != key {
            clear_box(&self.status);
            // Plain text: error messages are set with set_text, never as markup.
            let e = EmptyState::new(symbol, title, body, action);
            if let Some(b) = &e.action {
                let weak = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    let Some(p) = weak.upgrade() else { return };
                    if p.apps.borrow().is_empty() {
                        p.cat.refresh();
                    } else {
                        p.filter.set_selected(FILTER_ALL);
                    }
                });
            }
            self.status.append(&e.root);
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
            let again = icon_btn("refresh", "Try again", false);
            let weak = Rc::downgrade(self);
            again.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.cat.refresh();
                }
            });
            self.notices.append(&notice("error", &format!("Couldn't refresh, this is the last known list. {text}"), true, Some(&again)));
        }
        self.notices.set_visible(!text.is_empty());
    }

    /// App windows, pinned and recent apps. Widgets are kept per app and only put in place.
    fn render_shortcuts(self: &Rc<Self>, show: bool) {
        let now = now_ms();
        let open: Vec<AppInfo> =
            self.apps.borrow().iter().filter(|a| self.is_open(&a.package) || self.is_launching(&a.package)).cloned().collect();
        let pins: Vec<AppInfo> = self.pinned().iter().filter_map(|p| self.app(p)).collect();
        let opened: Vec<AppInfo> = self.recent().iter().filter_map(|(p, _)| self.app(p)).take(RECENT_SHOWN).collect();
        let was_opened = !opened.is_empty();
        let recent = if was_opened { opened } else { recently_updated(&self.apps.borrow(), RECENT_SHOWN) };

        let mut used: HashSet<String> = HashSet::new();
        let mut take = |kind: &str, a: &AppInfo| -> Rc<Shortcut> {
            let key = format!("{kind}:{}", a.package);
            let held = self.shortcuts.borrow().get(&key).filter(|s| s.name == display_name(a)).map(Rc::clone);
            let s = held.unwrap_or_else(|| {
                let s = Rc::new(match kind {
                    "pin" => self.pinned_tile(a),
                    "recent" => self.recent_tile(a),
                    _ => self.window_row(a),
                });
                self.shortcuts.borrow_mut().insert(key.clone(), Rc::clone(&s));
                s
            });
            self.set_icon(&s.icon, &s.real, a, s.size);
            used.insert(key);
            s
        };

        let running = open.iter().filter(|a| self.is_open(&a.package)).count();
        self.windows_meta.set_text(&if running == 0 { String::new() } else { format!("{running} open") });
        let rows: Vec<gtk::Widget> = open
            .iter()
            .map(|a| {
                let s = take("window", a);
                let starting = !self.is_open(&a.package);
                if let Some(c) = &s.caption {
                    c.set_text(if starting { "Starting…" } else { "Own window" });
                }
                if let Some(sp) = &s.starting {
                    sp.set_visible(starting);
                    sp.set_spinning(starting);
                }
                for b in &s.actions {
                    b.set_visible(!starting);
                }
                s.root.clone()
            })
            .collect();
        sync_children(&self.windows_list, &rows);
        self.windows_none.set_visible(rows.is_empty());

        self.hero_meta.set_text(&format!("{} of {MAX_PINNED}", pins.len()));
        let tiles: Vec<gtk::Widget> = pins
            .iter()
            .map(|a| {
                let s = take("pin", a);
                if let Some(c) = &s.caption {
                    let open = self.is_open(&a.package);
                    c.set_text(&match (open, a.is_system) {
                        (true, _) => "In a window".to_owned(),
                        (_, true) => "System app".to_owned(),
                        _ => ago_text(a.last_update_ms, now),
                    });
                    let (on, off) = if open { ("cg-accent-ink", "cg-ink-muted") } else { ("cg-ink-muted", "cg-accent-ink") };
                    c.remove_css_class(off);
                    c.add_css_class(on);
                }
                s.root.clone()
            })
            .collect();
        sync_flow(&self.hero_flow, &tiles);
        self.pinned_box.set_visible(!tiles.is_empty());
        self.recent_title.set_text(if was_opened { "Recent" } else { "Recently updated" });
        self.recent_meta.set_text(if was_opened { "Opened from this computer" } else { "On the phone" });
        let small: Vec<gtk::Widget> = recent.iter().map(|a| take("recent", a).root.clone()).collect();
        sync_flow(&self.recent_flow, &small);
        self.recent_box.set_visible(!small.is_empty());
        self.hero.set_visible(show && !(tiles.is_empty() && small.is_empty()));
        self.shortcuts.borrow_mut().retain(|k, _| used.contains(k));
    }

    fn pinned_tile(self: &Rc<Self>, app: &AppInfo) -> Shortcut {
        let v = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let icon = icon_holder(HERO_ICON);
        v.append(&icon);
        let t = gtk::Label::new(Some(display_name(app)));
        t.add_css_class("cg-row-title");
        t.add_css_class("cg-ink-strong");
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        t.set_max_width_chars(11);
        t.set_margin_top(14);
        v.append(&t);
        let c = gtk::Label::new(None);
        c.add_css_class("cg-caption");
        c.set_ellipsize(gtk::pango::EllipsizeMode::End);
        c.set_max_width_chars(13);
        c.set_margin_top(2);
        v.append(&c);
        let b = self.app_button(app, &v);
        b.add_css_class("cg-apps-hero");
        let g = GlassSurface::with_child(&b);
        g.set_radius(shape::XL);
        g.set_padding_all(0);
        g.set_interactive(true);
        g.set_size_request(HERO_TILE_W, -1);
        Shortcut {
            name: display_name(app).to_owned(),
            root: g.upcast(),
            icon,
            real: Cell::new(false),
            size: HERO_ICON,
            caption: Some(c),
            starting: None,
            actions: Vec::new(),
        }
    }

    fn recent_tile(self: &Rc<Self>, app: &AppInfo) -> Shortcut {
        let v = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let icon = icon_holder(RECENT_ICON);
        v.append(&icon);
        let label = gtk::Label::new(Some(display_name(app)));
        label.add_css_class("cg-caption");
        label.add_css_class("cg-ink-body");
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(10);
        label.set_width_chars(8);
        v.append(&label);
        let b = self.app_button(app, &v);
        b.add_css_class("cg-apps-tile");
        b.add_css_class("cg-apps-small");
        Shortcut {
            name: display_name(app).to_owned(),
            root: b.upcast(),
            icon,
            real: Cell::new(false),
            size: RECENT_ICON,
            caption: None,
            starting: None,
            actions: Vec::new(),
        }
    }

    fn window_row(self: &Rc<Self>, app: &AppInfo) -> Shortcut {
        let name = display_name(app).to_owned();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        row.add_css_class("cg-arow");
        let icon = icon_holder(ROW_ICON);
        icon.set_valign(gtk::Align::Center);
        row.append(&icon);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let meta = text("", &["cg-row-meta"]);
        meta.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&meta);
        let t = text(&name, &["cg-row-title"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&t);
        row.append(&col);
        let sp = gtk::Spinner::new();
        sp.set_valign(gtk::Align::Center);
        row.append(&sp);
        let show = icon_btn("open_in_new", &format!("Bring the {name} window to the front"), false);
        let (weak, pkg) = (Rc::downgrade(self), app.package.clone());
        show.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.cat.show_window(&pkg);
            }
        });
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        tools.set_valign(gtk::Align::Center);
        tools.append(&show);
        let close = icon_btn(sym::CLOSE, &format!("Close the {name} window"), false);
        let (weak, pkg) = (Rc::downgrade(self), app.package.clone());
        close.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.close_window(&pkg);
            }
        });
        tools.append(&close);
        row.append(&tools);
        Shortcut {
            name,
            root: row.upcast(),
            icon,
            real: Cell::new(false),
            size: ROW_ICON,
            caption: Some(meta),
            starting: Some(sp),
            actions: vec![show, close],
        }
    }

    // MARK: Menu and keys

    fn popup_on(self: &Rc<Self>, on: &gtk::Widget, package: &str, at: Option<(f64, f64)>) {
        let pop = self.menu(package);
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

    fn add_keys(self: &Rc<Self>, on: &impl IsA<gtk::Widget>) {
        let c = gtk::ShortcutController::new();
        c.set_scope(gtk::ShortcutScope::Managed);
        let key = |trigger: &str, f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            c.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::CallbackAction::new(move |_, _| match weak.upgrade().filter(|p| p.grid.is_mapped() || p.search.is_mapped()) {
                    Some(p) => {
                        f(&p);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                })),
            ));
        };
        key("<Control>f", |p| {
            p.search.grab_focus();
        });
        key("F5", |p| p.cat.refresh());
        key("<Control>r", |p| p.cat.refresh());
        on.add_controller(c);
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
        let b = menu_item(sym::INFO, "Details…");
        b.set_tooltip_text(Some("Version, storage, permissions, Force stop, Clear cache"));
        let pk2 = pk.clone();
        add(&b, Box::new(move |p| p.show_details(&pk2)));
        if is_open || shell::can_uninstall(package, app.is_system) {
            v.append(&menu_sep());
        }
        if is_open {
            let b = menu_item(sym::CLOSE, "Close window");
            let pk2 = pk.clone();
            add(&b, Box::new(move |p| p.close_window(&pk2)));
        }
        if shell::can_uninstall(package, app.is_system) {
            let b = menu_item(sym::DELETE, "Uninstall…");
            b.add_css_class("cg-apps-menu-danger");
            let (pk2, lb2) = (pk.clone(), lb.clone());
            add(&b, Box::new(move |p| p.ask_uninstall(&pk2, &lb2)));
        }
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
        fill_icon(&holder, self.icons.borrow().get(package).map(|(t, _)| t), SHEET_ICON, symbol, &name);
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
        let pill = |sym_name: &str, label: &str, kind: PillKind, f: PageAction| {
            let b = action_pill(Some(&symbol_name(sym_name)), label, kind);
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
            pill("open_in_new", "Show window", PillKind::Primary, Box::new(move |p| p.cat.show_window(&pk2)));
        } else {
            let (pk2, lb2) = (pk.clone(), lb.clone());
            pill("open_in_new", "Open in window", PillKind::Primary, Box::new(move |p| p.cat.open_window(&pk2, &lb2, Orientation::Portrait)));
            let (pk2, lb2) = (pk.clone(), lb.clone());
            pill("screen_rotation", "Landscape", PillKind::Glass, Box::new(move |p| p.cat.open_window(&pk2, &lb2, Orientation::Landscape)));
        }
        let pk2 = pk.clone();
        pill(sym::PHONE, "On phone", PillKind::Glass, Box::new(move |p| p.cat.open_on_phone(&pk2)));
        if self.pc_mode_running() {
            let pk2 = pk.clone();
            pill(sym::DESKTOP, "In PC Mode", PillKind::Glass, Box::new(move |p| p.cat.open_in_pc_mode(&pk2)));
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
            let b = action_pill(Some(&symbol_name(sym_name)), label, PillKind::Glass);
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
        manage_btn("block", "Force stop", "Stops every process of the app. Its data stays.", Box::new(move |p| p.cat.force_stop(&pk2, &lb2)));
        let (pk2, lb2) = (pk.clone(), lb.clone());
        let storage_w = storage.downgrade();
        manage_btn(
            "cleaning_services",
            "Clear cache",
            "Deletes only cached files the app can download again. Accounts, settings and data stay.",
            Box::new(move |p| {
                let storage = storage_w.clone();
                p.cat.clear_cache(&pk2, &lb2, move |_| {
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
            b.add_css_class("cg-apps-danger");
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

    fn ask_uninstall(self: &Rc<Self>, package: &str, label: &str) {
        self.cat.confirm_uninstall(package, label, |name| self.confirm_card(package, name).upcast());
    }

    /// The status panel follows the running install or uninstall.
    fn render_job(&self) {
        let job = self.cat.job.borrow().clone();
        let Some(j) = job else { return self.job.root.set_visible(false) };
        let was_visible = self.job.root.is_visible();
        self.job.show(j.state, &j.title, &j.body);
        if !was_visible && j.elapsed == 0 {
            motion::enter(self.job.root.upcast_ref::<gtk::Widget>(), Duration::ZERO);
        }
        self.job.set_elapsed(j.elapsed);
    }

    /// The app being removed, as the dialog shows it: icon, name and package.
    fn confirm_card(&self, package: &str, name: &str) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        row.add_css_class("cg-apps-confirm-app");
        let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        holder.set_size_request(ROW_ICON, ROW_ICON);
        holder.set_valign(gtk::Align::Center);
        let symbol = self.sample_symbol(package);
        fill_icon(&holder, self.icons.borrow().get(package).map(|(t, _)| t), ROW_ICON, symbol, name);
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
            p.drop_label.set_text(&format!("Drop .apk files to install them on {}", p.phone_name()));
            p.drop_hint.add_css_class("cg-apps-drop-active");
        }
        gdk::DragAction::COPY
    });
    let weak = Rc::downgrade(page);
    target.connect_leave(move |_| {
        if let Some(p) = weak.upgrade() {
            p.drop_hint.remove_css_class("cg-apps-drop-active");
        }
    });
    let weak = Rc::downgrade(page);
    target.connect_drop(move |_, value, _, _| {
        let (Some(p), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else { return false };
        p.drop_hint.remove_css_class("cg-apps-drop-active");
        p.cat.queue_apks(list.files().iter().filter_map(|f| f.path()).collect());
        true
    });
    widget.add_controller(target);
}

fn drop_hint_card() -> (gtk::Box, gtk::Label) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.add_css_class("cg-apps-drop");
    outer.set_can_target(false);
    outer.set_halign(gtk::Align::Fill);
    outer.set_valign(gtk::Align::Fill);
    let inner = gtk::Box::new(gtk::Orientation::Vertical, space::S);
    inner.set_halign(gtk::Align::Center);
    inner.set_valign(gtk::Align::Center);
    inner.set_vexpand(true);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.add_css_class("cg-accent");
    tile.set_size_request(64, 64);
    tile.set_halign(gtk::Align::Center);
    let i = symbol_icon(&install_symbol(), sym::DOWNLOAD, 30);
    tile.append(&i);
    centre_in_tile(&tile, &i);
    tile.set_halign(gtk::Align::Center);
    inner.append(&tile);
    let label = text("", &["cg-title", "cg-ink-strong"]);
    inner.append(&label);
    inner.append(&text("They install one after the other. Confirm on the phone if it asks.", &["cg-body", "cg-ink-muted"]));
    let card = GlassSurface::with_child(&inner);
    card.set_radius(shape::XXL);
    card.set_padding(32, 40, 32, 40);
    card.set_halign(gtk::Align::Center);
    card.set_valign(gtk::Align::Center);
    card.set_vexpand(true);
    outer.append(&card);
    (outer, label)
}

/// The App windows panel while nothing runs: how to open one.
fn no_windows_row() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    b.set_margin_top(10);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.add_css_class("cg-accent");
    tile.set_size_request(48, 48);
    tile.set_valign(gtk::Align::Start);
    let i = symbol_icon("open_in_new", sym::DESKTOP, 22);
    tile.append(&i);
    centre_in_tile(&tile, &i);
    b.append(&tile);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
    col.set_hexpand(true);
    col.append(&wrapped("No app windows open", &["cg-row-title", "cg-ink-strong"]));
    col.append(&wrapped(
        "Click any app. It opens here in a floating, phone-shaped window on its own virtual display, so the phone's screen stays free.",
        &["cg-body", "cg-ink-body"],
    ));
    b.append(&col);
    b
}

fn icon_holder(size: i32) -> gtk::Box {
    let holder = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    holder.add_css_class("cg-apps-icon");
    holder.set_halign(gtk::Align::Center);
    holder.set_size_request(size, size);
    holder
}

/// Makes a flow box hold exactly `want`, in order; nothing happens when it already does.
fn sync_flow(flow: &gtk::FlowBox, want: &[gtk::Widget]) {
    let held: Vec<gtk::FlowBoxChild> =
        children(flow).into_iter().filter_map(|c| c.downcast::<gtk::FlowBoxChild>().ok()).collect();
    if held.len() == want.len() && held.iter().zip(want).all(|(c, w)| c.child().as_ref() == Some(w)) {
        return;
    }
    for c in &held {
        c.set_child(None::<&gtk::Widget>);
        flow.remove(c);
    }
    for w in want {
        let c = gtk::FlowBoxChild::new();
        c.set_focusable(false);
        c.set_child(Some(w));
        flow.append(&c);
    }
}

// MARK: Details sheet helpers

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailState {
    Loading,
    Loaded,
    Unavailable(&'static str),
}

/// A titled glass card in the details sheet; returns its body.
fn sheet_card(parent: &gtk::Box, title: &str) -> gtk::Box {
    let wrap = gtk::Box::new(gtk::Orientation::Vertical, space::XS);
    let t = text(title, &["cg-section-title", "cg-ink-strong"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    t.set_halign(gtk::Align::Start);
    wrap.append(&t);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let card = GlassSurface::with_child(&body);
    card.set_variant(GlassVariant::Tinted);
    card.set_radius(shape::XL);
    card.set_padding(14, 18, 14, 18);
    wrap.append(&card);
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

// MARK: App actions: status panel

/// The status panel for Install / Uninstall: a tile (spinner, check or warning), a title, the
/// detail line, the elapsed time while running and a close button once finished.
struct JobPanel {
    root: GlassSurface,
    tile: gtk::Box,
    title: gtk::Label,
    body: gtk::Label,
    elapsed: gtk::Label,
    close: gtk::Button,
}

impl JobPanel {
    fn new() -> JobPanel {
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(14)
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("cg-icon-tile");
        tile.set_size_request(44, 44);
        tile.set_valign(gtk::Align::Start);
        row.append(&tile);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, space::XS);
        let title = text("", &["cg-row-title", "cg-ink-strong"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        title.set_hexpand(true);
        head.append(&title);
        let elapsed = text("", &["cg-mono", "cg-caption", "cg-ink-muted"]);
        elapsed.set_valign(gtk::Align::Center);
        head.append(&elapsed);
        col.append(&head);
        let body = wrapped("", &["cg-body", "cg-ink-body"]);
        col.append(&body);
        row.append(&col);
        let close = icon_btn(sym::CLOSE, "Dismiss", false);
        close.set_valign(gtk::Align::Start);
        row.append(&close);
        let root = GlassSurface::with_child(&row);
        root.set_variant(GlassVariant::Tinted);
        root.set_radius(shape::XL);
        root.set_padding(14, 14, 14, 14);
        root.set_visible(false);
        JobPanel { root, tile, title, body, elapsed, close }
    }

    fn show(&self, state: JobState, title: &str, body: &str) {
        while let Some(c) = self.tile.first_child() {
            self.tile.remove(&c);
        }
        let glyph: gtk::Widget = match state {
            JobState::Running(symbol) => crate::design::icon(symbol, 22, false),
            JobState::Done => crate::design::icon(sym::CHECK, 22, false),
            JobState::Failed => symbol_icon("error", sym::INFO, 22),
        };
        self.tile.append(&glyph);
        centre_in_tile(&self.tile, &glyph);
        self.tile.set_valign(gtk::Align::Start);
        self.tile.remove_css_class("cg-accent");
        self.tile.remove_css_class("cg-apps-job-error");
        self.tile.add_css_class(if state == JobState::Failed { "cg-apps-job-error" } else { "cg-accent" });
        self.title.set_text(title);
        self.body.set_text(body);
        self.body.set_visible(!body.is_empty());
        let running = matches!(state, JobState::Running(_));
        self.elapsed.set_visible(running);
        self.close.set_visible(!running);
        self.root.set_visible(true);
    }

    fn set_elapsed(&self, secs: u64) {
        self.elapsed.set_text(&format!("{}:{:02}", secs / 60, secs % 60));
    }
}

// MARK: Small local primitives

fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

fn flow(max_per_line: u32, col: i32, row: i32) -> gtk::FlowBox {
    let f = gtk::FlowBox::new();
    f.set_selection_mode(gtk::SelectionMode::None);
    f.set_max_children_per_line(max_per_line);
    f.set_min_children_per_line(1);
    f.set_column_spacing(col as u32);
    f.set_row_spacing(row as u32);
    f.set_valign(gtk::Align::Start);
    f.set_activate_on_single_click(false);
    f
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

/// A symbol name usable without the symbols font (names outside `sym` fall back to a known one).
fn symbol_name(name: &str) -> String {
    if crate::design::fonts::status().symbols {
        return name.to_owned();
    }
    fallback_symbol(name).to_owned()
}

fn fallback_symbol(name: &str) -> &str {
    match name {
        "open_in_new" | "screen_rotation" => sym::DESKTOP,
        "push_pin" => sym::ADD,
        "block" | "cleaning_services" | "error" => sym::INFO,
        s => s,
    }
}

/// A Material symbol by ligature name, with a known symbol as the fallback when the font is
/// missing (names outside `sym` have no Adwaita mapping).
fn symbol_icon(name: &str, fallback: &str, size: i32) -> gtk::Widget {
    if crate::design::fonts::status().symbols {
        crate::design::icon(name, size, false)
    } else {
        crate::design::icon(fallback, size, false)
    }
}

/// A popover menu row: symbol and label.
fn menu_item(symbol: &str, label: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cg-apps-menu-item");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&symbol_icon(symbol, fallback_symbol(symbol), 20));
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

/// An explanatory row for the offline intro (not interactive).
fn explain_row(symbol: &str, title: &str, body: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    row.set_margin_top(10);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.set_size_request(40, 40);
    tile.set_valign(gtk::Align::Start);
    let i = symbol_icon(symbol, fallback_symbol(symbol), 19);
    tile.append(&i);
    centre_in_tile(&tile, &i);
    row.append(&tile);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_hexpand(true);
    col.set_valign(gtk::Align::Center);
    col.append(&text(title, &["cg-row-title", "cg-ink-strong"]));
    col.append(&wrapped(body, &["cg-body", "cg-ink-muted"]));
    row.append(&col);
    row
}

/// Puts the launcher icon (or a monogram squircle) into `holder`.
fn fill_icon(holder: &gtk::Box, tex: Option<&gdk::Texture>, size: i32, symbol: Option<&str>, name: &str) {
    while let Some(c) = holder.first_child() {
        holder.remove(&c);
    }
    match tex {
        Some(t) => {
            let img = gtk::Image::from_paintable(Some(t));
            img.set_pixel_size(size);
            img.set_accessible_role(gtk::AccessibleRole::Presentation);
            holder.append(&img);
        }
        None => holder.append(&monogram(name, size, symbol)),
    }
}

/// A neutral glass squircle with the app's initial (or a symbol) in the accent ink. Real colour
/// is kept for real launcher icons from the phone only, so placeholders never dominate the page.
fn monogram(name: &str, size: i32, symbol: Option<&str>) -> gtk::Overlay {
    let o = gtk::Overlay::new();
    o.set_size_request(size, size);
    o.set_accessible_role(gtk::AccessibleRole::Presentation);
    let area = gtk::DrawingArea::new();
    area.add_css_class("cg-apps-mono-bg");
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_draw_func(move |a, cr, w, h| {
        let ink = a.color();
        let (r0, g0, b0) = (f64::from(ink.red()), f64::from(ink.green()), f64::from(ink.blue()));
        let (w, h) = (f64::from(w), f64::from(h));
        let r = w.min(h) * 0.3;
        // Clear glass body: a faint ink wash, slightly deeper at the bottom.
        rounded_path(cr, 0.5, 0.5, w - 1.0, h - 1.0, r);
        let g = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        g.add_color_stop_rgba(0.0, r0, g0, b0, 0.045);
        g.add_color_stop_rgba(1.0, r0, g0, b0, 0.10);
        let _ = cr.set_source(&g);
        let _ = cr.fill_preserve();
        // Hairline, then a top rim light.
        cr.set_source_rgba(r0, g0, b0, 0.10);
        cr.set_line_width(1.0);
        let _ = cr.stroke_preserve();
        let rim = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        rim.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.55);
        rim.add_color_stop_rgba(0.18, 1.0, 1.0, 1.0, 0.0);
        let _ = cr.set_source(&rim);
        cr.set_line_width(1.5);
        let _ = cr.stroke();
    });
    o.set_child(Some(&area));
    let glyph: gtk::Widget = match symbol {
        Some(s) => {
            let i = crate::design::icon(s, (size * 9 / 20).max(15), false);
            i.add_css_class("cg-apps-mono");
            i
        }
        None => {
            let initial: String = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".to_owned());
            let l = gtk::Label::new(Some(&initial));
            l.add_css_class("cg-apps-mono");
            let attrs = gtk::pango::AttrList::new();
            attrs.insert(gtk::pango::AttrSize::new_size_absolute(size * 2 / 5 * gtk::pango::SCALE));
            attrs.insert(gtk::pango::AttrInt::new_weight(gtk::pango::Weight::Semibold));
            l.set_attributes(Some(&attrs));
            l.upcast()
        }
    };
    glyph.set_halign(gtk::Align::Center);
    glyph.set_valign(gtk::Align::Center);
    o.add_overlay(&glyph);
    o
}

fn rounded_path(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

/// Page-local styles for the app tiles, the action popover, the details sheet and the drop
/// hint. Colours come from the design system's named colours (`@cg_*`). Motion is short and
/// eased (hover lift, press, launch pulse, drop fade); GTK drops it when animations are off.
const CSS: &str = r#"
button.cg-apps-tile {
  padding: 14px 6px 8px 6px;
  border-radius: 22px;
  background: none;
  border: none;
  box-shadow: none;
  color: @cg_ink;
  transition: background-color 180ms ease-out;
}
button.cg-apps-tile.cg-apps-small { padding: 10px 4px 8px 4px; border-radius: 18px; }
button.cg-apps-tile:hover { background-color: alpha(@cg_ink, 0.06); }
button.cg-apps-tile:active { background-color: alpha(@cg_ink, 0.10); border-radius: 18px; }
button.cg-apps-tile .cg-apps-icon,
button.cg-apps-hero .cg-apps-icon {
  transition: transform 220ms cubic-bezier(0.2, 0.9, 0.3, 1.15);
}
button.cg-apps-tile:hover .cg-apps-icon,
button.cg-apps-hero:hover .cg-apps-icon { transform: translateY(-3px); }
button.cg-apps-tile:active .cg-apps-icon,
button.cg-apps-hero:active .cg-apps-icon { transform: translateY(1px); }
.cg-apps-dot { color: @cg_lens_accent; }
@keyframes cg-apps-pulse {
  from { opacity: 0.2; }
  to { opacity: 1; }
}
.cg-apps-dot.cg-apps-launching { animation: cg-apps-pulse 650ms ease-in-out 24 alternate; }
button.cg-apps-tile:focus-visible,
button.cg-apps-hero:focus-visible {
  outline: 2px solid @cg_lens_accent;
  outline-offset: 2px;
}
.cg-apps-first > button.cg-apps-tile { background-color: @cg_accent_soft; }
button.cg-apps-more { opacity: 0; margin: 4px; transition: opacity 120ms ease-out; }
overlay:hover > button.cg-apps-more { opacity: 1; }
.cg-apps-tile-label { font-size: 13px; font-weight: 500; color: @cg_ink; }
.cg-apps-tile-meta { font-size: 11px; }
button.cg-apps-hero {
  padding: 20px 12px 16px 12px;
  border-radius: 28px;
  background: none;
  border: none;
  box-shadow: none;
  transition: background-color 180ms ease-out;
}
button.cg-apps-hero:hover { background-color: alpha(@cg_ink, 0.04); }
button.cg-apps-hero:active { background-color: alpha(@cg_ink, 0.07); }
.cg-apps-mono-bg { color: @cg_ink; }
.cg-apps-mono { color: @cg_accent_soft_ink; }
window entry.cg-apps-search, window.cg-glass-window entry.cg-apps-search,
window.cg-glass-window entry.cg-apps-search:focus-within {
  background: none;
  box-shadow: none;
  outline: none;
  border: none;
}
.cg-apps-search > text { font-size: 16px; }
.cg-glass.cg-apps-focus { outline: 2px solid @cg_lens_accent; outline-offset: 2px; border-radius: 999px; }
popover.cg-apps-menu > contents { padding: 6px; border-radius: 20px; }
button.cg-apps-menu-item {
  min-height: 40px;
  padding: 0 12px;
  border-radius: 12px;
  background: none;
  border: none;
  box-shadow: none;
  color: @cg_ink;
  font-weight: 500;
  transition: background-color 120ms ease-out;
}
button.cg-apps-menu-item:hover { background-color: alpha(@cg_ink, 0.07); }
button.cg-apps-menu-item.cg-apps-menu-primary { font-weight: 600; }
button.cg-apps-menu-item:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
separator.cg-apps-sep { margin: 4px 8px; background-color: alpha(@cg_ink, 0.08); }
button.cg-apps-menu-item.cg-apps-menu-danger { color: @cg_error; }
button.cg-apps-menu-item.cg-apps-menu-danger:hover { background-color: alpha(@cg_error, 0.10); }
button.cg-apps-danger { color: @cg_error; }
.cg-icon-tile.cg-apps-job-error { background-color: alpha(@cg_error, 0.14); color: @cg_error; }
.cg-apps-confirm-app {
  margin-top: 6px;
  padding: 12px 14px;
  border-radius: 18px;
  background-color: @cg_tile;
  box-shadow: inset 0 1px @cg_rim_soft;
  color: @cg_ink;
}
.cg-apps-badge {
  padding: 3px 10px;
  border-radius: 999px;
  background-color: alpha(@cg_ink, 0.07);
  color: @cg_ink;
}
.cg-apps-badge.cg-apps-badge-accent {
  background-color: alpha(@cg_lens_accent, 0.16);
  color: @cg_accent_soft_ink;
}
.cg-apps-drop {
  opacity: 0;
  background-color: alpha(@cg_lens_accent, 0.06);
  transition: opacity 160ms ease-out;
}
.cg-apps-drop.cg-apps-drop-active { opacity: 1; }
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
