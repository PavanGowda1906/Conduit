//! What this desktop can actually do, so the UI can say so honestly (no tray host, no
//! notification daemon, no keyring, no v4l2loopback: each is reported, never assumed).
//!
//! The probe is read-only: it asks the session bus who owns a few names, looks at `PATH`,
//! `/dev` and sysfs, and runs `scrcpy --version` (which does not talk to adb or a device). It
//! never runs adb.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use crate::dbus;

const TRAY_WATCHER: &str = "org.kde.StatusNotifierWatcher";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// A Wayland session (`WAYLAND_DISPLAY` set).
    pub wayland: bool,
    /// An X display is reachable (`DISPLAY` set; XWayland counts).
    pub x11: bool,
    /// `XDG_CURRENT_DESKTOP`, for desktop-specific guidance text.
    pub desktop: Option<String>,
    /// The session D-Bus is reachable.
    pub session_bus: bool,
    /// `org.freedesktop.Notifications` is running or activatable.
    pub notification_daemon: bool,
    /// A StatusNotifierItem host is running (`org.kde.StatusNotifierWatcher`): waybar, Plasma,
    /// GNOME with the AppIndicator extension...
    pub tray_host: bool,
    /// `org.freedesktop.secrets` is running or activatable.
    pub secret_service: bool,
    /// `/dev/fuse` exists and `fusermount3` (or `fusermount`) is on `PATH`.
    pub fuse: bool,
    /// The v4l2loopback module is loaded.
    pub v4l2loopback_loaded: bool,
    /// `/dev/videoN` nodes that belong to v4l2loopback (camera-as-webcam sinks).
    pub v4l2loopback_devices: Vec<PathBuf>,
    /// scrcpy version string (`5.1`), when scrcpy runs.
    pub scrcpy: Option<String>,
    /// The adb binary that would be used.
    pub adb: Option<PathBuf>,
    pub wl_clipboard: bool,
    pub xclip: bool,
}

impl Capabilities {
    /// Probes with `adb` and `scrcpy` from `PATH`.
    pub async fn probe() -> Capabilities {
        Self::probe_with(None, None).await
    }

    /// Probes with explicit tool paths (settings overrides) when given.
    pub async fn probe_with(adb_path: Option<&Path>, scrcpy_path: Option<&Path>) -> Capabilities {
        let env_set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        let mut caps = Capabilities {
            wayland: env_set("WAYLAND_DISPLAY"),
            x11: env_set("DISPLAY"),
            desktop: std::env::var("XDG_CURRENT_DESKTOP").ok().filter(|d| !d.is_empty()),
            ..Capabilities::default()
        };

        if let Ok(conn) = zbus::Connection::session().await {
            caps.session_bus = true;
            caps.notification_daemon = dbus::name_available(&conn, crate::notify::BUS_NAME).await;
            caps.tray_host = dbus::name_has_owner(&conn, TRAY_WATCHER).await;
            caps.secret_service = crate::secrets::is_available(&conn).await;
        }

        caps.fuse = Path::new("/dev/fuse").exists()
            && (find_in_path("fusermount3").is_some() || find_in_path("fusermount").is_some());
        caps.v4l2loopback_loaded = Path::new("/sys/module/v4l2loopback").exists();
        caps.v4l2loopback_devices = v4l2loopback_devices(Path::new("/sys/class/video4linux"));

        caps.adb = match adb_path {
            Some(p) if is_executable(p) => Some(p.to_path_buf()),
            Some(_) => None,
            None => find_in_path("adb"),
        };
        let scrcpy_bin = match scrcpy_path {
            Some(p) if is_executable(p) => Some(p.to_path_buf()),
            Some(_) => None,
            None => find_scrcpy(),
        };
        if let Some(bin) = scrcpy_bin {
            caps.scrcpy = scrcpy_version(&bin).await;
        }
        caps.wl_clipboard = find_in_path("wl-copy").is_some() && find_in_path("wl-paste").is_some();
        caps.xclip = find_in_path("xclip").is_some();
        caps
    }

    /// Clipboard sync can work in this session.
    pub fn clipboard_usable(&self) -> bool {
        crate::clipboard::detect_kind(self.wayland, self.x11, self.wl_clipboard, self.xclip).is_some()
    }
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// First executable `name` on `PATH`.
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return is_executable(&p).then_some(p);
    }
    first_in(name, std::env::var_os("PATH").as_deref())
}

/// First executable `name` in a `PATH`-style list; relative entries are skipped.
fn first_in(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| is_executable(p))
}

/// scrcpy as Conduit uses it when Settings name none: the copy that came with Conduit, whose version is known to
/// work (`linux/scripts/fetch-scrcpy-client.sh`), else the system's.
pub fn find_scrcpy() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let user = env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")));
    own_scrcpy(user.as_deref(), Path::new("/")).or_else(|| find_in_path("scrcpy"))
}

/// A per-user install (`install-user.sh`) first, then the packages.
fn own_scrcpy(user_data: Option<&Path>, root: &Path) -> Option<PathBuf> {
    let user = user_data.map(|d| d.join("conduit/scrcpy/scrcpy"));
    user.into_iter()
        .chain(["usr/local/lib", "usr/lib"].map(|d| root.join(d).join("conduit/scrcpy/scrcpy")))
        .find(|p| is_executable(p))
}

/// Version from `scrcpy --version` output (`scrcpy 5.1 <https://...>`).
pub fn parse_scrcpy_version(output: &str) -> Option<String> {
    let first = output.lines().next()?.trim();
    let mut words = first.split_whitespace();
    if words.next()? != "scrcpy" {
        return None;
    }
    let version = words.next()?;
    version
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
        .then(|| version.to_owned())
}

async fn scrcpy_version(bin: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await.ok()?.ok()?;
    parse_scrcpy_version(&String::from_utf8_lossy(&out.stdout))
}

/// Whether a resolved sysfs video4linux path is a virtual (v4l2loopback) device.
pub fn is_loopback_sysfs_path(resolved: &Path) -> bool {
    resolved.to_string_lossy().contains("/devices/virtual/video4linux/")
}

/// `/dev/videoN` for every virtual video4linux device under `class_dir`, in numeric order.
pub fn v4l2loopback_devices(class_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(class_dir) else { return Vec::new() };
    let mut found: Vec<(u32, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n: u32 = name.strip_prefix("video")?.parse().ok()?;
            let resolved = std::fs::canonicalize(e.path()).ok()?;
            is_loopback_sysfs_path(&resolved).then(|| (n, PathBuf::from("/dev").join(&name)))
        })
        .collect();
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_lookup_finds_executables_only() {
        let dir = std::env::temp_dir().join(format!("conduit-gtk-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let exe = dir.join("tool");
        std::fs::write(&exe, b"#!/bin/sh\n").expect("write");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(dir.join("plain"), b"x").expect("write");
        let path = std::env::join_paths([dir.clone()]).expect("join");
        assert_eq!(first_in("tool", Some(&path)), Some(exe));
        assert_eq!(first_in("plain", Some(&path)), None);
        assert_eq!(first_in("tool", None), None);
        // The same folder spelled relative to the working directory is skipped.
        let cwd = std::env::current_dir().expect("cwd");
        let mut rel = std::path::PathBuf::new();
        for _ in cwd.components().skip(1) {
            rel.push("..");
        }
        rel.push(dir.strip_prefix("/").expect("absolute temp dir"));
        assert!(rel.join("tool").exists() && rel.is_relative());
        let rel_path = std::env::join_paths([rel]).expect("join");
        assert_eq!(first_in("tool", Some(&rel_path)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn conduits_own_scrcpy_is_found() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("conduit-own-scrcpy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let put = |dir: &Path, mode| {
            std::fs::create_dir_all(dir).unwrap();
            let p = dir.join("scrcpy");
            std::fs::write(&p, "x").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            p
        };
        assert_eq!(own_scrcpy(Some(&data), &root), None);
        let package = put(&root.join("usr/lib/conduit/scrcpy"), 0o755);
        assert_eq!(own_scrcpy(Some(&data), &root), Some(package.clone()));
        let mine = put(&data.join("conduit/scrcpy"), 0o644);
        assert_eq!(own_scrcpy(Some(&data), &root), Some(package), "not a program");
        std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(own_scrcpy(Some(&data), &root), Some(mine), "the user's own first");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scrcpy_version_parsing() {
        assert_eq!(
            parse_scrcpy_version("scrcpy 5.1 <https://github.com/Genymobile/scrcpy>\n\nDependencies:").as_deref(),
            Some("5.1")
        );
        assert_eq!(parse_scrcpy_version("scrcpy v2").as_deref(), None);
        assert_eq!(parse_scrcpy_version("other 5.1"), None);
        assert_eq!(parse_scrcpy_version(""), None);
    }

    #[test]
    fn loopback_detection_from_fake_sysfs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let virt = root.join("devices/virtual/video4linux");
        let real = root.join("devices/pci0000:00/usb1/video4linux");
        std::fs::create_dir_all(virt.join("video10")).unwrap();
        std::fs::create_dir_all(virt.join("video2")).unwrap();
        std::fs::create_dir_all(real.join("video0")).unwrap();
        let class = root.join("class/video4linux");
        std::fs::create_dir_all(&class).unwrap();
        std::os::unix::fs::symlink(virt.join("video10"), class.join("video10")).unwrap();
        std::os::unix::fs::symlink(virt.join("video2"), class.join("video2")).unwrap();
        std::os::unix::fs::symlink(real.join("video0"), class.join("video0")).unwrap();
        assert_eq!(
            v4l2loopback_devices(&class),
            vec![PathBuf::from("/dev/video2"), PathBuf::from("/dev/video10")]
        );
        assert!(v4l2loopback_devices(&root.join("missing")).is_empty());
    }

    #[test]
    fn find_in_path_rejects_missing() {
        assert!(find_in_path("definitely-not-a-conduit-tool-xyz").is_none());
        assert!(find_in_path("/nonexistent/bin/tool").is_none());
    }
}
