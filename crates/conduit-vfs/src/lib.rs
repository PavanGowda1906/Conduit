//! Remote path jail and cache. Scaffold only: File Manager lands in a later slice.

use thiserror::Error;

/// Root every remote path must live under.
pub const REMOTE_ROOT: &str = "/sdcard";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum VfsError {
    #[error("path escapes the remote jail")]
    OutsideJail,
    #[error("path is a protected root and cannot be mutated")]
    ProtectedRoot,
}

/// Lexically canonicalizes `path` and ensures it stays under `/sdcard`.
pub fn jail(path: &str) -> Result<String, VfsError> {
    if !path.starts_with('/') || path.contains('\0') {
        return Err(VfsError::OutsideJail);
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(VfsError::OutsideJail);
                }
            }
            s => parts.push(s),
        }
    }
    let canonical = format!("/{}", parts.join("/"));
    if canonical == REMOTE_ROOT || canonical.starts_with("/sdcard/") {
        Ok(canonical)
    } else {
        Err(VfsError::OutsideJail)
    }
}

/// Paths that must never be deleted or renamed.
pub fn ensure_mutable(canonical: &str) -> Result<(), VfsError> {
    const PROTECTED: [&str; 4] = ["/", "/sdcard", "/storage", "/storage/emulated/0"];
    if PROTECTED.contains(&canonical) {
        Err(VfsError::ProtectedRoot)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jails_paths() {
        assert_eq!(jail("/sdcard/DCIM/../Music/a.mp3").as_deref(), Ok("/sdcard/Music/a.mp3"));
        assert_eq!(jail("/sdcard/../etc/passwd"), Err(VfsError::OutsideJail));
        assert_eq!(jail("/sdcardX"), Err(VfsError::OutsideJail));
        assert_eq!(jail("relative"), Err(VfsError::OutsideJail));
        assert_eq!(jail("/sdcard"), Ok("/sdcard".into()));
    }

    #[test]
    fn protects_roots() {
        assert_eq!(ensure_mutable("/sdcard"), Err(VfsError::ProtectedRoot));
        assert_eq!(ensure_mutable("/storage/emulated/0"), Err(VfsError::ProtectedRoot));
        assert!(ensure_mutable("/sdcard/a").is_ok());
    }
}
