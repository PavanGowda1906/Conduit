//! Linux desktop integration for Conduit: XDG paths, settings, secret storage, freedesktop
//! notifications, clipboard, LAN discovery and a capability probe. See `docs/linux/PLAN.md`.
//!
//! Privacy rules (CLAUDE.md rule 1) apply to every module: notification text, clipboard
//! contents, session keys and secret payloads are never logged or written anywhere except the
//! secret store itself. Errors carry lengths, counts and names, never content.
//!
//! Module map (macOS reference in parentheses):
//! - [`paths`]: XDG base directories (Application Support).
//! - [`settings`]: JSON settings file, 0600, atomic writes (UserDefaults, `DefaultsKeys.swift`).
//! - [`secrets`]: each phone's pairing secret in the Secret Service or a 0600 file (`SessionSecretStore`,
//!   `PairingSecretPayload.swift`, same `CNDT` payload).
//! - [`notify`]: `org.freedesktop.Notifications` client (`FloatingToastController`).
//! - [`clipboard`]: wl-clipboard / xclip backend and the echo guard (`ClipboardSync.swift`).
//! - [`lan`]: mDNS discovery and endpoint ordering (`LanEndpointHelpers.swift`).
//! - [`network`]: resume and network-change events, for an immediate redial.
//! - [`screen_lock`]: when the screen locks, so secrets in memory can go.
//! - [`caps`]: honest capability probe for the UI.
//! - [`phone_apps`]: phone apps in the computer's app menu (`PhoneAppBundle.swift`).
//! - [`sound_output`]: the name of the default sound output, for the phone sound picker.
//! - [`hyprland`]: Hyprland IPC (window queries, dispatches, events) for PC Mode placement.
//! - [`remote_input`]: Remote PC input injection (Wayland virtual input, uinput, ydotool), media
//!   keys, screen lock and `grim` capture.

pub mod bluetooth;
pub mod caps;
pub mod clipboard;
pub mod firewall;
mod dbus;
pub mod hyprland;
pub mod lan;
pub mod network;
pub mod notify;
pub mod paths;
pub mod phone_apps;
/// Remote PC: input injection, media keys, lock and screen capture for the phone's remote control.
pub mod remote_input;
pub mod screen_lock;
pub mod secrets;
pub mod settings;
pub mod sound_output;
pub mod upstream;

pub use caps::Capabilities;
pub use clipboard::{ClipboardBackend, ClipboardChange, EchoGuard};
pub use lan::{Discovery, EndpointCandidate};
pub use notify::{Alert, Notifier, NotifierEvent, Urgency};
pub use secrets::{PairedDevice, SecretBackend, SecretError, SecretStore, StoredPhone, StoredPhones};
pub use settings::{PhoneEntry, Settings, TransportModeSetting};
