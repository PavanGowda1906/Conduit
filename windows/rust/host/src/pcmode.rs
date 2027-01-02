//! PC Mode and the phone's levels over adb: the size of the phone's second display, the apps on it, the settings it needs
//! (put back afterwards), media volume and brightness. Commands and formats are those of the Mac and Linux apps
//! (`linux/crates/conduit-scrcpy`), where they were tried on real phones.
//!
//! Every word of a phone command is a constant, a number or a checked package name ([`lines`]).

use crate::adb::{self, is_valid_package, is_valid_usb_serial, AdbError, COMPANION_PACKAGE};
use crate::scrcpy::is_bridge_serial;
use crate::winmgmt::Monitor;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A phone display and the window that shows it, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub frame: Frame,
}

/// What is inside the window's border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The largest picture phones encode, long side first.
const LIMIT: (f64, f64) = (3840.0, 2160.0);
/// Android's controls are made for fingers; on a desktop three quarters are enough.
const DENSITY: f64 = 0.75;

/// The main monitor first, then from left to right.
pub fn in_order(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.sort_by_key(|m| (!m.primary, m.x, m.y));
    monitors
}

/// `custom`: this size (and dpi) instead of the monitor's. `None`: no room for a desktop.
pub fn plan(monitor: &Monitor, custom: Option<(u32, u32)>, dpi: Option<u32>) -> Option<Plan> {
    let scale = monitor.scale.max(1.0);
    // Title bar and borders, generously: a window that is too large would be moved by Windows.
    let (edge, title) = ((8.0 * scale).ceil(), (32.0 * scale).ceil());
    let room = (f64::from(monitor.work_width) - 2.0 * edge, f64::from(monitor.work_height) - title - edge);
    if room.0 < 320.0 || room.1 < 320.0 {
        return None;
    }
    let (w, h) = match custom {
        Some((w, h)) if (320..=7680).contains(&w) && (320..=7680).contains(&h) => (f64::from(w), f64::from(h)),
        Some(_) => return None,
        None => {
            let limit = if room.1 > room.0 { (LIMIT.1, LIMIT.0) } else { LIMIT };
            let f = (limit.0 / room.0).min(limit.1 / room.1).min(1.0);
            (room.0 * f, room.1 * f)
        }
    };
    // Video is a multiple of 8; anything else is scaled a little, which blurs text.
    let grid = |v: f64| (v as u32) / 8 * 8;
    let (width, height) = (grid(w), grid(h));
    let fit = (room.0 / f64::from(width)).min(room.1 / f64::from(height));
    let fit = if custom.is_some() { fit.min(1.0) } else if fit < 1.05 { 1.0 } else { fit };
    let shown = ((f64::from(width) * fit) as u32, (f64::from(height) * fit) as u32);
    let auto = (160.0 * scale * DENSITY / fit).round() as u32;
    Some(Plan {
        width,
        height,
        dpi: dpi.unwrap_or(auto).clamp(72, 640),
        frame: Frame {
            x: monitor.work_x + ((f64::from(monitor.work_width) - f64::from(shown.0)) / 2.0) as i32,
            y: monitor.work_y + (title + (room.1 - f64::from(shown.1)) / 2.0) as i32,
            width: shown.0,
            height: shown.1,
        },
    })
}

/// `INFO: New display: 1920x1080/160 (id=37)`, as scrcpy says it.
pub fn display_id(output: &str) -> Option<u32> {
    let rest = &output[output.find("New display: ")?..];
    let id = &rest[rest.find("(id=")? + 4..];
    id[..id.find(')')?].parse().ok().filter(|id| *id > 0)
}

/// An app's window on the phone's second display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppWindow {
    pub task: u32,
    root: u32,
    pub package: String,
    /// left, top, right, bottom
    pub bounds: (i32, i32, i32, i32),
    pub front: bool,
}

const DESKTOP: &str = ".DesktopActivity";

struct Task<'a> {
    window: AppWindow,
    display: u32,
    activity: &'a str,
    visible: bool,
}

/// `cmd activity stack list`, the front first. `None`: not such a list (a failed read, not "no windows").
fn tasks(text: &str) -> Option<Vec<Task<'_>>> {
    let value = |line: &'_ str, key: &str| -> Option<String> {
        line.split_whitespace().find_map(|w| w.strip_prefix(key)).map(|v| v.trim_end_matches([',', '}']).to_owned())
    };
    let (mut root, mut any, mut out) = (None, false, Vec::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with("RootTask ") || line.starts_with("Stack ") {
            root = value(line, "id=").and_then(|v| v.parse().ok()).zip(value(line, "displayId=").and_then(|v| v.parse().ok()));
            any |= root.is_some();
        } else if let (Some(rest), Some((root, display))) = (line.strip_prefix("taskId="), root) {
            let Some((id, rest)) = rest.split_once(':') else { continue };
            let Some((package, activity)) = rest.split_whitespace().next().and_then(|c| c.split_once('/')) else { continue };
            let edges: Vec<i32> = value(rest, "bounds=").unwrap_or_default().split(['[', ']', ',']).filter_map(|n| n.parse().ok()).collect();
            let (Ok(task), &[l, t, r, b]) = (id.parse(), edges.as_slice()) else { continue };
            if !is_valid_package(package) {
                continue;
            }
            let window = AppWindow { task, root, package: package.to_owned(), bounds: (l, t, r, b), front: false };
            out.push(Task { window, display, activity, visible: value(rest, "visible=").as_deref() == Some("true") });
        }
    }
    any.then_some(out)
}

fn windows_on(display: u32, text: &str) -> Option<Vec<AppWindow>> {
    let here = tasks(text)?.into_iter().filter(|t| t.display == display);
    let mut first = true;
    Some(
        here.filter_map(|t| {
            // A desktop in front of them: no app is.
            let front = std::mem::take(&mut first) && t.visible;
            (!t.activity.ends_with(DESKTOP)).then(|| AppWindow { front, ..t.window })
        })
        .collect(),
    )
}

/// The phone's own screen must not keep the desktop of a display that is gone.
fn desktops_on(display: u32, text: &str) -> Vec<u32> {
    let all = tasks(text).unwrap_or_default();
    all.into_iter().filter(|t| t.display == display && t.window.package == COMPANION_PACKAGE && t.activity.ends_with(DESKTOP)).map(|t| t.window.root).collect()
}

/// A phone setting PC Mode needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Freeform,
    ForcedDesktop,
    Resizable,
    /// Turned off when the brightness is set by hand.
    AdaptiveBrightness,
}

/// Windows for apps, every app resizable, and none of the phone maker's own desktop.
const NEEDED: [(Setting, &str); 3] = [(Setting::Freeform, "1"), (Setting::ForcedDesktop, "0"), (Setting::Resizable, "1")];

impl Setting {
    const ALL: [Self; 4] = [Self::Freeform, Self::ForcedDesktop, Self::Resizable, Self::AdaptiveBrightness];

    const fn place(self) -> (&'static str, &'static str) {
        match self {
            Self::Freeform => ("global", "enable_freeform_support"),
            Self::ForcedDesktop => ("global", "force_desktop_mode_on_external_displays"),
            Self::Resizable => ("global", "force_resizable_activities"),
            Self::AdaptiveBrightness => ("system", "screen_brightness_mode"),
        }
    }
}

/// `null`, or a small number.
fn setting_value(output: &str) -> Option<String> {
    let t = output.trim();
    (t == "null" || ((1..=9).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()))).then(|| t.to_owned())
}

/// The commands. Only numbers and checked names go into them.
mod lines {
    use super::{AppWindow, Setting, COMPANION_PACKAGE, DESKTOP};
    use crate::adb::is_valid_package;

    const MAIN: &str = "-a android.intent.action.MAIN -c android.intent.category.LAUNCHER";

    pub fn tasks() -> String {
        "cmd activity stack list | grep -E '^(RootTask|Stack) |^ +taskId='".into()
    }
    pub fn desktop(display: u32) -> String {
        format!("cmd activity start-activity --display {display} --activityType 2 -n {COMPANION_PACKAGE}/{DESKTOP}")
    }
    /// Through the companion, which opens it as a window of a good size.
    pub fn open(package: &str, display: u32) -> Option<String> {
        is_valid_package(package)
            .then(|| format!("cmd activity start-activity --display {display} -n {COMPANION_PACKAGE}/.DesktopLaunchActivity --es conduit.package {package}"))
    }
    /// Its launcher intent brings the window to the front; some phones move it then, so its place is set again.
    pub fn focus(w: &AppWindow, display: u32) -> Option<String> {
        let (p, (l, t, r, b)) = (&w.package, w.bounds);
        let back = if l >= 0 && t >= 0 { format!("; cmd activity task resize {} {l} {t} {r} {b}", w.task) } else { String::new() };
        is_valid_package(p).then(|| {
            format!("c=$(cmd package resolve-activity --brief {MAIN} {p} | tail -n 1); case \"$c\" in {p}/*) cmd activity start-activity --display {display} {MAIN} -n \"$c\"{back};; *) echo Error: no such app;; esac")
        })
    }
    pub fn close(root: u32) -> String {
        format!("cmd activity stack remove {root}")
    }
    pub fn read(s: Setting) -> String {
        let (table, key) = s.place();
        format!("settings get {table} {key}")
    }
    /// `value` came through `setting_value`.
    pub fn write(s: Setting, value: &str) -> String {
        let (table, key) = s.place();
        if value == "null" {
            return format!("settings delete {table} {key}; settings get {table} {key}");
        }
        // Some phones ignore `settings put` and take the same through the settings provider.
        format!(
            "settings put {table} {key} {value}; [ \"$(settings get {table} {key})\" = {value} ] || \
             content insert --uri content://settings/{table} --bind name:s:{key} --bind value:s:{value}; settings get {table} {key}"
        )
    }
    pub fn levels() -> String {
        "cmd media_session volume --stream 3 --get; echo @; settings get system screen_brightness; \
         cmd overlay lookup android android:integer/config_screenBrightnessSettingMaximum 2>/dev/null"
            .into()
    }
    pub fn volume(level: u32) -> String {
        // `cmd audio` also works where apps in the background may not change the volume; older phones lack it.
        format!("cmd audio set-volume 3 {level} 2>&1 | grep -qiE 'unknown|error|no shell' && cmd media_session volume --stream 3 --set {level}; true")
    }
    pub fn brightness(level: u32) -> String {
        format!(
            "settings put system screen_brightness {level}; [ \"$(settings get system screen_brightness)\" = {level} ] || \
             content insert --uri content://settings/system --bind name:s:screen_brightness --bind value:s:{level}; settings get system screen_brightness"
        )
    }
}

fn refused(output: &str) -> bool {
    output.lines().map(str::trim).any(|l| l.starts_with("Error") || l.contains("Exception") || l.starts_with("Unknown command") || l.starts_with("No shell command"))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Levels {
    /// Level and highest level.
    pub volume: Option<(u32, u32)>,
    pub brightness: Option<(u32, u32)>,
}

impl Levels {
    fn parse(output: &str) -> Self {
        let (sound, light) = output.split_once('@').unwrap_or((output, ""));
        // "[V] volume is 7 in range [0..15]"
        let volume = sound.lines().rev().find_map(|l| {
            let (level, range) = l[l.find("volume is ")? + 10..].split_once(" in range [")?;
            let (_, top) = range.trim_end().trim_end_matches(']').split_once("..")?;
            Some((level.parse().ok()?, top.parse().ok()?)).filter(|(l, t): &(u32, u32)| l <= t && *t > 0)
        });
        let mut light = light.lines().map(str::trim).filter(|l| !l.is_empty());
        let level: Option<u32> = light.next().and_then(|l| l.parse().ok());
        // Without an answer: what most phones have.
        let top = light.next().and_then(|l| l.parse().ok()).filter(|t| (2..=65_535).contains(t)).unwrap_or(255);
        // Some phones store more than they say they do.
        Self { volume, brightness: level.map(|l| (l, top.max(l).max(1))) }
    }
}

pub fn percent((level, top): (u32, u32)) -> u32 {
    (f64::from(level) * 100.0 / f64::from(top.max(1))).round() as u32
}

fn of_percent(percent: u32, top: u32) -> u32 {
    (f64::from(percent.min(100)) * f64::from(top) / 100.0).round() as u32
}

/// The paired phone over adb, on the cable or through the bridge.
#[derive(Clone)]
pub struct Phone {
    adb: PathBuf,
    serial: String,
}

/// One change of the phone's settings at a time.
static GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

impl Phone {
    pub fn new(adb: &Path, serial: &str) -> Result<Self, AdbError> {
        let ok = is_bridge_serial(serial) || is_valid_usb_serial(serial);
        ok.then(|| Self { adb: adb.into(), serial: serial.into() }).ok_or(AdbError::InvalidSerial)
    }

    async fn sh(&self, line: &str) -> Result<String, AdbError> {
        let out = adb::host(&self.adb, &["-s", &self.serial, "shell", line], Duration::from_secs(10)).await?;
        if out.starts_with("error: ") || out.starts_with("adb: ") { Err(AdbError::NoPhone) } else { Ok(out) }
    }

    async fn order(&self, line: &str) -> Result<(), AdbError> {
        if refused(&self.sh(line).await?) { Err(AdbError::Failed("the phone refused".into())) } else { Ok(()) }
    }

    pub async fn windows(&self, display: u32) -> Option<Vec<AppWindow>> {
        windows_on(display, &self.sh(&lines::tasks()).await.ok()?)
    }

    pub async fn show_desktop(&self, display: u32) -> Result<(), AdbError> {
        self.order(&lines::desktop(display)).await
    }

    /// Conduit's desktop leaves that display, so that it does not move to the phone's own screen with it.
    pub async fn remove_desktop(&self, display: u32) {
        let Ok(text) = self.sh(&lines::tasks()).await else { return };
        for root in desktops_on(display, &text) {
            let _ = self.sh(&lines::close(root)).await;
        }
    }

    pub async fn open(&self, package: &str, display: u32) -> Result<(), AdbError> {
        self.order(&lines::open(package, display).ok_or(AdbError::InvalidArgument)?).await
    }

    pub async fn focus(&self, w: &AppWindow, display: u32) -> Result<(), AdbError> {
        self.order(&lines::focus(w, display).ok_or(AdbError::InvalidArgument)?).await
    }

    pub async fn close(&self, w: &AppWindow) -> Result<(), AdbError> {
        self.order(&lines::close(w.root)).await
    }

    pub async fn levels(&self) -> Result<Levels, AdbError> {
        Ok(Levels::parse(&self.sh(&lines::levels()).await?))
    }

    /// The levels as they are then: a phone may keep the volume lower.
    pub async fn set_volume(&self, percent: u32) -> Result<Levels, AdbError> {
        let (_, top) = self.levels().await?.volume.ok_or(AdbError::InvalidArgument)?;
        self.sh(&lines::volume(of_percent(percent, top))).await?;
        self.levels().await
    }

    /// Adaptive brightness would take it back, so it goes off until [`Self::restore`].
    pub async fn set_brightness(&self, percent: u32) -> Result<Levels, AdbError> {
        let (_, top) = self.levels().await?.brightness.ok_or(AdbError::InvalidArgument)?;
        self.change(&[(Setting::AdaptiveBrightness, "0")]).await?;
        let want = of_percent(percent, top).max(1);
        if self.sh(&lines::brightness(want)).await?.lines().last().map(str::trim) != Some(&want.to_string()) {
            return Err(AdbError::Failed("the phone kept its brightness".into()));
        }
        self.levels().await
    }

    /// Sets what PC Mode needs. The phone's own values are written down before the first change.
    pub async fn prepare(&self) -> Result<(), AdbError> {
        self.change(&NEEDED).await
    }

    async fn change(&self, wanted: &[(Setting, &str)]) -> Result<(), AdbError> {
        let _one = GUARD.lock().await;
        let who = self.who().await?;
        let mut changes = Vec::new();
        for (s, want) in wanted {
            let now = setting_value(&self.sh(&lines::read(*s)).await?).ok_or(AdbError::Failed("an unexpected setting".into()))?;
            if now != *want {
                changes.push((*s, *want, now));
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        let mut journal = Journal::load();
        for (s, _, was) in &changes {
            journal.note(&who, *s, was);
        }
        journal.save().map_err(|_| AdbError::Failed("the phone's settings could not be written down".into()))?;
        for (s, want, _) in changes {
            self.write(s, want).await?;
        }
        Ok(())
    }

    async fn write(&self, s: Setting, value: &str) -> Result<(), AdbError> {
        let now = self.sh(&lines::write(s, value)).await?;
        let kept = now.lines().last().and_then(setting_value);
        if kept.as_deref() == Some(value) { Ok(()) } else { Err(AdbError::Failed("the phone did not take a setting".into())) }
    }

    async fn who(&self) -> Result<String, AdbError> {
        let t = self.sh("getprop ro.serialno").await?.trim().to_owned();
        if is_valid_usb_serial(&t) { Ok(t) } else { Err(AdbError::NoPhone) }
    }

    /// Puts back what was written down for this phone. What fails stays written down for the next time.
    pub async fn restore(&self) -> Result<(), AdbError> {
        let _one = GUARD.lock().await;
        let mut journal = Journal::load();
        if journal.0.is_empty() {
            return Ok(());
        }
        let who = self.who().await?;
        let mut result = Ok(());
        for (s, was) in journal.of(&who) {
            match self.write(s, &was).await {
                Ok(()) => journal.0.retain(|e| !(e.0 == who && e.1 == s)),
                Err(e) => result = Err(e),
            }
        }
        journal.save().map_err(|_| AdbError::Failed("the note could not be cleared".into()))?;
        result
    }
}

/// Whether some phone still has settings of ours.
pub fn has_notes() -> bool {
    !Journal::load().0.is_empty()
}

/// The phone's own settings while ours are in place: `<ro.serialno> <setting> <value>` lines in the app's folder, so
/// that they come back after a crash too.
struct Journal(Vec<(String, Setting, String)>);

impl Journal {
    fn file() -> Option<PathBuf> {
        Some(crate::prefs::app_dir()?.join("pc-mode-settings.txt"))
    }

    fn load() -> Self {
        Self::parse(&Self::file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
    }

    /// Unknown settings and odd values are left out: a changed file cannot name others.
    fn parse(text: &str) -> Self {
        let line = |l: &str| {
            let mut f = l.split(' ');
            let (who, key, value) = (f.next()?, f.next()?, setting_value(f.next()?)?);
            let s = Setting::ALL.into_iter().find(|s| s.place().1 == key)?;
            is_valid_usb_serial(who).then(|| (who.to_owned(), s, value))
        };
        Self(text.lines().filter_map(line).collect())
    }

    fn text(&self) -> String {
        self.0.iter().map(|(who, s, v)| format!("{who} {} {v}\n", s.place().1)).collect()
    }

    /// The oldest note holds the phone's own value.
    fn note(&mut self, who: &str, s: Setting, was: &str) {
        if !self.0.iter().any(|e| e.0 == who && e.1 == s) {
            self.0.push((who.into(), s, was.into()));
        }
    }

    fn of(&self, who: &str) -> Vec<(Setting, String)> {
        self.0.iter().filter(|e| e.0 == who).map(|e| (e.1, e.2.clone())).collect()
    }

    fn save(&self) -> std::io::Result<()> {
        let file = Self::file().ok_or(std::io::ErrorKind::NotFound)?;
        if self.0.is_empty() {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = file.with_extension("new");
        std::fs::write(&new, self.text())?;
        std::fs::rename(new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(w: i32, h: i32, scale: f64, x: i32, primary: bool) -> Monitor {
        let bar = (48.0 * scale) as i32;
        Monitor { x, y: 0, width: w, height: h, work_x: x, work_y: 0, work_width: w, work_height: h - bar, scale, primary }
    }

    #[test]
    fn the_display_fits_its_monitor() {
        for (w, h, scale) in [(1920, 1080, 1.0), (1920, 1200, 1.25), (2560, 1440, 1.5), (3840, 2160, 2.0), (7680, 4320, 2.0), (1080, 1920, 1.0), (5120, 1440, 1.0)] {
            let m = monitor(w, h, scale, 100, false);
            let p = plan(&m, None, None).expect("room");
            assert!(p.width % 8 == 0 && p.height % 8 == 0, "{p:?}");
            assert!(p.width.max(p.height) <= 3840 && p.width.min(p.height) <= 2160);
            let f = p.frame;
            assert!(f.x >= m.work_x && f.y > m.work_y, "{p:?}");
            assert!(f.x + f.width as i32 <= m.work_x + m.work_width && f.y + f.height as i32 <= m.work_y + m.work_height, "{p:?}");
            if w <= 3840 && h <= 2160 {
                assert_eq!((f.width, f.height), (p.width, p.height), "one pixel for one");
            }
        }
        assert_eq!(plan(&monitor(1920, 1080, 1.0, 0, true), None, None).expect("room").dpi, 120);
        assert_eq!(plan(&monitor(3840, 2160, 2.0, 0, true), None, None).expect("room").dpi, 240);
    }

    #[test]
    fn a_chosen_size_is_kept_and_shown_smaller_if_it_must() {
        let m = monitor(1920, 1080, 1.0, 0, true);
        let p = plan(&m, Some((2560, 1440)), Some(200)).expect("room");
        assert_eq!((p.width, p.height, p.dpi), (2560, 1440, 200));
        assert!(p.frame.width < 1920 && p.frame.height < 1032);
        assert_eq!(plan(&m, Some((1280, 720)), None).expect("room").frame.width, 1280);
        assert!(plan(&m, Some((10, 10)), None).is_none() && plan(&monitor(300, 200, 1.0, 0, true), None, None).is_none());
        let order: Vec<i32> = in_order(vec![monitor(1, 1, 1.0, 1920, false), monitor(1, 1, 1.0, 0, true), monitor(1, 1, 1.0, -1920, false)]).iter().map(|m| m.x).collect();
        assert_eq!(order, [0, -1920, 1920]);
    }

    #[test]
    fn scrcpy_says_which_display() {
        assert_eq!(display_id("INFO: x\n[server] INFO: New display: 1920x1080/160 (id=37)\nINFO: y"), Some(37));
        for bad in ["", "New display: 1920x1080/160", "New display: 1x1/1 (id=", "New display: 1x1/1 (id=0)", "(id=4)"] {
            assert_eq!(display_id(bad), None);
        }
    }

    const LIST: &str = "RootTask id=31 bounds=[0,0][1920,1080] displayId=7 userId=0\n\
          \x20 taskId=31: com.chat/com.chat.Main bounds=[754,174][1166,906] userId=0 visible=true topActivity=x\n\
        RootTask id=30 bounds=[0,0][1920,1080] displayId=7 userId=0\n\
          \x20 taskId=30: com.notes/.Main bounds=[10,20][500,600] userId=0 visible=true\n\
        RootTask id=29 bounds=[0,0][1920,1080] displayId=7 userId=0\n\
          \x20 taskId=29: com.conduit.companion/com.conduit.companion.DesktopActivity bounds=[0,0][1920,1080] userId=0 visible=true\n\
        Stack id=1 bounds=[0,0][1080,2400] displayId=0 userId=0\n\
          \x20 taskId=5: com.home/.Home bounds=[0,0][1080,2400] userId=0 visible=true\n\
          \x20 taskId=6: com.bad;rm/.X bounds=[0,0][1,1] visible=true\n";

    #[test]
    fn lists_the_apps_on_the_display() {
        let w = windows_on(7, LIST).expect("a list");
        assert_eq!(w.iter().map(|w| (w.task, w.package.as_str(), w.front)).collect::<Vec<_>>(), [(31, "com.chat", true), (30, "com.notes", false)]);
        assert_eq!(w[0].bounds, (754, 174, 1166, 906));
        assert_eq!(windows_on(9, LIST), Some(vec![]));
        assert_eq!(windows_on(7, "error: closed"), None, "not the same as no windows");
        assert_eq!((desktops_on(7, LIST), desktops_on(0, LIST)), (vec![29], vec![]));
    }

    #[test]
    fn only_checked_words_reach_the_phone() {
        assert!(lines::open("com.chat; reboot", 7).is_none() && lines::open("$(x)", 7).is_none());
        let mut w = windows_on(7, LIST).expect("a list").remove(0);
        let line = lines::focus(&w, 7).expect("ok");
        assert!(line.contains("case \"$c\" in com.chat/*)") && line.contains("task resize 31 754 174 1166 906"));
        w.bounds.0 = -5;
        assert!(!lines::focus(&w, 7).expect("ok").contains("resize"));
        w.package = "x y".into();
        assert!(lines::focus(&w, 7).is_none());
        for bad in ["1; reboot", "", "-1", "1234567890", "x"] {
            assert_eq!(setting_value(bad), None);
        }
        assert!(Phone::new(Path::new("adb"), "10.0.0.2:5555").is_err() && Phone::new(Path::new("adb"), "127.0.0.1:51234").is_ok());
    }

    #[test]
    fn levels_are_what_the_phone_says() {
        let l = Levels::parse("[V] will get volume\n[V] volume is 7 in range [0..15]\n@\n100\n2047\n");
        assert_eq!(l, Levels { volume: Some((7, 15)), brightness: Some((100, 2047)) });
        assert_eq!(Levels::parse("@\n77\nError: no such thing\n").brightness, Some((77, 255)));
        assert_eq!(Levels::parse("Unknown command\n@\nnull\n"), Levels::default());
        assert_eq!((percent((7, 15)), of_percent(47, 15), of_percent(100, 15), of_percent(250, 15)), (47, 7, 15, 15));
    }

    #[test]
    fn the_oldest_note_is_the_phone_s_own_value() {
        let mut j = Journal::parse("SER1 enable_freeform_support null\nSER1 other_setting 1\nbad\nSER1 screen_brightness_mode 1;x\n");
        assert_eq!(j.0.len(), 1);
        j.note("SER1", Setting::Freeform, "1");
        j.note("SER1", Setting::Resizable, "0");
        j.note("SER2", Setting::Freeform, "0");
        assert_eq!(j.of("SER1"), [(Setting::Freeform, "null".into()), (Setting::Resizable, "0".into())]);
        assert_eq!(Journal::parse(&j.text()).0, j.0);
    }
}
