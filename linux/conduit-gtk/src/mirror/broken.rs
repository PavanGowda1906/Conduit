//! "This phone's screen is broken" (`BrokenScreen` on the Mac), said by the user for each phone: the picture on this
//! computer is the only one it has, so Mirror opens by itself once each time that phone comes. One that the user closed
//! stays closed. A dropped connection is the mirror's own business: it goes on by itself.

use crate::ui::Ctx;
use conduit_scrcpy::shell::stays_allowed;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// `Settings::extra` key: the peer ids, missing while there are none.
const KEY: &str = "conduit.phones.brokenScreen";
/// Gone for that long, the phone has come anew. Changing from the cable to Wi-Fi takes less.
const AWAY: Duration = Duration::from_secs(20);

pub(crate) const TITLE: &str = "This phone's screen is broken";
pub(crate) const WHEN_OFF: &str = "Cracked, dark or without touch? Then Mirror opens by itself every time this phone connects.";
/// Instead of [`conduit_scrcpy::front::HIDDEN`], which sends one to the phone.
pub(crate) const HIDDEN: &str = "This app hides its page. Its picture stays black here, as the app wants it, and Android lets no computer \
                                 show it. Clicks and typing still arrive.";

type Json = serde_json::Map<String, serde_json::Value>;

/// `allowed`: whether the phone keeps this computer; `None`: nothing to switch on this phone.
pub(crate) fn when_on(allowed: Option<bool>) -> String {
    let mut words = "Mirror opens by itself every time this phone connects. Where Conduit says “on the phone”, do it in that window.".to_owned();
    if allowed == Some(false) {
        words += &format!(" Also switch on {}: otherwise the phone may ask on its broken screen one day.", stays_allowed::TITLE);
    }
    words
}

fn has(settings: &Json, peer: &str) -> bool {
    settings.get(KEY).and_then(|v| v.as_array()).is_some_and(|a| a.iter().any(|p| p.as_str() == Some(peer)))
}

/// `paired`: the others that are kept; a phone that was unpaired is forgotten.
fn set(settings: &mut Json, peer: &str, on: bool, paired: &[String]) {
    let mut now: Vec<String> = paired.iter().filter(|p| *p != peer && has(settings, p)).cloned().collect();
    if on {
        now.push(peer.into());
    }
    if now.is_empty() {
        settings.remove(KEY);
    } else {
        settings.insert(KEY.into(), now.into());
    }
}

/// The phone in use.
fn peer(ctx: &Ctx) -> Option<String> {
    ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()))
}

/// Of the phone in use; `None`: there is none.
pub(crate) fn is_on(ctx: &Ctx) -> Option<bool> {
    peer(ctx).map(|p| has(&ctx.settings.borrow().extra, &p))
}

pub(crate) fn switch(ctx: &Ctx, on: bool) {
    let Some(peer) = peer(ctx) else { return };
    let paired: Vec<String> = ctx.state.with(|d| d.phones.iter().map(|p| p.peer_id.clone()).collect());
    ctx.update_settings(|s| set(&mut s.extra, &peer, on, &paired));
    look(ctx);
}

#[derive(Default)]
struct Rule {
    phone: Option<String>,
    done: bool,
    gone_since: Option<Instant>,
}

impl Rule {
    /// To be asked after every change. `phone`: the one in use, if its screen is broken. `idle`: nothing of the phone is on
    /// this screen or on its way there, and Privacy Blur is off.
    fn should_open(&mut self, phone: Option<String>, idle: bool, reaches_phone: bool, now: Instant) -> bool {
        if phone.is_none() {
            *self = Self::default();
            return false;
        }
        if !reaches_phone {
            self.gone_since.get_or_insert(now);
            return false;
        }
        let anew = self.gone_since.take().is_some_and(|t| now.duration_since(t) >= AWAY);
        if anew || phone != self.phone {
            *self = Self { phone, ..Self::default() };
        }
        !std::mem::replace(&mut self.done, true) && idle
    }
}

thread_local! {
    static RULE: RefCell<Rule> = RefCell::default();
    static LISTENS: Cell<bool> = const { Cell::new(false) };
}

/// Once Conduit runs, also without a window.
pub fn watch(ctx: &Ctx) {
    if !LISTENS.replace(true) {
        let at = ctx.clone();
        crate::scrcpy_ui::get(ctx).changed.add(move || look(&at));
    }
    look(ctx);
}

fn look(ctx: &Ctx) {
    let phone = peer(ctx).filter(|p| has(&ctx.settings.borrow().extra, p));
    let ui = crate::scrcpy_ui::get(ctx);
    let in_app = super::existing().is_some_and(|m| m.controller.phase().is_running() || m.controller.screen_running());
    let idle = !in_app && !ui.pcmode.is_active() && ui.sessions().is_empty() && !crate::features::transfers::is_private();
    let opens = RULE.with(|r| r.borrow_mut().should_open(phone, idle, ui.blocker().is_none(), Instant::now()));
    if opens {
        let ctx = ctx.clone();
        glib::idle_add_local_once(move || super::toggle_screen(&ctx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_comes_with_the_phone_and_stays_closed_when_the_user_closes_it() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let phone = || Some("a".to_owned());
        let mut r = Rule::default();
        assert!(!r.should_open(phone(), true, false, at(0)), "waits for the phone, however long");
        assert!(r.should_open(phone(), true, true, at(4000)));
        assert!(!r.should_open(phone(), true, true, at(4001)), "asked after every change, opened once");
        assert!(!r.should_open(phone(), true, true, at(9000)), "closed by the user: it stays closed");
        // From the cable to Wi-Fi: the same visit.
        assert!(!r.should_open(phone(), true, false, at(9001)));
        assert!(!r.should_open(phone(), true, true, at(9020)));
        // Unplugged and taken along, then back.
        assert!(!r.should_open(phone(), true, false, at(9100)));
        assert!(!r.should_open(phone(), true, false, at(9110)), "the first moment counts, not the last");
        assert!(r.should_open(phone(), true, true, at(9120)));
    }

    #[test]
    fn it_is_only_for_phones_the_user_named_and_never_over_something_else() {
        let now = Instant::now();
        let mut r = Rule::default();
        assert!(!r.should_open(None, true, true, now));
        assert!(r.should_open(Some("a".into()), true, true, now), "switched on while the phone is there: it comes right away");
        assert!(r.should_open(Some("b".into()), true, true, now), "another phone with a broken screen");
        assert!(!r.should_open(None, true, true, now));
        assert!(!r.should_open(Some("b".into()), false, true, now), "PC Mode, the camera or a mirror is open");
        assert!(!r.should_open(Some("b".into()), true, true, now), "and closing that brings no mirror");
    }

    #[test]
    fn the_switch_is_kept_for_each_phone() {
        let paired = ["a".to_owned(), "b".to_owned()];
        let mut s = Json::new();
        assert!(!has(&s, "a"));
        set(&mut s, "a", true, &paired);
        set(&mut s, "b", true, &paired);
        set(&mut s, "b", true, &paired);
        assert!(has(&s, "a") && has(&s, "b"));
        assert_eq!(s[KEY].as_array().map(Vec::len), Some(2));
        set(&mut s, "b", true, &paired[1..]);
        assert!(!has(&s, "a"), "unpaired meanwhile");
        set(&mut s, "b", false, &paired);
        assert!(s.is_empty(), "off leaves nothing behind");
        s.insert(KEY.into(), true.into());
        assert!(!has(&s, "a"), "a file somebody edited");
    }

    #[test]
    fn it_says_what_else_helps() {
        assert!(when_on(Some(false)).contains(stays_allowed::TITLE));
        assert!(!when_on(Some(true)).contains(stays_allowed::TITLE));
        assert!(!when_on(None).contains(stays_allowed::TITLE), "Android 10 and older forget no computer");
        assert!(!HIDDEN.contains("look at the phone"));
    }
}
