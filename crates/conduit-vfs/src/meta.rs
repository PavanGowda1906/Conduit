//! macOS Finder metadata classifier. These names are absorbed on the Mac and never sent to the phone.

const EXACT: &[&str] = &[
    ".DS_Store",
    ".Spotlight-V100",
    ".Trashes",
    ".fseventsd",
    ".TemporaryItems",
    ".VolumeIcon.icns",
    ".apdisk",
    ".com.apple.timemachine.donotpresent",
    ".metadata_never_index",
    ".metadata_never_index_unless_rootfs",
    ".metadata_direct_scope_only",
];

/// A single file name Finder or Spotlight creates on network volumes.
pub fn is_macos_metadata_name(name: &str) -> bool {
    EXACT.contains(&name) || (name.starts_with("._") && name.len() > 2)
}

/// Any component of `path` is macOS metadata (e.g. `/.Spotlight-V100/Store-V2/x`).
pub fn is_macos_metadata_path(path: &str) -> bool {
    path.split('/').any(is_macos_metadata_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies() {
        for p in ["/.DS_Store", "/DCIM/._IMG_1.jpg", "/.Spotlight-V100/Store-V2/a", "/.Trashes", "/.fseventsd/x", "/.TemporaryItems/folders.501"] {
            assert!(is_macos_metadata_path(p), "{p}");
        }
        for p in ["/DCIM/IMG_1.jpg", "/.hidden", "/a/_b", "/._", "/.DS_Store.bak", "/notes.DS_Store"] {
            assert!(!is_macos_metadata_path(p), "{p}");
        }
    }
}
