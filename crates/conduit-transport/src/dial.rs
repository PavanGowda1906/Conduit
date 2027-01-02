//! Dialling the phone over the computer's network cable when it has one, whatever network the
//! system itself prefers.
//!
//! With Ethernet and Wi-Fi on the same router the system sends everything over its first choice
//! (usually Wi-Fi). A connection tied to the cable's interface stays on the cable, so Conduit
//! keeps running while Wi-Fi is busy, moves, or is turned into an access point.

use std::io;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpSocket, TcpStream};

/// How long the cable is tried alone. A phone on it answers within a few milliseconds.
const HEAD_START: Duration = Duration::from_millis(125);

/// The interface of the cable to use, shared by everything that dials the phone, so each new
/// connection follows the latest choice.
#[derive(Debug, Clone, Default)]
pub struct Cable(Arc<AtomicU32>);

impl Cable {
    /// The interface index (`if_nametoindex`); `None` leaves the way to the system.
    pub fn set(&self, index: Option<NonZeroU32>) {
        self.0.store(index.map_or(0, NonZeroU32::get), Ordering::SeqCst);
    }

    pub fn index(&self) -> Option<NonZeroU32> {
        NonZeroU32::new(self.0.load(Ordering::SeqCst))
    }
}

/// Connects over the cable when there is one, else (or when the phone cannot be reached that way)
/// the way the system chooses.
pub(crate) async fn connect(addr: SocketAddr, cable: &Cable) -> io::Result<TcpStream> {
    match cable.index() {
        // `adb forward` and the tests: never on a cable.
        Some(index) if !addr.ip().to_canonical().is_loopback() => cable_first(addr, index).await,
        _ => TcpStream::connect(addr).await,
    }
}

async fn cable_first(addr: SocketAddr, index: NonZeroU32) -> io::Result<TcpStream> {
    let over_cable = connect_on(addr, index);
    tokio::pin!(over_cable);
    match tokio::time::timeout(HEAD_START, &mut over_cable).await {
        Ok(Ok(stream)) => return Ok(stream),
        // Unplugged meanwhile, or no way to the phone from there.
        Ok(Err(_)) => return TcpStream::connect(addr).await,
        Err(_) => {}
    }
    let usual = TcpStream::connect(addr);
    tokio::pin!(usual);
    tokio::select! {
        r = &mut over_cable => match r {
            Ok(stream) => Ok(stream),
            Err(_) => usual.await,
        },
        r = &mut usual => match r {
            Ok(stream) => Ok(stream),
            // The system's own answer says more to the user than the cable's.
            Err(e) => over_cable.await.map_err(|_| e),
        },
    }
}

async fn connect_on(addr: SocketAddr, index: NonZeroU32) -> io::Result<TcpStream> {
    let socket = if addr.is_ipv4() { TcpSocket::new_v4() } else { TcpSocket::new_v6() }?;
    bind_to(&socket, addr.is_ipv4(), index)?;
    socket.connect(addr).await
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn bind_to(socket: &TcpSocket, v4: bool, index: NonZeroU32) -> io::Result<()> {
    let socket = socket2::SockRef::from(socket);
    if v4 { socket.bind_device_by_index_v4(Some(index)) } else { socket.bind_device_by_index_v6(Some(index)) }
}

/// Only the way out is chosen here, which is all a dialling socket needs.
#[cfg(windows)]
fn bind_to(socket: &TcpSocket, v4: bool, index: NonZeroU32) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, IP_UNICAST_IF, SOCKET};

    // Windows wants the index in network byte order for IPv4 and in host byte order for IPv6.
    let (level, option, value) = if v4 {
        (IPPROTO_IP, IP_UNICAST_IF, index.get().to_be_bytes())
    } else {
        (IPPROTO_IPV6, IPV6_UNICAST_IF, index.get().to_ne_bytes())
    };
    // SAFETY: the borrowed `socket` stays open for the call, and pointer and length describe the
    // four bytes of `value`, which Windows only reads.
    let failed = unsafe { setsockopt(socket.as_raw_socket() as SOCKET, level, option, value.as_ptr(), value.len() as i32) };
    if failed == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn bind_to(_: &TcpSocket, _: bool, _: NonZeroU32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::net::TcpListener;

    const NO_SUCH_INTERFACE: NonZeroU32 = NonZeroU32::new(65_000).unwrap();

    /// The loopback interface stands in for a cable: index 1 on macOS, Linux and Windows.
    const LOOPBACK: NonZeroU32 = NonZeroU32::new(1).unwrap();

    async fn listener() -> (TcpListener, SocketAddr) {
        let l = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = l.local_addr().expect("addr");
        (l, addr)
    }

    #[tokio::test]
    async fn connects_over_the_given_interface() {
        let (_l, addr) = listener().await;
        let s = connect_on(addr, LOOPBACK).await.expect("over the interface");
        assert_eq!(s.peer_addr().expect("peer"), addr);
    }

    /// IPv6 takes the index in the other byte order on Windows.
    #[cfg(windows)]
    #[tokio::test]
    async fn connects_over_the_given_interface_with_ipv6() {
        let l = TcpListener::bind("[::1]:0").await.expect("bind");
        let addr = l.local_addr().expect("addr");
        let s = connect_on(addr, LOOPBACK).await.expect("over the interface");
        assert_eq!(s.peer_addr().expect("peer"), addr);
        assert!(connect_on(addr, NO_SUCH_INTERFACE).await.is_err());
    }

    #[tokio::test]
    async fn an_interface_that_is_gone_falls_back_at_once() {
        let (_l, addr) = listener().await;
        assert!(connect_on(addr, NO_SUCH_INTERFACE).await.is_err());
        let t = Instant::now();
        cable_first(addr, NO_SUCH_INTERFACE).await.expect("the usual way");
        assert!(t.elapsed() < HEAD_START, "no waiting for a cable that is out");
    }

    #[tokio::test]
    async fn a_phone_reachable_no_way_reports_the_usual_error() {
        let (l, addr) = listener().await;
        drop(l);
        for index in [LOOPBACK, NO_SUCH_INTERFACE] {
            let e = cable_first(addr, index).await.expect_err("nobody listens");
            assert_eq!(e.kind(), io::ErrorKind::ConnectionRefused);
        }
    }

    #[tokio::test]
    async fn loopback_is_never_dialled_over_the_cable() {
        let (_l, addr) = listener().await;
        let cable = Cable::default();
        cable.set(Some(NO_SUCH_INTERFACE));
        connect(addr, &cable).await.expect("adb forward keeps working");
    }

    #[test]
    fn every_user_of_a_cable_sees_the_latest_choice() {
        let cable = Cable::default();
        let bridge = cable.clone();
        assert_eq!(bridge.index(), None);
        cable.set(Some(LOOPBACK));
        assert_eq!(bridge.index(), Some(LOOPBACK));
        cable.set(None);
        assert_eq!(bridge.index(), None);
    }
}
