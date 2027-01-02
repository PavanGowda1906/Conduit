//! Persistent USB-preferred / LAN-failover encrypted tunnel to the Android companion.
//!
//! Connects via `127.0.0.1` (`adb forward`) when USB is attached, or directly over private LAN TCP
//! with Protocol v3 PFS + ChaCha20-Poly1305 encryption when USB is unavailable.

pub mod apps_camera;
mod adb_pace;
pub mod bridge;
mod clipboard;
pub mod handoff;
mod config;
mod dial;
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
pub mod usb_pair;
mod usb_gate;
pub mod usb_watch;

/// The one mutex-poisoning policy (R-23): a panic under a lock never makes later work silently
/// skip (a stream with no credit forever, a child not killed, a server not stopped); the data is
/// still used, as the caches already do.
pub fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

// R-27: only what another crate or the integration tests use is re-exported.
pub use clipboard::{
    pump_frames, AdbAgentLauncher, AgentIo, AgentLauncher, ClipboardPushEvent, LaunchFuture, ShellClipboardWatcher,
    WatcherError,
};
pub use config::{LanEndpoint, SessionSecret, TransportConfig, TransportMode, TransportRoute, DEFAULT_RPC_TIMEOUT};
pub use bridge::{is_bridge_serial, is_reserved_local_port, BridgeConfig, BridgeError, BridgeHandle, SendWindow};
pub use dial::Cable;
pub use error::TransportError;
pub use hooks::{AdbCliHooks, AdbHooks, HookError, HookFuture, NoopHooks};
pub use manager::{BusyGuard, TransportHandle, PROBE_TIMEOUT};
pub use pairing::{pair_with_uri, PairingListener, PairingOutcome, ReverseDialer, PAIR_KNOCK_MAGIC};
pub use session_feed::{run_session_feed, SessionDown, SessionFeed};
pub use state::{ConnectionState, SessionSnapshot};
pub use usb_pair::{pair_over_usb, parse_usb_pair_output, UsbPairOffer};
pub use usb_gate::{UsbCable, UsbPolicy};
pub use usb_watch::{presence_channel, spawn_adb_new_phone_watch, spawn_adb_usb_watch, NewPhone, UsbPresence, UsbWatch};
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
pub use conduit_protocol::{CallCommand, CallControls, CallRoute};
pub use conduit_protocol::{
    HelloInfo, NotificationAction, NotificationPushEvent, NotificationRecord, NotificationRef,
    NotificationSnapshot, PermissionsState, Push, RpcResponse,
};
