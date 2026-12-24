//! Surfaces: GlassCard, SectionHeader, EmptyState and the grouped glass list (ListRowGlass).

use super::{deco_icon, set_accessible_label, text};
use crate::design::tokens::icons;
use adw::prelude::*;

/// A level-1 glass card (vertical, 12px spacing) with an optional title. Nest at most one
/// [`inner_card`] (or another `glass_card`, which styles as level 2) inside it.
pub fn glass_card(title: Option<&str>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    b.add_css_class("cg-card");
    if let Some(t) = title {
        b.append(&text(t, &["cg-body", "cg-title-label"]));
    }
    b
}

/// A level-2 fill for content inside a card.
pub fn inner_card() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    b.add_css_class("cg-card-inner");
    b
}

/// A section title with an optional trailing flat pill action.
pub struct SectionHeader {
    pub root: gtk::Box,
    pub title: gtk::Label,
    pub action: Option<gtk::Button>,
}

impl SectionHeader {
    pub fn new(title: &str, action: Option<&str>) -> SectionHeader {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.add_css_class("cg-section-header");
        let label = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .accessible_role(gtk::AccessibleRole::Heading)
            .build();
        label.add_css_class("cg-title");
        root.append(&label);
        let action = action.map(|a| {
            let b = gtk::Button::with_label(a);
            b.add_css_class("cg-pill");
            b.add_css_class("flat");
            b.set_valign(gtk::Align::Center);
            root.append(&b);
            b
        });
        SectionHeader {
            root,
            title: label,
            action,
        }
    }
}

/// An honest empty state: what is missing, what to do about it, and an optional action.
pub struct EmptyState {
    pub root: gtk::Box,
    pub icon: gtk::Image,
    pub title: gtk::Label,
    pub guidance: gtk::Label,
    pub action: Option<gtk::Button>,
}

impl EmptyState {
    /// Lens empty state: the icon in an 88 px clear glass orb, a 28/600 headline, guidance in
    /// the body-large ink (say what is missing and how to fix it), and an optional primary
    /// ActionPill. `icon` may be a Material symbol name or an Adwaita icon name.
    pub fn new(icon: &str, title: &str, guidance: &str, action: Option<&str>) -> EmptyState {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("cg-empty");
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Center);
        let name = if icon.is_empty() { icons::INFO } else { icon };
        let img = deco_icon(
            if name.ends_with("-symbolic") { name } else { crate::design::icon::fallback_name(name) },
            Some(36),
        );
        img.add_css_class("cg-empty-icon");
        // Prefer the Material symbol when the name is one and the font is loaded.
        let glyph: gtk::Widget = if !name.ends_with("-symbolic") && crate::design::fonts::status().symbols {
            let g = crate::design::icon(name, 36, false);
            g.add_css_class("cg-empty-icon");
            g
        } else {
            img.clone().upcast()
        };
        glyph.set_halign(gtk::Align::Center);
        glyph.set_valign(gtk::Align::Center);
        let orb = crate::design::material::GlassSurface::with_child(&glyph);
        orb.set_size_request(88, 88);
        orb.set_radius(crate::design::tokens::shape::FULL);
        orb.set_halign(gtk::Align::Center);
        orb.set_margin_bottom(22);
        let t = gtk::Label::new(Some(title));
        t.add_css_class("cg-headline");
        t.add_css_class("cg-empty-title");
        t.set_wrap(true);
        t.set_justify(gtk::Justification::Center);
        t.set_max_width_chars(28);
        let g = gtk::Label::new(Some(guidance));
        g.add_css_class("cg-body-large");
        g.add_css_class("cg-empty-body");
        g.add_css_class("cg-variant");
        g.set_wrap(true);
        g.set_max_width_chars(46);
        g.set_justify(gtk::Justification::Center);
        g.set_margin_top(10);
        root.append(&orb);
        root.append(&t);
        root.append(&g);
        let action = action.map(|a| {
            let b = super::lens::action_pill(None, a, super::lens::PillKind::Primary);
            b.set_halign(gtk::Align::Center);
            b.set_margin_top(24);
            root.append(&b);
            b
        });
        EmptyState {
            root,
            icon: img,
            title: t,
            guidance: g,
            action,
        }
    }
}

/// A grouped glass list: 24px outer corners, 6px inner corners, 2px gaps.
pub fn glass_list() -> gtk::ListBox {
    let l = gtk::ListBox::new();
    l.add_css_class("cg-list");
    l.set_selection_mode(gtk::SelectionMode::None);
    l
}

/// A row for [`glass_list`]: title, optional subtitle and a 20px leading icon. Add suffix
/// widgets with `row.add_suffix(..)`.
pub fn glass_row(title: &str, subtitle: Option<&str>, icon: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    if let Some(s) = subtitle {
        row.set_subtitle(s);
    }
    if let Some(i) = icon {
        row.add_prefix(&deco_icon(i, Some(20)));
    }
    row
}

/// An activatable glass row with a trailing chevron.
pub fn nav_row(title: &str, subtitle: Option<&str>, icon: Option<&str>) -> adw::ActionRow {
    let row = glass_row(title, subtitle, icon);
    row.add_suffix(&deco_icon("go-next-symbolic", Some(16)));
    row.set_activatable(true);
    set_accessible_label(&row, title, false);
    row
}
