//! Preferences storage (non-sensitive), see `conduit_host::prefs`.

use super::types::BridgeError;

#[flutter_rust_bridge::frb(sync)]
pub fn load_prefs() -> String {
    conduit_host::prefs::load().ok().flatten().unwrap_or_else(|| "{}".to_string())
}

pub fn save_prefs(json: String) -> Result<(), BridgeError> {
    conduit_host::prefs::save(&json).map_err(|e| BridgeError::platform(e.to_string()))
}

/// Per-user app data folder (icon cache lives under it), or empty when unknown.
#[flutter_rust_bridge::frb(sync)]
pub fn app_data_dir() -> String {
    conduit_host::prefs::app_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}
