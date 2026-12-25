//! [`PageHeader`], the large page header of the Lens look: an optional brand row (mark, "Conduit"
//! and a small outlined chip such as `Sample phone · Android 16`), a hero title (72 px) and a lead
//! line. [`PhonePill`]: the active phone, beside the navigation.

use super::lens::centre_in_tile;
use super::shell::FrameLayout;
use super::{set_accessible_label, text};
use crate::design::icon::sym;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct PageHeader {
    pub root: gtk::Box,
    /// The outlined chip beside the brand (hidden while empty).
    pub chip: gtk::Label,
    /// A small line above the title (a date, "Phone · 22 apps"; hidden while empty).
    pub meta: gtk::Label,
    pub title: gtk::Label,
    /// The lead paragraph (hidden while empty).
    pub lead: gtk::Label,
}

impl PageHeader {
    pub fn new(brand: bool) -> PageHeader {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("cg-page-header");
        let chip = gtk::Label::new(None);
        chip.add_css_class("cg-page-chip");
        chip.add_css_class("cg-mono-small");
        chip.set_valign(gtk::Align::Center);
        chip.set_ellipsize(gtk::pango::EllipsizeMode::End);
        chip.set_visible(false);
        if brand {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.add_css_class("cg-page-brand");
            let mark = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            mark.add_css_class("cg-brand-mark");
            mark.set_size_request(32, 32);
            mark.set_valign(gtk::Align::Center);
            let glyph = crate::design::icon(sym::HUB, 19, true);
            mark.append(&glyph);
            centre_in_tile(&mark, &glyph);
            let name = gtk::Label::new(Some("Conduit"));
            name.add_css_class("cg-brand-name");
            name.set_valign(gtk::Align::Center);
            row.append(&mark);
            row.append(&name);
            row.append(&chip);
            row.set_margin_bottom(14);
            root.append(&row);
        }
        let meta = gtk::Label::new(None);
        meta.add_css_class("cg-label");
        meta.add_css_class("cg-ink-muted");
        meta.set_xalign(0.0);
        meta.set_margin_bottom(10);
        meta.set_visible(false);
        root.append(&meta);
        let title = gtk::Label::new(None);
        title.add_css_class("cg-hero-title");
        title.add_css_class("cg-ink-strong");
        title.set_xalign(0.0);
        title.set_wrap(true);
        title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        root.append(&title);
        let lead = gtk::Label::new(None);
        lead.add_css_class("cg-body-large");
        lead.add_css_class("cg-ink-body");
        lead.set_xalign(0.0);
        lead.set_wrap(true);
        lead.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        lead.set_margin_top(12);
        lead.set_visible(false);
        root.append(&lead);
        PageHeader { root, chip, meta, title, lead }
    }

    pub fn set_chip(&self, text: &str) {
        self.chip.set_text(text);
        self.chip.set_visible(!text.is_empty());
    }

    pub fn set_meta(&self, text: &str) {
        self.meta.set_text(text);
        self.meta.set_visible(!text.is_empty());
    }

    pub fn set_title(&self, text: &str) {
        self.title.set_text(text);
    }

    /// Plain text (never markup: phone names and paths come from outside).
    pub fn set_lead(&self, text: &str) {
        self.lead.set_text(text);
        self.lead.set_visible(!text.is_empty());
    }
}

/// The dot on the [`PhonePill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PillTone {
    /// Connected.
    Live,
    /// Connecting, reconnecting, switching.
    Busy,
    /// Not connected, not paired.
    #[default]
    Idle,
}

/// What the [`PhonePill`] shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PillState {
    /// The active phone ("V2437"), or what stands in for one ("No phone").
    pub name: String,
    /// Route and latency while linked ("USB · 3 ms"), else the state ("Reconnecting…"), for the
    /// tooltip.
    pub detail: String,
    /// "USB", "Wi-Fi", "Connecting" or "Offline".
    pub label: &'static str,
    pub symbol: &'static str,
    pub tone: PillTone,
    /// More than one phone is paired.
    pub several: bool,
    /// Level and the line for the tooltip, while telemetry is live.
    pub battery: Option<(u8, String)>,
    /// What a click does ("Connect").
    pub click: &'static str,
}

/// The connection pill beside the sections, as on the Mac: a dot, the route, the battery. A click
/// connects or disconnects ([`PhonePill::connect_clicked`]); the other mouse button opens the phone
/// switcher ([`PhonePill::set_popover`]).
pub struct PhonePill {
    pub root: gtk::Button,
    dot: gtk::Box,
    icon: gtk::Widget,
    label: gtk::Label,
    battery: gtk::Label,
    popover: RefCell<Option<gtk::Popover>>,
    clicked: RefCell<Option<Rc<dyn Fn()>>>,
    shown: RefCell<Option<PillState>>,
    room: Cell<FrameLayout>,
}

impl PhonePill {
    pub fn new() -> Rc<PhonePill> {
        let root = gtk::Button::new();
        root.add_css_class("cg-status-pill");
        root.add_css_class("cg-nav-pill");
        root.set_size_request(-1, 56);
        root.set_valign(gtk::Align::Center);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("cg-dot");
        dot.add_css_class("cg-offline");
        dot.set_valign(gtk::Align::Center);
        dot.set_margin_start(2);
        dot.set_margin_end(2);
        let icon = crate::design::icon(sym::LINK_OFF, 16, true);
        let label = text("", &["cg-numeric"]);
        let battery = text("", &["cg-numeric", "cg-ink-muted"]);
        battery.set_visible(false);
        for w in [dot.upcast_ref::<gtk::Widget>(), &icon, label.upcast_ref(), battery.upcast_ref()] {
            row.append(w);
        }
        root.set_child(Some(&row));
        let pill = Rc::new(PhonePill {
            root,
            dot,
            icon,
            label,
            battery,
            popover: RefCell::new(None),
            clicked: RefCell::new(None),
            shown: RefCell::new(None),
            room: Cell::new(FrameLayout::Dock),
        });
        let weak = Rc::downgrade(&pill);
        pill.root.connect_clicked(move |_| {
            let f = weak.upgrade().and_then(|p| p.clicked.borrow().clone());
            if let Some(f) = f {
                f();
            }
        });
        let other = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
        let weak = Rc::downgrade(&pill);
        other.connect_pressed(move |g, _, _, _| {
            if weak.upgrade().is_some_and(|p| p.open_popover()) {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        pill.root.add_controller(other);
        let weak = Rc::downgrade(&pill);
        pill.root.connect_destroy(move |_| {
            if let Some(old) = weak.upgrade().and_then(|p| p.popover.take()) {
                old.unparent();
            }
        });
        pill
    }

    /// Shows `s`; no work when nothing changed (latency ticks often repeat a value).
    pub fn set(&self, s: &PillState) {
        if self.shown.borrow().as_ref() == Some(s) {
            return;
        }
        self.label.set_text(s.label);
        crate::design::icon::set_symbol(&self.icon, s.symbol);
        let class = match s.tone {
            PillTone::Live => "cg-route-usb",
            PillTone::Busy => "cg-connecting",
            PillTone::Idle => "cg-offline",
        };
        for c in ["cg-route-usb", "cg-connecting", "cg-offline"] {
            self.dot.remove_css_class(c);
        }
        self.dot.add_css_class(class);
        if let Some((level, _)) = &s.battery {
            self.battery.set_text(&format!("· {level}%"));
        }
        self.shown.replace(Some(s.clone()));
        self.refresh();
    }

    fn refresh(&self) {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else { return };
        self.battery.set_visible(s.battery.is_some() && self.room.get() == FrameLayout::Dock);
        // The dot and the icon say it too.
        self.label.set_visible(self.room.get() != FrameLayout::Compact);
        let mut line = s.name.clone();
        if !s.detail.is_empty() {
            line = format!("{line} · {}", s.detail);
        }
        if let Some((_, b)) = &s.battery {
            line = format!("{line}\nBattery {b}");
        }
        let mut tip = format!("{line}\nClick: {}", s.click);
        if s.several && self.popover.borrow().is_some() {
            tip.push_str("\nRight-click: switch phone (Ctrl+P)");
        }
        self.root.set_tooltip_text(Some(&tip));
        set_accessible_label(&self.root, &format!("{}. {}", line.replace('\n', ", "), s.click), false);
    }

    /// The phone switcher, opened from the pill (it is parented to it). `None` takes it away.
    pub fn set_popover(&self, popover: Option<&gtk::Popover>) {
        if let Some(old) = self.popover.take() {
            old.unparent();
        }
        if let Some(p) = popover {
            p.set_parent(&self.root);
            p.set_position(gtk::PositionType::Top);
            p.set_has_arrow(false);
            p.set_offset(0, -8);
            self.popover.replace(Some(p.clone()));
        }
        self.root.set_has_tooltip(true);
        self.refresh();
    }

    /// Opens the switcher; false when none is set.
    pub fn open_popover(&self) -> bool {
        let p = self.popover.borrow().clone();
        match p {
            Some(p) => {
                p.popup();
                true
            }
            None => false,
        }
    }

    pub fn connect_clicked(&self, f: impl Fn() + 'static) {
        self.clicked.replace(Some(Rc::new(f)));
    }

    /// Narrow windows: no battery; very narrow ones: only the dot and the icon.
    pub fn set_layout(&self, room: FrameLayout) {
        self.room.set(room);
        super::pixel::toggle_class(&self.root, "cg-tight", room == FrameLayout::Compact);
        self.refresh();
    }
}
