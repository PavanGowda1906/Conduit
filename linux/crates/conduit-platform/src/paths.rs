//! XDG base directories for Conduit (the Linux counterpart of `Application Support/Conduit`).
//!
//! Every directory is `$XDG_*_HOME/conduit` (or the spec's `$HOME` fallback). Relative values in
//! the XDG variables are ignored, as the Base Directory spec requires. When neither gives an
//! absolute path the lookup fails ([`no_home`]) instead of guessing a shared folder such as
//! `/tmp`, so settings and secrets are never written where other users can reach them. Nothing
//! here creates a directory: call [`ensure_private_dir`] before writing into one.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Subdirectory name under each XDG base directory.
pub const APP_DIR: &str = "conduit";
/// Subdirectory of the user's Downloads folder that received files land in.
pub const DOWNLOADS_SUBDIR: &str = "Conduit";

/// The error for "neither `$HOME` nor the XDG variable is an absolute path".
pub fn no_home() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "HOME is not set to an absolute path")
}

fn home() -> io::Result<PathBuf> {
    absolute_env(std::env::var_os("HOME")).ok_or_else(no_home)
}

/// `$VAR` if it is set and absolute, else `$HOME/<fallback>`, else an error.
fn xdg_base(var: &str, fallback: &str) -> io::Result<PathBuf> {
    match absolute_env(std::env::var_os(var)) {
        Some(p) => Ok(p),
        None => Ok(home()?.join(fallback)),
    }
}

fn absolute_env(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `$XDG_CONFIG_HOME/conduit` (settings).
pub fn config_dir() -> io::Result<PathBuf> {
    Ok(xdg_base("XDG_CONFIG_HOME", ".config")?.join(APP_DIR))
}

/// `$XDG_DATA_HOME/conduit` (file-fallback pairing secret, recovery journals).
pub fn data_dir() -> io::Result<PathBuf> {
    Ok(xdg_base("XDG_DATA_HOME", ".local/share")?.join(APP_DIR))
}

/// `$XDG_CACHE_HOME/conduit` (thumbnails, app icons; safe to delete).
pub fn cache_dir() -> io::Result<PathBuf> {
    Ok(xdg_base("XDG_CACHE_HOME", ".cache")?.join(APP_DIR))
}

/// `$XDG_RUNTIME_DIR/conduit` (FUSE mount points, sockets). Without `XDG_RUNTIME_DIR` (rare:
/// no logind session) this falls back to `cache_dir()/run`, which callers must still make 0700.
pub fn runtime_dir() -> io::Result<PathBuf> {
    match absolute_env(std::env::var_os("XDG_RUNTIME_DIR")) {
        Some(p) => Ok(p.join(APP_DIR)),
        None => Ok(cache_dir()?.join("run")),
    }
}

/// `<XDG Downloads>/Conduit`: `$XDG_DOWNLOAD_DIR`, else the `user-dirs.dirs` entry, else
/// `$HOME/Downloads`.
pub fn downloads_dir() -> io::Result<PathBuf> {
    if let Some(base) = absolute_env(std::env::var_os("XDG_DOWNLOAD_DIR")) {
        return Ok(base.join(DOWNLOADS_SUBDIR));
    }
    let home = home()?;
    let base = xdg_base("XDG_CONFIG_HOME", ".config")
        .ok()
        .and_then(|config| fs::read_to_string(config.join("user-dirs.dirs")).ok())
        .and_then(|text| parse_user_dir(&text, "XDG_DOWNLOAD_DIR", &home))
        .unwrap_or_else(|| home.join("Downloads"));
    Ok(base.join(DOWNLOADS_SUBDIR))
}

/// The Desktop folder: `$XDG_DESKTOP_DIR`, else the `user-dirs.dirs` entry, else `$HOME/Desktop`. It may not exist.
pub fn desktop_dir() -> io::Result<PathBuf> {
    user_dir("XDG_DESKTOP_DIR", "Desktop")
}

/// Conduit's folder in the user's pictures. It may not exist.
pub fn pictures_dir() -> io::Result<PathBuf> {
    Ok(user_dir("XDG_PICTURES_DIR", "Pictures")?.join(DOWNLOADS_SUBDIR))
}

fn user_dir(key: &str, usual: &str) -> io::Result<PathBuf> {
    if let Some(dir) = absolute_env(std::env::var_os(key)) {
        return Ok(dir);
    }
    let home = home()?;
    Ok(xdg_base("XDG_CONFIG_HOME", ".config")
        .ok()
        .and_then(|config| fs::read_to_string(config.join("user-dirs.dirs")).ok())
        .and_then(|text| parse_user_dir(&text, key, &home))
        .unwrap_or_else(|| home.join(usual)))
}

/// Parses one `KEY="$HOME/..."` line of `user-dirs.dirs` (the format `xdg-user-dirs` writes:
/// either `$HOME/relative` or an absolute path, in double quotes). `$HOME` alone means the home
/// directory itself, which the spec treats as "disabled", so it returns `None`.
pub fn parse_user_dir(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() != key {
            continue;
        }
        let v = v.trim();
        let v = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v);
        let path = if v == "$HOME" || v == "$HOME/" {
            return None;
        } else if let Some(rest) = v.strip_prefix("$HOME/") {
            home.join(rest)
        } else {
            PathBuf::from(v)
        };
        return path.is_absolute().then_some(path);
    }
    None
}

/// The real user id of this process.
pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// Refuses `meta` unless this user owns it (a folder or file planted by someone else).
pub fn require_owned(meta: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if meta.uid() != current_uid() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "path is owned by another user"));
    }
    Ok(())
}

/// Creates `dir` (and missing parents) and makes the leaf mode 0700. Fails if the leaf exists
/// but is a symlink, not a directory, or owned by another user, so a planted link or folder
/// cannot redirect or expose private files. Parents keep whatever mode they have (new ones get
/// 0700).
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.file_type().is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "private directory path exists and is not a plain directory",
                ));
            }
            require_owned(&meta)?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            require_owned(&fs::symlink_metadata(dir)?)?;
        }
        Err(e) => return Err(e),
    }
    let mode = fs::metadata(dir)?.permissions().mode() & 0o777;
    if mode != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `bytes` to `path` atomically with mode 0600: a uniquely named temporary file in the
/// same directory (created 0600, never world-readable even briefly), fsync, rename over the
/// target, fsync the directory. The parent directory must already exist. On failure the
/// temporary file is removed and the old file, if any, is left untouched.
pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.{nanos}.tmp", std::process::id()));
    let tmp = parent.join(tmp_name);

    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        if let Ok(dir) = fs::File::open(parent) {
            // Best effort: some filesystems refuse fsync on a directory handle.
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_is_private_and_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("f.json");
        write_private_atomic(&path, b"one").unwrap();
        write_private_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // No temporary files left behind.
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn user_dirs_parsing() {
        let home = Path::new("/home/u");
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Fetched\"\n";
        assert_eq!(
            parse_user_dir(text, "XDG_DOWNLOAD_DIR", home),
            Some(PathBuf::from("/home/u/Fetched"))
        );
        assert_eq!(parse_user_dir(text, "XDG_DESKTOP_DIR", home), Some(PathBuf::from("/home/u/Desktop")));
        let abs = "XDG_DOWNLOAD_DIR=\"/data/dl\"";
        assert_eq!(parse_user_dir(abs, "XDG_DOWNLOAD_DIR", home), Some(PathBuf::from("/data/dl")));
        assert_eq!(parse_user_dir("XDG_DOWNLOAD_DIR=\"$HOME\"", "XDG_DOWNLOAD_DIR", home), None);
        assert_eq!(parse_user_dir("XDG_DOWNLOAD_DIR=\"rel/x\"", "XDG_DOWNLOAD_DIR", home), None);
        assert_eq!(parse_user_dir("", "XDG_DOWNLOAD_DIR", home), None);
    }

    #[test]
    fn absolute_env_rejects_relative() {
        assert_eq!(absolute_env(Some("rel".into())), None);
        assert_eq!(absolute_env(Some("/abs".into())), Some(PathBuf::from("/abs")));
        assert_eq!(absolute_env(None), None);
    }

    #[test]
    fn private_dir_created_and_tightened() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a/b");
        ensure_private_dir(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_dir(&dir).unwrap();
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn ownership_is_checked() {
        let tmp = tempfile::tempdir().unwrap();
        let mine = fs::symlink_metadata(tmp.path()).unwrap();
        assert!(require_owned(&mine).is_ok());
        // `/` is root's; skip when the tests themselves run as root.
        if current_uid() != 0 {
            let root = fs::symlink_metadata("/").unwrap();
            let err = require_owned(&root).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
            assert!(ensure_private_dir(Path::new("/")).is_err());
        }
    }

    #[test]
    fn private_dir_refuses_symlink_and_file() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::create_dir(&target).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(ensure_private_dir(&link).is_err());
        let file = tmp.path().join("file");
        fs::write(&file, b"x").unwrap();
        assert!(ensure_private_dir(&file).is_err());
    }
}
