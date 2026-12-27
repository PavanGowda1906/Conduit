//! The phone's notifications and a month calendar in one panel, and the pop-up that shows a new
//! notification above the taskbar. Text is only shown, never logged.

use super::model::{age_text, NoteState, NotificationEntry, ShellAction, ShellModel, WeekStart};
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
    /// Why the last answer did not reach the phone.
    problem: gtk::Label,
    /// An answer is on its way to the phone.
    busy: Rc<Cell<bool>>,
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
        let problem = style::label("", &["pc-error", "pc-small"]);
        problem.set_visible(false);
        problem.set_wrap(true);
        problem.set_wrap_mode(pango::WrapMode::WordChar);
        problem.set_max_width_chars(36);
        problem.set_margin_top(5);
        col.append(&problem);
        root.append(&col);
        let close = icon_button("close", "Dismiss", 16);
        close.set_valign(gtk::Align::Start);
        root.append(&close);

        let reply = Rc::new(Cell::new(0));
        let busy: Rc<Cell<bool>> = Rc::default();
        let (cx2, key, index, wait) = (cx.clone(), n.key.clone(), Rc::clone(&reply), Rc::clone(&busy));
        // What was typed stays until the phone has it: see [`Card::sent`].
        let send = move |f: &gtk::Entry| {
            let text = f.text().trim().to_owned();
            if !text.is_empty() && !wait.get() {
                cx2.send(ShellAction::ReplyNotification(key.clone(), index.get(), text));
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
        Card { root, cx: cx.clone(), popup, shown: RefCell::default(), face, app, age, body, chips, field, reply, close, problem, busy }
    }

    /// A reply is being written here.
    pub fn is_typing(&self) -> bool {
        let focused = || self.field.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&self.field));
        self.field.get_visible() && (self.has_text() || focused())
    }

    fn has_text(&self) -> bool {
        !self.field.text().trim().is_empty()
    }

    /// Something of the user's is in it: a reply, or an answer whose outcome is still to come.
    pub fn is_held(&self) -> bool {
        self.busy.get() || self.is_typing()
    }

    /// Shows how the user's last answer to `key` went.
    pub fn answer(&self, s: &NoteState, key: &str) {
        let busy = s.busy.iter().any(|k| k == key);
        if self.busy.replace(busy) != busy {
            set_class(&self.root, "pc-waiting", busy);
            self.close.set_sensitive(!busy);
            self.chips.set_sensitive(!busy);
            // Insensitive, it would lose the keyboard.
            self.field.set_editable(!busy);
            self.field.set_icon_sensitive(gtk::EntryIconPosition::Secondary, !busy);
        }
        let why = s.problems.get(key).map_or("", String::as_str);
        if self.problem.text() != why {
            self.problem.set_text(why);
            self.problem.set_visible(!why.is_empty());
        }
    }

    /// The phone has the reply.
    pub fn sent(&self) {
        let focused = self.field.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&self.field));
        self.field.set_text("");
        if focused {
            // The keyboard leaves first: hiding the field would hand it to a random widget.
            self.cx.replied();
        }
        self.field.set_visible(false);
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

/// The day numbers of a month's 6x7 grid: `(day, in this month)`. `first_weekday`: of the month's first day.
fn month_days(first_weekday: i32, week: WeekStart, days: i32, days_before: i32) -> Vec<(i32, bool)> {
    let lead = (first_weekday - week.0).rem_euclid(7);
    (0..42)
        .map(|i| match i - lead {
            d if d < 0 => (days_before + d + 1, false),
            d if d < days => (d + 1, true),
            d => (d - days + 1, false),
        })
        .collect()
}

/// Two letters of each name, unless that makes two days look the same (Arabic). `names` from Monday, the result from
/// the week's first day.
fn week_header(names: &[String; 7], week: WeekStart) -> Vec<String> {
    let mut short: Vec<String> = names.iter().map(|n| n.chars().take(2).collect()).collect();
    if (1..7).any(|i| short[..i].contains(&short[i])) {
        short = names.to_vec();
    }
    short.rotate_left((week.0 - 1).rem_euclid(7) as usize);
    short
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
    names: Vec<gtk::Label>,
    days: Vec<gtk::Label>,
    at: Cell<(i32, i32)>,
    week: Cell<WeekStart>,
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
        let names: Vec<gtk::Label> = (0..7)
            .map(|i| {
                let l = gtk::Label::new(None);
                l.add_css_class("pc-weekday");
                grid.attach(&l, i, 0, 1, 1);
                l
            })
            .collect();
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
        let c = Rc::new(Calendar { root, title, names, days, at: Cell::new((0, 0)), week: Cell::default() });
        c.name_days();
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

    fn set_week(&self, w: WeekStart) {
        if self.week.replace(w) != w {
            self.name_days();
            self.show(self.at.get());
        }
    }

    fn name_days(&self) {
        // 1 January 2024 was a Monday.
        let name = |i| glib::DateTime::from_utc(2024, 1, i, 12, 0, 0.0).and_then(|d| d.format("%a")).map(String::from).unwrap_or_default();
        for (l, n) in self.names.iter().zip(week_header(&[1, 2, 3, 4, 5, 6, 7].map(name), self.week.get())) {
            l.set_text(&n);
        }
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
        for (l, (d, own)) in self.days.iter().zip(month_days(first.day_of_week(), self.week.get(), days_in(year, month), days_in(py, pm))) {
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
    /// Why "Clear all" did not clear everything.
    problem: gtk::Label,
    /// Why the list may be old.
    note: gtk::Box,
    note_text: gtk::Label,
    scroll: gtk::ScrolledWindow,
    empty: gtk::Label,
    rule: gtk::Box,
    calendar: Rc<Calendar>,
    cards: RefCell<Vec<(String, Card)>>,
    shown: RefCell<Option<(Rc<[NotificationEntry]>, Rc<NoteState>)>>,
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
        let problem = style::label("", &["pc-error", "pc-small"]);
        problem.set_wrap(true);
        problem.set_visible(false);
        problem.set_margin_start(18);
        problem.set_margin_end(18);
        problem.set_margin_bottom(8);
        root.append(&problem);
        let note = row(10);
        note.add_css_class("pc-old");
        note.set_visible(false);
        note.set_margin_start(14);
        note.set_margin_end(14);
        note.set_margin_bottom(8);
        note.append(&style::glyph("notifications_off", 16));
        let note_text = style::label("", &["pc-small"]);
        note_text.set_wrap(true);
        note_text.set_hexpand(true);
        note.append(&note_text);
        root.append(&note);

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
        let empty = style::label("No notifications", &["pc-muted"]);
        empty.set_margin_start(18);
        empty.set_margin_end(18);
        empty.set_margin_top(6);
        empty.set_margin_bottom(20);
        root.append(&empty);

        let rule = row(0);
        rule.add_css_class("pc-line");
        root.append(&rule);
        let calendar = Calendar::new();
        calendar.root.set_margin_top(10);
        calendar.root.set_margin_bottom(12);
        calendar.root.set_margin_start(12);
        calendar.root.set_margin_end(12);
        root.append(&calendar.root);
        Notifications { root, cx: cx.clone(), clear, list, problem, note, note_text, scroll, empty, rule, calendar, cards: RefCell::default(), shown: RefCell::default() }
    }

    pub fn prepare(&self) {
        self.cx.send(ShellAction::SeenNotifications);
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
        self.calendar.set_week(m.week_start);
        let same = self.shown.borrow().as_ref().is_some_and(|(n, s)| (Rc::ptr_eq(n, &m.notifications) || **n == *m.notifications) && *s == m.notes);
        if same {
            return;
        }
        self.shown.replace(Some((Rc::clone(&m.notifications), Rc::clone(&m.notes))));
        let had_focus = self.has_focus();
        let now = now_ms();
        let mut old = self.cards.take();
        let mut cards: Vec<(String, Card)> = Vec::new();
        for (key, c) in &old {
            c.answer(&m.notes, key);
        }
        for n in m.notifications.iter().take(MOST) {
            let known = old.iter().position(|(k, _)| *k == n.key);
            let card = known.map(|i| old.remove(i).1).unwrap_or_else(|| {
                let c = Card::new(&self.cx, n, false);
                c.answer(&m.notes, &n.key);
                self.list.append(&c.root);
                c
            });
            card.show(n, m.icon(&n.package), now);
            cards.push((n.key.clone(), card));
        }
        // The phone took one away while its reply is written: it stays until that is done.
        let (typing, gone): (Vec<_>, Vec<_>) = old.into_iter().partition(|(_, c)| c.is_held());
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
        self.empty.set_visible(none);
        self.note.set_visible(m.notes.note.is_some());
        self.note_text.set_text(m.notes.note.as_deref().unwrap_or_default());
        self.problem.set_visible(m.notes.clear_problem.is_some());
        self.problem.set_text(m.notes.clear_problem.as_deref().unwrap_or_default());
        self.clear.set_visible(m.notifications.iter().any(|n| !n.ongoing));
        self.clear.set_sensitive(!m.notes.clearing);
        // The focused card went: the keyboard stays in the panel.
        if had_focus && !self.has_focus() {
            self.focus();
        }
    }

    /// The phone has the reply to `key`.
    pub fn sent(&self, key: &str) {
        if let Some((_, c)) = self.cards.borrow().iter().find(|(k, _)| k == key) {
            c.sent();
        }
        // A card that only stayed for its reply can go now.
        self.shown.take();
    }

    pub fn has_card(&self, key: &str) -> bool {
        self.cards.borrow().iter().any(|(k, _)| k == key)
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
    card.answer(&m.notes, key);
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
    card.answer(&m.notes, key);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_grid() {
        // December 2026 starts on a Tuesday; November has 30 days.
        let (monday, sunday) = (WeekStart(1), WeekStart(7));
        let d = month_days(2, monday, 31, 30);
        assert_eq!(d.len(), 42);
        assert_eq!(&d[..3], &[(30, false), (1, true), (2, true)]);
        assert_eq!(d[31], (31, true));
        assert_eq!(d[32], (1, false));
        // A month that starts on Monday has no lead.
        assert_eq!(month_days(1, monday, 28, 31)[0], (1, true));
        // Sunday: six days of the month before.
        assert_eq!(month_days(7, monday, 30, 31)[5], (31, false));
        // Weeks from Sunday, and from Saturday.
        assert_eq!(&month_days(2, sunday, 31, 30)[..3], &[(29, false), (30, false), (1, true)]);
        assert_eq!(month_days(7, sunday, 30, 31)[0], (1, true));
        assert_eq!(month_days(6, WeekStart(6), 30, 31)[0], (1, true));
    }

    #[test]
    fn day_names() {
        let names = |n: [&str; 7]| n.map(str::to_owned);
        let en = names(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
        assert_eq!(week_header(&en, WeekStart(1)), ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]);
        assert_eq!(week_header(&en, WeekStart(7))[..3], ["Su", "Mo", "Tu"]);
        let hi = names(["सोम", "मंगल", "बुध", "गुरु", "शुक्र", "शनि", "रवि"]);
        assert_eq!(week_header(&hi, WeekStart(7))[1], "सो", "letters, not bytes");
        let ar = names(["الاثنين", "الثلاثاء", "الأربعاء", "الخميس", "الجمعة", "السبت", "الأحد"]);
        assert_eq!(week_header(&ar, WeekStart(6))[0], "السبت", "two letters are the same for all");
    }

    #[test]
    fn month_steps_and_lengths() {
        assert_eq!(shift(2026, 12, 1), (2027, 1));
        assert_eq!(shift(2026, 1, -1), (2025, 12));
        assert_eq!((days_in(2024, 2), days_in(2100, 2), days_in(2000, 2), days_in(2026, 11)), (29, 28, 29, 30));
    }
}
