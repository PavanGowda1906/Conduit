//! Screenshot handoff RPC and push feed against an in-process mock companion on 127.0.0.1.

use conduit_protocol::handoff::{
    decode_screenshot_watch, is_jpeg, MAX_PREVIEW_JPEG_BYTES, METHOD_HANDOFF_SET_SCREENSHOT_WATCH,
};
use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, RpcRequest, RpcResponse, ScreenshotEvent,
    ServerHandshake, SessionCipher, HEADER_LEN,
};
use conduit_transport::{
    NoopHooks, ScreenshotFeed, ScreenshotUpdate, TransportConfig, TransportHandle,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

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

fn sample() -> ScreenshotEvent {
    ScreenshotEvent {
        media_id: 42,
        vfs_path: "/DCIM/Screenshots/shot.png".into(),
        name: "shot.png".into(),
        mime: "image/png".into(),
        size_bytes: 12_345,
        width: 1080,
        height: 2400,
        taken_ms: 1_764_512_730_123,
        // Smallest plausible JPEG whose signature and bounded size the decoder validates.
        preview_jpeg: vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0xFF, 0xD9],
    }
}

struct MockState {
    connection: usize,
    watches: Vec<bool>,
}

async fn serve(
    s: &mut TcpStream,
    cipher: &mut SessionCipher,
    state: Arc<Mutex<MockState>>,
    watch_tx: mpsc::UnboundedSender<usize>,
) {
    loop {
        let Some(f) = read_encrypted(s, cipher).await else { return };
        match f.kind {
            FrameKind::Ping => write_encrypted(s, cipher, &Frame::pong(f.stream_id)).await,
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                let (status, body) = match req.method.as_str() {
                    "sys.hello" => (200, HelloInfo {
                        protocol_version: conduit_protocol::PROTOCOL_VERSION,
                        sdk_int: 35,
                        app_version: "t".into(),
                        device_model: "mock".into(), features: None,
                    }.encode().expect("hello")),
                    METHOD_HANDOFF_SET_SCREENSHOT_WATCH => {
                        let enabled = decode_screenshot_watch(&req.body).expect("watch body");
                        let n = {
                            let mut st = state.lock().expect("lock");
                            st.watches.push(enabled);
                            st.connection
                        };
                        let _ = watch_tx.send(n);
                        if enabled {
                            let push = sample().to_push().expect("push").to_frame().expect("frame");
                            let reply = RpcResponse { id: req.id, status: 200, body: Vec::new() }.to_frame();
                            write_encrypted(s, cipher, &reply).await;
                            write_encrypted(s, cipher, &push).await;
                        } else {
                            let reply = RpcResponse { id: req.id, status: 200, body: Vec::new() }.to_frame();
                            write_encrypted(s, cipher, &reply).await;
                        }
                        continue;
                    }
                    _ => (404, Vec::new()),
                };
                let reply = RpcResponse { id: req.id, status, body }.to_frame();
                write_encrypted(s, cipher, &reply).await;
            }
            _ => {}
        }
    }
}

async fn mock(
    listener: TcpListener,
    state: Arc<Mutex<MockState>>,
    watch_tx: mpsc::UnboundedSender<usize>,
    mut close_first: mpsc::UnboundedReceiver<()>,
) {
    for connection in 1..=2 {
        let Ok((mut s, _)) = listener.accept().await else { return };
        let Some(mut cipher) = handshake(&mut s).await else { return };
        {
            let mut st = state.lock().expect("lock");
            st.connection = connection;
        }
        if connection == 1 {
            let mut serve = Box::pin(serve(&mut s, &mut cipher, Arc::clone(&state), watch_tx.clone()));
            tokio::select! {
                _ = serve.as_mut() => {}
                _ = close_first.recv() => {}
            }
        } else {
            serve(&mut s, &mut cipher, Arc::clone(&state), watch_tx.clone()).await;
        }
    }
}

async fn next(rx: &mut mpsc::UnboundedReceiver<ScreenshotUpdate>) -> ScreenshotUpdate {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("screenshot update")
        .expect("open")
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
async fn feed_delivers_push_and_rearms_after_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let state = Arc::new(Mutex::new(MockState { connection: 0, watches: Vec::new() }));
    let (watch_tx, mut watch_rx) = mpsc::unbounded_channel();
    let (close_tx, close_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, Arc::clone(&state), watch_tx, close_rx));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(ScreenshotFeed::run(handle.clone(), move |u| {
        let _ = tx.send(u);
    }));
    handle.connect();
    wait_active(&handle).await;

    handle.set_screenshot_handoff(true).await.expect("watch");
    assert_eq!(watch_rx.recv().await, Some(1));
    let event = sample();
    assert!(is_jpeg(&event.preview_jpeg) && event.preview_jpeg.len() <= MAX_PREVIEW_JPEG_BYTES);
    assert_eq!(next(&mut rx).await, ScreenshotUpdate::Screenshot(event));

    // Drop the phone session: the feed reports offline, then the tunnel reconnects and re-arms
    // `set_screenshot_watch(true)` without another user action.
    close_tx.send(()).expect("close");
    assert_eq!(next(&mut rx).await, ScreenshotUpdate::Offline);
    let rearmed = tokio::time::timeout(Duration::from_secs(5), watch_rx.recv())
        .await
        .expect("re-arm")
        .expect("watch event");
    assert_eq!(rearmed, 2);
    assert_eq!(state.lock().expect("lock").watches, vec![true, true]);
    assert!(handle.screenshot_handoff_enabled());

    handle.set_screenshot_handoff(false).await.expect("unwatch");
    let _ = handle.set_screenshot_handoff(false).await;
    handle.disconnect();
}
