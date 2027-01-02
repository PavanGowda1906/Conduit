//! UniFFI bridge exposing the transport to Swift. All exported types are flat and `Send + Sync`.

use conduit_protocol::is_allowed_lan_ip;
use conduit_protocol::notif::{MAX_KEY_LEN, MAX_REPLY_LEN};
use conduit_transport::notifications::{self, FeedEvent, NotificationTracker, StaleReason};
pub use conduit_transport::{UsbCable, UsbPolicy};
use conduit_transport::{
    AdbAgentLauncher, AdbCliHooks, AdbHooks, AgentLauncher, ConnectionState, NoopHooks,
    NotificationRecord, NotificationSnapshot, TransportConfig, TransportError, TransportHandle,
    TransportRoute,
};
use conduit_vfs::{CachingVfs, TransferHistory, TunnelVfsBackend};
use conduit_webdav::WebDavServer;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;

uniffi::setup_scaffolding!();

mod adb_bridge;
mod apps_camera;
mod ble;
mod device;
mod files;
mod handoff;
mod media;
mod pairing;
mod phones;
/// Remote PC (phone controls this computer); Rust-only, not exported to Swift.
pub mod remote_pc;
mod share;
/// What the computer shows of the phone, asked for from the phone; the closure form is Rust-only.
pub mod surfaces;
mod usb_pair;
pub use adb_bridge::*;
pub use apps_camera::*;
pub use device::*;
pub use files::*;
pub use handoff::*;
pub use pairing::*;
pub use usb_pair::*;
// Rust consumers (the Windows app bridge) name these types directly; UniFFI exports are unchanged.
pub use media::*;
pub use share::*;
/// The core VFS crate, for Rust hosts that serve the phone's files themselves (the Linux FUSE mount
/// uses [`ConduitClient::vfs_backend`]). Not part of the UniFFI surface.
pub use conduit_vfs;

/// Port the Android companion listens on (device side) and the default host-side forward.
pub const COMPANION_PORT: u16 = 27777;

/// Why the most recent connection attempt failed, in terms the Mac UI can explain.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionProblem {
    /// `EHOSTUNREACH` / `ENETUNREACH` / `EPERM` to a private address: on macOS this is what a
    /// Local Network privacy denial looks like.
    LocalNetworkBlocked,
    /// No Wi-Fi address known yet (not paired, or no network shared with the phone).
    NoLanAddress,
    /// The phone did not answer at the known address(es).
    PhoneUnreachable,
    /// Reached the phone but it refused the connection (companion not listening).
    ConnectionRefused,
    /// The phone rejected the session key: pair again.
    AuthRejected,
    /// The USB/adb path failed (no phone on USB) and no Wi-Fi address was available to try.
    UsbUnavailable,
    /// The phone's user disconnected this Mac; it reconnects by itself after Reconnect on the phone.
    PausedOnPhone,
    /// Conduit is turned off on the phone; the Mac won't start it.
    TurnedOffOnPhone,
    Other { message: String },
}

impl From<&TransportError> for ConnectionProblem {
    fn from(e: &TransportError) -> Self {
        use std::io::ErrorKind as K;
        match e {
            TransportError::Io(K::HostUnreachable | K::NetworkUnreachable | K::PermissionDenied) => {
                Self::LocalNetworkBlocked
            }
            TransportError::Io(K::AddrNotAvailable) => Self::NoLanAddress,
            TransportError::Io(K::ConnectionRefused) => Self::ConnectionRefused,
            TransportError::Timeout | TransportError::Io(K::TimedOut) => Self::PhoneUnreachable,
            TransportError::PhonePaused | TransportError::Protocol(conduit_protocol::ProtocolError::PeerPaused) => {
                Self::PausedOnPhone
            }
            TransportError::PhoneOff => Self::TurnedOffOnPhone,
            TransportError::Protocol(
                conduit_protocol::ProtocolError::AuthFailed | conduit_protocol::ProtocolError::PeerRejected(_),
            ) => Self::AuthRejected,
            TransportError::Hook(_) => Self::UsbUnavailable,
            other => Self::Other { message: other.to_string() },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnState {
    Disconnected,
    EnsuringForward,
    StartingService,
    Connecting,
    Handshaking,
    Active,
    Reconnecting,
}

impl From<ConnectionState> for ConnState {
    fn from(s: ConnectionState) -> Self {
        match s {
            ConnectionState::Disconnected => Self::Disconnected,
            ConnectionState::EnsuringForward => Self::EnsuringForward,
            ConnectionState::StartingService => Self::StartingService,
            ConnectionState::Connecting => Self::Connecting,
            ConnectionState::Handshaking => Self::Handshaking,
            ConnectionState::Active => Self::Active,
            ConnectionState::Reconnecting => Self::Reconnecting,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransportMode {
    Auto,
    UsbOnly,
    WifiOnly,
}

impl From<conduit_transport::TransportMode> for TransportMode {
    fn from(m: conduit_transport::TransportMode) -> Self {
        match m {
            conduit_transport::TransportMode::Auto => Self::Auto,
            conduit_transport::TransportMode::UsbOnly => Self::UsbOnly,
            conduit_transport::TransportMode::WifiOnly => Self::WifiOnly,
        }
    }
}

impl From<TransportMode> for conduit_transport::TransportMode {
    fn from(m: TransportMode) -> Self {
        match m {
            TransportMode::Auto => Self::Auto,
            TransportMode::UsbOnly => Self::UsbOnly,
            TransportMode::WifiOnly => Self::WifiOnly,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LanEndpoint {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ActiveRoute {
    Disconnected,
    Usb,
    Wifi { host: String, port: u16 },
}

impl From<Option<TransportRoute>> for ActiveRoute {
    fn from(r: Option<TransportRoute>) -> Self {
        match r {
            None => Self::Disconnected,
            Some(TransportRoute::UsbLoopback) => Self::Usb,
            Some(TransportRoute::LanTcp { host, port }) => Self::Wifi {
                host: host.to_string(),
                port,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PeerInfo {
    pub protocol_version: u32,
    pub sdk_int: u32,
    pub app_version: String,
    pub device_model: String,
}

impl From<&conduit_protocol::HelloInfo> for PeerInfo {
    fn from(i: &conduit_protocol::HelloInfo) -> Self {
        Self {
            protocol_version: u32::from(i.protocol_version),
            sdk_int: i.sdk_int,
            app_version: i.app_version.clone(),
            device_model: i.device_model.clone(),
        }
    }
}

/// The tunnel as one value (R-02): state, route, session number, the phone's `sys.hello` and
/// why the last attempt failed always arrive together, replaced atomically.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SessionSnapshot {
    pub state: ConnState,
    /// `Disconnected` unless `state` is `Active`.
    pub route: ActiveRoute,
    /// Counts up each time a new phone session goes live, including an Auto-mode move from
    /// Wi-Fi to USB that stays `Active`. Per-session phone state has to be set up again when
    /// it changes.
    pub epoch: u64,
    /// The phone's model and versions; arrives as a later snapshot of the same session.
    pub peer: Option<PeerInfo>,
    /// Why the last attempt failed (cleared once the tunnel is `Active`). Contains no secrets.
    pub problem: Option<ConnectionProblem>,
}

impl From<&conduit_transport::SessionSnapshot> for SessionSnapshot {
    fn from(s: &conduit_transport::SessionSnapshot) -> Self {
        Self {
            state: s.state.into(),
            route: s.route.clone().into(),
            epoch: s.epoch,
            peer: s.peer.as_ref().map(PeerInfo::from),
            problem: s.problem.as_ref().map(ConnectionProblem::from),
        }
    }
}

/// Receives the current session snapshot on subscribe, then every change, in order.
#[uniffi::export(with_foreign)]
pub trait SessionListener: Send + Sync {
    fn on_session(&self, snapshot: SessionSnapshot);
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NotificationActionItem {
    pub index: u8,
    pub title: String,
    pub has_reply: bool,
}

/// A phone notification as the Mac may display it. When `redacted` is set, `title`, `text` and
/// `otp` are empty: the content never crosses into Swift.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NotificationItem {
    pub key: String,
    pub package: String,
    pub app_label: String,
    pub post_time_ms: i64,
    pub is_ongoing: bool,
    /// The phone files it as silent (LOW importance or below, never a conversation): it never
    /// toasts and the Mac lists it with ongoing rows, not with alerts.
    pub is_silent: bool,
    /// The phone's own alert for a call that rings or goes on ([`caller_name`]).
    pub is_call: bool,
    pub is_sensitive: bool,
    pub redacted: bool,
    pub title: String,
    pub text: String,
    pub otp: Option<String>,
    pub actions: Vec<NotificationActionItem>,
    /// It runs on the phone: how far it is, or its clock.
    pub live: Option<LiveItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LiveItemKind {
    Other,
    Progress,
    Timer,
    Stopwatch,
    Navigation,
    Workout,
    Location,
}

/// How far something that runs on the phone is.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveItem {
    pub kind: LiveItemKind,
    /// 0 to 1000; `None` without a bar, or when it is only under way.
    pub permille: Option<u16>,
    /// It goes on, and the app does not say how far it is.
    pub is_under_way: bool,
    /// This computer's clock, Unix ms: when a stopwatch began, when a timer ends.
    pub clock_at_ms: Option<i64>,
    pub counts_down: bool,
    /// The app's own few words, such as "300 m". Empty when the alert is hidden.
    pub short: String,
}

impl LiveItem {
    fn new(live: conduit_protocol::Live, now_ms: i64, redacted: bool) -> Self {
        use conduit_protocol::{Live, LiveKind};
        Self {
            kind: match live.kind {
                LiveKind::Other => LiveItemKind::Other,
                LiveKind::Progress => LiveItemKind::Progress,
                LiveKind::Timer => LiveItemKind::Timer,
                LiveKind::Stopwatch => LiveItemKind::Stopwatch,
                LiveKind::Navigation => LiveItemKind::Navigation,
                LiveKind::Workout => LiveItemKind::Workout,
                LiveKind::Location => LiveItemKind::Location,
            },
            permille: live.permille.filter(|p| *p != Live::UNDER_WAY),
            is_under_way: live.permille == Some(Live::UNDER_WAY),
            clock_at_ms: live.clock_ms.map(|ms| now_ms.saturating_add(ms)),
            counts_down: live.counts_down,
            short: if redacted { String::new() } else { live.short },
        }
    }
}

impl NotificationItem {
    fn from_record(r: NotificationRecord, hide_sensitive_apps: bool) -> Self {
        let p = notifications::present(&r, hide_sensitive_apps);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        Self {
            live: r.live.clone().map(|l| LiveItem::new(l, now, p.redacted)),
            is_call: notifications::is_call(&r),
            key: r.key,
            package: r.package,
            app_label: r.app_label,
            post_time_ms: r.post_time_ms,
            is_ongoing: r.is_ongoing,
            is_silent: r.is_silent,
            is_sensitive: r.is_sensitive,
            redacted: p.redacted,
            title: p.title,
            text: p.text,
            otp: p.otp,
            actions: r
                .actions
                .into_iter()
                .map(|a| NotificationActionItem { index: a.index, title: a.title, has_reply: a.has_reply })
                .collect(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct NotificationList {
    /// `false` means the phone's listener is not bound and `items` is not authoritative.
    pub listener_bound: bool,
    pub items: Vec<NotificationItem>,
}

impl NotificationList {
    fn from_snapshot(s: NotificationSnapshot, hide: bool) -> Self {
        Self {
            listener_bound: s.listener_bound,
            items: s.records.into_iter().map(|r| NotificationItem::from_record(r, hide)).collect(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NotificationEvent {
    /// Show a floating alert.
    Toast { item: NotificationItem },
    /// Content recorded without alerting.
    Changed { item: NotificationItem },
    Removed { key: String },
    /// A silent `notif.list` re-sync completed.
    Synced { list: NotificationList },
    ListenerChanged { bound: bool },
    /// The Mac's copy stopped being live (once per drop; cleared by the next bound `Synced`).
    Stale { reason: NotificationStaleReason },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NotificationStaleReason {
    /// The session ended.
    Disconnected,
    /// Connected, but the phone's notification list could not be read; retried with backoff.
    SyncFailed,
}

/// Phone permission status as reported by the companion (never assumed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PermissionsState {
    pub notification_listener_granted: bool,
    pub notification_listener_bound: bool,
    pub post_notifications_granted: bool,
    pub all_files_access: bool,
}

/// The phone's Wireless Mode and the private IPv4 addresses its encrypted listener answers on
/// (`sys.lan`). The hosts are only dial candidates: a connection still has to pass the paired
/// handshake.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhoneLanStatus {
    pub wireless_enabled: bool,
    pub listening: bool,
    pub port: u16,
    /// Dotted IPv4, best first (hotspot / Wi-Fi first). Empty unless `listening`.
    pub hosts: Vec<String>,
}

/// Receives notification events in order on a background thread.
#[uniffi::export(with_foreign)]
pub trait NotificationListener: Send + Sync {
    fn on_event(&self, event: NotificationEvent);
}

#[derive(uniffi::Object)]
pub struct NotificationSubscription {
    task: crate::FeedTask,
}

#[uniffi::export]
impl NotificationSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

/// Best-effort one-time code from notification text (same rules as the live feed).
#[uniffi::export]
pub fn extract_otp(title: String, text: String) -> Option<String> {
    notifications::extract_otp(&title, &text)
}

/// The name or number of the call the phone has now, read from its own alert among `alerts`. `None` when there is
/// no such alert, when its app is hidden, or when it doesn't say.
#[uniffi::export]
pub fn caller_name(alerts: Vec<NotificationItem>) -> Option<String> {
    let call = alerts.iter().filter(|a| a.is_call).max_by_key(|a| a.post_time_ms)?;
    if call.redacted {
        return None;
    }
    notifications::caller(&call.title, &call.app_label)
}

fn check_key(key: &str) -> Result<(), ConduitError> {
    if key.is_empty() || key.len() > MAX_KEY_LEN {
        return Err(ConduitError::InvalidArgument { reason: "notification key".into() });
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ConduitError {
    #[error("invalid argument: {reason}")]
    InvalidArgument { reason: String },
    #[error("not connected")]
    NotConnected,
    #[error("timed out")]
    Timeout,
    #[error("transport error: {message}")]
    Transport { message: String },
    /// The phone rejected the request (`404` gone, `409` not clearable, `503` listener not bound...).
    #[error("phone answered with status {status}")]
    Remote { status: u16 },
    #[error("not found")]
    NotFound,
    /// Storage permission missing on the phone, or a jailed / protected path.
    #[error("permission denied: {reason}")]
    PermissionDenied { reason: String },
    /// Already exists, not empty, not a directory, or changed during the operation.
    #[error("conflict")]
    Conflict,
    #[error("file system error: {message}")]
    FileSystem { message: String },
    /// Not enough free space, on the phone or on this Mac (R-18: a kind, not English text).
    #[error("not enough free space")]
    StorageFull,
    /// Android blocks background clipboard reads; open the Conduit app on the phone and retry.
    #[error("clipboard read needs the Conduit app in the foreground on the phone")]
    FocusRequired,
}

impl From<TransportError> for ConduitError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::NotConnected | TransportError::Aborted => Self::NotConnected,
            TransportError::Timeout => Self::Timeout,
            TransportError::Remote(status) => Self::Remote { status },
            other => Self::Transport { message: other.to_string() },
        }
    }
}

/// The paired phone's USB attachment, as the adb watcher sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UsbPhoneState {
    /// adb missing or restarting: Conduit simply tries USB as before.
    Unknown,
    Absent,
    /// Attached, authorized and running the companion, stable for 1.5 s.
    Present,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsbPhonePresence {
    pub state: UsbPhoneState,
    /// The phone's adb serial while present (pass it as `adb -s`).
    pub serial: Option<String>,
}

impl From<&conduit_transport::UsbPresence> for UsbPhonePresence {
    fn from(p: &conduit_transport::UsbPresence) -> Self {
        use conduit_transport::UsbPresence as P;
        match p {
            P::Unknown => Self { state: UsbPhoneState::Unknown, serial: None },
            P::Absent | P::Several(_) => Self { state: UsbPhoneState::Absent, serial: None },
            P::Present(s) => Self { state: UsbPhoneState::Present, serial: Some(s.clone()) },
        }
    }
}

/// What the cable shows a computer that has no phone yet (`UsbPhoneWatcher::subscribe_new_phone`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NewUsbPhone {
    /// adb is missing or restarting.
    Unknown,
    /// Nothing that speaks adb: nothing plugged in, a cable that only charges, or USB debugging is off.
    Nothing,
    /// The phone asks its user whether to allow USB debugging.
    AsksForPermission,
    /// adb sees something on USB that this computer keeps from it: Linux without the udev rules.
    NoAccess,
    /// It has not said yet whether it has the companion.
    Checking,
    /// The only Android phone on USB, without the companion.
    NeedsApp { serial: String, model: String },
    /// More than one phone: nothing is done to any of them.
    Several,
    /// A phone with the companion is there.
    Ready,
}

impl From<&conduit_transport::NewPhone> for NewUsbPhone {
    fn from(p: &conduit_transport::NewPhone) -> Self {
        use conduit_transport::NewPhone as N;
        match p {
            N::Unknown => Self::Unknown,
            N::Nothing => Self::Nothing,
            N::AsksForPermission => Self::AsksForPermission,
            N::NoAccess => Self::NoAccess,
            N::Checking => Self::Checking,
            N::NeedsApp { serial, model } => Self::NeedsApp { serial: serial.clone(), model: model.clone() },
            N::Several => Self::Several,
            N::Ready => Self::Ready,
        }
    }
}

/// Receives what a new phone needs on subscribe, then every change.
#[uniffi::export(with_foreign)]
pub trait NewUsbPhoneListener: Send + Sync {
    fn on_new_usb_phone(&self, phone: NewUsbPhone);
}

/// Receives the current USB presence on subscribe, then every change.
#[uniffi::export(with_foreign)]
pub trait UsbPresenceListener: Send + Sync {
    fn on_usb_presence(&self, presence: UsbPhonePresence);
}

#[derive(uniffi::Object)]
pub struct StateSubscription {
    task: crate::FeedTask,
}

#[uniffi::export]
impl StateSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

#[derive(uniffi::Object)]
pub struct ConduitClient {
    runtime: Option<Runtime>,
    handle: TransportHandle,
    hide_sensitive_apps: Arc<AtomicBool>,
    /// Phone file system with the 2s directory cache (shared by the FFI calls and WebDAV).
    pub(crate) vfs: Arc<CachingVfs>,
    pub(crate) transfers: Arc<TransferHistory>,
    pub(crate) webdav: Mutex<Option<WebDavServer>>,
    /// Loopback proxy for `adb connect 127.0.0.1:<port>` while on Wi-Fi.
    pub(crate) adb_bridge: Mutex<Option<conduit_transport::BridgeHandle>>,
    /// `adb track-devices` watcher; stopped with the client or by `stop_usb_watch`.
    usb_watch: Option<conduit_transport::UsbWatch>,
    /// Set by `shutdown()`, which runs once; later RPCs fail with `NotConnected`.
    shut_down: AtomicBool,
}

#[uniffi::export]
impl ConduitClient {
    /// `secret` is the session secret shared with the phone (>= 16 bytes).
    /// When `adb_path` is set, the tunnel runs `adb forward` and starts the companion service on
    /// every (re)connect; otherwise the forward is assumed to exist.
    #[uniffi::constructor]
    pub fn new(
        secret: Vec<u8>,
        port: u16,
        adb_path: Option<String>,
        adb_serial: Option<String>,
    ) -> Result<Arc<Self>, ConduitError> {
        // Owned as a wiping buffer from the first line, so even the early returns below drop it
        // zeroized (F-21). The transport keeps it in this form for the client's whole life.
        Self::build(zeroize::Zeroizing::new(secret), port, adb_path, adb_serial, UsbPolicy::default())
    }

    /// Starts maintaining the tunnel (auto-reconnect). Returns immediately.
    pub fn connect(&self) {
        self.handle.connect();
    }

    pub fn disconnect(&self) {
        self.handle.disconnect();
    }

    /// Round-trip time of a `PING`, in milliseconds.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_ping(&self) -> Result<u64, ConduitError> {
        let rtt = self.handle.ping().await?;
        Ok(u64::try_from(rtt.as_millis()).unwrap_or(u64::MAX))
    }

    /// Kills the `adb track-devices` watcher now (synchronous: call it while the app quits, when
    /// async cleanup no longer runs). USB presence then stays at its last value.
    /// Releases everything the client runs, now, instead of when the last reference drops (R-01):
    /// stops the USB watcher, the WebDAV server and the ADB bridge and ends the tunnel. Idempotent.
    /// The runtime threads themselves end in `Drop`.
    pub fn shutdown(&self) {
        if self.shut_down.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop_all();
    }

    pub fn is_shut_down(&self) -> bool {
        self.shut_down.load(Ordering::SeqCst)
    }

    pub fn stop_usb_watch(&self) {
        if let Some(w) = &self.usb_watch {
            w.stop();
        }
    }

    /// R-06: call when the Mac wakes. A live session has two seconds to answer a ping or it is
    /// treated as lost; a reconnect waiting out its backoff retries at once.
    pub fn probe_now(&self) {
        self.handle.probe_now();
    }

    /// Set while scrcpy (Mirror, PC Mode, App Windows, Camera) streams over the Wi-Fi ADB bridge:
    /// Auto mode then keeps the control session on Wi-Fi instead of moving it to USB.
    pub fn set_route_hold(&self, hold: bool) {
        self.handle.set_route_hold(hold);
    }

    pub fn usb_presence(&self) -> UsbPhonePresence {
        UsbPhonePresence::from(&self.handle.usb_presence())
    }

    /// Streams USB presence (current value first) until cancelled or the client is dropped.
    pub fn subscribe_usb_presence(&self, listener: Arc<dyn UsbPresenceListener>) -> Arc<StateSubscription> {
        let mut rx = self.handle.subscribe_usb_presence();
        let task = self.spawn_feed(async move {
                let first = UsbPhonePresence::from(&*rx.borrow_and_update());
                listener.on_usb_presence(first);
                while rx.changed().await.is_ok() {
                    let p = UsbPhonePresence::from(&*rx.borrow_and_update());
                    listener.on_usb_presence(p);
                }
            });
        Arc::new(StateSubscription { task })
    }

    /// Streams the session snapshot (R-02) to `listener`: the current one at once, then every
    /// change, in order, until cancelled or the client is dropped. Replaces the separate state
    /// and route subscriptions and the epoch / peer / problem getters.
    pub fn subscribe_session(&self, listener: Arc<dyn SessionListener>) -> Arc<StateSubscription> {
        let mut rx = self.handle.subscribe_session();
        let task = self.spawn_feed(async move {
                let first = SessionSnapshot::from(&*rx.borrow_and_update());
                listener.on_session(first);
                while rx.changed().await.is_ok() {
                    // Converted under the borrow, delivered after it is released.
                    let next = SessionSnapshot::from(&*rx.borrow_and_update());
                    listener.on_session(next);
                }
            });
        Arc::new(StateSubscription { task })
    }

    pub fn set_lan_endpoints(&self, endpoints: Vec<LanEndpoint>) -> Result<(), ConduitError> {
        let mut parsed = Vec::with_capacity(endpoints.len());
        for ep in endpoints {
            let ip = ep.host.trim().parse::<IpAddr>().map_err(|_| ConduitError::InvalidArgument {
                reason: "LAN endpoint host must be an IP address".into(),
            })?;
            if ep.port == 0 || !is_allowed_lan_ip(ip) {
                return Err(ConduitError::InvalidArgument {
                    reason: "LAN endpoint must have non-zero port and private/link-local IP".into(),
                });
            }
            let validated = conduit_transport::LanEndpoint::new(ip, ep.port)
                .map_err(|reason| ConduitError::InvalidArgument { reason: reason.into() })?;
            parsed.push(validated);
        }
        self.handle.set_lan_endpoints(parsed).map_err(ConduitError::from)
    }

    /// The network cable (interface index) new connections to the phone try first, before the way
    /// the system chooses. A live session stays where it is; see `redial_when_idle`.
    pub fn set_cable_interface(&self, index: Option<u32>) {
        self.handle.set_cable(index.and_then(std::num::NonZeroU32::new));
    }

    /// Moves a live LAN session to the network as it is now (it connects again) as soon as no
    /// transfer, stream or call would be cut.
    pub fn redial_when_idle(&self) {
        self.handle.redial_when_idle();
    }

    /// This computer's own address on the live LAN session, to tell cable from Wi-Fi.
    pub fn lan_local_address(&self) -> Option<String> {
        self.handle.lan_local_ip().map(|ip| ip.to_string())
    }

    pub fn set_transport_mode(&self, mode: TransportMode) {
        self.handle.set_transport_mode(mode.into());
    }

    pub fn transport_mode(&self) -> TransportMode {
        self.handle.transport_mode().into()
    }

    /// Redact banking / wallet / authenticator / password-manager apps (default on). Records the
    /// phone marks sensitive are always redacted.
    pub fn set_hide_sensitive_apps(&self, hide: bool) {
        self.hide_sensitive_apps.store(hide, Ordering::Relaxed);
    }

    pub fn hide_sensitive_apps(&self) -> bool {
        self.hide_sensitive_apps.load(Ordering::Relaxed)
    }

    /// Streams deduplicated notification events. Each subscription keeps its own tracker: it
    /// re-syncs silently on every (re)connect and only alerts for content posted afterwards.
    pub fn subscribe_notifications(&self, listener: Arc<dyn NotificationListener>) -> Arc<NotificationSubscription> {
        let handle = self.handle.clone();
        let hide = Arc::clone(&self.hide_sensitive_apps);
        let feed = notifications::run_feed(handle, NotificationTracker::default(), move |ev| {
            let h = hide.load(Ordering::Relaxed);
            let out = match ev {
                FeedEvent::Toast(r) => NotificationEvent::Toast { item: NotificationItem::from_record(r, h) },
                FeedEvent::Changed(r) => NotificationEvent::Changed { item: NotificationItem::from_record(r, h) },
                FeedEvent::Removed(r) => NotificationEvent::Removed { key: r.key },
                FeedEvent::Synced(s) => NotificationEvent::Synced { list: NotificationList::from_snapshot(s, h) },
                FeedEvent::Listener { bound } => NotificationEvent::ListenerChanged { bound },
                FeedEvent::Stale(r) => NotificationEvent::Stale {
                    reason: match r {
                        StaleReason::Disconnected => NotificationStaleReason::Disconnected,
                        StaleReason::SyncFailed => NotificationStaleReason::SyncFailed,
                    },
                },
            };
            listener.on_event(out);
        });
        let task = self.spawn_feed(feed);
        Arc::new(NotificationSubscription { task })
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn list_notifications(&self) -> Result<NotificationList, ConduitError> {
        let snap = self.handle.notif_list().await?;
        Ok(NotificationList::from_snapshot(snap, self.hide_sensitive_apps()))
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn reply_notification(&self, key: String, text: String) -> Result<(), ConduitError> {
        check_key(&key)?;
        if text.trim().is_empty() || text.len() > MAX_REPLY_LEN {
            return Err(ConduitError::InvalidArgument { reason: "reply must be 1-4096 bytes".into() });
        }
        Ok(self.handle.notif_reply(&key, &text).await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn invoke_notification_action(&self, key: String, index: u8) -> Result<(), ConduitError> {
        check_key(&key)?;
        Ok(self.handle.notif_action(&key, index).await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn dismiss_notification(&self, key: String) -> Result<(), ConduitError> {
        check_key(&key)?;
        Ok(self.handle.notif_dismiss(&key).await?)
    }

    /// Opens on the phone what the alert is about, as a tap on it there. `Conflict`: it opens nothing.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn open_notification(&self, key: String) -> Result<(), ConduitError> {
        check_key(&key)?;
        Ok(self.handle.notif_open(&key).await?)
    }

    /// The alert's own picture as PNG, such as the sender's; none for many. Private like its text: for the
    /// screen only, never for one that is hidden.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn notification_picture(&self, key: String) -> Result<Vec<u8>, ConduitError> {
        check_key(&key)?;
        Ok(self.handle.notif_picture(&key).await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn get_permissions(&self) -> Result<PermissionsState, ConduitError> {
        let p = self.handle.sys_permissions().await?;
        Ok(PermissionsState {
            notification_listener_granted: p.notification_listener_granted,
            notification_listener_bound: p.notification_listener_bound,
            post_notifications_granted: p.post_notifications_granted,
            all_files_access: p.all_files_access,
        })
    }

    /// `sys.lan`. Errors with `Remote(404)` on a phone that predates the call.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn get_lan_status(&self) -> Result<PhoneLanStatus, ConduitError> {
        let s = self.handle.sys_lan().await?;
        Ok(PhoneLanStatus {
            wireless_enabled: s.wireless_enabled,
            listening: s.listening,
            port: s.port,
            hosts: s.hosts.iter().map(|h| h.to_string()).collect(),
        })
    }
}

/// Rust-only: hosts with several paired phones (Swift goes through `phones.rs`). One client serves one phone;
/// `policy` says which USB serials are its own and which belong to the others.
impl ConduitClient {
    pub fn for_phone(
        secret: zeroize::Zeroizing<Vec<u8>>,
        port: u16,
        adb_path: Option<String>,
        policy: UsbPolicy,
    ) -> Result<Arc<Self>, ConduitError> {
        Self::build(secret, port, adb_path, None, policy)
    }

    /// Calls `on_change` with whose phone is on the cable: now, then on every change.
    pub fn subscribe_usb_cable(&self, on_change: impl Fn(UsbCable) + Send + Sync + 'static) -> Arc<StateSubscription> {
        let mut rx = self.handle.subscribe_usb_cable();
        let task = self.spawn_feed(async move {
            loop {
                let now = rx.borrow_and_update().clone();
                on_change(now);
                if rx.changed().await.is_err() {
                    return;
                }
            }
        });
        Arc::new(StateSubscription { task })
    }

    pub fn set_usb_policy(&self, policy: UsbPolicy) {
        self.handle.set_usb_policy(policy);
    }

    fn build(
        secret: zeroize::Zeroizing<Vec<u8>>,
        port: u16,
        adb_path: Option<String>,
        adb_serial: Option<String>,
        policy: UsbPolicy,
    ) -> Result<Arc<Self>, ConduitError> {
        if secret.len() < 16 {
            return Err(ConduitError::InvalidArgument { reason: "secret must be at least 16 bytes".into() });
        }
        // The clipboard agent only ever addresses this phone, never another one on the cable.
        let (feature_tx, feature_rx) = conduit_transport::presence_channel();
        let pinned = adb_serial.is_some();
        // The phone clipboard watcher needs adb too; without it Auto-Sync stays inert.
        let launcher: Option<Arc<dyn AgentLauncher>> = match (&adb_path, &adb_serial) {
            (Some(path), serial) => Some(Arc::new(
                AdbAgentLauncher::new(path.clone(), serial.clone(), AdbCliHooks::DEFAULT_PACKAGE)
                    .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?
                    .with_presence(feature_rx),
            )),
            (None, _) => None,
        };
        // One watcher decides whether the paired phone is on USB; the hooks use its serial and
        // the tunnel uses it to upgrade to USB, fail over to Wi-Fi and skip dead USB attempts.
        let (presence_tx, presence_rx) = conduit_transport::presence_channel();
        let hooks: Arc<dyn AdbHooks> = match &adb_path {
            Some(path) => Arc::new(
                AdbCliHooks::new(path.clone(), adb_serial, AdbCliHooks::DEFAULT_PACKAGE, COMPANION_PORT)
                    .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?
                    .with_presence(presence_rx.clone()),
            ),
            None => Arc::new(NoopHooks),
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("conduit-net")
            .enable_all()
            .build()
            .map_err(|e| ConduitError::Transport { message: e.to_string() })?;
        let (handle, usb_watch) = {
            let _guard = runtime.enter();
            let mut config = TransportConfig::new(port, secret);
            config.usb_policy = policy;
            config.usb_pinned = pinned;
            config.usb_feature_presence = Some(feature_tx);
            // Presence only exists with a watcher; without adb the tunnel behaves as before.
            let watch = adb_path.map(|path| {
                config.usb_presence = Some(presence_rx);
                conduit_transport::spawn_adb_usb_watch(path, AdbCliHooks::DEFAULT_PACKAGE.to_owned(), presence_tx)
            });
            (TransportHandle::spawn_with_clipboard(config, hooks, launcher), watch)
        };
        let vfs = Arc::new(CachingVfs::new(Arc::new(TunnelVfsBackend::new(handle.clone()))));
        Ok(Arc::new(Self {
            runtime: Some(runtime),
            handle,
            hide_sensitive_apps: Arc::new(AtomicBool::new(true)),
            vfs,
            transfers: Arc::new(TransferHistory::default()),
            webdav: Mutex::new(None),
            adb_bridge: Mutex::new(None),
            usb_watch,
            shut_down: AtomicBool::new(false),
        }))
    }

}

/// Rust-only reads (tests and `examples/rtt_probe.rs`); Swift uses `subscribe_session`.
impl ConduitClient {
    /// The current session snapshot.
    pub fn session(&self) -> SessionSnapshot {
        SessionSnapshot::from(&self.handle.session())
    }

    /// Why the last attempt failed (cleared once the tunnel is `Active`).
    pub fn connection_problem(&self) -> Option<ConnectionProblem> {
        self.handle.last_error().as_ref().map(ConnectionProblem::from)
    }

    pub(crate) fn handle(&self) -> &TransportHandle {
        &self.handle
    }

    pub(crate) fn runtime(&self) -> Option<&Runtime> {
        // Stays available after `shutdown()` (subscribing then still starts no-op tasks, and RPCs
        // fail with `NotConnected` once the tunnel ends); `None` only inside `Drop`.
        self.runtime.as_ref()
    }

    fn stop_all(&self) {
        if let Some(w) = &self.usb_watch {
            w.stop();
        }
        let webdav = conduit_transport::lock(&self.webdav).take();
        drop(webdav);
        // Stop the ADB bridge while its runtime still exists.
        let bridge = conduit_transport::lock(&self.adb_bridge).take();
        drop(bridge);
        self.handle.disconnect();
    }
}

/// A subscription's task. Empty only while the client itself is being dropped (its runtime is
/// gone), so subscribing then starts nothing instead of panicking in `tokio::spawn` (audit 4.1:
/// the nine `None => tokio::spawn(async {})` arms collapsed into this one place).
pub(crate) struct FeedTask(Option<tokio::task::AbortHandle>);

impl FeedTask {
    pub(crate) fn new(handle: Option<tokio::task::AbortHandle>) -> Self {
        Self(handle)
    }

    pub(crate) fn abort(&self) {
        if let Some(h) = &self.0 {
            h.abort();
        }
    }
}

impl ConduitClient {
    pub(crate) fn spawn_feed<F>(&self, fut: F) -> FeedTask
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        FeedTask(self.runtime().map(|rt| rt.spawn(fut).abort_handle()))
    }
}

impl Drop for ConduitClient {
    fn drop(&mut self) {
        self.stop_all();
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_is_idempotent_and_refuses_later_calls() {
        let client = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        assert!(!client.is_shut_down());
        assert!(client.runtime().is_some());
        client.shutdown();
        client.shutdown();
        assert!(client.is_shut_down());
        // Subscribing after shutdown must not panic (the runtime is still there for no-op tasks).
        let sub = client.subscribe_session(Arc::new(NoopSession));
        sub.cancel();
    }

    struct Snapshots(std::sync::Mutex<Vec<SessionSnapshot>>);
    impl SessionListener for Snapshots {
        fn on_session(&self, snapshot: SessionSnapshot) {
            if let Ok(mut v) = self.0.lock() {
                v.push(snapshot);
            }
        }
    }

    #[test]
    fn subscribe_session_delivers_the_current_snapshot_first() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let sink = Arc::new(Snapshots(Default::default()));
        let sub = c.subscribe_session(sink.clone());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while sink.0.lock().map(|v| v.is_empty()).unwrap_or(true) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        sub.cancel();
        let got = sink.0.lock().expect("lock").clone();
        assert_eq!(
            got.first(),
            Some(&SessionSnapshot {
                state: ConnState::Disconnected,
                route: ActiveRoute::Disconnected,
                epoch: 0,
                peer: None,
                problem: None,
            })
        );
    }

    #[test]
    fn snapshot_conversion_keeps_every_field() {
        let t = conduit_transport::SessionSnapshot {
            state: ConnectionState::Active,
            route: Some(TransportRoute::UsbLoopback),
            epoch: 3,
            peer: Some(conduit_protocol::HelloInfo {
                protocol_version: 3,
                sdk_int: 36,
                app_version: "1.0".into(),
                device_model: "Pixel".into(),
                features: None,
            }),
            problem: Some(TransportError::Timeout),
        };
        let f = SessionSnapshot::from(&t);
        assert_eq!((f.state, f.route, f.epoch), (ConnState::Active, ActiveRoute::Usb, 3));
        assert_eq!(f.peer.map(|p| (p.sdk_int, p.device_model)), Some((36, "Pixel".to_owned())));
        assert_eq!(f.problem, Some(ConnectionProblem::PhoneUnreachable));
    }

    struct NoopSession;
    impl SessionListener for NoopSession {
        fn on_session(&self, _snapshot: SessionSnapshot) {}
    }

    #[test]
    fn rejects_short_secret() {
        assert!(matches!(
            ConduitClient::new(vec![0; 4], 27777, None, None),
            Err(ConduitError::InvalidArgument { .. })
        ));
    }

    #[test]
    fn classifies_connection_problems() {
        use std::io::ErrorKind as K;
        assert_eq!(ConnectionProblem::from(&TransportError::Io(K::HostUnreachable)), ConnectionProblem::LocalNetworkBlocked);
        assert_eq!(ConnectionProblem::from(&TransportError::Io(K::NetworkUnreachable)), ConnectionProblem::LocalNetworkBlocked);
        assert_eq!(ConnectionProblem::from(&TransportError::Io(K::AddrNotAvailable)), ConnectionProblem::NoLanAddress);
        assert_eq!(ConnectionProblem::from(&TransportError::Io(K::ConnectionRefused)), ConnectionProblem::ConnectionRefused);
        assert_eq!(ConnectionProblem::from(&TransportError::Timeout), ConnectionProblem::PhoneUnreachable);
        assert_eq!(
            ConnectionProblem::from(&TransportError::Protocol(conduit_protocol::ProtocolError::AuthFailed)),
            ConnectionProblem::AuthRejected
        );
        assert_eq!(ConnectionProblem::from(&TransportError::Hook(conduit_transport::HookError::Timeout)), ConnectionProblem::UsbUnavailable);
        assert_eq!(ConnectionProblem::from(&TransportError::PhonePaused), ConnectionProblem::PausedOnPhone);
        assert_eq!(
            ConnectionProblem::from(&TransportError::Protocol(conduit_protocol::ProtocolError::PeerPaused)),
            ConnectionProblem::PausedOnPhone
        );
        assert_eq!(ConnectionProblem::from(&TransportError::PhoneOff), ConnectionProblem::TurnedOffOnPhone);
        assert!(matches!(ConnectionProblem::from(&TransportError::Closed), ConnectionProblem::Other { .. }));
    }

    struct Sink(std::sync::Mutex<Vec<ClipboardPushEvent>>);
    impl ClipboardListener for Sink {
        fn on_clipboard(&self, event: ClipboardPushEvent) {
            if let Ok(mut v) = self.0.lock() {
                v.push(event);
            }
        }
    }

    #[test]
    fn clipboard_autosync_and_subscription_are_inert_while_disconnected() {
        let c = ConduitClient::new(vec![7; 32], 27777, Some("/nonexistent/adb".into()), None).expect("client");
        let sink = Arc::new(Sink(Default::default()));
        let sub = c.subscribe_clipboard(sink.clone());
        c.set_clipboard_autosync(true);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(sink.0.lock().map(|v| v.is_empty()).unwrap_or(false));
        c.set_clipboard_autosync(false);
        sub.cancel();
        let dbg = format!("{:?}", ClipboardPushEvent::Text { text: "secret".into() });
        assert!(!dbg.contains("secret"));
        assert!(matches!(
            ConduitClient::new(vec![7; 32], 27777, Some("adb".into()), Some("a; b".into())),
            Err(ConduitError::InvalidArgument { .. })
        ));
    }

    #[test]
    fn starts_disconnected() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let s = c.session();
        assert_eq!(s.state, ConnState::Disconnected);
        assert_eq!(s.route, ActiveRoute::Disconnected);
        assert_eq!(s.epoch, 0);
        assert!(s.peer.is_none() && s.problem.is_none());
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe() {
        assert_send_sync::<ConduitClient>();
        assert_send_sync::<StateSubscription>();
        assert_send_sync::<ConnState>();
        assert_send_sync::<NotificationSubscription>();
        assert_send_sync::<ClipboardSubscription>();
        assert_send_sync::<ClipboardPushEvent>();
        assert_send_sync::<NotificationEvent>();
        assert_send_sync::<PermissionsState>();
        assert_send_sync::<PhoneLanStatus>();
        assert_send_sync::<TransportMode>();
        assert_send_sync::<LanEndpoint>();
        assert_send_sync::<ActiveRoute>();
        assert_send_sync::<SessionSnapshot>();
        assert_send_sync::<PairingSessionHandle>();
        assert_send_sync::<LanPairingResult>();
    }

    #[test]
    fn route_config_validates_endpoints_and_modes() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        assert_eq!(c.transport_mode(), TransportMode::Auto);
        assert_eq!(c.session().route, ActiveRoute::Disconnected);

        assert!(matches!(
            c.set_lan_endpoints(vec![LanEndpoint { host: "8.8.8.8".into(), port: 27777 }]),
            Err(ConduitError::InvalidArgument { .. })
        ));
        assert!(matches!(
            c.set_lan_endpoints(vec![LanEndpoint { host: "192.168.1.50".into(), port: 0 }]),
            Err(ConduitError::InvalidArgument { .. })
        ));
        assert!(c
            .set_lan_endpoints(vec![LanEndpoint { host: "192.168.1.50".into(), port: 27777 }])
            .is_ok());

        c.set_transport_mode(TransportMode::WifiOnly);
        assert_eq!(c.transport_mode(), TransportMode::WifiOnly);
    }

    fn record(pkg: &str) -> NotificationRecord {
        NotificationRecord {
            key: "k".into(),
            package: pkg.into(),
            app_label: "App".into(),
            id: 1,
            tag: None,
            post_time_ms: 5,
            is_ongoing: false,
            is_sensitive: false,
            is_media: false,
            is_silent: false,
            is_alerting: false,
            is_call: false,
            live: None,
            title: "Bank".into(),
            text: "Your OTP is 7731".into(),
            actions: vec![],
        }
    }

    #[test]
    fn a_caller_comes_from_the_newest_call_alert_and_never_from_a_hidden_one() {
        let alert = |is_call, at, title: &str| {
            let r = NotificationRecord { is_call, post_time_ms: at, title: title.into(), ..record("org.example.calls") };
            NotificationItem::from_record(r, true)
        };
        let list = vec![alert(true, 1, "Ana"), alert(true, 2, "Ben"), alert(false, 3, "A chat")];
        assert_eq!(caller_name(list).as_deref(), Some("Ben"));
        assert_eq!(caller_name(vec![alert(false, 3, "A chat")]), None);
        let hidden = NotificationRecord { is_call: true, is_sensitive: true, ..record("org.example.calls") };
        assert_eq!(caller_name(vec![NotificationItem::from_record(hidden, true)]), None);
    }

    #[test]
    fn silent_and_ongoing_flags_cross_ffi() {
        let mut r = record("android");
        r.is_silent = true;
        let item = NotificationItem::from_record(r, false);
        assert!(item.is_silent);
        assert!(!item.is_ongoing);
        assert!(!NotificationItem::from_record(record("android"), false).is_silent);
    }

    #[test]
    fn a_running_one_gets_this_computers_clock_and_hides_its_words() {
        let live = |short: &str, permille| conduit_protocol::Live {
            kind: conduit_protocol::LiveKind::Timer,
            permille,
            clock_ms: Some(60_000),
            counts_down: true,
            short: short.into(),
        };
        let l = LiveItem::new(live("1 min", Some(conduit_protocol::Live::UNDER_WAY)), 1_000, false);
        assert_eq!((l.clock_at_ms, l.permille, l.is_under_way, l.short.as_str()), (Some(61_000), None, true, "1 min"));
        let hidden = NotificationRecord { live: Some(live("Gate 12", Some(5))), ..record("com.chase.bank") };
        let l = NotificationItem::from_record(hidden, true).live.unwrap();
        assert!(l.short.is_empty() && l.permille == Some(5));
    }

    #[test]
    fn items_are_redacted_before_crossing_ffi() {
        let shown = NotificationItem::from_record(record("com.google.android.apps.messaging"), true);
        assert_eq!(shown.otp.as_deref(), Some("7731"));
        let hidden = NotificationItem::from_record(record("com.chase.bank"), true);
        assert!(hidden.redacted && hidden.title.is_empty() && hidden.text.is_empty() && hidden.otp.is_none());
    }

    #[test]
    fn notification_calls_validate_and_fail_offline() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        assert!(c.hide_sensitive_apps());
        c.set_hide_sensitive_apps(false);
        assert!(!c.hide_sensitive_apps());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(
                c.reply_notification(String::new(), "x".into()).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
            assert!(matches!(
                c.reply_notification("k".into(), "  ".into()).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
            assert!(matches!(c.dismiss_notification("k".into()).await, Err(ConduitError::NotConnected)));
        });
    }
}
