//! End-to-end tests against an in-process mock companion on 127.0.0.1.

use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, Push, RpcRequest, RpcResponse, ServerHandshake,
    SessionCipher, HEADER_LEN,
};
use conduit_transport::{
    AdbHooks, ConnectionState, HookFuture, NoopHooks, TransportConfig, TransportHandle,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

async fn read_frame(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = conduit_protocol::Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn write(s: &mut TcpStream, f: &Frame) {
    let _ = s.write_all(&f.encode().expect("encode")).await;
}

async fn read_encrypted(s: &mut TcpStream, cipher: &mut SessionCipher) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    cipher.decrypt_frame(&head, &payload).ok()
}

async fn write_encrypted(s: &mut TcpStream, cipher: &mut SessionCipher, f: &Frame) {
    if let Ok(bytes) = cipher.encrypt_frame(f) {
        let _ = s.write_all(&bytes).await;
    }
}

/// Returns the established session cipher when the handshake completed.
async fn server_handshake(s: &mut TcpStream, secret: &[u8]) -> Option<SessionCipher> {
    let mut hs = ServerHandshake::new(secret, new_nonce().expect("nonce")).ok()?;
    let hello = read_frame(s).await?;
    match hs.on_hello(&hello) {
        Ok(ch) => write(s, &ch).await,
        Err(e) => {
            write(s, &ServerHandshake::reject_frame(&e)).await;
            return None;
        }
    }
    let proof = read_frame(s).await?;
    match hs.on_proof(&proof) {
        Ok((ok, cipher)) => {
            write(s, &ok).await;
            Some(cipher)
        }
        Err(e) => {
            write(s, &ServerHandshake::reject_frame(&e)).await;
            None
        }
    }
}

/// Behaves like the Android CompanionService.
async fn serve_normal(mut s: TcpStream, push_after_hello: bool) {
    let Some(mut cipher) = server_handshake(&mut s, SECRET).await else { return };
    while let Some(f) = read_encrypted(&mut s, &mut cipher).await {
        match f.kind {
            FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                if req.method == "sys.hello" {
                    let info = HelloInfo {
                        protocol_version: conduit_protocol::PROTOCOL_VERSION,
                        sdk_int: 35,
                        app_version: "test".into(),
                        device_model: "mock".into(), features: None,
                    };
                    let body = info.encode().expect("hello");
                    let reply = RpcResponse { id: req.id, status: 200, body }.to_frame();
                    write_encrypted(&mut s, &mut cipher, &reply).await;
                    if push_after_hello {
                        let p = Push { topic: "test.event".into(), body: vec![1, 2, 3] };
                        write_encrypted(&mut s, &mut cipher, &p.to_frame().expect("push")).await;
                    }
                } else {
                    let body = req.body.clone();
                    let reply = RpcResponse { id: req.id, status: 200, body }.to_frame();
                    write_encrypted(&mut s, &mut cipher, &reply).await;
                }
            }
            _ => {}
        }
    }
}

fn fast_config(port: u16, secret: &[u8]) -> TransportConfig {
    let mut c = TransportConfig::new(port, secret.to_vec());
    c.ping_interval = Duration::from_millis(50);
    c.ping_timeout = Duration::from_millis(200);
    c.backoff_min = Duration::from_millis(10);
    c.backoff_max = Duration::from_millis(40);
    c.handshake_timeout = Duration::from_millis(500);
    c
}

async fn listener() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    (l, port)
}

async fn wait_for(h: &TransportHandle, want: ConnectionState) {
    let mut rx = h.subscribe_state();
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if *rx.borrow_and_update() == want {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
    .await;
    assert!(res.is_ok() && h.state() == want, "never reached {want:?}, at {:?}", h.state());
}

#[tokio::test]
async fn connects_pings_hello_and_push() {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(serve_normal(s, true));
        }
    });
    let h = TransportHandle::spawn(fast_config(port, SECRET), Arc::new(NoopHooks));
    let mut push_rx = h.subscribe_push();
    assert_eq!(h.state(), ConnectionState::Disconnected);
    h.connect();
    wait_for(&h, ConnectionState::Active).await;

    let rtt = h.ping().await.expect("ping");
    assert!(rtt < Duration::from_secs(1));

    let echo = h.call("echo", vec![9, 8]).await.expect("call");
    assert_eq!((echo.status, echo.body), (200, vec![9, 8]));

    let push = tokio::time::timeout(Duration::from_secs(2), push_rx.recv()).await.expect("push").expect("recv");
    assert_eq!(push.topic, "test.event");

    let mut peer = None;
    for _ in 0..50 {
        peer = h.peer_info();
        if peer.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(peer.expect("peer info").device_model, "mock");

    h.disconnect();
    wait_for(&h, ConnectionState::Disconnected).await;
    assert!(h.ping().await.is_err());
}

#[tokio::test]
async fn wrong_secret_never_becomes_active() {
    let (l, port) = listener().await;
    let rejections = Arc::new(AtomicUsize::new(0));
    let r2 = rejections.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            if server_handshake(&mut s, SECRET).await.is_none() {
                r2.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let h = TransportHandle::spawn(fast_config(port, b"ffffffffffffffffffffffffffff"), Arc::new(NoopHooks));
    h.connect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_ne!(h.state(), ConnectionState::Active);
    assert!(rejections.load(Ordering::SeqCst) >= 2, "client should keep retrying with backoff");
}

#[tokio::test]
async fn reconnects_after_drop_and_reruns_hooks() {
    let (l, port) = listener().await;
    tokio::spawn(async move {
        let mut n = 0;
        while let Ok((mut s, _)) = l.accept().await {
            n += 1;
            if n == 1 {
                // authenticate, then hang up
                let _ = server_handshake(&mut s, SECRET).await;
                drop(s);
            } else {
                tokio::spawn(serve_normal(s, false));
            }
        }
    });

    struct Counting(AtomicUsize, AtomicUsize);
    impl AdbHooks for Counting {
        fn ensure_forward(&self, _p: u16) -> HookFuture<'_> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
        fn start_service(&self) -> HookFuture<'_> {
            self.1.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }
    }
    let hooks = Arc::new(Counting(AtomicUsize::new(0), AtomicUsize::new(0)));
    let h = TransportHandle::spawn(fast_config(port, SECRET), hooks.clone());
    h.connect();

    // Wait for the second Active period.
    let mut rx = h.subscribe_state();
    let mut seen_reconnecting = false;
    let ok = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match *rx.borrow_and_update() {
                ConnectionState::Reconnecting => seen_reconnecting = true,
                ConnectionState::Active if seen_reconnecting => return,
                _ => {}
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
    .await;
    assert!(ok.is_ok() && seen_reconnecting);
    assert!(hooks.0.load(Ordering::SeqCst) >= 2);
    assert!(hooks.1.load(Ordering::SeqCst) >= 2);
    assert!(h.ping().await.is_ok());
}

#[tokio::test]
async fn silent_peer_trips_heartbeat_timeout() {
    let (l, port) = listener().await;
    let accepted = Arc::new(AtomicUsize::new(0));
    let a2 = accepted.clone();
    tokio::spawn(async move {
        let mut keep = Vec::new();
        while let Ok((mut s, _)) = l.accept().await {
            a2.fetch_add(1, Ordering::SeqCst);
            if server_handshake(&mut s, SECRET).await.is_some() {
                // authenticated but never answers anything (hung phone)
                keep.push(s);
            }
        }
    });
    let h = TransportHandle::spawn(fast_config(port, SECRET), Arc::new(NoopHooks));
    h.connect();
    wait_for(&h, ConnectionState::Active).await;
    wait_for(&h, ConnectionState::Reconnecting).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(accepted.load(Ordering::SeqCst) >= 2, "should have reconnected after timeout");
}

#[tokio::test]
async fn unreachable_port_retries_without_active() {
    let (l, port) = listener().await;
    drop(l);
    let h = TransportHandle::spawn(fast_config(port, SECRET), Arc::new(NoopHooks));
    h.connect();
    wait_for(&h, ConnectionState::Reconnecting).await;
    h.disconnect();
    wait_for(&h, ConnectionState::Disconnected).await;
}

#[tokio::test]
async fn v2_peer_rejection_surfaces_protocol_mismatch() {
    use conduit_protocol::auth::{auth_err_frame, AuthErrorCode};
    use conduit_protocol::ProtocolError;
    use conduit_transport::TransportError;
    let (l, port) = listener().await;
    tokio::spawn(async move {
        if let Ok((mut s, _)) = l.accept().await {
            let _ = read_frame(&mut s).await;
            write(&mut s, &auth_err_frame(AuthErrorCode::BadVersion)).await;
        }
    });
    let h = TransportHandle::spawn(fast_config(port, SECRET), Arc::new(NoopHooks));
    h.connect();
    wait_for(&h, ConnectionState::Reconnecting).await;
    assert_eq!(
        h.last_error(),
        Some(TransportError::Protocol(ProtocolError::ProtocolMismatch))
    );
    h.disconnect();
    wait_for(&h, ConnectionState::Disconnected).await;
}
