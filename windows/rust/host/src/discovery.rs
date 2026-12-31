//! Finding the paired phone on the LAN (port of LanDiscoveryController.swift, candidate logic).
//!
//! Sources: mDNS `_conduit._tcp` adverts whose TXT says `v=3` and `id=<paired peer id>`, the
//! addresses the phone reports itself, and the last host a Wi-Fi route used. Candidates on a
//! subnet this computer is connected to come first; only private / link-local addresses pass.

use std::net::{IpAddr, Ipv4Addr};

pub const SERVICE_TYPE: &str = "_conduit._tcp.local.";

/// Whether a resolved advert is the paired phone (`v=3`, `id` equals the paired peer id).
pub fn is_paired_advert(version: Option<&str>, id: Option<&str>, paired_peer_id: &str) -> bool {
    version == Some("3") && !paired_peer_id.is_empty() && id == Some(paired_peer_id)
}

/// RFC 1918 / link-local IPv4, or ULA / link-local IPv6. Never loopback, CGNAT or public.
pub fn is_allowed_peer_host(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => crate::lan::is_private_v4(*v4) || v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// IPv4 subnets this computer is on (address, netmask).
pub fn local_subnets() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) if !v4.ip.is_loopback() => Some((v4.ip, v4.netmask)),
            _ => None,
        })
        .collect()
}

pub fn on_local_subnet(ip: &IpAddr, subnets: &[(Ipv4Addr, Ipv4Addr)]) -> bool {
    match ip {
        IpAddr::V4(v4) => subnets.iter().any(|(a, m)| (u32::from(*a) & u32::from(*m)) == (u32::from(*v4) & u32::from(*m))),
        // IPv6 link-local / ULA is routable on the local link.
        IpAddr::V6(_) => true,
    }
}

/// Merges sources (mDNS first, then phone-reported, then last host), keeps allowed addresses,
/// de-duplicates, and puts routable ones (on a local subnet) first; IPv4 before IPv6.
pub fn candidates(mdns: &[IpAddr], reported: &[IpAddr], last: Option<IpAddr>, subnets: &[(Ipv4Addr, Ipv4Addr)]) -> Vec<IpAddr> {
    let mut all: Vec<IpAddr> = Vec::new();
    for ip in mdns.iter().chain(reported.iter()).chain(last.iter()) {
        if is_allowed_peer_host(ip) && !all.contains(ip) {
            all.push(*ip);
        }
    }
    let key = |ip: &IpAddr| (if on_local_subnet(ip, subnets) { 0 } else { 1 }, if ip.is_ipv4() { 0 } else { 1 });
    all.sort_by_key(key);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
    }

    #[test]
    fn matches_only_the_paired_phone() {
        assert!(is_paired_advert(Some("3"), Some("c0ffee00abcd"), "c0ffee00abcd"));
        assert!(!is_paired_advert(Some("2"), Some("c0ffee00abcd"), "c0ffee00abcd"));
        assert!(!is_paired_advert(Some("3"), Some("0badf00d"), "c0ffee00abcd"));
        assert!(!is_paired_advert(Some("3"), None, "c0ffee00abcd"));
        assert!(!is_paired_advert(Some("3"), Some(""), ""));
    }

    #[test]
    fn filters_and_orders_candidates() {
        let subnets = vec![(Ipv4Addr::new(172, 18, 8, 72), Ipv4Addr::new(255, 240, 0, 0))];
        let out = candidates(
            &[ip("10.99.8.252"), ip("172.18.9.184")],
            &[ip("172.18.9.184"), ip("8.8.8.8"), ip("127.0.0.1"), ip("fe80::1")],
            Some(ip("192.168.1.20")),
            &subnets,
        );
        // On-subnet IPv4 first, then IPv6 (link-local, routable), then off-subnet; no public/loopback.
        assert_eq!(out, vec![ip("172.18.9.184"), ip("fe80::1"), ip("10.99.8.252"), ip("192.168.1.20")]);
    }
}

pub use mdns_sd::{ServiceDaemon, ServiceEvent};

/// Starts browsing `_conduit._tcp` on all interfaces. Shut the daemon down when done.
pub fn browse() -> Result<(ServiceDaemon, mdns_sd::Receiver<ServiceEvent>), String> {
    let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
    let rx = daemon.browse(SERVICE_TYPE).map_err(|e| e.to_string())?;
    Ok((daemon, rx))
}

/// For a resolved advert of the paired phone: its allowed addresses and port.
pub fn resolved_hosts(info: &mdns_sd::ResolvedService, paired_peer_id: &str) -> Option<(Vec<IpAddr>, u16)> {
    if !is_paired_advert(info.get_property_val_str("v"), info.get_property_val_str("id"), paired_peer_id) {
        return None;
    }
    let mut ips: Vec<IpAddr> = info.get_addresses().iter().map(|a| a.to_ip_addr()).filter(is_allowed_peer_host).collect();
    ips.sort_by_key(|ip| if ip.is_ipv4() { 0 } else { 1 });
    Some((ips, info.get_port()))
}
