//! Phone apps in the computer's app menu ([`conduit_platform::phone_apps`]): makes and removes their entries, and opens the
//! app's window when one is clicked, also when Conduit was not running or the phone is not connected yet
//! (`PhoneAppLaunchers.swift`).
//!
//! Which apps are there is kept for each phone (`Settings::extra`, [`KEY`]): unpairing a phone takes its entries along.

use crate::features::app_windows::Orientation;
use crate::features::Observers;
use crate::ui::apps::catalog;
use crate::ui::Ctx;
use conduit_ffi::ConnState;
use conduit_platform::phone_apps::{self, next_step, PhoneApps, Step, Way};
use conduit_platform::Settings;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const KEY: &str = "apps_in_menu";
const MAX: usize = 200;
const TICK: Duration = Duration::from_millis(250);

pub const NEEDS_ANDROID: &str = "Add to this computer's apps (needs Android 10)";
pub const ADD: &str = "Add to this computer's apps";
pub const REMOVE: &str = "Remove from this computer's apps";

pub struct PhoneAppEntries {
    ctx: Ctx,
    /// Those with an entry, as far as known.
    there: RefCell<HashSet<String>>,
    waiting: RefCell<HashSet<String>>,
    pub changed: Observers,
}

/// Of the phone in use.
fn listed(s: &Settings) -> Vec<String> {
    catalog::parse_list(s.extra.get(KEY), MAX)
}

/// Of every paired phone.
fn wanted(s: &Settings) -> HashSet<String> {
    let others = s.phones.iter().flat_map(|p| catalog::parse_list(p.extra.get(KEY), MAX));
    listed(s).into_iter().chain(others).collect()
}

impl PhoneAppEntries {
    pub fn start(ctx: &Ctx) -> Rc<PhoneAppEntries> {
        let this = Rc::new(PhoneAppEntries {
            ctx: ctx.clone(),
            there: RefCell::default(),
            waiting: RefCell::default(),
            changed: Observers::default(),
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.spawn_blocking(
            || PhoneApps::of_user().map(|a| a.all().into_keys().collect()).unwrap_or_default(),
            move |found: HashSet<String>| {
                if let Some(this) = weak.upgrade() {
                    this.there.borrow_mut().extend(found);
                    this.changed.notify();
                }
            },
        );
        this
    }

    pub fn has(&self, package: &str) -> bool {
        self.there.borrow().contains(package) && listed(&self.ctx.settings.borrow()).iter().any(|p| p == package)
    }

    /// Whether the phone in use can show an app in a window of its own.
    pub fn phone_can(&self) -> bool {
        self.ctx.state.with(|d| d.session.peer.as_ref().is_none_or(|p| p.sdk_int >= conduit_scrcpy::needs::OWN_DISPLAY))
    }

    pub fn add(self: &Rc<Self>, package: &str, label: &str, png: Option<Vec<u8>>) {
        let (weak, phone) = (Rc::downgrade(self), self.ctx.hub.for_this_phone());
        let (pkg, name) = (package.to_owned(), label.to_owned());
        let (p, l) = (pkg.clone(), name.clone());
        let make = move || {
            let program = phone_apps::program().ok_or(std::io::ErrorKind::NotFound)?;
            PhoneApps::of_user()?.write(&p, &l, png.as_deref(), &program)
        };
        self.ctx.hub.spawn_blocking(make, move |made: std::io::Result<()>| {
            let Some(this) = weak.upgrade() else { return };
            if let Err(e) = made {
                return this.ctx.toast(&format!("{name} couldn't be added to this computer's apps: {e}"));
            }
            this.there.borrow_mut().insert(pkg.clone());
            if phone.is_current() {
                this.list(&pkg, true);
                this.ctx.toast(&format!("{name} is now one of this computer's apps"));
            }
            this.tidy();
            this.changed.notify();
        });
    }

    pub fn remove(self: &Rc<Self>, package: &str) {
        self.list(package, false);
        self.tidy();
        self.changed.notify();
    }

    fn list(&self, package: &str, on: bool) {
        self.ctx.update_settings(|s| {
            let mut list = listed(s);
            list.retain(|p| p != package);
            if on {
                list.push(package.to_owned());
            }
            s.extra.insert(KEY.to_owned(), list.into());
        });
    }

    /// Takes away the entries no paired phone has any more.
    pub fn tidy(&self) {
        let wanted = wanted(&self.ctx.settings.borrow());
        let gone: Vec<String> = self.there.borrow().iter().filter(|p| !wanted.contains(*p)).cloned().collect();
        if gone.is_empty() {
            return;
        }
        self.there.borrow_mut().retain(|p| wanted.contains(p));
        self.ctx.hub.spawn_blocking(
            move || {
                let Ok(apps) = PhoneApps::of_user() else { return 1 };
                gone.iter().filter(|p| apps.remove(p).is_err()).count()
            },
            |left| {
                if left > 0 {
                    log::warn!("{left} entries of phone apps could not be removed");
                }
            },
        );
    }

    /// No click is being answered.
    pub fn is_idle(&self) -> bool {
        self.waiting.borrow().is_empty()
    }

    /// A click on an entry.
    pub fn open(self: &Rc<Self>, package: &str) {
        if !wanted(&self.ctx.settings.borrow()).contains(package) {
            return self.ctx.toasts.tell("This icon belongs to a phone that is no longer paired. Add the app again on Conduit's Apps page.");
        }
        let windows = &crate::features::start(&self.ctx).app_windows;
        if windows.is_open(package) {
            return windows.focus(package);
        }
        if windows.is_launching(package) || !self.waiting.borrow_mut().insert(package.to_owned()) {
            return;
        }
        let (weak, package) = (Rc::downgrade(self), package.to_owned());
        let (start, told, tried, there) = (Instant::now(), Cell::new(false), Cell::new(false), Cell::new(None::<Instant>));
        let step = move || {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            let connected = this.ctx.state.with(|d| d.session.state == ConnState::Active);
            there.set(connected.then(|| there.get().unwrap_or_else(Instant::now)));
            let next = next_step(&this.way(start.elapsed(), there.get().map(|t| t.elapsed()), told.get()));
            match next {
                Step::Wait => {
                    if !tried.replace(true) {
                        crate::session::connect_if_stopped(&this.ctx);
                    }
                    return glib::ControlFlow::Continue;
                }
                Step::Tell => {
                    told.set(true);
                    this.ctx.toasts.tell("Waiting for your phone, then the app opens");
                    return glib::ControlFlow::Continue;
                }
                Step::Open => this.show(&package),
                Step::NotPaired => this.ctx.toasts.tell("Pair your phone with Conduit first"),
                Step::GiveUp => this.ctx.toasts.tell("The app didn't open: your phone isn't connected. Plug in the cable, or bring it to the same Wi-Fi."),
                Step::NoWay => {
                    let why = crate::scrcpy_ui::get(&this.ctx).scrcpy_blocker();
                    this.ctx.toasts.tell(&why.unwrap_or_else(|| "The app didn't open. Try again in a moment.".to_owned()));
                }
            }
            this.waiting.borrow_mut().remove(&package);
            this.changed.notify();
            glib::ControlFlow::Break
        };
        if step() == glib::ControlFlow::Continue {
            glib::timeout_add_local(TICK, step);
        }
    }

    fn way(&self, waited: Duration, connected: Option<Duration>, told: bool) -> Way {
        let scrcpy = crate::scrcpy_ui::get(&self.ctx);
        Way {
            paired: self.ctx.state.with(|d| d.paired.as_ref().map(Option::is_some)),
            connected,
            reachable: scrcpy.stream_target().is_some(),
            can_come: self.ctx.phone_serial().is_some() || scrcpy.wireless.status().enabled,
            waited,
            told,
        }
    }

    fn show(self: &Rc<Self>, package: &str) {
        let list = catalog::shared(&self.ctx);
        let app = list.app(package);
        if app.is_none() && !list.apps.borrow().is_empty() {
            return self.ctx.toasts.tell("That app isn't on this phone. It may have been removed, or it is on another phone of yours.");
        }
        list.note_recent(package);
        let windows = Rc::clone(&crate::features::start(&self.ctx).app_windows);
        if let Some(app) = app {
            return windows.open_window(package, catalog::display_name(&app), Orientation::Portrait);
        }
        // The phone's list is not there yet: the entry knows the name.
        let (p, package) = (package.to_owned(), package.to_owned());
        self.ctx.hub.spawn_blocking(
            move || PhoneApps::of_user().ok().and_then(|a| a.label(&p)),
            move |label| windows.open_window(&package, label.as_deref().unwrap_or(&package), Orientation::Portrait),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_apps_of_every_paired_phone_stay() {
        let mut s = Settings::default();
        s.extra.insert(KEY.to_owned(), serde_json::json!(["com.a.b", "../evil", "com.a.b"]));
        s.phone_entry("other").extra.insert(KEY.to_owned(), serde_json::json!(["com.c.d"]));
        assert_eq!(listed(&s), ["com.a.b"]);
        assert_eq!(wanted(&s), HashSet::from(["com.a.b".to_owned(), "com.c.d".to_owned()]));
        s.forget_phone("other");
        assert_eq!(wanted(&s), HashSet::from(["com.a.b".to_owned()]));
    }
}
