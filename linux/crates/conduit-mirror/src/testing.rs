//! A fake phone for tests and demos: a temporary directory with an `adb` and a `scrcpy` script, and a scrcpy
//! server in this process that streams an Annex B file (or synthetic packets), answers control messages and
//! can rotate, copy text, crash or be unplugged. Sessions reach it through exactly the code that talks to a
//! real phone; no real adb is ever started.
//!
//! ```ignore
//! // ffmpeg -f lavfi -i testsrc2=size=1080x2400:rate=60 -t 10 -c:v libx264 -preset ultrafast -bf 0 \
//! //        -pix_fmt yuv420p -g 60 -bsf:v h264_mp4toannexb portrait.h264
//! let phone = FakePhone::start(FakeConfig {
//!     clips: vec![Clip::file("portrait.h264", VideoCodec::H264, 1080, 2400)?],
//!     ..FakeConfig::default()
//! }).await?;
//! let session = MirrorSession::connect(&phone.adb(), &phone.serial(), &phone.install(), options, sink).await?;
//! ```

use std::io;
use std::net::Ipv4Addr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use conduit_adb::{Adb, AdbPath, Serial};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::control::{ControlMessage, CopyKey, KeyAction, PointerId, Position, TouchAction};
use crate::demux::VideoCodec;
use crate::install::ServerInstall;

/// One encoded picture stream of a fixed size.
#[derive(Clone, Debug)]
pub struct Clip {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    units: Arc<Vec<Unit>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Unit {
    data: Vec<u8>,
    config: bool,
    keyframe: bool,
}

impl Clip {
    /// An Annex B elementary stream (`.h264`, `.h265`), looped. The size must be the file's real one.
    pub fn file(path: impl AsRef<Path>, codec: VideoCodec, width: u32, height: u32) -> io::Result<Clip> {
        let units = split_access_units(&std::fs::read(path)?, codec);
        if !units.iter().any(|u| u.keyframe) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "no key frame in the stream"));
        }
        Ok(Clip { codec, width, height, units: Arc::new(units) })
    }

    /// Packets that look right to the engine but don't decode: a key frame every 30 pictures.
    pub fn synthetic(width: u32, height: u32) -> Clip {
        let mut units = vec![Unit { data: vec![0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2], config: true, keyframe: false }];
        for n in 0..30u8 {
            let keyframe = n == 0;
            let kind = if keyframe { 0x65 } else { 0x41 };
            units.push(Unit { data: vec![0, 0, 0, 1, kind, 0x80, n], config: false, keyframe });
        }
        Clip { codec: VideoCodec::H264, width, height, units: Arc::new(units) }
    }
}

/// How the fake server fails, if it does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Behaviour {
    #[default]
    Normal,
    /// Starts but never accepts a connection.
    NeverListens,
    /// Prints this on stderr and exits before listening.
    ExitsAtStart { status: i32, stderr: String },
    /// Its video chip does not work: no picture without `video_encoder=`.
    BrokenEncoder,
    /// Has no Opus encoder: the server dies of it a moment after the start.
    NoOpus,
    /// Keeps running after the client disconnected, like a hung server.
    IgnoresDisconnect,
}

#[derive(Clone, Debug)]
pub struct FakeConfig {
    /// What the fake `scrcpy --version` prints.
    pub scrcpy_version: String,
    pub device_name: String,
    /// The first clip plays first; [`FakePhone::rotate`] goes to the next one. With a single clip the size is
    /// swapped and the same packets go on, which only synthetic clips survive.
    pub clips: Vec<Clip>,
    pub fps: u32,
    /// False answers that the phone can't capture sound. Otherwise raw sessions get a quiet 440 Hz tone and
    /// Opus sessions get silence.
    pub audio: bool,
    /// Address the phone as Conduit's Wi-Fi bridge instead of a USB serial.
    pub bridge: bool,
    /// Time from starting the server until it listens.
    pub start_delay: Duration,
    pub behaviour: Behaviour,
    /// Conduit's mouse helper can run on this phone.
    pub mouse_helper: bool,
    /// The server says when it switched the phone's panel, as the real one does.
    pub reports_panel: bool,
    /// Stamp every picture with [`clock_us`] at the moment it is sent, to measure delays with.
    pub real_stamps: bool,
}

/// Microseconds on this process's own clock: what [`FakeConfig::real_stamps`] puts on pictures.
pub fn clock_us() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    u64::try_from(START.get_or_init(std::time::Instant::now).elapsed().as_micros()).unwrap_or(0)
}

impl Default for FakeConfig {
    fn default() -> FakeConfig {
        FakeConfig {
            scrcpy_version: "5.1".into(),
            device_name: "Demo Phone".into(),
            clips: vec![Clip::synthetic(1080, 2400)],
            fps: 60,
            audio: true,
            bridge: false,
            start_delay: Duration::ZERO,
            behaviour: Behaviour::Normal,
            mouse_helper: true,
            reports_panel: true,
            real_stamps: false,
        }
    }
}

#[derive(Clone, Debug)]
enum Event {
    Rotate,
    Reset,
    Resize(u16, u16),
    Clipboard(String),
    Lights(u8),
    Hangup,
}

struct State {
    config: FakeConfig,
    dir: PathBuf,
    received: Mutex<Vec<ControlMessage>>,
    /// When each of `received` was read off the socket.
    arrivals: Mutex<Vec<std::time::Instant>>,
    events: broadcast::Sender<Event>,
    sessions: AtomicUsize,
}

impl State {
    fn received(&self) -> MutexGuard<'_, Vec<ControlMessage>> {
        self.received.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    /// Lets the `adb shell` that runs the server exit with `status`. No effect when none waits.
    fn exit_server(&self, status: i32) {
        self.to_server(&status.to_string());
    }

    /// Lets the server print a line of its log.
    fn server_says(&self, line: &str) {
        self.to_server(&format!("say {line}"));
    }

    fn to_server(&self, order: &str) {
        /// `O_NONBLOCK`: opening fails instead of waiting for a reader.
        const NONBLOCK: i32 = 0o4000;
        use std::io::Write;
        if let Ok(mut f) =
            std::fs::OpenOptions::new().write(true).custom_flags(NONBLOCK).open(self.dir.join("exit"))
        {
            let _ = f.write_all(format!("{order}\n").as_bytes());
        }
    }
}

/// The running fake. Dropping it removes its files and ends its connections.
pub struct FakePhone {
    state: Arc<State>,
    accept: JoinHandle<()>,
    adb: Adb,
    serial: Serial,
}

impl FakePhone {
    /// Must run inside a tokio runtime.
    pub async fn start(config: FakeConfig) -> io::Result<FakePhone> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("conduit-fake-phone-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let (serial, name) = if config.bridge {
            (Serial::bridge(40_001), "127.0.0.1:40001")
        } else {
            (Serial::parse("FAKE0001"), "FAKE0001")
        };
        let serial = serial.map_err(io::Error::other)?;
        std::fs::write(dir.join("scrcpy-server"), "not a real server")?;
        write_script(&dir.join("scrcpy"), &format!("echo 'scrcpy {} <fake>'", config.scrcpy_version))?;
        write_script(&dir.join("adb"), &adb_script(&dir, port, name, &config))?;
        let adb = AdbPath::from_path(dir.join("adb")).map(Adb::new).ok_or(io::ErrorKind::NotFound)?;
        let state = Arc::new(State {
            config,
            dir,
            received: Mutex::default(),
            arrivals: Mutex::default(),
            events: broadcast::channel(64).0,
            sessions: AtomicUsize::new(0),
        });
        let accept = tokio::spawn(accept_loop(listener, state.clone()));
        Ok(FakePhone { state, accept, adb, serial })
    }

    pub fn adb(&self) -> Adb {
        self.adb.clone()
    }

    pub fn serial(&self) -> Serial {
        self.serial.clone()
    }

    /// The fake `scrcpy` program, for [`ServerInstall::discover`].
    pub fn scrcpy(&self) -> PathBuf {
        self.state.dir.join("scrcpy")
    }

    pub fn install(&self) -> Result<ServerInstall, crate::MirrorError> {
        ServerInstall::new(&self.state.config.scrcpy_version, self.state.dir.join("scrcpy-server"))
    }

    /// Turns the phone: a new stream with the next clip, or with width and height swapped.
    pub fn rotate(&self) {
        let _ = self.state.events.send(Event::Rotate);
    }

    /// The user copies text on the phone.
    pub fn copy_text(&self, text: &str) {
        let _ = self.state.events.send(Event::Clipboard(text.to_owned()));
    }

    /// scrcpy's server switches the panel by itself, or says so again.
    pub fn panel_switched(&self, on: bool) {
        self.state.server_says(&format!("[server] INFO: Device display turned {}", if on { "on" } else { "off" }));
    }

    /// The lights of the attached keyboard change: bit 0 Num Lock, bit 1 Caps Lock.
    pub fn keyboard_lights(&self, byte: u8) {
        let _ = self.state.events.send(Event::Lights(byte));
    }

    /// The cable is pulled: every connection breaks and adb reports a lost phone.
    pub fn unplug(&self) {
        let _ = self.state.events.send(Event::Hangup);
        self.state.exit_server(255);
    }

    /// The server on the phone gives up with this exit status.
    pub fn crash(&self, status: i32) {
        let _ = self.state.events.send(Event::Hangup);
        self.state.exit_server(status);
    }

    /// Control messages received so far, all sessions together.
    pub fn received(&self) -> Vec<ControlMessage> {
        self.state.received().clone()
    }

    /// When each of [`FakePhone::received`] came off the socket.
    pub fn arrivals(&self) -> Vec<std::time::Instant> {
        self.state.arrivals.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Sessions that got as far as three open sockets.
    pub fn sessions(&self) -> usize {
        self.state.sessions.load(Ordering::Relaxed)
    }

    /// Records that Conduit's mouse helper got, [`crate::true_mouse`]'s 24 bytes each.
    pub fn mouse_records(&self) -> Vec<[u8; 24]> {
        let all = std::fs::read(self.state.dir.join("mouse")).unwrap_or_default();
        all.chunks(24).filter_map(|r| r.try_into().ok()).collect()
    }

    /// Every adb call, one line of arguments each.
    pub fn adb_calls(&self) -> Vec<String> {
        self.state.read("calls").lines().map(str::to_owned).collect()
    }

    /// What is still on the "phone" or in the "adb server": `jar`, `forward`, `server`.
    pub fn leftovers(&self) -> Vec<&'static str> {
        ["jar", "forward", "server", "mousejar"].into_iter().filter(|n| self.state.dir.join(n).exists()).collect()
    }
}

impl Drop for FakePhone {
    fn drop(&mut self) {
        let _ = self.state.events.send(Event::Hangup);
        self.state.exit_server(0);
        self.accept.abort();
        let _ = std::fs::remove_dir_all(&self.state.dir);
    }
}

fn write_script(path: &Path, body: &str) -> io::Result<()> {
    std::fs::write(path, format!("#!/bin/sh\n[ -n \"$CONDUIT_FAKE_PROBE\" ] && exit 0\n{body}\n"))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    // Another thread may have forked while the file was open for writing; until that child execs, running the
    // script fails with "text file busy" (26).
    for _ in 0..200 {
        match std::process::Command::new(path).env("CONDUIT_FAKE_PROBE", "1").status() {
            Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(Duration::from_millis(5)),
            _ => break,
        }
    }
    Ok(())
}

/// The adb side: files stand for what a real phone would hold, and the server process is a script that waits
/// on a pipe for its exit status. It holds the pipe open from before the first connection, so that no status
/// is written while nobody reads.
fn adb_script(dir: &Path, port: u16, serial: &str, config: &FakeConfig) -> String {
    let start = match &config.behaviour {
        Behaviour::ExitsAtStart { status, stderr } => {
            format!("printf '%s\\n' '{}' >&2; rm -f server; exit {status}", stderr.replace('\'', r"'\''"))
        }
        _ => format!(
            "{broken}sleep {delay}; exec 3<>exit; echo \"$*\" > params; echo x >> starts; while read -r status <&3; do case \"$status\" in \"say \"*) echo \"${{status#say }}\" ;; *) break ;; esac; done; rm -f server; exit \"$status\"",
            broken = if config.behaviour == Behaviour::NoOpus {
                r#"case "$*" in *audio_codec=raw*|*audio=false*) ;; *) (sleep 0.3; echo "[server] ERROR: Exception on thread Thread[audio-encoder,5,main]" >&2; echo "java.lang.IllegalArgumentException: Failed to initialize audio/opus, error 0xfffffffe" >&2; sleep 0.1; echo 1 > exit) & ;; esac; "#
            } else if config.behaviour == Behaviour::BrokenEncoder {
                r#"case "$*" in *video_encoder=*) ;; *) (sleep 0.3; for n in 1 2 3; do echo "[server] ERROR: Capture/encoding error: java.lang.IllegalStateException: null" >&2; done) & ;; esac; "#
            } else {
                ""
            },
            delay = config.start_delay.as_secs_f32()
        ),
    };
    format!(
        r#"cd '{dir}' || exit 1
echo "$*" >> calls
if [ "$1" = devices ]; then
  echo "List of devices attached"
  echo "{serial} device usb:1-1 product:demo model:Demo device:demo transport_id:1"
  exit 0
fi
[ "$1" = -s ] && [ "$2" = '{serial}' ] || {{ echo "error: no such device" >&2; exit 1; }}
shift 2
case "$1 $2" in
  "push "*) case "$3" in *conduit-mouse-*) cp "$2" mousejar ;; *) touch jar ;; esac ;;
  "shell rm -f /data/local/tmp/conduit-mouse-"*) rm -f mousejar ;;
  "shell sha256sum "*) sha256sum mousejar ;;
  "shell CLASSPATH=/data/local/tmp/conduit-mouse-"*) {mouse} ;;
  "forward tcp:0") touch forward; echo {port} ;;
  "forward --remove") rm -f forward ;;
  "shell CLASSPATH="*)
    case "$*" in *list_encoders=true*)
      echo "[server] INFO: List of video encoders:"
      echo "    --video-codec=h264 --video-encoder=OMX.demo.AVC.Encoder    (hw) [vendor]"
      echo "    --video-codec=h264 --video-encoder=OMX.google.h264.encoder (sw)"
      rm -f jar; exit 0 ;;
    esac
    [ -e exit ] || mkfifo exit
    touch server
    echo "[server] INFO: Device: [demo] demo Demo (Android 16)"
    for p in "$@"; do case "$p" in new_display=*) echo "[server] INFO: New display: ${{p#new_display=}} (id=7)" ;; esac; done
    {start} ;;
  "shell rm -f "*) rm -f jar ;;
  "shell pm path com.conduit.companion") echo package:/data/app/base.apk ;;
esac"#,
        dir = dir.display(),
        mouse = if config.mouse_helper {
            "echo ready; echo $$ > mousepid; cat >> mouse; rm -f mousejar"
        } else {
            "exit 1"
        },
    )
}

/// Like adb's own listener: it accepts at any time, and closes at once while no server listens on the phone.
async fn accept_loop(listener: TcpListener, state: Arc<State>) {
    let mut served = 0;
    while let Ok((first, _)) = listener.accept().await {
        let started = state.read("starts").lines().count();
        if started <= served || state.config.behaviour == Behaviour::NeverListens {
            continue;
        }
        served = started;
        // The server reads its parameters, then waits for the other sockets.
        if serve(first, &listener, &state).await.is_err() {
            state.exit_server(1);
        }
    }
}

struct Params {
    picture: bool,
    audio: bool,
    raw_audio: bool,
    h265: bool,
    flexible: bool,
    display: Option<String>,
    software: bool,
}

impl Params {
    fn parse(line: &str) -> Params {
        let value = |key: &str| line.split(' ').find_map(|w| w.strip_prefix(key)?.strip_prefix('='));
        Params {
            picture: value("video") != Some("false"),
            audio: value("audio") != Some("false"),
            raw_audio: value("audio_codec") == Some("raw"),
            h265: value("video_codec") == Some("h265"),
            flexible: value("flex_display") == Some("true"),
            display: value("new_display").map(str::to_owned),
            software: value("video_encoder").is_some(),
        }
    }
}

fn name_field(state: &State) -> [u8; 64] {
    let mut name = [0u8; 64];
    let n = state.config.device_name.len().min(63);
    name[..n].copy_from_slice(&state.config.device_name.as_bytes()[..n]);
    name
}

/// `video=false control=false`: one socket, which also gets the greeting and the name. The server leaves when
/// the sound ends.
async fn serve_sound(mut audio: TcpStream, raw: bool, state: &Arc<State>) -> io::Result<()> {
    audio.write_all(&name_field(state)).await?;
    state.sessions.fetch_add(1, Ordering::Relaxed);
    let state = state.clone();
    let mut events = state.events.subscribe();
    tokio::spawn(async move {
        stream_audio(audio, raw, state.clone(), state.events.subscribe()).await;
        // A pulled cable or a crash brings its own exit status.
        if !std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Hangup)) {
            state.exit_server(0);
        }
    });
    Ok(())
}

async fn serve(mut video: TcpStream, listener: &TcpListener, state: &Arc<State>) -> io::Result<()> {
    let params = Params::parse(state.read("params").trim());
    // The real server removes its own file as soon as it runs.
    let _ = std::fs::remove_file(state.dir.join("jar"));
    video.write_u8(0).await?;
    if !params.picture {
        return serve_sound(video, params.raw_audio, state).await;
    }
    let audio = if params.audio { Some(listener.accept().await?.0) } else { None };
    let control = listener.accept().await?.0;
    video.write_all(&name_field(state)).await?;
    state.sessions.fetch_add(1, Ordering::Relaxed);

    let (read, write) = control.into_split();
    let (acks, ack_queue) = mpsc::unbounded_channel();
    tokio::spawn(send_device_messages(write, state.events.subscribe(), ack_queue));
    if let Some(audio) = audio {
        tokio::spawn(stream_audio(audio, params.raw_audio, state.clone(), state.events.subscribe()));
    }
    if state.config.behaviour == Behaviour::BrokenEncoder && !params.software {
        let mut events = state.events.subscribe();
        tokio::spawn(async move {
            // Open, and silent.
            let _video = video;
            while !matches!(events.recv().await, Ok(Event::Hangup) | Err(broadcast::error::RecvError::Closed)) {}
        });
    } else {
        tokio::spawn(stream_video(video, state.clone(), state.events.subscribe(), params.display.is_some(), params.h265));
    }
    let state = state.clone();
    tokio::spawn(async move {
        let mut read = BufReader::new(read);
        while let Ok(message) = read_control_message(&mut read).await {
            let now = std::time::Instant::now();
            match &message {
                ControlMessage::ResetVideo => {
                    let _ = state.events.send(Event::Reset);
                }
                // Only recorded clips have a turned picture of their own.
                ControlMessage::Rotate if state.config.clips.len() > 1 => {
                    let _ = state.events.send(Event::Rotate);
                }
                ControlMessage::ResizeDisplay { width, height } => {
                    if !params.flexible {
                        // The real server ends here too.
                        break;
                    }
                    let _ = state.events.send(Event::Resize(*width, *height));
                }
                ControlMessage::DisplayPower(on) if state.config.reports_panel => {
                    let on = if *on { "on" } else { "off" };
                    state.server_says(&format!("[server] INFO: Device display turned {on}"));
                }
                ControlMessage::SetClipboard { sequence, .. } if *sequence != 0 => {
                    let _ = acks.send(*sequence);
                }
                _ => {}
            }
            let mut all = state.received();
            all.push(message);
            state.arrivals.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(now);
        }
        // Control gone: the server ends everything.
        let _ = state.events.send(Event::Hangup);
        if state.config.behaviour != Behaviour::IgnoresDisconnect {
            state.exit_server(0);
        }
    });
    Ok(())
}

async fn send_device_messages(
    mut socket: OwnedWriteHalf,
    mut events: broadcast::Receiver<Event>,
    mut acks: mpsc::UnboundedReceiver<u64>,
) {
    loop {
        let mut out = Vec::new();
        tokio::select! {
            event = events.recv() => match event {
                Ok(Event::Clipboard(text)) => {
                    out.push(0);
                    out.extend_from_slice(&u32::try_from(text.len()).unwrap_or(0).to_be_bytes());
                    out.extend_from_slice(text.as_bytes());
                }
                Ok(Event::Lights(byte)) => out.extend_from_slice(&[2, 0, 1, 0, 1, byte]),
                Ok(Event::Hangup) | Err(broadcast::error::RecvError::Closed) => return,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
            },
            Some(sequence) = acks.recv() => {
                out.push(1);
                out.extend_from_slice(&sequence.to_be_bytes());
            }
        }
        if socket.write_all(&out).await.is_err() {
            return;
        }
    }
}

fn session_packet(width: u32, height: u32, client_resized: bool) -> Vec<u8> {
    let mut p = vec![0x80, 0, 0, u8::from(client_resized)];
    p.extend_from_slice(&width.to_be_bytes());
    p.extend_from_slice(&height.to_be_bytes());
    p
}

fn media_packet(data: &[u8], pts_us: u64, config: bool, keyframe: bool) -> Vec<u8> {
    let first = if config { 1 << 62 } else { pts_us | if keyframe { 1 << 61 } else { 0 } };
    let mut p = u64::to_be_bytes(first).to_vec();
    p.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    p.extend_from_slice(data);
    p
}

async fn stream_video(
    mut socket: TcpStream,
    state: Arc<State>,
    mut events: broadcast::Receiver<Event>,
    virtual_display: bool,
    h265: bool,
) {
    let clips = &state.config.clips;
    let Some(mut clip) = clips.first().cloned() else { return };
    // Synthetic pictures decode as nothing anyway, so they can be whatever was asked for.
    let synthetic = clip.units.iter().all(|u| u.data.len() < 16);
    let codec = match clip.codec {
        VideoCodec::H264 if synthetic && h265 => *b"h265",
        VideoCodec::H264 => *b"h264",
        VideoCodec::H265 => *b"h265",
    };
    let mut out = codec.to_vec();
    out.extend_from_slice(&session_packet(clip.width, clip.height, false));
    if socket.write_all(&out).await.is_err() {
        return;
    }
    let mut turn = 0;
    let mut at = 0;
    // After a restart the stream must begin with its configuration and a key frame.
    let mut restart = true;
    let mut pts = 0u64;
    let step = Duration::from_secs(1) / state.config.fps.max(1);
    let mut tick = tokio::time::interval(step);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            event = events.recv() => {
                let resized = match event {
                    Ok(Event::Rotate) => {
                        turn += 1;
                        if clips.len() > 1 {
                            clip = clips[turn % clips.len()].clone();
                            at = 0;
                        } else {
                            (clip.width, clip.height) = (clip.height, clip.width);
                        }
                        false
                    }
                    Ok(Event::Reset) => false,
                    // A recorded clip can't change its size; the answer says what really follows.
                    Ok(Event::Resize(w, h)) if virtual_display => {
                        if clip.units.iter().all(|u| u.data.len() < 16) {
                            (clip.width, clip.height) = (u32::from(w), u32::from(h));
                        }
                        true
                    }
                    Ok(Event::Hangup) | Err(broadcast::error::RecvError::Closed) => return,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                };
                restart = true;
                if socket.write_all(&session_packet(clip.width, clip.height, resized)).await.is_err() {
                    return;
                }
            }
            _ = tick.tick() => {
                let units = &clip.units;
                let mut burst = Vec::new();
                if state.config.real_stamps {
                    pts = clock_us();
                }
                if restart {
                    restart = false;
                    if let Some(c) = units.iter().find(|u| u.config) {
                        burst.extend(media_packet(&c.data, 0, true, false));
                    }
                    at = (0..units.len()).map(|n| (at + n) % units.len()).find(|n| units[*n].keyframe).unwrap_or(0);
                }
                // Configuration goes out together with the picture after it.
                loop {
                    let unit = &units[at % units.len()];
                    at = (at + 1) % units.len();
                    burst.extend(media_packet(&unit.data, pts, unit.config, unit.keyframe));
                    if !unit.config {
                        break;
                    }
                }
                pts += u64::try_from(step.as_micros()).unwrap_or(0);
                if socket.write_all(&burst).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn stream_audio(mut socket: TcpStream, raw: bool, state: Arc<State>, mut events: broadcast::Receiver<Event>) {
    if !state.config.audio {
        let _ = socket.write_all(&[0; 4]).await;
        return;
    }
    let mut out = if raw { b"\0raw".to_vec() } else { b"opus".to_vec() };
    if !raw {
        let head = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00";
        out.extend(media_packet(head, 0, true, false));
    }
    if socket.write_all(&out).await.is_err() {
        return;
    }
    // Raw sound comes in blocks of 1024 frames, Opus in packets of 20 ms.
    let frames: u32 = if raw { 1024 } else { 960 };
    let mut tick = tokio::time::interval(Duration::from_secs(1) * frames / 48_000);
    let mut frame = 0u64;
    loop {
        tokio::select! {
            event = events.recv() => {
                if matches!(event, Ok(Event::Hangup) | Err(broadcast::error::RecvError::Closed)) {
                    return;
                }
            }
            _ = tick.tick() => {
                let data = if raw {
                    (0..u64::from(frames))
                        .flat_map(|n| {
                            let t = (frame + n) as f64 / 48_000.0;
                            let s = ((t * 440.0 * std::f64::consts::TAU).sin() * 1000.0) as i16;
                            let [a, b] = s.to_le_bytes();
                            [a, b, a, b]
                        })
                        .collect()
                } else {
                    // One 20 ms frame of digital silence.
                    vec![0xfc, 0xff, 0xfe]
                };
                let pts = frame * 1_000_000 / 48_000;
                frame += u64::from(frames);
                if socket.write_all(&media_packet(&data, pts, false, true)).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Reads one message the way the server's `ControlMessageReader` does, independently of the encoder.
pub async fn read_control_message<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<ControlMessage> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let key = |v: u8| match v {
        0 => Ok(KeyAction::Down),
        1 => Ok(KeyAction::Up),
        _ => Err(bad()),
    };
    Ok(match r.read_u8().await? {
        0 => ControlMessage::Key {
            action: key(r.read_u8().await?)?,
            keycode: r.read_u32().await?,
            repeat: r.read_u32().await?,
            meta: r.read_u32().await?,
        },
        1 => ControlMessage::Text(read_text(r).await?),
        2 => ControlMessage::Touch {
            action: match r.read_u8().await? {
                0 => TouchAction::Down,
                1 => TouchAction::Up,
                2 => TouchAction::Move,
                3 => TouchAction::Cancel,
                7 => TouchAction::HoverMove,
                9 => TouchAction::HoverEnter,
                10 => TouchAction::HoverExit,
                _ => return Err(bad()),
            },
            pointer: PointerId(r.read_u64().await?),
            position: read_position(r).await?,
            pressure: match r.read_u16().await? {
                0xffff => 1.0,
                v => f32::from(v) / 65_536.0,
            },
            action_button: r.read_u32().await?,
            buttons: r.read_u32().await?,
        },
        3 => {
            let axis = |v: i16| if v == 0x7fff { 16.0 } else { f32::from(v) / 32_768.0 * 16.0 };
            ControlMessage::Scroll {
                position: read_position(r).await?,
                h: axis(r.read_i16().await?),
                v: axis(r.read_i16().await?),
                buttons: r.read_u32().await?,
            }
        }
        4 => ControlMessage::BackOrScreenOn(key(r.read_u8().await?)?),
        5 => ControlMessage::ExpandNotifications,
        6 => ControlMessage::ExpandSettings,
        7 => ControlMessage::CollapsePanels,
        8 => ControlMessage::GetClipboard(match r.read_u8().await? {
            0 => CopyKey::None,
            1 => CopyKey::Copy,
            2 => CopyKey::Cut,
            _ => return Err(bad()),
        }),
        9 => {
            let sequence = r.read_u64().await?;
            let paste = r.read_u8().await? != 0;
            ControlMessage::SetClipboard { sequence, paste, text: read_text(r).await? }
        }
        10 => ControlMessage::DisplayPower(r.read_u8().await? != 0),
        11 => ControlMessage::Rotate,
        12 => {
            let id = r.read_u16().await?;
            let (vendor, product) = (r.read_u16().await?, r.read_u16().await?);
            let len = r.read_u8().await?;
            let name = String::from_utf8(read_bytes(r, usize::from(len)).await?).map_err(|_| bad())?;
            let len = r.read_u16().await?;
            ControlMessage::UhidCreate {
                id,
                vendor,
                product,
                name: name.into(),
                descriptor: read_bytes(r, usize::from(len)).await?.into(),
            }
        }
        13 => {
            let id = r.read_u16().await?;
            let len = r.read_u16().await?;
            ControlMessage::UhidInput { id, report: Zeroizing::new(read_bytes(r, usize::from(len)).await?) }
        }
        14 => ControlMessage::UhidDestroy { id: r.read_u16().await? },
        15 => ControlMessage::KeyboardSettings,
        16 => {
            let len = r.read_u8().await?;
            ControlMessage::StartApp(String::from_utf8(read_bytes(r, usize::from(len)).await?).map_err(|_| bad())?)
        }
        17 => ControlMessage::ResetVideo,
        18 => ControlMessage::CameraTorch(r.read_u8().await? != 0),
        21 => ControlMessage::ResizeDisplay { width: r.read_u16().await?, height: r.read_u16().await? },
        _ => return Err(bad()),
    })
}

async fn read_bytes<R: AsyncRead + Unpin>(r: &mut R, len: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0u8; len];
    r.read_exact(&mut b).await?;
    Ok(b)
}

async fn read_text<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Zeroizing<String>> {
    let len = r.read_u32().await?;
    if len > 1 << 18 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let text = String::from_utf8(read_bytes(r, len as usize).await?).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(Zeroizing::new(text))
}

async fn read_position<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Position> {
    Ok(Position {
        x: r.read_i32().await?,
        y: r.read_i32().await?,
        width: r.read_u16().await?,
        height: r.read_u16().await?,
    })
}

/// Splits an Annex B stream into configuration packets and one packet per picture, like MediaCodec does.
fn split_access_units(stream: &[u8], codec: VideoCodec) -> Vec<Unit> {
    enum Kind {
        Config,
        Picture { first: bool, key: bool },
        Other,
    }
    let kind = |nal: &[u8]| -> Kind {
        let byte = |n: usize| nal.get(n).copied().unwrap_or(0);
        match codec {
            VideoCodec::H264 => match byte(0) & 0x1f {
                7 | 8 => Kind::Config,
                // first_mb_in_slice is 0 when the slice header starts with a one bit.
                t @ 1..=5 => Kind::Picture { first: byte(1) & 0x80 != 0, key: t == 5 },
                _ => Kind::Other,
            },
            VideoCodec::H265 => match (byte(0) >> 1) & 0x3f {
                32..=34 => Kind::Config,
                t @ 0..=31 => Kind::Picture { first: byte(2) & 0x80 != 0, key: (16..=21).contains(&t) },
                _ => Kind::Other,
            },
        }
    };
    let mut units: Vec<Unit> = Vec::new();
    // Delimiters and SEI belong to the picture after them.
    let mut prefix: Vec<u8> = Vec::new();
    for nal in nal_units(stream) {
        let start_code = [0, 0, 0, 1];
        match kind(nal) {
            Kind::Config => {
                if !units.last().is_some_and(|u| u.config) {
                    units.push(Unit { data: Vec::new(), config: true, keyframe: false });
                }
                if let Some(u) = units.last_mut() {
                    u.data.extend_from_slice(&start_code);
                    u.data.extend_from_slice(nal);
                }
            }
            Kind::Picture { first, key } => {
                if first || units.last().is_none_or(|u| u.config) {
                    units.push(Unit { data: std::mem::take(&mut prefix), config: false, keyframe: key });
                }
                if let Some(u) = units.last_mut() {
                    u.data.append(&mut prefix);
                    u.data.extend_from_slice(&start_code);
                    u.data.extend_from_slice(nal);
                }
            }
            Kind::Other => {
                prefix.extend_from_slice(&start_code);
                prefix.extend_from_slice(nal);
            }
        }
    }
    units
}

/// NAL units without their start codes.
fn nal_units(stream: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= stream.len() {
        if stream[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).map(|s| s - 3).chain([stream.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(s, e)| {
            let nal = &stream[*s..e.max(*s)];
            // The zero bytes before a start code are not part of the unit.
            let len = nal.iter().rposition(|b| *b != 0).map_or(0, |p| p + 1);
            &nal[..len]
        })
        .filter(|n| !n.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annex_b_is_split_into_pictures() {
        let stream = [
            &[0u8, 0, 0, 1, 0x67, 1][..],
            &[0, 0, 1, 0x68, 2],
            &[0, 0, 0, 1, 0x06, 9],
            &[0, 0, 0, 1, 0x65, 0x88, 1],
            &[0, 0, 1, 0x65, 0x08, 2],
            &[0, 0, 0, 1, 0x41, 0x9a, 3],
        ]
        .concat();
        let units = split_access_units(&stream, VideoCodec::H264);
        let shape: Vec<_> = units.iter().map(|u| (u.config, u.keyframe, u.data.len())).collect();
        assert_eq!(shape, [(true, false, 12), (false, true, 20), (false, false, 7)]);
    }

    #[tokio::test]
    async fn reader_and_encoder_agree() {
        let position = Position { x: 5, y: -6, width: 1080, height: 2400 };
        let messages = [
            ControlMessage::Key { action: KeyAction::Down, keycode: 66, repeat: 1, meta: 0x1001 },
            ControlMessage::Text(Zeroizing::new("Grüße".into())),
            ControlMessage::Touch {
                action: TouchAction::HoverExit,
                pointer: PointerId::MOUSE,
                position,
                pressure: 0.25,
                action_button: 2,
                buttons: 3,
            },
            ControlMessage::Scroll { position, h: -0.5, v: 1.25, buttons: 1 },
            ControlMessage::BackOrScreenOn(KeyAction::Up),
            ControlMessage::ExpandNotifications,
            ControlMessage::ExpandSettings,
            ControlMessage::CollapsePanels,
            ControlMessage::GetClipboard(CopyKey::Cut),
            ControlMessage::SetClipboard { sequence: 7, text: Zeroizing::new("x".into()), paste: true },
            ControlMessage::DisplayPower(true),
            ControlMessage::CameraTorch(false),
            ControlMessage::Rotate,
            crate::hid::keyboard_create(),
            crate::hid::mouse_create(),
            crate::hid::keyboard_input([1, 0, 4, 0, 0, 0, 0, 0]),
            ControlMessage::UhidDestroy { id: 1 },
            ControlMessage::KeyboardSettings,
            ControlMessage::StartApp("com.example.app".into()),
            ControlMessage::ResetVideo,
            ControlMessage::ResizeDisplay { width: 2560, height: 1440 },
        ];
        let mut wire = Vec::new();
        for m in &messages {
            m.encode_into(&mut wire);
        }
        let mut wire = &wire[..];
        for m in &messages {
            assert!(read_control_message(&mut wire).await.unwrap() == *m, "{m:?}");
        }
        assert!(wire.is_empty());
    }
}
