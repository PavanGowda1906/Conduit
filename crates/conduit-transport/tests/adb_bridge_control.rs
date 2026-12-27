//! Bridge control on the Control session: status from `sys.hello`, `adb.bridge.state` pushes and
//! `adb.bridge.*` replies, plus the guards on `start_adb_bridge`. Mock companion on 127.0.0.1.

use conduit_protocol::adb_bridge::{
    decode_arm, decode_set_enabled, AdbBridgeStatus, METHOD_ADB_BRIDGE_ARM, METHOD_ADB_BRIDGE_DISARM,
    METHOD_ADB_BRIDGE_SET_ENABLED, TOPIC_ADB_BRIDGE_STATE,
};
use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, PeerFeatures, Push, RpcRequest, RpcResponse,
    ServerHandshake, SessionCipher, CAP_ADB_BRIDGE, CAP_SESSION_ROLES, HEADER_LEN,
};
use conduit_transport::{BridgeError, ConnectionState, NoopHooks, TransportConfig, TransportHandle};
use std::sync::{Arc, Mutex};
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

async fn read_sealed(s: &mut TcpStream, c: &mut SessionCipher) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    c.decrypt_frame(&head, &payload).ok()
}

async fn write_sealed(s: &mut TcpStream, c: &mut SessionCipher, f: &Frame) {
    if let Ok(b) = c.encrypt_frame(f) {
        let _ = s.write_all(&b).await;
    }
}

/// A phone with the bridge switch in memory, like `AdbBridgeController`.
async fn phone(mut s: TcpStream, features: bool, state: Arc<Mutex<AdbBridgeStatus>>) {
    let mut hs = ServerHandshake::new(SECRET, new_nonce().expect("nonce")).expect("hs");
    let Some(hello) = read_frame(&mut s).await else { return };
    let Ok(ch) = hs.on_hello(&hello) else { return };
    let _ = s.write_all(&ch.encode().expect("ch")).await;
    let Some(proof) = read_frame(&mut s).await else { return };
    let Ok((ok, mut c)) = hs.on_proof(&proof) else { return };
    let _ = s.write_all(&ok.encode().expect("ok")).await;
    while let Some(f) = read_sealed(&mut s, &mut c).await {
        match f.kind {
            FrameKind::Ping => write_sealed(&mut s, &mut c, &Frame::pong(f.stream_id)).await,
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                let (status, body) = match req.method.as_str() {
                    "sys.hello" => {
                        let info = HelloInfo {
                            protocol_version: 3,
                            sdk_int: 36,
                            app_version: "t".into(),
                            device_model: "mock".into(),
                            features: features.then(|| PeerFeatures {
                                capabilities: CAP_SESSION_ROLES | CAP_ADB_BRIDGE,
                                adb_bridge: *state.lock().expect("state"),
                            }),
                        };
                        (200, info.encode().expect("hello"))
                    }
                    METHOD_ADB_BRIDGE_SET_ENABLED => {
                        let on = decode_set_enabled(&req.body).expect("body");
                        let mut st = state.lock().expect("state");
                        *st = if on { AdbBridgeStatus { enabled: true, ..*st } } else { AdbBridgeStatus::default() };
                        (200, st.encode().expect("status"))
                    }
                    METHOD_ADB_BRIDGE_ARM => {
                        let port = decode_arm(&req.body).expect("port");
                        let mut st = state.lock().expect("state");
                        if st.enabled {
                            st.armed_port = Some(port);
                            (200, st.encode().expect("status"))
                        } else {
                            (409, Vec::new())
                        }
                    }
                    METHOD_ADB_BRIDGE_DISARM => {
                        let mut st = state.lock().expect("state");
                        st.armed_port = None;
                        (200, st.encode().expect("status"))
                    }
                    // Not a real call: makes the phone push a state change, as when the phone's
                    // owner flips the switch locally.
                    "test.push_disable" => {
                        let body = {
                            let mut st = state.lock().expect("state");
                            *st = AdbBridgeStatus::default();
                            st.encode().expect("s")
                        };
                        let p = Push { topic: TOPIC_ADB_BRIDGE_STATE.into(), body };
                        write_sealed(&mut s, &mut c, &p.to_frame().expect("push")).await;
                        (200, Vec::new())
                    }
                    _ => (404, Vec::new()),
                };
                write_sealed(&mut s, &mut c, &RpcResponse { id: req.id, status, body }.to_frame()).await;
            }
            _ => {}
        }
    }
}

async fn connected(features: bool, initial: AdbBridgeStatus) -> TransportHandle {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    let state = Arc::new(Mutex::new(initial));
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(phone(s, features, state.clone()));
        }
    });
    let mut cfg = TransportConfig::new(port, SECRET.to_vec());
    cfg.ping_interval = Duration::from_millis(100);
    cfg.handshake_timeout = Duration::from_millis(500);
    let h = TransportHandle::spawn(cfg, Arc::new(NoopHooks));
    h.connect();
    let mut rx = h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(5), async {
        while rx.borrow_and_update().state != ConnectionState::Active {
            rx.changed().await.expect("state");
        }
    })
    .await
    .expect("active");
    // Wait for sys.hello to land.
    tokio::time::timeout(Duration::from_secs(5), async {
        while h.peer_info().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("hello");
    h
}

async fn wait_status(h: &TransportHandle, want: Option<AdbBridgeStatus>) {
    let ok = tokio::time::timeout(Duration::from_secs(5), async {
        while h.adb_bridge_status() != want {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(ok.is_ok(), "status never became {want:?}, is {:?}", h.adb_bridge_status());
}

#[tokio::test]
async fn status_comes_from_the_hello() {
    let armed = AdbBridgeStatus { enabled: true, armed_port: Some(64946) };
    let h = connected(true, armed).await;
    assert!(h.peer_supports_adb_bridge());
    wait_status(&h, Some(armed)).await;
}

#[tokio::test]
async fn an_older_phone_reports_no_bridge() {
    let h = connected(false, AdbBridgeStatus::default()).await;
    assert!(!h.peer_supports_adb_bridge());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.adb_bridge_status(), None);
}

#[tokio::test]
async fn control_calls_update_the_status() {
    let h = connected(true, AdbBridgeStatus::default()).await;
    assert_eq!(
        h.adb_bridge_arm(50000).await,
        Err(conduit_transport::TransportError::Remote(409)),
        "arming needs the switch"
    );
    let on = h.adb_bridge_set_enabled(true).await.expect("enable");
    assert_eq!(on, AdbBridgeStatus { enabled: true, armed_port: None });
    let armed = h.adb_bridge_arm(64946).await.expect("arm");
    assert_eq!(armed.armed_port, Some(64946));
    assert_eq!(h.adb_bridge_status(), Some(armed));
    let disarmed = h.adb_bridge_disarm().await.expect("disarm");
    assert_eq!(disarmed, AdbBridgeStatus { enabled: true, armed_port: None });
    assert_eq!(h.adb_bridge_status(), Some(disarmed));
}

#[tokio::test]
async fn a_push_from_the_phone_updates_the_status() {
    let armed = AdbBridgeStatus { enabled: true, armed_port: Some(64946) };
    let h = connected(true, armed).await;
    wait_status(&h, Some(armed)).await;
    h.call("test.push_disable", Vec::new()).await.expect("trigger");
    wait_status(&h, Some(AdbBridgeStatus::default())).await;
}

#[tokio::test]
async fn an_out_of_range_port_never_reaches_the_phone() {
    let h = connected(true, AdbBridgeStatus { enabled: true, armed_port: None }).await;
    // adb's own server port: never an armed port (5555, shared with Shizuku, is).
    assert!(h.adb_bridge_arm(5037).await.is_err());
    assert_eq!(h.adb_bridge_status().and_then(|s| s.armed_port), None);
}

/// The control tunnel here is on the loopback (USB) route: the bridge is Wi-Fi only.
#[tokio::test]
async fn the_bridge_only_starts_on_a_lan_route() {
    let h = connected(true, AdbBridgeStatus { enabled: true, armed_port: Some(50000) }).await;
    assert!(matches!(h.start_adb_bridge().await, Err(BridgeError::NotOnLan)));
}
