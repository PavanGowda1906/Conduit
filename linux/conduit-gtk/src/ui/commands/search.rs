//! What "Search Everything" lists and in which order (port of `Helpers/CommandSearch.swift`): the
//! commands of the app as it is right now, why one is off, and which match what was typed. No GTK.

use crate::shortcuts::ShortcutAction;
use crate::ui::Section;
use conduit_scrcpy::continue_here;
use conduit_scrcpy::dial::{OwnCall, PhoneNumber};

/// The parts of the Settings window the search jumps to. The last five are not on the Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPart {
    Phones,
    PhoneSetup,
    ControlPc,
    WirelessMirroring,
    Look,
    Permissions,
    Alerts,
    Sharing,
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
    pub const ALL: [SettingsPart; 18] = {
        use SettingsPart::*;
        [
            Phones, PhoneSetup, ControlPc, WirelessMirroring, Look, Permissions, Alerts, Sharing, Mirror, PcMode, Shortcuts, Tools,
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
            SettingsPart::Alerts => "alerts",
            SettingsPart::Sharing => "clipboard_autosync",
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
            SettingsPart::Phones => "Your phones",
            SettingsPart::PhoneSetup => "Set up your phone",
            SettingsPart::ControlPc => "Let this phone control this computer",
            SettingsPart::WirelessMirroring => "Screen over Wi-Fi",
            SettingsPart::Look => "Theme and look",
            SettingsPart::Permissions => "What the phone reports",
            SettingsPart::Alerts => "Alerts and calls",
            SettingsPart::Sharing => "Clipboard and files",
            SettingsPart::Mirror => "Mirror settings",
            SettingsPart::Picture => "Picture quality",
            SettingsPart::PcMode => "PC Mode settings",
            SettingsPart::Shortcuts => "Keyboard shortcuts",
            SettingsPart::Tools => "Tool paths",
            SettingsPart::About => "About Conduit",
            SettingsPart::Connection => "Connect over",
            SettingsPart::Font => "Interface font",
            SettingsPart::Computer => "What works here",
            SettingsPart::Firewall => "Firewall",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            SettingsPart::Phones => "Pair, switch, unpair, connection mode",
            SettingsPart::PhoneSetup => "Everything the phone needs, in one go",
            SettingsPart::ControlPc => "Use the phone as touchpad and keyboard",
            SettingsPart::WirelessMirroring => "The phone's screen and PC Mode without the cable",
            SettingsPart::Look => "Light and dark, colours, wallpaper",
            SettingsPart::Permissions => "What Conduit may do on the phone",
            SettingsPart::Alerts => "What shows here, and how",
            SettingsPart::Sharing => "What is copied, and phone screenshots",
            SettingsPart::Mirror => "Game controllers and numbers over the picture",
            SettingsPart::Picture => "Size, smoothness, the phone's own screen meanwhile",
            SettingsPart::PcMode => "Desktop size, mouse buttons, what happens at the end",
            SettingsPart::Shortcuts => "See and change every shortcut",
            SettingsPart::Tools => "adb and scrcpy on this computer",
            SettingsPart::About => "Version and what's new",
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
            SettingsPart::Alerts => "notifications",
            SettingsPart::Sharing => "content_paste",
            SettingsPart::Mirror => "sports_esports",
            SettingsPart::Picture => "tune",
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
            SettingsPart::Phones => "phones and connection device pairing unpair usb wifi bluetooth router lan auto connect",
            SettingsPart::PhoneSetup => "permissions grant automatic accessibility notification access",
            SettingsPart::ControlPc => "remote pc touchpad trackpad keyboard media screen",
            SettingsPart::WirelessMirroring => "wireless mirroring scrcpy adb 5555 arm disarm wireless debugging",
            SettingsPart::Look => "wallpaper & style theme appearance dark mode light mode night accent monet liquid glass now playing transparency tint seed dynamic",
            SettingsPart::Permissions => "phone permissions notification access all files access battery restricted settings",
            SettingsPart::Alerts => "preferences notifications toast sensitive privacy incoming call",
            SettingsPart::Sharing => "auto sync clipboard copy paste screenshot handoff",
            SettingsPart::Mirror => "game mode controller gamepad joystick stream numbers latency delay",
            SettingsPart::Picture => "mirror fps frame rate bit rate bitrate preset resolution camera webcam stay awake screen off",
            SettingsPart::PcMode => "desktop samsung dex resolution density text and window size monocle master stack tiling arrange windows true mouse right click keep apps running",
            SettingsPart::Shortcuts => "hotkey keys rebind",
            SettingsPart::Tools => "local tools adb scrcpy path version",
            SettingsPart::About => "version update licence privacy",
            SettingsPart::Connection => "connection mode usb cable wifi route transport",
            SettingsPart::Font => "typeface text letters inter",
            SettingsPart::Computer => "this computer login startup health install tray keyring fuse webcam",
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
    /// Moves the app that is open on the phone to this computer.
    ContinueHere,
    /// Asks for the number.
    CallNumber,
    /// The same, with the number that was typed filled in.
    Call(PhoneNumber),
    RecentClips,
    WhatsNew,
    Help,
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
    /// adb reaches the phone, so a running app can be moved.
    pub can_continue_here: bool,
    /// A running app would start over in a window: the whole screen is shown instead.
    pub keeps_apps: bool,
    /// What everything that goes through adb waits for, in a few words.
    pub adb_waits: Option<&'static str>,
    pub other_phones: Vec<OtherPhone>,
}

fn page(s: Section) -> Option<(ShortcutAction, &'static str)> {
    Some(match s {
        Section::Home => (ShortcutAction::ShowHome, "The phone at a glance"),
        Section::Files => (ShortcutAction::ShowFiles, "Browse, search, upload and download"),
        Section::Apps => (ShortcutAction::ShowApps, "Open, install and remove the phone's apps"),
        Section::Alerts => (ShortcutAction::ShowAlerts, "The phone's notifications"),
        Section::Mirror => (ShortcutAction::ShowMirror, "The phone's screen, PC Mode and camera"),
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
        // Everyday words, and those these things had before, beside the shortcut editor's.
        let more = match a {
            ShowHome => "start overview music player now playing quick controls battery",
            ShowFiles => "photos pictures videos music documents downloads folder upload send",
            ShowApps => "apk install app file uninstall remove games",
            ShowAlerts => "sms text message messages otp code whatsapp chat",
            ShowMirror => "mirror & camera phone screen",
            ToggleMirror => "mirror mirroring cast share display control",
            TogglePcMode => "start open samsung dex desktop mode windows taskbar",
            ToggleCamera => "webcam video photo",
            ToggleClipboardSync => "autosync",
            ToggleMount => "eject unmount folder disk drive usb file explorer nautilus dolphin",
            CycleRinger => "volume silent mute vibrate loud",
            PhoneSwitcher => "pair connection",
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
        shortcut(ToggleMirror, pick(now.mirroring, "Close phone screen", "Phone screen"), "See and use it here"),
        SearchCommand::new(
            Act::ContinueHere,
            continue_here::TITLE,
            if now.keeps_apps { continue_here::WHOLE_SCREEN_LINE } else { continue_here::DETAIL },
            "open_in_new",
            "handoff hand off take over resume move open app window phone",
        )
        .enabled(now.can_continue_here),
        shortcut(TogglePcMode, pick(now.pc_mode_active, "Close PC Mode", "PC Mode"), "Phone apps on a desktop"),
        shortcut(ToggleCamera, pick(now.camera_running, "Close phone camera", "Phone camera"), "As a picture or webcam"),
        SearchCommand::new(
            Act::Connect,
            pick(now.connected, "Disconnect", "Connect"),
            pick(now.connected, "Until you connect again", "Look for the paired phone"),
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
        shortcut(PhoneSwitcher, "Phones", "Switch, rename or unpair"),
        SearchCommand::new(
            Act::Ring,
            pick(now.ringing, "Stop ringing", "Ring phone"),
            pick(now.ringing, "The phone is ringing", "Find it by its sound"),
            "ring_volume",
            "find my phone lost where is locate make a sound silence",
        )
        .enabled(now.connected),
        SearchCommand::new(
            Act::SendToPhone,
            "Send to phone",
            "A file or a link",
            "upload_file",
            "share url upload push photo",
        )
        .enabled(now.connected),
        SearchCommand::new(Act::CallNumber, OwnCall::TITLE, "By name or number", "call", "dial telephone phone ring up contacts people")
            .enabled(now.connected),
        SearchCommand::new(
            Act::RecentClips,
            "Recent clips",
            "What went over the clipboard in the last hour",
            "content_paste_search",
            "clipboard history copy paste push pull",
        ),
        shortcut(
            ToggleClipboardSync,
            pick(now.clipboard_sync, "Turn the shared clipboard off", "Turn the shared clipboard on"),
            "Copies travel between this computer and the phone",
        ),
        shortcut(
            ToggleMount,
            pick(now.mounted, "Hide from Files", "Show in Files"),
            "The phone as a folder",
        ),
        shortcut(TakeScreenshot, "Take a screenshot of the phone", "Goes to this computer's clipboard"),
        shortcut(TogglePhoneScreenOff, "Phone screen on or off", "Mirroring goes on"),
        SearchCommand::new(Act::PairQr, "Pair a phone", "Show a QR code for it to scan", "qr_code", "add new another")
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
        own(MirrorStats, "Numbers over the running picture"),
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
    list.push(SearchCommand::new(
        Act::Help,
        "Help",
        "When something doesn't work, and how things are done",
        "help",
        "problem trouble not working doesn't connect support question manual how to language english",
    ));
    list.push(SearchCommand::new(Act::Quit, "Quit Conduit", "Disconnect and close the app", "close", "exit").quiet());
    list
}

/// Why a command that is off can't be used.
pub fn reason(command: &SearchCommand, now: &Situation) -> &'static str {
    use ShortcutAction::*;
    let by_adb = matches!(
        command.act,
        Act::Shortcut(
            TogglePcMode | TakeScreenshot | TogglePhoneScreenOff | ToggleWifi | ToggleMobileData | ToggleBluetooth | ToggleDoNotDisturb
                | CycleRinger | ToggleLocation
        )
    );
    match command.act {
        Act::Connect => "Pair a phone first",
        Act::PairQr | Act::PairCode => "Pairing is already open",
        _ if !now.connected => "Connect the phone first",
        _ if by_adb || command.act == Act::ContinueHere => now.adb_waits.unwrap_or("Not possible right now"),
        _ => "Not possible right now",
    }
}

/// Commands that contain every word of `query`: the title itself first, titles that start with it, then titles with a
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
        if title == whole {
            return 0;
        }
        if title.starts_with(&whole) {
            return 1;
        }
        let parts: Vec<&str> = title.split(|ch: char| !ch.is_alphanumeric()).collect();
        if words.iter().all(|w| parts.iter().any(|p| p.starts_with(w))) {
            return 2;
        }
        if words.iter().all(|w| title.contains(w)) {
            3
        } else {
            4
        }
    };
    let mut hits: Vec<&SearchCommand> = commands.iter().filter(|c| words.iter().all(|w| c.haystack.contains(w))).collect();
    hits.sort_by_key(|c| rank(c));
    hits
}

/// The line for a phone number that was typed. It goes last: "5555" may be meant for something else.
pub fn call_line(query: &str, commands: &[SearchCommand]) -> Option<SearchCommand> {
    let number = PhoneNumber::parse(query)?;
    let title = format!("Call {}", number.shown());
    let on = commands.iter().any(|c| c.act == Act::CallNumber && c.enabled);
    Some(SearchCommand::new(Act::Call(number), &title, OwnCall::DETAIL, "call", "").enabled(on))
}

/// How many letters differ, at most.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let here = (before + usize::from(x != *y)).min(row[j] + 1).min(row[j + 1] + 1);
            before = std::mem::replace(&mut row[j + 1], here);
        }
    }
    row[b.len()]
}

/// Whether `word` is a slip of the finger away from `known`, or from how `known` begins.
fn resembles(word: &str, known: &str) -> bool {
    let n = word.chars().count();
    let begin: String = known.chars().take(n).collect();
    let slips = if n < 4 { 0 } else if n < 7 { 1 } else { 2 };
    distance(word, known).min(distance(word, &begin)) <= slips
}

/// What comes closest when nothing has every word: three at most, and always Help.
pub fn closest<'a>(query: &str, commands: &'a [SearchCommand]) -> Vec<&'a SearchCommand> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split(|ch: char| !ch.is_alphanumeric()).filter(|w| w.chars().count() > 2).collect();
    let score = |c: &SearchCommand| -> usize {
        let has = |text: &str, w: &str| text.split(|ch: char| !ch.is_alphanumeric()).any(|k| k == w || resembles(w, k));
        let title = c.title.to_lowercase();
        words.iter().map(|w| if has(&title, w) { 3 } else { usize::from(has(&c.haystack, w)) }).sum()
    };
    let help = commands.iter().filter(|c| c.act == Act::Help);
    let mut near: Vec<(usize, &SearchCommand)> =
        commands.iter().filter(|c| c.act != Act::Help).map(|c| (score(c), c)).filter(|(n, _)| *n > 0).collect();
    near.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    near.into_iter().take(3).map(|(_, c)| c).chain(help).collect()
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
        assert_eq!(pages, Section::ALL.map(Section::title));
        assert_eq!(all[0].keys.as_deref(), Some("Ctrl+1"));
        assert!(!all.iter().any(|c| matches!(c.act, Act::Settings(_))));
        assert_eq!(results("   ", &list), all);
    }

    #[test]
    fn a_typed_number_is_there_to_be_called() {
        let on = commands(|n| n.connected = true);
        let line = |q: &str, l: &[SearchCommand]| call_line(q, l).map(|c| (c.title, c.enabled));
        assert_eq!(line(" +49 30 1234567 ", &on), Some(("Call +49 30 1234567".to_owned(), true)));
        assert_eq!(line("0301234567", &plain()), Some(("Call 0301234567".to_owned(), false)), "no phone");
        assert_eq!(line("31.12.2026", &on), None);
        assert_eq!(line("camera", &on), None);
        assert!(!titles("5555", &on).is_empty());
        assert_eq!(titles("dial", &on).first().map(String::as_str), Some("Call a number"));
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
        use crate::ui::settings::{INDEX, PANELS};
        let parts: Vec<&str> = SettingsPart::ALL.iter().map(|p| p.id()).collect();
        assert!(PANELS.iter().all(|p| parts.contains(p)));
        for id in parts {
            assert!(PANELS.contains(&id) || INDEX.iter().any(|e| e.id == id), "{id}");
        }
    }

    #[test]
    fn the_best_title_wins() {
        assert_eq!(first("mirror").as_deref(), Some(Section::Mirror.title()));
        assert_eq!(first("sett").as_deref(), Some("Settings"));
        assert_eq!(first("set up").as_deref(), Some("Set up your phone"));
        assert_eq!(titles("glass", &plain()), ["Theme and look"]);
        assert_eq!(first("add phone").as_deref(), Some("Pair a phone"));
        assert_eq!(titles("Ctrl+M", &plain()), ["Phone screen"]);
        assert!(titles("QUICK wifi", &plain()).is_empty(), "every word must be found");
        assert!(titles("Wi-Fi", &plain()).contains(&"Phone's Wi-Fi on or off".to_owned()));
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
            ("Phone screen", "Close phone screen"),
            ("PC Mode", "Close PC Mode"),
            ("Phone camera", "Close phone camera"),
            ("Ring phone", "Stop ringing"),
            ("Connect", "Disconnect"),
            ("Show in Files", "Hide from Files"),
            ("Turn the shared clipboard on", "Turn the shared clipboard off"),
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
        let why = |act: Act, now: &Situation| list.iter().find(|c| c.act == act).map(|c| reason(c, now));
        let (away, mut here) = (Situation::default(), Situation { connected: true, ..Default::default() });
        assert_eq!(why(Act::Connect, &away), Some("Pair a phone first"));
        assert_eq!(why(Act::PairQr, &away), Some("Pairing is already open"));
        assert_eq!(why(Act::Ring, &away), Some("Connect the phone first"));
        // The next step, not that there is one.
        here.adb_waits = Some("Plug in the cable once");
        for a in [ShortcutAction::TogglePcMode, ShortcutAction::TakeScreenshot, ShortcutAction::CycleRinger] {
            assert_eq!(why(Act::Shortcut(a), &here), Some("Plug in the cable once"));
            assert_eq!(why(Act::Shortcut(a), &away), Some("Connect the phone first"));
        }
        assert_eq!(why(Act::Shortcut(ShortcutAction::MirrorStats), &here), Some("Not possible right now"));
    }

    #[test]
    fn everyday_words_lead_somewhere() {
        use ShortcutAction::*;
        let list = plain();
        for (query, act) in [
            ("photos", Act::Shortcut(ShowFiles)),
            ("music", Act::Shortcut(ShowHome)),
            ("dark mode", Act::Settings(SettingsPart::Look)),
            ("find my phone", Act::Ring),
            ("sms", Act::Shortcut(ShowAlerts)),
            ("text message", Act::Shortcut(ShowAlerts)),
            ("volume", Act::Shortcut(CycleRinger)),
            ("language", Act::Help),
            ("samsung dex", Act::Shortcut(TogglePcMode)),
            ("desktop", Act::Shortcut(TogglePcMode)),
            ("webcam", Act::Shortcut(ToggleCamera)),
            ("help", Act::Help),
            ("apk", Act::Shortcut(ShowApps)),
            ("mount", Act::Shortcut(ToggleMount)),
            ("eject", Act::Shortcut(ToggleMount)),
            ("handoff", Act::Settings(SettingsPart::Sharing)),
            ("density", Act::Settings(SettingsPart::PcMode)),
            ("monocle", Act::Settings(SettingsPart::PcMode)),
            ("mirror", Act::Shortcut(ToggleMirror)),
        ] {
            assert!(results(query, &list).iter().any(|c| c.act == act), "{query}");
        }
        for (query, first) in [("photos", "Files"), ("find my phone", "Ring phone"), ("dark mode", "Theme and look"), ("help", "Help"), ("samsung dex", "PC Mode"), ("sms", "Alerts")] {
            assert_eq!(titles(query, &list).first().map(String::as_str), Some(first), "{query}");
        }
    }

    #[test]
    fn nothing_found_still_leads_on() {
        let list = plain();
        let near = |q: &str| closest(q, &list).iter().map(|c| c.title.clone()).collect::<Vec<_>>();
        assert_eq!(near("camra")[0], "Phone camera");
        assert_eq!(near("setings")[0], "Settings");
        assert_eq!(near("bluetoth headset")[0], ShortcutAction::ToggleBluetooth.title());
        for q in ["qqqq", "camra", "the of", ""] {
            let hits = near(q);
            assert!(hits.last().is_some_and(|t| t == "Help") && hits.len() <= 4, "{q}: {hits:?}");
        }
        assert_eq!(near("qqqq"), ["Help"]);
    }
}
