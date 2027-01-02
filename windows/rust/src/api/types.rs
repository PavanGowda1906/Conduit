//! Plain data types handed to Dart. They mirror `conduit_ffi` types so the Dart side never sees
//! UniFFI types. `Debug` impls of anything carrying phone content must stay content-free.

/// Tunnel state (mirrors `conduit_ffi::ConnState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelState {
    Disconnected,
    EnsuringForward,
    StartingService,
    Connecting,
    Handshaking,
    Active,
    Reconnecting,
}

impl From<conduit_ffi::ConnState> for TunnelState {
    fn from(s: conduit_ffi::ConnState) -> Self {
        use conduit_ffi::ConnState as S;
        match s {
            S::Disconnected => Self::Disconnected,
            S::EnsuringForward => Self::EnsuringForward,
            S::StartingService => Self::StartingService,
            S::Connecting => Self::Connecting,
            S::Handshaking => Self::Handshaking,
            S::Active => Self::Active,
            S::Reconnecting => Self::Reconnecting,
        }
    }
}

/// How the tunnel reaches the phone (mirrors `conduit_ffi::ActiveRoute`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteKind {
    Disconnected,
    Usb,
    Wifi,
}

/// `host`/`port` are set only for `Wifi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub kind: RouteKind,
    pub host: Option<String>,
    pub port: u16,
}

impl From<conduit_ffi::ActiveRoute> for Route {
    fn from(r: conduit_ffi::ActiveRoute) -> Self {
        match r {
            conduit_ffi::ActiveRoute::Disconnected => Self { kind: RouteKind::Disconnected, host: None, port: 0 },
            conduit_ffi::ActiveRoute::Usb => Self { kind: RouteKind::Usb, host: None, port: 0 },
            conduit_ffi::ActiveRoute::Wifi { host, port } => Self { kind: RouteKind::Wifi, host: Some(host), port },
        }
    }
}

/// What went wrong (mirrors `conduit_ffi::ConduitError`, plus bridge-only cases).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidArgument,
    NotConnected,
    Timeout,
    Transport,
    /// The phone answered with an HTTP-like status (`status`).
    Remote,
    NotFound,
    PermissionDenied,
    Conflict,
    FileSystem,
    /// The phone needs Conduit in the foreground (clipboard read).
    FocusRequired,
    /// No client yet (not paired, or before `create_client`).
    NoClient,
    /// A host-platform failure (runtime, credential store, clipboard...).
    Platform,
    /// Not enough free space, on the phone or on this PC.
    StorageFull,
    AdbMissing,
    /// Works through the cable only, and the paired phone is not on it (or has not allowed adb).
    NeedsUsb,
    /// The user ended it, or something newer took its place.
    Cancelled,
    /// The phone's user turned Conduit off or disconnected this PC.
    PhoneRefused,
    PhoneBusy,
    /// The Conduit app on the phone is too old for this.
    OldPhoneApp,
    /// The phone accepted the pairing, but this PC could not save it.
    NotSavedHere,
}

/// Thrown into Dart as an exception. `message` never carries phone content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{kind:?}: {message}")]
pub struct BridgeError {
    pub kind: ErrorKind,
    pub message: String,
    /// Phone status for `Remote`, else 0.
    pub status: u16,
}

impl BridgeError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), status: 0 }
    }

    pub fn platform(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Platform, message)
    }

    pub fn no_client() -> Self {
        Self::new(ErrorKind::NoClient, "not paired")
    }
}

impl From<conduit_host::received::ReceiveError> for BridgeError {
    fn from(e: conduit_host::received::ReceiveError) -> Self {
        use conduit_host::received::ReceiveError as E;
        let kind = match &e {
            E::BadName => ErrorKind::InvalidArgument,
            E::NoFolder => ErrorKind::Platform,
            E::NameTaken => ErrorKind::Conflict,
            E::Io(io) if io.kind() == std::io::ErrorKind::StorageFull => ErrorKind::StorageFull,
            E::Io(_) => ErrorKind::FileSystem,
        };
        Self::new(kind, e.to_string())
    }
}

impl From<conduit_ffi::ConduitError> for BridgeError {
    fn from(e: conduit_ffi::ConduitError) -> Self {
        use conduit_ffi::ConduitError as E;
        match e {
            E::InvalidArgument { reason } => Self::new(ErrorKind::InvalidArgument, reason),
            E::NotConnected => Self::new(ErrorKind::NotConnected, "not connected"),
            E::Timeout => Self::new(ErrorKind::Timeout, "timed out"),
            E::Transport { message } => Self::new(ErrorKind::Transport, message),
            E::Remote { status } => Self { kind: ErrorKind::Remote, message: format!("phone status {status}"), status },
            E::NotFound => Self::new(ErrorKind::NotFound, "not found"),
            E::PermissionDenied { reason } => Self::new(ErrorKind::PermissionDenied, reason),
            E::Conflict => Self::new(ErrorKind::Conflict, "conflict"),
            E::FileSystem { message } => Self::new(ErrorKind::FileSystem, message),
            E::StorageFull => Self::new(ErrorKind::StorageFull, "not enough free space"),
            E::FocusRequired => Self::new(ErrorKind::FocusRequired, "open Conduit on the phone"),
        }
    }
}

/// A phone on USB (`adb devices -l`), for the pairing phone picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPhoneInfo {
    pub serial: String,
    pub model: String,
    /// `pm path com.conduit.companion` succeeded.
    pub has_companion: bool,
}

/// What a pasted `conduit://pair?...` code points at (no secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCodeInfo {
    pub device_name: String,
    pub host: String,
    pub port: u16,
    /// Host is loopback: pairing goes over USB through `adb forward`.
    pub over_usb: bool,
}

/// A finished pairing that waits for the user: nothing is saved or connected until
/// `confirm_pairing`. Carries no key.
#[derive(Clone, PartialEq, Eq)]
pub struct HeldPairing {
    pub device_name: String,
    /// Short code both screens show; the user compares them.
    pub sas_code: String,
}

/// A phone on USB that can be paired over the cable. The serial stays in Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbOffer {
    pub id: String,
    pub model: String,
}

/// A saved phone (no secrets). `id` is the public name of the pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPhone {
    pub id: String,
    pub name: String,
    pub in_use: bool,
}

/// The saved pairing (no secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedInfo {
    pub device_name: String,
    pub peer_short: String,
    pub last_lan_host: Option<String>,
    pub usb_serial: Option<String>,
}

/// A local network this PC can show a pairing QR code on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingNetwork {
    pub name: String,
    pub ip: String,
    pub label: String,
}
