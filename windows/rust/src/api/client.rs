//! Client lifecycle, connection state and route.

use super::system::{ConnectionProblem, PhoneInfo};
use super::types::{BridgeError, Route, TunnelState};
use crate::core::{self, on_runtime};
use crate::frb_generated::StreamSink;
use conduit_ffi::{ConduitClient, SessionListener, SessionSnapshot};
use std::sync::{Arc, Mutex};

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
    // A crash dump would hold alert text and keys.
    conduit_host::crash::opt_out_of_crash_reports();
}

/// Version string of this bridge (shown in Settings > About).
#[flutter_rust_bridge::frb(sync)]
pub fn bridge_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Puts `client` in place of the current one, which is disconnected and dropped.
pub(crate) fn install_client(client: Arc<ConduitClient>) -> Result<(), BridgeError> {
    let old = {
        let mut s = core::lock()?;
        s.cancel_all();
        s.client.replace(client)
    };
    crate::remote_pc::forget();
    crate::wireless::forget();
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
    crate::remote_pc::forget();
    crate::wireless::forget();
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
    core::client().map(|c| c.session().state.into()).unwrap_or(TunnelState::Disconnected)
}

/// Without a client, `None`.
#[flutter_rust_bridge::frb(ignore)]
pub fn current_route() -> Option<Route> {
    core::client().ok().map(|c| c.session().route.into())
}

/// Calls `send` with one part of the session snapshot, each time that part changes.
struct PartForwarder<T, P, S> {
    last: Mutex<Option<T>>,
    part: P,
    send: S,
}

impl<T, P, S> SessionListener for PartForwarder<T, P, S>
where
    T: Clone + PartialEq + Send,
    P: Fn(SessionSnapshot) -> T + Send + Sync,
    S: Fn(T) + Send + Sync,
{
    fn on_session(&self, snapshot: SessionSnapshot) {
        let now = (self.part)(snapshot);
        let Ok(mut last) = self.last.lock() else { return };
        if last.as_ref() != Some(&now) {
            *last = Some(now.clone());
            // A closed Dart stream (hot restart) just drops events until the next watch call.
            (self.send)(now);
        }
    }
}

fn watch_part<T: Clone + PartialEq + Send + 'static>(
    name: &'static str,
    part: impl Fn(SessionSnapshot) -> T + Send + Sync + 'static,
    send: impl Fn(T) + Send + Sync + 'static,
) -> Result<(), BridgeError> {
    let sub = core::client()?.subscribe_session(Arc::new(PartForwarder { last: Mutex::new(None), part, send }));
    core::lock()?.replace_sub(name, sub);
    Ok(())
}

/// Streams connection state; emits the current state first. A new call replaces the old stream.
pub fn watch_state(sink: StreamSink<TunnelState>) -> Result<(), BridgeError> {
    watch_part("state", |s| TunnelState::from(s.state), move |s| {
        let _ = sink.add(s);
    })
}

/// Streams the active route; emits the current route first. A new call replaces the old stream.
pub fn watch_route(sink: StreamSink<Route>) -> Result<(), BridgeError> {
    watch_part("route", |s| Route::from(s.route), move |r| {
        let _ = sink.add(r);
    })
}

/// The tunnel as one value: state, route, phone and the last problem always belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub state: TunnelState,
    pub route: Route,
    /// Counts up with each new session.
    pub epoch: u32,
    pub phone: Option<PhoneInfo>,
    pub problem: Option<ConnectionProblem>,
}

impl From<SessionSnapshot> for SessionInfo {
    fn from(s: SessionSnapshot) -> Self {
        Self {
            state: s.state.into(),
            route: s.route.into(),
            epoch: u32::try_from(s.epoch).unwrap_or(u32::MAX),
            phone: s.peer.map(PhoneInfo::from),
            problem: s.problem.map(ConnectionProblem::from),
        }
    }
}

/// The whole session as one value; emits the current one first. A new call replaces the old stream.
pub fn watch_session(sink: StreamSink<SessionInfo>) -> Result<(), BridgeError> {
    watch_part("session", SessionInfo::from, move |s| {
        let _ = sink.add(s);
    })
}

struct PresenceForwarder(StreamSink<bool>);

impl conduit_ffi::UsbPresenceListener for PresenceForwarder {
    fn on_usb_presence(&self, presence: conduit_ffi::UsbPhonePresence) {
        let _ = self.0.add(presence.state == conduit_ffi::UsbPhoneState::Present);
    }
}

/// Whether the paired phone is on the cable, with Conduit on it. The serial stays in Rust.
pub fn watch_usb_presence(sink: StreamSink<bool>) -> Result<(), BridgeError> {
    let sub = core::client()?.subscribe_usb_presence(Arc::new(PresenceForwarder(sink)));
    core::lock()?.replace_sub("usb", sub);
    Ok(())
}

/// Checks the connection now instead of waiting for the next heartbeat.
pub fn probe_now() -> Result<(), BridgeError> {
    core::client()?.probe_now();
    Ok(())
}

/// Keeps the current route while something would break if it changed (a transfer, a mirror).
pub fn set_route_hold(hold: bool) -> Result<(), BridgeError> {
    core::client()?.set_route_hold(hold);
    Ok(())
}

pub fn redial_when_idle() -> Result<(), BridgeError> {
    core::client()?.redial_when_idle();
    Ok(())
}

/// This PC's address on the current network route, or `None`.
pub fn lan_local_address() -> Option<String> {
    core::client().ok()?.lan_local_address()
}

/// Round-trip ping in milliseconds.
pub async fn ping_ms() -> Result<u64, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.send_ping().await }).await
}
