//! Plays the phone's sound on this computer: a stream with nothing but uncompressed sound, which silences the
//! phone's own speaker while it runs. Chosen on Home, or for a phone window over Wi-Fi.
//!
//! | File | Contents |
//! |---|---|
//! | `rules.rs` | the choice and what follows from it (pure, the Mac's cases) |
//! | `stream.rs` | one run of the stream |
//!
//! [`has_its_own_stream`] keeps a new phone window from playing the same sound a second time.

pub mod rules;
mod stream;
#[cfg(test)]
mod tests;

use super::Observers;
use crate::ui::Ctx;
use conduit_adb::{Adb, Serial};
use gtk::glib;
use rules::{Now, PhoneSound, Step};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use stream::{wait_clean, Clean, MakeSpeaker, Start, Stream};

pub use rules::Output;

/// How long a problem shows. That the sound is back on the phone can be seen on the button.
const PROBLEM_SHOWS: Duration = Duration::from_secs(10);

/// What a phone window does with the phone's sound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundUse {
    #[default]
    None,
    /// Plays it itself.
    Carries,
    /// Opened without it, for the stream to play.
    LeavesToStream,
}

impl SoundUse {
    pub fn of(asked: bool, plays: bool) -> SoundUse {
        match (asked, plays) {
            (_, true) => SoundUse::Carries,
            (true, false) => SoundUse::LeavesToStream,
            (false, false) => SoundUse::None,
        }
    }
}

/// What the button and its picker show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub output: Output,
    /// A phone window that was opened with its own sound plays it here, whatever is chosen.
    pub carried: bool,
    /// Whether this computer can be chosen: it takes adb, by USB or Wireless scrcpy.
    pub available: bool,
}

/// What the service needs from the app. Tests put a fake phone in its place.
trait Phone {
    fn runtime(&self) -> tokio::runtime::Handle;
    /// Where adb reaches the phone. Never another device.
    fn route(&self) -> Option<(Adb, Serial)>;
    fn scrcpy(&self) -> Option<PathBuf>;
    fn windows(&self) -> Vec<SoundUse>;
    fn speaker(&self) -> MakeSpeaker;
    /// The stream started or ended.
    fn activity_changed(&self) {}
}

struct Running {
    stream: Stream,
    bridged: bool,
    since: Instant,
}

pub struct PhoneSoundService {
    me: Weak<PhoneSoundService>,
    phone: Box<dyn Phone>,
    sound: RefCell<PhoneSound>,
    running: RefCell<Option<Running>>,
    /// Streams that may still be on the phone.
    leaving: RefCell<Vec<Clean>>,
    /// Counts starts and stops, so a late end of an older stream says nothing.
    run: Cell<u64>,
    retry: Cell<u64>,
    shown: Cell<View>,
    problem: RefCell<Option<String>>,
    problems: Cell<u64>,
    pending: Cell<bool>,
    pub changed: Observers,
}

thread_local! {
    static SERVICE: RefCell<Weak<PhoneSoundService>> = const { RefCell::new(Weak::new()) };
}

fn service() -> Option<Rc<PhoneSoundService>> {
    SERVICE.with(|s| s.borrow().upgrade())
}

/// Something that may matter changed: phone windows, the cable, the bridge.
pub fn poke() {
    if let Some(s) = service() {
        s.poke();
    }
}

/// The phone's sound has, or is about to get, a stream of its own: windows then open without it.
pub fn has_its_own_stream() -> bool {
    service().is_some_and(|s| s.sound.borrow().has_its_own_stream(s.now()))
}

/// (the stream runs, it runs over the Wi-Fi bridge)
pub fn activity() -> (bool, bool) {
    service().map_or((false, false), |s| s.running.borrow().as_ref().map_or((false, false), |r| (true, r.bridged)))
}

/// Another phone becomes the active one: its sound was not asked for. The future resolves when the old phone is
/// clean; `None` when nothing ran.
pub fn leave_phone() -> Option<impl Future<Output = ()> + 'static> {
    let s = service()?;
    s.set_problem(None);
    s.sound.borrow_mut().choose(Output::Phone);
    s.close();
    let left = s.leaving();
    s.poke();
    let runtime = s.phone.runtime();
    (!left.is_empty()).then_some(async move {
        let _ = runtime.spawn(wait_clean(left)).await;
    })
}

/// Ends the stream for the app's shutdown. The future needs the tokio runtime, not the main loop.
pub fn stop_for_quit() -> impl Future<Output = ()> + Send + 'static {
    let left = service().map(|s| {
        s.close();
        s.leaving()
    });
    wait_clean(left.unwrap_or_default())
}

impl PhoneSoundService {
    pub fn start(ctx: &Ctx) -> Rc<PhoneSoundService> {
        let s = PhoneSoundService::with(Box::new(App(ctx.clone())));
        SERVICE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&s));
        s
    }

    fn with(phone: Box<dyn Phone>) -> Rc<PhoneSoundService> {
        Rc::new_cyclic(|me| PhoneSoundService {
            me: me.clone(),
            phone,
            sound: RefCell::default(),
            running: RefCell::default(),
            leaving: RefCell::default(),
            run: Cell::new(0),
            retry: Cell::new(0),
            shown: Cell::default(),
            problem: RefCell::default(),
            problems: Cell::new(0),
            pending: Cell::new(false),
            changed: Observers::default(),
        })
    }

    pub fn view(&self) -> View {
        self.shown.get()
    }

    /// Why the sound went back to the phone, for a while.
    pub fn problem(&self) -> Option<String> {
        self.problem.borrow().clone()
    }

    pub fn choose(&self, output: Output) {
        self.retry.set(self.retry.get() + 1);
        self.sound.borrow_mut().choose(output);
        self.set_problem(None);
        self.update();
    }

    fn now(&self) -> Now {
        let windows = self.phone.windows();
        Now {
            streaming: self.running.borrow().is_some(),
            carried: windows.contains(&SoundUse::Carries),
            wanted: windows.contains(&SoundUse::LeavesToStream),
            reachable: self.phone.route().is_some(),
        }
    }

    /// [`PhoneSoundService::update`] from the main loop: the caller may be in the middle of its own change, and
    /// what follows from an update must not run inside another one.
    fn poke(&self) {
        if self.pending.replace(true) {
            return;
        }
        let me = self.me.clone();
        glib::idle_add_local_once(move || {
            if let Some(s) = me.upgrade() {
                s.pending.set(false);
                s.update();
            }
        });
    }

    fn update(&self) {
        let now = self.now();
        let step = self.sound.borrow_mut().step(now, Instant::now());
        match step {
            Step::None => {}
            Step::Start => self.open(),
            Step::Stop => self.close(),
        }
        let view = View {
            output: self.sound.borrow().output(now),
            carried: now.carried,
            available: now.reachable,
        };
        if self.shown.replace(view) != view {
            self.changed.notify();
        }
    }

    fn open(&self) {
        let Some((adb, serial)) = self.phone.route() else { return };
        let run = self.run.get() + 1;
        self.run.set(run);
        let bridged = serial.is_bridge();
        let start = Start {
            adb,
            serial,
            scrcpy: self.phone.scrcpy(),
            speaker: self.phone.speaker(),
            before: self.leaving(),
        };
        let (tx, rx) = async_channel::bounded(1);
        let stream = Stream::open(&self.phone.runtime(), start, move |why| {
            let _ = tx.try_send(why);
        });
        self.running.replace(Some(Running { stream, bridged, since: Instant::now() }));
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let Ok(why) = rx.recv().await else { return };
            let Some(s) = me.upgrade().filter(|s| s.run.get() == run) else { return };
            let ran = s.running.borrow().as_ref().map(|r| r.since.elapsed()).unwrap_or_default();
            s.close();
            s.ended(ran, why);
        });
        log::info!("phone sound: playing here over {}", if bridged { "wifi" } else { "usb" });
        self.phone.activity_changed();
    }

    fn close(&self) {
        let Some(r) = self.running.borrow_mut().take() else { return };
        self.run.set(self.run.get() + 1);
        self.leaving.borrow_mut().push(r.stream.clean());
        drop(r);
        log::info!("phone sound: the stream ended");
        self.phone.activity_changed();
    }

    /// What still has to leave the phone.
    fn leaving(&self) -> Vec<Clean> {
        let mut l = self.leaving.borrow_mut();
        l.retain(|c| c.has_changed().is_ok());
        l.clone()
    }

    fn ended(&self, ran: Duration, why: Option<String>) {
        let pause = self.sound.borrow_mut().ended(ran, Instant::now());
        match pause {
            Some(pause) => {
                let try_no = self.retry.get() + 1;
                self.retry.set(try_no);
                let me = self.me.clone();
                after(pause + Duration::from_millis(10), move || {
                    if let Some(s) = me.upgrade().filter(|s| s.retry.get() == try_no) {
                        s.update();
                    }
                });
            }
            None => self.set_problem(Some(problem_text(why.as_deref()))),
        }
        self.update();
    }

    fn set_problem(&self, text: Option<String>) {
        let no = self.problems.get() + 1;
        self.problems.set(no);
        if text.is_some() {
            let me = self.me.clone();
            after(PROBLEM_SHOWS, move || {
                if let Some(s) = me.upgrade().filter(|s| s.problems.get() == no) {
                    s.set_problem(None);
                }
            });
        }
        if self.problem.replace(text.clone()) != text {
            self.changed.notify();
        }
    }
}

/// Runs `f` on this thread's main context.
fn after(delay: Duration, f: impl FnOnce() + 'static) {
    glib::spawn_future_local(async move {
        glib::timeout_future(delay).await;
        f();
    });
}

/// What scrcpy's server says on Android 11 when it can't record because the phone is locked.
const NEEDS_UNLOCKING: &str = "audio capture must be started in the foreground";

fn problem_text(why: Option<&str>) -> String {
    let text = "The phone's sound could not play on this computer";
    match why.map(str::trim).filter(|w| !w.is_empty()) {
        Some(w) if w.contains(NEEDS_UNLOCKING) => {
            "Android 11 gives out its sound only while the phone is unlocked. Unlock it, then choose this computer again.".to_owned()
        }
        Some(w) => format!("{text}: {w}"),
        None => text.to_owned(),
    }
}

/// The running app.
struct App(Ctx);

impl Phone for App {
    fn runtime(&self) -> tokio::runtime::Handle {
        self.0.hub.runtime()
    }

    fn route(&self) -> Option<(Adb, Serial)> {
        if crate::design::demo::enabled() {
            return None;
        }
        Some((self.0.adb()?, crate::scrcpy_ui::existing()?.stream_target()?))
    }

    fn scrcpy(&self) -> Option<PathBuf> {
        self.0.scrcpy_program()
    }

    fn windows(&self) -> Vec<SoundUse> {
        let mut all = crate::embed::sound_uses();
        if let Some(s) = crate::scrcpy_ui::existing() {
            all.extend(s.sound_uses());
        }
        all
    }

    fn speaker(&self) -> MakeSpeaker {
        stream::default_speaker()
    }

    fn activity_changed(&self) {
        // Its listeners come back here, so not from inside an update.
        glib::idle_add_local_once(|| {
            if let Some(s) = crate::scrcpy_ui::existing() {
                s.sessions_changed();
            }
        });
    }
}
