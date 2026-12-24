//! Phone -> Mac clipboard push (Slice 4.5, cable-free since Slice 8.4).
//!
//! While the tunnel is `Active` and Auto-Sync is on, an `app_process` agent runs on the phone as
//! the ADB shell user (`UID 2000`) and streams `0x434C` frames over `adb exec-out`. Frames are
//! decoded here, echoes of Mac -> phone writes are dropped by [`ClipboardEchoGuard`], and the rest
//! are broadcast as [`ClipboardPushEvent`]s. Clipboard content is never logged or written to disk.
//!
//! The agent runs over USB, or over Wi-Fi through the encrypted ADB bridge once the Mac has
//! verified it and published its `127.0.0.1:<port>` serial with
//! [`TransportHandle::set_adb_bridge_serial`]. `adb exec-out` then travels inside the Protocol v3
//! session like every other bridge byte.

use crate::config::TransportRoute;
use crate::error::TransportError;
use crate::hooks::valid_package;
use crate::manager::TransportHandle;
use crate::state::{Backoff, ConnectionState, SessionSnapshot};
use crate::usb_watch::UsbPresence;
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
    /// R-18: the spawn failure's kind, not its text.
    #[error("could not run adb: {0}")]
    Spawn(std::io::ErrorKind),
    #[error("no Conduit phone on USB or the Wi-Fi bridge")]
    NoPhone,
    #[error("companion package path unavailable")]
    PackagePath,
    #[error("adb timed out")]
    Timeout,
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("i/o error: {0}")]
    Io(std::io::ErrorKind),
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

    /// Like [`launch`](Self::launch), with the verified Wi-Fi bridge serial to use when no phone
    /// is on USB. Launchers that only know one device ignore it.
    fn launch_via(&self, bridge_serial: Option<String>) -> LaunchFuture<'_> {
        let _ = bridge_serial;
        self.launch()
    }
}

/// Launches the agent with argument arrays only (never a host or device shell string built from
/// untrusted input): the APK path reported by `pm path` is strictly validated first.
#[derive(Debug, Clone)]
pub struct AdbAgentLauncher {
    adb_path: String,
    serial: Option<String>,
    package: String,
    /// The USB phone proven to be this client's (see `usb_gate`), when the host tracks it.
    presence: Option<watch::Receiver<UsbPresence>>,
}

impl AdbAgentLauncher {
    pub fn new(adb_path: impl Into<String>, serial: Option<String>, package: &str) -> Result<Self, WatcherError> {
        if serial.as_deref().is_some_and(|s| !crate::hooks::valid_usb_serial(s)) {
            return Err(WatcherError::InvalidArgument("adb serial"));
        }
        if !valid_package(package) {
            return Err(WatcherError::InvalidArgument("package name"));
        }
        Ok(Self { adb_path: adb_path.into(), serial, package: package.to_owned(), presence: None })
    }

    /// Uses the presence of this client's own phone: another paired phone on the cable is never
    /// asked for its clipboard.
    pub fn with_presence(mut self, presence: watch::Receiver<UsbPresence>) -> Self {
        self.presence = Some(presence);
        self
    }

    /// Targets this client's phone on USB when the presence is known, else the configured
    /// serial, else the USB phone resolved from `adb devices -l`; without a USB phone the
    /// verified Wi-Fi bridge. Other adb devices on the bus (an Arduino UNO Q, another phone) are
    /// never used.
    async fn command(&self, args: &[String], bridge: Option<&str>) -> Result<Command, WatcherError> {
        let known = self.presence.as_ref().map(|p| p.borrow().clone()).unwrap_or(UsbPresence::Unknown);
        let usb = match (known, &self.serial) {
            (UsbPresence::Present(s), _) => Some(s),
            (UsbPresence::Absent | UsbPresence::Several(_), _) => None,
            (UsbPresence::Unknown, Some(s)) => Some(s.clone()),
            (UsbPresence::Unknown, None) => {
                crate::hooks::resolve_phone_serial(&self.adb_path, &self.package).await
            }
        };
        let serial = match usb {
            Some(usb) => usb,
            None => bridge
                .filter(|b| crate::bridge::is_bridge_serial(b))
                .map(str::to_owned)
                .ok_or(WatcherError::NoPhone)?,
        };
        let mut cmd = crate::hooks::adb_command(&self.adb_path);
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

    async fn launch_inner(&self, bridge: Option<String>) -> Result<AgentIo, WatcherError> {
        let bridge = bridge.as_deref();
        let mut pm = self.command(&self.pm_path_args(), bridge).await?;
        pm.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let out = tokio::time::timeout(Duration::from_secs(10), pm.output())
            .await
            .map_err(|_| WatcherError::Timeout)?
            .map_err(|e| WatcherError::Spawn(e.kind()))?;
        if !out.status.success() {
            return Err(WatcherError::PackagePath);
        }
        let apk = parse_pm_path(&String::from_utf8_lossy(&out.stdout))?;

        let mut cmd = self.command(&Self::agent_args(&apk), bridge).await?;
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|e| WatcherError::Spawn(e.kind()))?;
        let stdout = child.stdout.take().ok_or(WatcherError::Io(std::io::ErrorKind::BrokenPipe))?;
        let stdin = child.stdin.take().ok_or(WatcherError::Io(std::io::ErrorKind::BrokenPipe))?;
        Ok(AgentIo { stdout: Box::new(stdout), stdin: Some(Box::new(stdin)), child: Some(child) })
    }
}

impl AgentLauncher for AdbAgentLauncher {
    fn launch(&self) -> LaunchFuture<'_> {
        Box::pin(self.launch_inner(None))
    }

    fn launch_via(&self, bridge_serial: Option<String>) -> LaunchFuture<'_> {
        Box::pin(self.launch_inner(bridge_serial))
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
    /// The Mac's verified Wi-Fi bridge (`127.0.0.1:<port>`), or `None` when there is none.
    pub(crate) bridge_serial: watch::Sender<Option<String>>,
}

impl ClipboardShared {
    pub(crate) fn new() -> Self {
        let (autosync, _) = watch::channel(false);
        let (events, _) = broadcast::channel(4);
        let (bridge_serial, _) = watch::channel(None);
        Self { guard: Arc::new(Mutex::new(ClipboardEchoGuard::default())), autosync, events, bridge_serial }
    }

    /// Runs `f` on the echo guard (a poisoned lock still holds consistent data).
    pub(crate) fn with_guard<T>(&self, f: impl FnOnce(&mut ClipboardEchoGuard) -> T) -> T {
        let mut g = crate::lock(&self.guard);
        f(&mut g)
    }
}

impl TransportHandle {
    /// Enables or disables phone -> Mac clipboard watching. The agent runs only while this is on
    /// and the tunnel is `Active`.
    pub fn set_clipboard_autosync(&self, enabled: bool) {
        self.clip.autosync.send_replace(enabled);
    }

    pub fn subscribe_clipboard(&self) -> broadcast::Receiver<ClipboardPushEvent> {
        self.clip.events.subscribe()
    }

    /// Publishes the verified Wi-Fi bridge serial so the clipboard agent can run cable-free,
    /// or clears it. Set only after `ro.serialno` matched; clear it before `adb disconnect`.
    pub fn set_adb_bridge_serial(&self, serial: Option<String>) -> Result<(), TransportError> {
        if let Some(s) = &serial {
            if !crate::bridge::is_bridge_serial(s) {
                return Err(TransportError::Protocol(ProtocolError::Malformed("not a bridge serial")));
            }
        }
        self.clip.bridge_serial.send_if_modified(|cur| {
            if *cur == serial {
                false
            } else {
                *cur = serial;
                true
            }
        });
        Ok(())
    }

    pub fn adb_bridge_serial(&self) -> Option<String> {
        self.clip.bridge_serial.borrow().clone()
    }
}

/// Reads and decodes `0x434C` frames (keepalives are skipped) from the agent's stdout.
pub struct ShellClipboardWatcher {
    launcher: Arc<dyn AgentLauncher>,
    guard: Arc<Mutex<ClipboardEchoGuard>>,
    events: broadcast::Sender<ClipboardPushEvent>,
    bridge_serial: Option<watch::Receiver<Option<String>>>,
}

impl ShellClipboardWatcher {
    pub fn new(
        launcher: Arc<dyn AgentLauncher>,
        guard: Arc<Mutex<ClipboardEchoGuard>>,
        events: broadcast::Sender<ClipboardPushEvent>,
    ) -> Self {
        Self { launcher, guard, events, bridge_serial: None }
    }

    /// Lets sessions run through the Wi-Fi bridge serial published on `rx`.
    pub(crate) fn with_bridge_serial(mut self, rx: watch::Receiver<Option<String>>) -> Self {
        self.bridge_serial = Some(rx);
        self
    }

    /// Launches the agent and forwards its frames until the stream ends or fails. Dropping the
    /// future closes the agent's stdin and kills the process.
    pub async fn run_session(&self) -> Result<(), WatcherError> {
        let bridge = self.bridge_serial.as_ref().and_then(|rx| rx.borrow().clone());
        let mut io = self.launcher.launch_via(bridge).await?;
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
            let n = rd.read(&mut head[filled..]).await.map_err(|e| WatcherError::Io(e.kind()))?;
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
            k => WatcherError::Io(k),
        })?;
        let Ok(frame) = ClipFrame::decode_payload(header.kind, &payload) else { continue };
        drop(payload);
        let echo = {
            let mut g = crate::lock(guard);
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

/// Everything that decides whether the agent should run.
pub(crate) struct SupervisorInputs {
    /// State and route, read together from one snapshot (R-02).
    pub(crate) session: watch::Receiver<SessionSnapshot>,
    pub(crate) autosync: watch::Receiver<bool>,
    /// `false` ignores the route (unit tests).
    pub(crate) route_aware: bool,
    /// The verified Wi-Fi bridge serial: with it the agent also runs on a LAN route.
    pub(crate) bridge: Option<watch::Receiver<Option<String>>>,
    /// The paired phone on USB adb. On a LAN route (Wi-Fi Only, or before the USB route is back)
    /// the agent can still run over the cable; the Mac builds no bridge while USB is present.
    pub(crate) usb: Option<watch::Receiver<UsbPresence>>,
}

impl SupervisorInputs {
    /// `Active`, Auto-Sync on, and adb can reach the phone: over USB, or on a LAN route once a
    /// verified bridge serial exists or the phone is still on USB adb (`app_process` is otherwise
    /// unreachable on Wi-Fi).
    fn wanted(&self) -> bool {
        let (active, route) = {
            let s = self.session.borrow();
            (s.state == ConnectionState::Active, s.route.clone())
        };
        let route_ok = !self.route_aware
            || match route {
                Some(TransportRoute::UsbLoopback) => true,
                Some(TransportRoute::LanTcp { .. }) => self.bridge_serial().is_some() || self.usb_present(),
                None => false,
            };
        active && *self.autosync.borrow() && route_ok
    }

    fn usb_present(&self) -> bool {
        self.usb.as_ref().is_some_and(|u| u.borrow().is_present())
    }

    fn bridge_serial(&self) -> Option<String> {
        self.bridge.as_ref().and_then(|b| b.borrow().clone())
    }

    /// On Wi-Fi the agent runs through the bridge, so a different bridge means a restart.
    fn on_lan(&self) -> bool {
        self.route_aware && matches!(self.session.borrow().route, Some(TransportRoute::LanTcp { .. }))
    }

    /// Waits for any input to change; `false` once a sender is gone.
    async fn changed(&mut self) -> bool {
        tokio::select! {
            res = self.session.changed() => res.is_ok(),
            res = self.autosync.changed() => res.is_ok(),
            res = changed_opt(&mut self.bridge) => res,
            res = changed_opt(&mut self.usb) => res,
        }
    }
}

/// An absent receiver never changes.
async fn changed_opt<T>(rx: &mut Option<watch::Receiver<T>>) -> bool {
    match rx {
        Some(r) => r.changed().await.is_ok(),
        None => std::future::pending().await,
    }
}

/// Keeps the agent running exactly while [`SupervisorInputs::wanted`] holds, and restarts it
/// with backoff when it exits: after an adbd restart on the phone, a USB re-plug, or the Wi-Fi
/// bridge reconnecting. On Wi-Fi a new bridge serial restarts it at once.
pub(crate) async fn supervise_with_route(
    mut inputs: SupervisorInputs,
    watcher: ShellClipboardWatcher,
    cfg: SupervisorConfig,
) {
    let mut backoff = Backoff::new(cfg.backoff_min, cfg.backoff_max);
    loop {
        while !inputs.wanted() {
            if !inputs.changed().await {
                return;
            }
        }
        let started = Instant::now();
        let launched_bridge = inputs.bridge_serial();
        let exited = {
            let session = watcher.run_session();
            tokio::pin!(session);
            loop {
                tokio::select! {
                    _ = &mut session => break true,
                    alive = inputs.changed() => {
                        if !alive {
                            return;
                        }
                        if !inputs.wanted() || (inputs.on_lan() && inputs.bridge_serial() != launched_bridge) {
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
                alive = inputs.changed() => {
                    if !alive {
                        return;
                    }
                    if !inputs.wanted() {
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

    // MARK: Cable-free clipboard over the Wi-Fi bridge

    /// Records which bridge serial each launch was given and hands the test the agent's pipes.
    struct BridgeLauncher {
        launches: Mutex<Vec<Option<String>>>,
        agents: tokio::sync::mpsc::UnboundedSender<(tokio::io::DuplexStream, tokio::io::DuplexStream)>,
    }

    impl AgentLauncher for BridgeLauncher {
        fn launch(&self) -> LaunchFuture<'_> {
            self.launch_via(None)
        }

        fn launch_via(&self, bridge_serial: Option<String>) -> LaunchFuture<'_> {
            Box::pin(async move {
                self.launches.lock().expect("launches").push(bridge_serial);
                let (out_test, out_watcher) = tokio::io::duplex(1 << 16);
                let (stdin_watcher, stdin_test) = tokio::io::duplex(1 << 10);
                let _ = self.agents.send((out_test, stdin_test));
                Ok(AgentIo { stdout: Box::new(out_watcher), stdin: Some(Box::new(stdin_watcher)), child: None })
            })
        }
    }

    struct BridgeRig {
        session: watch::Sender<SessionSnapshot>,
        bridge: watch::Sender<Option<String>>,
        usb: watch::Sender<UsbPresence>,
        launcher: Arc<BridgeLauncher>,
        agents: tokio::sync::mpsc::UnboundedReceiver<(tokio::io::DuplexStream, tokio::io::DuplexStream)>,
        _autosync: watch::Sender<bool>,
    }

    fn lan() -> Option<TransportRoute> {
        Some(TransportRoute::LanTcp { host: "10.20.30.175".parse().expect("ip"), port: 27777 })
    }

    fn bridge_rig(route: Option<TransportRoute>) -> BridgeRig {
        let (session, session_rx) =
            watch::channel(SessionSnapshot { state: ConnectionState::Active, route, ..Default::default() });
        let (autosync, autosync_rx) = watch::channel(true);
        let (bridge, bridge_rx) = watch::channel(None);
        let (usb, usb_rx) = watch::channel(UsbPresence::Absent);
        let (agents_tx, agents) = tokio::sync::mpsc::unbounded_channel();
        let launcher = Arc::new(BridgeLauncher { launches: Mutex::new(Vec::new()), agents: agents_tx });
        let (events, _) = broadcast::channel(4);
        let watcher = ShellClipboardWatcher::new(launcher.clone(), Arc::new(Mutex::new(ClipboardEchoGuard::default())), events)
            .with_bridge_serial(bridge_rx.clone());
        let inputs = SupervisorInputs {
            session: session_rx,
            autosync: autosync_rx,
            route_aware: true,
            bridge: Some(bridge_rx),
            usb: Some(usb_rx),
        };
        let cfg = SupervisorConfig {
            backoff_min: Duration::from_millis(10),
            backoff_max: Duration::from_millis(40),
            stable_after: Duration::from_secs(10),
        };
        tokio::spawn(supervise_with_route(inputs, watcher, cfg));
        BridgeRig { session, bridge, usb, launcher, agents, _autosync: autosync }
    }

    impl BridgeRig {
        fn launches(&self) -> Vec<Option<String>> {
            self.launcher.launches.lock().expect("launches").clone()
        }

        async fn next_agent(&mut self) -> (tokio::io::DuplexStream, tokio::io::DuplexStream) {
            tokio::time::timeout(Duration::from_secs(2), self.agents.recv())
                .await
                .expect("agent launched in time")
                .expect("launcher alive")
        }

        async fn no_launch(&mut self, wait: Duration) {
            assert!(tokio::time::timeout(wait, self.agents.recv()).await.is_err(), "unexpected launch");
        }
    }

    /// True once the watcher closed the agent's stdin (it dropped the session).
    async fn stdin_closed(stdin: &mut tokio::io::DuplexStream) -> bool {
        let mut b = [0u8; 8];
        matches!(tokio::time::timeout(Duration::from_secs(2), stdin.read(&mut b)).await, Ok(Ok(0)))
    }

    #[tokio::test]
    async fn on_wifi_the_agent_waits_for_a_verified_bridge() {
        let mut r = bridge_rig(lan());
        r.no_launch(Duration::from_millis(150)).await;
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        let _agent = r.next_agent().await;
        assert_eq!(r.launches(), vec![Some("127.0.0.1:51234".to_owned())]);
    }

    /// Wi-Fi Only with the cable still in: the Mac builds no bridge while USB is present, so the
    /// agent runs over USB adb instead of staying off.
    #[tokio::test]
    async fn on_wifi_with_the_phone_on_usb_the_agent_runs_without_a_bridge() {
        let mut r = bridge_rig(lan());
        r.no_launch(Duration::from_millis(150)).await;
        r.usb.send_replace(UsbPresence::Present("PHONESERIAL01".into()));
        let (_out, mut stdin) = r.next_agent().await;
        assert_eq!(r.launches(), vec![None]);
        // Unplugged with no bridge yet: the agent stops until the bridge is verified.
        r.usb.send_replace(UsbPresence::Absent);
        assert!(stdin_closed(&mut stdin).await, "agent must stop once neither USB nor a bridge reaches the phone");
        r.no_launch(Duration::from_millis(150)).await;
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        let _bridged = r.next_agent().await;
        assert_eq!(r.launches(), vec![None, Some("127.0.0.1:51234".to_owned())]);
    }

    #[tokio::test]
    async fn clearing_the_bridge_stops_the_agent_on_wifi() {
        let mut r = bridge_rig(lan());
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        let (_out, mut stdin) = r.next_agent().await;
        r.bridge.send_replace(None);
        assert!(stdin_closed(&mut stdin).await, "agent must stop once the bridge is gone");
        r.no_launch(Duration::from_millis(150)).await;
    }

    /// A new bridge (another local port after a reconnect) restarts the agent on it at once.
    #[tokio::test]
    async fn a_new_bridge_serial_restarts_the_agent() {
        let mut r = bridge_rig(lan());
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        let (_out, mut stdin) = r.next_agent().await;
        r.bridge.send_replace(Some("127.0.0.1:52000".into()));
        assert!(stdin_closed(&mut stdin).await);
        let _second = r.next_agent().await;
        assert_eq!(
            r.launches(),
            vec![Some("127.0.0.1:51234".to_owned()), Some("127.0.0.1:52000".to_owned())]
        );
    }

    /// adbd restarting on the phone ends `exec-out`; the supervisor relaunches through the
    /// same bridge once adb reconnects, with backoff.
    #[tokio::test]
    async fn an_ended_agent_is_relaunched_through_the_bridge() {
        let mut r = bridge_rig(lan());
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        let (out, _stdin) = r.next_agent().await;
        drop(out);
        let _again = r.next_agent().await;
        assert_eq!(r.launches().len(), 2);
        assert!(r.launches().iter().all(|s| s.as_deref() == Some("127.0.0.1:51234")));
    }

    /// USB is unaffected: the agent runs with or without a bridge, and a bridge change does not
    /// restart a USB session.
    #[tokio::test]
    async fn usb_runs_without_a_bridge_and_ignores_bridge_changes() {
        let mut r = bridge_rig(Some(TransportRoute::UsbLoopback));
        let (_out, mut stdin) = r.next_agent().await;
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        assert!(!stdin_closed_quickly(&mut stdin).await, "a USB session must keep running");
        r.no_launch(Duration::from_millis(150)).await;
    }

    async fn stdin_closed_quickly(stdin: &mut tokio::io::DuplexStream) -> bool {
        let mut b = [0u8; 8];
        matches!(tokio::time::timeout(Duration::from_millis(150), stdin.read(&mut b)).await, Ok(Ok(0)))
    }

    #[tokio::test]
    async fn losing_the_tunnel_stops_the_bridge_agent() {
        let mut r = bridge_rig(lan());
        r.bridge.send_replace(Some("127.0.0.1:51234".into()));
        let (_out, mut stdin) = r.next_agent().await;
        r.session.send_modify(|s| s.state = ConnectionState::Reconnecting);
        assert!(stdin_closed(&mut stdin).await);
        r.session.send_modify(|s| s.route = None);
        r.no_launch(Duration::from_millis(150)).await;
    }
}
