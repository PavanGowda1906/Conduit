//! Linux desktop integration that isn't X11: the desktop wallpaper (KDE Plasma, GNOME and
//! relatives), Wi-Fi default gateways from `/proc`, the host name, and clipboard password-manager
//! hints. Plain file reads and argument-array commands; nothing here logs content.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

/// MIME type password managers (KeePassXC, KDE, 1Password, ...) and Conduit itself add to secret
/// clipboard items; clipboard managers keep such items out of their history.
pub const SECRET_HINT_MIME: &str = "x-kde-passwordManagerHint";

/// The short host name (`/proc/sys/kernel/hostname`, first label).
pub fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().split('.').next().unwrap_or_default().to_string())
        .unwrap_or_default()
}

// --- Wi-Fi gateways --------------------------------------------------------------------------

/// Default IPv4 gateways from `/proc/net/route` text, for interfaces where `is_wifi(iface)`.
/// Columns: Iface Destination Gateway Flags ... (hex, little-endian addresses).
pub fn gateways_from_proc_route(text: &str, is_wifi: impl Fn(&str) -> bool) -> Vec<Ipv4Addr> {
    const RTF_UP: u32 = 0x1;
    const RTF_GATEWAY: u32 = 0x2;
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let [iface, dest, gw, flags, ..] = cols.as_slice() else { continue };
        let (Ok(dest), Ok(gw), Ok(flags)) =
            (u32::from_str_radix(dest, 16), u32::from_str_radix(gw, 16), u32::from_str_radix(flags, 16))
        else {
            continue;
        };
        if dest != 0 || flags & (RTF_UP | RTF_GATEWAY) != (RTF_UP | RTF_GATEWAY) || !is_wifi(iface) {
            continue;
        }
        out.push(Ipv4Addr::from(gw.swap_bytes()));
    }
    out
}

/// A wireless interface has `wireless/` or `phy80211` in sysfs.
pub fn is_wifi_interface(iface: &str) -> bool {
    if iface.is_empty() || iface.contains('/') || iface.starts_with('.') {
        return false;
    }
    let base = Path::new("/sys/class/net").join(iface);
    base.join("wireless").exists() || base.join("phy80211").exists()
}

pub fn wifi_gateways_v4() -> Option<Vec<Ipv4Addr>> {
    let text = std::fs::read_to_string("/proc/net/route").ok()?;
    Some(gateways_from_proc_route(&text, is_wifi_interface))
}

// --- Wallpaper -------------------------------------------------------------------------------

/// `file:///a%20b` -> `/a b`; plain absolute paths pass through. None for other schemes.
pub fn path_from_uri(raw: &str) -> Option<PathBuf> {
    let s = raw.trim().trim_matches(|c| c == '\'' || c == '"');
    let path = if let Some(rest) = s.strip_prefix("file://") {
        let mut bytes = Vec::with_capacity(rest.len());
        let b = rest.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' && i + 2 < b.len() {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                if let Some(v) = hex {
                    bytes.push(v);
                    i += 3;
                    continue;
                }
            }
            bytes.push(b[i]);
            i += 1;
        }
        String::from_utf8(bytes).ok()?
    } else if s.starts_with('/') {
        s.to_string()
    } else {
        return None;
    };
    Some(PathBuf::from(path))
}

/// The `Image=` of the first desktop containment's `org.kde.image` wallpaper in
/// `plasma-org.kde.plasma.desktop-appletsrc`.
pub fn kde_wallpaper_from_appletsrc(text: &str) -> Option<String> {
    let mut in_image_group = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_image_group = line.ends_with("[Wallpaper][org.kde.image][General]");
            continue;
        }
        if in_image_group {
            if let Some(v) = line.strip_prefix("Image=") {
                if !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// A Plasma wallpaper package (`.../contents/images/<W>x<H>.<ext>`): the landscape image closest
/// to 2560x1440 (enough for colour extraction, cheap to decode), preferring `images_dark` when
/// `dark`. A plain file is returned as is.
pub fn resolve_wallpaper_package(path: &Path, dark: bool) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    let dirs: &[&str] = if dark { &["contents/images_dark", "contents/images"] } else { &["contents/images"] };
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(path.join(d)) else { continue };
        let best = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .min_by_key(|p| package_image_rank(p));
        if best.is_some() {
            return best;
        }
    }
    None
}

/// `(W, H)` from a `<W>x<H>.<ext>` file name.
pub fn package_image_size(p: &Path) -> Option<(u64, u64)> {
    let (w, h) = p.file_stem()?.to_str()?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Lower is better: landscape images first, then by distance from 2560x1440 pixels; unnamed sizes last.
pub fn package_image_rank(p: &Path) -> (u8, u64) {
    const TARGET: u64 = 2560 * 1440;
    match package_image_size(p) {
        Some((w, h)) => (u8::from(w < h), (w * h).abs_diff(TARGET)),
        None => (2, 0),
    }
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

fn desktop_is(name: &str) -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case(name)))
}

fn gsettings(schema: &str, key: &str) -> Option<String> {
    let out = std::process::Command::new("gsettings").args(["get", schema, key]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `key` in `[group]` of a KDE / desktop-entry style INI text.
pub fn ini_value(text: &str, group: &str, key: &str) -> Option<String> {
    let header = format!("[{group}]");
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == header;
        } else if inside {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// `$XDG_DATA_HOME` (default `~/.local/share`) then `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`).
fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(d) => dirs.push(PathBuf::from(d)),
        None => {
            if let Some(h) = std::env::var_os("HOME") {
                dirs.push(PathBuf::from(h).join(".local/share"));
            }
        }
    }
    let sys = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(sys.split(':').filter(|d| d.starts_with('/')).map(PathBuf::from));
    dirs
}

/// A plain name such as `Next` or `org.kde.breeze.desktop` (no path tricks).
fn is_package_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The global theme's default wallpaper: `LookAndFeelPackage` -> its `contents/defaults`
/// `[Wallpaper] Image=` -> the `wallpapers/<name>` package. Used when Plasma stores no `Image=`.
fn kde_default_wallpaper(look_and_feel: &str) -> Option<PathBuf> {
    let dirs = data_dirs();
    let defaults = dirs.iter().find_map(|d| {
        std::fs::read_to_string(d.join("plasma/look-and-feel").join(look_and_feel).join("contents/defaults")).ok()
    })?;
    let name = ini_value(&defaults, "Wallpaper", "Image")?;
    if !is_package_name(&name) {
        return path_from_uri(&name);
    }
    dirs.iter().map(|d| d.join("wallpapers").join(&name)).find(|p| p.exists())
}

fn kde_wallpaper() -> Option<PathBuf> {
    let config = config_home()?;
    let globals = std::fs::read_to_string(config.join("kdeglobals"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/xdg/kdeglobals").ok())
        .unwrap_or_default();
    let look = ini_value(&globals, "KDE", "LookAndFeelPackage").filter(|l| is_package_name(l));
    let dark = look.as_deref().is_some_and(|l| l.to_ascii_lowercase().contains("dark"));
    let applets = std::fs::read_to_string(config.join("plasma-org.kde.plasma.desktop-appletsrc")).unwrap_or_default();
    let path = match kde_wallpaper_from_appletsrc(&applets) {
        Some(image) => path_from_uri(&image)?,
        None => kde_default_wallpaper(look.as_deref().unwrap_or("org.kde.breeze.desktop"))?,
    };
    resolve_wallpaper_package(&path, dark)
}

fn gnome_wallpaper() -> Option<PathBuf> {
    let dark = gsettings("org.gnome.desktop.interface", "color-scheme").is_some_and(|v| v.contains("prefer-dark"));
    let key = if dark { "picture-uri-dark" } else { "picture-uri" };
    let uri = gsettings("org.gnome.desktop.background", key)
        .filter(|v| v.len() > 2)
        .or_else(|| gsettings("org.gnome.desktop.background", "picture-uri"))?;
    let path = path_from_uri(&uri)?;
    path.is_file().then_some(path)
}

/// The current desktop picture; None for a solid colour, a slideshow folder or an unknown desktop.
pub fn wallpaper_path() -> Option<String> {
    let found = if desktop_is("KDE") {
        kde_wallpaper()
    } else if ["GNOME", "Unity", "Budgie", "Pantheon", "X-Cinnamon"].iter().any(|d| desktop_is(d)) {
        gnome_wallpaper()
    } else {
        kde_wallpaper().or_else(gnome_wallpaper)
    };
    found.map(|p| p.to_string_lossy().into_owned())
}

// --- Clipboard hints -------------------------------------------------------------------------

/// The MIME types (Wayland) or TARGETS (X11) the clipboard offers, without reading its contents.
pub fn clipboard_formats() -> Option<Vec<String>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        use wl_clipboard_rs::paste::{get_mime_types, ClipboardType, Seat};
        if let Ok(types) = get_mime_types(ClipboardType::Regular, Seat::Unspecified) {
            return Some(types.into_iter().collect());
        }
    }
    crate::linux_x11::clipboard_targets()
}

/// Whether a password manager marked the current clipboard item secret.
pub fn clipboard_is_secret() -> bool {
    clipboard_formats().is_some_and(|f| f.iter().any(|m| m == SECRET_HINT_MIME))
}

// --- Clipboard change counter ----------------------------------------------------------------

/// A counter that a background thread bumps whenever the clipboard changes (polled every 400 ms
/// off the UI thread: Wayland has no change notification for ordinary clients). The thread starts
/// on first use; the clipboard is read in memory only and reduced to a hash at once.
pub fn clipboard_change_counter() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("conduit-clipwatch".into()).spawn(|| {
            let mut last = None;
            loop {
                let now = clipboard_fingerprint();
                if last.is_some() && now != last {
                    COUNTER.fetch_add(1, Ordering::Relaxed);
                }
                last = now;
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        });
    });
    COUNTER.load(Ordering::Relaxed)
}

fn clipboard_fingerprint() -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut formats = clipboard_formats().unwrap_or_default();
    formats.sort();
    formats.hash(&mut h);
    crate::clipboard::get_text().ok().flatten().hash(&mut h);
    Some(h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wifi_default_gateways() {
        let route = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
            wlp1s0\t00000000\t012BA8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
            wlp1s0\t002BA8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n\
            enp2s0\t00000000\t0100A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
            wlp1s0\t00000000\t0101A8C0\t0001\t0\t0\t600\t00000000\t0\t0\t0\n";
        let gws = gateways_from_proc_route(route, |i| i.starts_with("wl"));
        assert_eq!(gws, vec![Ipv4Addr::new(192, 168, 43, 1)]);
        assert!(gateways_from_proc_route("", |_| true).is_empty());
        assert!(gateways_from_proc_route("header\ngarbage line\n", |_| true).is_empty());
    }

    #[test]
    fn rejects_odd_interface_names() {
        assert!(!is_wifi_interface(""));
        assert!(!is_wifi_interface("../etc"));
        assert!(!is_wifi_interface(".."));
    }

    #[test]
    fn decodes_file_uris() {
        assert_eq!(path_from_uri("'file:///home/me/Pictures/My%20Wall.jpg'"), Some(PathBuf::from("/home/me/Pictures/My Wall.jpg")));
        assert_eq!(path_from_uri("file:///usr/share/wallpapers/Next/"), Some(PathBuf::from("/usr/share/wallpapers/Next/")));
        assert_eq!(path_from_uri("/plain/path.png"), Some(PathBuf::from("/plain/path.png")));
        assert_eq!(path_from_uri("https://example.com/a.png"), None);
        assert_eq!(path_from_uri("file:///bad%2"), Some(PathBuf::from("/bad%2")));
    }

    #[test]
    fn finds_the_plasma_wallpaper() {
        let rc = "[Containments][1][General]\nfoo=bar\n\n[Containments][1][Wallpaper][org.kde.image][General]\n\
            Image=file:///usr/share/wallpapers/Next/\nSlidePaths=/usr/share/wallpapers/\n";
        assert_eq!(kde_wallpaper_from_appletsrc(rc).as_deref(), Some("file:///usr/share/wallpapers/Next/"));
        assert_eq!(kde_wallpaper_from_appletsrc("[Containments][1][General]\nImage=nope\n"), None);
    }

    #[test]
    fn reads_ini_values() {
        let text = "[General]\nColorScheme=BreezeDark\n[KDE]\nLookAndFeelPackage=org.kde.breezedark.desktop\nSingleClick=false\n";
        assert_eq!(ini_value(text, "KDE", "LookAndFeelPackage").as_deref(), Some("org.kde.breezedark.desktop"));
        assert_eq!(ini_value(text, "General", "LookAndFeelPackage"), None);
        assert_eq!(ini_value("[Wallpaper]\nImage=Next\n", "Wallpaper", "Image").as_deref(), Some("Next"));
        assert!(is_package_name("org.kde.breeze.desktop"));
        assert!(!is_package_name("../etc"));
        assert!(!is_package_name("a/b"));
    }

    #[test]
    fn ranks_package_images() {
        assert_eq!(package_image_size(Path::new("/x/1920x1080.png")), Some((1920, 1080)));
        assert_eq!(package_image_size(Path::new("/x/screenshot.png")), None);
        let names = ["1440x2960.png", "5120x2880.png", "7680x2160.png", "2560x1600.png", "notes.png"];
        let best = names.iter().map(|n| PathBuf::from(format!("/x/{n}"))).min_by_key(|p| package_image_rank(p));
        assert_eq!(best, Some(PathBuf::from("/x/2560x1600.png")));
        // Portrait only when nothing else exists.
        assert!(package_image_rank(Path::new("/x/1440x2960.png")) > package_image_rank(Path::new("/x/7680x2160.png")));
    }

    #[test]
    fn resolves_a_wallpaper_package_on_disk() {
        let dir = std::env::temp_dir().join(format!("conduit-wall-{}", std::process::id()));
        let images = dir.join("contents/images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("1280x800.png"), b"x").unwrap();
        std::fs::write(images.join("3840x2160.png"), b"x").unwrap();
        // 1280x800 is nearer 2560x1440 in pixels than 3840x2160.
        assert_eq!(resolve_wallpaper_package(&dir, false), Some(images.join("1280x800.png")));
        // No dark variant: falls back to the light images.
        assert_eq!(resolve_wallpaper_package(&dir, true), Some(images.join("1280x800.png")));
        let dark = dir.join("contents/images_dark");
        std::fs::create_dir_all(&dark).unwrap();
        std::fs::write(dark.join("2560x1440.png"), b"x").unwrap();
        assert_eq!(resolve_wallpaper_package(&dir, true), Some(dark.join("2560x1440.png")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
