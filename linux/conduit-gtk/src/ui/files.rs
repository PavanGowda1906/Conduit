//! Files: the phone's shared storage as one scrolling page. The storage readout, what is on the
//! phone, the mount and transfers cards, the latest photos and quick places come first; under them
//! sits the browser: folders and media types in one virtualised list or grid with selection,
//! sorting, drag and drop. Ports `macos/Conduit/FileBrowserStore.swift` and `UI/FilesView.swift`.
//!
//! * The browser's list is as tall as its content up to about one view; past that it scrolls
//!   inside, and the wheel hands over between page and list ([`Page::join_scrolling`]).
//! * Listings stay on screen until newer ones arrive; a folder seen before opens at once and is
//!   refreshed behind it. Only the newest load may land (`gen`).
//!
//! Everything that is not a widget (listings, transfers, thumbnails, the questions before a change)
//! lives in [`crate::ui::phonefs`].
//!
//! `CONDUIT_DEMO=1` (the screenshot harness) shows labelled sample content and never calls the
//! phone.

use crate::design::widgets::dashboard::{DashboardGrid, Tier, Track};
use crate::design::widgets::lens::{
    action_pill, centre_in_tile, glass_list_lens, icon_btn, section_title, ListRow, PillKind, SegmentedControl,
};
use crate::design::widgets::set_accessible_label;
use crate::design::widgets::surface::EmptyState;
use crate::design::{self, icon::sym, tokens::shape, tokens::space, GlassSurface, GlassVariant};
use crate::features::mount::MountStatus;
use crate::features::policy;
use crate::state::Changes;
use crate::ui::alerts::{sync_children, Link};
use crate::ui::phonefs::{ops::popup, overview::{Overview, LATEST}, thumbs::*, *};
use crate::ui::{alerts, phonefs, Ctx, Section};
use adw::prelude::*;
use conduit_ffi::{
    ConnState, FileItem, TransferState,
};
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Photos in the "Latest photos" strip.
const STRIP_COUNT: u32 = LATEST;
/// Page widths (px) below which gutters tighten and the search takes its own row, and below which
/// the list drops its date column.
const COMPACT_PAGE_PX: i32 = 860;
const TINY_PAGE_PX: i32 = 560;
/// The least height of the browser's list, and what of the view it leaves free: the heading above
/// it in the page, or everything around it when the browser is shown alone.
const LIST_MIN_PX: i32 = 260;
const LIST_SPARE_PX: i32 = 210;
const LIST_SPARE_ALONE_PX: i32 = 336;
const SEARCH_ROW_PX: i32 = 56;
/// A list this high is enough in the page, even in a very tall window (or 60 % of the view).
const LIST_CAP_PX: i32 = 520;
/// Heights of a list row, the list's column header, and a tile with its label and gap.
const ROW_PX: i32 = 54;
const COLUMNS_PX: i32 = 40;
const TILE_PX: (i32, i32) = (144, 180);
/// Column widths of the list, shared by the header and the rows.
const COL_PLACE: i32 = 210;
const COL_DATE: i32 = 128;
const COL_SIZE: i32 = 84;

/// One accent, four tints: the breakdown keeps the page's single-accent palette. Order and
/// the 2 px gaps separate the parts; the legend carries the counts.
const SERIES_ALPHA: [f64; 4] = [1.0, 0.7, 0.45, 0.25];

/// The offline guide (the Home list style): symbol, quiet lead, line.
const OFFLINE_STEPS: [(&str, &str, &str); 3] = [
    (sym::USB, "Over USB", "Plug the phone in and unlock it; the link is encrypted even on the cable"),
    (sym::WIFI, "Over Wi-Fi", "Once paired, Wireless Mode browses without the cable"),
    (sym::FILES, "In your file manager", "Mount the storage to open and save phone files from any app"),
];

fn lbl(s: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn wrapping(s: &str, classes: &[&str]) -> gtk::Label {
    let l = lbl(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

// MARK: Copying (runs on the hub runtime)

// MARK: Drag out

// MARK: Thumbnails

// MARK: Cells

/// One recycled row or tile.
struct FileCell {
    root: gtk::Box,
    thumb: gtk::Picture,
    glyph: gtk::Box,
    shown_glyph: Cell<&'static str>,
    glyph_px: i32,
    name: gtk::Label,
    place: gtk::Label,
    date: gtk::Label,
    size: gtk::Label,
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
        let root = gtk::Box::new(if grid { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal }, if grid { 8 } else { 14 });
        root.add_css_class(if grid { "fl-tile" } else { "fl-row" });
        let frame = gtk::Overlay::new();
        frame.add_css_class("fl-frame");
        frame.set_overflow(gtk::Overflow::Hidden);
        frame.set_valign(gtk::Align::Center);
        let base = gtk::Box::new(gtk::Orientation::Vertical, 0);
        if grid {
            base.set_size_request(128, 116);
        } else {
            base.set_size_request(40, 40);
        }
        frame.set_child(Some(&base));
        let glyph = gtk::Box::new(gtk::Orientation::Vertical, 0);
        glyph.set_halign(gtk::Align::Center);
        glyph.set_valign(gtk::Align::Center);
        frame.add_overlay(&glyph);
        let thumb = gtk::Picture::new();
        thumb.set_content_fit(gtk::ContentFit::Cover);
        thumb.set_can_shrink(true);
        frame.add_overlay(&thumb);
        root.append(&frame);
        let name = lbl("", &["fl-name"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let place = lbl("", &["fl-dim"]);
        place.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        let date = lbl("", &["fl-dim", "numeric"]);
        let size = lbl("", &["fl-dim", "numeric"]);
        if grid {
            name.set_xalign(0.5);
            name.set_max_width_chars(14);
            size.set_xalign(0.5);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
            text.append(&name);
            text.append(&size);
            root.append(&text);
        } else {
            name.set_hexpand(true);
            root.append(&name);
            place.set_size_request(COL_PLACE, -1);
            place.set_max_width_chars(1);
            root.append(&place);
            date.set_size_request(COL_DATE, -1);
            root.append(&date);
            size.set_size_request(COL_SIZE, -1);
            size.set_xalign(1.0);
            root.append(&size);
        }
        Rc::new(FileCell {
            root,
            thumb,
            glyph,
            shown_glyph: Cell::new(""),
            glyph_px: if grid { 40 } else { 20 },
            name,
            place,
            date,
            size,
            item: RefCell::new(None),
            key: RefCell::new(None),
        })
    }

    /// A picture alone, for the latest photos.
    fn photo() -> Rc<FileCell> {
        let c = FileCell::new(View::Grid);
        if let Some(text) = c.name.parent() {
            text.set_visible(false);
        }
        if let Some(base) = c.thumb.parent().and_then(|f| f.first_child()) {
            base.set_size_request(132, 132);
        }
        c
    }

    fn bind(self: &Rc<Self>, item: &FileItem, now: i64, thumbs: &Rc<Thumbs>) {
        let grid = self.glyph_px > 20;
        self.name.set_text(&item.name);
        self.size.set_text(&match (item.is_dir, grid) {
            (true, true) => "Folder".to_owned(),
            (true, false) => String::new(),
            _ => policy::format_bytes(item.size),
        });
        self.date.set_text(&format_date(item.mtime_ms, now));
        self.place.set_text(&place_trail(&policy::parent_path(&item.path)));
        let g = glyph_name(item);
        if self.shown_glyph.replace(g) != g {
            while let Some(c) = self.glyph.first_child() {
                self.glyph.remove(&c);
            }
            self.glyph.append(&design::icon(g, self.glyph_px, item.is_dir));
            if item.is_dir {
                self.root.add_css_class("fl-folder");
            } else {
                self.root.remove_css_class("fl-folder");
            }
        }
        self.set_thumb(None);
        self.item.replace(Some(item.clone()));
        let key = ThumbKey::of(item, if grid { THUMB_TILE_PX } else { THUMB_ROW_PX });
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

/// The hero (storage readout and breakdown).
struct Hero {
    meta: gtk::Label,
    readout: gtk::Box,
    value: gtk::Label,
    unit: gtk::Label,
    offline_title: gtk::Label,
    of_label: gtk::Label,
    bar: gtk::DrawingArea,
    used: Rc<Cell<Option<f64>>>,
    offline_actions: gtk::Box,
    /// Not paired: "Pair a phone" and "Pair via code".
    pair_btn: gtk::Button,
    code_btn: gtk::Button,
    /// Paired: Connect (while nothing is being tried) and the way to the settings.
    connect_btn: gtk::Button,
    settings_btn: gtk::Button,
    offline_steps: gtk::Box,
    breakdown: gtk::Box,
    breakdown_bar: gtk::DrawingArea,
    counts: Rc<RefCell<Option<[u32; 4]>>>,
    legend: Vec<gtk::Label>,
    access_warn: gtk::Label,
}

struct MountCard {
    root: GlassSurface,
    tile: gtk::Box,
    title: gtk::Label,
    path: gtk::Label,
    body: gtk::Label,
    mount_btn: gtk::Button,
    open_btn: gtk::Button,
}

struct TransfersCard {
    root: GlassSurface,
    meta: gtk::Label,
    rows: gtk::Box,
    empty: gtk::Box,
    /// The upload tile: only while a phone is linked (offline there is nothing to drop on).
    empty_tile: gtk::Box,
    empty_title: gtk::Label,
    empty_body: gtk::Label,
    choose_btn: gtk::Button,
}

struct TransferRow {
    root: gtk::Box,
    name: gtk::Label,
    rate: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
}

struct Page {
    /// Everything that is not a widget.
    browser: Rc<Browser>,
    /// Whether the last reported link was live: a new one reloads.
    was_live: Cell<bool>,
    refocus: Cell<bool>,
    ov: Rc<Overview>,
    photo_cells: RefCell<Vec<Rc<FileCell>>>,
    photo_key: RefCell<Option<String>>,
    /// 0 = room for everything, 1 = compact, 2 = tiny (see the `_PAGE_PX` widths).
    narrow: Cell<u8>,
    cells: RefCell<HashMap<gtk::ListItem, Rc<FileCell>>>,

    // Widgets.
    actions: gio::SimpleActionGroup,
    root: gtk::Overlay,
    scroll: gtk::ScrolledWindow,
    column: gtk::Box,
    hero: Hero,
    mount: MountCard,
    transfers: TransfersCard,
    photos_box: gtk::Box,
    photos_meta: gtk::Label,
    photos_strip: gtk::Grid,
    /// Rows of the strip: two beside the Places card, else one.
    photo_rows: Cell<i32>,
    photos_note: gtk::Label,
    places_box: gtk::Box,
    place_counts: Vec<gtk::Label>,
    dashboard: gtk::Revealer,
    pane: gtk::Box,
    focus_btn: gtk::Button,
    chips: Vec<gtk::ToggleButton>,
    crumbs: gtk::Box,
    crumb_key: RefCell<String>,
    search: gtk::SearchEntry,
    view_seg: Rc<SegmentedControl>,
    mkdir_btn: gtk::Button,
    upload_btn: gtk::Button,
    stale: gtk::Box,
    stale_line: gtk::Label,
    head_btns: Vec<(gtk::Button, SortBy, gtk::Widget)>,
    head_place: gtk::Label,
    head_date: gtk::Button,
    body: gtk::Stack,
    list_scroll: gtk::ScrolledWindow,
    grid_scroll: gtk::ScrolledWindow,
    list: gtk::ListView,
    grid: gtk::GridView,
    status_box: gtk::Box,
    foot: gtk::Label,
    foot_actions: gtk::Box,
    rename_btn: gtk::Button,
    busy: gtk::Spinner,
    transfer_rows: RefCell<HashMap<String, TransferRow>>,
    drop_hint: GlassSurface,
    drop_label: gtk::Label,
}

impl std::ops::Deref for Page {
    type Target = Rc<Browser>;

    fn deref(&self) -> &Rc<Browser> {
        &self.browser
    }
}

/// Changes the text of an [`action_pill`] (its label is the last child of the content box).
fn set_pill_label(b: &gtk::Button, text: &str) {
    if let Some(l) = b.child().and_then(|c| c.last_child()).and_downcast::<gtk::Label>() {
        l.set_text(text);
    }
    b.update_property(&[gtk::accessible::Property::Label(text)]);
}

fn set_pill_kind(b: &gtk::Button, primary: bool) {
    if primary {
        b.remove_css_class("cg-glassy");
    } else {
        b.add_css_class("cg-glassy");
    }
}

/// The accent tint for breakdown slot `i` (rgb + alpha).
fn series_color(i: usize) -> (f64, f64, f64, f64) {
    let a = design::material::lens().accent;
    (a.r, a.g, a.b, SERIES_ALPHA[i.min(3)])
}

/// A stadium path (fully rounded ends).
fn stadium(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    use std::f64::consts::FRAC_PI_2;
    let r = (h / 2.0).min(w / 2.0).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, FRAC_PI_2);
    cr.arc(x + r, y + r, r, FRAC_PI_2, 3.0 * FRAC_PI_2);
    cr.close_path();
}

/// The used-space bar: accent fill over a quiet track.
fn usage_bar(used: Rc<Cell<Option<f64>>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_height(12);
    area.set_hexpand(true);
    area.set_draw_func(move |_, cr, w, h| {
        let Some(f) = used.get() else { return };
        let t = design::material::lens();
        let (w, h) = (f64::from(w), f64::from(h));
        let track = t.track;
        cr.set_source_rgba(track.rgb.r, track.rgb.g, track.rgb.b, track.a.max(0.14));
        stadium(cr, 0.0, 0.0, w, h);
        let _ = cr.fill();
        let fw = (w * f.clamp(0.0, 1.0)).max(h);
        cr.set_source_rgb(t.accent.r, t.accent.g, t.accent.b);
        stadium(cr, 0.0, 0.0, fw, h);
        let _ = cr.fill();
    });
    area
}

/// The media breakdown: one thin segmented bar, parts proportional to counts, 2 px gaps.
fn breakdown_bar(counts: Rc<RefCell<Option<[u32; 4]>>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_height(8);
    area.set_hexpand(true);
    area.set_draw_func(move |_, cr, w, h| {
        let Some(c) = *counts.borrow() else { return };
        let total: f64 = c.iter().map(|v| f64::from(*v)).sum();
        let (w, h) = (f64::from(w), f64::from(h));
        if total <= 0.0 {
            let t = design::material::lens();
            cr.set_source_rgba(t.track.rgb.r, t.track.rgb.g, t.track.rgb.b, t.track.a.max(0.14));
            stadium(cr, 0.0, 0.0, w, h);
            let _ = cr.fill();
            return;
        }
        cr.save().ok();
        stadium(cr, 0.0, 0.0, w, h);
        cr.clip();
        let parts = c.iter().filter(|v| **v > 0).count();
        let gaps = 2.0 * (parts.saturating_sub(1)) as f64;
        let mut x = 0.0;
        for (i, v) in c.iter().enumerate() {
            if *v == 0 {
                continue;
            }
            let pw = (w - gaps) * f64::from(*v) / total;
            let (r, g, b, a) = series_color(i);
            cr.set_source_rgba(r, g, b, a);
            cr.rectangle(x, 0.0, pw.max(1.0), h);
            let _ = cr.fill();
            x += pw + 2.0;
        }
        cr.restore().ok();
    });
    area
}

fn legend_dot(i: usize) -> gtk::DrawingArea {
    let dot = gtk::DrawingArea::new();
    dot.set_content_width(10);
    dot.set_content_height(10);
    dot.set_valign(gtk::Align::Center);
    dot.set_draw_func(move |_, cr, w, h| {
        let (r, g, b, a) = series_color(i);
        cr.set_source_rgba(r, g, b, a);
        let d = f64::from(w.min(h));
        cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, d / 2.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    });
    dot
}

fn build_hero() -> (gtk::Box, Hero) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.set_valign(gtk::Align::Start);
    let meta = wrapping("", &["cg-body", "cg-ink-muted"]);
    root.append(&meta);

    let readout = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    readout.set_margin_top(8);
    let value = gtk::Label::new(Some("–"));
    value.add_css_class("cg-files-readout");
    value.add_css_class("cg-ink-strong");
    value.set_valign(gtk::Align::End);
    let unit = gtk::Label::new(None);
    unit.add_css_class("cg-files-unit");
    unit.add_css_class("cg-ink-muted");
    unit.set_valign(gtk::Align::End);
    unit.set_margin_bottom(10);
    readout.append(&value);
    readout.append(&unit);
    root.append(&readout);

    let offline_title = wrapping("No phone", &["cg-hero-title", "cg-ink-strong"]);
    offline_title.set_margin_top(10);
    root.append(&offline_title);

    let of_label = wrapping("", &["cg-body-large", "cg-ink-body"]);
    of_label.set_margin_top(12);
    of_label.set_max_width_chars(50);
    of_label.set_halign(gtk::Align::Start);
    root.append(&of_label);

    let used = Rc::new(Cell::new(None));
    let bar = usage_bar(Rc::clone(&used));
    bar.set_margin_top(24);
    bar.set_accessible_role(gtk::AccessibleRole::Img);
    root.append(&bar);

    let offline_actions = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    offline_actions.set_margin_top(28);
    let pair_btn = action_pill(Some(sym::LINK), "Pair a phone", PillKind::Primary);
    let code_btn = action_pill(Some(sym::KEYBOARD), "Pair via code", PillKind::Glass);
    let connect_btn = action_pill(Some(sym::LINK), "Connect", PillKind::Primary);
    let settings_btn = action_pill(None, "Connection settings", PillKind::Glass);
    for b in [&pair_btn, &code_btn, &connect_btn, &settings_btn] {
        offline_actions.append(b);
    }
    root.append(&offline_actions);

    // How a phone links: the Home guide list, with copy about files.
    let offline_steps = gtk::Box::new(gtk::Orientation::Vertical, 0);
    offline_steps.set_margin_top(48);
    let (steps_head, _) = section_title("How the phone links", None, None);
    offline_steps.append(&steps_head);
    let steps = glass_list_lens();
    steps.set_margin_top(4);
    for (symbol, lead, line) in OFFLINE_STEPS {
        let r = ListRow::new(symbol, lead, line);
        r.title.set_ellipsize(gtk::pango::EllipsizeMode::None);
        r.title.set_wrap(true);
        r.title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        steps.append(&r.root);
        if let Some(row) = r.root.parent().and_downcast::<gtk::ListBoxRow>() {
            row.set_activatable(false);
            row.set_focusable(false);
        }
    }
    offline_steps.append(&steps);
    root.append(&offline_steps);

    let breakdown = gtk::Box::new(gtk::Orientation::Vertical, 0);
    breakdown.set_margin_top(36);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let ht = wrapping("What's on the phone", &["cg-section-title", "cg-ink-strong"]);
    ht.set_wrap(false);
    ht.set_accessible_role(gtk::AccessibleRole::Heading);
    let hm = gtk::Label::new(Some("by number of files"));
    hm.add_css_class("cg-section-meta");
    hm.set_valign(gtk::Align::Center);
    hm.set_margin_top(2);
    head.append(&ht);
    head.append(&hm);
    breakdown.append(&head);
    let counts = Rc::new(RefCell::new(None));
    let breakdown_bar = breakdown_bar(Rc::clone(&counts));
    breakdown_bar.set_margin_top(14);
    breakdown_bar.set_accessible_role(gtk::AccessibleRole::Img);
    breakdown.append(&breakdown_bar);
    let legend_box = gtk::FlowBox::new();
    legend_box.set_selection_mode(gtk::SelectionMode::None);
    legend_box.set_min_children_per_line(2);
    legend_box.set_max_children_per_line(4);
    legend_box.set_column_spacing(24);
    legend_box.set_row_spacing(10);
    legend_box.set_margin_top(16);
    legend_box.set_can_focus(false);
    let mut legend = Vec::new();
    for (i, kind) in BREAKDOWN.iter().enumerate() {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        item.append(&legend_dot(i));
        let n = gtk::Label::new(Some(KINDS[*kind].label));
        n.add_css_class("cg-label");
        n.add_css_class("cg-ink-body");
        item.append(&n);
        let c = gtk::Label::new(Some("–"));
        c.add_css_class("cg-files-count");
        c.add_css_class("cg-ink-strong");
        item.append(&c);
        legend_box.append(&item);
        if let Some(child) = item.parent() {
            child.set_can_focus(false);
        }
        legend.push(c);
    }
    breakdown.append(&legend_box);
    root.append(&breakdown);

    let access_warn = wrapping(
        "All Files Access is off on the phone. Open Conduit on the phone and allow \"All files access\" \
         (Settings › Apps › Special app access › All files access) to browse files. On Android 15 and 16, \
         first allow restricted settings for Conduit (Settings › Apps › Conduit › ⋮).",
        &["cg-files-warn", "cg-body"],
    );
    access_warn.set_margin_top(24);
    access_warn.set_visible(false);
    root.append(&access_warn);

    (
        root,
        Hero {
            meta,
            readout,
            value,
            unit,
            offline_title,
            of_label,
            bar,
            used,
            offline_actions,
            pair_btn,
            code_btn,
            connect_btn,
            settings_btn,
            offline_steps,
            breakdown,
            breakdown_bar,
            counts,
            legend,
            access_warn,
        },
    )
}

fn card_head(symbol: &str, title: &str) -> (gtk::Box, gtk::Box, gtk::Label) {
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.set_size_request(40, 40);
    tile.set_valign(gtk::Align::Center);
    let ic = design::icon(symbol, 20, false);
    tile.append(&ic);
    centre_in_tile(&tile, &ic);
    head.append(&tile);
    let t = wrapping(title, &["cg-row-title", "cg-ink-strong"]);
    t.set_valign(gtk::Align::Center);
    t.set_hexpand(true);
    head.append(&t);
    (head, tile, t)
}

fn build_mount_card() -> MountCard {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let (head, tile, title) = card_head(sym::FILES, "Not mounted");
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
    titles.set_valign(gtk::Align::Center);
    titles.set_hexpand(true);
    head.remove(&title);
    titles.append(&title);
    let path = wrapping("", &["cg-mono-small", "cg-accent-soft-ink"]);
    path.set_wrap(false);
    path.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    path.set_selectable(true);
    path.set_can_focus(false);
    titles.append(&path);
    head.append(&titles);
    col.append(&head);
    let body = wrapping("", &["cg-caption", "cg-ink-muted"]);
    body.set_margin_top(12);
    col.append(&body);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_margin_top(16);
    let open_btn = action_pill(None, "Open in file manager", PillKind::Primary);
    open_btn.add_css_class("cg-small");
    open_btn.set_hexpand(true);
    let mount_btn = action_pill(None, "Mount", PillKind::Glass);
    mount_btn.add_css_class("cg-small");
    mount_btn.set_tooltip_text(Some("Show the phone's files in your file manager (FUSE)"));
    actions.append(&open_btn);
    actions.append(&mount_btn);
    col.append(&actions);
    let root = GlassSurface::with_child(&col);
    root.set_radius(shape::XL);
    root.set_padding(20, 20, 20, 20);
    root.set_accessible_role(gtk::AccessibleRole::Group);
    root.update_property(&[gtk::accessible::Property::Label("Phone storage mount")]);
    MountCard { root, tile, title, path, body, mount_btn, open_btn }
}

fn build_transfers_card() -> TransfersCard {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let t = wrapping("Transfers", &["cg-section-title", "cg-ink-strong"]);
    t.set_wrap(false);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    head.append(&t);
    let meta = gtk::Label::new(None);
    meta.add_css_class("cg-section-meta");
    meta.set_valign(gtk::Align::Center);
    meta.set_margin_top(2);
    head.append(&meta);
    col.append(&head);
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 16);
    rows.set_visible(false);
    let rows_scroll = scrolled(&rows);
    rows_scroll.set_propagate_natural_height(true);
    rows_scroll.set_max_content_height(300);
    rows_scroll.set_margin_top(14);
    rows.bind_property("visible", &rows_scroll, "visible").sync_create().build();
    col.append(&rows_scroll);

    let empty = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    empty.set_margin_top(14);
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("cg-icon-tile");
    tile.add_css_class("cg-accent");
    tile.set_size_request(40, 40);
    tile.set_valign(gtk::Align::Start);
    let ic = design::icon(sym::UPLOAD, 20, false);
    tile.append(&ic);
    centre_in_tile(&tile, &ic);
    empty.append(&tile);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    let empty_title = wrapping("Drop files here to upload", &["cg-row-title", "cg-ink-strong"]);
    text.append(&empty_title);
    let empty_body = wrapping("", &["cg-caption", "cg-ink-muted"]);
    text.append(&empty_body);
    let choose_btn = action_pill(None, "Choose files…", PillKind::Glass);
    choose_btn.add_css_class("cg-small");
    choose_btn.set_halign(gtk::Align::Start);
    choose_btn.set_margin_top(12);
    text.append(&choose_btn);
    empty.append(&text);
    col.append(&empty);

    let root = GlassSurface::with_child(&col);
    root.set_radius(shape::XL);
    root.set_padding(18, 20, 20, 20);
    root.set_accessible_role(gtk::AccessibleRole::Group);
    root.update_property(&[gtk::accessible::Property::Label("Transfers")]);
    TransfersCard { root, meta, rows, empty, empty_tile: tile, empty_title, empty_body, choose_btn }
}

fn factory(page: &Weak<Page>, view: View) -> gtk::SignalListItemFactory {
    let f = gtk::SignalListItemFactory::new();
    let weak = page.clone();
    f.connect_setup(move |_, obj| {
        let (Some(p), Some(li)) = (weak.upgrade(), obj.downcast_ref::<gtk::ListItem>()) else { return };
        let cell = FileCell::new(view);
        if view == View::List {
            // The columns follow the header, which hides them where there is no room.
            p.head_place.bind_property("visible", &cell.place, "visible").sync_create().build();
            p.head_date.bind_property("visible", &cell.date, "visible").sync_create().build();
        }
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
            li.set_accessible_description(&if item.is_dir { "Folder".to_owned() } else { policy::format_bytes(item.size) });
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

/// Height of `n` list rows with the list's padding (pure).
fn list_height(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX).saturating_mul(ROW_PX).saturating_add(12)
}

/// Height of `n` tiles in a grid `width` wide (pure).
fn grid_height(n: usize, width: i32) -> i32 {
    let per_row = ((width - 28) / TILE_PX.0).clamp(2, 16) as usize;
    i32::try_from(n.div_ceil(per_row)).unwrap_or(i32::MAX).saturating_mul(TILE_PX.1).saturating_add(28)
}

/// The height the browser's list gets in a `view` this high, `spare` of it kept free (pure).
fn list_room(view: i32, spare: i32, alone: bool, rows: i32, extra: i32) -> i32 {
    let most = (view - spare).max(LIST_MIN_PX);
    if alone {
        return most + extra;
    }
    rows.min(most.min(LIST_CAP_PX.max(view * 6 / 10)) + extra).max(ROW_PX * 2)
}

/// Where photo `n` sits in a strip of `rows` rows: `(column, row)`.
fn photo_cell(n: i32, rows: i32) -> (i32, i32) {
    let per_row = i32::try_from(STRIP_COUNT).unwrap_or(i32::MAX).div_euclid(rows.max(1)).max(1);
    (n % per_row, n / per_row)
}

fn queue_draw_tree(w: &gtk::Widget) {
    w.queue_draw();
    let mut c = w.first_child();
    while let Some(x) = c {
        queue_draw_tree(&x);
        c = x.next_sibling();
    }
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let s = gtk::ScrolledWindow::new();
    s.set_hscrollbar_policy(gtk::PolicyType::Never);
    s.set_child(Some(child));
    s
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    install_css();
    let ops = Ops::shared(ctx);
    let browse = Browser::new(&ops);
    let (f, link) = (Rc::clone(&ops.f), Rc::clone(&ops.link));

    // ---- Dashboard ----
    let (hero_root, hero) = build_hero();
    let mount = build_mount_card();
    let transfers = build_transfers_card();

    let photos_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let (photos_head, all_photos) = section_title("Latest photos", Some(""), Some("All photos"));
    let photos_meta = photos_head
        .first_child()
        .and_then(|c| c.next_sibling())
        .and_downcast::<gtk::Label>()
        .unwrap_or_else(|| gtk::Label::new(None));
    photos_box.append(&photos_head);
    let photos_strip = gtk::Grid::new();
    photos_strip.set_column_spacing(10);
    photos_strip.set_row_spacing(10);
    let strip_scroll = gtk::ScrolledWindow::new();
    strip_scroll.set_vscrollbar_policy(gtk::PolicyType::Never);
    strip_scroll.set_hscrollbar_policy(gtk::PolicyType::Automatic);
    strip_scroll.set_propagate_natural_height(true);
    strip_scroll.set_child(Some(&photos_strip));
    photos_box.append(&strip_scroll);
    let photos_note = wrapping("", &["cg-body", "cg-ink-muted"]);
    photos_note.set_visible(false);
    photos_box.append(&photos_note);

    let places_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let (places_head, _) = section_title("Places", None, None);
    places_box.append(&places_head);
    // Places: rows that carry information (where the folder is, how full it is).
    let places = glass_list_lens();
    let mut place_counts = Vec::new();
    for (symbol, label, path) in PLACES {
        let r = ListRow::new(symbol, &place_trail(path), label);
        if let (Some(col), Some(line)) = (r.meta.parent().and_downcast::<gtk::Box>(), r.title.parent()) {
            col.reorder_child_after(&r.meta, Some(&line));
        }
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let count = gtk::Label::new(None);
        count.add_css_class("cg-files-count");
        count.add_css_class("cg-ink-body");
        count.set_valign(gtk::Align::Center);
        trailing.append(&count);
        let chev = design::icon("chevron_right", 20, false);
        chev.add_css_class("cg-ink-faint");
        chev.set_valign(gtk::Align::Center);
        trailing.append(&chev);
        r.set_trailing(Some(&trailing));
        let row = gtk::ListBoxRow::new();
        row.set_child(Some(&r.root));
        row.set_tooltip_text(Some(&format!("Open {label}")));
        row.update_property(&[gtk::accessible::Property::Label(&format!("Open {label}"))]);
        places.append(&row);
        place_counts.push(count);
    }
    let places_glass = GlassSurface::with_child(&places);
    places_glass.set_radius(shape::XL);
    places_glass.set_padding(6, 6, 6, 6);
    places_box.append(&places_glass);

    let dash = DashboardGrid::new();
    dash.set_gaps(40, 28);
    dash.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["storage", "mount", "transfers", "photos", "places"]);
    dash.set_layout(
        Tier::Medium,
        &[Track::Fr(1.0), Track::Px(300)],
        &["storage mount", "storage transfers", "photos photos", "places places"],
    );
    dash.set_layout(
        Tier::Large,
        &[Track::Fr(1.0), Track::Px(340)],
        &["storage mount", "storage transfers", "photos places"],
    );
    dash.set_layout(
        Tier::Wide,
        &[Track::Fr(1.0), Track::Px(340), Track::Px(340)],
        &["storage mount transfers", "photos photos places"],
    );
    dash.attach("storage", &hero_root);
    mount.root.set_valign(gtk::Align::Start);
    transfers.root.set_valign(gtk::Align::Start);
    dash.attach("mount", &mount.root);
    dash.attach("transfers", &transfers.root);
    dash.attach("photos", &photos_box);
    dash.attach("places", &places_box);
    let dashboard = gtk::Revealer::new();
    dashboard.set_transition_type(gtk::RevealerTransitionType::SlideUp);
    dashboard.set_reveal_child(true);
    let dash_inner = gtk::Box::new(gtk::Orientation::Vertical, 0);
    dash_inner.append(&dash);
    dash_inner.set_margin_bottom(44);
    dashboard.set_child(Some(&dash_inner));

    // ---- Browser: title row, bar (where you are and what you can do here), types, panel ----
    let browser = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let (all_files, _) = section_title("All files", None, None);
    all_files.set_hexpand(true);
    title_row.append(&all_files);
    let view_seg = SegmentedControl::new(&["List", "Grid"], 0);
    view_seg.root.set_valign(gtk::Align::Center);
    view_seg.root.update_property(&[gtk::accessible::Property::Label("Layout")]);
    title_row.append(&view_seg.root);
    let focus_btn = icon_btn("open_in_full", "Show only the file browser", false);
    title_row.append(&focus_btn);
    browser.append(&title_row);
    let back_btn = icon_btn("arrow_back", "Back (Alt+Left)", false);
    let forward_btn = icon_btn(sym::ARROW_FORWARD, "Forward (Alt+Right)", false);
    let up_btn = icon_btn("arrow_upward", "Parent folder (Backspace)", false);
    let crumbs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    crumbs.set_valign(gtk::Align::Center);
    let crumb_scroll = gtk::ScrolledWindow::new();
    crumb_scroll.set_vscrollbar_policy(gtk::PolicyType::Never);
    crumb_scroll.set_hscrollbar_policy(gtk::PolicyType::External);
    crumb_scroll.set_hexpand(true);
    crumb_scroll.set_child(Some(&crumbs));
    {
        // Deep folders: the end of the trail is what matters.
        let adj = crumb_scroll.hadjustment();
        adj.connect_changed(|a| {
            // Not inside the size change itself: the viewport is still using the old value.
            let a = a.clone();
            glib::idle_add_local_once(move || a.set_value(a.upper() - a.page_size()));
        });
    }
    let crumb_wrap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    crumb_wrap.set_hexpand(true);
    crumb_wrap.append(&crumb_scroll);
    let search = gtk::SearchEntry::new();
    search.add_css_class("cg-files-search");
    search.set_width_chars(26);
    search.set_valign(gtk::Align::Center);
    let refresh_btn = icon_btn("refresh", "Refresh (F5)", false);
    let mkdir_btn = icon_btn("create_new_folder", "New folder (Ctrl+Shift+N)", false);
    let upload_btn = icon_btn(sym::UPLOAD, "Upload files into this folder", true);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    for w in [&back_btn, &forward_btn, &up_btn] {
        bar.append(w);
    }
    bar.append(&crumb_wrap);
    bar.append(&search);
    for w in [&refresh_btn, &mkdir_btn, &upload_btn] {
        bar.append(w);
    }
    browser.append(&bar);
    // Compact pages: the search takes its own row.
    let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    search_row.set_visible(false);
    browser.append(&search_row);

    let cats = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let mut chips: Vec<gtk::ToggleButton> = Vec::new();
    for label in std::iter::once("Browse").chain(KINDS.iter().map(|k| k.label)) {
        let b = gtk::ToggleButton::with_label(label);
        b.add_css_class("cg-chip");
        if let Some(g) = chips.first() {
            b.set_group(Some(g));
        } else {
            b.set_active(true);
        }
        cats.append(&b);
        chips.push(b);
    }
    let cat_scroll = gtk::ScrolledWindow::new();
    cat_scroll.set_vscrollbar_policy(gtk::PolicyType::Never);
    cat_scroll.set_hscrollbar_policy(gtk::PolicyType::External);
    cat_scroll.set_propagate_natural_height(true);
    cat_scroll.set_child(Some(&cats));
    browser.append(&cat_scroll);

    // The list on screen could not be refreshed.
    let stale = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    stale.add_css_class("cg-files-warn");
    let stale_line = wrapping("", &["cg-body"]);
    stale_line.set_hexpand(true);
    stale.append(&stale_line);
    let again = icon_btn("refresh", "Try again", false);
    again.set_action_name(Some("files.refresh"));
    stale.append(&again);
    stale.set_visible(false);
    browser.append(&stale);

    // Panel: column header, rows, footer.
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    head.add_css_class("fl-head");
    let sort_btn = |text: &str, width: i32, end: bool| {
        let b = gtk::Button::new();
        b.add_css_class("fl-col");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        row.append(&gtk::Label::new(Some(text)));
        let arrow = design::icon("arrow_downward", 14, false);
        row.append(&arrow);
        row.set_halign(if end { gtk::Align::End } else { gtk::Align::Start });
        b.set_child(Some(&row));
        b.set_size_request(width, -1);
        set_accessible_label(&b, &format!("Sort by {}", text.to_lowercase()), true);
        (b, arrow)
    };
    let (by_name, name_arrow) = sort_btn("Name", -1, false);
    by_name.set_hexpand(true);
    let head_place = lbl("In", &["fl-col-label"]);
    head_place.set_size_request(COL_PLACE, -1);
    let (by_date, date_arrow) = sort_btn("Modified", COL_DATE, false);
    let (by_size, size_arrow) = sort_btn("Size", COL_SIZE, true);
    head.append(&by_name);
    head.append(&head_place);
    head.append(&by_date);
    head.append(&by_size);

    let selection = browse.selection.clone();
    let list = gtk::ListView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
    list.add_css_class("fl-list");
    let grid = gtk::GridView::new(None::<gtk::MultiSelection>, None::<gtk::SignalListItemFactory>);
    grid.add_css_class("fl-grid");
    grid.set_max_columns(16);
    grid.set_min_columns(2);
    grid.set_enable_rubberband(true);
    let list_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list_col.append(&head);
    let list_scroll = scrolled(&list);
    list_col.append(&list_scroll);
    let grid_scroll = scrolled(&grid);
    let status_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    status_box.set_valign(gtk::Align::Center);
    status_box.set_margin_top(32);
    status_box.set_margin_bottom(32);
    let loading = gtk::Spinner::new();
    loading.set_size_request(28, 28);
    loading.set_halign(gtk::Align::Center);
    loading.set_valign(gtk::Align::Center);
    let body = gtk::Stack::new();
    body.set_vhomogeneous(false);
    body.set_hhomogeneous(false);
    body.add_named(&list_col, Some("list"));
    body.add_named(&grid_scroll, Some("grid"));
    body.add_named(&status_box, Some("status"));
    body.add_named(&loading, Some("loading"));
    body.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("blank"));
    loading.connect_map(|s| s.start());
    loading.connect_unmap(|s| s.stop());

    let foot_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    foot_row.add_css_class("fl-foot");
    let foot = lbl("", &["fl-dim", "numeric"]);
    foot.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    foot.set_hexpand(true);
    foot_row.append(&foot);
    let foot_actions = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    let act = |symbol: &str, text: &str, action: &str| {
        let b = icon_btn(symbol, text, false);
        b.add_css_class("fl-small");
        b.set_action_name(Some(action));
        foot_actions.append(&b);
        b
    };
    act("open_in_new", "Open (Enter)", "files.open");
    act(sym::DOWNLOAD, "Download to Downloads/Conduit", "files.download");
    let rename_btn = act("edit", "Rename (F2)", "files.rename");
    act(sym::DELETE, "Delete from the phone (Delete)", "files.delete");
    foot_row.append(&foot_actions);
    let busy = gtk::Spinner::new();
    busy.set_visible(false);
    foot_row.append(&busy);

    let pane_col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pane_col.append(&body);
    pane_col.append(&foot_row);
    let panel = GlassSurface::with_child(&pane_col);
    panel.set_variant(GlassVariant::Tinted);
    panel.set_radius(shape::XL);
    panel.set_padding(8, 8, 0, 8);
    panel.set_margin_top(4);
    browser.append(&panel);

    // ---- Page ----
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.set_margin_top(28);
    column.set_margin_bottom(design::tokens::PAGE_BOTTOM);
    column.set_margin_start(space::PAGE);
    column.set_margin_end(space::PAGE);
    column.append(&dashboard);
    column.append(&browser);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(1360);
    clamp.set_tightening_threshold(1360);
    clamp.set_child(Some(&column));
    let scroll = scrolled(&clamp);
    scroll.set_vexpand(true);

    // Drop hint: a glass slab that appears while files are dragged over the page.
    let drop_col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let drop_icon = design::icon(sym::UPLOAD, 28, true);
    drop_icon.set_halign(gtk::Align::Center);
    drop_col.append(&drop_icon);
    let drop_label = gtk::Label::new(None);
    drop_label.add_css_class("cg-title");
    drop_label.add_css_class("cg-ink-strong");
    drop_label.set_wrap(true);
    drop_label.set_justify(gtk::Justification::Center);
    drop_col.append(&drop_label);
    let drop_hint = GlassSurface::with_child(&drop_col);
    drop_hint.set_variant(GlassVariant::Accent);
    drop_hint.set_elevation(3);
    drop_hint.set_radius(shape::XXL);
    drop_hint.set_padding(28, 40, 28, 40);
    drop_hint.set_halign(gtk::Align::Center);
    drop_hint.set_valign(gtk::Align::Center);
    drop_hint.set_can_target(false);
    drop_hint.set_visible(false);
    let root = gtk::Overlay::new();
    root.set_child(Some(&scroll));
    root.add_overlay(&drop_hint);

    let page = Rc::new(Page {
        browser: Rc::clone(&browse),
        was_live: Cell::new(false),
        refocus: Cell::new(false),
        ov: Overview::new(&ops),
        photo_cells: RefCell::default(),
        photo_key: RefCell::new(None),
        narrow: Cell::new(0),
        cells: RefCell::default(),
        actions: gio::SimpleActionGroup::new(),
        root: root.clone(),
        scroll: scroll.clone(),
        column: column.clone(),
        hero,
        mount,
        transfers,
        photos_box,
        photos_meta,
        photos_strip,
        photo_rows: Cell::new(1),
        photos_note,
        places_box,
        place_counts,
        dashboard,
        pane: browser,
        focus_btn: focus_btn.clone(),
        chips,
        crumbs,
        crumb_key: RefCell::default(),
        search: search.clone(),
        view_seg: Rc::clone(&view_seg),
        mkdir_btn: mkdir_btn.clone(),
        upload_btn: upload_btn.clone(),
        stale,
        stale_line,
        head_btns: vec![
            (by_name, SortBy::Name, name_arrow),
            (by_date.clone(), SortBy::Date, date_arrow),
            (by_size, SortBy::Size, size_arrow),
        ],
        head_place,
        head_date: by_date.clone(),
        body: body.clone(),
        list_scroll: list_scroll.clone(),
        grid_scroll: grid_scroll.clone(),
        list: list.clone(),
        grid: grid.clone(),
        status_box,
        foot,
        foot_actions,
        rename_btn,
        busy,
        transfer_rows: RefCell::default(),
        drop_hint,
        drop_label,
    });
    let weak = Rc::downgrade(&page);
    list.set_factory(Some(&factory(&weak, View::List)));
    grid.set_factory(Some(&factory(&weak, View::Grid)));
    page.add_actions(&body);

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
    {
        let weak = Rc::downgrade(&page);
        places.connect_row_activated(move |_, row| {
            let place = usize::try_from(row.index()).ok().and_then(|i| PLACES.get(i));
            if let (Some(p), Some((_, _, path))) = (weak.upgrade(), place) {
                p.go(Place::Folder((*path).to_owned()));
                p.show_browser();
            }
        });
        for (i, (_, _, path)) in PLACES.iter().enumerate() {
            if let Some(row) = places.row_at_index(i as i32) {
                page.add_folder_drop(&row, move || Some((*path).to_owned()));
            }
        }
    }
    if let Some(all) = all_photos {
        set_accessible_label(&all, "Show all photos", false);
        let weak = Rc::downgrade(&page);
        all.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.go(Place::Kind(BREAKDOWN[0]));
                p.show_browser();
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        focus_btn.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.toggle_focus();
            }
        });
        let h = &page.hero;
        let c = ctx.clone();
        h.pair_btn.connect_clicked(move |_| crate::ui::pairing::present_qr(&c));
        let c = ctx.clone();
        h.code_btn.connect_clicked(move |_| crate::ui::pairing::present_code(&c));
        let c = ctx.clone();
        h.connect_btn.connect_clicked(move |_| alerts::run_step(&c));
        let c = ctx.clone();
        h.settings_btn.connect_clicked(move |_| crate::ui::settings::show_category(&c, "connection"));
    }
    for (b, name) in [
        (&back_btn, "files.back"),
        (&forward_btn, "files.forward"),
        (&up_btn, "files.up"),
        (&mkdir_btn, "files.new-folder"),
        (&upload_btn, "files.upload"),
        (&refresh_btn, "files.refresh"),
        (&page.transfers.choose_btn, "files.upload"),
    ] {
        b.set_action_name(Some(name));
    }
    for (b, by, _) in &page.head_btns {
        let (weak, by) = (Rc::downgrade(&page), *by);
        b.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            p.sort_by(by);
        });
    }
    {
        let weak = Rc::downgrade(&page);
        view_seg.connect_changed(move |i| {
            let Some(p) = weak.upgrade() else { return };
            p.set_view(if i == 1 { View::Grid } else { View::List });
        });
    }
    {
        let weak = Rc::downgrade(&page);
        search.connect_search_changed(move |s| {
            if let Some(p) = weak.upgrade() {
                p.set_query(&s.text());
            }
        });
        let weak = Rc::downgrade(&page);
        search.connect_activate(move |_| {
            if let Some(p) = weak.upgrade() {
                p.set_query(&p.search.text());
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
    for (activate, scroll) in [(true, &list_scroll), (false, &grid_scroll)] {
        let weak = Rc::downgrade(&page);
        let open = move |pos: u32| {
            if let Some(p) = weak.upgrade() {
                let item = p.shown.borrow().get(pos as usize).cloned();
                if let Some(i) = item {
                    p.open(&i);
                }
            }
        };
        if activate {
            list.connect_activate(move |_, pos| open(pos));
        } else {
            grid.connect_activate(move |_, pos| open(pos));
        }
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
                p.render_foot();
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        page.mount.mount_btn.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            if p.demo {
                return p.sample_toast();
            }
            match p.f.mount.status() {
                MountStatus::Unmounted => p.f.mount.mount(),
                MountStatus::Mounted(_) => p.f.mount.unmount_by_user(),
                _ => {}
            }
        });
        let weak = Rc::downgrade(&page);
        page.mount.open_btn.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.open_mount();
            }
        });
    }
    page.add_page_drop(&root);
    {
        let weak = Rc::downgrade(&page);
        browse.connect(move |ev| {
            let Some(p) = weak.upgrade() else { return };
            match ev {
                BrowserEvent::Changed => p.render(),
                BrowserEvent::Leaving => p.refocus.set(p.body.focus_child().is_some()),
                BrowserEvent::QueryCleared => p.search.set_text(""),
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
    }
    page.join_scrolling();
    {
        let weak = Rc::downgrade(&page);
        page.ov.connect(move || {
            if let Some(p) = weak.upgrade() {
                p.show_overview();
            }
        });
    }
    {
        let weak = Rc::downgrade(&page);
        scroll.vadjustment().connect_page_size_notify(move |_| {
            // Not inside the size change itself.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(p) = weak.upgrade() {
                    p.fit();
                }
            });
        });
        // The drawn bars follow light and dark.
        let weak = Rc::downgrade(&page);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(p) = weak.upgrade() {
                p.hero.bar.queue_draw();
                queue_draw_tree(p.hero.breakdown.upcast_ref());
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
            let side = if level > 0 { space::PAGE_COMPACT } else { space::PAGE };
            column.set_margin_start(side);
            column.set_margin_end(side);
            by_date.set_visible(level < 2);
            // Every type fits a 716 px window without a cut-off chip.
            if level > 0 {
                cats.add_css_class("fl-tight");
            } else {
                cats.remove_css_class("fl-tight");
            }
            forward_btn.set_visible(level < 2);
            let own_row = search.parent().as_ref() == Some(search_row.upcast_ref::<gtk::Widget>());
            if own_row != (level > 0) {
                if let Some(old) = search.parent().and_downcast::<gtk::Box>() {
                    old.remove(&search);
                }
                search.set_hexpand(level > 0);
                if level > 0 {
                    search_row.append(&search);
                } else {
                    bar.insert_child_after(&search, Some(&crumb_wrap));
                }
                search_row.set_visible(level > 0);
            }
            p.fit();
            p.render();
        })
    };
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

    // Beside the Places card one row of photos leaves a hole under it: use two.
    let weak = Rc::downgrade(&page);
    dash.connect_tier_changed(move |t| {
        let weak = weak.clone();
        // Told during the allocation: change the layout after it.
        glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.set_photo_rows(if matches!(t, Tier::Large | Tier::Wide) { 2 } else { 1 });
            }
        });
    });

    // Live sources.
    let weak = Rc::downgrade(&page);
    f.mount.changed.add(move || {
        if let Some(p) = weak.upgrade() {
            p.render_storage();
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
        p.render_storage();
    });
    let weak = Rc::downgrade(&page);
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::CAPS) {
            if let Some(p) = weak.upgrade() {
                p.render_storage();
            }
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
    page.render_storage();
    page.render_transfers();
    bin.connect_destroy(move |_| {
        let _ = &page;
    });
    bin.upcast()
}

impl Page {
    fn toggle_focus(&self) {
        let focused = self.dashboard.reveals_child();
        self.dashboard.set_reveal_child(!focused);
        let (symbol, label) = if focused {
            ("close_fullscreen", "Show the storage dashboard")
        } else {
            ("open_in_full", "Show only the file browser")
        };
        self.focus_btn.set_child(Some(&design::icon(symbol, 19, false)));
        self.focus_btn.update_property(&[gtk::accessible::Property::Label(label)]);
        self.focus_btn.set_tooltip_text(Some(label));
        self.fit();
    }

    /// Gives the browser's list the height of its rows, up to a good part of the view (all that is
    /// left of it when the browser is shown alone). Set outright: the page's viewport gives its
    /// content the least height it asks for, never the natural one.
    fn fit(&self) {
        let view = self.scroll.vadjustment().page_size() as i32;
        if view <= 0 {
            return;
        }
        let alone = !self.dashboard.reveals_child();
        let spare = if alone { LIST_SPARE_ALONE_PX } else { LIST_SPARE_PX } + if self.narrow.get() > 0 { SEARCH_ROW_PX } else { 0 };
        let n = self.shown.borrow().len();
        // The column header is part of the list view only.
        for (s, rows, extra) in [
            (&self.list_scroll, list_height(n), 0),
            (&self.grid_scroll, grid_height(n, self.body.width()), COLUMNS_PX),
        ] {
            let h = list_room(view, spare, alone, rows, extra);
            if s.min_content_height() != h {
                s.set_min_content_height(h);
            }
        }
    }

    /// Scrolls the page to the browser (a place, "All photos" or "Show in its folder" was picked).
    fn show_browser(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        // After the new content has its size.
        glib::idle_add_local_once(move || {
            let Some(p) = weak.upgrade() else { return };
            let Some(b) = p.pane.compute_bounds(&p.column) else { return };
            let a = p.scroll.vadjustment();
            let to = (f64::from(b.y()) + 12.0).min(a.upper() - a.page_size()).max(0.0);
            if !design::motion::enabled(&p.scroll) {
                return a.set_value(to);
            }
            let adj = a.clone();
            design::motion::timed(&p.scroll, a.value(), to, 220, move |v| adj.set_value(v));
        });
    }

    /// One wheel for page and list: down moves the page until the browser is fully in view and
    /// then the list; up moves the list to its top first.
    fn join_scrolling(self: &Rc<Self>) {
        for inner in [&self.list_scroll, &self.grid_scroll] {
            let c = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
            c.set_propagation_phase(gtk::PropagationPhase::Capture);
            let (outer, inner_adj) = (self.scroll.vadjustment(), inner.vadjustment());
            c.connect_scroll(move |c, _, dy| {
                let room = |a: &gtk::Adjustment| if dy > 0.0 { a.upper() - a.page_size() - a.value() } else { a.value() };
                let overflows = inner_adj.upper() - inner_adj.page_size() > 1.0;
                let ctrl = c.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
                // A list that fits doesn't take the wheel: the page gets it by itself.
                if !overflows || ctrl || dy == 0.0 || room(&outer) < 1.0 || (dy < 0.0 && room(&inner_adj) >= 1.0) {
                    return glib::Propagation::Proceed;
                }
                let step = match c.unit() {
                    gdk::ScrollUnit::Surface => dy,
                    _ => dy * outer.page_size().powf(2.0 / 3.0),
                };
                outer.set_value(outer.value() + step);
                glib::Propagation::Stop
            });
            inner.add_controller(c);
        }
    }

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
        self.hero.counts.replace(None);
        for l in &self.place_counts {
            l.set_text("");
        }
        for b in &self.chips {
            b.set_visible(true);
        }
        self.render_photos();
        self.render();
        self.render_storage();
    }

    fn refresh(self: &Rc<Self>) {
        self.load();
        self.ov.load_storage();
        self.ov.load();
    }

    /// The numbers and the latest photos changed.
    fn show_overview(self: &Rc<Self>) {
        self.hero.counts.replace(self.ov.breakdown());
        for (l, n) in self.place_counts.iter().zip(self.ov.places.borrow().iter()) {
            l.set_text(&n.map(place_count_text).unwrap_or_default());
        }
        // WhatsApp media only exists on some phones.
        if let (Some(b), Some(n)) = (self.chips.get(WHATSAPP + 1), self.ov.counts.get()[WHATSAPP]) {
            b.set_visible(n > 0 || b.is_active());
        }
        self.render_hero();
        self.render_photos();
    }

    // -----------------------------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------------------------

    fn render(self: &Rc<Self>) {
        let link = self.link.get();
        let known = self.loaded.borrow().is_some();
        let page = match link {
            Link::Live => true,
            Link::Waiting => known,
            Link::Starting | Link::Unpaired | Link::Offline => false,
        };
        self.photos_box.set_visible(page);
        self.places_box.set_visible(page);
        self.pane.set_visible(page);
        self.render_hero();
        let place = self.place.borrow().clone();
        self.publish_actions(link == Link::Live, place.folder().is_some());
        if !page {
            // The hero is the offline state; the browser has nothing honest to show.
            if !self.dashboard.reveals_child() {
                self.toggle_focus();
            }
            return;
        }
        self.render_photos();
        let chip = match &place {
            Place::Folder(_) => 0,
            Place::Kind(k) => k + 1,
        };
        if let Some(b) = self.chips.get(chip).filter(|b| !b.is_active()) {
            b.set_active(true);
        }
        self.render_crumbs(&place);
        let failed = self.error.borrow().clone().filter(|_| self.live() && self.loaded.borrow().as_ref() == Some(&place));
        self.stale.set_visible(failed.is_some());
        if let Some(e) = failed {
            self.stale_line.set_text(&format!("Couldn't refresh, this is the last known list. {e}"));
        }

        let view = self.view();
        let in_folder = place.folder().is_some();
        let results = self.results.borrow().clone();
        let current = self.loaded.borrow().as_ref() == Some(&place);
        let query = self.search.text().to_string();
        let (by, down) = self.sort.get();
        let sortable = in_folder && results.is_none();
        let wanted = self.wanted();

        // Header and columns.
        self.mkdir_btn.set_visible(in_folder);
        self.upload_btn.set_visible(in_folder);
        self.search.set_placeholder_text(Some(match &place {
            Place::Folder(_) => "Filter, Enter searches the phone",
            Place::Kind(k) => search_hint(*k),
        }));
        let layout = usize::from(view == View::Grid);
        if self.view_seg.selected() != Some(layout) {
            self.view_seg.set_selected(layout);
        }
        self.head_place.set_visible(!sortable && self.narrow.get() == 0);
        for (b, sort, arrow) in &self.head_btns {
            let on = sortable && *sort == by;
            arrow.set_visible(on);
            design::icon::set_symbol(arrow, if down { "arrow_downward" } else { "arrow_upward" });
            b.set_can_target(sortable);
            b.set_focusable(sortable);
            if on {
                b.add_css_class("fl-on");
            } else {
                b.remove_css_class("fl-on");
            }
        }
        self.update_actions();

        // Only the view on screen holds the model: the other one would build cells for nothing.
        if !current && results.is_none() {
            // The old place's rows must not be clickable under the new place's name; the panel
            // keeps its height meanwhile, so the page doesn't jump.
            self.hold_height(true);
            self.body.set_visible_child_name(if self.error.borrow().is_some() {
                "status"
            } else if self.slow.get() {
                "loading"
            } else {
                "blank"
            });
            if let Some(e) = self.error.borrow().as_deref() {
                self.show_status("error", "Couldn't read this", e, Some(("Try again", "files.refresh")));
            }
            self.apply(Vec::new());
            self.render_foot();
            return;
        }
        let empty = wanted.is_empty();
        self.hold_height(empty && self.loading.get());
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
        if empty && self.loading.get() {
            self.body.set_visible_child_name(if self.slow.get() { "loading" } else { "blank" });
        } else if empty {
            let searching = !query.trim().is_empty();
            match (&results, in_folder, searching) {
                (Some(_), _, _) => self.show_status("search_off", "Nothing found", "No name in this folder or below it has these words.", None),
                (_, true, true) => self.show_status(
                    "search_off",
                    "Not in this folder",
                    "The phone can also look inside every folder below this one.",
                    Some(("Search inside folders", "files.search")),
                ),
                (_, false, true) => self.show_status("search_off", "Nothing found", "No name here has these words.", None),
                (_, true, false) => {
                    self.show_status("folder_open", "This folder is empty", "Drop files here to copy them to the phone.", Some(("Upload files", "files.upload")))
                }
                _ => self.show_status(
                    match &place {
                        Place::Kind(k) => KINDS[*k].symbol,
                        Place::Folder(_) => "image",
                    },
                    "Nothing here yet", "The phone has no files of this kind.", None),
            }
        } else {
            self.body.set_visible_child_name(if view == View::List { "list" } else { "grid" });
            self.fit();
            self.settle_focus();
        }
        self.render_foot();
    }

    fn hold_height(&self, on: bool) {
        self.body.set_size_request(-1, if on { self.body.height().max(LIST_MIN_PX) } else { -1 });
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

    fn show_status(&self, symbol: &str, title: &str, text: &str, action: Option<(&str, &str)>) {
        while let Some(c) = self.status_box.first_child() {
            self.status_box.remove(&c);
        }
        let e = EmptyState::new(symbol, title, text, action.map(|a| a.0));
        if let (Some(b), Some((_, name))) = (&e.action, action) {
            b.set_action_name(Some(name));
        }
        self.status_box.append(&e.root);
        self.body.set_visible_child_name("status");
    }

    fn render_crumbs(self: &Rc<Self>, place: &Place) {
        let phone = if self.demo { design::demo::DEVICE_NAME.to_owned() } else { self.ctx.state.with(|d| d.phone_name()) };
        let trail: Vec<(String, Option<String>)> = match place {
            Place::Kind(k) => vec![(KINDS[*k].label.to_owned(), None)],
            Place::Folder(p) => policy::breadcrumbs(p, &phone).into_iter().map(|(l, p)| (l, Some(p))).collect(),
        };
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
                let sep = design::icon("chevron_right", 18, false);
                sep.add_css_class("cg-ink-faint");
                self.crumbs.append(&sep);
            }
            if i == last {
                let l = lbl(&label, &["fl-here"]);
                l.set_accessible_role(gtk::AccessibleRole::Heading);
                l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                l.set_width_chars(label.chars().count().min(14) as i32);
                self.crumbs.append(&l);
                continue;
            }
            let b = gtk::Button::with_label(&label);
            b.add_css_class("fl-crumb");
            if let Some(path) = path {
                let (weak, to) = (Rc::downgrade(self), path.clone());
                b.connect_clicked(move |_| {
                    if let Some(p) = weak.upgrade() {
                        p.go(Place::Folder(to.clone()));
                    }
                });
                self.add_folder_drop(&b, move || Some(path.clone()));
            }
            self.crumbs.append(&b);
        }
    }

    fn render_foot(&self) {
        let picked = self.selected();
        let n = self.shown.borrow().len();
        let text = if !picked.is_empty() {
            selection_text(&picked)
        } else if self.link.get() == Link::Waiting {
            "Reconnecting to the phone…".to_owned()
        } else if let Some((r, more)) = self.results.borrow().as_ref() {
            if *more {
                format!("First {} matches here and below; add words to narrow it", group_digits(r.len()))
            } else {
                format!("{} here and below", if r.len() == 1 { "1 match".to_owned() } else { format!("{} matches", group_digits(r.len())) })
            }
        } else if n == 0 {
            String::new()
        } else if self.place.borrow().folder().is_some() && !self.search.text().trim().is_empty() {
            format!("{} in this folder. Press Enter to look inside folders too", items_text(n))
        } else if self.place.borrow().folder().is_none() && self.total.get() > n {
            format!("{} of {}", group_digits(n), items_text(self.total.get()))
        } else {
            items_text(n)
        };
        self.foot.set_text(&text);
        self.foot_actions.set_visible(!picked.is_empty());
        self.rename_btn.set_visible(picked.len() == 1);
        let busy = (self.loading.get() && self.slow.get() && n > 0) || self.more.get();
        self.busy.set_visible(busy);
        self.busy.set_spinning(busy);
        self.update_actions();
    }

    fn render_storage(&self) {
        self.render_hero();
        self.render_mount();
    }

    fn render_hero(&self) {
        let h = &self.hero;
        let link = self.link.get();
        // A short drop keeps the numbers; they are still this phone's.
        let live = link == Link::Live || (link == Link::Waiting && self.loaded.borrow().is_some());
        h.readout.set_visible(live);
        h.offline_title.set_visible(!live);
        h.offline_actions.set_visible(!live);
        h.offline_steps.set_visible(!live);
        if !live {
            h.used.set(None);
            h.bar.set_visible(false);
            h.breakdown.set_visible(false);
            h.access_warn.set_visible(false);
            let (paired, trying, why, connect, state) = self.ctx.state.with(|d| {
                let trying = d.client_alive && d.session.state != ConnState::Disconnected;
                let state = d.problem_label().map(|l| format!("{} · {}", d.phone_name(), l.to_lowercase()));
                (d.is_paired(), trying, d.problem_text(), alerts::step_label(d), state)
            });
            let starting = link == Link::Starting;
            h.pair_btn.set_visible(!paired && !starting);
            h.code_btn.set_visible(!paired && !starting);
            h.connect_btn.set_visible(paired && connect.is_some());
            set_pill_label(&h.connect_btn, connect.unwrap_or_default());
            h.settings_btn.set_visible(paired);
            h.offline_steps.set_visible(!starting);
            let (meta, title) = match (starting, paired, trying) {
                (true, _, _) => ("Files", "One moment"),
                (_, false, _) => ("Files · no phone paired", "No phone"),
                (_, true, true) if state.is_some() => ("Files · phone not connected", "No phone yet"),
                (_, true, true) => ("Files · looking for the phone", "No phone yet"),
                (_, true, false) => ("Files · phone not connected", "No phone"),
            };
            h.meta.set_text(meta);
            h.offline_title.set_text(state.as_deref().unwrap_or(title));
            let text = if starting {
                String::new()
            } else if !paired {
                "Pair your phone once to browse its storage here. Pairing uses a QR code and a short \
                 code to compare, and nothing leaves your own devices."
                    .to_owned()
            } else {
                why.unwrap_or_else(|| {
                    "Plug the phone in over USB, or turn on Wireless Mode. Storage, the latest photos and \
                     transfers show up here as soon as it links."
                        .to_owned()
                })
            };
            h.of_label.set_text(&text);
            return;
        }
        let phone = if self.demo { design::demo::DEVICE_NAME.to_owned() } else { self.ctx.state.with(|d| d.phone_name()) };
        h.meta.set_text(&format!("Files · {phone}"));
        match self.ov.storage.borrow().as_ref() {
            Some(s) => {
                let (n, u) = split_amount(&policy::format_bytes(s.used_bytes));
                h.value.set_text(&n);
                h.unit.set_text(&u);
                h.unit.set_visible(!u.is_empty());
                h.of_label.set_text(&format!(
                    "used of {}  ·  {} free",
                    policy::format_bytes(s.total_bytes),
                    policy::format_bytes(s.free_bytes)
                ));
                let frac = if s.total_bytes > 0 { Some(s.used_bytes as f64 / s.total_bytes as f64) } else { None };
                h.used.set(frac);
                h.bar.set_visible(frac.is_some());
                h.bar.update_property(&[gtk::accessible::Property::Label(&format!(
                    "{} used of {}",
                    policy::format_bytes(s.used_bytes),
                    policy::format_bytes(s.total_bytes)
                ))]);
                h.access_warn.set_visible(!s.all_files_access);
            }
            None => {
                h.value.set_text("–");
                h.unit.set_visible(false);
                h.access_warn.set_visible(false);
                h.of_label.set_text(if self.ov.storage_failed.get() {
                    "The phone didn't report its storage size. Refresh to try again."
                } else {
                    "Reading storage…"
                });
                h.used.set(None);
                h.bar.set_visible(false);
            }
        }
        h.bar.queue_draw();
        let counts = *h.counts.borrow();
        h.breakdown.set_visible(counts.is_some());
        if let Some(c) = counts {
            let mut a11y = Vec::new();
            for (i, l) in h.legend.iter().enumerate() {
                l.set_text(&group_digits(c[i] as usize));
                a11y.push(format!("{} {}", KINDS[BREAKDOWN[i]].label, group_digits(c[i] as usize)));
            }
            h.breakdown_bar.update_property(&[gtk::accessible::Property::Label(&a11y.join(", "))]);
        }
        h.breakdown_bar.queue_draw();
    }

    /// The strip of the newest photos; rebuilt only when they changed.
    fn render_photos(self: &Rc<Self>) {
        let counts = *self.hero.counts.borrow();
        self.photos_meta.set_text(&counts.map(|c| format!("{} photos", group_digits(c[0] as usize))).unwrap_or_default());
        let photos = self.ov.photos.borrow().clone();
        self.photos_note.set_text(match &photos {
            None => "Photos appear once the phone answers.",
            Some(v) if v.is_empty() => "No photos on the phone yet.",
            Some(_) => "",
        });
        let photos = photos.unwrap_or_default();
        self.photos_note.set_visible(photos.is_empty());
        let key = photos.iter().map(|i| format!("{}\n{}", i.path, i.mtime_ms)).collect::<Vec<_>>().join("\n");
        if self.photo_key.borrow().as_ref() == Some(&key) {
            return;
        }
        self.photo_key.replace(Some(key));
        while let Some(c) = self.photos_strip.first_child() {
            self.photos_strip.remove(&c);
        }
        for c in self.photo_cells.take() {
            c.unbind(&self.thumbs);
        }
        for item in photos {
            let cell = FileCell::photo();
            cell.bind(&item, self.now(), &self.thumbs);
            let b = gtk::Button::new();
            b.add_css_class("cg-files-thumb");
            b.set_child(Some(&cell.root));
            b.set_tooltip_text(Some(&format!("{} · open, or drag to copy it here", item.name)));
            b.update_property(&[gtk::accessible::Property::Label(&format!("Open {}", item.name))]);
            let (weak, it) = (Rc::downgrade(self), item.clone());
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.open(&it);
                }
            });
            let drag = gtk::DragSource::new();
            drag.set_actions(gdk::DragAction::COPY);
            let (weak, it) = (Rc::downgrade(self), item.clone());
            drag.connect_prepare(move |_, _, _| {
                let p = weak.upgrade().filter(|p| !p.demo && p.live())?;
                p.drag_content(vec![it.clone()])
            });
            let weak = Rc::downgrade(self);
            drag.connect_drag_end(move |_, _, _| {
                if let Some(p) = weak.upgrade() {
                    p.dragging.replace(None);
                }
            });
            b.add_controller(drag);
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_SECONDARY);
            let weak = Rc::downgrade(self);
            click.connect_pressed(move |g, _, x, y| {
                if let (Some(p), Some(w)) = (weak.upgrade(), g.widget()) {
                    g.set_state(gtk::EventSequenceState::Claimed);
                    p.photo_menu(&w, &item, x, y);
                }
            });
            b.add_controller(click);
            let n = i32::try_from(self.photo_cells.borrow().len()).unwrap_or(0);
            let (column, row) = photo_cell(n, self.photo_rows.get());
            self.photos_strip.attach(&b, column, row, 1, 1);
            self.photo_cells.borrow_mut().push(cell);
        }
    }

    /// One row of photos, or two beside the taller Places card.
    fn set_photo_rows(&self, rows: i32) {
        if self.photo_rows.replace(rows) == rows {
            return;
        }
        let mut cells = Vec::new();
        while let Some(c) = self.photos_strip.first_child() {
            self.photos_strip.remove(&c);
            cells.push(c);
        }
        for (n, c) in (0..).zip(&cells) {
            let (column, row) = photo_cell(n, rows);
            self.photos_strip.attach(c, column, row, 1, 1);
        }
    }

    fn photo_menu(self: &Rc<Self>, on: &gtk::Widget, item: &FileItem, x: f64, y: f64) {
        type Act = fn(&Rc<Page>, &FileItem);
        let acts: [(&str, &str, Act); 4] = [
            ("open", "Open", |p, i| p.open(i)),
            ("download", "Download", |p, i| p.download(vec![i.clone()])),
            ("save-as", "Save as…", |p, i| p.save_as(i)),
            ("locate", "Show in its folder", |p, i| {
                p.locate(i);
                p.show_browser();
            }),
        ];
        let (group, menu) = (gio::SimpleActionGroup::new(), gio::Menu::new());
        for (name, label, f) in acts {
            let a = gio::SimpleAction::new(name, None);
            let (weak, item) = (Rc::downgrade(self), item.clone());
            a.connect_activate(move |_, _| {
                if let Some(p) = weak.upgrade() {
                    f(&p, &item);
                }
            });
            group.add_action(&a);
            menu.append(Some(label), Some(&format!("photo.{name}")));
        }
        on.insert_action_group("photo", Some(&group));
        popup(&menu, on, x, y);
    }

    /// The dock's quick actions for this page.
    fn publish_actions(self: &Rc<Self>, live: bool, in_folder: bool) {
        use crate::ui::PageAction;
        let act = |f: fn(&Rc<Page>)| {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(p) = weak.upgrade() {
                    f(&p);
                }
            }
        };
        let need = if live { "Switch to Browse to use this" } else { "Connect the phone first" };
        let on = live && in_folder;
        self.ctx.set_page_actions(
            Section::Files,
            vec![
                PageAction::new(sym::UPLOAD, "Upload here", act(|p| p.pick_upload(false)))
                    .tooltip(if on { "Upload files into this folder (or drop them on the page)" } else { need })
                    .sensitive(on),
                PageAction::new("create_new_folder", "New folder", act(Page::new_folder))
                    .tooltip(if on { "New folder" } else { need })
                    .sensitive(on),
                PageAction::new("refresh", "Refresh", act(Page::refresh)).sensitive(live),
            ],
        );
    }

    fn render_mount(&self) {
        let c = &self.mount;
        let live = self.live();
        let fuse_missing = self.ctx.state.with(|d| d.caps.as_ref().is_some_and(|c| !c.fuse));
        let (status, at, error) = if self.demo {
            (MountStatus::Mounted(PathBuf::from("~/Phone")), Some("~/Phone".to_owned()), None)
        } else {
            let m = &self.f.mount;
            let home = std::env::var("HOME").ok();
            (m.status(), m.mountpoint().map(|p| tilde(&p.to_string_lossy(), home.as_deref())), m.error())
        };
        let (label, sensitive) = match status {
            MountStatus::Unmounted => ("Mount", live && !fuse_missing),
            MountStatus::Mounting => ("Mounting…", false),
            MountStatus::Mounted(_) => ("Unmount", true),
            MountStatus::Unmounting => ("Unmounting…", false),
        };
        c.mount_btn.set_child(None::<&gtk::Widget>);
        c.mount_btn.set_label(label);
        c.mount_btn.update_property(&[gtk::accessible::Property::Label(label)]);
        c.mount_btn.set_sensitive(sensitive);
        // Offline there is nothing to mount; the body says why.
        c.mount_btn.set_visible(live || !matches!(status, MountStatus::Unmounted));
        let mounted = at.is_some();
        set_pill_kind(&c.mount_btn, !mounted);
        c.mount_btn.set_hexpand(!mounted);
        c.open_btn.set_visible(mounted);
        if let Some(row) = c.mount_btn.parent() {
            row.set_visible(c.mount_btn.is_visible() || mounted);
        }
        if mounted {
            c.tile.add_css_class("cg-accent");
        } else {
            c.tile.remove_css_class("cg-accent");
        }
        c.title.set_text(match status {
            MountStatus::Mounted(_) => "Mounted in your file manager",
            MountStatus::Mounting => "Mounting…",
            MountStatus::Unmounting => "Unmounting…",
            MountStatus::Unmounted => "Not mounted",
        });
        c.path.set_text(at.as_deref().unwrap_or(""));
        c.path.set_visible(mounted);
        let body = match (error, mounted, fuse_missing, live) {
            (Some(e), _, _, _) => format!("Mount failed: {e}"),
            (None, true, _, _) => "Open, edit and save phone files in place from any app on this computer.".to_owned(),
            (None, false, true, _) => "FUSE isn't available: install the fuse3 package to mount the phone.".to_owned(),
            (None, false, false, true) => "Mount the phone's storage to use it from any app on this computer.".to_owned(),
            (None, false, false, false) => "Mounting needs a connected phone.".to_owned(),
        };
        c.body.set_text(&body);
    }

    fn render_transfers(self: &Rc<Self>) {
        let list = self.transfer_list();
        let running = list.iter().filter(|t| t.state == TransferState::Running).count();
        let mut want: Vec<gtk::Widget> = Vec::new();
        let mut used: HashSet<String> = HashSet::new();
        let mut rows = self.transfer_rows.borrow_mut();
        for t in list {
            let r = rows.entry(t.key.clone()).or_insert_with(|| {
                let r = transfer_row(t.up);
                if let (Some(abort), Some(top)) = (t.abort.clone(), r.root.first_child().and_downcast::<gtk::Box>()) {
                    let x = icon_btn(sym::CLOSE, "Cancel", false);
                    x.add_css_class("fl-small");
                    x.connect_clicked(move |_| abort.abort());
                    top.append(&x);
                }
                r
            });
            r.name.set_text(&t.title);
            r.bar.set_fraction(t.part);
            r.rate.set_text(&t.rate);
            if t.state == TransferState::Failed {
                r.rate.add_css_class("cg-files-failed");
            } else {
                r.rate.remove_css_class("cg-files-failed");
            }
            r.detail.set_text(&t.detail);
            want.push(r.root.clone().upcast());
            used.insert(t.key);
        }
        rows.retain(|k, _| used.contains(k));
        let card = &self.transfers;
        sync_children(&card.rows, &want);
        card.rows.set_visible(!want.is_empty());
        card.empty.set_visible(want.is_empty());
        card.meta.set_text(&match (want.len(), running) {
            (0, _) => String::new(),
            (_, 0) => "finished".to_owned(),
            (_, n) => format!("{n} running"),
        });
        // Offline nothing is queued: say so instead of inviting a drop.
        let live = self.live();
        let place = self.place.borrow();
        card.choose_btn.set_visible(live);
        card.empty_tile.set_visible(live);
        card.empty_title.set_text(if live { "Drop files here to upload" } else { "No transfers" });
        card.empty_body.set_text(&match place.folder() {
            _ if !live && self.ctx.state.with(|d| d.is_paired()) => "Connect the phone to send files to it.".to_owned(),
            _ if !live => "Pair a phone to send files to it.".to_owned(),
            None => "Switch to Browse to choose the folder they land in.".to_owned(),
            Some(dir) => format!("They land in {} on the phone.", folder_name(dir)),
        });
    }

    // -----------------------------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------------------------

    fn add_actions(self: &Rc<Self>, body: &gtk::Stack) {
        type Act = fn(&Rc<Page>);
        let all: [(&str, Act); 15] = [
            ("open", |p| {
                let picked = p.selected();
                match picked.as_slice() {
                    [one] => p.open(one),
                    many if many.iter().all(|i| !i.is_dir) && many.len() <= 10 => many.iter().for_each(|i| p.open(i)),
                    _ => p.ctx.toast("Open up to 10 files, or one folder, at a time"),
                }
            }),
            ("download", |p| p.download(p.selected())),
            ("save-as", |p| {
                if let [one] = p.selected().as_slice() {
                    p.save_as(one);
                }
            }),
            ("rename", |p| {
                if let [one] = p.selected().as_slice() {
                    p.ask_rename(one);
                }
            }),
            ("delete", |p| p.ask_delete(p.selected())),
            ("locate", |p| {
                if let [one] = p.selected().as_slice() {
                    p.locate(one);
                    p.show_browser();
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
                p.show_browser();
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
        self.root.insert_action_group("files", Some(&self.actions));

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
                ("<Control>f", "find"),
                ("F5", "refresh"),
                ("<Control>r", "refresh"),
                ("<Alt>Left", "back"),
                ("<Alt>Right", "forward"),
                ("<Alt>Up", "up"),
                ("<Control><Shift>n", "new-folder"),
            ],
        );
        keys(
            body.upcast_ref(),
            gtk::ShortcutScope::Local,
            &[("Delete", "delete"), ("F2", "rename"), ("BackSpace", "up"), ("<Control>s", "save-as")],
        );
        // The menu key opens the menu of the selection.
        let c = gtk::ShortcutController::new();
        for t in ["Menu", "<Shift>F10"] {
            let weak = Rc::downgrade(self);
            c.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(t),
                Some(gtk::CallbackAction::new(move |w, _| {
                    let Some(p) = weak.upgrade().filter(|p| !p.selected().is_empty()) else { return glib::Propagation::Proceed };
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
        let folder = self.place.borrow().folder().map(str::to_owned);
        let elsewhere = folder.is_none() || self.results.borrow().is_some();
        for (name, on) in [
            ("open", !picked.is_empty()),
            ("download", !picked.is_empty()),
            ("save-as", matches!(picked.as_slice(), [i] if !i.is_dir)),
            ("rename", matches!(picked.as_slice(), [i] if free(i))),
            ("delete", !picked.is_empty() && picked.iter().all(free)),
            ("locate", picked.len() == 1 && elsewhere),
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
        if !picked.is_empty() {
            let one_file = matches!(picked.as_slice(), [i] if !i.is_dir);
            let s = gio::Menu::new();
            s.append(Some("Open"), Some("files.open"));
            s.append(Some("Download"), Some("files.download"));
            if one_file {
                s.append(Some("Save as…"), Some("files.save-as"));
            }
            if self.place.borrow().folder().is_none() || self.results.borrow().is_some() {
                s.append(Some("Show in its folder"), Some("files.locate"));
            }
            menu.append_section(None, &s);
            let s = gio::Menu::new();
            if picked.len() == 1 {
                s.append(Some("Rename…"), Some("files.rename"));
            }
            s.append(Some("Delete…"), Some("files.delete"));
            menu.append_section(None, &s);
        } else {
            let s = gio::Menu::new();
            if self.place.borrow().folder().is_some() {
                s.append(Some("New folder…"), Some("files.new-folder"));
                s.append(Some("Upload files…"), Some("files.upload"));
                s.append(Some("Upload a folder…"), Some("files.upload-folder"));
            }
            s.append(Some("Refresh"), Some("files.refresh"));
            menu.append_section(None, &s);
        }
        popup(&menu, on, x, y);
    }

    /// Menu, drag out and drop on folders for one recycled cell.
    fn wire_cell(self: &Rc<Self>, cell: &Rc<FileCell>, li: &gtk::ListItem) {
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let (weak, item) = (Rc::downgrade(self), li.downgrade());
        click.connect_pressed(move |g, _, x, y| {
            let (Some(p), Some(li), Some(w)) = (weak.upgrade(), item.upgrade(), g.widget()) else { return };
            g.set_state(gtk::EventSequenceState::Claimed);
            // The menu speaks about the selection; a click outside it moves the selection here.
            if !p.selection.is_selected(li.position()) {
                p.selection.select_item(li.position(), true);
            }
            p.popup_menu(&w, x, y);
        });
        cell.root.add_controller(click);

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

    /// The slab that says what a drop will do.
    fn drop_line(&self) -> phonefs::ops::Hint {
        let (label, slab) = (self.drop_label.downgrade(), self.drop_hint.downgrade());
        Rc::new(move |text| {
            let (Some(l), Some(s)) = (label.upgrade(), slab.upgrade()) else { return };
            l.set_text(text.unwrap_or_default());
            s.set_visible(text.is_some());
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

fn transfer_row(up: bool) -> TransferRow {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let glyph = design::icon(if up { sym::UPLOAD } else { sym::DOWNLOAD }, 18, false);
    glyph.add_css_class("cg-accent-soft-ink");
    glyph.update_property(&[gtk::accessible::Property::Label(if up { "Upload" } else { "Download" })]);
    top.append(&glyph);
    let name = lbl("", &["cg-row-title", "cg-ink-strong"]);
    name.set_hexpand(true);
    name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    top.append(&name);
    let rate = lbl("", &["cg-files-count", "cg-ink-body"]);
    top.append(&rate);
    root.append(&top);
    let bar = gtk::ProgressBar::new();
    bar.add_css_class("cg-progress");
    bar.add_css_class("cg-files-progress");
    root.append(&bar);
    let detail = lbl("", &["cg-files-count-small", "cg-ink-muted"]);
    detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
    root.append(&detail);
    TransferRow { root, name, rate, detail, bar }
}

// MARK: Page styles

/// Page-local styles on top of the Lens sheet (colours come from its `@cg_*` names).
const CSS: &str = r#"
.cg-files-readout { font-size: 58px; font-weight: 600; letter-spacing: -2.4px; font-feature-settings: "tnum"; }
.cg-files-unit { font-size: 24px; font-weight: 500; letter-spacing: -0.3px; }
.cg-files-count { font-size: 13px; font-weight: 600; font-feature-settings: "tnum"; }
.cg-files-count-small { font-size: 12px; font-weight: 500; font-feature-settings: "tnum"; }
.cg-files-failed { color: @cg_error; }
entry.cg-files-search {
  min-height: 44px; border-radius: 999px; padding: 0 14px; border: none; box-shadow: inset 0 1px 2px @cg_shade;
  background-color: @cg_tile; color: @cg_ink;
}
entry.cg-files-search:focus-within { box-shadow: inset 0 0 0 2px @cg_lens_accent; }
button.cg-files-thumb { padding: 6px; border-radius: 24px; border: none; box-shadow: none; background: none; }
button.cg-files-thumb:hover { background-color: @cg_state_hover; }
button.cg-files-thumb:active { background-color: @cg_state_pressed; }
button.cg-files-thumb:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
button.cg-files-thumb .fl-frame { border-radius: 18px; }
progressbar.cg-files-progress > trough, progressbar.cg-files-progress > trough > progress { min-height: 6px; }
.cg-files-warn { padding: 14px 16px; border-radius: 18px; background-color: alpha(@cg_error, 0.14); color: @cg_ink_strong; }
button.cg-ibtn.fl-small { min-width: 32px; min-height: 32px; padding: 0; }
button.fl-crumb {
  min-height: 36px; padding: 0 8px; border-radius: 999px; border: none; box-shadow: none; background: none;
  color: @cg_ink_muted; font-weight: 500; font-size: 15px;
}
button.fl-crumb:hover { background-color: alpha(@cg_ink, 0.08); color: @cg_ink; }
.fl-tight { border-spacing: 5px; }
.fl-tight button.cg-chip { padding-left: 9px; padding-right: 9px; }
.fl-here { font-size: 15px; font-weight: 600; color: @cg_ink_strong; padding: 0 8px; }
.fl-head { padding: 6px 18px 4px 18px; border-bottom: 1px solid alpha(@cg_ink, 0.07); }
button.fl-col {
  min-height: 30px; padding: 0; border: none; box-shadow: none; background: none; border-radius: 8px;
  font-size: 12.5px; font-weight: 600; color: @cg_ink_faint;
}
button.fl-col:hover, button.fl-col.fl-on { color: @cg_ink; }
.fl-col-label { font-size: 12.5px; font-weight: 600; color: @cg_ink_faint; }
listview.fl-list { padding: 6px 8px; }
listview.fl-list > row { padding: 0; border-radius: 12px; margin: 0; background: none; }
.fl-row { padding: 7px 10px; }
gridview.fl-grid { padding: 14px; border-spacing: 4px; }
gridview.fl-grid > child { padding: 6px; border-radius: 18px; background: none; }
listview.fl-list > row:hover, gridview.fl-grid > child:hover { background-color: alpha(@cg_ink, 0.05); }
listview.fl-list > row:selected, gridview.fl-grid > child:selected { background-color: @cg_accent_soft; }
listview.fl-list > row:selected:hover, gridview.fl-grid > child:selected:hover { background-color: alpha(@cg_lens_accent, 0.26); }
listview.fl-list > row:focus-visible, gridview.fl-grid > child:focus-visible {
  outline: 2px solid @cg_lens_accent; outline-offset: -2px;
}
gridview.fl-grid > rubberband { background-color: alpha(@cg_lens_accent, 0.16); border: 1px solid @cg_lens_accent; border-radius: 6px; }
.fl-name { font-size: 14px; font-weight: 500; color: @cg_ink; }
.fl-dim { font-size: 12.5px; color: @cg_ink_muted; }
.fl-frame { border-radius: 12px; background-color: alpha(@cg_ink, 0.06); color: @cg_ink_muted; }
.fl-tile .fl-frame { border-radius: 18px; }
.fl-folder .fl-frame { background-color: alpha(@cg_lens_accent, 0.14); color: @cg_accent_soft_ink; }
.fl-target { background-color: alpha(@cg_lens_accent, 0.28); border-radius: 12px; }
.fl-foot { min-height: 48px; padding: 0 14px 0 18px; border-top: 1px solid alpha(@cg_ink, 0.07); }
button.fl-crumb:focus-visible, button.fl-col:focus-visible {
  outline: 2px solid @cg_lens_accent; outline-offset: 0;
}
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

// MARK: Sample content (CONDUIT_DEMO=1 only; every name reads as a sample)

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_as_high_as_its_rows() {
        let room = |n, alone| list_room(690, 210, alone, list_height(n), 0);
        assert_eq!(room(3, false), 3 * ROW_PX + 12);
        assert_eq!(room(10_000, false), 480);
        assert_eq!(room(3, true), 480);
        // Tall windows: capped, but never under 60 % of the view.
        assert_eq!(list_room(1300, 210, false, list_height(500), 0), 780);
        assert_eq!(grid_height(5, 760), grid_height(1, 760));
        assert!(grid_height(6, 760) > grid_height(5, 760));
    }

    #[test]
    fn photos_fill_two_rows_or_one() {
        assert_eq!((photo_cell(0, 1), photo_cell(9, 1)), ((0, 0), (9, 0)));
        assert_eq!((photo_cell(4, 2), photo_cell(5, 2), photo_cell(9, 2)), ((4, 0), (0, 1), (4, 1)));
    }
}
