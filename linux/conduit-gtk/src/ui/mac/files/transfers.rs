//! What is being copied, in the toolbar: a ring that fills, and the list behind it. The button is
//! there only while there is something to say.

use crate::design::mac::{ic, icon_button, tinted, tool_popover, Palette, Tint, ToolGroup};
use crate::design::widgets::{set_accessible_label, text};
use crate::ui::alerts::sync_children;
use crate::ui::phonefs::ops::{Ops, OpsEvent, Transfer};
use adw::prelude::*;
use conduit_ffi::TransferState;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

/// An arrow each way.
const BOTH_WAYS: &str = "M8 5v14M4.5 15.5L8 19l3.5-3.5M16 19V5M12.5 8.5L16 5l3.5 3.5";

struct Line {
    root: gtk::Box,
    title: gtk::Label,
    rate: gtk::Label,
    detail: gtk::Label,
    bar: gtk::ProgressBar,
}

pub struct Transfers {
    pub group: ToolGroup,
    ops: Rc<Ops>,
    button: gtk::MenuButton,
    ring: gtk::DrawingArea,
    part: Rc<Cell<f64>>,
    rows: gtk::Box,
    lines: RefCell<HashMap<String, Line>>,
}

impl Line {
    fn new(t: &Transfer) -> Line {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        root.add_css_class("mf-transfer");
        let i = tinted(if t.up { ic::UP } else { ic::DOWNLOAD }, 18, Tint::Link).weight(1.7);
        i.update_property(&[gtk::accessible::Property::Label(if t.up { "To the phone" } else { "To this computer" })]);
        root.append(&i);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 5);
        col.set_hexpand(true);
        let title = text("", &["mac-text"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("mac-progress");
        let under = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let detail = text("", &["mac-tiny", "mac-tnum"]);
        detail.set_hexpand(true);
        let rate = text("", &["mac-tiny", "mac-tnum"]);
        under.append(&detail);
        under.append(&rate);
        col.append(&title);
        col.append(&bar);
        col.append(&under);
        root.append(&col);
        if let Some(abort) = t.abort.clone() {
            let x = icon_button(ic::CLOSE, "Stop");
            x.connect_clicked(move |_| abort.abort());
            root.append(&x);
        }
        Line { root, title, rate, detail, bar }
    }

    fn set(&self, t: &Transfer) {
        self.title.set_text(&t.title);
        self.detail.set_text(&t.detail);
        self.rate.set_text(&t.rate);
        self.bar.set_visible(t.state == TransferState::Running);
        self.bar.set_fraction(t.part);
        if t.state == TransferState::Failed {
            self.rate.add_css_class("mac-t-red");
        } else {
            self.rate.remove_css_class("mac-t-red");
        }
    }
}

/// How far the running ones are together, 0 to 1 (pure).
fn whole(list: &[Transfer]) -> Option<f64> {
    let run: Vec<f64> = list.iter().filter(|t| t.state == TransferState::Running).map(|t| t.part).collect();
    (!run.is_empty()).then(|| run.iter().sum::<f64>() / run.len() as f64)
}

impl Transfers {
    pub fn new(ops: &Rc<Ops>) -> Rc<Transfers> {
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let head = text("Transfers", &["mac-strong"]);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        col.set_size_request(320, -1);
        col.append(&head);
        col.append(&rows);
        let pop = tool_popover(&col);
        let group = ToolGroup::new();
        let button = group.menu(BOTH_WAYS, "Transfers", &pop);
        let part = Rc::new(Cell::new(0.0f64));
        let ring = gtk::DrawingArea::new();
        ring.set_can_target(false);
        let p = Rc::clone(&part);
        ring.set_draw_func(move |_, cr, w, h| {
            let pal = Palette::of(adw::StyleManager::default().is_dark());
            let rgb = |c: u32| (f64::from(c >> 16 & 255) / 255.0, f64::from(c >> 8 & 255) / 255.0, f64::from(c & 255) / 255.0);
            let (x, y) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
            let r = x.min(y) - 3.0;
            let from = -std::f64::consts::FRAC_PI_2;
            cr.set_line_width(2.5);
            cr.set_line_cap(gtk::cairo::LineCap::Round);
            for (c, to) in [(pal.track, 1.0), (pal.fill, f64::clamp(p.get(), 0.02, 1.0))] {
                let (cr_r, g, b) = rgb(c);
                cr.set_source_rgb(cr_r, g, b);
                cr.arc(x, y, r, from, from + to * std::f64::consts::TAU);
                let _ = cr.stroke();
            }
        });
        let over = gtk::Overlay::new();
        // The button stays the group's child; the ring lies over it.
        group.root.remove(&button);
        over.set_child(Some(&button));
        over.add_overlay(&ring);
        group.add(&over);
        group.root.set_visible(false);
        let t = Rc::new(Transfers {
            group,
            ops: Rc::clone(ops),
            button,
            ring,
            part,
            rows,
            lines: RefCell::default(),
        });
        let weak = Rc::downgrade(&t);
        ops.connect(move |ev| {
            if let (OpsEvent::Jobs, Some(t)) = (ev, weak.upgrade()) {
                t.refresh();
            }
        });
        let weak = Rc::downgrade(&t);
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(t) = weak.upgrade() else { return glib::ControlFlow::Break };
            // The toolbar around it is what is on screen or not: the group itself may be hidden.
            if t.group.root.parent().is_some_and(|p| p.is_mapped()) {
                t.refresh();
            }
            glib::ControlFlow::Continue
        });
        t.refresh();
        t
    }

    fn refresh(&self) {
        let list = self.ops.transfer_list();
        let open = self.button.popover().is_some_and(|p| p.is_visible());
        // Closing the list by itself while it is read would be rude.
        self.group.root.set_visible(!list.is_empty() || open);
        let whole = whole(&list);
        self.ring.set_visible(whole.is_some());
        if self.part.replace(whole.unwrap_or(0.0)) != self.part.get() {
            self.ring.queue_draw();
        }
        let say = match whole {
            Some(p) => format!("Transfers, {} percent", (p * 100.0).round()),
            None => "Transfers".to_owned(),
        };
        set_accessible_label(&self.button, &say, false);
        let mut lines = self.lines.borrow_mut();
        let mut want: Vec<gtk::Widget> = Vec::new();
        let mut used: HashSet<String> = HashSet::new();
        for t in &list {
            let l = lines.entry(t.key.clone()).or_insert_with(|| Line::new(t));
            l.set(t);
            want.push(l.root.clone().upcast());
            used.insert(t.key.clone());
        }
        lines.retain(|k, _| used.contains(k));
        sync_children(&self.rows, &want);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_counts_running_ones_only() {
        let t = |part, state| Transfer {
            key: String::new(), title: String::new(), up: true, part, rate: String::new(), detail: String::new(), state, abort: None,
        };
        assert_eq!(whole(&[]), None);
        assert_eq!(whole(&[t(1.0, TransferState::Done)]), None);
        assert_eq!(whole(&[t(0.5, TransferState::Running), t(1.0, TransferState::Running), t(0.1, TransferState::Failed)]), Some(0.75));
    }
}
