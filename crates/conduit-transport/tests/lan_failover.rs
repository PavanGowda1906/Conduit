//! End-to-end tests for USB-preferred / LAN-failover routing, route switching, public IP
//! rejection, clipboard watcher suspension on LAN, and LAN pairing remote host discovery.

use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, RpcRequest, RpcResponse, ServerHandshake,
    SessionCipher, HEADER_LEN, PROTOCOL_VERSION,
};
use conduit_transport::{
    pair_with_uri, AdbHooks, AgentIo, AgentLauncher, ConnectionState, HookError, HookFuture,
    LanEndpoint, LaunchFuture, NoopHooks, PairingListener, TransportConfig, TransportHandle,
    TransportMode, TransportRoute,
};
use std::net::{IpAddr, Ipv4Addr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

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

async fn serve_v3_echo(mut s: TcpStream, model: &str) {
    let Ok(mut hs) = ServerHandshake::new(SECRET, new_nonce().expect("nonce")) else {
        return;
    };
    let Some(hello) = read_plain(&mut s).await else { return };
    let Ok(ch) = hs.on_hello(&hello) else { return };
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
                        app_version: "7.5".into(),
                        device_model: model.into(), features: None,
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

struct ToggleUsbHooks {
    allow_usb: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
}

impl AdbHooks for ToggleUsbHooks {
    fn ensure_forward(&self, _port: u16) -> HookFuture<'_> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if self.allow_usb.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(HookError::Status(1))
            }
        })
    }

    fn start_service(&self) -> HookFuture<'_> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if self.allow_usb.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(HookError::Status(1))
            }
        })
    }
}

struct CountingLauncher {
    launches: Arc<AtomicUsize>,
}

struct DummyIo;
impl AsyncRead for DummyIo {
    fn poll_read(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Poll::Pending
    }
}

impl AgentLauncher for CountingLauncher {
    fn launch(&self) -> LaunchFuture<'_> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(AgentIo {
                stdout: Box::new(DummyIo),
                stdin: None,
                child: None,
            })
        })
    }
}

#[tokio::test]
async fn usb_failure_fails_over_to_ordered_lan_candidate_over_pfs() {
    let lan_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind lan");
    let lan_port = lan_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = lan_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "LAN-Pixel"));
        }
    });

    // Bind and immediately drop a closed port to test candidate failover order.
    let closed_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind closed");
    let dead_port = closed_listener.local_addr().expect("addr").port();
    drop(closed_listener);

    let hooks = Arc::new(ToggleUsbHooks {
        allow_usb: Arc::new(AtomicBool::new(false)),
        calls: Arc::new(AtomicUsize::new(0)),
    });

    let mut cfg = TransportConfig::new(dead_port, SECRET.to_vec());
    cfg.ping_interval = Duration::from_millis(60);
    cfg.handshake_timeout = Duration::from_millis(500);
    cfg.lan_connect_timeout = Duration::from_millis(300);

    let h = TransportHandle::spawn(cfg, hooks);
    // Reject public IP endpoint.
    assert!(h
        .set_lan_endpoints(vec![LanEndpoint {
            host: IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            port: lan_port,
        }])
        .is_err());

    let localhost = IpAddr::V4(Ipv4Addr::LOCALHOST);
    h.set_lan_endpoints(vec![
        LanEndpoint::new(localhost, dead_port).expect("dead"),
        LanEndpoint::new(localhost, lan_port).expect("live"),
    ])
    .expect("set endpoints");

    h.connect();
    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|s| s.state == ConnectionState::Active))
        .await
        .expect("timeout")
        .expect("watch");

    assert_eq!(
        h.active_route(),
        Some(TransportRoute::LanTcp { host: localhost, port: lan_port })
    );
    let resp = h.call("echo", b"wifi-pfs".to_vec()).await.expect("call");
    assert_eq!(resp.body, b"wifi-pfs");
    assert_eq!(h.peer_info().expect("peer").device_model, "LAN-Pixel");
    h.disconnect();
}

#[tokio::test]
async fn usb_is_preferred_over_lan_when_both_available_in_auto_mode() {
    let lan_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind lan");
    let lan_port = lan_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = lan_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "LAN-Node"));
        }
    });

    let usb_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind usb");
    let usb_port = usb_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = usb_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "USB-Node"));
        }
    });

    let hooks = Arc::new(ToggleUsbHooks {
        allow_usb: Arc::new(AtomicBool::new(true)),
        calls: Arc::new(AtomicUsize::new(0)),
    });

    let mut cfg = TransportConfig::new(usb_port, SECRET.to_vec());
    cfg.mode = TransportMode::Auto;
    cfg.lan_endpoints = vec![LanEndpoint::new(IpAddr::V4(Ipv4Addr::LOCALHOST), lan_port).expect("ep")];
    cfg.ping_interval = Duration::from_millis(50);

    let h = TransportHandle::spawn(cfg, hooks);
    h.connect();
    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|s| s.state == ConnectionState::Active))
        .await
        .expect("timeout")
        .expect("watch");

    assert_eq!(h.active_route(), Some(TransportRoute::UsbLoopback));
    let _ = h.ping().await.expect("ping");
    assert_eq!(h.peer_info().expect("peer").device_model, "USB-Node");
    h.disconnect();
}

#[tokio::test]
async fn wifi_only_skips_adb_hooks_and_mode_switch_reconnects() {
    let lan_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind lan");
    let lan_port = lan_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = lan_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "LAN-Node"));
        }
    });

    let usb_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind usb");
    let usb_port = usb_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = usb_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "USB-Node"));
        }
    });

    let hook_calls = Arc::new(AtomicUsize::new(0));
    let hooks = Arc::new(ToggleUsbHooks {
        allow_usb: Arc::new(AtomicBool::new(true)),
        calls: Arc::clone(&hook_calls),
    });

    let mut cfg = TransportConfig::new(usb_port, SECRET.to_vec());
    cfg.mode = TransportMode::WifiOnly;
    cfg.lan_endpoints = vec![LanEndpoint::new(IpAddr::V4(Ipv4Addr::LOCALHOST), lan_port).expect("ep")];
    cfg.ping_interval = Duration::from_millis(50);

    let h = TransportHandle::spawn(cfg, hooks);
    h.connect();

    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|s| s.state == ConnectionState::Active))
        .await
        .expect("timeout")
        .expect("watch");

    assert_eq!(hook_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        h.active_route(),
        Some(TransportRoute::LanTcp { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: lan_port })
    );

    // Switch to UsbOnly while active -> immediately tears down LAN and moves to USB.
    h.set_transport_mode(TransportMode::UsbOnly);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if h.active_route() == Some(TransportRoute::UsbLoopback)
                && h.state() == ConnectionState::Active
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("usb switch");
    assert!(hook_calls.load(Ordering::SeqCst) > 0);
    h.disconnect();
}

#[tokio::test]
async fn shell_clipboard_watcher_is_suspended_on_lan_tcp_and_resumed_on_usb() {
    let lan_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind lan");
    let lan_port = lan_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = lan_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "LAN"));
        }
    });

    let usb_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind usb");
    let usb_port = usb_listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = usb_listener.accept().await {
            tokio::spawn(serve_v3_echo(s, "USB"));
        }
    });

    let launches = Arc::new(AtomicUsize::new(0));
    let launcher = Arc::new(CountingLauncher { launches: Arc::clone(&launches) });

    let mut cfg = TransportConfig::new(usb_port, SECRET.to_vec());
    cfg.mode = TransportMode::WifiOnly;
    cfg.lan_endpoints = vec![LanEndpoint::new(IpAddr::V4(Ipv4Addr::LOCALHOST), lan_port).expect("ep")];
    cfg.ping_interval = Duration::from_millis(50);

    let h = TransportHandle::spawn_with_clipboard(cfg, Arc::new(NoopHooks), Some(launcher));
    h.set_clipboard_autosync(true);
    h.connect();

    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(3), rx.wait_for(|s| s.state == ConnectionState::Active))
        .await
        .expect("active lan")
        .expect("watch");
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(launches.load(Ordering::SeqCst), 0, "clipboard agent must stay off on LAN");

    h.set_transport_mode(TransportMode::UsbOnly);
    tokio::time::timeout(Duration::from_secs(3), async {
        while launches.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("clipboard agent resumes on USB");
    h.disconnect();
}

#[tokio::test]
async fn pairing_listener_bind_ip_rejects_public_and_learns_remote_host() {
    assert!(PairingListener::bind_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), "Bad").await.is_err());

    let listener = PairingListener::bind_ip(IpAddr::V4(Ipv4Addr::LOCALHOST), "MacBook Pro")
        .await
        .expect("bind");
    let uri = listener.uri_string();

    let server_task = tokio::spawn(async move {
        listener
            .serve_until_paired_with_remote(None, |_creds, _ip| Ok(()))
            .await
    });

    let client_creds = pair_with_uri(&uri, "Pixel 9").await.expect("pair");
    let outcome = server_task.await.expect("join").expect("outcome");
    assert_eq!(outcome.remote_host, IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(outcome.credentials.session_key, client_creds.session_key);
    assert_eq!(outcome.credentials.peer_id, client_creds.peer_id);
}

/// Plan 1.2: the fastest TCP answer is not the phone (another device on the reused address,
/// another Conduit phone): its failed handshake drops it, and the real phone behind the next
/// candidate is reached in the same cycle instead of the impostor winning every race.
#[tokio::test]
async fn an_impostor_that_wins_the_race_does_not_hide_the_phone() {
    let impostor = TcpListener::bind("127.0.0.1:0").await.expect("bind impostor");
    let impostor_port = impostor.local_addr().expect("addr").port();
    let impostor_hits = Arc::new(AtomicUsize::new(0));
    let hits = Arc::clone(&impostor_hits);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = impostor.accept().await {
            hits.fetch_add(1, Ordering::SeqCst);
            // Reads the hello, then hangs up: the handshake fails at once.
            let _ = read_plain(&mut s).await;
        }
    });
    let phone = TcpListener::bind("127.0.0.1:0").await.expect("bind phone");
    let phone_port = phone.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = phone.accept().await {
            tokio::spawn(serve_v3_echo(s, "Phone"));
        }
    });

    let mut cfg = TransportConfig::new(1, SECRET.to_vec());
    cfg.mode = TransportMode::WifiOnly;
    let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
    // The impostor is listed (and so dialled) first.
    cfg.lan_endpoints = vec![LanEndpoint::new(lo, impostor_port).expect("ep"), LanEndpoint::new(lo, phone_port).expect("ep")];
    cfg.ping_interval = Duration::from_millis(50);
    let h = TransportHandle::spawn(cfg, Arc::new(NoopHooks));
    h.connect();
    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(|s| s.state == ConnectionState::Active))
        .await
        .expect("timeout")
        .expect("watch");
    assert_eq!(h.active_route(), Some(TransportRoute::LanTcp { host: lo, port: phone_port }));
    assert_eq!(impostor_hits.load(Ordering::SeqCst), 1, "one try at the impostor, then the phone");
    h.disconnect();
}
