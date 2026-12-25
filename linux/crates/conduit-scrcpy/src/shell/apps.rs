//! Vetted phone commands for the Apps page's details sheet and App Windows, plus pure parsers
//! for their output. A child of [`crate::shell`], so every line is still assembled only from the
//! parent's [`ShellCommand`] words: validated package names and constants, never free text.
//!
//! | builder | phone command | parser |
//! |---|---|---|
//! | [`package_details`] | `dumpsys package <pkg>` | [`PackageDetails::parse`] |
//! | [`disk_stats`] | `dumpsys diskstats` | [`parse_disk_stats`] |
//! | [`force_stop`] | `am force-stop <pkg>` | exit status + [`crate::shell::refusal`] |
//! | [`clear_cache`] | `pm clear --cache-only <pkg>`, Android 14 and later | [`crate::shell::package_manager_outcome`] |
//! | [`display_size`] | `wm size` | [`parse_wm_size`] |
//!
//! The outputs describe packages (versions, dates, permission names, byte counts) and the
//! display size; they never carry app content. Callers keep them in memory and never log them.

use std::collections::HashMap;

use super::{package_arg, ShellCommand, ShellError};

/// `dumpsys package <pkg>`: version, install dates, flags and permission state of one app.
pub fn package_details(package: &str) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "dumpsys".to_string(),
        "package".into(),
        package_arg(package)?,
    ]))
}

/// `dumpsys diskstats`: the last per-package size measurement Android made (all apps at once).
pub fn disk_stats() -> ShellCommand {
    ShellCommand::words(["dumpsys", "diskstats"])
}

/// `am force-stop <pkg>`: stops every process of the app (its data stays). Refuses Conduit's own
/// app, which keeps this computer connected.
pub fn force_stop(package: &str) -> Result<ShellCommand, ShellError> {
    let package = package_arg(package)?;
    if package == super::COMPANION_PACKAGE {
        return Err(ShellError::InvalidArgument("Conduit on the phone keeps this computer connected"));
    }
    Ok(ShellCommand::words(["am".to_string(), "force-stop".into(), package]))
}

/// The first Android version whose `pm clear` knows `--cache-only` (Android 14). An older one skips
/// the option it does not know and deletes all of the app's data.
pub const CLEAR_CACHE_MIN_SDK: u32 = 34;

/// `getprop ro.build.version.sdk`, for [`clear_cache`].
pub fn sdk_level() -> ShellCommand {
    ShellCommand::words(["getprop", "ro.build.version.sdk"])
}

/// `pm clear --cache-only <pkg>`: deletes only the app's cache. `sdk_output` is what this very phone
/// answered to [`sdk_level`]; `Ok(None)` when it is too old or did not say.
pub fn clear_cache(package: &str, sdk_output: &str) -> Result<Option<ShellCommand>, ShellError> {
    let package = package_arg(package)?;
    let new_enough = sdk_output.trim().parse::<u32>().is_ok_and(|sdk| sdk >= CLEAR_CACHE_MIN_SDK);
    Ok(new_enough.then(|| ShellCommand::words(["pm".to_string(), "clear".into(), "--cache-only".into(), package])))
}

/// `wm size`: the phone's display size (physical, and the override when one is set).
pub fn display_size() -> ShellCommand {
    ShellCommand::words(["wm", "size"])
}

// MARK: Parsers

/// The effective display size from `wm size`: the override when present, else the physical
/// size. `None` for anything unexpected (zero, absurd or missing values).
pub fn parse_wm_size(output: &str) -> Option<(u32, u32)> {
    let mut physical = None;
    let mut override_size = None;
    for line in output.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("Physical size:") {
            physical = parse_dimensions(v.trim());
        } else if let Some(v) = line.strip_prefix("Override size:") {
            override_size = parse_dimensions(v.trim());
        }
    }
    override_size.or(physical)
}

fn parse_dimensions(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    let w: u32 = w.trim().parse().ok()?;
    let h: u32 = h.trim().parse().ok()?;
    ((64..=16_384).contains(&w) && (64..=16_384).contains(&h)).then_some((w, h))
}

/// One app's storage as Android last measured it (bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppSizes {
    pub app: u64,
    pub data: u64,
    pub cache: u64,
}

impl AppSizes {
    /// App + data (the cache is part of data on Android's own screen; it is shown separately).
    pub fn total(&self) -> u64 {
        self.app.saturating_add(self.data)
    }
}

/// Per-package sizes from `dumpsys diskstats` (`Package Names`, `App Sizes`, `App Data Sizes`,
/// `Cache Sizes`, index-aligned). Packages with invalid names are skipped; a missing or
/// misaligned list yields an empty map rather than wrong numbers.
pub fn parse_disk_stats(output: &str) -> HashMap<String, AppSizes> {
    let mut names: Option<Vec<String>> = None;
    let mut app: Option<Vec<u64>> = None;
    let mut data: Option<Vec<u64>> = None;
    let mut cache: Option<Vec<u64>> = None;
    for line in output.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("Package Names:") {
            names = Some(
                list_items(v)
                    .into_iter()
                    .map(|s| s.trim_matches('"').to_string())
                    .collect(),
            );
        } else if let Some(v) = line.strip_prefix("App Sizes:") {
            app = numbers(v);
        } else if let Some(v) = line.strip_prefix("App Data Sizes:") {
            data = numbers(v);
        } else if let Some(v) = line.strip_prefix("Cache Sizes:") {
            cache = numbers(v);
        }
    }
    let (Some(names), Some(app)) = (names, app) else {
        return HashMap::new();
    };
    if app.len() != names.len() {
        return HashMap::new();
    }
    let aligned = |v: Option<Vec<u64>>| v.filter(|v| v.len() == names.len());
    let data = aligned(data);
    let cache = aligned(cache);
    let mut out = HashMap::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        if !crate::names::is_valid_package(name) {
            continue;
        }
        let entry = AppSizes {
            app: app[i],
            data: data.as_ref().map_or(0, |d| d[i]),
            cache: cache.as_ref().map_or(0, |c| c[i]),
        };
        // A package listed twice (multiple users) keeps the larger figure.
        let slot = out.entry(name.clone()).or_insert(entry);
        if entry.total() > slot.total() {
            *slot = entry;
        }
    }
    out
}

fn list_items(v: &str) -> Vec<&str> {
    let v = v.trim();
    let Some(inner) = v.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    if inner.trim().is_empty() {
        return Vec::new();
    }
    inner.split(',').map(str::trim).collect()
}

fn numbers(v: &str) -> Option<Vec<u64>> {
    list_items(v)
        .into_iter()
        .map(|s| s.parse::<i64>().ok().map(|n| n.max(0) as u64))
        .collect()
}

/// A runtime permission the app asked for and whether the user granted it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePermission {
    pub name: String,
    pub granted: bool,
}

/// What the details sheet shows for one app, from `dumpsys package <pkg>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageDetails {
    pub version_name: Option<String>,
    pub version_code: Option<u64>,
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    /// `yyyy-mm-dd hh:mm:ss` as the phone prints it.
    pub first_install: Option<String>,
    pub last_update: Option<String>,
    pub installer: Option<String>,
    pub system: bool,
    /// The app is force-stopped (it will not run until opened again).
    pub stopped: bool,
    /// The app is disabled for the main user.
    pub disabled: bool,
    pub requested: Vec<String>,
    pub runtime: Vec<RuntimePermission>,
}

/// Longest permission list kept (a few apps request hundreds).
const MAX_PERMISSIONS: usize = 400;

impl PackageDetails {
    /// Parses the `Package [<pkg>]` block of `dumpsys package <pkg>`. `None` when the block is
    /// missing (app not installed, or an unexpected format).
    pub fn parse(output: &str, package: &str) -> Option<PackageDetails> {
        let header = format!("Package [{package}]");
        let lines: Vec<&str> = output.lines().collect();
        let start = lines.iter().position(|l| l.trim_start().starts_with(&header))?;
        let base_indent = indent(lines[start]);
        let mut d = PackageDetails::default();
        let mut section = Section::None;
        let mut section_indent = 0usize;
        // Per-user lines (install time, runtime permissions) count for the main user only.
        let mut other_user = false;
        for line in &lines[start + 1..] {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ind = indent(line);
            if ind <= base_indent {
                break;
            }
            if section != Section::None && ind <= section_indent {
                section = Section::None;
            }
            match section {
                Section::Requested => {
                    if d.requested.len() < MAX_PERMISSIONS {
                        let name = trimmed.split([':', ' ']).next().unwrap_or("");
                        if is_permission_name(name) {
                            d.requested.push(name.to_string());
                        }
                    }
                    continue;
                }
                Section::Runtime => {
                    if other_user {
                        continue;
                    }
                    if let Some((name, rest)) = trimmed.split_once(':') {
                        if is_permission_name(name) && d.runtime.len() < MAX_PERMISSIONS {
                            d.runtime.push(RuntimePermission {
                                name: name.to_string(),
                                granted: rest.contains("granted=true"),
                            });
                        }
                    }
                    continue;
                }
                Section::None => {}
            }
            if trimmed == "requested permissions:" {
                section = Section::Requested;
                section_indent = ind;
                continue;
            }
            if trimmed == "runtime permissions:" {
                section = Section::Runtime;
                section_indent = ind;
                continue;
            }
            if trimmed.starts_with("User ") && trimmed.contains(':') {
                other_user = !trimmed.starts_with("User 0:");
                if other_user {
                    continue;
                }
                d.stopped = token(trimmed, "stopped=").is_some_and(|v| v == "true");
                // enabled=0 is "default", 1 enabled, 2.. disabled variants.
                d.disabled = token(trimmed, "enabled=")
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some_and(|v| v >= 2);
                continue;
            }
            for word in trimmed.split_whitespace() {
                if let Some(v) = word.strip_prefix("versionCode=") {
                    d.version_code = v.parse().ok();
                } else if let Some(v) = word.strip_prefix("minSdk=") {
                    d.min_sdk = v.parse().ok();
                } else if let Some(v) = word.strip_prefix("targetSdk=") {
                    d.target_sdk = v.parse().ok();
                }
            }
            if let Some(v) = trimmed.strip_prefix("versionName=") {
                d.version_name = clean_value(v);
            } else if let Some(v) = trimmed.strip_prefix("firstInstallTime=") {
                if !other_user {
                    d.first_install = clean_value(v);
                }
            } else if let Some(v) = trimmed.strip_prefix("lastUpdateTime=") {
                d.last_update = clean_value(v);
            } else if let Some(v) = trimmed.strip_prefix("installerPackageName=") {
                d.installer = clean_value(v).filter(|v| crate::names::is_valid_package(v));
            } else if let Some(v) = trimmed.strip_prefix("flags=") {
                if d.system || v.split_whitespace().any(|f| f == "SYSTEM") {
                    d.system = true;
                }
            }
        }
        Some(d)
    }

    /// Granted runtime permissions as user-facing groups, in a stable order and without
    /// duplicates ("Camera", "Location", ...). Unknown permissions are counted, not named.
    pub fn granted_groups(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for p in self.runtime.iter().filter(|p| p.granted) {
            if let Some(g) = permission_group(&p.name) {
                if !out.contains(&g) {
                    out.push(g);
                }
            }
        }
        out.sort_by_key(|g| GROUP_ORDER.iter().position(|o| o == g).unwrap_or(usize::MAX));
        out
    }

    /// Runtime permissions the app asked for but does not have.
    pub fn denied_count(&self) -> usize {
        self.runtime.iter().filter(|p| !p.granted).count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    None,
    Requested,
    Runtime,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn token<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|w| w.strip_prefix(key))
}

/// A value printed by dumpsys, trimmed, capped and without control characters.
fn clean_value(v: &str) -> Option<String> {
    let v: String = v.trim().chars().filter(|c| !c.is_control()).take(80).collect();
    (!v.is_empty() && v != "null").then_some(v)
}

fn is_permission_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.contains('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
}

const GROUP_ORDER: [&str; 13] = [
    "Camera",
    "Microphone",
    "Location",
    "Contacts",
    "Phone",
    "Call logs",
    "SMS",
    "Calendar",
    "Photos and videos",
    "Music and audio",
    "Nearby devices",
    "Physical activity",
    "Notifications",
];

/// The Android permission group a runtime permission belongs to, by its user-facing name.
pub fn permission_group(permission: &str) -> Option<&'static str> {
    let short = permission.strip_prefix("android.permission.")?;
    Some(match short {
        "CAMERA" => "Camera",
        "RECORD_AUDIO" => "Microphone",
        "ACCESS_FINE_LOCATION" | "ACCESS_COARSE_LOCATION" | "ACCESS_BACKGROUND_LOCATION" => {
            "Location"
        }
        "READ_CONTACTS" | "WRITE_CONTACTS" | "GET_ACCOUNTS" => "Contacts",
        "READ_PHONE_STATE" | "READ_PHONE_NUMBERS" | "CALL_PHONE" | "ANSWER_PHONE_CALLS"
        | "ADD_VOICEMAIL" | "USE_SIP" | "ACCEPT_HANDOVER" => "Phone",
        "READ_CALL_LOG" | "WRITE_CALL_LOG" | "PROCESS_OUTGOING_CALLS" => "Call logs",
        "SEND_SMS" | "RECEIVE_SMS" | "READ_SMS" | "RECEIVE_WAP_PUSH" | "RECEIVE_MMS" => "SMS",
        "READ_CALENDAR" | "WRITE_CALENDAR" => "Calendar",
        "READ_MEDIA_IMAGES"
        | "READ_MEDIA_VIDEO"
        | "READ_MEDIA_VISUAL_USER_SELECTED"
        | "READ_EXTERNAL_STORAGE"
        | "WRITE_EXTERNAL_STORAGE" => "Photos and videos",
        "READ_MEDIA_AUDIO" => "Music and audio",
        "BLUETOOTH_SCAN" | "BLUETOOTH_CONNECT" | "BLUETOOTH_ADVERTISE" | "NEARBY_WIFI_DEVICES"
        | "UWB_RANGING" => "Nearby devices",
        "ACTIVITY_RECOGNITION" | "BODY_SENSORS" | "BODY_SENSORS_BACKGROUND" => {
            "Physical activity"
        }
        "POST_NOTIFICATIONS" => "Notifications",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builders_validate_and_render() {
        assert_eq!(
            package_details("com.example.app").map(|c| c.render()),
            Ok("dumpsys package com.example.app".to_string())
        );
        assert_eq!(
            force_stop("com.example.app").map(|c| c.render()),
            Ok("am force-stop com.example.app".to_string())
        );
        assert!(force_stop(crate::shell::COMPANION_PACKAGE).is_err(), "it would end the connection");
        assert_eq!(sdk_level().render(), "getprop ro.build.version.sdk");
        assert_eq!(disk_stats().render(), "dumpsys diskstats");
        assert_eq!(display_size().render(), "wm size");
        for bad in ["", "com", "com.example;reboot", "com.ex ample", "-p", "com.a/.B", "$(x).y"] {
            assert!(package_details(bad).is_err(), "{bad}");
            assert!(force_stop(bad).is_err(), "{bad}");
            assert!(clear_cache(bad, "36").is_err(), "{bad}");
        }
    }

    /// Before Android 14 the same line deletes everything the app has.
    #[test]
    fn the_cache_is_cleared_only_where_the_phone_knows_how() {
        let line = |sdk: &str| clear_cache("com.example.app", sdk).map(|c| c.map(|c| c.render()));
        assert_eq!(line("34\n"), Ok(Some("pm clear --cache-only com.example.app".to_string())));
        assert_eq!(line("36\r\n"), Ok(Some("pm clear --cache-only com.example.app".to_string())));
        for old in ["33", "30\n", "29", "", "error: closed", "-1", "34 35"] {
            assert_eq!(line(old), Ok(None), "{old:?}");
        }
    }

    #[test]
    fn wm_size_prefers_the_override() {
        assert_eq!(parse_wm_size("Physical size: 1260x2800\n"), Some((1260, 2800)));
        assert_eq!(
            parse_wm_size("Physical size: 1260x2800\nOverride size: 1080x2400\n"),
            Some((1080, 2400))
        );
        assert_eq!(parse_wm_size("Physical size: 0x0\n"), None);
        assert_eq!(parse_wm_size("Error: no display\n"), None);
        assert_eq!(parse_wm_size(""), None);
    }

    #[test]
    fn disk_stats_align_by_index() {
        let out = "Latency: 2ms [512B Data Write]\nData-Free: 1K / 2K total = 50% free\n\
                   Package Names: [\"com.a.b\",\"com.c.d\",\"../bad\"]\n\
                   App Sizes: [100,200,300]\nApp Data Sizes: [10,20,30]\nCache Sizes: [1,2,3]\n";
        let m = parse_disk_stats(out);
        assert_eq!(m.len(), 2);
        assert_eq!(m.get("com.a.b"), Some(&AppSizes { app: 100, data: 10, cache: 1 }));
        assert_eq!(m.get("com.c.d").map(AppSizes::total), Some(220));
        // Misaligned lists never produce wrong numbers.
        assert!(parse_disk_stats("Package Names: [\"com.a.b\"]\nApp Sizes: [1,2]\n").is_empty());
        assert!(parse_disk_stats("nothing here").is_empty());
        let no_data = parse_disk_stats("Package Names: [\"com.a.b\"]\nApp Sizes: [5]\nCache Sizes: [1,2]\n");
        assert_eq!(no_data.get("com.a.b"), Some(&AppSizes { app: 5, data: 0, cache: 0 }));
    }

    const SAMPLE: &str = "\
Activity Resolver Table:
  Non-Data Actions:
      android.intent.action.MAIN:
        1a2b3c com.example.app/.Main filter 4d5e
Packages:
  Package [com.example.app] (7f8e9d):
    userId=10234
    codePath=/data/app/~~abc==/com.example.app-xyz==
    primaryCpuAbi=arm64-v8a
    versionCode=4021 minSdk=26 targetSdk=35
    versionName=4.2.1
    flags=[ HAS_CODE ALLOW_CLEAR_USER_DATA ALLOW_BACKUP ]
    timeStamp=2026-11-30 09:12:44
    lastUpdateTime=2026-12-01 10:00:00
    installerPackageName=com.android.vending
    requested permissions:
      android.permission.INTERNET
      android.permission.CAMERA
      android.permission.ACCESS_FINE_LOCATION: restricted=true
      android.permission.POST_NOTIFICATIONS
    install permissions:
      android.permission.INTERNET: granted=true
    User 0: ceDataInode=123 installed=true hidden=false suspended=false distractionFlags=0 stopped=true notLaunched=false enabled=0 instant=false virtual=false
      firstInstallTime=2025-01-02 03:04:05
      runtime permissions:
        android.permission.CAMERA: granted=true, flags=[ USER_SET ]
        android.permission.ACCESS_FINE_LOCATION: granted=false, flags=[ USER_SET ]
        android.permission.POST_NOTIFICATIONS: granted=true, flags=[ USER_SET ]
    User 10: ceDataInode=0 installed=false hidden=false stopped=false enabled=0
  Package [com.other.app] (1234):
    versionName=9.9
Hidden system packages:
";

    #[test]
    fn package_details_parse_the_right_block() {
        let d = PackageDetails::parse(SAMPLE, "com.example.app").expect("details");
        assert_eq!(d.version_name.as_deref(), Some("4.2.1"));
        assert_eq!(d.version_code, Some(4021));
        assert_eq!(d.min_sdk, Some(26));
        assert_eq!(d.target_sdk, Some(35));
        assert_eq!(d.last_update.as_deref(), Some("2026-12-01 10:00:00"));
        assert_eq!(d.first_install.as_deref(), Some("2025-01-02 03:04:05"));
        assert_eq!(d.installer.as_deref(), Some("com.android.vending"));
        assert!(!d.system);
        assert!(d.stopped);
        assert!(!d.disabled);
        assert_eq!(d.requested.len(), 4);
        assert_eq!(d.runtime.len(), 3);
        assert_eq!(d.granted_groups(), vec!["Camera", "Notifications"]);
        assert_eq!(d.denied_count(), 1);
        // The next package's block is not read.
        let other = PackageDetails::parse(SAMPLE, "com.other.app").expect("other");
        assert_eq!(other.version_name.as_deref(), Some("9.9"));
        assert!(other.requested.is_empty());
        assert!(PackageDetails::parse(SAMPLE, "com.missing.app").is_none());
    }

    #[test]
    fn system_flag_and_groups() {
        let text = "Packages:\n  Package [com.a.b] (1):\n    flags=[ SYSTEM HAS_CODE ]\n    User 0: installed=true stopped=false enabled=3\n";
        let d = PackageDetails::parse(text, "com.a.b").expect("details");
        assert!(d.system);
        assert!(d.disabled);
        assert_eq!(permission_group("android.permission.RECORD_AUDIO"), Some("Microphone"));
        assert_eq!(permission_group("com.vendor.permission.X"), None);
        assert_eq!(permission_group("android.permission.INTERNET"), None);
    }
}
