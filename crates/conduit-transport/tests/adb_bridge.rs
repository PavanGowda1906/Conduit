//! Encrypted ADB bridge end to end against an in-process mock companion on 127.0.0.1.
//!
//! The mock plays the phone: it accepts the `AdbBridge` role handshake, refuses anything that
//! declares the wrong role, and forwards stream bytes to a stand-in for `adbd` on its own
//! loopback. The bridge client under test is driven exactly like `adb` would drive it.

use conduit_protocol::stream::{StreamCloseReason, StreamMessage, INITIAL_STREAM_WINDOW, MAX_STREAM_CHUNK};
use conduit_protocol::{
    new_nonce, DirectionalCipher, Frame, FrameKind, Header, ServerHandshake, SessionRole, HEADER_LEN,
};
use conduit_transport::{is_reserved_local_port, BridgeConfig};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

/// What the mock phone observed, so the test can assert on the role it was given.
#[derive(Debug)]
struct Observed {
    role: SessionRole,
}

/// Mock phone: one `AdbBridge` session that forwards each stream to `upstream`.
async fn mock_phone(
    listener: TcpListener,
    upstream: std::net::SocketAddr,
    seen: mpsc::UnboundedSender<Observed>,
    bridge_sessions: Arc<AtomicUsize>,
) {
    loop {
        let Ok((socket, _)) = listener.accept().await else { return };
        let seen = seen.clone();
        let sessions = bridge_sessions.clone();
        tokio::spawn(async move {
            let (mut rd, mut wr) = socket.into_split();
            let mut hs = match ServerHandshake::new(SECRET, new_nonce().expect("nonce")) {
                Ok(h) => h,
                Err(_) => return,
            };
            let Some(hello) = read_plain(&mut rd).await else { return };
            let Ok(challenge) = hs.on_hello(&hello) else { return };
            if write_plain(&mut wr, &challenge).await.is_err() {
                return;
            }
            let Some(proof) = read_plain(&mut rd).await else { return };
            let Ok((ok, cipher)) = hs.on_proof(&proof) else { return };
            let role = hs.role();
            let _ = seen.send(Observed { role });
            // The phone only serves bridge streams on an AdbBridge session.
            if role != SessionRole::AdbBridge {
                return;
            }
            sessions.fetch_add(1, Ordering::SeqCst);
            if write_plain(&mut wr, &ok).await.is_err() {
                return;
            }
            let (send, mut recv) = cipher.split();
            let (out_tx, mut out_rx) = mpsc::channel::<Frame>(32);
            let writer = tokio::spawn(async move {
                let mut send = send;
                while let Some(f) = out_rx.recv().await {
                    let Ok(bytes) = send.seal_frame(&f) else { return };
                    if wr.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
            });

            // One task per stream pumping to the fake adbd, plus its inbound queue.
            let mut inbound: HashMap<u32, mpsc::Sender<Vec<u8>>> = HashMap::new();
            loop {
                let Some(frame) = read_sealed(&mut rd, &mut recv).await else { break };
                match frame.kind {
                    FrameKind::Ping => {
                        if out_tx.send(Frame::pong(frame.stream_id)).await.is_err() {
                            break;
                        }
                    }
                    FrameKind::Stream => {
                        let Ok((id, msg)) = StreamMessage::from_frame(&frame) else { break };
                        match msg {
                            StreamMessage::Open => {
                                let Ok(sock) = TcpStream::connect(upstream).await else {
                                    let f = StreamMessage::Close(StreamCloseReason::ConnectFailed)
                                        .to_frame(id)
                                        .expect("close");
                                    let _ = out_tx.send(f).await;
                                    continue;
                                };
                                let (mut srd, mut swr) = sock.into_split();
                                let (tx, mut rx) = mpsc::channel::<Vec<u8>>(16);
                                inbound.insert(id, tx);
                                tokio::spawn(async move {
                                    while let Some(b) = rx.recv().await {
                                        if swr.write_all(&b).await.is_err() {
                                            return;
                                        }
                                    }
                                    let _ = swr.shutdown().await;
                                });
                                let back = out_tx.clone();
                                tokio::spawn(async move {
                                    let mut window = conduit_transport::SendWindow::new();
                                    loop {
                                        let allow = window.allowance();
                                        if allow == 0 {
                                            // The test never starves the phone; stop if it does.
                                            return;
                                        }
                                        let mut buf = vec![0u8; allow];
                                        let n = match srd.read(&mut buf).await {
                                            Ok(0) | Err(_) => break,
                                            Ok(n) => n,
                                        };
                                        window.consume(n);
                                        buf.truncate(n);
                                        let Ok(f) = StreamMessage::Data(buf).to_frame(id) else { return };
                                        if back.send(f).await.is_err() {
                                            return;
                                        }
                                        // Keep the phone's own window topped up.
                                        window.grant(n as u32);
                                    }
                                    if let Ok(f) =
                                        StreamMessage::Close(StreamCloseReason::Normal).to_frame(id)
                                    {
                                        let _ = back.send(f).await;
                                    }
                                });
                            }
                            StreamMessage::Data(bytes) => {
                                let len = bytes.len();
                                if let Some(tx) = inbound.get(&id) {
                                    if tx.send(bytes).await.is_err() {
                                        inbound.remove(&id);
                                        continue;
                                    }
                                }
                                // Credit the Mac back for everything drained.
                                if let Ok(f) = StreamMessage::Credit(len as u32).to_frame(id) {
                                    if out_tx.send(f).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            StreamMessage::Close(_) => {
                                inbound.remove(&id);
                            }
                            StreamMessage::Credit(_) => {}
                        }
                    }
                    _ => {}
                }
            }
            writer.abort();
        });
    }
}

/// Fake `adbd`: echoes every byte back, uppercased, so the test can prove both directions.
async fn fake_adbd(listener: TcpListener) {
    loop {
        let Ok((socket, _)) = listener.accept().await else { return };
        tokio::spawn(async move {
            let (mut rd, mut wr) = socket.into_split();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = match rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let upper: Vec<u8> = buf[..n].iter().map(|b| b.to_ascii_uppercase()).collect();
                if wr.write_all(&upper).await.is_err() {
                    break;
                }
            }
            let _ = wr.shutdown().await;
        });
    }
}

async fn read_plain(rd: &mut tokio::net::tcp::OwnedReadHalf) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    rd.read_exact(&mut head).await.ok()?;
    let header = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; header.payload_len as usize];
    rd.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: header.flags, kind: header.kind, stream_id: header.stream_id, payload })
}

async fn write_plain(
    wr: &mut tokio::net::tcp::OwnedWriteHalf,
    frame: &Frame,
) -> std::io::Result<()> {
    let bytes = frame.encode().map_err(std::io::Error::other)?;
    wr.write_all(&bytes).await
}

async fn read_sealed(
    rd: &mut tokio::net::tcp::OwnedReadHalf,
    cipher: &mut DirectionalCipher,
) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    rd.read_exact(&mut head).await.ok()?;
    let header = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; header.payload_len as usize];
    rd.read_exact(&mut payload).await.ok()?;
    cipher.open_frame(&head, &payload).ok()
}

struct Harness {
    bridge: conduit_transport::BridgeHandle,
    roles: mpsc::UnboundedReceiver<Observed>,
    sessions: Arc<AtomicUsize>,
}

async fn harness() -> Harness {
    let adbd = TcpListener::bind("127.0.0.1:0").await.expect("adbd");
    let adbd_addr = adbd.local_addr().expect("adbd addr");
    tokio::spawn(fake_adbd(adbd));

    let phone = TcpListener::bind("127.0.0.1:0").await.expect("phone");
    let phone_addr = phone.local_addr().expect("phone addr");
    let (tx, roles) = mpsc::unbounded_channel();
    let sessions = Arc::new(AtomicUsize::new(0));
    tokio::spawn(mock_phone(phone, adbd_addr, tx, sessions.clone()));

    let mut config = BridgeConfig::new(SECRET.to_vec(), phone_addr);
    config.ping_interval = Duration::from_millis(200);
    let bridge = conduit_transport::bridge::start(config).await.expect("bridge start");
    Harness { bridge, roles, sessions }
}

#[tokio::test]
async fn bridge_port_is_loopback_only_and_outside_reserved_ranges() {
    let h = harness().await;
    let port = h.bridge.local_port();
    assert!(!is_reserved_local_port(port));
    // Reachable on loopback.
    TcpStream::connect(("127.0.0.1", port)).await.expect("loopback connect");
    // Not reachable through this machine's own LAN address.
    if let Some(ip) = local_ipv4() {
        let addr = std::net::SocketAddr::from((ip, port));
        let probe = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500));
        assert!(probe.is_err(), "bridge must not be reachable off loopback");
    }
}

fn local_ipv4() -> Option<std::net::Ipv4Addr> {
    // Any non-loopback IPv4 this machine answers on; skipped when there is none.
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

#[tokio::test]
async fn adb_bytes_round_trip_through_the_encrypted_tunnel() {
    let mut h = harness().await;
    let mut client = TcpStream::connect(("127.0.0.1", h.bridge.local_port()))
        .await
        .expect("connect bridge");
    client.write_all(b"host:version").await.expect("write");

    let mut got = vec![0u8; 12];
    tokio::time::timeout(Duration::from_secs(5), client.read_exact(&mut got))
        .await
        .expect("no reply in time")
        .expect("read");
    assert_eq!(&got, b"HOST:VERSION");

    let observed = tokio::time::timeout(Duration::from_secs(5), h.roles.recv())
        .await
        .expect("role")
        .expect("observed");
    assert_eq!(observed.role, SessionRole::AdbBridge, "bridge must declare its role");
}

#[tokio::test]
async fn several_adb_connections_share_one_bridge_session() {
    let h = harness().await;
    let mut clients = Vec::new();
    for i in 0..3u8 {
        let mut c = TcpStream::connect(("127.0.0.1", h.bridge.local_port()))
            .await
            .expect("connect");
        let payload = vec![b'a' + i; 8];
        c.write_all(&payload).await.expect("write");
        let mut got = vec![0u8; 8];
        tokio::time::timeout(Duration::from_secs(5), c.read_exact(&mut got))
            .await
            .expect("reply")
            .expect("read");
        assert_eq!(got, vec![b'A' + i; 8]);
        clients.push(c);
    }
    assert_eq!(h.sessions.load(Ordering::SeqCst), 1, "one handshake for all streams");
}

/// More bytes than one credit window, so the sender must block and resume on credit.
#[tokio::test]
async fn transfer_larger_than_the_credit_window_completes() {
    let h = harness().await;
    let total = INITIAL_STREAM_WINDOW as usize * 3 + MAX_STREAM_CHUNK;
    let client = TcpStream::connect(("127.0.0.1", h.bridge.local_port()))
        .await
        .expect("connect");
    let (mut rd, mut wr) = client.into_split();
    let (done_tx, done_rx) = oneshot::channel();
    tokio::spawn(async move {
        let mut seen = 0usize;
        let mut buf = vec![0u8; 64 * 1024];
        while seen < total {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    assert!(buf[..n].iter().all(|b| *b == b'X'), "payload corrupted");
                    seen += n;
                }
            }
        }
        let _ = done_tx.send(seen);
    });
    let chunk = vec![b'x'; 32 * 1024];
    let mut written = 0usize;
    while written < total {
        let n = chunk.len().min(total - written);
        wr.write_all(&chunk[..n]).await.expect("write");
        written += n;
    }
    let seen = tokio::time::timeout(Duration::from_secs(30), done_rx)
        .await
        .expect("transfer stalled: credit was never returned")
        .expect("receiver");
    assert_eq!(seen, total, "every byte must arrive, losslessly and in order");
}

#[tokio::test]
async fn closing_the_local_socket_closes_the_stream() {
    let h = harness().await;
    let mut client = TcpStream::connect(("127.0.0.1", h.bridge.local_port()))
        .await
        .expect("connect");
    client.write_all(b"ping").await.expect("write");
    let mut got = vec![0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), client.read_exact(&mut got))
        .await
        .expect("reply")
        .expect("read");
    drop(client);

    // The session survives and still serves a fresh connection.
    let mut next = TcpStream::connect(("127.0.0.1", h.bridge.local_port()))
        .await
        .expect("reconnect");
    next.write_all(b"again").await.expect("write");
    let mut got2 = vec![0u8; 5];
    tokio::time::timeout(Duration::from_secs(5), next.read_exact(&mut got2))
        .await
        .expect("reply")
        .expect("read");
    assert_eq!(&got2, b"AGAIN");
    assert_eq!(h.sessions.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn stopping_the_bridge_releases_the_port() {
    let h = harness().await;
    let port = h.bridge.local_port();
    h.bridge.stop();
    // Give the listener a moment to drop.
    for _ in 0..50 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("bridge port still accepting after stop");
}

/// Stop must also end live connections, so `adb` sees the device go away instead of a socket
/// that hangs open with nothing behind it.
#[tokio::test]
async fn stopping_the_bridge_closes_live_connections() {
    let h = harness().await;
    let mut client = TcpStream::connect(("127.0.0.1", h.bridge.local_port()))
        .await
        .expect("connect");
    client.write_all(b"ping").await.expect("write");
    let mut got = vec![0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), client.read_exact(&mut got))
        .await
        .expect("reply")
        .expect("read");
    assert_eq!(&got, b"PING");

    h.bridge.stop();
    let mut buf = [0u8; 16];
    let read = tokio::time::timeout(Duration::from_secs(5), client.read(&mut buf))
        .await
        .expect("a live connection must end when the bridge stops");
    assert!(matches!(read, Ok(0) | Err(_)), "expected EOF, read {read:?}");
}
