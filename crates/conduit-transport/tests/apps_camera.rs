//! App catalog / icon / camera RPCs and the `camera.orientation` feed against an in-process mock
//! companion on 127.0.0.1.

use conduit_protocol::apps_camera::{
    decode_icons_request, encode_app_list, encode_icons, METHOD_APPS_ICONS, METHOD_APPS_LIST,
    METHOD_CAMERA_SENSORS, METHOD_CAMERA_TORCH, METHOD_CAMERA_WATCH_ORIENTATION,
};
use conduit_protocol::device::decode_bool_body;
use conduit_protocol::{
    new_nonce, AppEntry, AppIcon, CameraSensorInfo, Frame, FrameKind, Header, HelloInfo, OrientationEvent,
    RpcRequest, RpcResponse, ServerHandshake, SessionCipher, TorchAction, TorchState, HEADER_LEN,
};
use conduit_transport::{
    CameraOrientationFeed, NoopHooks, OrientationUpdate, TransportConfig, TransportError, TransportHandle,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
const PNG: [u8; 9] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 7];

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

fn apps() -> Vec<AppEntry> {
    vec![
        AppEntry {
            package: "com.android.camera".into(),
            label: "Camera".into(),
            version_name: "1".into(),
            is_system: true,
            last_update_ms: 1,
            category: None,
        },
        AppEntry {
            package: "com.spotify.music".into(),
            label: "Spotify".into(),
            version_name: "9.0".into(),
            is_system: false,
            last_update_ms: 2,
            category: None,
        },
    ]
}

fn ev(physical_deg: u16, display_rotation: u8) -> OrientationEvent {
    OrientationEvent { physical_deg, display_rotation }
}

type Seen = Arc<Mutex<Vec<String>>>;

async fn mock(listener: TcpListener, mut close: mpsc::UnboundedReceiver<()>, seen: Seen) {
    let Ok((mut s, _)) = listener.accept().await else { return };
    let Some(mut cipher) = handshake(&mut s).await else { return };
    let mut watching = false;
    let mut torch = false;
    loop {
        tokio::select! {
            _ = close.recv() => return,
            f = read_encrypted(&mut s, &mut cipher) => {
                let Some(f) = f else { return };
                match f.kind {
                    FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
                    FrameKind::RpcRequest => {
                        let Ok(req) = RpcRequest::from_frame(&f) else { return };
                        let mut pushes = Vec::new();
                        let (status, body) = match req.method.as_str() {
                            "sys.hello" => (200, HelloInfo {
                                protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 35,
                                app_version: "t".into(), device_model: "mock".into(), features: None,
                            }.encode().expect("hello")),
                            METHOD_APPS_LIST => {
                                let sys = decode_bool_body(&req.body).expect("bool");
                                seen.lock().expect("lock").push(format!("list:{sys}"));
                                let list: Vec<_> = apps().into_iter().filter(|a| sys || !a.is_system).collect();
                                (200, encode_app_list(&list).expect("list"))
                            }
                            METHOD_APPS_ICONS => {
                                let pkgs = decode_icons_request(&req.body).expect("icons req");
                                seen.lock().expect("lock").push(format!("icons:{}", pkgs.len()));
                                // Only one package resolves; also slip in an unrequested one.
                                let icons = vec![
                                    AppIcon { package: "com.spotify.music".into(), png_bytes: PNG.to_vec() },
                                    AppIcon { package: "com.not.asked".into(), png_bytes: PNG.to_vec() },
                                ];
                                (200, encode_icons(&icons).expect("icons"))
                            }
                            METHOD_CAMERA_SENSORS => (200, CameraSensorInfo {
                                back_orientation: 90, front_orientation: 270, has_back: true, has_front: true,
                            }.encode().expect("sensors")),
                            METHOD_CAMERA_WATCH_ORIENTATION => {
                                let on = decode_bool_body(&req.body).expect("bool");
                                seen.lock().expect("lock").push(format!("watch:{on}"));
                                if on {
                                    watching = true;
                                    // The phone rotates twice after the subscription starts.
                                    pushes = vec![ev(90, 0), ev(270, 0)];
                                    (200, ev(0, 0).encode().expect("ev"))
                                } else {
                                    watching = false;
                                    (200, vec![])
                                }
                            }
                            METHOD_CAMERA_TORCH => match TorchAction::decode(&req.body).expect("torch") {
                                TorchAction::On if watching => (409, vec![]), // "camera in use"
                                a => {
                                    seen.lock().expect("lock").push(format!("torch:{a:?}"));
                                    match a {
                                        TorchAction::On => torch = true,
                                        TorchAction::Off => torch = false,
                                        TorchAction::Query => {}
                                    }
                                    (200, TorchState { available: true, on: torch }.encode())
                                }
                            },
                            _ => (404, vec![]),
                        };
                        let reply = RpcResponse { id: req.id, status, body }.to_frame();
                        write_encrypted(&mut s, &mut cipher, &reply).await;
                        for p in pushes.into_iter().filter(|_| watching) {
                            let push = p.to_push().expect("push").to_frame().expect("frame");
                            write_encrypted(&mut s, &mut cipher, &push).await;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn next(rx: &mut mpsc::UnboundedReceiver<OrientationUpdate>) -> OrientationUpdate {
    tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("orientation event").expect("open")
}

async fn wait_active(handle: &TransportHandle) {
    let mut st = handle.subscribe_session();
    tokio::time::timeout(Duration::from_secs(5), async {
        while st.borrow_and_update().state != conduit_transport::ConnectionState::Active {
            if st.changed().await.is_err() {
                return;
            }
        }
    })
    .await
    .expect("active");
}

#[tokio::test]
async fn apps_icons_sensors_and_orientation_push_feed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen: Seen = Arc::default();
    let (close_tx, close_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, close_rx, Arc::clone(&seen)));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(CameraOrientationFeed::run(handle.clone(), move |u| {
        let _ = tx.send(u);
    }));
    handle.connect();
    wait_active(&handle).await;

    assert_eq!(handle.list_apps(true).await.expect("list"), apps());
    assert_eq!(handle.list_apps(false).await.expect("list").len(), 1);

    let wanted = vec!["com.spotify.music".to_string(), "com.missing.app".to_string()];
    let icons = handle.fetch_app_icons(&wanted).await.expect("icons");
    assert_eq!(icons, vec![AppIcon { package: "com.spotify.music".into(), png_bytes: PNG.to_vec() }]);
    // Local validation: never sent.
    let too_many: Vec<String> = (0..65).map(|i| format!("com.app.n{i}")).collect();
    assert!(matches!(handle.fetch_app_icons(&too_many).await, Err(TransportError::Protocol(_))));
    assert!(matches!(handle.fetch_app_icons(&["x; reboot".into()]).await, Err(TransportError::Protocol(_))));

    let sensors = handle.get_camera_sensors().await.expect("sensors");
    assert_eq!((sensors.back_orientation, sensors.front_orientation), (90, 270));

    let on = TorchState { available: true, on: true };
    assert_eq!(handle.camera_torch(TorchAction::On).await.expect("on"), on);
    assert_eq!(handle.camera_torch(TorchAction::Query).await.expect("query"), on);
    assert_eq!(handle.camera_torch(TorchAction::Off).await.expect("off"), TorchState { available: true, on: false });

    assert_eq!(handle.set_camera_orientation_watch(true).await.expect("watch"), Some(ev(0, 0)));
    assert!(matches!(handle.camera_torch(TorchAction::On).await, Err(TransportError::Remote(409))));
    assert_eq!(next(&mut rx).await, OrientationUpdate::Changed(ev(90, 0)));
    assert_eq!(next(&mut rx).await, OrientationUpdate::Changed(ev(270, 0)));
    assert_eq!(handle.set_camera_orientation_watch(false).await.expect("unwatch"), None);

    assert_eq!(
        seen.lock().expect("lock").clone(),
        vec!["list:true", "list:false", "icons:2", "torch:On", "torch:Query", "torch:Off", "watch:true", "watch:false"]
    );

    // Dropping the tunnel reports Offline (the phone stops watching on session close).
    close_tx.send(()).expect("close");
    assert_eq!(next(&mut rx).await, OrientationUpdate::Offline);
    handle.disconnect();
}
