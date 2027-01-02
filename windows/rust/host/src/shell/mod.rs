//! What Conduit puts around its window: tray icon, global hotkeys, alert pop-ups, second launches, power, Focus,
//! the Windows media controls and the one generic toast.
//!
//! One thread owns a hidden window and every Win32 object here; the rest of the app only sends it work
//! ([`Shell`]) and gets [`Signal`]s back. Nothing in here logs, and alert text lives only as long as its pop-up.

pub mod chord;
pub mod explorer;
pub mod launch;
pub mod layout;
pub mod startup;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::Shell;

/// One identity for the taskbar, the toasts and (later) the installer's shortcut. The runner sets the same.
pub const APP_ID: &str = "Conduit.Windows";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Normal,
    /// "Do not disturb".
    Quiet,
    Presentation,
    FullScreen,
    Locked,
    Unknown,
}

/// `QUERY_USER_NOTIFICATION_STATE`; `do_not_disturb` comes from elsewhere, because that state knows only the first
/// hour after Windows was installed as quiet.
pub fn focus_of(state: i32, do_not_disturb: bool) -> Focus {
    match state {
        1 => Focus::Locked,
        4 => Focus::Presentation,
        // Busy (a full-screen app), Direct3D full screen, a full-screen Store app.
        2 | 3 | 7 => Focus::FullScreen,
        6 => Focus::Quiet,
        5 if do_not_disturb => Focus::Quiet,
        5 => Focus::Normal,
        _ => Focus::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Power {
    pub suspended: bool,
    pub on_battery: bool,
    /// `None`: no battery, or Windows doesn't know.
    pub percent: Option<u8>,
    pub kept_awake: bool,
}

/// `SYSTEM_POWER_STATUS`: 255 is "unknown", flag 128 "no battery".
pub fn battery_of(ac_line: u8, flag: u8, percent: u8) -> (bool, Option<u8>) {
    (ac_line == 0, (flag != 255 && flag & 128 == 0 && percent <= 100).then_some(percent))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    Play,
    Pause,
    Next,
    Previous,
    /// To this many milliseconds.
    Seek(i64),
}

/// What happened around the window. No `Debug` output of phone content: there is none in here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signal {
    /// An item of the tray menu.
    Menu(String),
    /// 0 left, 1 right, 2 middle.
    TrayClick(u8),
    Hotkey(String),
    /// Conduit was started again, with these (already filtered) arguments.
    Launch(Vec<String>),
    /// A task of the jump list.
    Task(String),
    /// "Send to > Conduit": paths as they came. Nothing is read or sent before the user says yes.
    Files(Vec<String>),
    /// A `conduit://open/…` link.
    Link(String),
    Overlay { id: String, action: String },
    Power(Power),
    Focus(Focus),
    Media(MediaKey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub action: String,
    pub chord: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub id: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub hotkeys: Vec<Hotkey>,
    pub menu: Vec<MenuItem>,
    pub connected: bool,
    /// No phone content.
    pub tooltip: String,
    pub badge: explorer::Badge,
    /// The jump list; empty takes it away, `None` leaves it as it is (it stays when Conduit ends).
    pub tasks: Option<Vec<explorer::Task>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub tray: bool,
    pub chords: Vec<String>,
    /// Actions whose chord is not valid or belongs to another program.
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopRight,
    BottomRight,
    TopCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Primary,
    Secondary,
    /// The small cross.
    Dismiss,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CardAction {
    pub id: String,
    pub label: String,
    pub kind: ActionKind,
}

/// 0xRRGGBB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    pub surface: u32,
    pub text: u32,
    pub muted: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub secondary: u32,
    pub on_secondary: u32,
    pub outline: u32,
}

/// One pop-up. Holds alert text: no `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub actions: Vec<CardAction>,
    /// `None`: stays until it is dismissed (a ringing call).
    pub timeout_ms: Option<u32>,
    pub corner: Corner,
    pub colors: Colors,
}

/// For the Windows media controls. No `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<Vec<u8>>,
    pub playing: bool,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    pub position_ms: Option<i64>,
    pub duration_ms: Option<i64>,
}

/// The only Windows notification Conduit can send. It is made from this alone: the Action Center keeps what a toast
/// says, so no function here takes a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenericToast {
    PhoneAlert,
    Call,
    TransferDone,
}

impl GenericToast {
    pub const ALL: [Self; 3] = [Self::PhoneAlert, Self::Call, Self::TransferDone];

    pub const fn text(self) -> &'static str {
        match self {
            Self::PhoneAlert => "New alert on your phone",
            Self::Call => "Incoming call on your phone",
            Self::TransferDone => "A file transfer finished",
        }
    }

    pub const fn tag(self) -> &'static str {
        match self {
            Self::PhoneAlert => "alert",
            Self::Call => "call",
            Self::TransferDone => "transfer",
        }
    }

    pub fn xml(self) -> String {
        format!("<toast><visual><binding template=\"ToastGeneric\"><text>Conduit</text><text>{}</text></binding></visual><audio silent=\"true\"/></toast>", self.text())
    }
}

/// Not Windows: nothing here exists.
#[cfg(not(windows))]
pub struct Shell;

#[cfg(not(windows))]
impl Shell {
    pub fn start(_: impl Fn(Signal) + Send + Sync + 'static) -> Option<Self> {
        None
    }
    pub fn configure(&self, _: Config) -> Report {
        Report::default()
    }
    pub fn show(&self, _: Card) -> bool {
        false
    }
    pub fn update(&self, _: Card) -> bool {
        false
    }
    pub fn dismiss(&self, _: Option<String>) {}
    pub fn keep_awake(&self, _: bool) {}
    pub fn state(&self) -> Option<(Power, Focus)> {
        None
    }
    pub fn now_playing(&self, _: Option<NowPlaying>) -> bool {
        false
    }
    pub fn toast(&self, _: GenericToast) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_notification_state_has_a_meaning() {
        let all: Vec<Focus> = (0..=8).map(|s| focus_of(s, false)).collect();
        use Focus::*;
        assert_eq!(all, [Unknown, Locked, FullScreen, FullScreen, Presentation, Normal, Quiet, FullScreen, Unknown]);
        assert_eq!(focus_of(5, true), Quiet);
        assert_eq!(focus_of(1, true), Locked);
    }

    #[test]
    fn a_battery_that_is_not_there_has_no_percent() {
        assert_eq!(battery_of(1, 128, 255), (false, None));
        assert_eq!(battery_of(0, 1, 80), (true, Some(80)));
        assert_eq!(battery_of(255, 255, 255), (false, None));
    }

    #[test]
    fn toasts_say_one_of_three_fixed_things() {
        for t in GenericToast::ALL {
            let xml = t.xml();
            assert!(xml.contains(t.text()) && xml.matches("<text>").count() == 2, "{xml}");
        }
    }
}
