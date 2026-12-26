//! Auto-mode route changes driven by USB presence: Wi-Fi -> USB upgrade without a reconnect,
//! busy deferral, fast unplug failover, plug-in waking the retry wait, and USB failures that
//! must fall back to (or stay on) Wi-Fi. The mock phone copies the companion's `swapSession`:
//! a newly authenticated control session closes the previous one.

use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, RpcRequest, RpcResponse, ServerHandshake,
    HEADER_LEN, PROTOCOL_VERSION,
};
use conduit_transport::{
    presence_channel, AdbHooks, ConnectionState, HookFuture, LanEndpoint, TransportConfig, TransportHandle,
    TransportMode, TransportRoute, UsbCable, UsbPolicy, UsbPresence,
};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

async fn read_plain(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}


/// The phone: one live control session; a newer authenticated one closes it.
#[derive(Default)]
struct Phone {
    current: Mutex<Option<oneshot::Sender<()>>>,
    sessions: AtomicUsize,
}

impl Phone {
    fn swap(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        let prev = self.current.lock().expect("lock").replace(tx);
        if let Some(p) = prev {
            let _ = p.send(());
        }
        self.sessions.fetch_add(1, Ordering::SeqCst);
        rx
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Behavior {
    Normal,
    /// Swap (closing the Wi-Fi session) first, and answer the proof 150 ms later, so the Mac
    /// sees the old socket close before it learns the new one is up.
    SwapBeforeOk,
    /// Holds a different key: every proof fails (BadProof).
    WrongKey,
    /// Answers `sys.hello`, then nothing (a socket the phone dropped while the Mac slept).
    SilentAfterHello,
}

async fn serve(mut s: TcpStream, model: &'static str, phone: Arc<Phone>, behavior: Behavior) {
    let key: &[u8] = if behavior == Behavior::WrongKey { b"another-phone-key-0123456789abcd" } else { SECRET };
    let Ok(mut hs) = ServerHandshake::new(key, new_nonce().expect("nonce")) else { return };
    let Some(hello) = read_plain(&mut s).await else { return };
    let Ok(ch) = hs.on_hello(&hello) else { return };
    let _ = s.write_all(&ch.encode().expect("e")).await;
    let Some(proof) = read_plain(&mut s).await else { return };
    let (ok, cipher) = match hs.on_proof(&proof) {
        Ok(v) => v,
        Err(_) => {
            let _ = s.write_all(&conduit_protocol::auth::auth_err_frame(conduit_protocol::auth::AuthErrorCode::BadProof).encode().expect("e")).await;
            return;
        }
    };
    let mut replaced = if behavior == Behavior::SwapBeforeOk {
        let r = phone.swap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        r
    } else {
        phone.swap()
    };
    let _ = s.write_all(&ok.encode().expect("e")).await;
    let cipher = Arc::new(tokio::sync::Mutex::new(cipher));
    let (mut rd, wr) = s.into_split();
    let wr = Arc::new(tokio::sync::Mutex::new(wr));
    loop {
        let f = tokio::select! {
            _ = &mut replaced => return, // swapSession closed us
            f = async {
                let mut head = [0u8; HEADER_LEN];
                rd.read_exact(&mut head).await.ok()?;
                let h = Header::parse(&head).ok()?;
                let mut payload = vec![0u8; h.payload_len as usize];
                rd.read_exact(&mut payload).await.ok()?;
                cipher.lock().await.decrypt_frame(&head, &payload).ok()
            } => f,
        };
        let Some(f) = f else { return };
        let silent = behavior == Behavior::SilentAfterHello;
        let reply = match f.kind {
            _ if silent && !(f.kind == FrameKind::RpcRequest
                && RpcRequest::from_frame(&f).is_ok_and(|r| r.method == "sys.hello")) => None,
            FrameKind::Ping => Some(Frame::pong(f.stream_id)),
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                let body = match req.method.as_str() {
                    "sys.hello" => HelloInfo {
                        protocol_version: PROTOCOL_VERSION,
                        sdk_int: 36,
                        app_version: "t".into(),
                        device_model: model.into(),
                        features: None,
                    }
                    .encode()
                    .unwrap_or_default(),
                    "slow" => {
                        // Answered later, on its own task, like a long file commit.
                        let (wr, cipher) = (Arc::clone(&wr), Arc::clone(&cipher));
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            let frame = RpcResponse { id: req.id, status: 200, body: model.as_bytes().to_vec() }.to_frame();
                            if let Ok(bytes) = cipher.lock().await.encrypt_frame(&frame) {
                                let _ = wr.lock().await.write_all(&bytes).await;
                            }
                        });
                        continue;
                    }
                    _ => model.as_bytes().to_vec(),
                };
                Some(RpcResponse { id: req.id, status: 200, body }.to_frame())
            }
            _ => None,
        };
        if let Some(r) = reply {
            let bytes = cipher.lock().await.encrypt_frame(&r);
            if let Ok(bytes) = bytes {
                if wr.lock().await.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn listen(model: &'static str, phone: Arc<Phone>, accept: Arc<AtomicBool>, behavior: Behavior) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            if accept.load(Ordering::SeqCst) {
                tokio::spawn(serve(s, model, Arc::clone(&phone), behavior));
            } else {
                drop(s); // EOF before AUTH_CHALLENGE: nothing behind the forward
            }
        }
    });
    port
}

#[derive(Default)]
struct CountingHooks {
    calls: AtomicUsize,
}

impl AdbHooks for CountingHooks {
    fn ensure_forward(&self, _port: u16) -> HookFuture<'_> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
    fn start_service(&self) -> HookFuture<'_> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

struct Rig {
    h: TransportHandle,
    presence: watch::Sender<UsbPresence>,
    hooks: Arc<CountingHooks>,
    usb_accept: Arc<AtomicBool>,
    phone: Arc<Phone>,
    states: Arc<Mutex<Vec<ConnectionState>>>,
    lan_port: u16,
}

async fn rig(initial: UsbPresence, with_lan: bool, tune: impl FnOnce(&mut TransportConfig)) -> Rig {
    rig_with(initial, with_lan, Behavior::Normal, tune).await
}

async fn rig_with(initial: UsbPresence, with_lan: bool, usb: Behavior, tune: impl FnOnce(&mut TransportConfig)) -> Rig {
    let phone = Arc::new(Phone::default());
    let usb_accept = Arc::new(AtomicBool::new(true));
    let usb_port = listen("USB-Node", Arc::clone(&phone), Arc::clone(&usb_accept), usb).await;
    let lan_port = listen("LAN-Node", Arc::clone(&phone), Arc::new(AtomicBool::new(true)), Behavior::Normal).await;
    let (presence, rx) = presence_channel();
    presence.send_replace(initial);
    let mut cfg = TransportConfig::new(usb_port, SECRET.to_vec());
    cfg.mode = TransportMode::Auto;
    if with_lan {
        cfg.lan_endpoints = vec![LanEndpoint::new(LOCAL, lan_port).expect("ep")];
    }
    cfg.ping_interval = Duration::from_millis(50);
    cfg.handshake_timeout = Duration::from_millis(800);
    cfg.usb_presence = Some(rx);
    tune(&mut cfg);
    let hooks = Arc::new(CountingHooks::default());
    let h = TransportHandle::spawn(cfg, Arc::clone(&hooks) as Arc<dyn AdbHooks>);
    let states = Arc::new(Mutex::new(Vec::new()));
    let mut st = h.subscribe_session();
    let log = Arc::clone(&states);
    tokio::spawn(async move {
        while st.changed().await.is_ok() {
            let s = st.borrow_and_update().state;
            log.lock().expect("lock").push(s);
        }
    });
    Rig { h, presence, hooks, usb_accept, phone, states, lan_port }
}

async fn wait_route(h: &TransportHandle, want: TransportRoute, within: Duration) {
    let mut r = h.subscribe_session();
    tokio::time::timeout(within, r.wait_for(|x| x.route.as_ref() == Some(&want)))
        .await
        .unwrap_or_else(|_| panic!("route {want:?} not reached; now {:?}", h.active_route()))
        .expect("watch");
}

fn lan(port: u16) -> TransportRoute {
    TransportRoute::LanTcp { host: LOCAL, port }
}

#[tokio::test]
async fn plugging_in_moves_a_wifi_session_to_usb_without_reconnecting() {
    let r = rig(UsbPresence::Absent, true, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 0, "phone known absent: no adb calls at all");
    assert_eq!(r.h.call("x", vec![]).await.expect("call").body, b"LAN-Node");
    let epoch = r.h.session_epoch();
    r.states.lock().expect("lock").clear();
    // R-02: the USB route and the new session number arrive in the same snapshot.
    let mut snaps = r.h.subscribe_session();
    let torn = tokio::spawn(async move {
        let mut torn = Vec::new();
        while snaps.changed().await.is_ok() {
            let s = snaps.borrow_and_update().clone();
            if s.route == Some(TransportRoute::UsbLoopback) && s.epoch != epoch + 1 {
                torn.push(s.clone());
            }
            if s.route == Some(TransportRoute::UsbLoopback) {
                break;
            }
        }
        torn
    });

    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;

    assert_eq!(r.h.session_epoch(), epoch + 1, "one new session");
    let torn = tokio::time::timeout(Duration::from_secs(1), torn).await.expect("watcher").expect("join");
    assert!(torn.is_empty(), "USB route published with a stale epoch: {torn:?}");
    assert_eq!(r.h.call("x", vec![]).await.expect("call").body, b"USB-Node");
    let seen = r.states.lock().expect("lock").clone();
    assert!(
        seen.iter().all(|s| *s == ConnectionState::Active),
        "never left Active during the upgrade: {seen:?}"
    );
    assert_eq!(r.phone.sessions.load(Ordering::SeqCst), 2, "the phone swapped exactly once");
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 1, "only `adb forward`: no service start");
    // Later traffic keeps working on USB, and the old Wi-Fi socket is gone.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(r.h.active_route(), Some(TransportRoute::UsbLoopback));
    r.h.disconnect();
}

#[tokio::test]
async fn an_answer_in_flight_arrives_before_the_switch() {
    let r = rig(UsbPresence::Absent, true, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let h = r.h.clone();
    let slow = tokio::spawn(async move { h.call("slow", vec![]).await });
    tokio::time::sleep(Duration::from_millis(30)).await;
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    // A call queued during the quiesce waits and is answered on USB.
    let h2 = r.h.clone();
    let queued = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        h2.call("x", vec![]).await
    });
    assert_eq!(slow.await.expect("join").expect("slow call survived").body, b"LAN-Node");
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    assert!(queued.await.expect("join").is_ok(), "queued call answered, not aborted");
    r.h.disconnect();
}

#[tokio::test]
async fn a_running_transfer_defers_the_upgrade_until_it_ends() {
    let r = rig(UsbPresence::Absent, true, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let guard = r.h.busy_guard();
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)), "never switch under a transfer");
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 0);
    drop(guard);
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    r.h.disconnect();
}

#[tokio::test]
async fn a_failed_upgrade_keeps_the_wifi_session() {
    let r = rig(UsbPresence::Absent, true, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    r.usb_accept.store(false, Ordering::SeqCst); // forward up, nothing answering
    r.states.lock().expect("lock").clear();
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)));
    assert_eq!(r.h.call("x", vec![]).await.expect("still serving").body, b"LAN-Node");
    // forward + (no answer) service start + forward is not repeated: one attempt, then a wait.
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 2, "ensure_forward then start_service once");
    let seen = r.states.lock().expect("lock").clone();
    assert!(seen.iter().all(|s| *s == ConnectionState::Active), "no reconnect: {seen:?}");
    r.h.disconnect();
}

#[tokio::test]
async fn unplugging_fails_over_to_wifi_at_once() {
    let r = rig(UsbPresence::Present("PHONE0001".into()), true, |c| {
        // A long retry wait would hide a missing wake-up.
        c.backoff_min = Duration::from_secs(5);
        c.backoff_max = Duration::from_secs(5);
    })
    .await;
    r.h.connect();
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    let calls = r.hooks.calls.load(Ordering::SeqCst);
    r.usb_accept.store(false, Ordering::SeqCst);
    let t = std::time::Instant::now();
    r.presence.send_replace(UsbPresence::Absent);
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(2)).await;
    assert!(t.elapsed() < Duration::from_millis(1000), "failover took {:?}", t.elapsed());
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), calls, "no adb calls for an absent phone");
    r.h.disconnect();
}

#[tokio::test]
async fn plugging_in_ends_the_retry_wait() {
    let r = rig(UsbPresence::Absent, false, |c| {
        c.backoff_min = Duration::from_secs(5);
        c.backoff_max = Duration::from_secs(5);
    })
    .await;
    r.h.connect();
    let mut st = r.h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(2), st.wait_for(|s| s.state == ConnectionState::Reconnecting))
        .await
        .expect("reconnecting")
        .expect("watch");
    let t = std::time::Instant::now();
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(2)).await;
    assert!(t.elapsed() < Duration::from_millis(1000), "waited {:?}", t.elapsed());
    r.h.disconnect();
}

#[tokio::test]
async fn a_dead_usb_forward_falls_back_to_wifi_in_the_same_attempt() {
    let r = rig(UsbPresence::Present("PHONE0001".into()), true, |c| {
        c.backoff_min = Duration::from_secs(5);
        c.backoff_max = Duration::from_secs(5);
        c.upgrade_retry_min = Duration::from_secs(30);
    })
    .await;
    r.usb_accept.store(false, Ordering::SeqCst); // handshake fails: EOF before the challenge
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(2)).await;
    r.h.disconnect();
}

#[tokio::test]
async fn usb_only_and_wifi_only_never_switch() {
    let r = rig(UsbPresence::Absent, true, |c| c.mode = TransportMode::WifiOnly).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)), "Wi-Fi Only stays on Wi-Fi");
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 0);
    r.h.disconnect();
}

#[tokio::test]
async fn the_old_socket_closing_before_the_answer_still_completes_the_upgrade() {
    let r = rig_with(UsbPresence::Absent, true, Behavior::SwapBeforeOk, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    r.states.lock().expect("lock").clear();
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    let seen = r.states.lock().expect("lock").clone();
    assert!(seen.iter().all(|s| *s == ConnectionState::Active), "no reconnect: {seen:?}");
    assert_eq!(r.h.call("x", vec![]).await.expect("call").body, b"USB-Node");
    r.h.disconnect();
}

#[tokio::test]
async fn a_refused_usb_proof_never_starts_the_service_and_keeps_wifi() {
    let r = rig_with(UsbPresence::Absent, true, Behavior::WrongKey, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)));
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 1, "adb forward only: a refusal is not a dead service");
    assert_eq!(r.h.call("x", vec![]).await.expect("call").body, b"LAN-Node");
    r.h.disconnect();
}

#[tokio::test]
async fn bridge_streams_hold_the_route_until_they_stop() {
    let r = rig(UsbPresence::Absent, true, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    r.h.set_route_hold(true);
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)), "PC Mode over the bridge keeps Wi-Fi");
    r.h.set_route_hold(false);
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    r.h.disconnect();
}

/// The network cable went in: the session moves by connecting again, but never under anything
/// that runs on it.
#[tokio::test]
async fn a_redial_waits_until_nothing_would_be_cut() {
    let r = rig(UsbPresence::Absent, true, |c| c.ping_interval = Duration::from_millis(100)).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    assert_eq!(r.h.lan_local_ip(), Some(std::net::Ipv4Addr::LOCALHOST.into()));
    let first = r.h.session_epoch();

    r.h.set_route_hold(true);
    let transfer = r.h.busy_guard();
    r.h.redial_when_idle();
    tokio::time::sleep(Duration::from_millis(300)).await;
    r.h.set_route_hold(false);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.h.session_epoch(), first, "a mirror, then a transfer, keep the session");

    drop(transfer);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while r.h.session_epoch() == first {
        assert!(tokio::time::Instant::now() < deadline, "never connected again");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let second = r.h.session_epoch();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(r.h.session_epoch(), second, "once, not over and over");
    r.h.disconnect();
}

#[tokio::test]
async fn a_redial_leaves_usb_alone() {
    let r = rig(UsbPresence::Present("PHONE0001".into()), true, |c| c.ping_interval = Duration::from_millis(100)).await;
    r.h.connect();
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    let epoch = r.h.session_epoch();
    r.h.redial_when_idle();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!((r.h.session_epoch(), r.h.lan_local_ip()), (epoch, None));
    r.h.disconnect();
}

#[tokio::test]
async fn disconnect_is_honoured_during_an_upgrade() {
    let r = rig(UsbPresence::Absent, true, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let h = r.h.clone();
    let slow = tokio::spawn(async move { h.call("slow", vec![]).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::sleep(Duration::from_millis(60)).await;
    r.h.disconnect();
    let mut st = r.h.subscribe_session();
    tokio::time::timeout(Duration::from_secs(1), st.wait_for(|s| s.state == ConnectionState::Disconnected))
        .await
        .expect("disconnect not held up by the upgrade")
        .expect("watch");
    let _ = slow.await;
}

#[tokio::test]
async fn a_gone_watcher_changes_nothing() {
    let phone = Arc::new(Phone::default());
    let lan_port = listen("LAN-Node", Arc::clone(&phone), Arc::new(AtomicBool::new(true)), Behavior::Normal).await;
    let (tx, rx) = presence_channel();
    drop(tx); // e.g. adb never found: the receiver's sender is gone
    let mut cfg = TransportConfig::new(1, SECRET.to_vec());
    cfg.mode = TransportMode::WifiOnly;
    cfg.lan_endpoints = vec![LanEndpoint::new(LOCAL, lan_port).expect("ep")];
    cfg.ping_interval = Duration::from_millis(50);
    cfg.usb_presence = Some(rx);
    let h = TransportHandle::spawn(cfg, Arc::new(CountingHooks::default()));
    h.connect();
    wait_route(&h, lan(lan_port), Duration::from_secs(3)).await;
    // A busy-looping session task would starve this single-threaded runtime.
    let t = std::time::Instant::now();
    for _ in 0..20 {
        h.call("x", vec![]).await.expect("call");
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(t.elapsed() < Duration::from_secs(2), "took {:?}", t.elapsed());
    h.disconnect();
}

/// F-36: switching to Wi-Fi Only while the upgrade is committing (the phone already closed the
/// Wi-Fi session and has not answered the proof yet) must not leave a USB session in Wi-Fi Only.
#[tokio::test]
async fn wifi_only_chosen_during_the_finish_keeps_wifi() {
    let r = rig_with(UsbPresence::Absent, true, Behavior::SwapBeforeOk, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let before = r.phone.sessions.load(Ordering::SeqCst);
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    // The phone swaps, then answers the proof 150 ms later: change the mode in that gap.
    tokio::time::timeout(Duration::from_secs(3), async {
        while r.phone.sessions.load(Ordering::SeqCst) == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the phone accepted the USB proof");
    r.h.set_transport_mode(TransportMode::WifiOnly);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)), "Wi-Fi Only ends on Wi-Fi");
    assert_eq!(r.h.call("x", vec![]).await.expect("call").body, b"LAN-Node");
    r.h.disconnect();
}

/// F-40: a call queued while the finish is pending (old socket already closed) is not stalled
/// behind an inline await and is answered on USB.
#[tokio::test]
async fn calls_during_a_pending_finish_are_answered_on_usb() {
    let r = rig_with(UsbPresence::Absent, true, Behavior::SwapBeforeOk, |_| {}).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let before = r.phone.sessions.load(Ordering::SeqCst);
    r.presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    tokio::time::timeout(Duration::from_secs(3), async {
        while r.phone.sessions.load(Ordering::SeqCst) == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("swap");
    let reply = tokio::time::timeout(Duration::from_secs(2), r.h.call("x", vec![]))
        .await
        .expect("answered")
        .expect("call");
    assert_eq!(reply.body, b"USB-Node");
    r.h.disconnect();
}

/// Hooks that report the cable gone while `adb forward` runs, so the USB session starts with
/// presence already `Absent` and no later change to wake on.
struct UnplugDuringForward(watch::Sender<UsbPresence>);

impl AdbHooks for UnplugDuringForward {
    fn ensure_forward(&self, _port: u16) -> HookFuture<'_> {
        self.0.send_replace(UsbPresence::Absent);
        Box::pin(async { Ok(()) })
    }
    fn start_service(&self) -> HookFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}

/// F-37: a USB session that starts after the watcher saw the unplug fails over at once.
#[tokio::test]
async fn a_usb_session_starting_unplugged_ends_at_once() {
    let phone = Arc::new(Phone::default());
    let usb_port = listen("USB-Node", Arc::clone(&phone), Arc::new(AtomicBool::new(true)), Behavior::Normal).await;
    let (presence, rx) = presence_channel();
    presence.send_replace(UsbPresence::Present("PHONE0001".into()));
    let mut cfg = TransportConfig::new(usb_port, SECRET.to_vec());
    cfg.mode = TransportMode::UsbOnly;
    cfg.ping_interval = Duration::from_millis(50);
    cfg.usb_presence = Some(rx);
    let h = TransportHandle::spawn(cfg, Arc::new(UnplugDuringForward(presence)));
    h.connect();
    // The session authenticates (the phone counts it) but must not stay Active: pings would keep
    // it alive for the whole ping timeout otherwise.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(phone.sessions.load(Ordering::SeqCst) >= 1, "the USB session was reached");
    assert_ne!(h.state(), ConnectionState::Active, "an unplugged USB session ended at once");
    h.disconnect();
}

/// R-06: after a wake, a session that no longer answers ends within the probe deadline instead
/// of waiting out the normal ping timeout.
#[tokio::test]
async fn a_wake_probe_ends_a_dead_session_quickly() {
    let phone = Arc::new(Phone::default());
    let lan_port = listen("LAN-Node", Arc::clone(&phone), Arc::new(AtomicBool::new(true)), Behavior::SilentAfterHello).await;
    let mut cfg = TransportConfig::new(1, SECRET.to_vec());
    cfg.mode = TransportMode::WifiOnly;
    cfg.lan_endpoints = vec![LanEndpoint::new(LOCAL, lan_port).expect("ep")];
    // The normal liveness check would take 60 s here.
    cfg.ping_interval = Duration::from_secs(30);
    cfg.ping_timeout = Duration::from_secs(60);
    let h = TransportHandle::spawn(cfg, Arc::new(CountingHooks::default()));
    h.connect();
    wait_route(&h, lan(lan_port), Duration::from_secs(3)).await;
    let mut st = h.subscribe_session();
    // The hello answer is the last frame this phone sends; probe after it.
    tokio::time::timeout(Duration::from_secs(3), st.wait_for(|s| s.peer.is_some()))
        .await
        .expect("hello answered")
        .expect("watch");
    let epoch = h.session_epoch();
    let t = std::time::Instant::now();
    h.probe_now();
    // The session ends (a reconnect then starts a new one, with a new number).
    tokio::time::timeout(
        Duration::from_secs(4),
        st.wait_for(|s| s.state != ConnectionState::Active || s.epoch != epoch),
    )
    .await
    .expect("the dead session ended after the probe")
    .expect("watch");
    assert!(t.elapsed() >= conduit_transport::PROBE_TIMEOUT - Duration::from_millis(100));
    h.disconnect();
}

/// R-06: a probe on a healthy session changes nothing.
#[tokio::test]
async fn a_wake_probe_keeps_a_live_session() {
    let r = rig(UsbPresence::Absent, true, |c| c.mode = TransportMode::WifiOnly).await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    let epoch = r.h.session_epoch();
    r.h.probe_now();
    tokio::time::sleep(conduit_transport::PROBE_TIMEOUT + Duration::from_millis(500)).await;
    assert_eq!(r.h.state(), ConnectionState::Active);
    assert_eq!(r.h.session_epoch(), epoch, "same session");
    r.h.disconnect();
}

fn phone_serial(s: &str) -> UsbPresence {
    UsbPresence::Present(s.into())
}

/// Another paired phone is on the cable: this phone is still reached over Wi-Fi, in the same
/// attempt, and the cable is not tried again until it is re-plugged.
#[tokio::test]
async fn another_phone_on_the_cable_does_not_block_wifi() {
    let r = rig_with(phone_serial("PHONEB"), true, Behavior::WrongKey, |c| {
        c.usb_policy = UsbPolicy { strict: true, ..Default::default() };
    })
    .await;
    let cable = r.h.subscribe_usb_cable();
    assert_eq!(*cable.borrow(), UsbCable::Unproven("PHONEB".into()));
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    assert_eq!(*cable.borrow(), UsbCable::Refused("PHONEB".into()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 2, "one attempt (forward, service), one refusal, then silence");
    assert_eq!(r.h.active_route(), Some(lan(r.lan_port)));
    r.h.disconnect();
}

/// A serial known to belong to another phone never even gets a forward.
#[tokio::test]
async fn a_foreign_serial_is_never_addressed() {
    let r = rig_with(UsbPresence::Unknown, true, Behavior::Normal, |c| {
        c.usb_policy = UsbPolicy { known: None, foreign: ["PHONEB".to_owned()].into(), strict: true };
    })
    .await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    r.presence.send_replace(phone_serial("PHONEB"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.hooks.calls.load(Ordering::SeqCst), 0);
    assert_eq!(*r.h.subscribe_usb_cable().borrow(), UsbCable::Other("PHONEB".into()));
    // This phone's own cable still upgrades, and the session proves the serial.
    r.presence.send_replace(UsbPresence::Absent);
    r.presence.send_replace(phone_serial("PHONEA"));
    wait_route(&r.h, TransportRoute::UsbLoopback, Duration::from_secs(3)).await;
    let mut cable = r.h.subscribe_usb_cable();
    tokio::time::timeout(Duration::from_secs(1), cable.wait_for(|c| *c == UsbCable::Mine("PHONEA".into())))
        .await
        .expect("proven")
        .expect("watch");
    r.h.disconnect();
}

/// The first address to answer is another phone's (a reassigned address): the right one is
/// reached in the same attempt.
#[tokio::test]
async fn a_wrong_phone_on_the_first_address_does_not_block_the_right_one() {
    let other = Arc::new(Phone::default());
    let wrong = listen("Other", Arc::clone(&other), Arc::new(AtomicBool::new(true)), Behavior::WrongKey).await;
    let r = rig(UsbPresence::Absent, true, |c| {
        c.lan_endpoints.insert(0, LanEndpoint::new(LOCAL, wrong).expect("ep"));
    })
    .await;
    r.h.connect();
    wait_route(&r.h, lan(r.lan_port), Duration::from_secs(3)).await;
    assert_eq!(other.sessions.load(Ordering::SeqCst), 0);
    r.h.disconnect();
}

/// Only a wrong phone answers: the refusal is reported and it is asked once, not on every retry
/// (five wrong keys would lock this computer out of that phone).
#[tokio::test]
async fn a_refusing_address_is_asked_once() {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(serve(s, "Other", Arc::new(Phone::default()), Behavior::WrongKey));
        }
    });
    let r = rig(UsbPresence::Absent, false, |c| {
        c.lan_endpoints = vec![LanEndpoint::new(LOCAL, port).expect("ep")];
        c.backoff_min = Duration::from_millis(20);
        c.backoff_max = Duration::from_millis(40);
    })
    .await;
    r.h.connect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(matches!(
        r.h.last_error(),
        Some(conduit_transport::TransportError::Protocol(conduit_protocol::ProtocolError::PeerRejected(2)))
    ));
    r.h.disconnect();
}

/// After a few wrong keys the other phone only hangs up (it locked this computer out). That is still its
/// refusal: hurrying would keep the lock on, and the right key for that phone would not get in either.
#[tokio::test]
async fn an_address_that_refused_and_now_hangs_up_is_left_alone() {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            if count.fetch_add(1, Ordering::SeqCst) == 0 {
                tokio::spawn(serve(s, "Other", Arc::new(Phone::default()), Behavior::WrongKey));
            }
        }
    });
    let r = rig(UsbPresence::Absent, false, |c| {
        c.lan_endpoints = vec![LanEndpoint::new(LOCAL, port).expect("ep")];
        c.backoff_min = Duration::from_millis(20);
        c.backoff_max = Duration::from_millis(40);
        c.refused_lan_wait_min = Duration::from_millis(200);
        c.refused_lan_wait_max = Duration::from_secs(60);
    })
    .await;
    r.h.connect();
    // Asked at 0, 200 and 600 ms; the next time would be at 1.4 s.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let n = asked.load(Ordering::SeqCst);
    assert!((2..=3).contains(&n), "asked {n} times");
    assert!(matches!(
        r.h.last_error(),
        Some(conduit_transport::TransportError::Protocol(conduit_protocol::ProtocolError::PeerRejected(2)))
    ));
    r.h.disconnect();
}

/// The right phone, now at an address another one refused from, is only slow to answer: that is not a
/// refusal, so the usual quick retries go on.
#[tokio::test]
async fn an_address_that_refused_and_is_now_slow_is_tried_as_usual() {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    tokio::spawn(async move {
        let mut silent = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            match count.fetch_add(1, Ordering::SeqCst) {
                0 => drop(tokio::spawn(serve(s, "Other", Arc::new(Phone::default()), Behavior::WrongKey))),
                1 | 2 => silent.push(s),
                _ => drop(tokio::spawn(serve(s, "LAN-Node", Arc::new(Phone::default()), Behavior::Normal))),
            }
        }
    });
    let r = rig(UsbPresence::Absent, false, |c| {
        c.lan_endpoints = vec![LanEndpoint::new(LOCAL, port).expect("ep")];
        c.backoff_min = Duration::from_millis(20);
        c.backoff_max = Duration::from_millis(40);
        c.handshake_timeout = Duration::from_millis(100);
        c.refused_lan_wait_min = Duration::from_millis(1000);
        c.refused_lan_wait_max = Duration::from_secs(60);
    })
    .await;
    r.h.connect();
    // Refused, a second's wait, two silent tries of 100 ms, connected.
    wait_route(&r.h, lan(port), Duration::from_millis(1900)).await;
    r.h.disconnect();
}

/// Hooks of a phone whose user paused Conduit or turned it off (asked before any key is).
struct SaysNo(conduit_transport::HookError);

impl AdbHooks for SaysNo {
    fn ensure_forward(&self, _port: u16) -> HookFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn start_service(&self) -> HookFuture<'_> {
        Box::pin(async { Err(self.0.clone()) })
    }
}

/// With several paired phones, a paused or turned off phone on the cable that nobody has proven to
/// be this one does not keep this one off Wi-Fi. Its answer is only reported when Wi-Fi fails too.
#[tokio::test]
async fn an_unproven_phone_that_is_paused_or_off_does_not_block_wifi() {
    use conduit_transport::{HookError, TransportError};
    for (no, reported) in [(HookError::PhonePaused, TransportError::PhonePaused), (HookError::PhoneOff, TransportError::PhoneOff)] {
        let phone = Arc::new(Phone::default());
        let lan_port = listen("LAN-Node", Arc::clone(&phone), Arc::new(AtomicBool::new(true)), Behavior::Normal).await;
        let closed = TcpListener::bind("127.0.0.1:0").await.expect("bind").local_addr().expect("addr").port();
        for (known, port, reaches_wifi) in [(None, lan_port, true), (None, closed, false), (Some("PHONEB"), lan_port, false)] {
            let (presence, rx) = presence_channel();
            presence.send_replace(phone_serial("PHONEB"));
            let mut cfg = TransportConfig::new(1, SECRET.to_vec());
            cfg.lan_endpoints = vec![LanEndpoint::new(LOCAL, port).expect("ep")];
            cfg.usb_presence = Some(rx);
            cfg.usb_policy = UsbPolicy { known: known.map(str::to_owned), strict: true, ..Default::default() };
            let h = TransportHandle::spawn(cfg, Arc::new(SaysNo(no.clone())));
            h.connect();
            if reaches_wifi {
                wait_route(&h, lan(port), Duration::from_secs(3)).await;
            } else {
                let mut s = h.subscribe_session();
                let failed = s.wait_for(|s| s.state == ConnectionState::Reconnecting && s.problem.is_some());
                let problem = tokio::time::timeout(Duration::from_secs(3), failed).await.expect("failed").expect("watch").problem.clone();
                assert_eq!(problem, Some(reported.clone()));
                tokio::time::sleep(Duration::from_millis(400)).await;
                assert_eq!(h.active_route(), None);
            }
            h.disconnect();
        }
    }
}

/// "Disconnect" on the phone ends by itself: this computer keeps asking, at a gentle pace that never
/// doubles and never counts as a wrong key, and connects once the phone takes it. A nudge (the
/// phone announced itself again, the user asked) ends the wait at once.
#[tokio::test]
async fn a_paused_phone_is_asked_gently_until_the_pause_ends() {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    let asked = Arc::new(AtomicUsize::new(0));
    let paused = Arc::new(AtomicBool::new(true));
    let (count, still) = (Arc::clone(&asked), Arc::clone(&paused));
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            if still.load(Ordering::SeqCst) {
                let _ = read_plain(&mut s).await;
                let no = conduit_protocol::auth::auth_err_frame(conduit_protocol::auth::AuthErrorCode::Paused);
                let _ = s.write_all(&no.encode().expect("e")).await;
            } else {
                tokio::spawn(serve(s, "LAN-Node", Arc::new(Phone::default()), Behavior::Normal));
            }
        }
    });
    let r = rig(UsbPresence::Absent, false, |c| {
        assert!((15..=30).contains(&c.paused_retry.as_secs()), "the default");
        c.lan_endpoints = vec![LanEndpoint::new(LOCAL, port).expect("ep")];
        c.backoff_min = Duration::from_millis(5);
        c.backoff_max = Duration::from_millis(10);
        c.paused_retry = Duration::from_millis(500);
    })
    .await;
    r.h.connect();
    tokio::time::sleep(Duration::from_millis(1250)).await;
    let asks = asked.load(Ordering::SeqCst);
    assert!((2..=3).contains(&asks), "every 500 ms, not every 10: {asks}");
    assert_eq!(
        r.h.last_error(),
        Some(conduit_transport::TransportError::Protocol(conduit_protocol::ProtocolError::PeerPaused))
    );
    paused.store(false, Ordering::SeqCst);
    r.h.probe_now();
    wait_route(&r.h, lan(port), Duration::from_millis(400)).await;
    r.h.disconnect();
}

/// An address that rejected the key can be the right phone after a network change (every hotspot
/// uses the same gateway) or when it is listed again. It is asked again then, but never sooner
/// than the shortest wait: the phone locks this computer out after a few wrong keys.
#[tokio::test]
async fn a_refusing_address_is_asked_again_after_a_network_change() {
    let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = l.local_addr().expect("addr").port();
    let asked = Arc::new(AtomicUsize::new(0));
    let right = Arc::new(AtomicBool::new(false));
    let (count, now_right) = (Arc::clone(&asked), Arc::clone(&right));
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            let who = if now_right.load(Ordering::SeqCst) { Behavior::Normal } else { Behavior::WrongKey };
            tokio::spawn(serve(s, "LAN-Node", Arc::new(Phone::default()), who));
        }
    });
    let ep = LanEndpoint::new(LOCAL, port).expect("ep");
    let r = rig(UsbPresence::Absent, false, |c| {
        c.lan_endpoints = vec![ep.clone()];
        c.backoff_min = Duration::from_millis(20);
        c.backoff_max = Duration::from_millis(40);
        c.refused_lan_wait_min = Duration::from_millis(400);
        c.refused_lan_wait_max = Duration::from_secs(60);
    })
    .await;
    let asks = |n: usize| {
        let asked = Arc::clone(&asked);
        async move {
            for _ in 0..150 {
                if asked.load(Ordering::SeqCst) >= n {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("never asked {n} times");
        }
    };
    r.h.connect();
    asks(1).await;
    // Not before the shortest wait, however often the network changes.
    for _ in 0..5 {
        r.h.probe_now();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    // 400 ms, 800 ms: refused three times, so the fourth wait is 1.6 s.
    asks(3).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    // Listed again.
    r.h.set_lan_endpoints(Vec::new()).expect("none");
    r.h.set_lan_endpoints(vec![ep]).expect("again");
    asks(4).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 4, "the waits did not start over");
    // Another network, the same address, the right phone.
    right.store(true, Ordering::SeqCst);
    r.h.probe_now();
    wait_route(&r.h, lan(port), Duration::from_millis(500)).await;
    r.h.disconnect();
}
