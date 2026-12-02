//! Persistent loopback tunnel to the Android companion.
//!
//! All sockets target `127.0.0.1` (the phone is reached through `adb forward`).

pub mod apps_camera;
mod clipboard;
pub mod handoff;
mod config;
mod error;
mod hooks;
mod io;
mod manager;
pub mod notifications;
pub mod pairing;
mod state;
pub mod telemetry;

pub use clipboard::{
    parse_pm_path, pump_frames, valid_apk_path, AdbAgentLauncher, AgentIo, AgentLauncher, ClipboardPushEvent,
    LaunchFuture, ShellClipboardWatcher, WatcherError, AGENT_CLASS,
};
pub use config::TransportConfig;
pub use error::TransportError;
pub use hooks::{AdbCliHooks, AdbHooks, HookError, HookFuture, NoopHooks};
pub use manager::TransportHandle;
pub use pairing::{pair_with_uri, PairingListener};
pub use state::{Backoff, ConnectionState};
pub use conduit_protocol::{PairedCredentials, PairingUri};

pub use apps_camera::{CameraOrientationFeed, OrientationUpdate};
pub use handoff::{ScreenshotFeed, ScreenshotUpdate};
pub use conduit_protocol::{AppEntry, AppIcon, CameraSensorInfo, OrientationEvent, ScreenshotEvent};
pub use conduit_protocol::{ClipboardEchoGuard, ClipFrame};
pub use conduit_protocol::{
    BatteryState, CallState, ChargeSource, ClipImage, MediaState, TelemetrySnapshot,
};
pub use conduit_protocol::device::{CallAction, CallPhase, MediaAction};
pub use conduit_protocol::{
    HelloInfo, NotificationAction, NotificationPushEvent, NotificationRecord, NotificationRef,
    NotificationSnapshot, PermissionsState, Push, RpcResponse,
};
