//! User settings: one JSON file at `config_dir()/settings.json`, mode 0600, written atomically.
//!
//! The Linux counterpart of the macOS UserDefaults keys in `Helpers/DefaultsKeys.swift`. Keys
//! this build does not know (written by a newer build, or by another component such as the PC
//! Mode options) are kept in [`Settings::extra`] and written back unchanged, so a downgrade or a
//! partial writer never loses them.
//!
//! [`Settings::phones`] keeps what is known about each paired phone besides its key: names, the
//! last LAN host, the USB serial its sessions proved. The secret store decides which phones
//! exist; an entry here without a key means nothing. The last LAN host lives here and not in the
//! secret store (macOS audit F-02): a route change must never rewrite the item that holds the
//! session key.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths;

/// File name inside [`paths::config_dir`].
pub const SETTINGS_FILE: &str = "settings.json";

/// Which links the tunnel may use (macOS `conduit.transportMode`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransportModeSetting {
    /// USB first, encrypted Wi-Fi as failover.
    #[default]
    Auto,
    UsbOnly,
    WifiOnly,
}

/// What is remembered about one paired phone. Never its key, never content.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PhoneEntry {
    pub peer_id: String,
    /// The name the phone gave when it was paired, or its model from the last session.
    pub name: String,
    /// The name the user gave it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_lan_host: Option<String>,
    /// adb serial proven by an authenticated session over the cable: which USB phone this is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usb_serial: Option<String>,
    /// When a session with it was last open (Unix ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_ms: Option<i64>,
    /// Its setup card on Home, until the user closes that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupCard>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// How far this computer is with setting up a phone it was just paired with.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SetupCard {
    /// adb has not reached it yet.
    Waits,
    /// What needs no question was allowed, once: what the user takes away later stays away.
    Allowed,
}

impl PhoneEntry {
    /// The nickname, else the phone's name, else a neutral word.
    pub fn display_name(&self) -> &str {
        self.nickname
            .as_deref()
            .into_iter()
            .chain([self.name.as_str()])
            .map(str::trim)
            .find(|n| !n.is_empty())
            .unwrap_or("Phone")
    }
}

/// Every persisted setting. Missing keys take their defaults; unknown keys go to `extra`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub transport_mode: TransportModeSetting,
    pub clipboard_autosync: bool,
    /// Live phone alerts as desktop notifications.
    pub floating_alerts: bool,
    /// Hide alerts from banking, OTP and other sensitive apps.
    pub hide_sensitive_apps: bool,
    pub screenshot_popups: bool,
    pub auto_copy_screenshots: bool,
    /// Every new photo and screenshot of the phone also goes into Pictures/Conduit.
    pub save_new_pictures: bool,
    /// Mirror quality preset name (`conduit-scrcpy` interprets it).
    pub mirror_preset: String,
    pub mirror_bit_rate_mbps: u32,
    pub mirror_fps: u32,
    pub stay_awake: bool,
    pub turn_screen_off: bool,
    /// `/dev/videoN` that the camera streams into (v4l2loopback), or none.
    pub camera_v4l2_sink: Option<String>,
    pub start_hidden: bool,
    pub autostart: bool,
    /// What is remembered about each paired phone, in the order they were paired.
    pub phones: Vec<PhoneEntry>,
    /// Peer id of the phone Conduit works with.
    pub active_phone: Option<String>,
    /// Unpaired while the keyring was not running: their keys are deleted once it is, and they are
    /// not listed until then.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unpair_pending: Vec<String>,
    /// Switch to another paired phone by itself when the active one is gone and that one is
    /// nearby.
    pub auto_switch_phone: bool,
    /// Plugging in a phone pairs it, with no code (its USB debugging must allow this computer).
    pub auto_pair_over_usb: bool,
    /// Look for a phone that tethers this computer's router.
    pub find_phone_behind_router: bool,
    /// The peer id of the phone last found there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_behind_router: Option<String>,
    /// Older builds: the only phone's last LAN address, moved to `phones` on load.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_lan_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_lan_host_peer: Option<String>,
    /// Explicit adb binary; `None` means `adb` on `PATH`.
    pub adb_path: Option<String>,
    /// Explicit scrcpy binary; `None` means `scrcpy` on `PATH`.
    pub scrcpy_path: Option<String>,
    /// `system`, `light` or `dark`.
    pub theme: String,
    /// The id of the What's New notes shown last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whats_new_seen: Option<String>,
    /// Keys this build does not know, preserved verbatim.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            transport_mode: TransportModeSetting::Auto,
            clipboard_autosync: false,
            floating_alerts: true,
            hide_sensitive_apps: true,
            screenshot_popups: true,
            auto_copy_screenshots: true,
            save_new_pictures: false,
            mirror_preset: "balanced".to_owned(),
            mirror_bit_rate_mbps: 8,
            mirror_fps: 60,
            stay_awake: false,
            turn_screen_off: false,
            camera_v4l2_sink: None,
            start_hidden: false,
            autostart: false,
            phones: Vec::new(),
            active_phone: None,
            unpair_pending: Vec::new(),
            auto_switch_phone: false,
            auto_pair_over_usb: true,
            find_phone_behind_router: false,
            phone_behind_router: None,
            last_lan_host: None,
            last_lan_host_peer: None,
            adb_path: None,
            scrcpy_path: None,
            // As the Mac app starts.
            theme: "dark".to_owned(),
            whats_new_seen: None,
            extra: serde_json::Map::new(),
        }
    }
}

/// Trimmed host, or `None` when empty (`LastLanHostStore.normalize`).
pub fn normalize_host(host: Option<&str>) -> Option<String> {
    host.map(str::trim).filter(|h| !h.is_empty()).map(str::to_owned)
}

impl Settings {
    /// `config_dir()/settings.json`, or an error when there is no home folder.
    pub fn path() -> io::Result<PathBuf> {
        Ok(paths::config_dir()?.join(SETTINGS_FILE))
    }

    /// Loads the user's settings. A missing or unreadable file, or no home folder, gives the
    /// defaults (a corrupt file is reported in the log by size only, never by content).
    pub fn load() -> Settings {
        match Self::path() {
            Ok(path) => Self::load_from(&path),
            Err(e) => {
                log::warn!("no settings folder ({e}); using defaults");
                Settings::default()
            }
        }
    }

    /// Writes the user's settings (creates the 0700 config directory if needed). Fails when
    /// there is no home folder.
    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn load_from(path: &Path) -> Settings {
        match std::fs::read(path) {
            Ok(bytes) => Self::from_json(&bytes).unwrap_or_else(|_| {
                log::warn!("settings file is not valid JSON ({} bytes); using defaults", bytes.len());
                Settings::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                log::warn!("settings file unreadable ({:?}); using defaults", e.kind());
                Settings::default()
            }
        }
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            paths::ensure_private_dir(parent)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        paths::write_private_atomic(path, &json)
    }

    /// Parses settings JSON. A JSON value that is not an object is an error; wrong types for
    /// known keys are an error too (the caller falls back to defaults).
    pub fn from_json(bytes: &[u8]) -> serde_json::Result<Settings> {
        let mut s: Settings = serde_json::from_slice(bytes)?;
        s.adopt_single_phone();
        Ok(s)
    }

    /// Older builds knew one phone: its address moves to that phone's entry.
    fn adopt_single_phone(&mut self) {
        let host = normalize_host(self.last_lan_host.take().as_deref());
        if let Some(peer) = self.last_lan_host_peer.take().filter(|p| !p.is_empty()) {
            let e = self.phone_entry(&peer);
            if e.last_lan_host.is_none() {
                e.last_lan_host = host;
            }
            if self.active_phone.is_none() {
                self.active_phone = Some(peer);
            }
        }
    }

    // ---- Phones ----

    pub fn phone(&self, peer_id: &str) -> Option<&PhoneEntry> {
        self.phones.iter().find(|p| p.peer_id == peer_id)
    }

    pub fn phone_mut(&mut self, peer_id: &str) -> Option<&mut PhoneEntry> {
        self.phones.iter_mut().find(|p| p.peer_id == peer_id)
    }

    /// The phone's entry, created when missing.
    pub fn phone_entry(&mut self, peer_id: &str) -> &mut PhoneEntry {
        let i = match self.phones.iter().position(|p| p.peer_id == peer_id) {
            Some(i) => i,
            None => {
                self.phones.push(PhoneEntry { peer_id: peer_id.to_owned(), ..Default::default() });
                self.phones.len() - 1
            }
        };
        &mut self.phones[i]
    }

    /// Unpair: forgets everything about that phone, and nothing about the others.
    pub fn forget_phone(&mut self, peer_id: &str) {
        self.phones.retain(|p| p.peer_id != peer_id);
        if self.active_phone.as_deref() == Some(peer_id) {
            self.active_phone = None;
        }
    }

    /// The same phone was paired again and got a new id: its entry (nickname, place in the list)
    /// carries over. The USB serial does not: the new pairing has yet to prove it.
    pub fn replace_phone(&mut self, old_peer: &str, new_peer: &str) {
        if old_peer == new_peer {
            return;
        }
        let Some(mut old) = self.phone(old_peer).cloned() else { return };
        old.usb_serial = None;
        if let Some(new) = self.phone(new_peer) {
            old.last_lan_host = new.last_lan_host.clone().or(old.last_lan_host);
            old.usb_serial = new.usb_serial.clone();
            old.last_seen_ms = new.last_seen_ms.or(old.last_seen_ms);
            if !new.name.trim().is_empty() {
                old.name = new.name.clone();
            }
            self.phones.retain(|p| p.peer_id != new_peer);
        }
        old.peer_id = new_peer.to_owned();
        if let Some(e) = self.phone_mut(old_peer) {
            *e = old;
        }
        if self.active_phone.as_deref() == Some(old_peer) {
            self.active_phone = Some(new_peer.to_owned());
        }
    }

    /// A session over the cable proved that `serial` is this phone; no other phone can be it.
    /// Returns whether anything changed.
    pub fn record_usb_serial(&mut self, peer_id: &str, serial: &str) -> bool {
        if self.phone(peer_id).is_none_or(|p| p.usb_serial.as_deref() == Some(serial)) {
            return false;
        }
        for p in &mut self.phones {
            if p.peer_id == peer_id {
                p.usb_serial = Some(serial.to_owned());
            } else if p.usb_serial.as_deref() == Some(serial) {
                p.usb_serial = None;
            }
        }
        true
    }

    // ---- Last LAN host of each phone (port of `LastLanHostStore`) ----

    pub fn lan_host_for_peer(&self, peer_id: &str) -> Option<&str> {
        self.phone(peer_id)?.last_lan_host.as_deref()
    }

    /// The first read of a phone's secret adopts the host an older payload carried; later reads
    /// keep what is stored (including a cleared host). Returns the host.
    pub fn adopt_lan_host(&mut self, peer_id: &str, legacy_host: Option<&str>) -> Option<String> {
        if let Some(p) = self.phone(peer_id) {
            return p.last_lan_host.clone();
        }
        let host = normalize_host(legacy_host);
        self.phone_entry(peer_id).last_lan_host = host.clone();
        host
    }

    /// A LAN route came up. Writes only for a phone that is still paired (a late event must not
    /// bring an unpaired phone back). Returns whether the stored value changed.
    pub fn update_lan_host(&mut self, peer_id: &str, host: &str) -> bool {
        let host = normalize_host(Some(host));
        match self.phone_mut(peer_id) {
            Some(p) if p.last_lan_host != host => {
                p.last_lan_host = host;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn defaults_match_contract() {
        let s = Settings::default();
        assert!(s.floating_alerts);
        assert!(s.hide_sensitive_apps);
        assert!(s.screenshot_popups && s.auto_copy_screenshots);
        assert!(!s.clipboard_autosync && !s.autostart && !s.save_new_pictures);
        assert_eq!(s.transport_mode, TransportModeSetting::Auto);
        // An empty object is all defaults.
        assert_eq!(Settings::from_json(b"{}").unwrap(), s);
    }

    #[test]
    fn a_saved_choice_outlives_a_new_default() {
        let s = Settings::from_json(br#"{"screenshot_popups": false, "auto_copy_screenshots": false}"#).unwrap();
        assert!(!s.screenshot_popups && !s.auto_copy_screenshots);
    }

    #[test]
    fn round_trip_preserves_unknown_keys() {
        let json = br#"{
            "transport_mode": "usb_only",
            "floating_alerts": false,
            "mirror_fps": 90,
            "future_feature": {"nested": [1, 2, 3]},
            "conduit.pcMode.options": "tiling"
        }"#;
        let s = Settings::from_json(json).unwrap();
        assert_eq!(s.transport_mode, TransportModeSetting::UsbOnly);
        assert!(!s.floating_alerts);
        assert!(s.hide_sensitive_apps);
        assert_eq!(s.mirror_fps, 90);
        assert_eq!(s.extra.len(), 2);

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("cfg/settings.json");
        s.save_to(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let back = Settings::load_from(&path);
        assert_eq!(back, s);
        assert_eq!(back.extra["future_feature"]["nested"][2], 3);
        assert_eq!(back.extra["conduit.pcMode.options"], "tiling");
    }

    #[test]
    fn missing_and_corrupt_give_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        assert_eq!(Settings::load_from(&path), Settings::default());
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        std::fs::write(&path, b"[1,2]").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
    }

    #[test]
    fn lan_hosts_belong_to_their_phone() {
        let mut s = Settings::default();
        // An event for a phone that is not (or no longer) paired is a no-op.
        assert!(!s.update_lan_host("peer-a", "192.168.1.5"));
        // The first read adopts the legacy payload host; later reads keep the stored one.
        assert_eq!(s.adopt_lan_host("peer-a", Some(" 10.0.0.2 ")).as_deref(), Some("10.0.0.2"));
        assert_eq!(s.adopt_lan_host("peer-a", Some("10.9.9.9")).as_deref(), Some("10.0.0.2"));
        assert_eq!(s.adopt_lan_host("peer-b", None), None);
        assert!(s.update_lan_host("peer-a", "10.0.0.3"));
        assert!(!s.update_lan_host("peer-a", "10.0.0.3"));
        assert!(s.update_lan_host("peer-b", "10.0.0.4"));
        assert_eq!(s.lan_host_for_peer("peer-a"), Some("10.0.0.3"));
        assert_eq!(s.lan_host_for_peer("peer-b"), Some("10.0.0.4"));
        s.forget_phone("peer-a");
        assert_eq!(s.lan_host_for_peer("peer-a"), None);
        assert_eq!(s.lan_host_for_peer("peer-b"), Some("10.0.0.4"));
    }

    #[test]
    fn the_single_phone_of_older_builds_becomes_the_active_one() {
        let s = Settings::from_json(br#"{"last_lan_host": "10.0.0.2", "last_lan_host_peer": "peer-a"}"#).unwrap();
        assert_eq!(s.active_phone.as_deref(), Some("peer-a"));
        assert_eq!(s.lan_host_for_peer("peer-a"), Some("10.0.0.2"));
        // Saved in the new form only, and stable.
        let json = serde_json::to_vec(&s).unwrap();
        assert!(!String::from_utf8_lossy(&json).contains("last_lan_host_peer"));
        assert_eq!(Settings::from_json(&json).unwrap(), s);
        // A downgrade that wrote the old keys again does not steal the active phone.
        let mixed = br#"{"active_phone": "peer-b", "last_lan_host": "10.0.0.9", "last_lan_host_peer": "peer-a",
            "phones": [{"peer_id": "peer-a", "last_lan_host": "10.0.0.2", "future": 1}]}"#;
        let s = Settings::from_json(mixed).unwrap();
        assert_eq!(s.active_phone.as_deref(), Some("peer-b"));
        assert_eq!(s.lan_host_for_peer("peer-a"), Some("10.0.0.2"));
        assert_eq!(s.phone("peer-a").unwrap().extra["future"], 1);
    }

    #[test]
    fn pairing_again_carries_the_entry_over() {
        let mut s = Settings { active_phone: Some("old".into()), ..Default::default() };
        *s.phone_entry("old") = PhoneEntry {
            peer_id: "old".into(),
            name: "V2437".into(),
            nickname: Some("Work".into()),
            usb_serial: Some("S1".into()),
            ..Default::default()
        };
        s.phone_entry("other").name = "Tablet".into();
        s.phone_entry("new").last_lan_host = Some("10.0.0.7".into());
        s.replace_phone("old", "new");
        assert_eq!(s.active_phone.as_deref(), Some("new"));
        let ids: Vec<&str> = s.phones.iter().map(|p| p.peer_id.as_str()).collect();
        assert_eq!(ids, ["new", "other"], "keeps its place in the list");
        let p = s.phone("new").unwrap();
        assert_eq!((p.display_name(), p.usb_serial.as_deref()), ("Work", None));
        assert_eq!(p.last_lan_host.as_deref(), Some("10.0.0.7"));
        s.replace_phone("missing", "x");
        assert_eq!(s.phones.len(), 2);
    }

    #[test]
    fn a_usb_serial_is_one_phone() {
        let mut s = Settings::default();
        assert!(!s.record_usb_serial("a", "S1"), "not paired");
        s.phone_entry("a");
        s.phone_entry("b");
        assert!(s.record_usb_serial("a", "S1"));
        assert!(!s.record_usb_serial("a", "S1"));
        assert!(s.record_usb_serial("b", "S1"));
        assert_eq!(s.phone("a").unwrap().usb_serial, None);
        assert_eq!(s.phone("b").unwrap().usb_serial.as_deref(), Some("S1"));
    }

    #[test]
    fn display_names_fall_back() {
        let mut p = PhoneEntry::default();
        assert_eq!(p.display_name(), "Phone");
        p.name = "V2437".into();
        p.nickname = Some("  ".into());
        assert_eq!(p.display_name(), "V2437");
        p.nickname = Some("Work".into());
        assert_eq!(p.display_name(), "Work");
    }
}
