//! A double-tap on the phone's home screen while the full view runs, on the glass or in the mirror,
//! switches only the panel, as vivo Office Kit does, instead of locking the phone (port of
//! MirrorDoubleTap.swift and of DoubleTapTakeover in Helpers/DoubleTap.swift).
//!
//! On every phone [`FrontWatch`] tells when the home screen is in front: then the picture keeps the second
//! click, and a lock from the glass is undone if the phone asks for no PIN. vivo's has a setting:
//!
//! The phone-side watcher owns vivo's setting: it switches it off, and back on when its connection ends
//! for any reason (view closed, Conduit quit or crashed, link lost). The record here covers what the
//! watcher cannot: it was killed, or the phone restarted. It is written before the phone is touched and
//! cleared only after reading the setting back, so a leftover 0 is never mistaken for the user's own
//! choice. A setting the user keeps off is never touched.

use super::controller::ms;
use super::front::FrontWatch;
use super::panel::Panel;
use crate::embed::{PanelNews, Session};
use crate::scrcpy_ui::Scrcpy;
use crate::ui::Ctx;
use conduit_adb::Serial;
use conduit_mirror::VideoSource;
use conduit_scrcpy::double_tap::{is_home, GlassEvent, Reading, Response};
use conduit_scrcpy::front::{self, PhoneFront};
use conduit_scrcpy::line_process::{self, LineProcess};
use conduit_scrcpy::pcmode_session::LocalFuture;
use conduit_scrcpy::phone;
use conduit_scrcpy::shell::{self, ShellCommand};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Between tries to start a watcher that failed or ended while the mirror runs.
pub(super) const RESTART_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
];
const RECOVERY_DELAY: Duration = Duration::from_secs(30);
/// A watcher that held the setting this long was fine: the delays start over.
const HEALTHY_HOLD: Duration = Duration::from_secs(30);
/// How long a closed watcher may take to put the setting back and end.
const CLOSE_DEADLINE: Duration = Duration::from_secs(4);
/// The longest a phone that is being left is waited for.
const LEAVE_WAIT: Duration = ms(6_000, 1_000);

/// A running [`shell::hold_double_tap`].
pub trait Watcher {
    /// Ends it; the phone then puts the setting back by itself.
    fn close(&self);
}

/// Hears each line of a watcher, then `None` once when it has ended.
pub type Hear = Rc<dyn Fn(Option<String>)>;

/// The phone, and what is remembered about it.
pub trait Phone {
    /// One command; `None` unless the phone accepted it.
    fn run(&self, phone: &Serial, c: ShellCommand) -> LocalFuture<'static, Option<String>>;
    /// `None` when it could not be started.
    fn open(&self, phone: &Serial, c: ShellCommand, hear: Hear) -> LocalFuture<'static, Option<Rc<dyn Watcher>>>;
    /// The phone as adb reaches it now.
    fn current(&self) -> Option<Serial>;
    /// Serial numbers of phones whose setting Conduit has yet to give back.
    fn load(&self) -> Vec<String>;
    fn save(&self, held: Vec<String>);
    /// The whole display was powered off by command.
    fn off_by_command(&self) -> bool {
        false
    }
    fn pause(&self, d: Duration) -> LocalFuture<'static, ()> {
        Box::pin(glib::timeout_future(d))
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Holds vivo's setting off while the view runs, and makes sure it comes back.
struct Takeover {
    me: Weak<Takeover>,
    phone: Rc<dyn Phone>,
    /// The phone to hold; `None` gives the setting back.
    wanted: RefCell<Option<Serial>>,
    watcher: RefCell<Option<Rc<dyn Watcher>>>,
    watcher_serial: RefCell<Option<Serial>>,
    /// Set once the newest watcher has ended; also tells it from older ones.
    watcher_ended: RefCell<Rc<Cell<bool>>>,
    /// When the running watcher said `HELD`.
    held_since: Cell<Option<Instant>>,
    last_serial: RefCell<Option<Serial>>,
    failures: Cell<usize>,
    /// This phone's setting is off by the user's choice, or it refused: not tried again this time.
    declined: Cell<bool>,
    recovering: Cell<bool>,
    /// Changes with every `hold`, so a delayed restart from before it does nothing.
    generation: Cell<u64>,
    jobs: RefCell<VecDeque<Job>>,
    working: Cell<bool>,
    on_event: RefCell<Option<Rc<dyn Fn(GlassEvent)>>>,
}

/// Done one after the other.
#[derive(Clone, Copy)]
enum Job {
    Settle,
    GiveBack,
    Recover,
}

impl Takeover {
    fn new(phone: Rc<dyn Phone>) -> Rc<Takeover> {
        Rc::new_cyclic(|me| Takeover {
            me: me.clone(),
            phone,
            wanted: RefCell::default(),
            watcher: RefCell::default(),
            watcher_serial: RefCell::default(),
            watcher_ended: RefCell::default(),
            held_since: Cell::new(None),
            last_serial: RefCell::default(),
            failures: Cell::new(0),
            declined: Cell::new(false),
            recovering: Cell::new(false),
            generation: Cell::new(0),
            jobs: RefCell::default(),
            working: Cell::new(false),
            on_event: RefCell::default(),
        })
    }

    /// The setting is off right now, for the view that asked.
    fn is_held(&self) -> bool {
        let wanted = self.wanted.borrow();
        self.held_since.get().is_some()
            && self.watcher.borrow().is_some()
            && wanted.is_some()
            && *self.watcher_serial.borrow() == *wanted
    }

    /// Holds the setting on `phone`, or gives it back.
    fn hold(&self, phone: Option<Serial>) {
        if *self.wanted.borrow() == phone {
            return;
        }
        *self.wanted.borrow_mut() = phone;
        self.generation.set(self.generation.get() + 1);
        self.failures.set(0);
        self.declined.set(false);
        self.enqueue(Job::Settle);
    }

    /// Gives back what an earlier session left behind. Called whenever the phone may be reachable.
    fn recover(&self) {
        let idle = self.wanted.borrow().is_none() && !self.recovering.get();
        if !idle || self.phone.load().is_empty() || self.phone.current().is_none() {
            return;
        }
        self.recovering.set(true);
        self.enqueue(Job::Recover);
    }

    fn is_idle(&self) -> bool {
        !self.working.get()
    }

    /// The app closes: ends the watcher without waiting. The caller then makes sure with
    /// [`shell::give_back_double_tap`].
    fn close_now(&self) {
        *self.wanted.borrow_mut() = None;
        self.generation.set(self.generation.get() + 1);
        if let Some(w) = &*self.watcher.borrow() {
            w.close();
        }
    }

    fn enqueue(&self, job: Job) {
        self.jobs.borrow_mut().push_back(job);
        let Some(t) = self.me.upgrade().filter(|_| !self.working.replace(true)) else { return };
        glib::spawn_future_local(async move {
            loop {
                let next = t.jobs.borrow_mut().pop_front();
                match next {
                    Some(Job::Settle) => t.settle().await,
                    Some(Job::GiveBack) => drop(t.give_back().await),
                    Some(Job::Recover) => {
                        let wanted = t.wanted.borrow().is_some();
                        if wanted || t.give_back().await {
                            t.recovering.set(false);
                        } else {
                            t.recover_later();
                        }
                    }
                    None => break,
                }
            }
            t.working.set(false);
        });
    }

    async fn settle(&self) {
        let running = self.watcher.borrow().clone();
        if let Some(w) = running.filter(|_| *self.watcher_serial.borrow() != *self.wanted.borrow()) {
            w.close();
            *self.watcher_serial.borrow_mut() = None;
            // The old one gives the setting back before a new one may take it again.
            let ended = Rc::clone(&self.watcher_ended.borrow());
            let until = Instant::now() + CLOSE_DEADLINE;
            while !ended.get() && Instant::now() < until {
                glib::timeout_future(Duration::from_millis(10)).await;
            }
            let same = self.watcher.borrow().as_ref().is_some_and(|now| Rc::ptr_eq(now, &w));
            if same {
                *self.watcher.borrow_mut() = None;
            }
        }
        let wanted = self.wanted.borrow().clone();
        let Some(serial) = wanted else {
            if !self.give_back().await && !self.recovering.replace(true) {
                self.recover_later();
            }
            return;
        };
        if self.watcher.borrow().is_none() && !self.declined.get() {
            self.take(serial).await;
        }
    }

    async fn read(&self, serial: &Serial) -> Option<Reading> {
        Reading::parse(&self.phone.run(serial, shell::read_double_tap()).await?)
    }

    async fn take(&self, serial: Serial) {
        *self.last_serial.borrow_mut() = Some(serial.clone());
        let reading = self.read(&serial).await;
        let command = reading.as_ref().and_then(|r| shell::hold_double_tap(&r.serial_no).ok());
        let (Some(reading), Some(command)) = (reading, command) else { return self.restart_later() };
        if self.wanted.borrow().as_ref() != Some(&serial) {
            return;
        }
        let mut record = self.phone.load();
        let recorded = record.contains(&reading.serial_no);
        if !reading.locks && !recorded {
            return self.declined.set(true);
        }
        if !recorded {
            record.push(reading.serial_no);
            self.phone.save(record);
        }
        let ended = Rc::new(Cell::new(false));
        *self.watcher_ended.borrow_mut() = Rc::clone(&ended);
        self.held_since.set(None);
        let hear: Hear = {
            let (weak, ended, serial) = (self.me.clone(), Rc::clone(&ended), serial.clone());
            Rc::new(move |said| {
                if said.is_none() {
                    ended.set(true);
                }
                let newest = |t: &Rc<Takeover>| Rc::ptr_eq(&t.watcher_ended.borrow(), &ended);
                let Some(t) = weak.upgrade().filter(newest) else { return };
                match said {
                    Some(line) => t.heard(&line),
                    None => {
                        *t.watcher.borrow_mut() = None;
                        t.ended(&serial);
                    }
                }
            })
        };
        let Some(opened) = self.phone.open(&serial, command, hear).await else { return self.restart_later() };
        *self.watcher_serial.borrow_mut() = Some(serial);
        *self.watcher.borrow_mut() = (!ended.get()).then_some(opened);
    }

    fn heard(&self, line: &str) {
        if line == "HELD" {
            self.held_since.set(Some(self.phone.now()));
        } else if line.starts_with("Error") {
            self.declined.set(true);
        } else if let Some(event) = GlassEvent::parse(line).filter(|_| self.is_held()) {
            let f = self.on_event.borrow().clone();
            if let Some(f) = f {
                f(event);
            }
        }
    }

    /// It ended although the view still runs.
    fn ended(&self, serial: &Serial) {
        if self.wanted.borrow().as_ref() != Some(serial) {
            return;
        }
        if self.declined.get() {
            return self.enqueue(Job::GiveBack);
        }
        let now = self.phone.now();
        if self.held_since.get().is_some_and(|t| now.saturating_duration_since(t) > HEALTHY_HOLD) {
            self.failures.set(0);
        }
        self.restart_later();
    }

    fn restart_later(&self) {
        let delay = RESTART_DELAYS[self.failures.get().min(RESTART_DELAYS.len() - 1)];
        self.failures.set(self.failures.get() + 1);
        let (weak, started, pause) = (self.me.clone(), self.generation.get(), self.phone.pause(delay));
        glib::spawn_future_local(async move {
            pause.await;
            if let Some(t) = weak.upgrade().filter(|t| t.generation.get() == started) {
                t.enqueue(Job::Settle);
            }
        });
    }

    fn recover_later(&self) {
        let (weak, pause) = (self.me.clone(), self.phone.pause(RECOVERY_DELAY));
        glib::spawn_future_local(async move {
            pause.await;
            if let Some(t) = weak.upgrade() {
                t.recovering.set(false);
                t.recover();
            }
        });
    }

    /// True when nothing is left to do for the phone that answered. False: nobody answered.
    async fn give_back(&self) -> bool {
        if self.phone.load().is_empty() {
            return true;
        }
        let last = self.last_serial.borrow().clone();
        let mut tried = Vec::new();
        for serial in [last, self.phone.current()].into_iter().flatten() {
            if tried.contains(&serial) {
                continue;
            }
            tried.push(serial.clone());
            let Some(reading) = self.read(&serial).await else { continue };
            if !self.phone.load().contains(&reading.serial_no) {
                return true;
            }
            if !reading.locks {
                let Ok(c) = shell::give_back_double_tap(&reading.serial_no) else { continue };
                if self.phone.run(&serial, c).await.is_none() {
                    continue;
                }
            }
            self.phone.save(without(self.phone.load(), &reading.serial_no));
            return true;
        }
        false
    }
}

fn without(mut held: Vec<String>, serial_no: &str) -> Vec<String> {
    held.retain(|s| s != serial_no);
    held
}

/// Says a few words to the user.
type Say = Rc<dyn Fn(&str)>;

/// Connects [`Takeover`] and [`FrontWatch`] to the full view, its double clicks and the panel.
pub struct DoubleTap {
    me: Weak<DoubleTap>,
    panel: Rc<Panel>,
    session: Rc<Session>,
    phone: Rc<dyn Phone>,
    takeover: Rc<Takeover>,
    front: Rc<FrontWatch>,
    say: RefCell<Option<Say>>,
    /// The long explanation is given once for each view.
    explained_lock: Cell<bool>,
    /// Said once for each view, and again after a click woke the phone.
    told_pin: Cell<bool>,
    /// Why the picture is black is said once for each view.
    told_hidden: Cell<bool>,
    /// The phone of the running view.
    serial: RefCell<Option<Serial>>,
    /// One home screen check at a time: clicks during it belong to the same gesture.
    checking: Cell<bool>,
    /// The app is closing: nothing new starts.
    closing: Cell<bool>,
}

impl DoubleTap {
    /// Holds the setting whenever `session` runs. A scrcpy window has no part in this: nothing could
    /// replace vivo's gesture there, so it is left alone.
    pub fn new(panel: Rc<Panel>, session: Rc<Session>, phone: Rc<dyn Phone>) -> Rc<DoubleTap> {
        let d = Rc::new_cyclic(|me: &Weak<DoubleTap>| DoubleTap {
            me: me.clone(),
            takeover: Takeover::new(Rc::clone(&phone)),
            front: FrontWatch::new(Rc::clone(&phone)),
            say: RefCell::default(),
            explained_lock: Cell::new(false),
            told_pin: Cell::new(false),
            told_hidden: Cell::new(false),
            panel,
            session,
            phone,
            serial: RefCell::default(),
            checking: Cell::new(false),
            closing: Cell::new(false),
        });
        let weak = Rc::downgrade(&d);
        *d.takeover.on_event.borrow_mut() = Some(Rc::new(move |e| {
            if let Some(d) = weak.upgrade() {
                d.handle(e);
            }
        }));
        let weak = Rc::downgrade(&d);
        d.front.connect_changed(move |now| {
            if let Some(d) = weak.upgrade() {
                d.shows_now(now);
            }
        });
        let weak = Rc::downgrade(&d);
        d.panel.connect_changed(move || {
            if let Some(d) = weak.upgrade().filter(|d| !d.closing.get()) {
                let serial = d.panel.full_view();
                if serial.is_none() {
                    d.explained_lock.set(false);
                    d.told_pin.set(false);
                    d.told_hidden.set(false);
                }
                *d.serial.borrow_mut() = serial.clone();
                d.takeover.hold(serial.clone());
                d.front.follow(serial.filter(|_| d.shows_own_screen()));
            }
        });
        d
    }

    pub fn set_say(&self, f: impl Fn(&str) + 'static) {
        *self.say.borrow_mut() = Some(Rc::new(f));
    }

    /// A Flex Display mirror shows a screen of its own, never the phone's home screen.
    fn shows_own_screen(&self) -> bool {
        self.session.options().is_some_and(|o| matches!(o.source, VideoSource::MainDisplay { .. }))
    }

    /// What the phone's own screen shows, for the picture. `None`: not known, so the phone gets every click.
    pub fn front(&self) -> Option<PhoneFront> {
        self.front.front().filter(|_| self.shows_own_screen())
    }

    fn tell(&self, text: &str) {
        let say = self.say.borrow().clone();
        if let Some(say) = say {
            say(text);
        }
    }

    fn shows_now(&self, now: Option<PhoneFront>) {
        match now {
            Some(PhoneFront::Asleep) => self.tell(front::ASLEEP),
            Some(PhoneFront::LockedByHome) => self.undo_lock(),
            // Somebody whose phone has a broken screen must learn what the black picture wants.
            Some(PhoneFront::AsksForPin) if !self.told_pin.replace(true) => {
                self.tell(front::PIN);
                self.dismiss_lock_screen();
            }
            Some(PhoneFront::Hidden) if !self.told_hidden.replace(true) => self.tell(front::HIDDEN),
            _ => {}
        }
    }

    /// The launcher locked the phone although only its screen was meant to go dark.
    fn undo_lock(&self) {
        let Some(serial) = self.serial.borrow().clone() else { return };
        let (weak, answer) = (self.me.clone(), self.phone.run(&serial, shell::undo_home_lock()));
        glib::spawn_future_local(async move {
            let answer = answer.await;
            let Some(d) = weak.upgrade().filter(|d| d.serial.borrow().as_ref() == Some(&serial)) else { return };
            if answer.is_some_and(|a| front::is_open_again(&a)) {
                return d.handle(GlassEvent::HomeLockUndone);
            }
            d.tell(if d.explained_lock.replace(true) { front::LOCKED } else { front::LOCKED_AND_WHY });
        });
    }

    /// A click on the picture woke the phone: its panel is lit, and the lock screen is in the way.
    pub fn woke_phone(&self) {
        self.told_pin.set(false);
        self.lit_by_itself();
        self.dismiss_lock_screen();
    }

    fn dismiss_lock_screen(&self) {
        let Some(serial) = self.serial.borrow().clone() else { return };
        let done = self.phone.run(&serial, shell::dismiss_lock_screen());
        glib::spawn_future_local(async move { drop(done.await) });
    }

    /// Waking lights the panel without a word from scrcpy.
    fn lit_by_itself(&self) {
        if self.panel.is_off() {
            self.panel.news(PanelNews::Switched { on: true });
        }
    }

    /// The mirrored picture was double-clicked.
    pub fn double_clicked(&self) {
        if self.shows_own_screen() {
            self.handle(GlassEvent::MirrorDoubleClick);
        }
    }

    /// Puts back what an earlier session could not, once the phone is reachable.
    pub fn recover(&self) {
        self.takeover.recover();
    }

    /// The phone is about to be left: resolves once its setting is back, after six seconds at the latest.
    /// `None`: nothing is held.
    pub fn given_back(&self) -> Option<impl Future<Output = ()> + 'static> {
        let t = Rc::clone(&self.takeover);
        (!t.is_idle() && !self.phone.load().is_empty()).then_some(async move {
            let until = Instant::now() + LEAVE_WAIT;
            while Instant::now() < until && !t.is_idle() {
                glib::timeout_future(Duration::from_millis(20)).await;
            }
        })
    }

    /// The app closes. The phone puts the setting back by itself when the watcher's connection ends; the
    /// answer is where to make sure of it while this computer still can. `None`: nothing was held.
    pub fn close(&self) -> Option<Serial> {
        self.closing.set(true);
        let held = self.takeover.is_held();
        self.takeover.close_now();
        self.front.follow(None);
        self.serial.borrow().clone().filter(|_| held)
    }

    /// The home screen no longer acts on a double-tap, or not on one in the mirror.
    fn is_ready(&self) -> bool {
        self.takeover.is_held() || self.front().is_some()
    }

    fn handle(&self, event: GlassEvent) {
        // A screen that was powered off before the mirror started comes back on the same way.
        let off_by_command = self.phone.off_by_command() && !self.panel.is_off();
        if !self.is_ready() || off_by_command {
            return;
        }
        match event.response(self.panel.is_off()) {
            None => {}
            Some(Response::Darken) => self.panel.double_tapped(),
            Some(Response::Light) if event == GlassEvent::HomeLockUndone => self.lit_by_itself(),
            Some(Response::Light) => drop(self.panel.request(false)),
            Some(Response::IfHome { turn_off }) => self.if_home(turn_off),
        }
    }

    fn if_home(&self, turn_off: bool) {
        let Some(serial) = self.serial.borrow().clone() else { return };
        if self.checking.replace(true) {
            return;
        }
        let (weak, answer) = (self.me.clone(), self.phone.run(&serial, shell::home_in_front()));
        glib::spawn_future_local(async move {
            let answer = answer.await;
            let Some(d) = weak.upgrade() else { return };
            d.checking.set(false);
            // The mirror may have ended, or the shortcut been faster, while the phone answered.
            let same = d.is_ready() && d.serial.borrow().as_ref() == Some(&serial);
            if same && answer.is_some_and(|a| is_home(&a)) && d.panel.is_off() != turn_off {
                d.panel.request(turn_off);
            }
        });
    }
}

// ---- The app ---------------------------------------------------------------------------------------

/// `ro.serialno` of the phones whose setting is Conduit's to give back. Never logged.
const HELD: &str = "conduit.mirror.doubleTapHeld";

type Extra = serde_json::Map<String, serde_json::Value>;

pub(super) fn held(extra: &Extra) -> Vec<String> {
    let list = extra.get(HELD).and_then(serde_json::Value::as_array);
    list.map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

fn write_held(extra: &mut Extra, held: &[String]) {
    if held.is_empty() {
        extra.remove(HELD);
    } else {
        extra.insert(HELD.into(), held.into());
    }
}

/// Gives the setting back on every recorded phone that answers at `phone`, two seconds each at most, and
/// takes those off the record. True when the record changed. For the end of the app.
pub(super) async fn give_back_for_quit(adb: &conduit_adb::Adb, phone: &Serial, extra: &mut Extra) -> bool {
    const EACH: Duration = Duration::from_secs(2);
    let mut left = held(extra);
    let before = left.len();
    for serial_no in left.clone() {
        let Ok(c) = shell::give_back_double_tap(&serial_no) else { continue };
        if phone::run(adb, phone, &c, EACH, phone::RefusalCheck::On).await.is_ok() {
            left = without(left, &serial_no);
        }
    }
    write_held(extra, &left);
    left.len() != before
}

pub struct AdbPhone {
    ctx: Ctx,
    scrcpy: Rc<Scrcpy>,
}

impl AdbPhone {
    pub fn new(ctx: &Ctx, scrcpy: &Rc<Scrcpy>) -> Rc<AdbPhone> {
        Rc::new(AdbPhone { ctx: ctx.clone(), scrcpy: Rc::clone(scrcpy) })
    }
}

struct AdbWatcher(RefCell<LineProcess>);

impl Watcher for AdbWatcher {
    fn close(&self) {
        self.0.borrow_mut().close();
    }
}

impl Phone for AdbPhone {
    fn run(&self, phone: &Serial, c: ShellCommand) -> LocalFuture<'static, Option<String>> {
        let Some(adb) = self.ctx.adb() else { return Box::pin(async { None }) };
        let phone = phone.clone();
        let answer = self.ctx.hub.run(async move { phone::exec(&adb, &phone, &c).await.ok() });
        Box::pin(async move { answer.await.flatten() })
    }

    fn open(&self, phone: &Serial, c: ShellCommand, hear: Hear) -> LocalFuture<'static, Option<Rc<dyn Watcher>>> {
        let Some(adb) = self.ctx.adb() else { return Box::pin(async { None }) };
        let phone = phone.clone();
        let started = self.ctx.hub.run(async move {
            let child = adb.spawn_held(&phone, &c.to_shell_line()).ok()?;
            Some(line_process::follow(child))
        });
        Box::pin(async move {
            let (process, mut lines) = started.await.flatten()?;
            glib::spawn_future_local(async move {
                while let Some(l) = lines.recv().await {
                    hear(Some(l));
                }
                hear(None);
            });
            Some(Rc::new(AdbWatcher(RefCell::new(process))) as Rc<dyn Watcher>)
        })
    }

    fn current(&self) -> Option<Serial> {
        self.scrcpy.stream_target()
    }

    fn load(&self) -> Vec<String> {
        held(&self.ctx.settings.borrow().extra)
    }

    fn save(&self, held: Vec<String>) {
        self.ctx.update_settings(|s| write_held(&mut s.extra, &held));
    }

    fn off_by_command(&self) -> bool {
        self.scrcpy.quick().is_some_and(|q| q.is_screen_off())
    }
}

#[cfg(test)]
#[path = "double_tap_tests.rs"]
mod tests;
