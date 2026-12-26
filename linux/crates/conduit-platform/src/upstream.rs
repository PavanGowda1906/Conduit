//! Reaching the phone when it is the *upstream* of this computer's router(s): the phone tethers a home router over
//! Ethernet or USB and the computer sits behind that router, possibly behind a second one as well (port of the Mac's
//! `LanEndpointHelpers+Upstream`).
//!
//! The phone is then two or more hops away, its address changes with every tethering session, and mDNS does not cross
//! the routers. ICMP echoes with TTL 2, 3 and 4 toward a documentation-only address find every private hop up to three
//! routers deep without any outside traffic. The transport keeps the first hop that accepts a connection on Conduit's
//! port, and the paired handshake proves it is the phone.

use crate::lan::{is_private_rfc1918_ipv4, EndpointCandidate, DEFAULT_PORT};
use std::collections::BTreeMap;
use std::io;
use std::net::Ipv4Addr;
use std::ops::RangeInclusive;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

/// TEST-NET-1 (RFC 5737): never routed on the internet. An echo toward it expires at the hop its TTL names.
const PROBE_TARGET: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// Hop 1 is this computer's router; the phone is hop 2 behind one router and hop 3 behind two.
pub const PROBE_TTLS: RangeInclusive<u8> = 2..=4;

/// Sweeps without an answer from the phone's hop before the hops past it are looked at again: about two minutes.
const SILENT_SWEEPS_BEFORE_UNCAPPING: u32 = 8;

/// Which address answered at each TTL.
pub type Answers = BTreeMap<u8, String>;

/// The hops worth dialling, nearest first. The walk stops at the first answer that is not RFC 1918 (nothing past it is
/// in this home) and never goes past `max_ttl`. This computer's own gateway and repeats are left out.
pub fn usable_hops(answers: &Answers, gateway: Option<&str>, max_ttl: Option<u8>) -> Vec<String> {
    let mut hops: Vec<String> = Vec::new();
    for (_, host) in answers.iter().filter(|(ttl, _)| max_ttl.is_none_or(|m| **ttl <= m)) {
        let host = host.trim();
        if !is_private_rfc1918_ipv4(host) {
            break;
        }
        if gateway.map(str::trim) != Some(host) && !hops.iter().any(|h| h == host) {
            hops.push(host.to_owned());
        }
    }
    hops
}

/// The hops the phone in use may be at. The way out behind the router can be another paired phone that shares its
/// internet: it would count this phone's key as a wrong one and lock this computer out after a few. So with several
/// phones only the one known to be there is looked for there.
pub fn hops_for_phone(hops: &[String], peer: &str, own_hosts: &[String], behind_router: Option<&str>, others: bool) -> Vec<String> {
    if !others || behind_router == Some(peer) {
        return hops.to_vec();
    }
    hops.iter().filter(|h| own_hosts.contains(h)).cloned().collect()
}

/// `list` with addresses on other networks added at its end: the hops behind the router(s), or what the phone itself
/// sent over Bluetooth. Private IPv4 only, so nothing is dialled across the internet.
pub fn append_private(mut list: Vec<EndpointCandidate>, more: impl IntoIterator<Item = EndpointCandidate>) -> Vec<EndpointCandidate> {
    for ep in more {
        if ep.port > 0 && is_private_rfc1918_ipv4(&ep.host) && !list.contains(&ep) {
            list.push(ep);
        }
    }
    list
}

pub fn append_hops(list: Vec<EndpointCandidate>, hops: &[String]) -> Vec<EndpointCandidate> {
    append_private(list, hops.iter().map(|h| EndpointCandidate::new(h.clone(), DEFAULT_PORT)))
}

/// What the sweeps have learned on the network this computer is on now.
///
/// - A TTL that stays silent keeps its last address, so one lost answer never drops the phone from the dial list.
/// - Once the phone answered at one of the hops, nothing past it (the carrier's equipment) is probed or dialled.
/// - That limit goes when the hop answers with another address, or stays silent for
///   [`SILENT_SWEEPS_BEFORE_UNCAPPING`] sweeps.
/// - Another gateway means another network: everything is forgotten.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HopTracker {
    gateway: Option<String>,
    answers: Answers,
    phone_depth: Option<u8>,
    silent_at_depth: u32,
}

impl HopTracker {
    /// The TTLs the next sweep probes.
    pub fn next_ttls(&self) -> RangeInclusive<u8> {
        match self.phone_depth {
            Some(d) if PROBE_TTLS.contains(&d) => *PROBE_TTLS.start()..=d,
            _ => PROBE_TTLS,
        }
    }

    /// The hops to dial, nearest first.
    pub fn dial_hops(&self) -> Vec<String> {
        usable_hops(&self.answers, self.gateway.as_deref(), self.phone_depth)
    }

    /// Records one sweep's answers, found behind `gateway`. Whether [`dial_hops`](Self::dial_hops) changed.
    pub fn record(&mut self, fresh: Answers, gateway: Option<&str>) -> bool {
        let before = self.dial_hops();
        if gateway != self.gateway.as_deref() {
            *self = HopTracker { gateway: gateway.map(str::to_owned), ..HopTracker::default() };
        }
        if let Some(depth) = self.phone_depth {
            match fresh.get(&depth) {
                None => {
                    self.silent_at_depth += 1;
                    if self.silent_at_depth >= SILENT_SWEEPS_BEFORE_UNCAPPING {
                        self.uncap();
                    }
                }
                now if now != self.answers.get(&depth) => self.uncap(),
                _ => self.silent_at_depth = 0,
            }
        }
        let cap = self.phone_depth;
        self.answers.extend(fresh.into_iter().filter(|(ttl, _)| cap.is_none_or(|c| *ttl <= c)));
        self.dial_hops() != before
    }

    /// A session runs to `host`. When it is one of the hops, nothing past it is looked at from now on. Whether
    /// [`dial_hops`](Self::dial_hops) changed.
    pub fn phone_connected(&mut self, host: &str) -> bool {
        let before = self.dial_hops();
        if let Some(depth) = self.answers.iter().find(|(_, h)| h.as_str() == host.trim()).map(|(ttl, _)| *ttl) {
            self.phone_depth = Some(depth);
            self.silent_at_depth = 0;
            self.answers.retain(|ttl, _| *ttl <= depth);
        }
        self.dial_hops() != before
    }

    /// This computer's gateway is now `gateway`: hops found behind another one are not dialled. Whether any went.
    pub fn gateway_is(&mut self, gateway: Option<&str>) -> bool {
        let moved = self.gateway.is_some() && self.gateway.as_deref() != gateway;
        if moved {
            *self = HopTracker::default();
        }
        moved
    }

    fn uncap(&mut self) {
        self.phone_depth = None;
        self.silent_at_depth = 0;
    }
}

/// RFC 1071 Internet checksum.
fn checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = bytes.chunks(2).map(|c| u32::from(c[0]) << 8 | u32::from(c.get(1).copied().unwrap_or(0))).sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// An ICMP echo request. The kernel puts its own identifier in.
fn echo_request(sequence: u16) -> [u8; 16] {
    let mut p = [0x43u8; 16];
    p[..8].copy_from_slice(&[8, 0, 0, 0, 0, 0, (sequence >> 8) as u8, sequence as u8]);
    let sum = checksum(&p);
    p[2..4].copy_from_slice(&sum.to_be_bytes());
    p
}

/// The sequence number of our own echo request, which the kernel hands back with the error it caused.
fn quoted_sequence(packet: &[u8]) -> Option<u16> {
    match packet {
        [8, _, _, _, _, _, hi, lo, ..] => Some(u16::from_be_bytes([*hi, *lo])),
        _ => None,
    }
}

/// Asks who sits behind this computer's router. Blocks up to `timeout` (less once every TTL answered). An error means
/// this system does not let an app send an echo (`net.ipv4.ping_group_range`).
pub fn sweep(ttls: RangeInclusive<u8>, timeout: Duration) -> io::Result<Answers> {
    let sock = PingSocket::open()?;
    let sent = ttls.clone().filter(|ttl| sock.send(*ttl).is_ok()).count();
    let deadline = Instant::now() + timeout;
    let mut answers = Answers::new();
    while answers.len() < sent {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !sock.wait(left)? {
            break;
        }
        while let Some((ttl, from)) = sock.expired()? {
            if ttls.contains(&ttl) {
                answers.entry(ttl).or_insert_with(|| from.to_string());
            }
        }
    }
    Ok(answers)
}

/// An unprivileged ICMP socket. Its errors ("time exceeded" from a hop) come through the error queue, which only ever
/// holds those of its own packets.
struct PingSocket(OwnedFd);

impl PingSocket {
    fn open() -> io::Result<PingSocket> {
        // SAFETY: plain syscall; the result is checked before it is owned.
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::IPPROTO_ICMP) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` is a new descriptor nobody else owns.
        let s = PingSocket(unsafe { OwnedFd::from_raw_fd(fd) });
        s.option(libc::IP_RECVERR, 1)?;
        Ok(s)
    }

    fn option(&self, name: libc::c_int, value: libc::c_int) -> io::Result<()> {
        let len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: `value` outlives the call and `len` is its size.
        let r = unsafe { libc::setsockopt(self.0.as_raw_fd(), libc::IPPROTO_IP, name, (&raw const value).cast(), len) };
        if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    /// The sequence number names the TTL, so each answer maps back to its hop.
    fn send(&self, ttl: u8) -> io::Result<()> {
        self.option(libc::IP_TTL, libc::c_int::from(ttl))?;
        let packet = echo_request(u16::from(ttl));
        // SAFETY: all zeroes is a valid `sockaddr_in`.
        let mut to: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        to.sin_family = libc::AF_INET as libc::sa_family_t;
        to.sin_addr.s_addr = u32::from(PROBE_TARGET).to_be();
        let len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
        // SAFETY: both pointers are valid for the lengths given.
        let n = unsafe { libc::sendto(self.0.as_raw_fd(), packet.as_ptr().cast(), packet.len(), 0, (&raw const to).cast(), len) };
        if n < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Waits for something in the error queue. `false`: nothing came.
    fn wait(&self, left: Duration) -> io::Result<bool> {
        let mut p = libc::pollfd { fd: self.0.as_raw_fd(), events: 0, revents: 0 };
        let ms = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX).max(1);
        // SAFETY: one valid `pollfd`.
        match unsafe { libc::poll(&raw mut p, 1, ms) } {
            n if n >= 0 => Ok(n > 0),
            _ => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => Ok(true),
                e => Err(e),
            },
        }
    }

    /// The next hop that said our echo expired there; `None` when the queue is empty.
    fn expired(&self) -> io::Result<Option<(u8, Ipv4Addr)>> {
        loop {
            let mut data = [0u8; 64];
            let mut control = [0u64; 32]; // aligned for `cmsghdr`
            let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
            // SAFETY: all zeroes is a valid `msghdr`.
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_iov = &raw mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = std::mem::size_of_val(&control) as _;
            // SAFETY: `msg` points at buffers that live until after the call.
            let n = unsafe { libc::recvmsg(self.0.as_raw_fd(), &raw mut msg, libc::MSG_ERRQUEUE) };
            if n < 0 {
                match io::Error::last_os_error() {
                    e if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                    e if e.kind() == io::ErrorKind::Interrupted => continue,
                    e => return Err(e),
                }
            }
            let ttl = quoted_sequence(&data[..n as usize]).and_then(|s| u8::try_from(s).ok());
            if let Some(hit) = ttl.zip(offender(&msg)) {
                return Ok(Some(hit));
            }
        }
    }
}

/// Who sent the "time exceeded" that `msg` carries, if it is one.
fn offender(msg: &libc::msghdr) -> Option<Ipv4Addr> {
    const TIME_EXCEEDED: u8 = 11;
    const NEEDED: usize = std::mem::size_of::<libc::sock_extended_err>() + std::mem::size_of::<libc::sockaddr_in>();
    // SAFETY: the kernel filled `msg`; the macros stay inside its control buffer, and each record's length is checked
    // before it is read.
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(msg);
        while !c.is_null() {
            let h = &*c;
            let fits = h.cmsg_len as usize >= libc::CMSG_LEN(NEEDED as u32) as usize;
            if h.cmsg_level == libc::IPPROTO_IP && h.cmsg_type == libc::IP_RECVERR && fits {
                let err = libc::CMSG_DATA(c).cast::<libc::sock_extended_err>();
                let e = err.read_unaligned();
                let from = err.add(1).cast::<libc::sockaddr_in>().read_unaligned();
                let named = i32::from(from.sin_family) == libc::AF_INET;
                if e.ee_origin == libc::SO_EE_ORIGIN_ICMP && e.ee_type == TIME_EXCEEDED && named {
                    return Some(Ipv4Addr::from(u32::from_be(from.sin_addr.s_addr)));
                }
            }
            c = libc::CMSG_NXTHDR(msg, c);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(list: &[(u8, &str)]) -> Answers {
        list.iter().map(|(t, h)| (*t, (*h).to_owned())).collect()
    }

    fn ep(h: &str) -> EndpointCandidate {
        EndpointCandidate::new(h, DEFAULT_PORT)
    }

    fn hops(list: &[(u8, &str)], gateway: Option<&str>) -> Vec<String> {
        usable_hops(&a(list), gateway, None)
    }

    #[test]
    fn a_hop_must_be_private_and_not_our_own_gateway() {
        assert_eq!(hops(&[(2, "10.20.30.40")], Some("192.168.0.1")), ["10.20.30.40"]);
        assert_eq!(hops(&[(2, " 172.20.1.1 ")], None), ["172.20.1.1"]);
        for bad in ["192.168.0.1", "198.51.100.7", "100.64.0.1", "169.254.1.1", "fd7a::1", "", "router.lan"] {
            assert!(hops(&[(2, bad)], Some("192.168.0.1")).is_empty(), "{bad}");
        }
    }

    #[test]
    fn one_router_keeps_the_phone_and_stops_at_the_carrier() {
        assert_eq!(hops(&[(2, "10.20.30.40"), (3, "198.51.100.7"), (4, "10.200.0.1")], Some("192.168.0.1")), ["10.20.30.40"]);
    }

    #[test]
    fn two_routers_list_both_hops_nearest_first() {
        assert_eq!(hops(&[(3, "10.9.8.20"), (2, "192.168.0.1")], Some("10.7.0.1")), ["192.168.0.1", "10.9.8.20"]);
    }

    #[test]
    fn gaps_the_gateway_and_repeats_are_skipped() {
        assert!(hops(&[], Some("10.7.0.1")).is_empty());
        assert_eq!(hops(&[(3, "10.9.8.20")], None), ["10.9.8.20"]);
        assert_eq!(hops(&[(2, "10.7.0.1"), (3, "192.168.0.1"), (4, "192.168.0.1")], Some("10.7.0.1")), ["192.168.0.1"]);
        assert!(hops(&[(2, "100.64.0.1"), (3, "10.1.1.1")], None).is_empty());
        assert!(hops(&[(2, "169.254.1.1"), (3, "10.1.1.1")], None).is_empty());
    }

    #[test]
    fn hops_are_dialled_last_and_once() {
        let own = vec![ep("192.168.0.1")];
        let h = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(append_hops(own.clone(), &h(&["10.20.30.40"])), [ep("192.168.0.1"), ep("10.20.30.40")]);
        let list = vec![ep("10.20.30.40")];
        assert_eq!(append_hops(list.clone(), &h(&["10.20.30.40"])), list);
        assert_eq!(append_hops(list.clone(), &h(&["8.8.8.8", "fd7a::1"])), list);
        assert_eq!(append_hops(Vec::new(), &h(&["10.20.30.40", "10.20.30.40"])), list);
    }

    #[test]
    fn addresses_from_bluetooth_may_be_on_another_network_but_only_private() {
        let own = vec![ep("192.168.0.20")];
        assert_eq!(append_private(own, [ep("10.20.30.40"), ep("192.168.0.20")]), [ep("192.168.0.20"), ep("10.20.30.40")]);
        let bad = [ep("8.8.8.8"), ep("100.64.1.2"), ep("fd00::1"), EndpointCandidate::new("10.0.0.2", 0)];
        assert!(append_private(Vec::new(), bad).is_empty());
    }

    #[test]
    fn with_several_phones_only_the_one_known_to_be_there_is_looked_for() {
        let hops = ["192.168.0.1".to_owned(), "10.9.8.20".to_owned()];
        assert_eq!(hops_for_phone(&hops, "a", &[], None, false), hops);
        assert!(hops_for_phone(&hops, "a", &[], None, true).is_empty());
        assert!(hops_for_phone(&hops, "a", &[], Some("b"), true).is_empty());
        assert_eq!(hops_for_phone(&hops, "a", &[], Some("a"), true), hops);
        assert_eq!(hops_for_phone(&hops, "a", &["10.9.8.20".to_owned()], Some("b"), true), ["10.9.8.20"]);
    }

    #[test]
    fn nothing_past_the_phone_is_looked_at() {
        let mut t = HopTracker::default();
        assert_eq!(t.next_ttls(), 2..=4);
        assert!(t.record(a(&[(2, "10.20.30.40"), (3, "10.200.0.1"), (4, "10.200.0.2")]), Some("192.168.0.1")));
        assert_eq!(t.dial_hops(), ["10.20.30.40", "10.200.0.1", "10.200.0.2"]);
        assert!(t.phone_connected("10.20.30.40"));
        assert_eq!((t.dial_hops(), t.next_ttls()), (vec!["10.20.30.40".to_owned()], 2..=2));
        assert!(!t.phone_connected("192.168.0.50"), "through something else");
        for _ in 0..50 {
            t.record(a(&[(2, "10.20.30.40"), (3, "10.200.0.1")]), Some("192.168.0.1"));
        }
        assert_eq!((t.phone_depth, t.answers), (Some(2), a(&[(2, "10.20.30.40")])));
    }

    #[test]
    fn a_lost_answer_drops_nothing() {
        let mut t = HopTracker::default();
        t.record(a(&[(2, "192.168.0.1"), (3, "10.9.8.20")]), Some("10.7.0.1"));
        assert!(!t.record(a(&[(2, "192.168.0.1")]), Some("10.7.0.1")));
        assert_eq!(t.dial_hops(), ["192.168.0.1", "10.9.8.20"]);
        assert!(t.record(a(&[(3, "10.9.9.33")]), Some("10.7.0.1")), "it tethered again");
        assert!(!t.record(Answers::new(), Some("10.7.0.1")));
        assert_eq!(t.dial_hops(), ["192.168.0.1", "10.9.9.33"]);
    }

    #[test]
    fn another_gateway_is_another_network() {
        let mut t = HopTracker::default();
        t.record(a(&[(2, "10.20.30.40")]), Some("192.168.0.1"));
        t.phone_connected("10.20.30.40");
        assert!(t.record(a(&[(2, "192.168.1.1"), (3, "10.9.8.20")]), Some("10.7.0.1")));
        assert_eq!((t.phone_depth, t.dial_hops()), (None, vec!["192.168.1.1".to_owned(), "10.9.8.20".to_owned()]));
        assert!(!t.gateway_is(Some("10.7.0.1")));
        assert!(t.gateway_is(None));
        assert!(t.dial_hops().is_empty() && !t.gateway_is(None));
    }

    #[test]
    fn the_limit_goes_when_the_phones_hop_changes_or_stays_silent() {
        let start = || {
            let mut t = HopTracker::default();
            t.record(a(&[(2, "10.20.30.40")]), Some("192.168.0.1"));
            t.phone_connected("10.20.30.40");
            t
        };
        let mut t = start();
        assert!(t.record(a(&[(2, "192.168.8.1")]), Some("192.168.0.1")));
        assert_eq!((t.next_ttls(), t.dial_hops()), (2..=4, vec!["192.168.8.1".to_owned()]));

        let mut t = start();
        let mut silent = |n: u32| {
            for _ in 0..n {
                t.record(Answers::new(), Some("192.168.0.1"));
            }
            t.phone_depth
        };
        assert_eq!(silent(SILENT_SWEEPS_BEFORE_UNCAPPING - 1), Some(2));
        assert_eq!(silent(1), None);
        assert_eq!(t.dial_hops(), ["10.20.30.40"], "still worth a try");
    }

    #[test]
    fn echo_requests_carry_their_ttl_and_a_valid_checksum() {
        let p = echo_request(3);
        assert_eq!((p[0], p[1], quoted_sequence(&p)), (8, 0, Some(3)));
        assert_eq!(checksum(&p), 0);
        assert_eq!(checksum(&[0xFF]), 0x00FF);
        assert_eq!(quoted_sequence(&[0, 0, 0, 0, 0, 0, 0, 3]), None, "an echo reply");
        assert_eq!(quoted_sequence(&p[..5]), None);
    }

    /// On a real network: `cargo test -p conduit-platform -- --ignored a_sweep_of_this_network --nocapture`.
    #[test]
    #[ignore = "sends three echoes on this computer's network"]
    fn a_sweep_of_this_network() {
        let answers = sweep(PROBE_TTLS, Duration::from_secs(1)).unwrap();
        let private = |h: &String| is_private_rfc1918_ipv4(h);
        println!("answers at {:?}, private {:?}", answers.keys(), answers.values().map(private).collect::<Vec<_>>());
    }
}
