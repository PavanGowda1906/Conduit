//! The vetted phone shell command builders: the only place in the Linux port where a string for
//! the phone's `sh` is assembled (port of Helpers/PhoneShellCommand.swift, PhoneSystemControls'
//! commands and PhoneAppCommands.swift).
//!
//! `adb shell` joins its arguments into one string that the phone's `sh` parses, so every value
//! placed in a command is a validated integer, a validated package / component name, or a
//! constant. Free text never reaches these builders. As a second line of defence every word is
//! rendered with POSIX single quoting unless it only holds `[A-Za-z0-9_./:=,@%+-]`; the few
//! pipelines (`grep -E` filters) are compile-time constants ([`Token::Raw`]).
//!
//! Window-manager commands call `cmd activity` / `cmd window` directly: the `am` wrapper script
//! costs about 30 ms per call on the phone.

use conduit_adb::ShellLine;

use crate::dial::PhoneNumber;
use crate::names;
use crate::system::{RingerMode, SystemToggle};
use crate::tasks::{snapshot, DisplayWindowingMode, PixelRect};

/// Apps page details sheet and App Windows: `dumpsys package`, sizes, force stop, clear cache.
pub mod apps;
pub mod call_handover;
mod levels;
mod double_tap;
mod front;
pub mod hand_over;
pub mod phone_ready;
pub mod phone_setup;
mod screen;
pub mod stays_allowed;
pub use double_tap::{give_back_double_tap, hold_double_tap, read_double_tap};
pub use front::{app_in_front, dismiss_lock_screen, home_in_front, open_apps, undo_home_lock, user_state, watch_front};
pub use levels::{
    adaptive_brightness_get, adaptive_brightness_on, adaptive_was_on, brightness_get, set_brightness, set_media_volume, set_media_volume_legacy, MAX_BRIGHTNESS,
};
pub use screen::{
    display_power_off, display_power_on_legacy, display_power_reset, light_screen, wake_up,
    DISPLAY_POWER_TIMEOUT, LIGHT_SCREEN_TIMEOUT,
};

/// A builder refused a value.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShellError {
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
}

/// One piece of a phone command line.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    /// An argument: quoted on rendering unless it is plainly safe.
    Word(String),
    /// `;` between two commands of one batch.
    Sep,
    /// A constant pipeline fragment, emitted verbatim. Only `&'static str` from this module.
    Raw(&'static str),
}

/// A phone shell command built from vetted pieces. Render with [`ShellCommand::to_shell_line`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellCommand {
    tokens: Vec<Token>,
}

impl ShellCommand {
    fn words<I, S>(words: I) -> ShellCommand
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        ShellCommand {
            tokens: words.into_iter().map(|w| Token::Word(w.into())).collect(),
        }
    }

    pub(crate) fn raw(text: &'static str) -> ShellCommand {
        ShellCommand {
            tokens: vec![Token::Raw(text)],
        }
    }

    fn push(&mut self, word: impl Into<String>) {
        self.tokens.push(Token::Word(word.into()));
    }

    /// `self ; next`.
    fn then(mut self, next: ShellCommand) -> ShellCommand {
        self.tokens.push(Token::Sep);
        self.tokens.extend(next.tokens);
        self
    }

    /// The command line the phone's `sh` runs.
    pub fn render(&self) -> String {
        let parts: Vec<String> = self
            .tokens
            .iter()
            .map(|t| match t {
                Token::Word(w) => quote(w),
                Token::Sep => ";".to_string(),
                Token::Raw(r) => (*r).to_string(),
            })
            .collect();
        parts.join(" ")
    }

    /// The vetted line for [`conduit_adb::Adb::shell`].
    pub fn to_shell_line(&self) -> ShellLine {
        ShellLine::vetted(self.render())
    }

    /// The words of a single plain command (no separators or pipelines), for tests and for
    /// callers that pass them as separate `adb shell` arguments.
    pub fn argv(&self) -> Option<Vec<&str>> {
        self.tokens
            .iter()
            .map(|t| match t {
                Token::Word(w) => Some(w.as_str()),
                Token::Sep | Token::Raw(_) => None,
            })
            .collect()
    }
}

fn is_plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_./:=,@%+-".contains(c)
}

/// POSIX single quoting: plain words stay as they are, everything else becomes `'...'` with each
/// `'` written as `'\''`.
pub fn quote(word: &str) -> String {
    if !word.is_empty() && word.chars().all(is_plain) {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// Global settings PC Mode may change, each journaled and restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GlobalSetting {
    EnableFreeformSupport,
    /// Forces system decorations (and vivo's launcher) onto every public display. vivo's launcher
    /// crash-loops on such a display larger than 1080p, so PC Mode turns this off.
    ForceDesktopModeOnExternalDisplays,
    /// Developer options' "Force activities to be resizable": apps that refuse to be resized open as
    /// windows too.
    ForceResizableActivities,
}

impl GlobalSetting {
    pub const ALL: [GlobalSetting; 3] = [
        GlobalSetting::EnableFreeformSupport,
        GlobalSetting::ForceDesktopModeOnExternalDisplays,
        GlobalSetting::ForceResizableActivities,
    ];

    pub fn key(self) -> &'static str {
        match self {
            GlobalSetting::EnableFreeformSupport => "enable_freeform_support",
            GlobalSetting::ForceDesktopModeOnExternalDisplays => {
                "force_desktop_mode_on_external_displays"
            }
            GlobalSetting::ForceResizableActivities => "force_resizable_activities",
        }
    }

    pub fn from_key(key: &str) -> Option<GlobalSetting> {
        GlobalSetting::ALL.into_iter().find(|s| s.key() == key)
    }
}

/// Android `KeyEvent` codes sent with `input keyevent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavigationKey {
    Home = 3,
    Back = 4,
    VolumeUp = 24,
    VolumeDown = 25,
    /// KEYCODE_APP_SWITCH: Recents.
    AppSwitch = 187,
}

impl NavigationKey {
    pub fn code(self) -> u32 {
        self as u32
    }

    pub fn title(self) -> &'static str {
        match self {
            NavigationKey::Back => "Back",
            NavigationKey::Home => "Home",
            NavigationKey::AppSwitch => "Recents",
            NavigationKey::VolumeUp | NavigationKey::VolumeDown => "Volume",
        }
    }
}

/// A window `raise` brings forward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaiseTarget {
    /// Launcher activity of the app, or the task's base activity when it has none.
    pub component: String,
    pub task_id: u32,
    /// Where the window was before it was raised; `None` leaves it where Android puts it.
    pub bounds: Option<PixelRect>,
}

/// Most resizes batched into one shell call.
pub const MAX_RESIZE_BATCH: usize = 16;
/// Most windows one `desktop_to_front` call raises (two commands each).
pub const MAX_RAISE: usize = 7;
/// Conduit's desktop shown behind PC Mode windows. Relaunching it is "show desktop".
pub const DESKTOP_COMPONENT: &str = "com.conduit.companion/.DesktopActivity";
/// Conduit's launch-with-bounds trampoline (guarded by `android.permission.DUMP`).
pub const LAUNCH_TRAMPOLINE_COMPONENT: &str = "com.conduit.companion/.DesktopLaunchActivity";
/// The Conduit companion; never uninstalled from the computer.
pub const COMPANION_PACKAGE: &str = "com.conduit.companion";

fn display_arg(display: u32) -> Result<String, ShellError> {
    if display > i32::MAX as u32 {
        return Err(ShellError::InvalidArgument("display id"));
    }
    Ok(display.to_string())
}

fn task_arg(id: u32) -> Result<String, ShellError> {
    if id == 0 || id > i32::MAX as u32 {
        return Err(ShellError::InvalidArgument("task id"));
    }
    Ok(id.to_string())
}

fn component_arg(component: &str) -> Result<String, ShellError> {
    if !names::is_valid_component(component) {
        return Err(ShellError::InvalidArgument("component"));
    }
    Ok(component.to_string())
}

fn package_arg(package: &str) -> Result<String, ShellError> {
    if !names::is_valid_package(package) {
        return Err(ShellError::InvalidArgument("package"));
    }
    Ok(package.to_string())
}

fn edges(b: &PixelRect) -> [String; 4] {
    [
        b.left.to_string(),
        b.top.to_string(),
        b.right.to_string(),
        b.bottom.to_string(),
    ]
}

// MARK: Tasks

/// Root (`Stack` on Android 11) and task lines of `stack list`, the marker, then the root and child `Task{` lines of `dumpsys`.
pub fn task_snapshot() -> ShellCommand {
    const LINE: &str = concat!(
        "cmd activity stack list | grep -E '^(RootTask|Stack) |^ +taskId='; echo @@CONDUIT-TASK-MODES@@;",
        " dumpsys activity activities | grep -E '^Display #|^ {2,4}[*] Task[{]'"
    );
    debug_assert!(LINE.contains(snapshot::MARKER));
    ShellCommand::raw(LINE)
}

pub fn launch(
    component: &str,
    display: u32,
    mode: DisplayWindowingMode,
) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "start-activity".into(),
        "--display".into(),
        display_arg(display)?,
        "--windowingMode".into(),
        mode.value().to_string(),
        "-n".into(),
        component_arg(component)?,
    ]))
}

/// Dials at once, also on a dark and locked phone: Android lets its shell call (tried on simulated phones, 9 to 17). It
/// never calls an emergency number this way; at most the phone's dial pad opens with it.
pub fn call(number: &PhoneNumber) -> ShellCommand {
    let to = format!("tel:{}", number.dial());
    ShellCommand::words(["cmd", "activity", "start-activity", "-a", "android.intent.action.CALL", "-d", &to])
}

/// Opens Conduit on the phone with its question about contacts, in the window it may have already. The answer is the user's.
/// Asked for as the home screen opens an app: otherwise a tap on Conduit's icon later puts a second page on top of this one.
pub fn ask_for_contacts() -> ShellCommand {
    ShellCommand::words([
        "cmd", "activity", "start-activity", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER",
        "-f", "0x34000000", "-n", "com.conduit.companion/.AskForContacts",
    ])
}

/// Relaunching a task's launcher activity brings that task to the front.
pub fn focus(component: &str, display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "start-activity".into(),
        "--display".into(),
        display_arg(display)?,
        "-n".into(),
        component_arg(component)?,
    ]))
}

/// Brings an app's existing window to the front with the launcher intent, so Android reuses the task.
pub fn focus_launcher(component: &str, display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "start-activity".into(),
        "--display".into(),
        display_arg(display)?,
        "-a".into(),
        "android.intent.action.MAIN".into(),
        "-c".into(),
        "android.intent.category.LAUNCHER".into(),
        "-n".into(),
        component_arg(component)?,
    ]))
}

/// Opens an app as a window without the trampoline, with the intent the raises use, so Android finds
/// the same task again. The window is as large as the display until it is resized.
pub fn launch_window(component: &str, display: u32) -> Result<ShellCommand, ShellError> {
    let mut c = focus_launcher(component, display)?;
    c.push("--windowingMode");
    c.push(DisplayWindowingMode::Freeform.value().to_string());
    Ok(c)
}

/// Opens `package` through Conduit's trampoline on `display`, as a freeform window at `bounds`
/// (non-negative) or at the phone's cascade position. Extras match DesktopLaunchRequest.kt.
pub fn launch_with_bounds(
    package: &str,
    display: u32,
    bounds: Option<&PixelRect>,
) -> Result<ShellCommand, ShellError> {
    let mut c = ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "start-activity".into(),
        "--display".into(),
        display_arg(display)?,
        "-n".into(),
        LAUNCH_TRAMPOLINE_COMPONENT.into(),
        "--es".into(),
        "conduit.package".into(),
        package_arg(package)?,
    ]);
    if let Some(b) = bounds {
        if b.left < 0 || b.top < 0 {
            return Err(ShellError::InvalidArgument("bounds"));
        }
        let [l, t, r, bo] = edges(b);
        for (key, value) in [
            ("conduit.left", l),
            ("conduit.top", t),
            ("conduit.right", r),
            ("conduit.bottom", bo),
        ] {
            c.push("--ei");
            c.push(key);
            c.push(value);
        }
    }
    Ok(c)
}

pub fn show_desktop(display: u32) -> Result<ShellCommand, ShellError> {
    focus(DESKTOP_COMPONENT, display)
}

/// Starts Conduit's desktop as the display's home (`--activityType 2`).
pub fn start_desktop(display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "start-activity".into(),
        "--display".into(),
        display_arg(display)?,
        "--activityType".into(),
        "2".into(),
        "-n".into(),
        DESKTOP_COMPONENT.into(),
    ]))
}

/// What the desktop activity answers to when it can draw a plain picture in given colours.
pub const DESKTOP_STYLE_ACTION: &str = "com.conduit.companion.action.DESKTOP_STYLE";
/// The answer to [`find_desktop_style`] when the app on the phone can do it.
pub const DESKTOP_STYLE_FOUND: &str = "com.conduit.companion/.DesktopActivity";

/// Asks which activity draws a plain desktop; nothing is started.
pub fn find_desktop_style() -> ShellCommand {
    ShellCommand::words(["cmd", "package", "resolve-activity", "--brief", "-a", DESKTOP_STYLE_ACTION, "-p", COMPANION_PACKAGE])
}

/// On this display only the picture in these colours, without clock and label. A desktop that is there
/// redraws itself, and no window moves; one that starts later has it from the beginning. Only the shell
/// may send it (`android.permission.DUMP`).
///
/// The phone remembers one look for one display, so `None` sends one for a display that does not exist:
/// this one then has the phone's own picture, with its clock.
pub fn style_desktop(display: u32, colors: Option<[u32; 5]>) -> Result<ShellCommand, ShellError> {
    let own = display_arg(display)?;
    let display = if colors.is_some() { own } else { i32::MAX.to_string() };
    let colors = colors.unwrap_or_default().map(|c| format!("{:06x}", c & 0xFF_FFFF)).join(",");
    let words = ["cmd", "activity", "broadcast", "-a", DESKTOP_STYLE_ACTION, "-p", COMPANION_PACKAGE, "--ei", "display"];
    let mut c = ShellCommand::words(words);
    c.push(display);
    c.push("--es");
    c.push("colors");
    c.push(colors);
    Ok(c)
}

/// Brings a window forward with its launcher intent, then puts its bounds back (OriginOS moves a
/// freeform window by about 120 px when an intent raises it). Negative bounds are not re-sent.
pub fn raise(target: &RaiseTarget, display: u32) -> Result<ShellCommand, ShellError> {
    let mut c = focus_launcher(&target.component, display)?;
    if let Some(b) = target.bounds.filter(|b| b.left >= 0 && b.top >= 0) {
        let mut resize = ShellCommand::words([
            "cmd".to_string(),
            "activity".into(),
            "task".into(),
            "resize".into(),
            task_arg(target.task_id)?,
        ]);
        for e in edges(&b) {
            resize.push(e);
        }
        c = c.then(resize);
    }
    Ok(c)
}

/// Brings the desktop to the front (hiding every window), then raises `targets`, bottom first.
/// Minimize uses it: Android has no shell command to send one task to the back.
pub fn desktop_to_front(display: u32, targets: &[RaiseTarget]) -> Result<ShellCommand, ShellError> {
    if targets.len() > MAX_RAISE {
        return Err(ShellError::InvalidArgument("window count"));
    }
    let mut c = start_desktop(display)?;
    for t in targets {
        c = c.then(raise(t, display)?);
    }
    Ok(c)
}

/// Several `task resize` commands in one shell call. Bounds must be non-negative.
pub fn resize(entries: &[(u32, PixelRect)]) -> Result<ShellCommand, ShellError> {
    if entries.is_empty() || entries.len() > MAX_RESIZE_BATCH {
        return Err(ShellError::InvalidArgument("resize batch size"));
    }
    let mut out: Option<ShellCommand> = None;
    for (task_id, b) in entries {
        if b.left < 0 || b.top < 0 {
            return Err(ShellError::InvalidArgument("bounds"));
        }
        let mut c = ShellCommand::words([
            "cmd".to_string(),
            "activity".into(),
            "task".into(),
            "resize".into(),
            task_arg(*task_id)?,
        ]);
        for e in edges(b) {
            c.push(e);
        }
        out = Some(match out {
            None => c,
            Some(prev) => prev.then(c),
        });
    }
    out.ok_or(ShellError::InvalidArgument("resize batch size"))
}

/// Fallback for apps whose task ignores `resize`: mark it resizeable (mode 2).
pub fn make_resizeable(task_id: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "task".into(),
        "resizeable".into(),
        task_arg(task_id)?,
        "2".into(),
    ]))
}

/// Closes a task by removing its root task.
pub fn close(root_task_id: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "stack".into(),
        "remove".into(),
        task_arg(root_task_id)?,
    ]))
}

/// A navigation or volume key on `display`.
pub fn key(key: NavigationKey, display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "input".to_string(),
        "-d".into(),
        display_arg(display)?,
        "keyevent".into(),
        key.code().to_string(),
    ]))
}

/// Moves a running app to another display of the phone. Android says nothing when it refuses: [`open_apps`] tells.
pub fn move_root_task(root_task_id: u32, display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "activity".into(),
        "display".into(),
        "move-stack".into(),
        task_arg(root_task_id)?,
        display_arg(display)?,
    ]))
}

pub fn resolve_launcher(package: &str) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "package".into(),
        "resolve-activity".into(),
        "--brief".into(),
        "-a".into(),
        "android.intent.action.MAIN".into(),
        "-c".into(),
        "android.intent.category.LAUNCHER".into(),
        package_arg(package)?,
    ]))
}

// MARK: Displays

pub fn set_display_windowing_mode(
    display: u32,
    mode: DisplayWindowingMode,
) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "window".into(),
        "set-display-windowing-mode".into(),
        "-d".into(),
        display_arg(display)?,
        mode.value().to_string(),
    ]))
}

pub fn get_display_windowing_mode(display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "window".into(),
        "get-display-windowing-mode".into(),
        "-d".into(),
        display_arg(display)?,
    ]))
}

/// Apps that lock their orientation get letterboxed instead of rotating the whole display.
pub fn ignore_orientation_requests(display: u32) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "cmd".to_string(),
        "window".into(),
        "set-ignore-orientation-request".into(),
        "-d".into(),
        display_arg(display)?,
        "true".into(),
    ]))
}

/// `Display <id> (...)` and `layerFilter=` lines, for [`crate::tasks::parse_surface_flinger_displays`].
pub fn surface_flinger_displays() -> ShellCommand {
    ShellCommand::raw("dumpsys SurfaceFlinger | grep -E '^Display [0-9]+ [(]|layerFilter='")
}

/// Full `adb` arguments (after `-s <serial>`, run under `exec-out`): a PNG of a display on stdout.
pub fn screencap_exec_out(surface_flinger_id: u64) -> Vec<String> {
    vec![
        "exec-out".into(),
        "screencap".into(),
        "-d".into(),
        surface_flinger_id.to_string(),
        "-p".into(),
    ]
}

/// Full `adb` arguments for the phone's own screen as a PNG on stdout.
pub fn screencap_main_display_exec_out() -> Vec<String> {
    vec!["exec-out".into(), "screencap".into(), "-p".into()]
}

// MARK: Settings, volume, identity

pub fn get_global(setting: GlobalSetting) -> ShellCommand {
    ShellCommand::words(["settings", "get", "global", setting.key()])
}

pub fn put_global(setting: GlobalSetting, value: i64) -> Result<ShellCommand, ShellError> {
    if !(0..=1_000_000).contains(&value) {
        return Err(ShellError::InvalidArgument("setting value"));
    }
    Ok(ShellCommand::words([
        "settings".to_string(),
        "put".into(),
        "global".into(),
        setting.key().into(),
        value.to_string(),
    ]))
}

/// The same write through the settings content provider (OriginOS 7 ignores shell `settings put`).
pub fn insert_global(setting: GlobalSetting, value: i64) -> Result<ShellCommand, ShellError> {
    if !(0..=1_000_000).contains(&value) {
        return Err(ShellError::InvalidArgument("setting value"));
    }
    Ok(ShellCommand::words([
        "content".to_string(),
        "insert".into(),
        "--uri".into(),
        "content://settings/global".into(),
        "--bind".into(),
        format!("name:s:{}", setting.key()),
        "--bind".into(),
        format!("value:s:{value}"),
    ]))
}

pub fn delete_global(setting: GlobalSetting) -> ShellCommand {
    ShellCommand::words(["settings", "delete", "global", setting.key()])
}

pub fn serial_number() -> ShellCommand {
    ShellCommand::words(["getprop", "ro.serialno"])
}

pub fn tcp_port() -> ShellCommand {
    ShellCommand::words(["getprop", "service.adb.tcp.port"])
}

/// The port adbd listens on by itself after a restart of the phone.
pub fn kept_tcp_port() -> ShellCommand {
    ShellCommand::words(["getprop", "persist.adb.tcp.port"])
}

/// The shared port, or none.
pub fn set_kept_tcp_port(keep: bool) -> ShellCommand {
    ShellCommand::words(["setprop", "persist.adb.tcp.port", if keep { "5555" } else { "0" }])
}

pub fn media_volume_get() -> ShellCommand {
    ShellCommand::words(["cmd", "media_session", "volume", "--stream", "3", "--get"])
}

/// `cmd media_session volume --set` is ignored on some routes (Bluetooth A2DP); keys always work.
pub fn volume_key(up: bool) -> ShellCommand {
    ShellCommand::words(["input", "keyevent", if up { "24" } else { "25" }])
}

/// The input devices and their keyboard layouts ([`crate::keyboard_layout`]).
pub fn input_state() -> ShellCommand {
    ShellCommand::words(["dumpsys", "input"])
}

// MARK: Quick Settings

/// Commands differ between Android versions, and the phone knows its own best.
macro_rules! by_sdk {
    ($($line:expr),+) => { concat!("s=$(getprop ro.build.version.sdk); s=${s:-30}; ", $($line),+) };
}

/// One round trip: the six global settings, then location (`cmd location` is the real state; Android 11's only sets it).
pub fn system_state_read() -> ShellCommand {
    ShellCommand::raw(concat!(
        "settings list global | grep -E '^(wifi_on|mobile_data|bluetooth_on|airplane_mode_on|mode_ringer|zen_mode)=';",
        " echo location=$(",
        by_sdk!(
            "if [ $s -ge 31 ]; then cmd location is-location-enabled;",
            " elif [ $s -ge 29 ]; then case $(settings get secure location_mode) in (0) echo false;; (*) echo true;; esac;",
            " else case $(settings get secure location_providers_allowed) in (*gps*|*network*) echo true;; (*) echo false;; esac; fi"
        ),
        ")"
    ))
}

pub fn system_set(toggle: SystemToggle, on: bool) -> ShellCommand {
    let enable = if on { "enable" } else { "disable" };
    match toggle {
        // The shell may not use `cmd wifi` before Android 11.
        SystemToggle::Wifi => ShellCommand::raw(if on {
            by_sdk!("if [ $s -ge 30 ]; then cmd wifi set-wifi-enabled enabled; else svc wifi enable; fi")
        } else {
            by_sdk!("if [ $s -ge 30 ]; then cmd wifi set-wifi-enabled disabled; else svc wifi disable; fi")
        }),
        SystemToggle::MobileData => ShellCommand::words(["svc", "data", enable]),
        // Android 12 has only `svc`, which says nothing; 11 refuses it to the shell. So this looks whether it changed.
        SystemToggle::Bluetooth => {
            macro_rules! bluetooth {
                ($verb:literal, $is:literal) => {
                    by_sdk!(
                        "if [ $s -ge 33 ]; then cmd bluetooth_manager ",
                        $verb,
                        "; exit; fi; svc bluetooth ",
                        $verb,
                        " >/dev/null 2>&1; i=0; while [ $((i+=1)) -le 8 ]; do [ \"$(settings get global bluetooth_on)\" ",
                        $is,
                        " 0 ] && exit 0; sleep 0.3; done; echo 'No shell command implementation.'"
                    )
                };
            }
            ShellCommand::raw(if on { bluetooth!("enable", "!=") } else { bluetooth!("disable", "=") })
        }
        SystemToggle::Airplane => ShellCommand::words(["cmd", "connectivity", "airplane-mode", enable]),
        // Priority only (zen 1), like the phone's own DND tile.
        SystemToggle::DoNotDisturb => ShellCommand::words([
            "cmd",
            "notification",
            "set_dnd",
            if on { "priority" } else { "off" },
        ]),
        SystemToggle::Location => ShellCommand::raw(if on {
            by_sdk!(
                "if [ $s -ge 30 ]; then cmd location set-location-enabled true;",
                " elif [ $s = 29 ]; then settings put secure location_mode 3;",
                " else settings put secure location_providers_allowed +gps;",
                " settings put secure location_providers_allowed +network; fi"
            )
        } else {
            by_sdk!(
                "if [ $s -ge 30 ]; then cmd location set-location-enabled false;",
                " elif [ $s = 29 ]; then settings put secure location_mode 0;",
                " else settings put secure location_providers_allowed -gps;",
                " settings put secure location_providers_allowed -network; fi"
            )
        }),
    }
}

/// Android 13 and 14 take the command, say nothing and do nothing. Then this answers as 12 does by itself.
pub fn set_ringer(mode: RingerMode) -> ShellCommand {
    macro_rules! ringer {
        ($name:literal, $value:literal) => {
            by_sdk!(
                "cmd audio set-ringer-mode ",
                $name,
                "; [ $s -ge 35 ] && exit 0; i=0; while [ $((i+=1)) -le 6 ]; do",
                " [ \"$(settings get global mode_ringer)\" = ",
                $value,
                " ] && exit 0; sleep 0.2; done; echo 'No shell command implementation.'"
            )
        };
    }
    ShellCommand::raw(match mode {
        RingerMode::Silent => ringer!("SILENT", "0"),
        RingerMode::Vibrate => ringer!("VIBRATE", "1"),
        RingerMode::Normal => ringer!("NORMAL", "2"),
    })
}

// MARK: Apps tab

/// Opens the app's Android "App info" page on the phone screen.
pub fn app_info(package: &str) -> Result<ShellCommand, ShellError> {
    Ok(ShellCommand::words([
        "am".to_string(),
        "start".into(),
        "-a".into(),
        "android.settings.APPLICATION_DETAILS_SETTINGS".into(),
        "-d".into(),
        format!("package:{}", package_arg(package)?),
    ]))
}

/// Uninstall is offered only for valid, non-system packages other than the companion.
pub fn can_uninstall(package: &str, is_system: bool) -> bool {
    names::is_valid_package(package) && !is_system && package != COMPANION_PACKAGE
}

/// Full `adb` arguments (after `-s <serial>`): removes the app for every user.
pub fn uninstall_args(package: &str) -> Result<Vec<String>, ShellError> {
    let pkg = package_arg(package)?;
    if pkg == COMPANION_PACKAGE {
        return Err(ShellError::InvalidArgument(
            "the Conduit companion cannot be uninstalled",
        ));
    }
    Ok(vec!["uninstall".into(), pkg])
}

/// Full `adb` arguments (after `-s <serial>`): installs or updates a local APK. `--streaming`
/// keeps the file name out of any device-side shell; the path is a host argv entry only.
pub fn install_args(apk_path: &str) -> Result<Vec<String>, ShellError> {
    if !is_installable_apk_path(apk_path) {
        return Err(ShellError::InvalidArgument("apk path"));
    }
    Ok(vec![
        "install".into(),
        "--streaming".into(),
        "-r".into(),
        apk_path.into(),
    ])
}

/// An absolute `.apk` path with no control characters, at most 4096 bytes.
pub fn is_installable_apk_path(path: &str) -> bool {
    path.starts_with('/')
        && path.to_ascii_lowercase().ends_with(".apk")
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
}

/// The `INSTALL_FAILED_*` / `DELETE_FAILED_*` code from adb's output as a short sentence.
pub fn install_failure_reason(output: &str) -> Option<String> {
    let start = output.find("Failure [")? + "Failure [".len();
    let code: String = output[start..]
        .chars()
        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
        .collect();
    if code.is_empty() {
        return None;
    }
    let text = match code.as_str() {
        "INSTALL_FAILED_UPDATE_INCOMPATIBLE" => {
            "A version signed with a different key is installed; uninstall it first"
        }
        "INSTALL_FAILED_VERSION_DOWNGRADE" => "The phone has a newer version of this app",
        "INSTALL_FAILED_INSUFFICIENT_STORAGE" => "Not enough storage on the phone",
        "INSTALL_FAILED_OLDER_SDK" => "This APK needs a newer Android version",
        "INSTALL_FAILED_NO_MATCHING_ABIS" => "This APK doesn't support the phone's processor",
        "INSTALL_PARSE_FAILED_NO_CERTIFICATES" | "INSTALL_PARSE_FAILED_NOT_APK" => {
            "This file isn't a valid, signed APK"
        }
        "INSTALL_FAILED_USER_RESTRICTED" | "INSTALL_FAILED_ABORTED" => {
            "The phone blocked the install; allow USB installs and confirm on the phone"
        }
        "DELETE_FAILED_INTERNAL_ERROR" => "The phone refused to uninstall this app",
        _ => return Some(code),
    };
    Some(text.to_string())
}

/// How the phone's shell says no: the first `Error...`, `Unknown command...` or exception line.
pub fn refusal(output: &str) -> Option<&str> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .find(|l| {
            l.starts_with("Error") || l.contains("Exception") || l.starts_with("Security exception") || is_unknown(l)
        })
}

/// The phone's shell does not know the command at all (an older Android release).
pub fn is_unknown(line: &str) -> bool {
    ["Unknown command", "No shell command implementation", "cmd: Can't find service"].iter().any(|w| line.starts_with(w))
}

/// No app on the phone does such a thing.
pub fn is_unresolved(line: &str) -> bool {
    line.contains("unable to resolve Intent")
}

// MARK: Apps tab: package manager

/// Longest phone reason passed on to the UI.
const MAX_REASON_CHARS: usize = 160;

/// Removes the app (and its data) for the phone's main user: `pm uninstall --user 0 <pkg>`.
/// Refuses invalid names and the Conduit companion. Callers must confirm with the user first.
pub fn uninstall_user0(package: &str) -> Result<ShellCommand, ShellError> {
    let pkg = package_arg(package)?;
    if pkg == COMPANION_PACKAGE {
        return Err(ShellError::InvalidArgument(
            "the Conduit companion cannot be uninstalled",
        ));
    }
    Ok(ShellCommand::words([
        "pm".to_string(),
        "uninstall".into(),
        "--user".into(),
        "0".into(),
        pkg,
    ]))
}

/// Full `adb` arguments (after `-s <serial>`): `install -r <path>`, replacing an installed copy.
/// The path is one host argv entry (adb copies the file itself), never part of a phone shell line.
pub fn install_replace_args(apk_path: &str) -> Result<Vec<String>, ShellError> {
    if !is_installable_apk_path(apk_path) {
        return Err(ShellError::InvalidArgument("apk path"));
    }
    Ok(vec!["install".into(), "-r".into(), apk_path.into()])
}

/// The verdict of `pm uninstall` or `adb install` from their combined output: `Ok` on a
/// `Success` line, else a short reason (a known `Failure [CODE]` as a sentence, the phone's own
/// refusal line, or a generic sentence). Reasons are capped at 160 characters.
pub fn package_manager_outcome(output: &str) -> Result<(), String> {
    if let Some(reason) = install_failure_reason(output) {
        return Err(cap_reason(&reason));
    }
    if let Some(start) = output.find("Failure [") {
        let rest = &output[start + "Failure [".len()..];
        let detail = rest.split(']').next().unwrap_or("").trim();
        return Err(match detail {
            d if d.starts_with("not installed for") => {
                "The app isn't installed for the phone's main user".to_string()
            }
            "" => "The phone refused".to_string(),
            d => cap_reason(d),
        });
    }
    if output.lines().any(|l| l.trim() == "Success") {
        return Ok(());
    }
    if let Some(line) = refusal(output) {
        return Err(cap_reason(line));
    }
    Err("The phone gave no result".to_string())
}

fn cap_reason(text: &str) -> String {
    let one_line = text.lines().next().unwrap_or("").trim();
    if one_line.chars().count() <= MAX_REASON_CHARS {
        return one_line.to_string();
    }
    let mut s: String = one_line.chars().take(MAX_REASON_CHARS - 1).collect();
    s.push('…');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> PixelRect {
        PixelRect::new(l, t, r, b).unwrap_or(PixelRect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        })
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("abc.D_1/x:y=z"), "abc.D_1/x:y=z");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote("$(reboot)"), "'$(reboot)'");
        assert_eq!(quote("a;b"), "'a;b'");
    }

    #[test]
    fn task_commands() {
        assert_eq!(
            launch("com.a.b/.Main", 37, DisplayWindowingMode::Freeform).map(|c| c.render()),
            Ok(
                "cmd activity start-activity --display 37 --windowingMode 5 -n com.a.b/.Main"
                    .into()
            )
        );
        assert_eq!(
            focus_launcher("com.a.b/.Main", 2).map(|c| c.render()),
            Ok("cmd activity start-activity --display 2 -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n com.a.b/.Main".into())
        );
        for bad in ["com.a.b/.Main$(reboot)", "com.a.b/.Main;reboot", "com.a.b/.Main'"] {
            assert!(launch(bad, 1, DisplayWindowingMode::Freeform).is_err(), "{bad}");
        }
        assert!(focus("com.a.b/.Main", u32::MAX).is_err());
        // A page of Settings that an app opened.
        let page = "com.android.settings/com.android.settings.Settings$WifiSettingsActivity";
        assert!(focus(page, 2).unwrap().render().ends_with(&format!(" -n '{page}'")), "the phone's shell must not expand it");
        assert_eq!(
            launch_with_bounds("com.a.b", 3, Some(&rect(10, 20, 300, 400))).map(|c| c.render()),
            Ok("cmd activity start-activity --display 3 -n com.conduit.companion/.DesktopLaunchActivity --es conduit.package com.a.b --ei conduit.left 10 --ei conduit.top 20 --ei conduit.right 300 --ei conduit.bottom 400".into())
        );
        assert_eq!(
            launch_window("com.a.b/.Main", 2).map(|c| c.render()),
            Ok("cmd activity start-activity --display 2 -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n com.a.b/.Main --windowingMode 5".into())
        );
        assert!(launch_window("evil;x", 2).is_err());
        assert!(launch_with_bounds("com.a.b", 3, Some(&rect(-1, 0, 10, 10))).is_err());
        assert!(launch_with_bounds("evil;x", 3, None).is_err());
        assert_eq!(
            close(12).map(|c| c.render()),
            Ok("cmd activity stack remove 12".into())
        );
        assert!(close(0).is_err());
        assert_eq!(move_root_task(199, 4).map(|c| c.render()), Ok("cmd activity display move-stack 199 4".into()));
        assert!(move_root_task(0, 4).is_err() && move_root_task(5, u32::MAX).is_err());
        let asked = app_in_front().render();
        assert!(asked.contains(crate::continue_here::LOCK_MARK) && asked.contains(crate::continue_here::LIST_MARK));
        assert!(asked.ends_with(&open_apps().render()));
        assert_eq!(
            make_resizeable(5).map(|c| c.render()),
            Ok("cmd activity task resizeable 5 2".into())
        );
        assert_eq!(
            key(NavigationKey::AppSwitch, 0).map(|c| c.render()),
            Ok("input -d 0 keyevent 187".into())
        );
    }

    #[test]
    fn batches() {
        let r =
            resize(&[(5, rect(0, 0, 100, 100)), (6, rect(100, 0, 200, 100))]).map(|c| c.render());
        assert_eq!(
            r,
            Ok(
                "cmd activity task resize 5 0 0 100 100 ; cmd activity task resize 6 100 0 200 100"
                    .into()
            )
        );
        assert!(resize(&[]).is_err());
        assert!(resize(&vec![(1, rect(0, 0, 1, 1)); 17]).is_err());
        assert!(resize(&[(1, rect(-5, 0, 1, 1))]).is_err());
        let targets = [
            RaiseTarget {
                component: "a.b/.A".into(),
                task_id: 7,
                bounds: Some(rect(1, 2, 3, 4)),
            },
            RaiseTarget {
                component: "c.d/.C".into(),
                task_id: 8,
                bounds: Some(rect(-10, 2, 3, 4)),
            },
        ];
        let line = desktop_to_front(9, &targets)
            .map(|c| c.render())
            .unwrap_or_default();
        assert_eq!(
            line,
            "cmd activity start-activity --display 9 --activityType 2 -n com.conduit.companion/.DesktopActivity ; \
             cmd activity start-activity --display 9 -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n a.b/.A ; \
             cmd activity task resize 7 1 2 3 4 ; \
             cmd activity start-activity --display 9 -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n c.d/.C"
        );
        let too_many = vec![targets[0].clone(); 8];
        assert!(desktop_to_front(9, &too_many).is_err());
    }

    #[test]
    fn the_desktop_takes_colours() {
        assert_eq!(
            style_desktop(9, Some([0x0E2238, 1, 0xFF00_0002, 3, 4])).map(|c| c.render()),
            Ok("cmd activity broadcast -a com.conduit.companion.action.DESKTOP_STYLE -p com.conduit.companion \
                --ei display 9 --es colors 0e2238,000001,000002,000003,000004"
                .into())
        );
        // Back to the phone's own: a look for a display nobody has.
        assert!(style_desktop(9, None).is_ok_and(|c| c.render().contains("--ei display 2147483647 --es colors 000000,")));
        assert!(style_desktop(u32::MAX, None).is_err());
        assert_eq!(
            find_desktop_style().render(),
            "cmd package resolve-activity --brief -a com.conduit.companion.action.DESKTOP_STYLE -p com.conduit.companion"
        );
    }

    #[test]
    fn settings_and_constants() {
        assert_eq!(
            get_global(GlobalSetting::EnableFreeformSupport).render(),
            "settings get global enable_freeform_support"
        );
        assert_eq!(
            put_global(GlobalSetting::ForceDesktopModeOnExternalDisplays, 0).map(|c| c.render()),
            Ok("settings put global force_desktop_mode_on_external_displays 0".into())
        );
        assert!(put_global(GlobalSetting::EnableFreeformSupport, -1).is_err());
        assert_eq!(
            insert_global(GlobalSetting::EnableFreeformSupport, 1).map(|c| c.render()),
            Ok("content insert --uri content://settings/global --bind name:s:enable_freeform_support --bind value:s:1".into())
        );
        assert_eq!(serial_number().argv(), Some(vec!["getprop", "ro.serialno"]));
        assert!(task_snapshot().render().contains(snapshot::MARKER));
        assert_eq!(task_snapshot().argv(), None);
        assert_eq!(
            system_set(SystemToggle::DoNotDisturb, true).render(),
            "cmd notification set_dnd priority"
        );
        assert!(set_ringer(RingerMode::Vibrate).render().contains(" cmd audio set-ringer-mode VIBRATE; "));
        assert_eq!(
            GlobalSetting::from_key("enable_freeform_support"),
            Some(GlobalSetting::EnableFreeformSupport)
        );
        assert_eq!(GlobalSetting::from_key("adb_enabled"), None);
    }

    #[test]
    fn app_commands() {
        assert_eq!(
            app_info("com.a.b").map(|c| c.render()),
            Ok(
                "am start -a android.settings.APPLICATION_DETAILS_SETTINGS -d package:com.a.b"
                    .into()
            )
        );
        assert!(app_info("x").is_err());
        assert!(can_uninstall("com.a.b", false));
        assert!(!can_uninstall("com.a.b", true));
        assert!(!can_uninstall(COMPANION_PACKAGE, false));
        assert!(uninstall_args(COMPANION_PACKAGE).is_err());
        assert_eq!(
            uninstall_args("com.a.b"),
            Ok(vec!["uninstall".to_string(), "com.a.b".into()])
        );
        assert_eq!(install_args("/home/u/x y.APK").map(|v| v.len()), Ok(4));
        assert!(install_args("x.apk").is_err());
        assert!(install_args("/x.zip").is_err());
        assert_eq!(
            install_failure_reason("Failure [INSTALL_FAILED_VERSION_DOWNGRADE: x]").as_deref(),
            Some("The phone has a newer version of this app")
        );
        assert_eq!(
            install_failure_reason("Failure [SOMETHING_NEW]").as_deref(),
            Some("SOMETHING_NEW")
        );
        assert_eq!(install_failure_reason("Success"), None);
    }

    /// Runs a line where every phone command only says what it was asked.
    fn on_sdk(sdk: &str, setting: &str, command: ShellCommand) -> String {
        let script = format!(
            "getprop() {{ echo '{sdk}'; }}; cmd() {{ echo cmd \"$@\"; }}; svc() {{ echo svc \"$@\"; }}\n\
             settings() {{ case $1 in get) echo '{setting}';; put) echo put $3 $4;; esac; }}\n{}",
            command.render()
        );
        let out = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().replace('\n', "; ")
    }

    #[test]
    fn quick_settings_fit_the_phones_android() {
        use SystemToggle as T;
        for (sdk, toggle, on, asks) in [
            ("36", T::Wifi, true, "cmd wifi set-wifi-enabled enabled"),
            ("30", T::Wifi, false, "cmd wifi set-wifi-enabled disabled"),
            ("29", T::Wifi, false, "svc wifi disable"),
            ("", T::Wifi, true, "cmd wifi set-wifi-enabled enabled"),
            ("30", T::Location, true, "cmd location set-location-enabled true"),
            ("29", T::Location, false, "put location_mode 0"),
            ("28", T::Location, false, "put location_providers_allowed -gps; put location_providers_allowed -network"),
        ] {
            assert_eq!(on_sdk(sdk, "", system_set(toggle, on)), asks, "{sdk}");
        }
        for (sdk, setting, says) in [
            ("36", "0", "location=cmd location is-location-enabled"),
            ("30", "0", "location=false"),
            ("30", "3", "location=true"),
            ("29", "0", "location=false"),
            ("29", "3", "location=true"),
            ("28", "gps,network", "location=true"),
            ("28", "", "location=false"),
        ] {
            assert_eq!(on_sdk(sdk, setting, system_state_read()), says, "{sdk} {setting}");
        }
    }

    /// Android 12 has only the silent `svc`, and 11 refuses it.
    #[test]
    fn bluetooth_that_does_not_follow_is_told_apart() {
        let says = |sdk, setting, on| on_sdk(sdk, setting, system_set(SystemToggle::Bluetooth, on));
        assert_eq!(says("33", "1", false), "cmd bluetooth_manager disable");
        assert_eq!(says("31", "0", false), "");
        assert_eq!(says("31", "1", true), "");
        assert_eq!(says("30", "1", false), "No shell command implementation.");
    }

    /// Android 13 and 14 say nothing and stay loud.
    #[test]
    fn a_ringer_that_does_not_follow_is_told_apart() {
        let says = |sdk, ringer| on_sdk(sdk, ringer, set_ringer(RingerMode::Silent));
        assert_eq!(says("36", "2"), "cmd audio set-ringer-mode SILENT");
        assert_eq!(says("33", "0"), "cmd audio set-ringer-mode SILENT");
        assert_eq!(says("34", "2"), "cmd audio set-ringer-mode SILENT; No shell command implementation.");
    }

    #[test]
    fn a_call_carries_nothing_but_digits() {
        let number = PhoneNumber::parse("+1 (212) 555-0100").expect("a number");
        assert_eq!(call(&number).render(), "cmd activity start-activity -a android.intent.action.CALL -d tel:+12125550100");
        assert!(is_unresolved("Error: Activity not started, unable to resolve Intent { act=android.intent.action.CALL }"));
    }

    #[test]
    fn refusals() {
        assert_eq!(refusal("ok\nError: bad\n"), Some("Error: bad"));
        assert_eq!(
            refusal("java.lang.SecurityException: no"),
            Some("java.lang.SecurityException: no")
        );
        assert_eq!(refusal("  Unknown command: x"), Some("Unknown command: x"));
        // Android 9 to 11, as they said it.
        for line in ["No shell command implementation.", "cmd: Can't find service: bluetooth_manager"] {
            assert!(refusal(line).is_some_and(is_unknown), "{line}");
        }
        assert!(refusal("Security exception: Uid 2000 does not have access to wifi commands").is_some_and(|l| !is_unknown(l)));
        assert_eq!(refusal("all good"), None);
    }

    #[test]
    fn package_manager_commands() {
        assert_eq!(
            uninstall_user0("com.a.b").map(|c| c.render()),
            Ok("pm uninstall --user 0 com.a.b".into())
        );
        assert_eq!(
            uninstall_user0("com.a.b").ok().and_then(|c| c.argv().map(|v| v.len())),
            Some(5)
        );
        assert!(uninstall_user0(COMPANION_PACKAGE).is_err());
        assert!(uninstall_user0("com.a.b; reboot").is_err());
        assert!(uninstall_user0("-k").is_err());
        assert!(uninstall_user0("").is_err());
        assert_eq!(
            install_replace_args("/home/u/My Apps/x y.APK"),
            Ok(vec![
                "install".to_string(),
                "-r".into(),
                "/home/u/My Apps/x y.APK".into()
            ])
        );
        assert!(install_replace_args("relative.apk").is_err());
        assert!(install_replace_args("/x.zip").is_err());
        assert!(install_replace_args("/a\nb.apk").is_err());
        assert!(install_replace_args("/a\u{7}.apk").is_err());
    }

    #[test]
    fn package_manager_outcomes() {
        assert_eq!(package_manager_outcome("Success\n"), Ok(()));
        assert_eq!(
            package_manager_outcome("Performing Streamed Install\nSuccess\n"),
            Ok(())
        );
        assert_eq!(
            package_manager_outcome(
                "adb: failed to install /x.apk: Failure [INSTALL_FAILED_OLDER_SDK: Requires newer sdk]"
            ),
            Err("This APK needs a newer Android version".into())
        );
        assert_eq!(
            package_manager_outcome("Failure [DELETE_FAILED_INTERNAL_ERROR]"),
            Err("The phone refused to uninstall this app".into())
        );
        assert_eq!(
            package_manager_outcome("Failure [not installed for 0]"),
            Err("The app isn't installed for the phone's main user".into())
        );
        assert_eq!(
            package_manager_outcome("Failure []"),
            Err("The phone refused".into())
        );
        assert_eq!(
            package_manager_outcome("java.lang.SecurityException: denied\n\tat x"),
            Err("java.lang.SecurityException: denied".into())
        );
        assert_eq!(
            package_manager_outcome(""),
            Err("The phone gave no result".into())
        );
        let long = format!("Failure [{}]", "x".repeat(400));
        let reason = package_manager_outcome(&long).err().unwrap_or_default();
        assert_eq!(reason.chars().count(), 160);
        assert!(reason.ends_with('…'));
    }
}
