//! Phone -> Mac clipboard push (Slice 4.5).
//!
//! While the tunnel is `Active` and Auto-Sync is on, an `app_process` agent runs on the phone as
//! the ADB shell user (`UID 2000`) and streams `0x434C` frames over `adb exec-out`. Frames are
//! decoded here, echoes of Mac -> phone writes are dropped by [`ClipboardEchoGuard`], and the rest
//! are broadcast as [`ClipboardPushEvent`]s. Clipboard content is never logged or written to disk.

use crate::config::TransportRoute;
use crate::hooks::valid_package;
use crate::manager::TransportHandle;
use crate::state::{Backoff, ConnectionState};
use conduit_protocol::clipboard::{ClipFrame, ClipHeader, ClipKind, CLIP_HEADER_LEN};
use conduit_protocol::{ClipboardEchoGuard, ProtocolError};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, watch};

/// Class inside the companion APK that `app_process` runs.
pub const AGENT_CLASS: &str = "com.conduit.companion.ShellClipboardAgent";

/// A clipboard change reported by the phone.
#[derive(Clone, PartialEq, Eq)]
pub enum ClipboardPushEvent {
    Text(String),
    Image { mime: String, bytes: Vec<u8> },
}

impl fmt::Debug for ClipboardPushEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(t) => write!(f, "ClipboardPushEvent::Text(len={})", t.len()),
            Self::Image { mime, bytes } => write!(f, "ClipboardPushEvent::Image(mime={mime}, len={})", bytes.len()),
        }
    }
}

impl From<ClipFrame> for ClipboardPushEvent {
    fn from(f: ClipFrame) -> Self {
        match f {
            ClipFrame::Text(t) => Self::Text(t),
            ClipFrame::Image { mime, bytes } => Self::Image { mime, bytes },
        }
    }
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum WatcherError {
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
    #[error("could not run adb: {0}")]
    Spawn(String),
    #[error("companion package path unavailable")]
    PackagePath,
    #[error("adb timed out")]
    Timeout,
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("agent stream ended")]
    Eof,
}

/// Process handles of a running agent. Dropping it closes stdin and kills the process.
pub struct AgentIo {
    pub stdout: Box<dyn AsyncRead + Send + Unpin>,
    pub stdin: Option<Box<dyn AsyncWrite + Send + Unpin>>,
    pub child: Option<Child>,
}

impl Drop for AgentIo {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(c) = self.child.as_mut() {
            let _ = c.start_kill();
        }
    }
}

pub type LaunchFuture<'a> = Pin<Box<dyn Future<Output = Result<AgentIo, WatcherError>> + Send + 'a>>;

/// Starts the on-phone agent. Implemented over `adb` for production and by fakes in tests.
pub trait AgentLauncher: Send + Sync {
    fn launch(&self) -> LaunchFuture<'_>;
}

/// Launches the agent with argument arrays only (never a host or device shell string built from
/// untrusted input): the APK path reported by `pm path` is strictly validated first.
#[derive(Debug, Clone)]
pub struct AdbAgentLauncher {
    adb_path: String,
    serial: Option<String>,
    package: String,
}

impl AdbAgentLauncher {
    pub fn new(adb_path: impl Into<String>, serial: Option<String>, package: &str) -> Result<Self, WatcherError> {
        if let Some(s) = &serial {
            let ok = !s.is_empty()
                && s.len() <= 64
                && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
            if !ok {
                return Err(WatcherError::InvalidArgument("adb serial"));
            }
        }
        if !valid_package(package) {
            return Err(WatcherError::InvalidArgument("package name"));
        }
        Ok(Self { adb_path: adb_path.into(), serial, package: package.to_owned() })
    }

    /// Targets the configured serial, or the phone resolved from `adb devices -l`, so other
    /// adb devices on the bus (e.g. an Arduino UNO Q) are never used.
    async fn command(&self, args: &[String]) -> Result<Command, WatcherError> {
        let serial = match &self.serial {
            Some(s) => s.clone(),
            None => crate::hooks::resolve_phone_serial(&self.adb_path, &self.package)
                .await
                .ok_or(WatcherError::Spawn("no Conduit phone attached over USB".into()))?,
        };
        let mut cmd = Command::new(&self.adb_path);
        cmd.arg("-s").arg(serial).args(args).kill_on_drop(true);
        Ok(cmd)
    }

    /// `adb shell pm path <package>` arguments.
    pub fn pm_path_args(&self) -> Vec<String> {
        ["shell", "pm", "path", &self.package].map(String::from).to_vec()
    }

    /// `adb exec-out env CLASSPATH=<apk> app_process /system/bin <class>` arguments.
    pub fn agent_args(apk_path: &str) -> Vec<String> {
        vec![
            "exec-out".into(),
            "env".into(),
            format!("CLASSPATH={apk_path}"),
            "app_process".into(),
            "/system/bin".into(),
            AGENT_CLASS.into(),
        ]
    }

    async fn launch_inner(&self) -> Result<AgentIo, WatcherError> {
        let mut pm = self.command(&self.pm_path_args()).await?;
        pm.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let out = tokio::time::timeout(Duration::from_secs(10), pm.output())
            .await
            .map_err(|_| WatcherError::Timeout)?
            .map_err(|e| WatcherError::Spawn(e.kind().to_string()))?;
        if !out.status.success() {
            return Err(WatcherError::PackagePath);
        }
        let apk = parse_pm_path(&String::from_utf8_lossy(&out.stdout))?;

        let mut cmd = self.command(&Self::agent_args(&apk)).await?;
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|e| WatcherError::Spawn(e.kind().to_string()))?;
        let stdout = child.stdout.take().ok_or(WatcherError::Io("stdout".into()))?;
        let stdin = child.stdin.take().ok_or(WatcherError::Io("stdin".into()))?;
        Ok(AgentIo { stdout: Box::new(stdout), stdin: Some(Box::new(stdin)), child: Some(child) })
    }
}

impl AgentLauncher for AdbAgentLauncher {
    fn launch(&self) -> LaunchFuture<'_> {
        Box::pin(self.launch_inner())
    }
}

/// Accepts only `/data/app/.../<name>.apk` made of path-safe characters: no whitespace, quotes,
/// `$`, `;`, `&`, `|`, backticks, globs or `..` segments, so it is inert in the device shell.
pub fn valid_apk_path(p: &str) -> bool {
    p.len() <= 512
        && p.starts_with("/data/app/")
        && p.ends_with(".apk")
        && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '=' | '+' | '~'))
        && !p.split('/').any(|seg| seg == ".." || seg == ".")
        && !p.contains("//")
}

/// Picks the base APK out of `pm path` output (`package:/data/app/.../base.apk`, one per split).
pub fn parse_pm_path(output: &str) -> Result<String, WatcherError> {
    let paths: Vec<&str> = output
        .lines()
        .map(str::trim_end)
        .filter_map(|l| l.strip_prefix("package:"))
        .collect();
    let chosen = paths
        .iter()
        .find(|p| p.ends_with("/base.apk"))
        .or_else(|| paths.first())
        .ok_or(WatcherError::PackagePath)?;
    if valid_apk_path(chosen) {
        Ok((*chosen).to_owned())
    } else {
        Err(WatcherError::PackagePath)
    }
}

/// State shared by every clone of a [`TransportHandle`].
pub(crate) struct ClipboardShared {
    pub(crate) guard: Arc<Mutex<ClipboardEchoGuard>>,
    pub(crate) autosync: watch::Sender<bool>,
    pub(crate) events: broadcast::Sender<ClipboardPushEvent>,
}

impl ClipboardShared {
    pub(crate) fn new() -> Self {
        let (autosync, _) = watch::channel(false);
        let (events, _) = broadcast::channel(4);
        Self { guard: Arc::new(Mutex::new(ClipboardEchoGuard::default())), autosync, events }
    }

    /// Runs `f` on the echo guard (a poisoned lock still holds consistent data).
    pub(crate) fn with_guard<T>(&self, f: impl FnOnce(&mut ClipboardEchoGuard) -> T) -> T {
        let mut g = self.guard.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut g)
    }
}

impl TransportHandle {
    /// Enables or disables phone -> Mac clipboard watching. The agent runs only while this is on
    /// and the tunnel is `Active`.
    pub fn set_clipboard_autosync(&self, enabled: bool) {
        self.clip.autosync.send_replace(enabled);
    }

    pub fn clipboard_autosync(&self) -> bool {
        *self.clip.autosync.borrow()
    }

    pub fn subscribe_clipboard(&self) -> broadcast::Receiver<ClipboardPushEvent> {
        self.clip.events.subscribe()
    }
}

/// Reads and decodes `0x434C` frames (keepalives are skipped) from the agent's stdout.
pub struct ShellClipboardWatcher {
    launcher: Arc<dyn AgentLauncher>,
    guard: Arc<Mutex<ClipboardEchoGuard>>,
    events: broadcast::Sender<ClipboardPushEvent>,
}

impl ShellClipboardWatcher {
    pub fn new(
        launcher: Arc<dyn AgentLauncher>,
        guard: Arc<Mutex<ClipboardEchoGuard>>,
        events: broadcast::Sender<ClipboardPushEvent>,
    ) -> Self {
        Self { launcher, guard, events }
    }

    /// Launches the agent and forwards its frames until the stream ends or fails. Dropping the
    /// future closes the agent's stdin and kills the process.
    pub async fn run_session(&self) -> Result<(), WatcherError> {
        let mut io = self.launcher.launch().await?;
        let r = pump_frames(&mut io.stdout, &self.guard, &self.events).await;
        drop(io);
        r
    }
}

/// Reads frames until a clean EOF (`Ok`) or a framing / i/o error. Frames with a valid header but
/// a bad payload (wrong magic bytes, bad UTF-8...) are skipped; header violations end the stream
/// because the framing can no longer be trusted.
pub async fn pump_frames<R: AsyncRead + Unpin>(
    rd: &mut R,
    guard: &Mutex<ClipboardEchoGuard>,
    events: &broadcast::Sender<ClipboardPushEvent>,
) -> Result<(), WatcherError> {
    loop {
        let mut head = [0u8; CLIP_HEADER_LEN];
        let mut filled = 0;
        while filled < head.len() {
            let n = rd.read(&mut head[filled..]).await.map_err(|e| WatcherError::Io(e.kind().to_string()))?;
            if n == 0 {
                return if filled == 0 { Ok(()) } else { Err(ProtocolError::Truncated.into()) };
            }
            filled += n;
        }
        let header = ClipHeader::parse(&head)?;
        if header.kind == ClipKind::Keepalive {
            continue;
        }
        let mut payload = vec![0u8; header.len];
        rd.read_exact(&mut payload).await.map_err(|e| match e.kind() {
            std::io::ErrorKind::UnexpectedEof => WatcherError::Protocol(ProtocolError::Truncated),
            k => WatcherError::Io(k.to_string()),
        })?;
        let Ok(frame) = ClipFrame::decode_payload(header.kind, &payload) else { continue };
        drop(payload);
        let echo = {
            let mut g = guard.lock().unwrap_or_else(|p| p.into_inner());
            g.is_echo(&frame, Instant::now())
        };
        if !echo {
            let _ = events.send(frame.into());
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SupervisorConfig {
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// A session this long counts as healthy and resets the backoff.
    pub stable_after: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            backoff_min: Duration::from_millis(500),
            backoff_max: Duration::from_secs(15),
            stable_after: Duration::from_secs(10),
        }
    }
}

fn wanted(
    st: &watch::Receiver<ConnectionState>,
    en: &watch::Receiver<bool>,
    route: Option<&watch::Receiver<Option<TransportRoute>>>,
) -> bool {
    let usb_ok = match route {
        Some(r) => *r.borrow() == Some(TransportRoute::UsbLoopback),
        None => true,
    };
    *st.borrow() == ConnectionState::Active && *en.borrow() && usb_ok
}

/// Waits for any input to change; `false` once a sender is gone.
async fn changed(
    st: &mut watch::Receiver<ConnectionState>,
    en: &mut watch::Receiver<bool>,
    route: &mut Option<watch::Receiver<Option<TransportRoute>>>,
) -> bool {
    match route {
        Some(r) => tokio::select! {
            res = st.changed() => res.is_ok(),
            res = en.changed() => res.is_ok(),
            res = r.changed() => res.is_ok(),
        },
        None => tokio::select! {
            res = st.changed() => res.is_ok(),
            res = en.changed() => res.is_ok(),
        },
    }
}

/// Keeps the agent running while `Active` and Auto-Sync is on (ignoring route). Used by unit tests.
#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn supervise(
    st: watch::Receiver<ConnectionState>,
    en: watch::Receiver<bool>,
    watcher: ShellClipboardWatcher,
    cfg: SupervisorConfig,
) {
    supervise_with_route(st, en, None, watcher, cfg).await;
}

/// Keeps the agent running exactly while the tunnel is `Active`, Auto-Sync is on, and the active
/// route is USB loopback (suspended on LAN TCP where ADB `app_process` is unreachable).
pub(crate) async fn supervise_with_route(
    mut st: watch::Receiver<ConnectionState>,
    mut en: watch::Receiver<bool>,
    mut route: Option<watch::Receiver<Option<TransportRoute>>>,
    watcher: ShellClipboardWatcher,
    cfg: SupervisorConfig,
) {
    let mut backoff = Backoff::new(cfg.backoff_min, cfg.backoff_max);
    loop {
        while !wanted(&st, &en, route.as_ref()) {
            if !changed(&mut st, &mut en, &mut route).await {
                return;
            }
        }
        let started = Instant::now();
        let exited = {
            let session = watcher.run_session();
            tokio::pin!(session);
            loop {
                tokio::select! {
                    _ = &mut session => break true,
                    alive = changed(&mut st, &mut en, &mut route) => {
                        if !alive {
                            return;
                        }
                        if !wanted(&st, &en, route.as_ref()) {
                            break false;
                        }
                    }
                }
            }
        };
        if !exited {
            backoff.reset();
            continue;
        }
        if started.elapsed() >= cfg.stable_after {
            backoff.reset();
        }
        let sleep = tokio::time::sleep(backoff.next_delay());
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                alive = changed(&mut st, &mut en, &mut route) => {
                    if !alive {
                        return;
                    }
                    if !wanted(&st, &en, route.as_ref()) {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apk_path_validation() {
        let good = "/data/app/~~aB3_x-9==/com.conduit.companion-Zy+1==/base.apk";
        assert!(valid_apk_path(good));
        assert_eq!(parse_pm_path(&format!("package:{good}\n")).as_deref(), Ok(good));
        for bad in [
            "/data/app/x/base.apk; reboot",
            "/data/app/x y/base.apk",
            "/data/app/$(id)/base.apk",
            "/data/app/`id`/base.apk",
            "/data/app/x/../../sdcard/a.apk",
            "/data/app/x'/base.apk",
            "/data/app/x|y/base.apk",
            "/data/app/x&y/base.apk",
            "/data/app/x*/base.apk",
            "/sdcard/base.apk",
            "/data/app/x/base.dex",
            "/data/app//x/base.apk",
            "",
        ] {
            assert!(!valid_apk_path(bad), "{bad}");
            assert!(parse_pm_path(&format!("package:{bad}")).is_err(), "{bad}");
        }
        assert!(parse_pm_path("").is_err());
        assert!(parse_pm_path("Error: nope").is_err());
        assert!(parse_pm_path("package:/data/app/x\nmore").is_err());
    }

    #[test]
    fn prefers_base_apk_among_splits() {
        let out = "package:/data/app/~~a/pkg-b/split_config.arm64.apk\npackage:/data/app/~~a/pkg-b/base.apk\n";
        assert_eq!(parse_pm_path(out).as_deref(), Ok("/data/app/~~a/pkg-b/base.apk"));
    }

    #[test]
    fn agent_args_are_an_argument_array() {
        let a = AdbAgentLauncher::agent_args("/data/app/x/base.apk");
        assert_eq!(
            a,
            ["exec-out", "env", "CLASSPATH=/data/app/x/base.apk", "app_process", "/system/bin", AGENT_CLASS]
        );
    }

    #[test]
    fn launcher_validates_inputs() {
        assert!(AdbAgentLauncher::new("adb", Some("x; rm".into()), "com.conduit.companion").is_err());
        assert!(AdbAgentLauncher::new("adb", None, "com.x; reboot").is_err());
        assert!(AdbAgentLauncher::new("adb", Some("emulator-5554".into()), "com.conduit.companion").is_ok());
    }

    #[test]
    fn event_debug_is_redacted() {
        let s = format!("{:?}", ClipboardPushEvent::Text("hunter2".into()));
        assert!(!s.contains("hunter2"));
    }
}
