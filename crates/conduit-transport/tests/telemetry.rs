//! Telemetry feed and clipboard / control RPCs against an in-process mock companion on 127.0.0.1.

use conduit_protocol::device::{
    decode_action_body, decode_bool_body, decode_clip_text, decode_ring_start,
    CallAction, CallPhase, MediaAction, TelemetryPush, FOCUS_REQUIRED_BODY, METHOD_CALL_CONTROL,
    METHOD_CLIP_GET_IMAGE, METHOD_CLIP_GET_TEXT, METHOD_CLIP_SET_IMAGE, METHOD_CLIP_SET_TEXT,
    METHOD_MEDIA_CONTROL, METHOD_RING_START, METHOD_RING_STOP, METHOD_TELEMETRY_GET, METHOD_THEME_GET, METHOD_THEME_SET, MIME_PNG,
};
use conduit_protocol::{
    new_nonce, BatteryState, CallState, ChargeSource, ClipImage, Frame, FrameKind, Header, HelloInfo,
    MacTheme, MediaState, PhoneTheme, RpcRequest, RpcResponse, ServerHandshake, SessionCipher, TelemetrySnapshot, HEADER_LEN,
};
use conduit_transport::telemetry::{TelemetryEvent, TelemetryFeed};
use conduit_transport::{NoopHooks, TransportConfig, TransportError, TransportHandle};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
const PNG: [u8; 10] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];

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

fn media(title: &str, playing: bool, art: bool) -> MediaState {
    MediaState {
        available: true,
        package: "com.music".into(),
        title: title.into(),
        artist: "Artist".into(),
        album: "Album".into(),
        is_playing: playing,
        can_next: true,
        can_prev: true,
        artwork_jpeg: art.then(|| vec![0xFF, 0xD8, 0xFF, title.len() as u8]),
    }
}

fn snapshot(level: u8, m: MediaState) -> TelemetrySnapshot {
    TelemetrySnapshot {
        battery: BatteryState { level_pct: level, is_charging: false, charge_source: ChargeSource::None, temp_tenths_c: 300 },
        media: m,
        call: CallState {
            supported: true,
            permission_granted: false,
            enabled: false,
            can_control: false,
            phase: CallPhase::Idle,
            is_incoming: false,
            since_ms: 0,
        },
        is_ringing_phone: false,
    }
}

struct Script {
    /// Answers to successive `telemetry.get` calls (the last one repeats).
    gets: Vec<TelemetrySnapshot>,
    /// Pushed right after the first `telemetry.get` answer.
    pushes: Vec<TelemetryPush>,
    /// `theme.get` answer; `None` behaves like an older companion (404).
    theme: Option<PhoneTheme>,
}

fn phone_theme(base: u32) -> PhoneTheme {
    let tones = |b: u32| (0..13u32).map(|i| b + i).collect::<Vec<_>>();
    PhoneTheme {
        available: true,
        accent1: tones(base),
        accent2: tones(base + 0x100),
        accent3: tones(base + 0x200),
        neutral1: tones(base + 0x300),
        neutral2: tones(base + 0x400),
    }
}

type Seen = Arc<Mutex<Vec<String>>>;

async fn mock(listener: TcpListener, scripts: Vec<Script>, mut close: mpsc::UnboundedReceiver<()>, seen: Seen) {
    for script in scripts {
        let Ok((mut s, _)) = listener.accept().await else { return };
        let Some(mut cipher) = handshake(&mut s).await else { return };
        let mut gets = 0usize;
        loop {
            tokio::select! {
                _ = close.recv() => break,
                f = read_encrypted(&mut s, &mut cipher) => {
                    let Some(f) = f else { break };
                    match f.kind {
                        FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
                        FrameKind::RpcRequest => {
                            let Ok(req) = RpcRequest::from_frame(&f) else { return };
                            let mut push_after = false;
                            let (status, body) = match req.method.as_str() {
                                "sys.hello" => (200, HelloInfo {
                                    protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 35,
                                    app_version: "t".into(), device_model: "mock".into(), features: None,
                                }.encode().expect("hello")),
                                METHOD_TELEMETRY_GET => {
                                    let want_art = decode_bool_body(&req.body).expect("bool");
                                    let mut snap = script.gets[gets.min(script.gets.len() - 1)].clone();
                                    if !want_art {
                                        snap.media.artwork_jpeg = None;
                                    }
                                    push_after = gets == 0;
                                    gets += 1;
                                    (200, snap.encode().expect("snap"))
                                }
                                METHOD_CLIP_SET_TEXT => {
                                    let t = decode_clip_text(&req.body).expect("text");
                                    seen.lock().expect("lock").push(format!("set_text:{}", t.len()));
                                    (200, vec![])
                                }
                                METHOD_CLIP_GET_TEXT => (403, FOCUS_REQUIRED_BODY.as_bytes().to_vec()),
                                METHOD_CLIP_SET_IMAGE => {
                                    let i = ClipImage::decode(&req.body).expect("image");
                                    seen.lock().expect("lock").push(format!("set_image:{}:{}", i.mime, i.bytes.len()));
                                    (200, vec![])
                                }
                                METHOD_CLIP_GET_IMAGE => (200, ClipImage { mime: MIME_PNG.into(), bytes: PNG.to_vec() }.encode().expect("img")),
                                METHOD_MEDIA_CONTROL => {
                                    let a = decode_action_body(&req.body).expect("action");
                                    seen.lock().expect("lock").push(format!("media:{a}"));
                                    (200, vec![])
                                }
                                METHOD_CALL_CONTROL => {
                                    let a = decode_action_body(&req.body).expect("action");
                                    seen.lock().expect("lock").push(format!("call:{a}"));
                                    (409, vec![])
                                }
                                METHOD_RING_START => {
                                    let d = decode_ring_start(&req.body).expect("ring");
                                    seen.lock().expect("lock").push(format!("ring:{d}"));
                                    (200, vec![])
                                }
                                METHOD_RING_STOP => {
                                    seen.lock().expect("lock").push("ring_stop".into());
                                    (200, vec![])
                                }
                                METHOD_THEME_SET => {
                                    let t = MacTheme::decode(&req.body).expect("mac theme");
                                    seen.lock().expect("lock").push(format!("theme_set:{}:{}", t.name, t.is_dark));
                                    (200, vec![])
                                }
                                METHOD_THEME_GET => match &script.theme {
                                    Some(t) => (200, t.encode().expect("theme")),
                                    None => (404, vec![]),
                                },
                                _ => (404, vec![]),
                            };
                            let reply = RpcResponse { id: req.id, status, body }.to_frame();
                            write_encrypted(&mut s, &mut cipher, &reply).await;
                            if push_after {
                                for p in &script.pushes {
                                    let push = p.to_push().expect("push").to_frame().expect("frame");
                                    write_encrypted(&mut s, &mut cipher, &push).await;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

async fn next(rx: &mut mpsc::UnboundedReceiver<TelemetryEvent>) -> TelemetryEvent {
    tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("telemetry event").expect("open")
}

#[tokio::test]
async fn feed_resyncs_pushes_and_fetches_artwork_on_track_change() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let first = snapshot(80, media("Song A", true, true));
    let second = snapshot(79, media("Song B", true, true));
    let third = snapshot(10, media("Song C", false, true));
    let new_battery = BatteryState { level_pct: 78, is_charging: true, charge_source: ChargeSource::Usb, temp_tenths_c: 310 };
    let scripts = vec![
        Script {
            // gets: initial sync, then the artwork fetch for Song B.
            gets: vec![first.clone(), second.clone()],
            pushes: vec![
                TelemetryPush::Battery(new_battery),
                // Same track, paused: artwork must be carried over without another fetch.
                TelemetryPush::Media(media("Song A", false, false)),
                // Track change: bare push, then the feed fetches artwork.
                TelemetryPush::Media(media("Song B", true, false)),
                TelemetryPush::Ring { is_ringing: true },
                // Live theme change from a newer companion.
                TelemetryPush::Theme(phone_theme(0x10_2030)),
            ],
            // First session acts like an older companion: no theme on resync.
            theme: None,
        },
        Script { gets: vec![third.clone()], pushes: vec![], theme: Some(phone_theme(0x40_5060)) },
    ];
    let seen: Seen = Arc::default();
    let (close_tx, close_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, scripts, close_rx, Arc::clone(&seen)));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(TelemetryFeed::run(handle.clone(), move |e| {
        let _ = tx.send(e);
    }));
    handle.connect();

    assert_eq!(next(&mut rx).await, TelemetryEvent::Snapshot(first.clone()));
    assert_eq!(next(&mut rx).await, TelemetryEvent::Battery(new_battery));
    let mut paused = media("Song A", false, false);
    paused.artwork_jpeg = first.media.artwork_jpeg.clone();
    assert_eq!(next(&mut rx).await, TelemetryEvent::Media(paused));
    assert_eq!(next(&mut rx).await, TelemetryEvent::Media(media("Song B", true, false)));
    assert_eq!(next(&mut rx).await, TelemetryEvent::Media(second.media.clone()));
    assert_eq!(next(&mut rx).await, TelemetryEvent::Ring { is_ringing: true });
    assert_eq!(next(&mut rx).await, TelemetryEvent::Theme(phone_theme(0x10_2030)));

    // Typed RPC helpers.
    assert_eq!(handle.clip_get_text().await, Err(TransportError::FocusRequired));
    handle.clip_set_text("héllo").await.expect("set text");
    assert_eq!(handle.clip_get_image().await.expect("img").bytes, PNG.to_vec());
    handle.clip_set_image(MIME_PNG, PNG.to_vec()).await.expect("set image");
    assert!(handle.clip_set_image("image/jpeg", PNG.to_vec()).await.is_err(), "mime/magic mismatch rejected locally");
    assert!(handle.clip_set_image(MIME_PNG, b"not an image".to_vec()).await.is_err());
    handle.media_control(MediaAction::Next).await.expect("media");
    assert_eq!(handle.call_control(CallAction::End).await, Err(TransportError::Remote(409)));
    handle.ring_start(999_999).await.expect("ring");
    handle.ring_stop().await.expect("stop");
    let mac_theme = MacTheme { name: "Nord".into(), is_dark: true, colors: vec![0x2E3440; 20] };
    handle.theme_set(&mac_theme).await.expect("theme set");
    assert_eq!(handle.telemetry_get(false).await.expect("get").media.artwork_jpeg, None);
    assert_eq!(
        seen.lock().expect("lock").clone(),
        vec!["set_text:6", "set_image:image/png:10", "media:2", "call:1", "ring:30000", "ring_stop", "theme_set:Nord:true"]
    );

    // Dropping the session goes Offline, then a fresh Active re-syncs.
    close_tx.send(()).expect("close");
    assert_eq!(next(&mut rx).await, TelemetryEvent::Offline);
    assert_eq!(next(&mut rx).await, TelemetryEvent::Snapshot(third));
    assert_eq!(next(&mut rx).await, TelemetryEvent::Theme(phone_theme(0x40_5060)));
    assert_eq!(handle.theme_get().await.expect("theme"), phone_theme(0x40_5060));
    handle.disconnect();
}
