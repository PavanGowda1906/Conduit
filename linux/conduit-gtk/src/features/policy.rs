//! Pure policy shared by the everyday features (no I/O, no GTK, no logging): the handoff URL
//! allowlist, safe file names and the jailed `~/Downloads/Conduit` destination planner (ports of
//! `Helpers/HandoffHelpers.swift`), phone path helpers for the Files section, human formats for
//! sizes and times, the alert list split, and the app icon cache naming
//! (`AppCatalogStore.swift`).
//!
//! Everything here is unit-tested and safe to call from any thread.

use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------------------------
// Handoff URLs
// ---------------------------------------------------------------------------------------------

/// Longest URL accepted in either direction.
pub const MAX_URL_LEN: usize = 2048;

/// Returns the trimmed URL only for `http`/`https` with a non-empty host, no whitespace or
/// control characters, and at most [`MAX_URL_LEN`] bytes. `file:`, `javascript:`, `intent:`,
/// `data:` and every custom scheme are rejected.
pub fn validated_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > MAX_URL_LEN {
        return None;
    }
    if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = t.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return None;
    }
    Some(t.to_owned())
}

/// The host of a URL already passed through [`validated_url`] (for "Link from phone" detail).
pub fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    host_port.split(':').next().unwrap_or("").to_owned()
}

// ---------------------------------------------------------------------------------------------
// File names and destinations
// ---------------------------------------------------------------------------------------------

/// Longest file name (bytes) a handoff writes.
pub const MAX_NAME_BYTES: usize = 180;
/// Most files in one phone share.
pub const MAX_SHARE_FILES: usize = 32;
/// Largest single file in a phone share or a send to the phone (4 GiB).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Largest text share shown or copied (64 KiB).
pub const MAX_SHARE_TEXT_BYTES: usize = 64 * 1024;
/// Largest screenshot copied to the clipboard (16 MiB, the core's read cap).
pub const MAX_SCREENSHOT_BYTES: u32 = 16 * 1024 * 1024;

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

/// Reduces a phone-supplied (or local) name to one safe path component: no directories, no
/// control characters, no leading dots, at most [`MAX_NAME_BYTES`] with the extension kept.
pub fn sanitize_name(raw: &str, fallback: &str) -> String {
    let unified = raw.replace('\\', "/");
    let last = unified.rsplit('/').find(|s| !s.is_empty()).unwrap_or("");
    let cleaned: String = last.chars().filter(|c| !c.is_control()).collect();
    let mut name = cleaned.trim().trim_start_matches('.').trim().to_owned();
    if name.is_empty() || name == ".." {
        return fallback.to_owned();
    }
    let (base, ext) = split_ext(&name);
    let suffix = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    let mut base = base.to_owned();
    while base.len() + suffix.len() > MAX_NAME_BYTES && !base.is_empty() {
        base.pop();
    }
    if base.is_empty() {
        return fallback.to_owned();
    }
    name = base + &suffix;
    name
}

/// Extensions that run code or installers when opened: such files are only shown in their
/// folder, never opened straight from a handoff alert (macOS F-58, plus Linux launchers).
const RISKY_EXTENSIONS: &[&str] = &[
    "app", "command", "sh", "zsh", "bash", "csh", "ksh", "tcsh", "fish", "tool", "pkg", "mpkg", "dmg", "iso",
    "img", "scpt", "applescript", "workflow", "jar", "class", "exe", "bat", "cmd", "com", "msi", "pif", "url",
    "webloc", "py", "pyc", "pl", "rb", "php", "lua", "tcl", "js", "jse", "vbs", "ps1", "apk", "so", "service",
    "html", "htm", "xhtml", "shtml", "svg", "xml", "desktop", "lnk", "scr", "hta", "wsf", "appimage", "run",
    "deb", "rpm", "flatpakref", "snap", "elf", "bin", "out",
];

pub fn is_risky_to_open(name: &str) -> bool {
    let (_, ext) = split_ext(name);
    let ext = ext.to_ascii_lowercase();
    RISKY_EXTENSIONS.contains(&ext.as_str())
}

/// A picture that was just taken on the phone: the folder says which kind it is, "Screenshots" or the camera's.
pub fn is_photo(vfs_path: &str) -> bool {
    !vfs_path.rsplit_once('/').map_or("", |(folder, _)| folder).to_ascii_lowercase().contains("screenshot")
}

pub fn new_picture(vfs_path: &str) -> &'static str {
    if is_photo(vfs_path) { "New photo" } else { "New screenshot" }
}

/// A phone screenshot's local name: sanitized and always ending in the image extension its MIME
/// type implies, so a hostile name can never save something that opens as code.
pub fn screenshot_name(raw: &str, mime: &str) -> String {
    let ext = if mime.eq_ignore_ascii_case("image/jpeg") { "jpg" } else { "png" };
    let safe = sanitize_name(raw, &format!("Screenshot.{ext}"));
    let (base, current) = split_ext(&safe);
    if ["png", "jpg", "jpeg", "heic", "heif", "webp", "avif"].contains(&current.to_ascii_lowercase().as_str()) {
        return safe;
    }
    let base = if base.is_empty() { "Screenshot" } else { base };
    format!("{base}.{ext}")
}

/// A not-yet-existing file directly below `root`, adding ` (2)`, ` (3)`, … instead of
/// overwriting. `None` when no free name is found or the name would leave `root`.
pub fn unique_destination(root: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let safe = sanitize_name(name, "Shared File");
    let (base, ext) = split_ext(&safe);
    for index in 1..=999u32 {
        let leaf = match (index, ext.is_empty()) {
            (1, _) => safe.clone(),
            (_, true) => format!("{base} ({index})"),
            (_, false) => format!("{base} ({index}).{ext}"),
        };
        if leaf.contains('/') || leaf == "." || leaf == ".." {
            return None;
        }
        let candidate = root.join(&leaf);
        if candidate.parent() != Some(root) {
            return None;
        }
        if !exists(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Whether `name` with that many bytes is in `root` already, under that name or a numbered one. `size_of`: `None`
/// for a file that isn't there.
pub fn is_there(root: &Path, name: &str, bytes: u64, size_of: impl Fn(&Path) -> Option<u64>) -> bool {
    let found = std::cell::Cell::new(false);
    let _ = unique_destination(root, name, |p| {
        let size = size_of(p);
        found.set(found.get() || size == Some(bytes));
        size.is_some()
    });
    found.get()
}

/// The phone folder files sent from this computer land in.
pub const PHONE_INBOX: &str = "/Download/Conduit";

/// `name-<tag>.ext` for a retry after a name conflict on the phone.
pub fn tagged_name(name: &str, tag: u32) -> String {
    let (base, ext) = split_ext(name);
    if ext.is_empty() {
        format!("{base}-{tag:x}")
    } else {
        format!("{base}-{tag:x}.{ext}")
    }
}

// ---------------------------------------------------------------------------------------------
// Phone shares
// ---------------------------------------------------------------------------------------------

/// What an incoming phone share is, flattened from the FFI type so the policy stays testable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncomingShare<'a> {
    Url(&'a str),
    Text(&'a str),
    Clipboard(&'a str),
    /// `(name, size)` per file.
    Files(Vec<(&'a str, u64)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareKind {
    Link { url: String },
    Text,
    Clipboard,
    Files { names: Vec<String>, can_open: bool },
}

/// How a share is presented. `title`/`detail` never contain more than a short preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharePresentation {
    pub kind: ShareKind,
    pub title: String,
    pub detail: String,
}

/// `None` for anything that must be dropped (non-http(s) URL, empty or huge text, bad file list).
pub fn present_share(share: &IncomingShare<'_>) -> Option<SharePresentation> {
    match share {
        IncomingShare::Url(raw) => {
            let url = validated_url(raw)?;
            let detail = url_host(&url);
            Some(SharePresentation { kind: ShareKind::Link { url }, title: "Link from phone".into(), detail })
        }
        IncomingShare::Text(text) => {
            if text.is_empty() || text.len() > MAX_SHARE_TEXT_BYTES {
                return None;
            }
            Some(SharePresentation { kind: ShareKind::Text, title: "Text from phone".into(), detail: preview(text, 90) })
        }
        IncomingShare::Clipboard(text) => {
            if text.is_empty() || text.len() > MAX_SHARE_TEXT_BYTES {
                return None;
            }
            let n = text.chars().count();
            Some(SharePresentation {
                kind: ShareKind::Clipboard,
                title: "Phone clipboard copied".into(),
                detail: format!("{n} character{}", if n == 1 { "" } else { "s" }),
            })
        }
        IncomingShare::Files(files) => {
            if files.is_empty() || files.len() > MAX_SHARE_FILES || files.iter().any(|(_, s)| *s > MAX_FILE_BYTES) {
                return None;
            }
            let names: Vec<String> = files
                .iter()
                .enumerate()
                .map(|(i, (n, _))| sanitize_name(n, &format!("Shared File {}", i + 1)))
                .collect();
            let total: u64 = files.iter().map(|(_, s)| *s).sum();
            let detail = if names.len() == 1 {
                format!("{} · {}", names[0], format_bytes(total))
            } else {
                format!("{} files · {}", names.len(), format_bytes(total))
            };
            let can_open = !names.iter().any(|n| is_risky_to_open(n));
            let title = if names.len() == 1 { "File from phone" } else { "Files from phone" };
            Some(SharePresentation { kind: ShareKind::Files { names, can_open }, title: title.into(), detail })
        }
    }
}

/// One line, at most `max` characters, newlines flattened.
pub fn preview(text: &str, max: usize) -> String {
    let flat: String = text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max).collect();
    out.push('…');
    out
}

// ---------------------------------------------------------------------------------------------
// Phone paths (virtual: `/` is the phone's shared storage root)
// ---------------------------------------------------------------------------------------------

/// The parent of a virtual path (`/` for top-level entries and for `/` itself).
pub fn parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(i) => trimmed[..i].to_owned(),
    }
}

/// `dir` + `/` + `name`.
pub fn join_path(dir: &str, name: &str) -> String {
    if dir == "/" || dir.is_empty() {
        format!("/{name}")
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}

/// `(label, path)` crumbs: `("Phone", "/")`, then one per component.
pub fn breadcrumbs(path: &str, root_label: &str) -> Vec<(String, String)> {
    let mut out = vec![(root_label.to_owned(), "/".to_owned())];
    let mut acc = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        acc.push('/');
        acc.push_str(part);
        out.push((part.to_owned(), acc.clone()));
    }
    out
}

/// A new file or folder name typed by the user: trimmed, one component, not `.`/`..`.
pub fn valid_new_name(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t == "." || t == ".." || t.contains('/') || t.contains('\0') || t.len() > 255 {
        return None;
    }
    Some(t.to_owned())
}

/// Roots that may never be deleted or renamed (the VFS refuses them too; CLAUDE.md rule 8).
pub fn is_protected_root(path: &str) -> bool {
    let p = path.trim_end_matches('/');
    matches!(p, "" | "/sdcard" | "/storage" | "/storage/emulated/0")
}

// ---------------------------------------------------------------------------------------------
// Formats
// ---------------------------------------------------------------------------------------------

/// `512 B`, `1.5 KB`, `2.3 MB`, `1.1 GB` (decimal units, like the macOS byte formatter).
pub fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1000.0;
    let mut unit = 0;
    while v >= 1000.0 && unit + 1 < UNITS.len() {
        v /= 1000.0;
        unit += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", UNITS[unit])
    } else {
        format!("{v:.0} {}", UNITS[unit])
    }
}

/// `now`, `5 min`, `3 h`, `2 d` relative to `now_ms` (future times read as `now`).
pub fn relative_time(then_ms: i64, now_ms: i64) -> String {
    let secs = (now_ms.saturating_sub(then_ms) / 1000).max(0);
    match secs {
        0..=59 => "now".to_owned(),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h", secs / 3600),
        _ => format!("{} d", secs / 86_400),
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Transfer speed for a progress line, `None` before there is a meaningful sample.
pub fn transfer_rate(done_bytes: u64, started_ms: i64, now_ms: i64) -> Option<String> {
    let elapsed = now_ms.saturating_sub(started_ms);
    if elapsed < 500 || done_bytes == 0 {
        return None;
    }
    let per_sec = done_bytes as f64 * 1000.0 / elapsed as f64;
    Some(format!("{}/s", format_bytes(per_sec as u64)))
}

// ---------------------------------------------------------------------------------------------
// Alerts list
// ---------------------------------------------------------------------------------------------

/// Splits notifications into alerting rows and quiet (ongoing or silent) rows, each newest first
/// with the key as a stable tie-break. `quiet` and `time`/`key` are read through the closures so
/// the split is testable without FFI values.
pub fn split_sections<T: Clone>(
    items: impl IntoIterator<Item = T>,
    is_quiet: impl Fn(&T) -> bool,
    time: impl Fn(&T) -> i64,
    key: impl Fn(&T) -> String,
) -> (Vec<T>, Vec<T>) {
    let (mut quiet, mut alerts): (Vec<T>, Vec<T>) = items.into_iter().partition(|i| is_quiet(i));
    let order = |a: &T, b: &T| time(b).cmp(&time(a)).then_with(|| key(a).cmp(&key(b)));
    alerts.sort_by(order);
    quiet.sort_by(order);
    (alerts, quiet)
}

// ---------------------------------------------------------------------------------------------
// App icon cache
// ---------------------------------------------------------------------------------------------

/// `[A-Za-z0-9._-]` only, at most 64 characters, never `.`/`..`/empty (falls back to `device`).
pub fn sanitized_device_name(raw: Option<&str>) -> String {
    let mapped: String = raw
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
        .take(64)
        .collect();
    let trimmed = mapped.trim_matches('.');
    if trimmed.is_empty() {
        "device".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// `<dir>/<package>.png`, only for a valid Android package name.
pub fn icon_path(dir: &Path, package: &str) -> Option<PathBuf> {
    if !conduit_scrcpy::names::is_valid_package(package) {
        return None;
    }
    let p = dir.join(format!("{package}.png"));
    (p.parent() == Some(dir)).then_some(p)
}

/// PNG signature and at most 128 KiB (the phone's own icon cap).
pub fn is_png_icon(bytes: &[u8]) -> bool {
    const MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.len() >= MAGIC.len() && bytes.len() <= 128 * 1024 && bytes[..8] == MAGIC
}

/// A cached icon is fresh when its mtime matches the app's last update within a second.
pub fn icon_is_fresh(mtime_ms: i64, last_update_ms: i64) -> bool {
    (mtime_ms - last_update_ms).abs() < 1000
}

/// Every word of the search is in the app's name or its package.
pub fn app_matches(label: &str, package: &str, query: &str) -> bool {
    search_matches(query, &[label, package])
}

/// `text` for a search: whatever the case, accents or character width.
fn search_fold(text: &str) -> String {
    let marks = |c: &char| matches!(u32::from(*c), 0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F);
    gtk::glib::normalize(text, gtk::glib::NormalizeMode::All).to_lowercase().chars().filter(|c| !marks(c)).collect()
}

/// Every word of `query` is in one of `fields` (the Mac's `SearchDebounce.matches`).
pub fn search_matches(query: &str, fields: &[&str]) -> bool {
    let query = search_fold(query);
    let mut words = query.split_whitespace().peekable();
    if words.peek().is_none() {
        return true;
    }
    let key = fields.iter().map(|f| search_fold(f)).collect::<Vec<_>>().join("\n");
    words.all(|w| key.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_allow_only_http_and_https_with_a_host() {
        assert_eq!(validated_url(" https://example.com/a?b=c "), Some("https://example.com/a?b=c".into()));
        assert!(validated_url("HTTP://Example.com").is_some());
        assert!(validated_url("http://user@host:8080/x").is_some());
        assert!(validated_url("http://[::1]:80/").is_some());
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "intent://x",
            "https://",
            "https:///path",
            "https://exa mple.com",
            "https://a.com/\u{7}",
            "ftp://host",
            "example.com",
        ] {
            assert_eq!(validated_url(bad), None, "{bad}");
        }
        assert_eq!(validated_url(&format!("https://a.com/{}", "x".repeat(MAX_URL_LEN))), None);
        assert_eq!(url_host("https://u@www.example.com:443/p"), "www.example.com");
    }

    #[test]
    fn names_are_one_safe_component() {
        assert_eq!(sanitize_name("../../etc/passwd", "F"), "passwd");
        assert_eq!(sanitize_name("a\\b\\c.txt", "F"), "c.txt");
        assert_eq!(sanitize_name("...hidden", "F"), "hidden");
        assert_eq!(sanitize_name("  ", "F"), "F");
        assert_eq!(sanitize_name("..", "F"), "F");
        assert_eq!(sanitize_name("a\u{0}b\nc.png", "F"), "abc.png");
        let long = format!("{}.jpg", "x".repeat(400));
        let s = sanitize_name(&long, "F");
        assert!(s.len() <= MAX_NAME_BYTES && s.ends_with(".jpg"));
    }

    #[test]
    fn screenshots_always_get_an_image_extension() {
        assert_eq!(new_picture("/Pictures/Screenshots/Screenshot_1.png"), "New screenshot");
        assert_eq!(new_picture("/DCIM/Camera/Screenshot_of_a_menu.jpg"), "New photo", "the folder decides, not the name");
        assert_eq!(screenshot_name("Screenshot_1.png", "image/png"), "Screenshot_1.png");
        assert_eq!(screenshot_name("IMG_1.HEIC", "image/png"), "IMG_1.HEIC", "a photo keeps its kind");
        assert_eq!(screenshot_name("evil.sh", "image/png"), "evil.png");
        assert_eq!(screenshot_name("x.desktop", "image/jpeg"), "x.jpg");
        assert_eq!(screenshot_name("", "image/jpeg"), "Screenshot.jpg");
    }

    #[test]
    fn risky_extensions_are_flagged() {
        assert!(is_risky_to_open("setup.sh"));
        assert!(is_risky_to_open("x.DESKTOP"));
        assert!(is_risky_to_open("tool.AppImage"));
        assert!(!is_risky_to_open("photo.jpg"));
        assert!(!is_risky_to_open("README"));
    }

    #[test]
    fn destinations_never_overwrite_or_escape() {
        let root = Path::new("/home/u/Downloads/Conduit");
        let taken = |p: &Path| p.ends_with("a.txt") || p.ends_with("a (2).txt");
        assert_eq!(unique_destination(root, "a.txt", taken), Some(root.join("a (3).txt")));
        assert_eq!(unique_destination(root, "../x", |_| false), Some(root.join("x")));
        assert_eq!(unique_destination(root, "noext", |p: &Path| p.ends_with("noext")), Some(root.join("noext (2)")));
        assert_eq!(unique_destination(root, "a", |_| true), None);
        let sizes = |p: &Path| match p.file_name()?.to_str()? {
            "a.jpg" => Some(5),
            "a (2).jpg" => Some(70),
            _ => None,
        };
        assert!(is_there(root, "a.jpg", 5, sizes) && is_there(root, "a.jpg", 70, sizes));
        assert!(!is_there(root, "a.jpg", 71, sizes) && !is_there(root, "b.jpg", 5, sizes));
        assert_eq!(tagged_name("a.txt", 0xab), "a-ab.txt");
        assert_eq!(tagged_name("a", 1), "a-1");
    }

    #[test]
    fn shares_are_filtered_and_described() {
        let p = present_share(&IncomingShare::Url("https://news.example.org/x")).expect("link");
        assert_eq!(p.detail, "news.example.org");
        assert!(present_share(&IncomingShare::Url("javascript:1")).is_none());
        assert!(present_share(&IncomingShare::Text("")).is_none());
        let t = present_share(&IncomingShare::Text("line1\nline2")).expect("text");
        assert_eq!(t.detail, "line1 line2");
        let c = present_share(&IncomingShare::Clipboard("abc")).expect("clip");
        assert_eq!(c.detail, "3 characters");
        let f = present_share(&IncomingShare::Files(vec![("a.jpg", 1500), ("run.sh", 10)])).expect("files");
        assert_eq!(f.detail, "2 files · 1.5 KB");
        assert_eq!(f.kind, ShareKind::Files { names: vec!["a.jpg".into(), "run.sh".into()], can_open: false });
        assert!(present_share(&IncomingShare::Files(vec![])).is_none());
        assert!(present_share(&IncomingShare::Files(vec![("big", MAX_FILE_BYTES + 1)])).is_none());
    }

    #[test]
    fn phone_paths() {
        assert_eq!(parent_path("/DCIM/Camera"), "/DCIM");
        assert_eq!(parent_path("/DCIM"), "/");
        assert_eq!(parent_path("/"), "/");
        assert_eq!(join_path("/", "a"), "/a");
        assert_eq!(join_path("/a/", "b"), "/a/b");
        let crumbs = breadcrumbs("/DCIM/Camera", "Phone");
        assert_eq!(crumbs.len(), 3);
        assert_eq!(crumbs[2], ("Camera".to_owned(), "/DCIM/Camera".to_owned()));
        assert_eq!(valid_new_name(" New "), Some("New".into()));
        assert_eq!(valid_new_name("a/b"), None);
        assert_eq!(valid_new_name(".."), None);
        assert!(is_protected_root("/"));
        assert!(is_protected_root("/storage/emulated/0/"));
        assert!(!is_protected_root("/DCIM"));
    }

    #[test]
    fn formats() {
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1500), "1.5 KB");
        assert_eq!(format_bytes(25_000_000), "25 MB");
        assert_eq!(format_bytes(128_000_000_000), "128 GB");
        assert_eq!(relative_time(0, 30_000), "now");
        assert_eq!(relative_time(0, 5 * 60_000), "5 min");
        assert_eq!(relative_time(0, 3 * 3_600_000), "3 h");
        assert_eq!(relative_time(0, 50 * 3_600_000), "2 d");
        assert_eq!(relative_time(10_000, 0), "now");
        assert_eq!(transfer_rate(0, 0, 10_000), None);
        assert_eq!(transfer_rate(2_000_000, 0, 1000), Some("2.0 MB/s".into()));
        assert_eq!(preview("abcdef", 3), "abc…");
    }

    #[test]
    fn sections_split_and_sort_newest_first() {
        let items = vec![("a", 1, false), ("b", 3, true), ("c", 2, false), ("d", 2, false)];
        let (alerts, quiet) = split_sections(items, |i| i.2, |i| i.1, |i| i.0.to_owned());
        let keys: Vec<&str> = alerts.iter().map(|i| i.0).collect();
        assert_eq!(keys, vec!["c", "d", "a"]);
        assert_eq!(quiet.len(), 1);
    }

    #[test]
    fn icon_cache_naming() {
        assert_eq!(sanitized_device_name(Some("vivo V2437")), "vivo_V2437");
        assert_eq!(sanitized_device_name(Some("..")), "device");
        assert_eq!(sanitized_device_name(None), "device");
        assert_eq!(sanitized_device_name(Some("../x")), "_x");
        let dir = Path::new("/c/AppIcons/dev");
        assert_eq!(icon_path(dir, "com.example.app"), Some(dir.join("com.example.app.png")));
        assert_eq!(icon_path(dir, "../evil"), None);
        assert_eq!(icon_path(dir, "a/b"), None);
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert!(is_png_icon(&png));
        png[1] = b'X';
        assert!(!is_png_icon(&png));
        assert!(icon_is_fresh(1_000_400, 1_000_000));
        assert!(!icon_is_fresh(1_002_000, 1_000_000));
        assert!(app_matches("Camera", "com.vivo.camera", "CAM"));
        assert!(app_matches("Camera", "com.vivo.camera", "vivo"));
        assert!(!app_matches("Camera", "com.vivo.camera", "chat"));
    }

    #[test]
    fn a_search_finds_words_in_any_order_whatever_the_accents() {
        let fields = ["Café Müller", "com.example.cafe"];
        for q in ["", "  ", "cafe", "CAFÉ", "muller cafe", "müller  example", "ｃａｆｅ"] {
            assert!(search_matches(q, &fields), "{q}");
        }
        for q in ["cafe tea", "mullercafe", "example.cafe.x"] {
            assert!(!search_matches(q, &fields), "{q}");
        }
        assert!(!search_matches("müller\ncom", &["Müller"]), "both words have to be there");
        assert!(search_matches("हिन्दी", &["हिन्दी समाचार"]), "letters of other scripts stay whole");
    }
}
