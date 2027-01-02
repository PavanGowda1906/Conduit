//! What runs behind the Mirror page: one picture, whatever carries it.
//!
//! ```text
//! Direct    embed::Session: the full view, over the cable or the Wi-Fi bridge
//! Tunnel    wireless_video: the basic view, through the paired link (no adb)
//! External  a scrcpy window
//! ```
//!
//! [`Controller::follow`] runs after every change of anything and takes the next step from what is true
//! then, so nothing depends on the order of events. The view stays open while the source changes: the
//! last picture is held until the next source has one. A cable or the bridge appearing under the basic
//! view starts the full one beside it and swaps when it is live; a cable appearing under the bridge is
//! only offered, because that move interrupts the picture.
//!
//! No widgets here: [`Controller::model`] and [`Controller::picture`] are what the page shows, [`Env`]
//! and [`Tunnel`] are the app (`env.rs`) or a test.

use super::input_map::{Scroll, Touch};
use super::model::*;
use super::panel::Panel;
use crate::embed::adapt::{Adapt, Step};
use crate::embed::meter::Reading;
use crate::embed::{Cause, Ended, Session, SessionOptions, State};
use crate::scrcpy_ui::prefs::MirrorSwitch;
use crate::scrcpy_ui::recording::{check_file, saved_line, RecordingCheck};
use crate::scrcpy_ui::{camera::pick_named, Listeners, StreamRoute};
use crate::wireless_video::recorder::{Recorder, Sound, Spec};
use conduit_mirror::keys::keycode;
use conduit_mirror::{ControlMessage, KeyAction};
use conduit_adb::Serial;
use conduit_scrcpy::config::RecordFormat;
use conduit_scrcpy::panel::Outcome;
use conduit_scrcpy::pcmode_session::LocalFuture;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const fn ms(app: u64, test: u64) -> Duration {
    Duration::from_millis(if cfg!(test) { test } else { app })
}

/// A lost full view waits this long for its own route before the basic view takes over.
const LOST_GRACE: Duration = ms(4_000, 150);
/// How long to look for a way to the phone after a switch or while an external window opens.
const WAIT: Duration = ms(20_000, 1_500);
/// Leaving the page for a moment stops nothing.
const LEAVE_GRACE: Duration = ms(2_000, 60);
/// In the tray the basic view keeps its consent this long.
const TRAY_LIMIT: Duration = ms(120_000, 400);
/// A picture older than this is not shown again while the stream comes back.
const STALE: Duration = Duration::from_secs(30);
/// Several edits of the quality are one restart.
const SETTLE: Duration = ms(300, 20);

/// What to do about a mirror the phone's own Disconnect cut.
pub const PAUSED: &str = "Paused on your phone: tap Reconnect there";

/// The basic view's stream, as far as the page is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TunnelPhase {
    #[default]
    Off,
    Starting,
    Live,
    /// The link dropped; the stream comes back by itself, or ends.
    Lost,
}

/// The stream through the paired link: the phone's screen or its camera, one at a time.
pub trait Tunnel {
    fn phase(&self) -> TunnelPhase;
    fn mode(&self) -> Option<StageMode>;
    /// What the user has to do ("Allow screen sharing on your phone").
    fn note(&self) -> Option<String>;
    fn ended(&self) -> Option<String>;
    fn picture(&self) -> Option<gdk::Paintable>;
    fn has_picture(&self) -> bool {
        self.picture().is_some()
    }
    fn snapshot(&self) -> Option<gdk::Texture>;
    fn stats(&self) -> Stats;
    fn start(&self, mode: StageMode);
    /// Restarts the running stream if the saved quality asks for another one.
    fn apply_quality(&self);
    fn stop(&self);
    fn set_paused(&self, on: bool);
    /// Why `c` can't work here now.
    fn blocked(&self, c: Control) -> Option<String>;
    fn press(&self, c: Control);
    fn touch(&self, t: Touch);
    fn scroll(&self, s: Scroll);
    fn key(&self, k: KeyInput);
    fn torch(&self) -> bool;
    fn camera(&self) -> Camera;
    fn zoom(&self, z: f64);
    fn lens(&self, i: usize);
    fn recording(&self) -> Option<Recording>;
    fn toggle_recording(&self);
    /// A recording was asked for and has not begun yet, or is being finished.
    fn recording_soon(&self) -> bool {
        false
    }
    /// Another app may be watching the camera through the webcam device.
    fn feeds_webcam(&self) -> bool {
        false
    }
    /// The clockwise turn of the camera's picture.
    fn turn(&self) -> u16 {
        0
    }
    /// How the pictures come.
    fn way(&self) -> StreamRoute {
        StreamRoute::Tunnel
    }
}

/// The scrcpy camera (its own window, or a webcam device).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ExternalCamera {
    #[default]
    Off,
    Busy,
    /// Where it can be seen.
    On(String),
}

/// The app around the controller.
pub trait Env {
    /// The active phone: a key to tell phones apart, and its name.
    fn phone(&self) -> Option<(String, String)>;
    /// The paired link is up.
    fn tunnel_up(&self) -> bool;
    /// What carries that link: "Wi-Fi", "Ethernet".
    fn air(&self) -> &'static str {
        "Wi-Fi"
    }
    /// The user disconnected on the phone: only a tap on Reconnect there brings it back.
    fn paused_on_phone(&self) -> bool {
        false
    }
    /// How adb reaches the phone now.
    fn direct(&self) -> Option<StreamRoute>;
    /// Why scrcpy can't start; `None` when it can.
    fn blocker(&self) -> Option<String>;
    /// This build decodes video.
    fn built_in(&self) -> bool;
    fn options(&self) -> SessionOptions;

    fn prefers_external(&self) -> bool;
    fn external_running(&self) -> bool;
    fn start_external(&self);
    fn stop_external(&self);
    /// Why the scrcpy window (of the camera) went away by itself.
    fn external_error(&self, camera: bool) -> Option<String>;

    fn camera_in_app(&self) -> bool;
    fn external_camera(&self) -> ExternalCamera;
    fn start_external_camera(&self);
    fn stop_external_camera(&self);
    fn camera_recording(&self) -> Option<Recording>;
    fn toggle_camera_recording(&self);

    fn switch(&self, s: MirrorSwitch) -> bool;
    fn set_switch(&self, s: MirrorSwitch, on: bool);
    fn stay_awake(&self) -> bool;
    fn set_stay_awake(&self, on: bool);
    /// The next full view starts with the phone's panel off.
    fn starts_dark(&self) -> bool {
        false
    }
    fn set_starts_dark(&self, _on: bool) {}
    fn edit_quality(&self, e: QualityEdit);
    /// Folder and container of a new recording.
    fn recording_place(&self) -> (PathBuf, RecordFormat);
    /// Copies and saves a picture the user asked for.
    fn keep_picture(&self, t: gdk::Texture, camera: bool);
    /// Fills in what comes from the settings: quality, connection, webcam, options, aspect.
    fn decorate(&self, m: &mut StageModel);
    fn notice(&self, text: &str);

    // The phone's own panel, for `panel.rs`.

    /// This phone's glass is dark on Conduit's account, or no longer. Kept across a crash.
    fn remember_dark(&self, _phone: &Serial, _dark: bool) {}
    /// The phone, when an earlier view left it dark and it is in reach.
    fn left_dark(&self) -> Option<Serial> {
        None
    }
    /// Lights the glass, or wakes a sleeping phone if `wake`. False: it did not happen.
    fn light(&self, _phone: Serial, _wake: bool) -> LocalFuture<'static, bool> {
        Box::pin(async { true })
    }
    fn panel_changed(&self, _off: bool) {}
    fn panel_outcome(&self, _o: Outcome) {}
    /// Turns on a screen that was powered off by command, which the view can't do. False: it was not.
    fn power_on_by_command(&self, _panel_off: bool) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Source {
    #[default]
    None,
    Direct,
    Tunnel,
    External,
}

/// A recording of the full view.
struct Take {
    path: PathBuf,
    format: RecordFormat,
    codec: crate::video::Codec,
    sound: Option<Sound>,
    started: Instant,
    recorder: Arc<Recorder>,
}

struct Inner {
    mode: StageMode,
    /// The phone's screen should be shown.
    wanted: bool,
    source: Source,
    /// The full view starts while the basic one is still up.
    warming: bool,
    /// The last picture of a source that is gone.
    held: Option<gdk::Paintable>,
    /// The full view did not work, on this route.
    failed: Option<(String, Option<StreamRoute>)>,
    /// The user asked for the basic view: the full one doesn't take over.
    by_hand: bool,
    /// Why there is a scrcpy window instead of the page.
    external_why: Option<String>,
    external_seen: bool,
    ended: Option<String>,
    phone: Option<String>,
    /// The phone that is being left: nothing starts on it again.
    leaving: Option<String>,
    /// Keep looking for a source until then.
    wait_until: Option<Instant>,
    /// It waits for a tap on Reconnect on the phone.
    paused: bool,
    lost_since: Option<Instant>,
    shown: bool,
    leave_gen: u64,
    /// The message about the end was closed.
    closed: bool,
    /// Steps below the chosen quality, because this link can't carry it.
    lighter: u8,
    /// Stopped only because nobody could see it.
    suspended: Option<Instant>,
    turn: u16,
    keyboard: bool,
    capture: bool,
    stats: bool,
    popped_out: bool,
    full_screen: bool,
    game: bool,
}

type WindowControl = Rc<dyn Fn(Control)>;

/// See the module docs.
pub struct Controller {
    me: Weak<Controller>,
    env: Rc<dyn Env>,
    tunnel: Rc<dyn Tunnel>,
    session: Rc<Session>,
    panel: Rc<Panel>,
    inner: RefCell<Inner>,
    take: RefCell<Option<Take>>,
    take_busy: Cell<bool>,
    /// Inside [`Self::follow`]; `again` when something changed meanwhile.
    busy: Cell<bool>,
    again: Cell<bool>,
    ticking: Cell<bool>,
    settle_gen: Cell<u64>,
    adapt: RefCell<Adapt>,
    /// The file being written to its end.
    finishing: RefCell<std::sync::Weak<Recorder>>,
    /// Goes on in a new file as soon as the changed stream is live.
    record_on: Cell<bool>,
    /// The screen was opened to be recorded: the file begins with its first picture.
    record_first: Cell<bool>,
    window: RefCell<Option<WindowControl>>,
    changed: Listeners,
}

/// `f` on this thread's main context in `delay`.
const LIGHTEST: u8 = 2;

/// `o` for a link that can't carry it, one or two steps smaller.
fn lighter(mut o: SessionOptions, level: u8) -> SessionOptions {
    let (size, percent) = match level {
        0 => return o,
        1 => (1920, 60),
        _ => (1280, 35),
    };
    o.max_size = Some(o.max_size.map_or(size, |s| s.min(size)));
    o.max_fps = Some(o.max_fps.map_or(60, |f| f.min(60)));
    o.video_bit_rate = o.video_bit_rate.map(|b| (b / 100 * percent).max(2_000_000).min(b));
    o
}

pub(super) fn after(delay: Duration, f: impl FnOnce() + 'static) {
    glib::spawn_future_local(async move {
        glib::timeout_future(delay).await;
        f();
    });
}

impl Controller {
    /// The caller runs [`Self::follow`] after changes of `env` and `tunnel`.
    pub fn new(env: Rc<dyn Env>, tunnel: Rc<dyn Tunnel>, session: Rc<Session>) -> Rc<Controller> {
        let panel = Panel::new(Rc::clone(&env), Rc::clone(&session));
        let c = Rc::new_cyclic(|me: &Weak<Controller>| Controller {
            me: me.clone(),
            panel,
            env,
            tunnel,
            session,
            inner: RefCell::new(Inner {
                mode: StageMode::Screen,
                wanted: false,
                source: Source::None,
                warming: false,
                held: None,
                failed: None,
                by_hand: false,
                external_why: None,
                external_seen: false,
                ended: None,
                phone: None,
                leaving: None,
                wait_until: None,
                paused: false,
                lost_since: None,
                shown: false,
                leave_gen: 0,
                closed: false,
                lighter: 0,
                suspended: None,
                turn: 0,
                keyboard: true,
                capture: false,
                stats: false,
                popped_out: false,
                full_screen: false,
                game: false,
            }),
            take: RefCell::new(None),
            take_busy: Cell::new(false),
            busy: Cell::new(false),
            again: Cell::new(false),
            ticking: Cell::new(false),
            settle_gen: Cell::new(0),
            adapt: RefCell::default(),
            finishing: RefCell::default(),
            record_on: Cell::new(false),
            record_first: Cell::new(false),
            window: RefCell::new(None),
            changed: Listeners::default(),
        });
        let weak = Rc::downgrade(&c);
        c.session.connect_changed(move || {
            if let Some(c) = weak.upgrade() {
                c.follow();
            }
        });
        let weak = Rc::downgrade(&c);
        c.panel.connect_changed(move || {
            if let Some(c) = weak.upgrade() {
                c.follow();
            }
        });
        c
    }

    pub fn panel(&self) -> &Rc<Panel> {
        &self.panel
    }

    pub fn session(&self) -> &Rc<Session> {
        &self.session
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.changed.add(f);
    }

    /// Who opens and closes windows for [`Control::PopOut`] and [`Control::FullScreen`], and
    /// locks the pointer for [`Control::GameMode`].
    pub fn set_window_control(&self, f: impl Fn(Control) + 'static) {
        *self.window.borrow_mut() = Some(Rc::new(f));
    }

    pub fn mode(&self) -> StageMode {
        self.inner.borrow().mode
    }

    /// The phone's screen is shown or on its way.
    pub fn screen_running(&self) -> bool {
        let i = self.inner.borrow();
        i.wanted && i.suspended.is_none()
    }

    /// The full view is on screen: `embed::Input` may send.
    pub fn takes_input(&self) -> bool {
        let i = self.inner.borrow();
        i.mode == StageMode::Screen && i.source == Source::Direct && self.session.state() == State::Live
    }

    // ---- What the user asks for --------------------------------------------------------------------

    pub fn start(&self, mode: StageMode) {
        self.set_mode_quietly(mode);
        self.inner.borrow_mut().closed = false;
        self.adapt.take();
        match mode {
            StageMode::Screen => {
                if self.camera_tunnel_on() {
                    self.tunnel.stop();
                }
                let mut i = self.inner.borrow_mut();
                if i.wanted && i.suspended.is_none() {
                    return;
                }
                i.wanted = true;
                i.suspended = None;
                i.source = Source::None;
                i.failed = None;
                i.ended = None;
                i.wait_until = None;
                i.leaving = None;
                i.turn = 0;
                i.lighter = 0;
            }
            StageMode::Camera => {
                self.end_screen(None);
                self.inner.borrow_mut().ended = None;
                if self.env.camera_in_app() {
                    self.tunnel.start(StageMode::Camera);
                } else if let Some(why) = self.env.blocker() {
                    self.inner.borrow_mut().ended = Some(why);
                } else {
                    self.env.start_external_camera();
                }
            }
        }
        self.follow();
    }

    /// The basic view shows the phone's screen.
    pub fn is_basic(&self) -> bool {
        self.screen_tunnel_on()
    }

    /// "Try the no-adb mirror": the basic view, also where the full one works.
    pub fn start_basic(&self) {
        if self.screen_tunnel_on() || !self.env.tunnel_up() || !self.env.built_in() {
            return;
        }
        self.end_screen(None);
        self.inner.borrow_mut().by_hand = true;
        self.start(StageMode::Screen);
    }

    /// Stops what the page shows.
    pub fn stop(&self) {
        if matches!(self.phase(), Phase::Ended(_)) {
            let mut i = self.inner.borrow_mut();
            i.ended = None;
            i.closed = true;
        }
        match self.mode() {
            StageMode::Screen => self.stop_screen(),
            StageMode::Camera => self.stop_camera(),
        }
    }

    /// Stops `mode`, whether it is the one on show or not.
    pub fn stop_of(&self, mode: StageMode) {
        match mode {
            m if m == self.mode() => self.stop(),
            StageMode::Screen => self.stop_screen(),
            StageMode::Camera => self.stop_camera(),
        }
    }

    fn stop_camera(&self) {
        if self.camera_tunnel_on() {
            self.tunnel.stop();
        }
        if self.env.external_camera() != ExternalCamera::Off {
            self.env.stop_external_camera();
        }
        self.follow();
    }

    pub fn stop_screen(&self) {
        self.end_screen(None);
        self.follow();
    }

    /// Shows the other mode; a running stream moves along with it.
    pub fn set_mode(&self, mode: StageMode) {
        let old = self.mode();
        if old == mode {
            return;
        }
        let running = self.phase().is_running();
        self.set_mode_quietly(mode);
        if running && !self.phase().is_running() {
            return self.start(mode);
        }
        self.follow();
    }

    fn set_mode_quietly(&self, mode: StageMode) {
        let mut i = self.inner.borrow_mut();
        if i.mode != mode {
            i.mode = mode;
            i.turn = 0;
            i.ended = None;
        }
    }

    pub fn press(&self, c: Control) {
        let camera = self.mode() == StageMode::Camera;
        match c {
            Control::Stop => return self.stop(),
            Control::PopOut | Control::FullScreen | Control::GameMode => {
                let f = self.window.borrow().clone();
                if let Some(f) = f {
                    f(c);
                }
                return;
            }
            Control::Keyboard => {
                let mut i = self.inner.borrow_mut();
                i.keyboard = !i.keyboard;
                i.capture = false;
            }
            Control::Sound => {
                self.env.set_switch(MirrorSwitch::Sound, !self.env.switch(MirrorSwitch::Sound));
                self.apply_settings();
            }
            Control::StayAwake => {
                self.env.set_stay_awake(!self.env.stay_awake());
                self.apply_settings();
            }
            Control::External => {
                if camera {
                    self.tunnel.stop();
                    self.env.start_external_camera();
                } else {
                    self.end_screen(None);
                    self.inner.borrow_mut().wanted = true;
                    self.go_external(None);
                }
            }
            Control::Screenshot => {
                let picture = if camera || self.on(Source::Tunnel) { self.tunnel.snapshot() } else { self.session.snapshot() };
                match picture {
                    Some(t) => self.env.keep_picture(t, camera),
                    None => self.env.notice("There is no picture yet"),
                }
            }
            Control::Record => self.toggle_recording(),
            Control::Rotate if !camera && self.on(Source::Tunnel) => {
                let mut i = self.inner.borrow_mut();
                i.turn = (i.turn + 90) % 360;
            }
            c if camera || self.on(Source::Tunnel) => self.tunnel.press(c),
            c => self.press_direct(c),
        }
        self.follow();
    }

    fn press_direct(&self, c: Control) {
        let Some(k) = self.session.control() else { return };
        match c {
            Control::Back => {
                // Wakes the phone when its screen is off.
                k.send(ControlMessage::BackOrScreenOn(KeyAction::Down));
                k.send(ControlMessage::BackOrScreenOn(KeyAction::Up));
            }
            Control::Home => {
                k.tap_key(keycode::HOME, 0);
            }
            Control::Recents => {
                k.tap_key(keycode::APP_SWITCH, 0);
            }
            Control::VolumeUp => {
                k.tap_key(keycode::VOLUME_UP, 0);
            }
            Control::VolumeDown => {
                k.tap_key(keycode::VOLUME_DOWN, 0);
            }
            Control::Rotate => {
                k.send(ControlMessage::Rotate);
            }
            Control::ScreenOff => self.switch_panel(),
            _ => {}
        }
    }

    /// The panel goes dark, the phone stays unlocked and the picture goes on. A screen that was already
    /// off by command (before the view began) comes back on the same way.
    fn switch_panel(&self) {
        let off = self.panel.is_off();
        if !self.env.power_on_by_command(off) {
            self.panel.request(!off);
        }
    }

    /// Ctrl+Shift+K: every key goes to the phone, the page's own shortcuts too. Returns the new state.
    pub fn toggle_capture(&self) -> Option<bool> {
        if !self.takes_input() {
            return None;
        }
        let on = {
            let mut i = self.inner.borrow_mut();
            i.capture = !i.capture;
            if i.capture {
                i.keyboard = true;
            }
            i.capture
        };
        self.follow();
        Some(on)
    }

    pub fn toggle_stats(&self) {
        {
            let mut i = self.inner.borrow_mut();
            i.stats = !i.stats;
        }
        self.follow();
    }

    /// The panel of the phone, while the full view runs. False: not this view's business.
    pub fn toggle_screen_off(&self) -> bool {
        let direct = self.takes_input();
        if direct {
            self.press_direct(Control::ScreenOff);
            self.follow();
        }
        direct
    }

    /// "Turn Screen Off": how the panel really is while the full view runs, else what the next start does.
    pub fn screen_off(&self) -> bool {
        if self.takes_input() { self.panel.is_off() } else { self.env.starts_dark() }
    }

    /// It counts from the next start, and at once for a view that runs.
    pub fn set_screen_off(&self, off: bool) {
        self.env.set_starts_dark(off);
        if self.takes_input() && self.panel.is_off() != off {
            self.panel.request(off);
        }
        self.follow();
    }

    /// The step the route line offers. False: it is in the connection settings.
    pub fn improve_route(&self) -> bool {
        if self.on(Source::Direct) && self.session.better_route() {
            self.session.restart();
            return true;
        }
        // The full view takes over without a gap.
        let by_hand = self.env.direct().is_some() && std::mem::take(&mut self.inner.borrow_mut().by_hand);
        if self.inner.borrow_mut().failed.take().is_some() || by_hand {
            self.follow();
            return true;
        }
        false
    }

    pub fn edit_quality(&self, e: QualityEdit) {
        self.adapt.take();
        self.inner.borrow_mut().lighter = 0;
        self.env.edit_quality(e);
        self.follow();
        self.apply_settings();
    }

    /// Brings the running stream in line with the saved settings, once they stop changing.
    pub fn apply_settings(&self) {
        let gen = self.settle_gen.get() + 1;
        self.settle_gen.set(gen);
        let weak = self.me.clone();
        after(SETTLE, move || {
            let Some(c) = weak.upgrade().filter(|c| c.settle_gen.get() == gen) else { return };
            let (source, camera) = {
                let i = c.inner.borrow();
                (i.source, i.mode == StageMode::Camera)
            };
            if source == Source::Direct || c.inner.borrow().warming {
                let new = c.options();
                c.session.change(|o| {
                    o.source = new.source;
                    o.max_size = new.max_size;
                    o.max_fps = new.max_fps;
                    o.video_bit_rate = new.video_bit_rate;
                    o.video_codec = new.video_codec;
                    o.audio = new.audio;
                    o.stay_awake = new.stay_awake;
                });
            }
            if source == Source::Tunnel || camera {
                c.tunnel.apply_quality();
            }
        });
    }

    pub fn touch(&self, t: Touch) {
        if self.on(Source::Tunnel) {
            self.tunnel.touch(t);
        }
    }

    pub fn scroll(&self, s: Scroll) {
        if self.on(Source::Tunnel) {
            self.tunnel.scroll(s);
        }
    }

    pub fn key(&self, k: KeyInput) {
        if self.on(Source::Tunnel) {
            self.tunnel.key(k);
        }
    }

    pub fn zoom(&self, z: f64) {
        self.tunnel.zoom(z);
        self.follow();
    }

    pub fn lens(&self, i: usize) {
        self.tunnel.lens(i);
        self.follow();
    }

    // ---- Where it is shown ---------------------------------------------------------------------------

    pub fn set_popped_out(&self, on: bool) {
        self.inner.borrow_mut().popped_out = on;
        self.follow();
    }

    /// The view entered or left game mode.
    pub fn set_game(&self, on: bool) {
        self.inner.borrow_mut().game = on;
        // Also without a change of this: the card shows whether it goes on with a click.
        self.changed.emit();
    }

    pub fn set_full_screen(&self, on: bool) {
        let was = std::mem::replace(&mut self.inner.borrow_mut().full_screen, on);
        if was != on {
            self.follow();
        }
    }

    /// Whether the user can see the phone. It stays beside every page; only a hidden window hides it.
    pub fn set_shown(&self, shown: bool) {
        let gen = {
            let mut i = self.inner.borrow_mut();
            if i.shown == shown {
                return;
            }
            i.shown = shown;
            i.leave_gen += 1;
            i.leave_gen
        };
        if !shown {
            let weak = self.me.clone();
            return after(LEAVE_GRACE, move || {
                if let Some(c) = weak.upgrade().filter(|c| c.inner.borrow().leave_gen == gen) {
                    c.unseen();
                }
            });
        }
        self.tunnel.set_paused(false);
        let resume = {
            let mut i = self.inner.borrow_mut();
            let since = i.suspended.take();
            if since.is_some_and(|t| t.elapsed() > STALE) {
                i.held = None;
            }
            since.is_some()
        };
        if resume {
            let mut i = self.inner.borrow_mut();
            i.source = Source::None;
            i.failed = None;
            // The phone may be a moment late.
            i.wait_until = Some(Instant::now() + LOST_GRACE);
        }
        self.follow();
    }

    /// The Mirror page was opened to see the phone.
    pub fn opened(&self) {
        let ready = self.phase() == Phase::Idle && self.mode() == StageMode::Screen && !self.env.prefers_external();
        if ready && self.env.switch(MirrorSwitch::StartOnOpen) {
            self.start(StageMode::Screen);
        }
    }

    /// There is something to show in the pane: a picture, one on its way (also behind a hidden
    /// window), or why there is none.
    pub fn wants_pane(&self) -> bool {
        self.inner.borrow().suspended.is_some()
            || matches!(self.phase(), Phase::Starting | Phase::Live | Phase::Reconnecting | Phase::Ended(_))
    }

    /// It goes on although nobody sees it: for a recording, also one that is about to begin, or for the
    /// app that uses the phone as its webcam.
    fn works_unseen(&self) -> bool {
        let wish = self.record_first.get() || self.record_on.get() || self.take_busy.get();
        wish || self.recording().is_some() || self.tunnel.recording_soon() || self.tunnel.feeds_webcam()
    }

    /// Nobody can see it: no work for nothing.
    fn unseen(&self) {
        let (source, gen) = {
            let mut i = self.inner.borrow_mut();
            // An earlier look at this no longer counts.
            i.leave_gen += 1;
            (i.source, i.leave_gen)
        };
        let works = self.works_unseen();
        if source == Source::None && !works {
            // It waits for the phone: from now on for the window too, or it would start unseen.
            let mut i = self.inner.borrow_mut();
            if i.wanted && i.suspended.is_none() {
                i.suspended = Some(Instant::now());
            }
        }
        if source == Source::Direct && !works {
            let held = self.session.snapshot().map(|t| t.upcast());
            {
                let mut i = self.inner.borrow_mut();
                i.held = held;
                i.source = Source::None;
                i.suspended = Some(Instant::now());
            }
            drop(self.session.stop());
        }
        let streams = self.tunnel.phase() != TunnelPhase::Off;
        if streams {
            // A recording that waits for the first picture needs one.
            self.tunnel.set_paused(!self.record_first.get());
        }
        if works || streams {
            let weak = self.me.clone();
            after(TRAY_LIMIT, move || {
                if let Some(c) = weak.upgrade().filter(|c| c.inner.borrow().leave_gen == gen) {
                    c.still_unseen();
                }
            });
        }
        self.follow();
    }

    /// Hidden for a while now: what only waited for the window to come back ends.
    fn still_unseen(&self) {
        // The picture it was to begin with never came.
        self.record_first.set(false);
        if self.works_unseen() || self.tunnel.phase() == TunnelPhase::Off {
            return self.unseen();
        }
        self.tunnel.stop();
        self.end_screen(None);
        self.follow();
    }

    // ---- Following -------------------------------------------------------------------------------------

    fn on(&self, s: Source) -> bool {
        self.inner.borrow().source == s
    }

    fn camera_tunnel_on(&self) -> bool {
        self.tunnel.phase() != TunnelPhase::Off && self.tunnel.mode() == Some(StageMode::Camera)
    }

    fn screen_tunnel_on(&self) -> bool {
        self.tunnel.phase() != TunnelPhase::Off && self.tunnel.mode() == Some(StageMode::Screen)
    }

    /// Takes the next step and tells the page. Safe to call at any time.
    pub fn follow(&self) {
        if self.busy.replace(true) {
            return self.again.set(true);
        }
        // A step may cause the next one; they are few.
        for _ in 0..12 {
            self.again.set(false);
            self.steer();
            if !self.again.get() {
                break;
            }
        }
        self.busy.set(false);
        self.begin_first();
        self.watch_take();
        self.tick();
        self.changed.emit();
    }

    fn wake(&self, delay: Duration) {
        let weak = self.me.clone();
        after(delay + Duration::from_millis(5), move || {
            if let Some(c) = weak.upgrade() {
                c.follow();
            }
        });
    }

    fn steer(&self) {
        self.follow_phone();
        let (wanted, source) = {
            let i = self.inner.borrow();
            (i.wanted && i.suspended.is_none(), i.source)
        };
        if !wanted {
            return;
        }
        match source {
            Source::None => self.pick(),
            Source::Direct => self.steer_direct(),
            Source::Tunnel => self.steer_tunnel(),
            Source::External => {
                let running = self.env.external_running();
                let (seen, until) = {
                    let mut i = self.inner.borrow_mut();
                    i.external_seen |= running;
                    (i.external_seen, i.wait_until)
                };
                if running || (!seen && until.is_some_and(|t| Instant::now() < t)) {
                    return;
                }
                let why = self.env.external_error(false);
                self.finish(why.or_else(|| (!seen).then(|| "The window did not open.".to_owned())));
            }
        }
    }

    fn follow_phone(&self) {
        let Some((key, _)) = self.env.phone() else { return };
        let other = {
            let mut i = self.inner.borrow_mut();
            let old = i.phone.replace(key.clone());
            if i.leaving.as_ref().is_some_and(|l| *l != key) {
                i.leaving = None;
            }
            old.is_some_and(|o| o != key)
        };
        if !other {
            return;
        }
        // That was meant for the phone before.
        self.record_first.set(false);
        let (wanted, source) = {
            let mut i = self.inner.borrow_mut();
            i.failed = None;
            i.by_hand = false;
            i.ended = None;
            i.held = None;
            // Hidden, nothing starts: the new phone's view waits until somebody can see it.
            i.suspended = (!i.shown && i.wanted).then(Instant::now);
            i.turn = 0;
            (i.wanted, i.source)
        };
        if !wanted {
            return;
        }
        // The view follows the user to the other phone.
        if self.session.state().is_active() {
            drop(self.session.stop());
        }
        if source == Source::Tunnel && self.screen_tunnel_on() {
            self.tunnel.stop();
        }
        let mut i = self.inner.borrow_mut();
        i.source = Source::None;
        i.warming = false;
        i.wait_until = Some(Instant::now() + WAIT);
    }

    fn direct_ok(&self) -> bool {
        let route = self.env.direct();
        let (by_hand, failed_here) = {
            let i = self.inner.borrow();
            (i.by_hand, i.failed.as_ref().is_some_and(|(_, r)| *r == route))
        };
        route.is_some() && !by_hand && !failed_here && self.env.built_in() && self.env.blocker().is_none()
    }

    /// Nothing carries the picture yet, or any more.
    fn pick(&self) {
        let (leaving, until, failed, by_hand) = {
            let i = self.inner.borrow();
            (i.leaving.is_some(), i.wait_until, i.failed.clone(), i.by_hand)
        };
        if !leaving {
            if !by_hand && self.env.prefers_external() && self.env.blocker().is_none() {
                return self.go_external(None);
            }
            if self.direct_ok() {
                return self.go_direct();
            }
            if self.env.tunnel_up() && self.env.built_in() {
                return self.go_tunnel();
            }
            if !self.env.built_in() && self.env.blocker().is_none() {
                return self.go_external(Some("This build has no video decoder.".into()));
            }
        }
        if self.env.paused_on_phone() {
            // For as long as the user leaves it so; the phone tells when it is over.
            self.inner.borrow_mut().paused = true;
            return;
        }
        let until = {
            let mut i = self.inner.borrow_mut();
            if std::mem::take(&mut i.paused) {
                i.wait_until = Some(Instant::now() + WAIT);
                i.wait_until
            } else {
                until
            }
        };
        if let Some(left) = until.map(|t| t.saturating_duration_since(Instant::now())).filter(|d| !d.is_zero()) {
            return self.wake(left);
        }
        let why = failed.map(|f| f.0);
        self.finish(Some(why.or_else(|| self.env.blocker()).unwrap_or_else(|| "The phone is not connected.".into())));
    }

    fn go_direct(&self) {
        {
            let mut i = self.inner.borrow_mut();
            i.source = Source::Direct;
            i.wait_until = None;
            i.lost_since = None;
            i.failed = None;
        }
        self.session.start(self.options());
    }

    fn go_tunnel(&self) {
        // Only the picture of this mirror: an earlier one's is not what the phone shows.
        let held = if self.on(Source::Direct) { self.session.snapshot() } else { None };
        {
            let mut i = self.inner.borrow_mut();
            i.source = Source::Tunnel;
            i.warming = false;
            i.wait_until = None;
            i.lost_since = None;
            if let Some(t) = held {
                i.held = Some(t.upcast());
            }
        }
        if self.session.state().is_active() {
            drop(self.session.stop());
        }
        self.tunnel.start(StageMode::Screen);
    }

    fn go_external(&self, why: Option<String>) {
        {
            let mut i = self.inner.borrow_mut();
            i.source = Source::External;
            i.external_why = why;
            i.external_seen = false;
            i.held = None;
            i.wait_until = Some(Instant::now() + WAIT);
        }
        self.wake(WAIT);
        self.env.start_external();
        self.again.set(true);
    }

    fn steer_direct(&self) {
        match self.session.state() {
            State::Live => {
                let mut i = self.inner.borrow_mut();
                i.held = None;
                i.lost_since = None;
            }
            State::Reconnecting(cause) => {
                let since = {
                    let mut i = self.inner.borrow_mut();
                    *i.lost_since.get_or_insert_with(Instant::now)
                };
                let other = cause == Cause::Lost && self.env.direct().is_none() && self.env.tunnel_up() && self.env.built_in();
                if other {
                    match LOST_GRACE.checked_sub(since.elapsed()).filter(|d| !d.is_zero()) {
                        Some(left) => self.wake(left),
                        None => self.go_tunnel(),
                    }
                }
            }
            State::Ended(e) => self.direct_ended(&e),
            State::Starting | State::Idle => {}
        }
    }

    fn direct_ended(&self, e: &Ended) {
        match e {
            // Not by this controller: the app is quitting.
            Ended::Stopped => self.finish(None),
            Ended::PhoneChanged => {
                let mut i = self.inner.borrow_mut();
                i.leaving = i.phone.clone();
                i.source = Source::None;
                i.held = None;
                i.wait_until = Some(Instant::now() + WAIT);
                drop(i);
                self.again.set(true);
            }
            Ended::UseScrcpyWindow(why) => self.go_external(Some(why.clone())),
            Ended::Disconnected | Ended::Failed(_) => {
                let route = self.env.direct();
                let mut i = self.inner.borrow_mut();
                i.failed = Some((e.message(), route));
                i.source = Source::None;
                drop(i);
                self.again.set(true);
            }
        }
    }

    fn steer_tunnel(&self) {
        let warming = self.inner.borrow().warming;
        // A better way to the phone waits for the end of a recording, which it would cut.
        let records = self.tunnel.recording().is_some() || self.tunnel.recording_soon();
        if warming {
            match self.session.state() {
                State::Live if !records => {
                    self.inner.borrow_mut().source = Source::Direct;
                    self.inner.borrow_mut().warming = false;
                    if self.screen_tunnel_on() {
                        self.tunnel.stop();
                    }
                    return self.steer_direct();
                }
                State::Ended(e) => {
                    let route = self.env.direct();
                    let mut i = self.inner.borrow_mut();
                    i.warming = false;
                    i.failed = Some((e.message(), route));
                }
                _ => {}
            }
        } else if self.direct_ok() && !self.env.prefers_external() && !records {
            self.inner.borrow_mut().warming = true;
            self.session.start(self.options());
            return self.again.set(true);
        }
        if self.tunnel.has_picture() {
            self.inner.borrow_mut().held = None;
        }
        if self.screen_tunnel_on() {
            let mut i = self.inner.borrow_mut();
            if self.tunnel.phase() == TunnelPhase::Lost {
                i.lost_since.get_or_insert_with(Instant::now);
            } else {
                i.lost_since = None;
            }
            return;
        }
        // It ended.
        if self.inner.borrow().warming {
            let mut i = self.inner.borrow_mut();
            i.warming = false;
            i.source = Source::Direct;
            return;
        }
        let waited = self.inner.borrow().lost_since.is_some();
        if (!waited || self.env.paused_on_phone()) && !self.env.tunnel_up() {
            // The link itself went (a phone switch, a restart of the client): it may be back soon.
            let mut i = self.inner.borrow_mut();
            i.source = Source::None;
            i.wait_until = Some(Instant::now() + WAIT);
            drop(i);
            return self.again.set(true);
        }
        self.finish(self.tunnel.ended());
    }

    /// The screen's session is over by itself.
    fn finish(&self, why: Option<String>) {
        self.end_screen(why);
    }

    fn end_screen(&self, why: Option<String>) {
        let (was, source) = {
            let mut i = self.inner.borrow_mut();
            let was = std::mem::replace(&mut i.wanted, false);
            let source = std::mem::take(&mut i.source);
            i.warming = false;
            i.held = None;
            i.suspended = None;
            i.wait_until = None;
            i.lost_since = None;
            i.capture = false;
            i.external_why = None;
            i.by_hand = false;
            i.turn = 0;
            if was {
                i.ended = why.filter(|w| !w.is_empty());
            }
            (was, source)
        };
        if !was {
            return;
        }
        // The file ends with the picture.
        self.stop_take();
        if self.session.state().is_active() {
            drop(self.session.stop());
        }
        if source == Source::Tunnel && self.screen_tunnel_on() {
            self.tunnel.stop();
        }
        if source == Source::External && self.env.external_running() {
            self.env.stop_external();
        }
    }

    /// Numbers and clocks once a second while there is something to count.
    fn tick(&self) {
        let running = |c: &Controller| {
            (c.inner.borrow().shown && (c.phase() == Phase::Live || c.recording().is_some())) || c.take.borrow().is_some()
        };
        if !running(self) || self.ticking.replace(true) {
            return;
        }
        let weak = self.me.clone();
        glib::spawn_future_local(async move {
            loop {
                glib::timeout_future(Duration::from_secs(1)).await;
                let Some(c) = weak.upgrade() else { return };
                if !running(&c) {
                    return c.ticking.set(false);
                }
                c.watch_link();
                c.watch_take();
                c.changed.emit();
            }
        });
    }

    /// The options of the full view: the user's, or lighter ones when pictures kept coming late.
    fn options(&self) -> SessionOptions {
        lighter(self.env.options(), self.inner.borrow().lighter)
    }

    /// Once a second: a link that can't carry the chosen picture gets a smaller one, and the chosen one
    /// again after a long good spell. A recording is not cut for it.
    fn watch_link(&self) {
        if !self.on(Source::Direct) || self.session.state() != State::Live {
            return;
        }
        let late = self.session.take_lateness();
        if self.take.borrow().is_some() {
            return;
        }
        let (chosen, level) = (self.env.options(), self.inner.borrow().lighter);
        let now = lighter(chosen.clone(), level);
        // A step that changes nothing (the picture is small already) is skipped.
        let differs = |l: &u8| lighter(chosen.clone(), *l) != now;
        let down = (level + 1..=LIGHTEST).find(differs);
        let next = match self.adapt.borrow_mut().tick(Instant::now(), late, down.is_some()) {
            Some(Step::Down) => down,
            Some(Step::Up) => (0..level).rev().find(differs),
            None => None,
        };
        if let Some(l) = next {
            self.inner.borrow_mut().lighter = l;
            self.apply_settings();
        }
    }

    // ---- Recording --------------------------------------------------------------------------------------

    pub fn recording(&self) -> Option<Recording> {
        if self.mode() == StageMode::Camera {
            return self.env.camera_recording();
        }
        if let Some(t) = &*self.take.borrow() {
            let bytes = std::fs::metadata(&t.path).map(|m| m.len()).unwrap_or(0);
            return Some(Recording { seconds: t.started.elapsed().as_secs_f64(), bytes });
        }
        self.screen_tunnel_on().then(|| self.tunnel.recording()).flatten()
    }

    pub fn toggle_recording(&self) {
        if self.mode() == StageMode::Camera {
            self.env.toggle_camera_recording();
        } else if self.record_on.replace(false) {
            // Between two files.
        } else if self.take.borrow().is_some() {
            self.stop_take();
        } else if self.on(Source::Tunnel) {
            self.tunnel.toggle_recording();
        } else {
            self.start_take();
        }
    }

    /// The phone's screen is being recorded (or between two files of one recording).
    pub fn records_screen(&self) -> bool {
        self.mode() == StageMode::Screen && (self.record_on.get() || self.recording().is_some())
    }

    /// Records the phone's screen, opened first where it does not run; or ends that. For the places outside the
    /// page. `Err`: why it can't be recorded now.
    pub fn toggle_screen_recording(&self) -> Result<(), String> {
        if self.record_first.replace(false) {
            // Taken back before the first picture.
            return Ok(());
        }
        if self.records_screen() {
            self.toggle_recording();
            return Ok(());
        }
        if self.take_busy.get() || self.tunnel.recording_soon() {
            return Err("The last recording is just being saved. Try again in a moment.".into());
        }
        if self.env.external_running() || (!self.screen_running() && self.env.prefers_external() && self.env.blocker().is_none()) {
            return Err("The separate window can't record. Conduit's own can.".into());
        }
        if self.mode() == StageMode::Camera && self.recording().is_some() {
            return Err("The camera is being recorded. Stop that first.".into());
        }
        if !self.screen_running() && !self.direct_ok() && !(self.env.tunnel_up() && self.env.built_in()) {
            return Err(self.env.blocker().unwrap_or_else(|| "The phone is not connected.".into()));
        }
        self.start(StageMode::Screen);
        self.record_first.set(true);
        if self.inner.borrow().shown {
            // It may run already: then nothing else looks at the wish.
            self.follow();
        } else {
            self.unseen();
        }
        Ok(())
    }

    /// The first picture of a screen that was opened to be recorded.
    fn begin_first(&self) {
        if !self.record_first.get() {
            return;
        }
        let failed = matches!(self.phase(), Phase::Ended(_) | Phase::Elsewhere(_));
        if !self.screen_running() || failed {
            self.record_first.set(false);
        } else if self.phase() == Phase::Live && !self.take_busy.get() {
            self.record_first.set(false);
            if self.recording().is_none() {
                self.toggle_recording();
            }
            if !self.inner.borrow().shown && self.tunnel.phase() != TunnelPhase::Off {
                self.tunnel.set_paused(true);
            }
        }
    }

    fn start_take(&self) {
        if self.session.recording_format().is_none() || !self.takes_input() || self.take_busy.get() {
            return;
        }
        if self.session.take_sound_back() {
            // `watch_take` begins the file when the picture is back, with its sound.
            self.record_on.set(true);
            return;
        }
        self.take_busy.set(true);
        let (dir, format) = self.env.recording_place();
        let me = self.me.clone();
        let session = Rc::clone(&self.session);
        glib::spawn_future_local(async move {
            let Some((codec, sound)) = session.recording_format_with_sound().await else {
                if let Some(c) = me.upgrade() {
                    c.take_busy.set(false);
                    c.follow();
                }
                return;
            };
            let opened = gio::spawn_blocking(move || {
                let path = pick_named(&dir, format, false)?;
                Recorder::start(&path, Spec { format, codec, sound }).map(|r| (path, r))
            })
            .await
            .unwrap_or_else(|_| Err("The recording could not start.".into()));
            let Some(c) = me.upgrade() else { return };
            c.take_busy.set(false);
            match opened {
                Ok((path, r)) => {
                    let recorder = Arc::new(r);
                    let take = Take { path, format, codec, sound, started: Instant::now(), recorder: Arc::clone(&recorder) };
                    *c.take.borrow_mut() = Some(take);
                    if c.on(Source::Direct) && c.session.state().is_active() {
                        c.session.set_recorder(Some(recorder));
                    } else {
                        c.stop_take();
                    }
                }
                Err(why) => c.env.notice(&why),
            }
            c.follow();
        });
    }

    /// What still records or is being written, for the app's last moments: the caller calls
    /// [`Recorder::finish`], which writes the index an MP4 can't be played without.
    pub fn recording_for_quit(&self) -> Option<Arc<Recorder>> {
        let running = self.take.borrow_mut().take().map(|t| t.recorder);
        if running.is_some() {
            self.session.set_recorder(None);
        }
        running.or_else(|| self.finishing.borrow().upgrade())
    }

    /// Finishes the file and says where it is.
    fn stop_take(&self) {
        let Some(t) = self.take.borrow_mut().take() else { return };
        self.finishing.replace(Arc::downgrade(&t.recorder));
        self.session.set_recorder(None);
        self.take_busy.set(true);
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            let path = t.path.clone();
            let done = gio::spawn_blocking(move || {
                t.recorder.finish();
                let check = check_file(&t.path, t.format);
                if check == RecordingCheck::Empty {
                    let _ = std::fs::remove_file(&t.path);
                }
                check
            })
            .await;
            let Some(c) = me.upgrade() else { return };
            c.take_busy.set(false);
            c.env.notice(&saved_line(&path, done.unwrap_or(RecordingCheck::Missing)));
            // It only went on for the recording.
            let shown = c.inner.borrow().shown;
            if shown {
                c.follow();
            } else {
                c.unseen();
            }
        });
    }

    /// A recording ends with its stream. One file holds one codec and one kind of sound: when the
    /// stream goes on with another, the recording goes on in a new file.
    fn watch_take(&self) {
        let over = !self.on(Source::Direct) || !self.session.state().is_active();
        if over {
            self.record_on.set(false);
        }
        let changed = {
            let take = self.take.borrow();
            let Some(t) = &*take else {
                drop(take);
                if self.record_on.get() && !self.take_busy.get() && self.session.state() == State::Live {
                    self.record_on.set(false);
                    self.start_take();
                }
                return;
            };
            self.session.recording_format().is_some_and(|(codec, sound)| {
                codec != t.codec || (t.sound.is_some() && sound.is_some() && sound != t.sound)
            })
        };
        if over || changed {
            self.record_on.set(changed && !over);
            self.stop_take();
        }
    }

    // ---- What the page shows ------------------------------------------------------------------------------

    pub fn picture(&self) -> Option<gdk::Paintable> {
        if self.mode() == StageMode::Camera {
            return self.camera_tunnel_on().then(|| self.tunnel.picture()).flatten();
        }
        let (source, held) = {
            let i = self.inner.borrow();
            (i.source, i.held.clone())
        };
        match source {
            Source::Direct => held.or_else(|| self.session.format().and_then(|_| self.session.paintable())),
            Source::Tunnel => self.tunnel.picture().or(held),
            Source::None | Source::External => held,
        }
    }

    pub fn phase(&self) -> Phase {
        let phase = match self.mode() {
            StageMode::Screen => self.screen_phase(),
            StageMode::Camera => self.camera_phase(),
        };
        match phase {
            // The user has read why.
            Phase::Ended(_) if self.inner.borrow().closed => self.rest(),
            p => p,
        }
    }

    /// The phase of `mode`, whether it is the one on show or not: the page has a card for each.
    pub fn phase_of(&self, mode: StageMode) -> Phase {
        if mode == self.mode() {
            return self.phase();
        }
        let phase = match mode {
            StageMode::Screen => self.screen_phase(),
            StageMode::Camera => self.camera_phase(),
        };
        // Why something ended belongs to the mode on show.
        if matches!(phase, Phase::Ended(_)) { self.ready() } else { phase }
    }

    fn rest(&self) -> Phase {
        match &self.inner.borrow().ended {
            Some(why) => Phase::Ended(why.clone()),
            None => self.ready(),
        }
    }

    fn ready(&self) -> Phase {
        if self.env.direct().is_some() || self.env.tunnel_up() { Phase::Idle } else { Phase::NoPhone }
    }

    fn tunnel_phase(&self, has_picture: bool) -> Phase {
        match self.tunnel.phase() {
            TunnelPhase::Live if self.tunnel.has_picture() => Phase::Live,
            TunnelPhase::Lost => Phase::Reconnecting,
            _ if has_picture => Phase::Reconnecting,
            _ => Phase::Starting,
        }
    }

    fn screen_phase(&self) -> Phase {
        let (wanted, source, held) = {
            let i = self.inner.borrow();
            (i.wanted, i.source, i.held.is_some())
        };
        if !wanted {
            return self.rest();
        }
        let trying = if held { Phase::Reconnecting } else { Phase::Starting };
        match source {
            Source::None => trying,
            Source::Direct => match self.session.state() {
                State::Live => Phase::Live,
                State::Reconnecting(_) => Phase::Reconnecting,
                _ => trying,
            },
            Source::Tunnel => self.tunnel_phase(held || self.tunnel.has_picture()),
            Source::External => {
                let i = self.inner.borrow();
                if !i.external_seen {
                    return Phase::Starting;
                }
                let why = i.external_why.as_ref().map(|w| format!("{w} ")).unwrap_or_default();
                Phase::Elsewhere(format!("{why}The phone is open in a separate window."))
            }
        }
    }

    fn camera_phase(&self) -> Phase {
        if self.camera_tunnel_on() {
            return self.tunnel_phase(self.tunnel.has_picture());
        }
        match self.env.external_camera() {
            ExternalCamera::On(what) => return Phase::Elsewhere(what),
            ExternalCamera::Busy => return Phase::Starting,
            ExternalCamera::Off => {}
        }
        if self.inner.borrow().ended.is_none() && self.tunnel.mode() == Some(StageMode::Camera) {
            if let Some(why) = self.tunnel.ended() {
                return Phase::Ended(why);
            }
        }
        match self.env.external_error(true).filter(|_| self.inner.borrow().ended.is_none()) {
            Some(why) => Phase::Ended(why),
            None => self.rest(),
        }
    }

    fn note(&self, phase: &Phase) -> Option<String> {
        let waits = matches!(phase, Phase::Starting | Phase::Reconnecting | Phase::NoPhone);
        if waits && !self.on(Source::Direct) && self.env.paused_on_phone() {
            return Some(PAUSED.into());
        }
        if !matches!(phase, Phase::Starting | Phase::Reconnecting) {
            return None;
        }
        let i = self.inner.borrow();
        if i.mode == StageMode::Screen && i.source == Source::None && i.wait_until.is_some() && i.suspended.is_none() {
            return Some("Waiting for the phone".into());
        }
        if i.source == Source::Tunnel || i.mode == StageMode::Camera {
            return self.tunnel.note();
        }
        None
    }

    fn route(&self) -> Option<Route> {
        self.way().map(|r| r.over(self.env.air()))
    }

    fn way(&self) -> Option<Route> {
        let (source, mode, failed, by_hand) = {
            let i = self.inner.borrow();
            (i.source, i.mode, i.failed.clone(), i.by_hand)
        };
        let full = |r: StreamRoute| match r {
            StreamRoute::Usb => Route::usb(),
            _ => Route::wifi(),
        };
        if mode == StageMode::Camera {
            // The camera has the same controls over either; only the way differs.
            return self.env.direct().filter(|r| *r == StreamRoute::Usb).map(full).or_else(|| self.env.tunnel_up().then(Route::wifi));
        }
        let basic = || {
            let mut r = Route::companion();
            if let Some((why, _)) = failed.as_ref().filter(|f| f.1 == self.env.direct() && f.1.is_some()) {
                r.limit = Some(format!("Basic view, because the full one did not start: {why}"));
                r.step = Some("Try the full view again".into());
            } else if source == Source::Tunnel {
                if let Some(why) = self.tunnel.blocked(Control::Back) {
                    r.limit = Some(format!("Basic view, up to 60 fps, no sound. {why}"));
                }
                if by_hand && self.env.direct().is_some() {
                    r.step = Some("Use the full view".into());
                }
            }
            r
        };
        match source {
            Source::Direct => {
                let mut r = self.session.route().or_else(|| self.env.direct()).map(full)?;
                if self.session.better_route() {
                    r.limit = Some("The cable is plugged in and faster.".into());
                    r.step = Some("Use the cable".into());
                }
                Some(r)
            }
            Source::Tunnel => Some(basic()),
            Source::External => self.env.direct().map(full),
            Source::None if self.direct_ok() => self.env.direct().map(full),
            Source::None => self.env.tunnel_up().then(basic),
        }
    }

    fn stats(&self) -> Stats {
        if self.mode() == StageMode::Camera || self.on(Source::Tunnel) {
            return self.tunnel.stats();
        }
        let s = self.session.stats();
        // The first second has no rate yet.
        super::env::measured(&s.video, s.live_for.is_some_and(|t| t >= Duration::from_millis(1500)))
    }

    /// The screen's numbers, for its card; the camera's card has none.
    pub fn screen_reading(&self) -> Option<Reading> {
        (self.mode() == StageMode::Screen).then(|| self.reading()).flatten()
    }

    /// For the line of numbers over the picture.
    pub fn reading(&self) -> Option<Reading> {
        if self.phase() != Phase::Live {
            None
        } else if self.mode() == StageMode::Camera || self.on(Source::Tunnel) {
            let s = self.tunnel.stats();
            Some(Reading { fps: s.fps, mbps: s.mbps, delay_ms: None, route: Some(self.tunnel.way()) })
        } else {
            Reading::of(&self.session)
        }
    }

    fn caps(&self) -> Capabilities {
        let mut caps = Capabilities::default();
        let (mode, source) = {
            let i = self.inner.borrow();
            (i.mode, i.source)
        };
        if mode == StageMode::Camera || source == Source::Tunnel {
            for c in Control::ALL {
                if let Some(why) = self.tunnel.blocked(c) {
                    caps = caps.block(c, &why);
                }
            }
        } else if self.session.sound_unavailable() && self.env.switch(MirrorSwitch::Sound) {
            caps = caps.block(Control::Sound, "The sound of this phone can't be played here");
        }
        if let Some(why) = self.env.blocker() {
            caps = caps.block(Control::External, &why);
        }
        if self.take_busy.get() {
            caps = caps.block(Control::Record, "One moment");
        } else if self.take.borrow().is_some() {
            caps = caps.block(Control::Sound, "Not while recording");
        }
        caps
    }

    /// Everything the stage shows, as it is now.
    pub fn model(&self) -> StageModel {
        let phase = self.phase();
        let basic = self.on(Source::Tunnel);
        let i = self.inner.borrow();
        let mut m = StageModel {
            mode: i.mode,
            toggles: Toggles {
                screen_off: self.panel.is_off(),
                keyboard: i.keyboard && (!basic || self.tunnel.blocked(Control::Keyboard).is_none()),
                popped_out: i.popped_out,
                full_screen: i.full_screen,
                game: i.game,
                torch: self.tunnel.torch(),
                sound: self.env.switch(MirrorSwitch::Sound) && !basic,
                stay_awake: self.env.stay_awake(),
                stats: i.stats,
                capture: i.capture,
            },
            turn: if i.mode == StageMode::Camera { self.tunnel.turn() } else { i.turn },
            camera: self.tunnel.camera(),
            ..StageModel::default()
        };
        drop(i);
        m.note = self.note(&phase);
        m.phone = self.env.phone().map(|p| p.1);
        m.route = self.route();
        if phase == Phase::Live {
            m.stats = self.stats();
        }
        m.recording = self.recording();
        m.caps = self.caps();
        m.phase = phase;
        m.flexible = self.on(Source::Direct) && self.session.is_flexible();
        self.env.decorate(&mut m);
        if self.on(Source::Direct) && self.inner.borrow().lighter > 0 {
            let o = self.options();
            let size = o.max_size.map(|s| format!("{s} px")).unwrap_or_default();
            let fps = o.max_fps.map(|f| format!(", up to {f} fps")).unwrap_or_default();
            m.quality.note = Some(format!("Pictures came late over this connection, so it runs at {size}{fps} for now."));
        }
        m
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
