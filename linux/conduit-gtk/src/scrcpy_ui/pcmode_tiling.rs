//! PC Mode desktop tiling on Hyprland: the PC Mode window and the App Windows (scrcpy windows
//! titled `Conduit · …`) are placed on the Linux desktop with the same layout the PC Mode
//! switcher applies inside the phone's display.
//!
//! Everything here runs on the tokio runtime, never on the GTK main thread: one actor task owns
//! the [`Hyprland`] IPC client, a [`DesktopTileTracker`] and the poll / retile timers; a second
//! task reads the event socket and forwards events to the actor (so a `select!` never cancels a
//! half-read event line). The GTK side talks to it through [`TilerHandle`] and receives
//! [`Update`]s on an `async_channel`.
//!
//! Rules (the macOS `PcModeTilingController` rules, applied to host windows):
//! - Tiling runs only while PC Mode is running and a layout is chosen. The PC Mode window is the
//!   master; the others follow in focus order. Only windows on the PC Mode window's workspace (or,
//!   without it, the most recently focused Conduit window's) are placed, inside that monitor's
//!   usable area. Fullscreen windows, Mirror, Camera and the PC Mode taskbar are left alone.
//! - The PC Mode window alone is left at its planned (pixel-exact) frame; tiling starts once an
//!   App Window joins it.
//! - A placement floats the window, resizes it, then moves it (one batch per layout).
//! - Polled at [`POLL_INTERVAL`] while tiling (Hyprland sends no event for a drag): a window that
//!   ignored its placement is sent it once more, then left floating; a right-size, wrong-position
//!   landing (portrait-locked apps that the compositor offsets) is resent once.
//! - A tiled window moved or resized by more than 8 px, or put back into Hyprland's own tiling,
//!   switches the whole layout to Floating ([`Update::Floating`]).
//! - Window open / close / title events only schedule an earlier poll; a poll that finds a
//!   different set of windows re-tiles after [`SETTLE_DELAY`] (scrcpy resizes itself to the video
//!   size right after mapping).
//!
//! While PC Mode runs in a scrcpy window (the fallback for when Conduit cannot show it in a window
//! of its own), this actor also docks the taskbar flush along the bottom of the monitor's usable
//! area and puts the PC Mode window directly above it at its planned (pixel-exact) size.
//!
//! Without Hyprland nothing is placed and the status says so ([`DesktopTiling::Unsupported`]).
//!
//! Privacy: window titles other than Conduit's are dropped by the IPC parser; this module keeps
//! addresses and geometry only, and logs reason strings, never titles or package names.

use conduit_platform::hyprland::{
    Dispatch, Geometry, HyprError, HyprEvent, HyprMonitor, HyprWindow, Hyprland, Unavailable,
    WindowAddress, MAX_BATCH,
};
use conduit_scrcpy::config::window_title;
use conduit_scrcpy::tasks::PixelRect;
use conduit_scrcpy::tile::TileLayout;
use conduit_scrcpy::tile_tracker::{rect_from_xywh, xywh, DesktopTileAction, DesktopTileTracker, Observed};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

/// Geometry poll while a layout is active (drag detection).
pub const POLL_INTERVAL: Duration = Duration::from_millis(300);
/// Wait after a window set change before re-tiling (scrcpy sizes its window after mapping).
pub const SETTLE_DELAY: Duration = Duration::from_millis(450);
/// Retry after Hyprland stopped answering.
const RECONNECT_DELAY: Duration = Duration::from_secs(5);
/// Failed polls in a row before the connection counts as lost.
const MAX_FAILURES: u32 = 3;
/// Logical px between tiles and around the area.
pub const GAP: i32 = 10;
/// The PC Mode taskbar window (a GTK window of this app; docked, never tiled).
pub const TASKBAR_TITLE: &str = "Conduit · PC Mode Taskbar";
/// Height of the docked taskbar window (logical px): the strip the display planner keeps free.
pub const DOCK_HEIGHT: i32 = conduit_scrcpy::pcmode::planner::TASKBAR_HEIGHT as i32;
/// Poll cadence while the taskbar or the PC Mode window still waits for its first placement.
const SHELL_POLL: Duration = Duration::from_millis(200);

/// What the PC Mode page says about desktop tiling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopTiling {
    /// Looking for Hyprland.
    Checking,
    /// Not a Hyprland session: the compositor places Conduit's windows.
    Unsupported(&'static str),
    /// Hyprland was found but does not answer; retried every few seconds.
    Lost(&'static str),
    /// Hyprland IPC works.
    Ready(ReadyState),
}

impl DesktopTiling {
    pub fn is_ready(&self) -> bool {
        matches!(self, DesktopTiling::Ready(_))
    }
}

/// Counts for the status line (PC Mode's workspace only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadyState {
    /// Conduit windows the layout could place.
    pub windows: usize,
    /// Of those, placed by the current layout.
    pub tiled: usize,
    /// Ignored their placement twice and stay floating.
    pub given_up: usize,
}

/// A short, content-free reason for the UI.
pub fn unavailable_reason(u: &Unavailable) -> &'static str {
    match u {
        Unavailable::NotHyprland => "this is not a Hyprland session",
        Unavailable::BadSignature => "Hyprland's instance signature is malformed",
        Unavailable::NoRuntimeDir => "XDG_RUNTIME_DIR is not set",
        Unavailable::SocketMissing(_) => "Hyprland's IPC socket is missing",
    }
}

/// A short, content-free reason for the UI.
pub fn error_reason(e: &HyprError) -> &'static str {
    match e {
        HyprError::Unavailable(u) => unavailable_reason(u),
        HyprError::Io(_) => "Hyprland's IPC socket refused the connection",
        HyprError::Timeout(_) => "Hyprland did not answer in time",
        HyprError::ReplyTooLarge(_) | HyprError::BadJson { .. } => "Hyprland sent a reply Conduit does not understand",
        HyprError::BadAddress | HyprError::BadBatch(_) => "a window command was invalid",
        HyprError::Rejected(_) => "Hyprland refused a window command",
    }
}

/// `Unsupported` (never retried) or `Lost` (retried).
fn is_permanent(u: &Unavailable) -> bool {
    matches!(u, Unavailable::NotHyprland | Unavailable::BadSignature | Unavailable::NoRuntimeDir)
}

// ---- Pure selection helpers -------------------------------------------------------------------

/// What the tiler is told by PC Mode.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// PC Mode is running (layouts and key bindings apply).
    pub active: bool,
    /// The PC Mode window's planned size (logical px), kept pixel exact.
    pub pc_size: Option<(i32, i32)>,
    /// The chosen monitor's connector (`DP-1`); `None` follows the PC Mode window or focus.
    pub monitor: Option<String>,
    /// `None` is Floating.
    pub layout: Option<TileLayout>,
    /// The PC Mode scrcpy process, to tell its window from an App Window of the same name.
    pub desktop_pid: Option<u32>,
}

/// The PC Mode scrcpy window.
pub fn is_pc_mode_window(w: &HyprWindow, desktop_pid: Option<u32>) -> bool {
    w.conduit_title.as_deref() == Some(window_title::PC_MODE)
        && desktop_pid.is_none_or(|p| u32::try_from(w.pid).is_ok_and(|q| q == p))
}

/// Conduit windows a layout may place: Conduit scrcpy windows that are mapped, visible and not
/// fullscreen; never Mirror, Camera or the taskbar.
pub fn tileable(windows: &[HyprWindow], desktop_pid: Option<u32>) -> Vec<HyprWindow> {
    let pids: Vec<u32> = desktop_pid.into_iter().collect();
    windows
        .iter()
        .filter(|w| w.mapped && !w.hidden && !w.fullscreen && w.is_conduit(&pids))
        .filter(|w| {
            !matches!(
                w.conduit_title.as_deref(),
                Some(window_title::MIRROR) | Some(window_title::CAMERA) | Some(TASKBAR_TITLE)
            )
        })
        .cloned()
        .collect()
}

fn recency(w: &HyprWindow) -> i64 {
    if w.focus_history_id < 0 {
        i64::MAX
    } else {
        w.focus_history_id
    }
}

/// `(workspace, monitor)` the layout works on: the PC Mode window's, else the most recently
/// focused Conduit window's. `windows` should come from [`tileable`] (or include fullscreen PC
/// Mode windows, which still anchor the workspace).
pub fn scope(windows: &[HyprWindow], desktop_pid: Option<u32>) -> Option<(i64, i64)> {
    windows
        .iter()
        .find(|w| is_pc_mode_window(w, desktop_pid))
        .or_else(|| windows.iter().min_by_key(|w| recency(w)))
        .map(|w| (w.workspace_id, w.monitor))
}

/// The windows on `workspace`, master first: the PC Mode window, then by focus recency.
pub fn ordered_in(windows: &[HyprWindow], workspace: i64, desktop_pid: Option<u32>) -> Vec<HyprWindow> {
    let mut list: Vec<HyprWindow> = windows.iter().filter(|w| w.workspace_id == workspace).cloned().collect();
    list.sort_by_key(|w| (!is_pc_mode_window(w, desktop_pid), recency(w), w.address.clone()));
    list
}

/// The PC Mode window is the only one: it keeps the frame its display was planned for (pixel
/// exact), so there is nothing to tile until an App Window joins it.
pub fn pc_mode_alone(windows: &[HyprWindow], desktop_pid: Option<u32>) -> bool {
    matches!(windows, [only] if is_pc_mode_window(only, desktop_pid))
}

/// Sorted addresses, for "did the set of windows change".
pub fn address_set(windows: &[HyprWindow]) -> Vec<WindowAddress> {
    let mut v: Vec<WindowAddress> = windows.iter().map(|w| w.address.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// The monitor's usable area (bars excluded), inset by [`GAP`]. Falls back to the focused
/// monitor, then the first enabled one.
pub fn area_for(monitors: &[HyprMonitor], monitor: Option<i64>) -> Option<PixelRect> {
    let g = usable_for(monitors, monitor)?;
    rect_from_xywh(g.x + GAP, g.y + GAP, g.width - 2 * GAP, g.height - 2 * GAP)
}

/// The monitor's usable area (bars excluded, no gap). Same fallbacks as [`area_for`].
pub fn usable_for(monitors: &[HyprMonitor], monitor: Option<i64>) -> Option<Geometry> {
    let enabled = || monitors.iter().filter(|m| !m.disabled);
    let m = monitor
        .and_then(|id| enabled().find(|m| m.id == id))
        .or_else(|| enabled().find(|m| m.focused))
        .or_else(|| enabled().next())?;
    Some(m.usable_area())
}

/// Where the taskbar window is docked: a full-width strip flush with the bottom of the usable
/// area (a DeX-style shelf). Without this Hyprland tiles it like any window and it takes half
/// the screen from the PC Mode window.
pub fn dock_frame(usable: Geometry) -> Option<PixelRect> {
    if usable.height <= DOCK_HEIGHT {
        return None;
    }
    rect_from_xywh(usable.x, usable.y + usable.height - DOCK_HEIGHT, usable.width, DOCK_HEIGHT)
}

/// The desktop area above the dock (flush with it): the PC Mode window sits in it.
pub fn desktop_frame(usable: Geometry) -> Option<PixelRect> {
    rect_from_xywh(usable.x, usable.y, usable.width, usable.height - DOCK_HEIGHT)
}

/// Where layouts tile once App Windows join the PC Mode window: the desktop area inset by
/// [`GAP`].
pub fn tile_area(usable: Geometry) -> Option<PixelRect> {
    let d = desktop_frame(usable)?;
    PixelRect::new(d.left + GAP, d.top + GAP, d.right - GAP, d.bottom - GAP)
}

/// The PC Mode window alone: its planned size, centred and resting on the taskbar, or the whole
/// desktop area when the size is unknown or does not fit.
pub fn pc_frame(usable: Geometry, size: Option<(i32, i32)>) -> Option<PixelRect> {
    let d = desktop_frame(usable)?;
    match size {
        Some((w, h)) if w > 0 && h > 0 && w <= d.width() && h <= d.height() => {
            rect_from_xywh(d.left + (d.width() - w) / 2, d.bottom - h, w, h)
        }
        _ => Some(d),
    }
}

/// The usable area of the monitor named `name` (a connector such as `eDP-1`), else of
/// `monitor`, the focused or the first one (see [`usable_for`]).
pub fn usable_named(monitors: &[HyprMonitor], name: Option<&str>, monitor: Option<i64>) -> Option<Geometry> {
    name.and_then(|n| monitors.iter().find(|m| !m.disabled && m.name == n))
        .map(HyprMonitor::usable_area)
        .or_else(|| usable_for(monitors, monitor))
}

/// This process's PC Mode taskbar window (a title match from another program is ignored).
pub fn is_own_taskbar(w: &HyprWindow, own_pid: u32) -> bool {
    w.mapped
        && !w.hidden
        && w.conduit_title.as_deref() == Some(TASKBAR_TITLE)
        && u32::try_from(w.pid).is_ok_and(|p| p == own_pid)
}

/// `area` without the strip the PC Mode taskbar window occupies when it sits in the area's lower
/// half (tiles never cover it).
pub fn leave_taskbar_room(area: PixelRect, windows: &[HyprWindow]) -> PixelRect {
    let bar = windows
        .iter()
        .filter(|w| w.mapped && !w.hidden && w.conduit_title.as_deref() == Some(TASKBAR_TITLE))
        .filter_map(frame_of)
        .find(|f| f.left < area.right && f.right > area.left && f.top > area.top + area.height() / 2 && f.top < area.bottom);
    match bar {
        Some(f) => PixelRect::new(area.left, area.top, area.right, f.top - GAP).unwrap_or(area),
        None => area,
    }
}

pub fn frame_of(w: &HyprWindow) -> Option<PixelRect> {
    rect_from_xywh(w.geometry.x, w.geometry.y, w.geometry.width, w.geometry.height)
}

pub fn geometry(r: &PixelRect) -> Geometry {
    let (x, y, width, height) = xywh(r);
    Geometry { x, y, width, height }
}

/// Every window with a usable frame, for the tracker.
pub fn observations(windows: &[HyprWindow]) -> Vec<Observed<WindowAddress>> {
    windows.iter().filter_map(|w| Some(Observed { window: w.address.clone(), frame: frame_of(w)? })).collect()
}

// ---- Actor ------------------------------------------------------------------------------------

/// From the tiler to the GTK side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    Status(DesktopTiling),
    /// A tiled window was dragged, resized or re-tiled by the user: the layout is now Floating.
    Floating,
}

enum Command {
    Configure { config: Config, retile: bool },
    Usable { monitor: Option<String>, reply: oneshot::Sender<Option<Geometry>> },
}

/// The GTK side's handle. Dropping every clone ends the actor.
#[derive(Clone)]
pub struct TilerHandle {
    tx: mpsc::UnboundedSender<Command>,
}

impl TilerHandle {
    /// New PC Mode state; `retile` re-applies the layout even when nothing changed.
    pub fn configure(&self, config: Config, retile: bool) {
        let _ = self.tx.send(Command::Configure { config, retile });
    }

    /// The usable area (bars excluded, logical px) of the monitor named `monitor` (else the
    /// focused one); `None` without Hyprland.
    pub fn usable(&self, monitor: Option<String>) -> oneshot::Receiver<Option<Geometry>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.tx.send(Command::Usable { monitor, reply: tx });
        rx
    }
}

/// Starts the tiler on `rt`.
pub fn spawn(rt: &tokio::runtime::Handle) -> (TilerHandle, async_channel::Receiver<Update>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let (utx, urx) = async_channel::unbounded();
    let actor = Actor {
        hypr: None,
        config: Config::default(),
        tracker: DesktopTileTracker::new(),
        tiled: Vec::new(),
        poll_at: None,
        retile_at: None,
        reconnect_at: None,
        permanent: false,
        failures: 0,
        windows: 0,
        status: DesktopTiling::Checking,
        updates: utx,
        docked: None,
        placed_pc: None,
        own_pid: std::process::id(),
    };
    rt.spawn(actor.run(rx));
    (TilerHandle { tx }, urx)
}

struct Actor {
    hypr: Option<Hyprland>,
    config: Config,
    tracker: DesktopTileTracker<WindowAddress>,
    /// Address set the active layout was applied to.
    tiled: Vec<WindowAddress>,
    poll_at: Option<Instant>,
    retile_at: Option<Instant>,
    reconnect_at: Option<Instant>,
    /// Not Hyprland: never retried.
    permanent: bool,
    failures: u32,
    windows: usize,
    status: DesktopTiling,
    updates: async_channel::Sender<Update>,
    /// The taskbar window already docked (once per window, so the user can move it afterwards).
    docked: Option<WindowAddress>,
    /// The PC Mode window already given the desktop area (once per window while Floating).
    placed_pc: Option<WindowAddress>,
    own_pid: u32,
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(t) => tokio::time::sleep_until(t.into()).await,
        None => std::future::pending().await,
    }
}

async fn next_event(rx: &mut Option<mpsc::Receiver<HyprEvent>>) -> Option<HyprEvent> {
    match rx {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

impl Actor {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        let mut events: Option<mpsc::Receiver<HyprEvent>> = None;
        loop {
            if self.hypr.is_none() && !self.permanent && self.reconnect_at.is_none_or(|t| t <= Instant::now()) {
                events = self.connect().await;
            }
            let deadline = [self.poll_at, self.retile_at, self.hypr.is_none().then_some(self.reconnect_at).flatten()]
                .into_iter()
                .flatten()
                .min();
            tokio::select! {
                cmd = commands.recv() => match cmd {
                    Some(c) => self.command(c).await,
                    None => return,
                },
                ev = next_event(&mut events) => match ev {
                    Some(e) => self.event(e).await,
                    None => {
                        events = None;
                        self.lost("Hyprland closed its event socket");
                    }
                },
                _ = sleep_until(deadline) => self.tick().await,
            }
        }
    }

    /// Connects and starts the event reader. Sets the status either way.
    async fn connect(&mut self) -> Option<mpsc::Receiver<HyprEvent>> {
        let h = match Hyprland::connect().await {
            Ok(h) => h,
            Err(HyprError::Unavailable(u)) if is_permanent(&u) => {
                self.permanent = true;
                log::info!("PC Mode desktop tiling off: {}", unavailable_reason(&u));
                self.set_status(DesktopTiling::Unsupported(unavailable_reason(&u)));
                return None;
            }
            Err(e) => {
                self.lost(error_reason(&e));
                return None;
            }
        };
        let mut stream = match h.events().await {
            Ok(s) => s,
            Err(e) => {
                self.lost(error_reason(&e));
                return None;
            }
        };
        let (tx, rx) = mpsc::channel(256);
        tokio::spawn(async move {
            // Ends on EOF, an error, or when the actor drops `rx`.
            while let Ok(Some(ev)) = stream.next().await {
                if tx.send(ev).await.is_err() {
                    break;
                }
            }
        });
        log::info!("PC Mode desktop tiling: Hyprland IPC connected");
        self.hypr = Some(h);
        self.failures = 0;
        self.reconnect_at = None;
        self.set_status(DesktopTiling::Ready(ReadyState::default()));
        if self.tiling() {
            self.retile_at = Some(Instant::now());
        } else if self.config.active {
            self.poll_soon(Duration::ZERO);
        }
        Some(rx)
    }

    fn lost(&mut self, reason: &'static str) {
        log::info!("PC Mode desktop tiling paused: {reason}");
        self.hypr = None;
        self.tracker.set_floating();
        self.tiled.clear();
        self.poll_at = None;
        self.retile_at = None;
        self.reconnect_at = Some(Instant::now() + RECONNECT_DELAY);
        self.set_status(DesktopTiling::Lost(reason));
    }

    fn tiling(&self) -> bool {
        self.config.active && self.config.layout.is_some()
    }

    fn poll_soon(&mut self, after: Duration) {
        if !self.config.active || self.hypr.is_none() {
            return;
        }
        let t = Instant::now() + after;
        self.poll_at = Some(self.poll_at.map_or(t, |p| p.min(t)));
    }

    fn set_status(&mut self, s: DesktopTiling) {
        if self.status != s {
            self.status = s.clone();
            let _ = self.updates.try_send(Update::Status(s));
        }
    }

    fn publish(&mut self) {
        if self.hypr.is_none() {
            return;
        }
        let tiled = self.tiled.iter().filter(|a| self.tracker.target(a).is_some()).count();
        let given_up = self.tiled.iter().filter(|a| self.tracker.given_up().contains(*a)).count();
        let windows = if self.config.active { self.windows } else { 0 };
        self.set_status(DesktopTiling::Ready(ReadyState { windows, tiled, given_up }));
    }

    /// The layout is Floating from now on (user override).
    fn switch_to_floating(&mut self) {
        self.tracker.set_floating();
        self.tiled.clear();
        self.retile_at = None;
        if self.config.layout.take().is_some() {
            let _ = self.updates.try_send(Update::Floating);
        }
        self.publish();
    }

    fn failed(&mut self, e: &HyprError) {
        self.failures += 1;
        log::debug!("PC Mode desktop tiling: request failed ({})", error_reason(e));
        if self.failures >= MAX_FAILURES {
            self.lost(error_reason(e));
        } else if self.tiling() {
            self.poll_soon(POLL_INTERVAL);
        }
    }

    async fn command(&mut self, c: Command) {
        match c {
            Command::Configure { config, retile } => self.configure(config, retile).await,
            Command::Usable { monitor, reply } => {
                let area = match self.hypr.clone() {
                    Some(h) => h.monitors().await.ok().and_then(|m| usable_named(&m, monitor.as_deref(), None)),
                    None => None,
                };
                let _ = reply.send(area);
            }
        }
    }

    async fn configure(&mut self, config: Config, retile: bool) {
        let changed = config.active != self.config.active || config.layout != self.config.layout;
        self.config = config;
        if !self.tiling() {
            self.tracker.set_floating();
            self.tiled.clear();
            self.retile_at = None;
            if !self.config.active {
                self.windows = 0;
                self.docked = None;
                self.placed_pc = None;
            }
            if self.config.active {
                self.poll_soon(Duration::ZERO);
            } else {
                self.poll_at = None;
            }
            self.publish();
            return;
        }
        if (changed || retile) && self.hypr.is_some() {
            self.retile_at = Some(Instant::now());
        }
    }

    async fn event(&mut self, e: HyprEvent) {
        match e {
            HyprEvent::OpenWindow { conduit_title: Some(t), .. } if t == TASKBAR_TITLE => {
                self.poll_soon(Duration::ZERO);
            }
            HyprEvent::OpenWindow { conduit_title: Some(_), .. } | HyprEvent::WindowTitle { conduit_title: Some(_), .. } => {
                self.poll_soon(SETTLE_DELAY);
            }
            HyprEvent::CloseWindow { address } => {
                let tracked = self.tiled.contains(&address);
                self.tracker.window_closed(&address);
                if tracked {
                    self.poll_soon(Duration::ZERO);
                }
            }
            HyprEvent::MoveWindow { address, .. } => {
                if self.tiled.contains(&address) {
                    self.poll_soon(Duration::ZERO);
                }
            }
            HyprEvent::FloatingChanged { address, floating } => {
                if let Some(DesktopTileAction::SwitchedToFloating { .. }) = self.tracker.floating_changed(&address, floating) {
                    self.switch_to_floating();
                }
            }
            HyprEvent::OpenWindow { .. }
            | HyprEvent::WindowTitle { .. }
            | HyprEvent::ActiveWindow { .. }
            | HyprEvent::Custom { .. }
            | HyprEvent::Other { .. } => {}
        }
    }

    async fn tick(&mut self) {
        let now = Instant::now();
        if self.retile_at.is_some_and(|t| t <= now) {
            self.retile_at = None;
            self.retile().await;
        } else if self.poll_at.is_some_and(|t| t <= now) {
            self.poll_at = None;
            self.poll().await;
        }
    }

    /// The Conduit windows in scope, master first, and the scope's monitor.
    fn in_scope(&self, clients: &[HyprWindow]) -> (Vec<HyprWindow>, Option<i64>) {
        let pid = self.config.desktop_pid;
        let pids: Vec<u32> = pid.into_iter().collect();
        // A fullscreen PC Mode window still anchors the workspace.
        let pc_mode = clients.iter().find(|w| w.mapped && w.is_conduit(&pids) && is_pc_mode_window(w, pid));
        let tileable = tileable(clients, pid);
        let Some((ws, monitor)) = pc_mode.map(|w| (w.workspace_id, w.monitor)).or_else(|| scope(&tileable, pid)) else {
            return (Vec::new(), None);
        };
        (ordered_in(&tileable, ws, pid), Some(monitor))
    }

    async fn poll(&mut self) {
        let Some(h) = self.hypr.clone() else { return };
        if !self.config.active {
            return;
        }
        let observed_at = Instant::now();
        let clients = match h.clients().await {
            Ok(c) => c,
            Err(e) => return self.failed(&e),
        };
        self.failures = 0;
        let (scoped, monitor) = self.in_scope(&clients);
        self.windows = scoped.len();
        self.arrange_fixtures(&h, &clients, &scoped, monitor, false).await;
        if self.tiling() {
            for action in self.tracker.observe(&observations(&clients), observed_at) {
                match action {
                    DesktopTileAction::Resend { window, target } => {
                        let current = clients.iter().find(|w| w.address == window);
                        let before = current.and_then(frame_of).unwrap_or(target);
                        let floating = current.is_some_and(|w| w.floating);
                        self.send(&h, vec![(window, target, before, floating)], true).await;
                    }
                    DesktopTileAction::GiveUp(_) => {}
                    DesktopTileAction::SwitchedToFloating { .. } => self.switch_to_floating(),
                }
            }
            if self.tiling() {
                if address_set(&scoped) != self.tiled && self.retile_at.is_none() {
                    self.retile_at = Some(Instant::now() + SETTLE_DELAY);
                }
                self.poll_soon(POLL_INTERVAL);
            }
        }
        if self.shell_pending(&clients) {
            self.poll_soon(SHELL_POLL);
        }
        self.publish();
    }

    /// The taskbar or the PC Mode window is still mapping.
    fn shell_pending(&self, clients: &[HyprWindow]) -> bool {
        let bar = clients.iter().any(|w| is_own_taskbar(w, self.own_pid));
        let pc = clients.iter().any(|w| w.mapped && is_pc_mode_window(w, self.config.desktop_pid));
        !bar || !pc
    }

    async fn retile(&mut self) {
        let (Some(h), Some(layout)) = (self.hypr.clone(), self.config.layout) else { return };
        if !self.config.active {
            return;
        }
        let (clients, monitors) = match (h.clients().await, h.monitors().await) {
            (Ok(c), Ok(m)) => (c, m),
            (Err(e), _) | (_, Err(e)) => return self.failed(&e),
        };
        self.failures = 0;
        let (scoped, monitor) = self.in_scope(&clients);
        self.windows = scoped.len();
        self.tiled = address_set(&scoped);
        let docked = self.arrange_with(&h, &clients, &monitors, &scoped, monitor, true).await;
        let area = if docked {
            usable_named(&monitors, self.config.monitor.as_deref(), monitor).and_then(tile_area)
        } else {
            area_for(&monitors, monitor).map(|a| leave_taskbar_room(a, &clients))
        };
        let Some(area) = area else {
            self.tracker.set_floating();
            self.publish();
            return;
        };
        let floating: HashMap<WindowAddress, bool> = scoped.iter().map(|w| (w.address.clone(), w.floating)).collect();
        let to_place = if pc_mode_alone(&scoped, self.config.desktop_pid) { Vec::new() } else { observations(&scoped) };
        let placements = self.tracker.apply(layout, &to_place, area, GAP);
        let batch: Vec<(WindowAddress, PixelRect, PixelRect, bool)> = placements
            .into_iter()
            .map(|p| {
                let f = floating.get(&p.window).copied().unwrap_or(false);
                (p.window, p.target, p.before, f)
            })
            .collect();
        let master = batch.first().map(|b| b.0.clone());
        self.send(&h, batch, false).await;
        if layout == TileLayout::Monocle {
            // Every window has the same frame: keep the master on top.
            if let Some(m) = master {
                let _ = h.dispatch(&Dispatch::Focus(m)).await;
            }
        }
        self.poll_soon(POLL_INTERVAL);
        self.publish();
    }

    /// Polls only: reads the monitors when a fixture still needs placing.
    async fn arrange_fixtures(
        &mut self,
        h: &Hyprland,
        clients: &[HyprWindow],
        scoped: &[HyprWindow],
        monitor: Option<i64>,
        relayout: bool,
    ) {
        let bar_pending = clients.iter().any(|w| is_own_taskbar(w, self.own_pid) && self.docked.as_ref() != Some(&w.address));
        let pid = self.config.desktop_pid;
        let pc_pending = scoped
            .iter()
            .any(|w| is_pc_mode_window(w, pid) && self.placed_pc.as_ref() != Some(&w.address));
        if !bar_pending && !pc_pending {
            return;
        }
        match h.monitors().await {
            Ok(monitors) => {
                self.arrange_with(h, clients, &monitors, scoped, monitor, relayout).await;
            }
            Err(e) => self.failed(&e),
        }
    }

    /// Docks this app's taskbar window along the bottom of the PC Mode monitor (once per window)
    /// and gives a PC Mode window without App Windows beside it the desktop area above the dock
    /// (once per window while Floating; on every `relayout` while a layout is active). Returns
    /// whether a taskbar is docked on that monitor.
    async fn arrange_with(
        &mut self,
        h: &Hyprland,
        clients: &[HyprWindow],
        monitors: &[HyprMonitor],
        scoped: &[HyprWindow],
        monitor: Option<i64>,
        relayout: bool,
    ) -> bool {
        let Some(usable) = usable_named(monitors, self.config.monitor.as_deref(), monitor) else { return false };
        let mut batch = Vec::new();
        let bar = clients.iter().find(|w| is_own_taskbar(w, self.own_pid));
        if let (Some(bar), Some(frame)) = (bar, dock_frame(usable)) {
            if self.docked.as_ref() != Some(&bar.address) {
                batch.extend(Dispatch::place(&bar.address, geometry(&frame), !bar.floating));
                self.docked = Some(bar.address.clone());
                // Tiles laid out before the taskbar mapped make room for it.
                if !relayout && self.tiling() && self.retile_at.is_none() {
                    self.retile_at = Some(Instant::now() + SETTLE_DELAY);
                }
            }
        }
        let pid = self.config.desktop_pid;
        let alone = pc_mode_alone(scoped, pid);
        if let (Some(pc), Some(frame)) = (scoped.iter().find(|w| is_pc_mode_window(w, pid)), pc_frame(usable, self.config.pc_size)) {
            let first = self.placed_pc.as_ref() != Some(&pc.address);
            let place = if self.tiling() { alone && (first || relayout) } else { first };
            if place {
                batch.extend(Dispatch::place(&pc.address, geometry(&frame), !pc.floating));
                if first {
                    batch.push(Dispatch::Focus(pc.address.clone()));
                }
                self.placed_pc = Some(pc.address.clone());
            }
        }
        for chunk in batch.chunks(MAX_BATCH) {
            if let Err(e) = h.dispatch_batch(chunk).await {
                log::debug!("PC Mode desktop: taskbar / window placement not sent ({})", error_reason(&e));
            }
        }
        self.docked.is_some() && bar.is_some()
    }

    /// Sends placements in batches and records each one once its batch completed.
    async fn send(&mut self, h: &Hyprland, items: Vec<(WindowAddress, PixelRect, PixelRect, bool)>, is_resend: bool) {
        // At most three dispatches per window (float, resize, move).
        for chunk in items.chunks((MAX_BATCH / 3).max(1)) {
            let dispatches: Vec<Dispatch> =
                chunk.iter().flat_map(|(w, target, _, floating)| Dispatch::place(w, geometry(target), !floating)).collect();
            match h.dispatch_batch(&dispatches).await {
                Ok(()) => {
                    let at = Instant::now();
                    for (w, target, before, _) in chunk {
                        self.tracker.record_sent(w.clone(), *target, *before, at, is_resend);
                    }
                }
                Err(e) => {
                    log::debug!("PC Mode desktop tiling: placement not sent ({})", error_reason(&e));
                    for (w, ..) in chunk {
                        self.tracker.give_up(w);
                    }
                }
            }
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_platform::hyprland::parse_clients;

    fn addr(s: &str) -> WindowAddress {
        WindowAddress::parse(s).unwrap_or_else(|| panic!("bad test address {s}"))
    }

    #[allow(clippy::too_many_arguments)]
    fn win(a: &str, title: &str, class: &str, ws: i64, at: (i32, i32), size: (i32, i32), focus: i64, fullscreen: bool) -> HyprWindow {
        let json = serde_json::json!([{
            "address": a, "mapped": true, "hidden": false, "at": [at.0, at.1], "size": [size.0, size.1],
            "workspace": {"id": ws}, "floating": false, "monitor": 0, "class": class, "initialClass": class,
            "title": title, "pid": 4242, "fullscreen": if fullscreen { 1 } else { 0 }, "focusHistoryID": focus
        }]);
        let bytes = serde_json::to_vec(&json).unwrap_or_default();
        parse_clients(&bytes).unwrap_or_default().into_iter().next().unwrap_or_else(|| panic!("no client"))
    }

    fn pc(ws: i64, focus: i64) -> HyprWindow {
        win("0xa1", "Conduit · PC Mode", "scrcpy", ws, (0, 0), (1600, 900), focus, false)
    }

    fn app(a: &str, ws: i64, focus: i64) -> HyprWindow {
        win(a, "Conduit · Notes", "scrcpy", ws, (100, 100), (400, 800), focus, false)
    }

    #[test]
    fn tileable_skips_other_apps_mirror_camera_taskbar_and_fullscreen() {
        let list = vec![
            pc(1, 3),
            app("0xb1", 1, 0),
            win("0xc1", "Conduit · Mirror", "scrcpy", 1, (0, 0), (10, 10), 1, false),
            win("0xc2", "Conduit · Camera", "scrcpy", 1, (0, 0), (10, 10), 1, false),
            win("0xc3", "Conduit · PC Mode Taskbar", "io.conduit.Conduit", 1, (0, 0), (10, 10), 1, false),
            win("0xc4", "Conduit · Browser tab", "firefox", 1, (0, 0), (10, 10), 1, false),
            win("0xc5", "Something else", "scrcpy", 1, (0, 0), (10, 10), 1, false),
            win("0xc6", "Conduit · Video", "scrcpy", 1, (0, 0), (10, 10), 1, true),
        ];
        let t = address_set(&tileable(&list, None));
        assert_eq!(t, vec![addr("0xa1"), addr("0xb1")]);
    }

    #[test]
    fn pc_mode_window_is_master_and_anchors_the_scope() {
        let list = vec![app("0xb1", 2, 0), app("0xb2", 1, 1), pc(1, 5), app("0xb3", 1, 0)];
        assert_eq!(scope(&list, None), Some((1, 0)));
        let ordered = ordered_in(&list, 1, None);
        let ids: Vec<WindowAddress> = ordered.iter().map(|w| w.address.clone()).collect();
        assert_eq!(ids, vec![addr("0xa1"), addr("0xb3"), addr("0xb2")]);
        // Without PC Mode: the most recently focused window's workspace.
        assert_eq!(scope(&[app("0xb1", 2, 4), app("0xb2", 3, 0)], None), Some((3, 0)));
        assert_eq!(scope(&[], None), None);
    }

    #[test]
    fn pc_mode_alone_keeps_its_planned_frame() {
        assert!(pc_mode_alone(&[pc(1, 0)], None));
        assert!(!pc_mode_alone(&[pc(1, 0), app("0xb1", 1, 1)], None));
        assert!(!pc_mode_alone(&[app("0xb1", 1, 1)], None));
        assert!(!pc_mode_alone(&[], None));
    }

    #[test]
    fn pc_mode_window_needs_the_session_pid_when_known() {
        let w = pc(1, 0);
        assert!(is_pc_mode_window(&w, None));
        assert!(is_pc_mode_window(&w, Some(4242)));
        assert!(!is_pc_mode_window(&w, Some(7)));
        assert!(!is_pc_mode_window(&app("0xb1", 1, 0), None));
    }

    #[test]
    fn area_is_inset_and_falls_back_to_the_focused_monitor() {
        let mons: Vec<HyprMonitor> = serde_json::from_value(serde_json::json!([
            {"id": 0, "name": "DP-1", "x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0,
             "transform": 0, "reserved": [0, 30, 0, 0], "focused": false, "disabled": false},
            {"id": 1, "name": "HDMI-A-1", "x": 1920, "y": 0, "width": 2560, "height": 1440, "scale": 2.0,
             "transform": 0, "reserved": [0, 0, 0, 0], "focused": true, "disabled": false}
        ]))
        .unwrap_or_default();
        assert_eq!(area_for(&mons, Some(0)), PixelRect::new(GAP, 30 + GAP, 1920 - GAP, 1080 - GAP));
        assert_eq!(area_for(&mons, Some(9)), PixelRect::new(1920 + GAP, GAP, 1920 + 1280 - GAP, 720 - GAP));
        assert_eq!(area_for(&mons, None), area_for(&mons, Some(1)));
        assert_eq!(area_for(&[], None), None);
    }

    #[test]
    fn layouts_place_the_master_first_and_track_drags() {
        let list = vec![app("0xb1", 1, 0), pc(1, 1)];
        let ordered = ordered_in(&list, 1, None);
        let area = PixelRect::new(0, 0, 1920, 1080).unwrap_or_else(|| panic!("area"));
        let mut t = DesktopTileTracker::new();
        let p = t.apply(TileLayout::Split60, &observations(&ordered), area, GAP);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].window, addr("0xa1"));
        assert!(p[0].target.width() > p[1].target.width());
        let sent = Instant::now();
        for x in &p {
            t.record_sent(x.window.clone(), x.target, x.before, sent, false);
        }
        let landed: Vec<Observed<WindowAddress>> =
            p.iter().map(|x| Observed { window: x.window.clone(), frame: x.target }).collect();
        assert!(t.observe(&landed, sent + Duration::from_millis(1)).is_empty());
        let mut dragged = landed.clone();
        dragged[1].frame = PixelRect::new(
            dragged[1].frame.left + 40,
            dragged[1].frame.top,
            dragged[1].frame.right + 40,
            dragged[1].frame.bottom,
        )
        .unwrap_or_else(|| panic!("frame"));
        let actions = t.observe(&dragged, sent + Duration::from_millis(2));
        assert_eq!(actions, vec![DesktopTileAction::SwitchedToFloating { moved: addr("0xb1") }]);
        assert_eq!(t.layout(), None);
    }

    #[test]
    fn tiles_leave_room_for_the_taskbar() {
        let area = PixelRect::new(0, 0, 1920, 1080).unwrap_or_else(|| panic!("area"));
        let bar = win("0xd1", "Conduit · PC Mode Taskbar", "io.conduit.Conduit", 1, (400, 1010), (1100, 68), 0, false);
        let shrunk = leave_taskbar_room(area, &[bar]);
        assert_eq!(shrunk, PixelRect::new(0, 0, 1920, 1010 - GAP).unwrap_or(area));
        // A taskbar dragged to the top half is not carved out.
        let top = win("0xd1", "Conduit · PC Mode Taskbar", "io.conduit.Conduit", 1, (400, 10), (1100, 68), 0, false);
        assert_eq!(leave_taskbar_room(area, &[top]), area);
        assert_eq!(leave_taskbar_room(area, &[]), area);
    }

    #[test]
    fn taskbar_docks_along_the_bottom_and_the_desktop_sits_above_it() {
        // eDP-1 at 1.25 with a 60 px top bar: 1536 x 864 logical, 794 usable rows.
        let usable = Geometry { x: 10, y: 60, width: 1516, height: 794 };
        let dock = dock_frame(usable).unwrap_or_else(|| panic!("dock"));
        assert_eq!(xywh(&dock), (10, 60 + 794 - DOCK_HEIGHT, 1516, DOCK_HEIGHT), "flush full-width shelf");
        let desk = desktop_frame(usable).unwrap_or_else(|| panic!("desk"));
        assert_eq!(xywh(&desk), (10, 60, 1516, 794 - DOCK_HEIGHT));
        assert_eq!(desk.bottom, dock.top, "the desktop meets the dock");
        let tiles = tile_area(usable).unwrap_or_else(|| panic!("tiles"));
        assert_eq!(xywh(&tiles), (10 + GAP, 60 + GAP, 1516 - 2 * GAP, 794 - DOCK_HEIGHT - 2 * GAP));
        assert!(dock_frame(Geometry { x: 0, y: 0, width: 10, height: 10 }).is_none());
    }

    #[test]
    fn pc_window_rests_on_the_dock() {
        let usable = Geometry { x: 10, y: 60, width: 1516, height: 794 };
        let desk = desktop_frame(usable).unwrap_or_else(|| panic!("desk"));
        // Planned size: centred, bottom on the taskbar.
        let pc = pc_frame(usable, Some((1200, 700))).unwrap_or_else(|| panic!("pc"));
        assert_eq!(xywh(&pc), (10 + (1516 - 1200) / 2, desk.bottom - 700, 1200, 700));
        // Unknown or too big: the whole desktop.
        assert_eq!(pc_frame(usable, None), Some(desk));
        assert_eq!(pc_frame(usable, Some((4000, 700))), Some(desk));
    }

    #[test]
    fn only_this_process_taskbar_is_docked() {
        let bar = win("0xd1", "Conduit · PC Mode Taskbar", "io.conduit.Conduit", 1, (0, 0), (900, 68), 0, false);
        assert!(is_own_taskbar(&bar, 4242));
        assert!(!is_own_taskbar(&bar, 7));
        assert!(!is_own_taskbar(&pc(1, 0), 4242));
    }

    #[test]
    fn geometry_round_trips() {
        let r = PixelRect::new(10, 20, 110, 220).unwrap_or_else(|| panic!("rect"));
        assert_eq!(geometry(&r), Geometry { x: 10, y: 20, width: 100, height: 200 });
    }

    /// Read-only check against the running Hyprland (no dispatch): connects, reads windows and
    /// monitors and prints counts only. `cargo test -p conduit-gtk live_hyprland -- --ignored`.
    #[test]
    #[ignore]
    fn live_hyprland_read_only() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap_or_else(|e| panic!("{e}"));
        rt.block_on(async {
            let h = match Hyprland::connect().await {
                Ok(h) => h,
                Err(e) => return println!("no Hyprland: {}", error_reason(&e)),
            };
            let clients = h.clients().await.unwrap_or_else(|e| panic!("{}", error_reason(&e)));
            let monitors = h.monitors().await.unwrap_or_else(|e| panic!("{}", error_reason(&e)));
            let conduit = tileable(&clients, None);
            let area = area_for(&monitors, scope(&conduit, None).map(|s| s.1));
            println!(
                "syntax {:?}: {} windows, {} Conduit tileable, {} monitors, area {:?}",
                h.syntax(),
                clients.len(),
                conduit.len(),
                monitors.len(),
                area.map(|a| xywh(&a))
            );
            let mut events = h.events().await.unwrap_or_else(|e| panic!("{}", error_reason(&e)));
            let got = tokio::time::timeout(Duration::from_millis(300), events.next()).await;
            println!("event socket open: {}", got.is_err() || matches!(got, Ok(Ok(_))));
        });
    }

    #[test]
    fn reasons_carry_no_paths() {
        let r = unavailable_reason(&Unavailable::SocketMissing(std::path::PathBuf::from("/run/user/1000/hypr/x/.socket.sock")));
        assert!(!r.contains('/'));
        assert!(is_permanent(&Unavailable::NotHyprland));
        assert!(!is_permanent(&Unavailable::SocketMissing(std::path::PathBuf::new())));
    }
}
