//! Local network interfaces for QR pairing (port of LanEndpointHelpers.pairingInterfaceOptions):
//! private IPv4 only (RFC 1918), no loopback / link-local / CGNAT / tunnels; Wi-Fi ranked first.

use std::net::Ipv4Addr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingInterface {
    pub name: String,
    pub ip: Ipv4Addr,
    /// "Wi-Fi (Wi-Fi) · 192.168.1.20"
    pub label: String,
    pub rank: u8,
}

pub fn is_private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

fn is_cgnat(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

/// Names of virtual or tunnel adapters that never reach the phone.
fn is_virtual(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["lo", "awdl", "llw", "gif", "stf", "utun", "vethernet", "vmware", "virtualbox", "vbox", "hyper-v", "wsl", "docker", "tailscale", "zerotier", "wireguard", "tap", "tun", "bluetooth", "loopback"]
        .iter()
        .any(|v| n.starts_with(v) || n.contains(&format!(" {v}")) || n.contains(&format!("({v}")))
}

/// Wi-Fi 0, Ethernet / en0 1, other en* 2, bridges 3, anything else 4.
pub fn rank(name: &str) -> u8 {
    let n = name.to_ascii_lowercase();
    if n.contains("wi-fi") || n.contains("wifi") || n.contains("wlan") || n.contains("wireless") {
        0
    } else if n == "en0" || n.starts_with("ethernet") {
        1
    } else if n.starts_with("en") {
        2
    } else if n.starts_with("bridge") || n.starts_with("ap") {
        3
    } else {
        4
    }
}

pub fn label(name: &str, ip: Ipv4Addr) -> String {
    let kind = match rank(name) {
        0 => "Wi-Fi",
        1 | 2 => "Ethernet",
        3 => "Hotspot bridge",
        _ => "Network",
    };
    format!("{kind} ({name}) · {ip}")
}

/// Candidate interfaces, best first.
pub fn pairing_interfaces() -> Vec<PairingInterface> {
    let mut out: Vec<PairingInterface> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !is_virtual(&i.name))
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(ip) if is_private_v4(ip) && !is_cgnat(ip) => {
                Some(PairingInterface { rank: rank(&i.name), label: label(&i.name, ip), name: i.name, ip })
            }
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.rank.cmp(&b.rank).then(a.name.cmp(&b.name)));
    out.dedup_by(|a, b| a.ip == b.ip);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges() {
        assert!(is_private_v4("10.1.2.3".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)));
        assert!(is_private_v4("172.18.4.103".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)));
        assert!(is_private_v4("192.168.1.20".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)));
        assert!(!is_private_v4("172.32.0.1".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)));
        assert!(!is_private_v4("8.8.8.8".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)));
        assert!(is_cgnat("100.64.0.1".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)));
    }

    #[test]
    fn ranks_wifi_first_and_drops_tunnels() {
        assert_eq!(rank("Wi-Fi"), 0);
        assert_eq!(rank("wlan0"), 0);
        assert_eq!(rank("Ethernet 2"), 1);
        assert_eq!(rank("en0"), 1);
        assert_eq!(rank("en7"), 2);
        assert!(is_virtual("vEthernet (WSL)"));
        assert!(is_virtual("utun3"));
        assert!(is_virtual("Tailscale"));
        assert!(!is_virtual("Wi-Fi"));
        assert_eq!(label("Wi-Fi", "192.168.1.20".parse().unwrap_or(Ipv4Addr::UNSPECIFIED)), "Wi-Fi (Wi-Fi) · 192.168.1.20");
    }
}
