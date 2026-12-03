//! Encrypted ADB bridge for Swift (Slice 8.3): phone-side switch and armed port, and the Mac's
//! loopback proxy that `adb connect 127.0.0.1:<port>` and stock scrcpy run through.

use crate::{ConduitClient, ConduitError};
use conduit_protocol::adb_bridge::{is_valid_armed_port, AdbBridgeStatus};
use conduit_transport::{BridgeError, TransportRoute};
use std::net::SocketAddr;
use std::sync::Arc;

/// What the Mac knows about the phone's bridge right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct AdbBridgeInfo {
    /// The connected phone advertised `CAP_SESSION_ROLES | CAP_ADB_BRIDGE` in `sys.hello`.
    pub supported: bool,
    /// `wireless_scrcpy_enabled` on the phone (last known).
    pub enabled: bool,
    /// The `adb tcpip` port the phone forwards to (last known).
    pub armed_port: Option<u16>,
}

impl AdbBridgeInfo {
    fn new(supported: bool, status: Option<AdbBridgeStatus>) -> Self {
        let s = status.unwrap_or_default();
        Self { supported, enabled: s.enabled, armed_port: s.armed_port }
    }
}

#[uniffi::export(with_foreign)]
pub trait AdbBridgeListener: Send + Sync {
    fn on_adb_bridge(&self, info: AdbBridgeInfo);
}

#[derive(uniffi::Object)]
pub struct AdbBridgeSubscription {
    task: tokio::task::AbortHandle,
}

#[uniffi::export]
impl AdbBridgeSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

impl From<BridgeError> for ConduitError {
    fn from(e: BridgeError) -> Self {
        match e {
            BridgeError::NotOnLan => Self::NotConnected,
            BridgeError::Unsupported => Self::Remote { status: 404 },
            BridgeError::Transport(t) => t.into(),
            other => Self::Transport { message: other.to_string() },
        }
    }
}

#[uniffi::export]
impl ConduitClient {
    pub fn adb_bridge_info(&self) -> AdbBridgeInfo {
        AdbBridgeInfo::new(self.handle.peer_supports_adb_bridge(), self.handle.adb_bridge_status())
    }

    /// Streams bridge status changes (and the current value immediately).
    pub fn subscribe_adb_bridge(&self, listener: Arc<dyn AdbBridgeListener>) -> Arc<AdbBridgeSubscription> {
        let mut rx = self.handle.subscribe_adb_bridge();
        let handle = self.handle.clone();
        let task = match &self.runtime {
            Some(rt) => rt.spawn(async move {
                loop {
                    let status = *rx.borrow_and_update();
                    listener.on_adb_bridge(AdbBridgeInfo::new(handle.peer_supports_adb_bridge(), status));
                    if rx.changed().await.is_err() {
                        return;
                    }
                }
            }),
            None => tokio::spawn(async {}),
        };
        Arc::new(AdbBridgeSubscription { task: task.abort_handle() })
    }

    /// Turns the phone's `wireless_scrcpy_enabled` switch on or off. Off also forgets the port.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn adb_bridge_set_enabled(&self, enabled: bool) -> Result<AdbBridgeInfo, ConduitError> {
        let s = self.handle.adb_bridge_set_enabled(enabled).await?;
        Ok(AdbBridgeInfo::new(self.handle.peer_supports_adb_bridge(), Some(s)))
    }

    /// Tells the phone which `adb tcpip` port to forward to (49152-65535). `Remote(409)` while
    /// the switch is off.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn adb_bridge_arm(&self, port: u16) -> Result<AdbBridgeInfo, ConduitError> {
        if !is_valid_armed_port(port) {
            return Err(ConduitError::InvalidArgument { reason: "armed port must be 49152-65535".into() });
        }
        let s = self.handle.adb_bridge_arm(port).await?;
        Ok(AdbBridgeInfo::new(self.handle.peer_supports_adb_bridge(), Some(s)))
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn adb_bridge_disarm(&self) -> Result<AdbBridgeInfo, ConduitError> {
        let s = self.handle.adb_bridge_disarm().await?;
        Ok(AdbBridgeInfo::new(self.handle.peer_supports_adb_bridge(), Some(s)))
    }

    /// Starts (or reuses) the loopback proxy for the current Wi-Fi route and returns its port,
    /// for `adb connect 127.0.0.1:<port>`. A bridge to an older phone address is replaced.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn start_adb_bridge(&self) -> Result<u16, ConduitError> {
        let Some(TransportRoute::LanTcp { host, port }) = self.handle.active_route() else {
            return Err(ConduitError::NotConnected);
        };
        let want = SocketAddr::new(host, port);
        if let Some(port) = self.bridge_port_for(want) {
            return Ok(port);
        }
        let rt = self.runtime.as_ref().ok_or(ConduitError::NotConnected)?;
        let handle = self.handle.clone();
        // Run on the client's runtime so the bridge's tasks live as long as the client.
        let bridge = rt
            .spawn(async move { handle.start_adb_bridge().await })
            .await
            .map_err(|e| ConduitError::Transport { message: e.to_string() })??;
        let local = bridge.local_port();
        let previous = self.adb_bridge.lock().map(|mut slot| slot.replace(bridge)).ok().flatten();
        // Dropping a replaced bridge stops it and closes its connections.
        drop(previous);
        Ok(local)
    }

    /// Stops the proxy and closes every connection through it. Run `adb disconnect` first.
    pub fn stop_adb_bridge(&self) {
        let taken = self.adb_bridge.lock().ok().and_then(|mut slot| slot.take());
        drop(taken);
    }

    pub fn adb_bridge_local_port(&self) -> Option<u16> {
        self.adb_bridge.lock().ok().and_then(|slot| slot.as_ref().map(|b| b.local_port()))
    }

    /// Publishes the verified bridge serial (`127.0.0.1:<port>`) so phone -> Mac clipboard
    /// sync runs cable-free; `None` stops it. Set only after `ro.serialno` matched; clear it
    /// before `adb disconnect`.
    pub fn set_adb_bridge_serial(&self, serial: Option<String>) -> Result<(), ConduitError> {
        self.handle
            .set_adb_bridge_serial(serial)
            .map_err(|_| ConduitError::InvalidArgument { reason: "not a 127.0.0.1 bridge serial".into() })
    }
}

impl ConduitClient {
    fn bridge_port_for(&self, phone: SocketAddr) -> Option<u16> {
        let slot = self.adb_bridge.lock().ok()?;
        slot.as_ref().filter(|b| b.phone() == phone).map(|b| b.local_port())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_defaults_when_nothing_is_known() {
        let i = AdbBridgeInfo::new(false, None);
        assert!(!i.supported && !i.enabled && i.armed_port.is_none());
    }

    #[test]
    fn info_copies_the_status() {
        let i = AdbBridgeInfo::new(true, Some(AdbBridgeStatus { enabled: true, armed_port: Some(64946) }));
        assert!(i.supported && i.enabled);
        assert_eq!(i.armed_port, Some(64946));
    }

    #[test]
    fn bridge_errors_map_to_swift_errors() {
        assert!(matches!(ConduitError::from(BridgeError::NotOnLan), ConduitError::NotConnected));
        assert!(matches!(ConduitError::from(BridgeError::Unsupported), ConduitError::Remote { status: 404 }));
    }
}
