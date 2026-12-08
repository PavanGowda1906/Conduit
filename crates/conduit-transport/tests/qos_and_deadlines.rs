//! Task 9 (writer task with control / bulk lanes, concurrent calls on one session) and R-11
//! (per-call RPC deadline) against an in-process mock companion.

use conduit_protocol::{
    new_nonce, DirectionalCipher, Frame, FrameKind, Header, HelloInfo, RpcRequest, RpcResponse, ServerHandshake,
    HEADER_LEN,
};
use conduit_transport::{ConnectionState, NoopHooks, TransportConfig, TransportError, TransportHandle};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

async fn read_plain(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn handshake(s: &mut TcpStream) -> Option<(DirectionalCipher, DirectionalCipher)> {
    let mut hs = ServerHandshake::new(SECRET, new_nonce().ok()?).ok()?;
    let hello = read_plain(s).await?;
    let ch = hs.on_hello(&hello).ok()?;
    s.write_all(&ch.encode().ok()?).await.ok()?;
    let proof = read_plain(s).await?;
    let (ok, cipher) = hs.on_proof(&proof).ok()?;
    s.write_all(&ok.encode().ok()?).await.ok()?;
    Some(cipher.split())
}

async fn read_enc(r: &mut OwnedReadHalf, c: &mut DirectionalCipher) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    r.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    r.read_exact(&mut payload).await.ok()?;
    c.open_frame(&head, &payload).ok()
}

/// Phone writer: everything the mock sends goes through one task, in order.
fn spawn_phone_writer(mut w: OwnedWriteHalf, mut send: DirectionalCipher) -> mpsc::UnboundedSender<Frame> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Frame>();
    tokio::spawn(async move {
        while let Some(f) = rx.recv().await {
            let Ok(bytes) = send.seal_frame(&f) else { return };
            if w.write_all(&bytes).await.is_err() {
                return;
            }
        }
    });
    tx
}

fn hello_reply(id: u32) -> Frame {
    let info = HelloInfo {
        protocol_version: conduit_protocol::PROTOCOL_VERSION,
        sdk_int: 35,
        app_version: "test".into(),
        device_model: "mock".into(),
        features: None,
    };
    RpcResponse { id, status: 200, body: info.encode().expect("hello") }.to_frame()
}

#[derive(Clone, Copy)]
enum Behaviour {
    /// Collects `n` `test.echo` calls, then answers them newest first.
    AnswerReversed(usize),
    /// Takes `delay` to "read" every frame above 16 KiB (a slow link), answers at once otherwise.
    SlowBulk(Duration),
    /// Never answers `test.stuck`; echoes anything else.
    IgnoreStuck,
    /// Sends a `test.topic` push after hello; drops the connection on `test.close`.
    PushThenClose,
}

async fn serve(mut s: TcpStream, how: Behaviour) {
    let Some((send, mut recv)) = handshake(&mut s).await else { return };
    let (mut rd, wr) = s.into_split();
    let out = spawn_phone_writer(wr, send);
    let mut held: Vec<RpcRequest> = Vec::new();
    while let Some(f) = read_enc(&mut rd, &mut recv).await {
        if let Behaviour::SlowBulk(delay) = how {
            if f.payload.len() > 16 * 1024 {
                tokio::time::sleep(delay).await;
            }
        }
        match f.kind {
            FrameKind::Ping => {
                let _ = out.send(Frame::pong(f.stream_id));
            }
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                if req.method == "sys.hello" {
                    let _ = out.send(hello_reply(req.id));
                    if let Behaviour::PushThenClose = how {
                        let p = conduit_protocol::Push { topic: "test.topic".into(), body: vec![9] };
                        let _ = out.send(p.to_frame().expect("push"));
                    }
                    continue;
                }
                if req.method == "test.close" {
                    return;
                }
                match how {
                    Behaviour::AnswerReversed(n) => {
                        held.push(req);
                        if held.len() == n {
                            for r in held.drain(..).rev() {
                                let _ = out.send(RpcResponse { id: r.id, status: 200, body: r.body }.to_frame());
                            }
                        }
                    }
                    Behaviour::IgnoreStuck if req.method == "test.stuck" => {}
                    // Bulk answers are short: only the request side is slow.
                    _ => {
                        let body = if req.body.len() > 64 { req.body[..8].to_vec() } else { req.body };
                        let _ = out.send(RpcResponse { id: req.id, status: 200, body }.to_frame());
                    }
                }
            }
            _ => {}
        }
    }
}

async fn start(how: Behaviour, tweak: impl FnOnce(&mut TransportConfig)) -> TransportHandle {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(serve(s, how));
        }
    });
    let mut cfg = TransportConfig::new(port, SECRET.to_vec());
    cfg.backoff_min = Duration::from_millis(10);
    cfg.backoff_max = Duration::from_millis(40);
    tweak(&mut cfg);
    let h = TransportHandle::spawn(cfg, Arc::new(NoopHooks));
    h.connect();
    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(5), async {
        while rx.borrow_and_update().state != ConnectionState::Active {
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
    .await
    .expect("Active");
    h
}

/// Several calls in flight on one session, answered out of order: each caller gets its own.
#[tokio::test]
async fn concurrent_calls_on_one_session_get_their_own_answers() {
    const N: usize = 8;
    let h = start(Behaviour::AnswerReversed(N), |_| {}).await;
    let mut set = tokio::task::JoinSet::new();
    for i in 0..N {
        let h = h.clone();
        set.spawn(async move {
            let body = vec![i as u8; 1 + i * 3];
            let resp = h.call("test.echo", body.clone()).await.expect("call");
            assert_eq!(resp.body, body, "call {i} got someone else's answer");
        });
    }
    while let Some(r) = set.join_next().await {
        r.expect("caller");
    }
    assert_eq!(h.state(), ConnectionState::Active);
}

/// A ping issued while 64 256-KiB requests are queued for a slow link comes back long before
/// the bulk traffic drains: it waits for at most the frame on the wire (plus what the kernel
/// already buffered), not the whole queue. Without the lanes it waits for all of it.
#[tokio::test]
async fn ping_rtt_stays_bounded_while_bulk_frames_are_queued() {
    const CHUNKS: usize = 64;
    let per_chunk = Duration::from_millis(40);
    let h = start(Behaviour::SlowBulk(per_chunk), |_| {}).await;
    let t0 = Instant::now();
    let mut set = tokio::task::JoinSet::new();
    for i in 0..CHUNKS {
        let h = h.clone();
        set.spawn(async move {
            h.call("test.bulk", vec![i as u8; 256 * 1024]).await.expect("bulk call");
            t0.elapsed()
        });
    }
    // Let the manager queue every chunk before the ping arrives.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let ping_start = Instant::now();
    h.ping().await.expect("ping");
    let rtt = ping_start.elapsed();
    let mut last_bulk = Duration::ZERO;
    while let Some(r) = set.join_next().await {
        last_bulk = last_bulk.max(r.expect("join"));
    }
    let drain = per_chunk * CHUNKS as u32;
    assert!(last_bulk >= drain, "the slow link took {last_bulk:?}");
    // Measured: about 0.15 with the lanes (the kernel's socket buffers are ahead of the ping),
    // 0.95 without them.
    assert!(
        rtt * 2 < last_bulk,
        "ping took {rtt:?} behind {CHUNKS} queued bulk frames (draining them takes {last_bulk:?})"
    );
}

/// R-11: a call the phone never answers fails with `Timeout`; the session and later calls are
/// unaffected, and an explicit deadline overrides the default.
#[tokio::test]
async fn a_call_the_phone_never_answers_times_out_and_the_session_survives() {
    let h = start(Behaviour::IgnoreStuck, |c| c.rpc_timeout = Duration::from_millis(300)).await;
    let t = Instant::now();
    assert_eq!(h.call("test.stuck", vec![1]).await.err(), Some(TransportError::Timeout));
    assert!(t.elapsed() < Duration::from_secs(2));
    let t = Instant::now();
    assert_eq!(
        h.call_within(Duration::from_millis(50), "test.stuck", vec![1]).await.err(),
        Some(TransportError::Timeout)
    );
    assert!(t.elapsed() < Duration::from_millis(280), "explicit deadline wins");
    let ok = h.call("test.echo", vec![4, 5, 6]).await.expect("later call");
    assert_eq!(ok.body, vec![4, 5, 6]);
    h.ping().await.expect("ping");
    assert_eq!(h.state(), ConnectionState::Active);
}

/// The default deadline exists and is generous enough for bulk transfers on a slow link.
#[test]
fn default_rpc_deadline_is_set() {
    let c = TransportConfig::new(1, vec![7; 32]);
    assert_eq!(c.rpc_timeout, conduit_transport::DEFAULT_RPC_TIMEOUT);
    assert!(c.rpc_timeout >= Duration::from_secs(15));
}

/// R-10: the shared runner reports one `up` per session (first, then after a reconnect), one
/// `down(Left)` when a session ends, and hands every push over.
#[tokio::test]
async fn session_feed_runner_reports_each_session_once() {
    use conduit_transport::{run_session_feed, Push, SessionDown, SessionFeed};

    #[derive(Debug, PartialEq)]
    enum Ev {
        Up(u64),
        Down(SessionDown),
        Push(String),
    }
    struct Rec(mpsc::UnboundedSender<Ev>);
    impl SessionFeed for Rec {
        async fn up(&mut self, h: &TransportHandle) {
            let _ = self.0.send(Ev::Up(h.session_epoch()));
        }
        fn down(&mut self, _h: &TransportHandle, why: SessionDown) {
            let _ = self.0.send(Ev::Down(why));
        }
        async fn push(&mut self, _h: &TransportHandle, p: &Push) {
            let _ = self.0.send(Ev::Push(p.topic.clone()));
        }
        async fn lagged(&mut self, _h: &TransportHandle) {}
    }

    let h = start(Behaviour::PushThenClose, |_| {}).await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(run_session_feed(h.clone(), Rec(tx)));
    async fn next(rx: &mut mpsc::UnboundedReceiver<Ev>) -> Ev {
        tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("event").expect("open")
    }
    let first = h.session_epoch();
    assert_eq!(next(&mut rx).await, Ev::Up(first), "already Active when the feed starts");
    // The phone drops the session; the tunnel reconnects and the phone pushes again.
    let _ = h.call_within(Duration::from_millis(500), "test.close", Vec::new()).await;
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, Ev::Up(_))) {
        seen.push(next(&mut rx).await);
    }
    assert!(seen.contains(&Ev::Down(SessionDown::Left)), "{seen:?}");
    let ups: Vec<&Ev> = seen.iter().filter(|e| matches!(e, Ev::Up(_))).collect();
    assert_eq!(ups.len(), 1, "{seen:?}");
    assert!(matches!(ups[0], Ev::Up(e) if *e > first), "{seen:?}");
    // The push sent right after the new session's hello arrives (it may race the `up`).
    let mut after = Vec::new();
    while !after.contains(&Ev::Push("test.topic".into())) && !seen.contains(&Ev::Push("test.topic".into())) {
        after.push(next(&mut rx).await);
    }
}

/// R-19: every subscriber gets the same shared push, not its own deep copy.
#[tokio::test]
async fn pushes_are_shared_between_subscribers() {
    let h = start(Behaviour::PushThenClose, |_| {}).await;
    let mut a = h.subscribe_push();
    let mut b = h.subscribe_push();
    // Reconnect so the phone pushes again while both receivers listen.
    let _ = h.call_within(Duration::from_millis(500), "test.close", Vec::new()).await;
    let pa = tokio::time::timeout(Duration::from_secs(5), a.recv()).await.expect("push a").expect("open");
    let pb = tokio::time::timeout(Duration::from_secs(5), b.recv()).await.expect("push b").expect("open");
    assert_eq!(pa.topic, "test.topic");
    assert!(Arc::ptr_eq(&pa, &pb), "one allocation shared by both subscribers");
}
