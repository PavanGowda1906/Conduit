//! Process-wide plumbing shared by the `api` modules (not exposed to Dart).
//!
//! The client lives in Rust, not Dart: a Flutter hot restart re-runs Dart but keeps this state,
//! so it never creates a second client competing for the phone's single control session.
//! Every async client call runs on [`runtime`], since the client's futures need a tokio context.

use crate::api::types::BridgeError;
use conduit_ffi::{
    AdbBridgeSubscription, CameraOrientationSubscription, ClipboardSubscription, ConduitClient, NotificationSubscription,
    RouteSubscription, ScreenshotSubscription, ShareSubscription, StateSubscription, TelemetrySubscription,
};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tokio::runtime::Runtime;

/// The companion's control port on the phone (`adb forward` target and LAN listener).
pub const COMPANION_PORT: u16 = 27777;

/// A live subscription of any kind; cancelled when replaced or when the client goes away
/// (the FFI subscriptions do not cancel on drop).
pub trait Cancel: Send + Sync {
    fn cancel_now(&self);
}

macro_rules! cancellable {
    ($($t:ty),* $(,)?) => { $(impl Cancel for $t { fn cancel_now(&self) { self.cancel(); } })* };
}
cancellable!(
    StateSubscription,
    RouteSubscription,
    NotificationSubscription,
    TelemetrySubscription,
    ClipboardSubscription,
    CameraOrientationSubscription,
    AdbBridgeSubscription,
    ScreenshotSubscription,
    ShareSubscription,
);

#[derive(Default)]
pub struct Slot {
    pub client: Option<Arc<ConduitClient>>,
    /// Keyed by stream name ("state", "route", ...): one live subscription per stream.
    pub subs: Vec<(&'static str, Arc<dyn Cancel>)>,
}

impl Slot {
    pub fn cancel_all(&mut self) {
        for (_, s) in self.subs.drain(..) {
            s.cancel_now();
        }
    }

    /// Stores `sub` under `name`, cancelling the previous one.
    pub fn replace_sub(&mut self, name: &'static str, sub: Arc<dyn Cancel>) {
        if let Some(i) = self.subs.iter().position(|(n, _)| *n == name) {
            let (_, old) = self.subs.remove(i);
            old.cancel_now();
        }
        self.subs.push((name, sub));
    }
}

fn slot() -> &'static Mutex<Slot> {
    static SLOT: OnceLock<Mutex<Slot>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Slot::default()))
}

pub fn lock() -> Result<MutexGuard<'static, Slot>, BridgeError> {
    slot().lock().map_err(|_| BridgeError::platform("client state poisoned"))
}

/// Runtime for bridge-side async work (client calls, discovery, clipboard).
pub fn runtime() -> Result<&'static Runtime, BridgeError> {
    static RT: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("conduit-bridge")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| BridgeError::platform(format!("runtime: {e}")))
}

/// The current client, or `NoClient`.
pub fn client() -> Result<Arc<ConduitClient>, BridgeError> {
    lock()?.client.clone().ok_or_else(BridgeError::no_client)
}

/// Runs a client future on the bridge runtime and maps its error.
pub async fn on_runtime<T, F>(fut: F) -> Result<T, BridgeError>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T, conduit_ffi::ConduitError>> + Send + 'static,
{
    match runtime()?.spawn(fut).await {
        Ok(r) => r.map_err(BridgeError::from),
        Err(e) => Err(BridgeError::platform(format!("task failed: {e}"))),
    }
}
