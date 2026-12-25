//! Tells the tunnel when dialling again is worth it at once: the computer woke up, or its network
//! changed. Without this a reconnect waits out its backoff, and a session that died during sleep
//! is only noticed by its heartbeat.
//!
//! - Resume: logind's `PrepareForSleep(false)` on the system bus. Without logind (or a system
//!   bus) a jump between the monotonic and the boot clock says the same, two seconds later.
//! - Network: a `NETLINK_ROUTE` socket subscribed to IPv4 addresses, routes and links. It needs
//!   no privilege and no NetworkManager; messages are only counted, never parsed. Bursts (a
//!   DHCP lease is a dozen messages) are reported once.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;

use crate::dbus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEvent {
    /// The computer woke up.
    Resumed,
    /// An address, a route or a link changed.
    NetworkChanged,
}

/// Quiet time that ends a burst of netlink messages, and the longest a burst is waited for.
const SETTLE: Duration = Duration::from_millis(400);
const SETTLE_MAX: Duration = Duration::from_secs(2);
const CLOCK_TICK: Duration = Duration::from_secs(2);
/// Suspended time that counts as sleep (scheduling jitter is far below this).
const SLEEP_MIN: Duration = Duration::from_secs(3);

/// Starts both watchers on the current tokio runtime; they end when the receiver is dropped.
pub fn watch() -> mpsc::UnboundedReceiver<LinkEvent> {
    let (tx, rx) = mpsc::unbounded_channel();
    let sleep_tx = tx.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = sleep_tx.closed() => {}
            r = watch_logind(&sleep_tx) => {
                if let Err(e) = r {
                    log::info!("no sleep signals from logind ({e}); watching the clock instead");
                }
                watch_clock(&sleep_tx).await;
            }
        }
    });
    tokio::spawn(async move {
        let sock = match RouteSocket::open() {
            Ok(s) => s,
            Err(e) => return log::warn!("network changes can't be watched: {:?}", e.kind()),
        };
        loop {
            tokio::select! {
                _ = tx.closed() => return,
                r = sock.wait() => {
                    if let Err(e) = r {
                        return log::warn!("the network watcher stopped: {:?}", e.kind());
                    }
                }
            }
            let burst = async { while let Ok(Ok(())) = tokio::time::timeout(SETTLE, sock.wait()).await {} };
            let _ = tokio::time::timeout(SETTLE_MAX, burst).await;
            if tx.send(LinkEvent::NetworkChanged).is_err() {
                return;
            }
        }
    });
    rx
}

/// Returns only when the bus or logind is gone.
async fn watch_logind(tx: &mpsc::UnboundedSender<LinkEvent>) -> zbus::Result<()> {
    const LOGIN1: &str = "org.freedesktop.login1";
    let conn = zbus::Connection::system().await?;
    if !dbus::name_has_owner(&conn, LOGIN1).await {
        return Err(zbus::Error::Failure("logind is not running".into()));
    }
    let manager =
        dbus::proxy(&conn, LOGIN1, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await?;
    let mut signals = manager.receive_signal("PrepareForSleep").await?;
    while let Some(msg) = signals.next().await {
        // `true` before sleeping, `false` after waking.
        if matches!(msg.body().deserialize::<bool>(), Ok(false)) && tx.send(LinkEvent::Resumed).is_err() {
            return Ok(());
        }
    }
    Err(zbus::Error::Failure("the system bus closed".into()))
}

async fn watch_clock(tx: &mpsc::UnboundedSender<LinkEvent>) {
    let mut slept = suspended_time();
    loop {
        tokio::time::sleep(CLOCK_TICK).await;
        let now = suspended_time();
        if now.saturating_sub(slept) >= SLEEP_MIN && tx.send(LinkEvent::Resumed).is_err() {
            return;
        }
        slept = now;
    }
}

/// How long this computer has been suspended since boot.
fn suspended_time() -> Duration {
    let read = |id: libc::clockid_t| {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: `ts` is a valid timespec for the kernel to fill in.
        let ok = unsafe { libc::clock_gettime(id, &mut ts) } == 0;
        let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
        let nanos = u32::try_from(ts.tv_nsec).unwrap_or(0);
        if ok { Duration::new(secs, nanos) } else { Duration::ZERO }
    };
    read(libc::CLOCK_BOOTTIME).saturating_sub(read(libc::CLOCK_MONOTONIC))
}

/// A netlink socket that becomes readable when addresses, routes or links change.
struct RouteSocket(AsyncFd<OwnedFd>);

impl RouteSocket {
    fn open() -> io::Result<Self> {
        let kind = libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        // SAFETY: plain socket(2); the result is checked below.
        let fd = unsafe { libc::socket(libc::AF_NETLINK, kind, libc::NETLINK_ROUTE) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just returned by socket(2) and is owned by nobody else.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: an all-zero sockaddr_nl is valid; the family and groups are set below.
        let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        addr.nl_groups = (libc::RTMGRP_LINK | libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_IPV4_ROUTE) as u32;
        let len = std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t;
        // SAFETY: `addr` is a sockaddr_nl of `len` bytes that outlives the call.
        let r = unsafe { libc::bind(fd.as_raw_fd(), std::ptr::from_ref(&addr).cast(), len) };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the OwnedFd moves into the AsyncFd, so it stays open and keeps its number for
        // as long as it is registered.
        let fd = unsafe { AsyncFd::register(fd) }?;
        Ok(Self(fd))
    }

    /// Waits for messages and discards them.
    async fn wait(&self) -> io::Result<()> {
        loop {
            let mut ready = self.0.readable().await?;
            let mut got = false;
            loop {
                let mut buf = [0u8; 4096];
                // SAFETY: the buffer is valid for `buf.len()` bytes.
                let n = unsafe { libc::recv(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
                if n > 0 {
                    got = true;
                    continue;
                }
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    _ if n == 0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                    // The kernel dropped messages: something changed, which is all we ask.
                    Some(libc::ENOBUFS) => got = true,
                    Some(libc::EINTR) => {}
                    _ if e.kind() == io::ErrorKind::WouldBlock => break,
                    _ => return Err(e),
                }
            }
            ready.clear_ready();
            if got {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_route_socket_opens_unprivileged_and_stays_quiet() {
        let s = RouteSocket::open().expect("netlink route socket");
        // Nothing to assert about a machine's real network; opening and polling must not fail.
        if let Ok(r) = tokio::time::timeout(Duration::from_millis(50), s.wait()).await {
            r.expect("readable");
        }
    }

    #[test]
    fn suspended_time_never_runs_backwards() {
        let a = suspended_time();
        assert!(suspended_time() + Duration::from_millis(5) >= a);
    }
}
