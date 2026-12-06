//! System hotkeys for Mirror Mode / PC Mode (Windows `RegisterHotKey`; unsupported elsewhere).

use super::types::BridgeError;
use crate::frb_generated::StreamSink;
use conduit_host::hotkeys::Hotkeys;
use std::sync::{Mutex, OnceLock};

fn slot() -> &'static Mutex<Option<Hotkeys>> {
    static S: OnceLock<Mutex<Option<Hotkeys>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

/// Starts the hotkey thread (once); pressed hotkey ids arrive on `sink`. Returns false when
/// system hotkeys are not available on this platform.
pub fn hotkeys_start(sink: StreamSink<i32>) -> Result<bool, BridgeError> {
    let mut s = slot().lock().map_err(|_| BridgeError::platform("hotkeys poisoned"))?;
    if s.is_some() {
        return Ok(true);
    }
    let started = Hotkeys::start(move |id| {
        let _ = sink.add(id);
    });
    let ok = started.is_some();
    *s = started;
    Ok(ok)
}

/// `modifiers`: 1 Alt, 2 Ctrl, 4 Shift, 8 Win. `vk`: Windows virtual-key code.
pub fn hotkey_register(id: i32, modifiers: u32, vk: u32) -> Result<bool, BridgeError> {
    let s = slot().lock().map_err(|_| BridgeError::platform("hotkeys poisoned"))?;
    Ok(s.as_ref().map(|h| h.register(id, modifiers, vk)).unwrap_or(false))
}

pub fn hotkey_unregister(id: i32) -> Result<(), BridgeError> {
    let s = slot().lock().map_err(|_| BridgeError::platform("hotkeys poisoned"))?;
    if let Some(h) = s.as_ref() {
        h.unregister(id);
    }
    Ok(())
}

#[flutter_rust_bridge::frb(sync)]
pub fn foreground_process_id() -> u32 {
    conduit_host::hotkeys::foreground_process_id()
}
