//! Conduit binary wire protocol: framing, PFS challenge-response auth, pairing, RPC and push codecs.
//!
//! Wire header (12 bytes, all integers little-endian):
//! `magic:u16 (0x4332) | flags:u8 | kind:u8 | stream_id:u32 | payload_len:u32`

pub mod adb_bridge;
pub mod aead;
pub mod apps_camera;
pub mod auth;
pub mod ble;
pub mod calls;
pub mod clipboard;
pub mod contacts;
pub mod device;
pub mod ecdh;
pub mod error;
pub mod frame;
pub mod handoff;
pub mod lan;
pub mod media;
pub mod notif;
pub mod pairing;
pub mod player;
pub mod remote_pc;
pub mod rpc;
pub mod share;
pub mod stream;
pub mod surfaces;
pub mod vfs;
mod wire;

pub use apps_camera::{
    compute_capture_orientation, is_valid_package, AppEntry, AppIcon, CameraSensorInfo, OrientationEvent, TorchAction,
    TorchState,
};
pub use aead::{
    derive_directional_keys, derive_session_keys, DirectionalCipher, Role, SessionCipher,
    FLAG_ENCRYPTED,
};
pub use auth::{
    new_nonce, AuthErrorCode, ClientHandshake, ServerHandshake, SessionRole, MAC_LEN, NONCE_LEN,
    PROTOCOL_VERSION,
};
pub use ecdh::{ct_eq, hex_lower, PUB_KEY_LEN, SHARED_SECRET_LEN};
pub use error::ProtocolError;
pub use frame::{
    Frame, FrameKind, Header, HEADER_LEN, MAGIC, MAX_PAYLOAD, MAX_WIRE_PAYLOAD, TAG_LEN,
};
pub use clipboard::{ClipDigest, ClipFrame, ClipHeader, ClipKind, ClipboardEchoGuard, CLIP_HEADER_LEN, CLIP_MAGIC};
pub use device::{
    BatteryState, CallState, ChargeSource, ClipImage, MacTheme, MediaState, PhoneTheme, TelemetrySnapshot,
};
pub use handoff::{
    decode_screenshot_watch, encode_screenshot_watch, is_handoff_image_path, is_jpeg, ScreenshotEvent,
    MAX_PREVIEW_JPEG_BYTES, PREVIEW_MAX_EDGE,
};
pub use notif::{
    Live, LiveKind, NotificationAction, NotificationPushEvent, NotificationRecord, NotificationRef,
    NotificationSnapshot, PermissionsState,
};
pub use pairing::{
    is_allowed_lan_ip, new_pairing_token, pair_err_frame, pubkey_fingerprint, PairErrorCode,
    PairedCredentials, PairingInitiator, PairingResponder, PairingResponderAttempt, PairingUri,
    PAIRING_MAX_FAILED_ATTEMPTS, PAIRING_MAX_PAYLOAD, PAIRING_PROTOCOL_VERSION,
    PAIRING_READ_TIMEOUT_SECS, PAIRING_TTL_SECS,
};
pub use calls::{CallCommand, CallControls, CallRoute};
pub use contacts::{Contact, ContactsFound, ContactsQuery};
pub use player::{PlayerAction, PlayerArtwork, PlayerButton, PlayerCommand, PlayerState, Rating, RatingKind};
pub use vfs::{FileEntry, MediaCategory, StorageSummary};
pub use rpc::{
    HelloInfo, PeerFeatures, Push, RpcRequest, RpcResponse, CAP_ADB_BRIDGE, CAP_KEYBOARD, CAP_LIVE_INPUT, CAP_PLAYER,
    CAP_SESSION_ROLES,
    METHOD_SYS_HELLO,
};
pub use lan::{LanStatus, MAX_LAN_HOSTS, METHOD_SYS_LAN};
pub use adb_bridge::{is_valid_armed_port, AdbBridgeStatus, ARMED_PORT_MAX, ARMED_PORT_MIN, SHARED_ADB_PORT};
pub use share::{
    decode_open_file, decode_open_url, decode_release_shared, encode_open_file, encode_open_url,
    encode_release_shared, is_allowed_share_url, is_open_file_path, is_safe_share_name, ReadSharedRequest,
    ShareContent, ShareEvent, SharedFile,
};
pub use media::{
    CameraConfig, CameraLens, CameraUpdate, InputEvent, InputKind, MediaChunk, MediaKind, MediaPhase, StreamState,
    decode_text_input, encode_text_input, EditAction, KeyPress, MediaStopReason, MirrorConfig, ScrollEvent, StartReply,
    TouchAction, TouchEvent, TouchPoint, MAX_MEDIA_AU_BYTES,
    MAX_TOUCH_POINTS, MEDIA_FLAG_CONFIG, MEDIA_FLAG_EOS, MEDIA_FLAG_KEY, MEDIA_HEADER_LEN, ROTATION_FOLLOW_GRAVITY,
};
pub use stream::{
    StreamCloseReason, StreamMessage, StreamOp, INITIAL_STREAM_WINDOW, MAX_STREAM_CHUNK,
    MIN_STREAM_ID,
};
