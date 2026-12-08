//! Post-auth AEAD wire encryption end to end: PING, RPC and EVENT_PUSH over an encrypted
//! session, plus an active MITM that flips one ciphertext byte and must sever the tunnel.

use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, Push, RpcRequest, RpcResponse, ServerHandshake,
    SessionCipher, HEADER_LEN,
};
use conduit_transport::{
    ConnectionState, NoopHooks, TransportConfig, TransportError, TransportHandle,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
/// 93-byte v3 AUTH_CHALLENGE frame (12 + 16 + 65) + 44-byte AUTH_OK frame (12 + 32).
const SERVER_HANDSHAKE_BYTES: usize = (HEADER_LEN + 81) + (HEADER_LEN + 32);

async fn read_plain(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn write_plain(s: &mut TcpStream, f: &Frame) {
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

async fn handshake(s: &mut TcpStream) -> Option<SessionCipher> {
    let mut hs = ServerHandshake::new(SECRET, new_nonce().expect("nonce")).ok()?;
    let hello = read_plain(s).await?;
    let challenge = hs.on_hello(&hello).ok()?;
    write_plain(s, &challenge).await;
    let proof = read_plain(s).await?;
    let (ok, cipher) = hs.on_proof(&proof).ok()?;
    write_plain(s, &ok).await;
    Some(cipher)
}

/// Mock companion: answers PINGs, echoes RPC bodies and pushes one event after `sys.hello`.
async fn serve(listener: TcpListener, push_after_hello: bool) {
    while let Ok((mut s, _)) = listener.accept().await {
        tokio::spawn(async move {
            let Some(mut cipher) = handshake(&mut s).await else { return };
            while let Some(f) = read_encrypted(&mut s, &mut cipher).await {
                match f.kind {
                    FrameKind::Ping => {
                        write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await
                    }
                    FrameKind::RpcRequest => {
                        let Ok(req) = RpcRequest::from_frame(&f) else { return };
                        let body = if req.method == "sys.hello" {
                            HelloInfo {
                                protocol_version: conduit_protocol::PROTOCOL_VERSION,
                                sdk_int: 35,
                                app_version: "test".into(),
                                device_model: "mock".into(), features: None,
                            }
                            .encode()
                            .unwrap_or_default()
                        } else {
                            req.body.clone()
                        };
                        let reply = RpcResponse { id: req.id, status: 200, body }.to_frame();
                        write_encrypted(&mut s, &mut cipher, &reply).await;
                        if push_after_hello && req.method == "sys.hello" {
                            let push = Push { topic: "event.push".into(), body: vec![9, 9] };
                            write_encrypted(&mut s, &mut cipher, &push.to_frame().expect("push"))
                                .await;
                        }
                    }
                    _ => {}
                }
            }
        });
    }
}

fn fast_config(port: u16) -> TransportConfig {
    let mut c = TransportConfig::new(port, SECRET.to_vec());
    c.ping_interval = Duration::from_millis(50);
    c.ping_timeout = Duration::from_millis(250);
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
    let mut rx = h.subscribe_session();
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if rx.borrow_and_update().state == want {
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

/// Forwards bytes verbatim until `skip` bytes have passed, then flips one byte.
async fn pipe_flip_after(mut src: tokio::net::tcp::OwnedReadHalf, mut dst: tokio::net::tcp::OwnedWriteHalf, skip: usize) {
    let mut buf = vec![0u8; 8192];
    let mut remaining = skip;
    let mut flipped = false;
    loop {
        let n = match src.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if flipped {
            if dst.write_all(&buf[..n]).await.is_err() {
                break;
            }
            continue;
        }
        if remaining >= n {
            remaining -= n;
            if dst.write_all(&buf[..n]).await.is_err() {
                break;
            }
            continue;
        }
        let idx = remaining;
        remaining = 0;
        if dst.write_all(&buf[..idx]).await.is_err() {
            break;
        }
        buf[idx] ^= 0x01;
        flipped = true;
        if dst.write_all(&buf[idx..n]).await.is_err() {
            break;
        }
    }
}

/// Forwards bytes verbatim in one direction.
async fn pipe(mut src: tokio::net::tcp::OwnedReadHalf, mut dst: tokio::net::tcp::OwnedWriteHalf) {
    let mut buf = vec![0u8; 8192];
    loop {
        let n = match src.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if dst.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
}

async fn proxy(listener: TcpListener, upstream_port: u16) {
    while let Ok((client, _)) = listener.accept().await {
        let Ok(server) = TcpStream::connect(("127.0.0.1", upstream_port)).await else {
            continue;
        };
        let (cr, cw) = client.into_split();
        let (sr, sw) = server.into_split();
        tokio::spawn(pipe(cr, sw));
        // The first post-auth server frame is the `sys.hello` answer: flip one ciphertext byte.
        tokio::spawn(pipe_flip_after(sr, cw, SERVER_HANDSHAKE_BYTES + HEADER_LEN));
    }
}

#[tokio::test]
async fn encrypted_session_carries_ping_rpc_and_push() {
    let (l, port) = listener().await;
    tokio::spawn(serve(l, true));
    let h = TransportHandle::spawn(fast_config(port), Arc::new(NoopHooks));
    let mut push_rx = h.subscribe_push();
    h.connect();
    wait_for(&h, ConnectionState::Active).await;

    let rtt = h.ping().await.expect("encrypted ping");
    assert!(rtt < Duration::from_secs(1));

    let echo = h.call("echo", vec![4, 5, 6]).await.expect("encrypted rpc");
    assert_eq!((echo.status, echo.body), (200, vec![4, 5, 6]));

    let push = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("push")
        .expect("recv");
    assert_eq!(push.topic, "event.push");
    assert_eq!(push.body, vec![9, 9]);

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
}

#[tokio::test]
async fn mitm_single_byte_flip_severs_the_tunnel() {
    let (upstream, upstream_port) = listener().await;
    tokio::spawn(serve(upstream, false));
    let (proxy_listener, proxy_port) = listener().await;
    tokio::spawn(proxy(proxy_listener, upstream_port));

    let h = TransportHandle::spawn(fast_config(proxy_port), Arc::new(NoopHooks));
    h.connect();
    wait_for(&h, ConnectionState::Reconnecting).await;

    let err = h.last_error().expect("decryption failure recorded");
    assert!(
        matches!(
            err,
            TransportError::Protocol(conduit_protocol::ProtocolError::DecryptFailed)
        ),
        "unexpected error: {err:?}"
    );
    // The corrupted hello answer never surfaced a peer or a usable tunnel.
    assert!(h.peer_info().is_none());
    assert!(h.ping().await.is_err());
}
