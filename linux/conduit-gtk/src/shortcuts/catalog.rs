//! Every bindable action, its scope and its shipped default (port of the catalogue half of
//! `Helpers/KeyboardShortcuts.swift`). Defaults follow macOS with Ctrl in place of Cmd and
//! Ctrl+Alt in place of Ctrl+Option for the Mirror Mode and PC Mode scopes. No GTK, no I/O.

use super::model::{KeyCombo, Modifiers};

/// Where a shortcut is live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShortcutScope {
    AppNavigation,
    AppActions,
    Phones,
    MirrorMode,
    PcMode,
}

impl ShortcutScope {
    pub const ALL: [ShortcutScope; 5] = [
        ShortcutScope::AppNavigation,
        ShortcutScope::AppActions,
        ShortcutScope::Phones,
        ShortcutScope::MirrorMode,
        ShortcutScope::PcMode,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ShortcutScope::AppNavigation => "appNavigation",
            ShortcutScope::AppActions => "appActions",
            ShortcutScope::Phones => "phones",
            ShortcutScope::MirrorMode => "mirrorMode",
            ShortcutScope::PcMode => "pcMode",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            ShortcutScope::AppNavigation => "App Navigation",
            ShortcutScope::AppActions => "Actions & Toggles",
            ShortcutScope::Phones => "Phones",
            ShortcutScope::MirrorMode => "Mirror Mode",
            ShortcutScope::PcMode => "PC Mode",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            ShortcutScope::AppNavigation => "While a Conduit window is focused",
            ShortcutScope::AppActions | ShortcutScope::Phones => "While a Conduit window is focused",
            ShortcutScope::MirrorMode => "System-wide while mirroring, through the desktop's Global Shortcuts portal",
            ShortcutScope::PcMode => "System-wide while PC Mode runs, through the desktop's Global Shortcuts portal",
        }
    }

    /// Registered with the GlobalShortcuts portal (they must reach Conduit while scrcpy is focused).
    pub fn uses_global_hotkeys(self) -> bool {
        matches!(self, ShortcutScope::MirrorMode | ShortcutScope::PcMode)
    }

    /// Live as accelerators whenever a Conduit window is focused.
    pub fn always_in_app(self) -> bool {
        matches!(self, ShortcutScope::AppNavigation | ShortcutScope::AppActions | ShortcutScope::Phones)
    }

    /// Whether a key pressed in one scope can also reach the other. The app scopes share the
    /// window's accelerators; Mirror Mode and PC Mode are also live in-app while they run (the
    /// phone's screen and the taskbar can be in a Conduit window), so each shadows them. Mirror
    /// and PC Mode are never live together.
    pub fn overlaps(self, other: ShortcutScope) -> bool {
        self == other || self.always_in_app() || other.always_in_app()
    }
}

/// Every bindable action. [`ShortcutAction::id`] values are the persisted ids, shared with macOS:
/// never rename one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShortcutAction {
    // App Navigation
    ShowHome,
    ShowFiles,
    ShowApps,
    ShowAlerts,
    ShowMirror,
    ShowActivity,
    ShowSettings,
    OpenSettings,
    FocusSearch,
    OpenCommands,
    ToggleWindow,
    RefreshView,
    // Actions & Toggles
    ToggleMirror,
    ToggleCamera,
    ToggleCameraRecording,
    ToggleScreenRecording,
    TogglePcMode,
    ToggleClipboardSync,
    ToggleMount,
    TakeScreenshot,
    TogglePhoneScreenOff,
    ToggleWifi,
    ToggleMobileData,
    ToggleBluetooth,
    ToggleDoNotDisturb,
    CycleRinger,
    ToggleLocation,
    MirrorFullscreen,
    MirrorStats,
    MirrorKeyboardCapture,
    // Phones
    PhoneSwitcher,
    Phone1,
    Phone2,
    Phone3,
    Phone4,
    Phone5,
    Phone6,
    Phone7,
    Phone8,
    Phone9,
    // Mirror Mode
    MirrorBack,
    MirrorHome,
    MirrorRecents,
    MirrorVolumeUp,
    MirrorVolumeDown,
    MirrorScreenOff,
    MirrorScreenshot,
    MirrorRotate,
    MirrorGameMode,
    MirrorStop,
    // PC Mode
    PcSnapLeft,
    PcSnapRight,
    PcMonocle,
    PcLayout1,
    PcLayout2,
    PcLayout3,
    PcLayout4,
    PcLayout5,
    PcFocusNext,
    PcFocusPrevious,
    PcCloseWindow,
    PcToggleAppDrawer,
    PcMinimizeWindow,
    PcBack,
    PcHome,
    PcOverview,
    PcQuickSettings,
    PcNotifications,
    PcScreenshot,
    PcScreenOff,
    PcStop,
    PcShortcutList,
    PcVolumeUp,
    PcVolumeDown,
    PcMute,
    PcBrightnessUp,
    PcBrightnessDown,
}

/// Labels of `conduit_scrcpy::tile::TileLayout::ALL`, in switcher order (kept here so this
/// module stays dependency-free; a test in the integrator can compare them).
pub const PC_LAYOUT_LABELS: [&str; 5] = ["50/50", "60/40", "Master+Stack", "2×2", "Monocle"];

impl ShortcutAction {
    pub const ALL: [ShortcutAction; 77] = {
        use ShortcutAction::*;
        [
            ShowHome, ShowFiles, ShowApps, ShowAlerts, ShowMirror, ShowActivity, ShowSettings, OpenSettings, FocusSearch,
            OpenCommands, ToggleWindow, RefreshView, ToggleMirror, ToggleCamera, ToggleCameraRecording,
            ToggleScreenRecording, TogglePcMode,
            ToggleClipboardSync, ToggleMount, TakeScreenshot, TogglePhoneScreenOff, ToggleWifi, ToggleMobileData,
            ToggleBluetooth, ToggleDoNotDisturb, CycleRinger, ToggleLocation, MirrorFullscreen, MirrorStats,
            MirrorKeyboardCapture, PhoneSwitcher, Phone1, Phone2, Phone3, Phone4, Phone5, Phone6, Phone7, Phone8,
            Phone9, MirrorBack, MirrorHome, MirrorRecents,
            MirrorVolumeUp, MirrorVolumeDown, MirrorScreenOff, MirrorScreenshot, MirrorRotate, MirrorGameMode, MirrorStop,
            PcSnapLeft, PcSnapRight, PcMonocle, PcLayout1, PcLayout2, PcLayout3, PcLayout4, PcLayout5,
            PcFocusNext, PcFocusPrevious, PcCloseWindow, PcToggleAppDrawer, PcMinimizeWindow, PcBack, PcHome,
            PcOverview, PcQuickSettings, PcNotifications, PcScreenshot, PcScreenOff, PcStop,
            PcShortcutList, PcVolumeUp, PcVolumeDown, PcMute, PcBrightnessUp, PcBrightnessDown,
        ]
    };

    /// Persisted id (the macOS raw value).
    pub fn id(self) -> &'static str {
        use ShortcutAction::*;
        match self {
            ShowHome => "nav.home",
            ShowFiles => "nav.files",
            ShowApps => "nav.apps",
            ShowAlerts => "nav.alerts",
            ShowMirror => "nav.mirror",
            ShowActivity => "nav.activity",
            ShowSettings => "nav.settings",
            OpenSettings => "nav.preferences",
            FocusSearch => "nav.search",
            OpenCommands => "nav.commands",
            ToggleWindow => "nav.workspace",
            RefreshView => "nav.refresh",
            ToggleMirror => "action.mirror",
            ToggleCamera => "action.camera",
            ToggleCameraRecording => "action.cameraRecording",
            ToggleScreenRecording => "action.screenRecording",
            TogglePcMode => "action.pcMode",
            ToggleClipboardSync => "action.clipboardSync",
            ToggleMount => "action.mount",
            TakeScreenshot => "action.screenshot",
            TogglePhoneScreenOff => "action.screenOff",
            ToggleWifi => "action.qs.wifi",
            ToggleMobileData => "action.qs.mobileData",
            ToggleBluetooth => "action.qs.bluetooth",
            ToggleDoNotDisturb => "action.qs.dnd",
            CycleRinger => "action.qs.ringer",
            ToggleLocation => "action.qs.location",
            MirrorFullscreen => "action.mirrorFullscreen",
            MirrorStats => "action.mirrorStats",
            MirrorKeyboardCapture => "action.mirrorKeyboardCapture",
            PhoneSwitcher => "phone.switcher",
            Phone1 => "phone.1",
            Phone2 => "phone.2",
            Phone3 => "phone.3",
            Phone4 => "phone.4",
            Phone5 => "phone.5",
            Phone6 => "phone.6",
            Phone7 => "phone.7",
            Phone8 => "phone.8",
            Phone9 => "phone.9",
            MirrorBack => "mirror.back",
            MirrorHome => "mirror.home",
            MirrorRecents => "mirror.recents",
            MirrorVolumeUp => "mirror.volumeUp",
            MirrorVolumeDown => "mirror.volumeDown",
            MirrorScreenOff => "mirror.screenOff",
            MirrorScreenshot => "mirror.screenshot",
            MirrorRotate => "mirror.rotate",
            MirrorGameMode => "mirror.gameMode",
            MirrorStop => "mirror.stop",
            PcSnapLeft => "pc.snapLeft",
            PcSnapRight => "pc.snapRight",
            PcMonocle => "pc.monocle",
            PcLayout1 => "pc.layout1",
            PcLayout2 => "pc.layout2",
            PcLayout3 => "pc.layout3",
            PcLayout4 => "pc.layout4",
            PcLayout5 => "pc.layout5",
            PcFocusNext => "pc.focusNext",
            PcFocusPrevious => "pc.focusPrevious",
            PcCloseWindow => "pc.closeWindow",
            PcToggleAppDrawer => "pc.appDrawer",
            PcMinimizeWindow => "pc.minimize",
            PcBack => "pc.back",
            PcHome => "pc.home",
            PcOverview => "pc.overview",
            PcQuickSettings => "pc.quickSettings",
            PcNotifications => "pc.notifications",
            PcScreenshot => "pc.screenshot",
            PcScreenOff => "pc.screenOff",
            PcStop => "pc.stop",
            PcShortcutList => "pc.shortcutList",
            PcVolumeUp => "pc.volumeUp",
            PcVolumeDown => "pc.volumeDown",
            PcMute => "pc.mute",
            PcBrightnessUp => "pc.brightnessUp",
            PcBrightnessDown => "pc.brightnessDown",
        }
    }

    pub fn from_id(id: &str) -> Option<ShortcutAction> {
        Self::ALL.iter().copied().find(|a| a.id() == id)
    }

    pub fn scope(self) -> ShortcutScope {
        use ShortcutAction::*;
        match self {
            ShowHome | ShowFiles | ShowApps | ShowAlerts | ShowMirror | ShowActivity | ShowSettings | OpenSettings | FocusSearch
            | OpenCommands | ToggleWindow | RefreshView => ShortcutScope::AppNavigation,
            ToggleMirror | ToggleCamera | ToggleCameraRecording | ToggleScreenRecording | TogglePcMode | ToggleClipboardSync | ToggleMount
            | TakeScreenshot | TogglePhoneScreenOff | ToggleWifi | ToggleMobileData | ToggleBluetooth
            | ToggleDoNotDisturb | CycleRinger | ToggleLocation | MirrorFullscreen | MirrorStats
            | MirrorKeyboardCapture => ShortcutScope::AppActions,
            PhoneSwitcher | Phone1 | Phone2 | Phone3 | Phone4 | Phone5 | Phone6 | Phone7 | Phone8 | Phone9 => {
                ShortcutScope::Phones
            }
            MirrorBack | MirrorHome | MirrorRecents | MirrorVolumeUp | MirrorVolumeDown | MirrorScreenOff
            | MirrorScreenshot | MirrorRotate | MirrorGameMode | MirrorStop => ShortcutScope::MirrorMode,
            _ => ShortcutScope::PcMode,
        }
    }

    pub fn title(self) -> &'static str {
        use ShortcutAction::*;
        match self {
            ShowHome => "Go to Home",
            ShowFiles => "Go to Files",
            ShowApps => "Go to Apps",
            ShowAlerts if crate::design::mac::enabled() => "Go to Notifications",
            ShowAlerts => "Go to Alerts",
            ShowMirror if crate::design::mac::enabled() => "Go to Phone",
            ShowMirror => "Go to Mirror & Camera",
            ShowActivity => "Go to Activity",
            ShowSettings => "Go to Settings",
            OpenSettings => "Open Settings",
            FocusSearch => "Focus Search",
            OpenCommands => "Search Everything…",
            ToggleWindow => "Show / Hide Window",
            RefreshView => "Refresh Current View",
            ToggleMirror => "Toggle Mirror",
            ToggleCamera => "Toggle Phone Camera",
            ToggleCameraRecording => "Toggle Camera Recording",
            ToggleScreenRecording => "Toggle Screen Recording",
            TogglePcMode => "Toggle PC Mode",
            ToggleClipboardSync => "Toggle Clipboard Sync",
            ToggleMount => "Mount / Unmount Phone Files",
            TakeScreenshot => "Take Phone Screenshot",
            TogglePhoneScreenOff | MirrorScreenOff | PcScreenOff => "Toggle Phone Screen Off",
            ToggleWifi => "Toggle Phone Wi-Fi",
            ToggleMobileData => "Toggle Mobile Data",
            ToggleBluetooth => "Toggle Bluetooth",
            ToggleDoNotDisturb => "Toggle Do Not Disturb",
            CycleRinger => "Cycle Ringer (Ring, Vibrate, Mute)",
            ToggleLocation => "Toggle Location",
            MirrorFullscreen => "Full Screen Mirror",
            MirrorStats => "Show / Hide Stream Statistics",
            MirrorKeyboardCapture => "Send All Keys to the Phone",
            PhoneSwitcher => "Switch Phone…",
            Phone1 => "Switch to Phone 1",
            Phone2 => "Switch to Phone 2",
            Phone3 => "Switch to Phone 3",
            Phone4 => "Switch to Phone 4",
            Phone5 => "Switch to Phone 5",
            Phone6 => "Switch to Phone 6",
            Phone7 => "Switch to Phone 7",
            Phone8 => "Switch to Phone 8",
            Phone9 => "Switch to Phone 9",
            MirrorBack | PcBack => "Back",
            MirrorHome => "Home",
            MirrorRecents => "Recents",
            MirrorVolumeUp | PcVolumeUp => "Volume Up",
            MirrorVolumeDown | PcVolumeDown => "Volume Down",
            MirrorScreenshot | PcScreenshot => "Screenshot to Clipboard",
            MirrorRotate => "Rotate Mirror View",
            MirrorGameMode => "Toggle Game Mode",
            MirrorStop => "Stop Mirroring",
            PcSnapLeft => "Snap Window Left",
            PcSnapRight => "Snap Window Right",
            PcMonocle => "Monocle (Focused Window)",
            PcLayout1 => "Layout: 50/50",
            PcLayout2 => "Layout: 60/40",
            PcLayout3 => "Layout: Master+Stack",
            PcLayout4 => "Layout: 2×2",
            PcLayout5 => "Layout: Monocle",
            PcFocusNext => "Focus Next Window",
            PcFocusPrevious => "Focus Previous Window",
            PcCloseWindow => "Close Focused Window",
            PcToggleAppDrawer => "Toggle App Drawer",
            PcMinimizeWindow => "Minimize Focused Window",
            PcHome => "Home (Show Desktop)",
            PcOverview => "Overview",
            PcQuickSettings => "Quick Settings",
            PcNotifications => "Notifications",
            PcStop => "Stop PC Mode",
            PcShortcutList => "List of Shortcuts",
            PcMute => "Mute",
            PcBrightnessUp => "Phone Screen Brighter",
            PcBrightnessDown => "Phone Screen Darker",
        }
    }

    /// Freedesktop symbolic icon name.
    /// The same symbols as in the Mac app.
    pub fn icon(self) -> &'static str {
        use ShortcutAction::*;
        match self {
            ShowHome | PcHome => "home",
            ShowFiles => "folder",
            ShowApps | PcToggleAppDrawer => "apps",
            ShowAlerts | PcNotifications => "notifications",
            ShowActivity => "history",
            ShowMirror => "photo_camera",
            ShowSettings | OpenSettings => "settings",
            FocusSearch => "search",
            OpenCommands => "manage_search",
            ToggleWindow => "laptop_mac",
            RefreshView => "refresh",
            ToggleMirror => "screen_share",
            ToggleCamera => "videocam",
            ToggleCameraRecording | ToggleScreenRecording => "fiber_manual_record",
            TogglePcMode => "desktop_windows",
            ToggleClipboardSync => "content_paste",
            ToggleMount => "folder_shared",
            TakeScreenshot | MirrorScreenshot => "screenshot",
            TogglePhoneScreenOff | MirrorScreenOff | PcScreenOff => "mobile_off",
            ToggleWifi => "wifi",
            ToggleMobileData => "signal_cellular_alt",
            ToggleBluetooth => "bluetooth",
            ToggleDoNotDisturb => "do_not_disturb_on",
            CycleRinger => "ring_volume",
            ToggleLocation => "location_on",
            MirrorFullscreen | PcMonocle => "open_in_full",
            MirrorStats => "speed",
            MirrorKeyboardCapture | PcShortcutList => "keyboard",
            PhoneSwitcher => "devices",
            Phone1 | Phone2 | Phone3 | Phone4 | Phone5 | Phone6 | Phone7 | Phone8 | Phone9 => "smartphone",
            MirrorBack | PcBack => "arrow_back",
            MirrorHome => "circle",
            MirrorRecents | PcOverview => "filter_none",
            MirrorVolumeUp | PcVolumeUp => "volume_up",
            MirrorVolumeDown | PcVolumeDown => "volume_down",
            PcMute => "volume_off",
            PcBrightnessUp => "light_mode",
            PcBrightnessDown => "dark_mode",
            MirrorRotate => "screen_rotation",
            MirrorGameMode => "sports_esports",
            MirrorStop | PcStop => "stop_circle",
            PcSnapLeft => "chevron_left",
            PcSnapRight => "chevron_right",
            PcLayout1 | PcLayout2 | PcLayout3 | PcLayout4 | PcLayout5 => "auto_awesome_mosaic",
            PcFocusNext | PcFocusPrevious => "swap_vert",
            PcCloseWindow => "close",
            PcMinimizeWindow => "minimize",
            PcQuickSettings => "tune",
            PcScreenshot => "screenshot_monitor",
        }
    }

    /// Extra words the Settings search matches besides the title and scope.
    pub fn keywords(self) -> &'static [&'static str] {
        use ShortcutAction::*;
        match self {
            ShowFiles => &["storage", "tab"],
            ShowAlerts => &["notifications", "tab"],
            ShowActivity => &["tab", "history", "recent", "transfers"],
            ShowHome | ShowApps | ShowMirror | ShowSettings => &["tab"],
            OpenSettings => &["preferences"],
            OpenCommands => &["command", "palette", "find"],
            ToggleWindow => &["window", "open", "workspace"],
            ToggleMirror => &["scrcpy", "screen"],
            ToggleCameraRecording => &["record", "video", "capture", "webcam"],
            ToggleScreenRecording => &["record", "video", "capture"],
            ToggleMount => &["fuse", "mount", "storage", "file manager"],
            ToggleClipboardSync => &["copy", "paste"],
            MirrorRecents | PcOverview => &["app switch", "recent apps"],
            MirrorRotate => &["orientation"],
            MirrorGameMode => &["games", "mouse", "pointer", "keyboard"],
            MirrorFullscreen => &["scrcpy", "fullscreen", "immersive"],
            MirrorStats => &["fps", "latency", "bitrate", "overlay"],
            MirrorKeyboardCapture => &["keyboard", "capture", "grab"],
            PhoneSwitcher | Phone1 | Phone2 | Phone3 | Phone4 | Phone5 | Phone6 | Phone7 | Phone8 | Phone9 => {
                &["device", "change", "paired"]
            }
            ToggleDoNotDisturb => &["dnd", "quick settings"],
            ToggleWifi | ToggleMobileData | ToggleBluetooth | CycleRinger | ToggleLocation => &["quick settings"],
            PcLayout1 | PcLayout2 | PcLayout3 | PcLayout4 | PcLayout5 => &["tile", "tiling"],
            PcShortcutList => &["keyboard", "help"],
            PcVolumeUp | PcVolumeDown | PcMute => &["sound", "mute", "level"],
            PcBrightnessUp | PcBrightnessDown => &["brightness", "display", "level"],
            _ => &[],
        }
    }

    /// For `PcLayout1..5`: the index into `conduit_scrcpy::tile::TileLayout::ALL`.
    pub fn pc_layout_index(self) -> Option<usize> {
        use ShortcutAction::*;
        [PcLayout1, PcLayout2, PcLayout3, PcLayout4, PcLayout5].iter().position(|a| *a == self)
    }

    /// The layout shortcut for `TileLayout::ALL[index]`.
    pub fn pc_layout(index: usize) -> Option<ShortcutAction> {
        use ShortcutAction::*;
        [PcLayout1, PcLayout2, PcLayout3, PcLayout4, PcLayout5].get(index).copied()
    }

    /// The shortcut of the phone at `index` in the list, if it has one.
    pub fn phone(index: usize) -> Option<ShortcutAction> {
        use ShortcutAction::*;
        [Phone1, Phone2, Phone3, Phone4, Phone5, Phone6, Phone7, Phone8, Phone9].get(index).copied()
    }

    /// For `Phone1..9`: the phone's number.
    pub fn phone_number(self) -> Option<u8> {
        use ShortcutAction::*;
        [Phone1, Phone2, Phone3, Phone4, Phone5, Phone6, Phone7, Phone8, Phone9]
            .iter()
            .position(|a| *a == self)
            .and_then(|i| u8::try_from(i + 1).ok())
    }

    pub fn in_scope(scope: ShortcutScope) -> impl Iterator<Item = ShortcutAction> {
        Self::ALL.into_iter().filter(move |a| a.scope() == scope)
    }

    /// Case-insensitive match of every whitespace-separated term against the title, scope and
    /// keywords, plus the current shortcut (`ctrl+m`) or "unassigned".
    pub fn matches(self, query: &str, combo: Option<KeyCombo>) -> bool {
        let query = query.to_lowercase();
        let mut haystack = format!("{} {} {}", self.title(), self.scope().title(), self.keywords().join(" "));
        haystack.push(' ');
        haystack.push_str(&combo.map(|c| c.display()).unwrap_or_else(|| "unassigned".to_owned()));
        let haystack = haystack.to_lowercase();
        query.split_whitespace().all(|t| haystack.contains(t))
    }

    /// The shipped binding (`None`: starts unassigned).
    pub fn default_combo(self) -> Option<KeyCombo> {
        use ShortcutAction::*;
        let ctrl = Modifiers::CTRL;
        let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
        Some(match self {
            // Ctrl+1..6 follow the pill (ui::Section::ALL); Settings has the comma, as on the Mac.
            ShowHome => KeyCombo::of("1", ctrl),
            ShowFiles => KeyCombo::of("2", ctrl),
            ShowApps => KeyCombo::of("3", ctrl),
            ShowAlerts => KeyCombo::of("4", ctrl),
            ShowMirror => KeyCombo::of("5", ctrl),
            ShowActivity => KeyCombo::of("6", ctrl),
            OpenSettings => KeyCombo::of("comma", ctrl),
            FocusSearch => KeyCombo::of("f", ctrl),
            OpenCommands => KeyCombo::of("k", ctrl),
            RefreshView => KeyCombo::of("r", ctrl),
            ToggleMirror => KeyCombo::of("m", ctrl),
            MirrorFullscreen => KeyCombo::of("F11", Modifiers::NONE),
            MirrorStats => KeyCombo::of("i", Modifiers::CTRL | Modifiers::SHIFT),
            MirrorKeyboardCapture => KeyCombo::of("k", Modifiers::CTRL | Modifiers::SHIFT),
            PhoneSwitcher => KeyCombo::of("p", ctrl),
            Phone1 => KeyCombo::of("1", Modifiers::ALT),
            Phone2 => KeyCombo::of("2", Modifiers::ALT),
            Phone3 => KeyCombo::of("3", Modifiers::ALT),
            Phone4 => KeyCombo::of("4", Modifiers::ALT),
            Phone5 => KeyCombo::of("5", Modifiers::ALT),
            Phone6 => KeyCombo::of("6", Modifiers::ALT),
            Phone7 => KeyCombo::of("7", Modifiers::ALT),
            Phone8 => KeyCombo::of("8", Modifiers::ALT),
            Phone9 => KeyCombo::of("9", Modifiers::ALT),
            // Mirror Mode: Ctrl+Alt letters scrcpy (which uses Alt / Super) leaves free.
            MirrorBack => KeyCombo::of("b", ctrl_alt),
            MirrorHome => KeyCombo::of("h", ctrl_alt),
            MirrorRecents => KeyCombo::of("r", ctrl_alt),
            MirrorGameMode => KeyCombo::of("g", ctrl_alt),
            MirrorStop => KeyCombo::of("q", ctrl_alt),
            // PC Mode: the original twelve.
            PcSnapLeft => KeyCombo::of("Left", ctrl_alt),
            PcSnapRight => KeyCombo::of("Right", ctrl_alt),
            PcMonocle => KeyCombo::of("Up", ctrl_alt),
            PcLayout1 => KeyCombo::of("1", ctrl_alt),
            PcLayout2 => KeyCombo::of("2", ctrl_alt),
            PcLayout3 => KeyCombo::of("3", ctrl_alt),
            PcLayout4 => KeyCombo::of("4", ctrl_alt),
            PcLayout5 => KeyCombo::of("5", ctrl_alt),
            PcFocusNext => KeyCombo::of("j", ctrl_alt),
            PcFocusPrevious => KeyCombo::of("k", ctrl_alt),
            PcCloseWindow => KeyCombo::of("w", ctrl_alt),
            PcToggleAppDrawer => KeyCombo::of("space", ctrl_alt),
            PcShortcutList => KeyCombo::of("slash", ctrl_alt),
            PcVolumeUp => KeyCombo::of("equal", ctrl_alt),
            PcVolumeDown => KeyCombo::of("minus", ctrl_alt),
            PcMute => KeyCombo::of("0", ctrl_alt),
            PcBrightnessUp => KeyCombo::of("bracketright", ctrl_alt),
            PcBrightnessDown => KeyCombo::of("bracketleft", ctrl_alt),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::checker::{all_conflicts, validate};
    use super::super::model::Key;
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    #[test]
    fn ids_are_unique_and_round_trip() {
        let mut seen = HashSet::new();
        for a in ShortcutAction::ALL {
            assert!(seen.insert(a.id()), "duplicate id {}", a.id());
            assert_eq!(ShortcutAction::from_id(a.id()), Some(a));
            assert!(!a.title().is_empty());
            assert!(a.icon().chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{}", a.icon());
        }
        assert_eq!(ShortcutAction::from_id("nav.nowhere"), None);
    }

    #[test]
    fn all_is_in_declaration_order() {
        let mut sorted = ShortcutAction::ALL;
        sorted.sort();
        assert_eq!(sorted, ShortcutAction::ALL);
    }

    #[test]
    fn every_scope_has_actions() {
        for scope in ShortcutScope::ALL {
            assert!(ShortcutAction::in_scope(scope).count() > 0, "{}", scope.title());
        }
        assert_eq!(ShortcutAction::in_scope(ShortcutScope::MirrorMode).count(), 10);
        assert_eq!(ShortcutAction::in_scope(ShortcutScope::PcMode).count(), 27);
    }

    #[test]
    fn defaults_are_valid_and_conflict_free() {
        let mut bindings = BTreeMap::new();
        for a in ShortcutAction::ALL {
            if let Some(c) = a.default_combo() {
                assert_eq!(Key::from_name(c.key.name()), Some(c.key));
                assert_eq!(validate(c, a.scope()), None, "{} {}", a.id(), c);
                bindings.insert(a, c);
            }
        }
        assert_eq!(bindings.len(), 47);
        assert!(all_conflicts(&bindings).is_empty());
    }

    #[test]
    fn defaults_translate_macos_modifiers() {
        assert_eq!(ShortcutAction::ShowHome.default_combo().map(|c| c.to_accel()), Some("<Control>1".into()));
        assert_eq!(ShortcutAction::OpenSettings.default_combo().map(|c| c.display()), Some("Ctrl+,".into()));
        assert_eq!(ShortcutAction::PcSnapLeft.default_combo().map(|c| c.display()), Some("Ctrl+Alt+←".into()));
        assert_eq!(ShortcutAction::MirrorStop.default_combo().map(|c| c.to_portal_trigger()), Some("CTRL+ALT+q".into()));
        assert_eq!(ShortcutAction::PcStop.default_combo(), None);
        assert_eq!(ShortcutAction::OpenCommands.default_combo().map(|c| c.display()), Some("Ctrl+K".into()));
        assert_eq!(ShortcutAction::MirrorGameMode.default_combo().map(|c| c.display()), Some("Ctrl+Alt+G".into()));
        assert_eq!(ShortcutAction::MirrorRotate.default_combo(), None);
    }

    #[test]
    fn layouts_map_both_ways() {
        for (i, label) in PC_LAYOUT_LABELS.iter().enumerate() {
            let a = ShortcutAction::pc_layout(i).expect("layout action");
            assert_eq!(a.pc_layout_index(), Some(i));
            assert!(a.title().ends_with(label));
        }
        assert_eq!(ShortcutAction::pc_layout(5), None);
        assert_eq!(ShortcutAction::PcStop.pc_layout_index(), None);
    }

    #[test]
    fn search_matches_terms_and_combos() {
        let m = ShortcutAction::ToggleMirror;
        assert!(m.matches("", None));
        assert!(m.matches("SCRCPY toggle", m.default_combo()));
        assert!(m.matches("ctrl+m", m.default_combo()));
        assert!(m.matches("unassigned", None));
        assert!(!m.matches("unassigned", m.default_combo()));
        assert!(ShortcutAction::PcLayout4.matches("tiling pc mode", None));
        assert!(!m.matches("bluetooth", None));
    }

    #[test]
    fn overlap_is_symmetric() {
        for a in ShortcutScope::ALL {
            for b in ShortcutScope::ALL {
                assert_eq!(a.overlaps(b), b.overlaps(a));
            }
        }
        assert!(!ShortcutScope::MirrorMode.overlaps(ShortcutScope::PcMode));
        // The phone's screen can be in a Conduit window, so its keys are live beside the app's.
        assert!(ShortcutScope::MirrorMode.overlaps(ShortcutScope::AppActions));
        assert!(ShortcutScope::Phones.overlaps(ShortcutScope::PcMode));
    }

    #[test]
    fn phone_shortcuts_are_numbered() {
        let n: Vec<u8> = ShortcutAction::in_scope(ShortcutScope::Phones).filter_map(|a| a.phone_number()).collect();
        assert_eq!(n, (1..=9).collect::<Vec<u8>>());
        assert_eq!(ShortcutAction::PhoneSwitcher.phone_number(), None);
        assert_eq!((ShortcutAction::phone(1), ShortcutAction::phone(9)), (Some(ShortcutAction::Phone2), None));
        assert_eq!(ShortcutAction::Phone4.default_combo().map(|c| c.display()), Some("Alt+4".into()));
        // In-app only: F11 must never be taken from other apps while mirroring.
        assert!(!ShortcutAction::MirrorFullscreen.scope().uses_global_hotkeys());
    }
}
