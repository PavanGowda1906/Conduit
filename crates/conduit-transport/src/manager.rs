use crate::clipboard::{supervise, AgentLauncher, ClipboardShared, ShellClipboardWatcher, SupervisorConfig};
use crate::config::TransportConfig;
use crate::error::TransportError;
use crate::hooks::{AdbHooks, HookError};
use crate::io::{read_encrypted_frame, read_frame, write_encrypted_frame, write_frame};
use crate::state::{Backoff, ConnectionState};
use conduit_protocol::{
    new_nonce, ClientHandshake, DirectionalCipher, Frame, FrameKind, HelloInfo, Push, RpcRequest,
    RpcResponse, SessionCipher, MAX_PAYLOAD, METHOD_SYS_HELLO,
};
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;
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
}

enum CycleEnd {
    Interrupted(Interrupt),
    Failed(TransportError),
}

/// Cheap, cloneable, thread-safe handle to the connection manager task.
#[derive(Clone)]
pub struct TransportHandle {
    cmd: mpsc::UnboundedSender<Command>,
    state: watch::Receiver<ConnectionState>,
    peer: watch::Receiver<Option<HelloInfo>>,
    push: broadcast::Sender<Push>,
    last_error: watch::Receiver<Option<TransportError>>,
    /// Desired state of the phone screenshot watcher; the feed re-arms it after a reconnect.
    screenshot_enabled: watch::Sender<bool>,
    pub(crate) clip: Arc<ClipboardShared>,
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
        let (peer_tx, peer_rx) = watch::channel(None);
        let (push_tx, _) = broadcast::channel(256);
        let (error_tx, error_rx) = watch::channel(None);
        let (screenshot_tx, _screenshot_rx) = watch::channel(false);
        let shared = Shared { config, hooks, state_tx, peer_tx, error_tx, push_tx: push_tx.clone() };
        tokio::spawn(shared.run(cmd_rx));
        let clip = Arc::new(ClipboardShared::new());
        if let Some(launcher) = launcher {
            let watcher = ShellClipboardWatcher::new(launcher, Arc::clone(&clip.guard), clip.events.clone());
            tokio::spawn(supervise(
                state_rx.clone(),
                clip.autosync.subscribe(),
                watcher,
                SupervisorConfig::default(),
            ));
        }
        Self {
            cmd: cmd_tx,
            state: state_rx,
            peer: peer_rx,
            push: push_tx,
            last_error: error_rx,
            screenshot_enabled: screenshot_tx,
            clip,
        }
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

struct Shared {
    config: TransportConfig,
    hooks: Arc<dyn AdbHooks>,
    state_tx: watch::Sender<ConnectionState>,
    peer_tx: watch::Sender<Option<HelloInfo>>,
    error_tx: watch::Sender<Option<TransportError>>,
    push_tx: broadcast::Sender<Push>,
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
        Command::Connect | Command::Disconnect => {}
    }
}

/// Runs `fut`, but returns early if the user disconnects or all handles are dropped.
/// Requests arriving while not `Active` are rejected.
async fn interruptible<T>(
    cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
    fut: impl Future<Output = T>,
) -> Result<T, Interrupt> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            out = &mut fut => return Ok(out),
            cmd = cmd_rx.recv() => match cmd {
                None => return Err(Interrupt::Shutdown),
                Some(Command::Disconnect) => return Err(Interrupt::Disconnect),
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
        Ok(Err(e)) => Err(TransportError::Hook(e.to_string())),
        Ok(Ok(())) => Ok(()),
    }
}

impl Shared {
    fn set_state(&self, next: ConnectionState) {
        let cur = *self.state_tx.borrow();
        debug_assert!(cur.can_transition_to(next), "illegal transition {cur:?} -> {next:?}");
        self.state_tx.send_replace(next);
    }

    async fn run(self, mut cmd_rx: mpsc::UnboundedReceiver<Command>) {
        let mut backoff = Backoff::new(self.config.backoff_min, self.config.backoff_max);
        loop {
            // Idle until asked to connect.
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
                    CycleEnd::Interrupted(Interrupt::Disconnect) => break,
                    CycleEnd::Failed(e) => {
                        self.error_tx.send_replace(Some(e));
                    }
                }
                self.set_state(ConnectionState::Reconnecting);
                let delay = backoff.next_delay();
                match interruptible(&mut cmd_rx, tokio::time::sleep(delay)).await {
                    Ok(()) => {}
                    Err(Interrupt::Shutdown) => return,
                    Err(Interrupt::Disconnect) => break,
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

    async fn cycle_inner(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        backoff: &mut Backoff,
    ) -> Result<Infallible, CycleEnd> {
        let cfg = &self.config;

        self.set_state(ConnectionState::EnsuringForward);
        let r = interruptible(cmd_rx, async {
            hook_result(tokio::time::timeout(cfg.hook_timeout, self.hooks.ensure_forward(cfg.port)).await)
        })
        .await;
        step(r)?;

        self.set_state(ConnectionState::StartingService);
        let r = interruptible(cmd_rx, async {
            hook_result(tokio::time::timeout(cfg.hook_timeout, self.hooks.start_service()).await)
        })
        .await;
        step(r)?;

        self.set_state(ConnectionState::Connecting);
        let r = interruptible(cmd_rx, async {
            let stream = tokio::time::timeout(cfg.connect_timeout, TcpStream::connect(cfg.addr()))
                .await
                .map_err(|_| TransportError::Timeout)??;
            stream.set_nodelay(true)?;
            Ok(stream)
        })
        .await;
        let mut stream = step(r)?;

        self.set_state(ConnectionState::Handshaking);
        let r = interruptible(cmd_rx, async {
            tokio::time::timeout(cfg.handshake_timeout, client_handshake(&mut stream, &cfg.secret))
                .await
                .map_err(|_| TransportError::Timeout)?
        })
        .await;
        let cipher = step(r)?;

        let end = self.active(cmd_rx, stream, cipher, backoff).await;
        self.peer_tx.send_replace(None);
        Err(end)
    }

    async fn active(
        &self,
        cmd_rx: &mut mpsc::UnboundedReceiver<Command>,
        stream: TcpStream,
        cipher: SessionCipher,
        backoff: &mut Backoff,
    ) -> CycleEnd {
        let cfg = &self.config;
        let (mut rd, mut wr) = stream.into_split();
        // Reader and writer own independent directions so they never contend on a lock.
        let (mut send_cipher, mut recv_cipher) = cipher.split();
        let (frame_tx, mut frame_rx) = mpsc::channel::<Result<Frame, TransportError>>(64);
        let _reader = AbortOnDrop(tokio::spawn(async move {
            loop {
                match read_encrypted_frame(&mut rd, &mut recv_cipher, MAX_PAYLOAD).await {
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
            FrameKind::AuthHello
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
