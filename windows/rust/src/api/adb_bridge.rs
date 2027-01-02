//! Wireless scrcpy: adb over the encrypted tunnel (see `conduit_host::wireless`). adbd on the phone listens on 5555, which
//! it shares with Shizuku; this PC's end binds `127.0.0.1` only.

use super::types::BridgeError;
use crate::core::{self, runtime};
use crate::frb_generated::StreamSink;
use crate::wireless;
use conduit_ffi::AdbBridgeListener;
use std::future::Future;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbBridgeState {
    /// The phone app can do it.
    pub supported: bool,
    /// The phone's own switch.
    pub enabled: bool,
    pub armed_port: Option<u16>,
    /// This PC's end, while it runs.
    pub local_port: Option<u16>,
    /// Checked: it leads to the paired phone.
    pub ready: bool,
}

fn now(i: conduit_ffi::AdbBridgeInfo) -> AdbBridgeState {
    AdbBridgeState {
        supported: i.supported,
        enabled: i.enabled,
        armed_port: i.armed_port,
        local_port: core::client().ok().and_then(|c| c.adb_bridge_local_port()),
        ready: wireless::bridge_serial().is_some(),
    }
}

pub fn adb_bridge_state() -> Result<AdbBridgeState, BridgeError> {
    Ok(now(core::client()?.adb_bridge_info()))
}

struct Forwarder(StreamSink<AdbBridgeState>);

impl AdbBridgeListener for Forwarder {
    fn on_adb_bridge(&self, info: conduit_ffi::AdbBridgeInfo) {
        let _ = self.0.add(now(info));
    }
}

/// The phone's side; emits the current state first.
pub fn watch_adb_bridge(sink: StreamSink<AdbBridgeState>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_adb_bridge(Arc::new(Forwarder(sink)));
    core::lock()?.replace_sub("adb_bridge", sub);
    Ok(())
}

async fn on_rt<T: Send + 'static>(f: impl Future<Output = Result<T, BridgeError>> + Send + 'static) -> Result<T, BridgeError> {
    runtime()?.spawn(f).await.map_err(|_| BridgeError::platform("task failed"))?
}

/// The user's click: turns it on at the phone and opens 5555, over the cable or the phone's paired Wireless debugging.
/// `NeedsUsb`: the cable is needed once.
pub async fn arm_wireless() -> Result<(), BridgeError> {
    on_rt(wireless::arm()).await
}

/// After the phone came back over the network: connects again if the user had it on.
pub async fn resume_wireless() -> Result<(), BridgeError> {
    on_rt(async { wireless::resume(true).await.map(|_| ()) }).await
}

/// The connection is gone, or the app ends. Changes nothing on the phone.
pub async fn release_wireless() -> Result<(), BridgeError> {
    on_rt(async {
        wireless::let_go().await;
        Ok(())
    })
    .await
}

/// The user's click: nothing is forwarded any more. 5555 stays open for Shizuku.
pub async fn disarm_wireless() -> Result<(), BridgeError> {
    on_rt(wireless::disarm()).await
}
