//! Loopback-only accept loop. Each connection serves keep-alive requests sequentially.

use crate::auth::Credentials;
use crate::dav::{handle, Ctx};
use crate::http::read_head;
use crate::junk::{MetaStore, DEFAULT_CAP};
use crate::locks::LockTable;
use crate::stall::Stall;
use crate::BIND_ADDR;
use conduit_vfs::VfsBackend;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader, BufWriter};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;
use tokio::task::{JoinHandle, JoinSet};

const MAX_CONNECTIONS: usize = 64;
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// F-45: a connection that has not presented the credentials gets a short leash, so idle
/// unauthenticated sockets cannot hold every slot.
const UNAUTHENTICATED_TIMEOUT: Duration = Duration::from_secs(10);
/// F-45: longest wait for body bytes to move in either direction once authenticated.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// `Debug` is intentionally not derived: the server holds the mount password.
pub struct WebDavServer {
    port: u16,
    creds: Credentials,
    volume_name: String,
    task: JoinHandle<()>,
}

impl WebDavServer {
    /// Binds `127.0.0.1:0` and serves `vfs` on `runtime` behind HTTP Basic auth (user
    /// [`crate::USERNAME`], password [`Self::auth_token`], fresh per start). Synchronous so it can
    /// be called from FFI.
    pub fn start(vfs: Arc<dyn VfsBackend>, runtime: &Handle) -> io::Result<Self> {
        Self::start_with_options(vfs, runtime, None, DEFAULT_CAP)
    }

    /// Serves the phone root under `/<volume name>/` so macOS shows that name for the volume.
    /// The name is sanitized (see [`sanitize_volume_name`]).
    pub fn start_named(vfs: Arc<dyn VfsBackend>, runtime: &Handle, volume_name: &str) -> io::Result<Self> {
        Self::start_with_options(vfs, runtime, Some(volume_name), DEFAULT_CAP)
    }

    pub fn start_with_meta_cap(vfs: Arc<dyn VfsBackend>, runtime: &Handle, meta_cap: usize) -> io::Result<Self> {
        Self::start_with_options(vfs, runtime, None, meta_cap)
    }

    fn start_with_options(vfs: Arc<dyn VfsBackend>, runtime: &Handle, name: Option<&str>, meta_cap: usize) -> io::Result<Self> {
        let std_listener = std::net::TcpListener::bind(SocketAddr::new(BIND_ADDR, 0))?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let listener = {
            let _guard = runtime.enter();
            TcpListener::from_std(std_listener)?
        };
        let creds = Credentials::generate()?;
        let volume_name = name.map(sanitize_volume_name).unwrap_or_default();
        let prefix = if volume_name.is_empty() { String::new() } else { format!("/{volume_name}") };
        let ctx = Arc::new(Ctx { vfs, creds: creds.clone(), prefix, meta: MetaStore::new(meta_cap), locks: LockTable::default() });
        let task = runtime.spawn(accept_loop(listener, ctx));
        Ok(Self { port, creds, volume_name, task })
    }

    /// Sanitized volume name (empty when serving at `/`).
    pub fn volume_name(&self) -> &str {
        &self.volume_name
    }

    /// Percent-encoded path to mount, with trailing slash: `/Pixel%208%20Pro/` or `/`.
    pub fn mount_path(&self) -> String {
        if self.volume_name.is_empty() {
            "/".into()
        } else {
            format!("{}/", crate::encode::encode_href(&format!("/{}", self.volume_name)))
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Basic-auth password for this server instance. Never log it.
    pub fn auth_token(&self) -> &str {
        self.creds.token()
    }

    /// Stops accepting and drops every open connection (same as dropping the server).
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for WebDavServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// ASCII letters, digits, space, `-` and `_` only (others become `_`), trimmed, at most 40 chars;
/// `Phone` when nothing usable is left.
pub fn sanitize_volume_name(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' })
        .collect();
    let trimmed: String = mapped.trim_matches(|c: char| matches!(c, ' ' | '_' | '-')).chars().take(40).collect();
    let trimmed = trimmed.trim_end().to_owned();
    if trimmed.is_empty() { "Phone".into() } else { trimmed }
}

#[cfg(test)]
mod tests {
    use super::sanitize_volume_name as s;

    #[test]
    fn sanitizes_volume_names() {
        assert_eq!(s("Pixel 8 Pro"), "Pixel 8 Pro");
        assert_eq!(s("SM-S918B/DS"), "SM-S918B_DS");
        assert_eq!(s("../.."), "Phone");
        assert_eq!(s("  vivo V2401 "), "vivo V2401");
        assert_eq!(s("Ünïcødé"), "n_c_d");
        assert_eq!(s(""), "Phone");
        assert_eq!(s(&"x".repeat(100)).len(), 40);
    }
}

async fn accept_loop(listener: TcpListener, ctx: Arc<Ctx>) {
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // Dropping the set (when this task is aborted) aborts every connection task.
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else { continue };
                if !peer.ip().is_loopback() {
                    continue;
                }
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else { continue };
                let ctx = Arc::clone(&ctx);
                conns.spawn(async move {
                    let _permit = permit;
                    let _ = serve(stream, &ctx).await;
                });
            }
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
}

async fn serve(stream: TcpStream, ctx: &Ctx) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (rd, wr) = stream.into_split();
    let mut r = Stall::new(BufReader::with_capacity(64 * 1024, rd), UNAUTHENTICATED_TIMEOUT);
    let mut w = Stall::new(BufWriter::with_capacity(64 * 1024, wr), UNAUTHENTICATED_TIMEOUT);
    let mut authenticated = false;
    loop {
        let idle = if authenticated { IDLE_TIMEOUT } else { UNAUTHENTICATED_TIMEOUT };
        // Between requests only the idle deadline applies; the stall limit covers the head too.
        r.set_limit(idle);
        let req = match tokio::time::timeout(idle, read_head(&mut r)).await {
            Err(_) | Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                let _ = w.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                let _ = w.flush().await;
                break;
            }
            Ok(Ok(Some(req))) => req,
        };
        if !authenticated && ctx.creds.verify(req.header("authorization")) {
            authenticated = true;
        }
        let stall = if authenticated { STALL_TIMEOUT } else { UNAUTHENTICATED_TIMEOUT };
        r.set_limit(stall);
        w.set_limit(stall);
        if !handle(ctx, &req, &mut r, &mut w).await? {
            break;
        }
    }
    let _ = w.shutdown().await;
    Ok(())
}
