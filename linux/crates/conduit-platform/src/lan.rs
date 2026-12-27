//! LAN discovery of the paired phones and dial-candidate ordering (port of
//! `macos/Conduit/Helpers/LanEndpointHelpers.swift` and the Linux side of
//! `LanDiscoveryController`).
//!
//! - [`Discovery`] browses `_conduit._tcp.local.` with the pure-Rust `mdns-sd` responder (no
//!   avahi) once for every phone: services whose TXT says `v=3`, by their `id` (the peer id).
//! - [`order_endpoints`] merges mDNS answers, `sys.lan` reports, the last known host and the
//!   default gateway (the phone, when this machine is on its hotspot) into a validated,
//!   deduplicated list, then keeps only hosts on a directly connected subnet (audit F-19).
//! - [`default_gateway`] reads `/proc/net/route`; [`local_ipv4s`] uses `getifaddrs`.
//!
//! Every candidate is only something to dial: it still has to pass the paired v3 handshake.
//! Nothing here opens a socket to the phone.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;

/// The tunnel's control port on the phone.
pub const DEFAULT_PORT: u16 = 27777;
/// mDNS service type the phone advertises.
pub const SERVICE_TYPE: &str = "_conduit._tcp.local.";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EndpointCandidate {
    pub host: String,
    pub port: u16,
}

impl EndpointCandidate {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        EndpointCandidate { host: host.into(), port }
    }
}

// ---------------------------------------------------------------------------------------------
// Address policy
// ---------------------------------------------------------------------------------------------

fn strip_scope(host: &str) -> &str {
    let host = host.trim();
    host.split('%').next().unwrap_or("")
}

fn allowed_v4(ip: Ipv4Addr, allow_loopback: bool) -> bool {
    let [a, b, _, _] = ip.octets();
    match a {
        127 => allow_loopback,
        10 => true,
        172 => (16..=31).contains(&b),
        192 => b == 168,
        169 => b == 254,
        _ => false,
    }
}

fn allowed_v6(ip: Ipv6Addr, allow_loopback: bool) -> bool {
    let o = ip.octets();
    if o[..10].iter().all(|&x| x == 0) && o[10] == 0xFF && o[11] == 0xFF {
        return allowed_v4(Ipv4Addr::new(o[12], o[13], o[14], o[15]), allow_loopback);
    }
    if ip == Ipv6Addr::LOCALHOST {
        return allow_loopback;
    }
    // fc00::/7 ULA or fe80::/10 link-local.
    (o[0] & 0xFE) == 0xFC || (o[0] == 0xFE && (o[1] & 0xC0) == 0x80)
}

/// `true` iff `host` is an IP literal in RFC 1918 IPv4, IPv4 link-local, IPv6 ULA, IPv6
/// link-local (a `%scope` suffix is ignored), or loopback when `allow_loopback`.
pub fn is_allowed_peer_host(host: &str, allow_loopback: bool) -> bool {
    match strip_scope(host).parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => allowed_v4(v4, allow_loopback),
        Ok(IpAddr::V6(v6)) => allowed_v6(v6, allow_loopback),
        Err(_) => false,
    }
}

/// Strictly RFC 1918 IPv4 (`10/8`, `172.16/12`, `192.168/16`).
pub fn is_private_rfc1918_ipv4(host: &str) -> bool {
    match host.trim().parse::<Ipv4Addr>() {
        Ok(ip) => {
            let [a, b, _, _] = ip.octets();
            a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
        }
        Err(_) => false,
    }
}

// ---------------------------------------------------------------------------------------------
// TXT records
// ---------------------------------------------------------------------------------------------

/// Parses raw DNS-SD TXT bytes (`[len][key=value]...`); first occurrence of a key wins.
pub fn parse_txt_record(data: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut i = 0;
    while i < data.len() {
        let len = usize::from(data[i]);
        i += 1;
        if len == 0 {
            continue;
        }
        let Some(entry) = data.get(i..i + len) else { break };
        i += len;
        let Ok(entry) = std::str::from_utf8(entry) else { continue };
        if entry.is_empty() {
            continue;
        }
        let (k, v) = entry.split_once('=').unwrap_or((entry, ""));
        if !k.is_empty() {
            out.entry(k.to_owned()).or_insert_with(|| v.to_owned());
        }
    }
    out
}

/// Who a `_conduit._tcp` service says it is: the rotating tag only its own pairing recognises, or the
/// plain peer id an older phone app sends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Advert {
    pub id: Option<String>,
    pub tag: Option<String>,
}

/// Names the paired phone a rotating tag belongs to.
pub type TagOwner = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

impl Advert {
    const TAG_LEN: usize = 16;

    /// From TXT `v == "3"` with an `id` or a tag `t`.
    pub fn from_txt(txt: &HashMap<String, String>) -> Option<Advert> {
        if txt.get("v").map(String::as_str) != Some("3") {
            return None;
        }
        let id = txt.get("id").filter(|id| !id.is_empty()).cloned();
        let tag = txt.get("t").filter(|t| t.chars().count() == Self::TAG_LEN).cloned();
        (id.is_some() || tag.is_some()).then_some(Advert { id, tag })
    }

    fn peer(&self, owner: Option<&TagOwner>) -> Option<String> {
        let by_tag = self.tag.as_deref().zip(owner).and_then(|(t, owner)| owner(t));
        by_tag.or_else(|| self.id.clone())
    }
}

// ---------------------------------------------------------------------------------------------
// Candidate ordering
// ---------------------------------------------------------------------------------------------

/// One local IPv4 interface address with its netmask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSubnet {
    pub name: String,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
}

/// Inputs for [`order_endpoints`].
#[derive(Debug, Clone, Default)]
pub struct EndpointSources<'a> {
    pub is_paired: bool,
    /// Verified mDNS answers.
    pub mdns: &'a [EndpointCandidate],
    /// Addresses the phone reported over the authenticated session (`sys.lan`).
    pub reported: &'a [EndpointCandidate],
    pub last_known_host: Option<&'a str>,
    /// Default gateway of the Wi-Fi link (the phone when on its hotspot).
    pub gateway: Option<&'a str>,
    /// Port for `last_known_host` and `gateway`; 0 means [`DEFAULT_PORT`].
    pub default_port: u16,
    /// Addresses where another paired phone was seen: dialled only when this phone itself
    /// advertises them (addresses get reassigned). Each wrong key counts towards that phone's
    /// lockout of this computer.
    pub other_phones: &'a [String],
}

/// Prioritised, validated, deduplicated candidates (`LanEndpointHelpers.buildCandidates`):
/// mDNS (IPv4 before IPv6), then `sys.lan` reports, then the last known host, then always the
/// gateway (mDNS often goes quiet on Android hotspots).
pub fn build_candidates(src: &EndpointSources<'_>) -> Vec<EndpointCandidate> {
    if !src.is_paired {
        return Vec::new();
    }
    let port = if src.default_port == 0 { DEFAULT_PORT } else { src.default_port };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |host: &str, port: u16| {
        if port == 0 || !is_allowed_peer_host(host, false) {
            return;
        }
        let ep = EndpointCandidate::new(host.trim(), port);
        if seen.insert(ep.clone()) {
            out.push(ep);
        }
    };
    for ep in src.mdns.iter().filter(|e| !e.host.contains(':')) {
        push(&ep.host, ep.port);
    }
    for ep in src.mdns.iter().filter(|e| e.host.contains(':')) {
        push(&ep.host, ep.port);
    }
    for ep in src.reported {
        push(&ep.host, ep.port);
    }
    for h in [src.last_known_host, src.gateway].into_iter().flatten() {
        if !src.other_phones.iter().any(|o| o.trim() == h.trim()) {
            push(h, port);
        }
    }
    out
}

/// Name of the interface whose subnet contains `host`, longest prefix first; `None` when no
/// directly connected IPv4 subnet has it.
pub fn interface_containing(host: &str, subnets: &[LocalSubnet]) -> Option<String> {
    let h = u32::from(host.trim().parse::<Ipv4Addr>().ok()?);
    let mut best: Option<(&str, u32)> = None;
    for s in subnets {
        let ip = u32::from(s.ip);
        let mask = u32::from(s.netmask);
        if mask == 0 || (mask == u32::MAX && ip != h) || ip & mask != h & mask {
            continue;
        }
        let bits = mask.count_ones();
        if best.is_none_or(|(_, b)| bits > b) {
            best = Some((&s.name, bits));
        }
    }
    best.map(|(n, _)| n.to_owned())
}

/// The interface that carries a link to `host`: its own subnet's, the scope of a link-local address, or
/// the way out when the phone is behind a router.
pub fn interface_towards(host: &str, subnets: &[LocalSubnet], default_routes: &[DefaultRoute]) -> Option<String> {
    let scope = host.split_once('%').map(|(_, s)| s.trim_end_matches(']').to_owned());
    scope
        .filter(|s| !s.is_empty())
        .or_else(|| interface_containing(host, subnets))
        .or_else(|| default_routes.first().map(|r| r.interface.clone()))
}

/// What carries a link to `host` now.
pub fn link_kind(host: &str) -> InterfaceKind {
    interface_towards(host, &local_ipv4s(), &default_routes()).map_or(InterfaceKind::Other, |i| interface_kind(&i))
}

/// Only candidates on a directly connected subnet (audit F-19): a remembered RFC 1918 address
/// from a network this machine has left belongs to someone else's device. IPv6 literals pass
/// (link-scoped).
pub fn dialable_candidates(candidates: Vec<EndpointCandidate>, subnets: &[LocalSubnet]) -> Vec<EndpointCandidate> {
    candidates
        .into_iter()
        .filter(|c| c.host.contains(':') || interface_containing(&c.host, subnets).is_some())
        .collect()
}

/// [`build_candidates`] then [`dialable_candidates`]: the list to dial, in order.
pub fn order_endpoints(src: &EndpointSources<'_>, subnets: &[LocalSubnet]) -> Vec<EndpointCandidate> {
    dialable_candidates(build_candidates(src), subnets)
}

/// The tunnel runs to this machine's own gateway, i.e. it is on the phone's hotspot.
pub fn is_phone_hotspot_link(route_host: Option<&str>, gateway: Option<&str>) -> bool {
    let (Some(route), Some(gw)) = (route_host.map(str::trim), gateway.map(str::trim)) else { return false };
    !route.is_empty() && is_allowed_peer_host(route, false) && route == gw
}

/// This machine's Wi-Fi runs through the phone's hotspot (R-34): the gateway is one of the
/// phone's addresses (`sys.lan`, the route host, or the last known host).
pub fn desktop_is_on_phone_hotspot(
    gateway: Option<&str>,
    phone_hosts: &[String],
    route_host: Option<&str>,
    last_known_host: Option<&str>,
) -> bool {
    let Some(gw) = gateway.map(str::trim).filter(|g| !g.is_empty()) else { return false };
    if !is_allowed_peer_host(gw, false) {
        return false;
    }
    phone_hosts
        .iter()
        .map(String::as_str)
        .chain(route_host)
        .chain(last_known_host)
        .any(|h| h.trim() == gw)
}

// ---------------------------------------------------------------------------------------------
// Local interfaces
// ---------------------------------------------------------------------------------------------

/// Hardware class of a local interface (QR pairing badge, route label).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceKind {
    Wifi,
    Ethernet,
    /// Phone USB tethering (RNDIS / NCM).
    UsbTether,
    Bridge,
    Other,
}

impl InterfaceKind {
    pub fn label(self) -> &'static str {
        match self {
            InterfaceKind::Wifi => "Wi-Fi",
            InterfaceKind::Ethernet => "Ethernet",
            InterfaceKind::UsbTether => "USB tether",
            InterfaceKind::Bridge => "Bridge",
            InterfaceKind::Other => "LAN",
        }
    }
}

/// Classifies an interface from its name, whether sysfs marks it wireless, and its kernel
/// driver name. Pure, for tests.
pub fn classify_interface(name: &str, wireless: bool, driver: Option<&str>) -> InterfaceKind {
    if wireless || name.starts_with("wl") {
        return InterfaceKind::Wifi;
    }
    if matches!(driver, Some("rndis_host" | "cdc_ncm" | "cdc_ether" | "ipheth")) || name.starts_with("usb") {
        return InterfaceKind::UsbTether;
    }
    if name.starts_with("br") || name.starts_with("virbr") {
        return InterfaceKind::Bridge;
    }
    if name.starts_with("en") || name.starts_with("eth") {
        return InterfaceKind::Ethernet;
    }
    InterfaceKind::Other
}

/// Reads sysfs for `name` and classifies it.
pub fn interface_kind(name: &str) -> InterfaceKind {
    let base = Path::new("/sys/class/net").join(name);
    let wireless = base.join("wireless").exists() || base.join("phy80211").exists();
    let driver = std::fs::read_link(base.join("device/driver"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    classify_interface(name, wireless, driver.as_deref())
}

/// Virtual interfaces that never reach the phone.
fn is_virtual_name(name: &str) -> bool {
    const PREFIXES: [&str; 11] =
        ["lo", "docker", "veth", "virbr", "br-", "tun", "tap", "wg", "zt", "tailscale", "vmnet"];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

/// One ranked local address for hosting QR pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalInterfaceEndpoint {
    pub name: String,
    pub ip: Ipv4Addr,
    pub kind: InterfaceKind,
}

impl LocalInterfaceEndpoint {
    /// Badge such as `Wi-Fi (wlan0) · 192.168.1.20`.
    pub fn badge(&self) -> String {
        format!("{} ({}) · {}", self.kind.label(), self.name, self.ip)
    }
}

/// Ranks RFC 1918 IPv4 interfaces for QR pairing: Wi-Fi, Ethernet, USB tether, bridge, other.
/// Loopback, container and VPN interfaces and non-private addresses are dropped.
pub fn select_preferred_local_interfaces(entries: &[(String, Ipv4Addr, InterfaceKind)]) -> Vec<LocalInterfaceEndpoint> {
    let rank = |k: InterfaceKind| match k {
        InterfaceKind::Wifi => 0,
        InterfaceKind::Ethernet => 1,
        InterfaceKind::UsbTether => 2,
        InterfaceKind::Bridge => 3,
        InterfaceKind::Other => 4,
    };
    let mut ranked: Vec<&(String, Ipv4Addr, InterfaceKind)> = entries
        .iter()
        .filter(|(name, ip, _)| !name.is_empty() && !is_virtual_name(name) && is_private_rfc1918_ipv4(&ip.to_string()))
        .collect();
    ranked.sort_by(|a, b| (rank(a.2), &a.0, a.1).cmp(&(rank(b.2), &b.0, b.1)));
    ranked.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    ranked
        .into_iter()
        .map(|(name, ip, kind)| LocalInterfaceEndpoint { name: name.clone(), ip: *ip, kind: *kind })
        .collect()
}

/// Ranked QR pairing candidates for this machine.
pub fn pairing_interfaces() -> Vec<LocalInterfaceEndpoint> {
    let entries: Vec<(String, Ipv4Addr, InterfaceKind)> = local_ipv4s()
        .into_iter()
        .map(|s| {
            let kind = interface_kind(&s.name);
            (s.name, s.ip, kind)
        })
        .collect();
    select_preferred_local_interfaces(&entries)
}

/// Every up and running IPv4 interface address with its netmask (loopback included), from
/// `getifaddrs`.
pub fn local_ipv4s() -> Vec<LocalSubnet> {
    let mut out = Vec::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs initialises `head` on success; the list is freed below.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return out;
    }
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` is a node of the list from getifaddrs, valid until freeifaddrs.
        let ifa = unsafe { &*cur };
        cur = ifa.ifa_next;
        let flags = ifa.ifa_flags;
        if flags & (libc::IFF_UP as libc::c_uint) == 0 || flags & (libc::IFF_RUNNING as libc::c_uint) == 0 {
            continue;
        }
        let (Some(ip), Some(netmask)) = (sockaddr_v4(ifa.ifa_addr), sockaddr_v4(ifa.ifa_netmask)) else {
            continue;
        };
        if ifa.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string owned by the list.
        let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().into_owned();
        out.push(LocalSubnet { name, ip, netmask });
    }
    // SAFETY: `head` came from a successful getifaddrs and is freed exactly once.
    unsafe { libc::freeifaddrs(head) };
    out
}

fn sockaddr_v4(sa: *const libc::sockaddr) -> Option<Ipv4Addr> {
    if sa.is_null() {
        return None;
    }
    // SAFETY: `sa` is non-null and points at a sockaddr from getifaddrs; the family check
    // guarantees it is a sockaddr_in before the cast.
    unsafe {
        if i32::from((*sa).sa_family) != libc::AF_INET {
            return None;
        }
        let sin = &*(sa as *const libc::sockaddr_in);
        Some(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)))
    }
}

// ---------------------------------------------------------------------------------------------
// Default gateway
// ---------------------------------------------------------------------------------------------

/// An IPv4 default route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultRoute {
    pub interface: String,
    pub gateway: Ipv4Addr,
    pub metric: u32,
}

/// Default routes from `/proc/net/route` text, lowest metric first. The kernel prints each
/// address as the native-endian `u32` of its network-order bytes, so `to_ne_bytes` restores it.
pub fn parse_proc_net_route(text: &str) -> Vec<DefaultRoute> {
    const RTF_UP: u32 = 0x1;
    const RTF_GATEWAY: u32 = 0x2;
    let mut routes = Vec::new();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 8 {
            continue;
        }
        let hex = |s: &str| u32::from_str_radix(s, 16).ok();
        let (Some(dest), Some(gw), Some(flags), Some(metric), Some(mask)) =
            (hex(f[1]), hex(f[2]), hex(f[3]), f[6].parse::<u32>().ok(), hex(f[7]))
        else {
            continue;
        };
        if dest != 0 || mask != 0 || gw == 0 || flags & RTF_UP == 0 || flags & RTF_GATEWAY == 0 {
            continue;
        }
        routes.push(DefaultRoute {
            interface: f[0].to_owned(),
            gateway: Ipv4Addr::from(gw.to_ne_bytes()),
            metric,
        });
    }
    routes.sort_by_key(|r| r.metric);
    routes
}

/// All IPv4 default routes on this machine, lowest metric first.
pub fn default_routes() -> Vec<DefaultRoute> {
    std::fs::read_to_string("/proc/net/route").map(|t| parse_proc_net_route(&t)).unwrap_or_default()
}

/// The preferred IPv4 default gateway: a Wi-Fi interface's gateway first (the phone's hotspot
/// case), else the lowest-metric route. Only private (allowed peer) addresses are returned.
pub fn default_gateway() -> Option<Ipv4Addr> {
    let routes = default_routes();
    let usable = |r: &&DefaultRoute| is_allowed_peer_host(&r.gateway.to_string(), false);
    routes
        .iter()
        .filter(usable)
        .find(|r| interface_kind(&r.interface) == InterfaceKind::Wifi)
        .or_else(|| routes.iter().find(usable))
        .map(|r| r.gateway)
}

// ---------------------------------------------------------------------------------------------
// mDNS discovery
// ---------------------------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("mDNS: {0}")]
    Mdns(#[from] mdns_sd::Error),
    #[error("mDNS thread: {0}")]
    Thread(#[from] std::io::Error),
}

/// Every phone advertising itself, by peer id, with its endpoints (IPv4 first).
pub type Advertised = HashMap<String, Vec<EndpointCandidate>>;

struct Service {
    advert: Advert,
    /// Whose it is. Decided once: a tag that was right when it came stays right.
    peer: Option<String>,
    endpoints: Vec<EndpointCandidate>,
}

/// The advertising services by mDNS name (pure; fed by [`Discovery`]'s thread).
#[derive(Default)]
struct Services {
    by_name: HashMap<String, Service>,
    owner: Option<TagOwner>,
}

impl Services {
    fn resolved(&mut self, name: &str, advert: Option<Advert>, endpoints: Vec<EndpointCandidate>) {
        match advert {
            Some(advert) if !endpoints.is_empty() => {
                let peer = advert.peer(self.owner.as_ref());
                self.by_name.insert(name.to_owned(), Service { advert, peer, endpoints });
            }
            _ => {
                self.by_name.remove(name);
            }
        }
    }

    /// Phones were paired, unpaired, or their keys became readable.
    fn set_owner(&mut self, owner: TagOwner) {
        for s in self.by_name.values_mut() {
            s.peer = s.advert.peer(Some(&owner));
        }
        self.owner = Some(owner);
    }

    fn removed(&mut self, name: &str) {
        self.by_name.remove(name);
    }

    fn by_peer(&self) -> Advertised {
        let mut out = Advertised::new();
        for s in self.by_name.values() {
            if let Some(peer) = &s.peer {
                out.entry(peer.clone()).or_default().extend(s.endpoints.iter().cloned());
            }
        }
        for eps in out.values_mut() {
            eps.sort_by(|a, b| (a.host.contains(':'), &a.host, a.port).cmp(&(b.host.contains(':'), &b.host, b.port)));
            eps.dedup();
        }
        out
    }
}

/// A running `_conduit._tcp` browse. Dropping it stops the browse.
pub struct Discovery {
    phones: watch::Receiver<Advertised>,
    owner: Arc<Mutex<Option<TagOwner>>>,
    recheck: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    daemon: mdns_sd::ServiceDaemon,
}

impl Discovery {
    /// How long a phone has to answer [`recheck`](Self::recheck) before it counts as gone.
    pub const RECHECK_TIMEOUT: Duration = Duration::from_secs(3);

    /// Starts browsing for every phone that speaks this protocol; the caller looks up its own.
    pub fn start() -> Result<Discovery, DiscoveryError> {
        let daemon = mdns_sd::ServiceDaemon::new()?;
        let events = daemon.browse(SERVICE_TYPE)?;
        let (tx, rx) = watch::channel(Advertised::new());
        let stop = Arc::new(AtomicBool::new(false));
        let recheck = Arc::new(AtomicBool::new(false));
        let owner: Arc<Mutex<Option<TagOwner>>> = Arc::default();
        let (stop_flag, recheck_flag, daemon2) = (Arc::clone(&stop), Arc::clone(&recheck), daemon.clone());
        let new_owner = Arc::clone(&owner);
        std::thread::Builder::new().name("conduit-mdns".into()).spawn(move || {
            let mut services = Services::default();
            while !stop_flag.load(Ordering::Relaxed) {
                if recheck_flag.swap(false, Ordering::Relaxed) {
                    for name in services.by_name.keys() {
                        let _ = daemon2.verify(name.clone(), Self::RECHECK_TIMEOUT);
                    }
                }
                let owner = new_owner.lock().unwrap_or_else(PoisonError::into_inner).take();
                let rematched = owner.is_some();
                if let Some(owner) = owner {
                    services.set_owner(owner);
                }
                match events.recv_timeout(Duration::from_millis(500)) {
                    Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                        let txt: HashMap<String, String> = ["v", "id", "t"]
                            .iter()
                            .filter_map(|k| info.get_property_val_str(k).map(|v| ((*k).to_owned(), v.to_owned())))
                            .collect();
                        let eps = resolved_endpoints(info.get_addresses().iter().copied(), info.get_port());
                        services.resolved(info.get_fullname(), Advert::from_txt(&txt), eps);
                    }
                    Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, fullname)) => services.removed(&fullname),
                    Err(_) if events.is_disconnected() => break,
                    _ if !rematched => continue,
                    _ => {}
                }
                let now = services.by_peer();
                tx.send_if_modified(|cur| {
                    let changed = *cur != now;
                    if changed {
                        *cur = now;
                    }
                    changed
                });
            }
        })?;
        Ok(Discovery { phones: rx, owner, recheck, stop, daemon })
    }

    /// Asks every phone seen so far whether it is still there; the ones that stay silent for
    /// [`RECHECK_TIMEOUT`](Self::RECHECK_TIMEOUT) are dropped. A phone that just left the network
    /// would otherwise be listed until its records expire, two minutes later.
    pub fn recheck(&self) {
        self.recheck.store(true, Ordering::Relaxed);
    }

    /// Who the rotating tags belong to from now on; also decides about the services seen already.
    pub fn set_owner(&self, owner: TagOwner) {
        self.owner.lock().unwrap_or_else(PoisonError::into_inner).replace(owner);
    }

    /// The phones advertising themselves right now.
    pub fn phones(&self) -> Advertised {
        self.phones.borrow().clone()
    }

    /// A receiver that wakes on every change.
    pub fn subscribe(&self) -> watch::Receiver<Advertised> {
        self.phones.clone()
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        // The thread notices within 500 ms; a UI thread never waits for it.
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        let _ = self.daemon.shutdown();
    }
}

/// Where the phone's Wireless debugging listens, as `<ipv4>:<port>`: looks for `timeout` for the
/// `_adb-tls-connect._tcp` service whose name `is_phone` recognises. The address is the one the
/// session already runs to when that is on a connected network, else the advertised one. A phone can
/// be announced twice, once with a port that is dead: only one that answers is returned. Blocking.
pub fn find_wireless_debugging(
    session_host: &str,
    timeout: Duration,
    is_phone: impl Fn(&str) -> bool,
) -> Result<Option<String>, DiscoveryError> {
    const TYPE: &str = "_adb-tls-connect._tcp.local.";
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let events = daemon.browse(TYPE)?;
    let end = std::time::Instant::now() + timeout;
    let mut found = None;
    let mut dead = Vec::new();
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        match events.recv_timeout(left) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                let name = info.get_fullname().trim_end_matches('.').trim_end_matches(".local");
                if is_phone(name) {
                    let ips: Vec<Ipv4Addr> = info.get_addresses().iter().filter_map(|a| match a {
                        IpAddr::V4(v4) => Some(*v4),
                        IpAddr::V6(_) => None,
                    }).collect();
                    let address = wireless_debugging_address(session_host, &ips, info.get_port(), &local_ipv4s());
                    let Some(address) = address.filter(|a| !dead.contains(a)) else { continue };
                    if answers(&address) {
                        found = Some(address);
                        break;
                    }
                    dead.push(address);
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}

/// Whether anything listens at `<ipv4>:<port>`.
fn answers(address: &str) -> bool {
    address.parse().is_ok_and(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok())
}

fn wireless_debugging_address(session_host: &str, advertised: &[Ipv4Addr], port: u16, subnets: &[LocalSubnet]) -> Option<String> {
    let near = |h: &str| is_private_rfc1918_ipv4(h) && interface_containing(h, subnets).is_some();
    let host = Some(session_host.to_owned())
        .into_iter()
        .chain(advertised.iter().map(Ipv4Addr::to_string))
        .find(|h| near(h))?;
    (port != 0).then(|| format!("{host}:{port}"))
}

/// Allowed addresses of a resolved service. IPv6 link-local answers are dropped: without the
/// interface scope (which the resolver does not report) they cannot be dialled.
pub fn resolved_endpoints(addrs: impl IntoIterator<Item = IpAddr>, port: u16) -> Vec<EndpointCandidate> {
    if port == 0 {
        return Vec::new();
    }
    addrs
        .into_iter()
        .filter(|a| match a {
            IpAddr::V4(v4) => allowed_v4(*v4, false),
            IpAddr::V6(v6) => allowed_v6(*v6, false) && (v6.segments()[0] & 0xFFC0) != 0xFE80,
        })
        .map(|a| EndpointCandidate::new(a.to_string(), port))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(h: &str, p: u16) -> EndpointCandidate {
        EndpointCandidate::new(h, p)
    }

    #[test]
    fn peer_host_policy() {
        for ok in ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.43.1", "169.254.1.1", "fd00::1", "fe80::1%wlan0", "::ffff:192.168.1.1"] {
            assert!(is_allowed_peer_host(ok, false), "{ok}");
        }
        for bad in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "127.0.0.1", "::1", "2001:db8::1", "phone.local", "", "::ffff:8.8.8.8"] {
            assert!(!is_allowed_peer_host(bad, false), "{bad}");
        }
        assert!(is_allowed_peer_host("127.0.0.1", true));
        assert!(is_allowed_peer_host("::1", true));
        assert!(is_private_rfc1918_ipv4(" 10.0.0.1 "));
        assert!(!is_private_rfc1918_ipv4("169.254.0.1"));
    }

    #[test]
    fn txt_parsing_and_matching() {
        let mut raw = vec![3u8];
        raw.extend_from_slice(b"v=3");
        raw.push(0);
        raw.push(7);
        raw.extend_from_slice(b"id=peer");
        raw.push(5);
        raw.extend_from_slice(b"v=999");
        raw.push(4);
        raw.extend_from_slice(b"flag");
        raw.push(50); // truncated entry ends parsing
        raw.extend_from_slice(b"x");
        let txt = parse_txt_record(&raw);
        assert_eq!(txt["v"], "3");
        assert_eq!(txt["id"], "peer");
        assert_eq!(txt["flag"], "");
        assert_eq!(Advert::from_txt(&txt), Some(by_id("peer")));
        let txt = |v: &str, key: &str, value: &str| {
            Advert::from_txt(&HashMap::from([("v".to_owned(), v.to_owned()), (key.to_owned(), value.to_owned())]))
        };
        assert_eq!(txt("2", "id", "peer"), None);
        assert_eq!(txt("3", "id", ""), None);
        assert_eq!(txt("3", "t", TAG), Some(by_tag(TAG)));
        assert_eq!(txt("3", "t", "short"), None);
    }

    #[test]
    fn candidate_order_and_dedup() {
        let mdns = [ep("fd00::5", 27777), ep("192.168.43.10", 27777), ep("8.8.8.8", 27777), ep("10.0.0.2", 0)];
        let reported = [ep("192.168.43.10", 27777), ep("10.0.0.7", 27777)];
        let src = EndpointSources {
            is_paired: true,
            mdns: &mdns,
            reported: &reported,
            last_known_host: Some(" 192.168.1.50 "),
            gateway: Some("192.168.43.1"),
            default_port: 0,
            other_phones: &[],
        };
        assert_eq!(
            build_candidates(&src),
            vec![
                ep("192.168.43.10", 27777),
                ep("fd00::5", 27777),
                ep("10.0.0.7", 27777),
                ep("192.168.1.50", 27777),
                ep("192.168.43.1", 27777),
            ]
        );
        // The hotspot belongs to another paired phone: never offered this phone's key.
        let others = ["192.168.43.1".to_owned(), "192.168.43.10".to_owned()];
        let hosts: Vec<String> = build_candidates(&EndpointSources { other_phones: &others, ..src.clone() })
            .into_iter()
            .map(|e| e.host)
            .collect();
        assert_eq!(hosts, ["192.168.43.10", "fd00::5", "10.0.0.7", "192.168.1.50"], "its own advertisement wins");
        let unpaired = EndpointSources { is_paired: false, ..src.clone() };
        assert!(build_candidates(&unpaired).is_empty());

        // Only the hotspot subnet is connected: the old home address and 10.x drop out.
        let subnets = [
            LocalSubnet { name: "wlan0".into(), ip: "192.168.43.77".parse().unwrap(), netmask: "255.255.255.0".parse().unwrap() },
            LocalSubnet { name: "lo".into(), ip: Ipv4Addr::LOCALHOST, netmask: "255.0.0.0".parse().unwrap() },
        ];
        assert_eq!(
            order_endpoints(&src, &subnets),
            vec![ep("192.168.43.10", 27777), ep("fd00::5", 27777), ep("192.168.43.1", 27777)]
        );
    }

    #[test]
    fn longest_prefix_wins() {
        let subnets = [
            LocalSubnet { name: "eth0".into(), ip: "10.0.0.5".parse().unwrap(), netmask: "255.0.0.0".parse().unwrap() },
            LocalSubnet { name: "usb0".into(), ip: "10.42.0.5".parse().unwrap(), netmask: "255.255.255.0".parse().unwrap() },
            LocalSubnet { name: "p2p".into(), ip: "10.9.9.9".parse().unwrap(), netmask: "255.255.255.255".parse().unwrap() },
        ];
        assert_eq!(interface_containing("10.42.0.1", &subnets).as_deref(), Some("usb0"));
        assert_eq!(interface_containing("10.1.1.1", &subnets).as_deref(), Some("eth0"));
        assert_eq!(interface_containing("10.9.9.9", &subnets).as_deref(), Some("p2p"));
        assert_eq!(interface_containing("192.168.0.1", &subnets), None);
        assert_eq!(interface_containing("fd00::1", &subnets), None);
    }

    #[test]
    fn hotspot_checks() {
        assert!(is_phone_hotspot_link(Some("192.168.43.1"), Some("192.168.43.1")));
        assert!(!is_phone_hotspot_link(Some("192.168.43.1"), Some("192.168.43.2")));
        assert!(!is_phone_hotspot_link(Some("8.8.8.8"), Some("8.8.8.8")));
        assert!(!is_phone_hotspot_link(None, Some("192.168.43.1")));
        let hosts = vec!["10.0.0.1".to_owned(), "192.168.43.1".to_owned()];
        assert!(desktop_is_on_phone_hotspot(Some("192.168.43.1"), &hosts, None, None));
        assert!(desktop_is_on_phone_hotspot(Some("192.168.1.1"), &[], None, Some("192.168.1.1")));
        assert!(!desktop_is_on_phone_hotspot(Some("192.168.1.1"), &hosts, Some("10.0.0.1"), None));
        assert!(!desktop_is_on_phone_hotspot(None, &hosts, None, None));
    }

    #[test]
    fn proc_net_route_parsing() {
        let text = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
            eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
            wlan0\t00000000\t012BA8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
            wlan0\t002BA8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n\
            tun0\t00000000\t00000000\t0001\t0\t0\t50\t00000000\t0\t0\t0\n";
        let routes = parse_proc_net_route(text);
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0], DefaultRoute { interface: "eth0".into(), gateway: Ipv4Addr::new(192, 168, 1, 1), metric: 100 });
        assert_eq!(routes[1].gateway, Ipv4Addr::new(192, 168, 43, 1));
        assert!(parse_proc_net_route("").is_empty());
    }

    #[test]
    fn the_interface_that_carries_a_link() {
        let net = |name: &str, ip: &str| LocalSubnet { name: name.into(), ip: ip.parse().unwrap(), netmask: "255.255.255.0".parse().unwrap() };
        let nets = [net("wlan0", "192.168.0.5"), net("usb0", "10.42.0.2")];
        let out = [DefaultRoute { interface: "enp3s0".into(), gateway: "192.168.7.1".parse().unwrap(), metric: 100 }];
        let towards = |host: &str| interface_towards(host, &nets, &out);
        assert_eq!(towards("192.168.0.77").as_deref(), Some("wlan0"));
        assert_eq!(towards("10.42.0.129").as_deref(), Some("usb0"));
        assert_eq!(towards("10.99.3.4").as_deref(), Some("enp3s0"), "behind a router");
        assert_eq!(towards("fe80::1%usb0").as_deref(), Some("usb0"));
        assert_eq!(interface_towards("fe80::1", &nets, &[]), None);
    }

    #[test]
    fn interface_classification_and_ranking() {
        assert_eq!(classify_interface("wlp2s0", false, None), InterfaceKind::Wifi);
        assert_eq!(classify_interface("eno1", true, None), InterfaceKind::Wifi);
        assert_eq!(classify_interface("enp0s20f0u1", false, Some("rndis_host")), InterfaceKind::UsbTether);
        assert_eq!(classify_interface("usb0", false, None), InterfaceKind::UsbTether);
        assert_eq!(classify_interface("enp3s0", false, Some("r8169")), InterfaceKind::Ethernet);
        assert_eq!(classify_interface("br0", false, None), InterfaceKind::Bridge);

        let entries = vec![
            ("docker0".to_owned(), Ipv4Addr::new(172, 17, 0, 1), InterfaceKind::Other),
            ("enp3s0".to_owned(), Ipv4Addr::new(192, 168, 1, 9), InterfaceKind::Ethernet),
            ("wlan0".to_owned(), Ipv4Addr::new(192, 168, 43, 7), InterfaceKind::Wifi),
            ("wlan0".to_owned(), Ipv4Addr::new(192, 168, 43, 7), InterfaceKind::Wifi),
            ("tailscale0".to_owned(), Ipv4Addr::new(100, 100, 1, 1), InterfaceKind::Other),
            ("lo".to_owned(), Ipv4Addr::LOCALHOST, InterfaceKind::Other),
            ("usb0".to_owned(), Ipv4Addr::new(10, 42, 0, 2), InterfaceKind::UsbTether),
            ("eth1".to_owned(), Ipv4Addr::new(8, 8, 8, 8), InterfaceKind::Ethernet),
        ];
        let ranked = select_preferred_local_interfaces(&entries);
        let names: Vec<&str> = ranked.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["wlan0", "enp3s0", "usb0"]);
        assert_eq!(ranked[0].badge(), "Wi-Fi (wlan0) · 192.168.43.7");
    }

    #[test]
    fn wireless_debugging_is_dialled_on_a_connected_network_only() {
        let subnets = [LocalSubnet { name: "wlan0".into(), ip: "192.168.0.5".parse().unwrap(), netmask: "255.255.255.0".parse().unwrap() }];
        let at = |session: &str, seen: &[&str], port| {
            let seen: Vec<Ipv4Addr> = seen.iter().map(|a| a.parse().unwrap()).collect();
            wireless_debugging_address(session, &seen, port, &subnets)
        };
        assert_eq!(at("192.168.0.9", &["10.0.0.1"], 41235).as_deref(), Some("192.168.0.9:41235"));
        // The session runs through a router: the phone's Wi-Fi address on this network counts.
        assert_eq!(at("10.20.30.40", &["10.0.0.1", "192.168.0.9"], 41235).as_deref(), Some("192.168.0.9:41235"));
        assert_eq!(at("10.20.30.40", &["10.0.0.1", "8.8.8.8"], 41235), None);
        assert_eq!(at("192.168.0.9", &[], 0), None);
    }

    #[test]
    fn a_dead_port_does_not_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        assert!(answers(&address));
        drop(listener);
        assert!(!answers(&address));
        assert!(!answers("not an address"));
    }

    #[test]
    fn resolved_endpoint_filter() {
        let addrs: Vec<IpAddr> = vec![
            "192.168.43.1".parse().unwrap(),
            "fe80::1".parse().unwrap(),
            "fd12::1".parse().unwrap(),
            "1.1.1.1".parse().unwrap(),
        ];
        assert_eq!(resolved_endpoints(addrs.clone(), 27777), vec![ep("192.168.43.1", 27777), ep("fd12::1", 27777)]);
        assert!(resolved_endpoints(addrs, 0).is_empty());
    }

    const TAG: &str = "00112233aabbccdd";

    fn by_id(id: &str) -> Advert {
        Advert { id: Some(id.into()), tag: None }
    }

    fn by_tag(tag: &str) -> Advert {
        Advert { id: None, tag: Some(tag.into()) }
    }

    fn owned_by(peer: &'static str) -> TagOwner {
        Arc::new(move |t| (t == TAG).then(|| peer.to_owned()))
    }

    #[test]
    fn a_rotating_tag_names_the_phone_once_its_key_is_known() {
        let mut s = Services::default();
        s.resolved("A._conduit", Some(by_tag(TAG)), vec![ep("10.0.0.2", 27777)]);
        s.resolved("B._conduit", Some(by_tag("ffffffffffffffff")), vec![ep("10.0.0.3", 27777)]);
        assert!(s.by_peer().is_empty(), "no key yet");
        // The key was read after the phone was seen.
        s.set_owner(owned_by("peer-a"));
        assert_eq!(s.by_peer(), Advertised::from([("peer-a".to_owned(), vec![ep("10.0.0.2", 27777)])]));
        // The next tag comes under a new name, before the old one is withdrawn.
        s.resolved("A2._conduit", Some(by_tag(TAG)), vec![ep("10.0.0.2", 27777)]);
        s.removed("A._conduit");
        assert_eq!(s.by_peer()["peer-a"], [ep("10.0.0.2", 27777)]);
        // Unpaired: it is a stranger again.
        s.set_owner(Arc::new(|_| None));
        assert!(s.by_peer().is_empty());
    }

    #[test]
    fn one_browse_serves_every_phone() {
        let mut s = Services::default();
        s.resolved("A._conduit", Some(by_id("peer-a")), vec![ep("fd00::5", 27777), ep("10.0.0.2", 27777)]);
        s.resolved("B._conduit", Some(by_id("peer-b")), vec![ep("10.0.0.3", 27777)]);
        s.resolved("old._conduit", None, vec![ep("10.0.0.4", 27777)]);
        assert_eq!(s.by_peer().len(), 2);
        assert_eq!(s.by_peer()["peer-a"], [ep("10.0.0.2", 27777), ep("fd00::5", 27777)]);
        // A new address replaces the old one; a service without an address is not reachable.
        s.resolved("B._conduit", Some(by_id("peer-b")), vec![ep("10.0.0.9", 27777)]);
        assert_eq!(s.by_peer()["peer-b"], [ep("10.0.0.9", 27777)]);
        s.resolved("B._conduit", Some(by_id("peer-b")), Vec::new());
        assert!(!s.by_peer().contains_key("peer-b"));
        s.removed("A._conduit");
        assert!(s.by_peer().is_empty());
    }
}
