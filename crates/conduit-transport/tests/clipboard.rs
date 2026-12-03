//! Phone -> Mac clipboard watcher: lifecycle, echo suppression and frame validation, using a fake
//! agent (in-memory pipes) and an in-process mock companion on 127.0.0.1.

use conduit_protocol::device::MAX_CLIP_TEXT_BYTES;
use conduit_protocol::{
    new_nonce, ClipFrame, ClipboardEchoGuard, Frame, FrameKind, Header, HelloInfo, RpcRequest,
    RpcResponse, ServerHandshake, SessionCipher, HEADER_LEN,
};
use conduit_transport::{
    pump_frames, AdbAgentLauncher, AgentIo, AgentLauncher, ClipboardPushEvent, ConnectionState, LaunchFuture,
    NoopHooks, ShellClipboardWatcher, TransportConfig, TransportHandle, WatcherError,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
const PNG: [u8; 10] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];

// ---- mock companion ---------------------------------------------------------------------------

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

async fn serve(listener: TcpListener) {
    while let Ok((mut s, _)) = listener.accept().await {
        let Ok(mut hs) = ServerHandshake::new(SECRET, new_nonce().expect("nonce")) else { return };
        let Some(hello) = read_frame(&mut s).await else { continue };
        let Ok(ch) = hs.on_hello(&hello) else { continue };
        write(&mut s, &ch).await;
        let Some(proof) = read_frame(&mut s).await else { continue };
        let Ok((ok, mut cipher)) = hs.on_proof(&proof) else { continue };
        write(&mut s, &ok).await;
        tokio::spawn(async move {
            while let Some(f) = read_encrypted(&mut s, &mut cipher).await {
                match f.kind {
                    FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
                    FrameKind::RpcRequest => {
                        let Ok(req) = RpcRequest::from_frame(&f) else { return };
                        let body = if req.method == "sys.hello" {
                            HelloInfo { protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 35, app_version: "t".into(), device_model: "m".into(), features: None }
                                .encode()
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let reply = RpcResponse { id: req.id, status: 200, body }.to_frame();
                        write_encrypted(&mut s, &mut cipher, &reply).await;
                    }
                    _ => {}
                }
            }
        });
    }
}

// ---- fake agent -------------------------------------------------------------------------------

/// The test's side of one launched agent.
struct FakeAgent {
    /// Write frames here; the watcher reads them as the agent's stdout.
    out: DuplexStream,
    /// Reads 0 bytes once the watcher closed the agent's stdin.
    stdin: DuplexStream,
}

impl FakeAgent {
    async fn send(&mut self, bytes: &[u8]) {
        self.out.write_all(bytes).await.expect("write to agent pipe");
    }

    async fn send_text(&mut self, t: &str) {
        self.send(&ClipFrame::Text(t.into()).encode().expect("encode")).await;
    }

    /// True when stdin was closed (EOF) within `within`.
    async fn stdin_closed(&mut self, within: Duration) -> bool {
        let mut b = [0u8; 8];
        matches!(tokio::time::timeout(within, self.stdin.read(&mut b)).await, Ok(Ok(0)))
    }
}

struct FakeLauncher {
    launches: AtomicUsize,
    agents: mpsc::UnboundedSender<FakeAgent>,
}

impl AgentLauncher for FakeLauncher {
    fn launch(&self) -> LaunchFuture<'_> {
        Box::pin(async move {
            self.launches.fetch_add(1, Ordering::SeqCst);
            let (out_test, out_watcher) = duplex(1 << 20);
            let (stdin_watcher, stdin_test) = duplex(1 << 10);
            let _ = self.agents.send(FakeAgent { out: out_test, stdin: stdin_test });
            Ok(AgentIo { stdout: Box::new(out_watcher), stdin: Some(Box::new(stdin_watcher)), child: None })
        })
    }
}

struct Rig {
    handle: TransportHandle,
    launcher: Arc<FakeLauncher>,
    agents: mpsc::UnboundedReceiver<FakeAgent>,
    events: broadcast::Receiver<ClipboardPushEvent>,
}

async fn rig() -> Rig {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(serve(listener));
    let (tx, agents) = mpsc::unbounded_channel();
    let launcher = Arc::new(FakeLauncher { launches: AtomicUsize::new(0), agents: tx });
    let handle = TransportHandle::spawn_with_clipboard(
        TransportConfig::new(port, SECRET.to_vec()),
        Arc::new(NoopHooks),
        Some(launcher.clone() as Arc<dyn AgentLauncher>),
    );
    let events = handle.subscribe_clipboard();
    Rig { handle, launcher, agents, events }
}

async fn wait_state(h: &TransportHandle, want: ConnectionState) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.state() != want {
        assert!(Instant::now() < deadline, "state never became {want:?}, is {:?}", h.state());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn next_agent(r: &mut Rig) -> FakeAgent {
    tokio::time::timeout(Duration::from_secs(5), r.agents.recv())
        .await
        .expect("agent launch timed out")
        .expect("launcher alive")
}

async fn next_event(r: &mut Rig) -> ClipboardPushEvent {
    tokio::time::timeout(Duration::from_secs(5), r.events.recv())
        .await
        .expect("no clipboard event")
        .expect("channel open")
}

async fn no_event(r: &mut Rig, wait: Duration) {
    if let Ok(ev) = tokio::time::timeout(wait, r.events.recv()).await {
        panic!("unexpected clipboard event {ev:?}");
    }
}

// ---- tests ------------------------------------------------------------------------------------

#[tokio::test]
async fn agent_runs_only_while_active_and_autosync_enabled() {
    let mut r = rig().await;

    // Auto-sync on, tunnel not connected: nothing runs.
    r.handle.set_clipboard_autosync(true);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(r.launcher.launches.load(Ordering::SeqCst), 0);

    // Active + enabled: agent starts and its frames are broadcast.
    r.handle.connect();
    wait_state(&r.handle, ConnectionState::Active).await;
    let mut a1 = next_agent(&mut r).await;
    a1.send_text("one").await;
    assert_eq!(next_event(&mut r).await, ClipboardPushEvent::Text("one".into()));

    // Turning Auto-Sync off kills it immediately.
    r.handle.set_clipboard_autosync(false);
    assert!(a1.stdin_closed(Duration::from_secs(2)).await, "stdin not closed after disable");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.launcher.launches.load(Ordering::SeqCst), 1);

    // Enabling again starts a fresh one; disconnecting stops it.
    r.handle.set_clipboard_autosync(true);
    let mut a2 = next_agent(&mut r).await;
    r.handle.disconnect();
    assert!(a2.stdin_closed(Duration::from_secs(2)).await, "stdin not closed after disconnect");
    wait_state(&r.handle, ConnectionState::Disconnected).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(r.launcher.launches.load(Ordering::SeqCst), 2, "must not relaunch while disconnected");
}

#[tokio::test]
async fn disabled_autosync_never_launches_even_when_active() {
    let r = rig().await;
    r.handle.connect();
    wait_state(&r.handle, ConnectionState::Active).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.launcher.launches.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn mac_push_echo_is_dropped_then_genuine_phone_copy_passes() {
    let mut r = rig().await;
    r.handle.set_clipboard_autosync(true);
    r.handle.connect();
    wait_state(&r.handle, ConnectionState::Active).await;
    let mut agent = next_agent(&mut r).await;

    r.handle.clip_set_text("from the mac").await.expect("set_text");
    // Android reports the write (twice, as it sometimes does).
    agent.send_text("from the mac").await;
    agent.send_text("from the mac").await;
    no_event(&mut r, Duration::from_millis(250)).await;

    agent.send_text("typed on the phone").await;
    assert_eq!(next_event(&mut r).await, ClipboardPushEvent::Text("typed on the phone".into()));

    // Images are guarded the same way.
    r.handle.clip_set_image("image/png", PNG.to_vec()).await.expect("set_image");
    agent.send(&ClipFrame::Image { mime: "image/png".into(), bytes: PNG.to_vec() }.encode().expect("e")).await;
    no_event(&mut r, Duration::from_millis(250)).await;
    let other = [&PNG[..8], &[9, 9][..]].concat();
    agent.send(&ClipFrame::Image { mime: "image/png".into(), bytes: other.clone() }.encode().expect("e")).await;
    assert_eq!(next_event(&mut r).await, ClipboardPushEvent::Image { mime: "image/png".into(), bytes: other });
}

#[tokio::test]
async fn failed_mac_push_is_not_remembered_as_echo() {
    let mut r = rig().await;
    r.handle.set_clipboard_autosync(true);
    // Not connected: the push fails and must not suppress a later phone copy of the same text.
    assert!(r.handle.clip_set_text("same").await.is_err());
    r.handle.connect();
    wait_state(&r.handle, ConnectionState::Active).await;
    let mut agent = next_agent(&mut r).await;
    agent.send_text("same").await;
    assert_eq!(next_event(&mut r).await, ClipboardPushEvent::Text("same".into()));
}

#[tokio::test]
async fn bad_payload_is_skipped_but_bad_framing_restarts_with_backoff() {
    let mut r = rig().await;
    r.handle.set_clipboard_autosync(true);
    r.handle.connect();
    wait_state(&r.handle, ConnectionState::Active).await;
    let mut a1 = next_agent(&mut r).await;

    // Valid header, image bytes that are not an image: skipped, stream continues.
    let mut bad = Vec::new();
    bad.extend_from_slice(&[0x4C, 0x43, 2]);
    let mime = b"image/png";
    let payload_len = 2 + mime.len() + 4;
    bad.extend_from_slice(&(payload_len as u32).to_le_bytes());
    bad.extend_from_slice(&(mime.len() as u16).to_le_bytes());
    bad.extend_from_slice(mime);
    bad.extend_from_slice(b"nope");
    a1.send(&bad).await;
    a1.send_text("after bad payload").await;
    assert_eq!(next_event(&mut r).await, ClipboardPushEvent::Text("after bad payload".into()));
    assert_eq!(r.launcher.launches.load(Ordering::SeqCst), 1);

    // Oversized length: the stream is untrusted, the agent is killed and restarted after backoff.
    let t = Instant::now();
    let mut oversize = vec![0x4C, 0x43, 1];
    oversize.extend_from_slice(&((MAX_CLIP_TEXT_BYTES + 1) as u32).to_le_bytes());
    a1.send(&oversize).await;
    assert!(a1.stdin_closed(Duration::from_secs(2)).await);
    let mut a2 = next_agent(&mut r).await;
    assert!(t.elapsed() >= Duration::from_millis(400), "restart must back off, took {:?}", t.elapsed());
    a2.send_text("recovered").await;
    assert_eq!(next_event(&mut r).await, ClipboardPushEvent::Text("recovered".into()));

    // Bad magic: same.
    a2.send(b"Error: Could not find class").await;
    assert!(a2.stdin_closed(Duration::from_secs(2)).await);
    let _a3 = next_agent(&mut r).await;
}

#[tokio::test]
async fn unexpected_exit_is_restarted_while_wanted() {
    let mut r = rig().await;
    r.handle.set_clipboard_autosync(true);
    r.handle.connect();
    wait_state(&r.handle, ConnectionState::Active).await;
    let a1 = next_agent(&mut r).await;
    let t = Instant::now();
    drop(a1); // agent process died: stdout EOF
    let _a2 = next_agent(&mut r).await;
    assert!(t.elapsed() >= Duration::from_millis(400));
}

// ---- frame parser -----------------------------------------------------------------------------

fn parse(bytes: &[u8]) -> (Result<(), WatcherError>, Vec<ClipboardPushEvent>) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    rt.block_on(async {
        let guard = Mutex::new(ClipboardEchoGuard::default());
        let (tx, mut rx) = broadcast::channel(16);
        let mut rd = bytes;
        let r = pump_frames(&mut rd, &guard, &tx).await;
        let mut out = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        (r, out)
    })
}

#[test]
fn parses_back_to_back_frames_and_clean_eof() {
    let mut bytes = ClipFrame::Text("a".into()).encode().expect("e");
    bytes.extend(ClipFrame::Image { mime: "image/png".into(), bytes: PNG.to_vec() }.encode().expect("e"));
    bytes.extend(ClipFrame::Text("b".into()).encode().expect("e"));
    let (r, evs) = parse(&bytes);
    assert_eq!(r, Ok(()));
    assert_eq!(
        evs,
        vec![
            ClipboardPushEvent::Text("a".into()),
            ClipboardPushEvent::Image { mime: "image/png".into(), bytes: PNG.to_vec() },
            ClipboardPushEvent::Text("b".into()),
        ]
    );
}

#[test]
fn keepalives_are_skipped() {
    let ka = [0x4C, 0x43, 0, 0, 0, 0, 0];
    let mut bytes = ka.to_vec();
    bytes.extend(ClipFrame::Text("x".into()).encode().expect("e"));
    bytes.extend_from_slice(&ka);
    let (r, evs) = parse(&bytes);
    assert_eq!(r, Ok(()));
    assert_eq!(evs, vec![ClipboardPushEvent::Text("x".into())]);
    // A keepalive with a payload breaks framing.
    assert!(parse(&[0x4C, 0x43, 0, 1, 0, 0, 0, 9]).0.is_err());
}

#[test]
fn rejects_truncated_malformed_and_oversized_streams() {
    let good = ClipFrame::Text("hello".into()).encode().expect("e");
    assert!(parse(&good[..3]).0.is_err(), "truncated header");
    assert!(parse(&good[..good.len() - 1]).0.is_err(), "truncated payload");

    let mut bad_magic = good.clone();
    bad_magic[0] = 0;
    assert!(parse(&bad_magic).0.is_err());

    let mut bad_kind = good.clone();
    bad_kind[2] = 7;
    assert!(parse(&bad_kind).0.is_err());

    // 4 GiB length is refused before anything is allocated.
    let huge = [0x4C, 0x43, 2, 0xFF, 0xFF, 0xFF, 0xFF];
    assert!(parse(&huge).0.is_err());

    // Frames before the violation are still delivered.
    let mut mixed = good.clone();
    mixed.extend_from_slice(&huge);
    let (r, evs) = parse(&mixed);
    assert!(r.is_err());
    assert_eq!(evs, vec![ClipboardPushEvent::Text("hello".into())]);
}

#[test]
fn echo_guard_applies_inside_parser() {
    let guard = Mutex::new(ClipboardEchoGuard::default());
    if let Ok(mut g) = guard.lock() {
        g.record_push(conduit_protocol::ClipKind::Text, b"mac", Instant::now());
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
    let (tx, mut rx) = broadcast::channel(8);
    let mut bytes = ClipFrame::Text("mac".into()).encode().expect("e");
    bytes.extend(ClipFrame::Text("phone".into()).encode().expect("e"));
    let mut rd = &bytes[..];
    rt.block_on(pump_frames(&mut rd, &guard, &tx)).expect("pump");
    assert_eq!(rx.try_recv(), Ok(ClipboardPushEvent::Text("phone".into())));
    assert!(rx.try_recv().is_err());
}

// ---- real process via a fake `adb` ------------------------------------------------------------

#[cfg(unix)]
#[tokio::test]
async fn adb_launcher_runs_validated_argument_array_and_kills_on_drop() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("conduit-fake-adb-{}-{}", std::process::id(), line!()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let log = dir.join("args.log");
    let pid = dir.join("agent.pid");
    let script = dir.join("adb");
    let body = format!(
        "#!/bin/sh\n\
         echo \"$@\" >> '{log}'\n\
         if [ \"$1\" = devices ]; then printf 'List of devices attached\\nFAKE1 device usb:1 model:Pixel\\nBOARD2 device usb:2\\n'; exit 0; fi\n\
         if [ \"$1\" = -s ]; then shift 2; fi\n\
         case \"$1$2\" in\n\
           shellpm) echo 'package:/data/app/~~tok==/com.conduit.companion-x==/base.apk' ;;\n\
           *exec-out*|exec-out*) echo $$ > '{pid}'; printf '\\114\\103\\001\\002\\000\\000\\000hi'; exec cat >/dev/null ;;\n\
         esac\n",
        log = log.display(),
        pid = pid.display()
    );
    std::fs::write(&script, body).expect("write script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let launcher = AdbAgentLauncher::new(script.to_string_lossy(), None, "com.conduit.companion").expect("launcher");
    let (tx, mut rx) = broadcast::channel(8);
    let guard = Arc::new(Mutex::new(ClipboardEchoGuard::default()));
    let watcher = ShellClipboardWatcher::new(Arc::new(launcher), guard, tx);
    let task = tokio::spawn(async move { watcher.run_session().await });

    let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("event").expect("open");
    assert_eq!(ev, ClipboardPushEvent::Text("hi".into()));

    let log_text = std::fs::read_to_string(&log).expect("log");
    // Only the Android phone is targeted; the non-Android adb device is ignored.
    assert!(log_text.contains("-s FAKE1 shell pm path com.conduit.companion"), "{log_text}");
    assert!(!log_text.contains("BOARD2 "), "{log_text}");
    assert!(
        log_text.contains(
            "exec-out env CLASSPATH=/data/app/~~tok==/com.conduit.companion-x==/base.apk app_process /system/bin com.conduit.companion.ShellClipboardAgent"
        ),
        "{log_text}"
    );

    let pid_text = std::fs::read_to_string(&pid).expect("pid");
    let pid_text = pid_text.trim().to_owned();
    let alive = |p: &str| std::process::Command::new("kill").args(["-0", p]).output().map(|o| o.status.success()).unwrap_or(false);
    assert!(alive(&pid_text));

    task.abort();
    let _ = task.await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(&pid_text) {
        assert!(Instant::now() < deadline, "agent process still running after the session was dropped");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Off the cable, the launcher targets the verified Wi-Fi bridge serial: `pm path` and
/// `exec-out` both carry `-s 127.0.0.1:<port>`, and a bogus serial is never used.
#[cfg(unix)]
#[tokio::test]
async fn adb_launcher_uses_the_bridge_serial_when_no_phone_is_on_usb() {
    use conduit_transport::AgentLauncher;
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("conduit-fake-adb-{}-{}", std::process::id(), line!()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let log = dir.join("args.log");
    let script = dir.join("adb");
    // No USB phone; the bridge device is listed as TCP, which USB resolution must skip.
    let body = format!(
        "#!/bin/sh\n\
         echo \"$@\" >> '{log}'\n\
         if [ \"$1\" = devices ]; then printf 'List of devices attached\\n127.0.0.1:51234 device product:V2437i model:V2437\\n'; exit 0; fi\n\
         if [ \"$1\" = -s ]; then shift 2; fi\n\
         case \"$1$2\" in\n\
           shellpm) echo 'package:/data/app/~~tok==/com.conduit.companion-x==/base.apk' ;;\n\
           *exec-out*|exec-out*) printf '\\114\\103\\001\\002\\000\\000\\000hi'; exec cat >/dev/null ;;\n\
         esac\n",
        log = log.display(),
    );
    std::fs::write(&script, body).expect("write script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let launcher = AdbAgentLauncher::new(script.to_string_lossy(), None, "com.conduit.companion").expect("launcher");

    // A non-bridge serial is refused before adb is ever asked to run the agent.
    assert!(launcher.launch_via(Some("10.20.30.175:64946".into())).await.is_err());
    assert!(launcher.launch().await.is_err(), "no USB phone and no bridge: nothing to target");

    let mut io = launcher.launch_via(Some("127.0.0.1:51234".into())).await.expect("launch via bridge");
    // Read the agent's first frame so the fake adb has run (and logged) before it is killed.
    let mut first = [0u8; 9];
    tokio::time::timeout(Duration::from_secs(5), io.stdout.read_exact(&mut first))
        .await
        .expect("agent output in time")
        .expect("agent frame");
    drop(io);
    let log_text = std::fs::read_to_string(&log).expect("log");
    assert!(log_text.contains("-s 127.0.0.1:51234 shell pm path com.conduit.companion"), "{log_text}");
    assert!(log_text.contains("-s 127.0.0.1:51234 exec-out env CLASSPATH="), "{log_text}");
    assert!(!log_text.contains("10.20.30.175"), "{log_text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn only_bridge_serials_can_be_published() {
    let h = TransportHandle::spawn(TransportConfig::new(1, b"0123456789abcdef0123456789abcdef".to_vec()), Arc::new(conduit_transport::NoopHooks));
    assert!(h.set_adb_bridge_serial(Some("127.0.0.1:51234".into())).is_ok());
    assert_eq!(h.adb_bridge_serial().as_deref(), Some("127.0.0.1:51234"));
    for bad in ["TESTSERIAL00001", "10.20.30.175:64946", "127.0.0.1:5555", "127.0.0.1:x"] {
        assert!(h.set_adb_bridge_serial(Some(bad.into())).is_err(), "{bad}");
    }
    assert_eq!(h.adb_bridge_serial().as_deref(), Some("127.0.0.1:51234"), "a rejected value changes nothing");
    assert!(h.set_adb_bridge_serial(None).is_ok());
    assert_eq!(h.adb_bridge_serial(), None);
}
