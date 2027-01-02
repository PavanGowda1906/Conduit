//! Wi-Fi discovery of the paired phone (port of LanDiscoveryController.swift): mDNS adverts,
//! the phone's own reported addresses (every 30 s while connected), the last Wi-Fi host, who sits behind this
//! PC's router while there is no connection, and Bluetooth when the user asks for it.
//! The merged candidate list feeds the client's LAN endpoints. Runs until the client goes away.

use super::types::{BridgeError, ErrorKind};
use crate::core::{self, runtime};
use crate::discovery_task::{run, DiscoveryTask, Phone};
use crate::finder::{finder, BleEnd, Found};
use crate::frb_generated::StreamSink;
use conduit_host::{ble, creds, discovery as disc};
use std::net::IpAddr;
use std::sync::Arc;

/// Starts (or restarts) discovery for the saved pairing. No-op when not paired.
pub fn start_discovery() -> Result<(), BridgeError> {
    let platform = |e: creds::CredError| BridgeError::platform(e.to_string());
    let Some(saved) = creds::load().map_err(platform)? else { return Ok(()) };
    let links = disc::Links::from_saved().map_err(platform)?;
    let phone = Phone {
        id: saved.peer_id.clone(),
        last_host: saved.last_lan_host.as_deref().and_then(|h| h.parse().ok()),
        keys: links.keys_of(&saved.peer_id),
        not_the_only_one: creds::phones().map_err(platform)?.len() > 1,
    };
    // mDNS can fail (no multicast route); the other sources still work.
    let browser = disc::Browser::start(links).ok();
    let task = runtime()?.spawn(run(phone, browser));
    let handle = Arc::new(DiscoveryTask { abort: task.abort_handle() });
    core::lock()?.replace_sub("discovery", handle);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    Mdns,
    /// The phone said so itself, in an earlier session.
    Reported,
    LastKnown,
    Gateway,
    BehindRouter,
    Bluetooth,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundAddress {
    pub host: String,
    pub port: u16,
    pub by: FoundBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleResult {
    Found,
    Silent,
    /// No Bluetooth LE here, or it is switched off.
    NoRadio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryInfo {
    pub addresses: Vec<FoundAddress>,
    pub ble_finding: bool,
    pub ble_result: Option<BleResult>,
}

impl DiscoveryInfo {
    fn new(f: &Found, manual: &[disc::HostPort]) -> Self {
        let manual = manual.iter().map(|(ip, port)| FoundAddress { host: ip.to_string(), port: *port, by: FoundBy::Manual });
        let found = f.endpoints.iter().map(|e| FoundAddress {
            host: e.ip.to_string(),
            port: e.port,
            by: match e.source {
                disc::Source::Mdns => FoundBy::Mdns,
                disc::Source::Reported => FoundBy::Reported,
                disc::Source::LastKnown => FoundBy::LastKnown,
                disc::Source::Gateway => FoundBy::Gateway,
                disc::Source::Upstream => FoundBy::BehindRouter,
                disc::Source::Bluetooth => FoundBy::Bluetooth,
            },
        });
        Self {
            addresses: manual.chain(found).collect(),
            ble_finding: f.ble_finding,
            ble_result: f.ble_end.map(|e| match e {
                BleEnd::Found => BleResult::Found,
                BleEnd::Silent => BleResult::Silent,
                BleEnd::NoRadio => BleResult::NoRadio,
            }),
        }
    }
}

/// What the search found; emits the current state first. A new call replaces the old stream.
pub fn watch_discovery(sink: StreamSink<DiscoveryInfo>) -> Result<(), BridgeError> {
    let (mut found, mut manual) = (finder().found.subscribe(), finder().manual.subscribe());
    let task = runtime()?.spawn(async move {
        loop {
            let now = DiscoveryInfo::new(&found.borrow_and_update(), &manual.borrow_and_update());
            if sink.add(now).is_err() {
                return;
            }
            tokio::select! {
                r = found.changed() => if r.is_err() { return },
                r = manual.changed() => if r.is_err() { return },
            }
        }
    });
    core::lock()?.replace_sub("found", Arc::new(DiscoveryTask { abort: task.abort_handle() }));
    Ok(())
}

/// Addresses the user gave, dialled before the found ones until the app quits. Own networks only.
pub fn set_manual_addresses(addresses: Vec<String>, port: u16) -> Result<(), BridgeError> {
    let parse = |h: &String| h.parse::<IpAddr>().ok().filter(disc::is_allowed_peer_host).map(|ip| (ip, port));
    let list: Option<Vec<disc::HostPort>> = addresses.iter().map(parse).collect();
    match list {
        Some(list) if port != 0 && list.len() <= 16 => {
            finder().manual.send_replace(list);
            Ok(())
        }
        _ => Err(BridgeError::new(ErrorKind::InvalidArgument, "only addresses on a private network")),
    }
}

/// Looks for the phone over Bluetooth for up to a minute, or stops looking.
pub fn set_ble_find(on: bool) -> Result<(), BridgeError> {
    if on {
        core::client()?;
    }
    finder().want_ble(on);
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleRadio {
    /// There is a Bluetooth LE adapter; it may be switched off.
    pub present: bool,
    pub on: bool,
    pub name: Option<String>,
}

pub async fn ble_radio() -> Result<BleRadio, BridgeError> {
    let radio = runtime()?.spawn(ble::radio()).await.unwrap_or(ble::Radio::Missing);
    Ok(match radio {
        ble::Radio::Missing => BleRadio { present: false, on: false, name: None },
        ble::Radio::Off => BleRadio { present: true, on: false, name: None },
        ble::Radio::On { name } => BleRadio { present: true, on: true, name: Some(name).filter(|n| !n.is_empty()) },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_addresses_stay_in_the_home() {
        for bad in ["8.8.8.8", "127.0.0.1", "example.com", ""] {
            assert!(set_manual_addresses(vec!["10.0.0.2".into(), bad.into()], 27777).is_err(), "{bad}");
        }
        assert!(set_manual_addresses(vec!["10.0.0.2".into()], 0).is_err());
        set_manual_addresses(vec!["10.0.0.2".into()], 27777).expect("private");
        let info = DiscoveryInfo::new(&Found::default(), &finder().manual.borrow());
        assert_eq!(info.addresses, [FoundAddress { host: "10.0.0.2".into(), port: 27777, by: FoundBy::Manual }]);
        set_manual_addresses(vec![], 27777).expect("cleared");
    }
}
