//! Lens controls: ActionPill, ActionTile, icon buttons, SegmentedControl (liquid glass thumb),
//! ListGlass rows and the section title row.
//!
//! Buttons never change size with their state: hover, press and toggle only change colours
//! (short ease-out CSS transitions), and toggles that swap their label ("Mirror screen" /
//! "Stop mirroring") keep the width of the longer label, so nothing around them reflows.

use super::glide::GlideTrack;
use super::set_accessible_label;
use crate::design::icon;
use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// ActionPill emphasis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillKind {
    /// Solid accent (one per region: the main action).
    Primary,
    /// Tonal accent with an accent hairline (secondary, or a primary that is "on").
    Tonal,
    /// Neutral fill on glass.
    Glass,
}

fn pill_child(symbol: Option<&str>, label: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    b.set_halign(gtk::Align::Center);
    if let Some(s) = symbol {
        b.append(&icon(s, 18, false));
    }
    b.append(label);
    b
}

/// Two labels in one slot as wide as the longer one; `set(on)` cross-fades between them.
struct SwapLabel {
    stack: gtk::Stack,
}

impl SwapLabel {
    fn new(off: &str, on: &str) -> SwapLabel {
        let stack = gtk::Stack::new();
        stack.set_hhomogeneous(true);
        stack.set_vhomogeneous(true);
        stack.set_interpolate_size(false);
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.set_transition_duration(crate::design::motion::HOVER_MS);
        for (name, text) in [("off", off), ("on", on)] {
            let l = gtk::Label::new(Some(text));
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            stack.add_named(&l, Some(name));
        }
        stack.set_visible_child_name("off");
        SwapLabel { stack }
    }

    fn set(&self, on: bool) {
        self.stack.set_visible_child_name(if on { "on" } else { "off" });
    }
}

fn kind_class(b: &impl IsA<gtk::Widget>, kind: PillKind) {
    b.add_css_class("cg-action");
    match kind {
        PillKind::Primary => {}
        PillKind::Tonal => b.add_css_class("cg-tonal"),
        PillKind::Glass => b.add_css_class("cg-glassy"),
    }
}

/// A 48 px ActionPill with an optional leading symbol.
pub fn action_pill(symbol: Option<&str>, label: &str, kind: PillKind) -> gtk::Button {
    let b = gtk::Button::new();
    kind_class(&b, kind);
    let l = gtk::Label::new(Some(label));
    b.set_child(Some(&pill_child(symbol, &l)));
    set_accessible_label(&b, label, false);
    b
}

/// A toggling ActionPill: `Primary` at rest, tonal stadium when on, label swapping with state
/// ("Mirror screen" / "Stop mirroring"). `aria-pressed` follows the state.
pub fn toggle_pill(symbol: Option<&str>, label_off: &str, label_on: &str) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::new();
    kind_class(&b, PillKind::Primary);
    let l = SwapLabel::new(label_off, label_on);
    b.set_child(Some(&pill_child(symbol, &l.stack)));
    set_accessible_label(&b, label_off, false);
    let (off, on) = (label_off.to_owned(), label_on.to_owned());
    b.connect_toggled(move |b| {
        let t = if b.is_active() { &on } else { &off };
        l.set(b.is_active());
        set_accessible_label(b, t, false);
        b.update_state(&[gtk::accessible::State::Pressed(if b.is_active() {
            gtk::AccessibleTristate::True
        } else {
            gtk::AccessibleTristate::False
        })]);
    });
    b
}

fn tile_child(symbol: &str, label: &impl IsA<gtk::Widget>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 7);
    b.set_valign(gtk::Align::Center);
    b.set_halign(gtk::Align::Center);
    b.append(&icon(symbol, 20, false));
    if let Some(l) = label.as_ref().downcast_ref::<gtk::Label>() {
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    }
    b.append(label);
    b
}

/// A 60 px ActionTile (icon over label), e.g. PC Mode, Camera.
pub fn action_tile(symbol: &str, label: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cg-action-tile");
    let l = gtk::Label::new(Some(label));
    b.set_child(Some(&tile_child(symbol, &l)));
    set_accessible_label(&b, label, false);
    b
}

/// A toggling ActionTile (accent fill when on), e.g. Ring / Stop.
pub fn toggle_tile(symbol: &str, label_off: &str, label_on: &str) -> gtk::ToggleButton {
    let b = gtk::ToggleButton::new();
    b.add_css_class("cg-action-tile");
    let l = SwapLabel::new(label_off, label_on);
    let child = tile_child(symbol, &l.stack);
    b.set_child(Some(&child));
    set_accessible_label(&b, label_off, false);
    let (off, on) = (label_off.to_owned(), label_on.to_owned());
    b.connect_toggled(move |b| {
        let t = if b.is_active() { &on } else { &off };
        l.set(b.is_active());
        set_accessible_label(b, t, false);
    });
    b
}

/// A 44 px circular icon button with an accessible name and tooltip. `accent` fills it.
pub fn icon_btn(symbol: &str, a11y: &str, accent: bool) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cg-ibtn");
    if accent {
        b.add_css_class("cg-accent-fill");
    }
    b.set_child(Some(&icon(symbol, if accent { 18 } else { 19 }, accent)));
    b.set_valign(gtk::Align::Center);
    set_accessible_label(&b, a11y, true);
    b
}

/// A text link button in the accent (e.g. "All alerts").
pub fn link_button(label: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("cg-link");
    b.set_valign(gtk::Align::Center);
    b
}

/// A section title row: title (17/600) + optional quiet meta ("3 today") and a trailing link.
pub fn section_title(title: &str, meta: Option<&str>, action: Option<&str>) -> (gtk::Box, Option<gtk::Button>) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_size_request(-1, 44);
    let t = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .accessible_role(gtk::AccessibleRole::Heading)
        .build();
    t.add_css_class("cg-section-title");
    t.add_css_class("cg-ink-strong");
    t.set_valign(gtk::Align::Center);
    row.append(&t);
    if let Some(m) = meta {
        let l = gtk::Label::new(Some(m));
        l.add_css_class("cg-section-meta");
        l.set_valign(gtk::Align::Center);
        l.set_margin_top(2);
        row.append(&l);
    }
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);
    let btn = action.map(|a| {
        let b = link_button(a);
        row.append(&b);
        b
    });
    (row, btn)
}

/// A ListGlass row: 40 px icon tile, a quiet meta line over a 14.5/600 title, an optional
/// inline code (Google Sans Code, accent) and a trailing slot (chip, switch, button).
pub struct ListRow {
    pub root: gtk::Box,
    pub tile: gtk::Box,
    pub icon: gtk::Widget,
    pub meta: gtk::Label,
    pub title: gtk::Label,
    pub code: gtk::Label,
    trailing: gtk::Box,
}

impl ListRow {
    pub fn new(symbol: &str, meta: &str, title: &str) -> ListRow {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        root.add_css_class("cg-arow");
        let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tile.add_css_class("cg-icon-tile");
        tile.set_size_request(40, 40);
        tile.set_valign(gtk::Align::Center);
        let ic = icon(symbol, 19, false);
        tile.append(&ic);
        centre_in_tile(&tile, &ic);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let m = super::text(meta, &["cg-row-meta"]);
        m.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let t = super::text(title, &["cg-row-title"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let code = super::text("", &["cg-mono", "cg-row-code"]);
        code.set_visible(false);
        line.append(&t);
        line.append(&code);
        col.append(&m);
        col.append(&line);
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        trailing.set_valign(gtk::Align::Center);
        root.append(&tile);
        root.append(&col);
        root.append(&trailing);
        ListRow {
            root,
            tile,
            icon: ic,
            meta: m,
            title: t,
            code,
            trailing,
        }
    }

    /// Accent icon tile (the important row, e.g. a sign-in code).
    pub fn set_accent(&self, on: bool) {
        if on {
            self.tile.add_css_class("cg-accent");
        } else {
            self.tile.remove_css_class("cg-accent");
        }
    }

    /// Inline code after the title (`None` hides it).
    pub fn set_code(&self, code: Option<&str>) {
        self.code.set_text(code.unwrap_or(""));
        self.code.set_visible(code.is_some());
    }

    /// Replaces the trailing widget.
    pub fn set_trailing(&self, w: Option<&impl IsA<gtk::Widget>>) {
        while let Some(c) = self.trailing.first_child() {
            self.trailing.remove(&c);
        }
        if let Some(w) = w {
            self.trailing.append(w);
        }
    }
}

/// Centres a glyph inside a fixed-size tile without letting expand flags leak to the tile.
pub fn centre_in_tile(tile: &gtk::Box, glyph: &impl IsA<gtk::Widget>) {
    tile.set_hexpand(false);
    tile.set_vexpand(false);
    tile.set_halign(gtk::Align::Start);
    let g = glyph.as_ref();
    g.set_hexpand(true);
    g.set_vexpand(true);
    g.set_halign(gtk::Align::Center);
    g.set_valign(gtk::Align::Center);
}

/// A list for [`ListRow`]s on glass: no fills between rows, hover and focus per row.
pub fn glass_list_lens() -> gtk::ListBox {
    let l = gtk::ListBox::new();
    l.add_css_class("cg-glass-list");
    l.set_selection_mode(gtk::SelectionMode::None);
    l
}

/// A 44 px chip button; `accent` gives the tonal accent fill.
pub fn chip(label: &str, accent: bool) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.add_css_class("cg-chip");
    if accent {
        b.add_css_class("cg-chip-accent");
    }
    b.set_valign(gtk::Align::Center);
    b
}

type IndexCallbacks = RefCell<Vec<Box<dyn Fn(usize)>>>;

/// One choice from a few: a tonal track with a liquid glass thumb that glides (and stretches)
/// between segments.
pub struct SegmentedControl {
    pub root: GlideTrack,
    buttons: Vec<gtk::ToggleButton>,
    callbacks: IndexCallbacks,
}

impl SegmentedControl {
    pub fn new(labels: &[&str], selected: usize) -> Rc<SegmentedControl> {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        row.add_css_class("cg-segctl");
        row.set_accessible_role(gtk::AccessibleRole::Group);
        let root = GlideTrack::new();
        root.set_content(&row);
        root.set_halign(gtk::Align::Start);
        if let Some(ind) = root.indicator() {
            ind.set_elevation(1);
        }
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for l in labels {
            let b = gtk::ToggleButton::new();
            super::pixel::choice_label(&b, l);
            b.add_css_class("cg-seg");
            if let Some(first) = buttons.first() {
                b.set_group(Some(first));
            }
            row.append(&b);
            buttons.push(b);
        }
        let seg = Rc::new(SegmentedControl {
            root,
            buttons,
            callbacks: RefCell::new(Vec::new()),
        });
        for (i, b) in seg.buttons.iter().enumerate() {
            let weak = Rc::downgrade(&seg);
            b.connect_toggled(move |b| {
                let Some(seg) = weak.upgrade() else { return };
                if b.is_active() {
                    seg.root.move_to(b);
                    for f in seg.callbacks.borrow().iter() {
                        f(i);
                    }
                }
            });
        }
        let first = selected.min(seg.buttons.len().saturating_sub(1));
        if let Some(b) = seg.buttons.get(first) {
            b.set_active(true);
            seg.root.move_to(b);
        }
        seg
    }

    pub fn selected(&self) -> Option<usize> {
        self.buttons.iter().position(|b| b.is_active())
    }

    pub fn set_selected(&self, i: usize) {
        if let Some(b) = self.buttons.get(i) {
            b.set_active(true);
        }
    }

    pub fn connect_changed(&self, f: impl Fn(usize) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }
}
