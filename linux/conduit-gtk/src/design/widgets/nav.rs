//! The floating glass nav pill (bottom centre; active item is a `primaryContainer` capsule with
//! icon and label, inactive items are 44px icon targets with tooltips; unread badge on Alerts)
//! and a sidebar alternative for windows too narrow for the pill. [`Navigation`] keeps both in
//! sync and supplies the `adw::Breakpoint` that swaps them.
//!
//! Icons are Material Symbols Rounded ([`section_symbol`]): outlined when inactive, filling on
//! `fastEffects` when active, with Adwaita symbolic fallbacks when the font is missing. The
//! active capsule is one shape that glides between items on `defaultSpatial`.

use super::set_accessible_label;
use crate::design::tokens::{NAV_MARGIN, NAV_PILL_MIN_WIDTH_SP};
use crate::ui::Section;
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Badge text: hidden at zero, capped at `99+`.
pub fn badge_text(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// Tooltip with the keyboard shortcut (`Ctrl+1`..`Ctrl+6`).
pub fn nav_tooltip(s: Section) -> String {
    format!("{} (Ctrl+{})", s.title(), s.digit())
}

/// Accessible name, including the unread count on Alerts.
pub fn nav_accessible_label(s: Section, unread: u32) -> String {
    match (s, unread) {
        (Section::Alerts, n) if n > 0 => format!("{}, {} unread", s.title(), n),
        _ => s.title().to_owned(),
    }
}

type SectionCallbacks = RefCell<Vec<Box<dyn Fn(Section)>>>;

struct Item {
    section: Section,
    button: gtk::ToggleButton,
    icon: gtk::Widget,
    reveal: gtk::Revealer,
    badge: gtk::Label,
}

/// Material symbol for each section (filled when active).
pub fn section_symbol(s: Section) -> &'static str {
    use crate::design::icon::sym;
    match s {
        Section::Home => sym::HOME,
        Section::Files => sym::FILES,
        Section::Apps => sym::APPS,
        Section::Alerts => sym::ALERTS,
        Section::Mirror => sym::CAMERA,
        Section::Settings => sym::SETTINGS,
        Section::Camera => sym::CAMERA,
        Section::PcMode => sym::DESKTOP,
        Section::Photos => "photo_library",
        Section::Clipboard => sym::CLIPBOARD,
        Section::Activity => "history",
    }
}

/// A rectangle in the glider's coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GlideRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl GlideRect {
    /// Interpolates towards `to`; `t` may overshoot 1 (springs).
    pub fn lerp(&self, to: &GlideRect, t: f64) -> GlideRect {
        use crate::design::motion::lerp;
        GlideRect {
            x: lerp(self.x, to.x, t),
            y: lerp(self.y, to.y, t),
            // Width never collapses below a circle while overshooting.
            w: lerp(self.w, to.w, t).max(to.h.min(self.h)),
            h: lerp(self.h, to.h, t),
        }
    }
}

/// What the glider draws. Shared (strongly) by the draw function and the spring callback, so the
/// capsule keeps drawing correctly even if the owning [`NavPill`] handle is dropped.
#[derive(Default)]
struct GlideState {
    from: Cell<Option<GlideRect>>,
    progress: Cell<f64>,
    target: RefCell<Option<gtk::Widget>>,
}

impl GlideState {
    fn bounds(w: &gtk::Widget, area: &gtk::DrawingArea) -> Option<GlideRect> {
        let b = w.compute_bounds(area)?;
        (b.width() > 0.0).then(|| GlideRect {
            x: f64::from(b.x()),
            y: f64::from(b.y()),
            w: f64::from(b.width()),
            h: f64::from(b.height()),
        })
    }

    /// The rectangle drawn now.
    fn current(&self, area: &gtk::DrawingArea) -> Option<GlideRect> {
        let to = self.target.borrow().as_ref().and_then(|t| Self::bounds(t, area))?;
        Some(match self.from.get() {
            Some(from) => from.lerp(&to, self.progress.get()),
            None => to,
        })
    }
}

/// The gliding active capsule: a drawing area under the items that draws one stadium,
/// springing (`defaultSpatial`) from the old item to the new one. It reads the target's live
/// bounds every frame, so it follows the label reveal and padding change as they happen.
struct Glider {
    area: gtk::DrawingArea,
    state: Rc<GlideState>,
    anim: RefCell<Option<adw::SpringAnimation>>,
    /// Frame time (us) until which the tick callback keeps redrawing.
    redraw_until: Rc<Cell<i64>>,
    ticking: Rc<Cell<bool>>,
}

impl Glider {
    fn new() -> Glider {
        let area = gtk::DrawingArea::new();
        area.add_css_class("cg-nav-glider");
        area.set_can_target(false);
        let state = Rc::new(GlideState::default());
        state.progress.set(1.0);
        let st = Rc::clone(&state);
        area.set_draw_func(move |area, cr, _, _| {
            let Some(r) = st.current(area) else { return };
            let c = area.color();
            cr.set_source_rgba(
                f64::from(c.red()),
                f64::from(c.green()),
                f64::from(c.blue()),
                f64::from(c.alpha()),
            );
            let rad = (r.h / 2.0).min(r.w / 2.0).max(0.0);
            let half_pi = std::f64::consts::FRAC_PI_2;
            cr.new_sub_path();
            cr.arc(r.x + r.w - rad, r.y + rad, rad, -half_pi, half_pi);
            cr.arc(r.x + rad, r.y + rad, rad, half_pi, 3.0 * half_pi);
            cr.close_path();
            let _ = cr.fill();
        });
        Glider {
            area,
            state,
            anim: RefCell::new(None),
            redraw_until: Rc::new(Cell::new(0)),
            ticking: Rc::new(Cell::new(false)),
        }
    }

    /// Moves the capsule to `target`, gliding when the pill is on screen and animations are on.
    fn move_to(&self, target: &gtk::Widget) {
        let from = self.state.current(&self.area);
        self.state.target.replace(Some(target.clone()));
        if let Some(a) = self.anim.borrow_mut().take() {
            a.skip();
        }
        let animate = from.is_some() && self.area.is_mapped() && crate::design::motion::enabled(&self.area);
        if !animate {
            self.state.from.set(None);
            self.state.progress.set(1.0);
            self.area.queue_draw();
            return;
        }
        self.state.from.set(from);
        self.state.progress.set(0.0);
        let st = Rc::clone(&self.state);
        let area = self.area.downgrade();
        let spring = crate::design::motion::DEFAULT_SPATIAL;
        let a = crate::design::motion::spring(&self.area, 0.0, 1.0, spring, move |v| {
            st.progress.set(v);
            if let Some(a) = area.upgrade() {
                a.queue_draw();
            }
        });
        self.anim.replace(Some(a));
        self.keep_redrawing(Duration::from_millis(700));
    }

    /// Redraws every frame for `span` so the capsule tracks layout changes (label reveal).
    fn keep_redrawing(&self, span: Duration) {
        let Some(clock) = self.area.frame_clock() else {
            self.area.queue_draw();
            return;
        };
        let span_us = i64::try_from(span.as_micros()).unwrap_or(i64::MAX);
        self.redraw_until.set(clock.frame_time().saturating_add(span_us));
        if self.ticking.replace(true) {
            return;
        }
        let until = Rc::clone(&self.redraw_until);
        let ticking = Rc::clone(&self.ticking);
        self.area.add_tick_callback(move |area, clock| {
            area.queue_draw();
            if clock.frame_time() < until.get() {
                gtk::glib::ControlFlow::Continue
            } else {
                ticking.set(false);
                gtk::glib::ControlFlow::Break
            }
        });
    }
}

/// The floating pill.
pub struct NavPill {
    pub root: gtk::Box,
    items: Vec<Item>,
    glider: Glider,
    icons_only: Cell<bool>,
    updating: Cell<bool>,
    callbacks: SectionCallbacks,
}

impl NavPill {
    pub fn new() -> Rc<NavPill> {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .accessible_role(gtk::AccessibleRole::Navigation)
            .build();
        set_accessible_label(&root, "Sections", false);
        root.add_css_class("cg-nav-pill");
        root.add_css_class("cg-gliding");
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::End);
        root.set_margin_bottom(NAV_MARGIN);
        let glider = Glider::new();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let stage = gtk::Overlay::new();
        stage.set_child(Some(&glider.area));
        stage.add_overlay(&row);
        stage.set_measure_overlay(&row, true);
        root.append(&stage);
        let mut items: Vec<Item> = Vec::new();
        for s in Section::ALL {
            let button = gtk::ToggleButton::new();
            button.add_css_class("cg-nav-item");
            let inner = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            inner.set_halign(gtk::Align::Center);
            let icon_overlay = gtk::Overlay::new();
            // Room in the top-end corner for the badge (GTK margins cannot be negative).
            let icon = crate::design::icon(section_symbol(s), crate::design::tokens::ICON as i32, false);
            icon.set_margin_top(6);
            icon.set_margin_end(8);
            icon.set_margin_start(8);
            icon.set_margin_bottom(6);
            icon_overlay.set_child(Some(&icon));
            let badge = gtk::Label::new(None);
            badge.add_css_class("cg-badge");
            badge.set_halign(gtk::Align::End);
            badge.set_valign(gtk::Align::Start);
            badge.set_visible(false);
            icon_overlay.add_overlay(&badge);
            let label = gtk::Label::new(Some(s.title()));
            label.add_css_class("cg-nav-label");
            label.set_margin_start(2);
            let reveal = gtk::Revealer::builder()
                .transition_type(gtk::RevealerTransitionType::SlideRight)
                .transition_duration(crate::design::tokens::DURATION_MEDIUM_MS)
                .reveal_child(false)
                .child(&label)
                .build();
            inner.append(&icon_overlay);
            inner.append(&reveal);
            button.set_child(Some(&inner));
            button.set_tooltip_text(Some(&nav_tooltip(s)));
            set_accessible_label(&button, s.title(), false);
            if let Some(first) = items.first() {
                button.set_group(Some(&first.button));
            }
            row.append(&button);
            items.push(Item {
                section: s,
                button,
                icon,
                reveal,
                badge,
            });
        }
        let pill = Rc::new(NavPill {
            root,
            items,
            glider,
            icons_only: Cell::new(false),
            updating: Cell::new(false),
            callbacks: RefCell::new(Vec::new()),
        });
        for item in &pill.items {
            let weak = Rc::downgrade(&pill);
            let s = item.section;
            item.button.connect_toggled(move |b| {
                let Some(pill) = weak.upgrade() else { return };
                pill.show_state(s, b.is_active());
                if b.is_active() && !pill.updating.get() {
                    for f in pill.callbacks.borrow().iter() {
                        f(s);
                    }
                }
            });
        }
        // The first frame has no bounds yet: redraw once the pill is mapped and laid out.
        let weak = Rc::downgrade(&pill);
        pill.root.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.glider.keep_redrawing(Duration::from_millis(300));
            }
        });
        pill.set_active(Section::Home);
        pill
    }

    /// Label, fill and glider for an item whose checked state changed.
    fn show_state(&self, s: Section, active: bool) {
        let Some(it) = self.items.iter().find(|i| i.section == s) else { return };
        it.reveal.set_reveal_child(active && !self.icons_only.get());
        if active {
            self.glider.move_to(it.button.upcast_ref());
        }
        let icon = it.icon.clone();
        let (from, to) = if active { (0.0, 1.0) } else { (1.0, 0.0) };
        if crate::design::motion::enabled(&icon) && icon.is_mapped() {
            let w = icon.downgrade();
            crate::design::motion::spring(&icon, from, to, crate::design::motion::FAST_EFFECTS, move |v| {
                if let Some(w) = w.upgrade() {
                    crate::design::icon::set_fill(&w, v);
                }
            });
        } else {
            crate::design::icon::set_fill(&icon, to);
        }
    }

    /// Very narrow window: the active item keeps its capsule but not its label.
    pub fn set_icons_only(&self, on: bool) {
        if self.icons_only.replace(on) == on {
            return;
        }
        super::pixel::toggle_class(&self.root, "cg-tight", on);
        for it in &self.items {
            it.reveal.set_reveal_child(!on && it.button.is_active());
        }
        self.glider.keep_redrawing(Duration::from_millis(400));
    }

    /// Marks `s` active without emitting the selection callback.
    pub fn set_active(&self, s: Section) {
        self.updating.set(true);
        if let Some(it) = self.items.iter().find(|i| i.section == s) {
            if it.button.is_active() {
                self.show_state(s, true);
            } else {
                it.button.set_active(true);
            }
        }
        self.updating.set(false);
    }

    pub fn set_unread(&self, count: u32) {
        if let Some(it) = self.items.iter().find(|i| i.section == Section::Alerts) {
            let t = badge_text(count);
            it.badge.set_text(t.as_deref().unwrap_or(""));
            it.badge.set_visible(t.is_some());
            set_accessible_label(&it.button, &nav_accessible_label(Section::Alerts, count), false);
        }
    }

    /// Called when the user picks a section.
    pub fn connect_selected(&self, f: impl Fn(Section) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }
}

/// The sidebar alternative (`navigation-sidebar` list with stadium rows).
pub struct NavSidebar {
    pub root: gtk::ListBox,
    badge: gtk::Label,
    updating: Cell<bool>,
    callbacks: SectionCallbacks,
}

impl NavSidebar {
    pub fn new() -> Rc<NavSidebar> {
        let root = gtk::ListBox::new();
        root.add_css_class("navigation-sidebar");
        root.add_css_class("cg-nav-sidebar");
        root.set_selection_mode(gtk::SelectionMode::Single);
        let mut alerts_badge = gtk::Label::new(None);
        for s in Section::ALL {
            let row = gtk::ListBoxRow::new();
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            b.append(&crate::design::icon(section_symbol(s), 20, false));
            let l = gtk::Label::new(Some(s.title()));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            l.add_css_class("cg-label");
            b.append(&l);
            if s == Section::Alerts {
                let badge = gtk::Label::new(None);
                badge.add_css_class("cg-badge");
                badge.set_valign(gtk::Align::Center);
                badge.set_visible(false);
                b.append(&badge);
                alerts_badge = badge;
            }
            row.set_child(Some(&b));
            row.set_tooltip_text(Some(&nav_tooltip(s)));
            set_accessible_label(&row, s.title(), false);
            root.append(&row);
        }
        let side = Rc::new(NavSidebar {
            root,
            badge: alerts_badge,
            updating: Cell::new(false),
            callbacks: RefCell::new(Vec::new()),
        });
        let weak = Rc::downgrade(&side);
        side.root.connect_row_selected(move |_, row| {
            let Some(side) = weak.upgrade() else { return };
            if side.updating.get() {
                return;
            }
            if let Some(s) = row.and_then(|r| Section::ALL.get(usize::try_from(r.index()).ok()?).copied()) {
                for f in side.callbacks.borrow().iter() {
                    f(s);
                }
            }
        });
        side.set_active(Section::Home);
        side
    }

    pub fn set_active(&self, s: Section) {
        self.updating.set(true);
        let place = Section::ALL.iter().position(|a| *a == s).and_then(|i| self.root.row_at_index(i as i32));
        if let Some(row) = place {
            self.root.select_row(Some(&row));
        }
        self.updating.set(false);
    }

    pub fn set_unread(&self, count: u32) {
        let t = badge_text(count);
        self.badge.set_text(t.as_deref().unwrap_or(""));
        self.badge.set_visible(t.is_some());
        if let Some(row) = self.root.row_at_index(Section::Alerts.index() as i32) {
            set_accessible_label(&row, &nav_accessible_label(Section::Alerts, count), false);
        }
    }

    pub fn connect_selected(&self, f: impl Fn(Section) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }
}

/// Pill + sidebar kept in sync. Recommended layout: an `adw::OverlaySplitView` (collapsed, sidebar
/// hidden) whose sidebar is `sidebar.root` and whose content is [`Navigation::wrap`]'s overlay,
/// plus a header toggle bound to `show-sidebar`. [`Navigation::breakpoint`] hides the pill and
/// shows that toggle on narrow windows. Pages keep [`crate::design::tokens::NAV_CLEARANCE`] px
/// of bottom margin so content scrolls clear of the pill.
pub struct Navigation {
    pub pill: Rc<NavPill>,
    pub sidebar: Rc<NavSidebar>,
    callbacks: SectionCallbacks,
}

impl Navigation {
    pub fn new() -> Rc<Navigation> {
        let nav = Rc::new(Navigation {
            pill: NavPill::new(),
            sidebar: NavSidebar::new(),
            callbacks: RefCell::new(Vec::new()),
        });
        let weak = Rc::downgrade(&nav);
        nav.pill.connect_selected(move |s| {
            if let Some(n) = weak.upgrade() {
                n.sidebar.set_active(s);
                n.emit(s);
            }
        });
        let weak = Rc::downgrade(&nav);
        nav.sidebar.connect_selected(move |s| {
            if let Some(n) = weak.upgrade() {
                n.pill.set_active(s);
                n.emit(s);
            }
        });
        nav
    }

    fn emit(&self, s: Section) {
        for f in self.callbacks.borrow().iter() {
            f(s);
        }
    }

    /// Reflects navigation that happened elsewhere (shortcuts, `Ctx::navigate`).
    pub fn set_active(&self, s: Section) {
        self.pill.set_active(s);
        self.sidebar.set_active(s);
    }

    pub fn set_unread(&self, count: u32) {
        self.pill.set_unread(count);
        self.sidebar.set_unread(count);
    }

    pub fn connect_selected(&self, f: impl Fn(Section) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }

    /// An overlay with `content` underneath and the pill floating bottom-centre.
    pub fn wrap(&self, content: &impl IsA<gtk::Widget>) -> gtk::Overlay {
        let o = gtk::Overlay::new();
        o.set_child(Some(content));
        o.add_overlay(&self.pill.root);
        o
    }

    /// Below [`NAV_PILL_MIN_WIDTH_SP`]: hides the pill and shows `narrow_only` (the sidebar
    /// toggle, or a sidebar container). The caller hides `narrow_only` initially.
    pub fn breakpoint(&self, narrow_only: &impl IsA<gtk::Widget>) -> adw::Breakpoint {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            NAV_PILL_MIN_WIDTH_SP,
            adw::LengthUnit::Sp,
        ));
        bp.add_setter(&self.pill.root, "visible", Some(&false.to_value()));
        bp.add_setter(narrow_only.upcast_ref::<gtk::Widget>(), "visible", Some(&true.to_value()));
        bp
    }
}


// MARK: TopNav (Lens)

struct Tab {
    section: Section,
    button: gtk::ToggleButton,
    icon: gtk::Widget,
    label: gtk::Label,
    badge: gtk::Label,
}

/// Window width (sp) below which [`TopNav`] shows icon-only tabs.
pub const TOPNAV_COMPACT_SP: f64 = 1080.0;

/// The Lens header navigation: brand mark and name, text tabs whose active one sits on a
/// liquid glass capsule that glides (and stretches) between tabs on [`crate::design::motion::GLIDE`],
/// an accent unread badge on Alerts, then trailing icon buttons (search opens the command bar).
/// Compact mode (narrow windows) shows icon tabs with tooltips and hides the brand name.
pub struct TopNav {
    pub root: gtk::Box,
    pub brand: gtk::Box,
    pub brand_name: gtk::Label,
    pub track: super::glide::GlideTrack,
    /// Trailing area: append extra icon buttons here.
    pub trailing: gtk::Box,
    pub search: gtk::Button,
    tabs: Vec<Tab>,
    updating: Cell<bool>,
    callbacks: SectionCallbacks,
}

impl TopNav {
    pub fn new() -> Rc<TopNav> {
        use crate::design::icon::sym;
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.add_css_class("cg-topnav");
        root.set_accessible_role(gtk::AccessibleRole::Navigation);
        set_accessible_label(&root, "Sections", false);

        let brand = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        brand.set_valign(gtk::Align::Center);
        let mark = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        mark.add_css_class("cg-brand-mark");
        mark.set_size_request(32, 32);
        mark.set_valign(gtk::Align::Center);
        let glyph = crate::design::icon(sym::HUB, 19, true);
        mark.append(&glyph);
        super::lens::centre_in_tile(&mark, &glyph);
        let brand_name = gtk::Label::new(Some("Conduit"));
        brand_name.add_css_class("cg-brand-name");
        brand.append(&mark);
        brand.append(&brand_name);
        brand.set_size_request(148, -1);
        root.append(&brand);

        let rail = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        rail.add_css_class("cg-nav-rail");
        rail.set_valign(gtk::Align::Center);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        row.set_valign(gtk::Align::Center);
        let track = super::glide::GlideTrack::new();
        track.set_content(&row);
        track.set_valign(gtk::Align::Center);
        rail.append(&track);
        root.append(&rail);
        let mut tabs: Vec<Tab> = Vec::new();
        for s in Section::ALL {
            let button = gtk::ToggleButton::new();
            button.add_css_class("cg-tab");
            let inner = gtk::Box::new(gtk::Orientation::Horizontal, 7);
            inner.set_halign(gtk::Align::Center);
            let icon = crate::design::icon(section_symbol(s), 18, false);
            icon.set_visible(true);
            let label = gtk::Label::new(Some(s.title()));
            let badge = gtk::Label::new(None);
            badge.add_css_class("cg-badge");
            badge.set_valign(gtk::Align::Center);
            badge.set_visible(false);
            inner.append(&icon);
            inner.append(&label);
            inner.append(&badge);
            button.set_child(Some(&inner));
            button.set_tooltip_text(Some(&nav_tooltip(s)));
            set_accessible_label(&button, s.title(), false);
            if let Some(first) = tabs.first() {
                button.set_group(Some(&first.button));
            }
            row.append(&button);
            tabs.push(Tab { section: s, button, icon, label, badge });
        }

        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        root.append(&spacer);
        let trailing = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        trailing.set_valign(gtk::Align::Center);
        let search = gtk::Button::new();
        search.add_css_class("cg-cmd-trigger");
        search.set_valign(gtk::Align::Center);
        search.set_tooltip_text(Some("Search and commands (Ctrl+K)"));
        set_accessible_label(&search, "Search and commands", false);
        let sbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let sicon = crate::design::icon(sym::SEARCH, 16, false);
        let slabel = gtk::Label::new(Some("Search"));
        let skey = gtk::Label::new(Some("Ctrl+K"));
        skey.add_css_class("cg-cmd-key");
        skey.add_css_class("cg-numeric");
        skey.set_valign(gtk::Align::Center);
        sbox.append(&sicon);
        sbox.append(&slabel);
        sbox.append(&skey);
        search.set_child(Some(&sbox));
        trailing.append(&search);
        root.append(&trailing);

        let nav = Rc::new(TopNav {
            root,
            brand,
            brand_name,
            track,
            trailing,
            search,
            tabs,
            updating: Cell::new(false),
            callbacks: RefCell::new(Vec::new()),
        });
        for t in &nav.tabs {
            let weak = Rc::downgrade(&nav);
            let s = t.section;
            let icon = t.icon.clone();
            t.button.connect_toggled(move |b| {
                let Some(nav) = weak.upgrade() else { return };
                let active = b.is_active();
                crate::design::icon::set_fill(&icon, if active { 1.0 } else { 0.0 });
                if active {
                    nav.track.move_to(b);
                    b.update_state(&[gtk::accessible::State::Selected(Some(true))]);
                    if !nav.updating.get() {
                        for f in nav.callbacks.borrow().iter() {
                            f(s);
                        }
                    }
                } else {
                    b.update_state(&[gtk::accessible::State::Selected(Some(false))]);
                }
            });
        }
        nav.set_active(Section::Home);
        nav
    }

    /// Marks `s` active without emitting the selection callback.
    pub fn set_active(&self, s: Section) {
        self.updating.set(true);
        if let Some(t) = self.tabs.iter().find(|t| t.section == s) {
            if t.button.is_active() {
                self.track.move_to(&t.button);
            } else {
                t.button.set_active(true);
            }
        }
        self.updating.set(false);
    }

    pub fn set_unread(&self, count: u32) {
        if let Some(t) = self.tabs.iter().find(|t| t.section == Section::Alerts) {
            let text = badge_text(count);
            t.badge.set_text(text.as_deref().unwrap_or(""));
            t.badge.set_visible(text.is_some());
            set_accessible_label(&t.button, &nav_accessible_label(Section::Alerts, count), false);
        }
    }

    pub fn connect_selected(&self, f: impl Fn(Section) + 'static) {
        self.callbacks.borrow_mut().push(Box::new(f));
    }

    /// Icon-only tabs and no brand name (narrow windows).
    pub fn set_compact(&self, compact: bool) {
        if compact {
            self.root.add_css_class("cg-compact");
        } else {
            self.root.remove_css_class("cg-compact");
        }
        self.brand_name.set_visible(!compact);
        self.brand.set_size_request(if compact { -1 } else { 148 }, -1);
        for t in &self.tabs {
            t.icon.set_visible(true);
            t.label.set_visible(!compact);
            if t.button.is_active() {
                self.track.move_to(&t.button);
            }
        }
    }

    /// A breakpoint (max-width [`TOPNAV_COMPACT_SP`]) that switches compact mode; add it to the
    /// window with `window.add_breakpoint(..)`.
    pub fn breakpoint(self: &Rc<Self>) -> adw::Breakpoint {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            TOPNAV_COMPACT_SP,
            adw::LengthUnit::Sp,
        ));
        let weak = Rc::downgrade(self);
        bp.connect_apply(move |_| {
            if let Some(n) = weak.upgrade() {
                n.set_compact(true);
            }
        });
        let weak = Rc::downgrade(self);
        bp.connect_unapply(move |_| {
            if let Some(n) = weak.upgrade() {
                n.set_compact(false);
            }
        });
        bp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_and_labels() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(7).as_deref(), Some("7"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
        assert_eq!(nav_tooltip(Section::Files), "Files (Ctrl+2)");
        assert_eq!(nav_accessible_label(Section::Alerts, 3), "Alerts, 3 unread");
        assert_eq!(nav_accessible_label(Section::Alerts, 0), "Alerts");
        assert_eq!(nav_accessible_label(Section::Home, 3), "Home");
    }

    #[test]
    fn glide_interpolates_and_never_collapses() {
        let a = GlideRect { x: 0.0, y: 0.0, w: 120.0, h: 44.0 };
        let b = GlideRect { x: 200.0, y: 0.0, w: 44.0, h: 44.0 };
        assert_eq!(a.lerp(&b, 0.0), a);
        assert_eq!(a.lerp(&b, 1.0), b);
        let mid = a.lerp(&b, 0.5);
        assert_eq!(mid.x, 100.0);
        assert_eq!(mid.w, 82.0);
        // Overshoot past the target keeps at least a circle.
        assert!(a.lerp(&b, 1.4).w >= 44.0);
    }
}
