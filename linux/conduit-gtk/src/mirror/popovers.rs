//! The stage's popovers: connection (the full view over Wi-Fi), webcam and the "more" menu, plus
//! the shared parts the quality popover uses. Each is a [`Panel`] that follows the model while it
//! is open, so a state that changes underneath (arming, a device plugged in) is never stale.

use super::glyph;
use super::model::{Cb, Connection, ConnectionEdit, Control, Opt, OptId, StageActions, StageModel};
use super::rail::{set_class, shortcut, shortcut_label, symbol};
use crate::design::mac;
use crate::design::widgets::controls::pixel_switch;
use crate::design::widgets::{set_accessible_label, text};
use adw::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Width of a settings popover's content.
pub const PANEL_W: i32 = 296;

/// Popover content that can follow the model.
pub trait Panel {
    fn root(&self) -> gtk::Widget;
    fn update(&self, m: &StageModel);
}

/// Which popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Quality,
    Connection,
    Webcam,
    Options,
    More,
}

/// An open popover and its content.
pub struct Open {
    pub kind: Kind,
    pub popover: gtk::Popover,
    pub panel: Box<dyn Panel>,
}

impl Open {
    /// Shows `panel` next to `anchor`. `closed` runs once, after the popover is gone.
    pub fn show(kind: Kind, anchor: &gtk::Widget, position: gtk::PositionType, panel: Box<dyn Panel>, closed: impl Fn() + 'static) -> Open {
        let popover = gtk::Popover::new();
        popover.add_css_class("cm-pop");
        set_class(&popover, "cm-menu", kind == Kind::More);
        if mac::enabled() {
            popover.remove_css_class("cm-pop");
            popover.add_css_class("mac-pop");
            set_class(&popover, "menu", kind == Kind::More);
        }
        popover.set_position(position);
        popover.set_has_arrow(false);
        popover.set_child(Some(&panel.root()));
        popover.set_parent(anchor);
        match position {
            gtk::PositionType::Top => popover.set_offset(0, -8),
            gtk::PositionType::Bottom => popover.set_offset(0, 8),
            gtk::PositionType::Left => popover.set_offset(-10, 0),
            _ => popover.set_offset(10, 0),
        }
        popover.connect_closed(move |p| {
            closed();
            // Unparenting inside the signal would drop the popover it is emitted on.
            let p = p.clone();
            gtk::glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
        Open { kind, popover, panel }
    }
}

/// The class of the look that is on.
pub(super) fn own(old: &'static str, new: &'static str) -> &'static str {
    if mac::enabled() { new } else { old }
}

pub(super) fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
    l.set_max_width_chars(1);
    l.set_hexpand(true);
    l
}

pub(super) fn column() -> gtk::Box {
    let c = gtk::Box::new(gtk::Orientation::Vertical, 0);
    c.set_size_request(PANEL_W, -1);
    c
}

/// A heading of a popover.
pub(super) fn heading(s: &str) -> gtk::Label {
    let l = text(s, &["cg-section-title", "cg-ink-strong"]);
    l.set_accessible_role(gtk::AccessibleRole::Heading);
    l
}

/// One of a few short choices, as connected buttons that share the row.
pub(super) struct Choices {
    pub root: gtk::Box,
    buttons: Vec<gtk::ToggleButton>,
    quiet: Rc<Cell<bool>>,
}

impl Choices {
    pub fn new(labels: &[String], a11y: &str, changed: impl Fn(usize) + 'static) -> Choices {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        root.add_css_class(own("cm-choices", "mac-seg"));
        root.set_homogeneous(true);
        root.set_accessible_role(gtk::AccessibleRole::Group);
        set_accessible_label(&root, a11y, false);
        let quiet = Rc::new(Cell::new(false));
        let changed = Rc::new(changed);
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            let b = gtk::ToggleButton::with_label(l);
            if !mac::enabled() {
                b.add_css_class("cm-choice");
            }
            if let Some(first) = buttons.first() {
                b.set_group(Some(first));
            }
            let (q, f) = (Rc::clone(&quiet), Rc::clone(&changed));
            b.connect_toggled(move |b| {
                if b.is_active() && !q.get() {
                    f(i);
                }
            });
            root.append(&b);
            buttons.push(b);
        }
        Choices { root, buttons, quiet }
    }

    /// Follows the model without reporting a change. `None` selects nothing.
    pub fn set(&self, i: Option<usize>) {
        self.quiet.set(true);
        for (n, b) in self.buttons.iter().enumerate() {
            b.set_active(Some(n) == i);
        }
        self.quiet.set(false);
    }

    pub fn len(&self) -> usize {
        self.buttons.len()
    }
}

/// A row that is one of several options: title, a quiet second line, a check when chosen.
pub(super) struct OptionRow {
    pub root: gtk::Button,
    check: gtk::Widget,
    pub detail: gtk::Label,
}

impl OptionRow {
    pub fn new(title: &str, detail: &str, pressed: impl Fn() + 'static) -> OptionRow {
        let root = gtk::Button::new();
        root.add_css_class(own("cm-option", "mac-pick"));
        root.set_accessible_role(gtk::AccessibleRole::Radio);
        set_accessible_label(&root, title, false);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        let t = text(title, &["cg-row-title", "cm-option-title"]);
        t.set_ellipsize(gtk::pango::EllipsizeMode::End);
        col.append(&t);
        let d = text(detail, &["cg-caption", "cg-ink-muted", "cm-tnum"]);
        d.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        d.set_visible(!detail.is_empty());
        col.append(&d);
        row.append(&col);
        let check = glyph("check", 18, false);
        check.set_valign(gtk::Align::Center);
        check.set_opacity(0.0);
        row.append(&check);
        root.set_child(Some(&row));
        root.connect_clicked(move |_| pressed());
        OptionRow { root, check, detail: d }
    }

    pub fn set(&self, on: bool) {
        set_class(&self.root, "on", on);
        self.check.set_opacity(if on { 1.0 } else { 0.0 });
        self.root.update_state(&[gtk::accessible::State::Checked(if on {
            gtk::AccessibleTristate::True
        } else {
            gtk::AccessibleTristate::False
        })]);
    }
}

// ---- Connection -------------------------------------------------------------------------------

/// The full view over Wi-Fi: on or off, arming, and when it turns itself off.
pub struct ConnectionPanel {
    root: gtk::Box,
    switch: gtk::Switch,
    dot: gtk::Box,
    state: gtk::Label,
    detail: gtk::Label,
    error: gtk::Label,
    arm: gtk::Button,
    disarm: gtk::Button,
    idle_head: gtk::Label,
    idle_box: gtk::Box,
    idle: RefCell<Option<(Vec<String>, Choices)>>,
    quiet: Rc<Cell<bool>>,
    edit: Cb<ConnectionEdit>,
}

impl ConnectionPanel {
    pub fn new(m: &StageModel, a: &StageActions) -> ConnectionPanel {
        let root = column();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let title = heading("Full view over Wi-Fi");
        title.set_hexpand(true);
        let switch = pixel_switch();
        set_accessible_label(&switch, "Full view over Wi-Fi", false);
        head.append(&title);
        head.append(&switch);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.set_margin_top(12);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("cm-dot");
        dot.set_valign(gtk::Align::Center);
        let state = text("", &["cg-row-title", "cg-ink-strong"]);
        state.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.append(&dot);
        line.append(&state);
        let detail = wrapped("", &["cg-caption", "cg-ink-muted"]);
        detail.set_margin_top(6);
        let error = wrapped("", &["cg-caption", "cm-error"]);
        error.set_margin_top(8);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let arm = gtk::Button::with_label("");
        arm.add_css_class(own("cg-action", "mac-btn"));
        arm.add_css_class(own("cg-small", "primary"));
        let disarm = gtk::Button::with_label("Disarm");
        for c in if mac::enabled() { &["mac-btn"][..] } else { &["cg-action", "cg-glassy", "cg-small"][..] } {
            disarm.add_css_class(c);
        }
        for b in [&arm, &disarm] {
            b.set_margin_top(14);
            buttons.append(b);
        }
        let idle_head = text("Turn off when idle", &["cg-label", "cg-ink-body"]);
        idle_head.set_margin_top(18);
        let idle_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        idle_box.set_margin_top(8);
        for w in [head.upcast_ref::<gtk::Widget>(), line.upcast_ref(), detail.upcast_ref(), error.upcast_ref(), buttons.upcast_ref(), idle_head.upcast_ref(), idle_box.upcast_ref()] {
            root.append(w);
        }
        let quiet = Rc::new(Cell::new(false));
        let edit = Rc::clone(&a.connection);
        {
            let (q, f) = (Rc::clone(&quiet), Rc::clone(&edit));
            switch.connect_active_notify(move |s| {
                if !q.get() {
                    f(ConnectionEdit::Enabled(s.is_active()));
                }
            });
            let f = Rc::clone(&edit);
            arm.connect_clicked(move |_| f(ConnectionEdit::Arm));
            let f = Rc::clone(&edit);
            disarm.connect_clicked(move |_| f(ConnectionEdit::Disarm));
        }
        let p = ConnectionPanel {
            root, switch, dot, state, detail, error, arm, disarm, idle_head, idle_box,
            idle: RefCell::new(None), quiet, edit,
        };
        p.update(m);
        p
    }

    fn follow(&self, c: &Connection) {
        self.quiet.set(true);
        self.switch.set_active(c.on);
        self.quiet.set(false);
        self.switch.set_sensitive(c.can_toggle && !c.busy);
        for (class, on) in [("live", c.ready), ("busy", c.busy && !c.ready)] {
            set_class(&self.dot, class, on);
        }
        self.state.set_text(&c.state);
        self.detail.set_text(&c.detail);
        self.error.set_text(c.error.as_deref().unwrap_or(""));
        self.error.set_visible(c.error.is_some());
        self.arm.set_label(c.arm.as_deref().unwrap_or(""));
        self.arm.set_visible(c.arm.is_some());
        self.arm.set_sensitive(c.can_arm && !c.busy);
        self.disarm.set_visible(c.can_disarm);
        self.disarm.set_sensitive(!c.busy);
        let show_idle = !c.idle_labels.is_empty() && c.on;
        self.idle_head.set_visible(show_idle);
        self.idle_box.set_visible(show_idle);
        let mut idle = self.idle.borrow_mut();
        if idle.as_ref().is_none_or(|(l, _)| *l != c.idle_labels) {
            while let Some(w) = self.idle_box.first_child() {
                self.idle_box.remove(&w);
            }
            let f = Rc::clone(&self.edit);
            let row = Choices::new(&c.idle_labels, "Turn off when idle", move |i| f(ConnectionEdit::Idle(i)));
            self.idle_box.append(&row.root);
            *idle = Some((c.idle_labels.clone(), row));
        }
        if let Some((_, row)) = &*idle {
            row.set((c.idle < row.len()).then_some(c.idle));
        }
    }
}

impl Panel for ConnectionPanel {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn update(&self, m: &StageModel) {
        self.follow(&m.connection);
    }
}

// ---- Webcam -----------------------------------------------------------------------------------

/// Loads the loopback module the way other apps expect a webcam.
pub const LOOPBACK_COMMAND: &str = "sudo modprobe v4l2loopback exclusive_caps=1 card_label=\"Conduit Camera\"";

/// What the webcam list is built from.
type WebcamKey = Option<Vec<(String, String)>>;

/// Uses the phone's camera as a webcam: which loopback device it feeds.
pub struct WebcamPanel {
    root: gtk::Box,
    body: gtk::Box,
    built: RefCell<Option<WebcamKey>>,
    rows: RefCell<Vec<(Option<usize>, OptionRow)>>,
    pick: Cb<Option<usize>>,
}

impl WebcamPanel {
    pub fn new(m: &StageModel, a: &StageActions) -> WebcamPanel {
        let root = column();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = heading("Use as webcam");
        title.set_hexpand(true);
        let rescan = gtk::Button::new();
        rescan.add_css_class(own("cm-rail-btn", "mac-ib"));
        rescan.set_child(Some(&glyph("refresh", 18, false)));
        set_accessible_label(&rescan, "Look for devices again", true);
        let f = Rc::clone(&a.rescan_webcams);
        rescan.connect_clicked(move |_| f(()));
        head.append(&title);
        head.append(&rescan);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
        body.set_margin_top(6);
        root.append(&head);
        root.append(&body);
        let p = WebcamPanel { root, body, built: RefCell::new(None), rows: RefCell::default(), pick: Rc::clone(&a.webcam) };
        p.update(m);
        p
    }

    fn build(&self, devices: &WebcamKey) {
        while let Some(w) = self.body.first_child() {
            self.body.remove(&w);
        }
        let mut rows = Vec::new();
        match devices {
            None => self.body.append(&wrapped("Looking for video devices…", &["cg-caption", "cg-ink-muted"])),
            Some(d) if d.is_empty() => {
                self.body.append(&wrapped(
                    "This computer has no loopback video device yet. Install v4l2loopback, then load it:",
                    &["cg-caption", "cg-ink-muted"],
                ));
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                line.add_css_class("cm-command");
                line.set_margin_top(10);
                let cmd = wrapped(LOOPBACK_COMMAND, &["cg-code", "cm-code"]);
                cmd.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                let copy = gtk::Button::new();
                copy.add_css_class(own("cm-rail-btn", "mac-ib"));
                copy.set_valign(gtk::Align::Start);
                copy.set_child(Some(&glyph("content_copy", 17, false)));
                set_accessible_label(&copy, "Copy command", true);
                copy.connect_clicked(|b| {
                    b.clipboard().set_text(LOOPBACK_COMMAND);
                    b.set_child(Some(&glyph("check", 17, false)));
                });
                line.append(&cmd);
                line.append(&copy);
                self.body.append(&line);
            }
            Some(d) => {
                let f = Rc::clone(&self.pick);
                let off = OptionRow::new("Off", "", move || f(None));
                self.body.append(&off.root);
                rows.push((None, off));
                for (i, (name, path)) in d.iter().enumerate() {
                    let f = Rc::clone(&self.pick);
                    let r = OptionRow::new(name, path, move || f(Some(i)));
                    self.body.append(&r.root);
                    rows.push((Some(i), r));
                }
            }
        }
        self.rows.replace(rows);
    }
}

impl Panel for WebcamPanel {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn update(&self, m: &StageModel) {
        let w = &m.webcam;
        if self.built.borrow().as_ref() != Some(&w.devices) {
            self.build(&w.devices);
            self.built.replace(Some(w.devices.clone()));
        }
        for (i, r) in self.rows.borrow().iter() {
            r.set(*i == w.selected);
            if let (Some(i), Some(d)) = (i, &w.devices) {
                let path = d.get(*i).map(|d| d.1.as_str()).unwrap_or("");
                let live = w.feeding && w.selected == Some(*i);
                r.detail.set_text(&if live { format!("In use · {path}") } else { path.to_owned() });
            }
        }
    }
}

// ---- Options ------------------------------------------------------------------------------------

enum OptWidget {
    Switch(gtk::Switch),
    Value(gtk::Label),
}

/// Start, recording and window choices: switches and buttons, one per line.
pub struct OptionsPanel {
    root: gtk::Box,
    list: gtk::Box,
    rows: RefCell<Vec<(OptId, OptWidget)>>,
    quiet: Rc<Cell<bool>>,
    pick: Cb<OptId>,
}

impl OptionsPanel {
    pub fn new(m: &StageModel, a: &StageActions) -> OptionsPanel {
        let root = column();
        root.append(&heading("Options"));
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        list.set_margin_top(8);
        root.append(&list);
        let p = OptionsPanel { root, list, rows: RefCell::default(), quiet: Rc::default(), pick: Rc::clone(&a.option) };
        p.update(m);
        p
    }

    fn row(&self, o: &Opt) -> OptWidget {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
        col.set_valign(gtk::Align::Center);
        col.append(&wrapped(o.title, &["cg-row-title"]));
        let detail = wrapped(&o.detail, &["cg-caption", "cg-ink-muted"]);
        detail.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        detail.set_visible(!o.detail.is_empty());
        col.append(&detail);
        line.append(&col);
        let (f, id) = (Rc::clone(&self.pick), o.id);
        if o.on.is_none() {
            let b = gtk::Button::new();
            b.add_css_class(own("cm-option", "mac-pick"));
            b.set_margin_start(-10);
            b.set_margin_end(-10);
            line.append(&glyph("chevron_right", 18, false));
            b.set_child(Some(&line));
            set_accessible_label(&b, o.title, false);
            b.connect_clicked(move |_| f(id));
            self.list.append(&b);
            return OptWidget::Value(detail);
        }
        let s = pixel_switch();
        s.set_valign(gtk::Align::Center);
        set_accessible_label(&s, o.title, false);
        line.set_margin_top(7);
        line.set_margin_bottom(7);
        line.append(&s);
        let q = Rc::clone(&self.quiet);
        s.connect_active_notify(move |_| {
            if !q.get() {
                f(id);
            }
        });
        self.list.append(&line);
        OptWidget::Switch(s)
    }
}

impl Panel for OptionsPanel {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn update(&self, m: &StageModel) {
        let same = self.rows.borrow().iter().map(|r| r.0).eq(m.options.iter().map(|o| o.id));
        self.quiet.set(true);
        if !same {
            while let Some(w) = self.list.first_child() {
                self.list.remove(&w);
            }
            let rows = m.options.iter().map(|o| (o.id, self.row(o))).collect();
            self.rows.replace(rows);
        }
        for ((_, w), o) in self.rows.borrow().iter().zip(&m.options) {
            match w {
                OptWidget::Switch(s) => s.set_active(o.on == Some(true)),
                OptWidget::Value(l) => l.set_text(&o.detail),
            }
        }
        self.quiet.set(false);
    }
}

// ---- More ---------------------------------------------------------------------------------------

/// What the menu can open besides pressing controls.
type OpenOther = Rc<dyn Fn(Kind)>;

/// Everything that is not on the rail: what did not fit there, sound, awake, other views.
pub struct MoreMenu {
    root: gtk::Box,
    toggles: Vec<(Control, gtk::Button, gtk::Widget)>,
}

impl MoreMenu {
    pub fn new(m: &StageModel, a: &StageActions, overflow: &[Control], settings: &[Kind], close: Rc<dyn Fn()>, open: OpenOther) -> MoreMenu {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_size_request(232, -1);
        let mut toggles = Vec::new();
        let sep = || {
            let s = gtk::Separator::new(gtk::Orientation::Horizontal);
            s.add_css_class(own("cm-sep", "mac-sep"));
            s
        };
        let add = |c: Control, toggles: &mut Vec<(Control, gtk::Button, gtk::Widget)>| {
            let on = m.is_on(c);
            let stateful = matches!(c, Control::Sound | Control::StayAwake);
            let accel = shortcut(c).map(shortcut_label);
            let (b, end) = menu_row(sign(symbol(c, m.mode, on), super::mac::chrome::symbol(c, m.mode, on)), c.title(m.mode, on), accel.as_deref(), stateful);
            if let Some(why) = m.caps.why_blocked(c) {
                b.set_tooltip_text(Some(why));
            }
            let (f, close) = (Rc::clone(&a.control), Rc::clone(&close));
            b.connect_clicked(move |_| {
                if !stateful {
                    close();
                }
                f(c);
            });
            root.append(&b);
            toggles.push((c, b, end));
        };
        for c in overflow {
            add(*c, &mut toggles);
        }
        let kept: Vec<Control> = [Control::Sound, Control::StayAwake].into_iter().filter(|c| m.caps.offers(*c)).collect();
        let screen = m.mode == super::StageMode::Screen;
        if !overflow.is_empty() && (screen && !kept.is_empty() || !settings.is_empty()) {
            root.append(&sep());
        }
        if screen {
            for c in &kept {
                add(*c, &mut toggles);
            }
        }
        for k in settings {
            let (sym, line, label) = match k {
                Kind::Quality => ("tune", mac::ic::SPEED, "Quality…"),
                Kind::Connection => ("wifi", mac::ic::WIFI, "Connection…"),
                Kind::Options => ("settings", mac::ic::SETTINGS, "Options…"),
                _ => ("videocam", mac::ic::DESKTOP, "Use as webcam…"),
            };
            let (b, _) = menu_row(sign(sym, line), label, None, false);
            let (open, k, close) = (Rc::clone(&open), *k, Rc::clone(&close));
            b.connect_clicked(move |_| {
                close();
                open(k);
            });
            root.append(&b);
        }
        if m.caps.offers(Control::External) {
            root.append(&sep());
            add(Control::External, &mut toggles);
        }
        let p = MoreMenu { root, toggles };
        p.update(m);
        p
    }
}

/// The icon of the look that is on.
fn sign(symbol: &str, line: &'static str) -> gtk::Widget {
    if mac::enabled() { mac::icon(line, 16).upcast() } else { glyph(symbol, 19, false) }
}

fn menu_row(icon: gtk::Widget, label: &str, accel: Option<&str>, check: bool) -> (gtk::Button, gtk::Widget) {
    let b = gtk::Button::new();
    b.add_css_class(own("cm-menu-item", "mac-item"));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&icon);
    let l = text(label, &[]);
    l.set_hexpand(true);
    row.append(&l);
    let end: gtk::Widget = if check {
        glyph("check", 18, false)
    } else {
        text(accel.unwrap_or(""), &["cg-caption", "cg-ink-faint"]).upcast()
    };
    row.append(&end);
    b.set_child(Some(&row));
    set_accessible_label(&b, label, false);
    (b, end)
}

impl Panel for MoreMenu {
    fn root(&self) -> gtk::Widget {
        self.root.clone().upcast()
    }

    fn update(&self, m: &StageModel) {
        for (c, b, end) in &self.toggles {
            b.set_sensitive(m.enabled(*c));
            if matches!(c, Control::Sound | Control::StayAwake) {
                let on = m.is_on(*c);
                end.set_opacity(if on { 1.0 } else { 0.0 });
                b.update_state(&[gtk::accessible::State::Checked(if on {
                    gtk::AccessibleTristate::True
                } else {
                    gtk::AccessibleTristate::False
                })]);
            }
        }
    }
}
