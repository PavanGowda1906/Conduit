//! The sound of the running call on this computer: records it, and lets the user talk through this computer's
//! microphone and speakers (`CallSoundController` on the Mac). Nothing starts without a click, and everything ends
//! with the call. The phone's own microphone is off only while this computer's really arrives there; the helper on
//! the phone sees to that (`conduit-mirror/call-helper`).
//!
//! | File | Contents |
//! |---|---|
//! | `rules.rs` | what is offered, said and chosen (pure) |
//! | `flow.rs` | where the sound goes, on the threads it comes on |
//! | `engine.rs` | microphone, speakers, echo, the file, the list of devices (GStreamer) |
//! | `devices.rs` | the choice of microphone and speakers |
//! | `row.rs` | the buttons in the call, and the rows in Settings |
//!
//! Privacy: sound passes through memory only, except into the file of a recording the user asked for. Logs hold
//! states, never a name, a number or a path.

mod devices;
#[cfg(feature = "wireless-video")]
mod engine;
#[cfg(not(feature = "wireless-video"))]
#[path = "engine_stub.rs"]
mod engine;
mod flow;
mod row;
pub mod rules;

use super::CallView;
use crate::features::Observers;
use crate::scrcpy_ui::{camera, prefs};
use crate::toasts::{now_ms, CallCommand};
use crate::ui::Ctx;
use conduit_adb::{Adb, Serial};
use conduit_ffi::{CallControlsInfo, CallRoute};
use conduit_mirror::call_sound::{self, Ability, CallLink, Mode, News, Order, Record};
use devices::SoundDevices;
use engine::{Devices, Recorder, Voice};
use flow::Flow;
use gtk::glib;
use rules::{Place, Standing};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

pub use row::{devices_row, settings_row, CallSoundRow};

/// The phone turns its microphone off once this computer's arrives. One that hasn't by then won't.
const PATIENCE: Duration = Duration::from_secs(12);
const PROBLEM_SHOWS: Duration = Duration::from_secs(10);
/// How long the helper may take to leave the phone before the app does.
const LEAVE: Duration = Duration::from_secs(3);

/// What the buttons say about themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Working(String),
    Problem(String),
}

impl Status {
    pub fn text(&self) -> &str {
        match self {
            Status::Working(t) | Status::Problem(t) => t,
        }
    }
}

/// The run of the helper.
struct Link {
    link: CallLink,
    serial: Serial,
}

enum Heard {
    News(News),
    End,
}

type Send = Box<dyn Fn(CallCommand)>;
type Controls = Box<dyn Fn() -> Option<CallControlsInfo>>;

pub struct CallSound {
    me: Weak<CallSound>,
    ctx: Ctx,
    /// What this computer listens with and plays on.
    pub devices: Rc<SoundDevices>,
    /// To the phone's own buttons.
    to_phone: Send,
    /// The phone's own buttons.
    phone: Controls,
    standing: Cell<Standing>,
    status: RefCell<Option<Status>>,
    statuses: Cell<u64>,
    /// What the phone in use said last; `None`: not asked yet.
    ability: Cell<Option<Ability>>,
    flow: Arc<Flow>,
    link: RefCell<Option<Link>>,
    is_linking: Cell<bool>,
    /// The run whose news count.
    link_run: Cell<u64>,
    has_ended: Cell<bool>,
    leaving: RefCell<Vec<CallLink>>,
    recorder: RefCell<Option<Arc<Recorder>>>,
    voice: RefCell<Option<Voice>>,
    /// Counts what was asked of the devices, so that a late answer to an older wish says nothing.
    voice_run: Cell<u64>,
    voice_uses: RefCell<Devices>,
    voice_tries: Cell<u32>,
    is_in_call: Cell<bool>,
    asked: RefCell<Option<Serial>>,
    unanswered: Cell<u32>,
    broken: Cell<u32>,
    /// Counts the moves of the call, for the patience with each.
    moves: Cell<u64>,
    was_on_speaker: Cell<bool>,
    was_muted: Cell<bool>,
    shown_gone: RefCell<Option<String>>,
    pub changed: Observers,
}

thread_local! {
    static SERVICE: RefCell<Weak<CallSound>> = const { RefCell::new(Weak::new()) };
}

fn service() -> Option<Rc<CallSound>> {
    SERVICE.with(|s| s.borrow().upgrade())
}

/// Runs `f` on this thread's main context.
fn after(delay: Duration, f: impl FnOnce() + 'static) {
    glib::spawn_future_local(async move {
        glib::timeout_future(delay).await;
        f();
    });
}

/// The way to the phone may have changed.
pub fn poke() {
    if let Some(s) = service().filter(|s| s.is_in_call.get()) {
        s.check(false);
    }
}

/// (the helper runs, it runs over the Wi-Fi bridge): then the connection must stay as it is.
pub fn activity() -> (bool, bool) {
    service().map_or((false, false), |s| s.link.borrow().as_ref().map_or((s.is_linking.get(), false), |l| (true, l.serial.is_bridge())))
}

/// Another phone becomes the active one. Resolves when nothing of this runs on the old one; `None` when nothing ran.
pub fn leave_phone() -> Option<impl Future<Output = ()> + 'static> {
    let s = service()?;
    s.follow(Some(CallView::Idle));
    s.ability.set(None);
    let left = s.leaving.take();
    let runtime = s.ctx.hub.runtime();
    (!left.is_empty()).then_some(async move {
        let _ = runtime.spawn(wait(left)).await;
    })
}

/// Before the app quits: the file is closed, and the phone has its microphone back. Needs the tokio runtime, not the
/// main loop.
pub fn stop_for_quit() -> impl Future<Output = ()> + std::marker::Send + 'static {
    let (mut left, mut recorder, mut voice) = (Vec::new(), None, None);
    if let Some(s) = service() {
        s.flow.record_to(None, None);
        s.flow.talk(false, false);
        s.flow.send_to(None);
        recorder = s.recorder.take();
        voice = s.voice.take();
        left = s.leaving.take();
        if let Some(l) = s.link.take() {
            l.link.close();
            left.push(l.link);
        }
    }
    async move {
        let file = tokio::task::spawn_blocking(move || {
            drop(voice);
            recorder.map(|r| r.finish())
        });
        let _ = tokio::join!(file, wait(left));
    }
}

async fn wait(left: Vec<CallLink>) {
    let all = async {
        for l in &left {
            l.has_left().await;
        }
    };
    if tokio::time::timeout(LEAVE, all).await.is_err() {
        log::warn!("call sound: the phone's side did not end in time");
    }
}

impl CallSound {
    /// `to_phone` and `phone`: the phone's own buttons.
    pub fn new(ctx: &Ctx, to_phone: impl Fn(CallCommand) + 'static, phone: impl Fn() -> Option<CallControlsInfo> + 'static) -> Rc<CallSound> {
        let s = Rc::new_cyclic(|me| CallSound {
            me: me.clone(),
            ctx: ctx.clone(),
            devices: SoundDevices::new(ctx),
            to_phone: Box::new(to_phone),
            phone: Box::new(phone),
            standing: Cell::default(),
            status: RefCell::default(),
            statuses: Cell::new(0),
            ability: Cell::new(None),
            flow: Arc::default(),
            link: RefCell::default(),
            is_linking: Cell::new(false),
            link_run: Cell::new(0),
            has_ended: Cell::new(false),
            leaving: RefCell::default(),
            recorder: RefCell::default(),
            voice: RefCell::default(),
            voice_run: Cell::new(0),
            voice_uses: RefCell::default(),
            voice_tries: Cell::new(0),
            is_in_call: Cell::new(false),
            asked: RefCell::default(),
            unanswered: Cell::new(0),
            broken: Cell::new(0),
            moves: Cell::new(0),
            was_on_speaker: Cell::new(false),
            was_muted: Cell::new(false),
            shown_gone: RefCell::default(),
            changed: Observers::default(),
        });
        let weak = Rc::downgrade(&s);
        s.devices.changed.add(move || {
            if let Some(s) = weak.upgrade() {
                s.devices_changed();
            }
        });
        SERVICE.with(|slot| *slot.borrow_mut() = Rc::downgrade(&s));
        s
    }

    pub fn standing(&self) -> Standing {
        self.standing.get()
    }

    pub fn status(&self) -> Option<Status> {
        self.status.borrow().clone()
    }

    pub fn ability(&self) -> Option<Ability> {
        self.ability.get()
    }

    /// This build has the helper for the phone, and what it takes here.
    pub fn is_built() -> bool {
        engine::IS_BUILT && call_sound::is_built_in()
    }

    pub fn is_wanted(&self) -> bool {
        Self::is_built() && rules::is_wanted(&self.ctx.settings.borrow().extra)
    }

    /// Where recordings go.
    pub fn folder(&self) -> PathBuf {
        match crate::scrcpy_ui::existing() {
            Some(s) => s.camera.recording_dir(),
            None => prefs::recording_dir(&Default::default()),
        }
    }

    /// `Videos › Conduit`
    pub fn folder_name(&self) -> String {
        rules::folder_name(&self.folder(), &std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default())
    }

    fn change(&self, f: impl FnOnce(&mut Standing)) {
        let mut s = self.standing.get();
        f(&mut s);
        self.standing.set(s);
    }

    fn set(&self, status: Option<Status>) {
        self.statuses.set(self.statuses.get() + 1);
        self.status.replace(status);
        self.changed.notify();
    }

    fn problem(&self, text: impl Into<String>) {
        self.set(Some(Status::Problem(text.into())));
    }

    /// For a moment only.
    fn mention(&self, text: impl Into<String>) {
        self.problem(text);
        let (me, no) = (self.me.clone(), self.statuses.get());
        after(PROBLEM_SHOWS, move || {
            if let Some(s) = me.upgrade().filter(|s| s.statuses.get() == no) {
                s.set(None);
            }
        });
    }

    // ---- The call ------------------------------------------------------------------------------------------------

    /// After every change of the call. `None`: the phone is not connected, which says nothing about the call.
    pub fn follow(&self, view: Option<CallView>) {
        match view {
            None => {}
            Some(CallView::Idle) => {
                if self.is_in_call.replace(false) {
                    self.asked.take();
                    self.unanswered.set(0);
                    self.end();
                    self.offer();
                }
            }
            // Also a second call, while the first one is up.
            Some(CallView::Ringing { .. }) => {}
            Some(CallView::Ongoing { .. }) => {
                self.is_in_call.set(true);
                self.check(false);
            }
        }
    }

    fn route(&self) -> Option<(Adb, Serial)> {
        Some((self.ctx.adb()?, crate::scrcpy_ui::existing()?.stream_target()?))
    }

    /// Asks the phone what it allows: once for each call and way to it, and for Settings.
    pub fn check(&self, again: bool) {
        if !self.is_wanted() {
            return self.offer();
        }
        self.devices.start();
        let Some((adb, serial)) = self.route() else { return };
        let is_asked = self.asked.borrow().as_ref() == Some(&serial);
        if is_asked && !again || self.link.borrow().is_some() || self.is_linking.get() {
            return self.offer();
        }
        self.asked.replace(Some(serial.clone()));
        let (me, phone, target) = (self.me.clone(), self.ctx.hub.for_this_phone(), serial.clone());
        self.ctx.hub.spawn(async move { call_sound::ability(&adb, &serial).await }, move |answer| {
            let Some(s) = me.upgrade().filter(|s| phone.is_current() && s.asked.borrow().as_ref() == Some(&target)) else { return };
            match answer {
                Some(a) => {
                    log::info!("call sound: the phone (Android API {}) allows recording {}, talking {}", a.sdk, a.can_record, a.can_talk);
                    s.ability.set(Some(a));
                    s.changed.notify();
                }
                None => {
                    s.unanswered.set(s.unanswered.get() + 1);
                    if s.unanswered.get() < 3 {
                        s.asked.take();
                    }
                }
            }
            s.offer();
        });
    }

    fn offer(&self) {
        let ability = self.ability.get().filter(|_| self.is_in_call.get() && self.is_wanted());
        let now = (ability.is_some_and(|a| a.can_record), ability.is_some_and(|a| a.can_talk));
        let s = self.standing.get();
        if (s.can_record, s.can_talk) != now {
            self.change(|s| (s.can_record, s.can_talk) = now);
            self.changed.notify();
        }
    }

    /// The switch in Settings, also in the middle of a call: off ends what runs, and the call goes on at the phone.
    pub fn switched(&self) {
        if !self.is_wanted() {
            self.talk_on_phone(None);
            self.stop_recording(None);
        }
        self.check(true);
    }

    // ---- Recording -----------------------------------------------------------------------------------------------

    pub fn record(&self) {
        if self.recorder.borrow().is_some() || self.standing.get().is_starting || !self.is_in_call.get() {
            return;
        }
        self.change(|s| s.is_starting = true);
        self.set(Some(Status::Working("Starting the recording…".into())));
        let (folder, me) = (self.folder(), self.me.clone());
        self.ctx.hub.spawn_blocking(
            move || {
                let path = camera::pick_call(&folder, engine::EXTENSION)?;
                Recorder::open(&path).map(Arc::new).map_err(|why| format!("Could not record: {why}"))
            },
            move |made| {
                let Some(s) = me.upgrade() else { return };
                if !s.standing.get().is_starting || !s.is_in_call.get() {
                    if let Ok(r) = made {
                        s.ctx.hub.spawn_blocking(move || drop(r.finish()), |()| {});
                    }
                    return;
                }
                match made {
                    Err(why) => {
                        s.change(|s| s.is_starting = false);
                        s.problem(why);
                    }
                    Ok(r) => s.record_to(r),
                }
            },
        );
    }

    fn record_to(&self, r: Arc<Recorder>) {
        self.recorder.replace(Some(Arc::clone(&r)));
        let (tx, rx) = async_channel::bounded(1);
        self.flow.record_to(Some(Arc::clone(&r)), Some(Box::new(move || _ = tx.try_send(()))));
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            if rx.recv().await.is_err() {
                return;
            }
            let runs = |s: &CallSound| s.recorder.borrow().as_ref().is_some_and(|now| Arc::ptr_eq(now, &r));
            let Some(s) = me.upgrade().filter(|s| runs(s)) else { return };
            s.change(|s| (s.recording_since, s.is_starting) = (Some(now_ms()), false));
            s.set(None);
            log::info!("call sound: recording");
            drop(s);
            glib::timeout_future(Duration::from_secs(6)).await;
            if let Some(s) = me.upgrade().filter(|s| runs(s) && r.is_silent()) {
                s.problem(rules::NOT_YET);
            }
        });
        self.apply();
    }

    /// `why`: it ended by itself, and the call says so.
    pub fn stop_recording(&self, why: Option<&str>) {
        if !self.standing.get().is_recording() {
            return;
        }
        let r = self.recorder.take();
        self.change(|s| (s.recording_since, s.is_starting) = (None, false));
        self.flow.record_to(None, None);
        self.set(why.map(|w| Status::Problem(w.into())));
        self.apply();
        let Some(r) = r else { return };
        let (me, is_explained) = (self.me.clone(), why.is_some());
        self.ctx.hub.spawn_blocking(
            move || r.finish(),
            move |take| {
                let Some(s) = me.upgrade() else { return };
                log::info!("call sound: the recording ended, good: {}", take.is_good);
                if !take.is_good && is_explained {
                    return;
                }
                crate::features::start(&s.ctx).handoff.notice_call(take.is_good.then_some(take.path));
            },
        );
    }

    // ---- Talking through this computer ---------------------------------------------------------------------------

    pub fn talk_here(&self) {
        if self.standing.get().place != Place::Phone || !self.is_in_call.get() {
            return;
        }
        if self.devices.has_no_microphone() {
            return self.problem(rules::NO_MICROPHONE);
        }
        let phone = (self.phone)();
        // Muted stays muted, wherever the call goes.
        let is_muted = phone.as_ref().is_some_and(|c| c.is_muted);
        self.was_muted.set(is_muted);
        self.change(|s| (s.place, s.is_muted) = (Place::Moving, is_muted));
        // Its loudspeaker beside this computer's would come back through this computer's microphone.
        if let Some(c) = phone.filter(|c| c.route == Some(CallRoute::Speaker)) {
            if let Some(quiet) = c.routes.into_iter().find(|r| *r != CallRoute::Speaker) {
                self.was_on_speaker.set(true);
                (self.to_phone)(CallCommand::Route(quiet));
            }
        }
        self.set(Some(Status::Working("Moving the call to this computer…".into())));
        self.flow.talk(true, is_muted);
        let flow = Arc::clone(&self.flow);
        self.ctx.hub.runtime().spawn(async move {
            while flow.keep_up() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        self.voice_tries.set(0);
        self.open_voice(self.devices.used());
        self.apply();
        let moves = self.moves.get() + 1;
        self.moves.set(moves);
        let me = self.me.clone();
        after(PATIENCE, move || {
            if let Some(s) = me.upgrade().filter(|s| s.moves.get() == moves && s.standing.get().place == Place::Moving) {
                s.talk_on_phone(Some(rules::NO_WAY));
            }
        });
    }

    pub fn talk_on_phone(&self, why: Option<&str>) {
        let s = self.standing.get();
        if s.place == Place::Phone {
            return;
        }
        self.moves.set(self.moves.get() + 1);
        // What the phone shows and does must be what the user chose last, here or there.
        if (s.is_muted || self.was_muted.get()) && self.is_in_call.get() {
            (self.to_phone)(CallCommand::Mute(s.is_muted));
        }
        self.was_muted.set(false);
        self.change(|s| s.place = Place::Phone);
        self.close_voice();
        self.flow.talk(false, false);
        if self.was_on_speaker.replace(false) && self.is_in_call.get() {
            (self.to_phone)(CallCommand::Route(CallRoute::Speaker));
        }
        self.shown_gone.take();
        self.set(why.map(|w| Status::Problem(w.into())));
        self.apply();
        self.change(|s| s.is_muted = false);
        self.changed.notify();
    }

    /// False: the phone has the call, and mutes itself.
    pub fn mute(&self, on: bool) -> bool {
        if self.standing.get().place == Place::Phone {
            return false;
        }
        self.change(|s| s.is_muted = on);
        self.flow.mute(on);
        self.tell(&Order::Quiet(on));
        self.changed.notify();
        true
    }

    fn close_voice(&self) {
        self.voice_run.set(self.voice_run.get() + 1);
        self.flow.play_through(None);
        if let Some(v) = self.voice.take() {
            self.ctx.hub.spawn_blocking(move || drop(v), |()| {});
        }
    }

    /// Opens these, after letting go of the ones before.
    fn open_voice(&self, devices: Devices) {
        let run = self.voice_run.get() + 1;
        self.voice_run.set(run);
        self.flow.play_through(None);
        self.voice_uses.replace(devices.clone());
        let (before, flow) = (self.voice.take(), Arc::clone(&self.flow));
        let (tx, rx) = async_channel::bounded(1);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            if rx.recv().await.is_ok() {
                if let Some(s) = me.upgrade().filter(|s| s.voice_run.get() == run) {
                    s.voice_failed();
                }
            }
        });
        let me = self.me.clone();
        let since = std::time::Instant::now();
        self.ctx.hub.spawn_blocking(
            move || {
                drop(before);
                Voice::open(&devices, move |s| flow.spoken(s), move || _ = tx.try_send(()))
            },
            move |made| {
                let Some(s) = me.upgrade() else { return };
                if s.voice_run.get() != run {
                    if let Ok(v) = made {
                        s.ctx.hub.spawn_blocking(move || drop(v), |()| {});
                    }
                    return;
                }
                match made {
                    Err(why) => {
                        log::warn!("call sound: {why}");
                        s.voice_failed();
                    }
                    Ok(v) => {
                        log::info!("call sound: microphone and speakers opened in {} ms", since.elapsed().as_millis());
                        s.flow.play_through(Some(v.input()));
                        s.voice.replace(Some(v));
                        // It works: what goes wrong much later is counted afresh.
                        let me = s.me.clone();
                        after(Duration::from_secs(5), move || {
                            if let Some(s) = me.upgrade().filter(|s| s.voice_run.get() == run) {
                                s.voice_tries.set(0);
                            }
                        });
                    }
                }
            },
        );
    }

    /// A sound server may refuse a device for a moment, for one that is just being plugged in.
    fn voice_failed(&self) {
        let tries = self.voice_tries.get() + 1;
        self.voice_tries.set(tries);
        if tries > 3 {
            return self.talk_on_phone(Some(rules::NOT_STARTED));
        }
        let mut devices = self.voice_uses.borrow().clone();
        if tries > 1 && devices != Devices::default() {
            devices = Devices::default();
            self.mention(rules::OTHER_DEVICE);
        }
        let run = self.voice_run.get() + 1;
        self.voice_run.set(run);
        let me = self.me.clone();
        after(Duration::from_millis(700), move || {
            if let Some(s) = me.upgrade().filter(|s| s.voice_run.get() == run) {
                s.open_voice(devices);
            }
        });
    }

    /// Another choice, or one that came or went, also in the middle of a call.
    fn devices_changed(&self) {
        if self.standing.get().place != Place::Phone {
            if self.standing.get().place == Place::Here {
                self.say_what_is_gone();
            }
            let used = self.devices.used();
            if *self.voice_uses.borrow() != used {
                self.voice_tries.set(0);
                self.open_voice(used);
            }
        }
        self.changed.notify();
    }

    /// For a moment: the menus show what is used anyway.
    fn say_what_is_gone(&self) {
        let line = self.devices.gone_line();
        if *self.shown_gone.borrow() == line {
            return;
        }
        let before = self.shown_gone.replace(line.clone());
        match line {
            Some(l) => self.mention(l),
            None if self.status().is_some_and(|s| Some(s.text()) == before.as_deref()) => self.set(None),
            None => {}
        }
    }

    // ---- The helper ----------------------------------------------------------------------------------------------

    fn wanted(&self) -> Mode {
        if self.standing.get().place != Place::Phone {
            Mode::Talk
        } else if self.recorder.borrow().is_some() {
            Mode::Record
        } else {
            Mode::Rest
        }
    }

    fn tell(&self, order: &Order) {
        if let Some(l) = self.link.borrow().as_ref() {
            l.link.send(order);
        }
    }

    /// Makes the helper do what is wanted now, starts it for that, or lets it go.
    fn apply(&self) {
        self.changed.notify();
        let (mode, quiet) = (self.wanted(), Order::Quiet(self.standing.get().is_muted));
        if mode == Mode::Rest {
            self.flow.send_to(None);
            self.broken.set(0);
            if let Some(l) = self.link.take() {
                // Muted stays muted also when this is the end of it.
                l.link.send(&quiet);
                l.link.send(&Order::Mode(Mode::Rest));
                l.link.close();
                self.leave(l.link);
            }
            return;
        }
        if self.link.borrow().is_some() {
            // Before the mode: it decides what becomes of the phone's microphone.
            self.tell(&quiet);
            return self.tell(&Order::Mode(mode));
        }
        if self.is_linking.get() {
            return;
        }
        let Some((adb, serial)) = self.route() else { return self.link_failed() };
        self.is_linking.set(true);
        self.has_ended.set(false);
        let run = self.link_run.get() + 1;
        self.link_run.set(run);
        let (tx, rx) = async_channel::unbounded();
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            while let Ok(e) = rx.recv().await {
                let Some(s) = me.upgrade().filter(|s| s.link_run.get() == run) else { return };
                match e {
                    Heard::News(n) => s.heard(n),
                    Heard::End => s.ended(),
                }
            }
        });
        let (flow, end, me, target) = (Arc::clone(&self.flow), tx.clone(), self.me.clone(), serial.clone());
        self.ctx.hub.spawn(
            async move {
                let on_record = move |r| match r {
                    Record::News(n) => _ = tx.try_send(Heard::News(n)),
                    sound => flow.heard(sound),
                };
                CallLink::start(&adb, &serial, on_record, move || _ = end.try_send(Heard::End)).await
            },
            move |made| {
                let Some(s) = me.upgrade() else { return };
                s.is_linking.set(false);
                let link = match made {
                    Ok(l) => l,
                    Err(e) => {
                        log::warn!("call sound: the helper did not start: {e}");
                        return s.link_failed();
                    }
                };
                // Everything was called off meanwhile, or it is gone already.
                if s.wanted() == Mode::Rest || s.has_ended.get() {
                    link.close();
                    s.leave(link);
                    return s.link_failed();
                }
                s.flow.send_to(Some(link.clone()));
                s.link.replace(Some(Link { link, serial: target }));
                s.connection_matters();
                s.apply();
            },
        );
        self.connection_matters();
    }

    /// One whose end is waited for before the phone or the app is left.
    fn leave(&self, link: CallLink) {
        self.leaving.replace(vec![link]);
        self.connection_matters();
    }

    /// The bridge stays open while this runs. Its listeners come back here, so not from inside a change.
    fn connection_matters(&self) {
        glib::idle_add_local_once(|| {
            if let Some(s) = crate::scrcpy_ui::existing() {
                s.sessions_changed();
            }
        });
    }

    fn heard(&self, news: News) {
        log::info!("call sound: the phone says {news:?}");
        let place = self.standing.get().place;
        match news {
            News::MicrophoneOff if place != Place::Phone => {
                self.moves.set(self.moves.get() + 1);
                self.broken.set(0);
                self.change(|s| s.place = Place::Here);
                self.set(None);
                self.shown_gone.take();
                self.say_what_is_gone();
                if !engine::removes_echo() {
                    self.mention(rules::ECHO);
                }
            }
            News::MicrophoneOn if place == Place::Here => {
                self.change(|s| s.place = Place::Moving);
                self.problem(rules::WAITING);
            }
            News::CannotGive => self.talk_on_phone(Some(rules::NO_WAY)),
            News::CannotTake => {
                self.talk_on_phone(Some(rules::NO_WAY));
                self.stop_recording(Some(rules::NO_SOUND));
            }
            News::CallIsOver => self.end(),
            News::MicrophoneOff | News::MicrophoneOn => {}
        }
    }

    /// The helper is gone. A connection that only blinked gets it back, and the recording goes on in its file.
    fn ended(&self) {
        self.has_ended.set(true);
        if self.link.take().is_some() {
            self.flow.send_to(None);
            self.connection_matters();
            self.link_failed();
        }
    }

    fn link_failed(&self) {
        if self.wanted() == Mode::Rest {
            return;
        }
        let broken = self.broken.get() + 1;
        self.broken.set(broken);
        if broken > 5 || !self.is_in_call.get() {
            self.talk_on_phone(Some(rules::LOST));
            return self.stop_recording(Some(rules::LOST));
        }
        if self.standing.get().place == Place::Here {
            self.change(|s| s.place = Place::Moving);
        }
        self.set(Some(Status::Working("Connecting to the phone again…".into())));
        let me = self.me.clone();
        after(Duration::from_secs(1), move || {
            if let Some(s) = me.upgrade().filter(|s| s.link.borrow().is_none() && s.wanted() != Mode::Rest) {
                s.apply();
            }
        });
    }

    /// After a call nobody is muted any more.
    fn end(&self) {
        self.change(|s| s.is_muted = false);
        self.was_muted.set(false);
        self.talk_on_phone(None);
        self.stop_recording(None);
        self.set(None);
    }

    /// Sample content: both are offered, and nothing happens.
    pub fn show_sample(&self) {
        self.devices.start();
        let text = std::env::var("CONDUIT_DEMO_CALL_SOUND").unwrap_or_default();
        self.change(|s| {
            (s.can_record, s.can_talk) = (true, true);
            if text.contains("here") {
                s.place = Place::Here;
            }
            if text.contains("record") {
                s.recording_since = Some(now_ms() - 42_000);
            }
        });
        self.ability.set(Some(Ability { sdk: 36, can_record: true, can_talk: true }));
        self.changed.notify();
    }
}
