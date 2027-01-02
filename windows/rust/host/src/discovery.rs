//! Finding the paired phones on the local network, and the order in which their addresses are
//! dialled (same rules as `linux/crates/conduit-platform/src/lan.rs`; keep both alike).
//!
//! The phone advertises `_conduit._tcp` with TXT `v=3` and `t=<tag>`. The tag changes every 15
//! minutes and only its own pairing recognises it; `conduit_protocol::ble` does that. Phone apps
//! from before that send their plain id as `id=`. This PC only listens and never advertises.
//!
//! Every address found is only something to dial: the paired v3 handshake still decides.

use conduit_protocol::ble::{BleKeys, BLE_VERSION};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::watch;

pub const SERVICE_TYPE: &str = "_conduit._tcp.local.";
/// The phone's control port.
pub const DEFAULT_PORT: u16 = 27777;

/// RFC 1918 / link-local IPv4, or ULA / link-local IPv6. Never loopback, CGNAT or public.
pub fn is_allowed_peer_host(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => crate::lan::is_private_v4(*v4) || v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00 || is_link_local_v6(ip),
    }
}

fn is_link_local_v6(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80)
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

fn on_local_subnet(ip: &IpAddr, subnets: &[(Ipv4Addr, Ipv4Addr)]) -> bool {
    match ip {
        IpAddr::V4(v4) => subnets.iter().any(|(a, m)| {
            let mask = u32::from(*m);
            // /0 would match everything; a VPN's /32 is only itself.
            mask != 0 && u32::from(*a) & mask == u32::from(*v4) & mask
        }),
        IpAddr::V6(_) => true,
    }
}

// --- Whose advert is it ----------------------------------------------------------------------

/// What recognises the paired phones: phone id and the keys derived from its session secret.
/// The keys are wiped when the last copy goes.
#[derive(Clone, Default)]
pub struct Links(Vec<(String, Arc<BleKeys>)>);

impl Links {
    /// Phones whose secret does not have the right size are left out.
    pub fn new<'a>(phones: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Self {
        let keys = |(id, secret): (&str, &[u8])| Some((id.to_string(), Arc::new(BleKeys::derive(secret).ok()?)));
        Self(phones.into_iter().filter_map(keys).collect())
    }

    /// Reads every saved pairing.
    pub fn from_saved() -> Result<Self, crate::creds::CredError> {
        let mut out = Self::default();
        for id in crate::creds::phones()? {
            // One damaged entry must not hide the other phones.
            if let Ok(Some(c)) = crate::creds::load_phone(&id) {
                out.0.extend(Self::new([(id.as_str(), c.session_key.as_slice())]).0);
            }
        }
        Ok(out)
    }

    pub fn keys_of(&self, phone: &str) -> Option<Arc<BleKeys>> {
        self.0.iter().find(|(id, _)| id == phone).map(|(_, k)| Arc::clone(k))
    }

    fn owner_of_tag(&self, tag: &str) -> Option<&str> {
        let now = unix_now();
        self.0.iter().find(|(_, k)| k.matches_mdns_tag(tag, now)).map(|(id, _)| id.as_str())
    }
}

pub(crate) fn unix_now() -> u64 {
    std::time::UNIX_EPOCH.elapsed().map(|d| d.as_secs()).unwrap_or(0)
}

/// Whether Bluetooth service data (`version | token`) is the phone of `keys`.
pub(crate) fn is_phone(service_data: &[u8], keys: &BleKeys) -> bool {
    matches!(service_data.split_first(), Some((&BLE_VERSION, token)) if keys.matches(token, unix_now()))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Advert {
    id: Option<String>,
    tag: Option<String>,
}

impl Advert {
    fn from_txt<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Option<Self> {
        if get("v") != Some("3") {
            return None;
        }
        let id = get("id").filter(|s| !s.is_empty()).map(str::to_string);
        let tag = get("t").filter(|t| t.len() == 16).map(str::to_string);
        (id.is_some() || tag.is_some()).then_some(Self { id, tag })
    }

    fn phone(&self, links: &Links) -> Option<String> {
        let by_tag = self.tag.as_deref().and_then(|t| links.owner_of_tag(t)).map(str::to_string);
        // A plain id counts for paired phones only.
        by_tag.or_else(|| self.id.clone().filter(|id| links.keys_of(id).is_some()))
    }
}

pub type HostPort = (IpAddr, u16);

/// The paired phones that advertise themselves, by phone id, IPv4 addresses first.
pub type Advertised = HashMap<String, Vec<HostPort>>;

struct Service {
    advert: Advert,
    /// Decided once: a tag that was right when it came stays right.
    phone: Option<String>,
    hosts: Vec<HostPort>,
}

/// The advertising services by mDNS name.
#[derive(Default)]
struct Services {
    by_name: HashMap<String, Service>,
    links: Links,
}

impl Services {
    fn resolved(&mut self, name: &str, advert: Option<Advert>, hosts: Vec<HostPort>) {
        match advert {
            Some(advert) if !hosts.is_empty() => {
                let phone = advert.phone(&self.links);
                self.by_name.insert(name.to_string(), Service { advert, phone, hosts });
            }
            _ => {
                self.by_name.remove(name);
            }
        }
    }

    fn set_links(&mut self, links: Links) {
        for s in self.by_name.values_mut() {
            s.phone = s.advert.phone(&links);
        }
        self.links = links;
    }

    fn by_phone(&self) -> Advertised {
        let mut out = Advertised::new();
        for s in self.by_name.values() {
            if let Some(phone) = &s.phone {
                out.entry(phone.clone()).or_default().extend(&s.hosts);
            }
        }
        for hosts in out.values_mut() {
            hosts.sort_by_key(|(ip, port)| (ip.is_ipv6(), *ip, *port));
            hosts.dedup();
        }
        out
    }
}

/// Link-local IPv6 answers are left out: they can't be dialled without naming the adapter.
fn is_dialable(ip: &IpAddr) -> bool {
    is_allowed_peer_host(ip) && !is_link_local_v6(ip)
}

// --- Browsing --------------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("network discovery: {0}")]
    Mdns(#[from] mdns_sd::Error),
    #[error("network discovery: {0}")]
    Thread(#[from] std::io::Error),
}

/// A running search on all networks. Dropping it ends it.
pub struct Browser {
    phones: watch::Receiver<Advertised>,
    new_links: Arc<Mutex<Option<Links>>>,
    recheck: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    daemon: mdns_sd::ServiceDaemon,
}

impl Browser {
    pub fn start(links: Links) -> Result<Self, DiscoveryError> {
        Self::start_with(mdns_sd::ServiceDaemon::new()?, links, is_dialable)
    }

    fn start_with(daemon: mdns_sd::ServiceDaemon, links: Links, accept: fn(&IpAddr) -> bool) -> Result<Self, DiscoveryError> {
        let events = daemon.browse(SERVICE_TYPE)?;
        let (tx, phones) = watch::channel(Advertised::new());
        let browser = Self { phones, new_links: Arc::default(), recheck: Arc::default(), stop: Arc::default(), daemon };
        let (new_links, recheck) = (Arc::clone(&browser.new_links), Arc::clone(&browser.recheck));
        let (stop, daemon) = (Arc::clone(&browser.stop), browser.daemon.clone());
        std::thread::Builder::new().name("conduit-mdns".into()).spawn(move || {
            let mut services = Services { links, ..Services::default() };
            while !stop.load(Ordering::Relaxed) {
                if recheck.swap(false, Ordering::Relaxed) {
                    for name in services.by_name.keys() {
                        let _ = daemon.verify(name.clone(), Self::RECHECK_TIMEOUT);
                    }
                }
                if let Some(links) = new_links.lock().unwrap_or_else(PoisonError::into_inner).take() {
                    services.set_links(links);
                }
                match events.recv_timeout(Duration::from_millis(500)) {
                    Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                        let port = info.get_port();
                        let ips = info.get_addresses().iter().map(|a| a.to_ip_addr());
                        let hosts = ips.filter(|ip| port != 0 && accept(ip)).map(|ip| (ip, port)).collect();
                        services.resolved(info.get_fullname(), Advert::from_txt(|k| info.get_property_val_str(k)), hosts);
                    }
                    Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, name)) => {
                        services.by_name.remove(&name);
                    }
                    Err(_) if events.is_disconnected() => break,
                    _ => {}
                }
                let now = services.by_phone();
                tx.send_if_modified(|cur| {
                    let changed = *cur != now;
                    if changed {
                        *cur = now;
                    }
                    changed
                });
            }
        })?;
        Ok(browser)
    }

    /// How long a phone has to answer [`Self::recheck`] before it counts as gone.
    const RECHECK_TIMEOUT: Duration = Duration::from_secs(3);

    /// Asks the phones seen so far whether they are still there; otherwise one that left the
    /// network stays listed for another two minutes.
    pub fn recheck(&self) {
        self.recheck.store(true, Ordering::Relaxed);
    }

    /// Phones were paired or unpaired.
    pub fn set_links(&self, links: Links) {
        self.new_links.lock().unwrap_or_else(PoisonError::into_inner).replace(links);
    }

    /// The current list, and a wake-up on every change.
    pub fn subscribe(&self) -> watch::Receiver<Advertised> {
        self.phones.clone()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The thread notices within 500 ms; nobody waits for it.
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        let _ = self.daemon.shutdown();
    }
}

// --- What to dial, in order ------------------------------------------------------------------

/// Where an address came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Mdns,
    /// The phone said so itself over the authenticated session (`sys.lan`).
    Reported,
    LastKnown,
    /// This PC's Wi-Fi gateway: the phone, when the PC is on its hotspot.
    Gateway,
    /// Behind this PC's router(s), see [`crate::upstream`].
    Upstream,
    /// The phone said so itself over Bluetooth.
    Bluetooth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub ip: IpAddr,
    pub port: u16,
    pub source: Source,
}

/// Everything known about where the phone in use may be.
#[derive(Debug, Clone, Default)]
pub struct Sources<'a> {
    pub mdns: &'a [HostPort],
    pub reported: &'a [HostPort],
    pub bluetooth: &'a [HostPort],
    pub last_known: Option<IpAddr>,
    pub gateways: &'a [Ipv4Addr],
    pub hops: &'a [Ipv4Addr],
    /// Where other paired phones were seen. This phone's key would count as a wrong one there and
    /// lock this PC out after a few, so only an address that this phone itself names is dialled.
    pub other_phones: &'a [IpAddr],
    /// More than one phone is paired, and this one is not known to be behind the router.
    pub hops_uncertain: bool,
}

/// The addresses to dial, best first, each once. Own networks only, except for the hops and what
/// the phone said over Bluetooth, which may be private IPv4 anywhere behind the router.
pub fn endpoints(src: &Sources<'_>, subnets: &[(Ipv4Addr, Ipv4Addr)]) -> Vec<Endpoint> {
    let mut out: Vec<Endpoint> = Vec::new();
    let mut add = |(ip, port): HostPort, source: Source| {
        if port != 0 && !out.iter().any(|e| (e.ip, e.port) == (ip, port)) {
            out.push(Endpoint { ip, port, source });
        }
    };
    // A remembered address from a network this PC has left is somebody else's device.
    let near = |ip: &IpAddr| is_allowed_peer_host(ip) && !is_link_local_v6(ip) && on_local_subnet(ip, subnets);
    let (v4, v6): (Vec<&HostPort>, Vec<&HostPort>) = src.mdns.iter().partition(|(ip, _)| ip.is_ipv4());
    for hp in v4.into_iter().chain(v6).filter(|(ip, _)| near(ip)) {
        add(*hp, Source::Mdns);
    }
    for hp in src.reported.iter().filter(|(ip, _)| near(ip)) {
        add(*hp, Source::Reported);
    }
    let guesses = src.last_known.map(|ip| (ip, Source::LastKnown)).into_iter();
    for (ip, source) in guesses.chain(src.gateways.iter().map(|g| (IpAddr::V4(*g), Source::Gateway))) {
        if near(&ip) && !src.other_phones.contains(&ip) {
            add((ip, DEFAULT_PORT), source);
        }
    }
    let private = |ip: &IpAddr| matches!(ip, IpAddr::V4(v4) if crate::lan::is_private_v4(*v4));
    for hp in src.bluetooth.iter().filter(|(ip, _)| private(ip)) {
        add(*hp, Source::Bluetooth);
    }
    let named = |ip: &IpAddr| src.mdns.iter().chain(src.reported).chain(src.bluetooth).any(|(h, _)| h == ip);
    for hop in src.hops.iter().map(|h| IpAddr::V4(*h)) {
        if private(&hop) && (named(&hop) || !(src.hops_uncertain || src.other_phones.contains(&hop))) {
            add((hop, DEFAULT_PORT), Source::Upstream);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::ble::ble_slot;

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("ip")
    }

    fn hp(s: &str) -> HostPort {
        (ip(s), DEFAULT_PORT)
    }

    fn links() -> Links {
        Links::new([("phone-a", &[7u8; 32][..]), ("phone-b", &[8; 32]), ("damaged", &[1; 5])])
    }

    fn tag(key: u8) -> String {
        BleKeys::derive(&[key; 32]).expect("keys").mdns_tag(ble_slot(unix_now()))
    }

    fn advert(txt: &[(&str, &str)]) -> Option<Advert> {
        Advert::from_txt(|k| txt.iter().find(|(n, _)| *n == k).map(|(_, v)| *v))
    }

    #[test]
    fn recognises_phones_by_their_changing_tag() {
        let phone = |txt: &[(&str, &str)]| advert(txt).and_then(|a| a.phone(&links()));
        assert_eq!(phone(&[("v", "3"), ("t", &tag(7))]).as_deref(), Some("phone-a"));
        assert_eq!(phone(&[("v", "3"), ("t", &tag(8))]).as_deref(), Some("phone-b"));
        assert_eq!(phone(&[("v", "3"), ("t", &tag(9))]), None, "a stranger's phone");
        assert_eq!(phone(&[("v", "2"), ("t", &tag(7))]), None);
        assert_eq!(phone(&[("v", "3"), ("t", "short")]), None);
        assert_eq!(phone(&[("v", "3")]), None);
        // An older phone app.
        assert_eq!(phone(&[("v", "3"), ("id", "phone-b")]).as_deref(), Some("phone-b"));
        assert_eq!(phone(&[("v", "3"), ("id", "stranger")]), None);
        assert_eq!(phone(&[("v", "3"), ("id", "damaged")]), None);
    }

    #[test]
    fn services_come_go_and_change_hands() {
        let mut s = Services::default();
        s.resolved("one", advert(&[("v", "3"), ("t", &tag(7))]), vec![hp("fd00::1"), hp("10.0.0.2")]);
        assert!(s.by_phone().is_empty(), "no pairing read yet");
        s.set_links(links());
        assert_eq!(s.by_phone()["phone-a"], [hp("10.0.0.2"), hp("fd00::1")]);
        // The same phone under its next name, before the old one expires.
        s.resolved("two", advert(&[("v", "3"), ("t", &tag(7))]), vec![hp("10.0.0.2")]);
        assert_eq!(s.by_phone()["phone-a"].len(), 2);
        s.by_name.remove("one");
        assert_eq!(s.by_phone()["phone-a"], [hp("10.0.0.2")]);
        s.resolved("two", None, vec![hp("10.0.0.2")]);
        assert!(s.by_phone().is_empty());
        s.resolved("three", advert(&[("v", "3"), ("t", &tag(7))]), vec![]);
        assert!(s.by_phone().is_empty());
    }

    #[test]
    fn answers_must_be_dialable() {
        let all = ["10.0.0.2", "fe80::1", "fd00::1", "8.8.8.8", "127.0.0.1", "100.64.0.1"].map(ip);
        assert_eq!(all.into_iter().filter(is_dialable).collect::<Vec<_>>(), [ip("10.0.0.2"), ip("fd00::1")]);
    }

    #[test]
    fn bluetooth_service_data_needs_the_version_and_a_token() {
        let keys = BleKeys::derive(&[7; 32]).expect("keys");
        let mut data = vec![BLE_VERSION];
        data.extend(keys.token(ble_slot(unix_now())));
        assert!(is_phone(&data, &keys));
        assert!(!is_phone(&data, &BleKeys::derive(&[8; 32]).expect("keys")));
        data[0] = BLE_VERSION + 1;
        assert!(!is_phone(&data, &keys));
        assert!(!is_phone(&[], &keys));
    }

    const HOME: [(Ipv4Addr, Ipv4Addr); 1] = [(Ipv4Addr::new(172, 16, 0, 10), Ipv4Addr::new(255, 255, 255, 0))];

    fn list(src: &Sources<'_>) -> Vec<(String, Source)> {
        endpoints(src, &HOME).into_iter().map(|e| (e.ip.to_string(), e.source)).collect()
    }

    #[test]
    fn orders_marks_and_deduplicates() {
        let got = list(&Sources {
            mdns: &[hp("fd00::1"), hp("172.16.0.20"), hp("10.0.0.9"), hp("8.8.8.8")],
            reported: &[hp("172.16.0.20"), hp("172.16.0.21"), hp("fe80::1")],
            last_known: Some(ip("172.16.0.22")),
            gateways: &[Ipv4Addr::new(172, 16, 0, 1)],
            bluetooth: &[hp("10.20.30.40"), hp("172.16.0.21"), hp("fd00::2"), hp("8.8.4.4")],
            hops: &[Ipv4Addr::new(10, 20, 30, 40), Ipv4Addr::new(10, 1, 1, 1), Ipv4Addr::new(8, 8, 8, 8)],
            ..Default::default()
        });
        let want = [
            ("172.16.0.20", Source::Mdns),
            ("fd00::1", Source::Mdns),
            ("172.16.0.21", Source::Reported),
            ("172.16.0.22", Source::LastKnown),
            ("172.16.0.1", Source::Gateway),
            ("10.20.30.40", Source::Bluetooth),
            ("10.1.1.1", Source::Upstream),
        ];
        assert_eq!(got, want.map(|(h, s)| (h.to_string(), s)));
    }

    #[test]
    fn a_remembered_address_of_another_network_is_not_dialled() {
        assert!(list(&Sources { last_known: Some(ip("10.0.0.5")), ..Default::default() }).is_empty());
        let everything = [(Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::UNSPECIFIED)];
        assert!(endpoints(&Sources { last_known: Some(ip("10.0.0.5")), ..Default::default() }, &everything).is_empty());
    }

    #[test]
    fn never_guesses_the_address_of_another_paired_phone() {
        let (gw, hop) = (Ipv4Addr::new(172, 16, 0, 1), Ipv4Addr::new(10, 1, 1, 1));
        let others = [IpAddr::V4(gw), IpAddr::V4(hop), ip("172.16.0.20")];
        let base = Sources {
            last_known: Some(ip("172.16.0.20")),
            gateways: &[gw],
            hops: &[hop],
            other_phones: &others,
            ..Default::default()
        };
        assert!(list(&base).is_empty());
        // Unless this phone names it itself: addresses get handed on.
        let named = [hp("172.16.0.20")];
        assert_eq!(list(&Sources { mdns: &named, ..base.clone() }), [("172.16.0.20".to_string(), Source::Mdns)]);
        assert!(list(&Sources { hops: &[hop], hops_uncertain: true, ..Default::default() }).is_empty());
        assert_eq!(list(&Sources { hops: &[hop], ..Default::default() }), [("10.1.1.1".to_string(), Source::Upstream)]);
    }

    /// A made-up phone and a browser that both use this PC's loopback only.
    #[test]
    #[ignore = "opens the mDNS port; Windows Firewall may ask"]
    fn live_finds_a_made_up_phone_on_loopback() {
        use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
        let loopback_only = || {
            let d = ServiceDaemon::new().expect("daemon");
            d.disable_interface(IfKind::All).expect("off");
            d.enable_interface(IfKind::LoopbackV4).expect("loopback");
            d
        };
        let phone = loopback_only();
        let t = tag(7);
        let txt = [("v", "3"), ("t", t.as_str())];
        let info = ServiceInfo::new(SERVICE_TYPE, "Conduit-test", "conduit-test.local.", "127.0.0.1", DEFAULT_PORT, &txt[..]);
        phone.register(info.expect("info")).expect("register");
        let browser = Browser::start_with(loopback_only(), links(), IpAddr::is_loopback).expect("browse");
        let phones = browser.subscribe();
        let start = std::time::Instant::now();
        while phones.borrow().is_empty() && start.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("found after {:?}", start.elapsed());
        let found = phones.borrow().clone();
        let _ = phone.shutdown();
        assert_eq!(found.get("phone-a"), Some(&vec![hp("127.0.0.1")]));
    }

    /// Prints counts only.
    #[test]
    #[ignore = "listens on this PC's network; Windows Firewall may ask"]
    fn live_adverts_on_this_network() {
        let daemon = mdns_sd::ServiceDaemon::new().expect("daemon");
        let events = daemon.browse(SERVICE_TYPE).expect("browse");
        let end = std::time::Instant::now() + Duration::from_secs(6);
        let (mut tagged, mut plain) = (std::collections::HashSet::new(), 0);
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            if let Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) = events.recv_timeout(left) {
                match Advert::from_txt(|k| info.get_property_val_str(k)) {
                    Some(Advert { tag: Some(t), .. }) => drop(tagged.insert(t)),
                    Some(_) => plain += 1,
                    None => {}
                }
            }
        }
        let _ = daemon.shutdown();
        println!("Conduit phones heard: {} with a changing tag, {plain} with a plain id", tagged.len());
    }
}
