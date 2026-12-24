//! The decoding pipeline. See the module docs for the picture; the rules that matter here:
//!
//! - [`Input`] is fed from any thread and never blocks on the main loop. It drops only what cannot
//!   be decoded anyway (everything between a lost picture and the next keyframe).
//! - GStreamer elements are made, started and stopped on the main thread, because
//!   `gtk4paintablesink` shares GTK's GL context there.
//! - A failing decoder is replaced behind the same [`Screen`], which keeps its last picture.

use super::bitstream::{Feed, Gate};
use super::decoders::{self, Api, Decoder};
use super::meter::{Meter, Received};
use super::{lock, AccessUnit, Codec, Event, Options, Screen, Stats, VideoFormat};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use glib::translate::IntoGlib;
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Keyframe requests leave a pipeline at most this often (the owner may throttle further).
const KEYFRAME_EVERY: Duration = Duration::from_millis(300);
/// The decoder is this many pictures behind: skip to the next keyframe instead of adding delay.
const MAX_BEHIND: usize = 24;
/// Units kept while the decoder is being chosen (one group of pictures at 120 fps).
const MAX_BACKLOG: usize = 240;
/// No picture for this many units and this long: the decoder is stuck.
const STALL_UNITS: u32 = 12;
const STALL_TIME: Duration = Duration::from_millis(1_500);
/// A longer pause between two units is the link's or the phone's, not the decoder's.
const STALL_GAP: Duration = Duration::from_millis(500);
/// A decoder is rebuilt at most this often in [`FAILURE_WINDOW`] before the stream is given up.
const MAX_FAILURES: usize = 4;
const FAILURE_WINDOW: Duration = Duration::from_secs(20);

enum Msg {
    /// A picture of stream `epoch` is on its way to the sink.
    Format { epoch: u32, format: VideoFormat },
    /// A picture waits in the memory mailbox.
    Picture,
    NeedKeyframe,
    /// The decoder of build `build` failed or is stuck.
    Broken { build: u32 },
    /// A unit of another codec arrived.
    CodecChanged,
}

/// One unit inside the decoder, found again by the timestamp it was given.
struct InFlight {
    pts: u64,
    at: Received,
    rotation: u16,
    epoch: u32,
}

/// Tells a stuck decoder from a stream that stood still: only time in which the decoder had
/// something to decode counts, so units that arrive in a burst after a pause prove nothing.
#[derive(Default)]
struct Stall {
    /// Units that went in since the last picture came out.
    units: u32,
    waited: Duration,
    last: Option<Instant>,
}

impl Stall {
    /// A unit goes in at `now`. True when the decoder is stuck; the count then starts again.
    fn fed(&mut self, now: Instant) -> bool {
        let gap = self.last.replace(now).filter(|_| self.units > 0);
        self.waited += gap.map_or(Duration::ZERO, |t| now.saturating_duration_since(t).min(STALL_GAP));
        self.units += 1;
        let stuck = self.units >= STALL_UNITS && self.waited >= STALL_TIME;
        if stuck {
            self.restart();
        }
        stuck
    }

    /// A picture came out, or another decoder takes over.
    fn restart(&mut self) {
        *self = Stall::default();
    }
}

struct Feeder {
    codec: Codec,
    gate: Gate,
    /// The running pipeline's entry, and its build number.
    src: Option<(gst_app::AppSrc, u32)>,
    backlog: VecDeque<(Vec<u8>, u16, Received)>,
    /// Counts streams; pictures of an earlier one are never shown.
    epoch: u32,
    started: Instant,
    last_pts: u64,
    stall: Stall,
    /// No picture is on its way until one newer than this comes out (`None`: they are flowing).
    interrupted: Option<u64>,
    last_keyframe_request: Option<Instant>,
}

struct Shared {
    feeder: Mutex<Feeder>,
    in_flight: Mutex<VecDeque<InFlight>>,
    mailbox: Mutex<Option<gdk::Texture>>,
    meter: Meter,
    tx: async_channel::Sender<Msg>,
    closed: AtomicBool,
}

impl Shared {
    fn new(codec: Codec, tx: async_channel::Sender<Msg>) -> Shared {
        Shared {
            feeder: Mutex::new(Feeder {
                codec,
                gate: Gate::new(codec),
                src: None,
                backlog: VecDeque::new(),
                epoch: 0,
                started: Instant::now(),
                last_pts: 0,
                stall: Stall::default(),
                interrupted: Some(0),
                last_keyframe_request: None,
            }),
            in_flight: Mutex::new(VecDeque::new()),
            mailbox: Mutex::new(None),
            meter: Meter::default(),
            tx,
            closed: AtomicBool::new(false),
        }
    }

    fn send(&self, m: Msg) {
        let _ = self.tx.try_send(m);
    }

    fn want_keyframe(&self, f: &mut Feeder) {
        // Requests repeat while the wait lasts; it is still one interruption.
        if f.interrupted.is_none() {
            f.interrupted = Some(f.last_pts);
            self.meter.interrupted();
        }
        let now = Instant::now();
        if f.last_keyframe_request.is_none_or(|t| now.saturating_duration_since(t) >= KEYFRAME_EVERY) {
            f.last_keyframe_request = Some(now);
            self.send(Msg::NeedKeyframe);
        }
    }

    /// Nothing goes into the running decoder any more. The next one has none of its reference
    /// pictures, so what is kept for it must begin with a keyframe.
    fn detach(&self) {
        let mut f = lock(&self.feeder);
        if f.src.take().is_some() {
            f.gate.resync();
            f.last_keyframe_request = None;
        }
    }

    /// The decoder lost its reference pictures.
    fn resync(&self) {
        let mut f = lock(&self.feeder);
        f.gate.resync();
        self.want_keyframe(&mut f);
    }

    fn feed(&self, f: &mut Feeder, data: Vec<u8>, rotation: u16, at: Received) {
        let Some((src, build)) = f.src.clone() else { return };
        let now = u64::try_from(f.started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let pts = now.max(f.last_pts + 1);
        f.last_pts = pts;
        {
            let mut q = lock(&self.in_flight);
            if q.len() >= 64 {
                q.pop_front();
            }
            q.push_back(InFlight { pts, at, rotation, epoch: f.epoch });
        }
        let mut buffer = gst::Buffer::from_mut_slice(data);
        if let Some(b) = buffer.get_mut() {
            b.set_pts(gst::ClockTime::from_useconds(pts));
            // One whole access unit: the parser must not wait for the next one.
            b.set_flags(gst::BufferFlags::MARKER);
        }
        let _ = src.push_buffer(buffer);

        if f.stall.fed(Instant::now()) {
            self.send(Msg::Broken { build });
        }
    }

    /// A picture came out of the decoder. False when it belongs to an earlier stream.
    fn decoded(&self, unit: &InFlight) -> bool {
        let mut f = lock(&self.feeder);
        f.stall.restart();
        if unit.epoch != f.epoch {
            return false;
        }
        if f.interrupted.is_some_and(|at| unit.pts > at) {
            f.interrupted = None;
        }
        true
    }

    /// The timing record of the picture with `pts`; older records are of pictures that never came.
    fn arrived(&self, pts: Option<gst::ClockTime>) -> Option<InFlight> {
        let pts = pts?.useconds();
        let mut q = lock(&self.in_flight);
        while let Some(f) = q.pop_front() {
            if f.pts == pts {
                return Some(f);
            }
            if f.pts > pts {
                q.push_front(f);
                break;
            }
        }
        None
    }
}

/// Where encoded pictures go in. Cheap to clone, usable from any thread, never blocks on GTK.
#[derive(Clone)]
pub struct Input(Arc<Shared>);

impl Input {
    /// Decodes one access unit. Units must come in order.
    pub fn push(&self, unit: AccessUnit) {
        let s = &*self.0;
        if s.closed.load(Ordering::Acquire) {
            return;
        }
        s.meter.received(unit.data.len());
        let at = Received { at: Instant::now(), stamp_us: unit.pts_us };
        let mut f = lock(&s.feeder);
        let behind = lock(&s.in_flight).len();
        if behind >= MAX_BEHIND && !f.gate.waiting() {
            f.gate.resync();
            s.want_keyframe(&mut f);
        }
        match f.gate.on_unit(unit.keyframe, unit.data) {
            Feed::Skip => {
                if f.gate.waiting() && !unit.config {
                    s.meter.dropped(1);
                    s.want_keyframe(&mut f);
                }
            }
            Feed::NeedKeyframe => {
                s.meter.dropped(1);
                s.want_keyframe(&mut f);
            }
            Feed::Push { data, keyframe } => {
                if f.src.is_some() {
                    s.feed(&mut f, data, unit.rotation, at);
                    return;
                }
                if keyframe {
                    f.backlog.clear();
                } else if f.backlog.len() >= MAX_BACKLOG {
                    f.backlog.clear();
                    f.gate.resync();
                    return;
                }
                f.backlog.push_back((data, unit.rotation, at));
            }
        }
    }

    /// A new stream starts: nothing of the old one is decoded or shown any more, and the first
    /// picture must be a keyframe. The view is told by [`Pipeline::reset`], which calls this.
    fn begin(&self, codec: Codec) {
        let s = &*self.0;
        let mut f = lock(&s.feeder);
        let changed = f.codec != codec;
        f.codec = codec;
        f.gate = Gate::new(codec);
        f.epoch = f.epoch.wrapping_add(1);
        f.backlog.clear();
        f.stall.restart();
        f.interrupted = Some(f.last_pts);
        f.last_keyframe_request = None;
        if changed {
            f.src = None;
            s.send(Msg::CodecChanged);
        }
    }
}

struct Running {
    pipeline: gst::Pipeline,
    decoder: Decoder,
    zero_copy: bool,
    /// The sink turns pictures itself (from the orientation tag).
    turns: bool,
    build: u32,
}

struct Inner {
    shared: Arc<Shared>,
    screen: Screen,
    options: Options,
    on_event: Box<dyn Fn(Event)>,
    running: RefCell<Option<Running>>,
    /// Chosen decoders still to try, best first.
    choices: RefCell<VecDeque<Decoder>>,
    builds: Cell<u32>,
    failures: RefCell<VecDeque<Instant>>,
    /// Counts decoder searches, so an outdated answer is ignored.
    search: Cell<u32>,
    /// [`Event::Failed`] was sent: nothing decodes until the next [`Pipeline::reset`].
    given_up: Cell<bool>,
}

/// One live video stream decoded for the screen. Lives on the main thread; dropping it stops it.
pub struct Pipeline {
    inner: Rc<Inner>,
}

/// Tests the decoders ahead of time on a background thread, so the first stream starts at once.
pub fn prewarm() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().name("conduit-video-probe".into()).spawn(|| {
            let _ = decoders::choose(Codec::H264, &Options::from_env().decoder);
        });
    });
}

/// Pipelines that may be decoding.
static LIVE: Mutex<Vec<glib::WeakRef<gst::Pipeline>>> = Mutex::new(Vec::new());

/// Ends all decoding for good. Call it when the app is about to leave `main`: the video drivers
/// clean up in `exit()`, and one that still works on a picture then crashes the process.
pub fn stop_all() {
    decoders::stop_testing();
    for p in std::mem::take(&mut *lock(&LIVE)) {
        if let Some(p) = p.upgrade() {
            let _ = p.set_state(gst::State::Null);
        }
    }
}

/// Lets [`stop_all`] find `p`. False: the app is closing, don't start it.
pub(super) fn track(p: &gst::Pipeline) -> bool {
    let mut live = lock(&LIVE);
    if decoders::is_over() {
        return false;
    }
    live.retain(|p| p.upgrade().is_some());
    live.push(p.downgrade());
    true
}

impl Pipeline {
    /// Starts looking for a decoder (in the background) and returns at once; units pushed
    /// meanwhile are kept. `on_event` runs on the main thread and may call back into the pipeline.
    pub fn new(codec: Codec, options: Options, on_event: impl Fn(Event) + 'static) -> Pipeline {
        let (tx, rx) = async_channel::unbounded();
        let shared = Arc::new(Shared::new(codec, tx));
        let screen = Screen::default();
        screen.wait(false);
        let meter = Arc::downgrade(&shared);
        let taken = meter.clone();
        screen.connect_drawn(move || {
            if let Some(s) = meter.upgrade() {
                s.meter.presented();
            }
        });
        screen.connect_taken(move || {
            if let Some(s) = taken.upgrade() {
                s.meter.taken();
            }
        });
        let inner = Rc::new(Inner {
            shared,
            screen,
            options,
            on_event: Box::new(on_event),
            running: RefCell::new(None),
            choices: RefCell::new(VecDeque::new()),
            builds: Cell::new(0),
            failures: RefCell::new(VecDeque::new()),
            search: Cell::new(0),
            given_up: Cell::new(false),
        });
        let weak = Rc::downgrade(&inner);
        glib::spawn_future_local(async move {
            while let Ok(m) = rx.recv().await {
                let Some(inner) = weak.upgrade() else { break };
                inner.handle(m);
            }
        });
        inner.search();
        Pipeline { inner }
    }

    /// The feeding end, for the thread that receives the stream.
    pub fn input(&self) -> Input {
        Input(Arc::clone(&self.inner.shared))
    }

    /// What to show: set it once on a `gtk::Picture`. Upright, at the stream's size and aspect.
    pub fn paintable(&self) -> gdk::Paintable {
        self.inner.screen.clone().upcast()
    }

    /// The next unit starts a new stream. `keep_picture` leaves the last picture up until the new
    /// stream's first one replaces it (a restart of the same view); otherwise the view is empty.
    pub fn reset(&self, codec: Codec, keep_picture: bool) {
        self.input().begin(codec);
        if self.inner.given_up.take() {
            self.inner.failures.borrow_mut().clear();
            self.inner.search();
        }
        self.inner.screen.wait(keep_picture);
        lock(&self.inner.shared.mailbox).take();
        self.inner.shared.meter.restart();
    }

    /// Size and rotation of the picture on screen.
    pub fn format(&self) -> Option<VideoFormat> {
        self.inner.screen.format()
    }

    /// The current picture, upright and full size, in main memory.
    pub fn snapshot(&self) -> Option<gdk::Texture> {
        self.inner.screen.texture()
    }

    /// Pretends the running decoder just failed.
    #[cfg(test)]
    pub fn fail_decoder(&self) {
        self.inner.shared.send(Msg::Broken { build: self.inner.builds.get() });
    }

    pub fn stats(&self) -> Stats {
        let mut s = Stats { format: self.format(), ..Stats::default() };
        if let Some(r) = &*self.inner.running.borrow() {
            s.decoder = r.decoder.element.clone();
            s.hardware = r.decoder.hardware();
            s.zero_copy = r.zero_copy;
        }
        self.inner.shared.meter.fill(Instant::now(), &mut s);
        s
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.inner.shared.closed.store(true, Ordering::Release);
        self.inner.shared.tx.close();
        self.inner.search.set(self.inner.search.get().wrapping_add(1));
        self.inner.stop();
    }
}

impl Inner {
    fn event(&self, e: Event) {
        if matches!(e, Event::Failed(_)) {
            self.given_up.set(true);
        }
        (self.on_event)(e);
    }

    fn handle(self: &Rc<Self>, m: Msg) {
        match m {
            Msg::Format { epoch, format } => {
                if epoch != lock(&self.shared.feeder).epoch {
                    return;
                }
                let turns = self.running.borrow().as_ref().is_some_and(|r| r.turns);
                self.screen.set_format(format, if turns { 0 } else { format.rotation });
                self.event(Event::Format(format));
            }
            Msg::Picture => {
                let texture = lock(&self.shared.mailbox).take();
                if let Some(t) = texture {
                    self.screen.set_texture(t);
                }
            }
            Msg::NeedKeyframe => self.event(Event::NeedKeyframe),
            Msg::Broken { build } => {
                if self.running.borrow().as_ref().is_some_and(|r| r.build == build) {
                    self.broken();
                }
            }
            Msg::CodecChanged => {
                self.stop();
                self.search();
            }
        }
    }

    /// Picks the decoder off the main thread, then builds the pipeline.
    fn search(self: &Rc<Self>) {
        let id = self.search.get().wrapping_add(1);
        self.search.set(id);
        let codec = lock(&self.shared.feeder).codec;
        let choice = self.options.decoder.clone();
        let (tx, rx) = async_channel::bounded(1);
        let spawned = std::thread::Builder::new().name("conduit-video-probe".into()).spawn(move || {
            let _ = tx.send_blocking(decoders::choose(codec, &choice));
        });
        if spawned.is_err() {
            return self.event(Event::Failed("The video decoder could not start".to_owned()));
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(found) = rx.recv().await else { return };
            let Some(me) = weak.upgrade() else { return };
            if me.search.get() != id {
                return;
            }
            match found {
                Ok(list) => {
                    *me.choices.borrow_mut() = list.into();
                    me.start_next();
                }
                Err(why) => me.event(Event::Failed(why)),
            }
        });
    }

    fn stop(&self) {
        self.shared.detach();
        let old = self.running.borrow_mut().take();
        if let Some(r) = old {
            let _ = r.pipeline.set_state(gst::State::Null);
        }
        lock(&self.shared.in_flight).clear();
    }

    /// The running decoder failed: hardware gives way to software, software is started again.
    fn broken(self: &Rc<Self>) {
        let now = Instant::now();
        let count = {
            let mut f = self.failures.borrow_mut();
            f.push_back(now);
            f.retain(|t| now.saturating_duration_since(*t) < FAILURE_WINDOW);
            f.len()
        };
        self.screen.wait(true);
        let failed = self.running.borrow().as_ref().map(|r| r.decoder.clone());
        self.stop();
        if let Some(d) = failed {
            if d.hardware() {
                decoders::note_failure(&d.element);
            }
            let mut c = self.choices.borrow_mut();
            // The last choice (software) stays available for a rebuild.
            if c.is_empty() {
                c.push_back(d);
            }
        }
        if count > MAX_FAILURES {
            return self.event(Event::Failed("The video stream could not be decoded".to_owned()));
        }
        self.start_next();
    }

    /// Builds the next choice that starts, and hands it the units kept so far.
    fn start_next(self: &Rc<Self>) {
        loop {
            let Some(d) = self.choices.borrow_mut().pop_front() else {
                return self.event(Event::Failed("The video decoder could not start".to_owned()));
            };
            let build = self.builds.get().wrapping_add(1);
            self.builds.set(build);
            match self.build(&d, build) {
                Ok((running, src)) => {
                    *self.running.borrow_mut() = Some(running);
                    log::info!("video: decoding with {}", d.element);
                    self.event(Event::Decoder { name: d.element.clone(), hardware: d.hardware() });
                    let mut f = lock(&self.shared.feeder);
                    let resumed = f.epoch != 0 || build > 1;
                    f.src = Some((src, build));
                    f.stall.restart();
                    let backlog = std::mem::take(&mut f.backlog);
                    if backlog.is_empty() {
                        // Whatever came before went into the old decoder.
                        f.gate.resync();
                        if resumed {
                            self.shared.want_keyframe(&mut f);
                        }
                    }
                    for (data, rotation, at) in backlog {
                        self.shared.feed(&mut f, data, rotation, at);
                    }
                    return;
                }
                Err(why) => log::warn!("video: {} could not start: {why}", d.element),
            }
        }
    }

    fn build(&self, d: &Decoder, build: u32) -> Result<(Running, gst_app::AppSrc), String> {
        let codec = lock(&self.shared.feeder).codec;
        let src = gst_app::AppSrc::builder()
            .caps(&decoders::caps(codec))
            .format(gst::Format::Time)
            .is_live(true)
            .block(false)
            .max_bytes(32 * 1024 * 1024)
            .build();
        let parse = element(decoders::parser(codec))?;
        let dec = element(&d.element)?;
        tune(&dec);
        let (sink, paintable) = self.sink()?;
        let _ = dec.set_state(gst::State::Ready);
        let _ = sink.set_state(gst::State::Ready);
        let route = Route::choose(d, &dec, &sink, paintable.is_some());
        let between = route.elements(d)?;

        let mut chain = vec![src.clone().upcast::<gst::Element>(), parse, dec.clone()];
        chain.extend(between);
        chain.push(sink.clone());
        let pipeline = gst::Pipeline::new();
        let quit = |why: &str| {
            for e in &chain {
                let _ = e.set_state(gst::State::Null);
            }
            why.to_owned()
        };
        pipeline.add_many(&chain).map_err(|_| quit("elements"))?;
        gst::Element::link_many(&chain).map_err(|_| quit("link"))?;

        let turns = paintable.as_ref().is_some_and(|p| p.find_property("orientation").is_some());
        // Colours are fixed before any converter and again for the sink; the last pad also
        // measures and announces pictures.
        let last = sink.static_pad("sink").and_then(|p| p.peer()).ok_or("pads")?;
        let first = dec.static_pad("src").ok_or("pads")?;
        if first != last {
            first.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
                fix_colours(info);
                gst::PadProbeReturn::Ok
            });
        }
        self.watch(&last, turns);
        // The decoder reports broken references through an upstream keyframe request.
        if let Some(pad) = src.static_pad("src") {
            let shared = Arc::downgrade(&self.shared);
            pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
                if let Some(gst::PadProbeData::Event(e)) = &info.data {
                    if gst_video::UpstreamForceKeyUnitEvent::parse(e).is_ok() {
                        if let Some(s) = shared.upgrade() {
                            s.resync();
                        }
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }
        if let Some(bus) = pipeline.bus() {
            let shared = Arc::downgrade(&self.shared);
            bus.set_sync_handler(move |_, msg| {
                // The error text is not logged: only that this build failed.
                if let (gst::MessageView::Error(_), Some(s)) = (msg.view(), shared.upgrade()) {
                    s.send(Msg::Broken { build });
                }
                gst::BusSyncReply::Drop
            });
        }
        self.screen.set_source(paintable.as_ref());
        if !track(&pipeline) {
            return Err(quit("the app is closing"));
        }
        pipeline.set_state(gst::State::Playing).map_err(|_| {
            let _ = pipeline.set_state(gst::State::Null);
            "start".to_owned()
        })?;
        let zero_copy = matches!(route, Route::DmaBuf | Route::VaConvert | Route::Gl);
        Ok((Running { pipeline, decoder: d.clone(), zero_copy, turns, build }, src))
    }

    /// `gtk4paintablesink` and its paintable, or an `appsink` that fills the memory mailbox.
    fn sink(&self) -> Result<(gst::Element, Option<gdk::Paintable>), String> {
        if !self.options.memory_only {
            if let Ok(sink) = gst::ElementFactory::make("gtk4paintablesink").build() {
                for (name, value) in
                    [("sync", false), ("async", false), ("qos", false), ("enable-last-sample", false)]
                {
                    sink.set_property(name, value);
                }
                if sink.set_state(gst::State::Ready).is_ok() {
                    let p = sink.property::<gdk::Paintable>("paintable");
                    return Ok((sink, Some(p)));
                }
                let _ = sink.set_state(gst::State::Null);
            }
        }
        let caps = gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Rgba).build();
        let sink = gst_app::AppSink::builder().caps(&caps).sync(false).max_buffers(1).drop(true).build();
        sink.set_property("async", false);
        sink.set_property("enable-last-sample", false);
        let shared = Arc::downgrade(&self.shared);
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let Some(shared) = shared.upgrade() else { return Err(gst::FlowError::Eos) };
                    if let Some(t) = memory_texture(&sample) {
                        if lock(&shared.mailbox).replace(t).is_none() {
                            shared.send(Msg::Picture);
                        }
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        Ok((sink.upcast(), None))
    }

    /// Follows the pictures that reach the sink: latency, size, rotation, stream.
    fn watch(&self, pad: &gst::Pad, turns: bool) {
        let shared = Arc::downgrade(&self.shared);
        let size = Mutex::new((0u32, 0u32));
        let shown = Mutex::new(None::<(u32, VideoFormat)>);
        let tagged = Mutex::new(0u16);
        pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM | gst::PadProbeType::BUFFER, move |pad, info| {
            if let Some(gst::PadProbeData::Event(e)) = &info.data {
                if let gst::EventView::Caps(c) = e.view() {
                    if let Some(s) = c.caps().structure(0) {
                        let edge = |n: &str| s.get::<i32>(n).ok().and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
                        *lock(&size) = (edge("width"), edge("height"));
                    }
                }
                fix_colours(info);
                return gst::PadProbeReturn::Ok;
            }
            let Some(gst::PadProbeData::Buffer(b)) = &info.data else { return gst::PadProbeReturn::Ok };
            let Some(shared) = shared.upgrade() else { return gst::PadProbeReturn::Drop };
            let Some(unit) = shared.arrived(b.pts()) else { return gst::PadProbeReturn::Ok };
            if !shared.decoded(&unit) {
                return gst::PadProbeReturn::Drop;
            }
            shared.meter.decoded(unit.at);
            if turns && std::mem::replace(&mut *lock(&tagged), unit.rotation) != unit.rotation {
                pad.push_event(gst::event::Tag::new(orientation(unit.rotation)));
            }
            let (width, height) = *lock(&size);
            let format = VideoFormat { width, height, rotation: unit.rotation };
            let mut shown = lock(&shown);
            if *shown != Some((unit.epoch, format)) {
                *shown = Some((unit.epoch, format));
                shared.send(Msg::Format { epoch: unit.epoch, format });
            }
            gst::PadProbeReturn::Ok
        });
    }
}

pub(super) fn element(name: &str) -> Result<gst::Element, String> {
    gst::ElementFactory::make(name).build().map_err(|_| format!("{name} is missing"))
}

/// Global, because decoders send stream tags of their own (codec, bit rate) that would replace it.
fn orientation(rotation: u16) -> gst::TagList {
    let mut tags = gst::TagList::new();
    if let Some(t) = tags.get_mut() {
        t.set_scope(gst::TagScope::Global);
        let value = match rotation {
            90 => "rotate-90",
            180 => "rotate-180",
            270 => "rotate-270",
            _ => "rotate-0",
        };
        t.add::<gst::tags::ImageOrientation>(&value, gst::TagMergeMode::Replace);
    }
    tags
}

/// Sets a property when the element has it with that type (elements differ between versions).
fn set_if<T: Into<glib::Value> + glib::types::StaticType>(e: &gst::Element, name: &str, value: T) {
    if e.find_property(name).is_some_and(|p| p.value_type() == T::static_type()) {
        e.set_property(name, value.into());
    }
}

/// Live decoding: no frame threads (each holds a picture back), and honest errors.
pub(super) fn tune(dec: &gst::Element) {
    if let Some(p) = dec.find_property("thread-type") {
        let v = glib::FlagsClass::with_type(p.value_type()).and_then(|c| c.builder().set_by_nick("slice").build());
        if let Some(v) = v {
            dec.set_property_from_value("thread-type", &v);
        }
    }
    set_if(dec, "output-corrupt", false);
    set_if(dec, "discard-corrupted-frames", true);
    set_if(dec, "automatic-request-sync-points", true);
    set_if(dec, "max-errors", 8i32);
    set_if(dec, "max-display-delay", 0i32);
    set_if(dec, "qos", false);
}

/// How pictures get from the decoder to the sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// The decoder's dmabuf is what GTK draws.
    DmaBuf,
    /// VA converts to an RGB dmabuf first (GTK or its sink cannot take the decoder's own layout).
    VaConvert,
    /// NVIDIA GL textures, converted to RGB on the GPU.
    Gl,
    /// Main memory, uploaded and converted by GTK.
    Memory,
    /// Main memory, uploaded and converted by GStreamer's GL.
    Upload,
    /// Main memory, converted by the CPU.
    Convert,
}

const DMABUF: &str = "memory:DMABuf";
const GL: &str = "memory:GLMemory";

/// The part of `caps` in memory of type `feature` (`None`: plain main memory).
fn only(caps: &gst::Caps, feature: Option<&str>) -> gst::Caps {
    caps.iter_with_features()
        .filter(|(_, f)| match feature {
            Some(x) => f.contains(x),
            None => f.is_empty() || (f.size() == 1 && f.contains("memory:SystemMemory")),
        })
        .map(|(s, f)| (s.to_owned(), f.to_owned()))
        .collect()
}

impl Route {
    fn choose(d: &Decoder, dec: &gst::Element, sink: &gst::Element, gtk_sink: bool) -> Route {
        let pad_caps = |e: &gst::Element, n: &str| {
            e.static_pad(n).map_or_else(gst::Caps::new_empty, |p| p.query_caps(None))
        };
        let (out, takes) = (pad_caps(dec, "src"), pad_caps(sink, "sink"));
        let shares = |f: Option<&str>| only(&out, f).can_intersect(&only(&takes, f));
        if !gtk_sink {
            return Route::Convert;
        }
        // A sink that takes YUV from main memory was built for a GTK that converts YUV with the
        // right matrix; older ones leave a YUV dmabuf's colours to the driver.
        let yuv = shares(None);
        if d.api == Api::Va && d.on_display_gpu && !only(&takes, Some(DMABUF)).is_empty() {
            if yuv && shares(Some(DMABUF)) {
                return Route::DmaBuf;
            }
            if gst::ElementFactory::find(&postproc(&d.element)).is_some() {
                return Route::VaConvert;
            }
        }
        let gl = !only(&takes, Some(GL)).is_empty();
        if d.api == Api::Nvidia && d.on_display_gpu && gl {
            return Route::Gl;
        }
        match (yuv, gl) {
            (true, _) => Route::Memory,
            (false, true) => Route::Upload,
            _ => Route::Convert,
        }
    }

    fn elements(self, d: &Decoder) -> Result<Vec<gst::Element>, String> {
        let filter = |caps: &str| {
            let f = element("capsfilter")?;
            let caps: gst::Caps = caps.parse().map_err(|_| "caps".to_owned())?;
            f.set_property("caps", &caps);
            Ok::<_, String>(f)
        };
        Ok(match self {
            Route::DmaBuf => vec![filter("video/x-raw(memory:DMABuf)")?],
            Route::VaConvert => vec![element(&postproc(&d.element))?, filter("video/x-raw(memory:DMABuf)")?],
            Route::Gl => vec![filter("video/x-raw(memory:GLMemory)")?, element("glcolorconvert")?],
            Route::Memory => vec![filter("video/x-raw")?],
            Route::Upload => vec![filter("video/x-raw")?, element("glupload")?, element("glcolorconvert")?],
            Route::Convert => {
                let c = element("videoconvert")?;
                set_if(&c, "n-threads", 2u32);
                vec![filter("video/x-raw")?, c]
            }
        })
    }
}

/// `vah264dec` -> `vapostproc`, `varenderD129h264dec` -> `varenderD129postproc`.
fn postproc(decoder: &str) -> String {
    let front = decoder.trim_end_matches("dec").trim_end_matches("h264").trim_end_matches("h265");
    format!("{front}postproc")
}

/// What the pixels mean. The phone's own statement wins for matrix, range and primaries; missing
/// parts mean BT.709 limited range. The transfer is always sRGB: a phone screen's pixels are sRGB
/// whatever the encoder writes, and converting from the BT.709 curve would wash out dark colours.
fn colours(given: Option<&str>, rgb: bool) -> Option<gst_video::VideoColorimetry> {
    use gst_video::{VideoColorMatrix as M, VideoColorPrimaries as P, VideoColorRange as R, VideoTransferFunction as T};
    /// `GST_VIDEO_TRANSFER_SMPTE2084` and `ARIB_STD_B67` (their names need a newer GStreamer).
    const HDR: [i32; 2] = [14, 15];
    let c = given.and_then(|s| s.parse::<gst_video::VideoColorimetry>().ok());
    if c.as_ref().is_some_and(|c| HDR.contains(&c.transfer().into_glib())) {
        return None;
    }
    let primaries = c.as_ref().map(|c| c.primaries()).filter(|p| *p != P::Unknown).unwrap_or(P::Bt709);
    if rgb {
        return Some(gst_video::VideoColorimetry::new(R::Range0_255, M::Rgb, T::Srgb, primaries));
    }
    let range = c.as_ref().map(|c| c.range()).filter(|r| *r != R::Unknown).unwrap_or(R::Range16_235);
    let matrix = c.as_ref().map(|c| c.matrix()).filter(|m| !matches!(m, M::Unknown | M::Rgb)).unwrap_or(M::Bt709);
    Some(gst_video::VideoColorimetry::new(range, matrix, T::Srgb, primaries))
}

/// Rewrites the colorimetry of a caps event in place.
fn fix_colours(info: &mut gst::PadProbeInfo<'_>) {
    let Some(gst::PadProbeData::Event(e)) = &info.data else { return };
    let gst::EventView::Caps(c) = e.view() else { return };
    let mut caps = c.caps_owned();
    let Some(s) = caps.structure(0) else { return };
    let format = s.get::<&str>("format").unwrap_or("");
    let drm = s.get::<&str>("drm-format").unwrap_or("");
    let yuv_fourcc = ["NV", "P0", "YU", "YV", "XV", "UY", "VY"];
    let rgb = if format == "DMA_DRM" {
        !yuv_fourcc.iter().any(|p| drm.starts_with(p))
    } else {
        ["RGB", "BGR", "xRGB", "xBGR", "ARGB", "ABGR"].iter().any(|p| format.starts_with(p))
    };
    let Some(wanted) = colours(s.get::<&str>("colorimetry").ok(), rgb) else { return };
    caps.make_mut().set("colorimetry", wanted.to_string());
    info.data = Some(gst::PadProbeData::Event(gst::event::Caps::new(&caps)));
}

/// Wraps an RGBA sample without copying it.
fn memory_texture(sample: &gst::Sample) -> Option<gdk::Texture> {
    struct Mapped(gst::MappedBuffer<gst::buffer::Readable>, usize);
    impl AsRef<[u8]> for Mapped {
        fn as_ref(&self) -> &[u8] {
            self.0.as_slice().get(self.1..).unwrap_or(&[])
        }
    }
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let (w, h) = (i32::try_from(info.width()).ok()?, i32::try_from(info.height()).ok()?);
    let stride = usize::try_from(*info.stride().first()?).ok()?;
    let offset = *info.offset().first()?;
    let map = sample.buffer_owned()?.into_mapped_buffer_readable().ok()?;
    if map.size() < offset + stride * usize::try_from(h).ok()? {
        return None;
    }
    let bytes = glib::Bytes::from_owned(Mapped(map, offset));
    Some(gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, stride).upcast())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_burst_after_a_silence_is_not_a_stuck_decoder() {
        let t0 = Instant::now();
        let mut s = Stall::default();
        for i in 0..60 {
            assert!(!s.fed(t0 + ms(i * 16)));
            s.restart();
        }
        // The link stood still, then everything arrives within a few milliseconds.
        assert!((0..40).all(|i| !s.fed(t0 + ms(3_000) + Duration::from_micros(i * 100))));
        // The same when the units before the silence brought no picture (they were damaged).
        assert!((0..20).all(|i| !s.fed(t0 + ms(9_000) + Duration::from_micros(i * 100))));
    }

    #[test]
    fn a_stuck_decoder_is_still_noticed() {
        let stuck_after = |every: u64| {
            let t0 = Instant::now();
            let mut s = Stall::default();
            (0..1_000).find(|i| s.fed(t0 + ms(i * every))).map(|i| i * every)
        };
        assert_eq!(stuck_after(10), Some(1_500), "after 1.5 s of a fast stream");
        assert_eq!(stuck_after(200), Some(2_200), "after 12 units of a slow one");
        assert_eq!(stuck_after(1_000), Some(11_000), "also when only keyframes go in");
    }

    /// One feeding end with a decoder entry nobody reads.
    fn feeding() -> (Input, async_channel::Receiver<Msg>) {
        gst::init().expect("gstreamer");
        let (tx, rx) = async_channel::unbounded();
        let shared = Arc::new(Shared::new(Codec::H264, tx));
        attach(&shared);
        (Input(shared), rx)
    }

    fn attach(shared: &Shared) {
        lock(&shared.feeder).src = Some((gst_app::AppSrc::builder().build(), 1));
    }

    fn unit(keyframe: bool) -> AccessUnit {
        let data = if keyframe {
            include_bytes!("clips/probe.h264").to_vec()
        } else {
            vec![0, 0, 0, 1, 0x41, 0x9A, 1, 2]
        };
        AccessUnit { data, pts_us: 0, keyframe, config: keyframe, rotation: 0 }
    }

    fn requests(rx: &async_channel::Receiver<Msg>) -> usize {
        std::iter::from_fn(|| rx.try_recv().ok()).filter(|m| matches!(m, Msg::NeedKeyframe)).count()
    }

    /// The newest unit comes out as a picture.
    fn picture(s: &Shared) {
        let unit = lock(&s.in_flight).drain(..).next_back().expect("a unit is in the decoder");
        assert!(s.decoded(&unit));
    }

    #[test]
    fn the_next_decoder_starts_at_a_keyframe() {
        let (input, rx) = feeding();
        input.push(unit(true));
        input.push(unit(false));
        assert_eq!(requests(&rx), 0);
        // The decoder is being replaced while pictures keep coming.
        input.0.detach();
        input.push(unit(false));
        input.push(unit(false));
        assert!(lock(&input.0.feeder).backlog.is_empty(), "nothing the new decoder cannot use");
        assert_eq!(requests(&rx), 1, "asked for at once, not after the switch");
        input.push(unit(true));
        input.push(unit(false));
        assert_eq!(lock(&input.0.feeder).backlog.len(), 2);
        // A second stop finds no decoder: what is kept for the next one stays usable.
        input.0.detach();
        input.push(unit(false));
        assert_eq!(lock(&input.0.feeder).backlog.len(), 3);
    }

    #[test]
    fn one_wait_for_a_keyframe_is_one_interruption() {
        let (input, rx) = feeding();
        let s = &input.0;
        let count = || {
            let mut stats = Stats::default();
            s.meter.fill(Instant::now(), &mut stats);
            stats.interruptions
        };
        // Joining a stream late is not an interruption of it.
        input.push(unit(false));
        assert_eq!((requests(&rx), count()), (1, 0));
        input.push(unit(true));
        picture(s);

        input.push(unit(false));
        let late = lock(&s.in_flight).pop_back().expect("in the decoder");
        lock(&s.feeder).last_keyframe_request = None;
        s.resync();
        for _ in 0..2 {
            std::thread::sleep(KEYFRAME_EVERY + ms(10));
            input.push(unit(false));
        }
        assert_eq!((requests(&rx), count()), (3, 1), "requests repeat, the wait is one");
        // A picture from before the loss does not end it.
        assert!(s.decoded(&late));
        s.resync();
        assert_eq!(count(), 1);
        input.push(unit(true));
        picture(s);
        s.resync();
        assert_eq!(count(), 2, "the next loss is another one");
    }

    #[test]
    fn colours_default_to_bt709_limited_and_srgb_transfer() {
        let _ = gst::init();
        let s = |g, rgb| colours(g, rgb).map(|c| c.to_string());
        assert_eq!(s(None, false).as_deref(), Some("2:3:7:1"));
        // Only the matrix was given (as x264 writes it).
        assert_eq!(s(Some("0:3:0:0"), false).as_deref(), Some("2:3:7:1"));
        // The phone says BT.601: its matrix and primaries stay.
        assert_eq!(s(Some("bt601"), false).as_deref(), Some("2:4:7:4"));
        // Full range stays full range.
        assert_eq!(s(Some("1:4:0:1"), false).as_deref(), Some("1:4:7:1"));
        assert_eq!(s(Some("bt709"), true).as_deref(), Some("sRGB"));
        assert_eq!(s(Some("bt2100-pq"), false), None, "HDR is left alone");
    }

    #[test]
    fn postproc_belongs_to_the_same_device() {
        assert_eq!(postproc("vah264dec"), "vapostproc");
        assert_eq!(postproc("vah265dec"), "vapostproc");
        assert_eq!(postproc("varenderD129h264dec"), "varenderD129postproc");
    }
}
