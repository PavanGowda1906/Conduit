//! A small local log that cannot hold phone content.
//!
//! Every name and state is a `&'static str` from the source code and every other value is a
//! number, so there is no way to pass notification text, clipboard text, file names, serials or
//! keys. Kept under `<app data>\logs`: three files of at most 1 MiB. Never uploaded.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const MAX_FILE_BYTES: u64 = 1024 * 1024;
const FILES: [&str; 3] = ["conduit.log", "conduit.1.log", "conduit.2.log"];

/// One safe value of a log line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    Count(&'static str, u64),
    Millis(&'static str, Duration),
    Code(&'static str, i64),
    Flag(&'static str, bool),
    /// A state name written in the source code, e.g. `("route", "usb")`.
    State(&'static str, &'static str),
}

pub struct DiagLog {
    dir: PathBuf,
    max_bytes: u64,
    lock: Mutex<()>,
}

/// Only what a name in the source code looks like; anything else is dropped.
fn token(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).take(48).collect()
}

/// `2026-12-31T08:09:10.123Z` from milliseconds since 1970.
fn utc(ms: u64) -> String {
    let (days, day_ms) = (ms / 86_400_000, ms % 86_400_000);
    // Howard Hinnant's civil_from_days, for dates after 1970.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let s = day_ms / 1000;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", s / 3600, s / 60 % 60, s % 60, day_ms % 1000)
}

fn line(ms: u64, event: &'static str, fields: &[Field]) -> String {
    let mut out = format!("{} {}", utc(ms), token(event));
    for f in fields {
        let (key, value) = match *f {
            Field::Count(k, v) => (k, v.to_string()),
            Field::Millis(k, d) => (k, format!("{}ms", d.as_millis())),
            Field::Code(k, v) => (k, v.to_string()),
            Field::Flag(k, v) => (k, v.to_string()),
            Field::State(k, v) => (k, token(v)),
        };
        out.push_str(&format!(" {}={value}", token(key)));
    }
    out.push('\n');
    out
}

impl DiagLog {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, max_bytes: MAX_FILE_BYTES, lock: Mutex::new(()) }
    }

    /// Writes one line. Failures are ignored: a full disk must never stop the app.
    pub fn event(&self, event: &'static str, fields: &[Field]) {
        let ms = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_millis() as u64).unwrap_or_default();
        let _ = self.append(&line(ms, event, fields));
    }

    fn append(&self, text: &str) -> std::io::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::fs::create_dir_all(&self.dir)?;
        let current = self.dir.join(FILES[0]);
        let size = std::fs::metadata(&current).map(|m| m.len()).unwrap_or(0);
        if size > 0 && size + text.len() as u64 > self.max_bytes {
            for i in (1..FILES.len()).rev() {
                let from = self.dir.join(FILES[i - 1]);
                if from.exists() {
                    std::fs::rename(from, self.dir.join(FILES[i]))?;
                }
            }
        }
        std::fs::OpenOptions::new().create(true).append(true).open(current)?.write_all(text.as_bytes())
    }
}

/// Logs to the app's own folder.
pub fn event(event: &'static str, fields: &[Field]) {
    static LOG: std::sync::OnceLock<Option<DiagLog>> = std::sync::OnceLock::new();
    if let Some(log) = LOG.get_or_init(|| crate::prefs::app_dir().map(|d| DiagLog::new(d.join("logs")))) {
        log.event(event, fields);
    }
}

/// The last part of a path, for messages on screen: no user name, no folder names.
pub fn redact_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn formats_lines() {
        assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(utc(1_798_704_550_123), "2026-12-31T08:09:10.123Z");
        let fields = [
            Field::Count("phones", 2),
            Field::Millis("took", Duration::from_millis(15)),
            Field::State("route", "usb"),
            Field::Code("exit", -1),
            Field::Flag("ok", true),
        ];
        assert_eq!(line(0, "adb.list", &fields), "1970-01-01T00:00:00.000Z adb.list phones=2 took=15ms route=usb exit=-1 ok=true\n");
        assert_eq!(line(0, "a b\nc", &[]), "1970-01-01T00:00:00.000Z abc\n");
    }

    #[test]
    fn rotates_and_keeps_three_files() {
        let d = TestDir::new("diag");
        let mut log = DiagLog::new(d.path().join("logs"));
        log.max_bytes = 100;
        for n in 0..40 {
            log.event("test.event", &[Field::Count("n", n)]);
        }
        let mut names: Vec<String> = std::fs::read_dir(d.path().join("logs"))
            .expect("list")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["conduit.1.log", "conduit.2.log", "conduit.log"]);
        for n in names {
            assert!(std::fs::metadata(d.path().join("logs").join(n)).expect("size").len() <= 100);
        }
        let newest = std::fs::read_to_string(d.path().join("logs/conduit.log")).expect("read");
        assert!(newest.ends_with("n=39\n"));
    }

    #[test]
    fn paths_lose_their_folders() {
        assert_eq!(redact_path(Path::new(r"C:\Users\someone\Downloads\a.apk")), "a.apk");
        assert_eq!(redact_path(Path::new("/home/someone/b/")), "b");
    }
}
