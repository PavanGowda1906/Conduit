//! Non-sensitive preferences (the Mac app's UserDefaults): one JSON object in the per-user app
//! data folder. Never store secrets, pairing data or phone content here.

use std::path::PathBuf;

/// `%APPDATA%\Conduit` on Windows; `$XDG_CONFIG_HOME/conduit` (default `~/.config/conduit`) on
/// Linux; `~/Library/Application Support/Conduit Windows` on macOS (development builds; distinct
/// from the Mac app's folder).
pub fn app_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Conduit"))
    } else if cfg!(target_os = "linux") {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty() && PathBuf::from(d).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|d| d.join("conduit"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/Conduit Windows"))
    }
}

fn file() -> Option<PathBuf> {
    app_dir().map(|d| d.join("settings.json"))
}

/// The stored JSON object, or `{}` when missing or unreadable.
pub fn load() -> String {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .filter(|s| s.trim_start().starts_with('{'))
        .unwrap_or_else(|| "{}".to_string())
}

/// Atomically replaces the stored JSON (write to a temp file, then rename).
pub fn save(json: &str) -> std::io::Result<()> {
    if !json.trim_start().starts_with('{') || json.len() > 256 * 1024 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "settings must be a JSON object under 256 KiB"));
    }
    let path = file().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no app data folder"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    write_private(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

/// Writes a file readable by this user only on Unix (the folder may sit in a shared home).
fn write_private(path: &std::path::Path, data: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(data.as_bytes())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)
    }
}
