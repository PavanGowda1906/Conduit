//! This computer's Wi-Fi default gateways (IPv4). When the computer is on the phone's Mobile
//! Hotspot, the gateway is the phone itself (port of `LanHostInspector.wifiDefaultGatewayIPv4`).
//!
//! `None` means "could not tell"; callers treat that as possibly on the hotspot. `Some(vec![])`
//! means no Wi-Fi adapter has a gateway.

use std::net::Ipv4Addr;

/// Keeps usable gateway addresses: not unspecified, loopback, broadcast or multicast.
pub fn usable(ips: impl IntoIterator<Item = Ipv4Addr>) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for ip in ips {
        if ip.is_unspecified() || ip.is_loopback() || ip.is_broadcast() || ip.is_multicast() || out.contains(&ip) {
            continue;
        }
        out.push(ip);
    }
    out
}

/// The `Device:` names of the `Wi-Fi` hardware ports in `networksetup -listallhardwareports`.
pub fn wifi_devices_from_networksetup(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut wifi = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(port) = line.strip_prefix("Hardware Port:") {
            let p = port.trim();
            wifi = p == "Wi-Fi" || p == "AirPort";
        } else if let Some(dev) = line.strip_prefix("Device:") {
            let d = dev.trim();
            if wifi && !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric()) {
                out.push(d.to_string());
            }
            wifi = false;
        }
    }
    out
}

#[cfg(windows)]
pub fn wifi_gateways_v4() -> Option<Vec<Ipv4Addr>> {
    let wifi = crate::adapters::list()?.into_iter().filter(|a| a.is_up && a.kind == crate::adapters::AdapterKind::WiFi);
    Some(usable(wifi.filter_map(|a| a.gateway)))
}

/// macOS dev builds: the Wi-Fi ports from `networksetup`, then `ipconfig getoption <dev> router`.
#[cfg(target_os = "macos")]
pub fn wifi_gateways_v4() -> Option<Vec<Ipv4Addr>> {
    use std::process::Command;
    let out = Command::new("/usr/sbin/networksetup").arg("-listallhardwareports").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let devices = wifi_devices_from_networksetup(&String::from_utf8_lossy(&out.stdout));
    let mut found = Vec::new();
    for dev in devices {
        let Ok(r) = Command::new("/usr/sbin/ipconfig").args(["getoption", dev.as_str(), "router"]).output() else { continue };
        // Exits non-zero when the interface has no router: not on that Wi-Fi.
        if r.status.success() {
            if let Ok(ip) = String::from_utf8_lossy(&r.stdout).trim().parse::<Ipv4Addr>() {
                found.push(ip);
            }
        }
    }
    Some(usable(found))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn wifi_gateways_v4() -> Option<Vec<Ipv4Addr>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_usable_unique_gateways() {
        let ips = ["192.168.43.1", "0.0.0.0", "127.0.0.1", "192.168.43.1", "255.255.255.255", "224.0.0.1", "172.16.0.1"]
            .iter()
            .filter_map(|s| s.parse().ok());
        let out: Vec<String> = usable(ips).iter().map(|i| i.to_string()).collect();
        assert_eq!(out, vec!["192.168.43.1", "172.16.0.1"]);
    }

    #[test]
    fn finds_wifi_devices() {
        let text = "\nHardware Port: Ethernet Adapter (en4)\nDevice: en4\nEthernet Address: x\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: y\n\nHardware Port: Thunderbolt Bridge\nDevice: bridge0\n";
        assert_eq!(wifi_devices_from_networksetup(text), vec!["en0".to_string()]);
        assert!(wifi_devices_from_networksetup("Hardware Port: Wi-Fi\nDevice: en0; rm\n").is_empty());
    }
}
