//! Phone camera helpers: v4l2loopback discovery (the phone camera as a Linux webcam through
//! `scrcpy --v4l2-sink`) and the recording model (port of Helpers/CameraRecording.swift).
//!
//! Discovery only reads sysfs (`/sys/class/video4linux/*/name`) and never opens a device. File
//! naming is pure: callers pass an `exists` check and a civil time, so it is tested without
//! touching disk. Recordings go to `~/Videos/Conduit` (XDG videos dir) by default.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::config::RecordFormat;

/// One `/dev/videoN` node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDevice {
    pub path: PathBuf,
    /// The card label (`v4l2loopback card_label=`, e.g. "Vivo Phone").
    pub name: String,
    /// A v4l2loopback device (virtual, with the loopback attributes), usable as `--v4l2-sink`.
    pub is_loopback: bool,
}

/// The default sysfs class directory.
pub const SYSFS_VIDEO4LINUX: &str = "/sys/class/video4linux";
/// Present when the v4l2loopback module is loaded.
pub const SYSFS_V4L2LOOPBACK_MODULE: &str = "/sys/module/v4l2loopback";

/// Every video device under `class_dir`, sorted by number. Unreadable entries are skipped.
pub fn video_devices(class_dir: &Path) -> Vec<VideoDevice> {
    let Ok(entries) = std::fs::read_dir(class_dir) else {
        return Vec::new();
    };
    let mut out: Vec<(u32, VideoDevice)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let file_name = e.file_name();
            let node = file_name.to_str()?;
            let number: u32 = node.strip_prefix("video")?.parse().ok()?;
            let dir = e.path();
            let name = std::fs::read_to_string(dir.join("name"))
                .ok()?
                .trim()
                .chars()
                .take(128)
                .collect();
            Some((
                number,
                VideoDevice {
                    path: PathBuf::from(format!("/dev/{node}")),
                    name,
                    is_loopback: is_loopback_dir(&dir),
                },
            ))
        })
        .collect();
    out.sort_by_key(|(n, _)| *n);
    out.into_iter().map(|(_, d)| d).collect()
}

/// v4l2loopback nodes live under `devices/virtual/` and expose `max_openers` (or `buffers`).
fn is_loopback_dir(dir: &Path) -> bool {
    let virtual_node = std::fs::canonicalize(dir)
        .map(|p| p.to_string_lossy().contains("/devices/virtual/"))
        .unwrap_or(false);
    virtual_node && (dir.join("max_openers").exists() || dir.join("buffers").exists())
}

/// v4l2loopback devices on this machine.
pub fn loopback_devices() -> Vec<VideoDevice> {
    video_devices(Path::new(SYSFS_VIDEO4LINUX))
        .into_iter()
        .filter(|d| d.is_loopback)
        .collect()
}

/// The v4l2loopback module is loaded (it may still have no devices).
pub fn loopback_module_loaded() -> bool {
    Path::new(SYSFS_V4L2LOOPBACK_MODULE).exists()
}

/// The sink to use: the device whose label mentions the phone or Conduit, else the first loopback.
pub fn preferred_sink(devices: &[VideoDevice]) -> Option<&VideoDevice> {
    let loopbacks: Vec<&VideoDevice> = devices.iter().filter(|d| d.is_loopback).collect();
    loopbacks
        .iter()
        .find(|d| {
            let n = d.name.to_lowercase();
            n.contains("conduit") || n.contains("phone")
        })
        .or_else(|| loopbacks.first())
        .copied()
}

// MARK: Recording

/// What the next camera recording uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraRecordingSettings {
    /// Absolute folder path; `None` records to `~/Videos/Conduit`.
    pub directory_path: Option<String>,
    #[serde(serialize_with = "format_serde::serialize")]
    pub format: RecordFormat,
    /// Records the phone microphone with the video.
    pub include_microphone: bool,
}

impl Default for CameraRecordingSettings {
    fn default() -> Self {
        CameraRecordingSettings {
            directory_path: None,
            format: RecordFormat::Mp4,
            include_microphone: true,
        }
    }
}

mod format_serde {
    use super::*;

    pub fn serialize<S: serde::Serializer>(f: &RecordFormat, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(f.as_str())
    }
}

impl<'de> Deserialize<'de> for CameraRecordingSettings {
    /// Missing or unknown values fall back to the defaults one by one; an unusable folder is dropped.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        let def = CameraRecordingSettings::default();
        Ok(CameraRecordingSettings {
            directory_path: v
                .get("directoryPath")
                .and_then(|p| p.as_str())
                .filter(|p| is_usable_directory_path(p))
                .map(str::to_string),
            format: v
                .get("format")
                .and_then(|f| f.as_str())
                .and_then(RecordFormat::from_extension)
                .unwrap_or(def.format),
            include_microphone: v
                .get("includeMicrophone")
                .and_then(|b| b.as_bool())
                .unwrap_or(def.include_microphone),
        })
    }
}

pub const FILE_PREFIX: &str = "Conduit-Camera-";
/// Folder created inside the videos directory for the default location.
pub const DEFAULT_FOLDER_NAME: &str = "Conduit";
/// Collision suffixes tried before giving up (`-2` ... `-999`).
pub const MAX_SUFFIX: u32 = 999;

/// `$XDG_VIDEOS_DIR` is resolved by the caller (conduit-platform); this falls back to `~/Videos`.
pub fn default_videos_dir(home: &Path) -> PathBuf {
    home.join("Videos")
}

/// `<videos>/Conduit`.
pub fn default_directory(videos_dir: &Path) -> PathBuf {
    videos_dir.join(DEFAULT_FOLDER_NAME)
}

/// The folder to record into: the chosen one if usable, else the default.
pub fn directory(settings: &CameraRecordingSettings, videos_dir: &Path) -> PathBuf {
    match &settings.directory_path {
        Some(p) if is_usable_directory_path(p) => PathBuf::from(p),
        _ => default_directory(videos_dir),
    }
}

/// An absolute folder path scrcpy can record into: no control characters, no `.` / `..`
/// components, at most 900 bytes (room for the file name within scrcpy's 1024-byte limit).
pub fn is_usable_directory_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 900
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|c| c == "." || c == "..")
}

/// A civil date and time (local wall clock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CivilTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl CivilTime {
    /// The current local time (`localtime_r`, which honours `TZ` and /etc/localtime).
    pub fn now_local() -> Option<CivilTime> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let t = libc::time_t::try_from(now.as_secs()).ok()?;
        // SAFETY: `tm` is a plain C struct that localtime_r fully initialises on success; both
        // pointers are valid for the duration of the call and nothing else aliases them.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                return None;
            }
            tm
        };
        Some(CivilTime {
            year: tm.tm_year + 1900,
            month: u32::try_from(tm.tm_mon + 1).ok()?,
            day: u32::try_from(tm.tm_mday).ok()?,
            hour: u32::try_from(tm.tm_hour).ok()?,
            minute: u32::try_from(tm.tm_min).ok()?,
            second: u32::try_from(tm.tm_sec).ok()?,
        })
    }
}

/// `Conduit-Camera-2026-12-18-061530`.
pub fn base_name(t: &CivilTime) -> String {
    format!(
        "{FILE_PREFIX}{:04}-{:02}-{:02}-{:02}{:02}{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// `Conduit-Camera-2026-12-18-061530.mp4`, or `...-2.mp4`, `...-3.mp4` while `exists` reports
/// the name as taken. `None` only if every suffix up to `-999` is taken.
pub fn file_name(
    t: &CivilTime,
    format: RecordFormat,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    let base = base_name(t);
    let ext = format.as_str();
    let first = format!("{base}.{ext}");
    if !exists(&first) {
        return Some(first);
    }
    (2..=MAX_SUFFIX)
        .map(|n| format!("{base}-{n}.{ext}"))
        .find(|c| !exists(c))
}

/// The full path for the next recording in `dir` at local time `t`, checking the disk for collisions.
pub fn next_recording_path(dir: &Path, t: &CivilTime, format: RecordFormat) -> Option<PathBuf> {
    file_name(t, format, |name| dir.join(name).exists()).map(|n| dir.join(n))
}

/// `MM:SS` for the live timer; `H:MM:SS` from one hour on. Negative or non-finite input is 0.
pub fn format_elapsed(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Live size readout: `0.0 MB`, `12.4 MB`, then `1.25 GB` from 1 GiB on.
pub fn format_live_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> CivilTime {
        CivilTime {
            year: 2026,
            month: 12,
            day: 4,
            hour: 6,
            minute: 15,
            second: 30,
        }
    }

    #[test]
    fn names() {
        assert_eq!(base_name(&t()), "Conduit-Camera-2026-12-04-061530");
        assert_eq!(
            file_name(&t(), RecordFormat::Mp4, |_| false).as_deref(),
            Some("Conduit-Camera-2026-12-04-061530.mp4")
        );
        let taken = [
            "Conduit-Camera-2026-12-04-061530.mkv",
            "Conduit-Camera-2026-12-04-061530-2.mkv",
        ];
        assert_eq!(
            file_name(&t(), RecordFormat::Mkv, |n| taken.contains(&n)).as_deref(),
            Some("Conduit-Camera-2026-12-04-061530-3.mkv")
        );
        assert_eq!(file_name(&t(), RecordFormat::Mp4, |_| true), None);
        assert!(CivilTime::now_local().is_some());
    }

    #[test]
    fn directories_and_settings() {
        assert_eq!(
            default_directory(&default_videos_dir(Path::new("/home/u"))),
            PathBuf::from("/home/u/Videos/Conduit")
        );
        assert!(is_usable_directory_path("/mnt/data/rec"));
        assert!(!is_usable_directory_path("rel/dir"));
        assert!(!is_usable_directory_path("/a/../b"));
        let s: CameraRecordingSettings = serde_json::from_str(
            r#"{"directoryPath":"../x","format":"mkv","includeMicrophone":false}"#,
        )
        .unwrap_or_default();
        assert_eq!(
            s,
            CameraRecordingSettings {
                directory_path: None,
                format: RecordFormat::Mkv,
                include_microphone: false
            }
        );
        assert_eq!(directory(&s, Path::new("/v")), PathBuf::from("/v/Conduit"));
        let json = serde_json::to_string(&s).unwrap_or_default();
        let back: CameraRecordingSettings = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back, s);
        let junk: CameraRecordingSettings =
            serde_json::from_str(r#"{"format":7}"#).unwrap_or_default();
        assert_eq!(junk, CameraRecordingSettings::default());
    }

    #[test]
    fn readouts() {
        assert_eq!(format_elapsed(-3.0), "00:00");
        assert_eq!(format_elapsed(f64::NAN), "00:00");
        assert_eq!(format_elapsed(75.9), "01:15");
        assert_eq!(format_elapsed(3725.0), "1:02:05");
        assert_eq!(format_live_size(0), "0.0 MB");
        assert_eq!(format_live_size(13_002_342), "12.4 MB");
        assert_eq!(format_live_size(1_342_177_280), "1.25 GB");
    }

    #[test]
    fn sysfs_discovery() {
        let root = std::env::temp_dir().join(format!("conduit-v4l2-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let class = root.join("class");
        let virt = root
            .join("devices")
            .join("virtual")
            .join("video4linux")
            .join("video10");
        let usb = root.join("devices").join("usb").join("video0");
        for d in [&class, &virt, &usb] {
            assert!(std::fs::create_dir_all(d).is_ok());
        }
        assert!(std::fs::write(virt.join("name"), "Vivo Phone\n").is_ok());
        assert!(std::fs::write(virt.join("max_openers"), "10\n").is_ok());
        assert!(std::fs::write(usb.join("name"), "HP Wide Vision HD Camera\n").is_ok());
        assert!(std::os::unix::fs::symlink(&virt, class.join("video10")).is_ok());
        assert!(std::os::unix::fs::symlink(&usb, class.join("video0")).is_ok());
        assert!(std::fs::create_dir_all(class.join("vbi0")).is_ok());
        let devices = video_devices(&class);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].path, PathBuf::from("/dev/video0"));
        assert!(!devices[0].is_loopback);
        assert!(devices[1].is_loopback);
        assert_eq!(
            preferred_sink(&devices).map(|d| d.name.as_str()),
            Some("Vivo Phone")
        );
        assert!(video_devices(&root.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
