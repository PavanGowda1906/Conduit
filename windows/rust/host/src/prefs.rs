//! Non-sensitive preferences (the Mac app's UserDefaults): one JSON object in the per-user app
//! data folder. Never store secrets, pairing data, phone serials or phone content here.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Largest settings document.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Written as `schemaVersion` into a document that has none.
pub const SCHEMA_VERSION: u64 = 1;
const FILE: &str = "settings.json";

#[derive(Debug, thiserror::Error)]
pub enum PrefsError {
    #[error("no app data folder")]
    NoFolder,
    #[error("settings must be a JSON object of at most 4 MiB")]
    Invalid,
    #[error("settings file: {0}")]
    Io(#[from] std::io::Error),
}

/// `%LOCALAPPDATA%\Conduit` on Windows (never the roaming folder, which work accounts copy to
/// other PCs); `~/Library/Application Support/Conduit Windows` on macOS (development builds).
pub fn app_dir() -> Option<PathBuf> {
    let (var, sub) = if cfg!(windows) {
        ("LOCALAPPDATA", "Conduit")
    } else {
        ("HOME", "Library/Application Support/Conduit Windows")
    };
    std::env::var_os(var).map(PathBuf::from).filter(|d| d.is_absolute()).map(|d| d.join(sub))
}

/// Moves the files of early builds out of the roaming folder. A file that already exists in the
/// new folder wins; a failed move leaves the old file where it is.
fn migrate(old_dir: &Path, new_dir: &Path) {
    for name in [FILE, "pcmode-settings-journal.json"] {
        let (old, new) = (old_dir.join(name), new_dir.join(name));
        if old.is_file() && !new.exists() && std::fs::create_dir_all(new_dir).is_ok() {
            let _ = std::fs::rename(&old, &new);
        }
    }
}

fn file() -> Result<PathBuf, PrefsError> {
    let dir = app_dir().ok_or(PrefsError::NoFolder)?;
    #[cfg(windows)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Some(old) = std::env::var_os("APPDATA").map(PathBuf::from).filter(|d| d.is_absolute()) {
                migrate(&old.join("Conduit"), &dir);
            }
        });
    }
    Ok(dir.join(FILE))
}

/// The stored JSON object, or `None` when nothing (readable) is stored.
pub fn load() -> Result<Option<String>, PrefsError> {
    load_from(&file()?)
}

/// Atomically replaces the stored JSON object.
pub fn save(json: &str) -> Result<(), PrefsError> {
    save_to(&file()?, json)
}

fn parse(json: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    match serde_json::from_str(json) {
        Ok(serde_json::Value::Object(m)) => Some(m),
        _ => None,
    }
}

/// Like [`load`]. A damaged or oversized file is moved aside to `settings.corrupt.json`, so the
/// app starts with defaults; a file that can't be read right now is an error and stays in place.
pub fn load_from(path: &Path) -> Result<Option<String>, PrefsError> {
    let size = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if size <= MAX_BYTES as u64 {
        let bytes = std::fs::read(path)?;
        if let Some(text) = String::from_utf8(bytes).ok().filter(|t| parse(t).is_some()) {
            return Ok(Some(text));
        }
    }
    replace(path, &path.with_extension("corrupt.json"))?;
    Ok(None)
}

/// Like [`save`]: temporary file in the same folder, flushed to disk, then swapped in.
pub fn save_to(path: &Path, json: &str) -> Result<(), PrefsError> {
    static WRITING: Mutex<()> = Mutex::new(());
    if json.len() > MAX_BYTES {
        return Err(PrefsError::Invalid);
    }
    let mut doc = parse(json).ok_or(PrefsError::Invalid)?;
    doc.entry("schemaVersion").or_insert_with(|| SCHEMA_VERSION.into());
    let text = serde_json::Value::Object(doc).to_string();
    if text.len() > MAX_BYTES {
        return Err(PrefsError::Invalid);
    }
    let _guard = WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let written = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        replace(&tmp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(written?)
}

/// Rename over `to`. Virus scanners and indexers hold files open for a moment, so try a few times.
fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20 * tries));
            }
            done => return done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn saves_and_loads_and_adds_the_schema_version() {
        let d = TestDir::new("prefs");
        let f = d.path().join("sub").join(FILE);
        assert!(load_from(&f).expect("missing is fine").is_none());
        save_to(&f, r#"{"theme":"pixel"}"#).expect("save");
        save_to(&f, r#"{"theme":"glass","schemaVersion":7}"#).expect("replace");
        let doc = parse(&load_from(&f).expect("load").expect("some")).expect("json");
        assert_eq!(doc["theme"], "glass");
        assert_eq!(doc["schemaVersion"], 7);
        save_to(&f, "{}").expect("save");
        assert_eq!(load_from(&f).expect("load").as_deref(), Some(r#"{"schemaVersion":1}"#));
        let left: Vec<_> = std::fs::read_dir(f.parent().expect("dir")).expect("list").collect();
        assert_eq!(left.len(), 1, "no temporary files left behind");
    }

    #[test]
    fn a_damaged_file_is_set_aside() {
        let d = TestDir::new("prefs-bad");
        let f = d.path().join(FILE);
        for bad in [&b"{\"a\":"[..], b"[1]", b"", &[0xff, 0xfe]] {
            std::fs::write(&f, bad).expect("write");
            assert!(load_from(&f).expect("load").is_none());
            assert!(!f.exists());
            assert_eq!(std::fs::read(d.path().join("settings.corrupt.json")).expect("aside"), bad);
        }
    }

    #[test]
    fn refuses_what_is_not_a_small_object() {
        let d = TestDir::new("prefs-invalid");
        let f = d.path().join(FILE);
        for bad in ["", "[]", "nope", "{\"a\":1"] {
            assert!(matches!(save_to(&f, bad), Err(PrefsError::Invalid)));
        }
        let big = format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_BYTES));
        assert!(matches!(save_to(&f, &big), Err(PrefsError::Invalid)));
        assert!(!f.exists());
    }

    #[test]
    fn migration_moves_old_files_but_never_overwrites() {
        let d = TestDir::new("prefs-migrate");
        let (old, new) = (d.path().join("old"), d.path().join("new"));
        std::fs::create_dir_all(&old).expect("dir");
        std::fs::write(old.join(FILE), "{\"v\":1}").expect("write");
        migrate(&old, &new);
        assert!(!old.join(FILE).exists());
        std::fs::write(old.join(FILE), "{\"v\":2}").expect("write");
        migrate(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join(FILE)).expect("read"), "{\"v\":1}");
        assert!(old.join(FILE).exists());
    }
}
