//! Persistent USB-preferred / LAN-failover encrypted tunnel to the Android companion.
//!
//! Connects via `127.0.0.1` (`adb forward`) when USB is attached, or directly over private LAN TCP
//! with Protocol v3 PFS + ChaCha20-Poly1305 encryption when USB is unavailable.

pub mod apps_camera;
pub mod bridge;
mod clipboard;
pub mod handoff;
mod config;
mod error;
mod hooks;
mod io;
mod lan;
mod lanes;
mod manager;
pub mod media;
pub mod notifications;
pub mod pairing;
pub mod session_feed;
mod state;
pub mod telemetry;
pub mod usb_watch;

pub use clipboard::{
    parse_pm_path, pump_frames, valid_apk_path, AdbAgentLauncher, AgentIo, AgentLauncher, ClipboardPushEvent,
    LaunchFuture, ShellClipboardWatcher, WatcherError, AGENT_CLASS,
};
pub use config::{LanEndpoint, SessionSecret, TransportConfig, TransportMode, TransportRoute, DEFAULT_RPC_TIMEOUT};
pub use bridge::{
    bind_loopback_listener, is_bridge_serial, is_reserved_local_port, BridgeConfig, BridgeError, BridgeHandle,
    RecvWindow, SendWindow,
};
pub use error::TransportError;
pub use hooks::{AdbCliHooks, AdbHooks, HookError, HookFuture, NoopHooks};
pub use manager::{BusyGuard, TransportHandle, LONG_RPC_TIMEOUT};
pub use pairing::{pair_with_uri, PairingListener, PairingOutcome};
pub use session_feed::{run_session_feed, SessionDown, SessionFeed};
pub use state::{Backoff, ConnectionState, SessionSnapshot};
pub use usb_watch::{presence_channel, spawn_adb_usb_watch, UsbPresence, UsbWatch};
pub use conduit_protocol::{is_allowed_lan_ip, PairedCredentials, PairingUri};

pub use apps_camera::{CameraOrientationFeed, OrientationUpdate};
pub use media::{MediaQueue, MediaQueueStats, MediaWake, MEDIA_QUEUE_BYTES, MEDIA_QUEUE_FRAMES};
pub use handoff::{ScreenshotFeed, ScreenshotUpdate, ShareFeed, ShareUpdate};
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
