//! This PC's network adapters: which are real, which are cables, and which one Conduit may tie
//! its connections to ("Use the network cable").
//!
//! Whether an adapter is real hardware comes from its driver, not from its name: names are
//! translated, and anybody can rename an adapter.

use std::net::{IpAddr, Ipv4Addr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    WiFi,
    /// A real network cable, also through a USB adapter or a dock.
    Wired,
    /// Hyper-V, WSL, VPN, Bluetooth, mobile broadband, tunnels.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// What `set_cable_interface` takes.
    pub index: u32,
    pub name: String,
    pub description: String,
    pub kind: AdapterKind,
    pub is_up: bool,
    /// Private and link-local addresses only.
    pub addresses: Vec<IpAddr>,
    pub gateway: Option<Ipv4Addr>,
    /// The gateway's hardware address, when this PC talked to it lately: tells whether two
    /// adapters are on the same network.
    pub gateway_mac: Option<[u8; 6]>,
}

impl Adapter {
    fn lan_v4(&self) -> Option<Ipv4Addr> {
        self.addresses.iter().find_map(|a| match a {
            IpAddr::V4(v4) if crate::lan::is_private_v4(*v4) => Some(*v4),
            _ => None,
        })
    }

    /// Whether it can be offered as "the network cable" now.
    pub fn is_usable_cable(&self) -> bool {
        self.kind == AdapterKind::Wired && self.is_up && self.lan_v4().is_some()
    }

    fn same_network(&self, other: &Adapter) -> bool {
        self.gateway.is_some() && self.gateway == other.gateway && self.gateway_mac.is_some() && self.gateway_mac == other.gateway_mac
    }
}

/// `IfType` and NDIS physical medium numbers of Windows.
fn classify(if_type: u32, medium: i32, hardware: bool) -> AdapterKind {
    const ETHERNET: u32 = 6;
    const IEEE80211: u32 = 71;
    // Wireless LAN, mobile broadband, native 802.11, Bluetooth: cables only by their type number.
    const NOT_CABLES: [i32; 4] = [1, 8, 9, 10];
    match if_type {
        _ if !hardware => AdapterKind::Other,
        IEEE80211 => AdapterKind::WiFi,
        ETHERNET if !NOT_CABLES.contains(&medium) => AdapterKind::Wired,
        _ => AdapterKind::Other,
    }
}

/// The cable Conduit may use by itself (the Mac's `CableChoice.pick`): the one Windows sends
/// everything over, or the only network, or one on the same network as the Wi-Fi. On any other
/// network the phone's remembered address may be somebody else's device.
pub fn pick_cable(adapters: &[Adapter], primary: Option<u32>) -> Option<&Adapter> {
    let mut cables: Vec<&Adapter> = adapters.iter().filter(|a| a.is_usable_cable()).collect();
    cables.sort_by_key(|a| a.index);
    let wifi: Vec<&Adapter> =
        adapters.iter().filter(|a| a.kind == AdapterKind::WiFi && a.is_up && a.gateway.is_some()).collect();
    if let Some(first) = cables.iter().find(|a| Some(a.index) == primary) {
        return Some(first);
    }
    if wifi.is_empty() {
        return cables.first().copied();
    }
    cables.into_iter().find(|c| wifi.iter().any(|w| c.same_network(w)))
}

/// All adapters except loopback. `None`: could not be read. Empty outside Windows.
pub fn list() -> Option<Vec<Adapter>> {
    #[cfg(windows)]
    {
        win::list()
    }
    #[cfg(not(windows))]
    Some(Vec::new())
}

/// The adapter Windows would use for addresses outside this PC's own networks. Asks the routing
/// table; sends nothing.
pub fn primary_index() -> Option<u32> {
    #[cfg(windows)]
    {
        win::primary_index()
    }
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
mod win {
    use super::{classify, Adapter};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GetBestInterface, GetIfEntry2, GetIpNetEntry2, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
        MIB_IPNET_ROW2,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6};

    /// # Safety
    /// `p` is null or points to a NUL-terminated UTF-16 string.
    unsafe fn text(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }

    /// # Safety
    /// `sa` is null or points to a socket address as large as its family says.
    unsafe fn ip(sa: *const SOCKADDR) -> Option<IpAddr> {
        if sa.is_null() {
            return None;
        }
        match (*sa).sa_family {
            AF_INET => Some(Ipv4Addr::from(u32::from_be((*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr)).into()),
            AF_INET6 => Some(Ipv6Addr::from((*sa.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte).into()),
            _ => None,
        }
    }

    /// Driver facts: physical medium, and whether it is real hardware.
    fn driver(index: u32) -> Option<(i32, bool)> {
        const HARDWARE_INTERFACE: u8 = 1;
        // SAFETY: an all-zero row is valid; the index names the one to fill in.
        unsafe {
            let mut row: MIB_IF_ROW2 = std::mem::zeroed();
            row.InterfaceIndex = index;
            if GetIfEntry2(&mut row) != 0 {
                return None;
            }
            Some((row.PhysicalMediumType, row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0))
        }
    }

    /// From Windows' own table of neighbours; asks nobody.
    fn neighbour_mac(index: u32, ip: Ipv4Addr) -> Option<[u8; 6]> {
        // SAFETY: an all-zero row is valid; address and index name the one to fill in.
        unsafe {
            let mut row: MIB_IPNET_ROW2 = std::mem::zeroed();
            row.InterfaceIndex = index;
            row.Address.Ipv4.sin_family = AF_INET;
            row.Address.Ipv4.sin_addr.S_un.S_addr = u32::from(ip).to_be();
            if GetIpNetEntry2(&mut row) != 0 || row.PhysicalAddressLength != 6 {
                return None;
            }
            let mac: [u8; 6] = row.PhysicalAddress[..6].try_into().ok()?;
            (mac != [0; 6]).then_some(mac)
        }
    }

    pub fn primary_index() -> Option<u32> {
        // TEST-NET-1 (RFC 5737) stands for "somewhere else".
        let target = u32::from(Ipv4Addr::new(192, 0, 2, 1)).to_be();
        let mut index = 0;
        // SAFETY: writes one u32.
        (unsafe { GetBestInterface(target, &mut index) } == 0).then_some(index)
    }

    pub fn list() -> Option<Vec<Adapter>> {
        const ERROR_BUFFER_OVERFLOW: u32 = 111;
        const ERROR_NO_DATA: u32 = 232;
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 32 * 1024;
        for _ in 0..4 {
            // u64 storage keeps the adapter structs 8-byte aligned.
            let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
            let head = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            // SAFETY: `buf` holds `size` writable bytes; the API writes at most `size` and updates it.
            match unsafe { GetAdaptersAddresses(u32::from(AF_UNSPEC), flags, std::ptr::null(), head, &mut size) } {
                0 => {}
                ERROR_BUFFER_OVERFLOW => continue,
                ERROR_NO_DATA => return Some(Vec::new()),
                _ => return None,
            }
            let mut out = Vec::new();
            let mut cur = head.cast_const();
            // SAFETY: the list and everything it points to live in `buf`, which outlives this
            // loop; the API links entries with `Next` pointers ending in null.
            unsafe {
                while !cur.is_null() {
                    let a = &*cur;
                    cur = a.Next;
                    let index = a.Anonymous1.Anonymous.IfIndex;
                    // Index 0: no IPv4 on it.
                    if a.IfType == IF_TYPE_SOFTWARE_LOOPBACK || index == 0 {
                        continue;
                    }
                    let mut addresses = Vec::new();
                    let mut u = a.FirstUnicastAddress.cast_const();
                    while !u.is_null() {
                        addresses.extend(ip((*u).Address.lpSockaddr).filter(crate::discovery::is_allowed_peer_host));
                        u = (*u).Next;
                    }
                    let mut gateways = Vec::new();
                    let mut g = a.FirstGatewayAddress.cast_const();
                    while !g.is_null() {
                        if let Some(IpAddr::V4(v4)) = ip((*g).Address.lpSockaddr) {
                            gateways.push(v4);
                        }
                        g = (*g).Next;
                    }
                    let gateway = crate::gateway::usable(gateways).first().copied();
                    let (medium, hardware) = driver(index).unwrap_or((0, false));
                    out.push(Adapter {
                        index,
                        name: text(a.FriendlyName),
                        description: text(a.Description),
                        kind: classify(a.IfType, medium, hardware),
                        is_up: a.OperStatus == IfOperStatusUp,
                        addresses,
                        gateway,
                        gateway_mac: gateway.and_then(|g| neighbour_mac(index, g)),
                    });
                }
            }
            return Some(out);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: u32, kind: AdapterKind, ip: &str, gateway: Option<&str>, mac: u8) -> Adapter {
        Adapter {
            index,
            name: format!("Adapter {index}"),
            description: String::new(),
            kind,
            is_up: true,
            addresses: vec![ip.parse().expect("ip")],
            gateway: gateway.map(|g| g.parse().expect("ip")),
            gateway_mac: (mac != 0).then_some([mac; 6]),
        }
    }

    #[test]
    fn only_real_ethernet_counts_as_a_cable() {
        assert_eq!(classify(6, 14, true), AdapterKind::Wired);
        assert_eq!(classify(6, 0, true), AdapterKind::Wired, "USB adapters may not say what they are");
        assert_eq!(classify(6, 14, false), AdapterKind::Other, "Hyper-V says it is Ethernet");
        assert_eq!(classify(6, 10, true), AdapterKind::Other, "Bluetooth network");
        assert_eq!(classify(6, 8, true), AdapterKind::Other, "mobile broadband");
        assert_eq!(classify(71, 9, true), AdapterKind::WiFi);
        assert_eq!(classify(71, 9, false), AdapterKind::Other, "Wi-Fi Direct");
        assert_eq!(classify(53, 0, false), AdapterKind::Other, "VPN");
        assert_eq!(classify(243, 8, true), AdapterKind::Other);
    }

    #[test]
    fn a_cable_needs_a_link_and_a_private_address() {
        let good = adapter(1, AdapterKind::Wired, "10.0.0.5", None, 0);
        assert!(good.is_usable_cable());
        assert!(!Adapter { is_up: false, ..good.clone() }.is_usable_cable());
        assert!(!Adapter { kind: AdapterKind::Other, ..good.clone() }.is_usable_cable());
        assert!(!adapter(1, AdapterKind::Wired, "169.254.3.4", None, 0).is_usable_cable());
        assert!(!adapter(1, AdapterKind::Wired, "fe80::1", None, 0).is_usable_cable());
    }

    #[test]
    fn picks_a_cable_on_the_network_of_the_wifi() {
        use AdapterKind::{Other, WiFi, Wired};
        let wifi = adapter(5, WiFi, "10.0.0.5", Some("10.0.0.1"), 1);
        let same = adapter(9, Wired, "10.0.0.6", Some("10.0.0.1"), 1);
        let twin = adapter(8, Wired, "10.0.0.7", Some("10.0.0.1"), 2);
        let unknown = adapter(7, Wired, "10.0.0.8", Some("10.0.0.1"), 0);
        let hyperv = adapter(4, Other, "172.16.0.1", None, 0);
        let pick = |list: &[&Adapter], primary| {
            let all: Vec<Adapter> = list.iter().map(|a| (*a).clone()).collect();
            pick_cable(&all, primary).map(|a| a.index)
        };
        assert_eq!(pick(&[&wifi, &same, &hyperv], Some(5)), Some(9));
        assert_eq!(pick(&[&wifi, &twin], Some(5)), None, "same address, another router");
        assert_eq!(pick(&[&wifi, &unknown], Some(5)), None, "can't tell");
        assert_eq!(pick(&[&wifi, &twin], Some(8)), Some(8), "Windows' own choice");
        assert_eq!(pick(&[&twin, &hyperv], None), Some(8), "the only network");
        assert_eq!(pick(&[&wifi, &hyperv], Some(5)), None);
        assert_eq!(pick(&[], None), None);
    }

    /// The socket option behind `set_cable_interface` (`bind_to` in the core's `dial.rs`): Windows
    /// takes the source address from the named adapter. Connecting a UDP socket sends nothing.
    #[cfg(windows)]
    #[test]
    #[ignore = "looks at this PC's own adapters"]
    fn live_a_socket_follows_the_named_adapter() {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{setsockopt, IPPROTO_IP, IP_UNICAST_IF};
        for a in list().expect("adapters").iter().filter(|a| a.is_up) {
            let Some(own) = a.lan_v4() else { continue };
            let socket = std::net::UdpSocket::bind("0.0.0.0:0").expect("socket");
            let index = a.index.to_be();
            // SAFETY: an open socket and a u32 with its size.
            let rc = unsafe {
                setsockopt(socket.as_raw_socket() as usize, IPPROTO_IP, IP_UNICAST_IF, (&index as *const u32).cast(), 4)
            };
            assert_eq!(rc, 0);
            let same = socket.connect("192.0.2.1:9").and_then(|()| socket.local_addr()).map(|l| l.ip() == IpAddr::V4(own));
            println!("#{} {:?} gateway={}: own source address {:?}", a.index, a.kind, a.gateway.is_some(), same.map_err(|e| e.kind()));
        }
    }

    /// Prints kinds and counts only, no names and no addresses.
    #[cfg(windows)]
    #[test]
    #[ignore = "looks at this PC's own adapters"]
    fn live_adapters_of_this_pc() {
        let all = list().expect("adapters");
        for a in &all {
            println!(
                "#{} {:?} up={} addresses={} gateway={} mac={}",
                a.index, a.kind, a.is_up, a.addresses.len(), a.gateway.is_some(), a.gateway_mac.is_some()
            );
        }
        let primary = primary_index();
        println!("primary {primary:?}, cable {:?}", pick_cable(&all, primary).map(|a| a.index));
        assert!(all.iter().any(|a| Some(a.index) == primary));
    }
}
