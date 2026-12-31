//! Wi-Fi discovery task (see `api::discovery`). Not exposed to Dart.

use crate::core::{self, Cancel, COMPANION_PORT};
use conduit_host::{creds, discovery as disc};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

pub(crate) struct DiscoveryTask {
    pub(crate) abort: tokio::task::AbortHandle,
    pub(crate) daemon: Mutex<Option<disc::ServiceDaemon>>,
}

impl Cancel for DiscoveryTask {
    fn cancel_now(&self) {
        self.abort.abort();
        if let Ok(mut d) = self.daemon.lock() {
            if let Some(d) = d.take() {
                let _ = d.shutdown();
            }
        }
    }
}

pub(crate) async fn run(peer: String, mut last: Option<IpAddr>, rx: Option<mdns_sd::Receiver<disc::ServiceEvent>>) {
    let mut mdns: HashMap<String, (Vec<IpAddr>, u16)> = HashMap::new();
    let mut reported: Vec<IpAddr> = Vec::new();
    let mut reported_port = COMPANION_PORT;
    let mut status_supported = true;
    let mut pushed: Vec<(IpAddr, u16)> = Vec::new();
    let mut status_tick = tokio::time::interval(Duration::from_secs(30));
    let mut route_tick = tokio::time::interval(Duration::from_secs(2));
    // The Wi-Fi gateway: the phone itself when this computer is on its Mobile Hotspot (the Mac's
    // fourth source). Re-read every 10 s, off the runtime's async threads.
    let mut gateway_tick = tokio::time::interval(Duration::from_secs(10));
    let mut gateways: Vec<IpAddr> = Vec::new();
    let mut was_active = false;
    loop {
        tokio::select! {
            ev = async { match &rx { Some(r) => r.recv_async().await.ok(), None => std::future::pending().await } } => {
                match ev {
                    Some(disc::ServiceEvent::ServiceResolved(info)) => {
                        if let Some(found) = disc::resolved_hosts(&info, &peer) {
                            mdns.insert(info.get_fullname().to_string(), found);
                        }
                    }
                    Some(disc::ServiceEvent::ServiceRemoved(_, fullname)) => {
                        mdns.remove(&fullname);
                    }
                    Some(_) => continue,
                    None => {
                        // Browser ended: keep the other sources running.
                        std::future::pending::<()>().await;
                    }
                }
            }
            _ = status_tick.tick() => {
                if status_supported {
                    if let Ok(c) = core::client() {
                        if c.state() == conduit_ffi::ConnState::Active {
                            match c.get_lan_status().await {
                                Ok(s) if s.wireless_enabled && s.listening && s.port > 0 => {
                                    reported = s.hosts.iter().filter_map(|h| h.parse().ok()).collect();
                                    reported_port = s.port;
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
                let next: Vec<IpAddr> = read.into_iter().map(IpAddr::V4).filter(disc::is_allowed_peer_host).collect();
                if next == gateways {
                    continue;
                }
                gateways = next;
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
        let mdns_ips: Vec<IpAddr> = mdns.values().flat_map(|(ips, _)| ips.iter().copied()).collect();
        let ports: HashMap<IpAddr, u16> = mdns
            .values()
            .flat_map(|(ips, port)| ips.iter().map(move |ip| (*ip, *port)))
            .chain(reported.iter().map(|ip| (*ip, reported_port)))
            .collect();
        let reported_and_gateways: Vec<IpAddr> = reported.iter().chain(gateways.iter()).copied().collect();
        let list: Vec<(IpAddr, u16)> = disc::candidates(&mdns_ips, &reported_and_gateways, last, &disc::local_subnets())
            .into_iter()
            .map(|ip| (ip, ports.get(&ip).copied().unwrap_or(COMPANION_PORT)))
            .collect();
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
