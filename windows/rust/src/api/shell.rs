//! What is around the window: tray, hotkeys, alert pop-ups, second launches, power, Focus, the Windows media controls
//! and the generic toast (see `conduit_host::shell`). Alert text only passes through; nothing here is logged.

use crate::frb_generated::StreamSink;
use conduit_host::shell::explorer::{Badge, Task};
use conduit_host::shell as host;
use std::sync::{Arc, Mutex};

static SHELL: Mutex<Option<Arc<host::Shell>>> = Mutex::new(None);

fn shell() -> Option<Arc<host::Shell>> {
    SHELL.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellSignalKind {
    /// `text`: the id of the tray menu's item.
    Menu,
    /// `number`: 0 left, 1 right, 2 middle.
    TrayClick,
    /// `text`: the action.
    Hotkey,
    /// Started again; `args` is already filtered.
    Launch,
    /// A task of the jump list.
    Task,
    /// Files sent from Explorer, in `args`.
    Files,
    /// `text`: a `conduit://open/…` link.
    Link,
    /// `text`: the pop-up, `action`: what was clicked.
    Overlay,
    Power,
    Focus,
    MediaPlay,
    MediaPause,
    MediaNext,
    MediaPrevious,
    /// `number`: to this many milliseconds.
    MediaSeek,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusKind {
    Normal,
    Quiet,
    Presentation,
    FullScreen,
    Locked,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerInfo {
    pub suspended: bool,
    pub on_battery: bool,
    pub percent: Option<u8>,
    pub kept_awake: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSignal {
    pub kind: ShellSignalKind,
    pub text: String,
    pub action: String,
    pub args: Vec<String>,
    pub number: i64,
    pub power: Option<PowerInfo>,
    pub focus: Option<FocusKind>,
}

fn focus(f: host::Focus) -> FocusKind {
    match f {
        host::Focus::Normal => FocusKind::Normal,
        host::Focus::Quiet => FocusKind::Quiet,
        host::Focus::Presentation => FocusKind::Presentation,
        host::Focus::FullScreen => FocusKind::FullScreen,
        host::Focus::Locked => FocusKind::Locked,
        host::Focus::Unknown => FocusKind::Unknown,
    }
}

fn power(p: host::Power) -> PowerInfo {
    PowerInfo { suspended: p.suspended, on_battery: p.on_battery, percent: p.percent, kept_awake: p.kept_awake }
}

pub(crate) fn signal(s: host::Signal) -> ShellSignal {
    use host::{MediaKey, Signal};
    use ShellSignalKind as K;
    let mut out = ShellSignal { kind: K::Menu, text: String::new(), action: String::new(), args: Vec::new(), number: 0, power: None, focus: None };
    out.kind = match s {
        Signal::Menu(id) => {
            out.text = id;
            K::Menu
        }
        Signal::TrayClick(b) => {
            out.number = b.into();
            K::TrayClick
        }
        Signal::Hotkey(a) => {
            out.text = a;
            K::Hotkey
        }
        Signal::Launch(args) => {
            out.args = args;
            K::Launch
        }
        Signal::Task(t) => {
            out.text = t;
            K::Task
        }
        Signal::Files(f) => {
            out.args = f;
            K::Files
        }
        Signal::Link(l) => {
            out.text = l;
            K::Link
        }
        Signal::Overlay { id, action } => {
            (out.text, out.action) = (id, action);
            K::Overlay
        }
        Signal::Power(p) => {
            out.power = Some(power(p));
            K::Power
        }
        Signal::Focus(f) => {
            out.focus = Some(focus(f));
            K::Focus
        }
        Signal::Media(MediaKey::Play) => K::MediaPlay,
        Signal::Media(MediaKey::Pause) => K::MediaPause,
        Signal::Media(MediaKey::Next) => K::MediaNext,
        Signal::Media(MediaKey::Previous) => K::MediaPrevious,
        Signal::Media(MediaKey::Seek(ms)) => {
            out.number = ms;
            K::MediaSeek
        }
    };
    out
}

/// Starts it, in place of an earlier one. The first things on `sink` are the power and Focus state; a stream that ends
/// at once means Windows refused.
pub fn shell_start(sink: StreamSink<ShellSignal>) {
    shell_stop();
    let sink = Arc::new(sink);
    let out = Arc::clone(&sink);
    let Some(new) = host::Shell::start(move |s| {
        let _ = out.add(signal(s));
    }) else {
        return;
    };
    let now = new.state();
    *SHELL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(new));
    if let Some((p, f)) = now {
        let _ = sink.add(signal(host::Signal::Power(p)));
        let _ = sink.add(signal(host::Signal::Focus(f)));
    }
}

/// Takes the icon, the pop-ups, the hotkeys and our toasts away.
pub fn shell_stop() {
    let old = SHELL.lock().unwrap_or_else(|e| e.into_inner()).take();
    drop(old);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellHotkey {
    pub action: String,
    pub chord: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellMenuItem {
    pub id: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellReport {
    pub tray: bool,
    pub chords: Vec<String>,
    /// Actions whose chord is not valid or belongs to another program.
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarBadge {
    None,
    Connected,
    Searching,
    Problem,
}

/// `tooltip` holds no phone content.
pub fn shell_configure(
    hotkeys: Vec<ShellHotkey>,
    menu: Vec<ShellMenuItem>,
    connected: bool,
    tooltip: String,
    badge: TaskbarBadge,
    tasks: Vec<ShellMenuItem>,
) -> ShellReport {
    let config = host::Config {
        hotkeys: hotkeys.into_iter().map(|h| host::Hotkey { action: h.action, chord: h.chord }).collect(),
        menu: menu.into_iter().map(|m| host::MenuItem { id: m.id, label: m.label, enabled: m.enabled }).collect(),
        connected,
        tooltip,
        badge: match badge {
            TaskbarBadge::None => Badge::None,
            TaskbarBadge::Connected => Badge::Connected,
            TaskbarBadge::Searching => Badge::Searching,
            TaskbarBadge::Problem => Badge::Problem,
        },
        tasks: Some(tasks.into_iter().map(|t| Task { id: t.id, label: t.label }).collect()),
    };
    let r = shell().map(|s| s.configure(config)).unwrap_or_default();
    ShellReport { tray: r.tray, chords: r.chords, failed: r.failed }
}

/// Whether Windows really starts this copy of Conduit at login.
pub fn startup_enabled() -> bool {
    host::startup::enabled(host::startup::NAME)
}

pub fn set_startup(on: bool) -> bool {
    host::startup::set(host::startup::NAME, on)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardCorner {
    TopRight,
    BottomRight,
    TopCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardActionKind {
    Primary,
    Secondary,
    Dismiss,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CardAction {
    pub id: String,
    pub label: String,
    pub kind: CardActionKind,
}

/// 0xRRGGBB each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardColors {
    pub surface: u32,
    pub text: u32,
    pub muted: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub secondary: u32,
    pub on_secondary: u32,
    pub outline: u32,
}

/// One pop-up. Alert text: no `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct OverlayCard {
    pub id: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub actions: Vec<CardAction>,
    /// `None`: until it is dismissed.
    pub timeout_ms: Option<u32>,
    pub corner: CardCorner,
    pub colors: CardColors,
}

fn card(c: OverlayCard) -> host::Card {
    let k = c.colors;
    host::Card {
        id: c.id,
        app: c.app,
        title: c.title,
        body: c.body,
        actions: c
            .actions
            .into_iter()
            .map(|a| host::CardAction {
                id: a.id,
                label: a.label,
                kind: match a.kind {
                    CardActionKind::Primary => host::ActionKind::Primary,
                    CardActionKind::Secondary => host::ActionKind::Secondary,
                    CardActionKind::Dismiss => host::ActionKind::Dismiss,
                },
            })
            .collect(),
        timeout_ms: c.timeout_ms,
        corner: match c.corner {
            CardCorner::TopRight => host::Corner::TopRight,
            CardCorner::BottomRight => host::Corner::BottomRight,
            CardCorner::TopCenter => host::Corner::TopCenter,
        },
        colors: host::Colors {
            surface: k.surface,
            text: k.text,
            muted: k.muted,
            primary: k.primary,
            on_primary: k.on_primary,
            secondary: k.secondary,
            on_secondary: k.on_secondary,
            outline: k.outline,
        },
    }
}

/// `false`: it could not be shown.
pub fn overlay_show(spec: OverlayCard) -> bool {
    shell().is_some_and(|s| s.show(card(spec)))
}

/// `false`: it is no longer on the screen.
pub fn overlay_update(spec: OverlayCard) -> bool {
    shell().is_some_and(|s| s.update(card(spec)))
}

/// One, or all with `None`.
pub fn overlay_dismiss(id: Option<String>) {
    if let Some(s) = shell() {
        s.dismiss(id);
    }
}

/// Keeps the PC (not its screen) awake. Only while something of the phone is shown.
pub fn shell_keep_awake(on: bool) {
    if let Some(s) = shell() {
        s.keep_awake(on);
    }
}

/// For the Windows media controls. No `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct ShellNowPlaying {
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

/// `None` takes Conduit out of the media controls.
pub fn shell_now_playing(media: Option<ShellNowPlaying>) -> bool {
    shell().is_some_and(|s| {
        s.now_playing(media.map(|m| host::NowPlaying {
            title: m.title,
            artist: m.artist,
            album: m.album,
            artwork: m.artwork,
            playing: m.playing,
            can_next: m.can_next,
            can_previous: m.can_previous,
            can_seek: m.can_seek,
            position_ms: m.position_ms,
            duration_ms: m.duration_ms,
        }))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    PhoneAlert,
    Call,
    TransferDone,
}

/// One of three fixed texts: the Action Center keeps what a toast says.
pub fn shell_toast(kind: ToastKind) -> bool {
    let kind = match kind {
        ToastKind::PhoneAlert => host::GenericToast::PhoneAlert,
        ToastKind::Call => host::GenericToast::Call,
        ToastKind::TransferDone => host::GenericToast::TransferDone,
    };
    shell().is_some_and(|s| s.toast(kind))
}
