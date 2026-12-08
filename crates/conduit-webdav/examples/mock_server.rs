//! Serves an in-memory mock phone over loopback WebDAV for manual / scripted mount checks.
//!
//! Usage: `mock_server [volume name]`. Prints the port, the Basic-auth token and the mount path
//! on stdout (a pipe to the caller; never argv or a log), then serves until stdin closes.
//!
//! `CONDUIT_MOCK_TUNNEL=1` runs the same stack as the app: a mock Android companion speaking the
//! binary protocol on 127.0.0.1, `TransportHandle` -> `TunnelVfsBackend` -> `CachingVfs` ->
//! `WebDavServer`. `CONDUIT_MOCK_LATENCY_MS=<n>` delays every companion RPC, and
//! `CONDUIT_MOCK_TRACE=1` logs each RPC method and duration to stderr.

use conduit_protocol::rpc::STATUS_OK;
use conduit_protocol::vfs::*;
use conduit_protocol::{new_nonce, Frame, FrameKind, HelloInfo, Header, RpcRequest, RpcResponse, ServerHandshake, SessionCipher, HEADER_LEN};
use conduit_transport::{NoopHooks, TransportConfig, TransportHandle};
use conduit_vfs::memory::MemoryVfs;
use conduit_vfs::{CachingVfs, TunnelVfsBackend, VfsBackend, VfsError};
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SECRET: &[u8] = b"mock-companion-secret-0123456789";

fn env_flag(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

async fn read_frame(s: &mut TcpStream) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    Some(Frame { flags: h.flags, kind: h.kind, stream_id: h.stream_id, payload })
}

async fn write_frame(s: &mut TcpStream, f: &Frame) -> Option<()> {
    s.write_all(&f.encode().ok()?).await.ok()
}

async fn read_encrypted(s: &mut TcpStream, cipher: &mut SessionCipher) -> Option<Frame> {
    let mut head = [0u8; HEADER_LEN];
    s.read_exact(&mut head).await.ok()?;
    let h = Header::parse(&head).ok()?;
    let mut payload = vec![0u8; h.payload_len as usize];
    s.read_exact(&mut payload).await.ok()?;
    cipher.decrypt_frame(&head, &payload).ok()
}

async fn write_encrypted(s: &mut TcpStream, cipher: &mut SessionCipher, f: &Frame) -> Option<()> {
    s.write_all(&cipher.encrypt_frame(f).ok()?).await.ok()
}

fn status_of(e: &VfsError) -> u16 {
    use conduit_protocol::rpc::*;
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

/// Answers one RPC the way the Android `CompanionSession` does.
async fn answer(mem: &MemoryVfs, req: &RpcRequest) -> Result<Vec<u8>, u16> {
    let bad = |_| conduit_protocol::rpc::STATUS_BAD_REQUEST;
    let e = |e: VfsError| status_of(&e);
    let b = &req.body;
    Ok(match req.method.as_str() {
        "sys.hello" => HelloInfo { protocol_version: conduit_protocol::PROTOCOL_VERSION, sdk_int: 35, app_version: "mock".into(), device_model: "V2437".into(), features: None }
            .encode()
            .map_err(bad)?,
        METHOD_VFS_LIST => {
            let r = ListRequest::decode(b).map_err(bad)?;
            mem.list(&r.path, r.offset, r.limit).await.map_err(e)?.encode().map_err(bad)?
        }
        METHOD_VFS_STAT => mem.stat(&decode_path_request(b).map_err(bad)?).await.map_err(e)?.encode().map_err(bad)?,
        METHOD_VFS_READ => {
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
        _ => return Err(conduit_protocol::rpc::STATUS_NOT_FOUND),
    })
}

/// One companion session: handshake, then PING/PONG and RPCs answered strictly in order.
async fn companion_session(mut s: TcpStream, mem: Arc<MemoryVfs>, latency: Duration, trace: bool) -> Option<()> {
    let mut hs = ServerHandshake::new(SECRET, new_nonce().ok()?).ok()?;
    let hello = read_frame(&mut s).await?;
    write_frame(&mut s, &hs.on_hello(&hello).ok()?).await?;
    let proof = read_frame(&mut s).await?;
    let (ok, mut cipher) = hs.on_proof(&proof).ok()?;
    write_frame(&mut s, &ok).await?;
    loop {
        let f = read_encrypted(&mut s, &mut cipher).await?;
        match f.kind {
            FrameKind::Ping => write_encrypted(&mut s, &mut cipher, &Frame::pong(f.stream_id)).await?,
            FrameKind::RpcRequest => {
                let req = RpcRequest::from_frame(&f).ok()?;
                let started = Instant::now();
                if !latency.is_zero() {
                    tokio::time::sleep(latency).await;
                }
                let (status, body) = match answer(&mem, &req).await {
                    Ok(b) => (STATUS_OK, b),
                    Err(s) => (s, Vec::new()),
                };
                if trace {
                    eprintln!("rpc {} -> {status} in {:?}", req.method, started.elapsed());
                }
                write_encrypted(&mut s, &mut cipher, &RpcResponse { id: req.id, status, body }.to_frame()).await?;
            }
            _ => {}
        }
    }
}

async fn tunnel_backend(mem: Arc<MemoryVfs>) -> Result<Arc<dyn VfsBackend>, Box<dyn std::error::Error>> {
    let latency = Duration::from_millis(std::env::var("CONDUIT_MOCK_LATENCY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
    let trace = env_flag("CONDUIT_MOCK_TRACE");
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            tokio::spawn(companion_session(s, Arc::clone(&mem), latency, trace));
        }
    });
    let handle = TransportHandle::spawn(TransportConfig::new(port, SECRET.to_vec()), Arc::new(NoopHooks));
    handle.connect();
    let mut state = handle.subscribe_session();
    tokio::time::timeout(Duration::from_secs(5), state.wait_for(|s| s.state == conduit_transport::ConnectionState::Active)).await??;
    let tunnel: Arc<dyn VfsBackend> = Arc::new(TunnelVfsBackend::new(handle));
    Ok(Arc::new(CachingVfs::new(tunnel)))
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mem = Arc::new(MemoryVfs::new());
    mem.put_file("/DCIM/Camera/hello.txt", b"hello from phone\n")?;
    mem.put_file("/Download/big.bin", &vec![7u8; 3_000_000])?;
    let rt = tokio::runtime::Handle::current();
    let vfs: Arc<dyn VfsBackend> = if env_flag("CONDUIT_MOCK_TUNNEL") { tunnel_backend(mem).await? } else { mem };
    let server = match std::env::args().nth(1) {
        Some(name) => conduit_webdav::WebDavServer::start_named(vfs, &rt, &name)?,
        None => conduit_webdav::WebDavServer::start(vfs, &rt)?,
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", server.port())?;
    writeln!(out, "{}", server.auth_token())?;
    writeln!(out, "{}", server.mount_path())?;
    out.flush()?;
    drop(out);
    tokio::task::spawn_blocking(|| for _ in std::io::stdin().lock().lines() {}).await?;
    Ok(())
}
