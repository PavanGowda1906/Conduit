//! Saved options for the scrcpy features and the pure mapping from them to scrcpy configs.
//!
//! The mirror knobs live in typed `Settings` fields (`mirror_preset`, `mirror_bit_rate_mbps`,
//! `mirror_fps`, `stay_awake`, `turn_screen_off`, `camera_v4l2_sink`). Everything else is stored
//! in `Settings::extra` under the keys below, as small JSON values, so the settings file stays
//! forward compatible. Nothing here is secret: a port number, a hardware serial (`ro.serialno`,
//! which the macOS app keeps in UserDefaults too), folder paths and option names.
//!
//! Every reader is lenient: a missing or invalid value falls back to its default.

use conduit_platform::settings::Settings;
use conduit_scrcpy::camera::CameraRecordingSettings;
use conduit_scrcpy::config::{CameraFacing, MirrorOptions, Preset, VideoCodec};
use conduit_scrcpy::pcmode::PcModeSettings;
use conduit_scrcpy::tile::TileLayout;
use conduit_scrcpy::wireless::{is_bridge_serial, is_valid_armed_port, IdleAutoDisarm};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// `Settings::extra` keys owned by the scrcpy features.
pub const KEY_WIRELESS: &str = "wireless_scrcpy";
pub const KEY_PC_MODE: &str = "pc_mode";
pub const KEY_TILE_LAYOUT: &str = "pc_mode_tile_layout";
pub const KEY_CAMERA_RECORDING: &str = "camera_recording";
pub const KEY_CAMERA_FACING: &str = "camera_facing";
pub const KEY_CAMERA_WINDOW: &str = "camera_show_window";
/// Zoom, torch, quality and orientation of the camera view (both routes), remembered per user.
pub const KEY_CAMERA_VIEW: &str = "camera_view";
/// The phone screen's natural aspect (width / height in portrait), learned from the phone.
pub const KEY_PHONE_ASPECT: &str = "phone_aspect";

/// The bit rate slider of the Mirror card, in Mbit/s.
pub const BIT_RATE_MBPS: std::ops::RangeInclusive<u32> = 2..=32;
/// The frame rate choices of the Mirror card.
pub const FPS_CHOICES: [u32; 4] = [30, 60, 90, 120];

// ---- Mirror ---------------------------------------------------------------------------------

pub fn preset_key(p: Preset) -> &'static str {
    match p {
        Preset::DataSaver => "data_saver",
        Preset::Max => "max",
        Preset::Balanced => "balanced",
        Preset::Sharp => "sharp",
        // `low_latency` in older files means Data saver, see below.
        Preset::LowLatency => "low_latency_60",
        Preset::Game => "game",
        Preset::Wifi => "wifi",
    }
}

/// Unknown names (and the bridge-only Wi-Fi preset) read as Balanced.
pub fn preset_from_key(key: &str) -> Preset {
    match key.trim() {
        "sharp" | "high" => Preset::Sharp,
        "data_saver" | "dataSaver" => Preset::DataSaver,
        "low_latency_60" => Preset::LowLatency,
        "max" => Preset::Max,
        "game" => Preset::Game,
        // Older files; it has read as Data saver since that preset came, and a saved choice stays.
        "low_latency" | "lowLatency" => Preset::DataSaver,
        _ => Preset::Balanced,
    }
}

/// The bit rate (Mbit/s) and frame rate a preset puts on the sliders.
pub fn preset_values(p: Preset) -> (u32, u32) {
    let o = MirrorOptions::preset(p);
    let mbps = o.bit_rate.unwrap_or(8_000_000) / 1_000_000;
    (mbps, o.max_fps.unwrap_or(60))
}

/// The nearest frame-rate choice to a saved value.
pub fn nearest_fps(fps: u32) -> u32 {
    FPS_CHOICES.iter().copied().min_by_key(|c| c.abs_diff(fps)).unwrap_or(60)
}

/// Mirror options from the saved settings: the preset's size and codec, the user's bit rate and
/// frame rate (clamped to the card's ranges), stay awake and screen off. The Wi-Fi bridge tuning
/// is applied later, per route, by `conduit_scrcpy::config::route`.
pub fn mirror_options(s: &Settings) -> MirrorOptions {
    let mut o = MirrorOptions::preset(preset_from_key(&s.mirror_preset));
    let mbps = s.mirror_bit_rate_mbps.clamp(*BIT_RATE_MBPS.start(), *BIT_RATE_MBPS.end());
    o.bit_rate = Some(mbps * 1_000_000);
    o.max_fps = Some(nearest_fps(s.mirror_fps));
    o.stay_awake = s.stay_awake;
    o.screen_off = s.turn_screen_off;
    if let Some(c) = mirror_codec(&s.extra) {
        o.codec = c;
    }
    o.audio_enabled = MirrorSwitch::Sound.read(&s.extra);
    super::mirror_prefs::apply(&s.extra, &mut o);
    o
}

const KEY_MIRROR_CODEC: &str = "conduit.mirror.codec";

/// The codec the user picked instead of the preset's own.
pub fn mirror_codec(extra: &Map<String, Value>) -> Option<VideoCodec> {
    match extra.get(KEY_MIRROR_CODEC).and_then(Value::as_str) {
        Some("h264") => Some(VideoCodec::H264),
        Some("h265") => Some(VideoCodec::H265),
        _ => None,
    }
}

pub fn write_mirror_codec(extra: &mut Map<String, Value>, c: Option<VideoCodec>) {
    match c {
        Some(c) => {
            let name = if c == VideoCodec::H265 { "h265" } else { "h264" };
            extra.insert(KEY_MIRROR_CODEC.into(), Value::from(name));
        }
        None => {
            extra.remove(KEY_MIRROR_CODEC);
        }
    }
}

/// The Mirror page's own switches, kept in `Settings::extra`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorSwitch {
    /// The phone's sound plays on this computer.
    Sound,
    /// Start when the Mirror page is opened.
    StartOnOpen,
    /// The phone's window stays above the others, where the desktop can be asked for that.
    AlwaysOnTop,
    /// scrcpy's window has no title bar.
    Borderless,
    /// A virtual display that takes the size of its window, instead of the phone's own screen.
    FlexDisplay,
}

impl MirrorSwitch {
    /// (settings key, value before the user chose)
    fn parts(self) -> (&'static str, bool) {
        match self {
            MirrorSwitch::Sound => ("conduit.mirror.sound", true),
            MirrorSwitch::StartOnOpen => ("conduit.mirror.startOnOpen", false),
            MirrorSwitch::AlwaysOnTop => ("conduit.mirror.alwaysOnTop", false),
            MirrorSwitch::Borderless => ("conduit.mirror.borderless", false),
            MirrorSwitch::FlexDisplay => ("conduit.mirror.flexDisplay", false),
        }
    }

    pub fn read(self, extra: &Map<String, Value>) -> bool {
        let (key, default) = self.parts();
        extra.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn write(self, extra: &mut Map<String, Value>, on: bool) {
        extra.insert(self.parts().0.into(), Value::from(on));
    }
}

// ---- Wireless scrcpy ------------------------------------------------------------------------

/// What this computer armed (port and phone) and the bridge serial it may have left in adb.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WirelessPrefs {
    /// `ro.serialno` of the phone that was armed; the bridge must answer with it.
    pub armed_serial_no: Option<String>,
    pub armed_port: Option<u16>,
    /// `127.0.0.1:<port>` this app last connected; removed at the next start after a crash.
    pub last_bridge_serial: Option<String>,
    pub idle: IdleAutoDisarm,
    /// The user turned Wireless scrcpy off: nothing arms by itself.
    pub switched_off: bool,
    /// The user pressed Disarm and has not armed since.
    pub user_disarmed: bool,
    /// adbd listens on the shared port again after the phone restarts (read back from the phone).
    pub port_persistent: bool,
}

pub fn idle_key(i: IdleAutoDisarm) -> &'static str {
    match i {
        IdleAutoDisarm::Off => "off",
        IdleAutoDisarm::ThirtyMinutes => "30m",
        IdleAutoDisarm::TwoHours => "2h",
    }
}

pub fn idle_from_key(k: &str) -> IdleAutoDisarm {
    match k {
        "30m" => IdleAutoDisarm::ThirtyMinutes,
        "2h" => IdleAutoDisarm::TwoHours,
        _ => IdleAutoDisarm::Off,
    }
}

pub const IDLE_CHOICES: [IdleAutoDisarm; 3] =
    [IdleAutoDisarm::Off, IdleAutoDisarm::ThirtyMinutes, IdleAutoDisarm::TwoHours];

impl WirelessPrefs {
    pub fn read(extra: &Map<String, Value>) -> WirelessPrefs {
        let Some(o) = extra.get(KEY_WIRELESS).and_then(Value::as_object) else {
            return WirelessPrefs::default();
        };
        let flag = |key: &str| o.get(key).and_then(Value::as_bool).unwrap_or(false);
        WirelessPrefs {
            armed_serial_no: o
                .get("armedSerialNo")
                .and_then(Value::as_str)
                .filter(|s| conduit_scrcpy::names::is_valid_serial_no(s))
                .map(str::to_owned),
            armed_port: o
                .get("armedPort")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| is_valid_armed_port(*p)),
            last_bridge_serial: o
                .get("lastBridgeSerial")
                .and_then(Value::as_str)
                .filter(|s| is_bridge_serial(s))
                .map(str::to_owned),
            idle: idle_from_key(o.get("idleAutoDisarm").and_then(Value::as_str).unwrap_or("off")),
            switched_off: flag("switchedOff"),
            user_disarmed: flag("userDisarmed"),
            port_persistent: flag("portPersistent"),
        }
    }

    pub fn write(&self, extra: &mut Map<String, Value>) {
        let mut o = Map::new();
        if let Some(s) = &self.armed_serial_no {
            o.insert("armedSerialNo".into(), Value::from(s.as_str()));
        }
        if let Some(p) = self.armed_port {
            o.insert("armedPort".into(), Value::from(p));
        }
        if let Some(s) = &self.last_bridge_serial {
            o.insert("lastBridgeSerial".into(), Value::from(s.as_str()));
        }
        o.insert("idleAutoDisarm".into(), Value::from(idle_key(self.idle)));
        for (key, on) in [
            ("switchedOff", self.switched_off),
            ("userDisarmed", self.user_disarmed),
            ("portPersistent", self.port_persistent),
        ] {
            if on {
                o.insert(key.into(), Value::from(true));
            }
        }
        extra.insert(KEY_WIRELESS.into(), Value::Object(o));
    }
}

/// Takes out which port of which phone was armed: the part of [`KEY_WIRELESS`] that belongs to
/// one phone. The rest (idle time, a bridge entry to clean up) is this computer's.
pub fn take_armed(extra: &mut Map<String, Value>) -> Option<Value> {
    let o = extra.get_mut(KEY_WIRELESS)?.as_object_mut()?;
    let armed: Map<String, Value> =
        ["armedSerialNo", "armedPort", "userDisarmed", "portPersistent"].iter().filter_map(|k| Some(((*k).to_owned(), o.remove(*k)?))).collect();
    (!armed.is_empty()).then_some(Value::Object(armed))
}

/// Puts back what [`take_armed`] took.
pub fn put_armed(extra: &mut Map<String, Value>, armed: Value) {
    let Value::Object(armed) = armed else { return };
    if let Some(o) = extra.entry(KEY_WIRELESS).or_insert_with(|| Value::Object(Map::new())).as_object_mut() {
        o.extend(armed);
    }
}

// ---- PC Mode --------------------------------------------------------------------------------

pub fn pc_mode_settings(extra: &Map<String, Value>) -> PcModeSettings {
    extra
        .get(KEY_PC_MODE)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub fn write_pc_mode_settings(extra: &mut Map<String, Value>, s: &PcModeSettings) {
    if let Ok(v) = serde_json::to_value(s) {
        extra.insert(KEY_PC_MODE.into(), v);
    }
}

/// `None` is Floating.
pub fn tile_layout(extra: &Map<String, Value>) -> Option<TileLayout> {
    extra.get(KEY_TILE_LAYOUT).and_then(Value::as_str).and_then(TileLayout::from_key)
}

pub fn write_tile_layout(extra: &mut Map<String, Value>, layout: Option<TileLayout>) {
    match layout {
        Some(l) => extra.insert(KEY_TILE_LAYOUT.into(), Value::from(l.key())),
        None => extra.remove(KEY_TILE_LAYOUT),
    };
}

// ---- Camera ---------------------------------------------------------------------------------

pub fn camera_facing(extra: &Map<String, Value>) -> CameraFacing {
    match extra.get(KEY_CAMERA_FACING).and_then(Value::as_str) {
        Some("front") => CameraFacing::Front,
        _ => CameraFacing::Back,
    }
}

pub fn write_camera_facing(extra: &mut Map<String, Value>, f: CameraFacing) {
    extra.insert(KEY_CAMERA_FACING.into(), Value::from(f.as_str()));
}

/// Whether the camera opens its own scrcpy window (off only makes sense with a webcam sink or a
/// recording; the camera controller enforces that).
pub fn camera_show_window(extra: &Map<String, Value>) -> bool {
    extra.get(KEY_CAMERA_WINDOW).and_then(Value::as_bool).unwrap_or(true)
}

pub fn write_camera_show_window(extra: &mut Map<String, Value>, on: bool) {
    extra.insert(KEY_CAMERA_WINDOW.into(), Value::from(on));
}

pub fn recording_settings(extra: &Map<String, Value>) -> CameraRecordingSettings {
    extra
        .get(KEY_CAMERA_RECORDING)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub fn write_recording_settings(extra: &mut Map<String, Value>, s: &CameraRecordingSettings) {
    if let Ok(v) = serde_json::to_value(s) {
        extra.insert(KEY_CAMERA_RECORDING.into(), v);
    }
}

/// The saved webcam sink, if it still names a `/dev/videoN` path.
pub fn webcam_sink(s: &Settings) -> Option<PathBuf> {
    s.camera_v4l2_sink
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .filter(|p| conduit_scrcpy::command::is_valid_v4l2_sink(p))
}

/// `$XDG_VIDEOS_DIR` (environment, then `user-dirs.dirs`), else `~/Videos`.
pub fn videos_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    if let Some(v) = std::env::var_os("XDG_VIDEOS_DIR").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return v;
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|t| conduit_platform::paths::parse_user_dir(&t, "XDG_VIDEOS_DIR", &home))
        .unwrap_or_else(|| conduit_scrcpy::camera::default_videos_dir(&home))
}

/// The folder the next recording goes to.
pub fn recording_dir(s: &CameraRecordingSettings) -> PathBuf {
    conduit_scrcpy::camera::directory(s, &videos_dir())
}

/// Shortens `/home/<user>/...` to `~/...` for display.
pub fn display_path(p: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = p.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
        }
    }
    p.display().to_string()
}

// ---- Camera view (zoom, torch, quality, orientation) ----------------------------------------

/// Camera picture quality: the long edge, frame rate and bit rate of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CameraQuality {
    Saver,
    Hd,
    #[default]
    FullHd,
    Max,
}

impl CameraQuality {
    pub const ALL: [CameraQuality; 4] = [CameraQuality::Saver, CameraQuality::Hd, CameraQuality::FullHd, CameraQuality::Max];

    pub fn title(self) -> &'static str {
        match self {
            CameraQuality::Saver => "Saver",
            CameraQuality::Hd => "720p",
            CameraQuality::FullHd => "1080p",
            CameraQuality::Max => "Max",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            CameraQuality::Saver => "saver",
            CameraQuality::Hd => "hd",
            CameraQuality::FullHd => "fhd",
            CameraQuality::Max => "max",
        }
    }

    pub fn from_key(k: &str) -> CameraQuality {
        CameraQuality::ALL.into_iter().find(|q| q.key() == k).unwrap_or_default()
    }

    /// Long edge in pixels (within the tunnel's 320..=2560).
    pub fn max_edge(self) -> u16 {
        match self {
            CameraQuality::Saver => 960,
            CameraQuality::Hd => 1280,
            CameraQuality::FullHd => 1920,
            CameraQuality::Max => 2560,
        }
    }

    /// Bits per second (within the tunnel's 20 Mbit/s).
    pub fn bitrate_bps(self) -> u32 {
        match self {
            CameraQuality::Saver => 2_000_000,
            CameraQuality::Hd => 6_000_000,
            CameraQuality::FullHd => 10_000_000,
            CameraQuality::Max => 16_000_000,
        }
    }

    /// The next smaller one.
    pub fn smaller(self) -> Option<CameraQuality> {
        self.index().checked_sub(1).map(|i| CameraQuality::ALL[i])
    }

    pub fn bigger(self) -> Option<CameraQuality> {
        CameraQuality::ALL.get(self.index() + 1).copied()
    }

    pub fn index(self) -> usize {
        CameraQuality::ALL.iter().position(|q| *q == self).unwrap_or(1)
    }
}

/// What the camera view remembers between starts (both the in-app view and scrcpy).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraView {
    /// 1.0 = no zoom.
    pub zoom: f64,
    /// Back lens only; asked for by the user, so it comes back on with the next start.
    pub torch: bool,
    pub quality: CameraQuality,
    /// `None` follows the phone's gravity sensor; else 0 / 90 / 180 / 270.
    pub orientation: Option<u16>,
}

impl Default for CameraView {
    fn default() -> Self {
        CameraView { zoom: 1.0, torch: false, quality: CameraQuality::default(), orientation: None }
    }
}

pub fn camera_view(extra: &Map<String, Value>) -> CameraView {
    let Some(o) = extra.get(KEY_CAMERA_VIEW).and_then(Value::as_object) else {
        return CameraView::default();
    };
    let zoom = o.get("zoom").and_then(Value::as_f64).filter(|z| z.is_finite()).unwrap_or(1.0).clamp(1.0, 100.0);
    let orientation = o
        .get("orientation")
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| matches!(v, 0 | 90 | 180 | 270));
    CameraView {
        zoom,
        torch: o.get("torch").and_then(Value::as_bool).unwrap_or(false),
        quality: o.get("quality").and_then(Value::as_str).map_or_else(CameraQuality::default, CameraQuality::from_key),
        orientation,
    }
}

pub fn write_camera_view(extra: &mut Map<String, Value>, v: &CameraView) {
    let mut o = Map::new();
    o.insert("zoom".into(), Value::from((v.zoom * 100.0).round() / 100.0));
    o.insert("torch".into(), Value::from(v.torch));
    o.insert("quality".into(), Value::from(v.quality.key()));
    if let Some(r) = v.orientation {
        o.insert("orientation".into(), Value::from(r));
    }
    extra.insert(KEY_CAMERA_VIEW.into(), Value::Object(o));
}

// ---- Phone screen aspect --------------------------------------------------------------------

/// A modern phone (20:9) until the phone told us its size.
pub const DEFAULT_PHONE_ASPECT: f64 = 0.45;

/// Width / height of the phone screen held upright (0.3..=1.0).
pub fn phone_aspect(extra: &Map<String, Value>) -> f64 {
    extra
        .get(KEY_PHONE_ASPECT)
        .and_then(Value::as_f64)
        .filter(|a| a.is_finite() && (0.3..=1.0).contains(a))
        .unwrap_or(DEFAULT_PHONE_ASPECT)
}

/// Stores the portrait aspect of a `w` x `h` screen (either orientation). `false` when it did
/// not change (so callers can skip the settings write).
pub fn write_phone_aspect(extra: &mut Map<String, Value>, w: f64, h: f64) -> bool {
    if !(w > 0.0 && h > 0.0) {
        return false;
    }
    let a = (w.min(h) / w.max(h) * 1000.0).round() / 1000.0;
    if !(0.3..=1.0).contains(&a) || (phone_aspect(extra) - a).abs() < 0.002 {
        return false;
    }
    extra.insert(KEY_PHONE_ASPECT.into(), Value::from(a));
    true
}

/// Settings key of the Camera view preference (`"app"` or `"scrcpy"`), in `Settings::extra`.
pub const CAMERA_VIEW_ROUTE_KEY: &str = "conduit.camera.view";

/// True when the user chose the scrcpy window for the camera (default: in the app).
pub fn camera_prefers_scrcpy(extra: &Map<String, Value>) -> bool {
    extra.get(CAMERA_VIEW_ROUTE_KEY).and_then(Value::as_str) == Some("scrcpy")
}

pub fn write_camera_prefers_scrcpy(extra: &mut Map<String, Value>, scrcpy: bool) {
    extra.insert(CAMERA_VIEW_ROUTE_KEY.into(), Value::from(if scrcpy { "scrcpy" } else { "app" }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_scrcpy::config::RecordFormat;

    #[test]
    fn the_mirrors_own_choices_reach_the_options() {
        let mut s = Settings::default();
        let o = mirror_options(&s);
        assert!(o.audio_enabled);
        assert_eq!(o.codec, MirrorOptions::preset(Preset::Balanced).codec);
        MirrorSwitch::Sound.write(&mut s.extra, false);
        write_mirror_codec(&mut s.extra, Some(VideoCodec::H265));
        let o = mirror_options(&s);
        assert!(!o.audio_enabled && o.codec == VideoCodec::H265);
        write_mirror_codec(&mut s.extra, None);
        assert_eq!(mirror_codec(&s.extra), None);
        assert!(!MirrorSwitch::StartOnOpen.read(&s.extra));
    }

    #[test]
    fn presets_round_trip_and_unknown_is_balanced() {
        for p in Preset::USER_CHOICES {
            assert_eq!(preset_from_key(preset_key(p)), p);
        }
        assert_eq!(preset_from_key("wifi"), Preset::Balanced);
        assert_eq!(preset_from_key("nonsense"), Preset::Balanced);
        // Files of today keep their meaning.
        for (key, p) in [("data_saver", Preset::DataSaver), ("sharp", Preset::Sharp), ("max", Preset::Max), ("game", Preset::Game), ("low_latency", Preset::DataSaver)] {
            assert_eq!(preset_from_key(key), p);
        }
        assert_eq!(preset_values(Preset::LowLatency), (4, 60));
        assert_eq!(preset_values(Preset::Balanced), (8, 60));
        assert_eq!(preset_values(Preset::Sharp), (16, 60));
        assert_eq!(preset_values(Preset::DataSaver), (2, 30));
        assert_eq!(preset_values(Preset::Max), (32, 120));
    }

    #[test]
    fn mirror_options_clamp_and_keep_balanced_untouched() {
        let s = Settings::default();
        let o = mirror_options(&s);
        // The defaults (8 Mbit/s, 60 fps) are Balanced exactly, so the bridge may swap in Wi-Fi.
        assert!(o.is_untouched_balanced());
        let mut s = Settings {
            mirror_bit_rate_mbps: 100,
            mirror_fps: 144,
            stay_awake: true,
            turn_screen_off: true,
            ..Settings::default()
        };
        let o = mirror_options(&s);
        assert_eq!(o.bit_rate, Some(32_000_000));
        assert_eq!(o.max_fps, Some(120));
        assert!(o.stay_awake && o.screen_off);
        s.mirror_bit_rate_mbps = 1;
        s.mirror_fps = 44;
        let o = mirror_options(&s);
        assert_eq!(o.bit_rate, Some(2_000_000));
        assert_eq!(o.max_fps, Some(30));
    }

    #[test]
    fn wireless_prefs_round_trip_and_reject_bad_values() {
        let mut extra = Map::new();
        assert_eq!(WirelessPrefs::read(&extra), WirelessPrefs::default());
        let p = WirelessPrefs {
            armed_serial_no: Some("10AD5F1E2B".into()),
            armed_port: Some(50123),
            last_bridge_serial: Some("127.0.0.1:40001".into()),
            idle: IdleAutoDisarm::TwoHours,
            switched_off: true,
            user_disarmed: true,
            port_persistent: true,
        };
        p.write(&mut extra);
        assert_eq!(WirelessPrefs::read(&extra), p);

        let mut bad = Map::new();
        bad.insert(
            KEY_WIRELESS.into(),
            serde_json::json!({
                "armedSerialNo": "a b; rm",
                "armedPort": 5556,
                "lastBridgeSerial": "192.168.1.5:5555",
                "idleAutoDisarm": "forever"
            }),
        );
        assert_eq!(WirelessPrefs::read(&bad), WirelessPrefs::default());
    }

    #[test]
    fn the_armed_port_moves_with_its_phone() {
        let mut extra = Map::new();
        assert_eq!(take_armed(&mut extra), None);
        let p = WirelessPrefs {
            armed_serial_no: Some("10AD5F1E2B".into()),
            armed_port: Some(50123),
            last_bridge_serial: None,
            idle: IdleAutoDisarm::TwoHours,
            port_persistent: true,
            ..WirelessPrefs::default()
        };
        p.write(&mut extra);
        let armed = take_armed(&mut extra).expect("armed");
        assert_eq!(WirelessPrefs::read(&extra), WirelessPrefs { idle: IdleAutoDisarm::TwoHours, ..Default::default() });
        put_armed(&mut extra, armed);
        assert_eq!(WirelessPrefs::read(&extra), p);
    }

    #[test]
    fn pc_mode_and_tile_layout_round_trip() {
        let mut extra = Map::new();
        assert_eq!(pc_mode_settings(&extra), PcModeSettings::default());
        let s = PcModeSettings { audio_enabled: false, monitor: Some("DP-1".into()), ..PcModeSettings::default() };
        write_pc_mode_settings(&mut extra, &s);
        assert_eq!(pc_mode_settings(&extra), s);
        assert_eq!(tile_layout(&extra), None);
        write_tile_layout(&mut extra, Some(TileLayout::Grid2x2));
        assert_eq!(tile_layout(&extra), Some(TileLayout::Grid2x2));
        write_tile_layout(&mut extra, None);
        assert_eq!(tile_layout(&extra), None);
    }

    #[test]
    fn camera_prefs_round_trip() {
        let mut extra = Map::new();
        assert_eq!(camera_facing(&extra), CameraFacing::Back);
        assert!(camera_show_window(&extra));
        write_camera_facing(&mut extra, CameraFacing::Front);
        write_camera_show_window(&mut extra, false);
        assert_eq!(camera_facing(&extra), CameraFacing::Front);
        assert!(!camera_show_window(&extra));
        let r = CameraRecordingSettings {
            directory_path: Some("/tmp/rec".into()),
            format: RecordFormat::Mkv,
            include_microphone: false,
        };
        write_recording_settings(&mut extra, &r);
        assert_eq!(recording_settings(&extra), r);
    }

    #[test]
    fn camera_view_and_aspect_round_trip() {
        let mut extra = Map::new();
        assert_eq!(camera_view(&extra), CameraView::default());
        let v = CameraView { zoom: 2.5, torch: true, quality: CameraQuality::FullHd, orientation: Some(90) };
        write_camera_view(&mut extra, &v);
        assert_eq!(camera_view(&extra), v);
        extra.insert(KEY_CAMERA_VIEW.into(), serde_json::json!({"zoom": -4, "quality": "8k", "orientation": 45}));
        let bad = camera_view(&extra);
        assert_eq!((bad.zoom, bad.quality, bad.orientation), (1.0, CameraQuality::FullHd, None));
        for q in CameraQuality::ALL {
            assert_eq!(CameraQuality::from_key(q.key()), q);
            assert!((320..=2560).contains(&q.max_edge()) && q.bitrate_bps() <= 20_000_000);
        }

        assert_eq!(phone_aspect(&extra), DEFAULT_PHONE_ASPECT);
        assert!(!write_phone_aspect(&mut extra, 2800.0, 1260.0), "same as the default");
        assert!(write_phone_aspect(&mut extra, 2560.0, 1440.0));
        assert_eq!(phone_aspect(&extra), 0.563);
        assert!(!write_phone_aspect(&mut extra, 1440.0, 2560.0), "unchanged");
        assert!(!write_phone_aspect(&mut extra, 0.0, 10.0));
        assert!(!camera_prefers_scrcpy(&extra));
        write_camera_prefers_scrcpy(&mut extra, true);
        assert!(camera_prefers_scrcpy(&extra));
    }

    #[test]
    fn webcam_sink_needs_a_video_device_path() {
        let mut s = Settings::default();
        assert_eq!(webcam_sink(&s), None);
        s.camera_v4l2_sink = Some("/dev/video4".into());
        assert_eq!(webcam_sink(&s), Some(PathBuf::from("/dev/video4")));
        s.camera_v4l2_sink = Some("/etc/passwd".into());
        assert_eq!(webcam_sink(&s), None);
    }
}
