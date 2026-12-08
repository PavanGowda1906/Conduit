//! Wireless media: bounded video queue under a flood, control RPCs stay responsive, against an in-process mock companion on 127.0.0.1.

use conduit_protocol::media::{decode_stream_id, METHOD_MEDIA_CAMERA_START, METHOD_MEDIA_REQUEST_KEYFRAME};
use conduit_protocol::{
    new_nonce, CameraConfig, CameraLens, Frame, FrameKind, Header, HelloInfo, MediaChunk, MediaPhase, RpcRequest,
    RpcResponse, ServerHandshake, StartReply, HEADER_LEN, MEDIA_FLAG_CONFIG, MEDIA_FLAG_KEY,
    ROTATION_FOLLOW_GRAVITY,
};
use conduit_transport::{NoopHooks, TransportConfig, TransportHandle, MEDIA_QUEUE_BYTES, MEDIA_QUEUE_FRAMES};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";

fn chunk(flags: u8, n: u64) -> MediaChunk {
    let nal = if flags & MEDIA_FLAG_KEY != 0 { 0x65 } else { 0x41 };
    let mut data = vec![0, 0, 0, 1, nal];
    data.resize(16 * 1024, (n & 0xFF) as u8);
    MediaChunk { stream_id: 42, flags, pts_us: n, width: 1280, height: 720, rotation: 90, data }
}

async fn mock(listener: TcpListener, keyframes: mpsc::UnboundedSender<u32>) {
    let Ok((s, _)) = listener.accept().await else { return };
    let (mut rd, wr) = s.into_split();
    let Some((mut send, mut recv)) = handshake_split(&mut rd, wr).await else { return };
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Frame>();
    let writer = tokio::spawn(async move {
        while let Some(f) = out_rx.recv().await {
            let Ok(bytes) = send.1.seal_frame(&f) else { return };
            if send.0.write_all(&bytes).await.is_err() {
                return;
            }
        }
    });
    let flood = out_tx.clone();
    tokio::spawn(async move {
        let _ = flood.send(Frame::new(FrameKind::Media, 42, chunk(MEDIA_FLAG_CONFIG, 0).encode().expect("cfg")));
        for n in 1..=400u64 {
            let flags = if n % 60 == 1 { MEDIA_FLAG_KEY } else { 0 };
            if flood.send(Frame::new(FrameKind::Media, 42, chunk(flags, n).encode().expect("chunk"))).is_err() {
                return;
            }
            tokio::task::yield_now().await;
        }
    });
    loop {
        let Some(f) = read_encrypted_half(&mut rd, &mut recv).await else { break };
        match f.kind {
            FrameKind::Ping => {
                let _ = out_tx.send(Frame::pong(f.stream_id));
            }
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { break };
                let (status, body) = match req.method.as_str() {
                    "sys.hello" => (200, HelloInfo {
                        protocol_version: conduit_protocol::PROTOCOL_VERSION,
                        sdk_int: 35,
                        app_version: "t".into(),
                        device_model: "mock".into(), features: None,
                    }.encode().expect("hello")),
                    METHOD_MEDIA_CAMERA_START => {
                        let cfg = CameraConfig::decode(&req.body).expect("camera config");
                        assert_eq!(cfg.lens, CameraLens::Back);
                        (200, StartReply { stream_id: 42, phase: MediaPhase::Starting }.encode())
                    }
                    METHOD_MEDIA_REQUEST_KEYFRAME => {
                        let _ = keyframes.send(decode_stream_id(&req.body).expect("id"));
                        (200, Vec::new())
                    }
                    _ => (404, Vec::new()),
                };
                let _ = out_tx.send(RpcResponse { id: req.id, status, body }.to_frame());
            }
            _ => {}
        }
    }
    writer.abort();
}

type Sender = (tokio::net::tcp::OwnedWriteHalf, conduit_protocol::DirectionalCipher);

async fn handshake_split(
    rd: &mut tokio::net::tcp::OwnedReadHalf,
    mut wr: tokio::net::tcp::OwnedWriteHalf,
) -> Option<(Sender, conduit_protocol::DirectionalCipher)> {
    let mut hs = ServerHandshake::new(SECRET, new_nonce().expect("nonce")).ok()?;
    let hello = read_frame_half(rd).await?;
    wr.write_all(&hs.on_hello(&hello).ok()?.encode().ok()?).await.ok()?;
    let proof = read_frame_half(rd).await?;
    let (ok, cipher) = hs.on_proof(&proof).ok()?;
    wr.write_all(&ok.encode().ok()?).await.ok()?;
    let (send, recv) = cipher.split();
    Some(((wr, send), recv))
}

async fn read_frame_half(s: &mut tokio::net::tcp::OwnedReadHalf) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn read_encrypted_half(
    s: &mut tokio::net::tcp::OwnedReadHalf,
    cipher: &mut conduit_protocol::DirectionalCipher,
) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    cipher.open_frame(&head, &payload).ok()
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
async fn video_flood_stays_bounded_and_never_starves_control_rpcs() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let (kf_tx, mut kf_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, kf_tx));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    handle.connect();
    wait_active(&handle).await;

    let reply = handle
        .wireless_camera_start(&CameraConfig {
            lens: CameraLens::Back,
            max_edge: 1280,
            fps: 30,
            bitrate_bps: 6_000_000,
            zoom_x100: 100,
            torch: false,
            rotation_lock: ROTATION_FOLLOW_GRAVITY,
        })
        .await
        .expect("camera start");
    assert_eq!(reply.stream_id, 42);

    // Nobody consumes video for a while: the reader keeps draining the socket into the bounded
    // queue, so PING round-trips keep completing during the flood.
    for _ in 0..5 {
        let rtt = tokio::time::timeout(Duration::from_secs(2), handle.ping()).await.expect("ping in time");
        assert!(rtt.is_ok());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let q = Arc::clone(handle.media_queue());
    tokio::time::timeout(Duration::from_secs(5), async {
        while q.stats().delivered + q.stats().dropped + (q.stats().queued as u64) < 401 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("flood received");
    let stats = q.stats();
    assert!(stats.queued <= MEDIA_QUEUE_FRAMES && stats.queued_bytes <= MEDIA_QUEUE_BYTES, "{stats:?}");
    assert!(stats.dropped > 0);

    // What survives starts decodable: config or an IDR comes before any P-frame.
    let first = q.try_pop().expect("frame");
    assert!(first.is_config() || first.is_key(), "{first:?}");
    let mut saw_key = first.is_key();
    while let Some(c) = q.try_pop() {
        if c.is_key() {
            saw_key = true;
        } else if !c.is_config() {
            assert!(saw_key, "P-frame before any IDR: {c:?}");
        }
    }

    if q.take_keyframe_request() {
        handle.wireless_request_keyframe(42).await.expect("keyframe rpc");
        assert_eq!(tokio::time::timeout(Duration::from_secs(2), kf_rx.recv()).await.expect("kf"), Some(42));
    }
    handle.disconnect();
}
