//! Starts a phone call for a number typed on this computer (the Mac app's `CallStarter.swift`). The phone dials; from
//! then on it is a call like any other.

use super::{call_alerts_on, CallAwareness};
use crate::design;
use crate::ui::home::adb_target;
use conduit_ffi::{CallPhase, ConduitError, PhoneContacts, TelemetryInfo};
use conduit_scrcpy::contact_search::{Answer, ContactMatch, ContactSearch};
use conduit_scrcpy::dial::{CallNow, OwnCall, PhoneNumber};
use conduit_scrcpy::error::PhoneError;
use conduit_scrcpy::shell::is_unresolved;
use gtk::glib;
use std::rc::Rc;

/// What the phone says about its call; `None` when it says nothing about calls.
pub fn call_now(telemetry: Option<&TelemetryInfo>, stale: bool) -> Option<CallNow> {
    let c = &telemetry.filter(|_| !stale)?.call;
    (c.supported && c.permission_granted && c.enabled).then_some(match c.phase {
        CallPhase::Idle => CallNow::Idle,
        CallPhase::Ringing => CallNow::Ringing,
        CallPhase::OffHook => CallNow::Talking,
    })
}

fn why(e: &PhoneError) -> &'static str {
    match e {
        PhoneError::Refused(line) if is_unresolved(line) => OwnCall::NO_PHONE,
        _ => OwnCall::REFUSED,
    }
}

fn answer_of(r: Result<PhoneContacts, ConduitError>) -> Answer {
    match r {
        Ok(f) if !f.is_allowed => Answer::NotAllowed,
        Ok(f) => Answer::People(f.people.iter().filter_map(|c| ContactMatch::new(&c.name, &c.number, &c.kind, c.is_favourite)).collect()),
        Err(ConduitError::NotFound | ConduitError::Remote { status: 404 }) => Answer::TooOld,
        Err(_) => Answer::Failed,
    }
}

impl CallAwareness {
    /// The people on the phone who fit; an empty text means its favourites. Nothing of it is logged or kept.
    pub fn find_contacts(&self, text: String, done: impl FnOnce(Answer) + 'static) {
        if design::demo::enabled() {
            let all = [("Ana Torres", "+34 600 000 001", "Mobile", true), ("Ben Okafor", "555 0102", "Work", false)];
            let fits = |n: &str, f: bool| if text.is_empty() { f } else { n.to_lowercase().contains(&text.to_lowercase()) };
            let found = all.iter().filter(|(n, _, _, f)| fits(n, *f)).filter_map(|(n, to, k, f)| ContactMatch::new(n, to, k, *f));
            return done(Answer::People(found.collect()));
        }
        let is_empty = text.is_empty();
        self.ctx.hub.call(
            move |c| async move { c.find_contacts(text, ContactSearch::LIMIT).await },
            move |r| {
                done(match answer_of(r) {
                    // Names nobody asked for don't belong on a screen others can see.
                    Answer::People(_) if is_empty && crate::features::transfers::is_private() => Answer::People(Vec::new()),
                    answer => answer,
                });
            },
        );
    }

    /// The phone shows its own question; nothing is allowed from here. `done`: whether it could be shown.
    pub fn ask_for_contacts(&self, done: impl FnOnce(bool) + 'static) {
        let Some((_, phone, serial)) = adb_target(&self.ctx, true) else { return done(false) };
        self.ctx.hub.spawn(async move { phone.ask_for_contacts(&serial).await }, move |r| done(r.is_ok()));
    }

    pub fn call_number(self: &Rc<Self>, number: PhoneNumber, name: Option<String>) {
        if self.own.borrow().is_starting() {
            return;
        }
        if design::demo::enabled() {
            return self.say_own("Sample phone: nothing was called");
        }
        if self.now().is_some_and(|n| n != CallNow::Idle) {
            return self.say_own(OwnCall::IN_CALL);
        }
        let Some((_, phone, serial)) = adb_target(&self.ctx, true) else { return self.say_own(OwnCall::NO_WAY) };
        let attempt = self.own_attempt.get() + 1;
        self.own_attempt.set(attempt);
        self.say_own(&format!("Calling {}…", name.as_deref().unwrap_or(number.shown())));
        self.own.borrow_mut().start(number.clone(), name);
        let weak = Rc::downgrade(self);
        self.ctx.hub.spawn(async move { phone.call(&serial, &number).await }, move |r| {
            let Some(this) = weak.upgrade().filter(|t| t.own_attempt.get() == attempt) else { return };
            match r {
                Err(e) => this.give_up_own(why(&e)),
                Ok(()) if this.now().is_none() || !call_alerts_on(&this.ctx.settings.borrow().extra) => {
                    this.give_up_own(OwnCall::ON_PHONE);
                }
                Ok(()) => this.wait_for_own(attempt),
            }
        });
    }

    fn wait_for_own(self: &Rc<Self>, attempt: u64) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let same = || weak.upgrade().filter(|t| t.own_attempt.get() == attempt && !t.own.borrow().is_up());
            glib::timeout_future(OwnCall::PATIENCE).await;
            if let Some(this) = same().filter(|t| t.own.borrow().is_starting()) {
                this.own.borrow_mut().late();
                this.say_own(OwnCall::SLOW);
            }
            glib::timeout_future(OwnCall::LONG_PATIENCE - OwnCall::PATIENCE).await;
            if let Some(this) = same() {
                this.own.borrow_mut().give_up();
            }
        });
    }

    /// After every news of the phone's call.
    pub(super) fn follow_own(self: &Rc<Self>, now: Option<CallNow>, is_incoming: bool) {
        let was_up = self.own.borrow().is_up();
        self.own.borrow_mut().phone(now, is_incoming);
        if !was_up && self.own.borrow().is_up() {
            self.own_line.take();
            self.tell_own();
        }
    }

    /// Another phone is in use now.
    pub(super) fn forget_own(self: &Rc<Self>) {
        self.own_attempt.set(self.own_attempt.get() + 1);
        self.own.take();
        self.own_line.take();
    }

    /// How it goes, for the window it was typed in.
    pub fn own_line(&self) -> Option<String> {
        self.own_line.borrow().clone()
    }

    pub fn forget_own_line(&self) {
        if !self.own.borrow().is_starting() {
            self.own_line.take();
        }
    }

    fn give_up_own(self: &Rc<Self>, words: &str) {
        self.own.borrow_mut().give_up();
        self.say_own(words);
    }

    /// In the window it was typed in.
    pub fn say_own(self: &Rc<Self>, words: &str) {
        self.own_line.replace(Some(words.to_owned()));
        self.tell_own();
    }

    /// Later: its window closes itself on this, and the state may be in use right now.
    fn tell_own(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                this.own_changed.notify();
            }
        });
    }

    fn now(&self) -> Option<CallNow> {
        self.ctx.state.with(|d| call_now(d.telemetry.as_ref(), d.telemetry_stale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_phone_app_is_told_apart_from_one_that_may_not() {
        assert_eq!(answer_of(Err(ConduitError::Remote { status: 404 })), Answer::TooOld);
        assert_eq!(answer_of(Err(ConduitError::Timeout)), Answer::Failed);
        assert_eq!(answer_of(Ok(PhoneContacts::default())), Answer::NotAllowed);
        let found = PhoneContacts { is_allowed: true, people: Vec::new() };
        assert_eq!(answer_of(Ok(found)), Answer::People(Vec::new()));
    }

    #[test]
    fn a_device_without_a_phone_app_is_told_apart_from_a_refusal() {
        let refused = |line: &str| PhoneError::Refused(line.to_owned());
        assert_eq!(why(&refused("Error: Activity not started, unable to resolve Intent { act=x }")), OwnCall::NO_PHONE);
        assert_eq!(why(&refused("java.lang.SecurityException: no")), OwnCall::REFUSED);
        assert_eq!(why(&PhoneError::UnknownPhone), OwnCall::REFUSED);
    }
}
