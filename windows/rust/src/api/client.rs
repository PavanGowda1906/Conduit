//! Client lifecycle, connection state and route.

use super::types::{BridgeError, TunnelState, Route};
use crate::core::{self, on_runtime, COMPANION_PORT};
use crate::frb_generated::StreamSink;
use conduit_ffi::{ConduitClient, RouteListener, StateListener};
use std::sync::Arc;

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// Version string of this bridge (shown in Settings > About).
#[flutter_rust_bridge::frb(sync)]
pub fn bridge_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Replaces the client. The secret is wiped after use; `adb_serial` pins the paired phone so a
/// second phone with the companion on USB is never addressed.
pub fn create_client(
    mut secret: Vec<u8>,
    adb_path: Option<String>,
    adb_serial: Option<String>,
) -> Result<(), BridgeError> {
    let built = ConduitClient::new(secret.clone(), COMPANION_PORT, adb_path, adb_serial);
    zeroize::Zeroize::zeroize(&mut secret);
    let client = built?;
    let old = {
        let mut s = core::lock()?;
        s.cancel_all();
        s.client.replace(client)
    };
    if let Some(old) = old {
        old.disconnect();
        // Dropped here, on a bridge worker thread (never inside a tokio task): the client owns a
        // runtime, and dropping a runtime inside async context panics.
        drop(old);
    }
    Ok(())
}

/// Drops the client (unpair / quit).
pub fn drop_client() -> Result<(), BridgeError> {
    let old = {
        let mut s = core::lock()?;
        s.cancel_all();
        s.client.take()
    };
    if let Some(old) = old {
        old.disconnect();
    }
    Ok(())
}

#[flutter_rust_bridge::frb(sync)]
pub fn has_client() -> bool {
    core::lock().map(|s| s.client.is_some()).unwrap_or(false)
}

pub fn connect() -> Result<(), BridgeError> {
    core::client()?.connect();
    Ok(())
}

pub fn disconnect() -> Result<(), BridgeError> {
    core::client()?.disconnect();
    Ok(())
}

#[flutter_rust_bridge::frb(sync)]
pub fn current_state() -> TunnelState {
    core::client().map(|c| c.state().into()).unwrap_or(TunnelState::Disconnected)
}

struct StateForwarder(StreamSink<TunnelState>);

impl StateListener for StateForwarder {
    fn on_state(&self, state: conduit_ffi::ConnState) {
        // A closed Dart stream (hot restart) just drops events until the next watch call.
        let _ = self.0.add(state.into());
    }
}

/// Streams connection state; emits the current state first. A new call replaces the old stream.
pub fn watch_state(sink: StreamSink<TunnelState>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_state(Arc::new(StateForwarder(sink)));
    core::lock()?.replace_sub("state", sub);
    Ok(())
}

struct RouteForwarder(StreamSink<Route>);

impl RouteListener for RouteForwarder {
    fn on_route(&self, route: conduit_ffi::ActiveRoute) {
        let _ = self.0.add(route.into());
    }
}

/// Streams the active route; emits the current route first. A new call replaces the old stream.
pub fn watch_route(sink: StreamSink<Route>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_route(Arc::new(RouteForwarder(sink)));
    core::lock()?.replace_sub("route", sub);
    Ok(())
}

/// Round-trip ping in milliseconds.
pub async fn ping_ms() -> Result<u64, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.send_ping().await }).await
}
