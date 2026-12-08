//! `sys.lan` end to end against an in-process mock companion on 127.0.0.1: a phone on its own
//! Mobile Hotspot, a phone with Wireless Mode off, a phone that predates the call, and a phone
//! that reports an address the Mac must never dial.

use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, LanStatus, RpcRequest, RpcResponse, ServerHandshake,
    SessionCipher, HEADER_LEN, METHOD_SYS_LAN,
};
use conduit_transport::{ConnectionState, NoopHooks, TransportConfig, TransportError, TransportHandle};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

async fn read_frame(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn write(s: &mut TcpStream, f: &Frame) {
    let _ = s.write_all(&f.encode().expect("encode")).await;
}

async fn handshake(s: &mut TcpStream) -> Option<SessionCipher> {
    let mut hs = ServerHandshake::new(SECRET, new_nonce().expect("nonce")).ok()?;
    let hello = read_frame(s).await?;
    let ch = hs.on_hello(&hello).ok()?;
    write(s, &ch).await;
    let proof = read_frame(s).await?;
    let (ok, cipher) = hs.on_proof(&proof).ok()?;
    write(s, &ok).await;
    Some(cipher)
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

/// Answers `sys.hello`, and `sys.lan` with `lan` (status, body).
async fn mock(listener: TcpListener, lan: (u16, Vec<u8>)) {
    let Ok((mut s, _)) = listener.accept().await else { return };
    let Some(mut cipher) = handshake(&mut s).await else { return };
    while let Some(f) = read_encrypted(&mut s, &mut cipher).await {
        match f.kind {
            FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                let (status, body) = match req.method.as_str() {
                    "sys.hello" => (200, HelloInfo {
                        protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 36,
                        app_version: "t".into(), device_model: "mock".into(), features: None,
                    }.encode().expect("hello")),
                    METHOD_SYS_LAN => lan.clone(),
                    _ => (404, vec![]),
                };
                let reply = RpcResponse { id: req.id, status, body }.to_frame();
                write_encrypted(&mut s, &mut cipher, &reply).await;
            }
            _ => {}
        }
    }
}

async fn connected(lan: (u16, Vec<u8>)) -> TransportHandle {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(mock(listener, lan));
    let h = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    h.connect();
    let mut rx = h.subscribe_session();
    let res = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if rx.borrow_and_update().state == ConnectionState::Active {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
    .await;
    assert!(res.is_ok(), "never became active");
    h
}

#[tokio::test]
async fn hotspot_phone_reports_its_softap_address() {
    let status = LanStatus {
        wireless_enabled: true,
        listening: true,
        port: 27777,
        hosts: vec![Ipv4Addr::new(10, 20, 30, 175)],
    };
    let h = connected((200, status.encode().expect("encode"))).await;
    assert_eq!(h.sys_lan().await.expect("sys.lan"), status);
    h.disconnect();
}

#[tokio::test]
async fn wireless_mode_off_reports_no_listener() {
    let off = LanStatus { wireless_enabled: false, listening: false, port: 27777, hosts: vec![] };
    let h = connected((200, off.encode().expect("encode"))).await;
    let got = h.sys_lan().await.expect("sys.lan");
    assert!(!got.wireless_enabled && !got.listening && got.hosts.is_empty());
    h.disconnect();
}

#[tokio::test]
async fn older_phone_answers_not_found() {
    let h = connected((404, vec![])).await;
    assert_eq!(h.sys_lan().await, Err(TransportError::Remote(404)));
    h.disconnect();
}

#[tokio::test]
async fn public_address_from_the_phone_is_rejected() {
    // flags listening|enabled, port 27777, one host 8.8.8.8: the Mac must never dial it.
    let h = connected((200, vec![0b11, 0x81, 0x6C, 1, 8, 8, 8, 8])).await;
    assert!(matches!(h.sys_lan().await, Err(TransportError::Protocol(_))), "public host accepted");
    h.disconnect();
}
