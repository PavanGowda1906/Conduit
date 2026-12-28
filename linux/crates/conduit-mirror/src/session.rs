//! One running session: start the server on the phone, connect its three sockets, pump them, and take
//! everything away again.
//!
//! A supervisor task owns the phone side. It outlives the [`MirrorSession`] handle, so dropping the handle
//! (or the `connect` future) from any thread is enough for a complete cleanup:
//!
//! 1. push the jar and open the adb forward, in parallel;
//! 2. start the server, retry the first socket until its dummy byte arrives, open the others, read the
//!    phone's name;
//! 3. remove the forward (live connections stay) and pump until a stream ends or the handle goes away;
//! 4. lift what is still pressed, close the sockets, report the end, wait for the server to leave by itself
//!    (it then restores the settings it changed), and only force it if it doesn't.
//!
//! Logs hold the route, durations and exit kinds; never the phone's name, its output or anything typed.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use conduit_adb::{Adb, AdbError, Scid, Serial};
use conduit_scrcpy::output::{LineScanner, VirtualDisplayInfo};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::process::Child;
use tokio::sync::{oneshot, watch, Notify};
use tokio::task::{JoinHandle, JoinSet};

use crate::control::ControlMessage;
use crate::demux::{
    audio_start, parse_header, read_device_message, read_header, read_payload, video_start, AudioPacket,
    DeviceMessage, DeviceMessageError, Header, StreamStart, VideoPacket,
};
use crate::encoder;
use crate::error::{EndReason, MirrorError};
use crate::install::ServerInstall;
use crate::media::{AudioItem, AudioQueue, Limits, Push, VideoItem, VideoQueue};
use crate::options::{SessionOptions, VideoSource};
use crate::queue::{write_messages, MirrorControl};
use crate::sink::MirrorSink;
use crate::true_mouse::{self, Target};

/// Pause between attempts to reach a server that is still starting.
const CONNECT_RETRY: Duration = Duration::from_millis(50);
/// The device name field on the first socket.
const NAME_BYTES: usize = 64;
/// How long a server may take to leave after its sockets closed.
const EXIT_GRACE: Duration = Duration::from_millis(1500);
/// How long to look for the reason when a stream ended by itself.
const REASON_GRACE: Duration = Duration::from_millis(700);
/// How long the last key releases may take to leave.
const FLUSH_GRACE: Duration = Duration::from_millis(150);
/// How long a consumer callback may still run once the session is over.
const SINK_GRACE: Duration = Duration::from_secs(2);
/// How long the mouse helper may take to leave, its file included.
const MOUSE_GRACE: Duration = Duration::from_secs(3);
const READ_BUFFER: usize = 256 * 1024;
/// adb's own exit status when the connection to the phone broke.
const ADB_LOST: i32 = 255;

/// Counters since the session started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MirrorStats {
    /// Pictures received, dropped ones included.
    pub video_frames: u64,
    pub video_bytes: u64,
    /// Pictures dropped because the consumer fell behind.
    pub dropped_frames: u64,
    /// Fresh key frames asked for because of that.
    pub video_resets: u64,
    pub audio_packets: u64,
    pub audio_bytes: u64,
}

#[derive(Default)]
struct Counters {
    video_frames: AtomicU64,
    video_bytes: AtomicU64,
    video_resets: AtomicU64,
    audio_packets: AtomicU64,
    audio_bytes: AtomicU64,
}

/// A running mirror. Dropping it ends the session; [`MirrorSession::stop`] also waits for the cleanup.
pub struct MirrorSession {
    control: MirrorControl,
    device_name: String,
    display: watch::Receiver<Option<VirtualDisplayInfo>>,
    counters: Arc<Counters>,
    video: Arc<VideoQueue>,
    /// Dropped to end the session.
    stop: watch::Sender<()>,
    done: watch::Receiver<bool>,
}

impl MirrorSession {
    /// Starts mirroring the phone `serial` (its USB serial, or Conduit's bridge). Must run inside a tokio
    /// runtime with I/O and time enabled. Dropping the future cancels the start and cleans up.
    ///
    /// `sink` callbacks may begin before this returns. If it fails nothing is left on the phone and
    /// [`MirrorSink::ended`] is not called.
    pub async fn connect(
        adb: &Adb,
        serial: &Serial,
        install: &ServerInstall,
        options: SessionOptions,
        sink: Arc<dyn MirrorSink>,
    ) -> Result<MirrorSession, MirrorError> {
        let params = options.server_params(serial)?;
        let (stop, stopped) = watch::channel(());
        let (done_tx, done) = watch::channel(false);
        let (ready_tx, ready) = oneshot::channel();
        let (display_tx, display) = watch::channel(None);
        let phone = PhoneSide::new(adb.clone(), serial.clone(), Scid::from_random(random_bits()));
        let shared = Shared {
            control: MirrorControl::of(options.is_flexible(), options.is_camera()),
            counters: Arc::default(),
            video: Arc::new(VideoQueue::new(Limits::VIDEO)),
            sink,
        };
        let (control, counters, video) = (shared.control.clone(), shared.counters.clone(), shared.video.clone());
        let log = ServerLog { state: Arc::default(), display: display_tx, sink: shared.sink.clone() };
        let (install, shown) = (install.clone(), display.clone());
        tokio::spawn(async move {
            supervise(phone, install, params, options, shared, log, shown, stopped, ready_tx).await;
            let _ = done_tx.send(true);
        });
        // `stop` lives here until the session takes it, so dropping this future ends the supervisor too.
        let device_name = ready.await.map_err(|_| MirrorError::Cancelled)??;
        Ok(MirrorSession { control, device_name, display, counters, video, stop, done })
    }

    /// Sends input and commands. Clones stay valid, and do nothing once the session is over.
    pub fn control(&self) -> MirrorControl {
        self.control.clone()
    }

    /// The phone's own name. Personal: show it, don't log it.
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// The virtual display, once the phone has created it.
    pub fn display(&self) -> Option<VirtualDisplayInfo> {
        *self.display.borrow()
    }

    /// Waits for the virtual display. `None` when the session has none, ends, or takes longer than `limit`.
    pub async fn wait_display(&self, limit: Duration) -> Option<VirtualDisplayInfo> {
        let mut rx = self.display.clone();
        let mut done = self.done.clone();
        tokio::select! {
            r = tokio::time::timeout(limit, rx.wait_for(Option::is_some)) => r.ok()?.ok().and_then(|d| *d),
            _ = done.wait_for(|d| *d) => None,
        }
    }

    pub fn stats(&self) -> MirrorStats {
        let c = &self.counters;
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        MirrorStats {
            video_frames: get(&c.video_frames),
            video_bytes: get(&c.video_bytes),
            dropped_frames: self.video.dropped(),
            video_resets: get(&c.video_resets),
            audio_packets: get(&c.audio_packets),
            audio_bytes: get(&c.audio_bytes),
        }
    }

    /// Ends the session and waits until the phone is clean: server gone, its file and the forward removed.
    pub async fn stop(self) {
        let MirrorSession { stop, mut done, .. } = self;
        drop(stop);
        let _ = done.wait_for(|d| *d).await;
    }
}

impl std::fmt::Debug for MirrorSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MirrorSession").field("stats", &self.stats()).finish_non_exhaustive()
    }
}

/// Random enough to keep two sessions' socket names apart (it is not a secret).
pub(crate) fn random_bits() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.write_u128(t.as_nanos());
    }
    let v = h.finish();
    (v >> 32) as u32 ^ v as u32
}

/// What the pump tasks share.
struct Shared {
    control: MirrorControl,
    counters: Arc<Counters>,
    video: Arc<VideoQueue>,
    sink: Arc<dyn MirrorSink>,
}

/// Everything the session put on the phone or in the adb server.
struct PhoneSide {
    adb: Adb,
    serial: Serial,
    scid: Scid,
    /// Its own task, so cancelling the start can't lose a forward adb has already made.
    forwarding: Option<JoinHandle<Result<u16, AdbError>>>,
    port: Option<u16>,
    child: Option<Child>,
    /// Something of ours may be on the phone.
    touched: bool,
}

impl PhoneSide {
    fn new(adb: Adb, serial: Serial, scid: Scid) -> PhoneSide {
        PhoneSide { adb, serial, scid, forwarding: None, port: None, child: None, touched: false }
    }

    async fn forward(&mut self) -> Result<u16, AdbError> {
        if let Some(task) = self.forwarding.as_mut() {
            let result = task.await.unwrap_or_else(|e| Err(AdbError::Spawn(e.to_string())));
            self.forwarding = None;
            self.port = Some(result?);
        }
        self.port.ok_or(AdbError::Refused("no forward"))
    }

    async fn close_tunnel(&mut self) {
        if let Some(port) = self.port {
            // A phone that went away took its forwards along; adb then reports a failure we can ignore.
            if self.adb.close_mirror_tunnel(&self.serial, port).await != Err(AdbError::Timeout) {
                self.port = None;
            }
        }
    }

    /// Exit status of the adb process running the server, if it ends within `limit`.
    async fn wait_exit(&mut self, limit: Duration) -> Option<i32> {
        let child = self.child.as_mut()?;
        let status = tokio::time::timeout(limit, child.wait()).await.ok()?.ok()?;
        self.child = None;
        // A signal ended adb itself: the phone did not report anything.
        Some(status.code().unwrap_or(ADB_LOST))
    }

    /// `clean_exit`: the server ran and ended by itself, so it already removed its file.
    async fn tear_down(&mut self, clean_exit: bool) {
        let _ = self.forward().await;
        self.close_tunnel().await;
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(EXIT_GRACE, child.wait()).await;
        }
        if self.touched && !clean_exit {
            let _ = self.adb.clean_mirror_server(&self.serial, self.scid).await;
        }
        self.touched = false;
    }
}

impl Drop for PhoneSide {
    /// Only does something when the runtime shut down under the supervisor. The adb child is killed with its
    /// handle, which ends the server; the forward would stay until the phone is unplugged.
    fn drop(&mut self) {
        if let Some(port) = self.port {
            self.adb.close_mirror_tunnel_detached(&self.serial, port);
        }
    }
}

struct Sockets {
    /// Both are there or, with sound alone, both are not.
    video: Option<TcpStream>,
    audio: Option<TcpStream>,
    control: Option<TcpStream>,
    device_name: String,
}

/// Why the pumps stopped.
enum Exit {
    Stop,
    /// A stream ended or its socket failed.
    Eof,
    Protocol(&'static str),
    /// The server reported a failure in the stream itself.
    Failed,
    SinkPanicked,
    ServerGone,
    /// The phone's video chip does not work ([`encoder`]).
    EncoderFailed,
}

#[allow(clippy::too_many_arguments)] // Called once; a struct would only rename the list.
async fn supervise(
    mut phone: PhoneSide,
    install: ServerInstall,
    params: Vec<String>,
    options: SessionOptions,
    shared: Shared,
    log: ServerLog,
    display: watch::Receiver<Option<VirtualDisplayInfo>>,
    mut stop: watch::Receiver<()>,
    ready: oneshot::Sender<Result<String, MirrorError>>,
) {
    let started = Instant::now();
    let route = if phone.serial.is_bridge() { "wifi" } else { "usb" };
    let log_state = log.state.clone();
    let launched = tokio::select! {
        biased;
        () = handle_dropped(&mut stop) => Err(MirrorError::Cancelled),
        r = tokio::time::timeout(options.connect_timeout, launch(&mut phone, &install, &params, &options, log)) =>
            r.unwrap_or(Err(MirrorError::Timeout)),
    };
    let sockets = match launched {
        Ok(s) => s,
        Err(e) => {
            log::warn!("mirror over {route} failed after {} ms", started.elapsed().as_millis());
            phone.tear_down(false).await;
            let _ = ready.send(Err(e));
            return;
        }
    };
    log::info!("mirror over {route} connected in {} ms", started.elapsed().as_millis());
    if ready.send(Ok(sockets.device_name.clone())).is_err() {
        drop(sockets);
        let status = phone.wait_exit(EXIT_GRACE).await;
        phone.tear_down(status.is_some_and(|s| s != ADB_LOST)).await;
        return;
    }

    let mut pumps = Pumps::start(sockets, &shared);
    if options.screen_off {
        shared.control.send(ControlMessage::DisplayPower(false));
    }
    if let VideoSource::NewDisplay(d) = &options.source {
        if let Some(package) = &d.start_app {
            shared.control.send(ControlMessage::StartApp(package.clone()));
        }
    }
    let mouse = (options.true_mouse && options.pictures_the_whole_display()).then(|| {
        let target = match options.source {
            VideoSource::NewDisplay(_) => Target::Virtual(display),
            VideoSource::MainDisplay { .. } | VideoSource::Camera(_) | VideoSource::Off => Target::PhoneScreen,
        };
        let (adb, serial) = (phone.adb.clone(), phone.serial.clone());
        tokio::spawn(true_mouse::run(adb, serial, phone.scid, target, shared.control.clone()))
    });
    // Connected sockets don't need the forward any more, so nothing is left behind even after a crash.
    phone.close_tunnel().await;

    let mut status = None;
    let exit = tokio::select! {
        biased;
        () = handle_dropped(&mut stop) => Exit::Stop,
        () = log_state.encoder_gave_up(started), if options.software_encoder.is_none() => Exit::EncoderFailed,
        e = pumps.next_exit() => e,
        s = phone.wait_exit(Duration::MAX) => {
            status = s;
            Exit::ServerGone
        }
    };
    let reason = match exit {
        Exit::Stop => {
            shared.control.release_all();
            shared.control.finish();
            pumps.flush_control().await;
            EndReason::Stopped
        }
        Exit::Protocol(what) => EndReason::Protocol(what),
        Exit::SinkPanicked => EndReason::SinkFailed,
        Exit::EncoderFailed => EndReason::EncoderFailed,
        Exit::Eof | Exit::Failed | Exit::ServerGone => {
            // The exit status tells a server that gave up from a cable that was pulled.
            if status.is_none() {
                status = phone.wait_exit(REASON_GRACE).await;
            }
            log_state.reason(status, matches!(exit, Exit::Failed))
        }
    };
    log::info!("mirror over {route} ended ({}) after {} s", reason_kind(&reason), started.elapsed().as_secs());
    shared.control.close();
    pumps.finish(&shared.video).await;
    shared.sink.ended(reason);
    if let Some(mut m) = mouse {
        // It lifts what is held and takes its file away.
        if tokio::time::timeout(MOUSE_GRACE, &mut m).await.is_err() {
            m.abort();
        }
    }

    if status.is_none() {
        // The sockets are closed: the server restores the phone's settings and leaves.
        status = phone.wait_exit(EXIT_GRACE).await;
    }
    phone.tear_down(status.is_some_and(|s| s != ADB_LOST)).await;
}

fn reason_kind(r: &EndReason) -> &'static str {
    match r {
        EndReason::Stopped => "stopped",
        EndReason::Disconnected => "disconnected",
        EndReason::ServerFailed(_) => "server failed",
        EndReason::EncoderFailed => "encoder failed",
        EndReason::SoundEncoderMissing => "no sound encoder",
        EndReason::Protocol(_) => "protocol",
        EndReason::SinkFailed => "viewer failed",
    }
}

/// Resolves when the sender half is dropped; nothing is ever sent.
async fn handle_dropped(stop: &mut watch::Receiver<()>) {
    while stop.changed().await.is_ok() {}
}

async fn launch(
    phone: &mut PhoneSide,
    install: &ServerInstall,
    params: &[String],
    options: &SessionOptions,
    log: ServerLog,
) -> Result<Sockets, MirrorError> {
    let log_state = log.state.clone();
    let (adb, serial, scid) = (phone.adb.clone(), phone.serial.clone(), phone.scid);
    phone.touched = true;
    phone.forwarding = Some(tokio::spawn({
        let (adb, serial) = (adb.clone(), serial.clone());
        async move { adb.open_mirror_tunnel(&serial, scid).await }
    }));
    let (pushed, port) = tokio::join!(adb.push_mirror_server(&serial, install.jar(), scid), phone.forward());
    pushed?;
    let port = port?;

    let mut child = adb.spawn_mirror_server(&serial, scid, install.version(), params)?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    phone.child = Some(child);
    let out = stdout.map(|s| tokio::spawn(log.clone().read(s, false)));
    let err = stderr.map(|s| tokio::spawn(log.read(s, true)));

    let connecting = connect_sockets(port, options.has_picture(), options.has_audio());
    let result = tokio::select! {
        r = connecting => r,
        _ = phone.wait_exit(Duration::MAX) => {
            // Read what it had to say before giving up.
            for task in [out, err].into_iter().flatten() {
                let _ = tokio::time::timeout(Duration::from_millis(300), task).await;
            }
            Err(log_state.launch_error())
        }
    };
    result
}

/// The forward accepts connections before the server listens, and then closes them; only the server's dummy
/// byte proves a real connection. The caller bounds the retries with the connect timeout.
async fn connect_sockets(port: u16, picture: bool, audio: bool) -> Result<Sockets, MirrorError> {
    let address = (Ipv4Addr::LOCALHOST, port);
    let mut first = loop {
        if let Ok(mut s) = TcpStream::connect(address).await {
            match s.read_u8().await {
                Ok(0) => break s,
                Ok(_) => return Err(MirrorError::Protocol("no greeting")),
                Err(_) => {}
            }
        }
        tokio::time::sleep(CONNECT_RETRY).await;
    };
    let mut name = [0u8; NAME_BYTES];
    if !picture {
        // The greeting and the name come on the first socket there is.
        first.read_exact(&mut name).await?;
        return Ok(Sockets { video: None, audio: Some(first), control: None, device_name: parse_name(&name) });
    }
    // The server accepts in this order and sends its name only after the last one.
    let audio = if audio { Some(TcpStream::connect(address).await?) } else { None };
    let control = TcpStream::connect(address).await?;
    control.set_nodelay(true)?;
    first.read_exact(&mut name).await?;
    Ok(Sockets { video: Some(first), audio, control: Some(control), device_name: parse_name(&name) })
}

fn parse_name(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).chars().filter(|c| !c.is_control()).collect()
}

/// The tasks and threads moving data while the session runs.
struct Pumps {
    tasks: JoinSet<Exit>,
    writer: Option<JoinHandle<std::io::Result<()>>>,
    audio: Option<Arc<AudioQueue>>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Pumps {
    fn start(sockets: Sockets, shared: &Shared) -> Pumps {
        let mut tasks = JoinSet::new();
        let mut threads = Vec::new();
        let alone = sockets.video.is_none();
        if let Some(socket) = sockets.video {
            let sink = shared.sink.clone();
            let video = shared.video.clone();
            spawn_consumer("conduit-video", &mut tasks, &mut threads, move || {
                while let Some(item) = video.pop() {
                    match item {
                        VideoItem::Codec(c) => sink.video_codec(c),
                        VideoItem::Size(s) => sink.video_size(s),
                        VideoItem::Packet(p) => sink.video_packet(p),
                    }
                }
            });
            tasks.spawn(pump_video(socket, shared.video.clone(), shared.control.clone(), shared.counters.clone()));
        }
        let audio = sockets.audio.map(|socket| {
            let queue = Arc::new(AudioQueue::new(Limits::AUDIO));
            let (sink, items) = (shared.sink.clone(), queue.clone());
            spawn_consumer("conduit-audio", &mut tasks, &mut threads, move || {
                while let Some(item) = items.pop() {
                    match item {
                        AudioItem::Codec(c) => sink.audio_codec(c),
                        AudioItem::Unavailable => sink.audio_unavailable(),
                        AudioItem::Packet(p) => sink.audio_packet(p),
                    }
                }
            });
            let pump = pump_audio(socket, queue.clone(), shared.counters.clone());
            tasks.spawn(async move {
                let end = pump.await;
                // Beside a picture it never ends the session: the picture goes on without sound, and if the
                // whole server is gone the video socket says so.
                if alone { end } else { std::future::pending().await }
            });
            queue
        });
        let writer = sockets.control.map(|control| {
            let (read, write): (OwnedReadHalf, OwnedWriteHalf) = control.into_split();
            tasks.spawn(pump_device_messages(read, shared.sink.clone()));
            tokio::spawn(write_messages(shared.control.clone(), write))
        });
        Pumps { tasks, writer, audio, threads }
    }

    /// The first task that ends decides. Cancel-safe: the writer stays in `self`, the
    /// last key releases go through it.
    async fn next_exit(&mut self) -> Exit {
        loop {
            let written = async {
                match self.writer.as_mut() {
                    Some(writer) => drop(writer.await),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                next = self.tasks.join_next() => match next {
                    Some(Ok(e)) => return e,
                    Some(Err(e)) if e.is_panic() => return Exit::SinkPanicked,
                    Some(Err(_)) => {}
                    None => return Exit::Eof,
                },
                () = written => {
                    self.writer = None;
                    return Exit::Eof;
                }
            }
        }
    }

    async fn flush_control(&mut self) {
        if let Some(writer) = self.writer.as_mut() {
            if tokio::time::timeout(FLUSH_GRACE, writer).await.is_ok() {
                self.writer = None;
            }
        }
    }

    /// Closes the sockets and waits until no consumer callback is running.
    async fn finish(mut self, video: &VideoQueue) {
        video.close();
        if let Some(q) = &self.audio {
            q.close();
        }
        if let Some(writer) = self.writer.take() {
            writer.abort();
            let _ = writer.await;
        }
        self.tasks.shutdown().await;
        let deadline = Instant::now() + SINK_GRACE;
        while self.threads.iter().any(|t| !t.is_finished()) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        if self.threads.iter().any(|t| !t.is_finished()) {
            log::warn!("a mirror callback is still running after the session ended");
        }
    }
}

/// Runs `body` on its own thread, and a task that ends the session if the thread panics.
fn spawn_consumer(
    name: &str,
    tasks: &mut JoinSet<Exit>,
    threads: &mut Vec<std::thread::JoinHandle<()>>,
    body: impl FnOnce() + Send + 'static,
) {
    let (alive, ended) = oneshot::channel::<()>();
    let thread = std::thread::Builder::new().name(name.to_owned()).spawn(move || {
        body();
        // Not reached by a panic: the sender is then dropped unused.
        let _ = alive.send(());
    });
    if let Ok(t) = thread {
        threads.push(t);
    }
    tasks.spawn(async move {
        match ended.await {
            Ok(()) => std::future::pending().await,
            Err(_) => Exit::SinkPanicked,
        }
    });
}

async fn pump_video(
    socket: TcpStream,
    queue: Arc<VideoQueue>,
    control: MirrorControl,
    counters: Arc<Counters>,
) -> Exit {
    let mut socket = BufReader::with_capacity(READ_BUFFER, socket);
    let Ok(id) = socket.read_u32().await else { return Exit::Eof };
    match video_start(id) {
        StreamStart::Codec(c) => queue.push_codec(c, Instant::now()),
        StreamStart::Failed => return Exit::Failed,
        StreamStart::Disabled | StreamStart::Unknown => return Exit::Protocol("unknown video codec"),
    }
    let mut sized = false;
    loop {
        let header = match read_header(&mut socket).await {
            Ok(Some(h)) => h,
            Ok(None) | Err(_) => return Exit::Eof,
        };
        let (pts_us, config, keyframe, len) = match parse_header(&header) {
            Err(what) => return Exit::Protocol(what),
            Ok(Header::Session(size)) => {
                sized = true;
                control.size_changed(size);
                queue.push_size(size, Instant::now());
                continue;
            }
            Ok(Header::Media { .. }) if !sized => return Exit::Protocol("picture without a size"),
            Ok(Header::Media { pts_us, config, keyframe, len }) => (pts_us, config, keyframe, len),
        };
        let Ok(data) = read_payload(&mut socket, len).await else { return Exit::Eof };
        counters.video_bytes.fetch_add(u64::from(len), Ordering::Relaxed);
        counters.video_frames.fetch_add(u64::from(!config), Ordering::Relaxed);
        let packet = VideoPacket { data, pts_us, config, keyframe, discontinuity: false };
        match queue.push_packet(packet, Instant::now()) {
            Push::Done => {}
            Push::NeedKeyframe => {
                counters.video_resets.fetch_add(1, Ordering::Relaxed);
                control.send(ControlMessage::ResetVideo);
            }
            Push::Closed => return Exit::Eof,
        }
    }
}

async fn pump_audio(socket: TcpStream, queue: Arc<AudioQueue>, counters: Arc<Counters>) -> Exit {
    let mut socket = BufReader::with_capacity(16 * 1024, socket);
    if let Ok(id) = socket.read_u32().await {
        match audio_start(id) {
            StreamStart::Codec(c) => {
                queue.push(AudioItem::Codec(c), Instant::now());
                while let Ok(Some(header)) = read_header(&mut socket).await {
                    let Ok(Header::Media { pts_us, config, len, .. }) = parse_header(&header) else { break };
                    let Ok(data) = read_payload(&mut socket, len).await else { break };
                    counters.audio_packets.fetch_add(u64::from(!config), Ordering::Relaxed);
                    counters.audio_bytes.fetch_add(u64::from(len), Ordering::Relaxed);
                    let packet = AudioPacket { data, pts_us, config, discontinuity: false };
                    if !queue.push(AudioItem::Packet(packet), Instant::now()) {
                        break;
                    }
                }
            }
            StreamStart::Disabled | StreamStart::Failed | StreamStart::Unknown => {
                queue.push(AudioItem::Unavailable, Instant::now());
                return Exit::Failed;
            }
        }
    }
    Exit::Eof
}

async fn pump_device_messages(socket: OwnedReadHalf, sink: Arc<dyn MirrorSink>) -> Exit {
    let mut socket = BufReader::new(socket);
    loop {
        match read_device_message(&mut socket).await {
            Ok(DeviceMessage::Clipboard(text)) => sink.clipboard(text),
            Ok(DeviceMessage::ClipboardAck(sequence)) => sink.clipboard_ack(sequence),
            Ok(DeviceMessage::UhidOutput { id, data }) => sink.uhid_output(id, &data),
            Err(DeviceMessageError::Io(_)) => return Exit::Eof,
            Err(DeviceMessageError::Protocol(what)) => return Exit::Protocol(what),
        }
    }
}

/// What the server printed, reduced to what explains a failure. In memory only, never logged.
#[derive(Default)]
struct LogState {
    inner: Mutex<LogFacts>,
    /// The encoder failed once more after [`encoder::FAILURES_NEEDED`] times.
    encoder: Notify,
}

#[derive(Default)]
struct LogFacts {
    /// Last `[server] ERROR: …` line, without the prefix.
    error: Option<String>,
    /// Last other line on stderr: adb's or Android's own complaint.
    other: Option<String>,
    version_mismatch: bool,
    encoder_failures: u32,
    /// Android's words when the phone lacks the encoder the sound needs.
    sound_encoder_missing: bool,
    /// The sink knows that the phone takes no input.
    input_refused: bool,
}

impl LogState {
    /// Resolves when the encoder keeps failing right after the start. Later it is something else.
    async fn encoder_gave_up(&self, started: Instant) {
        self.encoder.notified().await;
        if started.elapsed() > encoder::START_WINDOW {
            std::future::pending::<()>().await;
        }
    }

    fn facts(&self) -> std::sync::MutexGuard<'_, LogFacts> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn line(&self, line: &str, stderr: bool) {
        let mut f = self.facts();
        f.sound_encoder_missing |= line.contains("Failed to initialize audio/");
        if let Some((_, message)) = line.split_once("[server] ERROR: ") {
            f.version_mismatch |= message.contains("does not match the client");
            if message.starts_with(encoder::ENCODING_ERROR) {
                f.encoder_failures += 1;
                if f.encoder_failures >= encoder::FAILURES_NEEDED {
                    self.encoder.notify_one();
                }
            }
            f.error = Some(message.trim().chars().take(200).collect());
        } else if stderr && !line.starts_with(char::is_whitespace) && !line.contains("[server]") && !line.trim().is_empty()
        {
            f.other = Some(line.trim().chars().take(200).collect());
        }
    }

    fn summary(&self) -> Option<String> {
        let f = self.facts();
        f.error.clone().or_else(|| f.other.clone())
    }

    fn launch_error(&self) -> MirrorError {
        if self.facts().version_mismatch {
            return MirrorError::VersionMismatch;
        }
        MirrorError::ServerExited { summary: self.summary() }
    }

    /// Why a running session ended by itself. A server that leaves always reports its exit status through
    /// adb; without one the connection broke.
    fn reason(&self, status: Option<i32>, stream_failed: bool) -> EndReason {
        match status {
            Some(s) if s != ADB_LOST && self.facts().sound_encoder_missing => EndReason::SoundEncoderMissing,
            Some(s) if s != ADB_LOST => EndReason::ServerFailed(self.summary()),
            _ if stream_failed => EndReason::ServerFailed(self.summary()),
            _ => EndReason::Disconnected,
        }
    }
}

#[derive(Clone)]
struct ServerLog {
    state: Arc<LogState>,
    display: watch::Sender<Option<VirtualDisplayInfo>>,
    sink: Arc<dyn MirrorSink>,
}

impl ServerLog {
    async fn read<R: AsyncRead + Unpin>(self, mut pipe: R, stderr: bool) {
        let mut scanner = LineScanner::new();
        let mut chunk = [0u8; 2048];
        while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
            for line in scanner.feed(&chunk[..n]) {
                if let Some(info) = VirtualDisplayInfo::parse(&line) {
                    self.display.send_replace(Some(info));
                    self.sink.display(info);
                } else if let Some(on) = conduit_scrcpy::panel::parse_log_line(&line) {
                    self.sink.panel(on);
                } else if conduit_scrcpy::output::refuses_input(&line) {
                    if !std::mem::replace(&mut self.state.facts().input_refused, true) {
                        self.sink.input_refused();
                    }
                } else {
                    self.state.line(&line, stderr);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_name_field() {
        let mut f = [0u8; NAME_BYTES];
        f[..5].copy_from_slice(b"V2437");
        assert_eq!(parse_name(&f), "V2437");
        assert_eq!(parse_name(&[b'x'; NAME_BYTES]).len(), NAME_BYTES);
        assert_eq!(parse_name(b"a\nb\0c"), "ab");
    }

    #[test]
    fn launch_errors_from_the_log() {
        let log = LogState::default();
        assert!(matches!(log.launch_error(), MirrorError::ServerExited { summary: None }));
        log.line("adb: device offline", true);
        log.line("\tat com.example.Main(Main.java)", true);
        assert_eq!(log.summary().as_deref(), Some("adb: device offline"));
        log.line("[server] ERROR: Could not create default video encoder for h265", true);
        assert_eq!(log.summary().as_deref(), Some("Could not create default video encoder for h265"));
        log.line("[server] ERROR: The server version (5.0) does not match the client (5.1)", true);
        assert!(matches!(log.launch_error(), MirrorError::VersionMismatch));
    }

    #[tokio::test(start_paused = true)]
    async fn the_encoder_gave_up_after_its_second_failure() {
        async fn seen(log: &LogState, started: Instant) -> bool {
            tokio::time::timeout(Duration::from_millis(50), log.encoder_gave_up(started)).await.is_ok()
        }
        let failure = "[server] ERROR: Capture/encoding error: java.lang.IllegalStateException: null";
        let log = LogState::default();
        log.line(failure, true);
        assert!(!seen(&log, Instant::now()).await, "the server asks for another size first");
        log.line("[server] ERROR: Could not invoke method", true);
        assert!(!seen(&log, Instant::now()).await);
        log.line(failure, true);
        assert!(seen(&log, Instant::now()).await);
        log.line(failure, true);
        let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(60)) else { return };
        assert!(!seen(&log, long_ago).await);
    }

    #[test]
    fn end_reasons() {
        let log = LogState::default();
        assert_eq!(log.reason(None, false), EndReason::Disconnected);
        assert_eq!(log.reason(Some(ADB_LOST), false), EndReason::Disconnected);
        assert_eq!(log.reason(None, true), EndReason::ServerFailed(None));
        log.line("[server] ERROR: Video socket send timeout", true);
        assert_eq!(log.reason(Some(1), false), EndReason::ServerFailed(Some("Video socket send timeout".into())));
        log.line("java.lang.IllegalArgumentException: Failed to initialize audio/opus, error 0xfffffffe", true);
        assert_eq!(log.reason(None, false), EndReason::Disconnected);
        assert_eq!(log.reason(Some(1), false), EndReason::SoundEncoderMissing);
    }

    #[test]
    fn session_ids_differ() {
        let ids: std::collections::HashSet<u32> = (0..64).map(|_| random_bits()).collect();
        assert!(ids.len() > 60);
    }
}
