//! Host-platform services for Conduit for Windows.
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
pub mod settings;
pub mod window;
pub mod winmgmt;
