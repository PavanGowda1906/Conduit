//! Persistent loopback tunnel to the Android companion.
//!
//! All sockets target `127.0.0.1` (the phone is reached through `adb forward`).

mod config;
mod error;
mod hooks;
mod io;
mod manager;
pub mod notifications;
mod state;

pub use config::TransportConfig;
pub use error::TransportError;
pub use hooks::{AdbCliHooks, AdbHooks, HookError, HookFuture, NoopHooks};
pub use manager::TransportHandle;
pub use state::{Backoff, ConnectionState};

pub use conduit_protocol::{
    HelloInfo, NotificationAction, NotificationPushEvent, NotificationRecord, NotificationRef,
    NotificationSnapshot, PermissionsState, Push, RpcResponse,
};
