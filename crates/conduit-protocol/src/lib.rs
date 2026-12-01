//! Conduit binary wire protocol: framing, challenge-response auth, RPC and push codecs.
//!
//! Wire header (12 bytes, all integers little-endian):
//! `magic:u16 (0x4332) | flags:u8 | kind:u8 | stream_id:u32 | payload_len:u32`

pub mod apps_camera;
pub mod auth;
pub mod clipboard;
pub mod device;
pub mod error;
pub mod frame;
pub mod handoff;
pub mod notif;
pub mod rpc;
pub mod vfs;
mod wire;

pub use apps_camera::{
    compute_capture_orientation, is_valid_package, AppEntry, AppIcon, CameraSensorInfo, OrientationEvent,
};
pub use auth::{
    new_nonce, AuthErrorCode, ClientHandshake, ServerHandshake, MAC_LEN, NONCE_LEN,
    PROTOCOL_VERSION,
};
pub use error::ProtocolError;
pub use frame::{Frame, FrameKind, Header, HEADER_LEN, MAGIC, MAX_PAYLOAD};
pub use clipboard::{ClipDigest, ClipFrame, ClipHeader, ClipKind, ClipboardEchoGuard, CLIP_HEADER_LEN, CLIP_MAGIC};
pub use device::{
    BatteryState, CallState, ChargeSource, ClipImage, MediaState, TelemetrySnapshot,
};
pub use handoff::{
    decode_screenshot_watch, encode_screenshot_watch, is_jpeg, is_screenshot_vfs_path, ScreenshotEvent,
    MAX_PREVIEW_JPEG_BYTES, PREVIEW_MAX_EDGE,
};
pub use notif::{
    NotificationAction, NotificationPushEvent, NotificationRecord, NotificationRef,
    NotificationSnapshot, PermissionsState,
};
pub use vfs::{FileEntry, MediaCategory, StorageSummary};
pub use rpc::{HelloInfo, Push, RpcRequest, RpcResponse, METHOD_SYS_HELLO};
