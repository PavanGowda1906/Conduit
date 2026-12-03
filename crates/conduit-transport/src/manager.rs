use crate::clipboard::{
    supervise_with_route, AgentLauncher, ClipboardShared, ShellClipboardWatcher, SupervisorConfig,
    SupervisorInputs,
};
use crate::config::{LanEndpoint, TransportConfig, TransportMode, TransportRoute};
use crate::error::TransportError;
use crate::hooks::{AdbHooks, HookError};
use crate::io::{read_encrypted_frame, read_frame, write_encrypted_frame, write_frame};
use crate::media::MediaQueue;
use crate::state::{Backoff, ConnectionState};
use conduit_protocol::{
    is_allowed_lan_ip, new_nonce, AdbBridgeStatus, ClientHandshake, DirectionalCipher, Frame, FrameKind, HelloInfo,
    ProtocolError, Push, RpcRequest, RpcResponse, SessionCipher, MAX_PAYLOAD, METHOD_SYS_HELLO,
};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

/// Pre-auth frames are tiny; refuse anything larger.
const HANDSHAKE_MAX_PAYLOAD: usize = 256;

type PingReply = oneshot::Sender<Result<Duration, TransportError>>;
type CallReply = oneshot::Sender<Result<RpcResponse, TransportError>>;

enum Command {
    Connect,
    Disconnect,
    ModeChanged,
    EndpointsChanged,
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

/// Cheap, cloneable, thread-safe handle to the connection manager task.
#[derive(Clone)]
pub struct TransportHandle {
    cmd: mpsc::UnboundedSender<Command>,
    state: watch::Receiver<ConnectionState>,
    route: watch::Receiver<Option<TransportRoute>>,
    mode: watch::Sender<TransportMode>,
    route_settings: Arc<Mutex<RouteSettings>>,
    peer: watch::Receiver<Option<HelloInfo>>,
    push: broadcast::Sender<Push>,
    last_error: watch::Receiver<Option<TransportError>>,
    /// Desired state of the phone screenshot watcher; the feed re-arms it after a reconnect.
    screenshot_enabled: watch::Sender<bool>,
    pub(crate) clip: Arc<ClipboardShared>,
    /// Phone -> Mac video, filled by the session reader without ever blocking it.
    media: Arc<MediaQueue>,
    /// The session secret, for the separate `AdbBridge` sessions. Never logged or exposed.
    pub(crate) secret: Arc<Vec<u8>>,
    /// Latest known phone bridge status: from `sys.hello`, `adb.bridge.state` pushes and
    /// `adb.bridge.*` replies. `None` until a phone that supports the bridge has said hello.
    pub(crate) adb_bridge: Arc<watch::Sender<Option<AdbBridgeStatus>>>,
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
        let (state_tx, state_rx) = watch::channel(ConnectionState::Disconnected);
        let (route_tx, route_rx) = watch::channel(None);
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
        let (peer_tx, peer_rx) = watch::channel(None);
        let (push_tx, _) = broadcast::channel(256);
        let (error_tx, error_rx) = watch::channel(None);
        let (screenshot_tx, _screenshot_rx) = watch::channel(false);
        let media = Arc::new(MediaQueue::default());
        let secret = Arc::new(config.secret.clone());
        let adb_bridge = Arc::new(watch::channel(None).0);
        crate::bridge::track_status(peer_rx.clone(), push_tx.subscribe(), Arc::clone(&adb_bridge));
        let shared = Shared {
            media: Arc::clone(&media),
            config,
            hooks,
            state_tx,
            route_tx,
            route_settings: Arc::clone(&route_settings),
            peer_tx,
            error_tx,
            push_tx: push_tx.clone(),
        };
        tokio::spawn(shared.run(cmd_rx));
        let clip = Arc::new(ClipboardShared::new());
        if let Some(launcher) = launcher {
            let watcher = ShellClipboardWatcher::new(launcher, Arc::clone(&clip.guard), clip.events.clone())
                .with_bridge_serial(clip.bridge_serial.subscribe());
            tokio::spawn(supervise_with_route(
                SupervisorInputs {
                    state: state_rx.clone(),
                    autosync: clip.autosync.subscribe(),
                    route: Some(route_rx.clone()),
                    bridge: Some(clip.bridge_serial.subscribe()),
                },
                watcher,
                SupervisorConfig::default(),
            ));
        }
        Self {
            cmd: cmd_tx,
            state: state_rx,
            route: route_rx,
            mode: mode_tx,
            route_settings,
            peer: peer_rx,
            push: push_tx,
            last_error: error_rx,
            screenshot_enabled: screenshot_tx,
            clip,
            media,
            secret,
            adb_bridge,
        }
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

    pub fn state(&self) -> ConnectionState {
        *self.state.borrow()
    }

    pub fn subscribe_state(&self) -> watch::Receiver<ConnectionState> {
        self.state.clone()
    }

    /// Active transport route while connected (`None` when not `Active`).
    pub fn active_route(&self) -> Option<TransportRoute> {
        self.route.borrow().clone()
    }

    pub fn subscribe_route(&self) -> watch::Receiver<Option<TransportRoute>> {
        self.route.clone()
    }

    pub fn transport_mode(&self) -> TransportMode {
        *self.mode.borrow()
    }

    /// Replaces the ordered candidate encrypted-LAN endpoints (validated against RFC 1918 /
    /// link-local / ULA / loopback allowlist). Wakes reconnecting/LAN-connect immediately on change.
    pub fn set_lan_endpoints(&self, endpoints: Vec<LanEndpoint>) -> Result<(), TransportError> {
        let normalized = normalize_endpoints(endpoints)?;
        let changed = {
            let mut guard = self.route_settings.lock().unwrap_or_else(|e| e.into_inner());
            if guard.endpoints == normalized {
                false
            } else {
                guard.endpoints = normalized;
                true
            }
        };
        if changed {
            let _ = self.cmd.send(Command::EndpointsChanged);
        }
        Ok(())
    }

    /// Updates USB/Wi-Fi/Auto route preference. Switches away cleanly if the current active route
    /// is incompatible with the new mode.
    pub fn set_transport_mode(&self, mode: TransportMode) {
        let changed = {
            let mut guard = self.route_settings.lock().unwrap_or_else(|e| e.into_inner());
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

    pub fn subscribe_push(&self) -> broadcast::Receiver<Push> {
        self.push.subscribe()
    }

    /// Peer info from `sys.hello`, available while `Active`.
    pub fn peer_info(&self) -> Option<HelloInfo> {
        self.peer.borrow().clone()
    }

    /// Why the most recent connection attempt or session failed (cleared on `Active`).
    pub fn last_error(&self) -> Option<TransportError> {
        self.last_error.borrow().clone()
    }

    /// Sends `PING` and returns the round-trip time.
    pub async fn ping(&self) -> Result<Duration, TransportError> {
        let (tx, rx) = oneshot::channel();
        self.cmd.send(Command::Ping(tx)).map_err(|_| TransportError::NotConnected)?;
        rx.await.map_err(|_| TransportError::Aborted)?
    }

    pub async fn call(&self, method: &str, body: Vec<u8>) -> Result<RpcResponse, TransportError> {
        let (tx, rx) = oneshot::channel();
        self.cmd
            .send(Command::Call { method: method.to_owned(), body, reply: tx })
            .map_err(|_| TransportError::NotConnected)?;
        rx.await.map_err(|_| TransportError::Aborted)?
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
        Command::Connect | Command::Disconnect | Command::ModeChanged | Command::EndpointsChanged => {}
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
        Ok(Err(e)) => Err(TransportError::Hook(e.to_string())),
        Ok(Ok(())) => Ok(()),
    }
}

struct Shared {
    config: TransportConfig,
    hooks: Arc<dyn AdbHooks>,
    state_tx: watch::Sender<ConnectionState>,
    route_tx: watch::Sender<Option<TransportRoute>>,
    route_settings: Arc<Mutex<RouteSettings>>,
    peer_tx: watch::Sender<Option<HelloInfo>>,
    error_tx: watch::Sender<Option<TransportError>>,
    push_tx: broadcast::Sender<Push>,
    media: Arc<MediaQueue>,
}

impl Shared {
    fn set_state(&self, next: ConnectionState) {
        let cur = *self.state_tx.borrow();
        debug_assert!(cur.can_transition_to(next), "illegal transition {cur:?} -> {next:?}");
        self.state_tx.send_replace(next);
    }

    fn route_snapshot(&self) -> (TransportMode, Vec<LanEndpoint>) {
        let guard = self.route_settings.lock().unwrap_or_else(|e| e.into_inner());
        (guard.mode, guard.endpoints.clone())
    }

    fn is_current_route_allowed(&self) -> bool {
        let mode = self.route_settings.lock().unwrap_or_else(|e| e.into_inner()).mode;
        match (mode, self.route_tx.borrow().as_ref()) {
            (TransportMode::UsbOnly, Some(TransportRoute::LanTcp { .. })) => false,
            (TransportMode::WifiOnly, Some(TransportRoute::UsbLoopback)) => false,
            _ => true,
        }
    }

    async fn run(self, mut cmd_rx: mpsc::UnboundedReceiver<Command>) {
        let mut backoff = Backoff::new(self.config.backoff_min, self.config.backoff_max);
        loop {
            // Idle until asked to connect.
            self.route_tx.send_replace(None);
            self.peer_tx.send_replace(None);
            self.set_state(ConnectionState::Disconnected);
            loop {
                match cmd_rx.recv().await {
                    None => return,
                    Some(Command::Connect) => break,
                    Some(other) => reject(other),
                }
            }
            backoff.reset();

            // Maintain the tunnel until the user disconnects.
            loop {
                match self.cycle(&mut cmd_rx, &mut backoff).await {
                    CycleEnd::Interrupted(Interrupt::Shutdown) => return,
                    CycleEnd::Interrupted(Interrupt::Disconnect) => {
                        self.route_tx.send_replace(None);
                        self.peer_tx.send_replace(None);
                        break;
                    }
                    CycleEnd::Interrupted(Interrupt::RetryRoute) => {
                        self.route_tx.send_replace(None);
                        self.peer_tx.send_replace(None);
                        self.set_state(ConnectionState::Reconnecting);
                        backoff.reset();
                        continue;
                    }
                    CycleEnd::Failed(e) => {
                        self.route_tx.send_replace(None);
                        self.peer_tx.send_replace(None);
                        self.error_tx.send_replace(Some(e));
                    }
                }
                self.set_state(ConnectionState::Reconnecting);
                let delay = backoff.next_delay();
                match interruptible(&mut cmd_rx, true, tokio::time::sleep(delay)).await {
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
        let r = interruptible(cmd_rx, true, race_lan(candidates, timeout)).await;
        match r {
            Err(i) => Err(CycleEnd::Interrupted(i)),
            Ok(Ok(won)) => Ok(won),
            Ok(Err(e)) => Err(CycleEnd::Failed(e)),
        }
    }

    async fn cycle_inner(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        backoff: &mut Backoff,
    ) -> Result<Infallible, CycleEnd> {
        let cfg = &self.config;
        let (mode, initial_eps) = self.route_snapshot();

        let (mut stream, route) = match mode {
            TransportMode::UsbOnly => {
                let stream = self.try_usb(cmd_rx).await?;
                (stream, TransportRoute::UsbLoopback)
            }
            TransportMode::Auto => match self.try_usb(cmd_rx).await {
                Ok(stream) => (stream, TransportRoute::UsbLoopback),
                Err(CycleEnd::Interrupted(i)) => return Err(CycleEnd::Interrupted(i)),
                Err(CycleEnd::Failed(usb_err)) => {
                    let (_, latest_eps) = self.route_snapshot();
                    // The phone said no over USB: Wi-Fi would only reach the same refusal.
                    let declined = matches!(usb_err, TransportError::PhoneOff | TransportError::PhonePaused);
                    if latest_eps.is_empty() || declined {
                        return Err(CycleEnd::Failed(usb_err));
                    }
                    self.try_lan(cmd_rx, &latest_eps).await?
                }
            },
            TransportMode::WifiOnly => {
                if initial_eps.is_empty() {
                    return Err(CycleEnd::Failed(TransportError::Io(
                        std::io::ErrorKind::AddrNotAvailable,
                    )));
                }
                self.try_lan(cmd_rx, &initial_eps).await?
            }
        };

        self.set_state(ConnectionState::Handshaking);
        let r = interruptible(cmd_rx, false, async {
            tokio::time::timeout(cfg.handshake_timeout, client_handshake(&mut stream, &cfg.secret))
                .await
                .map_err(|_| TransportError::Timeout)?
        })
        .await;
        let cipher = step(r)?;

        let end = self.active(cmd_rx, stream, cipher, route, backoff).await;
        self.route_tx.send_replace(None);
        self.peer_tx.send_replace(None);
        Err(end)
    }

    async fn active(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        stream: TcpStream,
        cipher: SessionCipher,
        route: TransportRoute,
        backoff: &mut Backoff,
    ) -> CycleEnd {
        let cfg = &self.config;
        let (mut rd, mut wr) = stream.into_split();
        // Reader and writer own independent directions so they never contend on a lock.
        let (mut send_cipher, mut recv_cipher) = cipher.split();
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

        self.route_tx.send_replace(Some(route));
        self.set_state(ConnectionState::Active);
        self.error_tx.send_replace(None);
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

        // Introduce ourselves; the answer populates `peer_info`.
        let hello_id = alloc();
        pending.insert(hello_id, Pending::Hello);
        let hello = RpcRequest { id: hello_id, method: METHOD_SYS_HELLO.into(), body: Vec::new() };
        let first = match hello.to_frame() {
            Ok(f) => self.send(&mut wr, &mut send_cipher, &f).await,
            Err(e) => Err(e.into()),
        };

        let end = match first {
            Err(e) => CycleEnd::Failed(e),
            Ok(()) => loop {
                let step: Result<(), CycleEnd> = tokio::select! {
                    frame = frame_rx.recv() => match frame {
                        None => Err(CycleEnd::Failed(TransportError::Closed)),
                        Some(Err(e)) => Err(CycleEnd::Failed(e)),
                        Some(Ok(f)) => {
                            last_rx = Instant::now();
                            self.handle_frame(f, &mut pending, &mut wr, &mut send_cipher)
                                .await
                                .map_err(CycleEnd::Failed)
                        }
                    },
                    _ = ticker.tick() => {
                        let media_ms = media_rx_ms.load(Ordering::Relaxed);
                        if media_ms > 0 {
                            last_rx = last_rx.max(session_start + Duration::from_millis(media_ms));
                        }
                        if last_rx.elapsed() >= cfg.ping_timeout {
                            Err(CycleEnd::Failed(TransportError::Timeout))
                        } else {
                            let id = alloc();
                            pending.insert(id, Pending::Ping { sent: Instant::now(), reply: None });
                            self.send(&mut wr, &mut send_cipher, &Frame::ping(id))
                                .await
                                .map_err(CycleEnd::Failed)
                        }
                    },
                    cmd = cmd_rx.recv() => match cmd {
                        None => Err(CycleEnd::Interrupted(Interrupt::Shutdown)),
                        Some(Command::Disconnect) => Err(CycleEnd::Interrupted(Interrupt::Disconnect)),
                        Some(Command::Connect) => Ok(()),
                        Some(Command::ModeChanged) => {
                            if self.is_current_route_allowed() {
                                Ok(())
                            } else {
                                Err(CycleEnd::Interrupted(Interrupt::RetryRoute))
                            }
                        }
                        Some(Command::EndpointsChanged) => Ok(()),
                        Some(Command::Ping(reply)) => {
                            let id = alloc();
                            pending.insert(id, Pending::Ping { sent: Instant::now(), reply: Some(reply) });
                            self.send(&mut wr, &mut send_cipher, &Frame::ping(id))
                                .await
                                .map_err(CycleEnd::Failed)
                        }
                        Some(Command::Call { method, body, reply }) => {
                            let id = alloc();
                            match (RpcRequest { id, method, body }).to_frame() {
                                Err(e) => {
                                    let _ = reply.send(Err(e.into()));
                                    Ok(())
                                }
                                Ok(f) => {
                                    pending.insert(id, Pending::Call(reply));
                                    self.send(&mut wr, &mut send_cipher, &f)
                                        .await
                                        .map_err(CycleEnd::Failed)
                                }
                            }
                        }
                    },
                };
                if let Err(end) = step {
                    break end;
                }
            },
        };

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
        let _ = wr.shutdown().await;
        self.media.reset();
        end
    }

    async fn send(
        &self,
        wr: &mut OwnedWriteHalf,
        cipher: &mut DirectionalCipher,
        frame: &Frame,
    ) -> Result<(), TransportError> {
        tokio::time::timeout(
            self.config.ping_timeout,
            write_encrypted_frame(wr, cipher, frame),
        )
        .await
        .map_err(|_| TransportError::Timeout)?
    }

    async fn handle_frame(
        &self,
        frame: Frame,
        pending: &mut HashMap<u32, Pending>,
        wr: &mut OwnedWriteHalf,
        cipher: &mut DirectionalCipher,
    ) -> Result<(), TransportError> {
        match frame.kind {
            FrameKind::Ping => self.send(wr, cipher, &Frame::pong(frame.stream_id)).await,
            FrameKind::Pong => {
                if let Some(Pending::Ping { sent, reply }) = pending.remove(&frame.stream_id) {
                    if let Some(r) = reply {
                        let _ = r.send(Ok(sent.elapsed()));
                    }
                }
                Ok(())
            }
            FrameKind::RpcResponse => {
                let resp = RpcResponse::from_frame(&frame)?;
                match pending.remove(&resp.id) {
                    Some(Pending::Call(r)) => {
                        let _ = r.send(Ok(resp));
                    }
                    Some(Pending::Hello) if resp.status == conduit_protocol::rpc::STATUS_OK => {
                        // A malformed hello is non-fatal; the tunnel still works.
                        if let Ok(info) = HelloInfo::decode(&resp.body) {
                            self.peer_tx.send_replace(Some(info));
                        }
                    }
                    _ => {}
                }
                Ok(())
            }
            FrameKind::Push => {
                let push = Push::from_frame(&frame)?;
                let _ = self.push_tx.send(push);
                Ok(())
            }
            FrameKind::RpcRequest => {
                // The host serves no RPCs yet.
                let resp = RpcResponse {
                    id: frame.stream_id,
                    status: conduit_protocol::rpc::STATUS_NOT_FOUND,
                    body: Vec::new(),
                };
                self.send(wr, cipher, &resp.to_frame()).await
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

/// Gap between starting successive LAN dials. Earlier (preferred) endpoints get a head start,
/// but a stale address (an old USB-tether IP, a previous network) never holds up a reachable one.
const LAN_DIAL_STAGGER: Duration = Duration::from_millis(250);

/// Dials every endpoint, starting one every [`LAN_DIAL_STAGGER`] in preference order, and returns
/// the first that connects. The others are dropped (closing their sockets).
async fn race_lan(
    endpoints: Vec<LanEndpoint>,
    timeout: Duration,
) -> Result<(TcpStream, TransportRoute), TransportError> {
    if endpoints.is_empty() {
        return Err(TransportError::Io(std::io::ErrorKind::AddrNotAvailable));
    }
    let mut set = tokio::task::JoinSet::new();
    for (i, ep) in endpoints.into_iter().enumerate() {
        let delay = LAN_DIAL_STAGGER * u32::try_from(i).unwrap_or(u32::MAX);
        set.spawn(async move {
            tokio::time::sleep(delay).await;
            let stream = tokio::time::timeout(timeout, TcpStream::connect(ep.socket_addr()))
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
    let (mut hs, hello) = ClientHandshake::start(secret, new_nonce()?)?;
    write_frame(stream, &hello).await?;
    let challenge = read_frame(stream, HANDSHAKE_MAX_PAYLOAD).await?;
    let proof = hs.on_challenge(&challenge)?;
    write_frame(stream, &proof).await?;
    let ok = read_frame(stream, HANDSHAKE_MAX_PAYLOAD).await?;
    Ok(hs.on_ok(&ok)?)
}

#[cfg(test)]
mod race_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use tokio::net::TcpListener;

    fn ep(port: u16) -> LanEndpoint {
        LanEndpoint { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port }
    }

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
        let (_, route) = race_lan(vec![ep(dead), ep(live_port)], Duration::from_secs(2)).await.expect("connect");
        assert_eq!(route, TransportRoute::LanTcp { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: live_port });
    }

    #[tokio::test]
    async fn preferred_endpoint_wins_when_both_answer() {
        let a = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let b = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let pa = a.local_addr().expect("addr").port();
        let pb = b.local_addr().expect("addr").port();
        let (_, route) = race_lan(vec![ep(pa), ep(pb)], Duration::from_secs(2)).await.expect("connect");
        assert_eq!(route, TransportRoute::LanTcp { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: pa });
    }

    #[tokio::test]
    async fn reports_the_failure_when_nothing_answers() {
        let dead = closed_port().await;
        let err = race_lan(vec![ep(dead)], Duration::from_secs(2)).await.err();
        assert_eq!(err, Some(TransportError::Io(std::io::ErrorKind::ConnectionRefused)));
        assert_eq!(
            race_lan(Vec::new(), Duration::from_secs(1)).await.err(),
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
        let err = race_lan(vec![ep(dead), blackhole], Duration::from_millis(400)).await.err();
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
