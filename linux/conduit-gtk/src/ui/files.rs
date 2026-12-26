//! Files, laid out as in the Mac app (`FilesView.swift`): the head with the free space, Transfer
//! History and the mount; chips for Browse and seven kinds of media; the path with search and sort;
//! then the list, or tiles for pictures. New Folder and Upload float at the lower end.
//!
//! What this app has on top stands beside those: the free space opens the numbers behind it, the line
//! above the list holds the usual folders and what can be done with a selection, a right-click has the
//! rest.
//!
//! * Listings stay on screen until newer ones arrive; a folder seen before opens at once and is
//!   refreshed behind it. Only the newest load may land (`gen`).
//! * The search filters the open folder at once and asks the phone after a short pause.
//!
//! Everything that is not a widget (listings, transfers, thumbnails, the questions before a change)
//! lives in [`crate::ui::phonefs`]. File names are shown, never logged.
//!
//! `CONDUIT_DEMO=1` (the screenshot harness) shows labelled sample content and never calls the
//! phone.

use crate::design::widgets::controls::fab;
use crate::design::widgets::pixel::{self, PageHead, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::design::{self, icon::sym, tokens::PAGE_BOTTOM};
use crate::features::mount::MountStatus;
use crate::features::policy;
use crate::state::Changes;
use crate::ui::alerts::{sync_children, Link, OfflineView};
use crate::ui::phonefs::{
    ops::{popup, Hint, Transfer},
    overview::Overview,
    thumbs::*,
    *,
};
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_ffi::{FileItem, StorageInfo, TransferState};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

#[cfg(test)]
mod click_tests;
mod history;
mod look;

/// Page widths (px) below which the search takes its own row, and below which rows lose their button
/// and the bar its words.
const COMPACT_PAGE_PX: i32 = 900;
const TINY_PAGE_PX: i32 = 560;
const MARGIN: i32 = 28;
const NARROW_MARGIN: i32 = 16;
/// Typing pause before the phone is asked (as on the Mac).
const SEARCH_PAUSE: Duration = Duration::from_millis(300);
/// The floating buttons' distance from the lower edge: clear of the navigation pill.
const FLOAT_BOTTOM: i32 = PAGE_BOTTOM + 4;

fn hbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, gap)
}

fn vbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, gap)
}

/// Scrolls sideways without a bar when its content is wider than its place.
fn sideways(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let s = gtk::ScrolledWindow::new();
    s.set_vscrollbar_policy(gtk::PolicyType::Never);
    s.set_hscrollbar_policy(gtk::PolicyType::External);
    s.set_propagate_natural_width(true);
    s.set_propagate_natural_height(true);
    s.set_child(Some(child));
    s
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let s = gtk::ScrolledWindow::new();
    s.set_hscrollbar_policy(gtk::PolicyType::Never);
    s.set_vexpand(true);
    s.set_child(Some(child));
    s
}

/// Icon and word of a chip.
fn chip_content(symbol: &str, label: &str) -> (gtk::Box, gtk::Widget, gtk::Label) {
    let row = hbox(6);
    let ic = design::icon(symbol, 16, false);
    let l = gtk::Label::new(Some(label));
    row.append(&ic);
    row.append(&l);
    (row, ic, l)
}

// MARK: Wording

/// "88 GB free of 256 GB", as on the Mac.
fn free_text(s: &StorageInfo) -> String {
    format!("{} free of {}", policy::format_bytes(s.free_bytes), policy::format_bytes(s.total_bytes))
}

/// The line under a file's name: "2.4 MB · 18 Dec, 20:13", "Folder · 09:30".
fn info_line(item: &FileItem, now_ms: i64) -> String {
    let what = if item.is_dir { "Folder".to_owned() } else { policy::format_bytes(item.size) };
    match format_date(item.mtime_ms, now_ms) {
        d if d.is_empty() => what,
        d => format!("{what} · {d}"),
    }
}

fn matches_text(n: usize) -> String {
    if n == 1 { "1 match".to_owned() } else { format!("{} matches", group_digits(n)) }
}

/// How a search of the open folder stands.
struct Asked<'a> {
    query: &'a str,
    /// The whole phone, or only this folder.
    everywhere: bool,
    /// The phone was asked, or will be in a moment.
    waiting: bool,
    /// The phone's app is too old for it.
    missing: bool,
    /// What the phone found, and whether there is more.
    found: Option<(usize, bool)>,
    /// Matches in the folder on screen.
    here: usize,
}

/// What the line above the list says about a search; `None` without one.
fn search_line(a: &Asked) -> Option<String> {
    let q = a.query.trim();
    if q.is_empty() {
        return None;
    }
    let here = matches_text(a.here);
    Some(match a.found {
        Some((n, true)) => format!("Showing the first {}. Type more to narrow the search.", matches_text(n)),
        Some((n, false)) => format!("{} {}", matches_text(n), if a.everywhere { "on the phone" } else { "here and below" }),
        None if a.waiting => if a.everywhere { "Searching the phone…" } else { "Searching inside folders…" }.to_owned(),
        None if !a.everywhere => format!("{here} in this folder. Press Enter to look inside folders too."),
        None if a.missing => "Whole-phone search needs the updated Conduit phone app. Showing matches in this folder.".to_owned(),
        None if q.chars().count() < MIN_QUERY => {
            format!("Type at least {MIN_QUERY} characters to search the whole phone. Showing matches in this folder.")
        }
        None => format!("{here} in this folder"),
    })
}

/// "To this computer · 60 MB of 96 MB · 37 MB/s".
fn transfer_line(t: &Transfer) -> String {
    let mut s = if t.up { "To phone" } else { "To this computer" }.to_owned();
    for part in [&t.detail, &t.rate] {
        // "Done" is said by the mark at the end.
        if !part.is_empty() && !(t.state == TransferState::Done && part == &t.rate) {
            s.push_str(&format!(" · {part}"));
        }
    }
    s
}

// MARK: Cells

/// One recycled row or tile.
struct FileCell {
    root: gtk::Box,
    thumb: gtk::Picture,
    glyph: gtk::Box,
    shown_glyph: Cell<&'static str>,
    grid: bool,
    name: gtk::Label,
    info: gtk::Label,
    /// Where the file is, while the list is not one folder.
    place: gtk::Label,
    /// Open or Download, and the menu (rows only).
    act: PillButton,
    more: gtk::Button,
    item: RefCell<Option<FileItem>>,
    key: RefCell<Option<ThumbKey>>,
}

impl ThumbSlot for FileCell {
    fn key(&self) -> Option<ThumbKey> {
        self.key.borrow().clone()
    }

    fn set_thumb(&self, t: Option<&gdk::Texture>) {
        self.thumb.set_paintable(t);
        self.thumb.set_visible(t.is_some());
        self.glyph.set_visible(t.is_none());
    }
}

impl FileCell {
    fn new(view: View) -> Rc<FileCell> {
        let grid = view == View::Grid;
        let root = if grid { vbox(8) } else { hbox(14) };
        root.add_css_class(if grid { "fl-tile" } else { "fl-row" });
        let frame = gtk::Overlay::new();
        frame.add_css_class("fl-frame");
        frame.set_overflow(gtk::Overflow::Hidden);
        frame.set_valign(gtk::Align::Center);
        let base = vbox(0);
        base.set_size_request(40, if grid { 120 } else { 40 });
        frame.set_child(Some(&base));
        let glyph = vbox(0);
        glyph.set_halign(gtk::Align::Center);
        glyph.set_valign(gtk::Align::Center);
        frame.add_overlay(&glyph);
        let thumb = gtk::Picture::new();
        thumb.set_content_fit(gtk::ContentFit::Cover);
        thumb.set_can_shrink(true);
        frame.add_overlay(&thumb);
        root.append(&frame);

        let name = text("", &["fl-name", "fl-secret"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let info = text("", &["fl-dim", "cg-numeric"]);
        info.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let place = text("", &["fl-dim", "fl-secret"]);
        place.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        place.set_hexpand(true);
        let col = vbox(2);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        col.append(&name);
        let act = PillButton::new(sym::DOWNLOAD, "Download", Role::Surface);
        let more = pixel::round_button(sym::MORE, 17, "More");
        if grid {
            col.append(&info);
            root.append(&col);
        } else {
            let line = hbox(3);
            line.append(&info);
            line.append(&place);
            col.append(&line);
            root.append(&col);
            let end = hbox(6);
            end.append(&act.button);
            end.append(&more);
            root.append(&end);
        }
        Rc::new(FileCell {
            root,
            thumb,
            glyph,
            shown_glyph: Cell::new(""),
            grid,
            name,
            info,
            place,
            act,
            more,
            item: RefCell::new(None),
            key: RefCell::new(None),
        })
    }

    fn bind(self: &Rc<Self>, item: &FileItem, now: i64, thumbs: &Rc<Thumbs>) {
        self.name.set_text(&item.name);
        self.info.set_text(&match (self.grid, item.is_dir) {
            (false, _) => info_line(item, now),
            (true, true) => "Folder".to_owned(),
            (true, false) => policy::format_bytes(item.size),
        });
        self.place.set_text(&format!("· {}", place_trail(&policy::parent_path(&item.path))));
        let g = glyph_name(item);
        if self.shown_glyph.replace(g) != g {
            while let Some(c) = self.glyph.first_child() {
                self.glyph.remove(&c);
            }
            self.glyph.append(&design::icon(g, if self.grid { 28 } else { 20 }, item.is_dir));
            pixel::toggle_class(&self.root, "fl-folder", item.is_dir);
        }
        if item.is_dir {
            self.act.set("folder_open", "Open", Role::Surface);
        } else {
            self.act.set(sym::DOWNLOAD, "Download", Role::Surface);
        }
        set_accessible_label(&self.act.button, &format!("{} {}", if item.is_dir { "Open" } else { "Download" }, item.name), false);
        self.set_thumb(None);
        self.item.replace(Some(item.clone()));
        let key = ThumbKey::of(item, if self.grid { THUMB_TILE_PX } else { THUMB_ROW_PX });
        self.key.replace(key.clone());
        if let Some(k) = key {
            thumbs.want(k, self);
        }
    }

    fn unbind(self: &Rc<Self>, thumbs: &Rc<Thumbs>) {
        if let Some(k) = self.key.take() {
            thumbs.drop_wish(&k, self);
        }
        self.item.replace(None);
        self.thumb.set_paintable(gdk::Paintable::NONE);
    }
}

// MARK: Page

/// The free space under the title, and the numbers it opens.
struct StorageView {
    button: gtk::MenuButton,
    free: gtk::Label,
    popover: gtk::Popover,
    used: gtk::Label,
    bar: gtk::ProgressBar,
    mount: gtk::Label,
    /// A kind of media and how many files the phone has of it.
    counts: Vec<(usize, gtk::Button, gtk::Label)>,
}

/// The open Transfer History.
struct History {
    group: gtk::Box,
    empty: gtk::Box,
    scroll: gtk::ScrolledWindow,
    rows: HashMap<String, TransferRow>,
    ended: HashMap<String, gtk::Box>,
}

struct TransferRow {
    root: gtk::Box,
    name: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
    done: gtk::Widget,
    failed: gtk::Widget,
    cancel: Option<gtk::Button>,
}

struct Page {
    /// Everything that is not a widget.
    browser: Rc<Browser>,
    /// Whether the last reported link was live: a new one reloads.
    was_live: Cell<bool>,
    refocus: Cell<bool>,
    ov: Rc<Overview>,
    /// 0 = room for everything, 1 = compact, 2 = tiny (see the `_PAGE_PX` widths).
    narrow: Cell<u8>,
    cells: RefCell<HashMap<gtk::ListItem, Rc<FileCell>>>,
    /// The pause before the phone is asked.
    asking: RefCell<Option<glib::SourceId>>,
    history: RefCell<Option<History>>,

    // Widgets.
    actions: gio::SimpleActionGroup,
    root: gtk::Overlay,
    head: PageHead,
    storage: StorageView,
    moving: gtk::Button,
    mount_btn: PillButton,
    open_btn: gtk::Button,
    access: gtk::Box,
    mount_error: (gtk::Box, gtk::Label),
    stale: (gtk::Box, gtk::Label),
    chips: Vec<gtk::ToggleButton>,
    /// Everything under the chips.
    browse: gtk::Box,
    /// The way up and the trail; for a kind of media the line below them instead.
    path: gtk::Box,
    up_btn: gtk::Button,
    crumbs: gtk::Box,
    crumb_scroll: gtk::ScrolledWindow,
    crumb_key: RefCell<String>,
    search: gtk::SearchEntry,
    scope: gtk::Button,
    scope_icon: gtk::Widget,
    scope_label: gtk::Label,
    sort_btn: gtk::Button,
    sort_label: gtk::Label,
    view_btn: gtk::Button,
    line_row: gtk::Box,
    line: gtk::Label,
    busy: gtk::Spinner,
    places: gtk::Box,
    place_chips: Vec<(gtk::Button, gtk::Label)>,
    picked_actions: gtk::Box,
    rename_btn: gtk::Button,
    body: gtk::Stack,
    list: gtk::ListView,
    grid: gtk::GridView,
    status_box: gtk::Box,
    loading_text: gtk::Label,
    offline: OfflineView,
    fabs: gtk::Box,
    drop_hint: gtk::Label,
}

impl std::ops::Deref for Page {
    type Target = Rc<Browser>;

    fn deref(&self) -> &Rc<Browser> {
        &self.browser
    }
}

fn build_storage() -> StorageView {
    let face = hbox(4);
    let free = text("", &["fl-free", "cg-numeric"]);
    face.append(&free);
    face.append(&design::icon("expand_more", 16, false));
    let col = vbox(10);
    col.add_css_class("fl-storage");
    let used = text("", &["cg-row-title", "cg-numeric", "cg-ink"]);
    let bar = gtk::ProgressBar::new();
    bar.add_css_class("px-bar");
    let mount = text("", &["cg-caption", "cg-ink-muted"]);
    mount.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    mount.set_max_width_chars(34);
    mount.set_selectable(true);
    mount.set_can_focus(false);
    for w in [used.upcast_ref::<gtk::Widget>(), bar.upcast_ref(), mount.upcast_ref()] {
        col.append(w);
    }
    let list = vbox(0);
    let mut counts = Vec::new();
    for k in BREAKDOWN {
        let row = hbox(10);
        row.append(&design::icon(KINDS[k].symbol, 18, false));
        let l = text(KINDS[k].label, &["cg-label", "cg-ink"]);
        l.set_hexpand(true);
        row.append(&l);
        let n = text("", &["cg-label", "cg-numeric", "cg-ink-muted"]);
        row.append(&n);
        let b = gtk::Button::builder().child(&row).build();
        b.add_css_class("flat");
        b.set_tooltip_text(Some(&format!("Show {}", KINDS[k].label.to_lowercase())));
        list.append(&b);
        counts.push((k, b, n));
    }
    col.append(&list);
    let popover = gtk::Popover::new();
    popover.set_child(Some(&col));
    let button = gtk::MenuButton::new();
    button.add_css_class("fl-free-btn");
    button.set_child(Some(&face));
    button.set_popover(Some(&popover));
    button.set_halign(gtk::Align::Start);
    button.set_tooltip_text(Some("What is on the phone"));
    StorageView { button, free, popover, used, bar, mount, counts }
}

/// A banner whose text changes, with one button.
fn notice(symbol: &str, action: &str, symbol_of_action: &str) -> (gtk::Box, gtk::Label, gtk::Button) {
    let b = pixel::banner(symbol, "");
    let l = b.last_child().and_downcast::<gtk::Label>().unwrap_or_default();
    let again = PillButton::new(symbol_of_action, action, Role::Tonal).button;
    b.append(&again);
    b.set_visible(false);
    (b, l, again)
}

fn factory(page: &Weak<Page>, view: View) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let weak = page.clone();
    f.connect_setup(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = FileCell::new(view);
        p.dress(&cell);
        p.wire_cell(&cell, li);
        li.set_child(Some(&cell.root));
        p.cells.borrow_mut().insert(li.clone(), cell);
    });
    let weak = page.clone();
    f.connect_bind(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let Some(boxed) = li.item().and_downcast::<glib::BoxedAnyObject>() else { return };
        let cell = p.cells.borrow().get(li).map(Rc::clone);
        if let Some(cell) = cell {
            let item = boxed.borrow::<FileItem>();
            cell.bind(&item, p.now(), &p.thumbs);
            li.set_accessible_label(&item.name);
            li.set_accessible_description(&info_line(&item, p.now()));
        }
    });
    let weak = page.clone();
    f.connect_unbind(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = p.cells.borrow().get(li).map(Rc::clone);
        if let Some(cell) = cell {
            cell.unbind(&p.thumbs);
        }
    });
    let weak = page.clone();
    f.connect_teardown(move |_, obj| {
        if let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) {
            p.cells.borrow_mut().remove(li);
        }
    });
    f
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css();
    let ops = Ops::shared(ctx);
    let browser = Browser::new(&ops);
    browser.search_all.set(true);
    let (f, link) = (Rc::clone(&ops.f), Rc::clone(&ops.link));

    // ---- Head ----
    let head = PageHead::new("Files", "");
    let storage = build_storage();
    if let Some(col) = head.subtitle.parent().and_downcast::<gtk::Box>() {
        col.append(&storage.button);
    }
    let moving = gtk::Button::new();
    moving.add_css_class("px-chip");
    moving.add_css_class("fl-moving");
    moving.set_valign(gtk::Align::Center);
    moving.set_tooltip_text(Some("Show what is being copied"));
    moving.set_visible(false);
    let spin = gtk::Spinner::new();
    moving.bind_property("visible", &spin, "spinning").sync_create().build();
    let row = hbox(6);
    row.append(&spin);
    row.append(&gtk::Label::new(Some("Transferring…")));
    moving.set_child(Some(&row));
    let blur = gtk::ToggleButton::new();
    blur.add_css_class("cg-chip");
    blur.set_valign(gtk::Align::Center);
    let (row, blur_icon, _) = chip_content("visibility", "Privacy Blur");
    blur.set_child(Some(&row));
    blur.set_tooltip_text(Some("Blur thumbnails, filenames, and paths"));
    let history_btn = PillButton::new("history", "Transfer History", Role::Tonal).button;
    let mount_btn = PillButton::new("folder_shared", "Mount", Role::Tonal);
    let open_btn = PillButton::new("folder_open", "Open", Role::Tonal).button;
    let row = hbox(8);
    for w in [moving.upcast_ref::<gtk::Widget>(), blur.upcast_ref(), history_btn.upcast_ref(), mount_btn.button.upcast_ref(), open_btn.upcast_ref()] {
        row.append(w);
    }
    head.actions.append(&sideways(&row));

    // ---- Chips: Browse and the kinds of media ----
    let cats = hbox(8);
    let mut chips: Vec<gtk::ToggleButton> = Vec::new();
    for (symbol, label) in std::iter::once(("folder_open", "Browse")).chain(KINDS.iter().map(|k| (k.symbol, k.label))) {
        let b = gtk::ToggleButton::new();
        b.add_css_class("cg-chip");
        let (row, ic, _) = chip_content(symbol, label);
        b.set_child(Some(&row));
        // The kind's icon turns into a check mark, as on the Mac.
        b.connect_toggled(move |b| design::icon::set_symbol(&ic, if b.is_active() { sym::CHECK } else { symbol }));
        set_accessible_label(&b, label, false);
        if let Some(g) = chips.first() {
            b.set_group(Some(g));
        } else {
            b.set_active(true);
        }
        cats.append(&b);
        chips.push(b);
    }

    // ---- What needs attention ----
    let access = pixel::banner(
        sym::SHIELD,
        "All Files Access is off on the phone. Open Conduit on the phone and allow \"All files access\" \
         (Settings › Apps › Special app access › All files access) to browse files. On Android 15 and 16, \
         first allow restricted settings for Conduit (Settings › Apps › Conduit › ⋮).",
    );
    let again = PillButton::new("refresh", "Refresh", Role::Tonal).button;
    again.set_action_name(Some("files.refresh"));
    access.append(&again);
    access.set_visible(false);
    let (mount_error, mount_error_line, mount_again) = notice("error", "Try again", "refresh");
    let (stale, stale_line, stale_again) = notice("error", "Try again", "refresh");
    stale_again.set_action_name(Some("files.refresh"));

    // ---- The bar: where you are, and search, sort, layout, refresh ----
    let up_btn = pixel::round_button("chevron_left", 18, "Up (Backspace). Alt+Left goes back");
    up_btn.add_css_class("fl-up");
    let crumbs = hbox(4);
    crumbs.set_valign(gtk::Align::Center);
    let crumb_scroll = sideways(&crumbs);
    crumb_scroll.set_hexpand(true);
    {
        // Deep folders: the end of the trail is what matters.
        crumb_scroll.hadjustment().connect_changed(|a| {
            // Not inside the size change itself: the viewport is still using the old value.
            let a = a.clone();
            glib::idle_add_local_once(move || a.set_value(a.upper() - a.page_size()));
        });
    }
    let path = hbox(4);
    path.set_hexpand(true);
    path.append(&up_btn);
    path.append(&crumb_scroll);

    let menu_chip = |symbol: &str, tip: &str| {
        let b = gtk::Button::new();
        b.add_css_class("cg-chip");
        b.set_valign(gtk::Align::Center);
        let (row, ic, l) = chip_content(symbol, "");
        b.set_child(Some(&row));
        b.set_tooltip_text(Some(tip));
        (b, ic, l)
    };
    let (scope, scope_icon, scope_label) = menu_chip(sym::PHONE, "Where to search");
    let (sort_btn, _, sort_label) = menu_chip("swap_vert", "Sort");
    let search = gtk::SearchEntry::new();
    search.add_css_class("fl-search");
    search.set_width_chars(6);
    search.set_valign(gtk::Align::Center);
    let view_btn = pixel::round_button("grid_view", 18, "Show as tiles");
    let refresh_btn = pixel::round_button("refresh", 18, "Refresh (F5)");
    for b in [&view_btn, &refresh_btn] {
        b.add_css_class("px-head");
    }
    let tools = hbox(10);
    for w in [
        scope.upcast_ref::<gtk::Widget>(),
        search.upcast_ref(),
        sort_btn.upcast_ref(),
        view_btn.upcast_ref(),
        refresh_btn.upcast_ref(),
    ] {
        tools.append(w);
    }
    let bar = hbox(12);
    bar.append(&path);
    bar.append(&tools);

    // ---- One line that never moves the list: the search, the usual folders, the selection ----
    let line = text("", &["cg-label", "cg-numeric", "cg-ink-muted"]);
    line.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    line.set_width_chars(9);
    let busy = gtk::Spinner::new();
    busy.set_visible(false);
    let places = hbox(6);
    let mut place_chips = Vec::new();
    for (symbol, label, _) in PLACES {
        let b = gtk::Button::new();
        b.add_css_class("px-chip");
        b.add_css_class("fl-place");
        let row = hbox(5);
        row.append(&design::icon(symbol, 14, false));
        row.append(&gtk::Label::new(Some(label)));
        let n = text("", &["cg-numeric", "cg-ink-muted"]);
        row.append(&n);
        b.set_child(Some(&row));
        places.append(&b);
        place_chips.push((b, n));
    }
    let picked_actions = hbox(6);
    let act = |symbol: &str, label: &str, tip: &str, action: &str| {
        let b = gtk::Button::new();
        b.add_css_class("px-chip");
        let row = hbox(5);
        row.append(&design::icon(symbol, 14, false));
        row.append(&gtk::Label::new(Some(label)));
        b.set_child(Some(&row));
        set_accessible_label(&b, label, false);
        b.set_tooltip_text(Some(tip));
        b.set_action_name(Some(action));
        picked_actions.append(&b);
        b
    };
    act("open_in_new", "Open", "Open with this computer's app", "files.open");
    act(sym::DOWNLOAD, "Download", "One file goes where you say, more to Downloads/Conduit", "files.save");
    let rename_btn = act("edit", "Rename", "Rename (F2)", "files.rename");
    act(sym::DELETE, "Delete", "Delete from the phone (Delete)", "files.delete").add_css_class("px-warn");
    let ends = hbox(0);
    ends.append(&places);
    ends.append(&picked_actions);
    let ends = sideways(&ends);
    let gap = hbox(0);
    gap.set_hexpand(true);
    let line_row = hbox(8);
    line_row.set_size_request(-1, 28);
    line_row.set_hexpand(true);
    for w in [busy.upcast_ref::<gtk::Widget>(), line.upcast_ref(), gap.upcast_ref(), ends.upcast_ref()] {
        line_row.append(w);
    }

    // ---- The list, or tiles ----
    let selection = browser.selection.clone();
    let list = gtk::ListView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
    list.add_css_class("fl-list");
    let grid = gtk::GridView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
    grid.add_css_class("fl-grid");
    grid.set_max_columns(16);
    grid.set_min_columns(2);
    grid.set_enable_rubberband(true);
    let (list_scroll, grid_scroll) = (scrolled(&list), scrolled(&grid));
    let status_box = vbox(0);
    status_box.set_margin_bottom(PAGE_BOTTOM);
    let spinner = gtk::Spinner::new();
    spinner.set_size_request(28, 28);
    spinner.connect_map(|s| s.start());
    spinner.connect_unmap(|s| s.stop());
    let loading_text = text("", &["cg-body", "cg-ink-muted"]);
    let loading = vbox(12);
    loading.set_halign(gtk::Align::Center);
    loading.set_valign(gtk::Align::Center);
    loading.append(&spinner);
    loading.append(&loading_text);
    let body = gtk::Stack::new();
    body.set_vexpand(true);
    body.add_named(&list_scroll, Some("list"));
    body.add_named(&grid_scroll, Some("grid"));
    body.add_named(&status_box, Some("status"));
    body.add_named(&loading, Some("loading"));
    body.add_named(&vbox(0), Some("blank"));

    // ---- Page ----
    let browse = vbox(8);
    for w in [bar.upcast_ref::<gtk::Widget>(), line_row.upcast_ref(), body.upcast_ref()] {
        browse.append(w);
    }
    let offline = OfflineView::new(ctx, sym::LINK_OFF, "storage and files");
    offline.root.set_vexpand(true);
    offline.root.set_margin_bottom(PAGE_BOTTOM);
    let column = vbox(16);
    column.set_margin_top(12);
    for w in [
        head.root.upcast_ref::<gtk::Widget>(),
        sideways(&cats).upcast_ref(),
        access.upcast_ref(),
        mount_error.upcast_ref(),
        stale.upcast_ref(),
        browse.upcast_ref(),
        offline.root.upcast_ref(),
    ] {
        column.append(w);
    }
    let fabs = hbox(12);
    fabs.set_halign(gtk::Align::End);
    fabs.set_valign(gtk::Align::End);
    fabs.set_margin_bottom(FLOAT_BOTTOM);
    let mkdir_fab = fab("create_new_folder", Some("New Folder"), "New folder", true);
    mkdir_fab.add_css_class("fl-solid");
    mkdir_fab.set_tooltip_text(Some("New folder here (Ctrl+Shift+N)"));
    let upload_fab = fab("upload_file", Some("Upload"), "Upload files", false);
    upload_fab.set_tooltip_text(Some("Upload files into this folder, or drop them on the page. Right-click for a whole folder"));
    fabs.append(&mkdir_fab);
    fabs.append(&upload_fab);
    crate::ui::transfers::keep_clear_of(&fabs);
    let drop_hint = gtk::Label::new(None);
    drop_hint.add_css_class("px-drop");
    drop_hint.set_can_target(false);
    drop_hint.set_visible(false);
    for m in ["top", "start", "end", "bottom"] {
        drop_hint.set_property(&format!("margin-{m}"), 8);
    }
    let root = gtk::Overlay::new();
    root.set_child(Some(&column));
    root.add_overlay(&fabs);
    root.add_overlay(&drop_hint);

    let page = Rc::new(Page {
        browser: Rc::clone(&browser),
        was_live: Cell::new(false),
        refocus: Cell::new(false),
        ov: Overview::new(&ops),
        narrow: Cell::new(0),
        cells: RefCell::default(),
        asking: RefCell::new(None),
        history: RefCell::new(None),
        actions: gio::SimpleActionGroup::new(),
        root: root.clone(),
        head,
        storage,
        moving: moving.clone(),
        mount_btn,
        open_btn,
        access,
        mount_error: (mount_error, mount_error_line),
        stale: (stale, stale_line),
        chips,
        browse,
        path,
        up_btn: up_btn.clone(),
        crumbs,
        crumb_scroll,
        crumb_key: RefCell::default(),
        search: search.clone(),
        scope: scope.clone(),
        scope_icon,
        scope_label: scope_label.clone(),
        sort_btn: sort_btn.clone(),
        sort_label: sort_label.clone(),
        view_btn: view_btn.clone(),
        line_row,
        line,
        busy,
        places,
        place_chips,
        picked_actions,
        rename_btn,
        body: body.clone(),
        list: list.clone(),
        grid: grid.clone(),
        status_box,
        loading_text,
        offline,
        fabs: fabs.clone(),
        drop_hint,
    });
    let weak = Rc::downgrade(&page);
    list.set_factory(Some(&factory(&weak, View::List)));
    grid.set_factory(Some(&factory(&weak, View::Grid)));
    page.add_actions(&body);

    let go = |b: &gtk::Button, f: fn(&Rc<Page>)| {
        let weak = Rc::downgrade(&page);
        b.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                f(&p);
            }
        });
    };
    go(&history_btn, Page::show_history);
    go(&moving, Page::show_history);
    go(&page.mount_btn.button, Page::toggle_mount);
    go(&mount_again, Page::toggle_mount);
    go(&page.open_btn, |p| p.open_mount());
    go(&page.view_btn, |p| p.set_view(if p.view() == View::Grid { View::List } else { View::Grid }));
    go(&page.scope, |p| {
        let menu = gio::Menu::new();
        menu.append(Some("Whole Phone"), Some("files.scope::phone"));
        menu.append(Some("This Folder"), Some("files.scope::folder"));
        drop_menu(&menu, &p.scope);
    });
    go(&page.sort_btn, |p| {
        let menu = gio::Menu::new();
        let (by, down) = p.sort.get();
        for (name, sort, label) in SORTS {
            let label = if sort == by { format!("{label} ({})", if down { "↓" } else { "↑" }) } else { label.to_owned() };
            menu.append(Some(&label), Some(&format!("files.sort::{name}")));
        }
        drop_menu(&menu, &p.sort_btn);
    });
    {
        let weak = Rc::downgrade(&page);
        blur.connect_toggled(move |b| {
            design::icon::set_symbol(&blur_icon, if b.is_active() { "visibility_off" } else { "visibility" });
            if let Some(p) = weak.upgrade() {
                pixel::toggle_class(&p.root, "fl-private", b.is_active());
                crate::features::transfers::set_private(b.is_active());
            }
        });
    }
    for (i, b) in page.chips.iter().enumerate() {
        let weak = Rc::downgrade(&page);
        b.connect_toggled(move |b| {
            let Some(p) = weak.upgrade().filter(|_| b.is_active()) else { return };
            let here = p.place.borrow().clone();
            match i.checked_sub(1) {
                Some(k) if here != Place::Kind(k) => p.go(Place::Kind(k)),
                // Browse goes back to the folder last looked at.
                None if here.folder().is_none() => {
                    let last = p.back.borrow().iter().rev().find(|l| l.folder().is_some()).cloned();
                    p.go(last.unwrap_or_else(Place::root));
                }
                _ => {}
            }
        });
    }
    for ((b, _), (_, label, path)) in page.place_chips.iter().zip(PLACES) {
        b.update_property(&[gtk::accessible::Property::Label(&format!("Open {label}"))]);
        let weak = Rc::downgrade(&page);
        b.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.go(Place::Folder(path.to_owned()));
            }
        });
        page.add_folder_drop(b, move || Some(path.to_owned()));
    }
    for (k, b, _) in &page.storage.counts {
        let (weak, k) = (Rc::downgrade(&page), *k);
        b.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.storage.popover.popdown();
                p.go(Place::Kind(k));
            }
        });
    }
    for (b, name) in [
        (&up_btn, "files.up"),
        (&refresh_btn, "files.refresh"),
        (&mkdir_fab, "files.new-folder"),
        (&upload_fab, "files.upload"),
    ] {
        b.set_action_name(Some(name));
    }
    page.on_secondary(&upload_fab, |_, w, x, y| {
        let menu = gio::Menu::new();
        menu.append(Some("Upload files…"), Some("files.upload"));
        menu.append(Some("Upload a folder…"), Some("files.upload-folder"));
        popup(&menu, w, x, y);
    });
    // Beside the rows: what can be done with the folder itself.
    page.on_secondary(&body, |p, w, x, y| {
        p.selection.unselect_all();
        p.popup_menu(w, x, y);
    });
    {
        let weak = Rc::downgrade(&page);
        search.connect_search_changed(move |s| {
            if let Some(p) = weak.upgrade() {
                p.typed(&s.text());
            }
        });
        let weak = Rc::downgrade(&page);
        search.connect_activate(move |s| {
            if let Some(p) = weak.upgrade() {
                p.stop_asking();
                p.set_query(&s.text());
                p.search_phone();
            }
        });
        let weak = Rc::downgrade(&page);
        search.connect_stop_search(move |s| {
            s.set_text("");
            if let Some(p) = weak.upgrade() {
                p.focus_items();
            }
        });
        search.set_key_capture_widget(Some(&body));
    }
    let weak = Rc::downgrade(&page);
    let open = move |pos: u32| {
        if let Some(p) = weak.upgrade() {
            let item = p.shown.borrow().get(pos as usize).cloned();
            match item {
                Some(i) if i.is_dir => p.open(&i),
                // As on the Mac; "Open" is in its menu.
                Some(i) => p.save_as(&i),
                None => {}
            }
        }
    };
    let open_too = open.clone();
    list.connect_activate(move |_, pos| open(pos));
    grid.connect_activate(move |_, pos| open_too(pos));
    for scroll in [&list_scroll, &grid_scroll] {
        let weak = Rc::downgrade(&page);
        scroll.vadjustment().connect_value_changed(move |a| {
            if a.value() + 2.0 * a.page_size() > a.upper() {
                if let Some(p) = weak.upgrade() {
                    p.load_more();
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        selection.connect_selection_changed(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                p.render_line();
            }
        });
    }
    page.add_page_drop(&root);
    {
        let weak = Rc::downgrade(&page);
        browser.connect(move |ev| {
            let Some(p) = weak.upgrade() else { return };
            match ev {
                BrowserEvent::Changed => p.render(),
                BrowserEvent::Leaving => p.refocus.set(p.body.focus_child().is_some()),
                BrowserEvent::QueryCleared => {
                    p.stop_asking();
                    p.search.set_text("");
                }
            }
        });
        let weak = Rc::downgrade(&page);
        ops.connect(move |ev| {
            let Some(p) = weak.upgrade() else { return };
            match ev {
                OpsEvent::Changed => {
                    p.reload();
                    p.ov.load_storage();
                }
                OpsEvent::Jobs => p.render_transfers(),
            }
        });
        let weak = Rc::downgrade(&page);
        page.ov.connect(move || {
            if let Some(p) = weak.upgrade() {
                p.render_overview();
            }
        });
    }

    // Density, by the page's own width (a side pane can take some of the window).
    let bin = adw::BreakpointBin::new();
    bin.set_size_request(320, 320);
    bin.set_child(Some(&root));
    let set_width: Rc<dyn Fn(u8)> = {
        let weak = Rc::downgrade(&page);
        Rc::new(move |level: u8| {
            let Some(p) = weak.upgrade() else { return };
            p.narrow.set(level);
            let side = if level == 2 { NARROW_MARGIN } else { MARGIN };
            column.set_margin_start(side);
            column.set_margin_end(side);
            fabs.set_margin_end(side);
            let stacked = if level > 0 { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
            p.head.root.set_orientation(stacked);
            bar.set_orientation(stacked);
            bar.set_spacing(if level > 0 { 8 } else { 12 });
            tools.set_spacing(if level == 2 { 6 } else { 10 });
            search.set_hexpand(level > 0);
            search.set_size_request(if level > 0 { -1 } else { 220 }, -1);
            for l in [&scope_label, &sort_label] {
                l.set_visible(level < 2);
            }
            for c in p.cells.borrow().values() {
                p.dress(c);
            }
        })
    };
    set_width(0);
    for (max, level) in [(COMPACT_PAGE_PX, 1u8), (TINY_PAGE_PX, 2)] {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            f64::from(max),
            adw::LengthUnit::Px,
        ));
        let f = Rc::clone(&set_width);
        bp.connect_apply(move |_| f(level));
        let f = Rc::clone(&set_width);
        bp.connect_unapply(move |_| f(0));
        bin.add_breakpoint(bp);
    }

    // Live sources.
    let weak = Rc::downgrade(&page);
    f.mount.changed.add(move || {
        if let Some(p) = weak.upgrade() {
            p.render_mount();
        }
    });
    let weak = Rc::downgrade(&page);
    ctx.hub.subscribe(move |ev| {
        if let (crate::client::HubEvent::PhoneChanged, Some(p)) = (ev, weak.upgrade()) {
            p.forget_phone();
        }
    });
    page.was_live.set(page.link.get() == Link::Live);
    let weak = Rc::downgrade(&page);
    link.connect(move |l| {
        let Some(p) = weak.upgrade() else { return };
        if !p.was_live.replace(l == Link::Live) && l == Link::Live {
            p.refresh();
        }
        p.render();
        p.render_mount();
    });
    let weak = Rc::downgrade(&page);
    ctx.state.listen(move |_, ch| {
        let Some(p) = weak.upgrade() else { return };
        if ch.contains(Changes::CAPS) {
            p.render_mount();
        }
        // Why there is no phone can change while there is none.
        if p.offline.root.is_visible() {
            p.offline.update(p.link.get());
        }
    });
    // Only while the page is on screen, so a hidden Conduit sleeps.
    let (weak, running) = (Rc::downgrade(&page), Rc::new(Cell::new(false)));
    page.root.connect_map(move |_| {
        if running.replace(true) {
            return;
        }
        let (weak, running) = (weak.clone(), Rc::clone(&running));
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(p) = weak.upgrade().filter(|p| p.root.is_mapped()) else {
                running.set(false);
                return glib::ControlFlow::Break;
            };
            p.render_transfers();
            glib::ControlFlow::Continue
        });
    });
    if page.live() {
        page.refresh();
    }
    page.render();
    page.render_mount();
    page.render_transfers();
    {
        // For the design pictures: Transfer History over the page, and gone again.
        let weak = Rc::downgrade(&page);
        design::snapshot::scene(crate::ui::Section::Files, "history", move || {
            design::snapshot::freeze_motion();
            if let Some(p) = weak.upgrade() {
                p.show_history();
            }
        });
        let c = ctx.clone();
        design::snapshot::scene(crate::ui::Section::Files, "after-history", move || {
            if let Some(d) = c.window().and_then(|w| w.visible_dialog()) {
                d.close();
            }
        });
        for (name, file) in [("look", "photo"), ("look-text", "notes.txt"), ("look-facts", "archive")] {
            let (weak, c) = (Rc::downgrade(&page), ctx.clone());
            design::snapshot::scene(crate::ui::Section::Files, name, move || {
                if let Some(d) = c.window().and_then(|w| w.visible_dialog()) {
                    d.force_close();
                }
                let all = [demo::demo_dir("/"), demo::demo_dir("/Download")].concat();
                if let (Some(p), Some(i)) = (weak.upgrade(), all.iter().find(|i| i.name.contains(file))) {
                    look::present(&p, i);
                }
            });
        }
        let c = ctx.clone();
        design::snapshot::scene(crate::ui::Section::Files, "after-look", move || {
            if let Some(d) = c.window().and_then(|w| w.visible_dialog()) {
                d.close();
            }
        });
    }
    bin.connect_destroy(move |_| {
        let _ = &page;
    });
    bin.upcast()
}

/// The sort orders: action target, order, name.
const SORTS: [(&str, SortBy, &str); 3] =
    [("name", SortBy::Name, "Name"), ("date", SortBy::Date, "Modified"), ("size", SortBy::Size, "Size")];

/// A menu under the button it belongs to.
fn drop_menu(menu: &gio::Menu, under: &gtk::Button) {
    popup(menu, under.upcast_ref(), 0.0, f64::from(under.height()));
}

impl Page {
    // -----------------------------------------------------------------------------------------
    // Going places
    // -----------------------------------------------------------------------------------------

    /// Another phone is the active one: nothing listed here is on it.
    fn forget_phone(self: &Rc<Self>) {
        if self.demo {
            return;
        }
        self.forget();
        self.was_live.set(false);
        self.ov.forget();
        for b in &self.chips {
            b.set_visible(true);
        }
        self.render();
        self.render_overview();
        self.render_mount();
    }

    fn refresh(self: &Rc<Self>) {
        self.reload();
        self.ov.load_storage();
        self.ov.load();
    }

    // -----------------------------------------------------------------------------------------
    // Search
    // -----------------------------------------------------------------------------------------

    fn stop_asking(&self) {
        if let Some(s) = self.asking.take() {
            s.remove();
        }
    }

    /// The search field changed: the folder is filtered at once, the phone asked after a pause.
    fn typed(self: &Rc<Self>, query: &str) {
        if *self.query.borrow() == query {
            return;
        }
        self.stop_asking();
        let whole = self.search_all.get() && !self.search_missing.get() && self.live() && self.folder().is_some();
        if whole && query.trim().chars().count() >= MIN_QUERY {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local_once(SEARCH_PAUSE, move || {
                if let Some(p) = weak.upgrade() {
                    p.asking.replace(None);
                    p.search_phone();
                }
            });
            self.asking.replace(Some(id));
        }
        self.set_query(query);
        // A search takes the place of a listing on its way.
        if query.is_empty() && !self.is_current() {
            self.load();
        }
    }

    /// The whole phone, or the folder on screen only.
    fn search_in(self: &Rc<Self>, everywhere: bool) {
        if self.search_all.replace(everywhere) == everywhere {
            return;
        }
        // Asked again, the new way.
        let query = self.query.take();
        self.results.replace(None);
        self.typed(&query);
        self.render();
    }

    // -----------------------------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------------------------

    /// Whether the list mixes folders, so that each row says where its file is.
    fn mixed(&self) -> bool {
        self.place.borrow().folder().is_none() || self.results.borrow().is_some()
    }

    /// What a row shows besides its file: that depends on the page.
    fn dress(&self, cell: &FileCell) {
        cell.place.set_visible(self.mixed());
        cell.act.button.set_visible(self.narrow.get() < 2);
        if cell.grid {
            // Cards are at least 152 px wide, or two to a row where that is too much.
            cell.root.set_size_request(if self.narrow.get() < 2 { 132 } else { 104 }, -1);
        }
    }

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let known = self.loaded.borrow().is_some();
        let page = link == Link::Live || (link == Link::Waiting && known);
        self.browse.set_visible(page);
        self.offline.root.set_visible(!page);
        self.render_head(page);
        let place = self.place.borrow().clone();
        self.fabs.set_visible(page && place.folder().is_some());
        let chip = match &place {
            Place::Folder(_) => 0,
            Place::Kind(k) => k + 1,
        };
        if let Some(b) = self.chips.get(chip).filter(|b| !b.is_active()) {
            b.set_active(true);
        }
        let current = self.is_current();
        let failed = self.error.borrow().clone().filter(|_| page && self.live() && current);
        self.stale.0.set_visible(failed.is_some());
        if let Some(e) = failed {
            self.stale.1.set_text(&format!("Couldn't refresh, this is the last known list. {e}"));
        }
        if !page {
            self.offline.update(link);
            return;
        }

        self.render_crumbs(&place);
        let view = self.view();
        let results = self.results.borrow().is_some();
        self.render_bar(&place, view, results);
        for c in self.cells.borrow().values() {
            self.dress(c);
        }
        self.update_actions();

        // Only the view on screen holds the model: the other one would build cells for nothing.
        if !current && !results {
            // The old place's rows must not be clickable under the new place's name.
            let error = self.error.borrow().clone();
            match error {
                Some(e) => self.show_status("error", "Couldn't read this", &e, Some(("Retry", "files.refresh"))),
                None => self.show_loading(&place),
            }
            self.apply(Vec::new());
            return self.render_line();
        }
        let wanted = self.wanted();
        let empty = wanted.is_empty();
        self.apply(wanted);
        let model = Some(&self.selection);
        if view == View::List {
            if self.grid.model().is_some() {
                self.grid.set_model(None::<&gtk::MultiSelection>);
            }
            if self.list.model().is_none() {
                self.list.set_model(model);
            }
        } else {
            if self.list.model().is_some() {
                self.list.set_model(None::<&gtk::MultiSelection>);
            }
            if self.grid.model().is_none() {
                self.grid.set_model(model);
            }
        }
        if empty && (self.loading.get() || self.asking.borrow().is_some()) {
            self.show_loading(&place);
        } else if empty {
            self.show_empty(&place, results);
        } else {
            self.body.set_visible_child_name(if view == View::List { "list" } else { "grid" });
            self.settle_focus();
        }
        self.render_line();
    }

    /// The search, sort and layout controls beside the path.
    fn render_bar(&self, place: &Place, view: View, results: bool) {
        let in_folder = place.folder().is_some();
        let everywhere = self.search_all.get();
        self.crumb_scroll.set_visible(in_folder);
        self.up_btn.set_visible(in_folder);
        // Media have no path: their line stands in its place.
        let home = if in_folder { &self.browse } else { &self.path };
        if self.line_row.parent().as_ref() != Some(home.upcast_ref()) {
            if let Some(old) = self.line_row.parent().and_downcast::<gtk::Box>() {
                old.remove(&self.line_row);
            }
            home.append(&self.line_row);
            if in_folder {
                home.reorder_child_after(&self.line_row, home.first_child().as_ref());
            }
            self.browse.set_spacing(if in_folder { 8 } else { 14 });
        }
        self.scope.set_visible(in_folder);
        design::icon::set_symbol(&self.scope_icon, if everywhere { sym::PHONE } else { sym::FILES });
        self.scope_label.set_text(if everywhere { "Whole Phone" } else { "This Folder" });
        self.search.set_placeholder_text(Some(match place {
            Place::Folder(_) if everywhere => "Search phone…",
            Place::Folder(_) => "Search files…",
            Place::Kind(k) => search_hint(*k),
        }));
        let (by, down) = self.sort.get();
        let name = SORTS.iter().find(|s| s.1 == by).map_or("", |s| s.2);
        // The phone's own order can't be changed.
        self.sort_btn.set_visible(in_folder && !results);
        self.sort_label.set_text(name);
        let sorted = format!("Sorted by {}, {}", name.to_lowercase(), if down { "descending" } else { "ascending" });
        self.sort_btn.set_tooltip_text(Some(&sorted));
        set_accessible_label(&self.sort_btn, &sorted, false);
        let (symbol, tip) = if view == View::Grid { ("view_list", "Show as a list") } else { ("grid_view", "Show as tiles") };
        if let Some(ic) = self.view_btn.child() {
            design::icon::set_symbol(&ic, symbol);
        }
        set_accessible_label(&self.view_btn, tip, true);
    }

    /// A spinner and what is awaited, once it takes a while.
    fn show_loading(&self, place: &Place) {
        let searching = !self.query.borrow().trim().is_empty();
        self.loading_text.set_text(match place {
            Place::Kind(_) => "Loading media…",
            Place::Folder(_) if searching && self.search_all.get() => "Searching the phone…",
            Place::Folder(_) if searching => "Searching inside folders…",
            Place::Folder(_) => "Loading folder…",
        });
        self.body.set_visible_child_name(if self.slow.get() { "loading" } else { "blank" });
    }

    fn show_empty(&self, place: &Place, results: bool) {
        let searching = !self.query.borrow().trim().is_empty();
        match place {
            Place::Folder(_) if results => {
                self.show_status("search_off", "No Matching Files", "Nothing on the phone matches. Try a different search.", None);
            }
            Place::Folder(_) if searching => self.show_status(
                "search_off",
                "Not in this folder",
                "The phone can also look inside every folder below this one.",
                Some(("Search inside folders", "files.search")),
            ),
            Place::Folder(_) => {
                self.show_status("folder", "Empty Folder", "Drop files anywhere here or tap Upload to send files to your phone.", None);
            }
            Place::Kind(_) if searching => {
                self.show_status("search_off", "No Matching Files", "Try a different search query.", None);
            }
            Place::Kind(k) => self.show_status(KINDS[*k].symbol, "No Media Found", "No items in this category.", None),
        }
    }

    fn show_status(&self, symbol: &str, title: &str, message: &str, action: Option<(&str, &str)>) {
        while let Some(c) = self.status_box.first_child() {
            self.status_box.remove(&c);
        }
        let e = pixel::empty(symbol, title, message);
        if let Some((label, name)) = action {
            let b = PillButton::new("", label, Role::Tonal).button;
            b.set_halign(gtk::Align::Center);
            b.set_action_name(Some(name));
            e.append(&b);
        }
        self.status_box.append(&e);
        self.body.set_visible_child_name("status");
    }

    /// Selects the folder just left, and keeps keyboard focus in the list across a navigation.
    fn settle_focus(self: &Rc<Self>) {
        let wanted = self.reveal.borrow().clone();
        let pos = wanted.as_ref().and_then(|w| self.shown.borrow().iter().position(|i| i.path == *w));
        if pos.is_none() && self.loading.get() {
            return; // it may be on a later page
        }
        self.reveal.replace(None);
        let refocus = self.refocus.replace(false);
        if pos.is_none() && !refocus {
            return;
        }
        let at = pos.unwrap_or(0) as u32;
        let mut flags = gtk::ListScrollFlags::NONE;
        if pos.is_some() {
            flags |= gtk::ListScrollFlags::SELECT;
        }
        if refocus {
            flags |= gtk::ListScrollFlags::FOCUS;
        }
        let weak = Rc::downgrade(self);
        // After the view has laid out its new rows.
        glib::idle_add_local_once(move || {
            let Some(p) = weak.upgrade().filter(|p| at < p.store.n_items()) else { return };
            match p.view() {
                View::List => p.list.scroll_to(at, flags, None),
                _ => p.grid.scroll_to(at, flags, None),
            }
        });
    }

    fn focus_items(&self) {
        match self.view() {
            View::List => self.list.grab_focus(),
            _ => self.grid.grab_focus(),
        };
    }

    fn render_crumbs(self: &Rc<Self>, place: &Place) {
        let Some(path) = place.folder() else { return };
        let phone = if self.demo { design::demo::DEVICE_NAME.to_owned() } else { self.ctx.state.with(|d| d.phone_name()) };
        let trail = policy::breadcrumbs(path, &phone);
        let key = format!("{trail:?}");
        if *self.crumb_key.borrow() == key {
            return;
        }
        self.crumb_key.replace(key);
        while let Some(c) = self.crumbs.first_child() {
            self.crumbs.remove(&c);
        }
        let last = trail.len().saturating_sub(1);
        for (i, (label, path)) in trail.into_iter().enumerate() {
            if i > 0 {
                let sep = design::icon("chevron_right", 14, false);
                sep.add_css_class("cg-ink-faint");
                self.crumbs.append(&sep);
            }
            let b = gtk::Button::with_label(&label);
            b.add_css_class("cg-chip");
            b.add_css_class("fl-crumb");
            pixel::toggle_class(&b, "cg-chip-accent", i == last);
            if let Some(l) = b.child().filter(|_| i > 0) {
                l.add_css_class("fl-secret");
            }
            let (weak, to) = (Rc::downgrade(self), path.clone());
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.go(Place::Folder(to.clone()));
                }
            });
            self.add_folder_drop(&b, move || Some(path.clone()));
            self.crumbs.append(&b);
        }
    }

    /// The line above the list: the selection, else the search, else how much is here.
    fn render_line(&self) {
        let picked = self.selected();
        let n = self.shown.borrow().len();
        let folder = self.folder();
        let query = self.query.borrow().clone();
        let found = self.results.borrow().as_ref().map(|(r, more)| (r.len(), *more));
        let searched = folder.is_some().then(|| {
            search_line(&Asked {
                query: &query,
                everywhere: self.search_all.get(),
                waiting: self.loading.get() || self.asking.borrow().is_some(),
                missing: self.search_missing.get(),
                found,
                here: n,
            })
        });
        let text = if !picked.is_empty() {
            selection_text(&picked)
        } else if self.link.get() == Link::Waiting {
            "Reconnecting to the phone…".to_owned()
        } else if let Some(s) = searched.flatten() {
            s
        } else {
            match if folder.is_none() { self.total.get().max(n) } else { n } {
                0 => String::new(),
                n => items_text(n),
            }
        };
        self.line.set_text(&text);
        // A single selected file is named.
        pixel::toggle_class(&self.line, "fl-secret", picked.len() == 1);
        self.picked_actions.set_visible(!picked.is_empty());
        self.rename_btn.set_visible(picked.len() == 1);
        self.places.set_visible(picked.is_empty() && query.trim().is_empty() && folder.as_deref() == Some("/"));
        let busy = (self.loading.get() && self.slow.get() && n > 0) || self.more.get();
        self.busy.set_visible(busy);
        self.busy.set_spinning(busy);
        self.update_actions();
    }

    /// The numbers behind the free space, and those of the chips.
    fn render_overview(self: &Rc<Self>) {
        let counts = self.ov.counts.get();
        for (k, _, l) in &self.storage.counts {
            l.set_text(&counts[*k].map(|n| group_digits(n as usize)).unwrap_or_default());
        }
        for (k, n) in counts.into_iter().enumerate() {
            let Some(b) = self.chips.get(k + 1) else { continue };
            b.set_tooltip_text(n.map(|n| items_text(n as usize)).as_deref());
            // WhatsApp media only exists on some phones.
            if k == WHATSAPP {
                b.set_visible(n != Some(0) || b.is_active());
            }
        }
        for (((b, l), n), (_, _, path)) in self.place_chips.iter().zip(self.ov.places.borrow().iter()).zip(PLACES) {
            // Not every phone has them all.
            b.set_visible(*n != Some(None));
            let count = n.map(|n| format!(" · {}", place_count_text(n))).unwrap_or_default();
            b.set_tooltip_text(Some(&format!("Open {}{count}", place_trail(path))));
            l.set_text(&match n {
                Some(Some((n, more))) => format!("{}{}", group_digits(*n), if *more { "+" } else { "" }),
                _ => String::new(),
            });
        }
        self.render_head(self.browse.is_visible());
    }

    /// The free space under the title, or why it isn't there.
    fn render_head(&self, page: bool) {
        let s = &self.storage;
        let storage = (*self.ov.storage.borrow()).filter(|_| page);
        self.access.set_visible(storage.as_ref().is_some_and(|s| !s.all_files_access));
        s.button.set_visible(storage.is_some());
        self.head.subtitle.set_visible(storage.is_none());
        let Some(i) = storage else {
            self.head.subtitle.set_text(match (page, self.ov.storage_failed.get(), self.link.get()) {
                (true, true, _) => "The phone didn't report its storage size. Refresh to try again.",
                (true, false, _) => "Loading storage…",
                (false, _, Link::Starting) => "",
                _ => "Connect your phone to browse storage",
            });
            return;
        };
        s.free.set_text(&free_text(&i));
        s.used.set_text(&format!("{} used of {}", policy::format_bytes(i.used_bytes), policy::format_bytes(i.total_bytes)));
        let part = if i.total_bytes > 0 { i.used_bytes as f64 / i.total_bytes as f64 } else { 0.0 };
        s.bar.set_fraction(part.clamp(0.0, 1.0));
        pixel::toggle_class(&s.bar, "px-full", part > 0.9);
    }

    fn render_mount(&self) {
        let live = self.live();
        let fuse_missing = self.ctx.state.with(|d| d.caps.as_ref().is_some_and(|c| !c.fuse));
        let (status, at, error) = if self.demo {
            (MountStatus::Mounted("~/Phone".into()), Some("~/Phone".to_owned()), None)
        } else {
            let m = &self.f.mount;
            let home = std::env::var("HOME").ok();
            (m.status(), m.mountpoint().map(|p| tilde(&p.to_string_lossy(), home.as_deref())), m.error())
        };
        let (symbol, label, role, on) = match status {
            MountStatus::Unmounted => ("folder_shared", "Mount", Role::Tonal, live && !fuse_missing),
            MountStatus::Mounting => ("folder_shared", "Mounting…", Role::Tonal, false),
            MountStatus::Mounted(_) => ("eject", "Eject", Role::Primary, true),
            MountStatus::Unmounting => ("eject", "Ejecting…", Role::Primary, false),
        };
        self.mount_btn.set(symbol, label, role);
        self.mount_btn.button.set_sensitive(on);
        let state = match (&at, fuse_missing, live) {
            (Some(at), _, _) => format!("Mounted at {at}"),
            (None, true, _) => "FUSE isn't available: install the fuse3 package to mount the phone.".to_owned(),
            (None, false, true) => "Mount the phone to open, edit and save its files from any app on this computer.".to_owned(),
            (None, false, false) => "Mounting needs a connected phone.".to_owned(),
        };
        self.mount_btn.button.set_tooltip_text(Some(&state));
        self.storage.mount.set_text(if at.is_some() { &state } else { "Not mounted in the file manager" });
        self.open_btn.set_visible(at.is_some());
        self.open_btn.set_tooltip_text(at.map(|at| format!("Open {at} in the file manager")).as_deref());
        self.mount_error.0.set_visible(error.is_some());
        self.mount_error.1.set_text(&error.map(|e| format!("Couldn't mount the phone: {e}")).unwrap_or_default());
    }

    fn toggle_mount(self: &Rc<Self>) {
        if self.demo {
            return self.sample_toast();
        }
        match self.f.mount.status() {
            MountStatus::Unmounted => self.f.mount.mount(),
            MountStatus::Mounted(_) => self.f.mount.unmount_by_user(),
            _ => {}
        }
    }

    // -----------------------------------------------------------------------------------------
    // Transfers
    // -----------------------------------------------------------------------------------------

    fn show_history(self: &Rc<Self>) {
        if self.history.borrow().is_some() {
            return;
        }
        let head = hbox(8);
        let title = text("Transfer History", &["cg-title", "cg-ink"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        title.set_hexpand(true);
        head.append(&title);
        let again = PillButton::new("refresh", "Refresh", Role::Tonal).button;
        let weak = Rc::downgrade(self);
        again.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.render_transfers();
            }
        });
        head.append(&again);
        let done = PillButton::new("", "Done", Role::Primary).button;
        head.append(&done);
        let group = pixel::group();
        let scroll = scrolled(&group);
        let empty = pixel::empty("sync_alt", "No Transfers Yet", "Uploads and downloads during this session appear here.");
        let col = vbox(16);
        col.add_css_class("fl-history");
        pixel::toggle_class(&col, "fl-private", self.root.has_css_class("fl-private"));
        for w in [head.upcast_ref::<gtk::Widget>(), scroll.upcast_ref(), empty.upcast_ref()] {
            col.append(w);
        }
        let dialog = adw::Dialog::new();
        dialog.set_title("Transfer History");
        dialog.set_content_width(540);
        dialog.set_content_height(420);
        dialog.set_child(Some(&col));
        dialog.set_default_widget(Some(&done));
        let d = dialog.downgrade();
        done.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
        let weak = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            if let Some(p) = weak.upgrade() {
                p.history.take();
            }
        });
        self.history.replace(Some(History { group, empty, scroll, rows: HashMap::new(), ended: HashMap::new() }));
        self.render_transfers();
        dialog.present(Some(&self.root));
    }

    fn render_transfers(self: &Rc<Self>) {
        let list = self.transfer_list();
        self.moving.set_visible(list.iter().any(|t| t.state == TransferState::Running));
        let mut history = self.history.borrow_mut();
        let Some(h) = history.as_mut() else { return };
        let mut want: Vec<gtk::Widget> = Vec::new();
        let mut used: HashSet<String> = HashSet::new();
        let ended = self.transfer_history();
        for t in history::still_moving(list, &ended) {
            let r = h.rows.entry(t.key.clone()).or_insert_with(|| TransferRow::new(&t));
            r.show(&t);
            want.push(r.root.clone().upcast());
            used.insert(t.key);
        }
        h.rows.retain(|k, _| used.contains(k));
        used.clear();
        for i in &ended {
            let key = history::key(i);
            if !used.insert(key.clone()) {
                continue;
            }
            let row = h.ended.entry(key).or_insert_with(|| {
                let weak = Rc::downgrade(self);
                history::row(i, move |path| {
                    if let Some(p) = weak.upgrade() {
                        p.reveal_local(path);
                    }
                })
            });
            want.push(row.clone().upcast());
        }
        h.ended.retain(|k, _| used.contains(k));
        sync_children(&h.group, &want);
        pixel::mark_ends(&h.group);
        h.scroll.set_visible(!want.is_empty());
        h.empty.set_visible(want.is_empty());
    }

    /// Shows a downloaded file in the file manager, or says that it is not there any more.
    fn reveal_local(&self, path: std::path::PathBuf) {
        if self.demo {
            return self.sample_toast();
        }
        let (at, f, ctx) = (path.clone(), Rc::clone(&self.f), self.ctx.clone());
        self.ctx.hub.spawn_blocking(
            move || at.exists(),
            move |there| {
                if there {
                    f.handoff.open_local(&path, true);
                } else {
                    ctx.toast("This file was moved or deleted");
                }
            },
        );
    }

    // -----------------------------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------------------------

    /// Download, as on the Mac: one file goes where the dialog says, several and whole folders to Downloads/Conduit.
    fn save(self: &Rc<Self>, items: Vec<FileItem>) {
        match items.as_slice() {
            [one] if !one.is_dir => self.save_as(one),
            _ => self.download(items),
        }
    }

    fn add_actions(self: &Rc<Self>, body: &gtk::Stack) {
        type Act = fn(&Rc<Page>);
        let all: [(&str, Act); 16] = [
            ("open", |p| {
                let picked = p.selected();
                match picked.as_slice() {
                    [one] => p.open(one),
                    many if many.iter().all(|i| !i.is_dir) && many.len() <= 10 => many.iter().for_each(|i| p.open(i)),
                    _ => p.ctx.toast("Open up to 10 files, or one folder, at a time"),
                }
            }),
            ("look", |p| {
                if let [one] = p.selected().as_slice() {
                    look::present(p, one);
                }
            }),
            ("save", |p| p.save(p.selected())),
            ("download", |p| p.download(p.selected())),
            ("rename", |p| {
                if let [one] = p.selected().as_slice() {
                    p.ask_rename(one);
                }
            }),
            ("delete", |p| p.ask_delete(p.selected())),
            ("locate", |p| {
                if let [one] = p.selected().as_slice() {
                    p.locate(one);
                }
            }),
            ("new-folder", Page::new_folder),
            ("upload", |p| p.pick_upload(false)),
            ("upload-folder", |p| p.pick_upload(true)),
            ("search", |p| p.search_phone()),
            ("refresh", |p| p.refresh()),
            ("back", |p| p.travel(true)),
            ("forward", |p| p.travel(false)),
            ("up", |p| p.up()),
            ("find", |p| {
                p.search.grab_focus();
            }),
        ];
        for (name, f) in all {
            let a = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            });
            self.actions.add_action(&a);
        }
        type Pick = fn(&Rc<Page>, &str);
        let picks: [(&str, &str, Pick); 2] = [
            ("scope", "phone", |p, to| p.search_in(to == "phone")),
            ("sort", "name", |p, to| {
                if let Some((_, by, _)) = SORTS.iter().find(|s| s.0 == to) {
                    p.sort_by(*by);
                }
            }),
        ];
        for (name, first, f) in picks {
            let a = gio::SimpleAction::new_stateful(name, Some(glib::VariantTy::STRING), &first.to_variant());
            let weak = Rc::downgrade(self);
            a.connect_activate(move |a, to| {
                let (Some(p), Some(to)) = (weak.upgrade(), to) else { return };
                a.set_state(to);
                f(&p, to.str().unwrap_or_default());
            });
            self.actions.add_action(&a);
        }
        self.root.insert_action_group("files", Some(&self.actions));
        let find = self.actions.clone();
        crate::ui::page_keys::on_search(crate::ui::Section::Files, move || find.activate_action("find", None));
        let again = self.actions.clone();
        crate::ui::page_keys::on_refresh(crate::ui::Section::Files, move || again.activate_action("refresh", None));

        let keys = |w: &gtk::Widget, scope: gtk::ShortcutScope, map: &[(&str, &'static str)]| {
            let c = gtk::ShortcutController::new();
            c.set_scope(scope);
            for (trigger, action) in map {
                let (group, action, outer) = (self.actions.clone(), *action, self.root.downgrade());
                c.add_shortcut(gtk::Shortcut::new(
                    gtk::ShortcutTrigger::parse_string(trigger),
                    Some(gtk::CallbackAction::new(move |_, _| {
                        if !outer.upgrade().is_some_and(|o| o.is_mapped()) || !group.is_action_enabled(action) {
                            return glib::Propagation::Proceed;
                        }
                        group.activate_action(action, None);
                        glib::Propagation::Stop
                    })),
                ));
            }
            w.add_controller(c);
        };
        // Anywhere on the page; the second set only where a text field is not being edited.
        keys(
            self.root.upcast_ref(),
            gtk::ShortcutScope::Managed,
            &[
                ("F5", "refresh"),
                ("<Alt>Left", "back"),
                ("<Alt>Right", "forward"),
                ("<Alt>Up", "up"),
                ("<Control><Shift>n", "new-folder"),
            ],
        );
        keys(
            body.upcast_ref(),
            gtk::ShortcutScope::Local,
            &[("Delete", "delete"), ("F2", "rename"), ("BackSpace", "up"), ("<Control>s", "save")],
        );
        // Space looks into the selected file, before the list takes it as a click: only from a row or a tile, so
        // that a button in one, and everything else that can have the keyboard, keeps its own.
        let c = gtk::EventControllerKey::new();
        c.set_propagation_phase(gtk::PropagationPhase::Capture);
        let actions = self.actions.clone();
        c.connect_key_pressed(move |c, key, _, state| {
            let focus = c.widget().and_then(|w| w.root()).and_then(|r| r.focus());
            let on_item = focus.is_some_and(|f| [Some(f.clone()), f.parent()].iter().flatten().any(|w| w.is::<gtk::ListView>() || w.is::<gtk::GridView>()));
            if key != gdk::Key::space || !look::plain(state) || !on_item || !actions.is_action_enabled("look") {
                return glib::Propagation::Proceed;
            }
            actions.activate_action("look", None);
            glib::Propagation::Stop
        });
        body.add_controller(c);
        // The menu key opens the menu of the selection, or of the folder.
        let c = gtk::ShortcutController::new();
        for t in ["Menu", "<Shift>F10"] {
            let weak = Rc::downgrade(self);
            c.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(t),
                Some(gtk::CallbackAction::new(move |w, _| {
                    let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
                    let focus = w.root().and_then(|r| r.focus());
                    let at = focus.and_then(|f| f.compute_bounds(w)).map(|b| (b.x() + 60.0, b.y() + b.height() / 2.0)).unwrap_or((60.0, 60.0));
                    p.popup_menu(w, f64::from(at.0), f64::from(at.1));
                    glib::Propagation::Stop
                })),
            ));
        }
        body.add_controller(c);
    }

    fn update_actions(&self) {
        let picked = self.selected();
        let free = |i: &FileItem| !policy::is_protected_root(&i.path);
        let folder = self.folder();
        for (name, on) in [
            ("open", !picked.is_empty()),
            ("look", matches!(picked.as_slice(), [i] if !i.is_dir)),
            ("download", !picked.is_empty()),
            ("save", !picked.is_empty()),
            ("rename", matches!(picked.as_slice(), [i] if free(i))),
            ("delete", !picked.is_empty() && picked.iter().all(free)),
            ("locate", picked.len() == 1 && self.mixed()),
            ("new-folder", folder.is_some()),
            ("upload", folder.is_some()),
            ("upload-folder", folder.is_some()),
            ("back", !self.back.borrow().is_empty()),
            ("forward", !self.forward.borrow().is_empty()),
            ("up", folder.as_deref().is_some_and(|f| f != "/")),
        ] {
            if let Some(a) = self.actions.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(on);
            }
        }
    }

    fn popup_menu(&self, on: &gtk::Widget, x: f64, y: f64) {
        let picked = self.selected();
        let menu = gio::Menu::new();
        let section = |items: &[(&str, &str)]| {
            let s = gio::Menu::new();
            for (label, action) in items {
                s.append(Some(label), Some(&format!("files.{action}")));
            }
            menu.append_section(None, &s);
        };
        if !picked.is_empty() {
            let mut s = vec![("Open", "open"), ("Download", "save")];
            if matches!(picked.as_slice(), [i] if !i.is_dir) {
                s.insert(1, ("Quick Look", "look"));
                s.push(("Download to Downloads/Conduit", "download"));
            }
            if self.mixed() {
                s.push(("Show in Folder", "locate"));
            }
            section(&s);
            let mut s = vec![("Delete…", "delete")];
            if picked.len() == 1 {
                s.insert(0, ("Rename…", "rename"));
            }
            section(&s);
        } else {
            if self.folder().is_some() {
                section(&[("New folder…", "new-folder"), ("Upload files…", "upload"), ("Upload a folder…", "upload-folder")]);
            }
            section(&[("Back", "back"), ("Forward", "forward"), ("Refresh", "refresh")]);
        }
        popup(&menu, on, x, y);
    }

    /// A right-click on `w`, unless something inside it took it.
    fn on_secondary(self: &Rc<Self>, w: &impl IsA<gtk::Widget>, f: impl Fn(&Rc<Page>, &gtk::Widget, f64, f64) + 'static) {
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |g, _, x, y| {
            let (Some(p), Some(w)) = (weak.upgrade(), g.widget()) else { return };
            g.set_state(gtk::EventSequenceState::Claimed);
            f(&p, &w, x, y);
        });
        w.add_controller(click);
    }

    /// The buttons, the menu, drag out and drop on folders for one recycled cell.
    fn wire_cell(self: &Rc<Self>, cell: &Rc<FileCell>, li: &gtk::ListItem) {
        let item = li.downgrade();
        self.on_secondary(&cell.root, move |p, w, x, y| {
            let Some(li) = item.upgrade() else { return };
            // The menu speaks about the selection; a click outside it moves the selection here.
            if !p.selection.is_selected(li.position()) {
                p.selection.select_item(li.position(), true);
            }
            p.popup_menu(w, x, y);
        });
        let (weak, item) = (Rc::downgrade(self), li.downgrade());
        cell.more.connect_clicked(move |b| {
            let (Some(p), Some(li)) = (weak.upgrade(), item.upgrade()) else { return };
            p.selection.select_item(li.position(), true);
            p.popup_menu(b.upcast_ref(), 0.0, f64::from(b.height()));
        });
        let (weak, c) = (Rc::downgrade(self), Rc::downgrade(cell));
        cell.act.button.connect_clicked(move |_| {
            let (Some(p), Some(c)) = (weak.upgrade(), c.upgrade()) else { return };
            let item = c.item.borrow().clone();
            match item {
                Some(i) if i.is_dir => p.open(&i),
                Some(i) => p.save(vec![i]),
                None => {}
            }
        });

        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::COPY);
        let (weak, c, item) = (Rc::downgrade(self), Rc::downgrade(cell), li.downgrade());
        drag.connect_prepare(move |_, _, _| {
            let (p, c, li) = (weak.upgrade()?, c.upgrade()?, item.upgrade()?);
            if p.demo || !p.live() {
                return None;
            }
            let items = if p.selection.is_selected(li.position()) { p.selected() } else { vec![c.item.borrow().clone()?] };
            p.drag_content(items)
        });
        let c = Rc::downgrade(cell);
        drag.connect_drag_begin(move |src, _| {
            if let Some(c) = c.upgrade() {
                src.set_icon(c.thumb.paintable().filter(|p| p.intrinsic_width() <= 96).as_ref(), 0, 0);
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                p.dragging.replace(None);
            }
        });
        cell.root.add_controller(drag);
        let c = Rc::downgrade(cell);
        self.add_folder_drop(&cell.root, move || {
            let c = c.upgrade()?;
            let i = c.item.borrow();
            i.as_ref().filter(|i| i.is_dir).map(|i| i.path.clone())
        });
    }

    /// Lets `widget` take files into the folder `dest` names: phone files move, others upload.
    fn add_folder_drop(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>, dest: impl Fn() -> Option<String> + 'static) {
        self.add_drop(widget, dest, true, self.drop_line());
    }

    /// Files dropped anywhere else on the page are uploaded into the folder on screen.
    fn add_page_drop(self: &Rc<Self>, widget: &gtk::Overlay) {
        let weak = Rc::downgrade(self);
        self.add_drop(widget, move || weak.upgrade()?.folder(), false, self.drop_line());
    }

    /// Says over the whole page what a drop will do.
    fn drop_line(&self) -> Hint {
        let label = self.drop_hint.downgrade();
        Rc::new(move |text| {
            let Some(l) = label.upgrade() else { return };
            l.set_text(text.unwrap_or_default());
            l.set_visible(text.is_some());
        })
    }

    fn new_folder(self: &Rc<Self>) {
        if let Some(dir) = self.folder() {
            self.ask_new_folder(dir);
        }
    }

    fn pick_upload(self: &Rc<Self>, folders: bool) {
        if let Some(dir) = self.folder() {
            self.choose_upload(dir, folders);
        }
    }
}

impl TransferRow {
    fn new(t: &Transfer) -> TransferRow {
        let root = hbox(12);
        root.add_css_class("px-row");
        let glyph = design::icon(if t.up { "arrow_upward" } else { "arrow_downward" }, 18, false);
        glyph.add_css_class("px-ink-accent");
        root.append(&glyph);
        let col = vbox(3);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let name = text("", &["cg-row-title", "cg-ink", "fl-secret"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let detail = text("", &["cg-caption", "cg-numeric", "cg-ink-muted"]);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("px-bar");
        for w in [name.upcast_ref::<gtk::Widget>(), detail.upcast_ref(), bar.upcast_ref()] {
            col.append(w);
        }
        root.append(&col);
        let done = design::icon("check_circle", 18, true);
        done.add_css_class("px-ink-accent");
        root.append(&done);
        let failed = design::icon("error", 18, true);
        failed.add_css_class("px-warn");
        root.append(&failed);
        let cancel = t.abort.clone().map(|abort| {
            let b = pixel::round_button(sym::CLOSE, 16, "Cancel");
            b.connect_clicked(move |_| abort.abort());
            root.append(&b);
            b
        });
        TransferRow { root, name, detail, bar, done, failed, cancel }
    }

    fn show(&self, t: &Transfer) {
        self.name.set_text(&t.title);
        self.detail.set_text(&transfer_line(t));
        self.bar.set_fraction(t.part);
        let running = t.state == TransferState::Running;
        self.bar.set_visible(running);
        self.done.set_visible(t.state == TransferState::Done);
        self.failed.set_visible(t.state == TransferState::Failed);
        if let Some(b) = &self.cancel {
            b.set_visible(running);
        }
    }
}

// MARK: Page styles

/// Page-local styles on top of the shared sheet (colours come from its `@cg_*` names).
const CSS: &str = r#"
.fl-free { font-size: 13px; font-weight: 500; }
.fl-look-words { font-family: monospace; font-size: 12.5px; }
menubutton.fl-free-btn > button { min-height: 0; padding: 2px 6px; margin: 0 -6px; border: none; border-radius: 8px; background: none; box-shadow: none; color: @cg_ink_muted; }
menubutton.fl-free-btn > button:hover { background-color: @cg_card; color: @cg_ink; }
.fl-storage { padding: 8px; min-width: 250px; }
.fl-storage button { min-height: 32px; padding: 0 8px; border-radius: 10px; font-weight: 400; }
button.px-chip.fl-moving { min-height: 30px; background-color: @cg_card; color: @cg_accent_ink; }
button.px-chip.px-warn { color: @cg_error; }

entry.fl-search {
  min-height: 36px; border-radius: 999px; padding: 0 12px; border: none; box-shadow: none;
  background-color: @cg_tile; color: @cg_ink; font-size: 14px;
}
entry.fl-search:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
button.px-icon.fl-up { min-width: 32px; min-height: 32px; background-color: @cg_card; }
button.px-icon.fl-up:hover { background-color: @cg_raised; }
button.cg-chip.fl-crumb { min-height: 30px; padding: 0 12px; }
button.px-chip.fl-place { background-color: @cg_quiet; }
button.px-chip.fl-place:hover { background-color: @cg_card; }

/* Rows as one block, clear of the pills and the floating buttons at its end. */
listview.fl-list { padding: 0 0 160px 0; border-spacing: 0 2px; background: none; }
listview.fl-list > row {
  margin: 0; padding: 12px 14px 12px 16px; border-radius: 6px; background-color: @cg_card;
  box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink;
}
listview.fl-list > row:first-child { border-top-left-radius: 24px; border-top-right-radius: 24px; }
listview.fl-list > row:last-child { border-bottom-left-radius: 24px; border-bottom-right-radius: 24px; }
listview.fl-list > row:hover { background-color: @cg_raised; }
.fl-row button.px-btn { min-height: 30px; padding: 0 12px; font-size: 13px; }
.fl-row button.px-icon { min-width: 30px; min-height: 30px; color: @cg_ink_muted; }

gridview.fl-grid { padding: 0 0 88px 0; border-spacing: 14px; background: none; }
gridview.fl-grid > child { margin: 0; padding: 10px; border-radius: 24px; background-color: @cg_quiet; }
gridview.fl-grid > child:hover { background-color: @cg_card; }
gridview.fl-grid > rubberband { background-color: alpha(@cg_lens_accent, 0.16); border: 1px solid @cg_lens_accent; border-radius: 6px; }
listview.fl-list > row:selected, gridview.fl-grid > child:selected,
listview.fl-list > row:selected:hover, gridview.fl-grid > child:selected:hover {
  background-color: mix(@cg_raised, @cg_lens_accent, 0.24); color: @cg_ink;
}
listview.fl-list > row:focus-visible, gridview.fl-grid > child:focus-visible {
  outline: 2px solid @cg_lens_accent; outline-offset: -2px;
}
.fl-name { font-size: 14px; font-weight: 600; color: @cg_ink; }
.fl-dim { font-size: 12px; color: @cg_ink_muted; }
.fl-tile .fl-name { font-size: 12px; font-weight: 500; }
.fl-tile .fl-dim { font-size: 11px; }
.fl-frame { border-radius: 12px; background-color: @cg_tile; color: @cg_ink_muted; }
.fl-tile .fl-frame { border-radius: 20px; }
.fl-folder .fl-frame { background-color: alpha(@cg_lens_accent, 0.2); color: @cg_accent_ink; }
.fl-target { background-color: alpha(@cg_lens_accent, 0.28); border-radius: 12px; }

/* Over the list: never see-through. */
button.cg-fab.cg-tonal.fl-solid {
  background-color: @cg_solid_high;
  box-shadow: inset 0 0 0 1px alpha(@cg_outline_variant, 0.28), 0 6px 16px @cg_lift, 0 1px 2px @cg_lift_edge;
}
button.cg-fab.cg-tonal.fl-solid:hover { background-color: mix(@cg_solid_high, @cg_ink, 0.08); }
.fl-history { padding: 20px; }
.fl-history .px-row button.px-btn { min-height: 30px; padding: 0 12px; font-size: 13px; }

/* Privacy Blur. */
.fl-private .fl-secret { filter: blur(6px); }
.fl-private .fl-frame picture { filter: blur(12px); }
"#;

fn install_css() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked<'a>(query: &'a str, everywhere: bool) -> Asked<'a> {
        Asked { query, everywhere, waiting: false, missing: false, found: None, here: 3 }
    }

    #[test]
    fn the_line_says_what_was_searched_and_where() {
        let line = |a: Asked| search_line(&a).unwrap_or_default();
        assert_eq!(search_line(&asked("  ", true)), None);
        assert!(line(asked("r", true)).starts_with("Type at least 2 characters"));
        assert_eq!(line(Asked { waiting: true, ..asked("re", true) }), "Searching the phone…");
        assert_eq!(line(Asked { waiting: true, ..asked("re", false) }), "Searching inside folders…");
        assert_eq!(line(Asked { found: Some((1, false)), ..asked("re", true) }), "1 match on the phone");
        assert_eq!(line(Asked { found: Some((1204, false)), ..asked("re", false) }), "1,204 matches here and below");
        assert!(line(Asked { found: Some((300, true)), ..asked("re", true) }).starts_with("Showing the first 300 matches."));
        assert!(line(Asked { missing: true, ..asked("re", true) }).contains("updated Conduit phone app"));
        // The phone could not be asked: what is on screen is this folder's.
        assert_eq!(line(asked("re", true)), "3 matches in this folder");
        assert!(line(asked("re", false)).contains("Press Enter"));
    }

    #[test]
    fn a_row_says_size_and_date() {
        let mut i = demo::demo_item("/", "a.pdf", false, 2_000_000, 0, "application/pdf");
        i.mtime_ms = 0;
        assert_eq!(info_line(&i, 0), policy::format_bytes(2_000_000));
        i.is_dir = true;
        assert_eq!(info_line(&i, 0), "Folder");
        i.mtime_ms = demo::DEMO_NOW_MS;
        assert!(info_line(&i, demo::DEMO_NOW_MS).starts_with("Folder · "));
    }

    #[test]
    fn the_head_names_the_free_space_first() {
        assert_eq!(free_text(&demo::demo_storage()), "88 GB free of 256 GB");
    }

    #[test]
    fn a_transfer_says_where_it_goes() {
        let mut t = Transfer {
            key: "t1".into(),
            title: "a".into(),
            up: true,
            part: 0.5,
            rate: "37 MB/s".into(),
            detail: "60 MB of 96 MB".into(),
            state: TransferState::Running,
            abort: None,
        };
        assert_eq!(transfer_line(&t), "To phone · 60 MB of 96 MB · 37 MB/s");
        t.up = false;
        t.state = TransferState::Done;
        t.rate = "Done".into();
        assert_eq!(transfer_line(&t), "To this computer · 60 MB of 96 MB");
        t.state = TransferState::Failed;
        t.rate = "Failed".into();
        assert_eq!(transfer_line(&t), "To this computer · 60 MB of 96 MB · Failed");
    }
}
