//! Wi-Fi discovery task (see `api::discovery`). Not exposed to Dart.

use crate::core::{self, Cancel};
use conduit_host::{creds, discovery as disc};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

pub(crate) struct DiscoveryTask {
    pub(crate) abort: tokio::task::AbortHandle,
}

impl Cancel for DiscoveryTask {
    /// Ends the task, which drops its browser and so ends the search.
    fn cancel_now(&self) {
        self.abort.abort();
    }
}

/// Router probes and Bluetooth (`conduit_host::upstream`, `::ble`) join here in A3.
pub(crate) async fn run(peer: String, mut last: Option<IpAddr>, browser: Option<disc::Browser>) {
    let mut adverts = browser.as_ref().map(disc::Browser::subscribe);
    let mut reported: Vec<disc::HostPort> = Vec::new();
    let mut status_supported = true;
    let mut pushed: Vec<(IpAddr, u16)> = Vec::new();
    let mut status_tick = tokio::time::interval(Duration::from_secs(30));
    let mut route_tick = tokio::time::interval(Duration::from_secs(2));
    // The Wi-Fi gateway: the phone itself when this computer is on its Mobile Hotspot (the Mac's
    // fourth source). Re-read every 10 s, off the runtime's async threads.
    let mut gateway_tick = tokio::time::interval(Duration::from_secs(10));
    let mut gateways: Vec<Ipv4Addr> = Vec::new();
    let mut was_active = false;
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
                        if c.state() == conduit_ffi::ConnState::Active {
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
            _ = route_tick.tick() => {
                let Ok(c) = core::client() else { continue };
                let active = c.state() == conduit_ffi::ConnState::Active;
                if active && !was_active {
                    status_tick.reset_immediately();
                }
                was_active = active;
                // Remember the host of a connected Wi-Fi route (the Mac app's lastLanHost).
                if let conduit_ffi::ActiveRoute::Wifi { host, .. } = c.active_route() {
                    if let Ok(ip) = host.parse::<IpAddr>() {
                        if disc::is_allowed_peer_host(&ip) && last != Some(ip) {
                            last = Some(ip);
                            if let Ok(Some(mut saved)) = creds::load() {
                                saved.last_lan_host = Some(host.clone());
                                let _ = creds::save(&saved);
                            }
                        }
                    }
                }
                continue;
            }
        }
        // Recompute and push when the candidate list changed.
        let mut phones = adverts.as_ref().map(|a| a.borrow().clone()).unwrap_or_default();
        let mdns = phones.remove(&peer).unwrap_or_default();
        let others: Vec<IpAddr> = phones.into_values().flatten().map(|(ip, _)| ip).collect();
        let sources = disc::Sources {
            mdns: &mdns,
            reported: &reported,
            last_known: last,
            gateways: &gateways,
            other_phones: &others,
            ..Default::default()
        };
        let list: Vec<disc::HostPort> =
            disc::endpoints(&sources, &disc::local_subnets()).into_iter().map(|e| (e.ip, e.port)).collect();
        if list != pushed {
            if let Ok(c) = core::client() {
                let eps = list.iter().map(|(ip, port)| conduit_ffi::LanEndpoint { host: ip.to_string(), port: *port }).collect();
                if c.set_lan_endpoints(eps).is_ok() {
                    pushed = list;
                }
            }
        }
    }
}
