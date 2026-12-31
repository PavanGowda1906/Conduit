//! "Continue here": the app that is open on the phone moves, still running, into a window on this computer. Closing the
//! window sends it back. The Mac app's `ContinueHere.swift` has the same rules and test cases.
//!
//! The window is scrcpy's own display on the phone, as large and as dense as its screen, and with a touch panel like it
//! (`conduit_mirror::twin`): otherwise Android builds the app's page anew at each move, and a half-typed text or a playing
//! video is gone. Where a phone does not allow that, its whole screen is shown instead, and the app stays where it is.

use crate::names;

pub const TITLE: &str = "Continue here";
pub const DETAIL: &str = "The app that is open on the phone moves to this computer";
/// On Home's button, and there from the click until the app is here.
pub const LINE: &str = "The app open on the phone";
pub const MOVING: &str = "Moving it here…";
/// Where the app can't move without starting over ([`crate::needs::can_move_running_apps`]).
pub const WHOLE_SCREEN_LINE: &str = "Shows the phone's whole screen, with the app that is open";
pub const WHOLE_SCREEN_TITLE: &str = "The phone's whole screen is on this computer";
pub const WHOLE_SCREEN_DETAIL: &str = "In a window of its own the app would start over on this phone";
pub const WHOLE_SCREEN_ONCE: &str = "Moving the app alone did not work this time";
pub const BACK_TO_PHONE: &str = "Back to phone";
pub const NO_WAY: &str = "Plug in the cable, or turn on Screen over Wi-Fi in Settings";

/// The app has a window here already.
pub fn is_here_already(app: &str) -> String {
    format!("{app} is open on this computer already")
}

/// The app in front on the phone's own screen.
#[derive(Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub package: String,
    pub task_id: u32,
    /// What Android moves: the task's own, never one it shares with another app.
    pub root_task_id: u32,
}

/// So that no log line can carry which app it is.
impl std::fmt::Debug for RunningApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RunningApp(task {}, root {})", self.task_id, self.root_task_id)
    }
}

/// Why nothing moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obstacle {
    Locked,
    NothingOpen,
    SharesScreen,
    HidesItself,
    Conduit,
    Unreadable,
}

impl Obstacle {
    pub const ALL: [Obstacle; 6] = {
        use Obstacle::*;
        [Locked, NothingOpen, SharesScreen, HidesItself, Conduit, Unreadable]
    };

    pub fn title(self) -> &'static str {
        match self {
            Obstacle::Locked => "The phone is locked",
            Obstacle::NothingOpen => "No app is open on the phone",
            Obstacle::SharesScreen => "Two apps share the phone's screen",
            Obstacle::HidesItself => "This app stays on the phone",
            Obstacle::Conduit => "That is Conduit itself",
            Obstacle::Unreadable => "The phone did not say which app is open",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Obstacle::Locked => "Unlock it, then try again",
            Obstacle::NothingOpen => "Open one there, or pick one under Apps",
            Obstacle::SharesScreen => "Make one of them full screen first",
            Obstacle::HidesItself => "It hides its page from computers, so its window would stay black",
            Obstacle::Conduit => "Open another app on the phone first",
            Obstacle::Unreadable => "Try again",
        }
    }
}

// MARK: What the phone says

pub(crate) const LOCK_MARK: &str = "@@CONDUIT-LOCK@@";
pub(crate) const LIST_MARK: &str = "@@CONDUIT-APPS@@";
const COMPANION: &str = "com.conduit.companion";

/// The output of [`crate::shell::app_in_front`]: what is in front, whether a PIN is due, and the open apps, topmost first.
pub fn app_in_front(output: &str) -> Result<RunningApp, Obstacle> {
    let (front, rest) = output.split_once(LOCK_MARK).ok_or(Obstacle::Unreadable)?;
    let (lock, list) = rest.split_once(LIST_MARK).ok_or(Obstacle::Unreadable)?;
    let front = front.lines().rfind(|l| !l.is_empty()).unwrap_or_default();
    // A phone that sleeps may still be open to everyone: only the lock itself counts.
    if front == "LOCKED" || lock.contains("deviceLocked=1") {
        return Err(Obstacle::Locked);
    }
    if front == "HOME" {
        return Err(Obstacle::NothingOpen);
    }
    let roots = roots(list);
    if roots.is_empty() {
        return Err(Obstacle::Unreadable);
    }
    // A video in a small floating picture lies above the app that is meant.
    let top = roots
        .iter()
        .find(|r| r.display == 0 && !r.tasks.is_empty() && r.mode != Some("pinned"))
        .ok_or(Obstacle::NothingOpen)?;
    if !matches!(top.kind, None | Some("standard" | "undefined")) {
        return Err(Obstacle::NothingOpen);
    }
    let ([(task_id, component)], None | Some("fullscreen" | "undefined")) = (top.tasks.as_slice(), top.mode) else {
        return Err(Obstacle::SharesScreen);
    };
    let package = names::package_of_component(component).filter(|p| names::is_valid_package(p)).ok_or(Obstacle::Unreadable)?;
    if package == COMPANION {
        return Err(Obstacle::Conduit);
    }
    if front == "HIDDEN" {
        return Err(Obstacle::HidesItself);
    }
    Ok(RunningApp { package: package.to_owned(), task_id: *task_id, root_task_id: top.id })
}

struct Root<'a> {
    id: u32,
    display: u32,
    mode: Option<&'a str>,
    kind: Option<&'a str>,
    /// Number and component.
    tasks: Vec<(u32, &'a str)>,
}

fn roots(text: &str) -> Vec<Root<'_>> {
    let mut roots: Vec<Root> = Vec::new();
    for line in text.lines().map(|l| l.trim_start_matches(' ')) {
        let value = |key: &str| line.split(' ').find_map(|w| w.strip_prefix(key)).and_then(|v| v.parse().ok());
        if line.starts_with("RootTask ") || line.starts_with("Stack ") {
            if let (Some(id), Some(display)) = (value("id="), value("displayId=")) {
                roots.push(Root { id, display, mode: None, kind: None, tasks: Vec::new() });
            }
            continue;
        }
        let Some(root) = roots.last_mut() else { continue };
        if let Some(mode) = line.strip_prefix("mWindowingMode=") {
            root.mode = Some(mode);
        } else if let Some(kind) = line.strip_prefix("mActivityType=") {
            root.kind = Some(kind);
        } else if let Some((id, component)) = line.strip_prefix("taskId=").and_then(|t| t.split_once(':')) {
            if let Ok(id) = id.parse() {
                root.tasks.push((id, component.trim_start().split(' ').next().unwrap_or_default()));
            }
        }
    }
    roots
}

// MARK: How it went

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    Here,
    /// Android left it where it was.
    Stayed,
    /// It ended on the way.
    Ended,
}

impl Arrival {
    pub fn title(self, app: &str) -> String {
        match self {
            Arrival::Here => format!("{app} is on this computer now"),
            Arrival::Stayed => format!("{app} stays on the phone"),
            Arrival::Ended => format!("{app} had to start again"),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Arrival::Here => "Close its window and it goes back to the phone",
            Arrival::Stayed => "It could not be moved to another screen",
            Arrival::Ended => "It closed on the way to this computer",
        }
    }
}

/// `output`: of [`crate::shell::open_apps`], read after the move. `None`: it can't be told yet; a phone always has at
/// least its home screen.
pub fn arrival(task_id: u32, display: u32, output: &str) -> Option<Arrival> {
    let roots = roots(output);
    if roots.is_empty() {
        return None;
    }
    let now = roots.iter().find(|r| r.tasks.iter().any(|t| t.0 == task_id)).map(|r| r.display);
    Some(match now {
        Some(d) if d == display => Arrival::Here,
        Some(_) => Arrival::Stayed,
        None => Arrival::Ended,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As simulated phones print it: Android 12 and later, topmost first.
    const NEWER: &str = "RootTask id=199 bounds=[0,0][1080,2340] displayId=0 userId=0\nmWindowingMode=fullscreen\n\
                         mActivityType=standard\n  taskId=199: com.example.notes/com.example.notes.EditActivity\n\
                         RootTask id=1 bounds=[0,0][1080,2340] displayId=0 userId=0\nmWindowingMode=fullscreen\n\
                         mActivityType=home\n  taskId=7: com.example.launcher/com.example.launcher.Launcher";
    /// Android 10 and 11.
    const OLDER: &str = "Stack id=66 bounds=[0,0][1080,2340] displayId=0 userId=0\nmWindowingMode=fullscreen\n\
                         mActivityType=standard\n  taskId=67: com.example.notes/.EditActivity\n\
                         Stack id=0 bounds=[0,0][1080,2340] displayId=0 userId=0\nmWindowingMode=fullscreen\n\
                         mActivityType=home\n  taskId=5: com.example.launcher/.Launcher";

    fn said(front: &str, locked: bool, apps: &str) -> String {
        format!("{front}\n{LOCK_MARK}\ndeviceLocked={}\n{LIST_MARK}\n{apps}\n", u8::from(locked))
    }

    fn package(output: &str) -> Option<String> {
        app_in_front(output).ok().map(|a| a.package)
    }

    #[test]
    fn the_app_in_front_is_found_on_every_android() {
        let app = |task_id, root_task_id| Ok(RunningApp { package: "com.example.notes".into(), task_id, root_task_id });
        assert_eq!(app_in_front(&said("AWAY", false, NEWER)), app(199, 199));
        assert_eq!(app_in_front(&said("AWAY", false, OLDER)), app(67, 66));
        assert_eq!(format!("{:?}", app(67, 66)), "Ok(RunningApp(task 67, root 66))", "no log line names the app");
    }

    #[test]
    fn a_phone_that_only_sleeps_is_no_obstacle_a_locked_one_is() {
        assert_eq!(package(&said("ASLEEP", false, NEWER)).as_deref(), Some("com.example.notes"));
        assert_eq!(app_in_front(&said("ASLEEP", true, NEWER)), Err(Obstacle::Locked));
        assert_eq!(app_in_front(&said("LOCKED", false, NEWER)), Err(Obstacle::Locked));
    }

    #[test]
    fn the_home_screen_is_no_app() {
        assert_eq!(app_in_front(&said("HOME", false, NEWER)), Err(Obstacle::NothingOpen));
        let home = "RootTask id=1 displayId=0\nmWindowingMode=fullscreen\nmActivityType=home\n  taskId=7: com.example.launcher/.Launcher";
        assert_eq!(app_in_front(&said("ASLEEP", false, home)), Err(Obstacle::NothingOpen));
        assert_eq!(app_in_front(&said("AWAY", false, &home.replace("=home", "=recents"))), Err(Obstacle::NothingOpen));
    }

    #[test]
    fn apps_that_share_the_screen_are_left_alone() {
        let split = "RootTask id=5 displayId=0\nmWindowingMode=fullscreen\nmActivityType=standard\n  \
                     taskId=8: com.example.notes/.EditActivity\n  taskId=9: com.example.maps/.MapActivity";
        assert_eq!(app_in_front(&said("AWAY", false, split)), Err(Obstacle::SharesScreen));
        for mode in ["split-screen-primary", "multi-window", "freeform"] {
            let shared = NEWER.replacen("mWindowingMode=fullscreen", &format!("mWindowingMode={mode}"), 1);
            assert_eq!(app_in_front(&said("AWAY", false, &shared)), Err(Obstacle::SharesScreen), "{mode}");
        }
    }

    #[test]
    fn a_floating_video_is_not_the_app_in_front() {
        let video = "RootTask id=300 displayId=0\nmWindowingMode=pinned\nmActivityType=standard\n  taskId=300: com.example.video/.Player\n";
        assert_eq!(package(&said("AWAY", false, &format!("{video}{NEWER}"))).as_deref(), Some("com.example.notes"));
    }

    #[test]
    fn apps_on_other_displays_are_not_meant() {
        let elsewhere = "RootTask id=400 displayId=3\nmWindowingMode=fullscreen\nmActivityType=standard\n  taskId=400: com.example.maps/.MapActivity\n";
        assert_eq!(package(&said("AWAY", false, &format!("{elsewhere}{NEWER}"))).as_deref(), Some("com.example.notes"));
        assert_eq!(app_in_front(&said("AWAY", false, elsewhere)), Err(Obstacle::NothingOpen));
    }

    #[test]
    fn what_hides_itself_and_conduit_stay_there() {
        assert_eq!(app_in_front(&said("HIDDEN", false, NEWER)), Err(Obstacle::HidesItself));
        let own = NEWER.replace("com.example.notes", COMPANION);
        assert_eq!(app_in_front(&said("AWAY", false, &own)), Err(Obstacle::Conduit));
    }

    #[test]
    fn an_answer_that_is_none_moves_nothing() {
        let turned = format!("AWAY\n{LIST_MARK}\n{NEWER}\n{LOCK_MARK}");
        for broken in ["", "AWAY\n", NEWER, &said("AWAY", false, ""), &turned] {
            assert_eq!(app_in_front(broken), Err(Obstacle::Unreadable));
        }
        let odd = NEWER.replace("com.example.notes/com.example.notes.EditActivity", "a;reboot/.X");
        assert_eq!(app_in_front(&said("AWAY", false, &odd)), Err(Obstacle::Unreadable));
    }

    #[test]
    fn where_it_arrived_is_read_from_the_phone() {
        let there = NEWER.replacen("displayId=0", "displayId=4", 1);
        assert_eq!(arrival(199, 4, &there), Some(Arrival::Here));
        assert_eq!(arrival(199, 4, NEWER), Some(Arrival::Stayed));
        assert_eq!(arrival(200, 4, NEWER), Some(Arrival::Ended));
        assert_eq!(arrival(199, 4, ""), None, "no answer is no news");
    }

    #[test]
    fn every_answer_has_words() {
        assert!(Obstacle::ALL.iter().all(|o| !o.title().is_empty() && !o.detail().is_empty()));
        assert_eq!(Arrival::Here.title("Notes"), "Notes is on this computer now");
        assert_eq!(Arrival::Stayed.title("Notes"), "Notes stays on the phone");
    }
}
