//! The quiet words next to the phone: which mode, whose phone, how it is connected and what is
//! measured. Shown beside the control bar when the pane has room to spare.

use super::glyph;
use super::model::{clock, RouteKind, StageMode, StageModel, Tone};
use super::popovers::{wrapped, Kind};
use super::rail::set_class;
use crate::design::widgets::lens::SegmentedControl;
use crate::design::widgets::{set_accessible_label, text};
use adw::prelude::*;
use conduit_scrcpy::camera::format_live_size;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What a press in the info area asks for.
pub struct InfoActions {
    pub mode: Rc<dyn Fn(StageMode)>,
    /// Open a settings popover next to the pressed chip.
    pub open: Rc<dyn Fn(Kind, gtk::Widget)>,
    /// The improving step; gets the widget to anchor a popover to.
    pub improve: Rc<dyn Fn(gtk::Widget)>,
}

struct Chip {
    root: gtk::Button,
    label: gtk::Label,
    icon: RefCell<gtk::Widget>,
    symbol: Cell<&'static str>,
}

impl Chip {
    fn new(symbol: &'static str, a11y: &str) -> Chip {
        let root = gtk::Button::new();
        root.add_css_class("cm-chip");
        root.set_valign(gtk::Align::Center);
        root.set_focus_on_click(false);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        row.set_halign(gtk::Align::Center);
        let icon = glyph(symbol, 17, false);
        let label = gtk::Label::new(None);
        row.append(&icon);
        row.append(&label);
        root.set_child(Some(&row));
        set_accessible_label(&root, a11y, true);
        Chip { root, label, icon: RefCell::new(icon), symbol: Cell::new(symbol) }
    }

    fn set(&self, symbol: &'static str, label: &str) {
        self.label.set_text(label);
        if self.symbol.replace(symbol) != symbol {
            let new = glyph(symbol, 17, false);
            if let Some(row) = self.root.child().and_downcast::<gtk::Box>() {
                let old = self.icon.replace(new.clone());
                row.remove(&old);
                row.prepend(&new);
            }
        }
    }
}

/// See the module docs.
pub struct Info {
    pub root: gtk::Box,
    modes: Rc<SegmentedControl>,
    quiet: Rc<Cell<bool>>,
    name: gtk::Label,
    dot: gtk::Box,
    status: gtk::Label,
    rec: gtk::Box,
    rec_time: gtk::Label,
    rec_size: gtk::Label,
    stats: gtk::Grid,
    stat_rows: RefCell<Vec<(&'static str, gtk::Label)>>,
    limit_box: gtk::Box,
    limit: gtk::Label,
    step: gtk::Button,
    quality: Chip,
    connection: Chip,
    webcam: Chip,
}

impl Info {
    pub fn new(a: InfoActions) -> Info {
        let quiet = Rc::new(Cell::new(false));
        let modes = SegmentedControl::new(&["Screen", "Camera"], 0);
        {
            let (q, f) = (Rc::clone(&quiet), Rc::clone(&a.mode));
            modes.connect_changed(move |i| {
                if !q.get() {
                    f(if i == 1 { StageMode::Camera } else { StageMode::Screen });
                }
            });
        }
        let name = text("", &["cg-title", "cg-ink-strong"]);
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("cm-dot");
        dot.set_valign(gtk::Align::Center);
        let status = text("", &["cg-label", "cg-ink-body"]);
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let rec = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        rec.set_visible(false);
        let rec_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        rec_dot.add_css_class("cm-dot");
        rec_dot.add_css_class("rec");
        rec_dot.set_valign(gtk::Align::Center);
        let rec_time = text("", &["cg-label", "cg-ink-strong", "cm-tnum"]);
        let rec_size = text("", &["cg-label", "cg-ink-muted", "cm-tnum"]);
        rec.append(&rec_dot);
        rec.append(&rec_time);
        rec.append(&rec_size);
        let stats = gtk::Grid::new();
        stats.set_row_spacing(5);
        stats.set_column_spacing(18);
        let limit = wrapped("", &["cg-caption", "cg-ink-muted"]);
        let step = gtk::Button::with_label("");
        step.add_css_class("cm-step");
        step.set_halign(gtk::Align::Start);
        let quality = Chip::new("tune", "Quality");
        let connection = Chip::new("usb", "Connection");
        let webcam = Chip::new("videocam", "Use as webcam");
        for (chip, kind) in [(&quality, Kind::Quality), (&connection, Kind::Connection), (&webcam, Kind::Webcam)] {
            let f = Rc::clone(&a.open);
            chip.root.connect_clicked(move |b| f(kind, b.clone().upcast()));
        }
        {
            let f = Rc::clone(&a.improve);
            step.connect_clicked(move |b| f(b.clone().upcast()));
        }

        let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        status_row.append(&dot);
        status_row.append(&status);
        let chips = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        for c in [&quality, &connection, &webcam] {
            chips.append(&c.root);
        }
        let limit_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        limit_box.append(&limit);
        limit_box.append(&step);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        modes.root.set_halign(gtk::Align::Start);
        modes.root.set_margin_top(4);
        root.append(&modes.root);
        spacer.set_vexpand(true);
        root.append(&spacer);
        words.append(&name);
        status_row.set_margin_top(6);
        words.append(&status_row);
        rec.set_margin_top(6);
        words.append(&rec);
        stats.set_margin_top(18);
        words.append(&stats);
        limit_box.set_margin_top(16);
        words.append(&limit_box);
        root.append(&words);
        chips.set_margin_top(18);
        chips.set_margin_bottom(4);
        root.append(&chips);
        Info {
            root, modes, quiet, name, dot, status, rec, rec_time, rec_size, stats,
            stat_rows: RefCell::default(), limit_box, limit, step, quality, connection, webcam,
        }
    }

    pub fn update(&self, m: &StageModel) {
        self.quiet.set(true);
        self.modes.set_selected(if m.mode == StageMode::Camera { 1 } else { 0 });
        self.quiet.set(false);
        self.name.set_text(m.phone.as_deref().unwrap_or(""));
        self.name.set_visible(m.phone.is_some());
        let (tone, line) = m.status();
        let line = if m.sample { format!("{line} · sample data") } else { line };
        self.status.set_text(&line);
        self.dot.set_tooltip_text(Some(&line));
        for (class, t) in [("live", Tone::Live), ("busy", Tone::Busy), ("problem", Tone::Problem)] {
            set_class(&self.dot, class, tone == t);
        }
        self.rec.set_visible(m.recording.is_some());
        if let Some(r) = &m.recording {
            self.rec_time.set_text(&clock(r.seconds));
            self.rec_size.set_text(&format_live_size(r.bytes));
        }
        let rows = m.stat_rows();
        self.set_stats(&rows);
        let route = m.route.as_ref().filter(|_| m.phase != super::Phase::NoPhone);
        let limit = route.and_then(|r| r.limit.as_deref());
        let step = route.and_then(|r| r.step.as_deref());
        self.limit.set_text(limit.unwrap_or(""));
        self.limit_box.set_visible(limit.is_some() || step.is_some());
        self.step.set_visible(step.is_some());
        self.step.set_label(step.unwrap_or(""));
        self.quality.set("tune", m.quality.title(m.mode));
        let (sym, label) = match m.route.as_ref().map(|r| r.kind) {
            Some(RouteKind::Usb) => ("usb", "Cable"),
            Some(_) => match m.route.as_ref().map_or("Wi-Fi", |r| r.link) {
                "Wi-Fi" => ("wifi", "Wi-Fi"),
                link => ("lan", link),
            },
            None => ("link", "Connection"),
        };
        self.connection.set(sym, label);
        let phone = m.phase != super::Phase::NoPhone;
        self.quality.root.set_visible(phone);
        self.connection.root.set_visible(phone);
        self.webcam.root.set_visible(phone && m.mode == StageMode::Camera);
        self.webcam.set("videocam", if m.webcam.feeding { "Webcam on" } else { "Webcam" });
        set_class(&self.webcam.root, "on", m.webcam.feeding);
    }

    /// Label and value per row; the widgets stay while the set of rows does.
    fn set_stats(&self, rows: &[(&'static str, String)]) {
        let mut have = self.stat_rows.borrow_mut();
        let same = have.len() == rows.len() && have.iter().zip(rows).all(|(a, b)| a.0 == b.0);
        if !same {
            while let Some(w) = self.stats.first_child() {
                self.stats.remove(&w);
            }
            have.clear();
            for (i, (name, _)) in rows.iter().enumerate() {
                let y = i32::try_from(i).unwrap_or(0);
                let l = text(name, &["cg-caption", "cg-ink-faint"]);
                let v = text("", &["cg-caption", "cg-ink-body", "cm-tnum"]);
                self.stats.attach(&l, 0, y, 1, 1);
                self.stats.attach(&v, 1, y, 1, 1);
                have.push((name, v));
            }
        }
        for ((_, l), (_, v)) in have.iter().zip(rows) {
            l.set_text(v);
        }
        self.stats.set_visible(!rows.is_empty());
    }
}
