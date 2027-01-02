//! Host-platform services for Conduit for Windows.
//!
//! Privacy (same rules as the Mac app): nothing here logs or writes phone content, session keys or
//! credential payloads; secret buffers are zeroized after use.

pub mod adapters;
pub mod adb;
pub mod ble;
pub mod clipboard;
pub mod companion;
pub mod crash;
pub mod creds;
pub mod diag;
pub mod dib;
pub mod discovery;
pub mod gateway;
pub mod hold;
pub mod host;
pub mod hotkeys;
pub mod lan;
pub mod names;
pub mod prefs;
pub mod proc;
pub mod upstream;
pub mod usb_pair;
pub mod window;
pub mod winmgmt;

#[cfg(test)]
mod testdir;
