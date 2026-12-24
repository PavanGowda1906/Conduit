//! Hyprland IPC client: window queries, dispatches and the event stream, spoken directly over
//! Hyprland's two Unix sockets (no `hyprctl` process).
//!
//! - `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`: one request per
//!   connection (`j/clients`, `j/monitors`, `dispatch ...`, `[[BATCH]]...`), reply then EOF.
//! - `.socket2.sock`: newline-separated `EVENT>>DATA` lines for as long as the connection lives.
//!
//! Hyprland since 0.40 keeps the sockets under `$XDG_RUNTIME_DIR`; older builds used
//! `/tmp/hypr/<signature>`, which [`Hyprland::detect`] also tries.
//!
//! Privacy (CLAUDE.md rule 1): a window title is kept only when it starts with
//! [`CONDUIT_TITLE_PREFIX`]; every other title is dropped while parsing, so no `Debug`, log or
//! error path can carry it. The `activewindow` event (class + title) is ignored for the same
//! reason; `activewindowv2` (address only) is used instead. Errors carry lengths, line/column
//! numbers and Hyprland's own short error replies, never JSON content.
//!
//! Hyprland sends no event when a floating window is dragged or resized: callers that need
//! geometry poll [`Hyprland::clients`] (a few Hz while PC Mode tiling is active is plenty) and
//! use the events only as hints to poll sooner.

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Every Conduit scrcpy window title starts with this (`conduit_scrcpy::config::window_title`).
pub const CONDUIT_TITLE_PREFIX: &str = "Conduit · ";
/// The Wayland app id / X11 class scrcpy windows report.
pub const SCRCPY_CLASS: &str = "scrcpy";

/// Reply size cap for one request (a `j/clients` with hundreds of windows is well under 1 MiB).
const MAX_REPLY_BYTES: u64 = 8 * 1024 * 1024;
/// Line cap on the event socket; longer lines are skipped.
const MAX_EVENT_LINE_BYTES: u64 = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// Hyprland's own cap on a batch is generous; this keeps one batch per layout small.
pub const MAX_BATCH: usize = 64;

/// Why Hyprland IPC is not usable here. Reported to the UI as is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// `HYPRLAND_INSTANCE_SIGNATURE` is not set: not a Hyprland session.
    NotHyprland,
    /// The signature contains path separators or other characters Hyprland never produces.
    BadSignature,
    /// `XDG_RUNTIME_DIR` is not set and the legacy `/tmp/hypr` path does not exist.
    NoRuntimeDir,
    /// The socket file is missing (Hyprland exited, or a different instance).
    SocketMissing(PathBuf),
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unavailable::NotHyprland => write!(f, "not a Hyprland session"),
            Unavailable::BadSignature => write!(f, "HYPRLAND_INSTANCE_SIGNATURE is malformed"),
            Unavailable::NoRuntimeDir => write!(f, "XDG_RUNTIME_DIR is not set"),
            Unavailable::SocketMissing(p) => write!(f, "Hyprland socket missing: {}", p.display()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HyprError {
    #[error("Hyprland IPC unavailable: {0}")]
    Unavailable(Unavailable),
    #[error("Hyprland IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Hyprland did not answer within {0:?}")]
    Timeout(Duration),
    #[error("Hyprland reply exceeded {0} bytes")]
    ReplyTooLarge(u64),
    /// JSON that did not match the expected shape (position only; never content).
    #[error("unexpected Hyprland JSON at line {line} column {column}")]
    BadJson { line: usize, column: usize },
    #[error("invalid Hyprland window address")]
    BadAddress,
    #[error("batch of {0} commands is empty or over the cap")]
    BadBatch(usize),
    /// Hyprland refused a dispatch; its (short, title-free) error text, capped.
    #[error("Hyprland refused the command: {0}")]
    Rejected(String),
}

impl From<serde_json::Error> for HyprError {
    fn from(e: serde_json::Error) -> HyprError {
        HyprError::BadJson {
            line: e.line(),
            column: e.column(),
        }
    }
}

/// A Hyprland window address, normalised to lower-case `0x<hex>` (JSON form). Event lines omit
/// the `0x`; [`WindowAddress::parse`] accepts both.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowAddress(String);

impl WindowAddress {
    pub fn parse(s: &str) -> Option<WindowAddress> {
        let hex = s.strip_prefix("0x").unwrap_or(s);
        if hex.is_empty() || hex.len() > 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(WindowAddress(format!("0x{}", hex.to_ascii_lowercase())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WindowAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Window geometry in Hyprland's global layout coordinates (logical px).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// One `j/clients` entry. `conduit_title` is `Some` only for titles starting with
/// [`CONDUIT_TITLE_PREFIX`]; other titles are never stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HyprWindow {
    pub address: WindowAddress,
    pub geometry: Geometry,
    pub class: String,
    pub initial_class: String,
    pub conduit_title: Option<String>,
    pub pid: i64,
    pub workspace_id: i64,
    pub monitor: i64,
    pub floating: bool,
    pub mapped: bool,
    pub hidden: bool,
    /// Any fullscreen state (Hyprland reports 0..=3; older builds a bool).
    pub fullscreen: bool,
    /// 0 is the focused window.
    pub focus_history_id: i64,
}

impl HyprWindow {
    /// A Conduit scrcpy window: Conduit title prefix and either the scrcpy class or a pid
    /// Conduit spawned (the title alone could be any app, for example a browser tab).
    pub fn is_conduit(&self, known_pids: &[u32]) -> bool {
        let class_ok = self.class.eq_ignore_ascii_case(SCRCPY_CLASS)
            || self.initial_class.eq_ignore_ascii_case(SCRCPY_CLASS);
        let pid_ok = u32::try_from(self.pid).is_ok_and(|p| known_pids.contains(&p));
        self.conduit_title.is_some() && (class_ok || pid_ok)
    }
}

fn conduit_title(title: &str) -> Option<String> {
    title
        .starts_with(CONDUIT_TITLE_PREFIX)
        .then(|| title.to_string())
}

#[derive(Deserialize)]
struct RawWorkspace {
    #[serde(default)]
    id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawClient {
    address: String,
    #[serde(default = "yes")]
    mapped: bool,
    #[serde(default)]
    hidden: bool,
    at: [i32; 2],
    size: [i32; 2],
    #[serde(default)]
    workspace: Option<RawWorkspace>,
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    monitor: i64,
    #[serde(default)]
    class: String,
    #[serde(default)]
    initial_class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    pid: i64,
    #[serde(default)]
    fullscreen: serde_json::Value,
    #[serde(default, rename = "focusHistoryID")]
    focus_history_id: i64,
}

fn yes() -> bool {
    true
}

/// Parses a `j/clients` reply. Entries with an unparseable address are skipped.
pub fn parse_clients(json: &[u8]) -> Result<Vec<HyprWindow>, HyprError> {
    let raw: Vec<RawClient> = serde_json::from_slice(json)?;
    Ok(raw
        .into_iter()
        .filter_map(|c| {
            let address = WindowAddress::parse(&c.address)?;
            let fullscreen = match &c.fullscreen {
                serde_json::Value::Bool(b) => *b,
                serde_json::Value::Number(n) => n.as_i64().is_some_and(|v| v != 0),
                _ => false,
            };
            Some(HyprWindow {
                address,
                geometry: Geometry {
                    x: c.at[0],
                    y: c.at[1],
                    width: c.size[0],
                    height: c.size[1],
                },
                conduit_title: conduit_title(&c.title),
                class: c.class,
                initial_class: c.initial_class,
                pid: c.pid,
                workspace_id: c.workspace.map_or(0, |w| w.id),
                monitor: c.monitor,
                floating: c.floating,
                mapped: c.mapped,
                hidden: c.hidden,
                fullscreen,
                focus_history_id: c.focus_history_id,
            })
        })
        .collect())
}

/// One `j/monitors` entry. `width`/`height` are physical pixels; [`HyprMonitor::usable_area`]
/// gives the logical area windows can be placed in.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprMonitor {
    pub id: i64,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default = "one")]
    pub scale: f64,
    /// 0..=7; odd values rotate by 90 or 270 degrees.
    #[serde(default)]
    pub transform: i32,
    /// Space bars reserve: left, top, right, bottom (logical px).
    #[serde(default)]
    pub reserved: [i32; 4],
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub disabled: bool,
}

fn one() -> f64 {
    1.0
}

impl HyprMonitor {
    /// The monitor's logical area minus bar reservations, in global layout coordinates.
    pub fn usable_area(&self) -> Geometry {
        let scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        let (pw, ph) = if self.transform % 2 == 1 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        };
        let lw = (f64::from(pw) / scale).round() as i32;
        let lh = (f64::from(ph) / scale).round() as i32;
        let [l, t, r, b] = self.reserved;
        Geometry {
            x: self.x + l,
            y: self.y + t,
            width: (lw - l - r).max(1),
            height: (lh - t - b).max(1),
        }
    }
}

/// Parses a `j/monitors` reply.
pub fn parse_monitors(json: &[u8]) -> Result<Vec<HyprMonitor>, HyprError> {
    Ok(serde_json::from_slice(json)?)
}

/// `j/version` essentials, used as the liveness probe.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct HyprVersion {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tag: String,
}

/// Parses a `j/activewindow` reply: `{}` when nothing is focused.
pub fn parse_active_window(json: &[u8]) -> Result<Option<WindowAddress>, HyprError> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        address: Option<String>,
    }
    let raw: Raw = serde_json::from_slice(json)?;
    Ok(raw.address.as_deref().and_then(WindowAddress::parse))
}

/// How this Hyprland parses `dispatch`. Hyprland's Lua config (0.57 on the reference machine)
/// evaluates the argument as `hl.dispatch(<arg>)`; older builds take `<dispatcher> <args>`.
/// [`Hyprland::connect`] probes with a no-op, so no version table is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchSyntax {
    /// `movewindowpixel exact X Y,address:0x..` (hyprlang config era).
    Legacy,
    /// `hl.dsp.window.move({ x = X, y = Y, window = "address:0x.." })`.
    Lua,
}

/// A window dispatch. Every field is validated or numeric, so the formatted command cannot
/// smuggle a second command (`;`), a Lua expression or another argument.
///
/// Hyprland answers `ok` even when the address no longer exists (verified on 0.57.2), so a
/// successful dispatch does not prove the window moved: poll [`Hyprland::clients`] to check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dispatch {
    Focus(WindowAddress),
    SetFloating(WindowAddress),
    SetTiled(WindowAddress),
    /// Absolute position, global layout coordinates.
    MoveTo {
        window: WindowAddress,
        x: i32,
        y: i32,
    },
    /// Absolute size, logical px (at least 1).
    ResizeTo {
        window: WindowAddress,
        width: i32,
        height: i32,
    },
    Close(WindowAddress),
}

impl Dispatch {
    /// The text sent after `dispatch ` (without the prefix).
    pub fn format(&self, syntax: DispatchSyntax) -> String {
        match syntax {
            DispatchSyntax::Legacy => self.format_legacy(),
            DispatchSyntax::Lua => self.format_lua(),
        }
    }

    fn format_legacy(&self) -> String {
        match self {
            Dispatch::Focus(w) => format!("focuswindow address:{w}"),
            Dispatch::SetFloating(w) => format!("setfloating address:{w}"),
            Dispatch::SetTiled(w) => format!("settiled address:{w}"),
            Dispatch::MoveTo { window, x, y } => {
                format!("movewindowpixel exact {x} {y},address:{window}")
            }
            Dispatch::ResizeTo {
                window,
                width,
                height,
            } => format!(
                "resizewindowpixel exact {} {},address:{window}",
                (*width).max(1),
                (*height).max(1)
            ),
            Dispatch::Close(w) => format!("closewindow address:{w}"),
        }
    }

    fn format_lua(&self) -> String {
        match self {
            Dispatch::Focus(w) => format!("hl.dsp.focus({{ window = \"address:{w}\" }})"),
            Dispatch::SetFloating(w) => {
                format!("hl.dsp.window.float({{ action = \"on\", window = \"address:{w}\" }})")
            }
            Dispatch::SetTiled(w) => {
                format!("hl.dsp.window.float({{ action = \"off\", window = \"address:{w}\" }})")
            }
            Dispatch::MoveTo { window, x, y } => {
                format!("hl.dsp.window.move({{ x = {x}, y = {y}, window = \"address:{window}\" }})")
            }
            Dispatch::ResizeTo {
                window,
                width,
                height,
            } => format!(
                "hl.dsp.window.resize({{ x = {}, y = {}, window = \"address:{window}\" }})",
                (*width).max(1),
                (*height).max(1)
            ),
            Dispatch::Close(w) => format!("hl.dsp.window.close({{ window = \"address:{w}\" }})"),
        }
    }

    /// The full request for one dispatch.
    pub fn request(&self, syntax: DispatchSyntax) -> String {
        format!("dispatch {}", self.format(syntax))
    }

    /// Float, resize and move `window` to `geometry` (the usual PC Mode placement).
    pub fn place(
        window: &WindowAddress,
        geometry: Geometry,
        ensure_floating: bool,
    ) -> Vec<Dispatch> {
        let mut out = Vec::with_capacity(3);
        if ensure_floating {
            out.push(Dispatch::SetFloating(window.clone()));
        }
        out.push(Dispatch::ResizeTo {
            window: window.clone(),
            width: geometry.width,
            height: geometry.height,
        });
        out.push(Dispatch::MoveTo {
            window: window.clone(),
            x: geometry.x,
            y: geometry.y,
        });
        out
    }
}

/// The request [`Hyprland::connect`] uses to tell the syntaxes apart: `ok` only under Lua; a
/// legacy build answers "Invalid dispatcher" and does nothing.
pub const LUA_PROBE: &str = "dispatch hl.dsp.no_op()";

/// `[[BATCH]]dispatch a;dispatch b`. `None` when empty or over [`MAX_BATCH`].
pub fn batch_request(dispatches: &[Dispatch], syntax: DispatchSyntax) -> Option<String> {
    if dispatches.is_empty() || dispatches.len() > MAX_BATCH {
        return None;
    }
    let body: Vec<String> = dispatches.iter().map(|d| d.request(syntax)).collect();
    Some(format!("[[BATCH]]{}", body.join(";")))
}

/// Checks a dispatch (or batch) reply: every non-empty part must be `ok`.
pub fn check_dispatch_reply(reply: &[u8], expected: usize) -> Result<(), HyprError> {
    let text = String::from_utf8_lossy(reply);
    let parts: Vec<&str> = text
        .split("\n\n")
        .flat_map(|p| p.lines())
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let all_ok = parts.iter().all(|p| *p == "ok");
    if all_ok && parts.len() == expected {
        return Ok(());
    }
    let first_error = parts
        .iter()
        .find(|p| **p != "ok")
        .copied()
        .unwrap_or("unexpected reply count");
    Err(HyprError::Rejected(first_error.chars().take(120).collect()))
}

/// A parsed `.socket2.sock` event. Titles appear only when they carry the Conduit prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HyprEvent {
    /// `openwindow>>ADDR,WORKSPACE,CLASS,TITLE`.
    OpenWindow {
        address: WindowAddress,
        workspace: String,
        class: String,
        conduit_title: Option<String>,
    },
    /// `closewindow>>ADDR`.
    CloseWindow { address: WindowAddress },
    /// `movewindowv2>>ADDR,WORKSPACEID,WORKSPACENAME` (moved to another workspace; Hyprland
    /// sends no event for a drag within a workspace). The v1 `movewindow` duplicate is folded
    /// into [`HyprEvent::Other`].
    MoveWindow {
        address: WindowAddress,
        workspace_id: i64,
        workspace: String,
    },
    /// `activewindowv2>>ADDR` (`None` when focus left every window).
    ActiveWindow { address: Option<WindowAddress> },
    /// `changefloatingmode>>ADDR,0|1`.
    FloatingChanged {
        address: WindowAddress,
        floating: bool,
    },
    /// `windowtitlev2>>ADDR,TITLE`.
    WindowTitle {
        address: WindowAddress,
        conduit_title: Option<String>,
    },
    /// `custom>>DATA` from the `event` dispatcher, kept only when DATA starts with
    /// [`CONDUIT_EVENT_PREFIX`] (Conduit's own key bindings); any other custom event is
    /// [`HyprEvent::Other`] and its data is dropped.
    Custom { data: String },
    /// Any other event: the name only; its data is dropped unread.
    Other { name: String },
}

/// Parses one event line (without the trailing newline). `None` for malformed lines.
pub fn parse_event(line: &str) -> Option<HyprEvent> {
    let (name, data) = line.split_once(">>")?;
    let event = match name {
        "openwindow" => {
            let mut it = data.splitn(4, ',');
            let address = WindowAddress::parse(it.next()?)?;
            let workspace = it.next()?.to_string();
            let class = it.next()?.to_string();
            let title = it.next().unwrap_or("");
            HyprEvent::OpenWindow {
                address,
                workspace,
                class,
                conduit_title: conduit_title(title),
            }
        }
        "closewindow" => HyprEvent::CloseWindow {
            address: WindowAddress::parse(data)?,
        },
        "movewindowv2" => {
            let mut it = data.splitn(3, ',');
            let address = WindowAddress::parse(it.next()?)?;
            let workspace_id = it.next()?.parse().ok()?;
            let workspace = it.next().unwrap_or("").to_string();
            HyprEvent::MoveWindow {
                address,
                workspace_id,
                workspace,
            }
        }
        "activewindowv2" => {
            let d = data.trim_matches(',');
            HyprEvent::ActiveWindow {
                address: if d.is_empty() {
                    None
                } else {
                    Some(WindowAddress::parse(d)?)
                },
            }
        }
        "changefloatingmode" => {
            let (a, f) = data.split_once(',')?;
            HyprEvent::FloatingChanged {
                address: WindowAddress::parse(a)?,
                floating: match f {
                    "1" => true,
                    "0" => false,
                    _ => return None,
                },
            }
        }
        "windowtitlev2" => {
            let (a, title) = data.split_once(',')?;
            HyprEvent::WindowTitle {
                address: WindowAddress::parse(a)?,
                conduit_title: conduit_title(title),
            }
        }
        "custom" if data.starts_with(CONDUIT_EVENT_PREFIX) && data.len() <= 64 => {
            HyprEvent::Custom {
                data: data.to_string(),
            }
        }
        _ => {
            if name.is_empty() || name.len() > 64 {
                return None;
            }
            HyprEvent::Other {
                name: name.to_string(),
            }
        }
    };
    Some(event)
}

/// The paths of both sockets for a runtime dir and signature. Pure; no filesystem access.
pub fn socket_paths(
    runtime_dir: Option<&OsStr>,
    signature: Option<&OsStr>,
) -> Result<(PathBuf, PathBuf), Unavailable> {
    let sig = signature
        .and_then(OsStr::to_str)
        .filter(|s| !s.is_empty())
        .ok_or(Unavailable::NotHyprland)?;
    if sig.len() > 255
        || sig == "."
        || sig == ".."
        || !sig
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return Err(Unavailable::BadSignature);
    }
    let base = runtime_dir
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join("hypr"))
        .ok_or(Unavailable::NoRuntimeDir)?
        .join(sig);
    Ok((base.join(".socket.sock"), base.join(".socket2.sock")))
}

/// A Hyprland instance reachable over IPC.
#[derive(Clone, Debug)]
pub struct Hyprland {
    request_socket: PathBuf,
    event_socket: PathBuf,
    syntax: DispatchSyntax,
}

impl Hyprland {
    /// [`Hyprland::detect`], then a liveness check (`j/version`) and the dispatch syntax probe
    /// ([`LUA_PROBE`]). This is the entry point for the UI.
    pub async fn connect() -> Result<Hyprland, HyprError> {
        let mut h = Hyprland::detect().map_err(HyprError::Unavailable)?;
        h.version().await?;
        h.probe_syntax().await?;
        Ok(h)
    }

    /// Finds the running instance from the environment. Checks only that the socket files
    /// exist and assumes [`DispatchSyntax::Lua`]; prefer [`Hyprland::connect`].
    pub fn detect() -> Result<Hyprland, Unavailable> {
        let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE");
        let runtime = std::env::var_os("XDG_RUNTIME_DIR");
        let primary = socket_paths(runtime.as_deref(), sig.as_deref());
        let candidates = match primary {
            Ok(p) => vec![p],
            Err(Unavailable::NoRuntimeDir) => vec![],
            Err(e) => return Err(e),
        };
        // Hyprland before 0.40 used /tmp/hypr/<signature>.
        let legacy = socket_paths(Some(OsStr::new("/tmp")), sig.as_deref()).ok();
        let had_primary = !candidates.is_empty();
        for (req, ev) in candidates.into_iter().chain(legacy) {
            if req.exists() {
                return Ok(Hyprland {
                    request_socket: req,
                    event_socket: ev,
                    syntax: DispatchSyntax::Lua,
                });
            }
        }
        if !had_primary {
            return Err(Unavailable::NoRuntimeDir);
        }
        let missing = socket_paths(runtime.as_deref(), sig.as_deref())
            .map(|p| p.0)
            .unwrap_or_default();
        Err(Unavailable::SocketMissing(missing))
    }

    /// Explicit socket paths (tests, or a non-default instance).
    pub fn with_sockets(
        request_socket: PathBuf,
        event_socket: PathBuf,
        syntax: DispatchSyntax,
    ) -> Hyprland {
        Hyprland {
            request_socket,
            event_socket,
            syntax,
        }
    }

    pub fn syntax(&self) -> DispatchSyntax {
        self.syntax
    }

    /// Sends the harmless [`LUA_PROBE`] no-op and records which dispatch syntax applies.
    pub async fn probe_syntax(&mut self) -> Result<DispatchSyntax, HyprError> {
        let reply = self.request(LUA_PROBE).await?;
        self.syntax = if check_dispatch_reply(&reply, 1).is_ok() {
            DispatchSyntax::Lua
        } else {
            DispatchSyntax::Legacy
        };
        Ok(self.syntax)
    }

    /// Sends one raw request and returns the whole reply.
    pub async fn request(&self, command: &str) -> Result<Vec<u8>, HyprError> {
        let work = async {
            let mut stream = UnixStream::connect(&self.request_socket).await?;
            stream.write_all(command.as_bytes()).await?;
            let mut reply = Vec::new();
            (&mut stream)
                .take(MAX_REPLY_BYTES + 1)
                .read_to_end(&mut reply)
                .await?;
            if reply.len() as u64 > MAX_REPLY_BYTES {
                return Err(HyprError::ReplyTooLarge(MAX_REPLY_BYTES));
            }
            Ok(reply)
        };
        tokio::time::timeout(REQUEST_TIMEOUT, work)
            .await
            .map_err(|_| HyprError::Timeout(REQUEST_TIMEOUT))?
    }

    pub async fn version(&self) -> Result<HyprVersion, HyprError> {
        Ok(serde_json::from_slice(&self.request("j/version").await?)?)
    }

    pub async fn clients(&self) -> Result<Vec<HyprWindow>, HyprError> {
        parse_clients(&self.request("j/clients").await?)
    }

    /// Mapped Conduit scrcpy windows (see [`HyprWindow::is_conduit`]).
    pub async fn conduit_windows(&self, known_pids: &[u32]) -> Result<Vec<HyprWindow>, HyprError> {
        Ok(self
            .clients()
            .await?
            .into_iter()
            .filter(|w| w.mapped && w.is_conduit(known_pids))
            .collect())
    }

    pub async fn monitors(&self) -> Result<Vec<HyprMonitor>, HyprError> {
        parse_monitors(&self.request("j/monitors").await?)
    }

    pub async fn active_window(&self) -> Result<Option<WindowAddress>, HyprError> {
        parse_active_window(&self.request("j/activewindow").await?)
    }

    pub async fn dispatch(&self, dispatch: &Dispatch) -> Result<(), HyprError> {
        let reply = self.request(&dispatch.request(self.syntax)).await?;
        check_dispatch_reply(&reply, 1)
    }

    /// Several dispatches in one round trip (applied in order by Hyprland).
    pub async fn dispatch_batch(&self, dispatches: &[Dispatch]) -> Result<(), HyprError> {
        let req =
            batch_request(dispatches, self.syntax).ok_or(HyprError::BadBatch(dispatches.len()))?;
        let reply = self.request(&req).await?;
        check_dispatch_reply(&reply, dispatches.len())
    }

    /// Subscribes to the event socket.
    pub async fn events(&self) -> Result<EventStream, HyprError> {
        let stream = UnixStream::connect(&self.event_socket).await?;
        Ok(EventStream {
            reader: BufReader::new(stream),
            line: Vec::new(),
        })
    }
}

/// The `.socket2.sock` subscription. Drop it to unsubscribe.
pub struct EventStream {
    reader: BufReader<UnixStream>,
    line: Vec<u8>,
}

impl EventStream {
    /// The next parsed event; `Ok(None)` when Hyprland closed the socket. Malformed, non-UTF-8
    /// and over-long lines are skipped.
    pub async fn next(&mut self) -> Result<Option<HyprEvent>, HyprError> {
        loop {
            self.line.clear();
            let n = (&mut self.reader)
                .take(MAX_EVENT_LINE_BYTES)
                .read_until(b'\n', &mut self.line)
                .await?;
            if n == 0 {
                return Ok(None);
            }
            if self.line.last() != Some(&b'\n') {
                if n as u64 >= MAX_EVENT_LINE_BYTES {
                    // Over-long: drop the rest of this line.
                    self.skip_line().await?;
                    continue;
                }
                // EOF in the middle of a line.
                return Ok(None);
            }
            self.line.pop();
            let Ok(text) = std::str::from_utf8(&self.line) else {
                continue;
            };
            if let Some(event) = parse_event(text) {
                return Ok(Some(event));
            }
        }
    }

    async fn skip_line(&mut self) -> Result<(), HyprError> {
        loop {
            self.line.clear();
            let n = (&mut self.reader)
                .take(MAX_EVENT_LINE_BYTES)
                .read_until(b'\n', &mut self.line)
                .await?;
            if n == 0 || self.line.last() == Some(&b'\n') {
                return Ok(());
            }
        }
    }
}


// ---- PC Mode desktop shell helpers ------------------------------------------------------------

/// Prefix of the `custom>>` events Conduit's own temporary key bindings emit.
pub const CONDUIT_EVENT_PREFIX: &str = "conduit-pc:";

/// `alterzorder` for one window: `top` raises it, otherwise it goes below every other floating
/// window of its workspace (the PC Mode desktop backdrop).
pub fn zorder_request(window: &WindowAddress, top: bool, syntax: DispatchSyntax) -> String {
    let mode = if top { "top" } else { "bottom" };
    match syntax {
        DispatchSyntax::Legacy => format!("dispatch alterzorder {mode},address:{window}"),
        DispatchSyntax::Lua => format!(
            "dispatch hl.dsp.window.alter_zorder({{ mode = \"{mode}\", window = \"address:{window}\" }})"
        ),
    }
}

/// Keeps a floating window above the others, on every workspace. Older builds only have a toggle, so
/// send it once to a new window.
pub fn pin_request(window: &WindowAddress, syntax: DispatchSyntax) -> String {
    match syntax {
        DispatchSyntax::Legacy => format!("dispatch pin address:{window}"),
        DispatchSyntax::Lua => {
            format!("dispatch hl.dsp.window.pin({{ action = \"on\", window = \"address:{window}\" }})")
        }
    }
}

/// One `j/binds` entry: just enough to tell whether a key combination is already taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HyprBind {
    /// SHIFT 1, CAPS 2, CTRL 4, ALT 8, MOD2 16, MOD3 32, SUPER 64, MOD5 128.
    pub modmask: u32,
    pub key: String,
    pub submap: String,
}

#[derive(Deserialize)]
struct RawBind {
    #[serde(default)]
    modmask: u32,
    #[serde(default)]
    key: String,
    #[serde(default)]
    submap: String,
}

/// Parses a `j/binds` reply (dispatcher arguments are never read).
pub fn parse_binds(json: &[u8]) -> Result<Vec<HyprBind>, HyprError> {
    let raw: Vec<RawBind> = serde_json::from_slice(json)?;
    Ok(raw
        .into_iter()
        .map(|b| HyprBind {
            modmask: b.modmask,
            key: b.key,
            submap: b.submap,
        })
        .collect())
}

/// Whether `modmask` + `key` is bound in the default submap (keys compare case-insensitively).
pub fn is_bound(binds: &[HyprBind], modmask: u32, key: &str) -> bool {
    binds
        .iter()
        .any(|b| b.submap.is_empty() && b.modmask == modmask && b.key.eq_ignore_ascii_case(key))
}

/// Checks the reply of `eval` / `keyword`: `ok` (or empty) is success, anything else is
/// Hyprland's error text (truncated; it echoes Conduit's own constant code, never user data).
pub fn check_ok_reply(reply: &[u8]) -> Result<(), HyprError> {
    let text = String::from_utf8_lossy(reply);
    let t = text.trim();
    if t.is_empty() || t == "ok" {
        return Ok(());
    }
    Err(HyprError::Rejected(t.chars().take(120).collect()))
}

impl Hyprland {
    /// Raises `window` or sends it below the other floating windows.
    pub async fn alter_zorder(&self, window: &WindowAddress, top: bool) -> Result<(), HyprError> {
        let reply = self.request(&zorder_request(window, top, self.syntax)).await?;
        check_dispatch_reply(&reply, 1)
    }

    /// `j/binds`.
    pub async fn binds(&self) -> Result<Vec<HyprBind>, HyprError> {
        parse_binds(&self.request("j/binds").await?)
    }

    /// Runs a constant Lua snippet (`eval`, Lua-config Hyprland only). Only `'static` text is
    /// accepted so no runtime value can be spliced into code.
    pub async fn eval_static(&self, code: &'static str) -> Result<(), HyprError> {
        check_ok_reply(&self.request(&format!("eval {code}")).await?)
    }

    /// Runs a constant `keyword` line (hyprlang-config Hyprland). `'static` only, as above.
    pub async fn keyword_static(&self, line: &'static str) -> Result<(), HyprError> {
        check_ok_reply(&self.request(&format!("keyword {line}")).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENTS: &str = r#"[
      {"address":"0x55d1c0a0b2c0","mapped":true,"hidden":false,"at":[10,40],"size":[1280,720],
       "workspace":{"id":1,"name":"1"},"floating":true,"pseudo":false,"monitor":0,
       "class":"scrcpy","title":"Conduit · PC Mode","initialClass":"scrcpy",
       "initialTitle":"Conduit · PC Mode","pid":4242,"xwayland":false,"pinned":false,
       "fullscreen":0,"fullscreenClient":0,"grouped":[],"tags":[],"swallowing":"0x0",
       "focusHistoryID":0},
      {"address":"0x55d1c0a0ffff","mapped":true,"hidden":false,"at":[1300,40],"size":[600,900],
       "workspace":{"id":2,"name":"2"},"floating":false,"monitor":0,
       "class":"firefox","title":"Private bank statement","initialClass":"firefox",
       "pid":77,"fullscreen":0,"focusHistoryID":1},
      {"address":"0x1","mapped":true,"at":[0,0],"size":[100,100],"workspace":{"id":1},
       "class":"firefox","title":"Conduit · spoof","initialClass":"firefox","pid":78,
       "fullscreen":false,"focusHistoryID":2},
      {"address":"bogus","at":[0,0],"size":[1,1]}
    ]"#;

    #[test]
    fn clients_parse_and_drop_foreign_titles() {
        let w = parse_clients(CLIENTS.as_bytes()).unwrap();
        assert_eq!(w.len(), 3, "bad address skipped");
        assert_eq!(w[0].address.as_str(), "0x55d1c0a0b2c0");
        assert_eq!(
            w[0].geometry,
            Geometry {
                x: 10,
                y: 40,
                width: 1280,
                height: 720
            }
        );
        assert_eq!(w[0].conduit_title.as_deref(), Some("Conduit · PC Mode"));
        assert!(w[0].floating && w[0].mapped && !w[0].fullscreen);
        assert_eq!((w[0].pid, w[0].workspace_id), (4242, 1));
        assert!(w[0].is_conduit(&[]));
        // A non-Conduit title is never stored, not even in Debug output.
        assert_eq!(w[1].conduit_title, None);
        assert!(!format!("{:?}", w).contains("bank"));
        assert!(!w[1].is_conduit(&[77]));
        // A Conduit-looking title from another app needs our pid.
        assert!(!w[2].is_conduit(&[]));
        assert!(w[2].is_conduit(&[78]));
        assert!(!w[2].fullscreen);
    }

    #[test]
    fn bad_json_reports_position_only() {
        let err =
            parse_clients(br#"[{"address":"0x1","at":"secret text","size":[1,1]}]"#).unwrap_err();
        assert!(matches!(err, HyprError::BadJson { line: 1, .. }));
        assert!(!err.to_string().contains("secret"));
    }

    #[test]
    fn monitors_and_usable_area() {
        let json = br#"[{"id":0,"name":"eDP-1","description":"x","make":"x","model":"x",
            "width":2880,"height":1800,"refreshRate":120.0,"x":0,"y":0,
            "activeWorkspace":{"id":1,"name":"1"},"reserved":[0,32,0,0],"scale":1.5,
            "transform":0,"focused":true,"dpmsStatus":true,"vrr":false,"disabled":false},
            {"id":1,"name":"DP-1","width":1080,"height":1920,"x":1920,"y":0,"transform":1}]"#;
        let m = parse_monitors(json).unwrap();
        assert_eq!(
            m[0].usable_area(),
            Geometry {
                x: 0,
                y: 32,
                width: 1920,
                height: 1168
            }
        );
        assert!(m[0].focused);
        assert_eq!(
            m[1].usable_area(),
            Geometry {
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080
            }
        );
    }

    #[test]
    fn active_window_reply() {
        assert_eq!(parse_active_window(b"{}").unwrap(), None);
        assert_eq!(
            parse_active_window(br#"{"address":"0xABC","title":"whatever"}"#).unwrap(),
            WindowAddress::parse("0xabc")
        );
    }

    #[test]
    fn addresses_normalise_and_reject_junk() {
        assert_eq!(WindowAddress::parse("55D1").unwrap().as_str(), "0x55d1");
        assert_eq!(WindowAddress::parse("0x55d1").unwrap().as_str(), "0x55d1");
        for bad in [
            "",
            "0x",
            "0x12;dispatch exit",
            "zz",
            "0x12345678901234567",
            "0x1 2",
        ] {
            assert_eq!(WindowAddress::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn legacy_dispatch_formatting() {
        let l = DispatchSyntax::Legacy;
        let w = WindowAddress::parse("0x55d1").unwrap();
        let cases = [
            (
                Dispatch::Focus(w.clone()),
                "dispatch focuswindow address:0x55d1",
            ),
            (
                Dispatch::SetFloating(w.clone()),
                "dispatch setfloating address:0x55d1",
            ),
            (
                Dispatch::SetTiled(w.clone()),
                "dispatch settiled address:0x55d1",
            ),
            (
                Dispatch::MoveTo {
                    window: w.clone(),
                    x: -20,
                    y: 40,
                },
                "dispatch movewindowpixel exact -20 40,address:0x55d1",
            ),
            (
                Dispatch::ResizeTo {
                    window: w.clone(),
                    width: 0,
                    height: 720,
                },
                "dispatch resizewindowpixel exact 1 720,address:0x55d1",
            ),
            (
                Dispatch::Close(w.clone()),
                "dispatch closewindow address:0x55d1",
            ),
        ];
        for (d, want) in cases {
            assert_eq!(d.request(l), want);
        }
        let placed = Dispatch::place(
            &w,
            Geometry {
                x: 5,
                y: 6,
                width: 700,
                height: 800,
            },
            true,
        );
        assert_eq!(
            batch_request(&placed, l).unwrap(),
            "[[BATCH]]dispatch setfloating address:0x55d1;\
             dispatch resizewindowpixel exact 700 800,address:0x55d1;\
             dispatch movewindowpixel exact 5 6,address:0x55d1"
        );
        assert_eq!(batch_request(&[], l), None);
        assert_eq!(
            batch_request(&vec![Dispatch::Focus(w); MAX_BATCH + 1], l),
            None
        );
    }

    /// Shapes checked against Hyprland 0.57.2's argument errors (see the live test).
    #[test]
    fn lua_dispatch_formatting() {
        let l = DispatchSyntax::Lua;
        let w = WindowAddress::parse("0x55d1").unwrap();
        let cases = [
            (
                Dispatch::Focus(w.clone()),
                r#"dispatch hl.dsp.focus({ window = "address:0x55d1" })"#,
            ),
            (
                Dispatch::SetFloating(w.clone()),
                r#"dispatch hl.dsp.window.float({ action = "on", window = "address:0x55d1" })"#,
            ),
            (
                Dispatch::SetTiled(w.clone()),
                r#"dispatch hl.dsp.window.float({ action = "off", window = "address:0x55d1" })"#,
            ),
            (
                Dispatch::MoveTo {
                    window: w.clone(),
                    x: -20,
                    y: 40,
                },
                r#"dispatch hl.dsp.window.move({ x = -20, y = 40, window = "address:0x55d1" })"#,
            ),
            (
                Dispatch::ResizeTo {
                    window: w.clone(),
                    width: 0,
                    height: 720,
                },
                r#"dispatch hl.dsp.window.resize({ x = 1, y = 720, window = "address:0x55d1" })"#,
            ),
            (
                Dispatch::Close(w.clone()),
                r#"dispatch hl.dsp.window.close({ window = "address:0x55d1" })"#,
            ),
        ];
        for (d, want) in cases {
            let got = d.request(l);
            assert_eq!(got, want);
            assert!(
                !got.contains(';'),
                "a batch separator would split the command"
            );
        }
        let placed = Dispatch::place(
            &w,
            Geometry {
                x: 5,
                y: 6,
                width: 7,
                height: 8,
            },
            false,
        );
        assert_eq!(
            batch_request(&placed, l).unwrap(),
            "[[BATCH]]dispatch hl.dsp.window.resize({ x = 7, y = 8, window = \"address:0x55d1\" });\
             dispatch hl.dsp.window.move({ x = 5, y = 6, window = \"address:0x55d1\" })"
        );
    }

    #[test]
    fn dispatch_replies() {
        assert!(check_dispatch_reply(b"ok", 1).is_ok());
        assert!(check_dispatch_reply(b"ok\n\nok\n\nok\n\n", 3).is_ok());
        assert!(check_dispatch_reply(b"okokok", 3).is_err());
        match check_dispatch_reply(b"ok\n\nNo such window found\n\n", 2) {
            Err(HyprError::Rejected(m)) => assert_eq!(m, "No such window found"),
            other => panic!("{other:?}"),
        }
        assert!(check_dispatch_reply(b"ok", 2).is_err());
        // Lua batches answer with blank-line runs of varying length.
        assert!(check_dispatch_reply(b"ok\n\n\nok", 2).is_ok());
        match check_dispatch_reply(
            b"error: =[C]:-1: hl.window.move: unrecognized arguments\nerror: more",
            1,
        ) {
            Err(HyprError::Rejected(m)) => assert!(m.starts_with("error: =[C]:-1: hl.window.move")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn event_lines() {
        let a = WindowAddress::parse("55d1").unwrap();
        assert_eq!(
            parse_event("openwindow>>55d1,1,scrcpy,Conduit · YouTube, with comma"),
            Some(HyprEvent::OpenWindow {
                address: a.clone(),
                workspace: "1".into(),
                class: "scrcpy".into(),
                conduit_title: Some("Conduit · YouTube, with comma".into()),
            })
        );
        let foreign = parse_event("openwindow>>55d2,2,firefox,Secret chat").unwrap();
        assert!(!format!("{foreign:?}").contains("Secret"));
        assert_eq!(
            parse_event("closewindow>>55d1"),
            Some(HyprEvent::CloseWindow { address: a.clone() })
        );
        assert_eq!(
            parse_event("movewindowv2>>55d1,3,work"),
            Some(HyprEvent::MoveWindow {
                address: a.clone(),
                workspace_id: 3,
                workspace: "work".into()
            })
        );
        assert_eq!(
            parse_event("movewindow>>55d1,work"),
            Some(HyprEvent::Other {
                name: "movewindow".into()
            })
        );
        assert_eq!(
            parse_event("activewindowv2>>55d1"),
            Some(HyprEvent::ActiveWindow {
                address: Some(a.clone())
            })
        );
        assert_eq!(
            parse_event("activewindowv2>>"),
            Some(HyprEvent::ActiveWindow { address: None })
        );
        // v1 activewindow carries class and title: name only.
        let v1 = parse_event("activewindow>>firefox,Secret chat").unwrap();
        assert_eq!(
            v1,
            HyprEvent::Other {
                name: "activewindow".into()
            }
        );
        assert_eq!(
            parse_event("changefloatingmode>>55d1,0"),
            Some(HyprEvent::FloatingChanged {
                address: a.clone(),
                floating: false
            })
        );
        assert_eq!(
            parse_event("windowtitlev2>>55d1,Inbox (3)"),
            Some(HyprEvent::WindowTitle {
                address: a,
                conduit_title: None
            })
        );
        assert_eq!(parse_event("garbage"), None);
        assert_eq!(parse_event("closewindow>>not-hex"), None);
        assert_eq!(parse_event("changefloatingmode>>55d1,2"), None);
    }

    #[test]
    fn socket_path_rules() {
        let (req, ev) = socket_paths(
            Some(OsStr::new("/run/user/1000")),
            Some(OsStr::new("abc_1_2")),
        )
        .unwrap();
        assert_eq!(req, Path::new("/run/user/1000/hypr/abc_1_2/.socket.sock"));
        assert_eq!(ev, Path::new("/run/user/1000/hypr/abc_1_2/.socket2.sock"));
        assert_eq!(
            socket_paths(Some(OsStr::new("/run")), None),
            Err(Unavailable::NotHyprland)
        );
        assert_eq!(
            socket_paths(Some(OsStr::new("/run")), Some(OsStr::new("../x"))),
            Err(Unavailable::BadSignature)
        );
        assert_eq!(
            socket_paths(Some(OsStr::new("/run")), Some(OsStr::new(".."))),
            Err(Unavailable::BadSignature)
        );
        assert_eq!(
            socket_paths(None, Some(OsStr::new("abc"))),
            Err(Unavailable::NoRuntimeDir)
        );
    }

    /// A fake Hyprland: answers each request connection with `reply`, records the request.
    async fn fake_request_server(
        path: PathBuf,
        reply: &'static [u8],
    ) -> tokio::task::JoinHandle<String> {
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).await.unwrap();
            s.write_all(reply).await.unwrap();
            s.shutdown().await.unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        })
    }

    #[tokio::test]
    async fn request_round_trip_over_a_unix_socket() {
        let dir = tempfile::tempdir().unwrap();
        let req = dir.path().join(".socket.sock");
        let server = fake_request_server(req.clone(), CLIENTS.as_bytes()).await;
        let h = Hyprland::with_sockets(
            req,
            dir.path().join(".socket2.sock"),
            DispatchSyntax::Legacy,
        );
        let ws = h.conduit_windows(&[]).await.unwrap();
        assert_eq!(ws.len(), 1);
        assert_eq!(server.await.unwrap(), "j/clients");

        let req2 = dir.path().join("b.sock");
        let server = fake_request_server(req2.clone(), b"ok\n\nok\n\n").await;
        let h = Hyprland::with_sockets(req2, dir.path().join("none"), DispatchSyntax::Legacy);
        let w = WindowAddress::parse("0x9").unwrap();
        h.dispatch_batch(&[Dispatch::Focus(w.clone()), Dispatch::SetFloating(w)])
            .await
            .unwrap();
        assert_eq!(
            server.await.unwrap(),
            "[[BATCH]]dispatch focuswindow address:0x9;dispatch setfloating address:0x9"
        );
    }

    #[tokio::test]
    async fn event_stream_parses_and_skips() {
        let dir = tempfile::tempdir().unwrap();
        let ev = dir.path().join(".socket2.sock");
        let listener = tokio::net::UnixListener::bind(&ev).unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let long = format!("workspace>>{}\n", "x".repeat(200_000));
            s.write_all(b"openwindow>>a1,1,scrcpy,Conduit \xC2\xB7 Mirror\n")
                .await
                .unwrap();
            s.write_all(b"junk line\n\xff\xfe>>bad\n").await.unwrap();
            s.write_all(long.as_bytes()).await.unwrap();
            s.write_all(b"closewindow>>a1\npartial").await.unwrap();
        });
        let h = Hyprland::with_sockets(dir.path().join("none"), ev, DispatchSyntax::Lua);
        let mut events = h.events().await.unwrap();
        server.await.unwrap();
        assert!(matches!(
            events.next().await.unwrap(),
            Some(HyprEvent::OpenWindow { conduit_title: Some(t), .. }) if t == "Conduit · Mirror"
        ));
        assert!(matches!(
            events.next().await.unwrap(),
            Some(HyprEvent::CloseWindow { .. })
        ));
        assert_eq!(events.next().await.unwrap(), None);
    }

    /// Read-only check against the running compositor (counts only, no titles):
    /// `cargo test -p conduit-platform hyprland::tests::live -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore]
    async fn live_read_only() {
        let h = match Hyprland::connect().await {
            Ok(h) => h,
            Err(e) => {
                println!("unavailable: {e}");
                return;
            }
        };
        let v = h.version().await.unwrap();
        let clients = h.clients().await.unwrap();
        let monitors = h.monitors().await.unwrap();
        let conduit = clients.iter().filter(|w| w.is_conduit(&[])).count();
        println!(
            "hyprland {} syntax={:?} clients={} conduit={} monitors={} active={}",
            v.version,
            h.syntax(),
            clients.len(),
            conduit,
            monitors.len(),
            h.active_window().await.unwrap().is_some()
        );
        // Argument-shape check without touching any window: 0x1 is never a real address, and
        // Hyprland validates argument names before it looks the window up.
        let bogus = WindowAddress::parse("0x1").unwrap();
        let mut all = Dispatch::place(
            &bogus,
            Geometry {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            true,
        );
        all.push(Dispatch::Focus(bogus.clone()));
        all.push(Dispatch::SetTiled(bogus));
        for d in &all {
            let r = h.dispatch(d).await;
            println!(
                "{} -> {:?}",
                d.format(h.syntax()),
                r.as_ref().err().map(|e| e.to_string())
            );
        }
        let mut events = h.events().await.unwrap();
        let first = tokio::time::timeout(Duration::from_millis(300), events.next()).await;
        println!(
            "event stream connected (event within 300 ms: {})",
            first.is_ok()
        );
    }

    #[test]
    fn shell_helpers_format_and_parse() {
        let w = WindowAddress::parse("0x55d1c0a0b2c0").unwrap_or_else(|| panic!("address"));
        assert_eq!(
            zorder_request(&w, false, DispatchSyntax::Legacy),
            "dispatch alterzorder bottom,address:0x55d1c0a0b2c0"
        );
        assert_eq!(
            zorder_request(&w, true, DispatchSyntax::Lua),
            "dispatch hl.dsp.window.alter_zorder({ mode = \"top\", window = \"address:0x55d1c0a0b2c0\" })"
        );
        let binds = parse_binds(
            br#"[{"modmask":64,"submap":"","key":"SUPER_L","dispatcher":"x","arg":"secret"},
                 {"modmask":8,"submap":"resize","key":"Tab"}]"#,
        )
        .unwrap_or_default();
        assert_eq!(binds.len(), 2);
        assert!(is_bound(&binds, 64, "super_l"));
        assert!(!is_bound(&binds, 8, "Tab"), "a bind in another submap does not count");
        assert!(check_ok_reply(b"ok").is_ok());
        assert!(check_ok_reply(b"").is_ok());
        assert!(matches!(check_ok_reply(b"error: nope"), Err(HyprError::Rejected(_))));
    }

    #[test]
    fn custom_events_keep_only_conduit_data() {
        assert_eq!(
            parse_event("custom>>conduit-pc:launcher"),
            Some(HyprEvent::Custom {
                data: "conduit-pc:launcher".into()
            })
        );
        assert_eq!(
            parse_event("custom>>someone-else:private"),
            Some(HyprEvent::Other {
                name: "custom".into()
            })
        );
    }
}
