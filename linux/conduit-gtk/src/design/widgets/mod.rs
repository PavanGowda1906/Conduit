//! Liquid Glass Expressive components. Each is a builder function or a small struct of widget
//! handles with setters; all styling comes from `cg-*` classes in [`super::css`].
//!
//! | Component | Builder | CSS classes |
//! |---|---|---|
//! | GlassCard | [`surface::glass_card`], [`surface::inner_card`] | `cg-card`, `cg-card-inner` |
//! | SectionHeader | [`surface::SectionHeader::new`] | `cg-section-header`, `cg-title` |
//! | EmptyState | [`surface::EmptyState::new`] | `cg-empty`, `cg-empty-icon` |
//! | ListRowGlass | [`surface::glass_list`], [`surface::glass_row`] | `cg-list` |
//! | HeroHeader | [`status::HeroHeader::new`] | `cg-hero`, `cg-display` |
//! | StatusPill | [`status::StatusPill::new`] | `cg-status-pill`, `cg-dot`, `cg-route-*` |
//! | Battery ring | [`status::BatteryRing::new`] | `cg-battery-ring`, `cg-low` |
//! | QuickTile | [`controls::QuickTile::new`] | `cg-tile`, `cg-tile-icon` |
//! | PixelSwitch | [`controls::pixel_switch`], [`controls::switch_row`] | `cg-switch` |
//! | SegmentedRow | [`controls::SegmentedRow::new`] | `cg-segmented`, `cg-segment` |
//! | FilterChip | [`controls::FilterChip::new`] | `cg-chip` |
//! | Fab | [`controls::fab`] | `cg-fab` |
//! | Pill / icon buttons | [`controls::pill_button`], [`controls::icon_button`] | `cg-pill`, `cg-icon` |
//! | ProgressBar | [`controls::progress_bar`] | `cg-progress` |
//! | MediaCard | [`media::MediaCard::new`] | `cg-card`, `cg-artwork` |
//! | Alert card | [`alert::AlertCard::new`], [`alert::float_alert`] | `cg-alert` |
//! | Nav pill / sidebar | [`nav::Navigation::new`] | `cg-nav-pill`, `cg-nav-item`, `cg-badge`, `cg-nav-sidebar` |
//! | **Lens** TopNav | [`nav::TopNav::new`] | `cg-topnav`, `cg-tab`, `cg-brand-*`, `cg-badge` |
//! | **Lens** ActionPill / tiles / icon buttons | [`lens::action_pill`], [`lens::toggle_pill`], [`lens::action_tile`], [`lens::toggle_tile`], [`lens::icon_btn`] | `cg-action`, `cg-action-tile`, `cg-ibtn` |
//! | **Lens** SegmentedControl | [`lens::SegmentedControl::new`] | `cg-segctl`, `cg-seg` |
//! | **Lens** ListGlass rows | [`lens::ListRow::new`], [`lens::glass_list_lens`] | `cg-arow`, `cg-icon-tile`, `cg-glass-list` |
//! | **Lens** Section title, link, chip | [`lens::section_title`], [`lens::link_button`], [`lens::chip`] | `cg-section-title`, `cg-link`, `cg-chip` |
//! | **Lens** DashboardGrid / StatTile | [`dashboard::DashboardGrid`], [`dashboard::StatTile::new`] | `cg-stat*`, `cg-spark` |
//! | **Lens** Callout | [`callout::CalloutLayer::new`] | (drawn) |
//! | **Lens** CommandBar | [`command::CommandBar::new`] | `cg-cmd-*` |
//! | **Lens** gliding indicator | [`glide::GlideTrack`] | (GlassSurface) |
//! | Page quick actions (dock) | [`shell::BarAction::new`] | `cg-dock-actions`, `cg-dock-action` |

pub mod alert;
pub mod callout;
pub mod command;
pub mod controls;
pub mod dashboard;
pub mod glide;
pub mod lens;
pub mod media;
pub mod nav;
pub mod header;
pub mod shell;
pub mod status;
pub mod surface;

use gtk::prelude::*;

/// Sets the accessible label (screen readers) and, optionally, the tooltip.
pub fn set_accessible_label(w: &(impl IsA<gtk::Widget> + IsA<gtk::Accessible>), label: &str, tooltip: bool) {
    w.update_property(&[gtk::accessible::Property::Label(label)]);
    if tooltip {
        w.set_tooltip_text(Some(label));
    }
}

/// A left-aligned label with classes.
pub fn text(s: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A decorative icon hidden from screen readers. `px` overrides the CSS icon size.
pub fn deco_icon(name: &str, px: Option<i32>) -> gtk::Image {
    let img = gtk::Image::builder()
        .icon_name(name)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    if let Some(px) = px {
        img.set_pixel_size(px);
    }
    img
}
