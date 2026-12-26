//! The page Camera: the running view in numbers (or the start), photo and recording, lens and webcam,
//! and what was taken. The viewfinder is the pane beside it.

use super::parts::{LiveCard, Shots};
use super::phone::{follow, more_link, on_width};
use crate::design::mac::{self, ic, List, Page, Row, Segmented, Tint};
use crate::mirror::model::{clock, Control, StageMode, StageModel};
use crate::mirror::popovers::Kind;
use crate::mirror::rail::set_class;
use crate::ui::Ctx;
use gtk::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

/// The rows that follow the camera's state.
struct Rows {
    photo: gtk::Button,
    record: gtk::Button,
    lens: Rc<Segmented>,
    webcam: Row,
    feed: gtk::Switch,
    choose: gtk::Button,
    quiet: Rc<Cell<bool>>,
}

/// What the webcam row says.
fn webcam_line(m: &StageModel) -> String {
    let w = &m.webcam;
    let name = |i: usize| w.devices.as_ref().and_then(|d| d.get(i)).map(|d| d.0.clone());
    match (&w.devices, w.selected.and_then(name)) {
        (_, Some(n)) if w.feeding => format!("Other apps see the camera as {n}"),
        (_, Some(n)) => format!("Starts with the camera, as {n}"),
        (Some(d), None) if d.is_empty() => "Needs a virtual webcam on this computer".into(),
        _ => "Other apps can use this camera".into(),
    }
}

impl Rows {
    fn follow(&self, m: &StageModel) {
        let here = m.mode == StageMode::Camera;
        self.photo.set_sensitive(here && m.enabled(Control::Screenshot));
        self.record.set_sensitive(here && m.enabled(Control::Record));
        let taking = m.recording.filter(|_| here);
        let label = taking.map_or_else(|| "Record".to_owned(), |r| format!("Stop, {}", clock(r.seconds)));
        mac::set_button(&self.record, &label, Some(if taking.is_some() { ic::STOP } else { ic::RECORD }));
        set_class(&self.record, "destructive", taking.is_some());
        if here {
            self.lens.select(m.camera.lens);
        }
        self.webcam.set_subtitle(&webcam_line(m));
        let has = m.webcam.devices.as_ref().is_some_and(|d| !d.is_empty());
        self.feed.set_visible(has);
        self.choose.set_visible(!has || m.webcam.devices.as_ref().is_some_and(|d| d.len() > 1));
        self.choose.set_label(if has { "Choose" } else { "Set up" });
        self.quiet.set(true);
        self.feed.set_active(m.webcam.selected.is_some());
        self.quiet.set(false);
    }
}

pub fn build(ctx: &Ctx) -> Rc<Page> {
    let page = Page::new("Camera");
    let Some(pane) = crate::mirror::page::existing() else { return page };
    let c = Rc::clone(pane.controller());
    let actions = pane.actions();
    page.column.set_spacing(20);

    let live = mac::section("Live view");
    more_link(&live);
    let card = LiveCard::new(ctx, &c, &actions, StageMode::Camera);
    let both = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    both.set_homogeneous(true);
    both.set_margin_top(12);
    let photo = mac::button("Take photo", Some(ic::CAMERA), mac::Kind::Normal);
    let record = mac::button("Record", Some(ic::RECORD), mac::Kind::Normal);
    for (b, what) in [(&photo, Control::Screenshot), (&record, Control::Record)] {
        let press = Rc::clone(&actions.control);
        b.connect_clicked(move |_| press(what));
        both.append(b);
    }
    card.root.append(&both);
    live.add(&card.root);

    let list = List::new();
    let lens = Segmented::new(&["Back", "Front"], 0);
    let pick = Rc::clone(&actions.lens);
    lens.connect_changed(move |i| pick(i));
    list.add(&Row::new("Lens").icon(ic::FLIP_CAMERA, Tint::Muted).trailing(&lens.root));
    let feed = mac::switch(false, "Use as webcam");
    let choose = mac::button("Set up", None, mac::Kind::Normal);
    choose.connect_clicked(|b| {
        if let Some(p) = crate::mirror::page::existing() {
            p.stage().open_at(Kind::Webcam, b.upcast_ref());
        }
    });
    let webcam = Row::new("Use as webcam").icon(ic::DESKTOP, Tint::Muted).trailing(&choose).trailing(&feed);
    list.add(&webcam);
    let quiet = Rc::new(Cell::new(false));
    let (q, send) = (Rc::clone(&quiet), Rc::clone(&actions.webcam));
    feed.connect_active_notify(move |s| {
        if !q.get() {
            send(s.is_active().then_some(0));
        }
    });
    let settings = mac::section("Camera");
    settings.add(&list.root);

    let all = crate::mirror::captures::captures(ctx);
    let shots = mac::section_link("Photos and recordings", "Open folder", move || all.open_folder(false));
    let (row, small) = (Shots::new(ctx, false, true), Shots::new(ctx, true, true));
    shots.add(&row.root).add(&small.root);

    page.add(&live.root);
    page.add(&settings.root);
    page.add(&shots.root);

    let rows = Rc::new(Rows { photo, record, lens, webcam, feed, choose, quiet });
    let (r, weak, root) = (Rc::clone(&rows), Rc::downgrade(&c), page.root.downgrade());
    c.connect_changed(move || {
        if let (Some(c), Some(_)) = (weak.upgrade(), root.upgrade().filter(|r| r.is_mapped())) {
            r.follow(&c.model());
        }
    });
    let again = Rc::clone(&actions.rescan_webcams);
    follow(&page, &card, StageMode::Camera);
    let c2 = Rc::clone(&c);
    page.root.connect_map(move |_| {
        again(());
        rows.follow(&c2.model());
    });
    let column = page.column.clone();
    let wide = Rc::clone(&row);
    let arrange = move |narrow: bool| {
        card.set_narrow(narrow);
        row.root.set_visible(!narrow);
        small.root.set_visible(narrow);
        column.set_spacing(if narrow { 16 } else { 20 });
    };
    arrange(false);
    let was = Cell::new(false);
    on_width(&page, move |w, thin| {
        if was.replace(thin) != thin {
            arrange(thin);
        }
        wide.set_width(w);
    });
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::model::{Phase, Webcam};

    #[test]
    fn the_webcam_row_says_what_is_true() {
        let devices = |n: usize| Some((0..n).map(|i| (format!("Cam {i}"), format!("/dev/video{i}"))).collect());
        let mut m = StageModel { phase: Phase::Live, mode: StageMode::Camera, ..Default::default() };
        m.webcam = Webcam { devices: devices(0), selected: None, feeding: false };
        assert!(webcam_line(&m).starts_with("Needs"));
        m.webcam = Webcam { devices: devices(1), selected: Some(0), feeding: false };
        assert_eq!(webcam_line(&m), "Starts with the camera, as Cam 0");
        m.webcam.feeding = true;
        assert_eq!(webcam_line(&m), "Other apps see the camera as Cam 0");
        m.webcam = Webcam { devices: devices(1), selected: Some(7), feeding: false };
        assert_eq!(webcam_line(&m), "Other apps can use this camera");
    }
}
