//! Locating the `adb` binary: `$CONDUIT_ADB`, then `PATH`, then the usual Android SDK locations
//! (`~/Android/Sdk/platform-tools/adb`, `/opt/android-sdk/platform-tools/adb`). Only absolute paths to regular,
//! executable files are accepted, so a relative `PATH` entry can't make Conduit run `./adb` from the cwd.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// An absolute path to an executable `adb`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbPath(PathBuf);

impl AdbPath {
    /// Finds adb the way the macOS app's `TunnelModel.locateADB` does, adapted to Linux.
    pub fn discover() -> Option<AdbPath> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        discover_in(
            std::env::var_os("CONDUIT_ADB").as_deref(),
            std::env::var_os("PATH").as_deref(),
            home.as_deref(),
        )
    }

    /// Wraps `path` if it is absolute and names an executable regular file.
    pub fn from_path(path: impl Into<PathBuf>) -> Option<AdbPath> {
        let path = path.into();
        is_executable_file(&path).then_some(AdbPath(path))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl AsRef<OsStr> for AdbPath {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

/// [`AdbPath::discover`] with the environment passed in (testable without touching the process env).
/// A set but unusable `CONDUIT_ADB` falls through to the other locations.
pub(crate) fn discover_in(conduit_adb: Option<&OsStr>, path: Option<&OsStr>, home: Option<&Path>) -> Option<AdbPath> {
    if let Some(explicit) = conduit_adb.filter(|v| !v.is_empty()) {
        if let Some(p) = AdbPath::from_path(PathBuf::from(explicit)) {
            return Some(p);
        }
    }
    if let Some(path) = path {
        for dir in std::env::split_paths(path) {
            if let Some(p) = AdbPath::from_path(dir.join("adb")) {
                return Some(p);
            }
        }
    }
    let mut fallbacks = Vec::with_capacity(2);
    if let Some(home) = home.filter(|h| h.is_absolute()) {
        fallbacks.push(home.join("Android/Sdk/platform-tools/adb"));
    }
    fallbacks.push(PathBuf::from("/opt/android-sdk/platform-tools/adb"));
    fallbacks.into_iter().find_map(AdbPath::from_path)
}

fn is_executable_file(path: &Path) -> bool {
    path.is_absolute()
        && std::fs::metadata(path).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    #[test]
    fn explicit_override_wins_and_bad_override_falls_through() {
        let t = TempDir::new("path-override");
        let a = t.script("custom-adb", "exit 0");
        let bin = t.dir("bin");
        let b = t.script("bin/adb", "exit 0");
        let path = bin.as_os_str();
        assert_eq!(discover_in(Some(a.as_os_str()), Some(path), None), Some(AdbPath(a)));
        let missing = t.path().join("nope");
        assert_eq!(discover_in(Some(missing.as_os_str()), Some(path), None), Some(AdbPath(b.clone())));
        assert_eq!(discover_in(Some(OsStr::new("")), Some(path), None), Some(AdbPath(b)));
    }

    #[test]
    fn path_skips_relative_and_non_executable_entries() {
        let t = TempDir::new("path-search");
        let plain = t.dir("plain");
        std::fs::write(plain.join("adb"), "not executable").unwrap();
        let good = t.dir("good");
        let g = t.script("good/adb", "exit 0");
        let joined = std::env::join_paths([PathBuf::from("relative"), plain, good]).unwrap();
        assert_eq!(discover_in(None, Some(joined.as_os_str()), None), Some(AdbPath(g)));
    }

    #[test]
    fn sdk_fallback_under_home() {
        let t = TempDir::new("path-home");
        t.dir("Android/Sdk/platform-tools");
        let s = t.script("Android/Sdk/platform-tools/adb", "exit 0");
        assert_eq!(discover_in(None, Some(OsStr::new("")), Some(t.path())), Some(AdbPath(s)));
    }

    #[test]
    fn from_path_rejects_relative_and_directories() {
        let t = TempDir::new("path-reject");
        assert!(AdbPath::from_path("adb").is_none());
        assert!(AdbPath::from_path(t.path()).is_none());
    }
}
