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
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    for _ in 0..3 {
        // u64 storage keeps the adapter structs 8-byte aligned.
        let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
        let head = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `buf` holds `size` writable bytes; the API writes at most `size` and updates it.
        let rc = unsafe { GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), head, &mut size) };
        if rc == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if rc != 0 {
            return None;
        }
        let mut found = Vec::new();
        let mut cur = head.cast_const();
        // SAFETY: the list and every gateway entry live in `buf`, which outlives this loop; the
        // API links them with `Next` pointers ending in null.
        unsafe {
            while !cur.is_null() {
                let a = &*cur;
                if a.IfType == IF_TYPE_IEEE80211 && a.OperStatus == IfOperStatusUp {
                    let mut g = a.FirstGatewayAddress.cast_const();
                    while !g.is_null() {
                        let sa = (*g).Address.lpSockaddr;
                        if !sa.is_null() && (*sa).sa_family == AF_INET {
                            let sin = &*(sa.cast::<SOCKADDR_IN>());
                            found.push(Ipv4Addr::from(u32::from_be(sin.sin_addr.S_un.S_addr)));
                        }
                        g = (*g).Next.cast_const();
                    }
                }
                cur = a.Next.cast_const();
            }
        }
        return Some(usable(found));
    }
    None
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

/// Linux: default routes of wireless interfaces from `/proc/net/route`.
#[cfg(target_os = "linux")]
pub fn wifi_gateways_v4() -> Option<Vec<Ipv4Addr>> {
    crate::linux_desktop::wifi_gateways_v4().map(usable)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn wifi_gateways_v4() -> Option<Vec<Ipv4Addr>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_usable_unique_gateways() {
        let ips = ["192.168.43.1", "0.0.0.0", "127.0.0.1", "192.168.43.1", "255.255.255.255", "224.0.0.1", "172.18.0.1"]
            .iter()
            .filter_map(|s| s.parse().ok());
        let out: Vec<String> = usable(ips).iter().map(|i| i.to_string()).collect();
        assert_eq!(out, vec!["192.168.43.1", "172.18.0.1"]);
    }

    #[test]
    fn finds_wifi_devices() {
        let text = "\nHardware Port: Ethernet Adapter (en4)\nDevice: en4\nEthernet Address: x\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: y\n\nHardware Port: Thunderbolt Bridge\nDevice: bridge0\n";
        assert_eq!(wifi_devices_from_networksetup(text), vec!["en0".to_string()]);
        assert!(wifi_devices_from_networksetup("Hardware Port: Wi-Fi\nDevice: en0; rm\n").is_empty());
    }
}
