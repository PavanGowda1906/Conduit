//! One embedded phone display: engine session, decoder and sound, and what happens when the link goes.
//!
//! ```text
//! engine threads: MirrorSink (Feed) -> video::Input / Speaker      (never waits for the main loop)
//! main thread:    Session: state, retries, observers               (Feed reports through a channel)
//! ```
//!
//! Every start of the engine is an [`Attempt`] with its own number. Leaving one cuts its [`Feed`] at
//! once (nothing of it can reach the screen or the speakers any more) and leaves a [`Cleanup`]
//! behind, which resolves when the engine has taken everything off the phone. The next attempt waits
//! for it, so two servers never fight over the phone's settings.

use super::host::{Host, Route, Speaker, SpeakerFactory, View};
use crate::features::phone_sound::SoundUse;
use crate::scrcpy_ui::{Listeners, StreamRoute};
use crate::video;
use crate::wireless_video::policy::LinkMonitor;
use crate::wireless_video::recorder::{Recorder, Sound as RecordedSound, Unit};
use conduit_adb::Serial;
use conduit_mirror::keys::Lights;
use conduit_mirror::{
    AudioChoice, AudioCodec, AudioPacket, EndReason, MirrorControl, MirrorError, MirrorSession, MirrorSink, MirrorStats,
    ServerInstall, SessionOptions, VideoCodec, VideoPacket, VideoSize, VideoSource, VirtualDisplayInfo,
};
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::video::lock;

/// A phone without an encoder for compressed sound was here. Uncompressed sound works with every phone, so
/// nobody needs to find that out twice.
static RAW_SOUND: AtomicBool = AtomicBool::new(false);

/// Milliseconds before each new try after a lost connection; then it is over.
const RETRY_DELAYS: [u64; 5] = if cfg!(test) { [10, 20, 20, 20, 20] } else { [300, 600, 1200, 2500, 4000] };
/// How long to wait for any route (a cable, the bridge) after the connection was lost.
const ROUTE_WAIT: Duration = Duration::from_millis(if cfg!(test) { 1_500 } else { 25_000 });
/// A picture that stayed up this long makes the next loss a new one, with all its retries.
const STABLE: Duration = Duration::from_secs(10);
/// The phone's screen always has a picture; without one something is wrong.
const FIRST_PICTURE: Duration = Duration::from_secs(12);
/// An empty virtual display may send nothing until an app opens on it.
const EMPTY_DISPLAY: Duration = Duration::from_secs(3);
/// Longest wait for the previous session to leave the phone before the next one starts.
const CLEANUP_WAIT: Duration = Duration::from_secs(5);
/// Longest wait of [`Session::stop`].
const STOP_WAIT: Duration = Duration::from_secs(8);
/// PC Mode closes its desktop before the display goes; after a phone switch it gets this long.
const OWNER_GRACE: Duration = Duration::from_secs(4);
/// The last picture stays this long after the end, so the view can fade out.
const PICTURE_LINGERS: Duration = Duration::from_millis(700);
/// Sizes the server takes for a virtual display.
const DISPLAY_SIDE: std::ops::RangeInclusive<u32> = 320..=7680;

/// Why the last picture is on hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The quality or the route was changed on purpose.
    Restart,
    /// The connection broke.
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    /// Never started.
    #[default]
    Idle,
    Starting,
    Live,
    /// The last picture stays up meanwhile.
    Reconnecting(Cause),
    Ended(Ended),
}

impl State {
    /// Something runs or is being started.
    pub fn is_active(&self) -> bool {
        matches!(self, State::Starting | State::Live | State::Reconnecting(_))
    }

    /// For logs: never the texts, which may quote the phone.
    fn name(&self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Starting => "starting",
            State::Live => "live",
            State::Reconnecting(Cause::Restart) => "restarting",
            State::Reconnecting(Cause::Lost) => "reconnecting",
            State::Ended(e) => match e {
                Ended::Stopped => "stopped",
                Ended::PhoneChanged => "ended: phone changed",
                Ended::Disconnected => "ended: disconnected",
                Ended::UseScrcpyWindow(_) => "ended: not usable here",
                Ended::Failed(_) => "ended: failed",
            },
        }
    }
}

/// Why there is no picture any more. [`Ended::message`] is ready to show, not to log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// [`Session::stop`].
    Stopped,
    /// Another phone became the active one.
    PhoneChanged,
    /// The phone went away and did not come back in time.
    Disconnected,
    /// The built-in viewer can't be used on this computer (an unknown scrcpy version, no server
    /// file, no decoder), but the external scrcpy window may work.
    UseScrcpyWindow(String),
    Failed(String),
}

impl Ended {
    pub fn message(&self) -> String {
        match self {
            Ended::Stopped => "Stopped.".into(),
            Ended::PhoneChanged => "Conduit switched to another phone.".into(),
            Ended::Disconnected => "The connection to the phone was lost.".into(),
            Ended::UseScrcpyWindow(why) | Ended::Failed(why) => why.clone(),
        }
    }

    pub fn use_scrcpy_window(&self) -> bool {
        matches!(self, Ended::UseScrcpyWindow(_))
    }
}

/// What [`Session::set_quality`] changes. `None` leaves the choice to the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    /// Longest side in pixels; only for the phone's own screen.
    pub max_size: Option<u32>,
    pub max_fps: Option<u32>,
    /// Bits per second.
    pub bit_rate: Option<u32>,
    pub codec: VideoCodec,
}

impl Quality {
    pub fn of(o: &SessionOptions) -> Quality {
        Quality { max_size: o.max_size, max_fps: o.max_fps, bit_rate: o.video_bit_rate, codec: o.video_codec }
    }

    fn apply(self, o: &mut SessionOptions) {
        o.max_size = self.max_size;
        o.max_fps = self.max_fps;
        o.video_bit_rate = self.bit_rate;
        o.video_codec = self.codec;
    }
}

/// Measured numbers of the running stream; nothing here is configured or estimated.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stats {
    /// Decoder, frame rates, bit rate, decode time and size, as `video` measures them.
    pub video: video::Stats,
    /// Pictures lost since this connection began: on the way to the decoder and in front of it.
    pub dropped: u64,
    /// Raw counters of the engine for this connection.
    pub engine: MirrorStats,
    pub route: Option<StreamRoute>,
    /// Time since the first picture of this connection.
    pub live_for: Option<Duration>,
    /// How much later than the best ones pictures came in the last second somebody asked about, ms.
    pub late_ms: u32,
    /// Reconnects and quality restarts since [`Session::start`].
    pub restarts: u32,
}

// ---- The engine's end ----------------------------------------------------------------------------

enum Msg {
    /// Android's own encoder, found on a phone whose video chip does not work.
    Encoder(String),
    Connected(MirrorControl, String),
    Failed(MirrorError),
    Display(VirtualDisplayInfo),
    Clipboard(Zeroizing<String>),
    NoSound,
    Lights(Lights),
    Panel(bool),
    InputRefused,
    Ended(EndReason),
}

/// About the phone's own panel, for the mirror that looks after it.
pub enum PanelNews {
    /// A connection to this phone is up.
    Started(Serial),
    /// The phone switched its panel.
    Switched { on: bool },
    /// The connection is over; resolves when it has left the phone.
    Ended(Pin<Box<dyn Future<Output = ()>>>),
}

type PanelHook = Rc<dyn Fn(PanelNews)>;

/// Volume and mute, kept across attempts.
struct Sound {
    muted: AtomicBool,
    /// `f64` bits, 0.0 to 1.0.
    volume: AtomicU64,
    make: SpeakerFactory,
}

impl Sound {
    fn apply(&self, s: &dyn Speaker) {
        s.set_volume(f64::from_bits(self.volume.load(Ordering::Relaxed)));
        s.set_muted(self.muted.load(Ordering::Relaxed));
    }
}

/// A copy of the stream as it arrives, for a recording. Goes on across reconnects.
#[derive(Default)]
struct Tap {
    recorder: Option<Tape>,
    /// The running connection's parameter sets, sent once at its start.
    config: Option<Vec<u8>>,
    sound: Option<RecordedSound>,
}

/// A recording takes what it was opened for: the codec and the sound follow the route, and packets of
/// another kind would be noise in the file.
struct Tape {
    codec: VideoCodec,
    sound: Option<RecordedSound>,
    recorder: Arc<Recorder>,
}

impl Tape {
    fn takes_sound(&self, now: Option<RecordedSound>) -> bool {
        self.sound.is_some() && self.sound == now
    }
}

#[derive(Default)]
struct Output {
    speaker: Option<Box<dyn Speaker>>,
    format: Option<video::audio::Format>,
    tried: Option<Instant>,
    /// Set for good by [`Feed::cut`].
    cut: bool,
}

#[derive(Default)]
struct Slot {
    cut: bool,
    session: Option<MirrorSession>,
    task: Option<tokio::task::AbortHandle>,
}

/// Where one attempt's stream goes. Shared by the engine's threads and the main thread.
struct Feed {
    epoch: u64,
    codec: VideoCodec,
    tx: async_channel::Sender<(u64, Msg)>,
    /// Closed: nothing passes any more. Held while a unit is handed over, so after `cut` returned no
    /// late picture can slip in.
    open: Mutex<bool>,
    video: Box<dyn Fn(video::AccessUnit) + Send + Sync>,
    tap: Arc<Mutex<Tap>>,
    link: Arc<Mutex<LinkMonitor>>,
    sound: Arc<Sound>,
    /// The sound is heard here. A camera's is only recorded: it would echo.
    plays: bool,
    output: Mutex<Output>,
    slot: Mutex<Slot>,
}

impl Feed {
    fn report(&self, m: Msg) {
        let _ = self.tx.try_send((self.epoch, m));
    }

    /// Ends the attempt from any thread. Returns the speaker, to be dropped where that may take time.
    fn cut(&self) -> Option<Box<dyn Speaker>> {
        *lock(&self.open) = false;
        let (session, task) = {
            let mut s = lock(&self.slot);
            s.cut = true;
            (s.session.take(), s.task.take())
        };
        // Dropping either makes the engine's supervisor clean up by itself.
        if let Some(t) = task {
            t.abort();
        }
        drop(session);
        let mut o = lock(&self.output);
        o.cut = true;
        o.speaker.take()
    }

    /// Opens the sound output, again after it failed. Runs on the engine's audio thread.
    fn open_speaker(&self, format: video::audio::Format) {
        {
            let mut o = lock(&self.output);
            o.format = Some(format);
            o.tried = Some(Instant::now());
        }
        match (self.sound.make)(format) {
            Ok(s) => {
                let mut o = lock(&self.output);
                if !o.cut {
                    self.sound.apply(&*s);
                    o.speaker = Some(s);
                }
            }
            Err(_) => self.report(Msg::NoSound),
        }
    }
}

/// What the engine holds. When its last clone is gone the engine is done with the phone, and the
/// dropped sender resolves the [`Cleanup`].
struct EngineEnd {
    feed: Arc<Feed>,
    _done: watch::Sender<()>,
}

impl MirrorSink for EngineEnd {
    fn video_codec(&self, codec: VideoCodec) {
        if codec != self.feed.codec {
            self.feed.report(Msg::Ended(EndReason::Protocol("another video codec than asked for")));
        }
    }

    fn video_size(&self, _size: VideoSize) {}

    fn video_packet(&self, p: VideoPacket) {
        let open = lock(&self.feed.open);
        if *open {
            {
                let mut tap = lock(&self.feed.tap);
                if p.config && !p.keyframe {
                    tap.config = Some(p.data.clone());
                }
                if let Some(t) = tap.recorder.as_ref().filter(|t| t.codec == self.feed.codec) {
                    t.recorder.push_video(&Unit {
                        data: &p.data,
                        pts_us: p.pts_us.unwrap_or(0),
                        keyframe: p.keyframe,
                        config: p.config,
                        rotation: 0,
                    });
                }
            }
            if let Some(pts) = p.pts_us.filter(|_| !p.config || p.keyframe) {
                lock(&self.feed.link).on_frame(Instant::now(), pts);
            }
            (self.feed.video)(video::AccessUnit {
                data: p.data,
                pts_us: p.pts_us.unwrap_or(0),
                keyframe: p.keyframe,
                config: p.config,
                // The phone sends upright pictures and a new size when it turns.
                rotation: 0,
            });
        }
    }

    fn audio_codec(&self, codec: AudioCodec) {
        lock(&self.feed.tap).sound = Some(match codec {
            AudioCodec::Opus => RecordedSound::Opus,
            AudioCodec::RawS16Le => RecordedSound::S16,
        });
        if !self.feed.plays {
            return;
        }
        let channels = u8::try_from(AudioCodec::CHANNELS).unwrap_or(2);
        self.feed.open_speaker(match codec {
            AudioCodec::Opus => video::audio::Format::Opus { channels },
            AudioCodec::RawS16Le => video::audio::Format::S16 { rate: AudioCodec::SAMPLE_RATE, channels },
        });
    }

    fn audio_packet(&self, p: AudioPacket) {
        if p.config || !*lock(&self.feed.open) {
            return;
        }
        {
            let tap = lock(&self.feed.tap);
            if let (Some(t), Some(pts)) = (tap.recorder.as_ref().filter(|t| t.takes_sound(tap.sound)), p.pts_us) {
                t.recorder.push_sound(&p.data, pts);
            }
        }
        let again = {
            let mut o = lock(&self.feed.output);
            match &o.speaker {
                Some(s) if !s.failed() => {
                    s.push(p.data);
                    return;
                }
                // The headphones were unplugged or the sound server restarted.
                Some(_) if o.tried.is_some_and(|t| t.elapsed() >= Duration::from_secs(3)) => {
                    drop(o.speaker.take());
                    o.format
                }
                _ => None,
            }
        };
        if let Some(format) = again {
            self.feed.open_speaker(format);
        }
    }

    fn audio_unavailable(&self) {
        self.feed.report(Msg::NoSound);
    }

    fn display(&self, info: VirtualDisplayInfo) {
        self.feed.report(Msg::Display(info));
    }

    fn clipboard(&self, text: Zeroizing<String>) {
        self.feed.report(Msg::Clipboard(text));
    }

    fn uhid_output(&self, id: u16, data: &[u8]) {
        if let Some(l) = Lights::from_output(id, data) {
            self.feed.report(Msg::Lights(l));
        }
    }

    fn panel(&self, on: bool) {
        self.feed.report(Msg::Panel(on));
    }

    fn input_refused(&self) {
        self.feed.report(Msg::InputRefused);
    }

    fn ended(&self, reason: EndReason) {
        self.feed.report(Msg::Ended(reason));
    }
}

/// Resolves when an attempt has left the phone.
#[derive(Clone)]
struct Cleanup(watch::Receiver<()>);

impl Cleanup {
    fn pending(&self) -> bool {
        self.0.has_changed().is_ok()
    }

    async fn wait(mut self) {
        while self.0.changed().await.is_ok() {}
    }
}

async fn wait_all(list: Vec<Cleanup>) {
    for c in list {
        c.wait().await;
    }
}

struct Attempt {
    feed: Arc<Feed>,
    cleanup: Cleanup,
    serial: Serial,
    control: Option<MirrorControl>,
    /// What the phone said about its panel before the engine reported the connection.
    early_panel: Option<bool>,
    /// The first picture arrived (it may do so before the engine reports the connection).
    picture: bool,
    live_since: Option<Instant>,
    /// Size of a flexible display when it was started.
    launched: Option<(u32, u32)>,
}

/// Bookkeeping of one series of tries.
#[derive(Default)]
struct Retry {
    tries: usize,
    since: Option<Instant>,
    /// The serial that failed last: another route is tried first.
    failed: Option<Serial>,
    /// What to say if nothing helps.
    why: Option<Ended>,
    /// No route right now, or a pause: a new route starts the next try at once.
    waiting: bool,
}

/// See the module docs of [`crate::embed`].
pub struct Session {
    me: Weak<Session>,
    host: Rc<dyn Host>,
    tx: async_channel::Sender<(u64, Msg)>,
    view: RefCell<Option<Rc<dyn View>>>,
    state: RefCell<State>,
    options: RefCell<Option<SessionOptions>>,
    /// The size of the view, for flexible displays.
    view_size: Cell<Option<(u32, u32)>>,
    /// Counts attempts and ends; results and timers of an older number are ignored.
    epoch: Cell<u64>,
    attempt: RefCell<Option<Attempt>>,
    cleanups: RefCell<Vec<Cleanup>>,
    retry: RefCell<Retry>,
    /// What the running series of tries is called in the UI.
    phase: Cell<Option<Cause>>,
    display: Cell<Option<VirtualDisplayInfo>>,
    device_name: RefCell<Option<String>>,
    restarts: Cell<u32>,
    /// This phone's video chip failed; the next attempt looks for Android's own encoder first.
    find_encoder: Cell<bool>,
    late: Cell<u32>,
    no_sound: Cell<bool>,
    /// The phone's sound had a stream of its own at the last start, so this one runs without it.
    left_sound: Cell<bool>,
    /// A recording needs the sound in here, until the next [`Session::start`].
    own_sound: Cell<bool>,
    lights: Cell<Option<Lights>>,
    sound: Arc<Sound>,
    link: Arc<Mutex<LinkMonitor>>,
    tap: Arc<Mutex<Tap>>,
    changed: Listeners,
    panel: RefCell<Option<PanelHook>>,
}

impl Session {
    pub(crate) fn with_host(host: Rc<dyn Host>) -> Rc<Session> {
        let (tx, rx) = async_channel::unbounded();
        let sound = Arc::new(Sound {
            muted: AtomicBool::new(false),
            volume: AtomicU64::new(1.0f64.to_bits()),
            make: host.speaker(),
        });
        let s = Rc::new_cyclic(|me: &Weak<Session>| Session {
            me: me.clone(),
            host,
            tx,
            view: RefCell::new(None),
            state: RefCell::default(),
            options: RefCell::new(None),
            view_size: Cell::new(None),
            epoch: Cell::new(0),
            attempt: RefCell::new(None),
            cleanups: RefCell::default(),
            retry: RefCell::default(),
            phase: Cell::new(None),
            display: Cell::new(None),
            device_name: RefCell::new(None),
            restarts: Cell::new(0),
            find_encoder: Cell::default(),
            late: Cell::new(0),
            no_sound: Cell::new(false),
            left_sound: Cell::new(false),
            own_sound: Cell::new(false),
            lights: Cell::new(None),
            sound,
            tap: Arc::default(),
            link: Arc::default(),
            changed: Listeners::default(),
            panel: RefCell::default(),
        });
        let weak = Rc::downgrade(&s);
        glib::spawn_future_local(async move {
            while let Ok((epoch, m)) = rx.recv().await {
                let Some(s) = weak.upgrade() else { break };
                // Whatever an earlier attempt still had to say is void.
                if epoch == s.epoch.get() {
                    s.handle(m);
                }
            }
        });
        s
    }

    // ---- Reading ---------------------------------------------------------------------------------

    /// A clone, so nothing is borrowed while the view tells its listeners something.
    fn view(&self) -> Option<Rc<dyn View>> {
        self.view.borrow().clone()
    }

    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    /// Runs `f` on the main thread after every change of the state, the picture's format, the
    /// virtual display or the paintable.
    pub fn connect_changed(&self, f: impl Fn() + 'static) -> u64 {
        self.changed.add(f)
    }

    /// `f` hears about the phone's own panel from now on.
    pub fn connect_panel(&self, f: impl Fn(PanelNews) + 'static) {
        *self.panel.borrow_mut() = Some(Rc::new(f));
    }

    fn panel_news(&self, news: PanelNews) {
        let hook = self.panel.borrow().clone();
        if let Some(f) = hook {
            f(news);
        }
    }

    pub fn disconnect_changed(&self, id: u64) {
        self.changed.remove(id);
    }

    /// The picture, from the first start until shortly after the end. The same object through
    /// rotations, restarts and reconnects.
    pub fn paintable(&self) -> Option<gdk::Paintable> {
        self.view().and_then(|v| v.paintable())
    }

    pub fn format(&self) -> Option<video::VideoFormat> {
        self.view().and_then(|v| v.format())
    }

    /// The virtual display, once the phone has made it. A reconnect makes a new one with another id.
    pub fn display(&self) -> Option<VirtualDisplayInfo> {
        self.display.get()
    }

    /// The phone's own name. Personal: show it, don't log it.
    pub fn device_name(&self) -> Option<String> {
        self.device_name.borrow().clone()
    }

    pub fn route(&self) -> Option<StreamRoute> {
        self.attempt.borrow().as_ref().map(|a| StreamRoute::of(&a.serial))
    }

    /// The serial the running session uses.
    pub fn serial(&self) -> Option<Serial> {
        self.attempt.borrow().as_ref().map(|a| a.serial.clone())
    }

    /// A cable is in although the picture comes over Wi-Fi: [`Session::restart`] moves to it.
    pub fn better_route(&self) -> bool {
        self.route() == Some(StreamRoute::Bridge) && self.host.routes().iter().any(|r| !r.serial.is_bridge())
    }

    /// Input and commands of the running connection.
    pub fn control(&self) -> Option<MirrorControl> {
        self.attempt.borrow().as_ref().and_then(|a| a.control.clone())
    }

    /// The options in use, with later changes of the quality and the display size.
    pub fn options(&self) -> Option<SessionOptions> {
        self.options.borrow().clone()
    }

    pub fn is_flexible(&self) -> bool {
        self.options.borrow().as_ref().is_some_and(|o| matches!(&o.source, VideoSource::NewDisplay(d) if d.flexible))
    }

    /// Caps Lock and Num Lock as the phone sees them; `None` until this connection reported them.
    pub fn lights(&self) -> Option<Lights> {
        self.lights.get()
    }

    /// Asked for, but this phone or this computer can't play it.
    pub fn sound_unavailable(&self) -> bool {
        self.no_sound.get()
    }

    pub fn stats(&self) -> Stats {
        let video = self.view().map(|v| v.stats()).unwrap_or_default();
        let a = self.attempt.borrow();
        let engine = a
            .as_ref()
            .and_then(|a| lock(&a.feed.slot).session.as_ref().map(MirrorSession::stats))
            .unwrap_or_default();
        Stats {
            dropped: engine.dropped_frames + video.dropped,
            video,
            engine,
            route: a.as_ref().map(|a| StreamRoute::of(&a.serial)),
            live_for: a.as_ref().and_then(|a| a.live_since).map(|t| t.elapsed()),
            late_ms: self.late.get(),
            restarts: self.restarts.get(),
        }
    }

    /// The current picture at full size, in main memory.
    pub fn snapshot(&self) -> Option<gdk::Texture> {
        self.view().and_then(|v| v.snapshot())
    }

    // ---- Sound -----------------------------------------------------------------------------------

    pub fn set_muted(&self, muted: bool) {
        self.sound.muted.store(muted, Ordering::Relaxed);
        self.apply_sound();
    }

    pub fn is_muted(&self) -> bool {
        self.sound.muted.load(Ordering::Relaxed)
    }

    /// 0.0 to 1.0.
    pub fn set_volume(&self, volume: f64) {
        let v = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 1.0 };
        self.sound.volume.store(v.to_bits(), Ordering::Relaxed);
        self.apply_sound();
    }

    pub fn volume(&self) -> f64 {
        f64::from_bits(self.sound.volume.load(Ordering::Relaxed))
    }

    fn apply_sound(&self) {
        if let Some(a) = &*self.attempt.borrow() {
            if let Some(s) = &lock(&a.feed.output).speaker {
                self.sound.apply(&**s);
            }
        }
    }

    /// The camera runs with the phone's microphone.
    fn hears(&self) -> bool {
        self.options.borrow().as_ref().is_some_and(|o| o.is_camera() && o.audio != AudioChoice::Off)
    }

    /// What this session does with the phone's sound while it runs. A camera's microphone is not that.
    pub fn sound_use(&self) -> SoundUse {
        let asked = self.state.borrow().is_active()
            && self.options.borrow().as_ref().is_some_and(|o| o.audio != AudioChoice::Off && !o.is_camera());
        SoundUse::of(asked, asked && !self.left_sound.get())
    }

    /// A recording keeps its sound: a picture that left it to the sound's own stream starts again with it.
    /// `false` when there is nothing to take back.
    pub fn take_sound_back(&self) -> bool {
        if self.sound_use() != SoundUse::LeavesToStream {
            return false;
        }
        self.own_sound.set(true);
        self.restart();
        true
    }

    // ---- Recording -------------------------------------------------------------------------------

    /// What a recording of the running stream holds; `None` while nothing runs.
    pub fn recording_format(&self) -> Option<(video::Codec, Option<RecordedSound>)> {
        let codec = self.attempt.borrow().as_ref()?.feed.codec;
        Some((video_codec(codec), lock(&self.tap).sound))
    }

    /// [`Session::recording_format`]; right after [`Session::take_sound_back`], and for a camera with the microphone,
    /// it waits a moment for the sound.
    pub async fn recording_format_with_sound(&self) -> Option<(video::Codec, Option<RecordedSound>)> {
        for _ in 0..30 {
            let missing = (self.own_sound.get() || self.hears()) && !self.no_sound.get() && lock(&self.tap).sound.is_none();
            if !missing || !self.state.borrow().is_active() {
                break;
            }
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        self.recording_format()
    }

    /// Gives `r` everything from the next keyframe on, through reconnects, until `None` is set.
    /// Pictures of another codec than the one now running are left out.
    pub fn set_recorder(&self, r: Option<Arc<Recorder>>) {
        let codec = self.attempt.borrow().as_ref().map(|a| a.feed.codec);
        {
            let mut tap = lock(&self.tap);
            if let (Some(r), Some(c)) = (&r, tap.config.clone()) {
                r.prime(c);
            }
            let sound = tap.sound;
            tap.recorder = codec.zip(r).map(|(codec, recorder)| Tape { codec, sound, recorder });
            if tap.recorder.is_none() {
                return;
            }
        }
        if let Some(c) = self.control() {
            c.send(conduit_mirror::ControlMessage::ResetVideo);
        }
    }

    // ---- Starting and stopping -------------------------------------------------------------------

    /// Starts on the current phone, in place of whatever this session showed before. Problems show up
    /// as [`State::Ended`]. A flexible display takes the size of its view if there is one.
    pub fn start(&self, mut options: SessionOptions) {
        self.retire();
        self.fit_view(&mut options);
        self.left_sound.set(!options.is_camera() && self.host.sound_has_a_stream());
        *self.options.borrow_mut() = Some(options);
        self.find_encoder.set(false);
        self.own_sound.set(false);
        self.restarts.set(0);
        self.fresh(None);
        if let Some(why) = self.host.blocker().or_else(|| self.too_old()) {
            return self.end(Ended::Failed(why));
        }
        self.set_state(State::Starting);
        self.next_try();
    }

    /// What the phone's Android can't do.
    fn too_old(&self) -> Option<String> {
        use conduit_scrcpy::SessionKey;
        let options = self.options.borrow();
        let o = options.as_ref()?;
        let (key, own) = match &o.source {
            VideoSource::Camera(_) => (SessionKey::Camera, false),
            VideoSource::NewDisplay(d) if d.flexible => (SessionKey::Screen, true),
            VideoSource::NewDisplay(_) => (SessionKey::Desktop, true),
            _ => return None,
        };
        conduit_scrcpy::needs::problem(&key, own, self.host.phone_sdk()).map(str::to_owned)
    }

    /// A flexible display has the size of its view, once that is known.
    fn fit_view(&self, o: &mut SessionOptions) {
        if let (VideoSource::NewDisplay(d), Some(size)) = (&mut o.source, self.view_size.get()) {
            if d.flexible {
                d.size = Some(size);
            }
        }
    }

    /// Applies another quality. A running stream restarts with the last picture kept; a virtual
    /// display is made anew by that (scrcpy can't change a running encoder).
    pub fn set_quality(&self, q: Quality) {
        {
            let mut o = self.options.borrow_mut();
            let Some(o) = o.as_mut() else { return };
            if Quality::of(o) == q {
                return;
            }
            q.apply(o);
        }
        self.restart();
    }

    /// Changes any option; a running stream restarts with the last picture kept if that made a difference.
    pub fn change(&self, f: impl FnOnce(&mut SessionOptions)) {
        {
            let mut o = self.options.borrow_mut();
            let Some(o) = o.as_mut() else { return };
            let before = o.clone();
            f(o);
            self.fit_view(o);
            if *o == before {
                return;
            }
        }
        self.restart();
    }

    /// How much later than the best ones pictures came since the last call, on average, in ms.
    pub fn take_lateness(&self) -> Option<u32> {
        let late = lock(&self.link).take();
        self.late.set(late.unwrap_or(0));
        late
    }

    /// Connects again over the best route, with the last picture kept. Nothing when not running.
    pub fn restart(&self) {
        if !self.state.borrow().is_active() {
            return;
        }
        self.retire();
        self.restarts.set(self.restarts.get() + 1);
        // Before the first picture there is nothing to keep: it is still a start.
        self.fresh(self.has_picture().then_some(Cause::Restart));
        self.set_state(self.trying());
        self.next_try();
    }

    /// Ends the session. The returned future (which may be dropped) resolves once the phone is clean:
    /// server gone, its settings back, forward removed; after eight seconds at the latest.
    pub fn stop(&self) -> impl Future<Output = ()> + 'static {
        // After a phone change the attempt may still be waiting for exactly this call.
        self.retire();
        if self.state.borrow().is_active() {
            self.end(Ended::Stopped);
        }
        self.cleaned()
    }

    /// [`Session::stop`] for `GApplication::shutdown`: the future needs no main loop.
    pub(super) fn stop_for_quit(&self) -> impl Future<Output = ()> + Send + 'static {
        self.retire();
        self.epoch.set(self.epoch.get() + 1);
        *self.state.borrow_mut() = State::Ended(Ended::Stopped);
        let list = self.pending();
        async move {
            let _ = tokio::time::timeout(STOP_WAIT, wait_all(list)).await;
        }
    }

    fn pending(&self) -> Vec<Cleanup> {
        let mut c = self.cleanups.borrow_mut();
        c.retain(Cleanup::pending);
        c.clone()
    }

    fn cleaned(&self) -> impl Future<Output = ()> + 'static {
        let list = self.pending();
        let wait = (!list.is_empty())
            .then(|| self.host.runtime().spawn(async move { tokio::time::timeout(STOP_WAIT, wait_all(list)).await }));
        async move {
            if let Some(w) = wait {
                if !matches!(w.await, Ok(Ok(()))) {
                    log::warn!("embedded display: the phone was not cleaned up in time");
                }
            }
        }
    }

    /// Another phone (or none) is the active one from now on.
    pub(crate) fn phone_changed(&self) {
        if !self.state.borrow().is_active() {
            return;
        }
        let virtual_display =
            self.options.borrow().as_ref().is_some_and(|o| matches!(o.source, VideoSource::NewDisplay(_)));
        if virtual_display && self.attempt.borrow().is_some() {
            // Not on screen or in the speakers any more, but the display lives until PC Mode has
            // closed its desktop and calls `stop`.
            if let Some(a) = &*self.attempt.borrow() {
                *lock(&a.feed.open) = false;
                let mut o = lock(&a.feed.output);
                o.cut = true;
                let speaker = o.speaker.take();
                self.host.runtime().spawn_blocking(move || drop(speaker));
            }
            let me = self.me.clone();
            let feed = self.attempt.borrow().as_ref().map(|a| Arc::downgrade(&a.feed));
            after(OWNER_GRACE, move || {
                let Some(s) = me.upgrade() else { return };
                let same = s.attempt.borrow().as_ref().zip(feed.and_then(|f| f.upgrade())).is_some_and(|(a, f)| Arc::ptr_eq(&a.feed, &f));
                if same {
                    s.retire();
                }
            });
        } else {
            self.retire();
        }
        self.end(Ended::PhoneChanged);
    }

    /// For [`super::leave_phone`]: resolves when nothing of this session is on the phone any more.
    pub(super) async fn left(self: Rc<Self>) {
        let until = Instant::now() + OWNER_GRACE + Duration::from_millis(200);
        while self.attempt.borrow().is_some() && !self.state.borrow().is_active() && Instant::now() < until {
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        self.cleaned().await;
    }

    /// (something runs or is being cleaned up, it runs over the Wi-Fi bridge)
    pub(super) fn activity(&self) -> (bool, bool) {
        let active = self.state.borrow().is_active();
        let bridged = active && self.attempt.borrow().as_ref().is_some_and(|a| a.serial.is_bridge());
        (active, bridged)
    }

    // ---- Tries -----------------------------------------------------------------------------------

    fn has_picture(&self) -> bool {
        self.format().is_some()
    }

    /// A new series of tries.
    fn fresh(&self, phase: Option<Cause>) {
        self.phase.set(phase);
        *self.retry.borrow_mut() = Retry { since: Some(Instant::now()), ..Retry::default() };
    }

    fn trying(&self) -> State {
        match self.phase.get() {
            None => State::Starting,
            Some(c) => State::Reconnecting(c),
        }
    }

    /// Leaves the running attempt, if any.
    fn retire(&self) {
        let Some(a) = self.attempt.borrow_mut().take() else { return };
        let connected = a.control.is_some() || lock(&a.feed.slot).session.is_some();
        let speaker = a.feed.cut();
        if speaker.is_some() {
            self.host.runtime().spawn_blocking(move || drop(speaker));
        }
        self.display.set(None);
        let left = a.cleanup.clone();
        {
            let mut c = self.cleanups.borrow_mut();
            c.retain(Cleanup::pending);
            c.push(a.cleanup);
        }
        if connected {
            self.panel_news(PanelNews::Ended(Box::pin(left.wait())));
        }
    }

    /// Runs `f` after `delay` unless something newer happened.
    fn later(&self, delay: Duration, f: impl FnOnce(&Session) + 'static) {
        let (me, epoch) = (self.me.clone(), self.epoch.get());
        after(delay, move || {
            if let Some(s) = me.upgrade().filter(|s| s.epoch.get() == epoch) {
                f(&s);
            }
        });
    }

    fn next_epoch(&self) -> u64 {
        self.epoch.set(self.epoch.get() + 1);
        self.epoch.get()
    }

    /// Connects over the best route now, or waits for one.
    fn next_try(&self) {
        self.next_epoch();
        let route = pick_route(self.host.routes(), self.retry.borrow().failed.as_ref());
        match route {
            Some(r) => {
                self.retry.borrow_mut().waiting = false;
                self.attempt(r);
            }
            None => {
                let (since, why) = {
                    let mut r = self.retry.borrow_mut();
                    r.waiting = true;
                    // The same serial counts again when it comes back.
                    r.failed = None;
                    (r.since.unwrap_or_else(Instant::now), r.why.clone())
                };
                let left = ROUTE_WAIT.saturating_sub(since.elapsed());
                // A first start doesn't wait: the page says what is missing.
                if self.phase.get().is_none() || left.is_zero() {
                    return self.end(why.unwrap_or(Ended::Disconnected));
                }
                self.later(left, |s| {
                    let why = s.retry.borrow().why.clone();
                    s.end(why.unwrap_or(Ended::Disconnected));
                });
            }
        }
    }

    /// The set of routes changed: a waiting session goes on at once.
    pub(crate) fn routes_changed(&self) {
        let ready = {
            let r = self.retry.borrow();
            self.state.borrow().is_active()
                && r.waiting
                && self.host.routes().iter().any(|t| Some(&t.serial) != r.failed.as_ref())
        };
        if ready {
            self.next_try();
        }
    }

    /// The phone's side gave up before the first picture, and `error` says why. A system update can take the
    /// remembered encoder away. If the chip still fails, it is found again.
    fn forget_encoder(&self, error: Option<&str>) {
        let started = self.attempt.borrow().as_ref().is_some_and(|a| a.live_since.is_none());
        if started && !self.find_encoder.get() && error.is_some_and(conduit_mirror::blames_the_encoder) {
            self.host.set_software_encoder(None);
        }
    }

    /// The attempt broke or could not start. `may_retry` is false when trying again can't help.
    fn broken(&self, why: Ended, may_retry: bool) {
        let failed = self.attempt.borrow().as_ref().map(|a| (a.serial.clone(), a.live_since));
        self.retire();
        if !may_retry {
            return self.end(why);
        }
        if let Some((_, Some(live))) = &failed {
            // It worked until now: a loss, not a failed try.
            if live.elapsed() >= STABLE || self.phase.get().is_none() {
                self.fresh(Some(Cause::Lost));
            } else {
                self.phase.set(Some(Cause::Lost));
            }
            self.restarts.set(self.restarts.get() + 1);
        }
        let was_live = matches!(failed, Some((_, Some(_))));
        let serial = failed.map(|(s, _)| s);
        let other = self.host.routes().iter().any(|r| Some(&r.serial) != serial.as_ref());
        let delay = {
            let mut r = self.retry.borrow_mut();
            if was_live {
                r.since = Some(Instant::now());
            }
            let repeated = r.failed.is_some() && r.failed == serial;
            r.failed = serial;
            r.why = Some(why.clone());
            let delay = RETRY_DELAYS.get(r.tries).copied().map(Duration::from_millis);
            r.tries += 1;
            // The other route needs no pause the first time.
            delay.map(|d| if other && r.tries == 1 && !repeated { Duration::ZERO } else { d })
        };
        // A first start only tries the other route; it doesn't insist.
        let delay = if self.phase.get().is_none() && !(other && self.retry.borrow().tries == 1) { None } else { delay };
        let Some(delay) = delay else { return self.end(why) };
        self.next_epoch();
        self.set_state(self.trying());
        if delay.is_zero() {
            return self.next_try();
        }
        self.retry.borrow_mut().waiting = true;
        self.later(delay, |s| s.next_try());
    }

    fn attempt(&self, route: Route) {
        let scrcpy = self.host.scrcpy();
        let Some(options) = self.options.borrow().clone() else {
            return self.end(Ended::Failed(MirrorError::ScrcpyMissing.to_string()));
        };
        let epoch = self.epoch.get();
        let mut options = self.host.prepare(options);
        self.left_sound.set(!self.own_sound.get() && !options.is_camera() && self.host.sound_has_a_stream());
        if self.left_sound.get() {
            options.audio = AudioChoice::Off;
        }
        let find_encoder = self.find_encoder.get();
        if find_encoder || options.software_encoder.is_some() {
            options.video_codec = VideoCodec::H264;
        }
        let codec = options.video_codec;
        let view = self.view().unwrap_or_else(|| {
            let me = self.me.clone();
            let view = self.host.view(
                video_codec(codec),
                Rc::new(move |e| {
                    if let Some(s) = me.upgrade() {
                        s.on_video(e);
                    }
                }),
            );
            *self.view.borrow_mut() = Some(Rc::clone(&view));
            view
        });
        view.begin(video_codec(codec), true);
        let input = view.input();
        let mut options = options.tuned_for(&route.serial);
        if matches!(options.audio, AudioChoice::Auto) && RAW_SOUND.load(Ordering::Relaxed) {
            options.audio = AudioChoice::Codec(AudioCodec::RawS16Le);
        }
        let launched = match &options.source {
            VideoSource::NewDisplay(d) if d.flexible => d.size,
            _ => None,
        };
        {
            let mut tap = lock(&self.tap);
            tap.config = None;
            tap.sound = None;
            if let Some(Tape { recorder: r, .. }) = &tap.recorder {
                r.reconnected();
            }
        }
        let feed = Arc::new(Feed {
            epoch,
            codec,
            tx: self.tx.clone(),
            open: Mutex::new(true),
            video: input,
            tap: Arc::clone(&self.tap),
            link: {
                *lock(&self.link) = LinkMonitor::default();
                Arc::clone(&self.link)
            },
            sound: Arc::clone(&self.sound),
            plays: !options.is_camera(),
            output: Mutex::default(),
            slot: Mutex::default(),
        });
        let (done, cleanup) = watch::channel(());
        let sink = Arc::new(EngineEnd { feed: Arc::clone(&feed), _done: done });
        let before = self.pending();
        let serial = route.serial.clone();
        let task = self.host.runtime().spawn({
            let feed = Arc::clone(&feed);
            async move {
                let _ = tokio::time::timeout(CLEANUP_WAIT, wait_all(before)).await;
                let connected = async {
                    let install = ServerInstall::find(scrcpy.as_deref()).await?;
                    if find_encoder {
                        let name = conduit_mirror::find_software_encoder(&route.adb, &route.serial, &install)
                            .await?
                            .ok_or(MirrorError::NoEncoder)?;
                        feed.report(Msg::Encoder(name.clone()));
                        options.software_encoder = Some(name);
                    }
                    MirrorSession::connect(&route.adb, &route.serial, &install, options, sink).await
                };
                match connected.await {
                    Ok(session) => {
                        let (control, name) = (session.control(), session.device_name().to_owned());
                        let mut slot = lock(&feed.slot);
                        if !slot.cut {
                            slot.session = Some(session);
                            slot.task = None;
                            feed.report(Msg::Connected(control, name));
                        }
                    }
                    Err(e) => feed.report(Msg::Failed(e)),
                }
            }
        });
        {
            // The task may already be through; a handle to a finished task is harmless.
            let mut slot = lock(&feed.slot);
            slot.task = Some(task.abort_handle());
        }
        self.display.set(None);
        self.no_sound.set(false);
        self.lights.set(None);
        *self.attempt.borrow_mut() = Some(Attempt {
            feed,
            cleanup: Cleanup(cleanup),
            serial,
            control: None,
            early_panel: None,
            picture: false,
            live_since: None,
            launched,
        });
        self.host.activity_changed();
        self.emit();
    }

    // ---- Events ----------------------------------------------------------------------------------

    fn handle(&self, m: Msg) {
        match m {
            Msg::Encoder(name) => {
                self.find_encoder.set(false);
                self.host.set_software_encoder(Some(&name));
            }
            Msg::Connected(control, name) => {
                *self.device_name.borrow_mut() = Some(name);
                let (picture, serial, dark) = {
                    let mut a = self.attempt.borrow_mut();
                    let Some(a) = a.as_mut() else { return };
                    a.control = Some(control);
                    (a.picture, a.serial.clone(), a.early_panel.take())
                };
                self.panel_news(PanelNews::Started(serial));
                if let Some(on) = dark {
                    self.panel_news(PanelNews::Switched { on });
                }
                if picture {
                    return self.go_live();
                }
                let virtual_display =
                    self.options.borrow().as_ref().is_some_and(|o| matches!(o.source, VideoSource::NewDisplay(_)));
                if virtual_display {
                    self.later(EMPTY_DISPLAY, |s| s.go_live());
                } else {
                    self.later(FIRST_PICTURE, |s| {
                        if s.attempt.borrow().as_ref().is_some_and(|a| a.live_since.is_none()) {
                            s.broken(Ended::Failed("The phone connected but sent no picture.".into()), true);
                        }
                    });
                }
                self.emit();
            }
            Msg::Failed(e) => {
                if let MirrorError::ServerExited { summary } = &e {
                    self.forget_encoder(summary.as_deref());
                }
                let (why, may_retry) = start_failure(&e);
                self.broken(why, may_retry);
            }
            Msg::Display(info) => {
                self.display.set(Some(info));
                self.emit();
            }
            Msg::Clipboard(text) => self.host.phone_clipboard(text),
            Msg::NoSound => {
                self.no_sound.set(true);
                self.emit();
            }
            Msg::Lights(l) => {
                self.lights.set(Some(l));
                self.emit();
            }
            Msg::InputRefused => self.host.input_refused(),
            Msg::Panel(on) => {
                // The log can be faster than the news of the connection.
                let early = self.attempt.borrow_mut().as_mut().is_some_and(|a| {
                    let early = a.control.is_none();
                    if early {
                        a.early_panel = Some(on);
                    }
                    early
                });
                if !early {
                    self.panel_news(PanelNews::Switched { on });
                }
            }
            Msg::Ended(reason) => {
                if let EndReason::ServerFailed(error) = &reason {
                    self.forget_encoder(error.as_deref());
                }
                let (why, may_retry) = match reason {
                    EndReason::Stopped => return,
                    EndReason::EncoderFailed => {
                        log::info!("embedded display: this phone's video chip fails, going on with Android's own encoder");
                        self.find_encoder.set(true);
                        return self.restart();
                    }
                    EndReason::SoundEncoderMissing => {
                        log::info!("embedded display: this phone can't compress its sound, going on without that");
                        if !RAW_SOUND.swap(true, Ordering::Relaxed) {
                            return self.restart();
                        }
                        (Ended::Failed("The phone could not send its sound.".into()), true)
                    }
                    EndReason::Disconnected => (Ended::Disconnected, true),
                    EndReason::ServerFailed(text) => (
                        Ended::Failed(match text {
                            Some(t) => format!("The phone ended the session: {t}"),
                            None => "The phone ended the session.".into(),
                        }),
                        true,
                    ),
                    EndReason::Protocol(what) => (Ended::Failed(format!("Unexpected data from the phone: {what}.")), false),
                    EndReason::SinkFailed => (Ended::Failed("The picture could not be processed.".into()), false),
                };
                self.broken(why, may_retry);
            }
        }
    }

    fn on_video(&self, e: video::Event) {
        // The pipeline outlives attempts; after the end it has nothing to add.
        if !self.state.borrow().is_active() {
            return;
        }
        match e {
            video::Event::Format(_) => {
                let connected = {
                    let mut a = self.attempt.borrow_mut();
                    a.as_mut().is_some_and(|a| {
                        a.picture = true;
                        a.control.is_some()
                    })
                };
                if connected {
                    self.go_live();
                    self.emit();
                }
            }
            video::Event::NeedKeyframe => {
                if let Some(c) = self.control() {
                    c.send(conduit_mirror::ControlMessage::ResetVideo);
                }
            }
            video::Event::Decoder { .. } => self.emit(),
            video::Event::Failed(why) => {
                let h265 = self.options.borrow_mut().as_mut().is_some_and(|o| {
                    std::mem::replace(&mut o.video_codec, VideoCodec::H264) == VideoCodec::H265
                });
                if h265 {
                    log::info!("embedded display: no H.265 decoder here, going on with H.264");
                    return self.restart();
                }
                self.retire();
                self.end(Ended::UseScrcpyWindow(why));
            }
        }
    }

    fn go_live(&self) {
        let resize = {
            let mut a = self.attempt.borrow_mut();
            let Some(a) = a.as_mut() else { return };
            if a.live_since.is_some() {
                return;
            }
            a.live_since = Some(Instant::now());
            // The window changed while the display was being made.
            let wanted = self.options.borrow().as_ref().and_then(|o| match &o.source {
                VideoSource::NewDisplay(d) if d.flexible => d.size,
                _ => None,
            });
            wanted.filter(|w| a.launched.is_some_and(|l| l != *w)).zip(a.control.clone())
        };
        if let Some((size, control)) = resize {
            send_size(&control, size);
        }
        self.set_state(State::Live);
    }

    /// Asks a flexible display to take this many pixels, now or as soon as it exists.
    pub fn resize_display(&self, width: u32, height: u32) {
        let clamp = |v: u32| v.clamp(*DISPLAY_SIDE.start(), *DISPLAY_SIDE.end());
        let size = (clamp(width), clamp(height));
        self.view_size.set(Some(size));
        if let Some(SessionOptions { source: VideoSource::NewDisplay(d), .. }) = self.options.borrow_mut().as_mut() {
            if !d.flexible || d.size == Some(size) {
                return;
            }
            d.size = Some(size);
        } else {
            return;
        }
        let live = self.attempt.borrow().as_ref().filter(|a| a.live_since.is_some()).and_then(|a| a.control.clone());
        if let Some(c) = live {
            send_size(&c, size);
        }
    }

    /// Switches the light of a camera without a new start. False: there is no connection that could tell it.
    pub fn camera_torch(&self, on: bool) -> bool {
        match self.options.borrow_mut().as_mut() {
            Some(SessionOptions { source: VideoSource::Camera(c), .. }) => c.torch = on,
            _ => return false,
        }
        self.control().is_some_and(|c| c.camera_torch(on))
    }

    fn end(&self, why: Ended) {
        self.next_epoch();
        self.retry.borrow_mut().waiting = false;
        self.set_state(State::Ended(why));
        self.later(PICTURE_LINGERS, |s| {
            // Frees the decoder; the next start makes a new view.
            let view = s.view.borrow_mut().take();
            if view.is_some() {
                drop(view);
                s.emit();
            }
        });
    }

    fn set_state(&self, new: State) {
        if *self.state.borrow() == new {
            return;
        }
        log::info!("embedded display: {}", new.name());
        *self.state.borrow_mut() = new;
        self.host.activity_changed();
        self.emit();
    }

    fn emit(&self) {
        self.changed.emit();
    }

    // ---- For `Surface` ---------------------------------------------------------------------------

    pub(crate) fn host(&self) -> &Rc<dyn Host> {
        &self.host
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.retire();
    }
}

/// `f` on this thread's main context in `delay`.
fn after(delay: Duration, f: impl FnOnce() + 'static) {
    glib::spawn_future_local(async move {
        glib::timeout_future(delay).await;
        f();
    });
}

fn send_size(c: &MirrorControl, (w, h): (u32, u32)) {
    if let (Ok(w), Ok(h)) = (u16::try_from(w), u16::try_from(h)) {
        c.resize_display(w, h);
    }
}

fn video_codec(c: VideoCodec) -> video::Codec {
    match c {
        VideoCodec::H264 => video::Codec::H264,
        VideoCodec::H265 => video::Codec::H265,
    }
}

/// The best route, but another one than the one that just failed if there is a choice.
fn pick_route(mut routes: Vec<Route>, failed: Option<&Serial>) -> Option<Route> {
    let at = routes.iter().position(|r| Some(&r.serial) != failed).unwrap_or(0);
    (at < routes.len()).then(|| routes.swap_remove(at))
}

/// What to tell the user about a failed start, and whether another try makes sense.
fn start_failure(e: &MirrorError) -> (Ended, bool) {
    match e {
        MirrorError::Unsupported { .. } | MirrorError::ServerJarMissing => {
            (Ended::UseScrcpyWindow(sentence(&e.to_string())), false)
        }
        MirrorError::ScrcpyMissing
        | MirrorError::VersionMismatch
        | MirrorError::InvalidOption(_)
        | MirrorError::NoEncoder
        | MirrorError::Protocol(_) => (Ended::Failed(sentence(&e.to_string())), false),
        MirrorError::Adb(_) | MirrorError::Io(_) | MirrorError::Cancelled => {
            (Ended::Failed("The phone could not be reached.".into()), true)
        }
        MirrorError::Timeout | MirrorError::ServerExited { .. } => (Ended::Failed(sentence(&e.to_string())), true),
    }
}

/// An error's text as a sentence for the user.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    let first = c.next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default();
    let end = if s.ends_with(['.', '!', '?']) { "" } else { "." };
    format!("{first}{}{end}", c.as_str())
}

#[cfg(test)]
#[path = "tests.rs"]
pub(crate) mod flows;

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_adb::{Adb, AdbPath};

    fn route(serial: Serial) -> Route {
        Route { adb: Adb::new(AdbPath::from_path("/bin/true").expect("path")), serial }
    }

    #[test]
    fn a_failed_route_gives_way_to_the_other_one() {
        let usb = Serial::parse("10AD5F1E2B").expect("usb");
        let bridge = Serial::bridge(40001).expect("bridge");
        let both = || vec![route(usb.clone()), route(bridge.clone())];
        let pick = |r, f| pick_route(r, f).map(|r| r.serial);
        assert_eq!(pick(both(), None), Some(usb.clone()));
        assert_eq!(pick(both(), Some(&usb)), Some(bridge.clone()));
        assert_eq!(pick(both(), Some(&bridge)), Some(usb.clone()));
        assert_eq!(pick(vec![route(usb.clone())], Some(&usb)), Some(usb.clone()), "the only one is tried again");
        assert_eq!(pick(Vec::new(), None), None);
    }

    #[test]
    fn failures_are_sorted() {
        let (e, retry) = start_failure(&MirrorError::Unsupported { version: "3.3".into() });
        assert!(e.use_scrcpy_window() && !retry && e.message().contains("3.3"));
        let (e, retry) = start_failure(&MirrorError::Timeout);
        assert_eq!((e.message().as_str(), retry), ("The phone did not answer in time.", true));
        assert!(!start_failure(&MirrorError::VersionMismatch).1);
        // adb's own words may hold a serial.
        let e = start_failure(&conduit_adb::AdbError::Failed { status: 1, stderr: "device 'X' not found".into() }.into()).0;
        assert!(!e.message().contains('X'));
    }

    #[test]
    fn state_names_hold_no_text() {
        let s = State::Ended(Ended::Failed("secret".into()));
        assert!(!s.name().contains("secret") && !s.is_active());
        assert!(State::Reconnecting(Cause::Lost).is_active());
    }

    #[cfg(feature = "wireless-video")]
    #[test]
    fn a_file_takes_only_the_sound_it_was_opened_for() {
        use crate::wireless_video::recorder::Spec;
        let path = std::env::temp_dir().join(format!("conduit-tape-{}.mkv", std::process::id()));
        let spec = |sound| Spec { format: conduit_scrcpy::config::RecordFormat::Mkv, codec: video::Codec::H264, sound };
        let tape = |sound| {
            let recorder = Arc::new(Recorder::start(&path, spec(sound)).expect("recorder"));
            Tape { codec: VideoCodec::H264, sound, recorder }
        };
        let cable = tape(Some(RecordedSound::S16));
        assert!(cable.takes_sound(Some(RecordedSound::S16)));
        // The cable is out: the bridge brings Opus.
        assert!(!cable.takes_sound(Some(RecordedSound::Opus)) && !cable.takes_sound(None));
        assert!(!tape(None).takes_sound(None));
        let _ = std::fs::remove_file(&path);
    }
}
