//! "Running on your phone" on Home: one line each for a download, a timer, the way home. The lines stay and only
//! their words and bars change: a download reports four times a second, and a button in use must not go away.

use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::features::running::{self, Running, HEADING};
use crate::features::{self, policy, Features};
use crate::ui::alerts::{app_avatar, short_name};
use crate::ui::Ctx;
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub struct RunningSection {
    pub root: gtk::Box,
    ctx: Ctx,
    f: Rc<Features>,
    all: RefCell<Vec<Running>>,
    /// Shows all of them, or the first few again.
    more: gtk::Button,
    is_open: Cell<bool>,
    group: gtk::Box,
    rows: RefCell<Vec<Rc<Row>>>,
    is_narrow: Cell<bool>,
    clock: Cell<Option<glib::SourceId>>,
}

struct Row {
    item: RefCell<Running>,
    root: gtk::Box,
    column: gtk::Box,
    name: gtk::Label,
    detail: gtk::Label,
    value: gtk::Label,
    bar: gtk::ProgressBar,
    /// Its buttons, at the end of the line or below it.
    ends: gtk::Box,
    buttons: [PillButton; 2],
}

fn set_text(l: &gtk::Label, s: &str) {
    if l.text() != s {
        l.set_text(s);
    }
}

fn one_line(classes: &[&str]) -> gtk::Label {
    let l = text("", classes);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l
}

impl Row {
    fn new(f: &Rc<Features>, ctx: &Ctx, item: &Running) -> Rc<Row> {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.add_css_class("px-row");
        root.append(&app_avatar(Some(&f.notifications), &item.package, &item.app, 36));
        let (name, detail) = (one_line(&["cg-row-title", "cg-ink"]), one_line(&["cg-caption", "cg-numeric", "cg-ink-muted"]));
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        words.set_hexpand(true);
        words.append(&name);
        words.append(&detail);
        let value = text("", &["cg-row-title", "cg-numeric", "cg-ink"]);
        value.set_valign(gtk::Align::Center);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&words);
        head.append(&value);
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("px-bar");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.set_valign(gtk::Align::Center);
        column.set_hexpand(true);
        column.append(&head);
        column.append(&bar);
        root.append(&column);
        let ends = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        ends.set_valign(gtk::Align::Center);
        let buttons = [0, 1].map(|_| PillButton::new("", "", Role::Surface));
        for b in &buttons {
            ends.append(&b.button);
        }
        let phone = pixel::round_button("smartphone", 18, "Open on the phone");
        ends.append(&phone);
        root.append(&ends);
        let row = Rc::new(Row { item: RefCell::new(item.clone()), root, column, name, detail, value, bar, ends, buttons });
        for (at, b) in row.buttons.iter().enumerate() {
            let (weak, store) = (Rc::downgrade(&row), Rc::clone(&f.notifications));
            b.button.connect_clicked(move |_| {
                let Some(row) = weak.upgrade() else { return };
                let wanted = row.item.borrow().buttons.get(at).map(|(index, _)| (row.item.borrow().key.clone(), *index));
                if let Some((key, index)) = wanted {
                    store.invoke(&key, index);
                }
            });
        }
        let (weak, f, hub, toasts) = (Rc::downgrade(&row), Rc::downgrade(f), Rc::clone(&ctx.hub), Rc::downgrade(&ctx.toasts));
        phone.connect_clicked(move |_| {
            let (Some(row), Some(f)) = (weak.upgrade(), f.upgrade()) else { return };
            let (key, package, toasts) = (row.item.borrow().key.clone(), row.item.borrow().package.clone(), toasts.clone());
            features::open_alert(&hub, &f, key, package, move |why| crate::toasts::problem(&toasts, why));
        });
        row.show(item);
        row
    }

    fn show(&self, item: &Running) {
        set_text(&self.name, item.name());
        let detail = item.detail();
        set_text(&self.detail, &detail);
        self.detail.set_visible(!detail.is_empty());
        self.bar.set_visible(item.percent.is_some());
        self.bar.set_fraction(f64::from(item.percent.unwrap_or(0)) / 100.0);
        for (at, b) in self.buttons.iter().enumerate() {
            let title = item.buttons.get(at).map(|(_, t)| t.as_str());
            b.button.set_visible(title.is_some());
            if let Some(t) = title {
                b.set("", &short_name(t), Role::Surface);
                set_accessible_label(&b.button, &format!("{t}, {}", item.name()), false);
            }
        }
        self.item.replace(item.clone());
        self.show_time(policy::now_ms());
    }

    fn show_time(&self, now_ms: i64) {
        let value = self.item.borrow().value(now_ms);
        self.value.set_visible(value.is_some());
        set_text(&self.value, &value.unwrap_or_default());
    }

    fn set_narrow(&self, on: bool) {
        let to = if on { &self.column } else { &self.root };
        if self.ends.parent().as_ref() != Some(to.upcast_ref()) {
            self.ends.unparent();
            to.append(&self.ends);
        }
    }
}

impl RunningSection {
    pub fn new(ctx: &Ctx, f: &Rc<Features>) -> Rc<RunningSection> {
        let head = pixel::section_head(HEADING);
        let more = pixel::link("", false);
        head.append(&more);
        let group = pixel::group();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.append(&head);
        root.append(&group);
        root.set_visible(false);
        let this = Rc::new(RunningSection {
            root,
            ctx: ctx.clone(),
            f: Rc::clone(f),
            all: RefCell::default(),
            more,
            is_open: Cell::new(false),
            group,
            rows: RefCell::default(),
            is_narrow: Cell::new(false),
            clock: Cell::new(None),
        });
        let weak = Rc::downgrade(&this);
        this.more.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.is_open.set(!s.is_open.get());
                let all = s.all.borrow().clone();
                s.show(&all);
            }
        });
        let weak = Rc::downgrade(&this);
        this.root.connect_map(move |_| {
            if let Some(s) = weak.upgrade() {
                s.show_time();
            }
        });
        let weak = Rc::downgrade(&this);
        this.root.connect_unmap(move |_| {
            if let Some(s) = weak.upgrade() {
                s.stop_clock();
            }
        });
        this
    }

    /// Their buttons go below the words where the page is as narrow as a phone.
    pub fn set_narrow(&self, on: bool) {
        if self.is_narrow.replace(on) != on {
            self.rows.borrow().iter().for_each(|r| r.set_narrow(on));
        }
    }

    /// The pictures of the apps changed: the lines are made anew.
    pub fn forget_rows(&self) {
        for r in self.rows.take() {
            self.group.remove(&r.root);
        }
    }

    pub fn show(self: &Rc<Self>, all: &[Running]) {
        let (shown, more) = running::shown(all, self.is_open.get());
        if more.is_none() {
            self.is_open.set(false);
        }
        self.more.set_visible(more.is_some());
        self.more.set_label(&more.unwrap_or_default());
        if *self.all.borrow() != all {
            self.all.replace(all.to_vec());
        }
        let was = self.rows.borrow().clone();
        let stays = was.len() == shown.len() && was.iter().zip(shown).all(|(r, i)| r.item.borrow().key == i.key);
        if stays {
            was.iter().zip(shown).filter(|(r, i)| *r.item.borrow() != **i).for_each(|(r, i)| r.show(i));
        } else {
            let is_first = was.is_empty();
            let goes = |r: &&Rc<Row>| shown.iter().all(|i| i.key != r.item.borrow().key);
            was.iter().filter(goes).for_each(|r| self.group.remove(&r.root));
            // The others are not taken out on the way, or the one in use would lose the keyboard's focus.
            let mut above: Option<gtk::Box> = None;
            let rows: Vec<Rc<Row>> = shown
                .iter()
                .map(|i| {
                    if let Some(r) = was.iter().find(|r| r.item.borrow().key == i.key) {
                        r.show(i);
                        if r.root.prev_sibling() != above.clone().map(Cast::upcast) {
                            self.group.reorder_child_after(&r.root, above.as_ref());
                        }
                        above = Some(r.root.clone());
                        return Rc::clone(r);
                    }
                    let r = Row::new(&self.f, &self.ctx, i);
                    r.set_narrow(self.is_narrow.get());
                    self.group.insert_child_after(&r.root, above.as_ref());
                    above = Some(r.root.clone());
                    if !is_first {
                        crate::design::motion::enter(r.root.upcast_ref(), Duration::ZERO);
                    }
                    r
                })
                .collect();
            self.rows.replace(rows);
            pixel::mark_ends(&self.group);
        }
        self.root.set_visible(!shown.is_empty());
        self.show_time();
    }

    /// The clocks, and the next waking: when the first of them changes, and not at all without one or out of sight.
    fn show_time(self: &Rc<Self>) {
        self.stop_clock();
        let now = policy::now_ms();
        let rows = self.rows.borrow();
        rows.iter().for_each(|r| r.show_time(now));
        // Test pictures: a display nobody watches never finishes drawing while something ticks.
        if !self.root.is_mapped() || crate::design::snapshot::dir().is_some() {
            return;
        }
        if let Some(wait) = rows.iter().filter_map(|r| r.item.borrow().next_change_in(now)).min() {
            let weak = Rc::downgrade(self);
            self.clock.set(Some(glib::timeout_add_local_once(Duration::from_millis(wait), move || {
                if let Some(s) = weak.upgrade() {
                    s.clock.set(None);
                    s.show_time();
                }
            })));
        }
    }

    fn stop_clock(&self) {
        if let Some(t) = self.clock.take() {
            t.remove();
        }
    }
}
