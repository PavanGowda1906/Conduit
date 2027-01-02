//! Wi-Fi discovery task (see `api::discovery`). Not exposed to Dart.

use crate::core::{self, Cancel};
use crate::finder::{finder, BleEnd};
use conduit_host::{ble, creds, discovery as disc, upstream};
use conduit_protocol::ble::BleKeys;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// How long "Find" looks for the phone over Bluetooth.
const BLE_SEARCH: Duration = Duration::from_secs(60);
/// Between two looks behind the router, while there is no connection.
const SWEEP_EVERY: Duration = Duration::from_secs(15);
const SWEEP_TIMEOUT: Duration = Duration::from_millis(1500);

pub(crate) struct DiscoveryTask {
    pub(crate) abort: tokio::task::AbortHandle,
}

impl Cancel for DiscoveryTask {
    /// Ends the task, which drops its browser and its Bluetooth search and so ends both.
    fn cancel_now(&self) {
        self.abort.abort();
    }
}

/// The phone to look for.
pub(crate) struct Phone {
    pub id: String,
    pub last_host: Option<IpAddr>,
    pub keys: Option<Arc<BleKeys>>,
    /// Another phone is paired too: an unnamed hop behind the router may be that one.
    pub not_the_only_one: bool,
}

/// A Bluetooth search the user asked for.
struct BleSearch {
    _finder: ble::Finder,
    events: mpsc::UnboundedReceiver<ble::Event>,
    until: Instant,
}

enum BleStep {
    Event(Option<ble::Event>),
    TimeUp,
}

async fn ble_step(search: &mut Option<BleSearch>) -> BleStep {
    match search {
        Some(s) => tokio::select! {
            e = s.events.recv() => BleStep::Event(e),
            () = tokio::time::sleep_until(s.until) => BleStep::TimeUp,
        },
        None => std::future::pending().await,
    }
}

/// `None`: no sweep is running, or it could not run.
async fn swept(sweep: &mut Option<tokio::task::JoinHandle<(upstream::Answers, Option<Ipv4Addr>)>>) -> Option<(upstream::Answers, Option<Ipv4Addr>)> {
    match sweep {
        Some(s) => {
            let r = s.await.ok();
            *sweep = None;
            r
        }
        None => std::future::pending().await,
    }
}

fn end_ble(search: &mut Option<BleSearch>, end: Option<BleEnd>) {
    *search = None;
    finder().found.send_modify(|f| {
        f.ble_finding = false;
        f.ble_end = end;
    });
}

pub(crate) async fn run(phone: Phone, browser: Option<disc::Browser>) {
    let mut last = phone.last_host;
    let mut adverts = browser.as_ref().map(disc::Browser::subscribe);
    let mut reported: Vec<disc::HostPort> = Vec::new();
    let mut bluetooth: Vec<disc::HostPort> = Vec::new();
    let mut hops = upstream::HopTracker::default();
    let mut phone_hop: Option<Ipv4Addr> = None;
    let mut sweep = None;
    let mut ble_search: Option<BleSearch> = None;
    let mut ble_wanted = finder().ble_wanted.subscribe();
    let mut manual = finder().manual.subscribe();
    let mut status_supported = true;
    let mut pushed: Option<Vec<(IpAddr, u16)>> = None;
    let mut status_tick = tokio::time::interval(Duration::from_secs(30));
    let mut route_tick = tokio::time::interval(Duration::from_secs(2));
    // The Wi-Fi gateway: the phone itself when this computer is on its Mobile Hotspot (the Mac's
    // fourth source). Re-read every 10 s, off the runtime's async threads.
    let mut gateway_tick = tokio::time::interval(Duration::from_secs(10));
    let mut sweep_tick = tokio::time::interval(SWEEP_EVERY);
    let mut gateways: Vec<Ipv4Addr> = Vec::new();
    let mut was_active = false;
    finder().found.send_modify(|f| {
        f.endpoints.clear();
        f.ble_finding = false;
    });
    loop {
        tokio::select! {
            changed = async { match &mut adverts { Some(a) => a.changed().await, None => std::future::pending().await } } => {
                if changed.is_err() {
                    // The search ended: keep the other sources running.
                    adverts = None;
                    continue;
                }
            }
            _ = status_tick.tick() => {
                if status_supported {
                    if let Ok(c) = core::client() {
                        if c.session().state == conduit_ffi::ConnState::Active {
                            match c.get_lan_status().await {
                                Ok(s) if s.wireless_enabled && s.listening && s.port > 0 => {
                                    reported = s.hosts.iter().filter_map(|h| Some((h.parse().ok()?, s.port))).collect();
                                }
                                Ok(_) => {}
                                Err(conduit_ffi::ConduitError::Remote { status: 404 }) => status_supported = false,
                                Err(_) => {}
                            }
                        }
                    }
                }
            }
            _ = gateway_tick.tick() => {
                let read = tokio::task::spawn_blocking(conduit_host::gateway::wifi_gateways_v4).await.ok().flatten().unwrap_or_default();
                if read == gateways {
                    continue;
                }
                gateways = read;
            }
            _ = sweep_tick.tick() => {
                let usb_only = core::client().is_ok_and(|c| c.transport_mode() == conduit_ffi::TransportMode::UsbOnly);
                if was_active || usb_only || sweep.is_some() {
                    continue;
                }
                let ttls = hops.next_ttls();
                sweep = Some(tokio::task::spawn_blocking(move || {
                    let gateway = upstream::gateway_to_probe();
                    let answers = if gateway.is_some() { upstream::sweep(ttls, SWEEP_TIMEOUT) } else { Default::default() };
                    (answers, gateway)
                }));
                continue;
            }
            result = swept(&mut sweep) => {
                let Some((answers, gateway)) = result else { continue };
                let moved = hops.gateway_is(gateway);
                if moved {
                    phone_hop = None;
                }
                if !(hops.record(answers, gateway) || moved) {
                    continue;
                }
            }
            changed = ble_wanted.changed() => {
                if changed.is_err() {
                    continue;
                }
                let on = *ble_wanted.borrow_and_update() % 2 == 1;
                match phone.keys.clone().filter(|_| on) {
                    Some(keys) => {
                        let (f, events) = ble::find(keys, ble::Pace::PAIRED);
                        ble_search = Some(BleSearch { _finder: f, events, until: Instant::now() + BLE_SEARCH });
                        finder().found.send_modify(|f| (f.ble_finding, f.ble_end) = (true, None));
                    }
                    None => end_ble(&mut ble_search, None),
                }
                continue;
            }
            step = ble_step(&mut ble_search) => match step {
                BleStep::Event(Some(ble::Event::Addresses(a))) => {
                    bluetooth = a;
                    end_ble(&mut ble_search, Some(BleEnd::Found));
                }
                // Near, but it gave no answer yet: asked again until the time is up.
                BleStep::Event(Some(ble::Event::NoAnswer)) => continue,
                BleStep::Event(Some(ble::Event::NoRadio(_))) => {
                    end_ble(&mut ble_search, Some(BleEnd::NoRadio));
                    continue;
                }
                BleStep::Event(None) | BleStep::TimeUp => {
                    end_ble(&mut ble_search, Some(BleEnd::Silent));
                    continue;
                }
            },
            _ = manual.changed() => {}
            _ = route_tick.tick() => {
                let Ok(c) = core::client() else { continue };
                let session = c.session();
                let active = session.state == conduit_ffi::ConnState::Active;
                if active && !was_active {
                    status_tick.reset_immediately();
                    // Connected: nothing left to look for.
                    if ble_search.is_some() {
                        end_ble(&mut ble_search, Some(BleEnd::Found));
                    }
                }
                was_active = active;
                let conduit_ffi::ActiveRoute::Wifi { host, .. } = session.route else { continue };
                let Ok(ip) = host.parse::<IpAddr>() else { continue };
                // Remember the host of a connected Wi-Fi route (the Mac app's lastLanHost).
                if disc::is_allowed_peer_host(&ip) && last != Some(ip) {
                    last = Some(ip);
                    let _ = creds::set_last_lan_host(&phone.id, &host);
                }
                let IpAddr::V4(v4) = ip else { continue };
                if !hops.dial_hops().contains(&v4) || phone_hop == Some(v4) {
                    continue;
                }
                phone_hop = Some(v4);
                hops.phone_connected(v4);
            }
        }
        // Recompute and push when the candidate list changed.
        let mut phones = adverts.as_ref().map(|a| a.borrow().clone()).unwrap_or_default();
        let mdns = phones.remove(&phone.id).unwrap_or_default();
        let others: Vec<IpAddr> = phones.into_values().flatten().map(|(ip, _)| ip).collect();
        let sources = disc::Sources {
            mdns: &mdns,
            reported: &reported,
            bluetooth: &bluetooth,
            last_known: last,
            gateways: &gateways,
            hops: &hops.dial_hops(),
            other_phones: &others,
            hops_uncertain: phone.not_the_only_one && phone_hop.is_none(),
        };
        let found = disc::endpoints(&sources, &disc::local_subnets());
        finder().found.send_if_modified(|f| {
            let changed = f.endpoints != found;
            if changed {
                f.endpoints.clone_from(&found);
            }
            changed
        });
        let mut list: Vec<disc::HostPort> = manual.borrow_and_update().clone();
        for hp in found.iter().map(|e| (e.ip, e.port)) {
            if !list.contains(&hp) {
                list.push(hp);
            }
        }
        if pushed.as_ref() != Some(&list) {
            if let Ok(c) = core::client() {
                let eps = list.iter().map(|(ip, port)| conduit_ffi::LanEndpoint { host: ip.to_string(), port: *port }).collect();
                if c.set_lan_endpoints(eps).is_ok() {
                    pushed = Some(list);
                }
            }
        }
    }
}
