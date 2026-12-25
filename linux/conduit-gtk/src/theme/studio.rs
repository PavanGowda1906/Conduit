//! "Wallpaper & Style" in Settings (port of `UI/ThemeStudioCard.swift`): where the colours come from (a
//! theme, or the phone's Material You palette), the theme itself (the five Material You seeds, the bundled
//! Ghostty terminal themes with search and a dark / light filter, or the user's own theme files), the accent
//! hue of a terminal theme, light or dark, and the look (Pixel, or Liquid Glass and how tinted it is). Every
//! control writes through [`ThemeStore`] (the look through the design store); the stores re-apply and call
//! back.

use super::color::Rgb;
use super::roles::{resolved_accent, MonetPreset, ThemeAccent};
use super::store::{Appearance, DynamicSource, StaticTheme, ThemeStore};
use super::library::UserTheme;
use super::terminal::{self, Catalog, ModeFilter, TerminalTheme};
use crate::design::glass::{GlassLevel, GlassMode};
use crate::design::icon::{self, sym};
use crate::design::widgets::lens::SegmentedControl;
use crate::design::widgets::pixel::{toggle_class, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::design::DesignStore;
use crate::ui::settings::{card_head, ensure_css, flow, page_card, wrap_label};
use crate::ui::Ctx;
use adw::prelude::*;
use gtk::gio;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Rows shown at once; the search narrows the rest.
const MAX_LIST_ROWS: usize = 250;
/// The most height the list of the user's own themes takes, and one of its rows.
const MY_LIST_H: i32 = 280;
const MY_ROW_H: i32 = 57;
const TABS: [&str; 3] = ["Material You", "Terminal Themes", "My Themes"];
const FILTERS: [(ModeFilter, &str, &str); 3] =
    [(ModeFilter::All, "", "All"), (ModeFilter::Dark, sym::DARK_MODE, "Dark"), (ModeFilter::Light, "light_mode", "Light")];

/// The place in [`TABS`] of the kind of theme `t` is.
fn tab_of(t: &StaticTheme) -> usize {
    match t {
        StaticTheme::Monet(_) => 0,
        StaticTheme::Terminal(_) => 1,
        StaticTheme::Custom(_) => 2,
    }
}

/// A list of themes and what choosing each row means.
struct ThemeList {
    list: gtk::ListBox,
    /// `None` for a file that is no theme.
    keys: RefCell<Vec<Option<StaticTheme>>>,
    /// The catalog it was built from, to rebuild only when that changes.
    built: RefCell<Weak<Catalog>>,
}

impl ThemeList {
    /// The list and the well it scrolls in, `height` tall.
    fn new(height: i32) -> (ThemeList, gtk::ScrolledWindow) {
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("cs-theme-list");
        let well = gtk::ScrolledWindow::new();
        well.add_css_class("cs-well");
        well.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        // The page gives it its least height, not the one it would like.
        well.set_min_content_height(height);
        well.set_child(Some(&list));
        (ThemeList { list, keys: RefCell::default(), built: RefCell::new(Weak::new()) }, well)
    }

    fn stale(&self, catalog: &Rc<Catalog>) -> bool {
        self.built.borrow().upgrade().is_none_or(|c| !Rc::ptr_eq(&c, catalog))
    }

    fn fill(&self, catalog: &Rc<Catalog>, rows: impl Iterator<Item = (gtk::ListBoxRow, Option<StaticTheme>)>) {
        self.list.remove_all();
        self.built.replace(Rc::downgrade(catalog));
        let mut keys = Vec::new();
        for (row, key) in rows {
            self.list.append(&row);
            keys.push(key);
        }
        self.keys.replace(keys);
    }

    fn mark(&self, current: &StaticTheme) {
        for (i, k) in self.keys.borrow().iter().enumerate() {
            if let Some(row) = self.list.row_at_index(i as i32) {
                toggle_class(&row, "cs-selected", k.as_ref() == Some(current));
            }
        }
    }

    fn connect_picked(&self, studio: &Rc<Studio>, of: fn(&Studio) -> &ThemeList) {
        let w = Rc::downgrade(studio);
        self.list.connect_row_activated(move |_, row| {
            let Some(s) = w.upgrade() else { return };
            let key = usize::try_from(row.index()).ok().and_then(|i| of(&s).keys.borrow().get(i).cloned().flatten());
            if let Some(k) = key {
                s.store.set_static_theme(k);
            }
        });
    }
}

struct Studio {
    ctx: Ctx,
    store: Rc<ThemeStore>,
    design: Rc<DesignStore>,
    syncing: Cell<bool>,
    accent_word: gtk::Label,
    dynamic: Rc<SegmentedControl>,
    dynamic_icon: gtk::Widget,
    dynamic_note: gtk::Label,
    reread: gtk::Button,
    theme_word: gtk::Label,
    theme_name: gtk::Label,
    fallback_note: gtk::Label,
    tabs: Rc<SegmentedControl>,
    pages: gtk::Stack,
    /// Seed, button, tick and name.
    swatches: Vec<(MonetPreset, gtk::Button, gtk::Widget, gtk::Label)>,
    search: gtk::SearchEntry,
    filters: Vec<gtk::ToggleButton>,
    bundled: ThemeList,
    bundled_note: gtk::Label,
    /// The theme in use when its tab was opened stands first, so that it is in sight.
    first: RefCell<Option<StaticTheme>>,
    mine: ThemeList,
    mine_well: gtk::ScrolledWindow,
    mine_empty: gtk::Box,
    accent_part: gtk::Box,
    accents: Vec<(ThemeAccent, gtk::ToggleButton, gtk::DrawingArea, Rc<Cell<Rgb>>)>,
    appearance: Rc<SegmentedControl>,
    appearance_note: gtk::Label,
    look: Rc<SegmentedControl>,
    /// Shown while the look is Liquid Glass and this desktop can show it.
    tint_part: gtk::Box,
    tint: gtk::Scale,
    look_note: gtk::Label,
}

/// The "Wallpaper & Style" card for the Settings page.
pub fn card(ctx: &Ctx, store: &Rc<ThemeStore>) -> gtk::Widget {
    ensure_css();
    install_css();
    let design = crate::design::install(ctx);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 22);

    // ---- Head ----
    let chip = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    chip.add_css_class("cs-status");
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("cs-accent-dot");
    dot.set_valign(gtk::Align::Center);
    let accent_word = text("", &["cg-numeric", "cg-accent-ink"]);
    chip.append(&dot);
    chip.append(&accent_word);
    col.append(&card_head(sym::PALETTE, "Wallpaper & Style", "Dynamic color, terminal themes and your own rice", &chip));

    // ---- Dynamic color ----
    let (part, _) = self::part("DYNAMIC COLOR", 10);
    let dynamic = segments("Dynamic color", &DynamicSource::ALL.map(DynamicSource::display_name));
    shrinks(dynamic.root.upcast_ref());
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dynamic_icon = icon::icon(sym::PALETTE, 16, false);
    let dynamic_note = wrap_label("", &["cg-body", "cg-ink-muted"]);
    line.append(&dynamic_icon);
    line.append(&dynamic_note);
    dynamic_note.set_hexpand(true);
    let reread = PillButton::new("refresh", "Re-read", Role::Surface).button;
    reread.set_tooltip_text(Some("Read the current wallpaper again"));
    reread.set_valign(gtk::Align::Center);
    line.append(&reread);
    part.append(&dynamic.root);
    part.append(&line);
    col.append(&part);

    // ---- Theme, or what shows without the phone's colours ----
    let (part, theme_word) = self::part("THEME", 12);
    let theme_name = text("", &["cg-label", "cg-accent-ink"]);
    theme_name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    if let Some(head) = theme_word.parent().and_downcast::<gtk::Box>() {
        head.append(&theme_name);
    }
    let fallback_note = small("");
    let tabs = segments("Kind of theme", &TABS);
    shrinks(tabs.root.upcast_ref());
    let pages = gtk::Stack::new();
    pages.set_vhomogeneous(false);
    pages.set_hhomogeneous(false);
    pages.set_transition_type(gtk::StackTransitionType::Crossfade);
    for w in [fallback_note.upcast_ref::<gtk::Widget>(), tabs.root.upcast_ref(), pages.upcast_ref()] {
        part.append(w);
    }
    col.append(&part);

    let seeds = chips_box(14);
    let swatches: Vec<_> = MonetPreset::ALL
        .into_iter()
        .map(|p| {
            let (b, tick, name) = swatch_button(p);
            seeds.append(&b);
            (p, b, tick, name)
        })
        .collect();
    not_focusable(&seeds);
    pages.add_child(&seeds);

    let browser = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    flow(&bar);
    let search = gtk::SearchEntry::new();
    search.set_hexpand(true);
    search.add_css_class("cs-entry");
    set_accessible_label(&search, "Search themes", false);
    bar.append(&search);
    let chips = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let mut filters: Vec<gtk::ToggleButton> = Vec::new();
    for (_, symbol, label) in FILTERS {
        let b = chip_button(label, (!symbol.is_empty()).then(|| icon::icon(symbol, 15, false)).as_ref());
        b.set_group(filters.first());
        chips.append(&b);
        filters.push(b);
    }
    if let Some(all) = filters.first() {
        all.set_active(true);
    }
    bar.append(&chips);
    let (bundled, well) = ThemeList::new(320);
    let bundled_note = small("");
    browser.append(&bar);
    browser.append(&well);
    browser.append(&bundled_note);
    browser.append(&small(&format!("{} Each theme sets its own light or dark background.", terminal::ATTRIBUTION)));
    pages.add_child(&browser);

    let own = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    flow(&buttons);
    let import = PillButton::new("upload_file", "Import Theme…", Role::Primary).button;
    let open = PillButton::new("folder_open", "Open Themes Folder", Role::Surface).button;
    let reload = PillButton::new("refresh", "Reload", Role::Surface).button;
    for b in [&import, &open, &reload] {
        b.set_halign(gtk::Align::Start);
        buttons.append(b);
    }
    let (mine, mine_well) = ThemeList::new(MY_LIST_H);
    let folder = terminal::user_themes_folder().map_or_else(|| "~/.config/conduit/themes".to_owned(), |p| tilde(&p));
    let ghostty = terminal::ghostty_themes_folder().map_or_else(|| "~/.config/ghostty/themes".to_owned(), |p| tilde(&p));
    let mine_empty = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for c in ["cs-well", "cs-pad"] {
        mine_empty.add_css_class(c);
    }
    mine_empty.append(&wrap_label("No theme files yet", &["cg-row-title", "cg-ink"]));
    mine_empty.append(&wrap_label(
        &format!("Import a file or drop one into {folder}. Run pywal and its colors appear here automatically."),
        &["cg-body", "cg-ink-muted"],
    ));
    for w in [buttons.upcast_ref::<gtk::Widget>(), mine_well.upcast_ref(), mine_empty.upcast_ref()] {
        own.append(w);
    }
    own.append(&small(&format!(
        "Reads Ghostty, kitty, Alacritty (TOML/YAML), pywal colors.json, base16/base24 YAML, Xresources, iTerm2 .itermcolors and Windows Terminal JSON. Files in {folder}, {ghostty} and the pywal cache re-apply live when they change."
    )));
    pages.add_child(&own);

    // ---- Accent of a terminal theme ----
    let (accent_part, _) = self::part("ACCENT", 10);
    let hues = chips_box(8);
    let mut accents: Vec<(ThemeAccent, gtk::ToggleButton, gtk::DrawingArea, Rc<Cell<Rgb>>)> = Vec::new();
    for a in ThemeAccent::ALL {
        let hue = Rc::new(Cell::new(Rgb::BLACK));
        let dot = dots(12, 1, {
            let hue = Rc::clone(&hue);
            move |_| hue.get()
        });
        let b = chip_button(a.display_name(), Some(dot.upcast_ref()));
        b.set_group(accents.first().map(|(_, b, ..)| b));
        hues.append(&b);
        accents.push((a, b, dot, hue));
    }
    not_focusable(&hues);
    accent_part.append(&hues);
    accent_part.append(&small("Which of the theme's ANSI colors becomes the app accent. Auto prefers blue."));
    col.append(&accent_part);

    // ---- Appearance ----
    let (part, _) = self::part("APPEARANCE", 10);
    let appearance = segments("Appearance", &Appearance::ALL.map(Appearance::display_name));
    let appearance_note = small("");
    part.append(&appearance.root);
    part.append(&appearance_note);
    col.append(&part);

    // ---- Look ----
    let (part, _) = self::part("LOOK", 10);
    let look = segments("Look", &GlassMode::ALL.map(GlassMode::display_name));
    let (tint_part, tint) = tint_slider();
    let look_note = small("");
    for w in [look.root.upcast_ref::<gtk::Widget>(), tint_part.upcast_ref(), look_note.upcast_ref()] {
        part.append(w);
    }
    col.append(&part);

    let studio = Rc::new(Studio {
        ctx: ctx.clone(),
        store: Rc::clone(store),
        design: Rc::clone(&design),
        syncing: Cell::new(false),
        accent_word,
        dynamic,
        dynamic_icon,
        dynamic_note,
        reread,
        theme_word,
        theme_name,
        fallback_note,
        tabs,
        pages,
        swatches,
        search,
        filters,
        bundled,
        bundled_note,
        first: RefCell::default(),
        mine,
        mine_well,
        mine_empty,
        accent_part,
        accents,
        appearance,
        appearance_note,
        look,
        tint_part,
        tint,
        look_note,
    });
    studio.wire(&import, &open, &reload);
    studio.tabs.set_selected(tab_of(&store.static_theme()));
    studio.show_tab();
    studio.sync();

    let weak = Rc::downgrade(&studio);
    store.connect_changed(move || {
        if let Some(s) = weak.upgrade() {
            s.sync();
        }
    });
    let weak = Rc::downgrade(&studio);
    design.connect_changed(move || {
        if let Some(s) = weak.upgrade() {
            s.sync_look();
        }
    });
    let root = page_card(&col);
    // The card owns the studio: dropped with its handlers when it is destroyed.
    let keep = RefCell::new(Some(studio));
    root.connect_destroy(move |_| {
        keep.borrow_mut().take();
    });
    root.upcast()
}

/// A part of the card under its name, and the name.
fn part(title: &str, gap: i32) -> (gtk::Box, gtk::Label) {
    let b = gtk::Box::new(gtk::Orientation::Vertical, gap);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let t = text(title, &["cg-caption", "cg-ink-muted"]);
    t.set_hexpand(true);
    head.append(&t);
    b.append(&head);
    (b, t)
}

fn small(s: &str) -> gtk::Label {
    wrap_label(s, &["cg-caption", "cg-ink-muted"])
}

fn segments(name: &str, labels: &[&str]) -> Rc<SegmentedControl> {
    let seg = SegmentedControl::new(labels, 0);
    set_accessible_label(&seg.root, name, false);
    seg
}

/// Lets the words of a control be cut off where there is no room for them.
fn shrinks(w: &gtk::Widget) {
    if let Some(l) = w.downcast_ref::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        shrinks(&c);
        child = c.next_sibling();
    }
}

/// Buttons in a line, or in more where there is no room.
fn chips_box(gap: u32) -> gtk::FlowBox {
    let f = gtk::FlowBox::new();
    f.add_css_class("px-tiles");
    f.set_selection_mode(gtk::SelectionMode::None);
    f.set_halign(gtk::Align::Start);
    f.set_column_spacing(gap);
    f.set_row_spacing(gap);
    f.set_max_children_per_line(7);
    f
}

/// Only the buttons take the focus, not the cells around them.
fn not_focusable(f: &gtk::FlowBox) {
    let mut child = f.first_child();
    while let Some(c) = child {
        c.set_focusable(false);
        child = c.next_sibling();
    }
}

fn chip_button(label: &str, before: Option<&gtk::Widget>) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::new();
    b.add_css_class("cg-chip");
    b.set_valign(gtk::Align::Center);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if let Some(w) = before {
        row.append(w);
    }
    row.append(&gtk::Label::new(Some(label)));
    b.set_child(Some(&row));
    set_accessible_label(&b, label, false);
    b
}

/// A seed's button, its tick and its name.
fn swatch_button(p: MonetPreset) -> (gtk::Button, gtk::Widget, gtk::Label) {
    let ring = gtk::CenterBox::new();
    ring.add_css_class("cs-swatch-ring");
    ring.set_center_widget(Some(&swatch_circle(p.swatch(), 44)));
    let over = gtk::Overlay::new();
    over.set_child(Some(&ring));
    over.set_halign(gtk::Align::Center);
    let tick = gtk::CenterBox::new();
    tick.add_css_class("cs-swatch-tick");
    tick.set_halign(gtk::Align::Center);
    tick.set_valign(gtk::Align::Center);
    tick.set_center_widget(Some(&icon::icon(sym::CHECK, 14, true)));
    over.add_overlay(&tick);
    let name = gtk::Label::new(Some(p.display_name()));
    name.add_css_class("cg-caption");
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    col.append(&over);
    col.append(&name);
    let b = gtk::Button::new();
    b.add_css_class("cs-swatch");
    b.set_child(Some(&col));
    set_accessible_label(&b, p.display_name(), false);
    (b, tick.upcast(), name)
}

/// One theme: "Aa" in its colours, its name, its six hues and a tick while it is in use.
fn theme_row(t: &TerminalTheme, file: Option<&UserTheme>) -> gtk::ListBoxRow {
    let (bg, fg) = (t.background, t.foreground);
    let paper = gtk::DrawingArea::new();
    paper.set_content_width(44);
    paper.set_content_height(30);
    paper.set_draw_func(move |_, cr, w, h| {
        let (w, h, r, pi) = (f64::from(w), f64::from(h), 10.0, std::f64::consts::PI);
        cr.arc(w - r, r, r, -0.5 * pi, 0.0);
        cr.arc(w - r, h - r, r, 0.0, 0.5 * pi);
        cr.arc(r, h - r, r, 0.5 * pi, pi);
        cr.arc(r, r, r, pi, 1.5 * pi);
        cr.close_path();
        cr.set_source_rgb(bg.r, bg.g, bg.b);
        let _ = cr.fill();
    });
    let letters = text("Aa", &["cg-numeric", "cg-label"]);
    letters.set_halign(gtk::Align::Center);
    let part = |v: f64| (v.clamp(0.0, 1.0) * 65535.0) as u16;
    let ink = gtk::pango::AttrList::new();
    ink.insert(gtk::pango::AttrColor::new_foreground(part(fg.r), part(fg.g), part(fg.b)));
    letters.set_attributes(Some(&ink));
    let sample = gtk::Overlay::new();
    sample.set_child(Some(&paper));
    sample.add_overlay(&letters);
    sample.set_valign(gtk::Align::Center);

    let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Center);
    let line = |s: &str, classes: &[&str]| {
        let l = text(s, classes);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        words.append(&l);
    };
    line(&t.name, &["cg-row-title"]);
    if let Some(f) = file {
        if f.live {
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if let Some(name) = words.first_child() {
                words.remove(&name);
                head.append(&name);
            }
            let badge = text("LIVE", &["cg-numeric", "cs-live"]);
            badge.set_valign(gtk::Align::Center);
            head.append(&badge);
            words.append(&head);
        }
        line(&f.caption(), &["cg-caption", "cg-ink-muted"]);
    }
    let hues: Vec<Rgb> = t.ansi[1..7].to_vec();
    let tick = icon::icon(sym::CHECK, 16, true);
    tick.add_css_class("cs-theme-tick");

    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    for w in [sample.upcast_ref::<gtk::Widget>(), words.upcast_ref(), dots(11, 6, move |i| hues[i]).upcast_ref(), &tick] {
        b.append(w);
    }
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&b));
    row.set_tooltip_text(Some(&match file {
        Some(f) => f.path.display().to_string(),
        None => format!("{} · {} background", t.name, if t.is_dark() { "dark" } else { "light" }),
    }));
    set_accessible_label(&row, &t.name, false);
    row
}

/// A file that is no theme: its name and why.
fn broken_row(f: &UserTheme) -> gtk::ListBoxRow {
    let sign = icon::icon("warning", 18, true);
    sign.set_size_request(44, -1);
    sign.add_css_class("px-warn");
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    words.set_hexpand(true);
    words.append(&wrap_label(&f.file_name(), &["cg-row-title"]));
    words.append(&wrap_label(&f.caption(), &["cg-caption", "px-warn"]));
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.append(&sign);
    b.append(&words);
    let row = gtk::ListBoxRow::new();
    row.set_child(Some(&b));
    row.set_activatable(false);
    row.set_tooltip_text(Some(&f.path.display().to_string()));
    set_accessible_label(&row, &format!("{}, {}", f.file_name(), f.caption()), false);
    row
}

/// `n` dots of `px` side by side, with a hairline that tells them from what is behind.
fn dots(px: i32, n: i32, color: impl Fn(usize) -> Rgb + 'static) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(px * n + 4 * (n - 1));
    area.set_content_height(px);
    area.set_valign(gtk::Align::Center);
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |area, cr, _, h| {
        let r = f64::from(px) / 2.0;
        let ink = area.color();
        cr.set_line_width(1.0);
        for i in 0..n {
            let c = color(i as usize);
            cr.set_source_rgb(c.r, c.g, c.b);
            cr.arc(r + f64::from(i * (px + 4)), f64::from(h) / 2.0, r - 0.5, 0.0, std::f64::consts::TAU);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(ink.red().into(), ink.green().into(), ink.blue().into(), 0.35);
            let _ = cr.stroke();
        }
    });
    area
}

/// How tinted the glass is: from clear to almost solid.
fn tint_slider() -> (gtk::Box, gtk::Scale) {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    b.set_size_request(280, -1);
    b.set_halign(gtk::Align::Start);
    b.append(&text("Glass", &["cg-label", "cg-ink"]));
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
    scale.add_css_class("cs-slider");
    scale.set_draw_value(false);
    set_accessible_label(&scale, "Glass, from clear to tinted", false);
    b.append(&scale);
    let ends = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let clear = small("Clear");
    clear.set_hexpand(true);
    ends.append(&clear);
    ends.append(&small("Tinted"));
    b.append(&ends);
    (b, scale)
}

impl Studio {
    /// Calls `f` for what the user does, not for [`sync`](Self::sync).
    fn on(self: &Rc<Self>, f: impl Fn(&Rc<Studio>, usize) + 'static) -> impl Fn(usize) + 'static {
        let w = Rc::downgrade(self);
        move |i| {
            if let Some(s) = w.upgrade().filter(|s| !s.syncing.get()) {
                f(&s, i);
            }
        }
    }

    fn wire(self: &Rc<Self>, import: &gtk::Button, open: &gtk::Button, reload: &gtk::Button) {
        self.appearance.connect_changed(self.on(|s, i| {
            if let Some(a) = Appearance::ALL.get(i) {
                s.store.set_appearance(*a);
            }
        }));
        self.look.connect_changed(self.on(|s, i| {
            if let Some(m) = GlassMode::ALL.get(i) {
                s.design.set_mode(*m);
                s.sync_look();
            }
        }));
        self.dynamic.connect_changed(self.on(|s, i| {
            if let Some(d) = DynamicSource::ALL.get(i) {
                s.store.set_dynamic_source(*d);
            }
        }));
        self.tabs.connect_changed(self.on(|s, _| s.show_tab()));
        let tinted = self.on(|s, percent| s.design.set_tint(percent as f64 / 100.0));
        self.tint.connect_value_changed(move |scale| tinted(scale.value().round() as usize));

        for (i, (_, b, ..)) in self.swatches.iter().enumerate() {
            let picked = self.on(|s, i| {
                if let Some((p, ..)) = s.swatches.get(i) {
                    s.store.set_static_theme(StaticTheme::Monet(*p));
                }
            });
            b.connect_clicked(move |_| picked(i));
        }
        for (i, (_, b, ..)) in self.accents.iter().enumerate() {
            let picked = self.on(|s, i| {
                if let Some((a, ..)) = s.accents.get(i) {
                    s.store.set_accent(*a);
                }
            });
            b.connect_toggled(move |b| {
                if b.is_active() {
                    picked(i);
                }
            });
        }
        for b in &self.filters {
            let changed = self.on(|s, _| s.sync_lists(true));
            b.connect_toggled(move |b| {
                if b.is_active() {
                    changed(0);
                }
            });
        }
        let changed = self.on(|s, _| s.sync_lists(true));
        self.search.connect_search_changed(move |_| changed(0));
        self.bundled.connect_picked(self, |s| &s.bundled);
        self.mine.connect_picked(self, |s| &s.mine);

        let reread = self.on(|s, _| s.store.reread_wallpaper());
        self.reread.connect_clicked(move |_| reread(0));

        let w = Rc::downgrade(self);
        import.connect_clicked(move |_| {
            if let Some(s) = w.upgrade() {
                s.import();
            }
        });
        let ctx = self.ctx.clone();
        let store = Rc::clone(&self.store);
        open.connect_clicked(move |_| open_folder(&ctx, &store));
        let w = Rc::downgrade(self);
        reload.connect_clicked(move |_| {
            if let Some(s) = w.upgrade() {
                s.store.reload_catalog();
            }
        });
    }

    /// Asks for a theme file, copies it into the user's folder and puts it on.
    fn import(self: &Rc<Self>) {
        let Some(folder) = terminal::user_themes_folder() else { return };
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Import Theme");
        dialog.set_accept_label(Some("Import"));
        let config = folder.parent().and_then(|p| p.parent()).filter(|p| p.is_dir());
        dialog.set_initial_folder(config.map(gio::File::for_path).as_ref());
        let (w, ctx) = (Rc::downgrade(self), self.ctx.clone());
        dialog.open(ctx.front_window().as_ref(), gio::Cancellable::NONE, move |r| {
            let Some(source) = r.ok().and_then(|f| f.path()) else { return };
            let ctx2 = ctx.clone();
            let file = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ctx.hub.spawn_blocking(
                move || terminal::import_theme(&source, &folder),
                move |copy| match (copy, w.upgrade()) {
                    (Ok(path), Some(s)) => {
                        s.store.reload_catalog();
                        s.store.set_static_theme(StaticTheme::Custom(path));
                    }
                    (Err(why), _) => ctx2.toast(&format!("Couldn't import {file}: {why}")),
                    (Ok(_), None) => {}
                },
            );
        });
    }

    /// Shows the chosen tab; the lists are made when theirs is first looked at.
    fn show_tab(&self) {
        let tab = self.tabs.selected().unwrap_or(0);
        if let Some(p) = self.pages.pages().item(tab as u32).and_downcast::<gtk::StackPage>() {
            self.pages.set_visible_child(&p.child());
        }
        if tab > 0 {
            self.store.ensure_catalog();
            self.first.replace(Some(self.store.static_theme()));
            self.sync_lists(true);
        }
    }

    /// The look, and how tinted the glass is or why there is none.
    fn sync_look(&self) {
        let was = self.syncing.replace(true);
        let mode = self.design.mode();
        if let Some(i) = GlassMode::ALL.iter().position(|m| *m == mode).filter(|i| self.look.selected() != Some(*i)) {
            self.look.set_selected(i);
        }
        let glass = self.design.level() == GlassLevel::Glass;
        self.tint_part.set_visible(glass);
        self.look_note.set_visible(mode == GlassMode::On && !glass);
        self.look_note.set_text(self.design.explanation());
        let percent = (self.design.tint() * 100.0).round();
        if (self.tint.value() - percent).abs() > 0.5 {
            self.tint.set_value(percent);
        }
        self.accent_word.set_text(&format!("Accent {}", self.design.lens().accent.hex().to_uppercase()));
        self.syncing.set(was);
    }

    /// The terminal theme in use, once the catalog has it.
    fn terminal_theme(&self) -> Option<TerminalTheme> {
        let catalog = self.store.catalog();
        match self.store.static_theme() {
            StaticTheme::Monet(_) => None,
            StaticTheme::Terminal(name) => catalog.find_bundled(&name).cloned(),
            StaticTheme::Custom(path) => catalog.find_user(&path).cloned(),
        }
    }

    fn sync(&self) {
        let was = self.syncing.replace(true);
        let store = &self.store;
        let theme = store.static_theme();
        let terminal = self.terminal_theme();

        let source = store.dynamic_source();
        if let Some(i) = DynamicSource::ALL.iter().position(|d| *d == source).filter(|i| self.dynamic.selected() != Some(*i)) {
            self.dynamic.set_selected(i);
        }
        let dynamic = source != DynamicSource::Off;
        icon::set_symbol(&self.dynamic_icon, source.symbol());
        let live = store.is_dynamic_active();
        icon::set_fill(&self.dynamic_icon, if live { 1.0 } else { 0.0 });
        toggle_class(&self.dynamic_icon, "cg-accent-ink", live);
        self.dynamic_note.set_text(&store.status_line());
        self.reread.set_visible(source == DynamicSource::Wallpaper);

        self.theme_word.set_text(if dynamic { "FALLBACK THEME" } else { "THEME" });
        self.fallback_note.set_visible(dynamic);
        let source = source.display_name().to_lowercase();
        self.fallback_note.set_text(&format!("Shown whenever {source} colors aren't available."));
        self.theme_name.set_text(&match (&theme, &terminal) {
            (StaticTheme::Monet(p), _) => p.display_name().to_owned(),
            (_, Some(t)) => t.name.clone(),
            (StaticTheme::Terminal(name), None) => name.clone(),
            (StaticTheme::Custom(p), None) => p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        });
        for (p, _, tick, name) in &self.swatches {
            let on = theme == StaticTheme::Monet(*p);
            tick.set_visible(on);
            toggle_class(name, "cg-accent-ink", on);
            toggle_class(name, "cg-ink-muted", !on);
        }

        self.accent_part.set_visible(terminal.is_some());
        if let Some(t) = &terminal {
            for (a, b, dot, hue) in &self.accents {
                hue.set(resolved_accent(t, *a));
                dot.queue_draw();
                b.set_active(*a == store.accent());
            }
        }

        if let Some(i) = Appearance::ALL.iter().position(|a| *a == store.appearance()).filter(|i| self.appearance.selected() != Some(*i)) {
            self.appearance.set_selected(i);
        }
        let forced = store.active().and_then(|a| a.forced_dark.map(|dark| (a.name, dark)));
        self.appearance.root.set_sensitive(forced.is_none());
        self.appearance_note.set_visible(forced.is_some());
        if let Some((name, dark)) = forced {
            let word = if dark { "dark" } else { "light" };
            self.appearance_note.set_text(&format!("{name} has a {word} background, so it sets the appearance."));
        }
        self.syncing.set(was);
        self.sync_look();
        self.sync_lists(false);
    }

    /// Fills the list of the tab in sight when its catalog or (`force`) the search changed, and marks the
    /// theme in use.
    fn sync_lists(&self, force: bool) {
        let catalog = self.store.catalog();
        let current = self.store.static_theme();
        match self.tabs.selected() {
            Some(1) => {
                if force || self.bundled.stale(&catalog) {
                    self.fill_bundled(&catalog);
                }
                self.bundled.mark(&current);
            }
            Some(2) => {
                if force || self.mine.stale(&catalog) {
                    self.mine.fill(&catalog, catalog.user.themes.iter().map(|f| match &f.theme {
                        Ok((t, _)) => (theme_row(t, Some(f)), Some(StaticTheme::Custom(f.path.clone()))),
                        Err(_) => (broken_row(f), None),
                    }));
                    let count = catalog.user_count();
                    self.mine_well.set_min_content_height((count.min(100) as i32 * MY_ROW_H + 12).min(MY_LIST_H));
                    let any = count > 0;
                    self.mine_well.set_visible(any);
                    self.mine_empty.set_visible(!any);
                }
                self.mine.mark(&current);
            }
            _ => {}
        }
    }

    fn fill_bundled(&self, catalog: &Rc<Catalog>) {
        self.search.set_placeholder_text(Some(&format!("Search {} themes (Catppuccin, Gruvbox, Nord…)", catalog.bundled_count())));
        let filter = self.filters.iter().position(|b| b.is_active()).and_then(|i| FILTERS.get(i)).map_or(ModeFilter::All, |f| f.0);
        let query = self.search.text();
        let mut hits = catalog.search(query.as_str(), filter);
        if let Some(StaticTheme::Terminal(first)) = &*self.first.borrow() {
            hits.sort_by_key(|t| t.name != *first);
        }
        let rows = hits.iter().take(MAX_LIST_ROWS);
        self.bundled.fill(catalog, rows.map(|t| (theme_row(t, None), Some(StaticTheme::Terminal(t.name.clone())))));
        self.bundled_note.set_visible(hits.is_empty() || hits.len() > MAX_LIST_ROWS);
        self.bundled_note.set_text(&if hits.len() > MAX_LIST_ROWS {
            format!("Showing {MAX_LIST_ROWS} of {}. Search to narrow the list.", hits.len())
        } else if self.store.catalog_loaded() || catalog.bundled_count() > 0 {
            format!("No themes match “{}”.", query.trim())
        } else {
            "Loading themes…".to_owned()
        });
    }
}

fn open_folder(ctx: &Ctx, store: &Rc<ThemeStore>) {
    let Some(folder) = terminal::user_themes_folder() else { return };
    let (c, store, target) = (ctx.clone(), Rc::clone(store), folder.clone());
    ctx.hub.spawn_blocking(
        move || std::fs::create_dir_all(&target).is_ok(),
        move |ok| {
            if !ok {
                return c.toast("Couldn't create the themes folder");
            }
            // It may be new, and is followed from now on.
            store.reload_catalog();
            let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&folder)));
            let c2 = c.clone();
            launcher.launch(c.front_window().as_ref(), gio::Cancellable::NONE, move |r| {
                if r.is_err() {
                    c2.toast("No file manager could open the themes folder");
                }
            });
        },
    );
}

fn tilde(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

/// A four-quadrant PixelOS seed circle.
fn swatch_circle(colors: [Rgb; 4], size: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_accessible_role(gtk::AccessibleRole::Presentation);
    area.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let r = cx.min(cy);
        let pi = std::f64::consts::PI;
        // top-left, top-right, bottom-left, bottom-right
        let arcs = [(pi, 1.5 * pi), (1.5 * pi, 2.0 * pi), (0.5 * pi, pi), (0.0, 0.5 * pi)];
        for (c, (a0, a1)) in colors.iter().zip(arcs) {
            cr.set_source_rgb(c.r, c.g, c.b);
            cr.move_to(cx, cy);
            cr.arc(cx, cy, r, a0, a1);
            cr.close_path();
            let _ = cr.fill();
        }
    });
    area
}

const CSS: &str = r#"
.cs-accent-dot { min-width: 8px; min-height: 8px; border-radius: 999px; background-color: @cg_lens_accent; }
.cs-pad { padding: 16px; }
.cs-card button.cg-chip { min-height: 34px; padding: 0 12px; background-color: @cg_tile; color: @cg_ink; }
.cs-card button.cg-chip:hover { background-color: @cg_raised; }
.cs-card button.cg-chip:checked { background-color: @cg_lens_accent; color: @cg_on_accent; }
button.cs-swatch { min-width: 64px; min-height: 0; padding: 0; border: none; border-radius: 16px; background: none; box-shadow: none; font-weight: 400; }
button.cs-swatch:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
.cs-swatch-ring { min-width: 52px; min-height: 52px; border-radius: 999px; background-color: @cg_tile; transition: background-color 120ms ease-out; }
button.cs-swatch:hover .cs-swatch-ring { background-color: @cg_raised; }
.cs-swatch-tick { min-width: 22px; min-height: 22px; border-radius: 999px; background-color: @cg_float; color: @cg_accent_ink; }
list.cs-theme-list { padding: 6px; background: none; }
list.cs-theme-list > row { margin-bottom: 2px; padding: 6px 10px; border-radius: 14px; background: none; color: @cg_ink; }
list.cs-theme-list > row:hover { background-color: alpha(@cg_ink, 0.06); }
list.cs-theme-list > row.cs-selected { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
list.cs-theme-list > row:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
.cs-theme-tick { opacity: 0; }
row.cs-selected .cs-theme-tick { opacity: 1; }
.cs-live { padding: 2px 6px; border-radius: 999px; background-color: @cg_lens_accent; color: @cg_on_accent; font-size: 9px; font-weight: 700; }
scale.cs-slider { padding: 0 8px; min-height: 30px; }
scale.cs-slider trough { margin: 0 -8px; min-width: 16px; min-height: 16px; border: none; border-radius: 999px; background-color: @cg_raised; box-shadow: none; }
scale.cs-slider highlight { min-height: 16px; border: none; border-radius: 999px; background-image: none; background-color: @cg_lens_accent; }
scale.cs-slider slider { min-width: 6px; min-height: 28px; margin: -6px 0; border: none; border-radius: 999px; background-image: none; background-color: @cg_lens_accent; box-shadow: 0 0 0 3px @cg_float; }
"#;

fn install_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    let Some(display) = gtk::gdk::Display::default().filter(|_| !DONE.with(|d| d.replace(true))) else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_opens_on_the_tab_of_the_theme_in_use() {
        assert_eq!(TABS[tab_of(&StaticTheme::Monet(MonetPreset::Sage))], "Material You");
        assert_eq!(TABS[tab_of(&StaticTheme::Terminal("Nord".into()))], "Terminal Themes");
        assert_eq!(TABS[tab_of(&StaticTheme::Custom("/themes/mine".into()))], "My Themes");
    }

    #[test]
    fn css_is_balanced() {
        assert_eq!(CSS.matches('{').count(), CSS.matches('}').count());
    }
}
