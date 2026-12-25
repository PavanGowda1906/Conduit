//! Mirror control over adb, without the phone's Conduit Input accessibility service (which
//! Android's Restricted settings block for sideloaded apps).
//!
//! When the phone is reachable over adb (the USB serial, or the armed encrypted Wireless scrcpy
//! bridge `127.0.0.1:<port>`, from `scrcpy_ui::Scrcpy::stream_target`), one long-lived
//! `adb -s <serial> shell` is kept open and fed `input …` lines on its stdin: no process per
//! event, and on Android 12+ `input` is a thin `cmd input` call into the input manager, so a tap
//! lands in a few tens of milliseconds. Every batch ends with an `echo` marker; the writer waits
//! for it before sending the next batch, so pointer moves that pile up meanwhile are coalesced
//! instead of queued (the phone never lags behind the pointer).
//!
//! Shell safety (CLAUDE.md rule 7): every line is built here from integers, Android key codes and
//! constants. The only text is what the user types, which [`text_arg`] restricts to printable
//! ASCII and passes POSIX single-quoted. The serial is a validated [`Serial`] (never `:5555`).
//!
//! Privacy: typed text and coordinates are never logged; the log carries states only.

use conduit_adb::Serial;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

/// The end-of-batch marker the phone echoes back.
const ACK: &str = "__conduit_input_ack__";
/// The first answer (screen size, `input` capabilities) may take a moment over the bridge.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// A batch that takes longer than this means the shell is stuck: it is restarted.
const BATCH_TIMEOUT: Duration = Duration::from_secs(6);
/// `input text` gets at most this many characters per call.
const TEXT_CHUNK: usize = 120;

/// Android key codes used by the viewer.
pub mod keycode {
    pub const HOME: u32 = 3;
    pub const BACK: u32 = 4;
    pub const DPAD_UP: u32 = 19;
    pub const DPAD_DOWN: u32 = 20;
    pub const DPAD_LEFT: u32 = 21;
    pub const DPAD_RIGHT: u32 = 22;
    pub const VOLUME_UP: u32 = 24;
    pub const VOLUME_DOWN: u32 = 25;
    pub const POWER: u32 = 26;
    pub const TAB: u32 = 61;
    pub const ENTER: u32 = 66;
    pub const DEL: u32 = 67;
    pub const PAGE_UP: u32 = 92;
    pub const PAGE_DOWN: u32 = 93;
    pub const ESCAPE: u32 = 111;
    pub const FORWARD_DEL: u32 = 112;
    pub const MOVE_HOME: u32 = 122;
    pub const MOVE_END: u32 = 123;
    pub const APP_SWITCH: u32 = 187;
    pub const COPY: u32 = 278;
    pub const PASTE: u32 = 279;
    pub const CUT: u32 = 277;
}

/// One phone input command, in phone pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    Tap { x: i32, y: i32 },
    Swipe { x0: i32, y0: i32, x1: i32, y1: i32, ms: u32 },
    Down { x: i32, y: i32 },
    Move { x: i32, y: i32 },
    Up { x: i32, y: i32 },
    Key(u32),
    Text(String),
}

/// `input text` argument: printable ASCII only (others are dropped), spaces as `%s`, POSIX
/// single-quoted. `None` when nothing typeable is left.
pub fn text_arg(t: &str) -> Option<String> {
    let mut body = String::with_capacity(t.len() + 2);
    for c in t.chars() {
        match c {
            ' ' => body.push_str("%s"),
            '\'' => body.push_str("'\\''"),
            c if c.is_ascii_graphic() => body.push(c),
            _ => {}
        }
    }
    if body.is_empty() {
        return None;
    }
    Some(format!("'{body}'"))
}

/// True when every character of `t` can be typed with `input text` (printable ASCII or space).
pub fn is_typeable(t: &str) -> bool {
    t.chars().all(|c| c == ' ' || c.is_ascii_graphic())
}

/// The shell line for `c` (no trailing newline). `None` for text with nothing typeable.
pub fn command_line(c: &Cmd) -> Option<String> {
    let p = |v: i32| v.max(0);
    Some(match c {
        Cmd::Tap { x, y } => format!("input tap {} {}", p(*x), p(*y)),
        Cmd::Swipe { x0, y0, x1, y1, ms } => {
            format!("input swipe {} {} {} {} {}", p(*x0), p(*y0), p(*x1), p(*y1), (*ms).clamp(1, 10_000))
        }
        Cmd::Down { x, y } => format!("input motionevent DOWN {} {}", p(*x), p(*y)),
        Cmd::Move { x, y } => format!("input motionevent MOVE {} {}", p(*x), p(*y)),
        Cmd::Up { x, y } => format!("input motionevent UP {} {}", p(*x), p(*y)),
        Cmd::Key(k) => format!("input keyevent {}", (*k).min(9999)),
        Cmd::Text(t) => format!("input text {}", text_arg(t)?),
    })
}

/// Splits long text so one `input text` call stays short.
pub fn text_chunks(t: &str) -> Vec<String> {
    let chars: Vec<char> = t.chars().collect();
    chars.chunks(TEXT_CHUNK).map(|c| c.iter().collect()).collect()
}

/// Keeps only the last of consecutive pointer moves (a move is superseded by the next one).
pub fn coalesce(batch: &mut VecDeque<Cmd>) {
    let mut out: VecDeque<Cmd> = VecDeque::with_capacity(batch.len());
    for c in batch.drain(..) {
        if matches!(c, Cmd::Move { .. }) && matches!(out.back(), Some(Cmd::Move { .. })) {
            out.pop_back();
        }
        out.push_back(c);
    }
    *batch = out;
}

/// The logical screen size from `wm size` (an `Override size` wins over the physical one).
pub fn parse_wm_size(lines: &[String]) -> Option<(u32, u32)> {
    let parse = |l: &str| -> Option<(u32, u32)> {
        let (_, v) = l.split_once(':')?;
        let (w, h) = v.trim().split_once('x')?;
        let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
        (w > 0 && h > 0 && w < 20_000 && h < 20_000).then_some((w, h))
    };
    let pick = |prefix: &str| lines.iter().find(|l| l.trim_start().starts_with(prefix)).and_then(|l| parse(l));
    pick("Override size").or_else(|| pick("Physical size"))
}

/// Maps a normalized point of the mirrored picture (`video` = its un-rotated size) to phone
/// pixels. `natural` is the `wm size` answer (the screen in its natural orientation); the
/// picture's own orientation says whether the phone is turned.
pub fn to_pixels(n: (f32, f32), video: (f64, f64), natural: (u32, u32)) -> (i32, i32) {
    let landscape_video = video.0 > video.1;
    let (nw, nh) = (f64::from(natural.0), f64::from(natural.1));
    let (w, h) = if landscape_video == (nw > nh) { (nw, nh) } else { (nh, nw) };
    let clamp = |v: f32| if v.is_finite() { f64::from(v).clamp(0.0, 1.0) } else { 0.0 };
    let x = (clamp(n.0) * (w - 1.0).max(0.0)).round() as i32;
    let y = (clamp(n.1) * (h - 1.0).max(0.0)).round() as i32;
    (x, y)
}

/// The shell's life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Starting,
    Ready,
    Dead,
}

impl State {
    fn from_u8(v: u8) -> State {
        match v {
            0 => State::Starting,
            1 => State::Ready,
            _ => State::Dead,
        }
    }
}

#[derive(Default)]
struct Probe {
    size: Option<(u32, u32)>,
    live_touch: bool,
}

/// A running `adb -s <serial> shell` that injects input. Dropping it closes the shell.
pub struct AdbInput {
    serial: Serial,
    tx: mpsc::UnboundedSender<Cmd>,
    state: Arc<AtomicU8>,
    probe: Arc<Mutex<Probe>>,
}

impl AdbInput {
    /// Starts the shell on `rt`. `None` for a serial that must never be used.
    pub fn start(rt: &tokio::runtime::Handle, adb: PathBuf, serial: Serial) -> Option<AdbInput> {
        if serial.as_str().ends_with(":5555") {
            return None;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let state = Arc::new(AtomicU8::new(0));
        let probe = Arc::new(Mutex::new(Probe::default()));
        let (s, p, ser) = (Arc::clone(&state), Arc::clone(&probe), serial.clone());
        rt.spawn(async move {
            if let Err(why) = run(adb, ser, rx, &s, &p).await {
                log::info!("adb input shell ended: {why}");
            }
            s.store(2, Ordering::SeqCst);
        });
        Some(AdbInput { serial, tx, state, probe })
    }

    pub fn serial(&self) -> &Serial {
        &self.serial
    }

    pub fn state(&self) -> State {
        State::from_u8(self.state.load(Ordering::SeqCst))
    }

    /// The phone's screen in its natural orientation, once the shell answered.
    pub fn natural_size(&self) -> Option<(u32, u32)> {
        self.probe.lock().ok().and_then(|p| p.size)
    }

    /// `input motionevent` exists on the phone (live drags and long presses).
    pub fn live_touch(&self) -> bool {
        self.probe.lock().is_ok_and(|p| p.live_touch)
    }

    /// Queues `c`; `false` when the shell is gone.
    pub fn send(&self, c: Cmd) -> bool {
        self.state() != State::Dead && self.tx.send(c).is_ok()
    }
}

async fn read_until_ack(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    timeout: Duration,
) -> Result<Vec<String>, &'static str> {
    let mut got = Vec::new();
    let read = async {
        loop {
            match lines.next_line().await {
                Ok(Some(l)) if l.trim() == ACK => return Ok(()),
                Ok(Some(l)) => {
                    if got.len() < 64 {
                        got.push(l);
                    }
                }
                Ok(None) => return Err("the shell closed"),
                Err(_) => return Err("read error"),
            }
        }
    };
    match tokio::time::timeout(timeout, read).await {
        Ok(Ok(())) => Ok(got),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("the phone stopped answering"),
    }
}

async fn run(
    adb: PathBuf,
    serial: Serial,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    state: &AtomicU8,
    probe: &Mutex<Probe>,
) -> Result<(), &'static str> {
    let mut child = tokio::process::Command::new(&adb)
        .args(["-s", serial.as_str(), "shell"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "adb did not start")?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    // Screen size and whether `input motionevent` exists (its usage text names it).
    let hello = format!("wm size; input 2>&1 | grep -ci motionevent; echo {ACK}\n");
    stdin.write_all(hello.as_bytes()).await.map_err(|_| "write error")?;
    let answer = read_until_ack(&mut lines, PROBE_TIMEOUT).await?;
    if let Ok(mut p) = probe.lock() {
        p.size = parse_wm_size(&answer);
        p.live_touch = answer.iter().any(|l| l.trim().parse::<u32>().is_ok_and(|n| n > 0));
    }
    state.store(1, Ordering::SeqCst);
    log::info!("adb input ready (live touch: {})", probe.lock().is_ok_and(|p| p.live_touch));

    let mut batch: VecDeque<Cmd> = VecDeque::new();
    while let Some(first) = rx.recv().await {
        batch.push_back(first);
        while let Ok(c) = rx.try_recv() {
            batch.push_back(c);
        }
        coalesce(&mut batch);
        let mut script = String::new();
        for c in batch.drain(..) {
            if let Some(line) = command_line(&c) {
                script.push_str(&line);
                script.push('\n');
            }
        }
        if script.is_empty() {
            continue;
        }
        script.push_str("echo ");
        script.push_str(ACK);
        script.push('\n');
        stdin.write_all(script.as_bytes()).await.map_err(|_| "write error")?;
        // The typed text is in `script`: clear it before the wait.
        zeroize::Zeroize::zeroize(&mut script);
        read_until_ack(&mut lines, BATCH_TIMEOUT).await?;
    }
    let _ = stdin.write_all(b"exit\n").await;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_numbers_and_quoted_text() {
        assert_eq!(command_line(&Cmd::Tap { x: 10, y: -3 }).as_deref(), Some("input tap 10 0"));
        assert_eq!(
            command_line(&Cmd::Swipe { x0: 1, y0: 2, x1: 3, y1: 4, ms: 0 }).as_deref(),
            Some("input swipe 1 2 3 4 1")
        );
        assert_eq!(command_line(&Cmd::Down { x: 5, y: 6 }).as_deref(), Some("input motionevent DOWN 5 6"));
        assert_eq!(command_line(&Cmd::Key(keycode::BACK)).as_deref(), Some("input keyevent 4"));
        assert_eq!(command_line(&Cmd::Text("hi there".into())).as_deref(), Some("input text 'hi%sthere'"));
        // Shell metacharacters stay inside the quotes; a quote closes and reopens them.
        assert_eq!(text_arg("a;b$(rm)`x`").as_deref(), Some("'a;b$(rm)`x`'"));
        assert_eq!(text_arg("it's").as_deref(), Some("'it'\\''s'"));
        // Newlines and non-ASCII are dropped; nothing left is None.
        assert_eq!(text_arg("a\nb").as_deref(), Some("'ab'"));
        assert_eq!(text_arg("é\n"), None);
        assert_eq!(command_line(&Cmd::Text("ü".into())), None);
        assert!(is_typeable("Hello, world!") && !is_typeable("héllo"));
    }

    #[test]
    fn moves_coalesce_but_order_is_kept() {
        let mut q: VecDeque<Cmd> = [
            Cmd::Down { x: 0, y: 0 },
            Cmd::Move { x: 1, y: 1 },
            Cmd::Move { x: 2, y: 2 },
            Cmd::Move { x: 3, y: 3 },
            Cmd::Up { x: 3, y: 3 },
            Cmd::Move { x: 9, y: 9 },
        ]
        .into_iter()
        .collect();
        coalesce(&mut q);
        let v: Vec<Cmd> = q.into_iter().collect();
        assert_eq!(
            v,
            [Cmd::Down { x: 0, y: 0 }, Cmd::Move { x: 3, y: 3 }, Cmd::Up { x: 3, y: 3 }, Cmd::Move { x: 9, y: 9 }]
        );
    }

    #[test]
    fn wm_size_prefers_the_override() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_wm_size(&l(&["Physical size: 1260x2800"])), Some((1260, 2800)));
        assert_eq!(
            parse_wm_size(&l(&["Physical size: 1260x2800", "Override size: 1080x2400", "1"])),
            Some((1080, 2400))
        );
        assert_eq!(parse_wm_size(&l(&["error"])), None);
    }

    #[test]
    fn pixels_follow_the_picture_orientation() {
        // Portrait picture on a portrait phone.
        assert_eq!(to_pixels((0.5, 0.5), (720.0, 1600.0), (1260, 2800)), (630, 1400));
        assert_eq!(to_pixels((1.0, 1.0), (720.0, 1600.0), (1260, 2800)), (1259, 2799));
        // The phone turned: the picture is landscape, so the logical screen is 2800 x 1260.
        assert_eq!(to_pixels((1.0, 0.0), (1600.0, 720.0), (1260, 2800)), (2799, 0));
        assert_eq!(to_pixels((f32::NAN, 2.0), (720.0, 1600.0), (1260, 2800)), (0, 2799));
    }

    #[test]
    fn long_text_is_chunked() {
        let t = "a".repeat(TEXT_CHUNK * 2 + 5);
        let c = text_chunks(&t);
        assert_eq!(c.len(), 3);
        assert_eq!(c[2].len(), 5);
    }
}
