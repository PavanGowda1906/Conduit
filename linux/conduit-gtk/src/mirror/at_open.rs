//! "Turn on Mirror when app opens" (`MirrorWhenAppOpens` on the Mac): once each time Conduit is opened, as soon as
//! the phone's picture can come.

use crate::ui::Ctx;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// `Settings::extra` key (bool), missing while it is off.
const KEY: &str = "conduit.mirror.whenAppOpens";
/// A phone that connects later than this opens nothing any more: by then nobody waits for it.
const PATIENCE: Duration = Duration::from_secs(180);

type Json = serde_json::Map<String, serde_json::Value>;

pub(crate) fn wanted(settings: &Json) -> bool {
    settings.get(KEY).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

pub(crate) fn set_wanted(settings: &mut Json, on: bool) {
    if on {
        settings.insert(KEY.into(), true.into());
    } else {
        settings.remove(KEY);
    }
}

#[derive(Default)]
struct Rule {
    opened: Option<Instant>,
}

impl Rule {
    /// To be asked after every change. `idle`: nothing of the phone is on this screen or on its way there.
    fn should_start(&mut self, wanted: bool, idle: bool, reaches_phone: bool, now: Instant) -> bool {
        let Some(opened) = self.opened else { return false };
        if !wanted || !idle || now.duration_since(opened) >= PATIENCE {
            // Started by hand, switched off or too late: not for this opening any more.
            self.opened = None;
            return false;
        }
        if reaches_phone {
            self.opened = None;
        }
        reaches_phone
    }
}

thread_local! {
    static RULE: RefCell<Rule> = RefCell::default();
    static LISTENS: Cell<bool> = const { Cell::new(false) };
}

/// The user, or their login, opened Conduit.
pub fn app_opened(ctx: &Ctx) {
    RULE.with(|r| r.borrow_mut().opened = Some(Instant::now()));
    if !LISTENS.replace(true) {
        let at = ctx.clone();
        crate::scrcpy_ui::get(ctx).changed.add(move || look(&at));
    }
    look(ctx);
}

fn look(ctx: &Ctx) {
    // Most of the time: nothing was opened just now.
    if RULE.with(|r| r.borrow().opened.is_none()) {
        return;
    }
    let ui = crate::scrcpy_ui::get(ctx);
    let in_app = super::existing().is_some_and(|m| m.controller.phase().is_running() || m.controller.screen_running());
    let idle = !in_app && !ui.pcmode.is_active() && ui.sessions().is_empty();
    let wanted = wanted(&ctx.settings.borrow().extra);
    let starts = RULE.with(|r| r.borrow_mut().should_start(wanted, idle, ui.blocker().is_none(), Instant::now()));
    if starts {
        let ctx = ctx.clone();
        glib::idle_add_local_once(move || super::toggle_screen(&ctx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mirror_comes_once_for_every_opening_of_the_app() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut rule = Rule::default();
        assert!(!rule.should_start(true, true, true, at(0)), "the app has not opened yet");

        rule.opened = Some(start);
        assert!(!rule.should_start(true, true, false, at(1)), "waits for the phone");
        assert!(rule.should_start(true, true, true, at(20)));
        assert!(!rule.should_start(true, true, true, at(21)), "closed by the user or dropped by the link: it stays closed");

        rule.opened = Some(at(30));
        assert!(rule.should_start(true, true, true, at(31)), "opened again");

        rule.opened = Some(start);
        assert!(!rule.should_start(true, false, true, at(5)), "something is on already");
        assert!(!rule.should_start(true, true, true, at(9)), "and closing that does not open the Mirror");

        rule.opened = Some(start);
        assert!(!rule.should_start(false, true, true, at(5)));
        assert!(!rule.should_start(true, true, true, at(6)), "switching it on counts from the next opening");

        rule.opened = Some(start);
        assert!(!rule.should_start(true, true, false, at(100)));
        assert!(!rule.should_start(true, true, true, start + PATIENCE), "nobody expects a window minutes later");
    }

    #[test]
    fn it_is_off_until_switched_on() {
        let mut s = Json::new();
        assert!(!wanted(&s));
        set_wanted(&mut s, true);
        assert!(wanted(&s));
        set_wanted(&mut s, false);
        assert!(s.is_empty(), "off leaves nothing behind");
    }
}
