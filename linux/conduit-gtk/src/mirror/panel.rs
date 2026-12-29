//! The phone's own panel while its screen is shown: carries out [`PanelPower`] (port of
//! MirrorPanelController.swift). Signals scrcpy's server, lights the glass, remembers a dark one across
//! a crash, and wakes the phone when the view ends, so its screen is never left dark. Never uses a
//! display power command.

use super::controller::{after, ms, Env};
use crate::embed::{PanelNews, Session};
use crate::scrcpy_ui::Listeners;
use conduit_adb::Serial;
use conduit_mirror::ControlMessage;
use conduit_scrcpy::panel::{Effect, Event, PanelPower, Phase};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Time for the server to confirm an "off" before it is sent again.
const CONFIRM: Duration = ms(2_000, 200);
/// How long a relight waits for the ended view to leave the phone.
const EXIT_WAIT: Duration = ms(3_000, 1_000);
/// After that the server's cleanup still touches the panel for a moment.
const CLEANUP_SETTLE: Duration = ms(300, 10);
/// Every change of the connection asks for a recovery.
const RECOVERY_PAUSE: Duration = ms(30_000, 100);
/// The longest a phone that is being left is waited for.
const LEAVE_WAIT: Duration = ms(6_000, 1_000);

type Exit = Pin<Box<dyn Future<Output = ()>>>;

pub struct Panel {
    me: Weak<Panel>,
    env: Rc<dyn Env>,
    session: Rc<Session>,
    power: RefCell<PanelPower>,
    running: Cell<bool>,
    /// The phone of the running view, or of the last one.
    serial: RefCell<Option<Serial>>,
    /// The ended view, until its relight has waited for it.
    exit: RefCell<Option<Exit>>,
    /// The ended view was dark: one that goes on in its place is made dark again.
    was_dark: Cell<bool>,
    /// What [`Env::remember_dark`] was told last.
    remembered: Cell<bool>,
    recovering: Cell<bool>,
    last_recovery: Cell<Option<Instant>>,
    /// The app is closing: nothing new starts.
    closing: Cell<bool>,
    changed: Listeners,
}

impl Panel {
    pub fn new(env: Rc<dyn Env>, session: Rc<Session>) -> Rc<Panel> {
        let p = Rc::new_cyclic(|me: &Weak<Panel>| Panel {
            me: me.clone(),
            env,
            session,
            power: RefCell::default(),
            running: Cell::new(false),
            serial: RefCell::default(),
            exit: RefCell::default(),
            was_dark: Cell::new(false),
            remembered: Cell::new(false),
            recovering: Cell::new(false),
            last_recovery: Cell::new(None),
            closing: Cell::new(false),
            changed: Listeners::default(),
        });
        let weak = Rc::downgrade(&p);
        p.session.connect_panel(move |n| {
            if let Some(p) = weak.upgrade() {
                p.news(n);
            }
        });
        p
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.changed.add(f);
    }

    /// Where the panel is heading: what a toggle flips and the page shows.
    pub fn is_off(&self) -> bool {
        self.power.borrow().is_off()
    }

    /// The full view runs. A scrcpy window takes no orders.
    fn can_switch(&self) -> bool {
        self.running.get() && self.session.control().is_some()
    }

    /// The phone of the running full view.
    pub fn full_view(&self) -> Option<Serial> {
        self.serial.borrow().clone().filter(|_| self.can_switch())
    }

    /// False when nothing runs that can switch the panel.
    pub fn request(&self, off: bool) -> bool {
        let can = self.can_switch();
        if can {
            self.handle(Event::Request { off });
        }
        can
    }

    /// The phone's own glass was double-tapped, so it is lit now, and is to go dark.
    pub fn double_tapped(&self) {
        if self.can_switch() {
            self.handle(Event::DoubleTapped);
        }
    }

    /// Lights a panel the mirror darkened; false when it did not.
    pub fn light_if_dark(&self) -> bool {
        self.is_off() && self.request(false)
    }

    /// From the full view, or from a scrcpy window.
    pub fn news(&self, n: PanelNews) {
        if self.closing.get() {
            return;
        }
        match n {
            PanelNews::Started(serial) => {
                *self.serial.borrow_mut() = Some(serial);
                self.running.set(true);
                self.handle(Event::SessionStarted);
                // The same view, connected again (other options, or a lost link). A new one starts afresh.
                if self.was_dark.take() && self.session.stats().restarts > 0 {
                    self.request(true);
                }
            }
            PanelNews::Switched { on } => self.handle(Event::Reported { on }),
            PanelNews::Ended(exit) => {
                self.running.set(false);
                self.was_dark.set(self.is_off());
                *self.exit.borrow_mut() = Some(exit);
                self.handle(Event::SessionEnded);
            }
        }
    }

    /// Lights a panel that an earlier view left dark (a crash, a link lost while quitting) once the phone
    /// is in reach. A sleeping phone is left alone: it lights by itself when it is next woken.
    pub fn recover_if_needed(&self) {
        let busy = self.running.get() || self.session.state().is_active() || self.recovering.get();
        if busy || self.power.borrow().phase() != Phase::On {
            return;
        }
        let Some(serial) = self.env.left_dark() else { return };
        // Called on every connection change.
        if self.last_recovery.get().is_some_and(|t| t.elapsed() < RECOVERY_PAUSE) {
            return;
        }
        self.last_recovery.set(Some(Instant::now()));
        self.recovering.set(true);
        let (weak, lit) = (self.me.clone(), self.env.light(serial.clone(), false));
        glib::spawn_future_local(async move {
            let lit = lit.await;
            let Some(p) = weak.upgrade() else { return };
            p.recovering.set(false);
            if lit && !p.running.get() {
                p.remember(&serial, false);
            }
        });
    }

    /// The phone is about to be left: resolves once a dark panel is lit, after six seconds at the latest.
    /// `None`: it is not dark.
    pub fn lit(&self) -> Option<impl Future<Output = ()> + 'static> {
        let me = self.me.clone();
        self.remembered.get().then_some(async move {
            let until = Instant::now() + LEAVE_WAIT;
            while Instant::now() < until && me.upgrade().is_some_and(|p| p.remembered.get()) {
                glib::timeout_future(Duration::from_millis(20)).await;
            }
        })
    }

    /// The app closes and the view with it. The phone to light before that; `None`: no view runs.
    pub fn close(&self) -> Option<Serial> {
        self.closing.set(true);
        if !self.running.get() {
            return None;
        }
        if self.power.borrow().phase() != Phase::On {
            self.signal(true);
        }
        self.serial.borrow().clone()
    }

    fn remember(&self, phone: &Serial, dark: bool) {
        self.remembered.set(dark);
        self.env.remember_dark(phone, dark);
    }

    fn signal(&self, on: bool) {
        if let Some(c) = self.session.control() {
            c.send(ControlMessage::DisplayPower(on));
        }
    }

    fn handle(&self, event: Event) {
        let was_off = self.is_off();
        let effects = self.power.borrow_mut().handle(event);
        // Only a change is told: PC Mode and the plain shortcut share the flag.
        if self.is_off() != was_off {
            self.env.panel_changed(!was_off);
        }
        for e in effects {
            self.perform(e);
        }
        self.changed.emit();
    }

    fn perform(&self, effect: Effect) {
        match effect {
            Effect::RememberDark => {
                let phone = self.serial.borrow().clone();
                if let Some(phone) = phone {
                    self.remember(&phone, true);
                }
            }
            Effect::Signal { on } => self.signal(on),
            Effect::AwaitConfirmation { token } => {
                let weak = self.me.clone();
                after(CONFIRM, move || {
                    if let Some(p) = weak.upgrade() {
                        p.handle(Event::ConfirmationTimedOut { token });
                    }
                });
            }
            Effect::Relight => {
                let (weak, exit) = (self.me.clone(), self.exit.borrow_mut().take());
                glib::spawn_future_local(async move {
                    // The server's cleanup gives the panel its power back; the light comes after.
                    if let Some(exit) = exit {
                        futures_util::future::select(exit, glib::timeout_future(EXIT_WAIT)).await;
                        glib::timeout_future(CLEANUP_SETTLE).await;
                    }
                    let Some(p) = weak.upgrade() else { return };
                    let lit = p.relight().await;
                    if let Some(phone) = &lit {
                        p.remember(phone, false);
                    }
                    p.handle(Event::Relit(lit.is_some()));
                });
            }
            Effect::Announce(outcome) => self.env.panel_outcome(outcome),
        }
    }

    /// The phone that is lit now.
    async fn relight(&self) -> Option<Serial> {
        loop {
            let serial = self.serial.borrow().clone()?;
            if self.env.light(serial.clone(), true).await {
                return Some(serial);
            }
            // The cable went and the view goes on over Wi-Fi: the same phone, another way to it.
            if self.serial.borrow().as_ref() == Some(&serial) {
                return None;
            }
        }
    }
}
