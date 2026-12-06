//! Host-platform services for Conduit on Windows and Linux (and macOS development builds).
//!
//! Privacy (same rules as the Mac app): nothing here logs or writes phone content, session keys or
//! credential payloads; secret buffers are zeroized after use.

pub mod adb;
pub mod clipboard;
pub mod creds;
pub mod discovery;
pub mod gateway;
pub mod host;
pub mod hotkeys;
pub mod lan;
#[cfg(target_os = "linux")]
pub mod linux_desktop;
#[cfg(target_os = "linux")]
pub mod linux_x11;
pub mod settings;
pub mod window;
pub mod winmgmt;
