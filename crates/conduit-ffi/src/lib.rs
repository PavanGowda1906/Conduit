//! UniFFI bridge exposing the transport to Swift. All exported types are flat and `Send + Sync`.

use conduit_transport::{
    AdbCliHooks, AdbHooks, ConnectionState, NoopHooks, TransportConfig, TransportError,
    TransportHandle,
};
use std::sync::Arc;
use tokio::runtime::Runtime;

uniffi::setup_scaffolding!();

/// Port the Android companion listens on (device side) and the default host-side forward.
pub const COMPANION_PORT: u16 = 27777;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnState {
    Disconnected,
    EnsuringForward,
    StartingService,
    Connecting,
    Handshaking,
    Active,
    Reconnecting,
}

impl From<ConnectionState> for ConnState {
    fn from(s: ConnectionState) -> Self {
        match s {
            ConnectionState::Disconnected => Self::Disconnected,
            ConnectionState::EnsuringForward => Self::EnsuringForward,
            ConnectionState::StartingService => Self::StartingService,
            ConnectionState::Connecting => Self::Connecting,
            ConnectionState::Handshaking => Self::Handshaking,
            ConnectionState::Active => Self::Active,
            ConnectionState::Reconnecting => Self::Reconnecting,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PeerInfo {
    pub protocol_version: u32,
    pub sdk_int: u32,
    pub app_version: String,
    pub device_model: String,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ConduitError {
    #[error("invalid argument: {reason}")]
    InvalidArgument { reason: String },
    #[error("not connected")]
    NotConnected,
    #[error("timed out")]
    Timeout,
    #[error("transport error: {message}")]
    Transport { message: String },
}

impl From<TransportError> for ConduitError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::NotConnected | TransportError::Aborted => Self::NotConnected,
            TransportError::Timeout => Self::Timeout,
            other => Self::Transport { message: other.to_string() },
        }
    }
}

/// Receives every state change (and the current state immediately on subscribe).
#[uniffi::export(with_foreign)]
pub trait StateListener: Send + Sync {
    fn on_state(&self, state: ConnState);
}

#[derive(uniffi::Object)]
pub struct StateSubscription {
    task: tokio::task::AbortHandle,
}

#[uniffi::export]
impl StateSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

#[derive(uniffi::Object)]
pub struct ConduitClient {
    runtime: Option<Runtime>,
    handle: TransportHandle,
}

#[uniffi::export]
impl ConduitClient {
    /// `secret` is the session secret shared with the phone (>= 16 bytes).
    /// When `adb_path` is set, the tunnel runs `adb forward` and starts the companion service on
    /// every (re)connect; otherwise the forward is assumed to exist.
    #[uniffi::constructor]
    pub fn new(
        secret: Vec<u8>,
        port: u16,
        adb_path: Option<String>,
        adb_serial: Option<String>,
    ) -> Result<Arc<Self>, ConduitError> {
        if secret.len() < 16 {
            return Err(ConduitError::InvalidArgument { reason: "secret must be at least 16 bytes".into() });
        }
        let hooks: Arc<dyn AdbHooks> = match adb_path {
            Some(path) => Arc::new(
                AdbCliHooks::new(path, adb_serial, AdbCliHooks::DEFAULT_PACKAGE, COMPANION_PORT)
                    .map_err(|e| ConduitError::InvalidArgument { reason: e.to_string() })?,
            ),
            None => Arc::new(NoopHooks),
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("conduit-net")
            .enable_all()
            .build()
            .map_err(|e| ConduitError::Transport { message: e.to_string() })?;
        let handle = {
            let _guard = runtime.enter();
            TransportHandle::spawn(TransportConfig::new(port, secret), hooks)
        };
        Ok(Arc::new(Self { runtime: Some(runtime), handle }))
    }

    /// Starts maintaining the tunnel (auto-reconnect). Returns immediately.
    pub fn connect(&self) {
        self.handle.connect();
    }

    pub fn disconnect(&self) {
        self.handle.disconnect();
    }

    /// Round-trip time of a `PING`, in milliseconds.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_ping(&self) -> Result<u64, ConduitError> {
        let rtt = self.handle.ping().await?;
        Ok(u64::try_from(rtt.as_millis()).unwrap_or(u64::MAX))
    }

    pub fn state(&self) -> ConnState {
        self.handle.state().into()
    }

    pub fn peer_info(&self) -> Option<PeerInfo> {
        self.handle.peer_info().map(|i| PeerInfo {
            protocol_version: u32::from(i.protocol_version),
            sdk_int: i.sdk_int,
            app_version: i.app_version,
            device_model: i.device_model,
        })
    }

    /// Streams state changes to `listener` until cancelled or the client is dropped.
    pub fn subscribe_state(&self, listener: Arc<dyn StateListener>) -> Arc<StateSubscription> {
        let mut rx = self.handle.subscribe_state();
        let task = match &self.runtime {
            Some(rt) => rt.spawn(async move {
                let first = *rx.borrow_and_update();
                listener.on_state(first.into());
                while rx.changed().await.is_ok() {
                    let s = *rx.borrow_and_update();
                    listener.on_state(s.into());
                }
            }),
            None => tokio::spawn(async {}),
        };
        Arc::new(StateSubscription { task: task.abort_handle() })
    }
}

impl Drop for ConduitClient {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_secret() {
        assert!(matches!(
            ConduitClient::new(vec![0; 4], 27777, None, None),
            Err(ConduitError::InvalidArgument { .. })
        ));
    }

    #[test]
    fn starts_disconnected() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        assert_eq!(c.state(), ConnState::Disconnected);
        assert!(c.peer_info().is_none());
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe() {
        assert_send_sync::<ConduitClient>();
        assert_send_sync::<StateSubscription>();
        assert_send_sync::<ConnState>();
    }
}
