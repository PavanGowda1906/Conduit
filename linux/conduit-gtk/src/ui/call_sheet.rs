//! "Call a number" (the Mac app's `CallNumberSheet.swift`): it closes by itself once the phone has the call, which then
//! shows like any other.

use crate::design::widgets::command::{self, Line};
use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::{set_accessible_label, text};
use crate::design::mac;
use crate::features::calls::CallAwareness;
use crate::ui::alerts::one_phone;
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_scrcpy::contact_search::{Answer, ContactMatch, ContactSearch, Enter};
use conduit_scrcpy::dial::{OwnCall, PhoneNumber};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

const WIDTH: i32 = 420;

/// `number`: filled in, not called: Enter in a search must not place a call.
pub fn present(ctx: &Ctx, number: Option<PhoneNumber>) {
    let calls = Rc::clone(&crate::features::start(ctx).calls);
    let dialog = adw::Dialog::new();
    dialog.set_title(OwnCall::TITLE);
    dialog.set_content_width(WIDTH);
    dialog.add_css_class("cg-phones-dialog");

    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let (badge, _) = pixel::circle("call", 40, 20, true);
    badge.add_css_class("px-lit");
    head.append(&badge);
    let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title = text(OwnCall::TITLE, &["cg-section-title", "cg-ink"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    words.append(&title);
    let about = text(OwnCall::DETAIL, &["cg-body", "cg-ink-muted"]);
    about.set_wrap(true);
    words.append(&about);
    head.append(&words);

    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(ContactSearch::FIELD));
    set_accessible_label(&entry, ContactSearch::FIELD, false);
    if let Some(n) = &number {
        entry.set_text(n.shown());
    }
    let people = People::new(&calls, &entry);
    let status = text("", &["cg-label", "cg-ink-muted"]);
    status.set_wrap(true);
    let close = PillButton::new("", "Close", Role::Surface).button;
    let call = PillButton::new("call", "Call", Role::Primary).button;
    let last = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    last.set_halign(gtk::Align::End);
    last.append(&close);
    last.append(&call);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    for side in [gtk::Box::set_margin_top, gtk::Box::set_margin_bottom, gtk::Box::set_margin_start, gtk::Box::set_margin_end] {
        side(&body, 24);
    }
    for w in [head.upcast_ref::<gtk::Widget>(), entry.upcast_ref(), people.area.upcast_ref(), status.upcast_ref(), last.upcast_ref()] {
        body.append(w);
    }
    let bar = adw::ToolbarView::new();
    bar.set_content(Some(&body));
    dialog.set_child(Some(&bar));

    let render: Rc<dyn Fn()> = {
        let (calls, entry, call, status) = (Rc::downgrade(&calls), entry.downgrade(), call.downgrade(), status.downgrade());
        Rc::new(move || {
            let (Some(calls), Some(entry), Some(call), Some(status)) = (calls.upgrade(), entry.upgrade(), call.upgrade(), status.upgrade())
            else {
                return;
            };
            let busy = calls.own.borrow().is_starting();
            entry.set_editable(!busy);
            call.set_sensitive(!busy && PhoneNumber::parse(&entry.text()).is_some());
            let line = calls.own_line();
            status.set_visible(line.is_some());
            status.set_text(line.as_deref().unwrap_or_default());
        })
    };
    render();
    let (again, weak, window) = (Rc::clone(&render), Rc::downgrade(&calls), dialog.downgrade());
    // Opened during a call that began here: it closes only for the next one.
    let was_up = Cell::new(calls.own.borrow().is_up());
    let seen = calls.own_changed.add(move || {
        again();
        if let (Some(calls), Some(d)) = (weak.upgrade(), window.upgrade()) {
            let is_up = calls.own.borrow().is_up();
            if is_up && !was_up.replace(is_up) {
                d.close();
            }
        }
    });
    let (again, weak, those) = (Rc::clone(&render), Rc::downgrade(&calls), Rc::downgrade(&people));
    entry.connect_changed(move |_| {
        if let Some(calls) = weak.upgrade() {
            calls.forget_own_line();
        }
        if let Some(p) = those.upgrade() {
            p.typed();
        }
        again();
    });
    let weak = Rc::downgrade(&people);
    entry.connect_activate(move |_| {
        if let Some(p) = weak.upgrade() {
            p.enter();
        }
    });
    let weak = Rc::downgrade(&people);
    call.connect_clicked(move |_| {
        if let Some(p) = weak.upgrade() {
            p.dial();
        }
    });
    people.typed();
    let weak = dialog.downgrade();
    close.connect_clicked(move |_| {
        if let Some(d) = weak.upgrade() {
            d.close();
        }
    });
    dialog.set_focus(Some(&entry));
    one_phone(ctx, &dialog);
    let keep = Rc::clone(&calls);
    dialog.connect_closed(move |_| {
        keep.own_changed.remove(seen);
        keep.forget_own_line();
        people.forget();
    });
    dialog.present(ctx.front_window().as_ref());
}

/// The people on the phone who fit what is typed. As high as long as somebody can be found, so that the window doesn't
/// jump at every key.
struct People {
    calls: Weak<CallAwareness>,
    search: RefCell<ContactSearch>,
    /// Of the newest question.
    round: Cell<u64>,
    /// The field gets a number from here: GTK tells of that as two changes, the first to nothing.
    is_filling: Cell<bool>,
    entry: gtk::Entry,
    area: gtk::Box,
    scroll: gtk::ScrolledWindow,
    list: gtk::ListBox,
    note: gtk::Label,
    allow: gtk::Box,
}

const LIST_HEIGHT: i32 = 232;

impl People {
    fn new(calls: &Rc<CallAwareness>, entry: &gtk::Entry) -> Rc<Self> {
        let list = gtk::ListBox::new();
        list.add_css_class(if mac::enabled() { "ms-list" } else { "cg-cmd-list" });
        list.add_css_class("cg-people");
        list.set_selection_mode(gtk::SelectionMode::Single);
        set_accessible_label(&list, "People on your phone", false);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&list));
        let note = text("", &["cg-body", "cg-ink-muted"]);
        note.set_wrap(true);
        note.set_vexpand(true);
        note.set_xalign(0.5);
        note.set_accessible_role(gtk::AccessibleRole::Status);

        let allow = gtk::Box::new(gtk::Orientation::Vertical, 8);
        allow.append(&text(ContactSearch::ALLOW_TITLE, &["cg-row-title", "cg-ink-strong"]));
        let detail = text(ContactSearch::ALLOW_DETAIL, &["cg-caption", "cg-ink-muted"]);
        detail.set_wrap(true);
        allow.append(&detail);
        let button = PillButton::new("", ContactSearch::ALLOW, Role::Surface).button;
        button.set_halign(gtk::Align::Start);
        allow.append(&button);

        let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for w in [scroll.upcast_ref::<gtk::Widget>(), note.upcast_ref(), allow.upcast_ref()] {
            w.set_visible(false);
            area.append(w);
        }
        area.set_visible(false);
        let this = Rc::new(Self {
            calls: Rc::downgrade(calls),
            search: RefCell::default(),
            round: Cell::new(0),
            is_filling: Cell::new(false),
            entry: entry.clone(),
            area,
            scroll,
            list,
            note,
            allow,
        });
        let weak = Rc::downgrade(&this);
        this.list.connect_row_activated(move |_, row| {
            let Some(p) = weak.upgrade() else { return };
            let person = usize::try_from(row.index()).ok().and_then(|i| p.search.borrow().people().get(i).cloned());
            if let Some(person) = person {
                p.pick(person);
            }
        });
        let weak = Rc::downgrade(&this);
        button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.ask_phone();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&this);
        keys.connect_key_pressed(move |_, key, _, _| {
            let step = match key {
                gtk::gdk::Key::Down => 1,
                gtk::gdk::Key::Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            if let Some(p) = weak.upgrade() {
                p.search.borrow_mut().step(step);
                p.show_selected();
            }
            glib::Propagation::Stop
        });
        this.entry.add_controller(keys);
        this
    }

    fn next_round(&self) -> u64 {
        self.round.set(self.round.get() + 1);
        self.round.get()
    }

    /// After every change of the field, and when the window opens.
    fn typed(self: &Rc<Self>) {
        if self.is_filling.get() {
            return;
        }
        let query = self.search.borrow_mut().typed(&self.entry.text());
        let Some(query) = query else { return self.show_note() };
        let (round, weak) = (self.next_round(), Rc::downgrade(self));
        let wait = if query.is_empty() { Duration::ZERO } else { ContactSearch::PAUSE };
        glib::timeout_add_local_once(wait, move || {
            if let Some(p) = weak.upgrade().filter(|p| p.round.get() == round) {
                p.look(query, round);
            }
        });
    }

    fn look(self: &Rc<Self>, query: String, round: u64) {
        let Some(calls) = self.calls.upgrade() else { return };
        let (weak, of) = (Rc::downgrade(self), query.clone());
        calls.find_contacts(query, move |answer| {
            let Some(p) = weak.upgrade().filter(|p| p.round.get() == round) else { return };
            let was_closed = p.search.borrow().answer() == Some(&Answer::NotAllowed);
            let is_closed = answer == Answer::NotAllowed || was_closed && answer == Answer::Failed;
            let is_new = !(is_closed && was_closed) && p.search.borrow_mut().answered(answer, &of);
            // The phone's user may allow it at any moment, also without being asked from here. And something else may
            // have been typed meanwhile.
            if is_closed || was_closed && !is_new {
                p.look_again(round);
            }
            if is_new {
                if was_closed && !is_closed {
                    p.say("");
                }
                p.show();
            }
        });
    }

    fn look_again(self: &Rc<Self>, round: u64) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            if let Some(p) = weak.upgrade().filter(|p| p.round.get() == round) {
                let query = p.search.borrow().asked().unwrap_or_default().to_owned();
                p.look(query, round);
            }
        });
    }

    fn show(&self) {
        self.list.remove_all();
        let search = self.search.borrow();
        for p in search.people() {
            self.list.append(&command::row(&Line {
                symbol: if p.is_favourite { "star" } else { "person" }.to_owned(),
                title: p.name.clone(),
                subtitle: p.line(),
                keys: None,
                enabled: true,
                run: Rc::new(|| {}),
            }));
        }
        let can_find = matches!(search.answer(), Some(Answer::People(_)));
        self.area.set_size_request(-1, if can_find { LIST_HEIGHT } else { -1 });
        self.scroll.set_visible(!search.people().is_empty());
        self.allow.set_visible(search.answer() == Some(&Answer::NotAllowed));
        drop(search);
        self.show_note();
        self.show_selected();
    }

    fn show_note(&self) {
        let search = self.search.borrow();
        let hint = search.hint(&self.entry.text());
        self.note.set_text(hint.unwrap_or_default());
        self.note.set_visible(hint.is_some());
        let can_find = matches!(search.answer(), Some(Answer::People(_)));
        self.area.set_visible(can_find || hint.is_some() || search.answer() == Some(&Answer::NotAllowed));
    }

    fn show_selected(&self) {
        let row = self.search.borrow().selected().and_then(|i| i32::try_from(i).ok()).and_then(|i| self.list.row_at_index(i));
        self.list.select_row(row.as_ref());
        // The field keeps the keyboard, so the list doesn't scroll by itself.
        let at = row.and_then(|r| r.compute_bounds(&self.list)).map_or((0.0, 0.0), |b| (b.y(), b.y() + b.height()));
        self.scroll.vadjustment().clamp_page(at.0.into(), at.1.into());
    }

    fn is_busy(&self) -> bool {
        self.calls.upgrade().is_none_or(|c| c.own.borrow().is_starting())
    }

    /// Only fills in the number.
    fn pick(&self, person: ContactMatch) {
        if self.is_busy() {
            return;
        }
        self.next_round();
        let number = person.number.shown().to_owned();
        self.search.borrow_mut().pick(person);
        self.is_filling.set(true);
        self.entry.set_text(&number);
        self.is_filling.set(false);
        self.show_selected();
        self.entry.grab_focus_without_selecting();
        self.entry.set_position(-1);
    }

    fn enter(&self) {
        let next = self.search.borrow().enter(&self.entry.text());
        match next {
            Enter::Pick(person) => self.pick(person),
            Enter::Call => self.dial(),
            Enter::Nothing => self.entry.error_bell(),
        }
    }

    fn dial(&self) {
        match (self.calls.upgrade(), PhoneNumber::parse(&self.entry.text())) {
            (Some(calls), Some(n)) => {
                let name = self.search.borrow().name_of(&n);
                calls.call_number(n, name);
            }
            _ => self.entry.error_bell(),
        }
    }

    /// Has the phone ask. Until its user has answered, [`Self::look_again`] goes on.
    fn ask_phone(self: &Rc<Self>) {
        let Some(calls) = self.calls.upgrade().filter(|_| !self.is_busy()) else { return };
        calls.say_own(ContactSearch::ASKING);
        let weak = Rc::downgrade(self);
        calls.ask_for_contacts(move |is_shown| {
            let wait = if is_shown { ContactSearch::PATIENCE } else { Duration::ZERO };
            glib::timeout_add_local_once(wait, move || {
                let Some(p) = weak.upgrade() else { return };
                if p.search.borrow().answer() == Some(&Answer::NotAllowed) {
                    p.say(ContactSearch::BY_HAND);
                }
            });
        });
    }

    fn say(&self, words: &str) {
        let Some(calls) = self.calls.upgrade().filter(|_| !self.is_busy()) else { return };
        if words.is_empty() {
            calls.forget_own_line();
            calls.own_changed.notify();
        } else {
            calls.say_own(words);
        }
    }

    /// The window is closed: nobody's name stays here.
    fn forget(&self) {
        self.next_round();
        self.search.take();
        self.list.remove_all();
    }
}
