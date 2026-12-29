//! Stream lifecycle for the wireless viewer (port of `macos/Conduit/WirelessMediaController.swift`).
//!
//! Threads: video frames go from the core's pump thread straight into `video::Pipeline` (`Sink`);
//! stream states and pipeline events cross into the GLib main loop over `async_channel`s. Everything in
//! [`WirelessVideo`] runs on the main thread. It draws nothing itself: `crate::mirror` shows
//! [`WirelessVideo::paintable`].
//!
//! A dropped link is no end: the last picture stays and the stream is asked for again as soon as the
//! phone is back ([`RESUME`]). The companion keeps the screen-sharing consent that long as long as it
//! is not told to stop, so the same goes for a mirror that restarts with another quality.
//!
//! Slow links: pictures that arrive late lower the bit rate. The camera changes it while it runs.
//! The phone cannot change a running mirror, so there the lower rate waits for the next start
//! (`link_limit`).

use super::adb_input::{self, keycode, AdbInput, Cmd};
use super::geometry::{Gesture, GestureKind, VideoGeometry};
use super::policy::{unwanted_action, Finger, KeyframeThrottle, LinkMonitor, RateControl, StartGate, UnwantedAction};
use crate::embed::adapt::{Adapt, Step};
use crate::mirror::last_take::LastTake;
use super::recorder::{Recorder, Spec, Unit};
use crate::scrcpy_ui::mirror_prefs;
use crate::scrcpy_ui::prefs::{self, CameraQuality, CameraView};
use crate::state::Changes;
use crate::ui::Ctx;
use crate::video::webcam::Webcam;
use crate::video::{self, AccessUnit, Codec, Options, Pipeline, Stats, VideoFormat};
use conduit_ffi::{
    ConduitClient, ConduitError, VideoFrame, VideoFrameListener, VideoSubscription, WirelessCameraConfig,
    WirelessCameraUpdate, WirelessInputEvent, WirelessInputKind, WirelessLens, WirelessMirrorConfig,
    WirelessStopReason, WirelessStreamInfo, WirelessStreamKind, WirelessStreamPhase, WirelessStreamState,
};
use gtk::{gdk, glib};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Camera streams run at 30 fps; size and bit rate follow the remembered camera quality
/// (`prefs::CameraQuality`). Mirror follows the Mirror quality settings (`super::mirror_config`).
const CAMERA_FPS: u8 = 30;
/// Camera slider drags coalesce into one RPC per this interval.
const UPDATE_COALESCE: Duration = Duration::from_millis(120);
/// A dead adb input shell is not restarted more often than this.
const ADB_RETRY: Duration = Duration::from_secs(4);
/// How long a dropped link may take to come back; the companion keeps the consent this long.
const RESUME: Duration = Duration::from_secs(15);

/// Who carries mirror input to the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// `adb -s <serial> shell input …` over USB (`bridge == false`) or the armed encrypted
    /// Wireless scrcpy bridge: works without any phone setting.
    Adb { bridge: bool, starting: bool },
    /// The phone's Conduit Input accessibility service (over the tunnel).
    Accessibility,
    /// Neither: view-only until the user arms the bridge, plugs in, or enables Conduit Input.
    None,
}

/// A touch phase for live pointer control (adb `input motionevent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
}

/// The in-app camera recording in progress.
#[derive(Debug, Clone)]
struct Take {
    path: PathBuf,
    format: conduit_scrcpy::config::RecordFormat,
    started: Instant,
    camera: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Starting,
    AwaitingConsent,
    Streaming,
    /// The link dropped. The last picture stays while the phone may still come back.
    Reconnecting,
}

/// Where the frames of the stream on screen go. Empty while nothing streams.
#[derive(Default)]
struct Feed {
    input: Option<video::Input>,
    /// The stream whose frames were seen last; after a restart they may still trickle in.
    last_id: Option<u32>,
    ended_id: Option<u32>,
    link: LinkMonitor,
    /// The newest parameter sets: a recording needs them at its start.
    config: Option<Vec<u8>>,
}

impl Feed {
    /// Another phone, or the same one after its app restarted, counts its streams from 1 again.
    fn forget_ids(&mut self) {
        self.last_id = None;
        self.ended_id = None;
    }
}

/// The recorder and the stream it belongs to.
type RecorderSlot = Arc<Mutex<Option<(u32, Arc<Recorder>)>>>;

/// The webcam device being fed, and the camera stream it takes. Never the phone's screen: only
/// `follow_webcam` sets the id, from a camera stream.
#[derive(Default)]
struct WebcamSlot {
    stream: Option<u32>,
    webcam: Option<Arc<Webcam>>,
}

impl Inner {
    /// The view ends or starts again: nothing may stay pressed on the phone.
    fn lift_finger(&mut self) {
        if let (Some(up), Some(a)) = (self.finger.lift(), &self.adb) {
            a.send(up);
        }
    }

    /// The camera quality in use: the user's, or a smaller one this link can carry.
    fn sent_quality(&self) -> CameraQuality {
        let limit = self.size_limit.unwrap_or(CameraQuality::Max);
        if limit.index() < self.camera_quality.index() { limit } else { self.camera_quality }
    }
}

/// What `follow_webcam` last asked for.
#[derive(Default)]
struct WebcamWish {
    device: Option<PathBuf>,
    gen: u64,
}

/// Receives the core's video callbacks on its threads.
struct Sink {
    feed: Arc<Mutex<Feed>>,
    /// Cleared, under the feed's lock, when the client is let go. Stream ids do not tell phones
    /// apart: every phone counts from 1.
    live: Arc<AtomicBool>,
    states: async_channel::Sender<(Arc<AtomicBool>, WirelessStreamState)>,
    /// The recording, fed the same frames as the decoder.
    recorder: RecorderSlot,
    webcam: Arc<Mutex<WebcamSlot>>,
    /// Asks for a keyframe on the main thread.
    needs_keyframe: async_channel::Sender<()>,
}

impl VideoFrameListener for Sink {
    fn on_video_frame(&self, frame: VideoFrame) {
        if !self.live.load(Ordering::Acquire) {
            return;
        }
        let rec = video::lock(&self.recorder).clone();
        if let Some((_, r)) = rec.filter(|(id, _)| *id == frame.stream_id && !frame.is_end_of_stream) {
            r.push_video(&Unit {
                data: &frame.data,
                pts_us: frame.pts_us,
                keyframe: frame.is_keyframe,
                config: frame.is_config,
                rotation: frame.rotation,
            });
        }
        let webcam = {
            let w = video::lock(&self.webcam);
            w.webcam.clone().filter(|_| w.stream == Some(frame.stream_id) && !frame.is_end_of_stream)
        };
        if webcam.is_some_and(|w| w.push(&frame.data, frame.is_keyframe, frame.is_config, frame.rotation)) {
            let _ = self.needs_keyframe.try_send(());
        }
        let input = {
            let mut f = video::lock(&self.feed);
            if !self.live.load(Ordering::Acquire) || frame.is_end_of_stream || f.ended_id == Some(frame.stream_id) {
                return;
            }
            f.last_id = Some(frame.stream_id);
            if frame.is_config && !frame.is_keyframe {
                f.config = Some(frame.data.clone());
            }
            if !frame.is_config || frame.is_keyframe {
                f.link.on_frame(Instant::now(), frame.pts_us);
            }
            f.input.clone()
        };
        if let Some(input) = input {
            input.push(AccessUnit {
                pts_us: frame.pts_us,
                keyframe: frame.is_keyframe,
                config: frame.is_config,
                rotation: frame.rotation,
                data: frame.data,
            });
        }
    }

    fn on_stream_state(&self, state: WirelessStreamState) {
        let _ = self.states.try_send((Arc::clone(&self.live), state));
    }
}

struct Subscription {
    sub: Arc<VideoSubscription>,
    live: Arc<AtomicBool>,
    client: Arc<ConduitClient>,
}

impl Subscription {
    /// Ends it: nothing it still delivers is seen, and the next phone's stream ids start afresh.
    fn cut(self, feed: &Mutex<Feed>) {
        {
            let mut f = video::lock(feed);
            self.live.store(false, Ordering::Release);
            f.forget_ids();
        }
        self.sub.cancel();
    }
}

struct Inner {
    phase: Phase,
    kind: Option<WirelessStreamKind>,
    pending_kind: Option<WirelessStreamKind>,
    stream_id: Option<u32>,
    status: Option<String>,
    ended: Option<String>,
    input_available: bool,
    torch_available: bool,
    max_zoom: f64,
    lens: WirelessLens,
    zoom: f64,
    torch: bool,
    /// `None` follows the phone's gravity sensor.
    orientation: Option<u16>,
    geometry: Option<VideoGeometry>,
    stats: Stats,
    stats_gen: u64,
    update_gen: u64,
    gate: StartGate,
    throttle: KeyframeThrottle,
    connected: bool,
    subscription: Option<Subscription>,
    /// Counts dropped links; a timer of an older one is void.
    drop_gen: u64,
    /// Nobody can see the picture: it is not decoded.
    paused: bool,
    /// Decodes and draws the stream on screen; made when it starts, gone when it ends.
    pipeline: Option<Pipeline>,
    pipeline_gen: u64,
    /// Follows how well the link carries the stream.
    rate: RateControl,
    /// Interruptions of the picture the rate control already knows of.
    interruptions: u64,
    /// Bit rate this link was found to carry (bit/s), when that is less than the choice. Kept
    /// while the phone stays connected.
    link_limit: Option<u32>,
    /// Bigger camera pictures than this kept coming late.
    size_limit: Option<CameraQuality>,
    size_guard: Adapt,
    lighter_at: Option<Instant>,
    /// Mirror input over adb (no accessibility service needed), when adb reaches the phone.
    adb: Option<Rc<AdbInput>>,
    adb_retry_at: Option<Instant>,
    /// The live adb touch.
    finger: Finger,
    /// What the running mirror was asked for, before the link lowered it.
    mirror_config: Option<WirelessMirrorConfig>,
    camera_quality: CameraQuality,
    take: Option<Take>,
    /// A recording is being started or finished.
    rec_busy: bool,
    /// Start recording as soon as the camera streams (the Record button with no camera on).
    record_when_live: bool,
    last_saved: Option<PathBuf>,
}

/// The wireless Phone Screen / Phone Camera controller. Create once per app with
/// [`WirelessVideo::new`] and keep the `Rc`.
pub struct WirelessVideo {
    ctx: Ctx,
    inner: RefCell<Inner>,
    me: Weak<WirelessVideo>,
    states_tx: async_channel::Sender<(Arc<AtomicBool>, WirelessStreamState)>,
    video_tx: async_channel::Sender<(u64, video::Event)>,
    feed: Arc<Mutex<Feed>>,
    recorder: RecorderSlot,
    webcam: Arc<Mutex<WebcamSlot>>,
    webcam_wish: RefCell<WebcamWish>,
    /// The file being written to its end.
    finishing: RefCell<std::sync::Weak<Recorder>>,
    needs_keyframe: async_channel::Sender<()>,
    observers: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl WirelessVideo {
    pub fn new(ctx: &Ctx) -> Rc<WirelessVideo> {
        let (states_tx, states_rx) = async_channel::unbounded::<(Arc<AtomicBool>, WirelessStreamState)>();
        let (video_tx, video_rx) = async_channel::unbounded::<(u64, video::Event)>();
        let (needs_keyframe, keyframe_rx) = async_channel::bounded::<()>(1);
        let connected = ctx.state.with(|d| d.is_active());
        let (lens, view) = {
            let st = ctx.settings.borrow();
            (lens_of(prefs::camera_facing(&st.extra)), prefs::camera_view(&st.extra))
        };
        let this = Rc::new_cyclic(|me| WirelessVideo {
            ctx: ctx.clone(),
            inner: RefCell::new(Inner {
                phase: Phase::Idle,
                kind: None,
                pending_kind: None,
                stream_id: None,
                status: None,
                ended: None,
                input_available: false,
                torch_available: false,
                max_zoom: 1.0,
                lens,
                zoom: view.zoom,
                torch: view.torch,
                orientation: view.orientation,
                geometry: None,
                stats: Stats::default(),
                stats_gen: 0,
                update_gen: 0,
                gate: StartGate::default(),
                throttle: KeyframeThrottle::default(),
                connected,
                subscription: None,
                drop_gen: 0,
                paused: false,
                pipeline: None,
                pipeline_gen: 0,
                rate: RateControl::new(view.quality.bitrate_bps()),
                interruptions: 0,
                link_limit: None,
                size_limit: None,
                size_guard: Adapt::default(),
                lighter_at: None,
                adb: None,
                adb_retry_at: None,
                finger: Finger::default(),
                mirror_config: None,
                camera_quality: view.quality,
                take: None,
                rec_busy: false,
                record_when_live: false,
                last_saved: None,
            }),
            me: me.clone(),
            states_tx,
            video_tx,
            feed: Arc::default(),
            recorder: Arc::new(Mutex::new(None)),
            webcam: Arc::default(),
            webcam_wish: RefCell::default(),
            finishing: RefCell::default(),
            needs_keyframe,
            observers: RefCell::new(Vec::new()),
        });

        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while keyframe_rx.recv().await.is_ok() {
                let Some(this) = weak.upgrade() else { break };
                this.request_keyframe();
            }
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok((live, s)) = states_rx.recv().await {
                let Some(this) = weak.upgrade() else { break };
                if live.load(Ordering::Acquire) {
                    this.received(s);
                }
            }
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok((gen, ev)) = video_rx.recv().await {
                let Some(this) = weak.upgrade() else { break };
                if this.inner.borrow().pipeline_gen == gen {
                    this.video_event(ev);
                }
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d, changes| {
            if changes.contains(Changes::SESSION) {
                if let Some(this) = weak.upgrade() {
                    this.connection_changed(d.is_active());
                }
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            if let crate::client::HubEvent::ClientChanged(alive) = ev {
                if let Some(this) = weak.upgrade() {
                    if *alive {
                        this.attach();
                    } else {
                        this.detach();
                    }
                }
            }
        });
        this.attach();
        this
    }

    pub fn phase(&self) -> Phase {
        self.inner.borrow().phase
    }

    pub fn kind(&self) -> Option<WirelessStreamKind> {
        self.inner.borrow().kind
    }

    /// The last status or error line (never phone content).
    pub fn status_line(&self) -> Option<String> {
        self.inner.borrow().status.clone()
    }

    pub fn is_active(&self, k: WirelessStreamKind) -> bool {
        let i = self.inner.borrow();
        i.phase != Phase::Idle && i.kind == Some(k)
    }

    /// Why the last stream ended, until the next start.
    pub fn ended(&self) -> Option<String> {
        self.inner.borrow().ended.clone()
    }

    /// The picture; the same object until the stream ends.
    pub fn paintable(&self) -> Option<gdk::Paintable> {
        let i = self.inner.borrow();
        // Before the first picture there is nothing to show.
        i.geometry?;
        i.pipeline.as_ref().map(Pipeline::paintable)
    }

    /// The current picture, upright, in main memory.
    pub fn picture(&self) -> Option<gdk::Texture> {
        self.inner.borrow().pipeline.as_ref().and_then(Pipeline::snapshot)
    }

    /// (torch works on this lens, largest zoom), as the phone reports them.
    pub fn camera_limits(&self) -> (bool, f64) {
        let i = self.inner.borrow();
        (i.torch_available, i.max_zoom)
    }

    /// Lens, zoom and torch as they are asked for.
    pub fn camera_state(&self) -> (WirelessLens, f64, bool) {
        let i = self.inner.borrow();
        (i.lens, i.zoom, i.torch)
    }

    /// The turn the user locked the camera picture to; `None` follows gravity.
    pub fn orientation(&self) -> Option<u16> {
        self.inner.borrow().orientation
    }

    /// Stops decoding while nobody can see the picture. The stream itself goes on, so that no new
    /// consent is needed; a recording gets everything.
    pub fn set_paused(&self, on: bool) {
        let input = {
            let mut i = self.inner.borrow_mut();
            if std::mem::replace(&mut i.paused, on) == on {
                return;
            }
            let Some(p) = &i.pipeline else { return };
            let input = (!on).then(|| {
                p.reset(Codec::H264, true);
                p.input()
            });
            i.throttle.reset();
            input
        };
        video::lock(&self.feed).input = input;
        if on {
            self.record_unseen();
        } else {
            self.request_keyframe();
        }
    }

    /// A recording that waits for the first picture begins with the stream when no picture is made,
    /// because nobody can see it.
    fn record_unseen(&self) {
        let now = {
            let mut i = self.inner.borrow_mut();
            i.paused && i.phase == Phase::Streaming && i.stream_id.is_some() && std::mem::take(&mut i.record_when_live)
        };
        if now {
            self.start_recording();
        }
    }

    /// Frames per second really drawn (0 when idle or not on screen).
    pub fn fps(&self) -> u32 {
        whole(self.inner.borrow().stats.presented_fps)
    }

    /// What the video path measured over the last second (decoder, frame rates, latency).
    pub fn video_stats(&self) -> Stats {
        self.inner.borrow().stats.clone()
    }

    /// The bit rate (bit/s) this link was found to carry when it is below the user's choice: the
    /// camera already uses it, the mirror will at its next start.
    pub fn link_limit(&self) -> Option<u32> {
        self.inner.borrow().link_limit
    }

    /// What the in-app mirror asks the phone for with the current settings.
    pub fn mirror_quality(&self) -> super::MirrorQuality {
        let st = self.ctx.settings.borrow();
        let mut q = super::mirror_quality(
            prefs::preset_from_key(&st.mirror_preset),
            st.mirror_bit_rate_mbps,
            mirror_prefs::basic_fps(&st),
            !self.over_wifi(),
            self.link_limit(),
        );
        q.max_edge = mirror_prefs::basic_edge(&st, q.max_edge);
        q
    }

    /// The upright picture size, e.g. "1600×720", once a picture arrived.
    pub fn resolution(&self) -> Option<String> {
        self.inner.borrow().geometry.map(|g| g.resolution_label())
    }

    pub fn toggle_mirror(&self) {
        if self.is_active(WirelessStreamKind::Mirror) {
            self.stop();
        } else {
            self.start_mirror();
        }
    }

    pub fn toggle_camera(&self) {
        if self.is_active(WirelessStreamKind::Camera) {
            self.stop();
        } else {
            self.start_camera();
        }
    }

    // MARK: Client attach / detach

    /// Subscribes to the core's video feed for the current client (one subscription per client:
    /// the core's video queue has a single consumer).
    fn attach(&self) {
        let Some(client) = self.ctx.hub.client() else { return };
        {
            let i = self.inner.borrow();
            if let Some(s) = &i.subscription {
                if Arc::ptr_eq(&s.client, &client) {
                    return;
                }
            }
        }
        let old = self.inner.borrow_mut().subscription.take();
        if let Some(old) = old {
            old.cut(&self.feed);
        }
        let live = Arc::new(AtomicBool::new(true));
        let sink = Arc::new(Sink {
            feed: Arc::clone(&self.feed),
            live: Arc::clone(&live),
            states: self.states_tx.clone(),
            recorder: Arc::clone(&self.recorder),
            webcam: Arc::clone(&self.webcam),
            needs_keyframe: self.needs_keyframe.clone(),
        });
        let sub = client.subscribe_video_frames(sink);
        self.inner.borrow_mut().subscription = Some(Subscription { sub, live, client });
    }

    /// The client was shut down (R-01): end any stream locally and let go of the client.
    fn detach(&self) {
        if self.phase() != Phase::Idle {
            self.end_locally(Some("Phone disconnected".to_owned()));
        }
        let old = {
            let mut i = self.inner.borrow_mut();
            i.update_gen += 1;
            i.subscription.take()
        };
        if let Some(old) = old {
            old.cut(&self.feed);
        }
    }

    fn connection_changed(&self, active: bool) {
        let was = std::mem::replace(&mut self.inner.borrow_mut().connected, active);
        if was == active {
            return;
        }
        // The next connection may take another route.
        {
            let mut i = self.inner.borrow_mut();
            i.link_limit = None;
            i.size_limit = None;
        }
        if active {
            video::lock(&self.feed).forget_ids();
        }
        if active {
            self.resume();
        } else if self.phase() != Phase::Idle {
            self.link_dropped();
        }
    }

    /// The link is gone, maybe only for a moment.
    fn link_dropped(&self) {
        // Its frames are over; the next connection's streams get new ids.
        self.stop_recording();
        let gen = {
            let mut i = self.inner.borrow_mut();
            if i.phase == Phase::Reconnecting {
                return;
            }
            i.phase = Phase::Reconnecting;
            i.stream_id = None;
            i.lift_finger();
            i.status = None;
            i.gate.end();
            i.update_gen += 1;
            i.drop_gen += 1;
            i.drop_gen
        };
        let weak = self.me.clone();
        glib::timeout_add_local_once(RESUME, move || {
            let Some(this) = weak.upgrade() else { return };
            let over = {
                let i = this.inner.borrow();
                i.phase == Phase::Reconnecting && i.drop_gen == gen
            };
            if over {
                this.end_locally(Some("The connection to the phone was lost.".to_owned()));
            }
        });
        self.refresh();
    }

    /// The phone is back: the same stream again, without a stop, which would end the consent.
    fn resume(&self) {
        let kind = {
            let i = self.inner.borrow();
            if i.phase != Phase::Reconnecting {
                return;
            }
            i.kind
        };
        match kind {
            Some(WirelessStreamKind::Camera) => self.start_camera(),
            Some(WirelessStreamKind::Mirror) => self.start_mirror(),
            None => {}
        }
    }

    /// Starts decoding for a new stream. Whatever goes wrong arrives as `Event::Failed`.
    /// `keep` goes on in the running one, with its last picture up until the first new one.
    fn open_pipeline(&self, keep: bool) {
        let kept = {
            let i = self.inner.borrow();
            let p = i.pipeline.as_ref().filter(|_| keep);
            if let Some(p) = p {
                p.reset(Codec::H264, true);
            }
            p.map(|p| (!i.paused).then(|| p.input()))
        };
        if let Some(input) = kept {
            let mut f = video::lock(&self.feed);
            // What is left of the old stream is not for the new one.
            f.ended_id = f.last_id;
            f.input = input;
            f.link = LinkMonitor::default();
            return;
        }
        self.close_pipeline();
        let gen = {
            let mut i = self.inner.borrow_mut();
            i.paused = false;
            i.pipeline_gen
        };
        let tx = self.video_tx.clone();
        let pipeline = Pipeline::new(Codec::H264, Options::from_env(), move |ev| {
            let _ = tx.try_send((gen, ev));
        });
        {
            let mut f = video::lock(&self.feed);
            f.input = Some(pipeline.input());
            f.link = LinkMonitor::default();
        }
        self.inner.borrow_mut().pipeline = Some(pipeline);
    }

    fn close_pipeline(&self) {
        {
            let mut f = video::lock(&self.feed);
            f.input = None;
            f.config = None;
            f.ended_id = f.last_id;
        }
        let old = {
            let mut i = self.inner.borrow_mut();
            i.pipeline_gen += 1;
            i.pipeline.take()
        };
        drop(old);
    }

    // MARK: Start / stop

    pub fn start_camera(&self) {
        if !self.can_start(WirelessStreamKind::Camera) {
            return;
        }
        // The remembered lens (shared with the scrcpy camera) and view settings.
        {
            let (facing, view) = {
                let st = self.ctx.settings.borrow();
                (prefs::camera_facing(&st.extra), prefs::camera_view(&st.extra))
            };
            let mut i = self.inner.borrow_mut();
            i.camera_quality = view.quality;
            i.rate = RateControl::new(i.sent_quality().bitrate_bps());
            i.link_limit = None;
            i.size_guard = Adapt::default();
            i.lens = lens_of(facing);
            i.zoom = view.zoom;
            i.torch = view.torch;
            i.orientation = view.orientation;
        }
        let token = self.begin(WirelessStreamKind::Camera);
        let config = {
            let i = self.inner.borrow();
            WirelessCameraConfig {
                lens: i.lens,
                max_edge: i.sent_quality().max_edge(),
                fps: CAMERA_FPS,
                bitrate_bps: i.sent_quality().bitrate_bps(),
                zoom: i.zoom.max(1.0) as f32,
                torch: i.torch && i.lens == WirelessLens::Back,
                rotation_lock: i.orientation,
            }
        };
        let weak = self.me.clone();
        self.ctx.hub.call(
            move |c| async move { c.start_wireless_camera(config).await },
            move |r| {
                if let Some(this) = weak.upgrade() {
                    this.start_result(r, WirelessStreamKind::Camera, token);
                }
            },
        );
    }

    /// What the saved settings ask of the phone's screen over this link.
    fn wanted_mirror(&self) -> WirelessMirrorConfig {
        let st = self.ctx.settings.borrow();
        let mut c = super::mirror_config(
            prefs::preset_from_key(&st.mirror_preset),
            st.mirror_bit_rate_mbps,
            mirror_prefs::basic_fps(&st),
            !self.over_wifi(),
        );
        c.max_edge = mirror_prefs::basic_edge(&st, c.max_edge);
        c
    }

    /// The saved settings changed: the mirror starts again when that asks for another stream (a
    /// restart ends a recording, and most edits change nothing within this view's limits).
    pub fn apply_mirror_quality(&self) {
        let running = self.is_active(WirelessStreamKind::Mirror) && self.phase() == Phase::Streaming;
        if running && self.inner.borrow().mirror_config != Some(self.wanted_mirror()) {
            self.start_mirror();
        }
    }

    pub fn start_mirror(&self) {
        if !self.can_start(WirelessStreamKind::Mirror) {
            return;
        }
        let token = self.begin(WirelessStreamKind::Mirror);
        let mut config = self.wanted_mirror();
        {
            let mut i = self.inner.borrow_mut();
            i.mirror_config = Some(config);
            let chosen = config.bitrate_bps;
            config.bitrate_bps = i.link_limit.map_or(chosen, |l| l.min(chosen));
            i.rate = RateControl::advice(chosen, config.bitrate_bps);
        }
        self.ensure_adb_input();
        let weak = self.me.clone();
        self.ctx.hub.call(
            move |c| async move { c.start_wireless_mirror(config).await },
            move |r| {
                if let Some(this) = weak.upgrade() {
                    this.start_result(r, WirelessStreamKind::Mirror, token);
                }
            },
        );
    }

    fn can_start(&self, k: WirelessStreamKind) -> bool {
        let connected = self.inner.borrow().connected;
        if !connected || !self.ctx.hub.has_client() {
            self.set_status("Connect your phone first");
            self.ctx.toast("Connect your phone first");
            return false;
        }
        if !super::BUILT_IN {
            let why = "This build has no video decoder".to_owned();
            // Don't make the phone capture video nobody can see.
            if self.phase() != Phase::Idle {
                self.stop();
            }
            {
                let mut i = self.inner.borrow_mut();
                i.kind = Some(k);
                i.status = Some(why.clone());
                i.ended = Some(why);
            }
            self.refresh();
            return false;
        }
        self.attach();
        true
    }

    pub fn stop(&self) {
        let k = {
            let mut i = self.inner.borrow_mut();
            // The next start tries the chosen size again.
            i.size_limit = None;
            i.kind.or(i.pending_kind)
        };
        if let Some(k) = k {
            self.send_stop(k);
        }
        self.end_locally(None);
    }

    fn send_stop(&self, k: WirelessStreamKind) {
        if !self.inner.borrow().connected {
            return;
        }
        match k {
            WirelessStreamKind::Camera => self.ctx.hub.call(|c| async move { c.stop_wireless_camera().await }, |_| {}),
            WirelessStreamKind::Mirror => self.ctx.hub.call(|c| async move { c.stop_wireless_mirror().await }, |_| {}),
        }
    }

    fn stop_if_unwanted(&self, k: WirelessStreamKind, phase_is_stopped: bool) {
        let action = {
            let i = self.inner.borrow();
            let idle = i.phase == Phase::Idle;
            let current = if idle { None } else { i.kind.or(i.pending_kind) };
            unwanted_action(k, phase_is_stopped, idle, current)
        };
        if action == UnwantedAction::Stop {
            self.send_stop(k);
        }
    }

    fn begin(&self, k: WirelessStreamKind) -> u64 {
        let old = {
            let i = self.inner.borrow();
            (i.phase != Phase::Idle).then(|| i.kind.or(i.pending_kind)).flatten()
        };
        // The same stream again (another quality, the link came back): the phone replaces it by
        // itself. A stop would make it ask for screen sharing once more.
        let same = old == Some(k);
        if same {
            self.stop_recording();
        } else if let Some(old) = old {
            self.send_stop(old);
            self.end_locally(None);
        }
        let token = {
            let mut i = self.inner.borrow_mut();
            let token = i.gate.begin();
            i.pending_kind = Some(k);
            i.kind = Some(k);
            i.stream_id = None;
            i.phase = Phase::Starting;
            i.status = Some("Connecting…".to_owned());
            i.ended = None;
            i.throttle.reset();
            i.drop_gen += 1;
            i.lift_finger();
            if !same {
                i.geometry = None;
            }
            token
        };
        self.open_pipeline(same);
        self.start_stats_timer();
        self.refresh();
        token
    }

    fn start_result(&self, r: Result<WirelessStreamInfo, ConduitError>, k: WirelessStreamKind, token: u64) {
        match r {
            Ok(info) => {
                let current = {
                    let mut i = self.inner.borrow_mut();
                    i.gate.settle(token) && i.phase != Phase::Idle
                };
                if !current {
                    // Stale: an older start, or one the user already stopped. Don't orphan it.
                    self.stop_if_unwanted(k, info.phase == WirelessStreamPhase::Stopped);
                    return;
                }
                self.inner.borrow_mut().stream_id = Some(info.stream_id);
                self.apply_phase(info.phase);
            }
            Err(e) => {
                // A late failure of an older start must not reset the newer stream (F-24).
                if !self.inner.borrow_mut().gate.settle(token) {
                    return;
                }
                self.end_locally(Some(error_message(&e)));
            }
        }
    }

    fn end_locally(&self, message: Option<String>) {
        {
            let mut i = self.inner.borrow_mut();
            i.phase = Phase::Idle;
            i.pending_kind = None;
            i.gate.end();
            i.stream_id = None;
            i.lift_finger();
            i.record_when_live = false;
            i.stats_gen += 1;
            i.stats = Stats::default();
            i.geometry = None;
            i.paused = false;
            i.drop_gen += 1;
            i.update_gen += 1;
            i.status = message.clone();
            if message.is_some() {
                i.ended = message;
            }
        };
        // A recording ends with its stream (the file is finished and checked).
        self.stop_recording();
        self.close_pipeline();
        self.refresh();
    }

    // MARK: Phone state

    fn received(&self, s: WirelessStreamState) {
        enum Next {
            Unwanted,
            Accept,
        }
        let next = {
            let mut i = self.inner.borrow_mut();
            match i.stream_id {
                Some(id) if id == s.stream_id => Next::Accept,
                Some(_) => Next::Unwanted,
                None => {
                    // The first push of the stream just asked for can beat the RPC reply.
                    if i.phase != Phase::Idle && i.pending_kind == Some(s.kind) {
                        i.stream_id = Some(s.stream_id);
                        Next::Accept
                    } else {
                        Next::Unwanted
                    }
                }
            }
        };
        if let Next::Unwanted = next {
            self.stop_if_unwanted(s.kind, s.phase == WirelessStreamPhase::Stopped);
            return;
        }
        {
            let mut i = self.inner.borrow_mut();
            i.input_available = s.input_available;
            i.torch_available = s.torch_available;
            i.max_zoom = f64::from(s.max_zoom).max(1.0);
            if i.zoom > i.max_zoom {
                i.zoom = i.max_zoom;
            }
            if s.kind == WirelessStreamKind::Camera {
                i.lens = s.lens;
            }
        }
        if s.phase == WirelessStreamPhase::Stopped {
            self.end_locally(reason_message(s.reason).map(str::to_owned));
            return;
        }
        self.apply_phase(s.phase);
    }

    fn apply_phase(&self, p: WirelessStreamPhase) {
        {
            let mut i = self.inner.borrow_mut();
            match p {
                WirelessStreamPhase::Starting => {
                    i.phase = Phase::Starting;
                    i.status = Some("Starting on phone…".to_owned());
                }
                WirelessStreamPhase::AwaitingConsent => {
                    i.phase = Phase::AwaitingConsent;
                    i.status = Some(if i.kind == Some(WirelessStreamKind::Mirror) {
                        "Allow screen sharing on your phone to start mirroring".to_owned()
                    } else {
                        "Tap the Conduit notification on your phone to start the camera".to_owned()
                    });
                }
                WirelessStreamPhase::Streaming => {
                    i.phase = Phase::Streaming;
                    i.status = None;
                }
                WirelessStreamPhase::Stopped => {}
            }
        }
        if p == WirelessStreamPhase::Stopped {
            self.end_locally(None);
        } else {
            self.refresh();
            self.record_unseen();
        }
    }

    // MARK: Video

    fn video_event(&self, ev: video::Event) {
        match ev {
            video::Event::Format(f) => self.picture_format(f),
            video::Event::NeedKeyframe => self.request_keyframe(),
            // `video_stats` names it.
            video::Event::Decoder { .. } => {}
            video::Event::Failed(why) => {
                if self.phase() == Phase::Idle {
                    return;
                }
                // Don't make the phone capture video nobody can see.
                let k = self.kind();
                if let Some(k) = k {
                    self.send_stop(k);
                }
                self.end_locally(Some(why));
            }
        }
    }

    /// The stream's first picture is about to show, or its size or rotation changed.
    fn picture_format(&self, f: VideoFormat) {
        let geometry = VideoGeometry::new(f64::from(f.width), f64::from(f.height), i64::from(f.rotation));
        {
            let mut i = self.inner.borrow_mut();
            if matches!(i.phase, Phase::Idle | Phase::Reconnecting) {
                return;
            }
            i.ended = None;
            i.geometry = Some(geometry);
            if i.phase != Phase::Streaming {
                i.phase = Phase::Streaming;
                i.status = None;
            }
        }
        self.refresh();
        let record_now = std::mem::take(&mut self.inner.borrow_mut().record_when_live);
        if record_now {
            self.start_recording();
        }
    }

    /// At most one request per 500 ms, only for the stream on screen.
    fn request_keyframe(&self) {
        let id = {
            let mut i = self.inner.borrow_mut();
            let Some(current) = i.stream_id else { return };
            if !i.throttle.allow(Instant::now()) {
                return;
            }
            current
        };
        self.ctx.hub.call(move |c| async move { c.request_wireless_keyframe(id).await }, |_| {});
    }

    fn start_stats_timer(&self) {
        let gen = {
            let mut i = self.inner.borrow_mut();
            i.stats_gen += 1;
            i.stats = Stats::default();
            i.interruptions = 0;
            i.stats_gen
        };
        let weak = self.me.clone();
        glib::timeout_add_seconds_local(1, move || {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            {
                let mut i = this.inner.borrow_mut();
                if i.stats_gen != gen {
                    return glib::ControlFlow::Break;
                }
                i.stats = i.pipeline.as_ref().map(|p| p.stats()).unwrap_or_default();
            }
            this.follow_link();
            // The bridge stays up while the phone is being controlled through it.
            this.note_bridge_activity();
            this.refresh();
            glib::ControlFlow::Continue
        });
    }

    /// Once a second: a link that falls behind gets a lower bit rate, a good one gets it back.
    fn follow_link(&self) {
        let late = video::lock(&self.feed).link.take();
        let camera = {
            let mut i = self.inner.borrow_mut();
            let total = i.stats.interruptions;
            let new = total.saturating_sub(std::mem::replace(&mut i.interruptions, total));
            let new = u32::try_from(new).unwrap_or(u32::MAX);
            let camera = i.kind == Some(WirelessStreamKind::Camera);
            // A lower bit rate comes first; when that did not help the picture gets smaller. A
            // recording is not cut for it.
            if camera && i.phase == Phase::Streaming && i.take.is_none() {
                let smaller = i.sent_quality().smaller();
                if let Some(step) = i.size_guard.tick(Instant::now(), late, smaller.is_some()) {
                    i.size_limit = match step {
                        Step::Down => smaller,
                        Step::Up => i.sent_quality().bigger(),
                    };
                    // Starting again forgets it otherwise.
                    let guard = i.size_guard.clone();
                    drop(i);
                    self.start_camera();
                    self.inner.borrow_mut().size_guard = guard;
                    return;
                }
            }
            if i.phase != Phase::Streaming || i.rate.tick(Instant::now(), late, new).is_none() {
                return;
            }
            i.link_limit = i.rate.is_reduced().then(|| i.rate.current());
            i.kind == Some(WirelessStreamKind::Camera)
        };
        if camera {
            self.schedule_update(true);
        }
    }

    // MARK: Camera controls

    /// Saves the camera view settings (zoom, torch, quality, orientation) for the next start of
    /// either camera route. The lens is saved with the scrcpy camera's facing key.
    fn save_camera_view(&self) {
        let view = {
            let i = self.inner.borrow();
            CameraView { zoom: i.zoom, torch: i.torch, quality: i.camera_quality, orientation: i.orientation }
        };
        let same = prefs::camera_view(&self.ctx.settings.borrow().extra) == view;
        if !same {
            self.ctx.update_settings(move |s| prefs::write_camera_view(&mut s.extra, &view));
        }
    }

    pub fn flip_lens(&self) {
        let lens = {
            let mut i = self.inner.borrow_mut();
            i.lens = if i.lens == WirelessLens::Back { WirelessLens::Front } else { WirelessLens::Back };
            i.lens
        };
        let facing = facing_of(lens);
        if prefs::camera_facing(&self.ctx.settings.borrow().extra) != facing {
            self.ctx.update_settings(move |s| prefs::write_camera_facing(&mut s.extra, facing));
        }
        self.schedule_update(true);
    }

    pub fn set_torch(&self, on: bool) {
        let changed = std::mem::replace(&mut self.inner.borrow_mut().torch, on) != on;
        if changed {
            self.save_camera_view();
            self.schedule_update(true);
        }
    }

    pub fn set_zoom(&self, zoom: f64) {
        let changed = {
            let mut i = self.inner.borrow_mut();
            let z = if zoom.is_finite() { zoom.clamp(1.0, i.max_zoom) } else { 1.0 };
            std::mem::replace(&mut i.zoom, z) != z
        };
        if changed {
            self.schedule_update(false);
        }
    }

    /// `None` = follow gravity, else 0 / 90 / 180 / 270.
    pub fn set_orientation(&self, lock: Option<u16>) {
        let changed = std::mem::replace(&mut self.inner.borrow_mut().orientation, lock) != lock;
        if changed {
            self.save_camera_view();
            self.schedule_update(true);
        }
    }

    /// The camera picture quality. The phone fixes the size when the stream starts, so the stream
    /// starts again under the last picture; while recording that waits and only the bit rate changes.
    pub fn set_camera_quality(&self, q: CameraQuality) {
        let (changed, live) = {
            let mut i = self.inner.borrow_mut();
            let changed = std::mem::replace(&mut i.camera_quality, q) != q;
            if changed && i.kind == Some(WirelessStreamKind::Camera) {
                i.rate = RateControl::new(q.bitrate_bps());
                i.link_limit = None;
            }
            i.size_limit = None;
            (changed, i.kind == Some(WirelessStreamKind::Camera) && i.phase != Phase::Idle)
        };
        if !changed {
            return;
        }
        self.save_camera_view();
        if live {
            if self.is_recording() {
                self.schedule_update(true);
            } else {
                self.start_camera();
            }
        }
    }

    /// The smaller size the camera runs at because the chosen one kept coming late.
    pub fn camera_limit(&self) -> Option<CameraQuality> {
        let i = self.inner.borrow();
        i.size_limit.filter(|_| i.sent_quality() != i.camera_quality)
    }

    pub fn camera_quality(&self) -> CameraQuality {
        self.inner.borrow().camera_quality
    }

    fn schedule_update(&self, immediate: bool) {
        let (gen, update) = {
            let mut i = self.inner.borrow_mut();
            if i.kind != Some(WirelessStreamKind::Camera) || i.phase == Phase::Idle {
                return;
            }
            i.update_gen += 1;
            let update = WirelessCameraUpdate {
                lens: i.lens,
                zoom: i.zoom.clamp(1.0, i.max_zoom) as f32,
                torch: i.torch && i.torch_available && i.lens == WirelessLens::Back,
                bitrate_bps: i.rate.current(),
                rotation_lock: i.orientation,
            };
            (i.update_gen, update)
        };
        let weak = self.me.clone();
        let send = move || {
            let Some(this) = weak.upgrade() else { return };
            if this.inner.borrow().update_gen != gen {
                return;
            }
            // Slider drags settle here: remember the zoom for the next start.
            this.save_camera_view();
            let weak = this.me.clone();
            this.ctx.hub.call(
                move |c| async move { c.update_wireless_camera(update).await },
                move |r| {
                    if let (Err(e), Some(this)) = (r, weak.upgrade()) {
                        this.set_status(&error_message(&e));
                    }
                },
            );
        };
        if immediate {
            send();
        } else {
            glib::timeout_add_local_once(UPDATE_COALESCE, send);
        }
        self.refresh();
    }

    // MARK: Recording

    pub fn is_recording(&self) -> bool {
        self.inner.borrow().take.is_some()
    }

    /// Seconds since the recording started and the size of its file.
    pub fn recording_progress(&self) -> Option<(f64, u64)> {
        let i = self.inner.borrow();
        let t = i.take.as_ref()?;
        // One stat a second; nothing of the file is read.
        let bytes = std::fs::metadata(&t.path).map(|m| m.len()).unwrap_or(0);
        Some((t.started.elapsed().as_secs_f64(), bytes))
    }

    /// A recording is being started or finished.
    pub fn recording_busy(&self) -> bool {
        let i = self.inner.borrow();
        i.rec_busy || i.record_when_live
    }

    pub fn toggle_recording(&self) {
        if self.is_recording() {
            self.stop_recording();
        } else if self.phase() != Phase::Idle {
            self.start_recording();
        }
    }

    /// The camera that is starting is recorded from its first picture on.
    pub fn record_when_live(&self) {
        if self.phase() == Phase::Streaming {
            return self.start_recording();
        }
        self.inner.borrow_mut().record_when_live = true;
        self.refresh();
    }

    /// Starts recording the stream to a new file in the recording folder (no re-encode).
    pub fn start_recording(&self) {
        let (stream_id, camera) = {
            let i = self.inner.borrow();
            if i.take.is_some() || i.rec_busy || i.phase == Phase::Idle {
                return;
            }
            if i.phase != Phase::Streaming {
                drop(i);
                self.inner.borrow_mut().record_when_live = true;
                return self.refresh();
            }
            let Some(id) = i.stream_id else { return };
            (id, i.kind == Some(WirelessStreamKind::Camera))
        };
        let settings = prefs::recording_settings(&self.ctx.settings.borrow().extra);
        let dir = prefs::recording_dir(&settings);
        let format = settings.format;
        self.inner.borrow_mut().rec_busy = true;
        self.refresh();
        let weak = self.me.clone();
        self.ctx.hub.spawn_blocking(
            move || -> Result<(PathBuf, Recorder), String> {
                let path = crate::scrcpy_ui::camera::pick_named(&dir, format, camera)?;
                let r = Recorder::start(&path, Spec { format, codec: Codec::H264, sound: None })?;
                Ok((path, r))
            },
            move |r| {
                let Some(this) = weak.upgrade() else { return };
                this.inner.borrow_mut().rec_busy = false;
                match r {
                    Ok((path, recorder)) => {
                        let still_live = this.inner.borrow().stream_id == Some(stream_id);
                        let recorder = Arc::new(recorder);
                        if still_live {
                            if let Some(c) = video::lock(&this.feed).config.clone() {
                                recorder.prime(c);
                            }
                            *video::lock(&this.recorder) = Some((stream_id, Arc::clone(&recorder)));
                            {
                                let mut i = this.inner.borrow_mut();
                                i.take = Some(Take { path, format, started: Instant::now(), camera });
                                i.throttle.reset();
                            }
                            // The file starts at a key frame.
                            this.request_keyframe();
                        } else {
                            // The stream ended meanwhile: close the empty file.
                            this.ctx.hub.spawn_blocking(
                                move || {
                                    recorder.finish();
                                    let _ = std::fs::remove_file(&path);
                                },
                                |_| {},
                            );
                        }
                        this.refresh();
                    }
                    Err(e) => {
                        this.ctx.toast(&e);
                        this.refresh();
                    }
                }
            },
        );
    }

    /// What still records or is being written, for the app's last moments (`Recorder::finish`).
    pub fn recording_for_quit(&self) -> Option<Arc<Recorder>> {
        let running = video::lock(&self.recorder).take().map(|(_, r)| r);
        running.or_else(|| self.finishing.borrow().upgrade())
    }

    /// Finishes the recording (EOS writes the MP4 index), checks the file, and says where it is.
    pub fn stop_recording(&self) {
        let take = self.inner.borrow_mut().take.take();
        let recorder = video::lock(&self.recorder).take();
        let (Some(take), Some((_, recorder))) = (take, recorder) else { return };
        self.finishing.replace(Arc::downgrade(&recorder));
        self.inner.borrow_mut().rec_busy = true;
        self.refresh();
        let weak = self.me.clone();
        let path = take.path.clone();
        let format = take.format;
        let watched = take.started.elapsed().as_secs_f64();
        self.ctx.hub.spawn_blocking(
            move || {
                recorder.finish();
                let check = crate::scrcpy_ui::recording::check_file(&path, format);
                if check == crate::scrcpy_ui::recording::RecordingCheck::Empty {
                    let _ = std::fs::remove_file(&path);
                }
                (check, LastTake::of(&path, check, watched))
            },
            move |(check, last)| {
                let Some(this) = weak.upgrade() else { return };
                if let (true, Some(last), Some(s)) = (take.camera, last, crate::scrcpy_ui::existing()) {
                    s.camera.keep_last(last);
                }
                this.ctx.toast(&crate::scrcpy_ui::recording::saved_line(&take.path, check));
                {
                    let mut i = this.inner.borrow_mut();
                    i.rec_busy = false;
                    if check.has_file() {
                        i.last_saved = Some(take.path.clone());
                    }
                }
                this.refresh();
            },
        );
    }

    /// The last file this view recorded (to open or reveal it).
    pub fn last_recording(&self) -> Option<PathBuf> {
        self.inner.borrow().last_saved.clone()
    }

    // MARK: Mirror input

    /// Starts (or restarts) the adb input shell when adb reaches the phone (USB serial, or the
    /// armed Wireless scrcpy bridge), and drops it when that route is gone. Cheap to call often.
    pub fn ensure_adb_input(&self) {
        let target = crate::scrcpy_ui::existing().and_then(|s| s.stream_target());
        let adb = self.ctx.adb();
        let (Some(serial), Some(adb)) = (target, adb) else {
            let had = self.inner.borrow_mut().adb.take().is_some();
            if had {
                self.refresh();
            }
            return;
        };
        let start = {
            let i = self.inner.borrow();
            let usable = i
                .adb
                .as_ref()
                .is_some_and(|a| a.serial() == &serial && a.state() != adb_input::State::Dead);
            !usable && i.adb_retry_at.is_none_or(|t| Instant::now() >= t)
        };
        if !start {
            return;
        }
        let shell = AdbInput::start(&self.ctx.hub.runtime(), adb.path().as_path().to_path_buf(), serial).map(Rc::new);
        {
            let mut i = self.inner.borrow_mut();
            i.adb = shell;
            i.adb_retry_at = Some(Instant::now() + ADB_RETRY);
        }
        // The shell answers its probe (screen size) within a moment: show the new route then.
        let weak = self.me.clone();
        let polls = std::cell::Cell::new(0u32);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            polls.set(polls.get() + 1);
            let state = this.inner.borrow().adb.as_ref().map(|a| a.state());
            if state != Some(adb_input::State::Starting) || polls.get() > 40 {
                this.adb_settled();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        self.refresh();
    }

    /// The adb shell answered (or died): learn the phone's aspect, update the view.
    fn adb_settled(&self) {
        let size = self.inner.borrow().adb.as_ref().and_then(|a| a.natural_size());
        if let Some((w, h)) = size {
            let changed = {
                let mut extra = self.ctx.settings.borrow().extra.clone();
                prefs::write_phone_aspect(&mut extra, f64::from(w), f64::from(h))
            };
            if changed {
                self.ctx.update_settings(move |s| {
                    prefs::write_phone_aspect(&mut s.extra, f64::from(w), f64::from(h));
                });
            }
        }
        self.refresh();
    }

    /// The adb shell when it is ready (or still starting: commands queue until it is).
    fn adb_shell(&self) -> Option<Rc<AdbInput>> {
        let a = self.inner.borrow().adb.clone();
        match a {
            Some(a) if a.state() != adb_input::State::Dead => Some(a),
            _ => {
                self.ensure_adb_input();
                let a = self.inner.borrow().adb.clone();
                a.filter(|a| a.state() != adb_input::State::Dead)
            }
        }
    }

    /// Who carries mirror input right now.
    pub fn control(&self) -> Control {
        let i = self.inner.borrow();
        match &i.adb {
            Some(a) if a.state() != adb_input::State::Dead => {
                Control::Adb { bridge: a.serial().is_bridge(), starting: a.state() == adb_input::State::Starting }
            }
            _ if i.input_available => Control::Accessibility,
            _ => Control::None,
        }
    }

    /// Live pointer control (press, drag and long press follow the pointer on the phone).
    pub fn live_touch(&self) -> bool {
        let i = self.inner.borrow();
        i.kind == Some(WirelessStreamKind::Mirror)
            && i.phase == Phase::Streaming
            && i.adb
                .as_ref()
                .is_some_and(|a| a.state() == adb_input::State::Ready && a.live_touch() && a.natural_size().is_some())
    }

    /// Text and keys reach the phone (adb only: the accessibility protocol has no keyboard).
    pub fn can_type(&self) -> bool {
        matches!(self.control(), Control::Adb { .. })
    }

    /// A normalized picture point in phone pixels (needs the adb shell's screen size).
    fn phone_point(&self, a: &AdbInput, x: f32, y: f32) -> Option<(i32, i32)> {
        let size = a.natural_size()?;
        let g = self.inner.borrow().geometry?;
        Some(adb_input::to_pixels((x, y), (g.video_width, g.video_height), size))
    }

    fn mirror_streaming(&self) -> bool {
        let i = self.inner.borrow();
        i.kind == Some(WirelessStreamKind::Mirror) && i.phase == Phase::Streaming
    }

    /// One live touch phase at a normalized picture point (adb `input motionevent`).
    pub fn touch(&self, phase: TouchPhase, x: f32, y: f32) {
        if !self.mirror_streaming() {
            return;
        }
        let Some(a) = self.adb_shell() else { return };
        let Some((px, py)) = self.phone_point(&a, x, y) else { return };
        let cmd = {
            let f = &mut self.inner.borrow_mut().finger;
            match phase {
                TouchPhase::Down => Some(f.down(px, py)),
                TouchPhase::Move => f.moved(px, py),
                TouchPhase::Up => f.up(px, py),
            }
        };
        if let Some(cmd) = cmd {
            a.send(cmd);
        }
    }

    pub fn send(&self, g: Gesture) {
        if !self.mirror_streaming() {
            return;
        }
        if let Some(a) = self.adb_shell() {
            let nav = |k: u32| Some(Cmd::Key(k));
            let cmd = match g.kind {
                GestureKind::Back => nav(keycode::BACK),
                GestureKind::Home => nav(keycode::HOME),
                GestureKind::Recents => nav(keycode::APP_SWITCH),
                GestureKind::Tap => self.phone_point(&a, g.x0, g.y0).map(|(x, y)| Cmd::Tap { x, y }),
                GestureKind::LongPress | GestureKind::Swipe => {
                    match (self.phone_point(&a, g.x0, g.y0), self.phone_point(&a, g.x1, g.y1)) {
                        (Some((x0, y0)), Some((x1, y1))) => {
                            Some(Cmd::Swipe { x0, y0, x1, y1, ms: u32::from(g.duration_ms) })
                        }
                        _ => None,
                    }
                }
            };
            match cmd {
                Some(c) => {
                    a.send(c);
                    return;
                }
                // Still starting (no screen size yet): the accessibility path may take it.
                None if self.inner.borrow().input_available => {}
                None => return self.set_status("Connecting phone control…"),
            }
        }
        let ok = self.inner.borrow().input_available;
        if !ok {
            return self.set_status(VIEW_ONLY_HINT);
        }
        let event = input_event(g);
        let weak = self.me.clone();
        self.ctx.hub.call(
            move |c| async move { c.send_wireless_input(event).await },
            move |r| {
                if let (Err(ConduitError::Remote { status: 503 }), Some(this)) = (r, weak.upgrade()) {
                    this.inner.borrow_mut().input_available = false;
                    this.refresh();
                }
                // Any other dropped gesture is not worth an error banner.
            },
        );
    }

    /// An Android key (Enter, Delete, arrows, volume …). `false` when no keyboard route exists.
    pub fn send_key(&self, code: u32) -> bool {
        if !self.mirror_streaming() {
            return false;
        }
        match self.adb_shell() {
            Some(a) => a.send(Cmd::Key(code)),
            None => false,
        }
    }

    /// Types `text` on the phone (printable ASCII; other characters are skipped with a note).
    /// Never logged.
    pub fn send_text(&self, text: &str) -> bool {
        if !self.mirror_streaming() || text.is_empty() {
            return false;
        }
        let Some(a) = self.adb_shell() else { return false };
        if !adb_input::is_typeable(text) {
            self.set_status("Only plain (ASCII) characters can be typed into the phone; paste others on the phone");
        }
        for chunk in adb_input::text_chunks(text) {
            a.send(Cmd::Text(chunk));
        }
        true
    }

    /// Keeps the Wireless scrcpy bridge from idling out while it carries phone control.
    fn note_bridge_activity(&self) {
        let bridged = self
            .inner
            .borrow()
            .adb
            .as_ref()
            .is_some_and(|a| a.serial().is_bridge() && a.state() == adb_input::State::Ready);
        if bridged && self.mirror_streaming() {
            if let Some(s) = crate::scrcpy_ui::existing() {
                s.wireless.scrcpy_activity(true);
            }
        }
    }

    pub fn geometry(&self) -> Option<VideoGeometry> {
        self.inner.borrow().geometry
    }

    pub fn over_wifi(&self) -> bool {
        self.ctx.state.with(|d| matches!(d.session.route, conduit_ffi::ActiveRoute::Wifi { .. }))
    }

    fn set_status(&self, line: &str) {
        self.inner.borrow_mut().status = Some(line.to_owned());
        self.refresh();
    }

    // MARK: Webcam

    /// Feeds the chosen webcam device from the camera stream, or stops doing so. Cheap to repeat.
    pub fn follow_webcam(&self) {
        let (running, stream, size) = {
            let i = self.inner.borrow();
            let camera = i.kind == Some(WirelessStreamKind::Camera) && i.phase != Phase::Idle;
            let hd = matches!(i.camera_quality, CameraQuality::Saver | CameraQuality::Hd);
            (camera && super::BUILT_IN, i.stream_id.filter(|_| camera), if hd { (1280, 720) } else { (1920, 1080) })
        };
        video::lock(&self.webcam).stream = stream;
        let device = running.then(|| prefs::webcam_sink(&self.ctx.settings.borrow())).flatten();
        let gen = {
            let mut w = self.webcam_wish.borrow_mut();
            if w.device == device {
                return;
            }
            w.device.clone_from(&device);
            w.gen += 1;
            w.gen
        };
        let old = video::lock(&self.webcam).webcam.take();
        let (broken, problems) = async_channel::bounded(1);
        let weak = self.me.clone();
        self.ctx.hub.spawn_blocking(
            move || {
                // The same device may be next.
                drop(old);
                let device = device?;
                Some(Webcam::start(&device, size, move |p| {
                    let _ = broken.try_send(p);
                }))
            },
            move |started| {
                let Some(this) = weak.upgrade() else { return };
                let current = this.webcam_wish.borrow().gen == gen;
                match started {
                    Some(Ok(w)) if current => {
                        let w = Arc::new(w);
                        if let Some(c) = &video::lock(&this.feed).config {
                            w.push(c, false, true, 0);
                        }
                        video::lock(&this.webcam).webcam = Some(w);
                        log::info!("webcam: fed from the camera in the app");
                        this.request_keyframe();
                        let weak = this.me.clone();
                        glib::spawn_future_local(async move {
                            let Ok(why) = problems.recv().await else { return };
                            let Some(this) = weak.upgrade() else { return };
                            if this.webcam_wish.borrow().gen == gen {
                                this.webcam_failed(why);
                            }
                        });
                    }
                    Some(Err(why)) if current => return this.webcam_failed(why),
                    // Replaced meanwhile.
                    _ => {}
                }
                this.refresh();
            },
        );
    }

    /// The picture in the app goes on; the device is tried again at the next start or choice.
    fn webcam_failed(&self, why: video::webcam::Problem) {
        let old = video::lock(&self.webcam).webcam.take();
        self.ctx.hub.spawn_blocking(move || drop(old), |_| {});
        log::warn!("webcam: {why}");
        self.ctx.toast(why);
        self.refresh();
    }

    pub fn feeds_webcam(&self) -> bool {
        video::lock(&self.webcam).webcam.is_some()
    }

    fn refresh(&self) {
        self.follow_webcam();
        let observers: Vec<Rc<dyn Fn()>> = self.observers.borrow().clone();
        for f in observers {
            f();
        }
    }

    /// Calls `f` on the main loop after every state change (phase, status, fps). `f` may call back into this controller.
    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        self.observers.borrow_mut().push(Rc::new(f));
    }
}

impl Drop for WirelessVideo {
    fn drop(&mut self) {
        let i = self.inner.get_mut();
        if let Some(s) = i.subscription.take() {
            s.sub.cancel();
        }
    }
}

/// What the view says while nothing can control the phone.
pub const VIEW_ONLY_HINT: &str = "View only. To control the phone, plug in the cable, turn on Screen over Wi-Fi in Settings, or switch on Conduit in the phone's Accessibility settings";

fn lens_of(f: conduit_scrcpy::config::CameraFacing) -> WirelessLens {
    match f {
        conduit_scrcpy::config::CameraFacing::Back => WirelessLens::Back,
        conduit_scrcpy::config::CameraFacing::Front => WirelessLens::Front,
    }
}

fn facing_of(l: WirelessLens) -> conduit_scrcpy::config::CameraFacing {
    match l {
        WirelessLens::Back => conduit_scrcpy::config::CameraFacing::Back,
        WirelessLens::Front => conduit_scrcpy::config::CameraFacing::Front,
    }
}

fn input_event(g: Gesture) -> WirelessInputEvent {
    let kind = match g.kind {
        GestureKind::Tap => WirelessInputKind::Tap,
        GestureKind::LongPress => WirelessInputKind::LongPress,
        GestureKind::Swipe => WirelessInputKind::Swipe,
        GestureKind::Back => WirelessInputKind::Back,
        GestureKind::Home => WirelessInputKind::Home,
        GestureKind::Recents => WirelessInputKind::Recents,
    };
    WirelessInputEvent { kind, x0: g.x0, y0: g.y0, x1: g.x1, y1: g.y1, duration_ms: g.duration_ms }
}

fn whole(fps: f32) -> u32 {
    fps.round().max(0.0) as u32
}

pub(super) fn reason_message(reason: WirelessStopReason) -> Option<&'static str> {
    match reason {
        WirelessStopReason::None | WirelessStopReason::StoppedByMac => None,
        WirelessStopReason::StoppedOnPhone => Some("Stopped on the phone"),
        WirelessStopReason::ConsentDenied => Some("Screen sharing wasn't allowed on the phone"),
        WirelessStopReason::PermissionMissing => {
            Some("Allow Camera for Conduit on the phone (Wireless Camera & Screen card)")
        }
        WirelessStopReason::EncoderFailed => Some("The phone's video encoder stopped"),
        WirelessStopReason::CaptureFailed => Some("The phone couldn't capture video"),
        WirelessStopReason::Replaced => Some("Another stream started"),
        WirelessStopReason::Disconnected => Some("Phone disconnected"),
        WirelessStopReason::Busy => Some("The camera is in use by another app on the phone"),
    }
}

pub(super) fn error_message(e: &ConduitError) -> String {
    match e {
        ConduitError::NotConnected => "Phone not connected".to_owned(),
        ConduitError::Timeout => "The phone didn't answer in time".to_owned(),
        ConduitError::Remote { status: 404 } => "Update Conduit on the phone to stream over Wi-Fi".to_owned(),
        ConduitError::Remote { status: 503 } => "Wireless streaming isn't available on the phone".to_owned(),
        ConduitError::Remote { status } => format!("The phone answered with status {status}"),
        ConduitError::InvalidArgument { .. } => "Invalid stream settings".to_owned(),
        _ => "Couldn't start the stream".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every phone counts its streams from 1: what is left over of a stream is dropped, the next
    /// phone's first stream (the same id) is not, and the phone that was left is not heard.
    #[test]
    fn the_next_phones_stream_with_the_same_id_is_shown() {
        let feed: Arc<Mutex<Feed>> = Arc::default();
        let (states, _rx) = async_channel::unbounded();
        let sink = |live: &Arc<AtomicBool>| Sink {
            feed: Arc::clone(&feed),
            live: Arc::clone(live),
            states: states.clone(),
            recorder: Arc::default(),
            webcam: Arc::default(),
            needs_keyframe: async_channel::bounded(1).0,
        };
        let frame = |id: u32| VideoFrame {
            stream_id: id,
            is_config: false,
            is_keyframe: true,
            is_end_of_stream: false,
            pts_us: 0,
            width: 2,
            height: 2,
            rotation: 0,
            data: Vec::new(),
        };
        let (live_a, live_b) = (Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(true)));
        let (a, b) = (sink(&live_a), sink(&live_b));
        a.on_video_frame(frame(1));
        assert_eq!(video::lock(&feed).last_id, Some(1));
        // The stream ends; leftovers of it stay out.
        *video::lock(&feed) = Feed { ended_id: Some(1), ..Feed::default() };
        a.on_video_frame(frame(1));
        assert_eq!(video::lock(&feed).last_id, None);
        // The switch, as `Subscription::cut` does it.
        live_a.store(false, Ordering::Release);
        video::lock(&feed).forget_ids();
        a.on_video_frame(frame(1));
        assert_eq!(video::lock(&feed).last_id, None, "the phone that was left");
        b.on_video_frame(frame(1));
        assert_eq!(video::lock(&feed).last_id, Some(1), "the next phone's first stream");
    }

    #[test]
    fn messages_are_plain() {
        assert_eq!(reason_message(WirelessStopReason::StoppedByMac), None);
        assert_eq!(reason_message(WirelessStopReason::Busy), Some("The camera is in use by another app on the phone"));
        assert!(error_message(&ConduitError::Remote { status: 404 }).contains("Update Conduit"));
        assert!(error_message(&ConduitError::Remote { status: 500 }).contains("500"));
        assert_eq!(error_message(&ConduitError::NotConnected), "Phone not connected");
    }

    #[test]
    fn frames_of_an_ended_stream_are_ignored() {
        let (states, _rx) = async_channel::unbounded();
        let sink = Sink { feed: Arc::default(), live: Arc::new(AtomicBool::new(true)), states, recorder: Arc::default(), webcam: Arc::default(), needs_keyframe: async_channel::bounded(1).0 };
        let frame = |stream_id, is_config| VideoFrame {
            stream_id,
            is_config,
            is_keyframe: false,
            is_end_of_stream: false,
            pts_us: 1,
            width: 1080,
            height: 2400,
            rotation: 0,
            data: vec![0, 0, 1, 0x41],
        };
        sink.on_video_frame(frame(7, false));
        sink.on_video_frame(frame(7, true));
        assert_eq!(video::lock(&sink.feed).last_id, Some(7));
        assert_eq!(video::lock(&sink.feed).link.take(), Some(0), "parameter sets are not timed");
        video::lock(&sink.feed).ended_id = Some(7);
        sink.on_video_frame(frame(7, false));
        assert_eq!(video::lock(&sink.feed).link.take(), None);
        sink.on_video_frame(frame(8, false));
        assert_eq!(video::lock(&sink.feed).last_id, Some(8));
    }

    #[test]
    fn gestures_map_to_input_events() {
        let e = input_event(Gesture { kind: GestureKind::Swipe, x0: 0.1, y0: 0.2, x1: 0.3, y1: 0.4, duration_ms: 250 });
        assert_eq!(e.kind, WirelessInputKind::Swipe);
        assert_eq!((e.x0, e.y1, e.duration_ms), (0.1, 0.4, 250));
        assert_eq!(input_event(Gesture::navigation(GestureKind::Recents)).kind, WirelessInputKind::Recents);
    }

    #[test]
    fn lens_and_facing_round_trip() {
        for l in [WirelessLens::Back, WirelessLens::Front] {
            assert_eq!(lens_of(facing_of(l)), l);
        }
    }
}
