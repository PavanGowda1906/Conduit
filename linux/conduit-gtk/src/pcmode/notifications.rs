//! The phone's notifications and a month calendar in one panel, and the pop-up that shows a new
//! notification above the taskbar. Text is only shown, never logged.

use super::model::{age_text, NotificationEntry, ShellAction, ShellModel};
use super::shell::Cx;
use super::style::{self, app_icon, column, icon_button, line, pill, row, set_class};
use gtk::prelude::*;
use gtk::{glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const WIDTH: i32 = 372;
/// Below this display height the calendar gives its space to the notifications.
pub const CALENDAR_FROM: i32 = 600;
const MOST: usize = 60;

fn now_ms() -> i64 {
    glib::real_time() / 1000
}

/// One notification: open by clicking, dismiss, its actions, and a reply field. It is changed in
/// place, so a reply being typed survives every update.
pub struct Card {
    pub root: gtk::Box,
    cx: Cx,
    popup: bool,
    shown: RefCell<Option<(NotificationEntry, bool)>>,
    face: gtk::Box,
    app: gtk::Label,
    age: gtk::Label,
    body: gtk::Box,
    chips: gtk::Box,
    field: gtk::Entry,
    /// Which of the notification's buttons the field answers for.
    reply: Rc<Cell<u8>>,
    close: gtk::Button,
}

impl Card {
    fn new(cx: &Cx, n: &NotificationEntry, popup: bool) -> Card {
        let root = row(12);
        root.add_css_class("pc-note");
        let face = row(0);
        face.set_valign(gtk::Align::Start);
        face.set_margin_top(2);
        root.append(&face);
        let col = column(2);
        col.set_hexpand(true);
        let top = row(6);
        let app = line("", &["pc-muted", "pc-small"]);
        let age = style::label("", &["pc-muted", "pc-small"]);
        top.append(&app);
        top.append(&age);
        col.append(&top);
        let body = column(2);
        col.append(&body);
        let chips = row(6);
        chips.set_margin_top(7);
        col.append(&chips);
        let field = gtk::Entry::new();
        field.set_visible(false);
        field.set_margin_top(7);
        field.set_icon_from_icon_name(gtk::EntryIconPosition::Secondary, Some("document-send-symbolic"));
        field.set_icon_tooltip_text(gtk::EntryIconPosition::Secondary, Some("Send"));
        col.append(&field);
        root.append(&col);
        let close = icon_button("close", "Dismiss", 16);
        close.set_valign(gtk::Align::Start);
        root.append(&close);

        let reply = Rc::new(Cell::new(0));
        let (cx2, key, index) = (cx.clone(), n.key.clone(), Rc::clone(&reply));
        let send = move |f: &gtk::Entry| {
            let text = f.text().trim().to_owned();
            if !text.is_empty() {
                cx2.send(ShellAction::ReplyNotification(key.clone(), index.get(), text));
                f.set_text("");
                // The keyboard leaves first: hiding the field would hand it to a random widget.
                cx2.replied();
                f.set_visible(false);
            }
        };
        let send2 = send.clone();
        field.connect_activate(send);
        field.connect_icon_release(move |f, _| send2(f));
        let (cx2, key) = (cx.clone(), n.key.clone());
        close.connect_clicked(move |_| cx2.send(ShellAction::DismissNotification(key.clone())));
        let g = gtk::GestureClick::new();
        let (cx2, key, package) = (cx.clone(), n.key.clone(), n.package.clone());
        g.connect_released(move |g, _, x, y| {
            // Buttons and the field inside claim their own clicks.
            let on_text = g.widget().and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT)).is_some_and(|w| w.ancestor(gtk::Button::static_type()).is_none() && w.ancestor(gtk::Entry::static_type()).is_none());
            if on_text {
                cx2.close_panels();
                cx2.starting(&package);
                cx2.send(ShellAction::OpenNotification(key.clone()));
            }
        });
        root.add_controller(g);
        Card { root, cx: cx.clone(), popup, shown: RefCell::default(), face, app, age, body, chips, field, reply, close }
    }

    /// A reply is being written here.
    pub fn is_typing(&self) -> bool {
        let focused = || self.field.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&self.field));
        self.field.get_visible() && (self.has_text() || focused())
    }

    fn has_text(&self) -> bool {
        !self.field.text().trim().is_empty()
    }

    /// Shows `n`, which has the same key as the one the card was made for.
    pub fn show(&self, n: &NotificationEntry, icon: Option<&gtk::gdk::Texture>, now: i64) {
        self.age.set_text(&age_text(n.posted_ms, now));
        let old = self.shown.replace(Some((n.clone(), icon.is_some())));
        if old.as_ref().is_some_and(|(o, i)| o == n && *i == icon.is_some()) {
            return;
        }
        style::clear(&self.face);
        self.face.append(&app_icon(&n.app, icon, 32));
        self.app.set_text(&n.app);
        style::clear(&self.body);
        if n.hidden {
            self.body.append(&line("Content hidden", &["pc-body"]));
        } else {
            if !n.title.trim().is_empty() {
                self.body.append(&line(&n.title, &["pc-nt"]));
            }
            if !n.text.trim().is_empty() {
                let t = style::label(n.text.trim(), &["pc-body"]);
                t.set_wrap(true);
                t.set_wrap_mode(pango::WrapMode::WordChar);
                // Only a limit for the natural width: the panel decides.
                t.set_max_width_chars(36);
                t.set_lines(if self.popup { 2 } else { 4 });
                t.set_ellipsize(pango::EllipsizeMode::End);
                self.body.append(&t);
            }
        }
        self.close.set_visible(!n.ongoing);
        if old.is_none_or(|(o, _)| o.buttons != n.buttons || o.hidden != n.hidden) {
            self.show_buttons(n);
        }
    }

    fn show_buttons(&self, n: &NotificationEntry) {
        style::clear(&self.chips);
        let buttons: Vec<_> = n.buttons.iter().take(3).filter(|_| !n.hidden).collect();
        self.chips.set_visible(!buttons.is_empty());
        for b in buttons {
            let chip = style::button(&line(&b.title, &[]), &b.title, &["pc-chip"]);
            let (cx, key, index) = (self.cx.clone(), n.key.clone(), b.index);
            if b.reply {
                let field = self.field.clone();
                chip.connect_clicked(move |_| {
                    field.set_visible(true);
                    field.grab_focus();
                });
            } else {
                chip.connect_clicked(move |_| cx.send(ShellAction::NotificationButton(key.clone(), index)));
            }
            self.chips.append(&chip);
        }
        match n.buttons.iter().find(|b| b.reply && !n.hidden) {
            Some(b) => {
                self.field.set_placeholder_text(Some(&b.title));
                self.reply.set(b.index);
            }
            // What is typed stays on screen; it goes with the next update after that.
            None if !self.is_typing() => self.field.set_visible(false),
            None => {}
        }
    }

    #[cfg(test)]
    pub fn field(&self) -> &gtk::Entry {
        &self.field
    }
}

// MARK: Calendar

/// The day numbers of a month's 6x7 grid: `(day, in this month)`, weeks from Monday.
fn month_days(first_weekday: i32, days: i32, days_before: i32) -> Vec<(i32, bool)> {
    let lead = (first_weekday - 1).rem_euclid(7);
    (0..42)
        .map(|i| match i - lead {
            d if d < 0 => (days_before + d + 1, false),
            d if d < days => (d + 1, true),
            d => (d - days + 1, false),
        })
        .collect()
}

fn days_in(year: i32, month: i32) -> i32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn shift(year: i32, month: i32, by: i32) -> (i32, i32) {
    let n = year * 12 + month - 1 + by;
    (n.div_euclid(12), n.rem_euclid(12) + 1)
}

struct Calendar {
    root: gtk::Box,
    title: gtk::Label,
    days: Vec<gtk::Label>,
    at: Cell<(i32, i32)>,
}

impl Calendar {
    fn new() -> Rc<Calendar> {
        let root = column(4);
        let head = row(0);
        let title = line("", &["pc-strong"]);
        title.set_hexpand(true);
        title.set_margin_start(8);
        head.append(&title);
        let prev = icon_button("chevron_left", "Previous month", 18);
        let next = icon_button("chevron_right", "Next month", 18);
        head.append(&prev);
        head.append(&next);
        root.append(&head);
        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        for i in 0..7 {
            // 1 January 2024 was a Monday.
            let name = glib::DateTime::from_utc(2024, 1, i + 1, 12, 0, 0.0).ok().and_then(|d| d.format("%a").ok());
            let l = gtk::Label::new(name.as_deref().and_then(|n| n.get(..2)));
            l.add_css_class("pc-weekday");
            grid.attach(&l, i, 0, 1, 1);
        }
        let days: Vec<gtk::Label> = (0..42)
            .map(|i| {
                let l = gtk::Label::new(None);
                l.add_css_class("pc-day");
                l.set_halign(gtk::Align::Center);
                grid.attach(&l, i % 7, 1 + i / 7, 1, 1);
                l
            })
            .collect();
        root.append(&grid);
        let c = Rc::new(Calendar { root, title, days, at: Cell::new((0, 0)) });
        for (b, by) in [(prev, -1), (next, 1)] {
            let weak = Rc::downgrade(&c);
            b.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    let (y, m) = c.at.get();
                    c.show(shift(y, m, by));
                }
            });
        }
        c
    }

    fn today(&self) {
        if let Ok(t) = glib::DateTime::now_local() {
            self.show((t.year(), t.month()));
        }
    }

    fn show(&self, (year, month): (i32, i32)) {
        self.at.set((year, month));
        let Ok(first) = glib::DateTime::from_local(year, month, 1, 12, 0, 0.0) else { return };
        self.title.set_text(&first.format("%B %Y").unwrap_or_default());
        let now = glib::DateTime::now_local().ok().filter(|t| (t.year(), t.month()) == (year, month)).map(|t| t.day_of_month());
        let (py, pm) = shift(year, month, -1);
        for (l, (d, own)) in self.days.iter().zip(month_days(first.day_of_week(), days_in(year, month), days_in(py, pm))) {
            l.set_text(&d.to_string());
            set_class(l, "pc-out", !own);
            set_class(l, "pc-today", own && now == Some(d));
        }
    }
}

// MARK: Panel

pub struct Notifications {
    pub root: gtk::Box,
    cx: Cx,
    clear: gtk::Button,
    list: gtk::Box,
    scroll: gtk::ScrolledWindow,
    note: gtk::Label,
    rule: gtk::Box,
    calendar: Rc<Calendar>,
    cards: RefCell<Vec<(String, Card)>>,
    shown: RefCell<Option<(Rc<[NotificationEntry]>, bool)>>,
}

impl Notifications {
    pub fn new(cx: &Cx) -> Notifications {
        let root = column(0);
        root.add_css_class("pc-panel");
        root.set_halign(gtk::Align::End);
        root.set_valign(gtk::Align::End);
        root.set_overflow(gtk::Overflow::Hidden);
        let head = row(8);
        head.set_margin_top(12);
        head.set_margin_start(18);
        head.set_margin_end(12);
        head.set_margin_bottom(6);
        let title = line("Notifications", &["pc-h"]);
        title.set_hexpand(true);
        head.append(&title);
        let clear = pill("Clear all", &[]);
        let c2 = cx.clone();
        clear.connect_clicked(move |_| c2.send(ShellAction::ClearNotifications));
        head.append(&clear);
        head.set_size_request(-1, 32);
        root.append(&head);

        let list = column(0);
        list.set_margin_start(6);
        list.set_margin_end(6);
        list.set_margin_bottom(6);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&list));
        root.append(&scroll);
        let note = style::label("", &["pc-muted"]);
        note.set_wrap(true);
        note.set_margin_start(18);
        note.set_margin_end(18);
        note.set_margin_top(6);
        note.set_margin_bottom(20);
        root.append(&note);

        let rule = row(0);
        rule.add_css_class("pc-line");
        root.append(&rule);
        let calendar = Calendar::new();
        calendar.root.set_margin_top(10);
        calendar.root.set_margin_bottom(12);
        calendar.root.set_margin_start(12);
        calendar.root.set_margin_end(12);
        root.append(&calendar.root);
        Notifications { root, cx: cx.clone(), clear, list, scroll, note, rule, calendar, cards: RefCell::default(), shown: RefCell::default() }
    }

    pub fn prepare(&self) {
        self.calendar.today();
        for (_, c) in self.cards.borrow().iter().filter(|(_, c)| !c.has_text()) {
            c.field.set_visible(false);
        }
        // Ages are relative to now.
        self.shown.take();
        let m = self.cx.model().clone();
        self.update(&m);
        self.scroll.vadjustment().set_value(0.0);
    }

    pub fn set_space(&self, height: i32) {
        self.calendar.root.set_visible(height >= CALENDAR_FROM);
        self.rule.set_visible(height >= CALENDAR_FROM);
    }

    pub fn focus(&self) {
        if !self.root.child_focus(gtk::DirectionType::TabForward) {
            style::hold_focus(&self.root);
        }
    }

    pub fn update(&self, m: &ShellModel) {
        // Hidden: `prepare` draws it when it opens.
        let same = self.shown.borrow().as_ref().is_some_and(|(n, b)| (Rc::ptr_eq(n, &m.notifications) || **n == *m.notifications) && *b == m.notifications_blocked);
        if same {
            return;
        }
        self.shown.replace(Some((Rc::clone(&m.notifications), m.notifications_blocked)));
        let had_focus = self.has_focus();
        let now = now_ms();
        let mut old = self.cards.take();
        let mut cards: Vec<(String, Card)> = Vec::new();
        for n in m.notifications.iter().take(MOST) {
            let known = old.iter().position(|(k, _)| *k == n.key);
            let card = known.map(|i| old.remove(i).1).unwrap_or_else(|| {
                let c = Card::new(&self.cx, n, false);
                self.list.append(&c.root);
                c
            });
            card.show(n, m.icon(&n.package), now);
            cards.push((n.key.clone(), card));
        }
        // The phone took one away while its reply is written: it stays until that is done.
        let (typing, gone): (Vec<_>, Vec<_>) = old.into_iter().partition(|(_, c)| c.is_typing());
        cards.splice(0..0, typing);
        let mut before: Option<&gtk::Box> = None;
        for (_, c) in &cards {
            self.list.reorder_child_after(&c.root, before);
            before = Some(&c.root);
        }
        for (_, c) in gone {
            self.list.remove(&c.root);
        }
        let none = cards.is_empty();
        self.cards.replace(cards);
        self.scroll.set_visible(!none);
        self.note.set_visible(none);
        self.note.set_text(if m.notifications_blocked {
            "Conduit cannot read notifications yet. Allow notification access for Conduit in the phone's settings."
        } else {
            "Nothing new"
        });
        self.clear.set_visible(m.notifications.iter().any(|n| !n.ongoing));
        // The focused card went: the keyboard stays in the panel.
        if had_focus && !self.has_focus() {
            self.focus();
        }
    }

    fn has_focus(&self) -> bool {
        self.root.root().and_then(|r| r.focus()).is_some_and(|f| f == self.root || f.is_ancestor(&self.root))
    }

    #[cfg(test)]
    pub fn card(&self, key: &str) -> Option<(usize, gtk::Entry)> {
        let c = self.cards.borrow();
        let at = c.iter().position(|(k, _)| k == key)?;
        Some((at, c[at].1.field().clone()))
    }
}

/// The pop-up for one new notification, and the card in it.
pub fn popup(cx: &Cx, m: &ShellModel, key: &str) -> Option<(gtk::Widget, Card)> {
    let n = m.notifications.iter().find(|n| n.key == key)?;
    let card = Card::new(cx, n, true);
    card.show(n, m.icon(&n.package), now_ms());
    let holder = column(0);
    holder.add_css_class("pc-panel");
    holder.add_css_class("pc-popup");
    holder.set_size_request(WIDTH, -1);
    holder.append(&card.root);
    Some((holder.upcast(), card))
}

/// Shows what changed about the notification of a pop-up.
pub fn update_popup(card: &Card, m: &ShellModel, key: &str) {
    if let Some(n) = m.notifications.iter().find(|n| n.key == key) {
        card.show(n, m.icon(&n.package), now_ms());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_grid() {
        // December 2026 starts on a Tuesday; November has 30 days.
        let d = month_days(2, 31, 30);
        assert_eq!(d.len(), 42);
        assert_eq!(&d[..3], &[(30, false), (1, true), (2, true)]);
        assert_eq!(d[31], (31, true));
        assert_eq!(d[32], (1, false));
        // A month that starts on Monday has no lead.
        assert_eq!(month_days(1, 28, 31)[0], (1, true));
        // Sunday: six days of the month before.
        assert_eq!(month_days(7, 30, 31)[5], (31, false));
    }

    #[test]
    fn month_steps_and_lengths() {
        assert_eq!(shift(2026, 12, 1), (2027, 1));
        assert_eq!(shift(2026, 1, -1), (2025, 12));
        assert_eq!((days_in(2024, 2), days_in(2100, 2), days_in(2000, 2), days_in(2026, 11)), (29, 28, 29, 30));
    }
}
