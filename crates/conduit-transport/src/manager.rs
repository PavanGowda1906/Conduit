use crate::clipboard::{
    supervise_with_route, AgentLauncher, ClipboardShared, ShellClipboardWatcher, SupervisorConfig,
    SupervisorInputs,
};
use crate::dial::{self, Cable};
use crate::config::{LanEndpoint, SessionSecret, TransportConfig, TransportMode, TransportRoute};
use crate::error::TransportError;
use crate::hooks::{AdbHooks, HookError};
use crate::io::{client_handshake_finish, client_handshake_start, read_encrypted_frame};
use crate::lanes::{spawn_writer, Lanes};
use crate::media::MediaQueue;
use crate::state::{Backoff, ConnectionState, SessionSnapshot};
use crate::usb_gate::{UsbCable, UsbGate, UsbPolicy};
use crate::usb_watch::UsbPresence;
use conduit_protocol::{
    is_allowed_lan_ip, AdbBridgeStatus, ClientHandshake, Frame, FrameKind, HelloInfo,
    ProtocolError, Push, RpcRequest, RpcResponse, SessionCipher, MAX_PAYLOAD, METHOD_SYS_HELLO,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::convert::Infallible;
use std::future::Future;
use std::net::IpAddr;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

type PingReply = oneshot::Sender<Result<Duration, TransportError>>;
type CallReply = oneshot::Sender<Result<RpcResponse, TransportError>>;

enum Command {
    Connect,
    Disconnect,
    ModeChanged,
    EndpointsChanged,
    /// R-06: the Mac just woke. Prove the session with a short deadline instead of the normal
    /// ping timeout; when not connected, end a backoff wait at once.
    Probe,
    /// Dial the phone again over the network as it is now, once nothing would be cut.
    Redial,
    Ping(PingReply),
    Call { method: String, body: Vec<u8>, reply: CallReply },
}

enum Pending {
    Ping { sent: Instant, reply: Option<PingReply> },
    Call(CallReply),
    Hello,
}

enum Interrupt {
    Disconnect,
    Shutdown,
    RetryRoute,
}

enum CycleEnd {
    Interrupted(Interrupt),
    Failed(TransportError),
    /// Auto mode moved a live Wi-Fi session onto USB: carry on with this stream, no reconnect.
    Upgraded { stream: TcpStream, cipher: SessionCipher, held: VecDeque<Command> },
}

/// The phone said no (bad key, paused, turned off): another route would get the same answer.
fn is_refusal(e: &TransportError) -> bool {
    matches!(
        e,
        TransportError::PhoneOff
            | TransportError::PhonePaused
            | TransportError::Protocol(ProtocolError::AuthFailed | ProtocolError::PeerPaused | ProtocolError::PeerRejected(_))
    )
}

/// The phone's user pressed "Disconnect" there. No key was checked, so asking again is no failed login.
fn is_paused(e: &TransportError) -> bool {
    matches!(e, TransportError::PhonePaused | TransportError::Protocol(ProtocolError::PeerPaused))
}

/// The phone answered, but this key is not its key: a phone paired again (or with another
/// computer), or a different phone altogether. Unlike a paused phone this can depend on the route:
/// the cable may carry another phone than the one on Wi-Fi, and a remembered address may have
/// been handed to another device.
fn is_wrong_key(e: &TransportError) -> bool {
    matches!(
        e,
        TransportError::Protocol(ProtocolError::AuthFailed)
            | TransportError::Protocol(ProtocolError::PeerRejected(BAD_PROOF))
    )
}

const BAD_PROOF: u8 = conduit_protocol::AuthErrorCode::BadProof as u8;

/// Addresses that rejected this key. Each is left alone for a while
/// ([`TransportConfig::refused_lan_wait_min`], doubling up to
/// [`TransportConfig::refused_lan_wait_max`]): the phone counts wrong keys per source address and
/// locks the source out after five of them, which would also lock out the right key later.
type LanRefusals = Arc<Mutex<HashMap<LanEndpoint, LanRefusal>>>;

struct LanRefusal {
    at: Instant,
    /// How long this refusal counts; the next one counts twice as long.
    wait: Duration,
    /// `wait`, or less after [`recheck_refused`].
    recheck_after: Duration,
}

impl LanRefusal {
    fn is_over(&self) -> bool {
        self.at.elapsed() >= self.recheck_after
    }
}

/// An address says nothing about which phone is behind it now: after a network change the same
/// one (a hotspot's gateway) can be this client's phone. The addresses `which` names get one more
/// try as soon as the shortest wait since their last refusal is over; a new refusal goes on
/// doubling where it was.
fn recheck_refused(refused: &LanRefusals, shortest: Duration, which: impl Fn(&LanEndpoint) -> bool) {
    for (ep, r) in crate::lock(refused).iter_mut() {
        if which(ep) {
            r.recheck_after = r.recheck_after.min(shortest);
        }
    }
}

fn wrong_key() -> TransportError {
    TransportError::Protocol(ProtocolError::PeerRejected(BAD_PROOF))
}

/// The other side closed the connection instead of answering.
fn hung_up(e: &TransportError) -> bool {
    use std::io::ErrorKind as K;
    matches!(e, TransportError::Closed | TransportError::Io(K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe))
}

fn no_phone_on_usb() -> TransportError {
    TransportError::Hook(HookError::NoPhone)
}

type UpgradeDial<'a> = Pin<Box<dyn Future<Output = Result<(TcpStream, SessionCipher), TransportError>> + Send + 'a>>;
type UpgradePrep<'a> = Pin<Box<dyn Future<Output = Result<(TcpStream, ClientHandshake, Frame), TransportError>> + Send + 'a>>;

fn reject_aborted(cmd: Command) {
    match cmd {
        Command::Ping(r) => {
            let _ = r.send(Err(TransportError::Aborted));
        }
        Command::Call { reply, .. } => {
            let _ = reply.send(Err(TransportError::Aborted));
        }
        Command::Connect | Command::Disconnect | Command::ModeChanged | Command::EndpointsChanged | Command::Probe | Command::Redial => {}
    }
}

/// Sends the handshake proof on a prepared USB socket and reads the phone's answer. The phone
/// replaces the current control session as it accepts the proof.
async fn finish_usb_upgrade(
    mut stream: TcpStream,
    hs: ClientHandshake,
    proof: Frame,
    timeout: Duration,
) -> Result<(TcpStream, SessionCipher), TransportError> {
    tokio::time::timeout(timeout, async {
        let cipher = client_handshake_finish(&mut stream, hs, &proof).await?;
        Ok((stream, cipher))
    })
    .await
    .map_err(|_| TransportError::Timeout)?
}

/// Keeps the tunnel from switching routes under it: held for the whole of a file transfer
/// (first byte through the final commit), so an Auto-mode USB upgrade waits until it is done.
/// The phone discards staged uploads of a replaced session, so this is not optional for writes.
#[must_use = "the transfer counts as running only while the guard lives"]
pub struct BusyGuard(Arc<AtomicUsize>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct RouteSettings {
    mode: TransportMode,
    endpoints: Vec<LanEndpoint>,
}

fn normalize_endpoints(endpoints: Vec<LanEndpoint>) -> Result<Vec<LanEndpoint>, TransportError> {
    let mut seen = HashSet::with_capacity(endpoints.len());
    let mut out = Vec::with_capacity(endpoints.len());
    for ep in endpoints {
        if ep.port == 0 || !is_allowed_lan_ip(ep.host) {
            return Err(TransportError::Protocol(ProtocolError::InvalidPairingUri(
                "LAN endpoint must have non-zero port and loopback/private/link-local IP",
            )));
        }
        if seen.insert((ep.host, ep.port)) {
            out.push(ep);
        }
    }
    Ok(out)
}

/// Deadline for phone operations whose work grows with the data, not the request: a recursive
/// delete of a large folder, a move, a full-storage summary or search can legitimately run for
/// minutes on the phone. Still bounded, so a stuck phone frees the caller eventually.
pub const LONG_RPC_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// The deadline [`TransportHandle::call`] applies to `method`.
pub(crate) fn default_deadline(method: &str, default: Duration) -> Duration {
    use conduit_protocol::vfs::{METHOD_VFS_DELETE, METHOD_VFS_RENAME, METHOD_VFS_SEARCH, METHOD_VFS_STORAGE_SUMMARY};
    match method {
        METHOD_VFS_DELETE | METHOD_VFS_RENAME | METHOD_VFS_SEARCH | METHOD_VFS_STORAGE_SUMMARY => {
            default.max(LONG_RPC_TIMEOUT)
        }
        _ => default,
    }
}

/// Cheap, cloneable, thread-safe handle to the connection manager task.
#[derive(Clone)]
pub struct TransportHandle {
    cmd: mpsc::UnboundedSender<Command>,
    /// State, route, epoch, peer and last problem as one atomically replaced value (R-02).
    session: watch::Receiver<SessionSnapshot>,
    mode: watch::Sender<TransportMode>,
    route_settings: Arc<Mutex<RouteSettings>>,
    lan_refused: LanRefusals,
    refused_lan_wait_min: Duration,
    push: broadcast::Sender<Arc<Push>>,
    /// Desired state of the phone screenshot watcher; the feed re-arms it after a reconnect.
    screenshot_enabled: watch::Sender<bool>,
    pub(crate) clip: Arc<ClipboardShared>,
    /// Phone -> Mac video, filled by the session reader without ever blocking it.
    media: Arc<MediaQueue>,
    /// The session secret, for the separate `AdbBridge` sessions. Never logged or exposed;
    /// wiped when the last handle goes.
    pub(crate) secret: Arc<SessionSecret>,
    /// Default deadline of [`call`](Self::call) and [`ping`](Self::ping).
    rpc_timeout: Duration,
    /// Latest known phone bridge status: from `sys.hello`, `adb.bridge.state` pushes and
    /// `adb.bridge.*` replies. `None` until a phone that supports the bridge has said hello.
    pub(crate) adb_bridge: Arc<watch::Sender<Option<AdbBridgeStatus>>>,
    /// The watcher's raw answer (whichever phone it is).
    presence: watch::Receiver<UsbPresence>,
    /// Whose phone that is, and what may address it.
    gate: Arc<UsbGate>,
    busy: Arc<AtomicUsize>,
    route_hold: Arc<AtomicBool>,
    /// The network cable every LAN dial tries first.
    pub(crate) cable: Cable,
    /// This computer's own address on the last LAN connection.
    lan_local: Arc<Mutex<Option<IpAddr>>>,
}

impl TransportHandle {
    /// Spawns the manager on the current tokio runtime. The tunnel stays idle until `connect`.
    /// The task ends when every handle is dropped.
    pub fn spawn(config: TransportConfig, hooks: Arc<dyn AdbHooks>) -> Self {
        Self::spawn_with_clipboard(config, hooks, None)
    }

    /// Like [`spawn`](Self::spawn), plus a supervised phone -> Mac clipboard watcher started with
    /// `launcher` while the tunnel is `Active` and clipboard Auto-Sync is enabled.
    pub fn spawn_with_clipboard(
        config: TransportConfig,
        hooks: Arc<dyn AdbHooks>,
        launcher: Option<Arc<dyn AgentLauncher>>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (session_tx, session_rx) = watch::channel(SessionSnapshot::default());
        let initial_mode = config.mode;
        let (mode_tx, _) = watch::channel(initial_mode);
        let initial_endpoints = normalize_endpoints(
            config
                .lan_endpoints
                .iter()
                .filter(|ep| ep.port != 0 && is_allowed_lan_ip(ep.host))
                .cloned()
                .collect(),
        )
        .unwrap_or_default();
        let route_settings = Arc::new(Mutex::new(RouteSettings {
            mode: initial_mode,
            endpoints: initial_endpoints,
        }));
        let (push_tx, _) = broadcast::channel(256);
        let (screenshot_tx, _screenshot_rx) = watch::channel(false);
        let media = Arc::new(MediaQueue::default());
        let secret = Arc::new(config.secret.clone());
        let rpc_timeout = config.rpc_timeout;
        let adb_bridge = Arc::new(watch::channel(None).0);
        crate::bridge::track_status(session_rx.clone(), push_tx.subscribe(), Arc::clone(&adb_bridge));
        // Without a watcher presence stays Unknown; keep a sender so `changed()` never errors.
        let (presence_keep, presence) = match config.usb_presence.clone() {
            Some(rx) => (None, rx),
            None => {
                let (tx, rx) = watch::channel(UsbPresence::Unknown);
                (Some(tx), rx)
            }
        };
        let gate = UsbGate::new(
            presence.borrow().clone(),
            config.usb_policy.clone(),
            config.usb_pinned,
            config.usb_feature_presence.clone(),
        );
        tokio::spawn(UsbGate::follow(Arc::downgrade(&gate), presence.clone()));
        let busy = Arc::new(AtomicUsize::new(0));
        let route_hold = Arc::new(AtomicBool::new(false));
        let lan_refused = LanRefusals::default();
        let refused_lan_wait_min = config.refused_lan_wait_min;
        let cable = Cable::default();
        let lan_local = Arc::new(Mutex::new(None));
        let shared = Shared {
            cable: cable.clone(),
            lan_local: Arc::clone(&lan_local),
            route_hold: Arc::clone(&route_hold),
            ended_on_usb: AtomicBool::new(false),
            session_tx,
            presence: gate.tunnel(),
            _presence_keep: presence_keep,
            gate: Arc::clone(&gate),
            lan_refused: Arc::clone(&lan_refused),
            busy: Arc::clone(&busy),
            media: Arc::clone(&media),
            config,
            hooks,
            route_settings: Arc::clone(&route_settings),
            push_tx: push_tx.clone(),
        };
        tokio::spawn(shared.run(cmd_rx));
        let clip = Arc::new(ClipboardShared::new());
        if let Some(launcher) = launcher {
            let watcher = ShellClipboardWatcher::new(launcher, Arc::clone(&clip.guard), clip.events.clone())
                .with_bridge_serial(clip.bridge_serial.subscribe());
            tokio::spawn(supervise_with_route(
                SupervisorInputs {
                    session: session_rx.clone(),
                    autosync: clip.autosync.subscribe(),
                    route_aware: true,
                    bridge: Some(clip.bridge_serial.subscribe()),
                    usb: Some(gate.feature()),
                },
                watcher,
                SupervisorConfig::default(),
            ));
        }
        Self {
            cmd: cmd_tx,
            session: session_rx,
            mode: mode_tx,
            route_settings,
            lan_refused,
            refused_lan_wait_min,
            push: push_tx,
            screenshot_enabled: screenshot_tx,
            clip,
            media,
            secret,
            rpc_timeout,
            adb_bridge,
            presence,
            gate,
            busy,
            route_hold,
            cable,
            lan_local,
        }
    }

    /// Whose phone is on the cable: proven by sessions, never guessed (see `usb_gate`).
    pub fn subscribe_usb_cable(&self) -> watch::Receiver<UsbCable> {
        self.gate.cable()
    }

    /// Replaces what the host knows about USB serials (a phone was paired, unpaired or proven).
    pub fn set_usb_policy(&self, policy: UsbPolicy) {
        self.gate.set_policy(policy);
    }

    /// Counts up each time a new authenticated session goes live, including an Auto-mode move
    /// from Wi-Fi to USB that never leaves `Active`. Anything the phone keeps per session
    /// (watches, streams, staged uploads, the flashlight) must be set up again when it changes.
    pub fn session_epoch(&self) -> u64 {
        self.session.borrow().epoch
    }

    /// The whole session as one value (R-02): the current snapshot first, then every change.
    /// State, route, epoch, peer and problem always belong together, so a subscriber never sees
    /// `Active` with an old epoch or route.
    pub fn subscribe_session(&self) -> watch::Receiver<SessionSnapshot> {
        self.session.clone()
    }

    /// The current session snapshot.
    pub fn session(&self) -> SessionSnapshot {
        self.session.borrow().clone()
    }

    /// The USB watcher's view of the paired phone (`Unknown` without a watcher).
    pub fn usb_presence(&self) -> UsbPresence {
        self.presence.borrow().clone()
    }

    pub fn subscribe_usb_presence(&self) -> watch::Receiver<UsbPresence> {
        self.presence.clone()
    }

    /// Transfers currently holding a [`BusyGuard`] (diagnostics and tests).
    pub fn busy_count(&self) -> usize {
        self.busy.load(Ordering::SeqCst)
    }

    /// Something outside the tunnel streams over the current route (scrcpy over the Wi-Fi ADB
    /// bridge): while held, Auto mode does not move the session to USB.
    pub fn set_route_hold(&self, hold: bool) {
        self.route_hold.store(hold, Ordering::SeqCst);
    }

    /// The network cable (its interface index) that new connections to the phone try first; `None`
    /// leaves the way to the system. A live session stays where it is: see
    /// [`redial_when_idle`](Self::redial_when_idle).
    pub fn set_cable(&self, index: Option<NonZeroU32>) {
        self.cable.set(index);
    }

    /// Moves a live LAN session to the network as it is now by connecting again, as soon as no
    /// transfer, stream or call would be cut. Does nothing on USB or while not connected.
    pub fn redial_when_idle(&self) {
        let _ = self.cmd.send(Command::Redial);
    }

    /// This computer's own address on the live LAN session: it names the network that carries it.
    pub fn lan_local_ip(&self) -> Option<IpAddr> {
        matches!(self.active_route(), Some(TransportRoute::LanTcp { .. })).then(|| *crate::lock(&self.lan_local)).flatten()
    }

    /// Marks a transfer as running until the guard is dropped (see [`BusyGuard`]).
    pub fn busy_guard(&self) -> BusyGuard {
        self.busy.fetch_add(1, Ordering::SeqCst);
        BusyGuard(Arc::clone(&self.busy))
    }

    /// The bounded phone -> Mac video queue (one consumer).
    pub fn media_queue(&self) -> &Arc<MediaQueue> {
        &self.media
    }

    /// Whether the phone screenshot watcher should be on. The screenshot feed re-arms it after
    /// every reconnect.
    pub fn screenshot_handoff_enabled(&self) -> bool {
        *self.screenshot_enabled.borrow()
    }

    pub(crate) fn remember_screenshot_handoff(&self, enabled: bool) {
        self.screenshot_enabled.send_replace(enabled);
    }

    /// Start (or keep) maintaining the tunnel, reconnecting automatically.
    pub fn connect(&self) {
        let _ = self.cmd.send(Command::Connect);
    }

    /// Tear the tunnel down and stop reconnecting.
    pub fn disconnect(&self) {
        let _ = self.cmd.send(Command::Disconnect);
    }

    /// R-06: call after the Mac wakes. A live session must answer a ping within
    /// [`PROBE_TIMEOUT`] or it is treated as lost (the phone dropped it while the Mac slept);
    /// a reconnect waiting out its backoff retries at once. Also call it when the network changed:
    /// an address that rejected this key may be this phone's now, so it is asked again soon.
    pub fn probe_now(&self) {
        recheck_refused(&self.lan_refused, self.refused_lan_wait_min, |_| true);
        let _ = self.cmd.send(Command::Probe);
    }

    pub fn state(&self) -> ConnectionState {
        self.session.borrow().state
    }

    /// Active transport route while connected (`None` when not `Active`).
    pub fn active_route(&self) -> Option<TransportRoute> {
        self.session.borrow().route.clone()
    }

    pub fn transport_mode(&self) -> TransportMode {
        *self.mode.borrow()
    }

    /// Replaces the ordered candidate encrypted-LAN endpoints (validated against RFC 1918 /
    /// link-local / ULA / loopback allowlist). Wakes reconnecting/LAN-connect immediately on change.
    pub fn set_lan_endpoints(&self, endpoints: Vec<LanEndpoint>) -> Result<(), TransportError> {
        let normalized = normalize_endpoints(endpoints)?;
        let before = {
            let mut guard = crate::lock(&self.route_settings);
            (guard.endpoints != normalized).then(|| std::mem::replace(&mut guard.endpoints, normalized))
        };
        if let Some(before) = before {
            // Listed anew: somebody else may have the address since it was last tried.
            recheck_refused(&self.lan_refused, self.refused_lan_wait_min, |ep| !before.contains(ep));
            let _ = self.cmd.send(Command::EndpointsChanged);
        }
        Ok(())
    }

    /// Updates USB/Wi-Fi/Auto route preference. Switches away cleanly if the current active route
    /// is incompatible with the new mode.
    pub fn set_transport_mode(&self, mode: TransportMode) {
        let changed = {
            let mut guard = crate::lock(&self.route_settings);
            if guard.mode == mode {
                false
            } else {
                guard.mode = mode;
                true
            }
        };
        if changed {
            self.mode.send_replace(mode);
            let _ = self.cmd.send(Command::ModeChanged);
        }
    }

    /// Every push from the phone, shared (not copied) between subscribers: read it through the
    /// `Arc` (`Foo::from_push(&p)` works as before).
    pub fn subscribe_push(&self) -> broadcast::Receiver<Arc<Push>> {
        self.push.subscribe()
    }

    /// Peer info from `sys.hello`, available while `Active`.
    pub fn peer_info(&self) -> Option<HelloInfo> {
        self.session.borrow().peer.clone()
    }

    /// Why the most recent connection attempt or session failed (cleared on `Active`).
    pub fn last_error(&self) -> Option<TransportError> {
        self.session.borrow().problem.clone()
    }

    /// Sends `PING` and returns the round-trip time. Gives up with `Timeout` after the
    /// configured RPC deadline.
    pub async fn ping(&self) -> Result<Duration, TransportError> {
        let (tx, rx) = oneshot::channel();
        self.cmd.send(Command::Ping(tx)).map_err(|_| TransportError::NotConnected)?;
        tokio::time::timeout(self.rpc_timeout, rx)
            .await
            .map_err(|_| TransportError::Timeout)?
            .map_err(|_| TransportError::Aborted)?
    }

    /// Calls `method` on the phone with the configured default deadline
    /// ([`TransportConfig::rpc_timeout`]). Several calls may be in flight at once; each gets
    /// its own answer.
    pub async fn call(&self, method: &str, body: Vec<u8>) -> Result<RpcResponse, TransportError> {
        self.call_within(default_deadline(method, self.rpc_timeout), method, body).await
    }

    /// [`call`](Self::call) for the common case: the body of a `200`, any other status as
    /// [`TransportError::Remote`]. The one copy of this check (audit 4.1).
    pub(crate) async fn call_ok(&self, method: &str, body: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        let resp = self.call(method, body).await?;
        if resp.status == conduit_protocol::rpc::STATUS_OK {
            Ok(resp.body)
        } else {
            Err(TransportError::Remote(resp.status))
        }
    }

    /// Like [`call`](Self::call) with an explicit deadline. On `Timeout` the call is forgotten:
    /// it is not sent if it was still queued, and a late answer is dropped.
    pub async fn call_within(
        &self,
        limit: Duration,
        method: &str,
        body: Vec<u8>,
    ) -> Result<RpcResponse, TransportError> {
        let (tx, rx) = oneshot::channel();
        self.cmd
            .send(Command::Call { method: method.to_owned(), body, reply: tx })
            .map_err(|_| TransportError::NotConnected)?;
        // Dropping `rx` on timeout closes the reply channel; the manager prunes it from there.
        tokio::time::timeout(limit, rx)
            .await
            .map_err(|_| TransportError::Timeout)?
            .map_err(|_| TransportError::Aborted)?
    }
}

struct AbortOnDrop(JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn reject(cmd: Command) {
    match cmd {
        Command::Ping(r) => {
            let _ = r.send(Err(TransportError::NotConnected));
        }
        Command::Call { reply, .. } => {
            let _ = reply.send(Err(TransportError::NotConnected));
        }
        Command::Connect | Command::Disconnect | Command::ModeChanged | Command::EndpointsChanged | Command::Probe | Command::Redial => {}
    }
}

/// Runs `fut`, returning early on shutdown, disconnect, route mode switch, or (when enabled)
/// updated LAN endpoints. Requests arriving while not `Active` are rejected.
async fn interruptible<T>(
    cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
    interrupt_on_endpoints: bool,
    fut: impl Future<Output = T>,
) -> Result<T, Interrupt> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            out = &mut fut => return Ok(out),
            cmd = cmd_rx.recv() => match cmd {
                None => return Err(Interrupt::Shutdown),
                Some(Command::Disconnect) => return Err(Interrupt::Disconnect),
                Some(Command::ModeChanged) => return Err(Interrupt::RetryRoute),
                Some(Command::EndpointsChanged) if interrupt_on_endpoints => {
                    return Err(Interrupt::RetryRoute);
                }
                Some(Command::EndpointsChanged) => {}
                // After a wake, a backoff wait (or a dial to addresses from before the sleep)
                // starts over at once.
                Some(Command::Probe) if interrupt_on_endpoints => return Err(Interrupt::RetryRoute),
                Some(Command::Probe) => {}
                // Not connected yet: the next dial goes the new way anyway.
                Some(Command::Redial) => {}
                Some(other) => reject(other),
            },
        }
    }
}

fn step<T>(r: Result<Result<T, TransportError>, Interrupt>) -> Result<T, CycleEnd> {
    match r {
        Err(i) => Err(CycleEnd::Interrupted(i)),
        Ok(Err(e)) => Err(CycleEnd::Failed(e)),
        Ok(Ok(v)) => Ok(v),
    }
}

fn hook_result(r: Result<Result<(), HookError>, tokio::time::error::Elapsed>) -> Result<(), TransportError> {
    match r {
        Err(_) => Err(TransportError::Timeout),
        Ok(Err(HookError::PhoneOff)) => Err(TransportError::PhoneOff),
        Ok(Err(HookError::PhonePaused)) => Err(TransportError::PhonePaused),
        Ok(Err(e)) => Err(TransportError::Hook(e)),
        Ok(Ok(())) => Ok(()),
    }
}

struct Shared {
    cable: Cable,
    lan_local: Arc<Mutex<Option<IpAddr>>>,
    config: TransportConfig,
    hooks: Arc<dyn AdbHooks>,
    /// The only publisher of state, route, epoch, peer and problem (R-02). Written through
    /// [`Shared::publish`], which replaces the whole value in one step.
    session_tx: watch::Sender<SessionSnapshot>,
    route_settings: Arc<Mutex<RouteSettings>>,
    push_tx: broadcast::Sender<Arc<Push>>,
    media: Arc<MediaQueue>,
    /// The gated presence: `Present` only for a phone that is, or may be, this client's.
    presence: watch::Receiver<UsbPresence>,
    _presence_keep: Option<watch::Sender<UsbPresence>>,
    gate: Arc<UsbGate>,
    lan_refused: LanRefusals,
    busy: Arc<AtomicUsize>,
    route_hold: Arc<AtomicBool>,
    /// The last session that ended ran over USB (an unplug fails over without a wait).
    ended_on_usb: AtomicBool,
}

impl Shared {
    /// Applies `update` to the session snapshot as one atomic replacement. Subscribers are woken
    /// only when something actually changed.
    fn publish(&self, update: impl FnOnce(&mut SessionSnapshot)) {
        self.session_tx.send_if_modified(|s| {
            let before = s.clone();
            update(s);
            debug_assert!(
                before.state.can_transition_to(s.state),
                "illegal transition {:?} -> {:?}",
                before.state,
                s.state
            );
            *s != before
        });
    }

    fn set_state(&self, next: ConnectionState) {
        self.publish(|s| s.state = next);
    }

    /// The session ended (or never started): route and peer go in the same step as `state`.
    fn end_session(&self, next: ConnectionState, problem: Option<TransportError>) {
        self.publish(|s| {
            s.state = next;
            s.route = None;
            s.peer = None;
            if problem.is_some() {
                s.problem = problem;
            }
        });
    }

    fn route_snapshot(&self) -> (TransportMode, Vec<LanEndpoint>) {
        let guard = crate::lock(&self.route_settings);
        (guard.mode, guard.endpoints.clone())
    }

    fn is_current_route_allowed(&self) -> bool {
        let mode = crate::lock(&self.route_settings).mode;
        match (mode, self.session_tx.borrow().route.as_ref()) {
            (TransportMode::UsbOnly, Some(TransportRoute::LanTcp { .. })) => false,
            (TransportMode::WifiOnly, Some(TransportRoute::UsbLoopback)) => false,
            _ => true,
        }
    }

    async fn run(self, mut cmd_rx: mpsc::UnboundedReceiver<Command>) {
        let mut backoff = Backoff::new(self.config.backoff_min, self.config.backoff_max);
        loop {
            // Idle until asked to connect.
            self.end_session(ConnectionState::Disconnected, None);
            loop {
                match cmd_rx.recv().await {
                    None => return,
                    Some(Command::Connect) => break,
                    Some(other) => reject(other),
                }
            }
            backoff.reset();
            self.gate.forget_refusal();
            crate::lock(&self.lan_refused).clear();

            // Maintain the tunnel until the user disconnects.
            loop {
                self.ended_on_usb.store(false, Ordering::SeqCst);
                let end = self.cycle(&mut cmd_rx, &mut backoff).await;
                // A live USB session just lost its cable: go straight to Wi-Fi, no retry wait.
                // (Only USB: a Wi-Fi session ending is never a reason to skip the backoff.)
                let unplugged = self.ended_on_usb.load(Ordering::SeqCst)
                    && *self.presence.borrow() == UsbPresence::Absent
                    && self.route_snapshot().0 == TransportMode::Auto;
                let paused = match end {
                    CycleEnd::Interrupted(Interrupt::Shutdown) => {
                        self.end_session(ConnectionState::Disconnected, None);
                        return;
                    }
                    CycleEnd::Interrupted(Interrupt::Disconnect) => {
                        self.end_session(ConnectionState::Disconnected, None);
                        break;
                    }
                    CycleEnd::Interrupted(Interrupt::RetryRoute) => {
                        self.end_session(ConnectionState::Reconnecting, None);
                        backoff.reset();
                        continue;
                    }
                    CycleEnd::Failed(e) => {
                        let paused = is_paused(&e);
                        self.end_session(ConnectionState::Reconnecting, Some(e));
                        paused
                    }
                    // `cycle` keeps upgraded sessions itself; never seen here.
                    CycleEnd::Upgraded { .. } => continue,
                };
                self.set_state(ConnectionState::Reconnecting);
                let delay = match (unplugged, paused) {
                    (true, _) => Duration::ZERO,
                    (false, true) => self.config.paused_retry,
                    (false, false) => backoff.next_delay(),
                };
                // Plugging the phone in (or pulling it out) ends the wait at once instead of
                // after up to `backoff_max` (`paused_retry`).
                let wake = self.presence_change();
                let wait = async {
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        _ = wake => {}
                    }
                };
                match interruptible(&mut cmd_rx, true, wait).await {
                    Ok(()) => {}
                    Err(Interrupt::Shutdown) => return,
                    Err(Interrupt::Disconnect) => break,
                    Err(Interrupt::RetryRoute) => {
                        backoff.reset();
                    }
                }
            }
        }
    }

    async fn cycle(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        backoff: &mut Backoff,
    ) -> CycleEnd {
        match self.cycle_inner(cmd_rx, backoff).await {
            Err(end) => end,
            Ok(never) => match never {},
        }
    }

    async fn try_usb(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
    ) -> Result<TcpStream, CycleEnd> {
        let cfg = &self.config;

        self.set_state(ConnectionState::EnsuringForward);
        let r = interruptible(cmd_rx, false, async {
            hook_result(tokio::time::timeout(cfg.hook_timeout, self.hooks.ensure_forward(cfg.port)).await)
        })
        .await;
        step(r)?;

        self.set_state(ConnectionState::StartingService);
        let r = interruptible(cmd_rx, false, async {
            hook_result(tokio::time::timeout(cfg.hook_timeout, self.hooks.start_service()).await)
        })
        .await;
        step(r)?;

        self.set_state(ConnectionState::Connecting);
        let r = interruptible(cmd_rx, false, async {
            let stream = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(cfg.addr()))
                .await
                .map_err(|_| TransportError::Timeout)??;
            stream.set_nodelay(true)?;
            Ok(stream)
        })
        .await;
        step(r)
    }

    async fn try_lan(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        endpoints: &[LanEndpoint],
    ) -> Result<(TcpStream, TransportRoute), CycleEnd> {
        let cfg = &self.config;
        self.set_state(ConnectionState::Connecting);
        let candidates: Vec<LanEndpoint> = endpoints
            .iter()
            .filter(|ep| ep.port != 0 && is_allowed_lan_ip(ep.host))
            .cloned()
            .collect();
        let timeout = cfg.lan_connect_timeout;
        let r = interruptible(cmd_rx, true, race_lan(candidates, timeout, &self.cable)).await;
        match r {
            Err(i) => Err(CycleEnd::Interrupted(i)),
            Ok(Ok(won)) => {
                *crate::lock(&self.lan_local) = won.0.local_addr().ok().map(|a| a.ip().to_canonical());
                Ok(won)
            }
            Ok(Err(e)) => Err(CycleEnd::Failed(e)),
        }
    }

    /// Resolves when the USB presence changes (only meaningful in modes that use USB).
    fn presence_change(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut rx = self.presence.clone();
        rx.borrow_and_update();
        let uses_usb = self.route_snapshot().0 != TransportMode::WifiOnly;
        async move {
            if !uses_usb || rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    async fn handshake(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        stream: &mut TcpStream,
    ) -> Result<SessionCipher, CycleEnd> {
        let cfg = &self.config;
        self.set_state(ConnectionState::Handshaking);
        let r = interruptible(cmd_rx, false, async {
            tokio::time::timeout(cfg.handshake_timeout, client_handshake(stream, &cfg.secret))
                .await
                .map_err(|_| TransportError::Timeout)?
        })
        .await;
        step(r)
    }

    async fn cycle_inner(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        backoff: &mut Backoff,
    ) -> Result<Infallible, CycleEnd> {
        let (mode, initial_eps) = self.route_snapshot();
        // The watcher knows the phone is not on USB: do not spend adb calls or seconds on it.
        let usb_absent = *self.presence.borrow() == UsbPresence::Absent;

        let usb_missing = || if self.gate.is_refused() { wrong_key() } else { no_phone_on_usb() };

        match mode {
            TransportMode::UsbOnly => {
                if usb_absent {
                    return Err(CycleEnd::Failed(usb_missing()));
                }
                let mut usb = self.try_usb(cmd_rx).await?;
                let cipher = self.usb_handshake(cmd_rx, &mut usb).await?;
                self.sessions(cmd_rx, usb, cipher, TransportRoute::UsbLoopback, backoff).await
            }
            TransportMode::Auto => {
                let mut usb_err = usb_missing();
                if !usb_absent {
                    match self.try_usb(cmd_rx).await {
                        Ok(mut usb) => match self.usb_handshake(cmd_rx, &mut usb).await {
                            Ok(cipher) => return self.sessions(cmd_rx, usb, cipher, TransportRoute::UsbLoopback, backoff).await,
                            // A dead forward or a stalled phone over USB: Wi-Fi may still work.
                            Err(CycleEnd::Failed(e)) => usb_err = e,
                            Err(other) => return Err(other),
                        },
                        Err(CycleEnd::Failed(e)) => usb_err = e,
                        Err(other) => return Err(other),
                    }
                }
                let (_, latest_eps) = self.route_snapshot();
                // This phone said no over USB: Wi-Fi would only reach the same refusal. Another
                // phone (a rejected key says so, or nobody knows whose the cable is) speaks only
                // for itself: being paused or turned off is answered before any key is checked.
                let final_no = is_refusal(&usb_err) && !is_wrong_key(&usb_err) && !self.gate.may_be_another_phone();
                if latest_eps.is_empty() || final_no {
                    return Err(CycleEnd::Failed(usb_err));
                }
                match self.lan_sessions(cmd_rx, latest_eps, backoff).await {
                    // Nobody on Wi-Fi either: the refusal is what the user can act on.
                    Err(CycleEnd::Failed(e)) if is_refusal(&usb_err) && !is_refusal(&e) => {
                        Err(CycleEnd::Failed(usb_err))
                    }
                    other => other,
                }
            }
            TransportMode::WifiOnly => {
                if initial_eps.is_empty() {
                    return Err(CycleEnd::Failed(TransportError::Io(
                        std::io::ErrorKind::AddrNotAvailable,
                    )));
                }
                self.lan_sessions(cmd_rx, initial_eps, backoff).await
            }
        }
    }

    /// The handshake over the cable; a rejected key closes the cable to this client until it is
    /// plugged in again.
    async fn usb_handshake(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        stream: &mut TcpStream,
    ) -> Result<SessionCipher, CycleEnd> {
        let r = self.handshake(cmd_rx, stream).await;
        if matches!(&r, Err(CycleEnd::Failed(e)) if is_wrong_key(e)) {
            self.gate.key_refused();
        }
        r
    }

    /// Dials the LAN endpoints and runs the session. The first address to answer may belong to
    /// another device (a reassigned address, another phone's hotspot, anything else listening on
    /// the port): the remaining addresses still get their turn, so the fastest impostor cannot
    /// hide the real phone. One that rejects the key is also left alone for a while. "Paused" and
    /// "off" are the phone itself speaking and end the cycle at once.
    async fn lan_sessions(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        mut endpoints: Vec<LanEndpoint>,
        backoff: &mut Backoff,
    ) -> Result<Infallible, CycleEnd> {
        let mut failed = {
            let known = crate::lock(&self.lan_refused);
            let before = endpoints.len();
            endpoints.retain(|ep| known.get(ep).is_none_or(LanRefusal::is_over));
            (endpoints.len() < before).then(wrong_key)
        };
        let mut broken_handshakes = 0;
        loop {
            if endpoints.is_empty() || broken_handshakes >= LAN_HANDSHAKE_TRIES {
                if let Some(e) = failed {
                    return Err(CycleEnd::Failed(e));
                }
            }
            let (mut stream, route) = match (self.try_lan(cmd_rx, &endpoints).await, &failed) {
                (Ok(v), _) => v,
                // Unreachable addresses explain less than the one that answered.
                (Err(CycleEnd::Failed(_)), Some(first)) => return Err(CycleEnd::Failed(first.clone())),
                (Err(e), _) => return Err(e),
            };
            let mut e = match self.handshake(cmd_rx, &mut stream).await {
                Ok(cipher) => {
                    if let TransportRoute::LanTcp { host, port } = &route {
                        crate::lock(&self.lan_refused).remove(&LanEndpoint { host: *host, port: *port });
                    }
                    return self.sessions(cmd_rx, stream, cipher, route, backoff).await;
                }
                Err(CycleEnd::Failed(e)) => e,
                Err(other) => return Err(other),
            };
            if is_paused(&e) || matches!(e, TransportError::PhoneOff) {
                return Err(CycleEnd::Failed(e));
            }
            if let TransportRoute::LanTcp { host, port } = &route {
                // Once it locked this computer out, the phone that refused only hangs up. One that
                // is slow to answer is something else: it can be the right phone, asleep.
                if hung_up(&e) && crate::lock(&self.lan_refused).contains_key(&LanEndpoint { host: *host, port: *port }) {
                    e = wrong_key();
                }
            }
            let wrong = is_wrong_key(&e);
            if let TransportRoute::LanTcp { host, port } = route {
                let ep = LanEndpoint { host, port };
                endpoints.retain(|other| *other != ep);
                if wrong {
                    self.leave_alone(ep);
                }
            }
            if !wrong {
                broken_handshakes += 1;
            }
            // A refusal names the cause; otherwise the first error counts.
            if failed.as_ref().is_none_or(|f| !is_refusal(f) && is_refusal(&e)) {
                failed = Some(e);
            }
        }
    }

    fn leave_alone(&self, ep: LanEndpoint) {
        let mut known = crate::lock(&self.lan_refused);
        let cfg = &self.config;
        let wait = known.get(&ep).map_or(cfg.refused_lan_wait_min, |r| (r.wait * 2).min(cfg.refused_lan_wait_max));
        known.insert(ep, LanRefusal { at: Instant::now(), wait, recheck_after: wait });
    }

    /// Runs the session, and the USB session it may be upgraded to, until one really ends.
    async fn sessions(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        mut stream: TcpStream,
        mut cipher: SessionCipher,
        mut route: TransportRoute,
        backoff: &mut Backoff,
    ) -> Result<Infallible, CycleEnd> {
        let mut held = VecDeque::new();
        loop {
            match self.active(cmd_rx, stream, cipher, route.clone(), backoff, held).await {
                CycleEnd::Upgraded { stream: s, cipher: c, held: h } => {
                    // F-36: the user picked Wi-Fi Only while the upgrade was committing. The phone
                    // already moved to USB, so this session is not used: reconnect on Wi-Fi.
                    if !upgrade_mode_allows_usb(self.route_snapshot().0) {
                        drop((s, c));
                        for cmd in h {
                            reject_aborted(cmd);
                        }
                        self.ended_on_usb.store(false, Ordering::SeqCst);
                        return Err(CycleEnd::Interrupted(Interrupt::RetryRoute));
                    }
                    stream = s;
                    cipher = c;
                    held = h;
                    route = TransportRoute::UsbLoopback;
                }
                end => {
                    // Route and peer are cleared by `run`, together with the next state, so no
                    // subscriber ever sees `Active` without a route.
                    self.ended_on_usb.store(route == TransportRoute::UsbLoopback, Ordering::SeqCst);
                    return Err(end);
                }
            }
        }
    }

    /// Wi-Fi -> USB in Auto mode, first half: everything the tunnel needs is already known to be
    /// in place (the live Wi-Fi session proves the phone service runs and accepts this Mac), so
    /// it only re-arms the forward, dials and exchanges hello / challenge. `start_service` runs
    /// only when nothing answered behind the forward; a refusal (bad key, paused) never does.
    async fn prepare_usb_upgrade(&self) -> Result<(TcpStream, ClientHandshake, Frame), TransportError> {
        let cfg = &self.config;
        hook_result(tokio::time::timeout(cfg.hook_timeout, self.hooks.ensure_forward(cfg.port)).await)?;
        match self.usb_hello().await {
            Ok(v) => Ok(v),
            Err(e) if is_refusal(&e) => Err(e),
            Err(_) => {
                hook_result(tokio::time::timeout(cfg.hook_timeout, self.hooks.start_service()).await)?;
                self.usb_hello().await
            }
        }
    }

    async fn usb_hello(&self) -> Result<(TcpStream, ClientHandshake, Frame), TransportError> {
        let cfg = &self.config;
        tokio::time::timeout(cfg.connect_timeout + cfg.handshake_timeout, async {
            let mut stream = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(cfg.addr()))
                .await
                .map_err(|_| TransportError::Timeout)??;
            stream.set_nodelay(true)?;
            let (hs, proof) = client_handshake_start(&mut stream, &cfg.secret, None).await?;
            Ok((stream, hs, proof))
        })
        .await
        .map_err(|_| TransportError::Timeout)?
    }

    /// Auto mode on Wi-Fi with the phone on USB and nothing in flight that a switch would cut.
    fn upgrade_allowed(&self, on_lan: bool, media_idle: bool) -> bool {
        on_lan
            && media_idle
            && self.route_snapshot().0 == TransportMode::Auto
            && self.presence.borrow().is_present()
            && self.busy.load(Ordering::SeqCst) == 0
            && !self.route_hold.load(Ordering::SeqCst)
    }

    /// Nothing runs on this LAN session that connecting again would cut.
    fn redial_allowed(&self, on_lan: bool, media_idle: bool) -> bool {
        on_lan && media_idle && self.busy.load(Ordering::SeqCst) == 0 && !self.route_hold.load(Ordering::SeqCst)
    }

    async fn active(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        stream: TcpStream,
        cipher: SessionCipher,
        route: TransportRoute,
        backoff: &mut Backoff,
        mut held: VecDeque<Command>,
    ) -> CycleEnd {
        let cfg = &self.config;
        let (mut rd, wr) = stream.into_split();
        // Reader and writer own independent directions so they never contend on a lock.
        let (send_cipher, mut recv_cipher) = cipher.split();
        // The writer task owns the socket's write half: this loop only queues frames, so a slow
        // bulk write never stops it reading responses or answering pings (Task 9).
        let writer = spawn_writer(wr, send_cipher, cfg.ping_timeout);
        let _writer_task = AbortOnDrop(writer.task);
        let lanes = writer.lanes;
        let mut writer_failed = writer.failed;
        let mut writer_alive = true;
        let (frame_tx, mut frame_rx) = mpsc::channel::<Result<Frame, TransportError>>(64);
        // Media frames bypass the control loop: the reader hands them to the drop-oldest queue
        // and only records that bytes arrived, so video never delays PONGs or RPC responses.
        let session_start = Instant::now();
        let media_rx_ms = Arc::new(AtomicU64::new(0));
        let media_seen = Arc::clone(&media_rx_ms);
        let media = Arc::clone(&self.media);
        media.reset();
        let _reader = AbortOnDrop(tokio::spawn(async move {
            loop {
                match read_encrypted_frame(&mut rd, &mut recv_cipher, MAX_PAYLOAD).await {
                    Ok(f) if f.kind == FrameKind::Media => {
                        let ms = u64::try_from(session_start.elapsed().as_millis()).unwrap_or(u64::MAX);
                        media_seen.store(ms, Ordering::Relaxed);
                        // A malformed chunk from the authenticated peer is dropped, not fatal.
                        if let Ok(chunk) = conduit_protocol::MediaChunk::decode_owned(f.payload) {
                            media.push(chunk);
                        }
                    }
                    Ok(f) => {
                        if frame_tx.send(Ok(f)).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = frame_tx.send(Err(e)).await;
                        break;
                    }
                }
            }
        }));

        let on_lan = matches!(route, TransportRoute::LanTcp { .. });
        let on_usb = route == TransportRoute::UsbLoopback;
        // The key was accepted over the cable: that phone is this client's.
        self.gate.set_session_on_usb(on_usb);
        // One step: whoever wakes on `Active` sees this session's route and number with it.
        self.publish(|s| {
            s.route = Some(route);
            s.epoch = s.epoch.wrapping_add(1);
            s.state = ConnectionState::Active;
            s.problem = None;
        });
        backoff.reset();

        let mut pending: HashMap<u32, Pending> = HashMap::new();
        let mut next_id: u32 = 1;
        let mut alloc = move || {
            let id = next_id;
            next_id = if next_id == u32::MAX { 1 } else { next_id + 1 };
            id
        };

        let mut ticker =
            tokio::time::interval_at(tokio::time::Instant::now() + cfg.ping_interval, cfg.ping_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_rx = Instant::now();

        // Auto-mode Wi-Fi -> USB upgrade, make before break:
        // 1. prepare (commands keep flowing): adb forward, connect, hello -> challenge;
        // 2. quiesce (at most `quiesce_timeout`, inside the phone's 3 s pre-auth window): new
        //    calls and pings are held, not refused, until no call is waiting for an answer;
        //    Disconnect and mode changes stay live;
        // 3. finish: send the proof. The phone swaps sessions as it accepts it;
        // 4. drain: read what the old socket still delivers until the phone closes it, then hand
        //    the USB stream (and the held commands) to the next session.
        // Any failure resumes this session, replays the held commands, and retries later with a
        // growing wait. Busy (transfer, live media, bridge streams) never starts one.
        let mut presence = self.presence.clone();
        // F-37: a USB session that starts after the watcher already saw the cable go has no
        // change left to wake on, so check the current value once here.
        let presence_at_start = presence.borrow_and_update().clone();
        let mut presence_alive = true;
        let mut prep: Option<UpgradePrep<'_>> = None;
        let mut prepared: Option<(TcpStream, ClientHandshake, Frame, Instant)> = None;
        let mut finish: Option<UpgradeDial<'static>> = None;
        let mut drained: Option<(TcpStream, SessionCipher, tokio::time::Instant)> = None;
        let mut upgrade_retry = cfg.upgrade_retry_min;
        let mut next_upgrade = Instant::now();
        // The phone closed this socket while the proof's answer was still on its way (F-40):
        // the loop keeps serving events until the finish resolves instead of awaiting it inline.
        let mut reader_done = false;
        // R-06: set by a wake probe; cleared by any frame from the phone.
        let mut probe_deadline: Option<tokio::time::Instant> = None;
        // Asked to move to the network as it is now; done at the first quiet moment.
        let mut redial = false;

        // Introduce ourselves; the answer populates `peer_info`.
        let hello_id = alloc();
        pending.insert(hello_id, Pending::Hello);
        let hello = RpcRequest { id: hello_id, method: METHOD_SYS_HELLO.into(), body: Vec::new() };
        let mut first = match hello.to_frame() {
            Ok(f) => lanes.send(f),
            Err(e) => Err(e.into()),
        };
        if on_usb && presence_at_start == UsbPresence::Absent {
            first = Err(TransportError::Closed);
        }
        // Commands that waited out the previous session's upgrade go first, in order.
        while first.is_ok() {
            let Some(cmd) = held.pop_front() else { break };
            if let Err(CycleEnd::Failed(e)) = self.on_command(cmd, &mut pending, &lanes, &mut alloc) {
                first = Err(e);
            }
        }

        let end = match first {
            Err(e) => CycleEnd::Failed(e),
            Ok(()) => loop {
                let media_idle = || {
                    let media_ms = media_rx_ms.load(Ordering::Relaxed);
                    media_ms == 0
                        || (session_start + Duration::from_millis(media_ms)).elapsed() >= cfg.media_busy_window
                };
                // Prepared and quiet: finish now, unless something got busy meanwhile.
                if prepared.is_some() {
                    // A call whose caller gave up (deadline passed) is not worth waiting for. A
                    // user ping waits like a call (F-39): the upgrade would abort it.
                    let calls_out = pending.values().any(awaits_answer);
                    let late = prepared.as_ref().is_some_and(|p| p.3.elapsed() >= cfg.quiesce_timeout);
                    if !self.upgrade_allowed(on_lan, media_idle()) || (calls_out && late) {
                        prepared = None; // closes the USB socket; the phone never swapped
                        next_upgrade = Instant::now() + upgrade_retry;
                        upgrade_retry = (upgrade_retry * 2).min(cfg.upgrade_retry_max);
                    } else if !calls_out {
                        if let Some((usb, hs, proof, _)) = prepared.take() {
                            finish = Some(Box::pin(finish_usb_upgrade(usb, hs, proof, cfg.handshake_timeout)));
                        }
                    }
                }
                let holding = prepared.is_some() || finish.is_some() || drained.is_some();
                if !holding && !held.is_empty() {
                    // An upgrade was abandoned: serve what waited for it on this session.
                    let mut replay = Ok(());
                    while let Some(cmd) = held.pop_front() {
                        if let Err(e) = self.on_command(cmd, &mut pending, &lanes, &mut alloc) {
                            replay = Err(e);
                            break;
                        }
                    }
                    if let Err(end) = replay {
                        break end;
                    }
                }
                let drain_deadline = drained.as_ref().map(|d| d.2);
                let step: Result<(), CycleEnd> = tokio::select! {
                    frame = frame_rx.recv(), if !reader_done => match frame {
                        None | Some(Err(_)) if drained.is_some() || finish.is_some() => {
                            // The phone swapped and closed this socket: the upgrade is done, or,
                            // when the proof's answer is still on its way, about to be (the
                            // finish branch completes it).
                            match drained.take() {
                                Some((stream, cipher, _)) => Err(CycleEnd::Upgraded { stream, cipher, held: std::mem::take(&mut held) }),
                                None => {
                                    reader_done = true;
                                    Ok(())
                                }
                            }
                        }
                        None => Err(CycleEnd::Failed(TransportError::Closed)),
                        Some(Err(e)) => Err(CycleEnd::Failed(e)),
                        Some(Ok(f)) => {
                            last_rx = Instant::now();
                            probe_deadline = None;
                            let r = self.handle_frame(f, &mut pending, &lanes);
                            // Once the proof is out the phone may be closing this socket: a failed
                            // write is the swap happening, not a lost session.
                            if drained.is_some() || finish.is_some() { Ok(()) } else { r.map_err(CycleEnd::Failed) }
                        }
                    },
                    () = async { if let Some(at) = drain_deadline { tokio::time::sleep_until(at).await } }, if drain_deadline.is_some() => {
                        match drained.take() {
                            Some((stream, cipher, _)) => {
                                // F-40: answers the old socket already delivered still reach
                                // their callers instead of being dropped with the channel.
                                while let Ok(Ok(f)) = frame_rx.try_recv() {
                                    let _ = self.handle_frame(f, &mut pending, &lanes);
                                }
                                Err(CycleEnd::Upgraded { stream, cipher, held: std::mem::take(&mut held) })
                            }
                            None => Ok(()),
                        }
                    },
                    res = async { match prep.as_mut() { Some(f) => f.await, None => std::future::pending().await } }, if prep.is_some() => {
                        prep = None;
                        match res {
                            Ok((usb, hs, proof)) => prepared = Some((usb, hs, proof, Instant::now())),
                            Err(_) => {
                                next_upgrade = Instant::now() + upgrade_retry;
                                upgrade_retry = (upgrade_retry * 2).min(cfg.upgrade_retry_max);
                            }
                        }
                        Ok(())
                    },
                    res = async { match finish.as_mut() { Some(f) => f.await, None => std::future::pending().await } }, if finish.is_some() => {
                        finish = None;
                        match res {
                            // The old socket is already closed: nothing left to drain.
                            Ok((stream, cipher)) if reader_done => {
                                Err(CycleEnd::Upgraded { stream, cipher, held: std::mem::take(&mut held) })
                            }
                            Ok((stream, cipher)) => {
                                drained = Some((stream, cipher, tokio::time::Instant::now() + cfg.drain_timeout));
                                Ok(())
                            }
                            Err(_) if reader_done => Err(CycleEnd::Failed(TransportError::Closed)),
                            Err(e) => {
                                // Another phone is on the cable: stop asking it.
                                if is_wrong_key(&e) {
                                    self.gate.key_refused();
                                }
                                next_upgrade = Instant::now() + upgrade_retry;
                                upgrade_retry = (upgrade_retry * 2).min(cfg.upgrade_retry_max);
                                Ok(())
                            }
                        }
                    },
                    changed = presence.changed(), if presence_alive => {
                        if changed.is_err() {
                            // The watcher is gone: never wake on this branch again.
                            presence_alive = false;
                            Ok(())
                        } else {
                            let now = presence.borrow_and_update().clone();
                            if on_usb && now == UsbPresence::Absent {
                                // The cable is out; adb usually closes the forward at the same
                                // instant, but never wait on it.
                                Err(CycleEnd::Failed(TransportError::Closed))
                            } else {
                                if now.is_present() {
                                    // A fresh plug-in: try at once, not after an old wait.
                                    next_upgrade = Instant::now();
                                    upgrade_retry = cfg.upgrade_retry_min;
                                }
                                Ok(())
                            }
                        }
                    },
                    failed = &mut writer_failed, if writer_alive => {
                        writer_alive = false;
                        // Once the proof is out the phone may be closing this socket: a failed
                        // write is the swap happening, not a lost session.
                        if drained.is_some() || finish.is_some() {
                            Ok(())
                        } else {
                            Err(CycleEnd::Failed(failed.unwrap_or(TransportError::Closed)))
                        }
                    },
                    _ = ticker.tick(), if drained.is_none() && finish.is_none() => {
                        let media_ms = media_rx_ms.load(Ordering::Relaxed);
                        if media_ms > 0 {
                            last_rx = last_rx.max(session_start + Duration::from_millis(media_ms));
                        }
                        // Calls whose callers timed out (R-11) never get an answer to deliver.
                        pending.retain(|_, p| match p {
                            Pending::Call(r) => !r.is_closed(),
                            Pending::Ping { reply: Some(r), sent } => !r.is_closed() || sent.elapsed() < cfg.ping_timeout,
                            _ => true,
                        });
                        if last_rx.elapsed() >= cfg.ping_timeout {
                            Err(CycleEnd::Failed(TransportError::Timeout))
                        } else {
                            let id = alloc();
                            pending.insert(id, Pending::Ping { sent: Instant::now(), reply: None });
                            lanes.send(Frame::ping(id)).map_err(CycleEnd::Failed)
                        }
                    },
                    () = async { if let Some(at) = probe_deadline { tokio::time::sleep_until(at).await } }, if probe_deadline.is_some() => {
                        // Nothing came back since the wake probe: the socket died during sleep.
                        Err(CycleEnd::Failed(TransportError::Timeout))
                    },
                    () = tokio::time::sleep(Duration::from_millis(50)), if prepared.is_some() => Ok(()),
                    cmd = cmd_rx.recv() => match cmd {
                        None => Err(CycleEnd::Interrupted(Interrupt::Shutdown)),
                        Some(Command::Disconnect) => Err(CycleEnd::Interrupted(Interrupt::Disconnect)),
                        Some(Command::Connect) | Some(Command::EndpointsChanged) => Ok(()),
                        Some(Command::Redial) => {
                            redial = true;
                            Ok(())
                        }
                        Some(Command::Probe) if holding => Ok(()),
                        Some(Command::Probe) => {
                            if probe_deadline.is_none() {
                                probe_deadline = Some(tokio::time::Instant::now() + PROBE_TIMEOUT);
                            }
                            let id = alloc();
                            pending.insert(id, Pending::Ping { sent: Instant::now(), reply: None });
                            lanes.send(Frame::ping(id)).map_err(CycleEnd::Failed)
                        }
                        Some(Command::ModeChanged) => {
                            if self.is_current_route_allowed() {
                                Ok(())
                            } else {
                                Err(CycleEnd::Interrupted(Interrupt::RetryRoute))
                            }
                        }
                        // While an upgrade is committing, calls wait for the new session.
                        Some(other) if holding => {
                            held.push_back(other);
                            Ok(())
                        }
                        Some(other) => self.on_command(other, &mut pending, &lanes, &mut alloc),
                    },
                };
                if let Err(end) = step {
                    break end;
                }
                let committing = prepared.is_some() || finish.is_some() || drained.is_some();
                if redial && !committing && self.redial_allowed(on_lan, media_idle()) && !pending.values().any(awaits_answer) {
                    break CycleEnd::Interrupted(Interrupt::RetryRoute);
                }
                // Start preparing an upgrade when allowed; checked after every event (a plug-in,
                // the ping tick that notices a transfer ended, a reply that emptied the queue).
                if prep.is_none() && prepared.is_none() && finish.is_none() && drained.is_none()
                    && Instant::now() >= next_upgrade
                    && self.upgrade_allowed(on_lan, media_idle())
                {
                    prep = Some(Box::pin(self.prepare_usb_upgrade()));
                }
            },
        };

        // Held commands never reached a session that can answer them.
        if !matches!(end, CycleEnd::Upgraded { .. }) {
            for cmd in held.drain(..) {
                reject_aborted(cmd);
            }
        }
        for (_, p) in pending.drain() {
            match p {
                Pending::Ping { reply: Some(r), .. } => {
                    let _ = r.send(Err(TransportError::Aborted));
                }
                Pending::Call(r) => {
                    let _ = r.send(Err(TransportError::Aborted));
                }
                _ => {}
            }
        }
        self.gate.set_session_on_usb(false);
        // Dropping the lanes and the writer task closes the write half (a FIN, as before).
        drop(lanes);
        self.media.reset();
        end
    }

    /// Sends a ping or call on this session (queues it for the writer; never blocks).
    fn on_command(
        &self,
        cmd: Command,
        pending: &mut HashMap<u32, Pending>,
        lanes: &Lanes,
        alloc: &mut impl FnMut() -> u32,
    ) -> Result<(), CycleEnd> {
        match cmd {
            Command::Ping(reply) => {
                if reply.is_closed() {
                    return Ok(());
                }
                let id = alloc();
                pending.insert(id, Pending::Ping { sent: Instant::now(), reply: Some(reply) });
                lanes.send(Frame::ping(id)).map_err(CycleEnd::Failed)
            }
            Command::Call { method, body, reply } => {
                // The caller already gave up (its deadline passed while the call was queued).
                if reply.is_closed() {
                    return Ok(());
                }
                let id = alloc();
                match (RpcRequest { id, method, body }).to_frame() {
                    Err(e) => {
                        let _ = reply.send(Err(e.into()));
                        Ok(())
                    }
                    // Sealing would fail in the writer and take the whole session down with it.
                    Ok(f) if f.payload.len() > MAX_PAYLOAD => {
                        let _ = reply.send(Err(ProtocolError::PayloadTooLarge(f.payload.len()).into()));
                        Ok(())
                    }
                    Ok(f) => {
                        pending.insert(id, Pending::Call(reply));
                        lanes.send(f).map_err(CycleEnd::Failed)
                    }
                }
            }
            Command::Connect | Command::Disconnect | Command::ModeChanged | Command::EndpointsChanged | Command::Probe | Command::Redial => Ok(()),
        }
    }

    fn handle_frame(
        &self,
        frame: Frame,
        pending: &mut HashMap<u32, Pending>,
        lanes: &Lanes,
    ) -> Result<(), TransportError> {
        match frame.kind {
            FrameKind::Ping => lanes.send(Frame::pong(frame.stream_id)),
            FrameKind::Pong => {
                if let Some(Pending::Ping { sent, reply }) = pending.remove(&frame.stream_id) {
                    if let Some(r) = reply {
                        let _ = r.send(Ok(sent.elapsed()));
                    }
                }
                Ok(())
            }
            FrameKind::RpcResponse => {
                // Takes the decrypted buffer as the body: no copy of large responses.
                let resp = RpcResponse::from_frame_owned(frame)?;
                match pending.remove(&resp.id) {
                    Some(Pending::Call(r)) => {
                        let _ = r.send(Ok(resp));
                    }
                    Some(Pending::Hello) if resp.status == conduit_protocol::rpc::STATUS_OK => {
                        // A malformed hello is non-fatal; the tunnel still works.
                        if let Ok(info) = HelloInfo::decode(&resp.body) {
                            self.publish(|s| s.peer = Some(info));
                        }
                    }
                    _ => {}
                }
                Ok(())
            }
            FrameKind::Push => {
                let push = Push::from_frame_owned(frame)?;
                // One allocation shared by every subscriber instead of a deep copy each (R-19).
                let _ = self.push_tx.send(Arc::new(push));
                Ok(())
            }
            FrameKind::RpcRequest => {
                // The host serves no RPCs yet.
                let resp = RpcResponse {
                    id: frame.stream_id,
                    status: conduit_protocol::rpc::STATUS_NOT_FOUND,
                    body: Vec::new(),
                };
                lanes.send(resp.to_frame())
            }
            // Consumed by the reader task; never reaches the control loop.
            FrameKind::Media => Ok(()),
            // Bridge streams belong to an `AdbBridge` session only. Seeing one here means the
            // phone crossed the roles, so fail the control session closed rather than pump bytes.
            FrameKind::Stream
            | FrameKind::AuthHello
            | FrameKind::AuthChallenge
            | FrameKind::AuthOk
            | FrameKind::AuthErr
            | FrameKind::PairHello
            | FrameKind::PairChallenge
            | FrameKind::PairConfirm
            | FrameKind::PairOk
            | FrameKind::PairErr => {
                Err(conduit_protocol::ProtocolError::UnexpectedFrame.into())
            }
        }
    }
}

/// How long a session has to answer the wake probe (R-06).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// A pending entry someone still waits on: a live call or a user ping (F-39). Keepalive pings
/// and the hello are not worth holding an upgrade for.
fn awaits_answer(p: &Pending) -> bool {
    match p {
        Pending::Call(r) => !r.is_closed(),
        Pending::Ping { reply: Some(r), .. } => !r.is_closed(),
        _ => false,
    }
}

/// F-36: an upgrade that finishes after the user left Auto mode is not used.
fn upgrade_mode_allows_usb(mode: TransportMode) -> bool {
    mode != TransportMode::WifiOnly
}

/// Gap between starting successive LAN dials. Earlier (preferred) endpoints get a head start,
/// but a stale address (an old USB-tether IP, a previous network) never holds up a reachable one.
const LAN_DIAL_STAGGER: Duration = Duration::from_millis(250);

/// Handshakes per cycle that may break off (not a wrong key) across the LAN candidates
/// (`lan_sessions`).
const LAN_HANDSHAKE_TRIES: usize = 3;

/// Dials every endpoint, starting one every [`LAN_DIAL_STAGGER`] in preference order, and returns
/// the first that connects. The others are dropped (closing their sockets).
async fn race_lan(
    endpoints: Vec<LanEndpoint>,
    timeout: Duration,
    cable: &Cable,
) -> Result<(TcpStream, TransportRoute), TransportError> {
    if endpoints.is_empty() {
        return Err(TransportError::Io(std::io::ErrorKind::AddrNotAvailable));
    }
    let mut set = tokio::task::JoinSet::new();
    for (i, ep) in endpoints.into_iter().enumerate() {
        let delay = LAN_DIAL_STAGGER * u32::try_from(i).unwrap_or(u32::MAX);
        let cable = cable.clone();
        set.spawn(async move {
            tokio::time::sleep(delay).await;
            let stream = tokio::time::timeout(timeout, dial::connect(ep.socket_addr(), &cable))
                .await
                .map_err(|_| TransportError::Timeout)??;
            stream.set_nodelay(true)?;
            Ok::<_, TransportError>((stream, TransportRoute::LanTcp { host: ep.host, port: ep.port }))
        });
    }
    let mut best: Option<TransportError> = None;
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(Ok(won)) => {
                set.abort_all();
                return Ok(won);
            }
            Ok(Err(e)) => {
                if best.as_ref().is_none_or(|b| lan_error_rank(&e) >= lan_error_rank(b)) {
                    best = Some(e);
                }
            }
            Err(_) => {}
        }
    }
    Err(best.unwrap_or(TransportError::Io(std::io::ErrorKind::AddrNotAvailable)))
}

/// How much a failed LAN dial explains, so racing several endpoints reports the most telling
/// failure instead of whichever finished last. A blocked route (`EHOSTUNREACH`,
/// `ENETUNREACH`, `EPERM`: how macOS Local Network privacy refuses a private address) beats a
/// refusal, which beats a timeout. Otherwise a stale address timing out would hide the one
/// error that tells the user what to fix.
fn lan_error_rank(e: &TransportError) -> u8 {
    use std::io::ErrorKind as K;
    match e {
        TransportError::Io(K::HostUnreachable | K::NetworkUnreachable | K::PermissionDenied) => 3,
        TransportError::Io(K::ConnectionRefused) => 2,
        TransportError::Timeout | TransportError::Io(K::TimedOut) => 1,
        _ => 0,
    }
}

async fn client_handshake(
    stream: &mut TcpStream,
    secret: &[u8],
) -> Result<SessionCipher, TransportError> {
    let (hs, proof) = client_handshake_start(stream, secret, None).await?;
    client_handshake_finish(stream, hs, &proof).await
}

#[cfg(test)]
mod race_tests {
    use super::*;

    /// R-11: operations whose phone-side work scales with the data get the long deadline;
    /// everything else (feeds included) the configured default.
    #[test]
    fn long_running_methods_get_the_long_deadline() {
        let d = Duration::from_secs(30);
        for m in ["vfs.delete", "vfs.rename", "vfs.search", "vfs.storage_summary"] {
            assert_eq!(default_deadline(m, d), LONG_RPC_TIMEOUT, "{m}");
        }
        for m in ["notif.list", "telemetry.get", "vfs.write_chunk", "vfs.read", "sys.hello"] {
            assert_eq!(default_deadline(m, d), d, "{m}");
        }
        assert_eq!(default_deadline("vfs.delete", Duration::from_secs(3600)), Duration::from_secs(3600));
    }
    use std::net::{IpAddr, Ipv4Addr};
    use tokio::net::TcpListener;

    fn ep(port: u16) -> LanEndpoint {
        LanEndpoint { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port }
    }

    /// Windows asks a port that refuses again, and says so only after about two seconds.
    const REFUSAL: Duration = if cfg!(windows) { Duration::from_secs(4) } else { Duration::from_millis(400) };

    async fn closed_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let p = l.local_addr().expect("addr").port();
        drop(l);
        p
    }

    #[tokio::test]
    async fn a_dead_first_endpoint_does_not_block_a_live_one() {
        let live = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let live_port = live.local_addr().expect("addr").port();
        let dead = closed_port().await;
        let (_, route) = race_lan(vec![ep(dead), ep(live_port)], Duration::from_secs(2), &Cable::default()).await.expect("connect");
        assert_eq!(route, TransportRoute::LanTcp { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: live_port });
    }

    #[tokio::test]
    async fn preferred_endpoint_wins_when_both_answer() {
        let a = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let b = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let pa = a.local_addr().expect("addr").port();
        let pb = b.local_addr().expect("addr").port();
        let (_, route) = race_lan(vec![ep(pa), ep(pb)], Duration::from_secs(2), &Cable::default()).await.expect("connect");
        assert_eq!(route, TransportRoute::LanTcp { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: pa });
    }

    #[tokio::test]
    async fn reports_the_failure_when_nothing_answers() {
        let dead = closed_port().await;
        let err = race_lan(vec![ep(dead)], Duration::from_secs(2).max(REFUSAL), &Cable::default()).await.err();
        assert_eq!(err, Some(TransportError::Io(std::io::ErrorKind::ConnectionRefused)));
        assert_eq!(
            race_lan(Vec::new(), Duration::from_secs(1), &Cable::default()).await.err(),
            Some(TransportError::Io(std::io::ErrorKind::AddrNotAvailable))
        );
    }

    /// The Local Network privacy signal must survive a stale endpoint that merely timed out.
    #[test]
    fn a_blocked_route_outranks_refusals_and_timeouts() {
        use std::io::ErrorKind as K;
        let blocked = TransportError::Io(K::HostUnreachable);
        for weaker in [
            TransportError::Timeout,
            TransportError::Io(K::TimedOut),
            TransportError::Io(K::ConnectionRefused),
            TransportError::Io(K::AddrNotAvailable),
            TransportError::Closed,
        ] {
            assert!(lan_error_rank(&blocked) > lan_error_rank(&weaker), "{weaker:?}");
        }
        assert_eq!(lan_error_rank(&TransportError::Io(K::NetworkUnreachable)), lan_error_rank(&blocked));
        assert_eq!(lan_error_rank(&TransportError::Io(K::PermissionDenied)), lan_error_rank(&blocked));
        assert!(lan_error_rank(&TransportError::Io(K::ConnectionRefused)) > lan_error_rank(&TransportError::Timeout));
    }

    /// A timeout finishing last no longer hides a refusal that finished first.
    #[tokio::test]
    async fn racing_reports_the_most_telling_failure() {
        let dead = closed_port().await;
        // 192.0.2.1 (TEST-NET-1) never answers, so it times out after the refusal.
        let blackhole = LanEndpoint { host: IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), port: 9 };
        let err = race_lan(vec![ep(dead), blackhole], REFUSAL, &Cable::default()).await.err();
        assert!(
            matches!(
                err,
                Some(TransportError::Io(
                    std::io::ErrorKind::ConnectionRefused
                        | std::io::ErrorKind::HostUnreachable
                        | std::io::ErrorKind::NetworkUnreachable
                ))
            ),
            "expected the refusal (or a blocked route), got {err:?}"
        );
    }
}

#[cfg(test)]
mod upgrade_tests {
    use super::*;

    /// F-39: a user ping waits like a call; keepalives and abandoned callers do not.
    #[test]
    fn user_pings_hold_the_upgrade_like_calls() {
        let (ping_tx, _ping_rx) = oneshot::channel();
        assert!(awaits_answer(&Pending::Ping { sent: Instant::now(), reply: Some(ping_tx) }));
        assert!(!awaits_answer(&Pending::Ping { sent: Instant::now(), reply: None }));
        let (gone_tx, gone_rx) = oneshot::channel();
        drop(gone_rx);
        assert!(!awaits_answer(&Pending::Ping { sent: Instant::now(), reply: Some(gone_tx) }));
        let (call_tx, _call_rx) = oneshot::channel();
        assert!(awaits_answer(&Pending::Call(call_tx)));
        assert!(!awaits_answer(&Pending::Hello));
    }

    /// F-36: only Wi-Fi Only refuses a finished upgrade.
    #[test]
    fn only_wifi_only_refuses_a_finished_upgrade() {
        assert!(upgrade_mode_allows_usb(TransportMode::Auto));
        assert!(upgrade_mode_allows_usb(TransportMode::UsbOnly));
        assert!(!upgrade_mode_allows_usb(TransportMode::WifiOnly));
    }
}
