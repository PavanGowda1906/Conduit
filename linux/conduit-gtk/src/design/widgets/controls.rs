//! Controls: QuickTile, PixelSwitch, SegmentedRow, FilterChip, Fab, pill and icon buttons and
//! the 16px pill ProgressBar. Icon-only controls always carry an accessible label and tooltip.

use super::{deco_icon, set_accessible_label, text};
use crate::design::tokens::icons;
use adw::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// A Quick Controls tile: 68px stadium at rest, 20px squircle in `primaryContainer` when
/// active. The icon (a Material symbol, filled when active) sits in a fixed 40px circle; the
/// title and live subtitle take the remaining width and wrap to at most two lines each (an
/// ellipsis only past the second line), so common widths never truncate them.
pub struct QuickTile {
    pub button: gtk::ToggleButton,
    /// The 40px circle (`cg-tile-icon`).
    pub circle: gtk::Box,
    /// The symbol inside the circle ([`crate::design::icon`]).
    pub icon: gtk::Widget,
    pub title: gtk::Label,
    pub subtitle: gtk::Label,
}

/// Diameter of the tile's icon circle.
pub const TILE_ICON_CIRCLE: i32 = 40;
/// Symbol size inside the circle.
pub const TILE_ICON_SIZE: i32 = 20;

/// A tile label: wraps on word boundaries, at most `lines` lines, ellipsizing only past that.
fn tile_label(s: &str, classes: &[&str], lines: i32) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_lines(lines);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    // Natural width ~16 characters keeps tiles balanced in a FlowBox; the minimum stays small
    // so wrapping, not ellipsizing, absorbs narrow widths.
    l.set_width_chars(6);
    l.set_max_width_chars(16);
    l.set_natural_wrap_mode(gtk::NaturalWrapMode::Word);
    l
}

impl QuickTile {
    /// `symbol` is a Material Symbols ligature name ([`crate::design::icon::sym`]).
    pub fn new(symbol: &str, title: &str, subtitle: &str) -> QuickTile {
        let button = gtk::ToggleButton::new();
        button.add_css_class("cg-tile");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        // A fixed square: no expand flags inside, centred child, so it can never stretch into a
        // capsule whatever the tile width.
        let circle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        circle.add_css_class("cg-tile-icon");
        circle.set_size_request(TILE_ICON_CIRCLE, TILE_ICON_CIRCLE);
        circle.set_halign(gtk::Align::Start);
        circle.set_valign(gtk::Align::Center);
        circle.set_hexpand(false);
        circle.set_vexpand(false);
        circle.set_overflow(gtk::Overflow::Hidden);
        let icon = crate::design::icon(symbol, TILE_ICON_SIZE, false);
        icon.set_hexpand(false);
        icon.set_vexpand(false);
        icon.set_halign(gtk::Align::Center);
        icon.set_valign(gtk::Align::Center);
        let centre = gtk::CenterBox::new();
        centre.set_size_request(TILE_ICON_CIRCLE, TILE_ICON_CIRCLE);
        centre.set_center_widget(Some(&icon));
        circle.append(&centre);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.set_valign(gtk::Align::Center);
        col.set_hexpand(true);
        let t = tile_label(title, &["cg-tile-title"], 2);
        let s = tile_label(subtitle, &["cg-tile-subtitle"], 2);
        col.append(&t);
        col.append(&s);
        row.append(&circle);
        row.append(&col);
        button.set_child(Some(&row));
        set_accessible_label(&button, title, false);
        button.update_property(&[gtk::accessible::Property::Description(subtitle)]);
        {
            let icon = icon.clone();
            button.connect_toggled(move |b| {
                let to = if b.is_active() { 1.0 } else { 0.0 };
                if crate::design::motion::enabled(&icon) && icon.is_mapped() {
                    let w = icon.downgrade();
                    crate::design::motion::spring(&icon, 1.0 - to, to, crate::design::motion::FAST_EFFECTS, move |v| {
                        if let Some(w) = w.upgrade() {
                            crate::design::icon::set_fill(&w, v);
                        }
                    });
                } else {
                    crate::design::icon::set_fill(&icon, to);
                }
            });
        }
        QuickTile {
            button,
            circle,
            icon,
            title: t,
            subtitle: s,
        }
    }

    pub fn set_subtitle(&self, s: &str) {
        self.subtitle.set_text(s);
        self.button
            .update_property(&[gtk::accessible::Property::Description(s)]);
    }

    pub fn set_active(&self, on: bool) {
        self.button.set_active(on);
    }
}

/// A `gtk::Switch` with the PixelSwitch look (52x32 track, 16px thumb off, 24px on).
pub fn pixel_switch() -> gtk::Switch {
    let s = gtk::Switch::new();
    s.add_css_class("cg-switch");
    s.set_valign(gtk::Align::Center);
    s
}

/// A glass list row with a trailing PixelSwitch that the whole row toggles.
pub fn switch_row(title: &str, subtitle: Option<&str>) -> (adw::ActionRow, gtk::Switch) {
    let row = super::surface::glass_row(title, subtitle, None);
    let sw = pixel_switch();
    set_accessible_label(&sw, title, false);
    row.add_suffix(&sw);
    row.set_activatable_widget(Some(&sw));
    (row, sw)
}

type IndexCallback = Rc<RefCell<Vec<Box<dyn Fn(usize)>>>>;

/// M3 segmented buttons: one choice from a few, selected segment in `secondaryContainer` with a
/// check mark.
pub struct SegmentedRow {
    pub root: gtk::Box,
    buttons: Vec<gtk::ToggleButton>,
    checks: Vec<gtk::Image>,
    callbacks: IndexCallback,
}

impl SegmentedRow {
    pub fn new(labels: &[&str], selected: usize) -> Rc<SegmentedRow> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.add_css_class("cg-segmented");
        root.set_halign(gtk::Align::Start);
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        let mut checks = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            let b = gtk::ToggleButton::new();
            b.add_css_class("cg-segment");
            let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let check = deco_icon(icons::CHECK, Some(16));
            check.set_visible(i == selected);
            inner.append(&check);
            inner.append(&gtk::Label::new(Some(l)));
            b.set_child(Some(&inner));
            set_accessible_label(&b, l, false);
            if let Some(first) = buttons.first() {
                b.set_group(Some(first));
            }
            b.set_active(i == selected);
            root.append(&b);
            buttons.push(b);
            checks.push(check);
        }
        let row = Rc::new(SegmentedRow {
            root,
            buttons,
            checks,
            callbacks: Rc::default(),
        });
        for (i, b) in row.buttons.iter().enumerate() {
            let weak = Rc::downgrade(&row);
            b.connect_toggled(move |b| {
                let Some(row) = weak.upgrade() else { return };
                if let Some(c) = row.checks.get(i) {
                    c.set_visible(b.is_active());
                }
                if b.is_active() {
                    for f in row.callbacks.borrow().iter() {
                        f(i);
                    }
                }
            });
        }
        row
    }

    pub fn selected(&self) -> Option<usize> {
        self.buttons.iter().position(|b| b.is_active())
    }

    pub fn set_selected(&self, i: usize) {
        if let Some(b) = self.buttons.get(i) {
            b.set_active(true);
        }
    }

    /// Called with the newly selected index.
    pub fn connect_changed(&self, f: impl Fn(usize) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }
}

/// A 36px stadium filter chip; a check mark appears when selected.
pub struct FilterChip {
    pub button: gtk::ToggleButton,
}

impl FilterChip {
    pub fn new(label: &str) -> FilterChip {
        let button = gtk::ToggleButton::new();
        button.add_css_class("cg-chip");
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let check = deco_icon(icons::CHECK, Some(16));
        check.set_visible(false);
        inner.append(&check);
        inner.append(&gtk::Label::new(Some(label)));
        button.set_child(Some(&inner));
        set_accessible_label(&button, label, false);
        button.connect_toggled(move |b| check.set_visible(b.is_active()));
        FilterChip { button }
    }
}

/// A row of filter chips that wraps on narrow widths.
pub fn chip_box() -> gtk::FlowBox {
    let f = gtk::FlowBox::new();
    f.set_selection_mode(gtk::SelectionMode::None);
    f.set_column_spacing(8);
    f.set_row_spacing(8);
    f.set_homogeneous(false);
    f.set_max_children_per_line(12);
    f
}

/// A 56px FAB (16px squircle, `primaryContainer`; `tonal` a neutral one beside it). With `label` it
/// is an extended FAB; `a11y` names it for screen readers and the tooltip.
pub fn fab(symbol: &str, label: Option<&str>, a11y: &str, tonal: bool) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cg-fab");
    if tonal {
        b.add_css_class("cg-tonal");
    }
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    inner.set_halign(gtk::Align::Center);
    inner.append(&crate::design::icon(symbol, 22, !tonal));
    if let Some(l) = label {
        inner.append(&gtk::Label::new(Some(l)));
    }
    if label.is_none() {
        b.add_css_class("cg-fab-icon");
    }
    b.set_child(Some(&inner));
    b.set_valign(gtk::Align::Center);
    set_accessible_label(&b, a11y, label.is_none());
    b
}

/// A 40px stadium button; `primary` gives it the `primaryContainer` fill.
pub fn pill_button(label: &str, primary: bool) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_valign(gtk::Align::Center);
    b.add_css_class("cg-pill");
    if primary {
        b.add_css_class("cg-primary");
    } else {
        b.add_css_class("flat");
    }
    b
}

/// A 44px circular icon-only button with an accessible label and tooltip.
pub fn icon_button(icon: &str, a11y: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_valign(gtk::Align::Center);
    b.add_css_class("cg-icon");
    b.add_css_class("flat");
    set_accessible_label(&b, a11y, true);
    b
}

/// A 16px pill progress bar.
pub fn progress_bar() -> gtk::ProgressBar {
    let p = gtk::ProgressBar::new();
    p.add_css_class("cg-progress");
    p
}
