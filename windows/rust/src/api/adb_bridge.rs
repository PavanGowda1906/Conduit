//! Wireless scrcpy: adb over the encrypted tunnel. The phone arms adbd on a random port
//! (49152-65535, never 5555); this PC proxies `127.0.0.1:<local port>` to it through the tunnel.

use super::types::BridgeError;
use crate::core::{self, on_runtime};
use crate::frb_generated::StreamSink;
use conduit_ffi::AdbBridgeListener;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbBridgeState {
    pub supported: bool,
    pub enabled: bool,
    pub armed_port: Option<u16>,
}

fn map(i: conduit_ffi::AdbBridgeInfo) -> AdbBridgeState {
    AdbBridgeState { supported: i.supported, enabled: i.enabled, armed_port: i.armed_port }
}

#[flutter_rust_bridge::frb(sync)]
pub fn adb_bridge_state() -> Result<AdbBridgeState, BridgeError> {
    Ok(map(core::client()?.adb_bridge_info()))
}

struct Forwarder(StreamSink<AdbBridgeState>);

impl AdbBridgeListener for Forwarder {
    fn on_adb_bridge(&self, info: conduit_ffi::AdbBridgeInfo) {
        let _ = self.0.add(map(info));
    }
}

pub fn watch_adb_bridge(sink: StreamSink<AdbBridgeState>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_adb_bridge(Arc::new(Forwarder(sink)));
    core::lock()?.replace_sub("adb_bridge", sub);
    Ok(())
}

pub async fn adb_bridge_set_enabled(enabled: bool) -> Result<AdbBridgeState, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.adb_bridge_set_enabled(enabled).await }).await.map(map)
}

/// Records the port adbd was armed on (after `adb -s <usb serial> tcpip <port>`).
pub async fn adb_bridge_arm(port: u16) -> Result<AdbBridgeState, BridgeError> {
    if port < 49152 {
        return Err(BridgeError::new(super::types::ErrorKind::InvalidArgument, "port must be 49152-65535"));
    }
    let c = core::client()?;
    on_runtime(async move { c.adb_bridge_arm(port).await }).await.map(map)
}

pub async fn adb_bridge_disarm() -> Result<AdbBridgeState, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.adb_bridge_disarm().await }).await.map(map)
}

/// Starts the local proxy; returns the loopback port for `adb connect 127.0.0.1:<port>`.
pub async fn start_adb_bridge() -> Result<u16, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.start_adb_bridge().await }).await
}

pub fn stop_adb_bridge() -> Result<(), BridgeError> {
    core::client()?.stop_adb_bridge();
    Ok(())
}

#[flutter_rust_bridge::frb(sync)]
pub fn adb_bridge_local_port() -> Option<u16> {
    core::client().ok()?.adb_bridge_local_port()
}

/// The serial adb uses for the bridge (`127.0.0.1:<port>`), so tunnel hooks skip it.
pub fn set_adb_bridge_serial(serial: Option<String>) -> Result<(), BridgeError> {
    core::client()?.set_adb_bridge_serial(serial).map_err(BridgeError::from)
}
