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

use crate::names;
use crate::system::{RingerMode, SystemToggle};
use crate::tasks::{snapshot, DisplayWindowingMode, PixelRect};

/// Apps page details sheet and App Windows: `dumpsys package`, sizes, force stop, clear cache.
pub mod apps;
mod levels;
mod double_tap;
pub mod phone_ready;
pub mod phone_setup;
mod screen;
pub use double_tap::{give_back_double_tap, hold_double_tap, home_in_front, read_double_tap};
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

    fn raw(text: &'static str) -> ShellCommand {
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

/// One round trip: the six global settings, then location (`cmd location` is the real state).
pub fn system_state_read() -> ShellCommand {
    ShellCommand::raw(concat!(
        "settings list global | grep -E '^(wifi_on|mobile_data|bluetooth_on|airplane_mode_on|mode_ringer|zen_mode)=';",
        " echo location=$(cmd location is-location-enabled)"
    ))
}

pub fn system_set(toggle: SystemToggle, on: bool) -> ShellCommand {
    match toggle {
        SystemToggle::Wifi => ShellCommand::words([
            "cmd",
            "wifi",
            "set-wifi-enabled",
            if on { "enabled" } else { "disabled" },
        ]),
        SystemToggle::MobileData => {
            ShellCommand::words(["svc", "data", if on { "enable" } else { "disable" }])
        }
        SystemToggle::Bluetooth => ShellCommand::words([
            "cmd",
            "bluetooth_manager",
            if on { "enable" } else { "disable" },
        ]),
        SystemToggle::Airplane => ShellCommand::words([
            "cmd",
            "connectivity",
            "airplane-mode",
            if on { "enable" } else { "disable" },
        ]),
        // Priority only (zen 1), like the phone's own DND tile.
        SystemToggle::DoNotDisturb => ShellCommand::words([
            "cmd",
            "notification",
            "set_dnd",
            if on { "priority" } else { "off" },
        ]),
        SystemToggle::Location => ShellCommand::words([
            "cmd",
            "location",
            "set-location-enabled",
            if on { "true" } else { "false" },
        ]),
    }
}

pub fn set_ringer(mode: RingerMode) -> ShellCommand {
    ShellCommand::words(["cmd", "audio", "set-ringer-mode", mode.shell_name()])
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
            l.starts_with("Error") || l.contains("Exception") || l.starts_with("Unknown command")
        })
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
        assert!(launch("com.a.b/.Main$X", 1, DisplayWindowingMode::Freeform).is_err());
        assert!(focus("com.a.b/.Main", u32::MAX).is_err());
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
        assert_eq!(
            set_ringer(RingerMode::Vibrate).render(),
            "cmd audio set-ringer-mode VIBRATE"
        );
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

    #[test]
    fn refusals() {
        assert_eq!(refusal("ok\nError: bad\n"), Some("Error: bad"));
        assert_eq!(
            refusal("java.lang.SecurityException: no"),
            Some("java.lang.SecurityException: no")
        );
        assert_eq!(refusal("  Unknown command: x"), Some("Unknown command: x"));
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
