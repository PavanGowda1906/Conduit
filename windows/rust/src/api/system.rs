//! Connection settings and phone status: transport mode, LAN endpoints, permissions, LAN status.

use super::types::BridgeError;
use crate::core::{self, on_runtime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportMode {
    /// USB when plugged in, otherwise encrypted Wi-Fi.
    Auto,
    UsbOnly,
    WifiOnly,
}

pub fn set_transport_mode(mode: TransportMode) -> Result<(), BridgeError> {
    let m = match mode {
        TransportMode::Auto => conduit_ffi::TransportMode::Auto,
        TransportMode::UsbOnly => conduit_ffi::TransportMode::UsbOnly,
        TransportMode::WifiOnly => conduit_ffi::TransportMode::WifiOnly,
    };
    core::client()?.set_transport_mode(m);
    Ok(())
}

/// Candidate phone addresses for Wi-Fi (IP literals on private/link-local networks).
pub fn set_lan_endpoints(hosts: Vec<String>, port: u16) -> Result<(), BridgeError> {
    let eps = hosts.into_iter().map(|host| conduit_ffi::LanEndpoint { host, port }).collect();
    core::client()?.set_lan_endpoints(eps).map_err(BridgeError::from)
}

/// This computer's Wi-Fi default gateways (IPv4 literals). The phone is the gateway when this
/// computer is on its Mobile Hotspot. None: could not tell (treat as possibly on the hotspot).
pub fn wifi_gateways() -> Option<Vec<String>> {
    conduit_host::gateway::wifi_gateways_v4().map(|v| v.iter().map(|ip| ip.to_string()).collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub notification_listener_granted: bool,
    pub notification_listener_bound: bool,
    pub post_notifications_granted: bool,
    pub all_files_access: bool,
}

pub async fn get_permissions() -> Result<Permissions, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.get_permissions().await }).await.map(|p| Permissions {
        notification_listener_granted: p.notification_listener_granted,
        notification_listener_bound: p.notification_listener_bound,
        post_notifications_granted: p.post_notifications_granted,
        all_files_access: p.all_files_access,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanStatus {
    pub wireless_enabled: bool,
    pub listening: bool,
    pub port: u16,
    pub hosts: Vec<String>,
}

pub async fn get_lan_status() -> Result<LanStatus, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.get_lan_status().await }).await.map(|s| LanStatus {
        wireless_enabled: s.wireless_enabled,
        listening: s.listening,
        port: s.port,
        hosts: s.hosts,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    LocalNetworkBlocked,
    NoLanAddress,
    PhoneUnreachable,
    ConnectionRefused,
    AuthRejected,
    UsbUnavailable,
    PausedOnPhone,
    TurnedOffOnPhone,
    Other,
}

/// Why the tunnel is not active (`message` only for `Other`), or `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProblem {
    pub problem: Problem,
    pub message: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn connection_problem() -> Option<ConnectionProblem> {
    use conduit_ffi::ConnectionProblem as P;
    let p = core::client().ok()?.connection_problem()?;
    let (problem, message) = match p {
        P::LocalNetworkBlocked => (Problem::LocalNetworkBlocked, String::new()),
        P::NoLanAddress => (Problem::NoLanAddress, String::new()),
        P::PhoneUnreachable => (Problem::PhoneUnreachable, String::new()),
        P::ConnectionRefused => (Problem::ConnectionRefused, String::new()),
        P::AuthRejected => (Problem::AuthRejected, String::new()),
        P::UsbUnavailable => (Problem::UsbUnavailable, String::new()),
        P::PausedOnPhone => (Problem::PausedOnPhone, String::new()),
        P::TurnedOffOnPhone => (Problem::TurnedOffOnPhone, String::new()),
        P::Other { message } => (Problem::Other, message),
    };
    Some(ConnectionProblem { problem, message })
}

/// Phone identity from `sys.hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneInfo {
    pub model: String,
    pub sdk_int: u32,
    pub app_version: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn phone_info() -> Option<PhoneInfo> {
    let p = core::client().ok()?.peer_info()?;
    Some(PhoneInfo { model: p.device_model, sdk_int: p.sdk_int, app_version: p.app_version })
}
