//! What "Search Everything" lists and in which order (port of `Helpers/CommandSearch.swift`): the
//! commands of the app as it is right now, why one is off, and which match what was typed. No GTK.

use crate::shortcuts::ShortcutAction;
use crate::ui::Section;

/// The parts of the Settings window the search jumps to. The last five are not on the Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPart {
    Phones,
    PhoneSetup,
    ControlPc,
    WirelessMirroring,
    Look,
    Permissions,
    Preferences,
    Mirror,
    PcMode,
    Shortcuts,
    Tools,
    About,
    Connection,
    Picture,
    Font,
    Computer,
    Firewall,
}

impl SettingsPart {
    pub const ALL: [SettingsPart; 17] = {
        use SettingsPart::*;
        [
            Phones, PhoneSetup, ControlPc, WirelessMirroring, Look, Permissions, Preferences, Mirror, PcMode, Shortcuts, Tools,
            About, Connection, Picture, Font, Computer, Firewall,
        ]
    };

    /// The group's id in Settings (`settings::PANELS`).
    pub fn id(self) -> &'static str {
        match self {
            SettingsPart::Phones => "phone",
            SettingsPart::PhoneSetup => "phone_setup",
            SettingsPart::ControlPc => "remote",
            SettingsPart::WirelessMirroring => "wireless",
            SettingsPart::Look => "appearance",
            SettingsPart::Permissions => "permissions",
            SettingsPart::Preferences => "alerts",
            SettingsPart::Mirror => "mirror",
            SettingsPart::Picture => "mirroring",
            SettingsPart::PcMode => "pcmode",
            SettingsPart::Shortcuts => "keyboard",
            SettingsPart::Tools => "tools",
            SettingsPart::About => "about",
            SettingsPart::Connection => "connection",
            SettingsPart::Font => "font",
            SettingsPart::Computer => "computer",
            SettingsPart::Firewall => "firewall",
        }
    }

    fn title(self) -> &'static str {
        match self {
            SettingsPart::Phones => "Phones and connection",
            SettingsPart::PhoneSetup => "Set up the phone",
            SettingsPart::ControlPc => "Control this computer",
            SettingsPart::WirelessMirroring => "Wireless mirroring",
            SettingsPart::Look => "Wallpaper & Style",
            SettingsPart::Permissions => "Phone permissions",
            SettingsPart::Preferences => "Preferences",
            SettingsPart::Mirror => "Mirror settings",
            SettingsPart::Picture => "Mirror and camera quality",
            SettingsPart::PcMode => "PC Mode settings",
            SettingsPart::Shortcuts => "Keyboard shortcuts",
            SettingsPart::Tools => "Local tools",
            SettingsPart::About => "About Conduit",
            SettingsPart::Connection => "Connection mode",
            SettingsPart::Font => "Interface font",
            SettingsPart::Computer => "This computer",
            SettingsPart::Firewall => "Firewall",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            SettingsPart::Phones => "Pair, switch, unpair, connection mode",
            SettingsPart::PhoneSetup => "Everything the phone needs, in one go",
            SettingsPart::ControlPc => "Use the phone as touchpad and keyboard",
            SettingsPart::WirelessMirroring => "Mirror over Wi-Fi without the cable",
            SettingsPart::Look => "Pixel or Liquid Glass, colours, light and dark",
            SettingsPart::Permissions => "What Conduit may do on the phone",
            SettingsPart::Preferences => "Clipboard, alerts, screenshots, Open at Login",
            SettingsPart::Mirror => "Game controllers and stream numbers",
            SettingsPart::Picture => "Size, frame rate, data rate, the phone's screen while mirroring",
            SettingsPart::PcMode => "Desktop size, mouse buttons, what happens at the end",
            SettingsPart::Shortcuts => "See and change every shortcut",
            SettingsPart::Tools => "adb and scrcpy on this computer",
            SettingsPart::About => "Version and licences",
            SettingsPart::Connection => "Automatic, only the cable or only Wi-Fi",
            SettingsPart::Font => "The typeface of Conduit's windows",
            SettingsPart::Computer => "What is installed here and what is missing",
            SettingsPart::Firewall => "Let the phone reach this computer while pairing",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            SettingsPart::Phones => "smartphone",
            SettingsPart::PhoneSetup => "check",
            SettingsPart::ControlPc => "mouse",
            SettingsPart::WirelessMirroring => "wifi",
            SettingsPart::Look => "palette",
            SettingsPart::Permissions => "verified_user",
            SettingsPart::Preferences => "tune",
            SettingsPart::Mirror => "sports_esports",
            SettingsPart::Picture => "photo_camera",
            SettingsPart::PcMode => "desktop_windows",
            SettingsPart::Shortcuts => "keyboard",
            SettingsPart::Tools => "terminal",
            SettingsPart::About => "info",
            SettingsPart::Connection => "link",
            SettingsPart::Font => "text_fields",
            SettingsPart::Computer => "computer",
            SettingsPart::Firewall => "shield_lock",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            SettingsPart::Phones => "device pairing unpair usb wifi bluetooth router lan auto connect",
            SettingsPart::PhoneSetup => "permissions grant automatic accessibility notification access",
            SettingsPart::ControlPc => "remote pc touchpad trackpad keyboard media screen",
            SettingsPart::WirelessMirroring => "scrcpy adb 5555 arm disarm wireless debugging",
            SettingsPart::Look => "theme appearance dark light accent monet wallpaper now playing glass transparency tint seed dynamic",
            SettingsPart::Permissions => "notification access all files access battery restricted settings",
            SettingsPart::Preferences => "auto sync clipboard toast sensitive privacy screenshot handoff login startup double tap",
            SettingsPart::Mirror => "game mode controller gamepad joystick stream numbers latency delay",
            SettingsPart::Picture => "fps frame rate bit rate preset resolution camera webcam stay awake screen off",
            SettingsPart::PcMode => "desktop dex resolution density right click keep apps running",
            SettingsPart::Shortcuts => "hotkey keys rebind",
            SettingsPart::Tools => "path version",
            SettingsPart::About => "version update licence privacy",
            SettingsPart::Connection => "usb cable wifi route transport",
            SettingsPart::Font => "typeface text letters inter",
            SettingsPart::Computer => "health install tray keyring fuse webcam",
            SettingsPart::Firewall => "ufw firewalld port blocked qr",
        }
    }
}

/// What a command does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Shortcut(ShortcutAction),
    Settings(SettingsPart),
    /// Another paired phone (its peer id) becomes the one in use.
    Phone(String),
    Connect,
    PairQr,
    PairCode,
    Ring,
    SendToPhone,
    RecentClips,
    WhatsNew,
    Quit,
}

/// One line of the search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchCommand {
    pub act: Act,
    pub title: String,
    pub subtitle: String,
    pub icon: &'static str,
    /// The current shortcut (`Ctrl+M`).
    pub keys: Option<String>,
    /// What it does can't be done now (no phone, …). Listed all the same, so nobody searches in vain.
    pub enabled: bool,
    /// Listed only once something is typed.
    pub quiet: bool,
    haystack: String,
}

impl SearchCommand {
    fn new(act: Act, title: &str, subtitle: &str, icon: &'static str, keywords: &str) -> SearchCommand {
        SearchCommand {
            act,
            title: title.to_owned(),
            subtitle: subtitle.to_owned(),
            icon,
            keys: None,
            enabled: true,
            quiet: false,
            haystack: format!("{title} {subtitle} {keywords}").to_lowercase(),
        }
    }

    fn keys(mut self, keys: Option<String>) -> SearchCommand {
        if let Some(k) = &keys {
            self.haystack.push(' ');
            self.haystack.push_str(&k.to_lowercase());
        }
        self.keys = keys;
        self
    }

    fn enabled(mut self, on: bool) -> SearchCommand {
        self.enabled = on;
        self
    }

    fn quiet(mut self) -> SearchCommand {
        self.quiet = true;
        self
    }
}

/// A paired phone that is not in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherPhone {
    pub peer_id: String,
    pub name: String,
    /// Its own shortcut (Alt+1 … Alt+9).
    pub shortcut: Option<ShortcutAction>,
}

/// What the app looks like right now, as far as the command list needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Situation {
    pub connected: bool,
    pub mirroring: bool,
    pub camera_running: bool,
    pub pc_mode_active: bool,
    pub mounted: bool,
    pub clipboard_sync: bool,
    pub ringing: bool,
    pub has_paired_phone: bool,
    pub pairing: bool,
    pub other_phones: Vec<OtherPhone>,
}

fn page(s: Section) -> Option<(ShortcutAction, &'static str)> {
    Some(match s {
        Section::Home => (ShortcutAction::ShowHome, "The phone at a glance, Now Playing, quick controls"),
        Section::Files => (ShortcutAction::ShowFiles, "Browse, search, upload and download"),
        Section::Apps => (ShortcutAction::ShowApps, "Open, install and remove the phone's apps"),
        Section::Alerts => (ShortcutAction::ShowAlerts, "The phone's notifications"),
        Section::Mirror => (ShortcutAction::ShowMirror, "Screen, camera and PC Mode"),
        Section::Activity => (ShortcutAction::ShowActivity, "What was sent, received and captured"),
        _ => return None,
    })
}

/// Every command, in the order they show before anything is typed.
pub fn commands(
    now: &Situation,
    can_perform: impl Fn(ShortcutAction) -> bool,
    keys: impl Fn(ShortcutAction) -> Option<String>,
) -> Vec<SearchCommand> {
    use ShortcutAction::*;
    let shortcut = |a: ShortcutAction, title: &str, subtitle: &str| {
        // Words this bar has always known, beside those of the shortcut editor.
        let more = match a {
            ToggleMirror => "cast",
            TogglePcMode => "dex",
            ToggleCamera => "webcam video",
            ToggleClipboardSync => "autosync",
            _ => "",
        };
        let words = format!("{} {} {more}", a.title(), a.keywords().join(" "));
        SearchCommand::new(Act::Shortcut(a), title, subtitle, a.icon(), &words).keys(keys(a)).enabled(can_perform(a))
    };
    let own = |a: ShortcutAction, subtitle: &str| shortcut(a, a.title(), subtitle).quiet();
    let pick = |on: bool, yes: &'static str, no: &'static str| if on { yes } else { no };

    let mut list: Vec<SearchCommand> =
        Section::ALL.iter().filter_map(|s| page(*s).map(|(a, sub)| shortcut(a, s.title(), sub))).collect();
    list.extend([
        shortcut(ToggleMirror, pick(now.mirroring, "Stop mirroring", "Mirror the phone's screen"), "The phone in a window"),
        shortcut(TogglePcMode, pick(now.pc_mode_active, "Stop PC Mode", "Start PC Mode"), "The phone as a desktop"),
        shortcut(
            ToggleCamera,
            pick(now.camera_running, "Stop the phone's camera", "Show the phone's camera"),
            "Live picture in a window",
        ),
        SearchCommand::new(
            Act::Connect,
            pick(now.connected, "Disconnect", "Connect"),
            pick(now.connected, "End the link to the phone", "Start the link to the paired phone"),
            "link",
            "connect disconnect link tunnel",
        )
        .enabled(now.connected || now.has_paired_phone),
    ]);
    list.extend(now.other_phones.iter().map(|p| {
        let title = format!("Switch to {}", p.name);
        SearchCommand::new(Act::Phone(p.peer_id.clone()), &title, "Make it the phone in use", "smartphone", "change device")
            .keys(p.shortcut.and_then(&keys))
    }));
    list.extend([
        shortcut(PhoneSwitcher, "Phones", "Switch, rename, add or unpair"),
        SearchCommand::new(
            Act::Ring,
            pick(now.ringing, "Stop ringing", "Ring the phone"),
            pick(now.ringing, "The phone is ringing: silence it", "Make a sound to find it"),
            "ring_volume",
            "find lost sound silence",
        )
        .enabled(now.connected),
        SearchCommand::new(
            Act::SendToPhone,
            "Send a link or file to the phone",
            "Opens from a notification there",
            "upload_file",
            "share url upload",
        )
        .enabled(now.connected),
        SearchCommand::new(
            Act::RecentClips,
            "Recent clips",
            "What went over the clipboard in the last hour",
            "content_paste_search",
            "clipboard history copy paste",
        ),
        shortcut(
            ToggleClipboardSync,
            pick(now.clipboard_sync, "Turn clipboard sync off", "Turn clipboard sync on"),
            "Copies travel between this computer and the phone",
        ),
        shortcut(
            ToggleMount,
            pick(now.mounted, "Remove the phone from the file manager", "Show the phone in the file manager"),
            "Its files as a disk",
        ),
        shortcut(TakeScreenshot, "Take a screenshot of the phone", "Goes to this computer's clipboard"),
        shortcut(TogglePhoneScreenOff, "Phone screen on or off", "Mirroring goes on"),
        SearchCommand::new(Act::PairQr, "Add a phone", "Show a QR code for it to scan", "qr_code", "pair new another")
            .enabled(!now.pairing),
        SearchCommand::new(Act::PairCode, "Pair with a code", "Paste the code the phone shows", "password", "add new phone")
            .enabled(!now.pairing),
        own(ToggleCameraRecording, "Records the camera window"),
        own(ToggleScreenRecording, "Records the phone's screen"),
        own(ToggleWifi, "On the phone"),
        own(ToggleMobileData, "On the phone"),
        own(ToggleBluetooth, "On the phone"),
        own(ToggleDoNotDisturb, "On the phone"),
        own(CycleRinger, "On the phone"),
        own(ToggleLocation, "On the phone"),
        own(RefreshView, "Load this page again"),
        // Not on the Mac.
        own(MirrorFullscreen, "The phone's picture on the whole screen"),
        own(MirrorStats, "Numbers of the running stream"),
        own(MirrorKeyboardCapture, "While mirroring, or back to this computer"),
        shortcut(OpenSettings, "Settings", "Everything that can be changed"),
    ]);
    list.extend(SettingsPart::ALL.iter().map(|p| {
        let (sub, words) = (format!("Settings · {}", p.subtitle()), format!("settings preferences {}", p.keywords()));
        SearchCommand::new(Act::Settings(*p), p.title(), &sub, p.icon(), &words).quiet()
    }));
    let news = SearchCommand::new(
        Act::WhatsNew,
        "What's New",
        "What the last update brought",
        "auto_awesome",
        "changelog changes release notes version",
    );
    list.push(news.quiet());
    list.push(SearchCommand::new(Act::Quit, "Quit Conduit", "Disconnect and close the app", "close", "exit").quiet());
    list
}

/// Why a command that is off can't be used.
pub fn reason(command: &SearchCommand, connected: bool) -> &'static str {
    match command.act {
        Act::Connect => "Pair a phone first",
        Act::PairQr | Act::PairCode => "Pairing is already open",
        _ if connected => "Not possible right now",
        _ => "Connect the phone first",
    }
}

/// Commands that contain every word of `query`: titles that start with it first, then titles with a
/// word that does, then the rest. Without a query, everything but the quiet ones.
pub fn results<'a>(query: &str, commands: &'a [SearchCommand]) -> Vec<&'a SearchCommand> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return commands.iter().filter(|c| !c.quiet).collect();
    }
    let whole = words.join(" ");
    let rank = |c: &SearchCommand| {
        let title = c.title.to_lowercase();
        if title.starts_with(&whole) {
            return 0;
        }
        let parts: Vec<&str> = title.split(|ch: char| !ch.is_alphanumeric()).collect();
        if words.iter().all(|w| parts.iter().any(|p| p.starts_with(w))) {
            return 1;
        }
        if words.iter().all(|w| title.contains(w)) {
            2
        } else {
            3
        }
    };
    let mut hits: Vec<&SearchCommand> = commands.iter().filter(|c| words.iter().all(|w| c.haystack.contains(w))).collect();
    hits.sort_by_key(|c| rank(c));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::ShortcutScope;

    fn commands(change: impl Fn(&mut Situation)) -> Vec<SearchCommand> {
        let mut now = Situation::default();
        change(&mut now);
        let connected = now.connected;
        super::commands(
            &now,
            |a| a != ShortcutAction::ToggleMirror || connected,
            |a| a.default_combo().map(|c| c.display()),
        )
    }

    fn plain() -> Vec<SearchCommand> {
        commands(|_| {})
    }

    fn titles(query: &str, list: &[SearchCommand]) -> Vec<String> {
        results(query, list).iter().map(|c| c.title.clone()).collect()
    }

    fn first(query: &str) -> Option<String> {
        titles(query, &plain()).first().cloned()
    }

    fn phone(peer: &str, name: &str) -> OtherPhone {
        OtherPhone { peer_id: peer.into(), name: name.into(), shortcut: None }
    }

    #[test]
    fn pages_come_first_and_single_settings_wait_for_a_query() {
        let list = plain();
        let all = results("", &list);
        let pages: Vec<&str> = all.iter().take(6).map(|c| c.title.as_str()).collect();
        assert_eq!(pages, ["Home", "Files", "Apps", "Alerts", "Mirror & Camera", "Activity"]);
        assert_eq!(all[0].keys.as_deref(), Some("Ctrl+1"));
        assert!(!all.iter().any(|c| matches!(c.act, Act::Settings(_))));
        assert_eq!(results("   ", &list), all);
    }

    #[test]
    fn every_command_is_there_once() {
        let list = commands(|n| n.other_phones = vec![phone("a", "One"), phone("b", "One")]);
        for (i, c) in list.iter().enumerate() {
            assert!(list[i + 1..].iter().all(|o| o.act != c.act), "{:?}", c.act);
        }
    }

    #[test]
    fn every_app_action_is_reachable() {
        use ShortcutAction::*;
        // Opening the search from itself, focusing another field and hiding this window make no sense here;
        // "Go to Settings" is "Settings"; the numbered phones are the "Switch to …" lines.
        let left = |a: ShortcutAction| {
            matches!(a, OpenCommands | FocusSearch | ToggleWindow | ShowSettings) || a.phone_number().is_some()
        };
        let mut listed: Vec<ShortcutAction> =
            plain().iter().filter_map(|c| if let Act::Shortcut(a) = c.act { Some(a) } else { None }).collect();
        let mut wanted: Vec<ShortcutAction> =
            [ShortcutScope::AppNavigation, ShortcutScope::AppActions, ShortcutScope::Phones]
                .into_iter()
                .flat_map(ShortcutAction::in_scope)
                .filter(|a| !left(*a))
                .collect();
        listed.sort();
        wanted.sort();
        assert_eq!(listed, wanted);
    }

    #[test]
    fn every_part_of_settings_is_a_real_one() {
        let mut parts: Vec<&str> = SettingsPart::ALL.iter().map(|p| p.id()).collect();
        let mut panels = crate::ui::settings::PANELS.to_vec();
        parts.sort_unstable();
        panels.sort_unstable();
        assert_eq!(parts, panels);
    }

    #[test]
    fn the_best_title_wins() {
        assert_eq!(first("mirror").as_deref(), Some("Mirror & Camera"));
        assert_eq!(first("sett").as_deref(), Some("Settings"));
        assert_eq!(first("set up").as_deref(), Some("Set up the phone"));
        assert_eq!(titles("glass", &plain()), ["Wallpaper & Style"]);
        assert_eq!(first("add phone").as_deref(), Some("Add a phone"));
        assert_eq!(titles("Ctrl+M", &plain()), ["Mirror the phone's screen"]);
        assert!(titles("QUICK wifi", &plain()).is_empty(), "every word must be found");
        assert!(titles("Wi-Fi", &plain()).contains(&"Toggle Phone Wi-Fi".to_owned()));
        assert!(titles("nothing like this", &plain()).is_empty());
    }

    #[test]
    fn what_the_bar_had_before_is_still_found() {
        let list = commands(|n| n.other_phones = vec![phone("b", "Work")]);
        for (query, act) in [
            ("cast", Act::Shortcut(ShortcutAction::ToggleMirror)),
            ("scrcpy", Act::Shortcut(ShortcutAction::ToggleMirror)),
            ("dex", Act::Shortcut(ShortcutAction::TogglePcMode)),
            ("webcam", Act::Shortcut(ShortcutAction::ToggleCamera)),
            ("disconnect", Act::Connect),
            ("rename", Act::Shortcut(ShortcutAction::PhoneSwitcher)),
            ("work", Act::Phone("b".into())),
            ("qr", Act::PairQr),
            ("code", Act::PairCode),
            ("find lost", Act::Ring),
            ("autosync", Act::Shortcut(ShortcutAction::ToggleClipboardSync)),
            ("history", Act::RecentClips),
            ("connection", Act::Settings(SettingsPart::Connection)),
            ("firewall", Act::Settings(SettingsPart::Firewall)),
            ("changelog", Act::WhatsNew),
            ("exit", Act::Quit),
        ] {
            assert!(results(query, &list).iter().any(|c| c.act == act), "{query}");
        }
    }

    #[test]
    fn titles_follow_the_state() {
        let off = titles("", &plain());
        let list = commands(|n| {
            n.connected = true;
            n.mirroring = true;
            n.pc_mode_active = true;
            n.camera_running = true;
            n.ringing = true;
            n.mounted = true;
            n.clipboard_sync = true;
            n.other_phones = vec![OtherPhone { shortcut: Some(ShortcutAction::Phone2), ..phone("x", "Old phone") }];
        });
        let on = titles("", &list);
        for (a, b) in [
            ("Mirror the phone's screen", "Stop mirroring"),
            ("Start PC Mode", "Stop PC Mode"),
            ("Show the phone's camera", "Stop the phone's camera"),
            ("Ring the phone", "Stop ringing"),
            ("Connect", "Disconnect"),
            ("Show the phone in the file manager", "Remove the phone from the file manager"),
            ("Turn clipboard sync on", "Turn clipboard sync off"),
        ] {
            assert!(off.iter().any(|t| t == a) && !off.iter().any(|t| t == b), "{a}");
            assert!(on.iter().any(|t| t == b) && !on.iter().any(|t| t == a), "{b}");
        }
        let other = list.iter().find(|c| c.title == "Switch to Old phone").expect("the other phone");
        assert_eq!((other.act.clone(), other.keys.as_deref()), (Act::Phone("x".into()), Some("Alt+2")));
    }

    fn enabled(list: &[SearchCommand], act: Act) -> Option<bool> {
        list.iter().find(|c| c.act == act).map(|c| c.enabled)
    }

    #[test]
    fn what_cannot_be_done_is_listed_but_off() {
        let mirror = || Act::Shortcut(ShortcutAction::ToggleMirror);
        assert_eq!(enabled(&plain(), mirror()), Some(false));
        assert_eq!(enabled(&commands(|n| n.connected = true), mirror()), Some(true));
        assert_eq!(enabled(&plain(), Act::Ring), Some(false));
        assert_eq!(enabled(&plain(), Act::SendToPhone), Some(false));
        assert_eq!(enabled(&plain(), Act::Connect), Some(false));
        assert_eq!(enabled(&commands(|n| n.has_paired_phone = true), Act::Connect), Some(true));
        assert_eq!(enabled(&plain(), Act::PairQr), Some(true));
        assert_eq!(enabled(&commands(|n| n.pairing = true), Act::PairCode), Some(false));
    }

    #[test]
    fn what_is_off_says_why() {
        let list = plain();
        let why = |act: Act, connected| list.iter().find(|c| c.act == act).map(|c| reason(c, connected));
        assert_eq!(why(Act::Connect, false), Some("Pair a phone first"));
        assert_eq!(why(Act::PairQr, false), Some("Pairing is already open"));
        assert_eq!(why(Act::Ring, false), Some("Connect the phone first"));
        assert_eq!(why(Act::Shortcut(ShortcutAction::TogglePcMode), true), Some("Not possible right now"));
    }
}
