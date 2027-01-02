//! Reaching the phone when it is the *upstream* of this PC's router(s): the phone shares its
//! internet with a home router over a cable, and the PC sits behind that router, possibly behind
//! a second one (port of `linux/crates/conduit-platform/src/upstream.rs`; keep both alike).
//!
//! The phone is then two or more hops away and mDNS does not cross the routers. ICMP echoes with
//! TTL 2, 3 and 4 toward an address that exists for documentation only make the hops answer.
//! They carry nothing about this PC or phone. The transport keeps the first hop that accepts a
//! connection on Conduit's port, and the paired handshake proves it is the phone.

use crate::lan::is_private_v4;
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::ops::RangeInclusive;
use std::time::Duration;

/// Hop 1 is this PC's router; the phone is hop 2 behind one router and hop 3 behind two.
pub const PROBE_TTLS: RangeInclusive<u8> = 2..=4;

/// Sweeps without an answer from the phone's hop before the hops past it are looked at again.
const SILENT_SWEEPS_BEFORE_UNCAPPING: u32 = 8;

/// Which address answered at each TTL.
pub type Answers = BTreeMap<u8, Ipv4Addr>;

/// The hops worth dialling, nearest first. The walk stops at the first answer that is not a home
/// address: nothing past it is in this home. The own gateway and repeats are left out.
pub fn usable_hops(answers: &Answers, gateway: Option<Ipv4Addr>, max_ttl: Option<u8>) -> Vec<Ipv4Addr> {
    let mut hops = Vec::new();
    for (_, host) in answers.iter().filter(|(ttl, _)| max_ttl.is_none_or(|m| **ttl <= m)) {
        if !is_private_v4(*host) {
            break;
        }
        if gateway != Some(*host) && !hops.contains(host) {
            hops.push(*host);
        }
    }
    hops
}

/// What the sweeps have learned on the network this PC is on now.
///
/// - A TTL that stays silent keeps its last address, so one lost answer never drops the phone.
/// - Once the phone answered at one of the hops, nothing past it (the carrier) is probed or dialled.
/// - That limit goes when the hop answers with another address, or stays silent for
///   [`SILENT_SWEEPS_BEFORE_UNCAPPING`] sweeps.
/// - Another gateway means another network: everything is forgotten.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HopTracker {
    gateway: Option<Ipv4Addr>,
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
    pub fn dial_hops(&self) -> Vec<Ipv4Addr> {
        usable_hops(&self.answers, self.gateway, self.phone_depth)
    }

    /// Records one sweep's answers, found behind `gateway`. Whether [`Self::dial_hops`] changed.
    pub fn record(&mut self, fresh: Answers, gateway: Option<Ipv4Addr>) -> bool {
        let before = self.dial_hops();
        if gateway != self.gateway {
            *self = HopTracker { gateway, ..HopTracker::default() };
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

    /// A session runs to `host`. When it is one of the hops, nothing past it is looked at from
    /// now on. Whether [`Self::dial_hops`] changed.
    pub fn phone_connected(&mut self, host: Ipv4Addr) -> bool {
        let before = self.dial_hops();
        if let Some(depth) = self.answers.iter().find(|(_, h)| **h == host).map(|(ttl, _)| *ttl) {
            self.phone_depth = Some(depth);
            self.silent_at_depth = 0;
            self.answers.retain(|ttl, _| *ttl <= depth);
        }
        self.dial_hops() != before
    }

    /// This PC's gateway is now `gateway`: hops found behind another one are not dialled.
    /// Whether any went.
    pub fn gateway_is(&mut self, gateway: Option<Ipv4Addr>) -> bool {
        let moved = self.gateway.is_some() && self.gateway != gateway;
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

/// The router to look behind: the gateway of the adapter Windows sends everything over. `None`
/// while that is a VPN or a virtual adapter: no probe may go into one.
pub fn gateway_to_probe() -> Option<Ipv4Addr> {
    let primary = crate::adapters::primary_index()?;
    probeable(&crate::adapters::list()?, primary)
}

fn probeable(adapters: &[crate::adapters::Adapter], primary: u32) -> Option<Ipv4Addr> {
    let a = adapters.iter().find(|a| a.index == primary)?;
    a.gateway.filter(|g| a.kind != crate::adapters::AdapterKind::Other && is_private_v4(*g))
}

/// Asks who sits behind this PC's router. Blocks up to about `timeout`. Call it only when
/// [`gateway_to_probe`] names a gateway. Finds nothing outside Windows.
pub fn sweep(ttls: RangeInclusive<u8>, timeout: Duration) -> Answers {
    // Each echo blocks until it is answered, so every TTL gets a thread.
    std::thread::scope(|s| {
        let running: Vec<_> = ttls.map(|ttl| (ttl, s.spawn(move || expired_at(ttl, timeout)))).collect();
        running.into_iter().filter_map(|(ttl, t)| Some((ttl, t.join().ok()??))).collect()
    })
}

/// The hop where an echo with `ttl` ran out.
#[cfg(windows)]
fn expired_at(ttl: u8, timeout: Duration) -> Option<Ipv4Addr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::IP_TTL_EXPIRED_TRANSIT;
    /// TEST-NET-1 (RFC 5737): never routed on the internet.
    const TARGET: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);
    echo(TARGET, ttl, timeout).filter(|(status, _)| *status == IP_TTL_EXPIRED_TRANSIT).map(|(_, from)| from)
}

/// Sends one echo. Who answered, and with which `IP_STATUS`; `None`: nobody in time.
#[cfg(windows)]
fn echo(target: Ipv4Addr, ttl: u8, timeout: Duration) -> Option<(u32, Ipv4Addr)> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, IP_OPTION_INFORMATION,
    };
    let payload = [0x43u8; 8];
    let options = IP_OPTION_INFORMATION { Ttl: ttl, Tos: 0, Flags: 0, OptionsSize: 0, OptionsData: std::ptr::null_mut() };
    let mut reply = [0u64; 32]; // aligned; far more than one reply, the payload and an ICMP error need
    let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: the handle is checked and closed; every buffer outlives the call and is passed with
    // its size; zeroed or filled in, the buffer starts with a valid ICMP_ECHO_REPLY.
    unsafe {
        let icmp = IcmpCreateFile();
        if icmp == INVALID_HANDLE_VALUE {
            return None;
        }
        // The count is not looked at: an echo that ran out may count as a failed call. The buffer
        // starts as zeros, so an address in it was written by Windows.
        IcmpSendEcho(
            icmp,
            u32::from(target).to_be(),
            payload.as_ptr().cast(),
            payload.len() as u16,
            &options,
            reply.as_mut_ptr().cast(),
            std::mem::size_of_val(&reply) as u32,
            ms,
        );
        IcmpCloseHandle(icmp);
        let r = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        if r.Address == 0 {
            return None;
        }
        Some((r.Status, Ipv4Addr::from(u32::from_be(r.Address))))
    }
}

#[cfg(not(windows))]
fn expired_at(_: u8, _: Duration) -> Option<Ipv4Addr> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{Adapter, AdapterKind};

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().expect("ip")
    }

    fn ips(list: &[&str]) -> Vec<Ipv4Addr> {
        list.iter().map(|s| ip(s)).collect()
    }

    fn a(list: &[(u8, &str)]) -> Answers {
        list.iter().map(|(t, h)| (*t, ip(h))).collect()
    }

    fn hops(list: &[(u8, &str)], gateway: Option<&str>) -> Vec<Ipv4Addr> {
        usable_hops(&a(list), gateway.map(ip), None)
    }

    #[test]
    fn a_hop_must_be_private_and_not_our_own_gateway() {
        assert_eq!(hops(&[(2, "10.20.30.40")], Some("172.16.0.1")), ips(&["10.20.30.40"]));
        for bad in ["172.16.0.1", "198.51.100.7", "100.64.0.1", "169.254.1.1"] {
            assert!(hops(&[(2, bad)], Some("172.16.0.1")).is_empty(), "{bad}");
        }
    }

    #[test]
    fn stops_at_the_carrier_and_lists_nearest_first() {
        let one = [(2, "10.20.30.40"), (3, "198.51.100.7"), (4, "10.200.0.1")];
        assert_eq!(hops(&one, Some("172.16.0.1")), ips(&["10.20.30.40"]));
        assert_eq!(hops(&[(3, "10.9.8.20"), (2, "172.16.0.1")], Some("10.7.0.1")), ips(&["172.16.0.1", "10.9.8.20"]));
        assert!(hops(&[(2, "100.64.0.1"), (3, "10.1.1.1")], None).is_empty());
        let repeats = [(2, "10.7.0.1"), (3, "172.16.0.1"), (4, "172.16.0.1")];
        assert_eq!(hops(&repeats, Some("10.7.0.1")), ips(&["172.16.0.1"]));
    }

    #[test]
    fn nothing_past_the_phone_is_looked_at() {
        let gw = Some(ip("172.16.0.1"));
        let mut t = HopTracker::default();
        assert_eq!(t.next_ttls(), 2..=4);
        assert!(t.record(a(&[(2, "10.20.30.40"), (3, "10.200.0.1"), (4, "10.200.0.2")]), gw));
        assert!(t.phone_connected(ip("10.20.30.40")));
        assert_eq!((t.dial_hops(), t.next_ttls()), (ips(&["10.20.30.40"]), 2..=2));
        assert!(!t.phone_connected(ip("172.16.0.50")), "through something else");
        t.record(a(&[(2, "10.20.30.40"), (3, "10.200.0.1")]), gw);
        assert_eq!((t.phone_depth, t.answers), (Some(2), a(&[(2, "10.20.30.40")])));
    }

    #[test]
    fn a_lost_answer_drops_nothing() {
        let gw = Some(ip("10.7.0.1"));
        let mut t = HopTracker::default();
        t.record(a(&[(2, "172.16.0.1"), (3, "10.9.8.20")]), gw);
        assert!(!t.record(a(&[(2, "172.16.0.1")]), gw));
        assert!(t.record(a(&[(3, "10.9.9.33")]), gw), "it shares its internet again");
        assert_eq!(t.dial_hops(), ips(&["172.16.0.1", "10.9.9.33"]));
    }

    #[test]
    fn another_gateway_is_another_network() {
        let mut t = HopTracker::default();
        t.record(a(&[(2, "10.20.30.40")]), Some(ip("172.16.0.1")));
        t.phone_connected(ip("10.20.30.40"));
        assert!(t.record(a(&[(2, "172.16.1.1"), (3, "10.9.8.20")]), Some(ip("10.7.0.1"))));
        assert_eq!((t.phone_depth, t.dial_hops()), (None, ips(&["172.16.1.1", "10.9.8.20"])));
        assert!(!t.gateway_is(Some(ip("10.7.0.1"))));
        assert!(t.gateway_is(None));
        assert!(t.dial_hops().is_empty() && !t.gateway_is(None));
    }

    #[test]
    fn the_limit_goes_when_the_phones_hop_changes_or_stays_silent() {
        let gw = Some(ip("172.16.0.1"));
        let start = || {
            let mut t = HopTracker::default();
            t.record(a(&[(2, "10.20.30.40")]), gw);
            t.phone_connected(ip("10.20.30.40"));
            t
        };
        let mut t = start();
        assert!(t.record(a(&[(2, "172.16.8.1")]), gw));
        assert_eq!((t.next_ttls(), t.dial_hops()), (2..=4, ips(&["172.16.8.1"])));
        let mut t = start();
        for _ in 1..SILENT_SWEEPS_BEFORE_UNCAPPING {
            t.record(Answers::new(), gw);
        }
        assert_eq!(t.phone_depth, Some(2));
        t.record(Answers::new(), gw);
        assert_eq!((t.phone_depth, t.dial_hops()), (None, ips(&["10.20.30.40"])), "still worth a try");
    }

    #[test]
    fn never_probes_through_a_vpn() {
        let make = |index, kind| Adapter {
            index,
            name: String::new(),
            description: String::new(),
            kind,
            is_up: true,
            addresses: vec![],
            gateway: Some(ip("10.0.0.1")),
            gateway_mac: None,
        };
        let all = [make(1, AdapterKind::WiFi), make(2, AdapterKind::Other)];
        assert_eq!(probeable(&all, 1), Some(ip("10.0.0.1")));
        assert_eq!(probeable(&all, 2), None);
        assert_eq!(probeable(&all, 3), None);
    }

    /// This PC answers itself: the call and the reply are read correctly. Nothing leaves the PC.
    #[cfg(windows)]
    #[test]
    fn reads_an_echo_reply() {
        use windows_sys::Win32::NetworkManagement::IpHelper::IP_SUCCESS;
        assert_eq!(echo(Ipv4Addr::LOCALHOST, 2, Duration::from_secs(2)), Some((IP_SUCCESS, Ipv4Addr::LOCALHOST)));
    }

    /// Prints which TTLs answered, no addresses.
    #[test]
    #[ignore = "sends three echoes on this PC's network"]
    fn live_sweep_of_this_network() {
        if gateway_to_probe().is_none() {
            println!("no router to look behind (a VPN, or no network)");
            return;
        }
        let answers = sweep(PROBE_TTLS, Duration::from_secs(1));
        let private: Vec<bool> = answers.values().map(|h| is_private_v4(*h)).collect();
        println!("answers at {:?}, private {private:?}", answers.keys());
    }
}
