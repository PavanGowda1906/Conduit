//! Lexical path normalizer and jail for *virtual* phone paths (`/` = shared storage root).
//!
//! `..` is rejected outright (never resolved), as are NUL bytes and relative paths. The aliases
//! `/sdcard` and `/storage/emulated/0` map onto `/`. The phone re-validates every path against
//! its canonical root (including symlinks); this is the Mac-side first line.

use crate::error::VfsError;
use conduit_protocol::vfs::MAX_PATH_LEN;

/// Raw spellings that may never be deleted or renamed.
pub const PROTECTED: [&str; 4] = ["/", "/sdcard", "/storage", "/storage/emulated/0"];

fn segments(path: &str) -> Result<Vec<&str>, VfsError> {
    if !path.starts_with('/') || path.contains('\0') || path.len() > MAX_PATH_LEN {
        return Err(VfsError::InvalidPath);
    }
    let mut out = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => return Err(VfsError::OutsideJail),
            s => out.push(s),
        }
    }
    Ok(out)
}

/// Canonical virtual form: `/`, `/DCIM`, `/DCIM/Camera/a.jpg` (no trailing slash).
pub fn normalize(path: &str) -> Result<String, VfsError> {
    let segs = segments(path)?;
    let rest: &[&str] = match segs.as_slice() {
        ["storage", "emulated", "0", rest @ ..] => rest,
        ["sdcard", rest @ ..] => rest,
        all => all,
    };
    Ok(format!("/{}", rest.join("/")))
}

/// Whether `raw` names a storage root (fails closed for invalid paths).
pub fn is_protected(raw: &str) -> bool {
    let Ok(segs) = segments(raw) else { return true };
    let lexical = format!("/{}", segs.join("/"));
    PROTECTED.contains(&lexical.as_str()) || normalize(raw).map_or(true, |n| n == "/")
}

/// Normalizes a path that is about to be deleted or renamed.
pub fn ensure_mutable(raw: &str) -> Result<String, VfsError> {
    let n = normalize(raw)?;
    if is_protected(raw) {
        return Err(VfsError::ProtectedRoot);
    }
    Ok(n)
}

/// Parent of a normalized path (`None` for `/`).
pub fn parent(path: &str) -> Option<&str> {
    if path == "/" {
        return None;
    }
    match path.rfind('/') {
        Some(0) => Some("/"),
        Some(i) => Some(&path[..i]),
        None => None,
    }
}

/// Last component of a normalized path (empty for `/`).
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

pub fn join(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// `dir` joined with one entry name taken from a phone listing (F-47): the name must be a single
/// plain component (no `/`, NUL, `.` or `..`), so a hostile listing cannot steer a recursive
/// copy outside the folder it lists.
pub fn child_path(dir: &str, name: &str) -> Result<String, VfsError> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(VfsError::InvalidPath);
    }
    let joined = normalize(&join(dir, name))?;
    if parent(&joined) != Some(dir) {
        return Err(VfsError::InvalidPath);
    }
    Ok(joined)
}

/// `path` equals `ancestor` or lies below it (both normalized).
pub fn is_within(path: &str, ancestor: &str) -> bool {
    ancestor == "/" || path == ancestor || path.strip_prefix(ancestor).is_some_and(|r| r.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_paths_accept_only_plain_names() {
        assert_eq!(child_path("/DCIM", "a.jpg").as_deref(), Ok("/DCIM/a.jpg"));
        assert_eq!(child_path("/", "Music").as_deref(), Ok("/Music"));
        for bad in ["", ".", "..", "../x", "a/b", "a\0b", "/abs"] {
            assert!(child_path("/DCIM", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn normalizes_and_maps_aliases() {
        assert_eq!(normalize("/").as_deref(), Ok("/"));
        assert_eq!(normalize("/sdcard").as_deref(), Ok("/"));
        assert_eq!(normalize("/sdcard/").as_deref(), Ok("/"));
        assert_eq!(normalize("/storage/emulated/0").as_deref(), Ok("/"));
        assert_eq!(normalize("/storage/emulated/0/DCIM//Camera/./a.jpg").as_deref(), Ok("/DCIM/Camera/a.jpg"));
        assert_eq!(normalize("/sdcard/Music/").as_deref(), Ok("/Music"));
        assert_eq!(normalize("/Download/report: final.pdf").as_deref(), Ok("/Download/report: final.pdf"));
        // Only a full leading alias is stripped.
        assert_eq!(normalize("/sdcardX/a").as_deref(), Ok("/sdcardX/a"));
        assert_eq!(normalize("/storage/emulated/10").as_deref(), Ok("/storage/emulated/10"));
    }

    #[test]
    fn rejects_traversal_nul_and_relative() {
        assert_eq!(normalize("/sdcard/../etc/passwd"), Err(VfsError::OutsideJail));
        assert_eq!(normalize("/DCIM/../DCIM"), Err(VfsError::OutsideJail));
        assert_eq!(normalize("/a/b/.."), Err(VfsError::OutsideJail));
        assert_eq!(normalize("/a\0b"), Err(VfsError::InvalidPath));
        assert_eq!(normalize("DCIM"), Err(VfsError::InvalidPath));
        assert_eq!(normalize(""), Err(VfsError::InvalidPath));
        assert_eq!(normalize(&format!("/{}", "a".repeat(MAX_PATH_LEN))), Err(VfsError::InvalidPath));
        // Names that merely contain dots are fine.
        assert_eq!(normalize("/a/..b/c..").as_deref(), Ok("/a/..b/c.."));
    }

    #[test]
    fn protects_roots_in_every_spelling() {
        for p in ["/", "//", "/sdcard", "/sdcard/", "/storage", "/storage/", "/storage/emulated/0", "/storage/emulated/0/", "/./sdcard"] {
            assert!(is_protected(p), "{p}");
            assert_eq!(ensure_mutable(p), Err(VfsError::ProtectedRoot), "{p}");
        }
        assert!(is_protected("relative"), "invalid paths fail closed");
        assert_eq!(ensure_mutable("/sdcard/DCIM").as_deref(), Ok("/DCIM"));
        assert!(!is_protected("/DCIM"));
    }

    #[test]
    fn path_helpers() {
        assert_eq!(parent("/"), None);
        assert_eq!(parent("/a"), Some("/"));
        assert_eq!(parent("/a/b"), Some("/a"));
        assert_eq!(file_name("/a/b.txt"), "b.txt");
        assert_eq!(file_name("/"), "");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/a", "b"), "/a/b");
        assert!(is_within("/a/b", "/a"));
        assert!(is_within("/a", "/a"));
        assert!(!is_within("/ab", "/a"));
        assert!(is_within("/x", "/"));
    }
}
