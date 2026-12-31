//! Independent scrcpy sessions (port of ScrcpySessionManager.swift): screen mirror, PC Mode,
//! camera and one window per app. Each [`SessionKey`] owns at most one process, so stopping the
//! camera never touches the mirror.
//!
//! - Start: the argv must target the paired phone. A missing `--serial=` is filled in from the
//!   caller's [`Serial`]; a different serial, `-s`, or scrcpy's own device selection and TCP/IP
//!   switches (`-d`, `-e`, `--select-*`, `--tcpip`, which would arm port 5555) are refused.
//! - Stop: SIGINT (scrcpy's Ctrl+C: a recording writes its MP4 index), 3 s, SIGTERM, 1 s, SIGKILL.
//! - Output: stdout and stderr are scanned for the `New display ... (id=N)` line and dropped; only
//!   a 4 KiB stderr tail stays in memory to explain a failed launch. Nothing is logged but the
//!   session kind, pid and exit status.
//! - A video chip that fails twice right after the start ([`crate::encoder`]): the same window starts again
//!   under its key with Android's own encoder. For everyone else it never ended; its display is a new one.
//! - Events go to every [`SessionManager::subscribe`]r.
//!
//! Linux: no `SDL_MAC_BACKGROUND_APP` handling is needed; `ADB` and `SCRCPY_SERVER_PATH` are set
//! when the caller knows them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use conduit_adb::Serial;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{broadcast, watch};

use crate::encoder;
use crate::output::{LineScanner, OutputTail, VirtualDisplayInfo};

/// Which session a process belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SessionKey {
    Screen,
    Desktop,
    Camera,
    /// One App Window per package.
    App(String),
}

impl SessionKey {
    /// For logs: the kind only (no package name).
    pub fn kind(&self) -> &'static str {
        match self {
            SessionKey::Screen => "mirror",
            SessionKey::Desktop => "pc-mode",
            SessionKey::Camera => "camera",
            SessionKey::App(_) => "app-window",
        }
    }

    /// It shows a display made for it, not the phone's own screen or camera.
    pub fn has_own_display(&self) -> bool {
        matches!(self, SessionKey::Desktop | SessionKey::App(_))
    }
}

/// Session lifecycle notifications.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Started {
        key: SessionKey,
        pid: u32,
    },
    /// scrcpy reported its virtual display (`--new-display` sessions).
    DisplayId {
        key: SessionKey,
        /// The phone. This can come before the caller of [`SessionManager::start`] has its answer.
        serial: Serial,
        info: VirtualDisplayInfo,
    },
    /// scrcpy's server switched the phone's own panel (mirror sessions).
    Panel {
        key: SessionKey,
        on: bool,
    },
    /// The phone takes no clicks and keys from this window ([`crate::output::INPUT_REFUSED`]). Once for each.
    InputRefused,
    /// The window started again with this encoder of Android's own, which the phone needs from now on; `None`:
    /// the one it was started with is no good any more.
    SoftwareEncoder {
        key: SessionKey,
        name: Option<String>,
    },
    /// The process is gone. `code` is `None` when a signal ended it. `requested` is true when
    /// [`SessionManager::stop`] asked for it; otherwise the window was closed, the phone went away
    /// or the launch failed, and `summary` holds scrcpy's last error line.
    Exited {
        key: SessionKey,
        code: Option<i32>,
        requested: bool,
        summary: Option<String>,
    },
}

/// How a stop ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopOutcome {
    /// Nothing ran under the key.
    NotRunning,
    /// scrcpy exited on SIGINT or SIGTERM, so a recording was finalized.
    Exited,
    /// It needed SIGKILL; a recording may be unplayable (MP4) or cut short (MKV).
    Killed,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("scrcpy was not found; install the scrcpy package")]
    NotFound,
    #[error("scrcpy is still running from an earlier start; stop it and try again")]
    AlreadyRunning,
    #[error("scrcpy arguments refused: {0}")]
    Refused(&'static str),
    #[error("could not start scrcpy: {0}")]
    Spawn(String),
}

/// Time a session gets after SIGINT to finalize a recording before SIGTERM.
pub const SIGINT_GRACE: Duration = Duration::from_secs(3);
/// Time after SIGTERM before SIGKILL.
pub const SIGTERM_GRACE: Duration = Duration::from_secs(1);
/// Pause after a camera session ends so the phone's camera HAL is released before a relaunch.
pub const CAMERA_SETTLE: Duration = Duration::from_millis(600);

/// scrcpy asks the phone for its encoders, which copies its server there first.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);

type ExitStatus = Option<Option<i32>>;

struct Entry {
    id: u64,
    pid: u32,
    stopping: bool,
    display: Option<VirtualDisplayInfo>,
    exit: watch::Receiver<ExitStatus>,
    since: Instant,
    encoder_failures: u32,
    /// Android's own encoder may take over.
    may_take_over: bool,
    /// It does: the end of this process is not the end of the session.
    taking_over: bool,
}

#[derive(Default)]
struct State {
    sessions: HashMap<SessionKey, Entry>,
    /// Keys whose process is being spawned; `true` once a stop was asked for meanwhile.
    launching: HashMap<SessionKey, watch::Sender<bool>>,
    next_id: u64,
}

struct Inner {
    scrcpy: PathBuf,
    adb_path: Option<PathBuf>,
    server_path: Option<PathBuf>,
    state: Mutex<State>,
    events: broadcast::Sender<SessionEvent>,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn emit(&self, event: SessionEvent) {
        // No subscriber is fine.
        let _ = self.events.send(event);
    }
}

/// Owns every scrcpy process. Cheap to clone; clones share the sessions.
#[derive(Clone)]
pub struct SessionManager {
    inner: Arc<Inner>,
}

impl SessionManager {
    /// `scrcpy` is the executable (a path, or `"scrcpy"` to search `PATH`).
    pub fn new(scrcpy: impl Into<PathBuf>) -> SessionManager {
        let (events, _) = broadcast::channel(64);
        SessionManager {
            inner: Arc::new(Inner {
                scrcpy: scrcpy.into(),
                adb_path: None,
                server_path: None,
                state: Mutex::new(State::default()),
                events,
            }),
        }
    }

    /// Like [`SessionManager::new`], exporting `ADB` and `SCRCPY_SERVER_PATH` to scrcpy.
    pub fn with_paths(
        scrcpy: impl Into<PathBuf>,
        adb: Option<PathBuf>,
        server: Option<PathBuf>,
    ) -> SessionManager {
        let (events, _) = broadcast::channel(64);
        SessionManager {
            inner: Arc::new(Inner {
                scrcpy: scrcpy.into(),
                adb_path: adb,
                server_path: server,
                state: Mutex::new(State::default()),
                events,
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.inner.events.subscribe()
    }

    /// Running (or being launched) and not being stopped.
    pub fn is_running(&self, key: &SessionKey) -> bool {
        let st = self.inner.state();
        st.launching.contains_key(key) || st.sessions.get(key).is_some_and(|e| !e.stopping)
    }

    /// Any scrcpy window is open or opening (activity for Wireless scrcpy's idle auto-disarm).
    pub fn has_active_sessions(&self) -> bool {
        let st = self.inner.state();
        !st.launching.is_empty() || st.sessions.values().any(|e| !e.stopping)
    }

    pub fn running_keys(&self) -> Vec<SessionKey> {
        self.inner
            .state()
            .sessions
            .iter()
            .filter(|(_, e)| !e.stopping)
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub fn pid(&self, key: &SessionKey) -> Option<u32> {
        self.inner
            .state()
            .sessions
            .get(key)
            .filter(|e| !e.stopping)
            .map(|e| e.pid)
    }

    /// The virtual display scrcpy reported for a `--new-display` session.
    pub fn virtual_display(&self, key: &SessionKey) -> Option<VirtualDisplayInfo> {
        self.inner
            .state()
            .sessions
            .get(key)
            .filter(|e| !e.stopping)
            .and_then(|e| e.display)
    }

    /// Launches `argv` (from [`crate::command::arguments`]) under `key` for the phone `serial`.
    /// Returns the pid. Must run inside a tokio runtime.
    pub async fn start(
        &self,
        key: SessionKey,
        argv: Vec<String>,
        serial: &Serial,
    ) -> Result<u32, SessionError> {
        let argv = target_argv(argv, serial.as_str())?;
        {
            let mut st = self.inner.state();
            if st.sessions.contains_key(&key) || st.launching.contains_key(&key) {
                return Err(SessionError::AlreadyRunning);
            }
            st.launching.insert(key.clone(), watch::channel(false).0);
        }
        self.run(key, argv, serial)
    }

    /// For a key in `launching`, which it leaves either way.
    fn run(&self, key: SessionKey, argv: Vec<String>, serial: &Serial) -> Result<u32, SessionError> {
        let spawned = self.spawn(&argv);
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                self.inner.state().launching.remove(&key);
                return Err(e);
            }
        };
        let pid = child.id().unwrap_or(0);
        let (exit_tx, exit_rx) = watch::channel::<ExitStatus>(None);
        let id = {
            let mut st = self.inner.state();
            st.launching.remove(&key);
            st.next_id += 1;
            let id = st.next_id;
            st.sessions.insert(
                key.clone(),
                Entry {
                    id,
                    pid,
                    stopping: false,
                    display: None,
                    exit: exit_rx,
                    since: Instant::now(),
                    encoder_failures: 0,
                    // A recording would begin again and lose what it has.
                    may_take_over: !encoder::is_chosen(&argv) && !argv.iter().any(|a| a.starts_with("--record")),
                    taking_over: false,
                },
            );
            id
        };
        log::info!("scrcpy {} started (pid {pid})", key.kind());
        self.inner.emit(SessionEvent::Started {
            key: key.clone(),
            pid,
        });

        let tail = Arc::new(Mutex::new(OutputTail::default()));
        let out_task = child
            .stdout
            .take()
            .map(|s| tokio::spawn(scan(s, self.inner.clone(), key.clone(), serial.clone(), id, None)));
        let err_task = child.stderr.take().map(|s| {
            tokio::spawn(scan(
                s,
                self.inner.clone(),
                key.clone(),
                serial.clone(),
                id,
                Some(tail.clone()),
            ))
        });

        let (inner, me, serial) = (self.inner.clone(), self.clone(), serial.clone());
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            // Let the readers drain, but never wait on a pipe a grandchild (adb) may keep open.
            for task in [out_task, err_task].into_iter().flatten() {
                let _ = tokio::time::timeout(Duration::from_millis(300), task).await;
            }
            let mut again = None;
            let requested = {
                let mut st = inner.state();
                match st.sessions.get(&key) {
                    Some(e) if e.id == id => {
                        let requested = e.stopping;
                        if e.taking_over && !requested {
                            // The key stays taken.
                            let (tx, rx) = watch::channel(false);
                            st.launching.insert(key.clone(), tx);
                            again = Some(rx);
                        }
                        st.sessions.remove(&key);
                        requested
                    }
                    _ => true,
                }
            };
            // Signal waiters only after the entry is gone, so a `stop` that returns leaves the
            // key free and an immediate restart can't hit `AlreadyRunning`.
            let _ = exit_tx.send(Some(code));
            if let Some(stopped) = again {
                return me.take_over(key, argv, serial, stopped).await;
            }
            let summary = if requested {
                None
            } else {
                tail.lock().map(|t| t.summary()).unwrap_or(None)
            };
            log::info!(
                "scrcpy {} exited (status {:?}, requested {requested})",
                key.kind(),
                code
            );
            inner.emit(SessionEvent::Exited {
                key,
                code,
                requested,
                summary,
            });
        });
        Ok(pid)
    }

    /// Starts `key` again with Android's own encoder. Only this and [`SessionManager::run`] end its `launching`.
    async fn take_over(self, key: SessionKey, argv: Vec<String>, serial: Serial, mut stopped: watch::Receiver<bool>) {
        let found = tokio::select! {
            biased;
            _ = stopped.wait_for(|s| *s) => None,
            name = self.software_encoder(&serial) => name,
        };
        let next = found.and_then(|n| Some((encoder::apply(&argv, &n, key.has_own_display())?, n)));
        let requested = *stopped.borrow();
        let summary = match next {
            Some((argv, name)) if !requested => match self.run(key.clone(), argv, &serial) {
                Ok(_) => {
                    log::info!("scrcpy {}: the phone's video encoder failed, Android's own takes over", key.kind());
                    return self.inner.emit(SessionEvent::SoftwareEncoder { key, name: Some(name) });
                }
                Err(e) => e.to_string(),
            },
            _ => "ERROR: This phone's video encoder doesn't work, and Android's own isn't there either".to_owned(),
        };
        self.inner.state().launching.remove(&key);
        self.inner.emit(SessionEvent::Exited {
            key,
            code: Some(1),
            requested,
            summary: (!requested).then_some(summary),
        });
    }

    async fn software_encoder(&self, serial: &Serial) -> Option<String> {
        let mut cmd = self.command(&[format!("--serial={}", serial.as_str()), "--list-encoders".to_owned()]);
        let out = tokio::time::timeout(LIST_TIMEOUT, cmd.kill_on_drop(true).output()).await.ok()?.ok()?;
        let text = [out.stdout, out.stderr].concat();
        encoder::pick(&String::from_utf8_lossy(&text))
    }

    fn spawn(&self, argv: &[String]) -> Result<tokio::process::Child, SessionError> {
        self.command(argv).spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => SessionError::NotFound,
            _ => SessionError::Spawn(e.to_string()),
        })
    }

    fn command(&self, argv: &[String]) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new(&self.inner.scrcpy);
        cmd.args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);
        if let Some(adb) = &self.inner.adb_path {
            cmd.env("ADB", adb);
        }
        if let Some(server) = &self.inner.server_path {
            cmd.env("SCRCPY_SERVER_PATH", server);
        }
        cmd
    }

    /// Stops the session and returns once the process is gone: SIGINT, 3 s, SIGTERM, 1 s, SIGKILL.
    /// A camera session also waits [`CAMERA_SETTLE`] so the phone releases the camera.
    pub async fn stop(&self, key: &SessionKey) -> StopOutcome {
        // A launch in flight registers within one spawn call, or ends once it hears of this.
        for _ in 0..40 {
            match self.inner.state().launching.get(key) {
                Some(stopped) => drop(stopped.send_replace(true)),
                None => break,
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let (pid, mut exit) = {
            let mut st = self.inner.state();
            let Some(e) = st.sessions.get_mut(key) else {
                return StopOutcome::NotRunning;
            };
            e.stopping = true;
            (e.pid, e.exit.clone())
        };
        let outcome = end(pid, &mut exit).await;
        if *key == SessionKey::Camera {
            tokio::time::sleep(CAMERA_SETTLE).await;
        }
        outcome
    }

    /// Fire-and-forget [`SessionManager::stop`].
    pub fn stop_detached(&self, key: SessionKey) {
        let me = self.clone();
        tokio::spawn(async move {
            me.stop(&key).await;
        });
    }

    /// Stops every session and waits for all of them (app quit).
    pub async fn stop_all(&self) {
        let keys: Vec<SessionKey> = {
            let st = self.inner.state();
            st.sessions.keys().chain(st.launching.keys()).cloned().collect()
        };
        let stops = keys.iter().map(|k| self.stop(k));
        for outcome in stops {
            outcome.await;
        }
    }

    /// Synchronous best effort for a hard exit: SIGINT to every child (scrcpy finalizes
    /// recordings on its own).
    pub fn interrupt_all_now(&self) {
        let st = self.inner.state();
        for stopped in st.launching.values() {
            stopped.send_replace(true);
        }
        for e in st.sessions.values() {
            if e.exit.borrow().is_none() {
                send_signal(e.pid, libc::SIGINT);
            }
        }
    }
}

/// Signals `pid` until its exit is observed on `exit`.
async fn end(pid: u32, exit: &mut watch::Receiver<ExitStatus>) -> StopOutcome {
    if exit.borrow().is_some() {
        return StopOutcome::Exited;
    }
    for (signal, grace) in [(libc::SIGINT, SIGINT_GRACE), (libc::SIGTERM, SIGTERM_GRACE)] {
        if exit.borrow().is_none() {
            send_signal(pid, signal);
        }
        if wait_exit(exit, grace).await {
            return StopOutcome::Exited;
        }
    }
    if exit.borrow().is_none() {
        send_signal(pid, libc::SIGKILL);
    }
    let _ = wait_exit(exit, Duration::from_secs(1)).await;
    StopOutcome::Killed
}

async fn wait_exit(exit: &mut watch::Receiver<ExitStatus>, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, exit.wait_for(|s| s.is_some()))
        .await
        .is_ok_and(|r| r.is_ok())
}

/// `kill(pid, signal)` for a child this manager spawned and has not reaped yet.
fn send_signal(pid: u32, signal: libc::c_int) {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pid <= 0 {
        return;
    }
    // SAFETY: kill(2) takes plain integers and has no memory effects; the pid is a live child of
    // this process (its exit has not been observed, so it has not been reaped and cannot be reused).
    unsafe {
        libc::kill(pid, signal);
    }
}

/// Reads one output stream line by line, reports the first `New display` line and keeps the
/// stderr tail. Every other line is dropped as soon as it is scanned.
async fn scan<R: AsyncRead + Unpin>(
    mut stream: R,
    inner: Arc<Inner>,
    key: SessionKey,
    serial: Serial,
    id: u64,
    tail: Option<Arc<Mutex<OutputTail>>>,
) {
    let mut scanner = LineScanner::new();
    let mut buf = vec![0u8; 4096];
    let mut found = false;
    let mut refused = false;
    loop {
        let n = match stream.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let chunk = &buf[..n];
        if let Some(t) = &tail {
            if let Ok(mut t) = t.lock() {
                t.append(chunk);
            }
        }
        for line in scanner.feed(chunk) {
            if let Some(on) = crate::panel::parse_log_line(&line) {
                inner.emit(SessionEvent::Panel { key: key.clone(), on });
                continue;
            }
            if crate::output::refuses_input(&line) {
                if !std::mem::replace(&mut refused, true) {
                    inner.emit(SessionEvent::InputRefused);
                }
                continue;
            }
            if let Some(error) = line.strip_prefix("[server] ERROR: ") {
                encoder_failed(&inner, &key, id, error);
                continue;
            }
            if found {
                continue;
            }
            if let Some(info) = VirtualDisplayInfo::parse(&line) {
                found = true;
                let fresh = {
                    let mut st = inner.state();
                    match st.sessions.get_mut(&key) {
                        Some(e) if e.id == id && e.display.is_none() && !e.stopping => {
                            e.display = Some(info);
                            true
                        }
                        _ => false,
                    }
                };
                if fresh {
                    inner.emit(SessionEvent::DisplayId {
                        key: key.clone(),
                        serial: serial.clone(),
                        info,
                    });
                }
            }
        }
    }
    buf.fill(0);
}

/// Counts what the server says against the encoder, and ends a process whose video chip does not work.
fn encoder_failed(inner: &Arc<Inner>, key: &SessionKey, id: u64, error: &str) {
    if !encoder::blames_the_encoder(error) {
        return;
    }
    let ending = {
        let mut st = inner.state();
        let Some(e) = st.sessions.get_mut(key) else { return };
        if e.id != id || e.stopping || e.taking_over || e.since.elapsed() > encoder::START_WINDOW {
            return;
        }
        e.encoder_failures += 1;
        // A missing encoder is reported once.
        if error.starts_with(encoder::ENCODING_ERROR) && e.encoder_failures < encoder::FAILURES_NEEDED {
            return;
        }
        e.taking_over = e.may_take_over;
        e.taking_over.then(|| (e.pid, e.exit.clone()))
    };
    match ending {
        Some((pid, mut exit)) => drop(tokio::spawn(async move { end(pid, &mut exit).await })),
        None => inner.emit(SessionEvent::SoftwareEncoder { key: key.clone(), name: None }),
    }
}

/// Checks that `argv` can only reach `serial` and returns it with `--serial=` first.
pub fn target_argv(argv: Vec<String>, serial: &str) -> Result<Vec<String>, SessionError> {
    if !crate::names::is_valid_serial(serial) {
        return Err(SessionError::Refused("invalid serial"));
    }
    let mut has_serial = false;
    for a in &argv {
        if let Some(s) = a.strip_prefix("--serial=") {
            if s != serial {
                return Err(SessionError::Refused("argv targets another device"));
            }
            has_serial = true;
            continue;
        }
        let selects_device = a == "--serial"
            || (a.starts_with("-s") && !a.starts_with("--"))
            || a == "-d"
            || a == "-e"
            || a.starts_with("--select-usb")
            || a.starts_with("--select-tcpip")
            || a.starts_with("--tcpip");
        if selects_device {
            return Err(SessionError::Refused(
                "device selection and TCP/IP switches are not allowed",
            ));
        }
    }
    if has_serial {
        return Ok(argv);
    }
    let mut out = Vec::with_capacity(argv.len() + 1);
    out.push(format!("--serial={serial}"));
    out.extend(argv);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_targeting() {
        let a = target_argv(vec!["--video-codec=h264".into()], "ABC").unwrap_or_default();
        assert_eq!(a, ["--serial=ABC", "--video-codec=h264"]);
        let a = target_argv(vec!["--serial=ABC".into(), "--no-audio".into()], "ABC")
            .unwrap_or_default();
        assert_eq!(a, ["--serial=ABC", "--no-audio"]);
        assert!(target_argv(vec!["--serial=OTHER".into()], "ABC").is_err());
        for bad in [
            "-s",
            "-sXYZ",
            "-d",
            "-e",
            "--select-usb",
            "--select-tcpip",
            "--tcpip",
            "--tcpip=1.2.3.4:5555",
            "--serial",
        ] {
            assert!(target_argv(vec![bad.into()], "ABC").is_err(), "{bad}");
        }
        assert!(target_argv(vec![], "a b").is_err());
        // -S (turn screen off) is not a device selector.
        assert!(target_argv(vec!["-S".into()], "ABC").is_ok());
    }

    fn fake_scrcpy(dir: &std::path::Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join("fake-scrcpy");
        let _ = std::fs::write(&path, format!("#!/bin/sh\n{body}\n"));
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        path
    }

    fn test_serial() -> Option<Serial> {
        Serial::parse("TESTSERIAL01").ok()
    }

    #[tokio::test]
    async fn lifecycle_with_fake_scrcpy() {
        let dir = std::env::temp_dir().join(format!("conduit-session-test-{}", std::process::id()));
        // Prints the display line, then waits; SIGINT ends it cleanly. Never runs adb.
        let script = fake_scrcpy(
            &dir,
            "echo '[server] INFO: New display: 1920x1080/160 (id=37)'\ntrap 'exit 0' INT\nwhile :; do sleep 0.1; done",
        );
        let Some(serial) = test_serial() else { return };
        let mgr = SessionManager::new(&script);
        let mut events = mgr.subscribe();
        let pid = mgr
            .start(SessionKey::Desktop, vec!["--no-audio".into()], &serial)
            .await;
        assert!(pid.is_ok());
        assert!(mgr.is_running(&SessionKey::Desktop));
        assert!(matches!(
            mgr.start(SessionKey::Desktop, vec![], &serial).await,
            Err(SessionError::AlreadyRunning)
        ));
        let mut saw_display = false;
        for _ in 0..3 {
            match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
                Ok(Ok(SessionEvent::DisplayId { info, serial: from, .. })) => {
                    assert_eq!(from, serial);
                    assert_eq!(info.display_id, 37);
                    saw_display = true;
                    break;
                }
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
        assert!(saw_display);
        assert_eq!(
            mgr.virtual_display(&SessionKey::Desktop)
                .map(|d| d.display_id),
            Some(37)
        );
        assert_eq!(mgr.stop(&SessionKey::Desktop).await, StopOutcome::Exited);
        // The exit event arrives and the entry is gone.
        let mut exited = false;
        for _ in 0..3 {
            if let Ok(Ok(SessionEvent::Exited { requested, .. })) =
                tokio::time::timeout(Duration::from_secs(5), events.recv()).await
            {
                assert!(requested);
                exited = true;
                break;
            }
        }
        assert!(exited);
        assert!(!mgr.is_running(&SessionKey::Desktop));
        assert_eq!(
            mgr.stop(&SessionKey::Desktop).await,
            StopOutcome::NotRunning
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_mirror_window_reports_the_panel() {
        let dir = std::env::temp_dir().join(format!("conduit-session-panel-{}", std::process::id()));
        let script = fake_scrcpy(
            &dir,
            "echo '[server] INFO: Device display turned off'\necho '[server] INFO: Device display turned on'",
        );
        let Some(serial) = test_serial() else { return };
        let mgr = SessionManager::new(&script);
        let mut events = mgr.subscribe();
        assert!(mgr.start(SessionKey::Screen, vec![], &serial).await.is_ok());
        let mut panel = Vec::new();
        while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            match ev {
                SessionEvent::Panel { on, .. } => panel.push(on),
                SessionEvent::Exited { .. } => break,
                _ => {}
            }
        }
        assert_eq!(panel, [false, true]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unexpected_exit_reports_summary_and_missing_binary() {
        let dir =
            std::env::temp_dir().join(format!("conduit-session-test2-{}", std::process::id()));
        let script = fake_scrcpy(
            &dir,
            "echo 'ERROR: Could not find any ADB device' >&2\nexit 1",
        );
        let Some(serial) = test_serial() else { return };
        let mgr = SessionManager::new(&script);
        let mut events = mgr.subscribe();
        assert!(mgr.start(SessionKey::Screen, vec![], &serial).await.is_ok());
        let mut got = None;
        for _ in 0..3 {
            if let Ok(Ok(SessionEvent::Exited {
                code,
                requested,
                summary,
                ..
            })) = tokio::time::timeout(Duration::from_secs(5), events.recv()).await
            {
                got = Some((code, requested, summary));
                break;
            }
        }
        assert_eq!(
            got,
            Some((
                Some(1),
                false,
                Some("ERROR: Could not find any ADB device".to_string())
            ))
        );
        let missing = SessionManager::new(dir.join("does-not-exist"));
        assert!(matches!(
            missing.start(SessionKey::Camera, vec![], &serial).await,
            Err(SessionError::NotFound)
        ));
        assert!(!missing.is_running(&SessionKey::Camera));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fails twice like a Galaxy J6's chip, unless it is given an encoder; `list` answers `--list-encoders`.
    fn broken_chip(dir: &std::path::Path, list: &str) -> PathBuf {
        let _ = std::fs::remove_dir_all(dir);
        fake_scrcpy(
            dir,
            &format!(
                "trap 'exit 0' INT\ncase \"$*\" in\n*--list-encoders*) {list}; exit 0;;\n*--video-encoder=gone*) \
                 echo \"[server] ERROR: Video encoder 'gone' for h264 not found\"; exit 1;;\n\
                 *--video-encoder=*) echo \"$*\" > '{}/argv';;\n\
                 *) for i in 1 2 3; do echo '[server] ERROR: Capture/encoding error: java.lang.IllegalStateException: null'; done;;\n\
                 esac\nwhile :; do sleep 0.1; done",
                dir.display()
            ),
        )
    }

    const LIST: &str = "echo '    --video-codec=h264 --video-encoder=OMX.google.h264.encoder  (sw)'";

    async fn next(events: &mut broadcast::Receiver<SessionEvent>) -> Option<SessionEvent> {
        tokio::time::timeout(Duration::from_secs(8), events.recv()).await.ok()?.ok()
    }

    #[tokio::test]
    async fn a_broken_video_chip_starts_the_window_again_with_androids_own_encoder() {
        let dir = std::env::temp_dir().join(format!("conduit-session-chip-{}", std::process::id()));
        let mgr = SessionManager::new(broken_chip(&dir, LIST));
        let mut events = mgr.subscribe();
        let key = SessionKey::App("a.b".into());
        let serial = test_serial().unwrap();
        let first = mgr.start(key.clone(), vec!["--max-size=1920".into()], &serial).await.unwrap();
        assert_eq!(next(&mut events).await, Some(SessionEvent::Started { key: key.clone(), pid: first }));
        let Some(SessionEvent::Started { pid: second, .. }) = next(&mut events).await else { panic!("no second start") };
        assert_ne!(first, second);
        let name = Some("OMX.google.h264.encoder".to_owned());
        assert_eq!(next(&mut events).await, Some(SessionEvent::SoftwareEncoder { key: key.clone(), name }));
        assert_eq!(mgr.pid(&key), Some(second));
        let argv = async {
            loop {
                match std::fs::read_to_string(dir.join("argv")) {
                    Ok(s) if s.ends_with('\n') => break s,
                    _ => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        };
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(8), argv).await.unwrap().trim(),
            "--serial=TESTSERIAL01 --max-size=1280 --max-fps=30 --video-codec=h264 --video-encoder=OMX.google.h264.encoder"
        );
        assert_eq!(mgr.stop(&key).await, StopOutcome::Exited);
        let end = SessionEvent::Exited { key, code: Some(0), requested: true, summary: None };
        assert_eq!(next(&mut events).await, Some(end), "it ends once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn without_androids_own_encoder_the_window_ends_and_says_why() {
        let dir = std::env::temp_dir().join(format!("conduit-session-chip2-{}", std::process::id()));
        let mgr = SessionManager::new(broken_chip(&dir, ":"));
        let mut events = mgr.subscribe();
        mgr.start(SessionKey::Screen, vec![], &test_serial().unwrap()).await.unwrap();
        assert!(matches!(next(&mut events).await, Some(SessionEvent::Started { .. })));
        let Some(SessionEvent::Exited { code: Some(1), requested: false, summary: Some(why), .. }) = next(&mut events).await
        else {
            panic!("no end")
        };
        assert!(why.contains("video encoder doesn't work"), "{why}");
        assert!(!mgr.has_active_sessions());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Closed while the phone is still asked for its encoders.
    #[tokio::test]
    async fn a_stop_is_heard_while_the_encoder_is_looked_for() {
        let dir = std::env::temp_dir().join(format!("conduit-session-chip3-{}", std::process::id()));
        let mgr = SessionManager::new(broken_chip(&dir, "touch \"$(dirname \"$0\")/asked\"; sleep 5"));
        let mut events = mgr.subscribe();
        mgr.start(SessionKey::Screen, vec![], &test_serial().unwrap()).await.unwrap();
        let asked = async {
            while !dir.join("asked").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(8), asked).await.unwrap();
        assert!(mgr.is_running(&SessionKey::Screen), "for everyone else it never ended");
        let asked_at = Instant::now();
        mgr.stop(&SessionKey::Screen).await;
        assert!(asked_at.elapsed() < Duration::from_secs(1) && !mgr.has_active_sessions());
        assert!(matches!(next(&mut events).await, Some(SessionEvent::Started { .. })));
        let end = SessionEvent::Exited { key: SessionKey::Screen, code: Some(1), requested: true, summary: None };
        assert_eq!(next(&mut events).await, Some(end));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_remembered_encoder_that_is_gone_is_reported_and_a_recording_never_begins_again() {
        let dir = std::env::temp_dir().join(format!("conduit-session-chip4-{}", std::process::id()));
        let mgr = SessionManager::new(broken_chip(&dir, LIST));
        let serial = test_serial().unwrap();
        for argv in ["--video-encoder=gone", "--record=/nowhere/a.mp4"] {
            let mut events = mgr.subscribe();
            let pid = mgr.start(SessionKey::Camera, vec![argv.into()], &serial).await.unwrap();
            assert_eq!(next(&mut events).await, Some(SessionEvent::Started { key: SessionKey::Camera, pid }));
            let gone = SessionEvent::SoftwareEncoder { key: SessionKey::Camera, name: None };
            assert_eq!(next(&mut events).await, Some(gone), "{argv}");
            mgr.stop(&SessionKey::Camera).await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
