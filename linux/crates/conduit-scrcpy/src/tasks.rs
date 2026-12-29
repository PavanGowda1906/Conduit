//! Pure parsers for the phone's window-manager shell output (PC Mode / App Windows). No I/O.
//!
//! Port of Helpers/PhoneTasks.swift. Formats are the ones verified on Android 16 / OriginOS 6
//! (scripts/probes/results/V2437-OriginOS6.md). The output describes tasks (ids, components,
//! bounds), never app content.

use std::collections::HashMap;

use crate::names;

/// A rectangle in Android display pixels, `[left,top][right,bottom]`, right and bottom exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PixelRect {
    pub const COORDINATE_LIMIT: i32 = 16_384;

    /// `None` unless every edge is within +-16384 and the rectangle is not empty.
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Option<PixelRect> {
        let r = -Self::COORDINATE_LIMIT..=Self::COORDINATE_LIMIT;
        (r.contains(&left)
            && r.contains(&top)
            && r.contains(&right)
            && r.contains(&bottom)
            && right > left
            && bottom > top)
            .then_some(PixelRect {
                left,
                top,
                right,
                bottom,
            })
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// `[754,174][1166,906]` as printed by `cmd activity stack list`.
    pub fn parse_bracketed(s: &str) -> Option<PixelRect> {
        let numbers: Vec<&str> = s.split(['[', ']', ',']).filter(|p| !p.is_empty()).collect();
        if numbers.len() != 4 {
            return None;
        }
        let v: Vec<i32> = numbers.iter().filter_map(|n| n.parse().ok()).collect();
        if v.len() != 4 {
            return None;
        }
        PixelRect::new(v[0], v[1], v[2], v[3])
    }
}

/// A task's windowing mode as `dumpsys` prints it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskWindowingMode {
    Undefined,
    Fullscreen,
    Pinned,
    Freeform,
    MultiWindow,
}

impl TaskWindowingMode {
    pub fn parse(s: &str) -> Option<TaskWindowingMode> {
        Some(match s {
            "undefined" => TaskWindowingMode::Undefined,
            "fullscreen" => TaskWindowingMode::Fullscreen,
            "pinned" => TaskWindowingMode::Pinned,
            "freeform" => TaskWindowingMode::Freeform,
            "multi-window" => TaskWindowingMode::MultiWindow,
            _ => return None,
        })
    }
}

/// A task's activity type as `dumpsys` prints it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskActivityType {
    Undefined,
    Standard,
    Home,
    Recents,
    Assistant,
    Dream,
}

impl TaskActivityType {
    pub fn parse(s: &str) -> Option<TaskActivityType> {
        Some(match s {
            "undefined" => TaskActivityType::Undefined,
            "standard" => TaskActivityType::Standard,
            "home" => TaskActivityType::Home,
            "recents" => TaskActivityType::Recents,
            "assistant" => TaskActivityType::Assistant,
            "dream" => TaskActivityType::Dream,
            _ => return None,
        })
    }
}

/// One task from `cmd activity stack list`, optionally enriched with `dumpsys` details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneTask {
    pub task_id: u32,
    pub root_task_id: u32,
    pub display_id: u32,
    /// Base activity, `pkg/fully.qualified.Class`.
    pub component: String,
    pub bounds: PixelRect,
    pub is_visible: bool,
    /// Position of the task's root on its display: 0 is the top of the z-order.
    pub z_order: u32,
    pub windowing_mode: Option<TaskWindowingMode>,
    /// Activity type of the task's root (`home` for launcher tasks).
    pub root_activity_type: Option<TaskActivityType>,
}

impl PhoneTask {
    pub fn package(&self) -> &str {
        names::package_of_component(&self.component).unwrap_or("")
    }

    /// The same task at other bounds.
    pub fn with_bounds(&self, bounds: PixelRect) -> PhoneTask {
        PhoneTask {
            bounds,
            ..self.clone()
        }
    }
}

/// One `* Task{...}` line of `dumpsys activity activities`. Joined to tasks by id only (its `A=`
/// field is the task affinity, not the package).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDetail {
    pub task_id: u32,
    /// `None` for root tasks.
    pub root_task_id: Option<u32>,
    pub display_id: u32,
    pub activity_type: Option<TaskActivityType>,
    pub windowing_mode: Option<TaskWindowingMode>,
    pub is_visible: Option<bool>,
}

/// `key=value` tokens separated by spaces (or a trailing `}`); the first occurrence wins.
fn key_values(line: &str) -> HashMap<&str, &str> {
    let mut out = HashMap::new();
    for token in line.split(' ').filter(|t| !t.is_empty()) {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        let value = value.trim_end_matches(['}', ',']);
        out.entry(key).or_insert(value);
    }
    out
}

fn non_empty_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '\r']).filter(|l| !l.is_empty())
}

fn parse_u32(s: Option<&&str>) -> Option<u32> {
    s.and_then(|v| v.parse().ok())
}

/// Parsers for `cmd activity stack list` and `dumpsys activity activities`.
pub mod parser {
    use super::*;

    /// Tasks with a real component, in listing order (top of each display first).
    pub fn parse_stack_list(text: &str) -> Vec<PhoneTask> {
        let mut tasks = Vec::new();
        let mut root: Option<(u32, u32, u32)> = None;
        let mut roots_per_display: HashMap<u32, u32> = HashMap::new();
        for raw in non_empty_lines(text) {
            let line = raw.trim_start_matches(' ');
            if is_root(line) {
                root = None;
                let f = key_values(line);
                let (Some(id), Some(display)) =
                    (parse_u32(f.get("id")), parse_u32(f.get("displayId")))
                else {
                    continue;
                };
                let order = roots_per_display.entry(display).or_insert(0);
                root = Some((id, display, *order));
                *order += 1;
            } else if line.starts_with("taskId=") {
                if let Some(r) = root {
                    if let Some(task) = parse_task_line(line, r) {
                        tasks.push(task);
                    }
                }
            }
        }
        tasks
    }

    /// `RootTask` lines that carry an id and a display.
    pub fn root_task_count(text: &str) -> usize {
        non_empty_lines(text)
            .map(|raw| raw.trim_start_matches(' '))
            .filter(|l| is_root(l))
            .filter(|l| {
                let f = key_values(l);
                parse_u32(f.get("id")).is_some()
                    && f.get("displayId")
                        .and_then(|v| v.parse::<i64>().ok())
                        .is_some()
            })
            .count()
    }

    /// Root (2-space) and child (4-space) `* Task{` lines inside `Display #N` sections. Deeper
    /// repeats are ignored; the first unindented line after the sections ends the scan.
    pub fn parse_dumpsys_activities(text: &str) -> Vec<TaskDetail> {
        let mut details = Vec::new();
        let mut display: Option<u32> = None;
        for raw in non_empty_lines(text) {
            if let Some(rest) = raw.strip_prefix("Display #") {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                display = digits.parse().ok();
                continue;
            }
            let Some(d) = display else { continue };
            let indent = raw.len() - raw.trim_start_matches(' ').len();
            let line = &raw[indent..];
            if !((indent == 2 || indent == 4) && line.starts_with("* Task{")) {
                if indent < 2 {
                    break;
                }
                continue;
            }
            let Some(hash) = line.find('#') else { continue };
            let digits: String = line[hash + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            let Ok(id) = digits.parse::<u32>() else {
                continue;
            };
            let f = key_values(line);
            details.push(TaskDetail {
                task_id: id,
                root_task_id: parse_u32(f.get("rootTaskId")),
                display_id: parse_u32(f.get("displayId")).unwrap_or(d),
                activity_type: f.get("type").and_then(|v| TaskActivityType::parse(v)),
                windowing_mode: f.get("mode").and_then(|v| TaskWindowingMode::parse(v)),
                is_visible: f.get("visible").map(|v| *v == "true"),
            });
        }
        details
    }

    /// Adds each task's windowing mode and its root's activity type.
    pub fn merge(tasks: Vec<PhoneTask>, details: &[TaskDetail]) -> Vec<PhoneTask> {
        let mut by_id: HashMap<u32, &TaskDetail> = HashMap::new();
        for d in details {
            by_id.entry(d.task_id).or_insert(d);
        }
        tasks
            .into_iter()
            .map(|mut t| {
                t.windowing_mode = by_id.get(&t.task_id).and_then(|d| d.windowing_mode);
                t.root_activity_type = by_id
                    .get(&t.root_task_id)
                    .and_then(|d| d.activity_type)
                    .or_else(|| by_id.get(&t.task_id).and_then(|d| d.activity_type));
                t
            })
            .collect()
    }

    /// Android 12 renamed `Stack` to `RootTask`; the fields are the same.
    fn is_root(line: &str) -> bool {
        line.starts_with("RootTask ") || line.starts_with("Stack ")
    }

    fn parse_task_line(line: &str, root: (u32, u32, u32)) -> Option<PhoneTask> {
        let body = &line["taskId=".len()..];
        let colon = body.find(':')?;
        let id: u32 = body[..colon].parse().ok()?;
        if id == 0 {
            return None;
        }
        let rest = body[colon + 1..].trim_start_matches(' ');
        let component = rest.split(' ').next().unwrap_or("");
        if !names::is_valid_component(component) {
            return None;
        }
        let f = key_values(rest);
        let bounds = PixelRect::parse_bracketed(f.get("bounds")?)?;
        Some(PhoneTask {
            task_id: id,
            root_task_id: root.0,
            display_id: root.1,
            component: component.to_string(),
            bounds,
            is_visible: f.get("visible") == Some(&"true"),
            z_order: root.2,
            windowing_mode: None,
            root_activity_type: None,
        })
    }
}

/// The PC Mode task poll: stack list and the filtered `dumpsys` Task lines in one round trip,
/// separated by [`snapshot::MARKER`].
pub mod snapshot {
    use super::*;

    pub const MARKER: &str = "@@CONDUIT-TASK-MODES@@";

    #[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
    pub enum SnapshotError {
        /// The second half (windowing modes) never arrived.
        #[error("the task snapshot was cut short")]
        MarkerMissing,
        /// No `RootTask` line: a failed read, not "no windows".
        #[error("the task snapshot has no root tasks")]
        NoRootTasks,
    }

    pub fn parse(output: &str) -> Vec<PhoneTask> {
        match output.find(MARKER) {
            None => parser::parse_stack_list(output),
            Some(i) => {
                let tasks = parser::parse_stack_list(&output[..i]);
                let details = parser::parse_dumpsys_activities(&output[i + MARKER.len()..]);
                parser::merge(tasks, &details)
            }
        }
    }

    /// `parse`, but a snapshot that cannot be a real phone's is an error instead of `[]`.
    pub fn parse_checked(output: &str) -> Result<Vec<PhoneTask>, SnapshotError> {
        let i = output.find(MARKER).ok_or(SnapshotError::MarkerMissing)?;
        let stack = &output[..i];
        if parser::root_task_count(stack) == 0 {
            return Err(SnapshotError::NoRootTasks);
        }
        let details = parser::parse_dumpsys_activities(&output[i + MARKER.len()..]);
        Ok(parser::merge(parser::parse_stack_list(stack), &details))
    }
}

/// Which tasks on the PC Mode display are user windows.
pub mod pc_mode_tasks {
    use super::*;

    /// Conduit's desktop behind the freeform windows.
    pub const DESKTOP_COMPONENT: &str =
        "com.conduit.companion/com.conduit.companion.DesktopActivity";
    /// Conduit's launch-with-bounds trampoline; it can show up for one poll.
    pub const LAUNCH_TRAMPOLINE_COMPONENT: &str =
        "com.conduit.companion/com.conduit.companion.DesktopLaunchActivity";

    /// Conduit's desktop is the display's home. An unknown type is not evidence of a problem.
    pub fn desktop_healthy(all: &[PhoneTask], display: u32) -> bool {
        all.iter()
            .filter(|t| t.component == DESKTOP_COMPONENT && t.display_id == display)
            .any(|t| matches!(t.root_activity_type, None | Some(TaskActivityType::Home)))
    }

    /// Where window number `index` opens on `display`: half its width and 72 % of its height, each a
    /// little further down and right (DesktopWindowBounds.kt). `None` without Conduit's desktop, whose
    /// size is the display's.
    pub fn cascade(all: &[PhoneTask], display: u32, index: usize) -> Option<PixelRect> {
        let desktop = all.iter().find(|t| t.component == DESKTOP_COMPONENT && t.display_id == display)?;
        let (w, h) = (f64::from(desktop.bounds.width()), f64::from(desktop.bounds.height()));
        let width = (w * 0.5).max(w.min(480.0));
        let height = (h * 0.72).max(h.min(480.0));
        let step = (index % 6) as f64 * h * 0.04;
        let left = (w * 0.12 + step).min(w - width).max(0.0).round() as i32;
        let top = (h * 0.06 + step).min(h - height).max(0.0).round() as i32;
        PixelRect::new(left, top, left + width.round() as i32, top + height.round() as i32)
    }

    /// `task` is the window on top of its display already, desktop included: raising it again
    /// would only restack the others and restart its activity.
    pub fn is_on_top(all: &[PhoneTask], display: u32, task: u32) -> bool {
        all.iter()
            .filter(|t| t.display_id == display && t.is_visible)
            .min_by_key(|t| t.z_order)
            .is_some_and(|t| t.task_id == task)
    }

    /// App windows on `display`, top first, without the desktop, the trampoline, launcher and
    /// recents tasks, and tasks whose known windowing mode is neither freeform nor fullscreen.
    pub fn windows(tasks: &[PhoneTask], display: u32) -> Vec<PhoneTask> {
        let mut out: Vec<PhoneTask> = tasks
            .iter()
            .filter(|t| t.display_id == display)
            .filter(|t| {
                t.component != DESKTOP_COMPONENT && t.component != LAUNCH_TRAMPOLINE_COMPONENT
            })
            .filter(|t| {
                !matches!(
                    t.root_activity_type,
                    Some(TaskActivityType::Home) | Some(TaskActivityType::Recents)
                )
            })
            .filter(|t| {
                matches!(
                    t.windowing_mode,
                    None | Some(TaskWindowingMode::Freeform) | Some(TaskWindowingMode::Fullscreen)
                )
            })
            .cloned()
            .collect();
        out.sort_by_key(|t| t.z_order);
        out
    }

    /// What the window list says about a phone whose display can't be told to open windows (before Android 13).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum OldPhoneNews {
        /// Apps are windows after all.
        Windows,
        /// Apps stay full screen.
        FullScreenOnly,
        /// An app that was open on the phone came over as it was: Android makes no window of it.
        CameFullScreen,
    }

    /// Follows the apps on such a phone. Each one is asked to be a window when it starts; only the list of
    /// windows tells what became of it.
    #[derive(Debug, Default)]
    pub struct OldPhone {
        on_phone: Vec<String>,
        /// Apps that were open on the phone's own screen, and whether that was said.
        came_over: Vec<(String, bool)>,
        windows: Option<bool>,
    }

    impl OldPhone {
        /// The user opens `package`.
        pub fn opening(&mut self, package: &str) {
            self.came_over.retain(|(p, _)| p != package);
            if self.on_phone.iter().any(|p| p == package) {
                self.came_over.push((package.to_owned(), false));
            }
        }

        pub fn polled(&mut self, all: &[PhoneTask], display: u32) -> Vec<OldPhoneNews> {
            self.on_phone = windows(all, 0).iter().map(|w| w.package().to_owned()).collect();
            let mut news = Vec::new();
            let (mut float, mut full) = (false, false);
            for w in windows(all, display) {
                let mode = w.windowing_mode;
                float |= mode == Some(TaskWindowingMode::Freeform);
                if mode != Some(TaskWindowingMode::Fullscreen) {
                    continue;
                }
                match self.came_over.iter_mut().find(|(p, _)| p == w.package()) {
                    Some((_, said)) if !*said => {
                        *said = true;
                        news.push(OldPhoneNews::CameFullScreen);
                    }
                    Some(_) => {}
                    None => full = true,
                }
            }
            if float && self.windows != Some(true) {
                self.windows = Some(true);
                news.push(OldPhoneNews::Windows);
            } else if full && self.windows.is_none() {
                self.windows = Some(false);
                news.push(OldPhoneNews::FullScreenOnly);
            }
            news
        }
    }

    /// What else is seen on `display` above the desktop: a picture-in-picture video, for example.
    pub fn others(tasks: &[PhoneTask], display: u32) -> Vec<PixelRect> {
        let windows = windows(tasks, display);
        tasks
            .iter()
            .filter(|t| t.display_id == display && t.is_visible)
            .filter(|t| t.component != DESKTOP_COMPONENT && t.component != LAUNCH_TRAMPOLINE_COMPONENT)
            .filter(|t| t.root_activity_type != Some(TaskActivityType::Home))
            .filter(|t| windows.iter().all(|w| w.task_id != t.task_id))
            .map(|t| t.bounds)
            .collect()
    }
}

/// Last line of `cmd package resolve-activity --brief ... <package>`, e.g. `com.android.settings/.Settings`.
pub fn parse_launcher_component(output: &str, package: &str) -> Option<String> {
    let last = non_empty_lines(output).last()?.trim();
    (names::is_valid_component(last) && names::package_of_component(last) == Some(package))
        .then(|| last.to_string())
}

/// `set-display-windowing-mode` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayWindowingMode {
    Fullscreen = 1,
    Freeform = 5,
}

impl DisplayWindowingMode {
    pub fn value(self) -> u32 {
        self as u32
    }

    /// `display windowing mode=freeform for displayId=50`.
    pub fn parse_reply(reply: &str) -> Option<(TaskWindowingMode, u32)> {
        let m = reply.find("display windowing mode=")? + "display windowing mode=".len();
        let d = reply.find(" for displayId=")?;
        if m > d {
            return None;
        }
        let mode = TaskWindowingMode::parse(&reply[m..d])?;
        let digits: String = reply[d + " for displayId=".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        Some((mode, digits.parse().ok()?))
    }
}

/// `dumpsys SurfaceFlinger` lines `Display <id> (virtual, "scrcpy")` and `layerFilter={layerStack=<n> ...}`:
/// logical display id (layer stack) -> SurfaceFlinger id, for `screencap -d`.
pub fn parse_surface_flinger_displays(text: &str) -> HashMap<u32, u64> {
    let mut out = HashMap::new();
    let mut current: Option<u64> = None;
    for raw in non_empty_lines(text) {
        let line = raw.trim_start_matches(' ');
        if let Some(rest) = line.strip_prefix("Display ") {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            current = if rest[digits.len()..].starts_with(" (") {
                digits.parse().ok()
            } else {
                None
            };
        } else if let (Some(id), Some(r)) = (current, line.find("layerStack=")) {
            let digits: String = line[r + "layerStack=".len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(stack) = digits.parse::<u32>() {
                out.entry(stack).or_insert(id);
            }
            current = None;
        }
    }
    out
}

/// `[V] volume is 7 in range [0..15]` from `cmd media_session volume --stream 3 --get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaVolume {
    pub level: i32,
    pub min: i32,
    pub max: i32,
}

impl MediaVolume {
    pub fn parse(output: &str) -> Option<MediaVolume> {
        for line in non_empty_lines(output)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let Some(r) = line.find("volume is ") else {
                continue;
            };
            let rest = &line[r + "volume is ".len()..];
            let in_range = rest.find(" in range [")?;
            let dots = rest.find("..")?;
            let close = rest.rfind(']')?;
            let lo_start = in_range + " in range [".len();
            if lo_start > dots || dots + 2 > close {
                return None;
            }
            let level: i32 = rest[..in_range].parse().ok()?;
            let lo: i32 = rest[lo_start..dots].parse().ok()?;
            let hi: i32 = rest[dots + 2..close].parse().ok()?;
            if !(lo <= level && level <= hi) {
                return None;
            }
            return Some(MediaVolume {
                level,
                min: lo,
                max: hi,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STACK: &str = "RootTask id=1 bounds=[0,0][1080,2400] displayId=0 userId=0
  taskId=1: com.bbk.launcher2/.Launcher bounds=[0,0][1080,2400] userId=0 visible=true topActivity=ComponentInfo{com.bbk.launcher2/com.bbk.launcher2.Launcher}
RootTask id=88 bounds=[0,0][2560,1408] displayId=37 userId=0
  taskId=88: com.conduit.companion/com.conduit.companion.DesktopActivity bounds=[0,0][2560,1408] userId=0 visible=true
RootTask id=91 bounds=[754,174][1166,906] displayId=37 userId=0
  taskId=91: com.android.settings/.Settings bounds=[754,174][1166,906] userId=0 visible=true
RootTask id=92 bounds=[10,10][500,500] displayId=37 userId=0
  taskId=93: com.google.android.youtube/com.google.android.youtube.app.WatchWhileActivity bounds=[10,10][500,500] userId=0 visible=false
  taskId=94: bad$name/.X bounds=[10,10][500,500] visible=true
";

    const DUMPSYS: &str = "Display #0 (activities from top to bottom):
  * Task{a1 #1 type=home A=1000:com.bbk.launcher2 U=0 visible=true mode=fullscreen translucent=false sz=1}
Display #37 (activities from top to bottom):
  * Task{b2 #88 type=home A=10200:com.conduit.companion U=0 visible=true mode=fullscreen translucent=false sz=1}
  * Task{c3 #91 type=standard A=1000:com.android.settings U=0 visible=true mode=freeform translucent=false sz=1}
  * Task{d4 #92 type=standard A=10150:x U=0 visible=false mode=freeform translucent=false sz=1}
    * Task{e5 #93 type=standard A=10150:x U=0 rootTaskId=92 visible=false mode=multi-window translucent=false sz=1}
      * Task{f6 #999 type=standard mode=freeform}
Resumed activities in task display areas (from top to bottom):
  * Task{zz #91 type=home mode=pinned}
";

    #[test]
    fn a_page_of_settings_that_an_app_opened_is_a_window_too() {
        let line = "RootTask id=7 bounds=[0,0][9,9] displayId=2 userId=0
  taskId=7: com.android.settings/com.android.settings.Settings$WifiSettingsActivity bounds=[0,0][9,9] userId=0 visible=true
";
        let tasks = parser::parse_stack_list(line);
        assert_eq!(tasks.iter().map(PhoneTask::package).collect::<Vec<_>>(), ["com.android.settings"]);
    }

    #[test]
    fn stack_list() {
        let tasks = parser::parse_stack_list(STACK);
        assert_eq!(tasks.len(), 4);
        assert_eq!(tasks[0].component, "com.bbk.launcher2/.Launcher");
        assert_eq!((tasks[0].display_id, tasks[0].z_order), (0, 0));
        let settings = &tasks[2];
        assert_eq!(settings.task_id, 91);
        assert_eq!(settings.root_task_id, 91);
        assert_eq!(settings.z_order, 1);
        assert_eq!(
            settings.bounds,
            PixelRect {
                left: 754,
                top: 174,
                right: 1166,
                bottom: 906
            }
        );
        assert_eq!(settings.package(), "com.android.settings");
        assert!(!tasks[3].is_visible);
        assert_eq!(tasks[3].root_task_id, 92);
        assert_eq!(parser::root_task_count(STACK), 4);
    }

    #[test]
    fn dumpsys_details_and_merge() {
        let details = parser::parse_dumpsys_activities(DUMPSYS);
        assert_eq!(details.len(), 5);
        assert_eq!(details[4].root_task_id, Some(92));
        assert_eq!(
            details[4].windowing_mode,
            Some(TaskWindowingMode::MultiWindow)
        );
        let merged = parser::merge(parser::parse_stack_list(STACK), &details);
        assert_eq!(merged[0].root_activity_type, Some(TaskActivityType::Home));
        assert_eq!(merged[2].windowing_mode, Some(TaskWindowingMode::Freeform));
        assert_eq!(
            merged[3].root_activity_type,
            Some(TaskActivityType::Standard)
        );
    }

    /// The words of Android 11 (`ActivityManager.StackInfo.toString`).
    #[test]
    fn android_11_says_stack() {
        let out = STACK.replace("RootTask id=", "Stack id=") + snapshot::MARKER + "\n" + DUMPSYS;
        let new = format!("{STACK}{}\n{DUMPSYS}", snapshot::MARKER);
        assert_ne!(out, new);
        assert_eq!(snapshot::parse_checked(&out), snapshot::parse_checked(&new));
        let line = crate::shell::task_snapshot();
        assert!(format!("{line:?}").contains("^(RootTask|Stack) "));
    }

    /// PC Mode on a Galaxy J6 (ArrowOS 11) with two windows side by side. The Mac app reads the same file.
    #[test]
    fn android_11_desktop_with_two_windows() {
        let text = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../macos/Tests/ConduitHelpersTests/Fixtures/Android11/pcmode-tasks.txt"
        ));
        let tasks = snapshot::parse_checked(text).unwrap_or_default();
        let windows = pc_mode_tasks::windows(&tasks, 6);
        assert_eq!(windows.iter().map(|t| t.task_id).collect::<Vec<_>>(), [252, 251]);
        assert_eq!(windows.iter().map(|t| t.bounds.width()).collect::<Vec<_>>(), [1146, 765]);
        assert!(windows.iter().all(|t| t.windowing_mode == Some(TaskWindowingMode::Freeform)
            && t.root_activity_type == Some(TaskActivityType::Standard)));
        let home = tasks.iter().find(|t| t.task_id == 249).and_then(|t| t.root_activity_type);
        assert_eq!(home, Some(TaskActivityType::Home));
    }

    #[test]
    fn snapshot_and_windows() {
        let out = format!("{STACK}{}\n{DUMPSYS}", snapshot::MARKER);
        let tasks = snapshot::parse_checked(&out).unwrap_or_default();
        let windows = pc_mode_tasks::windows(&tasks, 37);
        // Desktop removed; YouTube is multi-window so it is left out.
        assert_eq!(windows.iter().map(|t| t.task_id).collect::<Vec<_>>(), [91]);
        assert_eq!(
            snapshot::parse_checked(STACK),
            Err(snapshot::SnapshotError::MarkerMissing)
        );
        assert_eq!(
            snapshot::parse_checked(&format!("junk\n{}\n", snapshot::MARKER)),
            Err(snapshot::SnapshotError::NoRootTasks)
        );
        assert_eq!(snapshot::parse(STACK).len(), 4);
    }

    #[test]
    fn rects() {
        assert_eq!(
            PixelRect::parse_bracketed("[0,0][10,10]"),
            PixelRect::new(0, 0, 10, 10)
        );
        assert_eq!(PixelRect::parse_bracketed("[0,0][0,10]"), None);
        assert_eq!(PixelRect::parse_bracketed("[0,0][10]"), None);
        assert_eq!(PixelRect::parse_bracketed("[-20,0][10,99999]"), None);
        assert_eq!(
            PixelRect::parse_bracketed("[-20,-5][10,10]").map(|r| r.width()),
            Some(30)
        );
    }

    #[test]
    fn misc_parsers() {
        assert_eq!(
            parse_launcher_component(
                "priority=0\ncom.android.settings/.Settings\n",
                "com.android.settings"
            )
            .as_deref(),
            Some("com.android.settings/.Settings")
        );
        assert_eq!(parse_launcher_component("No activity found\n", "a.b"), None);
        assert_eq!(parse_launcher_component("x.y/.Main\n", "a.b"), None);
        assert_eq!(
            DisplayWindowingMode::parse_reply("display windowing mode=freeform for displayId=50"),
            Some((TaskWindowingMode::Freeform, 50))
        );
        assert_eq!(DisplayWindowingMode::parse_reply("nope"), None);
        let sf = "Display 4619827259835644672 (physical, \"\")\n   layerFilter={layerStack=0, toInternalDisplay=true}\nDisplay 11529215046068469762 (virtual, \"scrcpy\")\n   layerFilter={layerStack=37, toInternalDisplay=false}\n";
        let map = parse_surface_flinger_displays(sf);
        assert_eq!(map.get(&0), Some(&4619827259835644672));
        assert_eq!(map.get(&37), Some(&11529215046068469762));
        assert_eq!(
            MediaVolume::parse("[V] volume is 7 in range [0..15]\n"),
            Some(MediaVolume {
                level: 7,
                min: 0,
                max: 15
            })
        );
        assert_eq!(
            MediaVolume::parse("[V] volume is 17 in range [0..15]"),
            None
        );
    }

    #[test]
    fn an_old_phone_shows_what_became_of_the_apps() {
        use pc_mode_tasks::{OldPhone, OldPhoneNews::*};
        let task = |package: &str, display_id: u32, mode: Option<TaskWindowingMode>| PhoneTask {
            task_id: 1,
            root_task_id: 1,
            display_id,
            component: format!("{package}/{package}.Main"),
            bounds: PixelRect { left: 0, top: 0, right: 1280, bottom: 768 },
            is_visible: true,
            z_order: 0,
            windowing_mode: mode,
            root_activity_type: Some(TaskActivityType::Standard),
        };
        let (full, free) = (Some(TaskWindowingMode::Fullscreen), Some(TaskWindowingMode::Freeform));

        let mut phone = OldPhone::default();
        assert!(phone.polled(&[task("a.music", 0, full)], 8).is_empty());
        // It was open on the phone: that says nothing about windows, and is told once.
        phone.opening("a.music");
        assert_eq!(phone.polled(&[task("a.music", 8, full)], 8), [CameFullScreen]);
        assert!(phone.polled(&[task("a.music", 8, full)], 8).is_empty());
        phone.opening("a.clock");
        assert_eq!(phone.polled(&[task("a.clock", 8, free), task("a.music", 8, full)], 8), [Windows]);
        assert!(phone.polled(&[task("a.clock", 8, free), task("a.other", 8, full)], 8).is_empty());
        // Closed and opened again it is a window; brought over once more it is told once more.
        phone.opening("a.music");
        assert!(phone.polled(&[task("a.music", 8, free), task("a.clock", 0, full)], 8).is_empty());
        phone.opening("a.clock");
        assert_eq!(phone.polled(&[task("a.clock", 8, full)], 8), [CameFullScreen]);

        // The modes were not read, then a phone without windows, then one that has them after all.
        let mut phone = OldPhone::default();
        phone.opening("a.clock");
        assert!(phone.polled(&[task("a.clock", 8, None)], 8).is_empty());
        assert_eq!(phone.polled(&[task("a.clock", 8, full)], 8), [FullScreenOnly]);
        assert!(phone.polled(&[task("a.clock", 8, full)], 8).is_empty());
        assert_eq!(phone.polled(&[task("a.clock", 8, free)], 8), [Windows]);
    }
}
