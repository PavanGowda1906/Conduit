//! Phone-free end-to-end harness for the Linux host.
//!
//! [`MockPhone`] is an in-process Android companion on `127.0.0.1:<random port>`. It runs the
//! real v3 handshake (`conduit_protocol::ServerHandshake`: P-256 ephemeral ECDH + HMAC proofs)
//! and then the encrypted (ChaCha20-Poly1305) RPC/push protocol, answering the calls the
//! companion's `CompanionSession` answers: `sys.hello`, `notif.*`, `sys.permissions`, `clip.*`
//! text, `telemetry.get` and every `vfs.*` call (served from an in-memory phone,
//! `conduit_vfs::memory::MemoryVfs`). Tests drive `conduit_ffi::ConduitClient` against it with
//! `adb_path = None`, so no adb and no device is ever involved.
//!
//! Privacy: nothing here prints or logs notification text, clipboard text or file contents.
//! The mock keeps what the client sent in memory only so tests can compare it, and the test
//! helpers compare without printing values.

use conduit_protocol::calls::{CallCommand, CallControls, METHOD_CALL_COMMAND, METHOD_CALL_CONTROLS};
use conduit_protocol::contacts::{ContactsFound, ContactsQuery, METHOD_CONTACTS_FIND};
use conduit_protocol::device::{
    decode_clip_text, encode_clip_text, CallPhase, MediaAction, TelemetryPush, METHOD_CLIP_GET_TEXT, METHOD_CLIP_SET_TEXT,
    METHOD_MEDIA_CONTROL, METHOD_RING_START, METHOD_RING_STOP, METHOD_TELEMETRY_GET,
};
use conduit_protocol::notif::{
    METHOD_NOTIF_ACTION, METHOD_NOTIF_DISMISS, METHOD_NOTIF_LIST, METHOD_NOTIF_OPEN, METHOD_NOTIF_PICTURE,
    METHOD_NOTIF_REPLY, METHOD_SYS_PERMISSIONS,
};
use conduit_protocol::rpc::{
    STATUS_BAD_REQUEST, STATUS_CONFLICT, STATUS_FORBIDDEN, STATUS_INSUFFICIENT_STORAGE, STATUS_INTERNAL,
    STATUS_NOT_FOUND, STATUS_OK, STATUS_RANGE_NOT_SATISFIABLE,
};
use conduit_protocol::vfs::*;
use conduit_protocol::{
    new_nonce, AppEntry, BatteryState, CallState, ChargeSource, Frame, FrameKind, Header, HelloInfo, MediaState,
    LanStatus, NotificationPushEvent, NotificationRecord, NotificationSnapshot, PeerFeatures, PermissionsState,
    PlayerAction, PlayerCommand, PlayerState, Push, RpcRequest, RpcResponse, ServerHandshake, SessionCipher,
    TelemetrySnapshot, CAP_PLAYER, HEADER_LEN, METHOD_SYS_HELLO, METHOD_SYS_LAN,
};
use conduit_protocol::apps_camera::{encode_app_list, METHOD_APPS_LIST};
use conduit_protocol::handoff::{decode_screenshot_watch, METHOD_HANDOFF_SET_SCREENSHOT_WATCH};
use conduit_protocol::player::{METHOD_PLAYER_COMMAND, METHOD_PLAYER_GET};
use conduit_vfs::memory::MemoryVfs;
use conduit_vfs::{VfsBackend, VfsError};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedReadHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::{broadcast, mpsc};

/// The session secret the mock and the client share (>= 16 bytes, as pairing produces).
pub const SECRET: &[u8] = b"conduit-e2e-mock-secret-0123456789abcdef";
/// The model the mock reports in `sys.hello`.
pub const MOCK_MODEL: &str = "MockPhone";
pub const MOCK_SDK: u32 = 36;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the mock phone holds, and what the client asked it to do.
#[derive(Default)]
pub struct PhoneState {
    pub notifications: Vec<NotificationRecord>,
    pub listener_bound: bool,
    pub clipboard: String,
    pub battery: Option<BatteryState>,
    pub media: MediaState,
    /// With one the phone says it knows `player.*`, and answers.
    pub player: Option<PlayerState>,
    pub apps: Option<Vec<AppEntry>>,
    pub lan: Option<LanStatus>,
    pub is_ringing: bool,
    /// While a call is up; without one the phone answers like one from before call buttons.
    pub call_controls: Option<CallControls>,
    /// Every `call.command`, in order.
    pub call_commands: Vec<CallCommand>,
    /// Its contacts; without them it answers like one from before the search in them.
    pub contacts: Option<ContactsFound>,
    /// Asked to tell of new photos and screenshots.
    pub tells_pictures: bool,
    /// How long the phone takes for each piece of a file.
    pub read_delay: Duration,
    /// `(key, text)` of every `notif.reply`, in order.
    pub replies: Vec<(String, String)>,
    /// `(key, action index)` of every `notif.action`.
    pub actions: Vec<(String, u8)>,
    /// Keys of every `notif.dismiss`.
    pub dismissed: Vec<String>,
    /// Keys of every `notif.open`.
    pub opened: Vec<String>,
    /// The picture every alert has (a PNG); none without one.
    pub alert_picture: Option<Vec<u8>>,
    /// Every RPC method received, in order (method names only; never bodies).
    pub methods: Vec<String>,
}

impl PhoneState {
    fn player_pushes(&self) -> Vec<Push> {
        let media = TelemetryPush::Media(self.media.clone());
        let player = self.player.clone().map(TelemetryPush::Player);
        std::iter::once(media).chain(player).filter_map(|p| p.to_push().ok()).collect()
    }
}

enum Control {
    Push(Push),
    Drop,
}

struct Shared {
    secret: Vec<u8>,
    model: String,
    vfs: Arc<MemoryVfs>,
    state: Mutex<PhoneState>,
    ctl: broadcast::Sender<Arc<Control>>,
    authenticated: AtomicU32,
    auth_failures: AtomicU32,
}

/// The loopback mock companion. Dropping it stops the listener and every session.
pub struct MockPhone {
    rt: Option<Runtime>,
    port: u16,
    shared: Arc<Shared>,
}

impl MockPhone {
    /// Starts listening on `127.0.0.1:0` with [`SECRET`].
    pub fn start() -> std::io::Result<Self> {
        Self::start_as(MOCK_MODEL, SECRET)
    }

    /// Another phone: its own model name, its own pairing secret (>= 16 bytes).
    pub fn start_as(model: &str, secret: &[u8]) -> std::io::Result<Self> {
        Self::start_on("127.0.0.1:0", model, secret)
    }

    pub fn start_on(address: &str, model: &str, secret: &[u8]) -> std::io::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mock-phone")
            .enable_all()
            .build()?;
        let (ctl, _) = broadcast::channel(64);
        let shared = Arc::new(Shared {
            secret: secret.to_vec(),
            model: model.to_owned(),
            vfs: Arc::new(MemoryVfs::new()),
            state: Mutex::new(PhoneState { listener_bound: true, battery: Some(battery(80, false)), ..Default::default() }),
            ctl,
            authenticated: AtomicU32::new(0),
            auth_failures: AtomicU32::new(0),
        });
        let listener = rt.block_on(TcpListener::bind(address))?;
        let port = listener.local_addr()?.port();
        let s = Arc::clone(&shared);
        rt.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let _ = stream.set_nodelay(true);
                // Subscribed before the session task starts, so no control sent after the
                // handshake can be missed.
                let ctl_rx = s.ctl.subscribe();
                tokio::spawn(session(stream, Arc::clone(&s), ctl_rx));
            }
        });
        Ok(Self { rt: Some(rt), port, shared })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The phone's shared storage (`/` is `/sdcard`).
    pub fn vfs(&self) -> &Arc<MemoryVfs> {
        &self.shared.vfs
    }

    /// The mock's runtime, e.g. for running a FUSE mount's phone requests.
    pub fn runtime_handle(&self) -> Option<tokio::runtime::Handle> {
        self.rt.as_ref().map(|r| r.handle().clone())
    }

    pub fn with_state<R>(&self, f: impl FnOnce(&mut PhoneState) -> R) -> R {
        f(&mut lock(&self.shared.state))
    }

    /// Sessions that passed the handshake so far.
    pub fn authenticated_sessions(&self) -> u32 {
        self.shared.authenticated.load(Ordering::SeqCst)
    }

    /// Handshakes rejected (wrong secret).
    pub fn auth_failures(&self) -> u32 {
        self.shared.auth_failures.load(Ordering::SeqCst)
    }

    /// How many times `method` was called.
    pub fn calls(&self, method: &str) -> usize {
        lock(&self.shared.state).methods.iter().filter(|m| m.as_str() == method).count()
    }

    /// It leaves the phone, as when a call ends.
    pub fn take_back_notification(&self, r: &NotificationRecord) {
        lock(&self.shared.state).notifications.retain(|n| n.key != r.key);
        if let Ok(p) = NotificationPushEvent::Removed(r.reference()).to_push() {
            self.push(p);
        }
    }

    /// Posts a notification: stored (so later `notif.list` calls see it) and pushed as
    /// `notif.added` to every live session.
    pub fn post_notification(&self, r: NotificationRecord) {
        let ev = {
            let mut st = lock(&self.shared.state);
            let existed = st.notifications.iter().any(|n| n.key == r.key);
            st.notifications.retain(|n| n.key != r.key);
            st.notifications.push(r.clone());
            if existed {
                NotificationPushEvent::Updated(r)
            } else {
                NotificationPushEvent::Added(r)
            }
        };
        if let Ok(p) = ev.to_push() {
            self.push(p);
        }
    }

    /// Pushes `telemetry.battery` and remembers it for later `telemetry.get` answers.
    pub fn push_battery(&self, b: BatteryState) {
        lock(&self.shared.state).battery = Some(b);
        if let Ok(p) = TelemetryPush::Battery(b).to_push() {
            self.push(p);
        }
    }

    /// A call came in here and was answered (`None`: it ended).
    pub fn push_call(&self, controls: Option<CallControls>) {
        lock(&self.shared.state).call_controls = controls.clone();
        let phase = if controls.is_some() { CallPhase::OffHook } else { CallPhase::Idle };
        let call = CallState {
            supported: true,
            permission_granted: true,
            enabled: true,
            can_control: true,
            phase,
            is_incoming: controls.is_some(),
            since_ms: 0,
        };
        for p in std::iter::once(TelemetryPush::Call(call)).chain(controls.map(TelemetryPush::CallControls)) {
            if let Ok(p) = p.to_push() {
                self.push(p);
            }
        }
    }

    /// Sends a raw push to every live session.
    pub fn push(&self, p: Push) {
        let _ = self.shared.ctl.send(Arc::new(Control::Push(p)));
    }

    /// Closes every live session's socket, like the phone app being killed or USB unplugged.
    /// The listener keeps accepting, so the client's reconnect succeeds.
    pub fn drop_sessions(&self) {
        let _ = self.shared.ctl.send(Arc::new(Control::Drop));
    }
}

impl Drop for MockPhone {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

pub fn battery(level_pct: u8, is_charging: bool) -> BatteryState {
    BatteryState {
        level_pct,
        is_charging,
        charge_source: if is_charging { ChargeSource::Usb } else { ChargeSource::None },
        temp_tenths_c: 310,
    }
}

/// A plain, alerting chat notification with one reply action and one plain action.
pub fn chat_notification(id: i32, title: &str, text: &str) -> NotificationRecord {
    NotificationRecord {
        key: format!("0|com.example.chat|{id}|null|10001"),
        package: "com.example.chat".into(),
        app_label: "Chat".into(),
        id,
        tag: None,
        post_time_ms: 1_700_000_000_000 + i64::from(id),
        is_ongoing: false,
        is_sensitive: false,
        is_media: false,
        is_silent: false,
        is_alerting: true,
        is_call: false,
        live: None,
        title: title.into(),
        text: text.into(),
        actions: vec![
            conduit_protocol::NotificationAction { index: 0, title: "Reply".into(), has_reply: true },
            conduit_protocol::NotificationAction { index: 1, title: "Mark as read".into(), has_reply: false },
        ],
    }
}

/// Something that runs on the phone, with one plain action: a download with `permille`, a timer that ends `ends_in_ms` from now.
pub fn running_notification(id: i32, title: &str, permille: Option<u16>, ends_in_ms: Option<i64>) -> NotificationRecord {
    use conduit_protocol::{Live, LiveKind};
    NotificationRecord {
        key: format!("0|com.example.files|{id}|null|10002"),
        package: "com.example.files".into(),
        app_label: "Files".into(),
        is_ongoing: true,
        live: Some(Live {
            kind: if ends_in_ms.is_some() { LiveKind::Timer } else { LiveKind::Progress },
            permille,
            clock_ms: ends_in_ms,
            counts_down: ends_in_ms.is_some(),
            short: String::new(),
        }),
        actions: vec![conduit_protocol::NotificationAction { index: 0, title: "Cancel".into(), has_reply: false }],
        ..chat_notification(id, title, "")
    }
}

/// The alert of the phone's own call app while `caller` rings.
pub fn call_notification(caller: &str) -> NotificationRecord {
    NotificationRecord {
        package: "com.example.calls".into(),
        app_label: "Phone".into(),
        is_ongoing: true,
        is_call: true,
        ..chat_notification(900, caller, "Incoming call")
    }
}

// --- Wire helpers -------------------------------------------------------------------------

async fn read_plain(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn write_plain(s: &mut TcpStream, f: &Frame) -> Option<()> {
    s.write_all(&f.encode().ok()?).await.ok()
}

/// Reads raw sealed frames off the socket into a channel, so the session loop can wait on the
/// socket and on controls at once without cancelling a half-read frame.
async fn reader(mut r: OwnedReadHalf, tx: mpsc::Sender<([u8; HEADER_LEN], Vec<u8>)>) {
    loop {
        let mut head = [0u8; HEADER_LEN];
        if r.read_exact(&mut head).await.is_err() {
            return;
        }
        let Ok(h) = Header::parse(&head) else { return };
        let mut payload = vec![0u8; h.payload_len as usize];
        if r.read_exact(&mut payload).await.is_err() {
            return;
        }
        if tx.send((head, payload)).await.is_err() {
            return;
        }
    }
}

/// One companion session: the v3 handshake, then PING/PONG, RPCs (answered in order) and
/// pushes/drops ordered by the test.
async fn session(mut s: TcpStream, shared: Arc<Shared>, mut ctl: broadcast::Receiver<Arc<Control>>) {
    let Ok(nonce) = new_nonce() else { return };
    let Ok(mut hs) = ServerHandshake::new(&shared.secret, nonce) else { return };
    let Some(hello) = read_plain(&mut s).await else { return };
    let challenge = match hs.on_hello(&hello) {
        Ok(c) => c,
        Err(e) => {
            let _ = write_plain(&mut s, &ServerHandshake::reject_frame(&e)).await;
            return;
        }
    };
    if write_plain(&mut s, &challenge).await.is_none() {
        return;
    }
    let Some(proof) = read_plain(&mut s).await else { return };
    let mut cipher = match hs.on_proof(&proof) {
        Ok((ok, cipher)) => {
            if write_plain(&mut s, &ok).await.is_none() {
                return;
            }
            cipher
        }
        Err(e) => {
            shared.auth_failures.fetch_add(1, Ordering::SeqCst);
            let _ = write_plain(&mut s, &ServerHandshake::reject_frame(&e)).await;
            return;
        }
    };
    drop(hs);
    shared.authenticated.fetch_add(1, Ordering::SeqCst);

    let (r, mut w) = s.into_split();
    let (tx, mut rx) = mpsc::channel(32);
    let read_task = tokio::spawn(reader(r, tx));
    loop {
        tokio::select! {
            sealed = rx.recv() => {
                let Some((head, payload)) = sealed else { break };
                let Ok(f) = cipher.decrypt_frame(&head, &payload) else { break };
                let reply = match f.kind {
                    FrameKind::Ping => Some(vec![Frame::pong(f.stream_id)]),
                    FrameKind::RpcRequest => match RpcRequest::from_frame(&f) {
                        Ok(req) => Some(answer(&shared, req).await),
                        Err(_) => None,
                    },
                    _ => Some(Vec::new()),
                };
                let Some(frames) = reply else { break };
                if send_all(&mut w, &mut cipher, &frames).await.is_none() {
                    break;
                }
            }
            c = ctl.recv() => match c {
                Ok(c) => match &*c {
                    Control::Drop => break,
                    Control::Push(p) => {
                        let Ok(f) = p.to_frame() else { continue };
                        if send_all(&mut w, &mut cipher, &[f]).await.is_none() {
                            break;
                        }
                    }
                },
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
        }
    }
    read_task.abort();
    let _ = w.shutdown().await;
}

async fn send_all(w: &mut tokio::net::tcp::OwnedWriteHalf, cipher: &mut SessionCipher, frames: &[Frame]) -> Option<()> {
    for f in frames {
        let bytes = cipher.encrypt_frame(f).ok()?;
        w.write_all(&bytes).await.ok()?;
    }
    Some(())
}

/// `u16` little-endian length + UTF-8, the protocol's string encoding.
fn take_string(buf: &mut &[u8]) -> Option<String> {
    if buf.len() < 2 {
        return None;
    }
    let len = usize::from(u16::from_le_bytes([buf[0], buf[1]]));
    let rest = buf.get(2..2 + len)?;
    let s = String::from_utf8(rest.to_vec()).ok()?;
    *buf = &buf[2 + len..];
    Some(s)
}

fn vfs_status(e: &VfsError) -> u16 {
    match e {
        VfsError::NotFound => STATUS_NOT_FOUND,
        VfsError::Forbidden | VfsError::OutsideJail | VfsError::ProtectedRoot => STATUS_FORBIDDEN,
        VfsError::Conflict => STATUS_CONFLICT,
        VfsError::RangeNotSatisfiable => STATUS_RANGE_NOT_SATISFIABLE,
        VfsError::InsufficientStorage => STATUS_INSUFFICIENT_STORAGE,
        VfsError::InvalidPath | VfsError::TooLarge => STATUS_BAD_REQUEST,
        _ => STATUS_INTERNAL,
    }
}

/// Answers one RPC; returns the response frame followed by any pushes the phone would send
/// because of it (a dismissed notification is also pushed as `notif.removed`).
async fn answer(shared: &Shared, req: RpcRequest) -> Vec<Frame> {
    lock(&shared.state).methods.push(req.method.clone());
    let mut pushes = Vec::new();
    let (status, body) = match rpc(shared, &req, &mut pushes).await {
        Ok(b) => (STATUS_OK, b),
        Err(s) => (s, Vec::new()),
    };
    let mut out = vec![RpcResponse { id: req.id, status, body }.to_frame()];
    out.extend(pushes.iter().filter_map(|p| p.to_frame().ok()));
    out
}

async fn rpc(shared: &Shared, req: &RpcRequest, pushes: &mut Vec<Push>) -> Result<Vec<u8>, u16> {
    let bad = |_| STATUS_BAD_REQUEST;
    let e = |e: VfsError| vfs_status(&e);
    let b = req.body.as_slice();
    let mem = &shared.vfs;
    Ok(match req.method.as_str() {
        METHOD_SYS_HELLO => HelloInfo {
            protocol_version: conduit_protocol::PROTOCOL_VERSION,
            sdk_int: MOCK_SDK,
            app_version: "e2e-mock".into(),
            device_model: shared.model.clone(),
            features: lock(&shared.state)
                .player
                .is_some()
                .then(|| PeerFeatures { capabilities: CAP_PLAYER, ..PeerFeatures::default() }),
        }
        .encode()
        .map_err(bad)?,
        METHOD_SYS_PERMISSIONS => {
            let bound = lock(&shared.state).listener_bound;
            PermissionsState {
                notification_listener_granted: true,
                notification_listener_bound: bound,
                post_notifications_granted: true,
                all_files_access: true,
            }
            .encode()
        }
        METHOD_NOTIF_LIST => {
            let st = lock(&shared.state);
            NotificationSnapshot { listener_bound: st.listener_bound, records: st.notifications.clone() }
                .encode()
                .map_err(bad)?
        }
        METHOD_NOTIF_REPLY => {
            let mut cur = b;
            let key = take_string(&mut cur).ok_or(STATUS_BAD_REQUEST)?;
            let text = take_string(&mut cur).ok_or(STATUS_BAD_REQUEST)?;
            let mut st = lock(&shared.state);
            if !st.notifications.iter().any(|n| n.key == key) {
                return Err(STATUS_NOT_FOUND);
            }
            st.replies.push((key, text));
            Vec::new()
        }
        METHOD_NOTIF_ACTION => {
            let mut cur = b;
            let key = take_string(&mut cur).ok_or(STATUS_BAD_REQUEST)?;
            let index = *cur.first().ok_or(STATUS_BAD_REQUEST)?;
            let mut st = lock(&shared.state);
            let known = st.notifications.iter().any(|n| n.key == key && n.actions.iter().any(|a| a.index == index));
            if !known {
                return Err(STATUS_NOT_FOUND);
            }
            st.actions.push((key, index));
            Vec::new()
        }
        METHOD_NOTIF_OPEN | METHOD_NOTIF_PICTURE => {
            let mut cur = b;
            let key = take_string(&mut cur).ok_or(STATUS_BAD_REQUEST)?;
            let mut st = lock(&shared.state);
            if !st.notifications.iter().any(|n| n.key == key) {
                return Err(STATUS_NOT_FOUND);
            }
            if req.method == METHOD_NOTIF_PICTURE {
                st.alert_picture.clone().ok_or(STATUS_NOT_FOUND)?
            } else {
                st.opened.push(key);
                Vec::new()
            }
        }
        METHOD_NOTIF_DISMISS => {
            let mut cur = b;
            let key = take_string(&mut cur).ok_or(STATUS_BAD_REQUEST)?;
            let mut st = lock(&shared.state);
            let Some(pos) = st.notifications.iter().position(|n| n.key == key) else {
                return Err(STATUS_NOT_FOUND);
            };
            let gone = st.notifications.remove(pos);
            st.dismissed.push(key);
            if let Ok(p) = NotificationPushEvent::Removed(gone.reference()).to_push() {
                pushes.push(p);
            }
            Vec::new()
        }
        METHOD_CLIP_SET_TEXT => {
            let text = decode_clip_text(b).map_err(bad)?;
            lock(&shared.state).clipboard = text;
            Vec::new()
        }
        METHOD_CLIP_GET_TEXT => encode_clip_text(&lock(&shared.state).clipboard).map_err(bad)?,
        METHOD_TELEMETRY_GET => {
            let st = lock(&shared.state);
            TelemetrySnapshot {
                battery: st.battery.unwrap_or_else(|| battery(50, false)),
                media: st.media.clone(),
                call: CallState {
                    supported: true,
                    permission_granted: false,
                    enabled: false,
                    can_control: false,
                    phase: CallPhase::Idle,
                    is_incoming: false,
                    since_ms: 0,
                },
                is_ringing_phone: st.is_ringing,
            }
            .encode()
            .map_err(bad)?
        }
        METHOD_CALL_CONTROLS => lock(&shared.state).call_controls.as_ref().ok_or(STATUS_NOT_FOUND)?.encode(),
        METHOD_CONTACTS_FIND => {
            let q = ContactsQuery::decode(b).map_err(bad)?;
            let typed = q.text.to_lowercase();
            let mut found = lock(&shared.state).contacts.clone().ok_or(STATUS_NOT_FOUND)?;
            found.people.retain(|c| if typed.is_empty() { c.is_favourite } else { c.name.to_lowercase().contains(&typed) || c.number.contains(&typed) });
            found.people.truncate(q.limit.into());
            found.encode().map_err(bad)?
        }
        METHOD_CALL_COMMAND => {
            let command = CallCommand::decode(b).map_err(bad)?;
            let mut st = lock(&shared.state);
            let c = st.call_controls.as_mut().ok_or(STATUS_CONFLICT)?;
            match command {
                CallCommand::Mute(on) if c.can_mute => c.is_muted = on,
                CallCommand::Hold(on) if c.can_hold => c.is_on_hold = on,
                CallCommand::Key(_) if c.can_keypad => {}
                CallCommand::Route(to) if c.can_route && c.routes.contains(&to) => c.route = Some(to),
                _ => return Err(STATUS_CONFLICT),
            }
            pushes.extend(TelemetryPush::CallControls(c.clone()).to_push());
            st.call_commands.push(command);
            Vec::new()
        }
        METHOD_HANDOFF_SET_SCREENSHOT_WATCH => {
            lock(&shared.state).tells_pictures = decode_screenshot_watch(b).map_err(bad)?;
            Vec::new()
        }
        METHOD_RING_START | METHOD_RING_STOP => {
            let is_ringing = req.method == METHOD_RING_START;
            lock(&shared.state).is_ringing = is_ringing;
            pushes.extend(TelemetryPush::Ring { is_ringing }.to_push());
            Vec::new()
        }
        METHOD_MEDIA_CONTROL => {
            let action = MediaAction::from_code(*b.first().ok_or(STATUS_BAD_REQUEST)?).map_err(bad)?;
            let mut st = lock(&shared.state);
            if matches!(action, MediaAction::Play | MediaAction::Pause) {
                st.media.is_playing = action == MediaAction::Play;
                if let Some(p) = &mut st.player {
                    p.is_advancing = action == MediaAction::Play;
                }
            }
            pushes.extend(st.player_pushes());
            Vec::new()
        }
        METHOD_PLAYER_GET => lock(&shared.state).player.as_ref().ok_or(STATUS_NOT_FOUND)?.encode().map_err(bad)?,
        METHOD_PLAYER_COMMAND => {
            let command = PlayerCommand::decode(b).map_err(bad)?;
            let mut st = lock(&shared.state);
            let p = st.player.as_mut().ok_or(STATUS_NOT_FOUND)?;
            match command.action {
                PlayerAction::Seek { position_ms } => p.position_ms = position_ms,
                PlayerAction::Rate(r) => p.rating = r,
                PlayerAction::Speed { milli } => p.speed_milli = milli,
                PlayerAction::Volume(v) => p.volume = v,
                PlayerAction::Button { .. } => {}
            }
            pushes.extend(st.player_pushes());
            Vec::new()
        }
        METHOD_APPS_LIST => {
            encode_app_list(lock(&shared.state).apps.as_deref().ok_or(STATUS_NOT_FOUND)?).map_err(bad)?
        }
        METHOD_SYS_LAN => lock(&shared.state).lan.as_ref().ok_or(STATUS_NOT_FOUND)?.encode().map_err(bad)?,
        METHOD_VFS_LIST => {
            let r = ListRequest::decode(b).map_err(bad)?;
            mem.list(&r.path, r.offset, r.limit).await.map_err(e)?.encode().map_err(bad)?
        }
        METHOD_VFS_STAT => mem.stat(&decode_path_request(b).map_err(bad)?).await.map_err(e)?.encode().map_err(bad)?,
        METHOD_VFS_READ => {
            let delay = lock(&shared.state).read_delay;
            tokio::time::sleep(delay).await;
            let r = ReadRequest::decode(b).map_err(bad)?;
            mem.read(&r.path, r.offset, r.length).await.map_err(e)?.encode().map_err(bad)?
        }
        METHOD_VFS_WRITE_OPEN => {
            let r = WriteOpenRequest::decode(b).map_err(bad)?;
            encode_write_id(mem.write_open(&r.path, r.expected_size, r.overwrite.into()).await.map_err(e)?)
        }
        METHOD_VFS_WRITE_CHUNK => {
            let r = WriteChunkRequest::decode(b).map_err(bad)?;
            mem.write_chunk(r.write_id, r.offset, &r.data).await.map_err(e)?;
            Vec::new()
        }
        METHOD_VFS_WRITE_COMMIT => mem.write_commit(decode_write_id(b).map_err(bad)?).await.map_err(e)?.encode().map_err(bad)?,
        METHOD_VFS_WRITE_ABORT => {
            mem.write_abort(decode_write_id(b).map_err(bad)?).await.map_err(e)?;
            Vec::new()
        }
        METHOD_VFS_MKDIR => {
            mem.mkdir(&decode_path_request(b).map_err(bad)?).await.map_err(e)?;
            Vec::new()
        }
        METHOD_VFS_RENAME => {
            let r = RenameRequest::decode(b).map_err(bad)?;
            mem.rename(&r.from, &r.to, r.overwrite.into()).await.map_err(e)?;
            Vec::new()
        }
        METHOD_VFS_DELETE => {
            let r = DeleteRequest::decode(b).map_err(bad)?;
            mem.delete(&r.path, r.recursive.into()).await.map_err(e)?;
            Vec::new()
        }
        METHOD_VFS_STORAGE_SUMMARY => mem.storage_summary().await.map_err(e)?.encode(),
        // theme.get, sys.lan, media.*, ... : an older companion that doesn't know the call.
        _ => return Err(STATUS_NOT_FOUND),
    })
}

// --- Test-side helpers --------------------------------------------------------------------

/// Collects listener callbacks (delivered on the client's runtime threads) for a test thread
/// to wait on. Never prints what it holds.
pub struct Recorder<T> {
    items: Mutex<Vec<T>>,
    cv: Condvar,
}

impl<T: Clone> Default for Recorder<T> {
    fn default() -> Self {
        Self { items: Mutex::new(Vec::new()), cv: Condvar::new() }
    }
}

impl<T: Clone> Recorder<T> {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn push(&self, v: T) {
        lock(&self.items).push(v);
        self.cv.notify_all();
    }

    pub fn snapshot(&self) -> Vec<T> {
        lock(&self.items).clone()
    }

    pub fn len(&self) -> usize {
        lock(&self.items).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Waits until some item at index `>= from` matches; returns its index and a copy.
    pub fn wait_from(&self, from: usize, timeout: Duration, pred: impl Fn(&T) -> bool) -> Option<(usize, T)> {
        let deadline = Instant::now() + timeout;
        let mut g = lock(&self.items);
        loop {
            if let Some((i, v)) = g.iter().enumerate().skip(from).find(|(_, v)| pred(v)) {
                return Some((i, v.clone()));
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            g = match self.cv.wait_timeout(g, left) {
                Ok((g, _)) => g,
                Err(e) => e.into_inner().0,
            };
        }
    }

    pub fn wait_for(&self, timeout: Duration, pred: impl Fn(&T) -> bool) -> Option<T> {
        self.wait_from(0, timeout, pred).map(|(_, v)| v)
    }
}

impl conduit_ffi::SessionListener for Recorder<conduit_ffi::SessionSnapshot> {
    fn on_session(&self, snapshot: conduit_ffi::SessionSnapshot) {
        self.push(snapshot);
    }
}

impl conduit_ffi::NotificationListener for Recorder<conduit_ffi::NotificationEvent> {
    fn on_event(&self, event: conduit_ffi::NotificationEvent) {
        self.push(event);
    }
}

impl conduit_ffi::TelemetryListener for Recorder<conduit_ffi::TelemetryUpdate> {
    fn on_update(&self, update: conduit_ffi::TelemetryUpdate) {
        self.push(update);
    }
}

/// A short-lived runtime for awaiting the client's async calls from a plain `#[test]`.
pub fn block_on<F: std::future::Future>(f: F) -> F::Output {
    match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt.block_on(f),
        Err(e) => panic!("test runtime: {e}"),
    }
}

/// [`block_on`] with a deadline, so a hung RPC fails the test instead of hanging it.
pub fn block_on_timeout<F: std::future::Future>(secs: u64, f: F) -> Option<F::Output> {
    block_on(async move { tokio::time::timeout(Duration::from_secs(secs), f).await.ok() })
}

/// A client for `phone` with no adb (the forward is "assumed", i.e. the mock's loopback port).
pub fn client_for(phone: &MockPhone) -> Arc<conduit_ffi::ConduitClient> {
    client_with_secret(phone, SECRET.to_vec())
}

pub fn client_with_secret(phone: &MockPhone, secret: Vec<u8>) -> Arc<conduit_ffi::ConduitClient> {
    match conduit_ffi::ConduitClient::new(secret, phone.port(), None, None) {
        Ok(c) => c,
        Err(e) => panic!("client: {e:?}"),
    }
}

/// Connects `client` and waits until it is `Active` with the phone's `sys.hello` known.
pub fn connect_active(client: &conduit_ffi::ConduitClient) -> Option<conduit_ffi::SessionSnapshot> {
    let rec = Recorder::<conduit_ffi::SessionSnapshot>::new();
    let sub = client.subscribe_session(rec.clone());
    client.connect();
    let got = rec.wait_for(Duration::from_secs(10), |s| s.state == conduit_ffi::ConnState::Active && s.peer.is_some());
    sub.cancel();
    got
}

/// A unique private scratch folder under the system temp dir (removed by [`ScratchDir`]'s drop).
pub struct ScratchDir(pub std::path::PathBuf);

impl ScratchDir {
    pub fn new(tag: &str) -> std::io::Result<Self> {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "conduit-e2e-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&p)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(p))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
