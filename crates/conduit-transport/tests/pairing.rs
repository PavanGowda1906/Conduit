//! End-to-end loopback pairing + immediate Protocol v3 PFS tunnel tests.

use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, PairingUri, ProtocolError, RpcRequest,
    RpcResponse, ServerHandshake, SessionCipher, HEADER_LEN, PROTOCOL_VERSION,
};
use conduit_transport::{
    pair_with_uri, ConnectionState, NoopHooks, PairingListener, TransportConfig, TransportError,
    TransportHandle,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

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

async fn serve_v3_tunnel(mut s: TcpStream, secret: Vec<u8>) {
    let Ok(mut hs) = ServerHandshake::new(&secret, new_nonce().expect("nonce")) else {
        return;
    };
    let Some(hello) = read_plain(&mut s).await else { return };
    let ch = match hs.on_hello(&hello) {
        Ok(f) => f,
        Err(e) => {
            write_plain(&mut s, &ServerHandshake::reject_frame(&e)).await;
            return;
        }
    };
    write_plain(&mut s, &ch).await;
    let Some(proof) = read_plain(&mut s).await else { return };
    let Ok((ok, mut cipher)) = hs.on_proof(&proof) else { return };
    write_plain(&mut s, &ok).await;

    while let Some(f) = read_encrypted(&mut s, &mut cipher).await {
        match f.kind {
            FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                let body = if req.method == "sys.hello" {
                    HelloInfo {
                        protocol_version: PROTOCOL_VERSION,
                        sdk_int: 35,
                        app_version: "paired".into(),
                        device_model: "Pixel 9".into(), features: None,
                    }
                    .encode()
                    .unwrap_or_default()
                } else {
                    req.body
                };
                write_encrypted(&mut s, &mut cipher, &RpcResponse { id: req.id, status: 200, body }.to_frame()).await;
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn loopback_pairing_then_immediate_v3_pfs_tunnel() {
    let listener = PairingListener::bind_loopback("Pixel 9").await.expect("bind");
    let uri = listener.uri_string();
    let pairing_port = listener.port();

    let persisted_key: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let persisted_clone = Arc::clone(&persisted_key);
    let server_task = tokio::spawn(async move {
        listener
            .serve_until_paired(|creds| {
                *persisted_clone.lock().expect("lock") = Some(creds.session_key.to_vec());
                Ok(())
            })
            .await
    });

    let client_creds = pair_with_uri(&uri, "MacBook Pro").await.expect("pair_with_uri");
    let server_creds = server_task.await.expect("join").expect("server creds");

    assert_eq!(client_creds.session_key, server_creds.session_key);
    assert_eq!(client_creds.peer_id, server_creds.peer_id);
    assert_eq!(client_creds.sas_code, server_creds.sas_code);
    assert_eq!(client_creds.device_name, "Pixel 9");
    assert_eq!(server_creds.device_name, "MacBook Pro");

    // Listener must immediately close after 1 successful pairing.
    assert!(TcpStream::connect(("127.0.0.1", pairing_port)).await.is_err());

    // Now start a v3 PFS tunnel using the newly paired key.
    let secret = persisted_key.lock().expect("lock").clone().expect("persisted");
    let tunnel_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind tunnel");
    let tunnel_port = tunnel_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = tunnel_listener.accept().await {
            tokio::spawn(serve_v3_tunnel(s, secret.clone()));
        }
    });

    let mut cfg = TransportConfig::new(tunnel_port, client_creds.session_key.to_vec());
    cfg.ping_interval = Duration::from_millis(50);
    cfg.handshake_timeout = Duration::from_millis(500);
    let h = TransportHandle::spawn(cfg, Arc::new(NoopHooks));
    h.connect();

    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|s| s.state == ConnectionState::Active))
        .await
        .expect("timeout")
        .expect("watch");

    assert!(h.ping().await.is_ok());
    let resp = h.call("echo", b"pfs-ok".to_vec()).await.expect("rpc");
    assert_eq!((resp.status, resp.body), (200, b"pfs-ok".to_vec()));
    h.disconnect();
}

#[tokio::test]
async fn pairing_listener_shuts_down_after_three_failed_attempts() {
    let listener = PairingListener::bind_loopback("Pixel 9").await.expect("bind");
    let uri = listener.uri_string();
    let port = listener.port();
    let mut bad_uri = PairingUri::parse(&uri).expect("parse");
    bad_uri.token[0] ^= 0xff;
    let bad_uri_str = bad_uri.encode();

    let server_task = tokio::spawn(async move {
        listener
            .serve_with_limits(Duration::from_secs(10), Duration::from_secs(1), 3, |_| Ok(()))
            .await
    });

    for attempt in 1..=3 {
        let err = pair_with_uri(&bad_uri_str, "Attacker").await.unwrap_err();
        if attempt < 3 {
            assert!(
                matches!(err, TransportError::Protocol(ProtocolError::PeerRejected(2))),
                "attempt {attempt}: {err:?}"
            );
        } else {
            assert!(
                matches!(err, TransportError::Protocol(ProtocolError::PeerRejected(4))),
                "3rd attempt locks: {err:?}"
            );
        }
    }

    let server_err = server_task.await.expect("join").unwrap_err();
    assert!(matches!(
        server_err,
        TransportError::Protocol(ProtocolError::PeerRejected(4))
    ));
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

/// F-44: connections that never present a proof (probes, garbage, stalls) do not use up the
/// failed-attempt budget, so the real phone can still pair afterwards.
#[tokio::test]
async fn junk_connections_do_not_count_toward_the_lockout() {
    let listener = PairingListener::bind_loopback("Pixel 9").await.expect("bind");
    let uri = listener.uri_string();
    let port = listener.port();
    let server_task = tokio::spawn(async move {
        listener
            .serve_with_limits(Duration::from_secs(10), Duration::from_millis(200), 2, |_| Ok(()))
            .await
    });
    for _ in 0..4 {
        let mut junk = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
        let _ = junk.write_all(b"GET / HTTP/1.1\r\n\r\n").await;
        let mut sink = Vec::new();
        let _ = junk.read_to_end(&mut sink).await;
    }
    let creds = pair_with_uri(&uri, "MacBook").await.expect("pair after junk");
    let server = server_task.await.expect("join").expect("server paired");
    assert_eq!(creds.session_key, server.session_key);
}

#[tokio::test]
async fn pairing_listener_enforces_ttl_and_read_timeout() {
    let listener = PairingListener::bind_loopback("Pixel 9").await.expect("bind");
    let port = listener.port();
    let server_task = tokio::spawn(async move {
        listener
            .serve_with_limits(Duration::from_millis(250), Duration::from_millis(80), 3, |_| Ok(()))
            .await
    });

    // Connect and stall without sending PAIR_HELLO -> triggers read timeout (attempt 1), then TTL expires.
    let _stalled = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    let err = server_task.await.expect("join").unwrap_err();
    assert_eq!(err, TransportError::Timeout);
}
