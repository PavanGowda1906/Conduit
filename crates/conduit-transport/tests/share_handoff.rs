//! Share handoff RPCs and push feed against an in-process mock companion on 127.0.0.1.

use conduit_protocol::share::{
    decode_open_file, decode_open_url, decode_release_shared, METHOD_HANDOFF_OPEN_FILE, METHOD_HANDOFF_OPEN_URL,
    METHOD_HANDOFF_READ_SHARED, METHOD_HANDOFF_RELEASE_SHARED,
};
use conduit_protocol::{
    new_nonce, Frame, FrameKind, Header, HelloInfo, ReadSharedRequest, RpcRequest, RpcResponse, ServerHandshake,
    SessionCipher, ShareContent, ShareEvent, SharedFile, HEADER_LEN,
};
use conduit_transport::{NoopHooks, ShareFeed, ShareUpdate, TransportConfig, TransportError, TransportHandle};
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

const FILE: &[u8] = b"0123456789abcdefghij";

fn event() -> ShareEvent {
    ShareEvent {
        share_id: 77,
        content: ShareContent::Files(vec![SharedFile {
            name: "a.txt".into(),
            mime: "text/plain".into(),
            size_bytes: FILE.len() as u64,
        }]),
    }
}

#[derive(Default)]
struct Seen {
    urls: Vec<String>,
    files: Vec<String>,
    released: Vec<u64>,
}

async fn mock(listener: TcpListener, seen: Arc<Mutex<Seen>>) {
    let Ok((mut s, _)) = listener.accept().await else { return };
    let Some(mut cipher) = handshake(&mut s).await else { return };
    // Phone-initiated share arrives as soon as the tunnel is up.
    let push = event().to_push().expect("push").to_frame().expect("frame");
    write_encrypted(&mut s, &mut cipher, &push).await;
    loop {
        let Some(f) = read_encrypted(&mut s, &mut cipher).await else { return };
        match f.kind {
            FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await,
            FrameKind::RpcRequest => {
                let Ok(req) = RpcRequest::from_frame(&f) else { return };
                let (status, body) = match req.method.as_str() {
                    "sys.hello" => (200, HelloInfo {
                        protocol_version: conduit_protocol::PROTOCOL_VERSION,
                        sdk_int: 35,
                        app_version: "t".into(),
                        device_model: "mock".into(), features: None,
                    }.encode().expect("hello")),
                    METHOD_HANDOFF_OPEN_URL => {
                        seen.lock().expect("lock").urls.push(decode_open_url(&req.body).expect("url"));
                        (200, Vec::new())
                    }
                    METHOD_HANDOFF_OPEN_FILE => {
                        seen.lock().expect("lock").files.push(decode_open_file(&req.body).expect("file"));
                        (200, Vec::new())
                    }
                    METHOD_HANDOFF_READ_SHARED => {
                        let r = ReadSharedRequest::decode(&req.body).expect("read");
                        if r.share_id != 77 || r.index != 0 {
                            (404, Vec::new())
                        } else {
                            let start = usize::try_from(r.offset).unwrap_or(usize::MAX).min(FILE.len());
                            let end = (start + r.length as usize).min(FILE.len());
                            (200, FILE[start..end].to_vec())
                        }
                    }
                    METHOD_HANDOFF_RELEASE_SHARED => {
                        seen.lock().expect("lock").released.push(decode_release_shared(&req.body).expect("id"));
                        (200, Vec::new())
                    }
                    _ => (404, Vec::new()),
                };
                write_encrypted(&mut s, &mut cipher, &RpcResponse { id: req.id, status, body }.to_frame()).await;
            }
            _ => {}
        }
    }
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
async fn share_feed_pull_and_open_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    tokio::spawn(mock(listener, Arc::clone(&seen)));

    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(ShareFeed::run(handle.clone(), move |u| {
        let _ = tx.send(u);
    }));
    handle.connect();
    wait_active(&handle).await;

    let update = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("update").expect("open");
    assert_eq!(update, ShareUpdate::Share(event()));

    // Chunked pull: two reads, then an empty read at EOF.
    let a = handle.handoff_read_shared(77, 0, 0, 12).await.expect("read a");
    let b = handle.handoff_read_shared(77, 0, 12, 12).await.expect("read b");
    let eof = handle.handoff_read_shared(77, 0, 20, 12).await.expect("eof");
    assert_eq!([a, b].concat(), FILE);
    assert!(eof.is_empty());
    assert!(matches!(handle.handoff_read_shared(78, 0, 0, 1).await, Err(TransportError::Remote(404))));
    handle.handoff_release_shared(77).await.expect("release");

    handle.handoff_open_url("https://example.com/x").await.expect("open url");
    handle.handoff_open_file("/Download/Conduit/a.pdf").await.expect("open file");
    // Disallowed inputs never reach the wire.
    assert!(handle.handoff_open_url("javascript:alert(1)").await.is_err());
    assert!(handle.handoff_open_url("file:///etc/passwd").await.is_err());
    assert!(handle.handoff_open_file("/Download/Conduit/../../x").await.is_err());
    assert!(handle.handoff_read_shared(77, 0, 0, 0).await.is_err());

    let seen = seen.lock().expect("lock");
    assert_eq!(seen.urls, vec!["https://example.com/x".to_owned()]);
    assert_eq!(seen.files, vec!["/Download/Conduit/a.pdf".to_owned()]);
    assert_eq!(seen.released, vec![77]);
    drop(seen);
    handle.disconnect();
}
