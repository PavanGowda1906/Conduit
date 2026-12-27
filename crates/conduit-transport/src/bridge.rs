//! Encrypted ADB bridge: loopback ADB sockets tunnelled inside a Protocol v3 session (Slice 8.1).
//!
//! `adb connect 127.0.0.1:<local_port>` lands on a listener owned by this module. Every accepted
//! connection becomes a [`conduit_protocol::stream`] stream inside one
//! [`SessionRole::AdbBridge`] session to the phone's `:27777`, so the bytes `adb` and `scrcpy`
//! exchange are sealed with ChaCha20-Poly1305 exactly like every other Conduit frame. Nothing
//! plaintext crosses the Wi-Fi.
//!
//! The bridge session is deliberately separate from the control session: bulk mirror video can
//! never delay control heartbeats or RPCs, and the phone keeps the two apart so a bridge
//! connection does not replace the live control session.
//!
//! Flow control is credit based and lossless. Each direction of each stream starts with
//! [`INITIAL_STREAM_WINDOW`] bytes of permission and regains credit only as the receiver drains
//! bytes to its local socket, so backpressure reaches `adb` instead of growing a queue here.
//!
//! Stream bytes are never logged: they carry ADB traffic, which includes keystrokes and files.

use crate::adb_pace::{Broken, Pace};
use crate::config::{SessionSecret, TransportRoute};
use crate::error::TransportError;
use crate::io::{client_handshake_finish, client_handshake_start, read_encrypted_frame, write_encrypted_frame};
use crate::manager::TransportHandle;
use crate::state::SessionSnapshot;
use conduit_protocol::adb_bridge::{
    encode_arm, encode_set_enabled, METHOD_ADB_BRIDGE_ARM, METHOD_ADB_BRIDGE_DISARM,
    METHOD_ADB_BRIDGE_SET_ENABLED, TOPIC_ADB_BRIDGE_STATE,
};
use conduit_protocol::stream::{
    StreamCloseReason, StreamMessage, INITIAL_STREAM_WINDOW, MAX_STREAM_CHUNK, MIN_STREAM_ID,
};
use conduit_protocol::{
    AdbBridgeStatus, DirectionalCipher, Frame, FrameKind, HelloInfo, Push,
    SessionRole,
};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, watch, Notify};
use tokio::task::{JoinHandle, JoinSet};

/// `adb`'s own server port; a listener here would collide with the ADB host.
const ADB_SERVER_PORT: u16 = 5037;
/// `adb` scans this range for emulators and would treat our proxy as one.
const EMULATOR_PORTS: std::ops::RangeInclusive<u16> = 5554..=5585;
/// scrcpy's default tunnel ports.
const SCRCPY_TUNNEL_PORTS: std::ops::RangeInclusive<u16> = 27183..=27199;

/// Largest payload a bridge session will accept, so a hostile peer cannot force a big allocation.
/// One `DATA` frame is at most an op byte plus [`MAX_STREAM_CHUNK`].
const BRIDGE_MAX_PAYLOAD: usize = MAX_STREAM_CHUNK + 1;

/// Frames buffered per stream before a slow local socket. What counts is their bytes (a peer may have one
/// window in the air, in frames of any size); this only bounds empty ones. The queue grows on demand.
const INBOUND_FRAMES: usize = 1 << 16;

/// Frames queued toward the phone across all streams.
const OUTBOUND_FRAMES: usize = 32;

/// Pause after a failed `accept` before trying again.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(100);

/// Grant fresh credit once the receiver has drained this fraction of the window, which keeps the
/// sender moving without a Credit frame per chunk.
const CREDIT_GRANT_THRESHOLD: u32 = INITIAL_STREAM_WINDOW / 2;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum BridgeError {
    #[error("no usable loopback port outside the ports adb and scrcpy reserve")]
    NoLocalPort,
    /// The control tunnel is not on a LAN route, so there is no phone address to dial.
    #[error("the phone is not connected over Wi-Fi")]
    NotOnLan,
    /// The phone did not advertise `CAP_SESSION_ROLES | CAP_ADB_BRIDGE` in `sys.hello`.
    #[error("the phone app does not support the encrypted ADB bridge yet")]
    Unsupported,
    #[error("transport error: {0}")]
    Transport(#[from] TransportError),
    #[error("protocol error: {0}")]
    Protocol(#[from] conduit_protocol::ProtocolError),
    #[error("i/o error: {0:?}")]
    Io(io::ErrorKind),
}

impl From<io::Error> for BridgeError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.kind())
    }
}

/// True for the adb serial of a Mac-side bridge proxy: `127.0.0.1:<port>` on a port the bridge
/// can bind. Anything else (a USB serial, a LAN address, an emulator) is never a bridge.
pub fn is_bridge_serial(serial: &str) -> bool {
    serial
        .strip_prefix("127.0.0.1:")
        .and_then(|p| p.parse::<u16>().ok())
        .is_some_and(|p| !is_reserved_local_port(p))
}

/// True for ports the bridge must not bind: `adb`'s server port, the emulator scan range `adb`
/// probes, and scrcpy's tunnel ports.
pub fn is_reserved_local_port(port: u16) -> bool {
    port == 0
        || port == ADB_SERVER_PORT
        || EMULATOR_PORTS.contains(&port)
        || SCRCPY_TUNNEL_PORTS.contains(&port)
}

/// Sender half of one stream's credit window: bytes this side may still transmit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendWindow {
    available: u32,
}

impl Default for SendWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl SendWindow {
    pub fn new() -> Self {
        Self { available: INITIAL_STREAM_WINDOW }
    }

    pub fn available(&self) -> u32 {
        self.available
    }

    /// Bytes that may be read and sent right now, capped to one chunk.
    pub fn allowance(&self) -> usize {
        (self.available as usize).min(MAX_STREAM_CHUNK)
    }

    /// Spends `n` bytes of credit. `false` when the caller asked for more than it holds, which
    /// is a bug on this side rather than a peer error.
    pub fn consume(&mut self, n: usize) -> bool {
        match u32::try_from(n) {
            Ok(n) if n <= self.available => {
                self.available -= n;
                true
            }
            _ => false,
        }
    }

    /// Applies a peer `CREDIT`. Rejected when it would push the window above its initial size,
    /// because a peer can only ever return credit this side already spent. That bounds memory
    /// even if the phone is compromised or buggy.
    pub fn grant(&mut self, n: u32) -> bool {
        match self.available.checked_add(n) {
            Some(total) if n > 0 && total <= INITIAL_STREAM_WINDOW => {
                self.available = total;
                true
            }
            _ => false,
        }
    }
}

/// Receiver half of one stream's credit window: bytes drained but not yet credited back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecvWindow {
    drained: u32,
}

impl RecvWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records bytes handed to the local socket.
    pub fn record_drained(&mut self, n: usize) {
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        self.drained = self.drained.saturating_add(n).min(INITIAL_STREAM_WINDOW);
    }

    /// Returns a grant to send once enough has been drained, and resets the counter.
    pub fn take_grant(&mut self) -> Option<u32> {
        if self.drained >= CREDIT_GRANT_THRESHOLD {
            let n = std::mem::take(&mut self.drained);
            Some(n)
        } else {
            None
        }
    }

    /// Returns any outstanding grant regardless of the threshold (used when a stream closes).
    pub fn flush_grant(&mut self) -> Option<u32> {
        let n = std::mem::take(&mut self.drained);
        (n > 0).then_some(n)
    }
}

pub struct BridgeConfig {
    /// Pre-shared session secret, the same one the control session uses. Zeroized on drop.
    pub secret: crate::config::SessionSecret,
    /// The phone's companion endpoint, `<phone-ip>:27777`.
    pub phone: SocketAddr,
    /// The network cable to dial it over, when there is one; read at each dial.
    pub cable: crate::Cable,
    pub connect_timeout: Duration,
    pub ping_interval: Duration,
    pub ping_timeout: Duration,
    /// Concurrent ADB connections carried at once. `adb` keeps one per device.
    pub max_streams: usize,
    /// Let several writes of the phone be in the air at once, when it can (see `adb_pace`).
    pub pace: bool,
}

impl BridgeConfig {
    pub fn new(secret: impl Into<crate::config::SessionSecret>, phone: SocketAddr) -> Self {
        Self {
            secret: secret.into(),
            phone,
            cable: crate::Cable::default(),
            connect_timeout: Duration::from_secs(5),
            ping_interval: Duration::from_secs(10),
            ping_timeout: Duration::from_secs(30),
            max_streams: 4,
            // Off until it was tried on a real phone's bridge; so far only on a modelled one.
            pace: std::env::var_os("CONDUIT_ADB_PACE").is_some_and(|v| v == "on"),
        }
    }
}

/// A bound, running bridge. Dropping the handle stops the listener and every stream.
pub struct BridgeHandle {
    local_port: u16,
    phone: SocketAddr,
    stop: Arc<AtomicBool>,
    notify_stop: Arc<Notify>,
    task: JoinHandle<()>,
}

impl BridgeHandle {
    /// The loopback port to hand to `adb connect` and `scrcpy --serial=127.0.0.1:<port>`.
    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    /// The phone endpoint this bridge dials; a different LAN address means a restart.
    pub fn phone(&self) -> SocketAddr {
        self.phone
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.notify_stop.notify_waiters();
        self.task.abort();
    }
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Binds a loopback listener on a kernel-chosen port that no ADB or scrcpy convention claims.
pub async fn bind_loopback_listener() -> Result<TcpListener, BridgeError> {
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut rejected = Vec::new();
    for _ in 0..16 {
        let listener = TcpListener::bind(SocketAddr::new(loopback, 0)).await?;
        let port = listener.local_addr()?.port();
        if !is_reserved_local_port(port) {
            return Ok(listener);
        }
        // Hold the reserved one open so the kernel hands out a different port next time.
        rejected.push(listener);
    }
    Err(BridgeError::NoLocalPort)
}

/// Binds the loopback listener and starts serving. The returned handle carries the port.
pub async fn start(config: BridgeConfig) -> Result<BridgeHandle, BridgeError> {
    let listener = bind_loopback_listener().await?;
    let local_port = listener.local_addr()?.port();
    let phone = config.phone;
    let stop = Arc::new(AtomicBool::new(false));
    let notify_stop = Arc::new(Notify::new());
    let task = tokio::spawn(serve(listener, Arc::new(config), stop.clone(), notify_stop.clone()));
    Ok(BridgeHandle { local_port, phone, stop, notify_stop, task })
}

/// One authenticated bridge session shared by every live stream.
struct Session {
    out: mpsc::Sender<Frame>,
    streams: Mutex<Vec<StreamEntry>>,
    next_id: AtomicU32,
    closed: Arc<AtomicBool>,
}

struct StreamEntry {
    id: u32,
    inbound: mpsc::Sender<StreamMessage>,
    send: Arc<StreamCredit>,
}

/// Per-stream send credit plus the wakeup the local reader waits on.
struct StreamCredit {
    window: Mutex<SendWindow>,
    wake: Notify,
    closed: AtomicBool,
    /// The other direction: bytes received and not yet written to the local socket.
    unread: AtomicU32,
}

impl StreamCredit {
    fn new() -> Self {
        Self {
            window: Mutex::new(SendWindow::new()),
            wake: Notify::new(),
            closed: AtomicBool::new(false),
            unread: AtomicU32::new(0),
        }
    }

    /// `false` when the peer sent more than its window.
    fn received(&self, n: usize) -> bool {
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        self.unread.fetch_add(n, Ordering::Relaxed).checked_add(n).is_some_and(|sum| sum <= INITIAL_STREAM_WINDOW)
    }

    fn written(&self, n: usize) {
        self.unread.fetch_sub(u32::try_from(n).unwrap_or(u32::MAX), Ordering::Relaxed);
    }

    fn allowance(&self) -> usize {
        crate::lock(&self.window).allowance()
    }

    fn consume(&self, n: usize) -> bool {
        crate::lock(&self.window).consume(n)
    }

    /// `false` when the peer granted more than it could legitimately owe.
    fn grant(&self, n: u32) -> bool {
        let ok = crate::lock(&self.window).grant(n);
        if ok {
            // notify_one stores a permit, so a grant that lands before the reader awaits is
            // not lost.
            self.wake.notify_one();
        }
        ok
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl Session {
    fn register(
        &self,
        max_streams: usize,
    ) -> Option<(u32, mpsc::Receiver<StreamMessage>, Arc<StreamCredit>)> {
        let mut streams = crate::lock(&self.streams);
        if streams.len() >= max_streams {
            return None;
        }
        // Skip zero, which the protocol reserves.
        let mut id = self.next_id.fetch_add(1, Ordering::SeqCst);
        if id < MIN_STREAM_ID {
            id = self.next_id.fetch_add(1, Ordering::SeqCst).max(MIN_STREAM_ID);
        }
        let (tx, rx) = mpsc::channel(INBOUND_FRAMES);
        let credit = Arc::new(StreamCredit::new());
        streams.push(StreamEntry { id, inbound: tx, send: credit.clone() });
        Some((id, rx, credit))
    }

    fn remove(&self, id: u32) {
        let mut streams = crate::lock(&self.streams);
        if let Some(pos) = streams.iter().position(|s| s.id == id) {
            let entry = streams.remove(pos);
            entry.send.close();
        }
    }

    /// Drops a stream the phone still thinks is open and tells it so (F-41). Never waits: a full
    /// outbound queue loses the `Close`, and the phone's own idle handling ends the stream.
    fn reset(&self, id: u32, reason: StreamCloseReason) {
        let known = crate::lock(&self.streams).iter().any(|s| s.id == id);
        self.remove(id);
        if known {
            if let Ok(frame) = StreamMessage::Close(reason).to_frame(id) {
                let _ = self.out.try_send(frame);
            }
        }
    }

    fn lookup(&self, id: u32) -> Option<(mpsc::Sender<StreamMessage>, Arc<StreamCredit>)> {
        let streams = crate::lock(&self.streams);
        streams
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.inbound.clone(), s.send.clone()))
    }

    fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        for entry in crate::lock(&self.streams).drain(..) {
            entry.send.close();
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

/// Accepts local ADB connections. Owns every task the bridge spawns through `tasks`: aborting
/// this task (via [`BridgeHandle::stop`] or drop) drops the `JoinSet`, which aborts the pumps
/// and session loops and closes every socket, local and phone side alike.
async fn serve(
    listener: TcpListener,
    config: Arc<BridgeConfig>,
    stop: Arc<AtomicBool>,
    notify_stop: Arc<Notify>,
) {
    let mut tasks = JoinSet::new();
    let mut session: Option<Arc<Session>> = None;
    let no_pace = Arc::new(AtomicBool::new(false));
    while !stop.load(Ordering::SeqCst) {
        let accepted = tokio::select! {
            res = listener.accept() => res,
            _ = notify_stop.notified() => return,
        };
        // Reap finished pumps so a long-lived bridge does not accumulate them.
        while tasks.try_join_next().is_some() {}
        let Ok((local, _)) = accepted else {
            // F-41: a persistent accept error (out of descriptors) must not spin this task.
            tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
            continue;
        };
        let _ = local.set_nodelay(true);

        if session.as_ref().is_some_and(|s| s.is_closed()) {
            session = None;
        }
        if session.is_none() {
            session = match connect_session(&config, &mut tasks).await {
                Ok(s) => Some(s),
                Err(_) => {
                    // Nothing to tunnel through: let adb see the connection close and retry.
                    drop(local);
                    continue;
                }
            };
        }
        let Some(active) = session.clone() else { continue };
        let Some((id, inbound, credit)) = active.register(config.max_streams) else {
            drop(local);
            continue;
        };
        if active
            .out
            .send(match StreamMessage::Open.to_frame(id) {
                Ok(f) => f,
                Err(_) => {
                    active.remove(id);
                    continue;
                }
            })
            .await
            .is_err()
        {
            active.remove(id);
            session = None;
            continue;
        }
        let (rd, wr) = local.into_split();
        let pace = Arc::new(Paced {
            state: Mutex::new((Pace::new(config.pace && !no_pace.load(Ordering::Relaxed)), Vec::new())),
            wake: Notify::new(),
            refused: Arc::clone(&no_pace),
        });
        tasks.spawn(pump_local_to_phone(rd, id, active.clone(), Arc::clone(&credit), Arc::clone(&pace)));
        tasks.spawn(pump_phone_to_local(wr, id, active, inbound, credit, pace));
    }
}

/// Connects to the phone and completes the `AdbBridge` handshake. The session's tasks join
/// `tasks`, so stopping the bridge tears them down with everything else.
async fn connect_session(
    config: &BridgeConfig,
    tasks: &mut JoinSet<()>,
) -> Result<Arc<Session>, BridgeError> {
    let socket = tokio::time::timeout(config.connect_timeout, crate::dial::connect(config.phone, &config.cable))
        .await
        .map_err(|_| BridgeError::Transport(TransportError::Timeout))??;
    let mut socket = socket;
    socket.set_nodelay(true)?;

    // The handshake runs inline in the accept loop: bound it like the connect, or a silent peer
    // parks `serve` and no further local connection is accepted (audit F-14).
    let handshake = async {
        let (hs, proof) =
            client_handshake_start(&mut socket, &config.secret, Some(SessionRole::AdbBridge)).await?;
        client_handshake_finish(&mut socket, hs, &proof).await
    };
    let cipher = tokio::time::timeout(config.connect_timeout, handshake)
        .await
        .map_err(|_| BridgeError::Transport(TransportError::Timeout))??;
    let (rd, wr) = socket.into_split();
    let (send, recv) = cipher.split();

    let (out_tx, out_rx) = mpsc::channel(OUTBOUND_FRAMES);
    let closed = Arc::new(AtomicBool::new(false));
    let session = Arc::new(Session {
        out: out_tx.clone(),
        streams: Mutex::new(Vec::new()),
        next_id: AtomicU32::new(MIN_STREAM_ID),
        closed: closed.clone(),
    });
    tasks.spawn(write_loop(wr, send, out_rx, session.clone(), config.ping_timeout));
    tasks.spawn(read_loop(rd, recv, session.clone(), config.ping_timeout));
    tasks.spawn(heartbeat(out_tx, closed, config.ping_interval));
    Ok(session)
}

async fn write_loop(
    mut wr: OwnedWriteHalf,
    mut send: DirectionalCipher,
    mut out: mpsc::Receiver<Frame>,
    session: Arc<Session>,
    write_timeout: Duration,
) {
    while let Some(frame) = out.recv().await {
        // F-41: a phone that stops reading must not park every stream forever.
        match tokio::time::timeout(write_timeout, write_encrypted_frame(&mut wr, &mut send, frame)).await {
            Ok(Ok(())) => {}
            _ => break,
        }
    }
    session.shutdown();
}

async fn read_loop(
    mut rd: OwnedReadHalf,
    mut recv: DirectionalCipher,
    session: Arc<Session>,
    ping_timeout: Duration,
) {
    loop {
        let frame =
            match tokio::time::timeout(ping_timeout, read_encrypted_frame(&mut rd, &mut recv, BRIDGE_MAX_PAYLOAD))
                .await
            {
                Ok(Ok(f)) => f,
                _ => break,
            };
        match frame.kind {
            FrameKind::Pong => continue,
            FrameKind::Ping => {
                if session.out.send(Frame::pong(frame.stream_id)).await.is_err() {
                    break;
                }
            }
            FrameKind::Stream => {
                let Ok((id, message)) = StreamMessage::from_frame_owned(frame) else { break };
                let Some((inbound, credit)) = session.lookup(id) else { continue };
                match message {
                    StreamMessage::Credit(n) => {
                        if !credit.grant(n) {
                            session.reset(id, StreamCloseReason::ProtocolError);
                        }
                    }
                    StreamMessage::Close(_) => {
                        // The phone ended it: no Close back. A full queue drops the stream now.
                        if inbound.try_send(message).is_err() {
                            session.remove(id);
                        }
                    }
                    StreamMessage::Data(ref bytes) => {
                        // F-41: the peer ignored its window. Drop that stream only, without
                        // blocking the reader that serves every other stream.
                        if !credit.received(bytes.len()) || inbound.try_send(message).is_err() {
                            session.reset(id, StreamCloseReason::ProtocolError);
                        }
                    }
                    // Only the Mac opens streams.
                    StreamMessage::Open => session.reset(id, StreamCloseReason::ProtocolError),
                }
            }
            _ => continue,
        }
    }
    session.shutdown();
}

async fn heartbeat(out: mpsc::Sender<Frame>, closed: Arc<AtomicBool>, interval: Duration) {
    let mut ticker = tokio::time::interval(interval);
    ticker.tick().await;
    loop {
        ticker.tick().await;
        if closed.load(Ordering::SeqCst) || out.send(Frame::ping(0)).await.is_err() {
            return;
        }
    }
}

/// One adb connection's [`Pace`], shared by its two pumps, and what it has for adb.
struct Paced {
    state: Mutex<(Pace, Vec<u8>)>,
    wake: Notify,
    refused: Arc<AtomicBool>,
}

impl Paced {
    /// Bytes for the phone.
    fn local_wrote(&self, bytes: &[u8]) -> Result<Vec<u8>, Broken> {
        let mut phone = Vec::with_capacity(bytes.len() + 16);
        let mut state = crate::lock(&self.state);
        let (pace, adb) = &mut *state;
        let done = pace.adb_wrote(bytes, &mut phone, adb);
        if !adb.is_empty() {
            self.wake.notify_one();
        }
        done.map(|()| phone).inspect_err(|_| self.refuse())
    }

    fn phone_wrote(&self, bytes: &[u8]) -> Result<(), Broken> {
        let mut state = crate::lock(&self.state);
        let (pace, adb) = &mut *state;
        pace.phone_wrote(bytes, adb).inspect_err(|_| self.refuse())
    }

    fn take_for_local(&self) -> Vec<u8> {
        std::mem::take(&mut crate::lock(&self.state).1)
    }

    /// This phone can't be paced after all: the next connection passes unchanged.
    fn refuse(&self) {
        self.refused.store(true, Ordering::Relaxed);
    }
}

/// Local ADB socket -> phone, paced by this stream's send credit.
async fn pump_local_to_phone(
    mut rd: OwnedReadHalf,
    id: u32,
    session: Arc<Session>,
    credit: Arc<StreamCredit>,
    pace: Arc<Paced>,
) {
    use tokio::io::AsyncReadExt;
    let mut reason = StreamCloseReason::Normal;
    let mut buf = vec![0u8; MAX_STREAM_CHUNK];
    'read: while !credit.is_closed() {
        let n = match rd.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let Ok(bytes) = pace.local_wrote(&buf[..n]) else {
            reason = StreamCloseReason::ProtocolError;
            break;
        };
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            if credit.is_closed() {
                return;
            }
            let n = credit.allowance().min(rest.len());
            if n == 0 {
                credit.wake.notified().await;
                continue;
            }
            let (now, later) = rest.split_at(n);
            rest = later;
            let frame = StreamMessage::Data(now.to_vec()).to_frame(id);
            let (true, Ok(frame)) = (credit.consume(n), frame) else {
                reason = StreamCloseReason::ProtocolError;
                break 'read;
            };
            if session.out.send(frame).await.is_err() {
                return;
            }
        }
    }
    if let Ok(frame) = StreamMessage::Close(reason).to_frame(id) {
        let _ = session.out.send(frame).await;
    }
    session.remove(id);
}

/// Phone -> local ADB socket, granting credit back as bytes are drained.
async fn pump_phone_to_local(
    mut wr: OwnedWriteHalf,
    id: u32,
    session: Arc<Session>,
    mut inbound: mpsc::Receiver<StreamMessage>,
    credit: Arc<StreamCredit>,
    pace: Arc<Paced>,
) {
    use tokio::io::AsyncWriteExt;
    let mut window = RecvWindow::new();
    loop {
        let message = tokio::select! {
            m = inbound.recv() => m,
            _ = pace.wake.notified() => {
                if wr.write_all(&pace.take_for_local()).await.is_err() {
                    session.reset(id, StreamCloseReason::Normal);
                    break;
                }
                continue;
            }
        };
        match message {
            Some(StreamMessage::Data(bytes)) => {
                if pace.phone_wrote(&bytes).is_err() {
                    session.reset(id, StreamCloseReason::ProtocolError);
                    break;
                }
                if wr.write_all(&pace.take_for_local()).await.is_err() {
                    // F-41: the local adb socket is gone; the phone must hear about it.
                    let _ = wr.shutdown().await;
                    session.reset(id, StreamCloseReason::Normal);
                    return;
                }
                credit.written(bytes.len());
                window.record_drained(bytes.len());
                if let Some(grant) = window.take_grant() {
                    let Ok(frame) = StreamMessage::Credit(grant).to_frame(id) else { break };
                    if session.out.send(frame).await.is_err() {
                        break;
                    }
                }
            }
            _ => break,
        }
    }
    let _ = wr.shutdown().await;
    session.remove(id);
}

// MARK: Phone-side control (adb.bridge.* on the Control session)

/// Keeps `status` current from `sys.hello` (the session snapshot's `peer`) and
/// `adb.bridge.state` pushes. `biased` so a hello and a push queued together apply in arrival
/// order, hello first. Only a changed `peer` counts: the snapshot also wakes for state, route
/// and epoch, and re-applying an old hello would overwrite a newer pushed status.
pub(crate) fn track_status(
    mut session: watch::Receiver<SessionSnapshot>,
    mut pushes: broadcast::Receiver<Arc<Push>>,
    status: Arc<watch::Sender<Option<AdbBridgeStatus>>>,
) {
    tokio::spawn(async move {
        let mut last_peer: Option<HelloInfo> = session.borrow_and_update().peer.clone();
        loop {
            tokio::select! {
                biased;
                changed = session.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let peer = session.borrow_and_update().peer.clone();
                    if peer == last_peer {
                        continue;
                    }
                    last_peer = peer;
                    let next = last_peer.as_ref().and_then(|info| {
                        info.features.filter(|f| f.supports_adb_bridge()).map(|f| f.adb_bridge)
                    });
                    // A disconnect clears peer info; keep the last known status for the UI.
                    if next.is_some() {
                        status.send_replace(next);
                    }
                }
                push = pushes.recv() => match push {
                    Ok(p) if p.topic == TOPIC_ADB_BRIDGE_STATE => {
                        // A malformed push is ignored; the next hello or reply corrects it.
                        if let Ok(s) = AdbBridgeStatus::decode(&p.body) {
                            status.send_replace(Some(s));
                        }
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                },
            }
        }
    });
}

impl TransportHandle {
    /// Latest known phone bridge status; `None` until a phone that supports it says hello.
    pub fn adb_bridge_status(&self) -> Option<AdbBridgeStatus> {
        *self.adb_bridge.borrow()
    }

    pub fn subscribe_adb_bridge(&self) -> watch::Receiver<Option<AdbBridgeStatus>> {
        self.adb_bridge.subscribe()
    }

    /// True once the connected phone advertised both bridge capability bits.
    pub fn peer_supports_adb_bridge(&self) -> bool {
        self.peer_info().and_then(|i| i.features).is_some_and(|f| f.supports_adb_bridge())
    }

    async fn adb_bridge_call(&self, method: &str, body: Vec<u8>) -> Result<AdbBridgeStatus, TransportError> {
        let status = AdbBridgeStatus::decode(&self.call_ok(method, body).await?)?;
        self.adb_bridge.send_replace(Some(status));
        Ok(status)
    }

    /// The phone's `wireless_scrcpy_enabled` switch. Off also forgets the armed port.
    pub async fn adb_bridge_set_enabled(&self, enabled: bool) -> Result<AdbBridgeStatus, TransportError> {
        self.adb_bridge_call(METHOD_ADB_BRIDGE_SET_ENABLED, encode_set_enabled(enabled)).await
    }

    /// Stores the `adb tcpip` port the phone forwards to. `Remote(409)` while the switch is off.
    pub async fn adb_bridge_arm(&self, port: u16) -> Result<AdbBridgeStatus, TransportError> {
        self.adb_bridge_call(METHOD_ADB_BRIDGE_ARM, encode_arm(port)?).await
    }

    /// Forgets the armed port; the phone closes every bridge session.
    pub async fn adb_bridge_disarm(&self) -> Result<AdbBridgeStatus, TransportError> {
        self.adb_bridge_call(METHOD_ADB_BRIDGE_DISARM, Vec::new()).await
    }

    /// Starts a loopback bridge to the phone on the current LAN route. Must run inside the
    /// runtime that should own the bridge tasks.
    pub async fn start_adb_bridge(&self) -> Result<BridgeHandle, BridgeError> {
        let Some(TransportRoute::LanTcp { host, port }) = self.active_route() else {
            return Err(BridgeError::NotOnLan);
        };
        if !self.peer_supports_adb_bridge() {
            return Err(BridgeError::Unsupported);
        }
        // The copy is a `Zeroizing` too, wiped with the bridge's config.
        let mut config = BridgeConfig::new(SessionSecret::clone(&self.secret), SocketAddr::new(host, port));
        config.cable = self.cable.clone();
        start(config).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_ports_cover_adb_and_scrcpy_conventions() {
        assert!(is_reserved_local_port(0));
        assert!(is_reserved_local_port(5037));
        assert!(is_reserved_local_port(5554));
        assert!(is_reserved_local_port(5570));
        assert!(is_reserved_local_port(5585));
        assert!(is_reserved_local_port(27183));
        assert!(is_reserved_local_port(27199));
        assert!(!is_reserved_local_port(5553));
        assert!(!is_reserved_local_port(5586));
        assert!(!is_reserved_local_port(27182));
        assert!(!is_reserved_local_port(27200));
        assert!(!is_reserved_local_port(27777));
        assert!(!is_reserved_local_port(49152));
    }

    #[test]
    fn bridge_serials_are_loopback_on_a_usable_port() {
        assert!(is_bridge_serial("127.0.0.1:51234"));
        for other in [
            "TESTSERIAL00001",
            "10.20.30.175:64946",
            "127.0.0.1:5037",
            "127.0.0.1:5555",
            "127.0.0.1:27183",
            "127.0.0.1:0",
            "127.0.0.1:",
            "127.0.0.1:99999",
            "127.0.0.1:51234; reboot",
            "localhost:51234",
        ] {
            assert!(!is_bridge_serial(other), "{other}");
        }
    }

    #[test]
    fn send_window_starts_full_and_is_capped_to_one_chunk() {
        let w = SendWindow::new();
        assert_eq!(w.available(), INITIAL_STREAM_WINDOW);
        assert_eq!(w.allowance(), MAX_STREAM_CHUNK);
    }

    #[test]
    fn send_window_blocks_once_spent_and_resumes_on_credit() {
        let mut w = SendWindow::new();
        let chunks = INITIAL_STREAM_WINDOW as usize / MAX_STREAM_CHUNK;
        for _ in 0..chunks {
            let n = w.allowance();
            assert_eq!(n, MAX_STREAM_CHUNK);
            assert!(w.consume(n));
        }
        assert_eq!(w.available(), 0);
        assert_eq!(w.allowance(), 0, "sender must stop reading its local socket");
        assert!(w.grant(MAX_STREAM_CHUNK as u32));
        assert_eq!(w.allowance(), MAX_STREAM_CHUNK);
    }

    #[test]
    fn overspending_credit_is_refused() {
        let mut w = SendWindow::new();
        assert!(!w.consume(INITIAL_STREAM_WINDOW as usize + 1));
        assert_eq!(w.available(), INITIAL_STREAM_WINDOW);
    }

    /// A peer must not be able to inflate the window beyond what it was owed, or inbound memory
    /// would be unbounded.
    #[test]
    fn credit_above_the_initial_window_is_rejected() {
        let mut w = SendWindow::new();
        assert!(!w.grant(1), "window is already full");
        assert!(w.consume(MAX_STREAM_CHUNK));
        assert!(!w.grant(MAX_STREAM_CHUNK as u32 + 1));
        assert!(!w.grant(0));
        assert!(w.grant(MAX_STREAM_CHUNK as u32));
        assert_eq!(w.available(), INITIAL_STREAM_WINDOW);
    }

    #[test]
    fn recv_window_grants_only_after_half_the_window_drains() {
        let mut r = RecvWindow::new();
        r.record_drained(MAX_STREAM_CHUNK);
        assert_eq!(r.take_grant(), None);
        r.record_drained(CREDIT_GRANT_THRESHOLD as usize);
        let grant = r.take_grant().expect("grant due");
        assert!(grant >= CREDIT_GRANT_THRESHOLD);
        assert!(grant <= INITIAL_STREAM_WINDOW);
        assert_eq!(r.take_grant(), None, "counter resets after granting");
    }

    #[test]
    fn recv_window_flushes_a_partial_grant_on_close() {
        let mut r = RecvWindow::new();
        assert_eq!(r.flush_grant(), None);
        r.record_drained(10);
        assert_eq!(r.flush_grant(), Some(10));
        assert_eq!(r.flush_grant(), None);
    }

    /// Grants are always encodable, so a drained window can never wedge a stream.
    #[test]
    fn every_grant_fits_the_wire_format() {
        let mut r = RecvWindow::new();
        for _ in 0..64 {
            r.record_drained(MAX_STREAM_CHUNK);
            if let Some(g) = r.take_grant() {
                assert!(StreamMessage::Credit(g).encode().is_ok());
            }
        }
        r.record_drained(INITIAL_STREAM_WINDOW as usize * 4);
        let g = r.flush_grant().expect("grant");
        assert_eq!(g, INITIAL_STREAM_WINDOW, "saturates at the window");
        assert!(StreamMessage::Credit(g).encode().is_ok());
    }

    #[tokio::test]
    async fn loopback_listener_avoids_reserved_ports() {
        let listener = bind_loopback_listener().await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        assert!(addr.ip().is_loopback(), "bridge must never leave loopback");
        assert!(!is_reserved_local_port(addr.port()));
    }

    /// F-41: a stream dropped by the Mac (bad credit, full queue, local socket gone) is closed
    /// on the phone too; an unknown id sends nothing.
    #[tokio::test]
    async fn reset_streams_send_close_to_the_phone() {
        let (out, mut out_rx) = mpsc::channel(4);
        let session = Session {
            out,
            streams: Mutex::new(Vec::new()),
            next_id: AtomicU32::new(MIN_STREAM_ID),
            closed: Arc::new(AtomicBool::new(false)),
        };
        let (id, _inbound, credit) = session.register(4).expect("register");
        session.reset(id, StreamCloseReason::ProtocolError);
        assert!(credit.is_closed());
        let frame = out_rx.try_recv().expect("close frame");
        let (got, msg) = StreamMessage::from_frame_owned(frame).expect("stream frame");
        assert_eq!(got, id);
        assert_eq!(msg, StreamMessage::Close(StreamCloseReason::ProtocolError));
        session.reset(id, StreamCloseReason::ProtocolError);
        assert!(out_rx.try_recv().is_err(), "no second Close for a stream already gone");
    }

    /// F-14: a phone endpoint that accepts TCP and never answers the handshake must fail within
    /// `connect_timeout` instead of parking the accept loop forever.
    #[tokio::test]
    async fn silent_peer_handshake_times_out() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = silent.local_addr().expect("addr");
        let hold = tokio::spawn(async move {
            let (sock, _) = silent.accept().await.expect("accept");
            tokio::time::sleep(Duration::from_secs(30)).await;
            drop(sock);
        });
        let mut config = BridgeConfig::new(vec![9; 32], addr);
        config.connect_timeout = Duration::from_millis(200);
        let mut tasks = JoinSet::new();
        let started = std::time::Instant::now();
        let res = connect_session(&config, &mut tasks).await;
        assert!(matches!(res, Err(BridgeError::Transport(TransportError::Timeout))));
        assert!(started.elapsed() < Duration::from_secs(5));
        hold.abort();
    }
}
