//! The Android app that a release may bring along (`companion.apk` and `companion.json` with
//! `version` and `sha256`). Optional: a build without them simply has none.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_APK_BYTES: u64 = 256 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionApk {
    pub path: PathBuf,
    pub version: String,
    /// Lower-case hex.
    pub sha256: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CompanionError {
    #[error("companion.json is not valid")]
    BadManifest,
    #[error("the bundled phone app is damaged")]
    HashMismatch,
    #[error("bundled phone app: {0}")]
    Io(#[from] std::io::Error),
}

/// Where a build may keep it: next to the program, or in the Flutter assets.
pub fn folders(exe_dir: &Path) -> [PathBuf; 2] {
    [exe_dir.join("companion"), exe_dir.join("data").join("flutter_assets").join("assets").join("companion")]
}

/// The bundled phone app, its hash checked now, or `None` when this build has none. Call it right
/// before installing, not only once at start.
pub fn bundled() -> Result<Option<CompanionApk>, CompanionError> {
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) else { return Ok(None) };
    for folder in folders(&dir) {
        if let Some(found) = resolve(&folder)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Like [`bundled`], for one folder. Both files must be there.
pub fn resolve(dir: &Path) -> Result<Option<CompanionApk>, CompanionError> {
    let (apk, manifest) = (dir.join("companion.apk"), dir.join("companion.json"));
    if !apk.is_file() || !manifest.is_file() {
        return Ok(None);
    }
    let mut json = String::new();
    std::fs::File::open(&manifest)?.take(MAX_JSON_BYTES).read_to_string(&mut json)?;
    let (version, sha256) = parse_manifest(&json).ok_or(CompanionError::BadManifest)?;
    if hash_file(&apk)?.as_deref() != Some(sha256.as_str()) {
        return Err(CompanionError::HashMismatch);
    }
    Ok(Some(CompanionApk { path: apk, version, sha256 }))
}

fn parse_manifest(json: &str) -> Option<(String, String)> {
    let doc: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = doc.get("version")?.as_str()?.to_string();
    let sha256 = doc.get("sha256")?.as_str()?.to_ascii_lowercase();
    let version_ok = (1..=32).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b));
    let hash_ok = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
    (version_ok && hash_ok).then_some((version, sha256))
}

/// `None` when the file is larger than any phone app should be.
fn hash_file(path: &Path) -> std::io::Result<Option<String>> {
    let mut file = std::fs::File::open(path)?;
    if file.metadata()?.len() > MAX_APK_BYTES {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    Ok(Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    /// SHA-256 of `abc`.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn checks_the_hash() {
        let d = TestDir::new("companion");
        assert!(resolve(d.path()).expect("none").is_none());
        std::fs::write(d.path().join("companion.apk"), "abc").expect("apk");
        assert!(resolve(d.path()).expect("no manifest").is_none());
        std::fs::write(d.path().join("companion.json"), format!(r#"{{"version":"2.0.1","sha256":"{}"}}"#, ABC.to_uppercase())).expect("json");
        let found = resolve(d.path()).expect("ok").expect("some");
        assert_eq!((found.version.as_str(), found.sha256.as_str()), ("2.0.1", ABC));
        std::fs::write(d.path().join("companion.apk"), "abd").expect("apk");
        assert!(matches!(resolve(d.path()), Err(CompanionError::HashMismatch)));
    }

    #[test]
    fn refuses_bad_manifests() {
        for bad in ["", "[]", "{}", r#"{"version":"1","sha256":"12"}"#, &format!(r#"{{"version":"1 0","sha256":"{ABC}"}}"#)] {
            assert!(parse_manifest(bad).is_none(), "{bad}");
        }
    }
}
