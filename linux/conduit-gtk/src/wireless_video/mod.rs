//! Wireless H.264 fallback viewer: Phone Screen and Phone Camera over the encrypted Protocol v3
//! tunnel, for when there is no adb device (no USB cable, ADB bridge not armed).
//!
//! Port of the macOS `WirelessMediaController`, `VideoToolboxDecoder`,
//! `WirelessVideoWindowController` and `Helpers/AnnexB.swift`. The core side is
//! `crates/conduit-ffi/src/media.rs` (`subscribe_video_frames`, `start_wireless_mirror` /
//! `start_wireless_camera`, `send_wireless_input`, `request_wireless_keyframe`).
//!
//! | File | Contents | Needs |
//! |---|---|---|
//! | `annexb.rs` | NAL splitting, parameter sets, IDR detection | nothing (unit-tested) |
//! | `geometry.rs` | aspect fit, pointer -> phone coordinates, gesture rules | nothing (unit-tested) |
//! | `policy.rs` | start gate (F-24), unwanted-stream policy, keyframe throttle, link lateness, bit rate control | nothing (unit-tested) |
//! | `adb_input.rs` | mirror control over one long-lived `adb -s <serial> shell` (no accessibility service) | tokio |
//! | `recorder.rs` | recordings of every compressed stream, also of the full view (no re-encode) | feature `wireless-video` |
//! | `crate::video` | decoding and drawing (GPU when it works, see its docs) | feature `wireless-video` |
//! | `controller.rs` | stream lifecycle, subscriptions, keyframe requests, camera controls | GTK |
//!
//! `crate::mirror` shows the picture and drives this. Without the `wireless-video` cargo feature
//! everything still compiles; starting a stream ends with "This build has no video decoder".
//!
//! # Entry point
//!
//! ```ignore
//! let wireless = crate::wireless_video::WirelessVideo::new(&ctx); // once, keep the Rc
//! wireless.toggle_mirror();   // or .toggle_camera(), .stop(), .is_active(kind)
//! ```
//!
//! `mirror::controller` decides when this path shows the phone's screen (when adb cannot carry the
//! full view). [`camera_pick`] does for the camera: whenever the tunnel is up, unless the user chose
//! scrcpy (and it can start). A webcam device is fed from the same stream (`video::webcam`). Mirror input goes over a persistent
//! `adb -s <serial> shell` (`adb_input.rs`) when a USB or armed-bridge serial exists, else over the
//! Conduit Input accessibility service.
//!
//! Privacy: video bytes, decoded pixels and phone input are never logged or written to disk;
//! the only disk writes are a user-started recording in the recording folder.

// Without the decoder feature the NAL and feed-gate helpers are exercised only by tests, and some
// accessors are for the Mirror page status line.
#![allow(dead_code)]

pub mod adb_input;
pub mod annexb;
pub mod controller;
pub mod geometry;
pub mod policy;
pub mod recorder;

pub use controller::WirelessVideo;

use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static VIEWER: RefCell<Option<Rc<WirelessVideo>>> = const { RefCell::new(None) };
}

/// The app-wide wireless viewer, created on first use (main thread only).
pub fn get(ctx: &crate::ui::Ctx) -> Rc<WirelessVideo> {
    if let Some(v) = VIEWER.with(|cell| cell.borrow().clone()) {
        return v;
    }
    let v = WirelessVideo::new(ctx);
    VIEWER.with(|cell| *cell.borrow_mut() = Some(Rc::clone(&v)));
    v
}

/// The viewer if one was created, without creating it.
pub fn existing() -> Option<Rc<WirelessVideo>> {
    VIEWER.with(|cell| cell.borrow().clone())
}

/// True when this build can decode wireless video (the `wireless-video` feature is on). The
/// GStreamer plugins are still checked at stream start.
pub const BUILT_IN: bool = cfg!(feature = "wireless-video");

// ---- Route policy ---------------------------------------------------------------------------

/// Where a Mirror or Camera click goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// H.264 over the encrypted Conduit tunnel, shown inside the app (works over Wi-Fi and over
    /// USB: the tunnel runs over `adb forward` there).
    InApp,
    /// scrcpy in its own window (USB adb or the armed encrypted bridge).
    Scrcpy,
    /// Nothing can stream; the text says what to do.
    Unavailable(String),
}

/// What the route choice depends on (read from the app state by the caller).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteInputs {
    /// The encrypted tunnel to the companion is up (USB or Wi-Fi).
    pub tunnel_active: bool,
    /// This build has the in-app decoder ([`BUILT_IN`]).
    pub built_in: bool,
    /// Why scrcpy can't start (`None` = it can: scrcpy and adb present, a USB or bridge target).
    pub scrcpy_blocker: Option<String>,
    /// The user chose "scrcpy window" for the camera, and the phone's Android has a camera for scrcpy. (A webcam device alone is no reason: the in-app
    /// view feeds it from its own stream, `video::webcam`.)
    pub camera_prefer_scrcpy: bool,
}

impl RouteInputs {
    fn in_app(&self) -> bool {
        self.tunnel_active && self.built_in
    }

    fn unavailable(&self) -> Pick {
        if !self.tunnel_active && self.scrcpy_blocker.is_none() {
            return Pick::Scrcpy;
        }
        Pick::Unavailable(match (&self.scrcpy_blocker, self.tunnel_active) {
            (_, false) => "Connect your phone first (USB or paired Wi-Fi).".to_owned(),
            (Some(b), true) => format!("This build has no in-app video decoder. {b}"),
            (None, true) => "Connect your phone first.".to_owned(),
        })
    }
}

/// Camera: in the app by default whenever the tunnel is up (its viewer has the lens, record,
/// snapshot, torch, zoom and quality controls, and it is the shortest way: over Wi-Fi scrcpy's
/// stream runs through the same tunnel, with adb around it); scrcpy when the user prefers it (and it
/// can start), or when the tunnel is down but adb sees the phone.
pub fn camera_pick(i: &RouteInputs) -> Pick {
    if i.camera_prefer_scrcpy && i.scrcpy_blocker.is_none() {
        return Pick::Scrcpy;
    }
    if i.in_app() {
        return Pick::InApp;
    }
    if i.scrcpy_blocker.is_none() {
        return Pick::Scrcpy;
    }
    i.unavailable()
}

/// Settings key of the Mirror view preference (`"app"` or `"scrcpy"`), kept in `Settings::extra`.
pub const MIRROR_VIEW_KEY: &str = "conduit.mirror.view";

/// True when the user chose the scrcpy window for Mirror (default: in the app).
pub fn prefers_scrcpy(extra: &serde_json::Map<String, serde_json::Value>) -> bool {
    extra.get(MIRROR_VIEW_KEY).and_then(|v| v.as_str()) == Some("scrcpy")
}

pub fn write_prefers_scrcpy(extra: &mut serde_json::Map<String, serde_json::Value>, scrcpy: bool) {
    extra.insert(MIRROR_VIEW_KEY.to_owned(), serde_json::Value::from(if scrcpy { "scrcpy" } else { "app" }));
}

/// The tunnel's limits (the companion refuses more).
pub const MAX_FPS: u32 = 60;
pub const MAX_MBPS: u32 = 20;

/// What the in-app mirror asks the phone for, next to what the user picked. The encoder may still
/// send less (a still screen sends few frames): `WirelessVideo::video_stats` has what arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MirrorQuality {
    pub max_edge: u16,
    pub fps: u32,
    pub mbps: u32,
    /// The user's choice above the tunnel's limit, when there is one.
    pub fps_wanted: Option<u32>,
    pub mbps_wanted: Option<u32>,
    /// `mbps` is lower than the choice because this link could not carry more.
    pub slow_link: bool,
}

/// The settings the next in-app mirror really uses. `link_bps`: the rate this link was found to
/// carry ([`WirelessVideo::link_limit`]).
pub fn mirror_quality(
    preset: conduit_scrcpy::config::Preset,
    bitrate_mbps: u32,
    fps: u32,
    usb: bool,
    link_bps: Option<u32>,
) -> MirrorQuality {
    let c = mirror_config(preset, bitrate_mbps, fps, usb);
    let bps = link_bps.map_or(c.bitrate_bps, |l| l.clamp(1_000_000, c.bitrate_bps.max(1_000_000)));
    MirrorQuality {
        max_edge: c.max_edge,
        fps: u32::from(c.fps),
        mbps: (bps / 1_000_000).max(1),
        fps_wanted: (fps > MAX_FPS).then_some(fps),
        mbps_wanted: (bitrate_mbps > MAX_MBPS).then_some(bitrate_mbps),
        slow_link: bps < c.bitrate_bps,
    }
}

/// The wireless mirror's encoder settings from the Mirror quality preferences, inside the
/// protocol limits (320..=2560 px, 60 fps, 20 Mbit/s). The preset picks the picture size (Data
/// saver 1024 px, Balanced 1600 px over Wi-Fi / 1920 over USB, Sharp 2048 / 2400, Max 2560); the
/// sliders pick the frame rate and bit rate.
pub fn mirror_config(
    preset: conduit_scrcpy::config::Preset,
    bitrate_mbps: u32,
    fps: u32,
    usb: bool,
) -> conduit_ffi::WirelessMirrorConfig {
    use conduit_scrcpy::config::Preset;
    let max_edge = match preset {
        Preset::DataSaver => 1024,
        Preset::Game | Preset::LowLatency => 1280,
        Preset::Sharp => {
            if usb {
                2400
            } else {
                2048
            }
        }
        Preset::Max => 2560,
        Preset::Balanced | Preset::Wifi => {
            if usb {
                1920
            } else {
                1600
            }
        }
    };
    conduit_ffi::WirelessMirrorConfig {
        max_edge,
        fps: u8::try_from(fps.clamp(15, MAX_FPS)).unwrap_or(60),
        bitrate_bps: bitrate_mbps.clamp(1, MAX_MBPS).saturating_mul(1_000_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(tunnel: bool, scrcpy: bool, prefer: bool) -> RouteInputs {
        RouteInputs {
            tunnel_active: tunnel,
            built_in: true,
            scrcpy_blocker: (!scrcpy).then(|| "Plug the phone in over USB.".to_owned()),
            camera_prefer_scrcpy: prefer,
        }
    }

    #[test]
    fn camera_shows_in_the_app_unless_scrcpy_is_wanted() {
        // In the app by default (its viewer has every camera control).
        assert_eq!(camera_pick(&inputs(true, true, false)), Pick::InApp);
        // The user prefers scrcpy and it can start.
        assert_eq!(camera_pick(&inputs(true, true, true)), Pick::Scrcpy);
        // Prefers scrcpy but it can't start: the in-app view instead of nothing.
        assert_eq!(camera_pick(&inputs(true, false, true)), Pick::InApp);
        assert_eq!(camera_pick(&inputs(true, false, false)), Pick::InApp);
        assert_eq!(camera_pick(&inputs(false, true, false)), Pick::Scrcpy);
        assert!(matches!(camera_pick(&inputs(false, false, false)), Pick::Unavailable(m) if m.contains("Connect")));
        // A build without the decoder falls back to scrcpy, or says why not.
        let mut no_dec = inputs(true, true, false);
        no_dec.built_in = false;
        assert_eq!(camera_pick(&no_dec), Pick::Scrcpy);
        no_dec.scrcpy_blocker = Some("x".into());
        assert!(matches!(camera_pick(&no_dec), Pick::Unavailable(m) if m.contains("decoder")));
    }

    #[test]
    fn mirror_config_stays_inside_the_protocol_limits() {
        use conduit_scrcpy::config::Preset;
        let c = mirror_config(Preset::Balanced, 24, 120, false);
        assert_eq!((c.max_edge, c.fps, c.bitrate_bps), (1600, 60, 20_000_000));
        let c = mirror_config(Preset::Balanced, 8, 30, true);
        assert_eq!((c.max_edge, c.fps, c.bitrate_bps), (1920, 30, 8_000_000));
        assert_eq!(mirror_config(Preset::Balanced, 0, 0, false).fps, 15);
        // The preset really changes the stream.
        let saver = mirror_config(Preset::DataSaver, 2, 30, false);
        assert_eq!((saver.max_edge, saver.fps, saver.bitrate_bps), (1024, 30, 2_000_000));
        assert_eq!(mirror_config(Preset::Sharp, 16, 60, true).max_edge, 2400);
        assert_eq!(mirror_config(Preset::Max, 32, 120, false).max_edge, 2560);
        for p in Preset::USER_CHOICES {
            let c = mirror_config(p, 32, 120, true);
            assert!((320..=2560).contains(&c.max_edge) && c.fps <= 60 && c.bitrate_bps <= 20_000_000);
        }
    }

    #[test]
    fn edits_beyond_the_limits_ask_for_the_same_stream() {
        use conduit_scrcpy::config::Preset;
        // 60 to 120 fps, 20 to 32 Mbit/s: nothing to restart for (`apply_mirror_quality`).
        assert_eq!(mirror_config(Preset::Sharp, 20, 60, true), mirror_config(Preset::Sharp, 32, 120, true));
        assert_ne!(mirror_config(Preset::Sharp, 20, 60, true), mirror_config(Preset::Sharp, 8, 60, true));
    }

    #[test]
    fn mirror_quality_says_what_the_tunnel_really_does() {
        use conduit_scrcpy::config::Preset;
        let q = mirror_quality(Preset::Max, 32, 120, true, None);
        assert_eq!((q.fps, q.mbps, q.fps_wanted, q.mbps_wanted), (60, 20, Some(120), Some(32)));
        assert!(!q.slow_link);
        let q = mirror_quality(Preset::Balanced, 8, 60, false, Some(5_200_000));
        assert_eq!((q.max_edge, q.fps, q.mbps, q.fps_wanted, q.mbps_wanted), (1600, 60, 5, None, None));
        assert!(q.slow_link);
        // A limit above the choice changes nothing.
        assert!(!mirror_quality(Preset::Balanced, 8, 60, false, Some(13_000_000)).slow_link);
    }

    #[test]
    fn mirror_view_preference_round_trips() {
        let mut extra = serde_json::Map::new();
        assert!(!prefers_scrcpy(&extra));
        write_prefers_scrcpy(&mut extra, true);
        assert!(prefers_scrcpy(&extra));
        write_prefers_scrcpy(&mut extra, false);
        assert!(!prefers_scrcpy(&extra));
    }
}
