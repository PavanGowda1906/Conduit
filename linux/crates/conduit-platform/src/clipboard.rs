//! Desktop clipboard through `wl-clipboard` (Wayland) or `xclip` (X11), always as argv-only
//! child processes, plus the Auto-Sync echo guard (port of `Helpers/ClipboardSync.swift` and the
//! `lastSentDigest` logic in `ClipboardController.swift`).
//!
//! Change detection never moves content into this process: on Wayland `wl-paste --watch
//! sha256sum` hashes each new selection in a child and only the hex digest comes back; on X11
//! (no change events without extra tools) the selection is polled once a second and hashed
//! here. Content is read on demand with [`ClipboardBackend::read_text`] /
//! [`ClipboardBackend::read_image`]. Contents are never logged; errors carry sizes only.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Largest text sent through the clipboard (same as macOS: 256 KB).
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// Largest image that goes to the phone (same as macOS: 8 MB).
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Largest image put on this computer's clipboard: a phone screenshot may have 16 MB.
pub const MAX_LOCAL_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// How long our own clipboard writes are recognised as echoes.
pub const ECHO_TTL: Duration = Duration::from_secs(5);
/// X11 poll interval.
const X11_POLL: Duration = Duration::from_secs(1);
/// Bound on one helper invocation (a stuck selection owner must not hang us).
const READ_TIMEOUT: Duration = Duration::from_secs(3);

/// SHA-256 of clipboard bytes.
pub type ClipDigest = [u8; 32];

pub fn digest(bytes: &[u8]) -> ClipDigest {
    Sha256::digest(bytes).into()
}

/// Parses the hex digest that `sha256sum` prints (`<64 hex>  -`).
pub fn parse_sha256sum_line(line: &str) -> Option<ClipDigest> {
    let hex = line.split_whitespace().next()?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let s = hex.get(i * 2..i * 2 + 2)?;
        *slot = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

#[derive(Debug, thiserror::Error)]
pub enum ClipboardError {
    #[error("no clipboard tool: install wl-clipboard (Wayland) or xclip (X11)")]
    Unavailable,
    #[error("clipboard helper failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("clipboard helper exited with status {0}")]
    Helper(i32),
    #[error("clipboard helper timed out")]
    Timeout,
    #[error("clipboard content is larger than {limit} bytes")]
    TooLarge { limit: usize },
    #[error("clipboard text is not UTF-8")]
    NotUtf8,
}

/// Which tool talks to the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardKind {
    /// `wl-paste` / `wl-copy`.
    Wayland,
    /// `xclip -selection clipboard`.
    X11,
}

/// A clipboard change: its digest only. Fetch the content on demand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardChange {
    pub digest: ClipDigest,
    pub at: Instant,
}

/// Picks the backend from the session environment and the tools on `PATH`. Pure, for tests.
pub fn detect_kind(wayland_display: bool, x_display: bool, has_wl: bool, has_xclip: bool) -> Option<ClipboardKind> {
    if wayland_display && has_wl {
        Some(ClipboardKind::Wayland)
    } else if x_display && has_xclip {
        // XWayland without wl-clipboard also lands here.
        Some(ClipboardKind::X11)
    } else {
        None
    }
}

/// Best image MIME type from a `--list-types` / `TARGETS` listing: PNG first, then any other
/// `image/*`.
pub fn pick_image_mime(types: &str) -> Option<String> {
    let lines: Vec<&str> = types.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.contains(&"image/png") {
        return Some("image/png".to_owned());
    }
    lines.iter().find(|l| l.starts_with("image/")).map(|l| (*l).to_owned())
}

/// Whether a listing offers text.
pub fn offers_text(types: &str) -> bool {
    types.lines().map(str::trim).any(|t| {
        t.starts_with("text/plain") || t == "UTF8_STRING" || t == "STRING" || t == "TEXT" || t == "text/html"
    })
}

/// Password managers (KeePassXC, KDE) mark secrets with this type; such content is never read
/// or synced (the macOS build skips `org.nspasteboard.ConcealedType` the same way).
pub const CONCEALED_TYPE: &str = "x-kde-passwordManagerHint";

/// Whether a listing marks the content as a password-manager secret.
pub fn is_concealed(types: &str) -> bool {
    types.lines().any(|t| t.trim() == CONCEALED_TYPE)
}

/// A MIME type safe to hand to a helper as one argv element: `type/subtype` with optional
/// `;key=value` parameters, no spaces or shell-looking characters.
fn valid_mime(mime: &str) -> bool {
    if mime.is_empty() || mime.len() > 100 {
        return false;
    }
    let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-._".contains(&b));
    let mut parts = mime.split(';');
    let Some((top, sub)) = parts.next().and_then(|m| m.split_once('/')) else { return false };
    token(top)
        && token(sub)
        && parts.all(|p| p.split_once('=').is_some_and(|(k, v)| token(k) && token(v)))
}

/// How copied files are offered.
pub const URI_LIST: &str = "text/uri-list";

/// `file://` addresses of absolute paths, one per line. Relative ones are left out.
pub fn uri_list(paths: &[PathBuf]) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for p in paths.iter().filter(|p| p.is_absolute()) {
        out.push_str("file://");
        for &b in p.as_os_str().as_bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out.push_str("\r\n");
    }
    out
}

#[derive(Debug, Clone)]
pub struct ClipboardBackend {
    kind: ClipboardKind,
    /// Absolute paths, resolved once: `wl-paste` / `xclip` for reading.
    paste: PathBuf,
    /// `wl-copy` / `xclip` for writing.
    copy: PathBuf,
    /// `sha256sum` for the Wayland watcher (`None`: watching is unavailable).
    hasher: Option<PathBuf>,
}

/// `name` on `PATH`, only as an absolute path (a relative `PATH` entry could run a program from
/// whatever the working folder is).
fn absolute_tool(name: &str) -> Option<PathBuf> {
    crate::caps::find_in_path(name).filter(|p| p.is_absolute())
}

/// The backend for `kind` with its tools resolved by `lookup`; relative results are refused.
fn resolve_backend(kind: ClipboardKind, lookup: impl Fn(&str) -> Option<PathBuf>) -> Option<ClipboardBackend> {
    let find = |name: &str| lookup(name).filter(|p| p.is_absolute());
    match kind {
        ClipboardKind::Wayland => Some(ClipboardBackend {
            kind,
            paste: find("wl-paste")?,
            copy: find("wl-copy")?,
            hasher: find("sha256sum"),
        }),
        ClipboardKind::X11 => {
            let xclip = find("xclip")?;
            Some(ClipboardBackend { kind, paste: xclip.clone(), copy: xclip, hasher: None })
        }
    }
}

impl ClipboardBackend {
    /// Detects the backend for this session, or `None` when no tool fits.
    pub fn detect() -> Option<ClipboardBackend> {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
        let has_wl = absolute_tool("wl-paste").is_some() && absolute_tool("wl-copy").is_some();
        let has_xclip = absolute_tool("xclip").is_some();
        detect_kind(wayland, x11, has_wl, has_xclip).and_then(Self::with_kind)
    }

    /// The backend for `kind`, or `None` when its tools are not on `PATH` as absolute paths.
    pub fn with_kind(kind: ClipboardKind) -> Option<ClipboardBackend> {
        resolve_backend(kind, absolute_tool)
    }

    pub fn kind(&self) -> ClipboardKind {
        self.kind
    }

    fn read_cmd(&self, mime: Option<&str>) -> Command {
        match self.kind {
            ClipboardKind::Wayland => {
                let mut c = Command::new(&self.paste);
                c.arg("--no-newline");
                if let Some(m) = mime {
                    c.arg("--type").arg(m);
                }
                c
            }
            ClipboardKind::X11 => {
                let mut c = Command::new(&self.paste);
                c.args(["-selection", "clipboard", "-o"]);
                if let Some(m) = mime {
                    c.arg("-t").arg(m);
                }
                c
            }
        }
    }

    fn list_cmd(&self) -> Command {
        match self.kind {
            ClipboardKind::Wayland => {
                let mut c = Command::new(&self.paste);
                c.arg("--list-types");
                c
            }
            ClipboardKind::X11 => {
                let mut c = Command::new(&self.paste);
                c.args(["-selection", "clipboard", "-o", "-t", "TARGETS"]);
                c
            }
        }
    }

    /// The offered MIME types / X11 targets (empty when the clipboard is empty).
    pub async fn list_types(&self) -> Result<String, ClipboardError> {
        let bytes = run_capture(self.list_cmd(), 64 * 1024).await?.unwrap_or_default();
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The clipboard text, `None` when it holds no text or a password-manager secret. Up to
    /// [`MAX_TEXT_BYTES`].
    pub async fn read_text(&self) -> Result<Option<String>, ClipboardError> {
        let types = self.list_types().await?;
        self.read_text_offered(&types).await
    }

    async fn read_text_offered(&self, types: &str) -> Result<Option<String>, ClipboardError> {
        if is_concealed(types) || !offers_text(types) {
            return Ok(None);
        }
        let exact = match self.kind {
            ClipboardKind::Wayland => "text/plain;charset=utf-8",
            ClipboardKind::X11 => "UTF8_STRING",
        };
        // Fall back to the tool's own text choice when the exact type is not offered.
        let mime = if types.lines().any(|t| t.trim() == exact) {
            Some(exact)
        } else if self.kind == ClipboardKind::Wayland {
            Some("text")
        } else {
            None
        };
        let Some(bytes) = run_capture(self.read_cmd(mime), MAX_TEXT_BYTES).await? else { return Ok(None) };
        String::from_utf8(bytes).map(Some).map_err(|_| ClipboardError::NotUtf8)
    }

    /// The clipboard image as `(mime, bytes)`, `None` when it holds none (or a password-manager
    /// secret). Up to [`MAX_IMAGE_BYTES`].
    pub async fn read_image(&self) -> Result<Option<(String, Vec<u8>)>, ClipboardError> {
        let types = self.list_types().await?;
        self.read_image_offered(&types).await
    }

    async fn read_image_offered(&self, types: &str) -> Result<Option<(String, Vec<u8>)>, ClipboardError> {
        if is_concealed(types) {
            return Ok(None);
        }
        let Some(mime) = pick_image_mime(types) else { return Ok(None) };
        let bytes = run_capture(self.read_cmd(Some(&mime)), MAX_IMAGE_BYTES).await?;
        Ok(bytes.filter(|b| !b.is_empty()).map(|b| (mime, b)))
    }

    /// Replaces the clipboard with text. Record `digest(text)` in the [`EchoGuard`] first.
    pub async fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(ClipboardError::TooLarge { limit: MAX_TEXT_BYTES });
        }
        let mime = match self.kind {
            ClipboardKind::Wayland => "text/plain;charset=utf-8",
            ClipboardKind::X11 => "UTF8_STRING",
        };
        self.write(mime, text.as_bytes()).await
    }

    /// Replaces the clipboard with an image. Record `digest(bytes)` in the [`EchoGuard`] first.
    pub async fn write_image(&self, mime: &str, bytes: &[u8]) -> Result<(), ClipboardError> {
        if bytes.len() > MAX_LOCAL_IMAGE_BYTES {
            return Err(ClipboardError::TooLarge { limit: MAX_LOCAL_IMAGE_BYTES });
        }
        self.write(mime, bytes).await
    }

    /// Replaces the clipboard with files (a list of their addresses, see [`uri_list`]) for a file manager to paste.
    pub async fn write_files(&self, uri_list: &str) -> Result<(), ClipboardError> {
        self.write(URI_LIST, uri_list.as_bytes()).await
    }

    async fn write(&self, mime: &str, bytes: &[u8]) -> Result<(), ClipboardError> {
        if !valid_mime(mime) && !(self.kind == ClipboardKind::X11 && mime == "UTF8_STRING") {
            return Err(ClipboardError::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid MIME type")));
        }
        let mut cmd = match self.kind {
            ClipboardKind::Wayland => {
                let mut c = Command::new(&self.copy);
                c.arg("--type").arg(mime);
                c
            }
            ClipboardKind::X11 => {
                let mut c = Command::new(&self.copy);
                c.args(["-selection", "clipboard", "-i", "-t", mime]);
                c
            }
        };
        // Both tools fork a selection owner that outlives the call: its stdout/stderr must not
        // be pipes we wait on, or `wait` would hang until the selection changes.
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(bytes).await?;
            stdin.shutdown().await?;
        }
        let status = tokio::time::timeout(READ_TIMEOUT, child.wait())
            .await
            .map_err(|_| ClipboardError::Timeout)??;
        if status.success() {
            Ok(())
        } else {
            Err(ClipboardError::Helper(status.code().unwrap_or(-1)))
        }
    }

    /// Starts watching for clipboard changes. Each change arrives as a digest; drop the
    /// [`ClipboardWatch`] to stop (the helper process is killed).
    pub fn watch(&self) -> Result<ClipboardWatch, ClipboardError> {
        let (tx, rx) = mpsc::channel(16);
        let task = match self.kind {
            ClipboardKind::Wayland => {
                let hasher = self.hasher.as_ref().ok_or(ClipboardError::Unavailable)?;
                let mut cmd = Command::new(&self.paste);
                // wl-paste pipes each new selection to `sha256sum` (by absolute path); only the
                // digest reaches us.
                cmd.args(["--no-newline", "--watch"])
                    .arg(hasher)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                let mut child = cmd.spawn()?;
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| ClipboardError::Io(std::io::Error::other("no stdout pipe")))?;
                tokio::spawn(async move {
                    let _child = child; // killed when the task ends
                    let mut lines = BufReader::new(stdout).lines();
                    let empty = digest(b"");
                    while let Ok(Some(line)) = lines.next_line().await {
                        let Some(d) = parse_sha256sum_line(&line) else { continue };
                        if d == empty {
                            continue;
                        }
                        if tx.send(ClipboardChange { digest: d, at: Instant::now() }).await.is_err() {
                            break;
                        }
                    }
                })
            }
            ClipboardKind::X11 => {
                let backend = self.clone();
                tokio::spawn(async move {
                    let mut last: Option<ClipDigest> = None;
                    let mut first = true;
                    loop {
                        let current = backend.current_digest().await;
                        if let Some(d) = current {
                            // The first sample is the baseline, not a change.
                            if !first
                                && last != Some(d)
                                && tx.send(ClipboardChange { digest: d, at: Instant::now() }).await.is_err()
                            {
                                break;
                            }
                            last = Some(d);
                        }
                        first = false;
                        if tx.is_closed() {
                            break;
                        }
                        tokio::time::sleep(X11_POLL).await;
                    }
                })
            }
        };
        Ok(ClipboardWatch { rx, task })
    }

    /// Digest of what is on the clipboard now (image preferred, else text), content dropped
    /// right after hashing. `None` when empty, concealed or unreadable.
    pub async fn current_digest(&self) -> Option<ClipDigest> {
        let types = self.list_types().await.ok()?;
        if let Ok(Some((_, bytes))) = self.read_image_offered(&types).await {
            return Some(digest(&bytes));
        }
        match self.read_text_offered(&types).await {
            Ok(Some(text)) if !text.is_empty() => Some(digest(text.as_bytes())),
            _ => None,
        }
    }
}

/// A running watcher. Receive with [`recv`](Self::recv); dropping it stops the watcher.
pub struct ClipboardWatch {
    rx: mpsc::Receiver<ClipboardChange>,
    task: JoinHandle<()>,
}

impl ClipboardWatch {
    /// The next change, or `None` when the watcher stopped (helper exited).
    pub async fn recv(&mut self) -> Option<ClipboardChange> {
        self.rx.recv().await
    }
}

impl Drop for ClipboardWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Runs a helper and returns its stdout, at most `limit` bytes. `Ok(None)` when the helper
/// reports "nothing there" (non-zero exit), [`ClipboardError::TooLarge`] beyond the limit.
async fn run_capture(mut cmd: Command, limit: usize) -> Result<Option<Vec<u8>>, ClipboardError> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ClipboardError::Unavailable
        } else {
            ClipboardError::Io(e)
        }
    })?;
    let mut stdout = child.stdout.take().ok_or_else(|| ClipboardError::Io(std::io::Error::other("no stdout pipe")))?;
    let read = async {
        let mut buf = Vec::new();
        let mut limited = (&mut stdout).take(limit as u64 + 1);
        limited.read_to_end(&mut buf).await?;
        Ok::<_, std::io::Error>(buf)
    };
    let buf = tokio::time::timeout(READ_TIMEOUT, read).await.map_err(|_| ClipboardError::Timeout)??;
    if buf.len() > limit {
        let _ = child.start_kill();
        return Err(ClipboardError::TooLarge { limit });
    }
    let status = tokio::time::timeout(READ_TIMEOUT, child.wait()).await.map_err(|_| ClipboardError::Timeout)??;
    if status.success() {
        Ok(Some(buf))
    } else {
        Ok(None)
    }
}

/// How long the same content counts as a repeat. A few seconds only: over plain Wi-Fi this computer never hears that
/// the phone's clipboard has changed since, so the same text copied again later is one the user wants there.
const REPEAT: Duration = Duration::from_secs(5);

/// Recognises clipboard changes that Conduit itself made (phone -> desktop writes), so
/// Auto-Sync does not bounce them back, and drops repeats of what was last sent.
///
/// Record a write's digest *before* writing; any change with that digest within [`ECHO_TTL`] is
/// an echo. Expired entries are pruned on every call; at most 16 are kept.
#[derive(Debug, Default)]
pub struct EchoGuard {
    recent: VecDeque<(ClipDigest, Instant)>,
    /// What went over last, in either direction.
    last: Option<(ClipDigest, Instant)>,
}

impl EchoGuard {
    const CAPACITY: usize = 16;

    pub fn new() -> EchoGuard {
        EchoGuard::default()
    }

    /// We are about to write `digest` to the desktop clipboard.
    pub fn record_write(&mut self, digest: ClipDigest) {
        self.record_write_at(digest, Instant::now());
    }

    pub fn record_write_at(&mut self, digest: ClipDigest, now: Instant) {
        self.prune(now);
        self.recent.retain(|(d, _)| *d != digest);
        if self.recent.len() == Self::CAPACITY {
            self.recent.pop_front();
        }
        self.recent.push_back((digest, now));
        self.last = Some((digest, now));
    }

    /// `digest` is one of our own writes from the last [`ECHO_TTL`].
    pub fn is_echo(&mut self, digest: &ClipDigest) -> bool {
        self.is_echo_at(digest, Instant::now())
    }

    pub fn is_echo_at(&mut self, digest: &ClipDigest, now: Instant) -> bool {
        self.prune(now);
        self.recent.iter().any(|(d, _)| d == digest)
    }

    /// A send to the phone succeeded.
    pub fn record_sent(&mut self, digest: ClipDigest) {
        self.record_sent_at(digest, Instant::now());
    }

    pub fn record_sent_at(&mut self, digest: ClipDigest, now: Instant) {
        self.last = Some((digest, now));
    }

    /// Auto-Sync decision (`ClipboardSync.shouldSend`): connected, not an echo, not a repeat.
    pub fn should_send(&mut self, digest: &ClipDigest, connected: bool) -> bool {
        self.should_send_at(digest, connected, Instant::now())
    }

    pub fn should_send_at(&mut self, digest: &ClipDigest, connected: bool, now: Instant) -> bool {
        let is_repeat = self.last.is_some_and(|(d, at)| d == *digest && now.saturating_duration_since(at) < REPEAT);
        connected && !self.is_echo_at(digest, now) && !is_repeat
    }

    /// Forget everything (disconnect, unpair).
    pub fn reset(&mut self) {
        self.recent.clear();
        self.last = None;
    }

    fn prune(&mut self, now: Instant) {
        self.recent.retain(|(_, at)| now.saturating_duration_since(*at) < ECHO_TTL);
    }
}

/// Whether the Auto-Sync watcher should run at all (`ClipboardSync.pollerShouldRun`).
pub fn watcher_should_run(autosync_enabled: bool, connected: bool) -> bool {
    autosync_enabled && connected
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn copied_files_are_a_list_of_addresses() {
        let list = uri_list(&["/home/u/Down loads/a%b#.txt".into(), "relative.txt".into(), "/x/é".into()]);
        assert_eq!(list, "file:///home/u/Down%20loads/a%25b%23.txt\r\nfile:///x/%C3%A9\r\n");
        assert_eq!(uri_list(&[]), "");
        assert!(valid_mime(URI_LIST) && !offers_text(URI_LIST));
    }

    #[test]
    fn sha256sum_line_parsing() {
        let d = digest(b"abc");
        let hex: String = d.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(parse_sha256sum_line(&format!("{hex}  -")), Some(d));
        assert_eq!(parse_sha256sum_line("xyz  -"), None);
        assert_eq!(parse_sha256sum_line(""), None);
        assert_eq!(parse_sha256sum_line(&"g".repeat(64)), None);
    }

    #[test]
    fn backend_detection() {
        assert_eq!(detect_kind(true, true, true, true), Some(ClipboardKind::Wayland));
        assert_eq!(detect_kind(true, true, false, true), Some(ClipboardKind::X11));
        assert_eq!(detect_kind(false, true, true, true), Some(ClipboardKind::X11));
        assert_eq!(detect_kind(true, false, false, true), None);
        assert_eq!(detect_kind(false, false, true, true), None);
    }

    #[test]
    fn tools_resolve_to_absolute_paths_only() {
        let abs = |n: &str| Some(PathBuf::from(format!("/usr/bin/{n}")));
        let w = resolve_backend(ClipboardKind::Wayland, abs).expect("wayland");
        assert_eq!(w.paste, Path::new("/usr/bin/wl-paste"));
        assert_eq!(w.copy, Path::new("/usr/bin/wl-copy"));
        assert_eq!(w.hasher.as_deref(), Some(Path::new("/usr/bin/sha256sum")));
        let x = resolve_backend(ClipboardKind::X11, abs).expect("x11");
        assert_eq!(x.paste, Path::new("/usr/bin/xclip"));
        assert_eq!(x.copy, x.paste);

        let rel = |n: &str| Some(PathBuf::from(format!("bin/{n}")));
        assert!(resolve_backend(ClipboardKind::Wayland, rel).is_none());
        assert!(resolve_backend(ClipboardKind::X11, rel).is_none());
        // A relative sha256sum only disables watching.
        let mixed = |n: &str| Some(PathBuf::from(if n == "sha256sum" { "sha256sum".into() } else { format!("/usr/bin/{n}") }));
        let m = resolve_backend(ClipboardKind::Wayland, mixed).expect("wayland");
        assert!(m.hasher.is_none());
        assert!(resolve_backend(ClipboardKind::Wayland, |_| None).is_none());
    }

    #[test]
    fn mime_picking() {
        assert_eq!(pick_image_mime("text/plain\nimage/jpeg\nimage/png\n").as_deref(), Some("image/png"));
        assert_eq!(pick_image_mime("TARGETS\nimage/jpeg").as_deref(), Some("image/jpeg"));
        assert_eq!(pick_image_mime("text/plain\nUTF8_STRING"), None);
        assert!(offers_text("TARGETS\nUTF8_STRING\n"));
        assert!(offers_text("text/plain;charset=utf-8"));
        assert!(!offers_text("image/png"));
        assert!(valid_mime("image/png") && valid_mime("image/svg+xml"));
        assert!(valid_mime("text/plain;charset=utf-8"));
        assert!(!valid_mime("image") && !valid_mime("image/png; rm -rf") && !valid_mime("/png"));
        assert!(!valid_mime("text/plain;charset") && !valid_mime("a/b c"));
        assert!(is_concealed("text/plain\nx-kde-passwordManagerHint\n"));
        assert!(!is_concealed("text/plain"));
    }

    #[test]
    fn echo_guard_ttl() {
        let mut g = EchoGuard::new();
        let t0 = Instant::now();
        let a = digest(b"from phone");
        let b = digest(b"typed on desktop");
        g.record_write_at(a, t0);
        assert!(g.is_echo_at(&a, t0 + Duration::from_secs(1)));
        assert!(!g.is_echo_at(&b, t0 + Duration::from_secs(1)));
        assert!(!g.is_echo_at(&a, t0 + ECHO_TTL));
    }

    #[test]
    fn should_send_rules() {
        let mut g = EchoGuard::new();
        let t0 = Instant::now();
        let a = digest(b"a");
        let b = digest(b"b");
        assert!(!g.should_send_at(&a, false, t0));
        assert!(g.should_send_at(&a, true, t0));
        g.record_sent(a);
        g.record_sent_at(a, t0);
        // A clipboard manager writes it again.
        assert!(!g.should_send_at(&a, true, t0 + Duration::from_secs(1)));
        // The user copies it again: the phone's clipboard may hold something else by now.
        assert!(g.should_send_at(&a, true, t0 + REPEAT));
        g.record_write_at(b, t0);
        assert!(!g.should_send_at(&b, true, t0 + Duration::from_secs(2)));
        assert!(g.should_send_at(&a, true, t0 + Duration::from_secs(2)));
        assert!(g.should_send_at(&b, true, t0 + REPEAT.max(ECHO_TTL)));
        g.reset();
        assert!(g.should_send_at(&b, true, t0));
    }

    #[test]
    fn echo_guard_capacity() {
        let mut g = EchoGuard::new();
        let t0 = Instant::now();
        for i in 0..40u8 {
            g.record_write_at(digest(&[i]), t0);
        }
        assert_eq!(g.recent.len(), EchoGuard::CAPACITY);
        assert!(g.is_echo_at(&digest(&[39]), t0));
        assert!(!g.is_echo_at(&digest(&[0]), t0));
    }

    #[test]
    fn watcher_gate() {
        assert!(watcher_should_run(true, true));
        assert!(!watcher_should_run(true, false));
        assert!(!watcher_should_run(false, true));
    }
}
