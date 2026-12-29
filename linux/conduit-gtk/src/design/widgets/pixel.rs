//! The Mac app's building blocks (`PixelComponents.swift`): pill and round buttons, quick tiles,
//! home cards, grouped rows, page and section heads, banners and empty states. Pages are put
//! together from these, so both apps look alike; the `px-*` classes in [`crate::design::css`] hold
//! the sizes and colours.

use super::{set_accessible_label, text};
use crate::design::icon;
use crate::design::{GlassSurface, GlassVariant};
use gtk::prelude::*;

/// Corners of a card.
pub const CARD_RADIUS: f32 = 24.0;

/// What a [`PillButton`] is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Primary,
    Tonal,
    /// On a card.
    Surface,
    Danger,
}

const ROLES: [(Role, &str); 4] =
    [(Role::Primary, "px-primary"), (Role::Tonal, "px-tonal"), (Role::Surface, "px-surface"), (Role::Danger, "px-danger")];

/// Icon and word in a capsule.
pub struct PillButton {
    pub button: gtk::Button,
    icon: gtk::Widget,
    pub label: gtk::Label,
}

impl PillButton {
    /// `symbol` may be empty.
    pub fn new(symbol: &str, label: &str, role: Role) -> PillButton {
        let button = gtk::Button::new();
        button.add_css_class("px-btn");
        button.set_valign(gtk::Align::Center);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        row.set_halign(gtk::Align::Center);
        let icon = icon::icon(if symbol.is_empty() { icon::sym::CHECK } else { symbol }, 16, false);
        icon.set_visible(!symbol.is_empty());
        let l = gtk::Label::new(Some(label));
        row.append(&icon);
        row.append(&l);
        button.set_child(Some(&row));
        let b = PillButton { button, icon, label: l };
        b.set_role(role);
        b
    }

    pub fn set(&self, symbol: &str, label: &str, role: Role) {
        if self.label.text() != label {
            self.label.set_text(label);
        }
        self.icon.set_visible(!symbol.is_empty());
        if !symbol.is_empty() {
            icon::set_symbol(&self.icon, symbol);
        }
        self.set_role(role);
    }

    fn set_role(&self, role: Role) {
        for (r, class) in ROLES {
            toggle_class(&self.button, class, r == role);
        }
    }
}

pub fn toggle_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

/// Gives a choice its word, with a check mark before it while it is chosen. Returns the mark: hiding
/// it leaves only the word (very narrow windows).
pub fn choice_label(b: &gtk::ToggleButton, text: &str) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.set_halign(gtk::Align::Center);
    let slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.bind_property("active", &slot, "visible").sync_create().build();
    let check = icon::icon(icon::sym::CHECK, 14, false);
    check.set_margin_end(5);
    slot.append(&check);
    row.append(&slot);
    row.append(&gtk::Label::new(Some(text)));
    b.set_child(Some(&row));
    set_accessible_label(b, text, false);
    check
}

/// A symbol in a circle (40 px on a card, 36 in a row, 28 in a line).
pub fn circle(symbol: &str, px: i32, icon_px: i32, filled: bool) -> (gtk::CenterBox, gtk::Widget) {
    let c = gtk::CenterBox::new();
    c.add_css_class("px-circle");
    match px {
        ..=28 => c.add_css_class("px-tiny"),
        29..=39 => c.add_css_class("px-small"),
        _ => {}
    }
    c.set_size_request(px, px);
    c.set_halign(gtk::Align::Start);
    c.set_valign(gtk::Align::Center);
    let ic = icon::icon(symbol, icon_px, filled);
    ic.set_halign(gtk::Align::Center);
    ic.set_valign(gtk::Align::Center);
    c.set_center_widget(Some(&ic));
    (c, ic)
}

/// A round button with only an icon; `label` is its name and tooltip.
pub fn round_button(symbol: &str, icon_px: i32, label: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("px-icon");
    b.set_valign(gtk::Align::Center);
    b.set_child(Some(&icon::icon(symbol, icon_px, false)));
    set_accessible_label(&b, label, true);
    b
}

/// A word that acts ("See all").
pub fn link(label: &str, muted: bool) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("px-link");
    toggle_class(&b, "px-muted", muted);
    b.set_valign(gtk::Align::Center);
    b
}

fn one_line(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

/// "Quick Controls", with room at the end for what belongs to it.
pub fn section_head(title: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let t = text(title, &["cg-section-title", "cg-ink"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    t.set_hexpand(true);
    row.append(&t);
    row
}

/// The head of a page: title, a count beside it, a line under it, and buttons at the end.
pub struct PageHead {
    pub root: gtk::Box,
    pub count: gtk::Label,
    pub subtitle: gtk::Label,
    pub actions: gtk::Box,
}

impl PageHead {
    pub fn new(title: &str, subtitle: &str) -> PageHead {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_hexpand(true);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let t = text(title, &["cg-headline", "cg-ink"]);
        t.set_accessible_role(gtk::AccessibleRole::Heading);
        let count = text("", &["px-count", "cg-numeric"]);
        count.set_valign(gtk::Align::Center);
        count.set_visible(false);
        line.append(&t);
        line.append(&count);
        let sub = text(subtitle, &["cg-body", "cg-ink-muted"]);
        sub.set_wrap(true);
        sub.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        col.append(&line);
        col.append(&sub);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.set_valign(gtk::Align::Start);
        root.append(&col);
        root.append(&actions);
        PageHead { root, count, subtitle: sub, actions }
    }

    pub fn set_count(&self, s: &str) {
        self.count.set_text(s);
        self.count.set_visible(!s.is_empty());
    }
}

/// A quick control: icon in a circle, name, what it does now; the accent while on.
pub struct Tile {
    /// What goes on the page.
    pub root: gtk::Widget,
    pub button: gtk::Button,
    /// A button of its own over the tile's end, there while [`Tile::set_end`] says so.
    pub end: Option<gtk::Button>,
    icon: gtk::Widget,
    title: gtk::Label,
    sub: gtk::Label,
}

impl Tile {
    pub fn new(symbol: &str, title: &str) -> Tile {
        let button = gtk::Button::new();
        button.add_css_class("cg-tile");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let (c, icon) = circle(symbol, 40, 20, false);
        c.remove_css_class("px-circle");
        c.add_css_class("cg-tile-icon");
        let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let t = one_line(title, &["cg-tile-title"]);
        let sub = one_line("", &["cg-tile-subtitle"]);
        col.append(&t);
        col.append(&sub);
        row.append(&c);
        row.append(&col);
        button.set_child(Some(&row));
        Tile { root: button.clone().upcast(), button, end: None, icon, title: t, sub }
    }

    /// Beside the tile's button, not in it: a button in a button gets no key presses.
    pub fn with_end(symbol: &str, title: &str, end_symbol: &str) -> Tile {
        let tile = Tile::new(symbol, title);
        let end = gtk::Button::new();
        end.add_css_class("cg-tile-end");
        end.set_child(Some(&icon::icon(end_symbol, 19, false)));
        end.set_halign(gtk::Align::End);
        end.set_valign(gtk::Align::Center);
        end.set_margin_end(14);
        end.set_visible(false);
        let over = gtk::Overlay::new();
        over.set_child(Some(&tile.button));
        over.add_overlay(&end);
        Tile { root: over.upcast(), end: Some(end), ..tile }
    }

    /// What its own button does now; `None` hides it.
    pub fn set_end(&self, does: Option<&str>) {
        let Some(end) = &self.end else { return };
        end.set_visible(does.is_some());
        toggle_class(&self.button, "px-end", does.is_some());
        if let Some(does) = does {
            end.set_tooltip_text(Some(does));
            set_accessible_label(end, does, false);
        }
    }

    pub fn set_title(&self, title: &str) {
        if self.title.text() != title {
            self.title.set_text(title);
        }
    }

    pub fn set_symbol(&self, symbol: &str) {
        icon::set_symbol(&self.icon, symbol);
    }

    /// It can't do its work yet: the icon is dimmed, the words are not, and a click explains the next step.
    pub fn set_waiting(&self, on: bool) {
        toggle_class(&self.button, "px-wait", on);
    }

    /// `why`: the tooltip, else the line under the name (it may be cut off).
    pub fn set(&self, on: bool, enabled: bool, sub: &str, why: Option<&str>) {
        toggle_class(&self.button, "px-on", on);
        icon::set_fill(&self.icon, if on { 1.0 } else { 0.0 });
        self.button.set_sensitive(enabled);
        if self.sub.text() != sub {
            self.sub.set_text(sub);
        }
        self.button.set_tooltip_text(Some(why.unwrap_or(sub)));
        set_accessible_label(&self.button, &format!("{}, {sub}", self.title.text()), false);
    }
}

/// Tiles in equal columns. A plain grid: in a `FlowBox` the Tab key got stuck on the cells.
pub struct TileGrid {
    pub root: gtk::Grid,
    tiles: Vec<gtk::Widget>,
}

impl TileGrid {
    pub fn new(tiles: &[&Tile], columns: i32) -> TileGrid {
        let root = gtk::Grid::builder().column_homogeneous(true).row_spacing(12).column_spacing(12).build();
        let g = TileGrid { root, tiles: tiles.iter().map(|t| t.root.clone()).collect() };
        for t in &g.tiles {
            t.set_hexpand(true);
            g.root.attach(t, 0, 0, 1, 1);
        }
        g.set_columns(columns);
        g
    }

    /// Moves the tiles without taking them out, so one that has the focus keeps it.
    pub fn set_columns(&self, columns: i32) {
        let Some(layout) = self.root.layout_manager() else { return };
        for (i, t) in (0..).zip(&self.tiles) {
            if let Ok(cell) = layout.layout_child(t).downcast::<gtk::GridLayoutChild>() {
                cell.set_column(i % columns);
                cell.set_row(i / columns);
            }
        }
    }
}

/// Something that slides in and out. While it is out it takes no room and nothing in it can be reached.
pub fn slide(child: &impl IsA<gtk::Widget>) -> gtk::Revealer {
    let r = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .transition_duration(crate::design::tokens::DURATION_MEDIUM_MS)
        .child(child)
        .visible(false)
        .build();
    r.connect_child_revealed_notify(|r| r.set_visible(r.reveals_child() || r.is_child_revealed()));
    r
}

pub fn set_open(r: &gtk::Revealer, open: bool) {
    if open {
        r.set_visible(true);
    }
    r.set_reveal_child(open);
    // Off screen, or without animations, it is there at once.
    r.set_visible(open || r.is_child_revealed());
}

/// A box drawn as a card: solid, or glass in the other look.
pub fn card(child: &impl IsA<gtk::Widget>, radius: f32) -> GlassSurface {
    child.add_css_class("cg-on-glass");
    let g = GlassSurface::with_child(child);
    g.set_radius(radius);
    g.set_variant(GlassVariant::Tinted);
    g.set_padding_all(0);
    g
}

/// One of Home's small cards: icon, name, a line, and a control.
pub struct HomeCard {
    pub root: GlassSurface,
    circle: gtk::CenterBox,
    icon: gtk::Widget,
    sub: gtk::Label,
    warning: gtk::Label,
    bar: gtk::ProgressBar,
}

impl HomeCard {
    pub fn new(symbol: &str, title: &str, control: &impl IsA<gtk::Widget>) -> HomeCard {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("px-card");
        row.set_size_request(-1, 76);
        let (c, icon) = circle(symbol, 40, 20, false);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 3);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let t = one_line(title, &["cg-row-title", "cg-ink"]);
        // Two lines: these say what to do next.
        let two = |classes: &[&str]| {
            let l = one_line("", classes);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_lines(2);
            l
        };
        let sub = two(&["cg-caption", "cg-ink-muted"]);
        let warning = two(&["cg-caption", "px-warn"]);
        warning.set_visible(false);
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("px-bar");
        bar.set_margin_top(2);
        bar.set_visible(false);
        for w in [t.upcast_ref::<gtk::Widget>(), sub.upcast_ref(), warning.upcast_ref(), bar.upcast_ref()] {
            col.append(w);
        }
        control.set_valign(gtk::Align::Center);
        row.append(&c);
        row.append(&col);
        row.append(control);
        let root = card(&row, CARD_RADIUS);
        root.set_hexpand(true);
        HomeCard { root, circle: c, icon, sub, warning, bar }
    }

    pub fn set(&self, lit: bool, sub: &str) {
        toggle_class(&self.circle, "px-lit", lit);
        icon::set_fill(&self.icon, if lit { 1.0 } else { 0.0 });
        if self.sub.text() != sub {
            self.sub.set_text(sub);
            self.sub.set_tooltip_text(Some(sub));
        }
    }

    pub fn set_warning(&self, s: Option<&str>) {
        self.warning.set_text(s.unwrap_or_default());
        self.warning.set_visible(s.is_some());
    }

    /// `None` hides the bar.
    pub fn set_progress(&self, p: Option<f64>) {
        self.bar.set_visible(p.is_some());
        let p = p.unwrap_or(0.0).clamp(0.0, 1.0);
        self.bar.set_fraction(p);
        toggle_class(&self.bar, "px-full", p > 0.9);
    }
}

/// Rows drawn as one block; call [`mark_ends`] after filling it.
pub fn group() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, 2)
}

/// Rounds the first and the last visible row of a [`group`].
pub fn mark_ends(group: &gtk::Box) {
    let mut rows = Vec::new();
    let mut c = group.first_child();
    while let Some(w) = c {
        c = w.next_sibling();
        if w.is_visible() {
            rows.push(w);
        }
    }
    let last = rows.len().saturating_sub(1);
    for (i, w) in rows.iter().enumerate() {
        toggle_class(w, "px-first", i == 0);
        toggle_class(w, "px-last", i == last);
    }
}

/// A row of a [`group`]: icon in a circle, title and a line; append what goes at the end.
pub fn row(symbol: &str, title: &str, sub: &str) -> gtk::Box {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    r.add_css_class("px-row");
    let (c, _) = circle(symbol, 36, 18, false);
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_valign(gtk::Align::Center);
    col.set_hexpand(true);
    col.append(&one_line(title, &["cg-row-title", "cg-ink"]));
    if !sub.is_empty() {
        let s = text(sub, &["cg-caption", "cg-ink-muted"]);
        s.set_wrap(true);
        s.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        col.append(&s);
    }
    r.append(&c);
    r.append(&col);
    r
}

/// Something the user should know, under a page's head; append its button.
pub fn banner(symbol: &str, message: &str) -> gtk::Box {
    let r = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    r.add_css_class("px-banner");
    let ic = icon::icon(symbol, 18, true);
    ic.set_valign(gtk::Align::Center);
    let l = text(message, &["cg-body"]);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_hexpand(true);
    r.append(&ic);
    r.append(&l);
    r
}

/// Nothing to list yet, and what will be here.
pub fn empty(symbol: &str, title: &str, message: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    b.set_valign(gtk::Align::Center);
    b.set_vexpand(true);
    let (c, _) = circle(symbol, 64, 34, false);
    c.add_css_class("px-big");
    c.set_halign(gtk::Align::Center);
    let t = gtk::Label::new(Some(title));
    t.add_css_class("cg-section-title");
    let m = gtk::Label::new(Some(message));
    for class in ["cg-body", "cg-ink-muted"] {
        m.add_css_class(class);
    }
    m.set_wrap(true);
    m.set_justify(gtk::Justification::Center);
    m.set_max_width_chars(52);
    b.append(&c);
    b.append(&t);
    b.append(&m);
    b
}
