//! Wi-Fi discovery of the paired phone (port of LanDiscoveryController.swift): mDNS adverts,
//! the phone's own reported addresses (every 30 s while connected), and the last Wi-Fi host.
//! The merged candidate list feeds the client's LAN endpoints. Runs until the client goes away.

use super::types::BridgeError;
use crate::core::{self, runtime};
use crate::discovery_task::{run, DiscoveryTask};
use conduit_host::{creds, discovery as disc};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

/// Starts (or restarts) discovery for the saved pairing. No-op when not paired.
pub fn start_discovery() -> Result<(), BridgeError> {
    let Some(saved) = creds::load().map_err(|e| BridgeError::platform(e.to_string()))? else { return Ok(()) };
    let peer = saved.peer_id.clone();
    let last: Option<IpAddr> = saved.last_lan_host.as_deref().and_then(|h| h.parse().ok());
    // mDNS can fail (no multicast route); the other sources still work.
    let (daemon, rx) = match disc::browse() {
        Ok((d, rx)) => (Some(d), Some(rx)),
        Err(_) => (None, None),
    };
    let task = runtime()?.spawn(run(peer, last, rx));
    let handle = Arc::new(DiscoveryTask { abort: task.abort_handle(), daemon: Mutex::new(daemon) });
    core::lock()?.replace_sub("discovery", handle);
    Ok(())
}

