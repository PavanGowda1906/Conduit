//! Pieces shared by the transfer panel and Activity: the speed graph, one file's line, what can be done with received
//! files, and an open Activity entry.

use crate::design::icon;
use crate::design::widgets::pixel::toggle_class;
use crate::design::widgets::text;
use crate::features::handoff::{Handoff, ReceiptAction};
use crate::features::transfers::meter::{highest, rate_text};
use crate::features::transfers::monitor::{FileState, Row};
use crate::features::transfers::{is_private, words, Batch, Receipt};
use gtk::{cairo, gdk, prelude::*};
use std::cell::RefCell;
use std::rc::Rc;

/// A name that Privacy Blur hides.
pub const SECRET: &str = "tp-secret";

pub fn name_label(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    l
}

/// Speed over time: the newest at the right edge, scaled to the highest.
pub struct Graph {
    pub root: gtk::Overlay,
    area: gtk::DrawingArea,
    peak: gtk::Label,
    data: Rc<RefCell<(Vec<f64>, usize)>>,
}

impl Graph {
    pub fn new(height: i32) -> Graph {
        super::install_css();
        let data: Rc<RefCell<(Vec<f64>, usize)>> = Rc::default();
        let area = gtk::DrawingArea::new();
        area.set_content_height(height);
        area.set_accessible_role(gtk::AccessibleRole::Presentation);
        let d = Rc::clone(&data);
        area.set_draw_func(move |a, cr, w, h| {
            let (series, capacity) = &*d.borrow();
            let _ = draw(cr, &a.color(), (f64::from(w), f64::from(h)), series, *capacity);
        });
        let peak = text("", &["tp-peak", "cg-numeric"]);
        peak.set_halign(gtk::Align::Start);
        peak.set_valign(gtk::Align::Start);
        let root = gtk::Overlay::new();
        root.add_css_class("tp-graph");
        root.set_overflow(gtk::Overflow::Hidden);
        root.set_child(Some(&area));
        root.add_overlay(&peak);
        Graph { root, area, peak, data }
    }

    pub fn set(&self, series: &[f64], capacity: usize) {
        self.peak.set_visible(series.len() >= 2);
        self.peak.set_text(&rate_text(highest(series)));
        self.data.replace((series.to_vec(), capacity));
        self.area.queue_draw();
    }
}

/// Where the line goes: `series` ends at the right edge of a `w` by `h` box with room for `capacity` points.
fn points(series: &[f64], capacity: usize, (w, h): (f64, f64)) -> Vec<(f64, f64)> {
    if series.len() < 2 {
        return Vec::new();
    }
    const INSET: f64 = 6.0;
    let top = highest(series).max(1.0);
    let step = w / (capacity.max(2) - 1) as f64;
    let start = w - step * (series.len() - 1) as f64;
    let y = |v: f64| INSET + (h - 2.0 * INSET) * (1.0 - v / top);
    series.iter().enumerate().map(|(i, v)| (start + step * i as f64, y(*v))).collect()
}

fn draw(cr: &cairo::Context, c: &gdk::RGBA, size: (f64, f64), series: &[f64], capacity: usize) -> Result<(), cairo::Error> {
    let (w, h) = size;
    let (r, g, b) = (f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()));
    cr.set_line_width(0.5);
    cr.set_source_rgba(r, g, b, 0.25);
    for i in 1..=3 {
        let y = h * f64::from(i) / 4.0;
        cr.move_to(10.0, y);
        cr.line_to(w - 10.0, y);
        cr.stroke()?;
    }
    let pts = points(series, capacity, size);
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return Ok(()) };
    let line = || pts.iter().for_each(|p| cr.line_to(p.0, p.1));
    line();
    cr.line_to(last.0, h);
    cr.line_to(first.0, h);
    cr.close_path();
    let fade = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
    fade.add_color_stop_rgba(0.0, r, g, b, 0.35);
    fade.add_color_stop_rgba(1.0, r, g, b, 0.02);
    cr.set_source(&fade)?;
    cr.fill()?;
    line();
    cr.set_line_width(2.0);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.set_source_rgba(r, g, b, 1.0);
    cr.stroke()
}

/// An arrow, the name, and how it stands.
pub struct FileLine {
    pub root: gtk::Box,
    arrow: gtk::Widget,
    name: gtk::Label,
    status: gtk::Label,
}

impl FileLine {
    pub fn new() -> FileLine {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let arrow = icon::icon("arrow_downward", 14, false);
        arrow.add_css_class("tp-arrow");
        let name = name_label("", &["tp-name"]);
        name.set_hexpand(true);
        let status = text("", &["tp-status", "cg-numeric"]);
        root.append(&arrow);
        root.append(&name);
        root.append(&status);
        FileLine { root, arrow, name, status }
    }

    pub fn set(&self, r: &Row, status: &str) {
        icon::set_symbol(&self.arrow, if r.file.incoming { "arrow_downward" } else { "arrow_upward" });
        self.name.set_text(words::or_file(&r.file.name));
        toggle_class(&self.name, SECRET, is_private());
        self.status.set_text(status);
        toggle_class(&self.status, "tp-failed", r.state == FileState::Failed);
    }
}

/// Open / Show in folder / Copy for files the phone sent. `opened` runs after Open.
pub fn receipt_actions(handoff: &Rc<Handoff>, r: &Receipt, opened: impl Fn() + 'static) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let note = text("Moved or deleted", &["cg-caption", "cg-ink-muted"]);
    note.set_visible(false);
    let opened = Rc::new(opened);
    let add = |label: &str, primary: bool, act: ReceiptAction| {
        let b = gtk::Button::with_label(label);
        b.add_css_class("px-chip");
        toggle_class(&b, "px-primary", primary);
        b.set_focus_on_click(false);
        let (handoff, r, note, opened) = (Rc::clone(handoff), r.clone(), note.clone(), Rc::clone(&opened));
        b.connect_clicked(move |b| {
            let (b, note, opened) = (b.clone(), note.clone(), Rc::clone(&opened));
            handoff.act_on_receipt(&r, act, move |there| {
                note.set_visible(!there);
                match act {
                    ReceiptAction::Copy => b.set_label(if there { "Copied" } else { "Copy" }),
                    ReceiptAction::Open if there => opened(),
                    _ => {}
                }
            });
        });
        line.append(&b);
    };
    if r.can_open {
        add("Open", true, ReceiptAction::Open);
    }
    add("Show in folder", !r.can_open, ReceiptAction::Show);
    add("Copy", false, ReceiptAction::Copy);
    line.append(&note);
    line
}

/// Most files that are listed one by one.
pub const MAX_ROWS: usize = 4;

/// An open entry of Activity: graph, sums, files, and what can be done with them.
pub struct BatchView {
    pub root: gtk::Box,
    graph: Option<Graph>,
    summary: gtk::Label,
    files: Vec<FileLine>,
}

impl BatchView {
    pub fn new(handoff: &Rc<Handoff>, b: &Batch) -> BatchView {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let graph = words::batch_has_graph(b).then(|| Graph::new(52));
        if let Some(g) = &graph {
            root.append(&g.root);
        }
        let summary = text("", &["cg-caption", "cg-numeric", "cg-ink-muted"]);
        summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
        root.append(&summary);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let files: Vec<FileLine> = b.files.iter().take(MAX_ROWS).map(|_| FileLine::new()).collect();
        files.iter().for_each(|f| list.append(&f.root));
        if b.files.len() > MAX_ROWS {
            list.append(&text(&format!("+{} more", b.files.len() - MAX_ROWS), &["cg-caption", "cg-ink-muted"]));
        }
        root.append(&list);
        if let Some(r) = &b.receipt {
            if r.failure.is_some() || r.failed() {
                let why = text(&r.detail(), &["cg-label", "px-warn"]);
                why.set_wrap(true);
                root.append(&why);
            }
            if !r.failed() {
                root.append(&receipt_actions(handoff, r, || {}));
            }
        } else if !b.is_running() {
            let (files, failure) = handoff.copied(b);
            if let Some(why) = &failure {
                let why = text(why, &["cg-label", "px-warn"]);
                why.set_wrap(true);
                root.append(&why);
            }
            if !files.is_empty() {
                let total = files.len();
                root.append(&receipt_actions(handoff, &Receipt { files, total, failure: None, can_open: false }, || {}));
            }
        }
        let v = BatchView { root, graph, summary, files };
        v.set(b);
        v
    }

    /// Brings the numbers up to date; for a new shape (see [`words::shape`]) build it anew.
    pub fn set(&self, b: &Batch) {
        if let Some(g) = &self.graph {
            g.set(&b.series, b.series.len());
        }
        self.summary.set_text(&words::summary(b));
        for (line, f) in self.files.iter().zip(&b.files) {
            line.set(f, &words::file_status(f));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_speed_is_at_the_right_edge() {
        let p = points(&[0.0, 50.0, 100.0], 5, (100.0, 52.0));
        assert_eq!(p, [(50.0, 46.0), (75.0, 26.0), (100.0, 6.0)]);
        assert!(points(&[1.0], 5, (100.0, 52.0)).is_empty());
        // Nothing moves: a flat line at the bottom.
        assert!(points(&[0.0, 0.0], 2, (100.0, 52.0)).iter().all(|p| p.1 == 46.0));
    }
}
