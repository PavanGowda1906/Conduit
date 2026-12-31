//! Telemetry feed and clipboard / control RPCs against an in-process mock companion on 127.0.0.1.

use conduit_protocol::calls::{METHOD_CALL_COMMAND, METHOD_CALL_CONTROLS};
use conduit_protocol::contacts::{Contact, ContactsFound, ContactsQuery, METHOD_CONTACTS_FIND};
use conduit_protocol::device::{
    decode_action_body, decode_bool_body, decode_clip_text, decode_ring_start,
    CallAction, CallPhase, MediaAction, TelemetryPush, FOCUS_REQUIRED_BODY, METHOD_CALL_CONTROL,
    METHOD_CLIP_GET_IMAGE, METHOD_CLIP_GET_TEXT, METHOD_CLIP_SET_IMAGE, METHOD_CLIP_SET_TEXT,
    METHOD_MEDIA_CONTROL, METHOD_RING_START, METHOD_RING_STOP, METHOD_TELEMETRY_GET, METHOD_THEME_GET, METHOD_THEME_SET, MIME_PNG,
};
use conduit_protocol::player::{
    decode_player_artwork_request, decode_player_icon_request, encode_player_icon, METHOD_PLAYER_ARTWORK,
    METHOD_PLAYER_COMMAND, METHOD_PLAYER_GET, METHOD_PLAYER_ICON,
};
use conduit_protocol::{
    new_nonce, BatteryState, CallCommand, CallControls, CallState, ChargeSource, ClipImage, Frame, FrameKind, Header, HelloInfo,
    MacTheme, MediaState, PeerFeatures, PhoneTheme, PlayerAction, PlayerArtwork, PlayerButton, PlayerCommand, PlayerState,
    Push, RpcRequest, RpcResponse, ServerHandshake, SessionCipher, TelemetrySnapshot, CAP_PLAYER, HEADER_LEN,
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
                                METHOD_CALL_CONTROLS => (200, call_controls(true).encode()),
                                METHOD_CALL_COMMAND => {
                                    let c = CallCommand::decode(&req.body).expect("command");
                                    seen.lock().expect("lock").push(format!("call:{c:?}"));
                                    (200, vec![])
                                }
                                METHOD_CONTACTS_FIND => {
                                    let q = ContactsQuery::decode(&req.body).expect("query");
                                    let one = Contact { name: q.text, number: "555 0102".into(), kind: "Mobile".into(), is_favourite: true };
                                    (200, ContactsFound { is_allowed: true, people: vec![one; q.limit.into()] }.encode().expect("found"))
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

fn call_controls(is_muted: bool) -> CallControls {
    CallControls { can_mute: true, needs_allowing: true, is_muted, ..CallControls::default() }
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
    let mut third = snapshot(10, media("Song C", false, true));
    third.call.phase = CallPhase::OffHook;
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
                TelemetryPush::CallControls(call_controls(false)),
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
    assert_eq!(next(&mut rx).await, TelemetryEvent::CallControls(call_controls(false)));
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
    handle.call_command(CallCommand::Key('5')).await.expect("key");
    assert!(handle.call_command(CallCommand::Key('x')).await.is_err(), "refused here");
    let found = handle.find_contacts(" Ana ", 2).await.expect("contacts");
    assert!(found.is_allowed && found.people.len() == 2 && found.people[0].name == "Ana");
    handle.ring_start(999_999).await.expect("ring");
    handle.ring_stop().await.expect("stop");
    let mac_theme = MacTheme { name: "Nord".into(), is_dark: true, colors: vec![0x2E3440; 20] };
    handle.theme_set(&mac_theme).await.expect("theme set");
    assert_eq!(handle.telemetry_get(false).await.expect("get").media.artwork_jpeg, None);
    assert_eq!(
        seen.lock().expect("lock").clone(),
        vec!["set_text:6", "set_image:image/png:10", "media:2", "call:1", "call:Key('5')", "ring:30000", "ring_stop", "theme_set:Nord:true"]
    );

    // Dropping the session goes Offline, then a fresh Active re-syncs.
    close_tx.send(()).expect("close");
    assert_eq!(next(&mut rx).await, TelemetryEvent::Offline);
    assert_eq!(next(&mut rx).await, TelemetryEvent::Snapshot(third));
    // It came back in the middle of a call: how that stands is asked for.
    assert_eq!(next(&mut rx).await, TelemetryEvent::CallControls(call_controls(true)));
    assert_eq!(next(&mut rx).await, TelemetryEvent::Theme(phone_theme(0x40_5060)));
    assert_eq!(handle.theme_get().await.expect("theme"), phone_theme(0x40_5060));
    handle.disconnect();
}

// ---------------------------------------------------------------- the player's own controls

fn player(package: &str, artwork_id: u32, position_ms: i64) -> PlayerState {
    PlayerState {
        available: true,
        package: package.into(),
        is_advancing: true,
        position_ms,
        duration_ms: 200_000,
        speed_milli: 1_000,
        can_seek: true,
        artwork_id,
        buttons: vec![PlayerButton { id: "LIKE".into(), label: "Like".into(), icon: 5 }],
        ..PlayerState::default()
    }
}

fn big(id: u32) -> Vec<u8> {
    [&[0xFF, 0xD8][..], &id.to_le_bytes(), &[0xFF, 0xD9]].concat()
}

fn song(title: &str, art: Option<u32>) -> MediaState {
    MediaState { artwork_jpeg: art.map(big), ..media(title, true, false) }
}

/// Sends the answer that the mock kept back for picture `SLOW`.
const RELEASE: &str = "test.release";
/// Closes the connection; the mock takes the next one.
const DROP: &str = "test.drop";
const SLOW: u32 = 40;
/// The first request for it fails.
const FLAKY: u32 = 50;
/// Never a usable picture.
const UNUSABLE: u32 = 99;

/// A phone with `player.*`: `current` is what `player.get` and `player.artwork` answer.
async fn player_mock(listener: TcpListener, current: Arc<Mutex<PlayerState>>, mut pushes: mpsc::UnboundedReceiver<Push>, seen: Seen) {
    let mut has_failed = false;
    'link: loop {
        let Ok((mut s, _)) = listener.accept().await else { return };
        let Some(mut cipher) = handshake(&mut s).await else { continue };
        let mut withheld: Option<Frame> = None;
        let mut is_released = false;
        loop {
            tokio::select! {
                p = pushes.recv() => {
                    let Some(p) = p else { return };
                    if p.topic == RELEASE {
                        is_released = true;
                        if let Some(reply) = withheld.take() {
                            write_encrypted(&mut s, &mut cipher, &reply).await;
                        }
                        continue;
                    }
                    if p.topic == DROP {
                        continue 'link;
                    }
                    write_encrypted(&mut s, &mut cipher, &p.to_frame().expect("frame")).await;
                }
                f = read_encrypted(&mut s, &mut cipher) => {
                    let Some(f) = f else { continue 'link };
                    if f.kind == FrameKind::Ping {
                        write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await;
                        continue;
                    }
                    let Ok(req) = RpcRequest::from_frame(&f) else { continue };
                    let now = current.lock().expect("lock").clone();
                    let log = |t: String| seen.lock().expect("lock").push(t);
                    let (status, body) = match req.method.as_str() {
                        "sys.hello" => (200, HelloInfo {
                            protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 36,
                            app_version: "t".into(), device_model: "mock".into(),
                            features: Some(PeerFeatures { capabilities: CAP_PLAYER, adb_bridge: Default::default() }),
                        }.encode().expect("hello")),
                        METHOD_TELEMETRY_GET => {
                            log(format!("telemetry:{}", decode_bool_body(&req.body).expect("bool")));
                            (200, snapshot(50, media("Song A", true, false)).encode().expect("snap"))
                        }
                        METHOD_PLAYER_GET => (200, now.encode().expect("player")),
                        METHOD_PLAYER_ARTWORK => {
                            log(format!("artwork:{}:{}", now.artwork_id, decode_player_artwork_request(&req.body).expect("edge")));
                            match now.artwork_id {
                                0 | UNUSABLE => (404, vec![]),
                                FLAKY if !std::mem::replace(&mut has_failed, true) => (503, vec![]),
                                id => (200, PlayerArtwork { id, jpeg: big(id) }.encode().expect("art")),
                            }
                        }
                        METHOD_PLAYER_ICON => {
                            let (package, icon) = decode_player_icon_request(&req.body).expect("icon");
                            log(format!("icon:{package}:{icon}"));
                            (200, encode_player_icon(&PNG).expect("png"))
                        }
                        METHOD_PLAYER_COMMAND => {
                            let c = PlayerCommand::decode(&req.body).expect("command");
                            let ok = c.package == now.package;
                            log(format!("command:{ok}"));
                            (if ok { 200 } else { 409 }, vec![])
                        }
                        _ => (404, vec![]),
                    };
                    let reply = RpcResponse { id: req.id, status, body }.to_frame();
                    if req.method == METHOD_PLAYER_ARTWORK && now.artwork_id == SLOW && !is_released {
                        withheld = Some(reply);
                    } else {
                        write_encrypted(&mut s, &mut cipher, &reply).await;
                    }
                }
            }
        }
    }
}

/// A connected feed on a [`player_mock`], with what it reports and what the phone was asked.
struct PlayerRig {
    current: Arc<Mutex<PlayerState>>,
    pushes: mpsc::UnboundedSender<Push>,
    events: mpsc::UnboundedReceiver<TelemetryEvent>,
    seen: Seen,
    handle: TransportHandle,
}

impl PlayerRig {
    async fn start(first: PlayerState) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let current = Arc::new(Mutex::new(first));
        let seen: Seen = Arc::default();
        let (pushes, push_rx) = mpsc::unbounded_channel();
        tokio::spawn(player_mock(listener, Arc::clone(&current), push_rx, Arc::clone(&seen)));
        let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
        let (tx, events) = mpsc::unbounded_channel();
        tokio::spawn(TelemetryFeed::run(handle.clone(), move |e| {
            let _ = tx.send(e);
        }));
        handle.connect();
        Self { current, pushes, events, seen, handle }
    }

    fn media(&self, title: &str) {
        self.pushes.send(TelemetryPush::Media(media(title, true, false)).to_push().expect("push")).expect("send");
    }

    fn player(&self, p: PlayerState) {
        *self.current.lock().expect("lock") = p.clone();
        self.pushes.send(TelemetryPush::Player(p).to_push().expect("push")).expect("send");
    }

    fn tell_mock(&self, topic: &str) {
        self.pushes.send(Push { topic: topic.into(), body: vec![] }).expect("send");
    }

    async fn next(&mut self) -> TelemetryEvent {
        next(&mut self.events).await
    }

    /// Everything up to the first song with its picture.
    async fn settle(&mut self) {
        while self.next().await != TelemetryEvent::Media(song("Song A", Some(1))) {}
    }

    fn pictures_asked(&self) -> Vec<String> {
        self.seen.lock().expect("lock").iter().filter(|l| l.starts_with("artwork")).cloned().collect()
    }
}

#[tokio::test]
async fn a_slow_picture_holds_nothing_up() {
    let mut rig = PlayerRig::start(player("com.music", 1, 1_000)).await;
    rig.settle().await;
    rig.media("Song B");
    rig.player(player("com.music", SLOW, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", None)));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", SLOW, 0)));
    // The picture is still on its way: what the phone says next is shown at once.
    rig.player(player("com.music", SLOW, 150));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", SLOW, 150)));
    rig.tell_mock(RELEASE);
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", Some(SLOW))));
    // Asked for once, although two states named it.
    assert_eq!(rig.pictures_asked(), vec!["artwork:1:1024", "artwork:40:1024"]);
    rig.handle.disconnect();
}

#[tokio::test]
async fn a_picture_that_comes_too_late_is_not_shown_for_the_next_track() {
    let mut rig = PlayerRig::start(player("com.music", 1, 1_000)).await;
    rig.settle().await;
    rig.media("Song B");
    rig.player(player("com.music", SLOW, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", None)));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", SLOW, 0)));
    rig.media("Song C");
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song C", None)));
    rig.tell_mock(RELEASE);
    rig.player(player("com.music", 2, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 2, 0)));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song C", Some(2))));
    rig.player(player("com.music", 2, 9_000));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 2, 9_000)));
    rig.handle.disconnect();
}

#[tokio::test]
async fn a_picture_is_asked_for_again_after_the_link_dropped() {
    let mut rig = PlayerRig::start(player("com.music", SLOW, 0)).await;
    for link in 1..=2 {
        assert_eq!(rig.next().await, TelemetryEvent::Snapshot(snapshot(50, song("Song A", None))), "link {link}");
        assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", SLOW, 0)), "link {link}");
        while rig.pictures_asked().len() < link {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        if link == 1 {
            rig.tell_mock(DROP);
            assert_eq!(rig.next().await, TelemetryEvent::Offline);
        }
    }
    rig.tell_mock(RELEASE);
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song A", Some(SLOW))));
    assert_eq!(rig.pictures_asked().len(), 2);
    rig.handle.disconnect();
}

#[tokio::test]
async fn a_picture_that_failed_is_asked_for_again_without_a_push() {
    let mut rig = PlayerRig::start(player("com.music", 1, 1_000)).await;
    rig.settle().await;
    rig.media("Song B");
    rig.player(player("com.music", FLAKY, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", None)));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", FLAKY, 0)));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", Some(FLAKY))));
    assert_eq!(rig.pictures_asked(), vec!["artwork:1:1024", "artwork:50:1024", "artwork:50:1024"]);
    rig.handle.disconnect();
}

#[tokio::test]
async fn a_phone_with_player_controls_sends_the_sharp_picture_once_per_id() {
    let mut rig = PlayerRig::start(player("com.music", 1, 1_000)).await;

    // Connect: nothing waits for the picture.
    assert_eq!(rig.next().await, TelemetryEvent::Snapshot(snapshot(50, song("Song A", None))));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 1, 1_000)));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song A", Some(1))));

    // The same track, sought: nothing is fetched.
    rig.media("Song A");
    rig.player(player("com.music", 1, 90_000));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song A", Some(1))));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 1, 90_000)));

    // A new track with a new picture.
    rig.media("Song B");
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", None)));
    rig.player(player("com.music", 2, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 2, 0)));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song B", Some(2))));

    // The next track of the same album: the picture is already here.
    rig.media("Song C");
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song C", None)));
    rig.player(player("com.music", 2, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 2, 0)));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song C", Some(2))));

    // A track whose picture comes after its title.
    rig.media("Song D");
    rig.player(player("com.music", 0, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song D", None)));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 0, 0)));
    rig.player(player("com.music", 3, 700));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", 3, 700)));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song D", Some(3))));

    // A picture the phone cannot send is asked for once, and breaks nothing.
    rig.media("Song E");
    rig.player(player("com.music", UNUSABLE, 0));
    assert_eq!(rig.next().await, TelemetryEvent::Media(song("Song E", None)));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", UNUSABLE, 0)));
    rig.player(player("com.music", UNUSABLE, 60_000));
    assert_eq!(rig.next().await, TelemetryEvent::Player(player("com.music", UNUSABLE, 60_000)));

    // Commands and icons.
    let seek = PlayerAction::Seek { position_ms: 5_000 };
    rig.handle.player_command("com.music", seek.clone()).await.expect("seek");
    assert_eq!(rig.handle.player_command("other", seek).await, Err(TransportError::Remote(409)));
    assert_eq!(rig.handle.player_icon("com.music", 5).await.expect("icon"), PNG.to_vec());
    assert_eq!(rig.pictures_asked(), vec!["artwork:1:1024", "artwork:2:1024", "artwork:3:1024", "artwork:99:1024"]);
    let seen = rig.seen.lock().expect("lock").clone();
    assert!(!seen.contains(&"telemetry:true".to_owned()), "never the small picture");
    assert_eq!(seen[seen.len() - 3..], ["command:true", "command:false", "icon:com.music:5"]);
    rig.handle.disconnect();
}
