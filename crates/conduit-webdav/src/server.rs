//! Loopback-only accept loop. Each connection serves keep-alive requests sequentially.

use crate::dav::{handle, Ctx};
use crate::http::read_head;
use crate::junk::{MetaStore, DEFAULT_CAP};
use crate::locks::LockTable;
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

pub struct WebDavServer {
    port: u16,
    task: JoinHandle<()>,
}

impl WebDavServer {
    /// Binds `127.0.0.1:0` and serves `vfs` on `runtime`. Synchronous so it can be called from FFI.
    pub fn start(vfs: Arc<dyn VfsBackend>, runtime: &Handle) -> io::Result<Self> {
        Self::start_with_meta_cap(vfs, runtime, DEFAULT_CAP)
    }

    pub fn start_with_meta_cap(vfs: Arc<dyn VfsBackend>, runtime: &Handle, meta_cap: usize) -> io::Result<Self> {
        let std_listener = std::net::TcpListener::bind(SocketAddr::new(BIND_ADDR, 0))?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let listener = {
            let _guard = runtime.enter();
            TcpListener::from_std(std_listener)?
        };
        let ctx = Arc::new(Ctx { vfs, meta: MetaStore::new(meta_cap), locks: LockTable::default() });
        let task = runtime.spawn(accept_loop(listener, ctx));
        Ok(Self { port, task })
    }

    pub fn port(&self) -> u16 {
        self.port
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
    let mut r = BufReader::with_capacity(64 * 1024, rd);
    let mut w = BufWriter::with_capacity(64 * 1024, wr);
    loop {
        let req = match tokio::time::timeout(IDLE_TIMEOUT, read_head(&mut r)).await {
            Err(_) | Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                let _ = w.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                let _ = w.flush().await;
                break;
            }
            Ok(Ok(Some(req))) => req,
        };
        if !handle(ctx, &req, &mut r, &mut w).await? {
            break;
        }
    }
    let _ = w.shutdown().await;
    Ok(())
}
