//! The card after a pairing (`PhoneReadyCard` in `UI/Home/FirstStepsView.swift` on the Mac): what works now, what
//! needs a yes, and what only the phone's owner can do. It stays until it is closed, also after a restart. What it
//! says comes from `conduit_scrcpy::shell::phone_ready`; one [`Setup`] for all places that show it.

use crate::design::icon::{self, sym};
use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::text;
use crate::scrcpy_ui::{self, Listeners};
use crate::state::Changes;
use crate::ui::settings::phone_setup::{self, About};
use crate::ui::Ctx;
use conduit_adb::Serial;
use conduit_platform::settings::SetupCard;
use conduit_scrcpy::phone_maker::Kind;
use conduit_scrcpy::shell::phone_ready::{self as rules, Card, Facts, Line, Mark};
use conduit_scrcpy::shell::phone_setup::{Granted, Wanted};
use conduit_scrcpy::shell::stays_allowed::{self, Trouble};
use gtk::{glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// A phone that did not answer is asked again after this.
const AGAIN: Duration = Duration::from_secs(5);

struct Setup {
    ctx: Ctx,
    /// The phone all of this is about.
    about: RefCell<Option<String>>,
    granted: RefCell<Option<Granted>>,
    busy: Cell<bool>,
    /// Only looking again at what is known already: nothing to show for it.
    quiet: Cell<bool>,
    asked: Cell<bool>,
    /// The user has said yes, and the phone has not answered that yet: adb may be busy or starting anew.
    has_yes: Cell<bool>,
    /// What the phone says about itself.
    kind: Cell<Option<Kind>>,
    /// `None`: nothing to offer on this phone.
    stays_allowed: Cell<Option<bool>>,
    /// The user asked for it, and it did not work.
    stays_trouble: Cell<Option<Trouble>>,
    /// The user asked for it since the card opened.
    stays_asked: Cell<bool>,
    /// Asked for while the phone was busy with something else: done right after that.
    wants_to_stay: Cell<bool>,
    /// The cable it was paired over, until Conduit's own connection names the phone.
    cable: RefCell<Option<Serial>>,
    waits: Cell<bool>,
    changed: Listeners,
}

thread_local! {
    static SETUP: RefCell<Option<Rc<Setup>>> = const { RefCell::new(None) };
}

fn get(ctx: &Ctx) -> Rc<Setup> {
    if let Some(s) = SETUP.with(|s| s.borrow().clone()) {
        return s;
    }
    let s = Rc::new(Setup {
        ctx: ctx.clone(),
        about: RefCell::default(),
        granted: RefCell::default(),
        busy: Cell::new(false),
        quiet: Cell::new(false),
        asked: Cell::new(false),
        has_yes: Cell::new(false),
        kind: Cell::new(None),
        stays_allowed: Cell::new(None),
        stays_trouble: Cell::new(None),
        stays_asked: Cell::new(false),
        wants_to_stay: Cell::new(false),
        cable: RefCell::default(),
        waits: Cell::new(false),
        changed: Listeners::default(),
    });
    SETUP.with(|slot| slot.replace(Some(Rc::clone(&s))));
    let weak = Rc::downgrade(&s);
    let look = move || {
        let weak = weak.clone();
        // Not inside the update: it reads the state itself.
        glib::idle_add_local_once(move || {
            if let Some(s) = weak.upgrade() {
                s.go_on();
                s.changed.emit();
            }
        });
    };
    scrcpy_ui::get(ctx).changed.add(look.clone());
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::PAIRING | Changes::PHONES | Changes::SETTINGS | Changes::USB | Changes::SESSION | Changes::TELEMETRY) {
            look();
        }
    });
    s
}

/// Another phone is about to be the one in use: nothing known so far is about it.
pub fn forget() {
    if let Some(s) = SETUP.with(|s| s.borrow().clone()) {
        s.about.take();
        s.forget();
    }
}

/// The phone in use was just paired over this cable, and is being set up.
pub fn set_up_over(ctx: &Ctx, serial: &str) {
    let s = get(ctx);
    s.cable.replace(Serial::parse(serial).ok());
    s.busy.set(true);
    s.quiet.set(false);
    s.changed.emit();
}

/// What came of it. Only counts for the phone in use.
pub(crate) fn set_up(ctx: &Ctx, peer: &str, after: &Granted, about: About) {
    let s = get(ctx);
    if s.card().is_some_and(|(p, _)| p == peer) {
        s.answered(peer, Some(Wanted::Automatic), after.clone(), about);
    }
}

/// "Set up everything" in Settings does the card's work too.
pub(crate) fn set_up_in_settings(ctx: &Ctx, after: &Granted, about: About) {
    let s = get(ctx);
    if let Some((peer, _)) = s.card() {
        s.answered(&peer, Some(Wanted::Everything), after.clone(), about);
    }
}

impl Setup {
    /// The phone in use, while its card is open. After a switch of phones nothing known about the last one counts.
    fn card(&self) -> Option<(String, SetupCard)> {
        let peer = self.ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()))?;
        let step = self.ctx.settings.borrow().phone(&peer)?.setup?;
        if self.about.borrow().as_ref() != Some(&peer) {
            let first = self.about.replace(Some(peer.clone())).is_none();
            // A pairing says which cable it used before the phone is known here.
            if !first {
                self.forget();
            }
        }
        Some((peer, step))
    }

    fn forget(&self) {
        self.granted.take();
        self.cable.take();
        self.busy.set(false);
        self.asked.set(false);
        self.has_yes.set(false);
        self.kind.set(None);
        self.stays_allowed.set(None);
        self.stays_trouble.set(None);
        self.stays_asked.set(false);
        self.wants_to_stay.set(false);
    }

    fn target(&self) -> Option<Serial> {
        scrcpy_ui::get(&self.ctx).stream_target().or_else(|| self.cable.borrow().clone())
    }

    /// As soon as adb reaches the phone: allows what needs no question, once, and looks at the rest.
    fn go_on(self: &Rc<Self>) {
        let Some((_, step)) = self.card() else { return };
        if self.waits.get() {
            return;
        }
        if self.has_yes.get() {
            self.run(Some(Wanted::Everything));
        } else if self.granted.borrow().is_none() {
            self.run((step == SetupCard::Waits).then_some(Wanted::Automatic));
        }
    }

    /// Everything missing, with those that need a yes: this click is it. Not lost while the phone is busy.
    fn allow_everything(self: &Rc<Self>) {
        self.has_yes.set(true);
        self.quiet.set(false);
        self.run(Some(Wanted::Everything));
        self.changed.emit();
    }

    /// The offer "Keep this computer allowed": only ever this click.
    fn keep_allowed(self: &Rc<Self>) {
        self.wants_to_stay.set(true);
        self.stays_asked.set(true);
        self.quiet.set(false);
        self.go_on_keeping();
        self.changed.emit();
    }

    fn go_on_keeping(self: &Rc<Self>) {
        if self.busy.get() || !self.wants_to_stay.replace(false) {
            return;
        }
        let Some(((peer, _), serial, adb)) = self.card().and_then(|c| Some((c, self.target()?, self.ctx.adb()?))) else {
            return self.stays_trouble.set(Some(Trouble::NoAnswer));
        };
        self.busy.set(true);
        self.quiet.set(false);
        self.changed.emit();
        let weak = Rc::downgrade(self);
        phone_setup::keep_allowed(&self.ctx, adb, serial, true, move |about| {
            let Some(s) = weak.upgrade().filter(|s| s.card().is_some_and(|(p, _)| p == peer)) else { return };
            s.busy.set(false);
            s.kind.set(about.kind.or(s.kind.get()));
            s.stays_allowed.set(about.stays_allowed.or(s.stays_allowed.get()));
            s.stays_trouble.set(stays_allowed::trouble(true, about.stays_allowed));
            if s.has_yes.get() {
                s.run(Some(Wanted::Everything));
            }
            s.changed.emit();
        });
    }

    fn run(self: &Rc<Self>, wanted: Option<Wanted>) {
        if self.busy.get() {
            return;
        }
        let Some(((peer, _), serial, adb)) = self.card().and_then(|c| Some((c, self.target()?, self.ctx.adb()?))) else { return };
        self.busy.set(true);
        self.quiet.set(wanted.is_none() && self.granted.borrow().is_some());
        self.changed.emit();
        let weak = Rc::downgrade(self);
        phone_setup::run_on(&self.ctx, adb, serial, wanted, move |after, about| {
            // Not when another phone took its place meanwhile.
            if let Some(s) = weak.upgrade().filter(|s| s.card().is_some_and(|(p, _)| p == peer)) {
                s.answered(&peer, wanted, after, about);
            }
        });
    }

    fn answered(self: &Rc<Self>, peer: &str, wanted: Option<Wanted>, after: Granted, about: About) {
        self.busy.set(false);
        self.kind.set(about.kind.or(self.kind.get()));
        if after.is_empty() {
            self.cable.take();
            self.waits.set(true);
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(AGAIN, move || {
                if let Some(s) = weak.upgrade() {
                    s.waits.set(false);
                    s.go_on();
                }
            });
        } else {
            self.granted.replace(Some(after));
            self.stays_allowed.set(about.stays_allowed);
            if wanted == Some(Wanted::Everything) {
                self.asked.set(true);
                self.has_yes.set(false);
                crate::session::refresh_phone_info(&self.ctx);
            }
            if wanted.is_some() {
                self.remember(peer, Some(SetupCard::Allowed));
            }
            if self.has_yes.get() {
                self.run(Some(Wanted::Everything));
            }
        }
        self.go_on_keeping();
        self.changed.emit();
    }

    fn remember(&self, peer: &str, step: Option<SetupCard>) {
        if self.ctx.settings.borrow().phone(peer).is_some_and(|p| p.setup != step) {
            self.ctx.update_settings(|s| {
                if let Some(p) = s.phone_mut(peer) {
                    p.setup = step;
                }
            });
        }
    }

    fn view(&self) -> Option<Card> {
        self.card()?;
        let granted = self.granted.borrow();
        let (phone, calls) = self.ctx.state.with(|d| {
            let calls = d.telemetry.as_ref().filter(|t| t.call.supported).map(|t| t.call.enabled && t.call.permission_granted);
            (d.phone_name(), calls)
        });
        let facts = Facts {
            granted: granted.as_ref(),
            away: self.target().is_none(),
            busy: self.busy.get() && !self.quiet.get(),
            asked: self.asked.get(),
            kind: self.kind.get(),
            calls,
            stays_allowed: self.stays_allowed.get(),
            stays_trouble: self.stays_trouble.get(),
            stays_asked: self.stays_asked.get(),
        };
        Some(rules::card(&phone, facts))
    }
}

fn vbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, gap)
}

fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

/// A mark in a circle, words beside it.
fn row(symbol: &str, soft: bool, title: &str, detail: &str) -> (gtk::Box, gtk::Box) {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    line.add_css_class("px-row");
    let mark = gtk::CenterBox::new();
    mark.add_css_class("px-circle");
    mark.add_css_class("px-small");
    pixel::toggle_class(&mark, "px-soft", soft);
    mark.set_size_request(36, 36);
    mark.set_valign(gtk::Align::Start);
    mark.set_center_widget(Some(&icon::icon(symbol, 18, false)));
    line.append(&mark);
    let words = vbox(4);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Center);
    words.append(&wrapped(title, &["cg-row-title", "cg-ink"]));
    words.append(&wrapped(detail, &["cg-body", if soft { "cg-ink" } else { "cg-ink-muted" }]));
    line.append(&words);
    (line, words)
}

/// adb reaches the phone: what is left can go on, also while Conduit's own connection is not there yet.
pub fn in_reach(ctx: &Ctx) -> bool {
    get(ctx).target().is_some()
}

/// The card, with `gap` above it. It slides in and out.
pub fn build(ctx: &Ctx, gap: i32) -> gtk::Widget {
    let setup = get(ctx);
    let root = pixel::group();
    root.set_margin_top(gap);
    let slide = pixel::slide(&root);
    let shown: Rc<RefCell<Option<Card>>> = Rc::default();
    let open_all = Rc::new(Cell::new(false));
    let render = {
        let (root, slide, setup) = (root.downgrade(), slide.downgrade(), Rc::downgrade(&setup));
        move || {
            let Some(((root, slide), setup)) = root.upgrade().zip(slide.upgrade()).zip(setup.upgrade()) else { return };
            let card = setup.view();
            if *shown.borrow() != card {
                // A card that goes keeps its rows while it slides.
                match &card {
                    Some(c) => draw(&root, &setup, c, &open_all),
                    None => open_all.set(false),
                }
                pixel::set_open(&slide, card.is_some());
                shown.replace(card);
            }
        }
    };
    render();
    let id = setup.changed.add(render);
    let s = Rc::clone(&setup);
    root.connect_destroy(move |_| s.changed.remove(id));
    // Back from the phone, where something may have been allowed by hand.
    let watched: Rc<RefCell<Option<(gtk::Window, glib::SignalHandlerId)>>> = Rc::default();
    let (weak, w) = (Rc::downgrade(&setup), Rc::clone(&watched));
    root.connect_map(move |r| {
        let Some(window) = r.root().and_downcast::<gtk::Window>() else { return };
        let weak = weak.clone();
        let id = window.connect_is_active_notify(move |w| {
            if let Some(s) = weak.upgrade().filter(|s| w.is_active() && s.granted.borrow().is_some()) {
                s.run(None);
            }
        });
        w.replace(Some((window, id)));
    });
    root.connect_unmap(move |_| {
        if let Some((window, id)) = watched.take() {
            window.disconnect(id);
        }
    });
    let s = Rc::clone(&setup);
    glib::idle_add_local_once(move || s.go_on());
    slide.upcast()
}

/// Which row ends the block: the corners there are round.
fn mark_last(root: &gtk::Box, all: &gtk::Box, open: bool) {
    let (inner, outer) = (all.last_child(), root.last_child().and_then(|w| w.prev_sibling()));
    for (w, on) in [(inner, open), (outer, !open)] {
        if let Some(w) = w {
            pixel::toggle_class(&w, "px-last", on);
        }
    }
}

fn draw(root: &gtk::Box, setup: &Rc<Setup>, card: &Card, open_all: &Rc<Cell<bool>>) {
    while let Some(old) = root.first_child() {
        root.remove(&old);
    }
    let done = card.close == "Done";
    let (head, words) = row(if done { "check_circle" } else { sym::PHONE }, true, &card.title, &card.detail);
    if let Some(title) = words.first_child() {
        title.set_accessible_role(gtk::AccessibleRole::Heading);
    }
    for (i, to_do) in card.to_do.iter().enumerate() {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let n = text(&format!("{}.", i + 1), &["cg-body", "cg-numeric", "cg-ink-muted"]);
        n.set_valign(gtk::Align::Start);
        item.append(&n);
        item.append(&wrapped(to_do, &["cg-body", "cg-ink"]));
        words.append(&item);
    }
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_margin_top(6);
    if let Some(label) = card.button {
        let b = PillButton::new("touch_app", if card.busy { "Setting up…" } else { label }, Role::Primary).button;
        b.set_sensitive(!card.busy);
        let weak = Rc::downgrade(setup);
        b.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.allow_everything();
            }
        });
        buttons.append(&b);
    }
    let close = PillButton::new("", card.close, if done { Role::Primary } else { Role::Surface }).button;
    let weak = Rc::downgrade(setup);
    close.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            if let Some((peer, _)) = s.card() {
                s.remember(&peer, None);
            }
        }
    });
    buttons.append(&close);
    words.append(&buttons);
    if card.busy {
        let spinner = gtk::Spinner::new();
        spinner.set_valign(gtk::Align::Center);
        spinner.start();
        head.append(&spinner);
    }
    root.append(&head);
    head.add_css_class("px-first");
    for l in card.lines.iter().filter(|l| l.in_view) {
        root.append(&line_row(setup, card, l));
    }

    // What works needs no answer: one line, and all of it behind a click.
    let all = pixel::group();
    all.set_margin_top(2);
    for l in card.lines.iter().filter(|l| !l.in_view) {
        all.append(&line_row(setup, card, l));
    }
    let slide = pixel::slide(&all);
    if all.first_child().is_some() {
        let more = pixel::link("", false);
        if done {
            buttons.append(&more);
        } else {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 14);
            line.add_css_class("px-row");
            let works = wrapped(&card.works().unwrap_or_else(|| "Good to know".to_owned()), &["cg-body", "cg-ink-muted"]);
            works.set_hexpand(true);
            line.append(&works);
            line.append(&more);
            root.append(&line);
        }
        let show = {
            let (root, all, slide) = (root.downgrade(), all.downgrade(), slide.downgrade());
            move |more: &gtk::Button, open: bool| {
                more.set_label(if open { "Show less" } else { "Show all" });
                if let Some(((root, all), slide)) = root.upgrade().zip(all.upgrade()).zip(slide.upgrade()) {
                    pixel::set_open(&slide, open);
                    mark_last(&root, &all, open);
                }
            }
        };
        root.append(&slide);
        show(&more, open_all.get());
        let open_all = Rc::clone(open_all);
        more.connect_clicked(move |b| {
            open_all.set(!open_all.get());
            show(b, open_all.get());
        });
    } else {
        root.append(&slide);
        mark_last(root, &all, false);
    }
}

fn line_row(setup: &Rc<Setup>, card: &Card, l: &Line) -> gtk::Box {
    let (symbol, soft) = match l.mark {
        Mark::Ready => (sym::CHECK, false),
        Mark::YourYes => ("touch_app", true),
        Mark::OnPhone => ("warning", true),
        Mark::Optional => (sym::INFO, false),
    };
    let (line, words) = row(symbol, soft, l.title, &l.detail);
    if let Some(label) = l.button {
        let b = PillButton::new("", label, Role::Surface).button;
        b.set_sensitive(!card.busy);
        b.set_halign(gtk::Align::Start);
        b.set_margin_top(4);
        let weak = Rc::downgrade(setup);
        b.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.keep_allowed();
            }
        });
        words.append(&b);
    }
    line
}
