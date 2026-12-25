//! [`PageHeader`], the large page header of the Lens look: an optional brand row (mark, "Conduit"
//! and a small outlined chip such as `Sample phone · Android 16`), a hero title (72 px) and a lead
//! line. [`PhonePill`], the active phone in the window header, and [`HeaderActions`], the visible
//! page's quick actions beside it.

use super::lens::centre_in_tile;
use super::shell::BarAction;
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
    /// Route and latency while linked ("USB · 3 ms"), else the state ("Reconnecting…").
    pub detail: String,
    pub tone: PillTone,
    /// More than one phone is paired: the pill names the active one.
    pub several: bool,
    /// Battery icon name and its line for the tooltip, while telemetry is live.
    pub battery: Option<(&'static str, String)>,
}

/// The connection pill in the dock: state dot, route or state, battery (and the phone's name when
/// there are several). It opens
/// the phone switcher when one is set ([`PhonePill::set_popover`]); until then a click runs
/// [`PhonePill::connect_clicked`].
pub struct PhonePill {
    pub root: gtk::Button,
    dot: gtk::Box,
    name: gtk::Label,
    detail: gtk::Label,
    battery: gtk::Image,
    more: gtk::Widget,
    popover: RefCell<Option<gtk::Popover>>,
    clicked: RefCell<Option<Rc<dyn Fn()>>>,
    shown: RefCell<Option<PillState>>,
    compact: Cell<bool>,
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
        dot.set_margin_end(2);
        let name = text("", &["cg-label", "cg-ink-strong"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_max_width_chars(14);
        name.set_visible(false);
        let detail = text("", &["cg-label", "cg-numeric"]);
        detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
        detail.set_max_width_chars(20);
        let battery = gtk::Image::builder()
            .pixel_size(16)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .visible(false)
            .build();
        battery.add_css_class("cg-ink-muted");
        let more: gtk::Widget = super::deco_icon("pan-up-symbolic", Some(14)).upcast();
        more.add_css_class("cg-ink-muted");
        more.set_visible(false);
        row.append(&dot);
        row.append(&name);
        row.append(&detail);
        row.append(&battery);
        row.append(&more);
        root.set_child(Some(&row));
        let pill = Rc::new(PhonePill {
            root,
            dot,
            name,
            detail,
            battery,
            more,
            popover: RefCell::new(None),
            clicked: RefCell::new(None),
            shown: RefCell::new(None),
            compact: Cell::new(false),
        });
        let weak = Rc::downgrade(&pill);
        pill.root.connect_clicked(move |_| {
            let Some(p) = weak.upgrade() else { return };
            if !p.open_popover() {
                let f = p.clicked.borrow().clone();
                if let Some(f) = f {
                    f();
                }
            }
        });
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
        self.name.set_text(&s.name);
        self.detail.set_text(&s.detail);
        self.detail.set_visible(!s.detail.is_empty());
        let class = match s.tone {
            PillTone::Live => "cg-route-usb",
            PillTone::Busy => "cg-connecting",
            PillTone::Idle => "cg-offline",
        };
        for c in ["cg-route-usb", "cg-connecting", "cg-offline"] {
            self.dot.remove_css_class(c);
        }
        self.dot.add_css_class(class);
        if let Some((icon, _)) = &s.battery {
            self.battery.set_icon_name(Some(icon));
        }
        self.shown.replace(Some(s.clone()));
        self.refresh();
    }

    fn refresh(&self) {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else { return };
        self.battery.set_visible(s.battery.is_some() && !self.compact.get());
        self.name.set_visible(s.several && !self.compact.get());
        let mut line = s.name.clone();
        if !s.detail.is_empty() {
            line = format!("{line}, {}", s.detail);
        }
        if let Some((_, b)) = &s.battery {
            line = format!("{line}, battery {b}");
        }
        let switcher = self.popover.borrow().is_some();
        let tip = if switcher { format!("{line}\nSwitch phone") } else { line.clone() };
        self.root.set_tooltip_text(Some(&tip));
        set_accessible_label(&self.root, &format!("Active phone: {line}"), false);
    }

    /// The slot for the phone switcher: the pill gets a chevron and opens `popover` (parented to
    /// it) on click. `None` takes it away again.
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
        self.more.set_visible(popover.is_some());
        self.root.set_has_tooltip(true);
        self.root
            .update_property(&[gtk::accessible::Property::HasPopup(popover.is_some())]);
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

    /// What a click does while no switcher is set.
    pub fn connect_clicked(&self, f: impl Fn() + 'static) {
        self.clicked.replace(Some(Rc::new(f)));
    }

    /// Narrow windows: no battery icon and no name.
    pub fn set_compact(&self, on: bool) {
        self.compact.set(on);
        self.refresh();
    }
}

/// The visible page's quick actions, a pill of small glass buttons in the dock (hidden
/// while the page has none, and in narrow windows).
pub struct HeaderActions {
    pub root: gtk::Box,
    shown: RefCell<Vec<(String, String, bool, bool)>>,
    actions: Rc<RefCell<Vec<BarAction>>>,
    hidden: Cell<bool>,
}

impl HeaderActions {
    pub fn new() -> Rc<HeaderActions> {
        let root = gtk::Box::builder()
            .spacing(4)
            .accessible_role(gtk::AccessibleRole::Toolbar)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        root.add_css_class("cg-nav-pill");
        root.add_css_class("cg-dock-actions");
        root.set_size_request(-1, 56);
        set_accessible_label(&root, "Page actions", false);
        Rc::new(HeaderActions { root, shown: RefCell::default(), actions: Rc::default(), hidden: Cell::new(false) })
    }

    pub fn set_hidden(&self, on: bool) {
        self.hidden.set(on);
        self.root.set_visible(!on && !self.shown.borrow().is_empty());
    }

    /// Replaces the actions; identical looks are not rebuilt.
    pub fn set(&self, actions: Vec<BarAction>) {
        let look: Vec<(String, String, bool, bool)> = actions
            .iter()
            .map(|a| (a.symbol.to_owned(), a.label.clone(), a.active, a.sensitive))
            .collect();
        *self.actions.borrow_mut() = actions;
        if *self.shown.borrow() == look {
            return;
        }
        while let Some(c) = self.root.first_child() {
            self.root.remove(&c);
        }
        for (i, (symbol, label, active, sensitive)) in look.iter().enumerate() {
            let b = gtk::Button::new();
            b.add_css_class("cg-ibtn");
            if *active {
                b.add_css_class("cg-active");
            }
            b.set_valign(gtk::Align::Center);
            b.set_child(Some(&crate::design::icon(symbol, 18, *active)));
            b.set_sensitive(*sensitive);
            let tip = self.actions.borrow().get(i).and_then(|a| a.tooltip.clone()).unwrap_or_else(|| label.clone());
            b.set_tooltip_text(Some(&tip));
            set_accessible_label(&b, label, false);
            let weak = Rc::downgrade(&self.actions);
            b.connect_clicked(move |_| {
                let run = weak.upgrade().and_then(|a| a.borrow().get(i).map(|a| Rc::clone(&a.run)));
                if let Some(run) = run {
                    run();
                }
            });
            self.root.append(&b);
        }
        self.root.set_visible(!look.is_empty() && !self.hidden.get());
        *self.shown.borrow_mut() = look;
    }
}
