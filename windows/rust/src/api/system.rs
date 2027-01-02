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

/// Binds Wi-Fi connections to one network adapter ("Use the network cable"); `None` is automatic.
pub fn set_cable_interface(index: Option<u32>) -> Result<(), BridgeError> {
    core::client()?.set_cable_interface(index);
    Ok(())
}

/// A Wi-Fi or wired adapter of this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub is_wired: bool,
    pub is_up: bool,
    /// Private and link-local addresses only.
    pub addresses: Vec<String>,
    pub gateway: Option<String>,
}

/// This PC's real network adapters (no virtual ones).
pub fn network_adapters() -> Result<Vec<AdapterInfo>, BridgeError> {
    use conduit_host::adapters::{self, AdapterKind};
    let all = adapters::list().ok_or_else(|| BridgeError::platform("the network adapters could not be read"))?;
    Ok(all
        .into_iter()
        .filter(|a| a.kind != AdapterKind::Other)
        .map(|a| AdapterInfo {
            index: a.index,
            is_wired: a.kind == AdapterKind::Wired,
            is_up: a.is_up,
            addresses: a.addresses.iter().map(ToString::to_string).collect(),
            gateway: a.gateway.map(|g| g.to_string()),
            name: a.name,
            description: a.description,
        })
        .collect())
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

impl From<conduit_ffi::ConnectionProblem> for ConnectionProblem {
    fn from(p: conduit_ffi::ConnectionProblem) -> Self {
        use conduit_ffi::ConnectionProblem as P;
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
        Self { problem, message }
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn connection_problem() -> Option<ConnectionProblem> {
    core::client().ok()?.connection_problem().map(ConnectionProblem::from)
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
    core::client().ok()?.session().peer.map(PhoneInfo::from)
}

impl From<conduit_ffi::PeerInfo> for PhoneInfo {
    fn from(p: conduit_ffi::PeerInfo) -> Self {
        Self { model: p.device_model, sdk_int: p.sdk_int, app_version: p.app_version }
    }
}
