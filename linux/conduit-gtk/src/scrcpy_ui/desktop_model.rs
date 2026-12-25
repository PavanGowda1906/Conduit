//! Pure model of the PC Mode desktop shell (no GTK): saved desktop preferences (pinned apps,
//! recently opened apps, wallpaper, keyboard capture), the taskbar's app items (pinned apps
//! merged with the open windows), launcher categories and small formatting helpers.
//!
//! Preferences live in `Settings::extra["pc_mode_desktop"]` as a small JSON object of package
//! names and option keys (no content). Every reader is lenient: junk reads as the default.

use conduit_ffi::AppInfo;
use conduit_scrcpy::names::is_valid_package;
use conduit_scrcpy::shell::COMPANION_PACKAGE;
use conduit_scrcpy::tasks::PhoneTask;
use serde_json::{json, Map, Value};

/// `Settings::extra` key.
pub const KEY_DESKTOP: &str = "pc_mode_desktop";
/// Most pinned apps kept.
pub const MAX_PINNED: usize = 16;
/// Recently opened apps kept (the launcher shows the first row of them).
pub const MAX_RECENTS: usize = 12;

/// PC Mode's desktop picture, which Conduit's app on the phone draws. The Mac app offers the same ones
/// (`Helpers/PcModeDesktop.swift`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Wallpaper {
    /// Dark waves with a clock: what the phone shows until it is told otherwise.
    #[default]
    Clock,
    Blue,
    Tide,
    Graphite,
    Meadow,
    Ember,
}

impl Wallpaper {
    pub const ALL: [Wallpaper; 6] =
        [Wallpaper::Clock, Wallpaper::Blue, Wallpaper::Tide, Wallpaper::Graphite, Wallpaper::Meadow, Wallpaper::Ember];

    pub fn key(self) -> &'static str {
        match self {
            Wallpaper::Clock => "clock",
            Wallpaper::Blue => "blue",
            Wallpaper::Tide => "tide",
            Wallpaper::Graphite => "graphite",
            Wallpaper::Meadow => "meadow",
            Wallpaper::Ember => "ember",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Wallpaper::Clock => "Dark with clock",
            Wallpaper::Blue => "Blue",
            Wallpaper::Tide => "Tide",
            Wallpaper::Graphite => "Graphite",
            Wallpaper::Meadow => "Meadow",
            Wallpaper::Ember => "Ember",
        }
    }

    /// Sky at the top left and bottom right, the back wave, the front wave, the light on the back wave.
    /// `None`: the phone's own.
    pub fn colors(self) -> Option<[u32; 5]> {
        Some(match self {
            Wallpaper::Clock => return None,
            Wallpaper::Blue => [0x0E2238, 0x2C6C9E, 0x154A78, 0x081626, 0xE9B98F],
            Wallpaper::Tide => [0x08262A, 0x2A7D7C, 0x135154, 0x051719, 0xBFE0CF],
            Wallpaper::Graphite => [0x17171A, 0x505157, 0x2F3035, 0x0D0D0F, 0xA9A9AF],
            Wallpaper::Meadow => [0x12261A, 0x3F7F56, 0x1F5637, 0x0A1710, 0xE3D9A0],
            Wallpaper::Ember => [0x2B1420, 0x9A4A46, 0x5E2536, 0x160A11, 0xF0B98A],
        })
    }

    pub fn from_key(k: &str) -> Option<Wallpaper> {
        Wallpaper::ALL.into_iter().find(|w| w.key() == k)
    }

}

/// An app on the desktop, and the cell the user put it in (column, row). Without one it takes the
/// next free cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopIcon {
    pub package: String,
    pub cell: Option<(u16, u16)>,
}

impl DesktopIcon {
    pub fn new(package: &str) -> DesktopIcon {
        DesktopIcon { package: package.to_owned(), cell: None }
    }
}

/// Most desktop icons kept.
pub const MAX_ICONS: usize = 60;

fn read_icons(v: Option<&Value>) -> Option<Vec<DesktopIcon>> {
    let mut out: Vec<DesktopIcon> = Vec::new();
    for o in v?.as_array()? {
        let Some(package) = o.get("app").and_then(Value::as_str).filter(|p| is_valid_package(p)) else { continue };
        let at = |k: &str| o.get(k).and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok());
        if out.len() < MAX_ICONS && !out.iter().any(|i| i.package == package) {
            out.push(DesktopIcon { package: package.to_owned(), cell: at("col").zip(at("row")) });
        }
    }
    Some(out)
}

fn write_icons(icons: &[DesktopIcon]) -> Value {
    let one = |i: &DesktopIcon| match i.cell {
        Some((col, row)) => json!({ "app": i.package, "col": col, "row": row }),
        None => json!({ "app": i.package }),
    };
    Value::Array(icons.iter().map(one).collect())
}

/// What the user chose for the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopPrefs {
    pub pinned: Vec<String>,
    pub recents: Vec<String>,
    pub wallpaper: Wallpaper,
    /// While PC Mode has focus, Alt+Tab, Super and friends go to PC Mode.
    pub capture_keys: bool,
    /// Re-tile when a window opens, closes or is minimized while a layout is active.
    pub auto_tile: bool,
    /// The line that says how to leave was closed.
    pub hint_seen: bool,
    /// `None` until the user changed the icons: then a few common apps are there.
    pub icons: Option<Vec<DesktopIcon>>,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        DesktopPrefs { pinned: Vec::new(), recents: Vec::new(), wallpaper: Wallpaper::default(), capture_keys: true, auto_tile: true, hint_seen: false, icons: None }
    }
}

fn packages(v: Option<&Value>, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if is_valid_package(p) && !out.iter().any(|q| q == p) && out.len() < max {
            out.push(p.to_owned());
        }
    }
    out
}

impl DesktopPrefs {
    pub fn read(extra: &Map<String, Value>) -> DesktopPrefs {
        let Some(o) = extra.get(KEY_DESKTOP).and_then(Value::as_object) else { return DesktopPrefs::default() };
        DesktopPrefs {
            pinned: packages(o.get("pinned"), MAX_PINNED),
            recents: packages(o.get("recents"), MAX_RECENTS),
            wallpaper: o.get("wallpaper").and_then(Value::as_str).and_then(Wallpaper::from_key).unwrap_or_default(),
            capture_keys: o.get("captureKeys").and_then(Value::as_bool).unwrap_or(true),
            auto_tile: o.get("autoTile").and_then(Value::as_bool).unwrap_or(true),
            hint_seen: o.get("hintSeen").and_then(Value::as_bool).unwrap_or(false),
            icons: read_icons(o.get("icons")),
        }
    }

    pub fn write(&self, extra: &mut Map<String, Value>) {
        let mut o = json!({
            "pinned": self.pinned,
            "recents": self.recents,
            "wallpaper": self.wallpaper.key(),
            "captureKeys": self.capture_keys,
            "autoTile": self.auto_tile,
            "hintSeen": self.hint_seen,
        });
        if let Some(icons) = &self.icons {
            o["icons"] = write_icons(icons);
        }
        extra.insert(KEY_DESKTOP.into(), o);
    }

    pub fn is_pinned(&self, package: &str) -> bool {
        self.pinned.iter().any(|p| p == package)
    }

    /// Pins or unpins `package`; `false` when nothing changed (invalid name or full).
    pub fn toggle_pin(&mut self, package: &str) -> bool {
        if let Some(i) = self.pinned.iter().position(|p| p == package) {
            self.pinned.remove(i);
            return true;
        }
        if !is_valid_package(package) || self.pinned.len() >= MAX_PINNED {
            return false;
        }
        self.pinned.push(package.to_owned());
        true
    }

    /// `package` was opened: first in the recents, at most [`MAX_RECENTS`].
    pub fn opened(&mut self, package: &str) {
        if !is_valid_package(package) {
            return;
        }
        self.recents.retain(|p| p != package);
        self.recents.insert(0, package.to_owned());
        self.recents.truncate(MAX_RECENTS);
    }
}

/// One app button on the taskbar: a pinned app, an app with open windows, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockItem {
    pub package: String,
    pub pinned: bool,
    /// Its windows, top first (`task_id`s).
    pub windows: Vec<u32>,
    /// One of its windows is the top visible window on the display.
    pub focused: bool,
    /// It has windows and every one is minimized.
    pub minimized: bool,
}

impl DockItem {
    pub fn running(&self) -> bool {
        !self.windows.is_empty()
    }
}

/// Pinned apps first (in pin order), then other apps with windows in the order they first
/// appear in `windows` (top first). `windows` is the display's window list, top first.
pub fn dock_items(pinned: &[String], windows: &[PhoneTask]) -> Vec<DockItem> {
    let top = windows.iter().find(|w| w.is_visible).map(|w| w.task_id);
    let mut items: Vec<DockItem> = pinned
        .iter()
        .map(|p| DockItem { package: p.clone(), pinned: true, windows: Vec::new(), focused: false, minimized: false })
        .collect();
    let mut running: Vec<DockItem> = Vec::new();
    for w in windows {
        let pkg = w.package();
        if pkg.is_empty() {
            continue;
        }
        let slot = match items.iter_mut().find(|i| i.package == pkg) {
            Some(i) => i,
            None => match running.iter_mut().position(|i| i.package == pkg) {
                Some(i) => &mut running[i],
                None => {
                    running.push(DockItem {
                        package: pkg.to_owned(),
                        pinned: false,
                        windows: Vec::new(),
                        focused: false,
                        minimized: false,
                    });
                    let last = running.len() - 1;
                    &mut running[last]
                }
            },
        };
        slot.windows.push(w.task_id);
        if Some(w.task_id) == top {
            slot.focused = true;
        }
    }
    items.extend(running);
    for item in &mut items {
        item.minimized = item.running()
            && item.windows.iter().all(|id| windows.iter().any(|w| w.task_id == *id && !w.is_visible));
    }
    items
}

/// What a left click on a taskbar app does (DeX behaviour).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockClick {
    /// Not running: open it.
    Launch,
    /// Its window is on top: minimize it.
    Minimize(u32),
    /// Bring its top window forward (also restores a minimized one).
    Focus(u32),
}

pub fn dock_click(item: &DockItem) -> DockClick {
    match item.windows.first() {
        None => DockClick::Launch,
        Some(id) if item.focused => DockClick::Minimize(*id),
        Some(id) => DockClick::Focus(*id),
    }
}

/// Launcher categories. The phone's app list carries no category, so apps are sorted by name
/// keywords; anything unmatched is Other. System apps form their own group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Communication,
    Social,
    Media,
    Productivity,
    Internet,
    Games,
    Shopping,
    Travel,
    Tools,
    System,
    Other,
}

impl Category {
    pub const ALL: [Category; 11] = [
        Category::Communication,
        Category::Social,
        Category::Media,
        Category::Productivity,
        Category::Internet,
        Category::Games,
        Category::Shopping,
        Category::Travel,
        Category::Tools,
        Category::System,
        Category::Other,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Category::Communication => "Communication",
            Category::Social => "Social",
            Category::Media => "Photos & Media",
            Category::Productivity => "Productivity",
            Category::Internet => "Internet",
            Category::Games => "Games",
            Category::Shopping => "Shopping & Money",
            Category::Travel => "Maps & Travel",
            Category::Tools => "Tools",
            Category::System => "System",
            Category::Other => "Other",
        }
    }
}

const KEYWORDS: [(Category, &[&str]); 9] = [
    (Category::Communication, &["message", "messag", "sms", "mms", "dialer", "contacts", "phone", "whatsapp", "telegram", "signal", "mail", "gmail", "outlook", "chat", "meet", "zoom", "teams", "skype", "discord", "slack", "viber", "duo"]),
    (Category::Social, &["instagram", "facebook", "twitter", "x.android", "reddit", "snapchat", "tiktok", "musically", "linkedin", "threads", "mastodon", "pinterest", "tumblr", "bluesky"]),
    (Category::Media, &["photo", "gallery", "camera", "music", "spotify", "youtube", "video", "player", "netflix", "prime", "podcast", "audio", "radio", "vlc", "media", "album", "tv", "hotstar", "jiocinema"]),
    (Category::Productivity, &["docs", "sheets", "slides", "office", "word", "excel", "powerpoint", "notes", "keep", "notion", "calendar", "drive", "dropbox", "onedrive", "task", "todo", "pdf", "scanner", "evernote", "obsidian"]),
    (Category::Internet, &["browser", "chrome", "firefox", "opera", "brave", "edge", "duckduckgo", "vivaldi", "search", "news"]),
    (Category::Games, &["game", "games", "play.games", "puzzle", "chess", "craft", "legends", "pubg", "royale", "clash", "candy", "battle"]),
    (Category::Shopping, &["shop", "amazon", "flipkart", "store.app", "pay", "wallet", "bank", "upi", "paytm", "phonepe", "money", "finance", "zomato", "swiggy", "food", "myntra", "meesho"]),
    (Category::Travel, &["maps", "map", "uber", "ola", "lyft", "travel", "booking", "airbnb", "flight", "rail", "irctc", "transit", "weather"]),
    (Category::Tools, &["settings", "files", "filemanager", "calculator", "clock", "compass", "recorder", "flashlight", "translate", "keyboard", "authenticator", "vpn", "termux", "backup", "security", "cleaner", "manager"]),
];

/// The category of an app from its label and package (case-insensitive keyword match).
pub fn category_for(label: &str, package: &str, is_system: bool) -> Category {
    let hay = format!("{} {}", label.to_lowercase(), package.to_lowercase());
    for (cat, words) in KEYWORDS {
        if words.iter().any(|w| hay.contains(w)) {
            return cat;
        }
    }
    if is_system {
        Category::System
    } else {
        Category::Other
    }
}

/// The first letter or digit of a label, upper-cased (the icon placeholder).
pub fn monogram(label: &str) -> String {
    label.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

/// "3" for a count badge, "99+" above 99, nothing for zero.
pub fn badge(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".into()),
    }
}

/// How a notification's post time reads in the panel: "now", "5 min", "2 h", "3 d".
pub fn age_text(post_ms: i64, now_ms: i64) -> String {
    let s = (now_ms - post_ms).max(0) / 1000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min", s / 60),
        3600..=86_399 => format!("{} h", s / 3600),
        _ => format!("{} d", s / 86_400),
    }
}

/// Whether a tap on a notification of `package` has something to open here. `listed`: the phone's
/// launchable apps, `None` while they are not known. The phone's Conduit app does not open itself there.
pub fn can_open(package: &str, listed: Option<&[AppInfo]>, has_window: bool) -> bool {
    is_valid_package(package)
        && (has_window || (package != COMPANION_PACKAGE && listed.is_none_or(|l| l.iter().any(|a| a.package == package))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_scrcpy::tasks::PixelRect;

    fn task(id: u32, pkg: &str, visible: bool) -> PhoneTask {
        PhoneTask {
            task_id: id,
            root_task_id: id,
            display_id: 4,
            component: format!("{pkg}/.Main"),
            bounds: PixelRect::new(0, 0, 100, 100).unwrap_or_else(|| panic!("rect")),
            is_visible: visible,
            z_order: id,
            windowing_mode: None,
            root_activity_type: None,
        }
    }

    #[test]
    fn prefs_round_trip_and_stay_lenient() {
        let mut p = DesktopPrefs::default();
        assert!(p.toggle_pin("com.example.mail"));
        assert!(!p.toggle_pin("bad name; rm"));
        p.opened("com.example.a");
        p.opened("com.example.b");
        p.opened("com.example.a");
        p.wallpaper = Wallpaper::Tide;
        p.capture_keys = false;
        p.auto_tile = false;
        let mut extra = Map::new();
        p.write(&mut extra);
        assert_eq!(DesktopPrefs::read(&extra), p);
        assert_eq!(p.recents, vec!["com.example.a".to_string(), "com.example.b".to_string()]);
        let mut junk = Map::new();
        junk.insert(KEY_DESKTOP.into(), json!({"pinned": ["ok.app", 5, "x y"], "wallpaper": "nope"}));
        let r = DesktopPrefs::read(&junk);
        assert_eq!(r.pinned, vec!["ok.app".to_string()]);
        assert_eq!(r.wallpaper, Wallpaper::Clock);
        assert!(r.capture_keys && r.auto_tile, "on until the user turns them off");
        assert!(p.toggle_pin("com.example.mail"), "unpins");
        assert!(!p.is_pinned("com.example.mail"));
    }

    #[test]
    fn recents_are_capped() {
        let mut p = DesktopPrefs::default();
        for i in 0..20 {
            p.opened(&format!("com.example.app{i}"));
        }
        assert_eq!(p.recents.len(), MAX_RECENTS);
        assert_eq!(p.recents[0], "com.example.app19");
    }

    #[test]
    fn dock_merges_pinned_and_running() {
        let pinned = vec!["com.example.mail".to_string(), "com.example.maps".to_string()];
        let windows = vec![task(7, "com.example.chat", true), task(5, "com.example.mail", true), task(9, "com.example.chat", false)];
        let items = dock_items(&pinned, &windows);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].package, "com.example.mail");
        assert_eq!(items[0].windows, vec![5]);
        assert!(!items[0].focused);
        assert!(!items[1].running());
        assert_eq!(items[2].package, "com.example.chat");
        assert_eq!(items[2].windows, vec![7, 9]);
        assert!(items[2].focused);
        assert!(!items[2].minimized);
        assert_eq!(dock_click(&items[2]), DockClick::Minimize(7));
        assert_eq!(dock_click(&items[0]), DockClick::Focus(5));
        assert_eq!(dock_click(&items[1]), DockClick::Launch);
        let hidden = dock_items(&[], &[task(3, "com.example.x", false)]);
        assert!(hidden[0].minimized);
        assert!(!hidden[0].focused);
        assert_eq!(dock_click(&hidden[0]), DockClick::Focus(3));
    }

    #[test]
    fn categories_from_names() {
        assert_eq!(category_for("WhatsApp", "com.whatsapp", false), Category::Communication);
        assert_eq!(category_for("Spotify", "com.spotify.music", false), Category::Media);
        assert_eq!(category_for("Maps", "com.google.android.apps.maps", false), Category::Travel);
        assert_eq!(category_for("Zorblax", "org.zorblax", false), Category::Other);
        assert_eq!(category_for("Zorblax", "org.zorblax", true), Category::System);
    }

    #[test]
    fn small_formatters() {
        assert_eq!(monogram("  9gag"), "9");
        assert_eq!(monogram("élan"), "É");
        assert_eq!(badge(0), None);
        assert_eq!(badge(5).as_deref(), Some("5"));
        assert_eq!(badge(150).as_deref(), Some("99+"));
        assert_eq!(age_text(0, 30_000), "now");
        assert_eq!(age_text(0, 5 * 60_000), "5 min");
        assert_eq!(age_text(0, 3 * 3_600_000), "3 h");
        assert_eq!(age_text(0, 2 * 86_400_000), "2 d");
        assert_eq!(Wallpaper::from_key("ember"), Some(Wallpaper::Ember));
    }

    #[test]
    fn only_apps_with_a_window_open_from_a_notification() {
        let app = |package: &str| AppInfo {
            package: package.into(),
            label: String::new(),
            version_name: String::new(),
            is_system: false,
            last_update_ms: 0,
            is_game: false,
        };
        let listed = [app("com.chat"), app(COMPANION_PACKAGE)];
        let listed = Some(&listed[..]);
        assert!(can_open("com.chat", listed, false));
        assert!(!can_open("com.android.providers.downloads.ui", listed, false));
        assert!(can_open("com.hidden", listed, true), "it is open already");
        assert!(can_open("com.chat", None, false), "the list is not here yet");
        assert!(!can_open("android", None, false));
        assert!(!can_open(COMPANION_PACKAGE, listed, false));
    }
}
