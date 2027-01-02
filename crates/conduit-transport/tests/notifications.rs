//! Notification feed end-to-end against an in-process mock companion on 127.0.0.1.

use conduit_protocol::notif::{METHOD_NOTIF_LIST, METHOD_NOTIF_OPEN, METHOD_NOTIF_PICTURE, METHOD_NOTIF_REPLY, METHOD_SYS_PERMISSIONS};
use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, NotificationPushEvent, NotificationRecord,
    NotificationSnapshot, PermissionsState, RpcRequest, RpcResponse, ServerHandshake, SessionCipher,
    HEADER_LEN,
};
use conduit_transport::notifications::{run_feed, FeedEvent, NotificationTracker, StaleReason};
use conduit_transport::{NoopHooks, TransportConfig, TransportError, TransportHandle};
use std::sync::Arc;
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

fn rec(id: i32, text: &str) -> NotificationRecord {
    NotificationRecord {
        key: format!("0|com.example.chat|{id}|null|10001"),
        package: "com.example.chat".into(),
        app_label: "Chat".into(),
        id,
        tag: None,
        post_time_ms: i64::from(id),
        is_ongoing: false,
        is_sensitive: false,
        is_media: false,
        is_silent: false,
        is_alerting: false,
        is_call: false,
        live: None,
        title: "Ana".into(),
        text: text.into(),
        actions: vec![],
    }
}

struct Script {
    snapshot: NotificationSnapshot,
    after_list: Vec<NotificationPushEvent>,
    /// The first `list_failures` `notif.list` calls of this session answer 500.
    list_failures: usize,
}

/// Serves one scripted session per accepted connection. A session closes when `close` fires.
async fn mock(listener: TcpListener, scripts: Vec<Script>, mut close: mpsc::UnboundedReceiver<()>) {
    for script in scripts {
        let Ok((mut s, _)) = listener.accept().await else { return };
        let Some(mut cipher) = handshake(&mut s).await else { return };
        let mut lists = 0usize;
        loop {
            tokio::select! {
                _ = close.recv() => break,
                f = read_encrypted(&mut s, &mut cipher) => {
                    let Some(f) = f else { break };
                    match f.kind {
                        FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
                        FrameKind::RpcRequest => {
                            let Ok(req) = RpcRequest::from_frame(&f) else { return };
                            let failing = req.method == METHOD_NOTIF_LIST && lists < script.list_failures;
                            if req.method == METHOD_NOTIF_LIST {
                                lists += 1;
                            }
                            let (status, body) = match req.method.as_str() {
                                METHOD_NOTIF_LIST if failing => (500, vec![]),
                                "sys.hello" => (200, HelloInfo {
                                    protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 35,
                                    app_version: "t".into(), device_model: "mock".into(), features: None,
                                }.encode().expect("hello")),
                                METHOD_NOTIF_LIST => (200, script.snapshot.encode().expect("snap")),
                                METHOD_SYS_PERMISSIONS => (200, PermissionsState {
                                    notification_listener_granted: true,
                                    notification_listener_bound: true,
                                    post_notifications_granted: false,
                                    all_files_access: false,
                                }.encode()),
                                METHOD_NOTIF_REPLY => (404, vec![]),
                                METHOD_NOTIF_OPEN => (200, vec![]),
                                METHOD_NOTIF_PICTURE => (200, b"\x89PNG\r\n\x1a\nsmall".to_vec()),
                                _ => (404, vec![]),
                            };
                            let reply = RpcResponse { id: req.id, status, body }.to_frame();
                            write_encrypted(&mut s, &mut cipher, &reply).await;
                            if req.method == METHOD_NOTIF_LIST && !failing {
                                for ev in &script.after_list {
                                    let push = ev.to_push().expect("push").to_frame().expect("frame");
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

async fn next(rx: &mut mpsc::UnboundedReceiver<FeedEvent>) -> FeedEvent {
    tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("feed event").expect("open")
}

#[tokio::test]
async fn feed_primes_toasts_live_events_and_resyncs_silently() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let a = rec(1, "hello");
    let a_new = rec(1, "second message");
    let b = rec(2, "new chat");
    let c = rec(3, "arrived while disconnected");
    let d = rec(4, "fresh");
    let scripts = vec![
        Script {
            snapshot: NotificationSnapshot { listener_bound: true, records: vec![a.clone()] },
            after_list: vec![
                NotificationPushEvent::Added(b.clone()),
                NotificationPushEvent::Updated(a.clone()),
                NotificationPushEvent::Updated(a_new.clone()),
                NotificationPushEvent::Removed(b.reference()),
            ],
            list_failures: 0,
        },
        Script {
            snapshot: NotificationSnapshot { listener_bound: true, records: vec![a_new.clone(), c.clone()] },
            after_list: vec![
                NotificationPushEvent::Updated(c.clone()),
                NotificationPushEvent::Added(d.clone()),
            ],
            list_failures: 0,
        },
    ];
    let (close_tx, close_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, scripts, close_rx));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(run_feed(handle.clone(), NotificationTracker::default(), move |e| {
        let _ = tx.send(e);
    }));
    handle.connect();

    assert_eq!(next(&mut rx).await, FeedEvent::Synced(NotificationSnapshot { listener_bound: true, records: vec![a.clone()] }));
    assert_eq!(next(&mut rx).await, FeedEvent::Toast(b.clone()));
    assert_eq!(next(&mut rx).await, FeedEvent::Changed(a.clone()));
    assert_eq!(next(&mut rx).await, FeedEvent::Toast(a_new.clone()));
    assert_eq!(next(&mut rx).await, FeedEvent::Removed(b.reference()));

    assert_eq!(handle.sys_permissions().await.expect("perms").notification_listener_bound, true);
    assert_eq!(handle.notif_reply(&a.key, "hi").await, Err(TransportError::Remote(404)));
    assert_eq!(handle.notif_open(&a.key).await, Ok(()));
    assert!(handle.notif_picture(&a.key).await.expect("picture").ends_with(b"small"));

    // Drop the session: the Mac hears once that its list is no longer live, then the tunnel
    // reconnects and the second snapshot must not alert.
    close_tx.send(()).expect("close");
    assert_eq!(next(&mut rx).await, FeedEvent::Stale(StaleReason::Disconnected));
    match next(&mut rx).await {
        FeedEvent::Synced(s) => assert_eq!(s.records, vec![a_new, c.clone()]),
        other => panic!("expected silent re-sync, got {other:?}"),
    }
    assert_eq!(next(&mut rx).await, FeedEvent::Changed(c));
    assert_eq!(next(&mut rx).await, FeedEvent::Toast(d));
    handle.disconnect();
}

#[tokio::test]
async fn failed_resync_is_reported_once_and_retried_until_it_primes() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let a = rec(1, "old");
    let b = rec(2, "after the retry");
    let scripts = vec![Script {
        snapshot: NotificationSnapshot { listener_bound: true, records: vec![a.clone()] },
        after_list: vec![NotificationPushEvent::Added(b.clone())],
        list_failures: 2,
    }];
    let (_close_tx, close_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, scripts, close_rx));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(run_feed(handle.clone(), NotificationTracker::default(), move |e| {
        let _ = tx.send(e);
    }));
    handle.connect();

    // Two failures (retries after 0.5 s and 1 s) produce one Stale, never a Disconnected.
    assert_eq!(next(&mut rx).await, FeedEvent::Stale(StaleReason::SyncFailed));
    assert_eq!(
        next(&mut rx).await,
        FeedEvent::Synced(NotificationSnapshot { listener_bound: true, records: vec![a] })
    );
    // The retry primed the tracker, so the next push alerts.
    assert_eq!(next(&mut rx).await, FeedEvent::Toast(b));
    handle.disconnect();
}

/// R-14: a post that lands while `notif.list` is being built is in the snapshot and its `Added`
/// is queued behind it. It must alert exactly once (from the snapshot), never be absorbed.
#[tokio::test]
async fn post_racing_the_snapshot_toasts_once() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let old = rec(1, "before the session");
    let mut raced = rec(2, "posted during the list");
    // Comfortably after the session starts on the Mac clock.
    raced.post_time_ms = i64::try_from(
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_millis(),
    )
    .expect("ms")
        + 3_600_000;
    let later = rec(3, "live");
    let scripts = vec![Script {
        snapshot: NotificationSnapshot { listener_bound: true, records: vec![old.clone(), raced.clone()] },
        after_list: vec![NotificationPushEvent::Added(raced.clone()), NotificationPushEvent::Added(later.clone())],
        list_failures: 0,
    }];
    let (_close_tx, close_rx) = mpsc::unbounded_channel();
    tokio::spawn(mock(listener, scripts, close_rx));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(run_feed(handle.clone(), NotificationTracker::default(), move |e| {
        let _ = tx.send(e);
    }));
    handle.connect();

    assert_eq!(
        next(&mut rx).await,
        FeedEvent::Synced(NotificationSnapshot { listener_bound: true, records: vec![old, raced.clone()] })
    );
    assert_eq!(next(&mut rx).await, FeedEvent::Toast(raced.clone()));
    assert_eq!(next(&mut rx).await, FeedEvent::Changed(raced), "the queued Added must not toast again");
    assert_eq!(next(&mut rx).await, FeedEvent::Toast(later));
    handle.disconnect();
}
