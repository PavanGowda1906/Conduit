//! Reads and drives the tasks on the PC Mode virtual display (port of PhoneTaskClient.swift).
//!
//! Every call is a vetted `conduit_scrcpy::shell` builder sent through `conduit_scrcpy::phone`
//! with `-s <serial>`; nothing here builds a shell string. The futures are `Send` and run on the
//! hub's tokio runtime. Task listings stay in memory: only counts and statuses reach errors.

use conduit_adb::{Adb, Serial};
use conduit_scrcpy::error::PhoneError;
use conduit_scrcpy::phone::{self, RefusalCheck};
use conduit_scrcpy::phone_tiler::BatchResult;
use conduit_scrcpy::shell::{self, NavigationKey, RaiseTarget};
use conduit_scrcpy::tasks::{
    parse_launcher_component, pc_mode_tasks, snapshot, DisplayWindowingMode, PhoneTask, PixelRect,
    TaskActivityType, TaskWindowingMode,
};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the display of a new session can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopSetup {
    /// The display opens apps as windows. `false`: no per-display windowing mode (before Android 13), so
    /// each app is asked to be a window when it starts; the task list says whether it became one.
    pub freeform: bool,
    /// The desktop is a plain picture in the given colours.
    pub styled: bool,
}

/// Shell calls against one phone. Cheap to clone; clones share the launcher cache.
#[derive(Clone)]
pub struct TaskClient {
    adb: Adb,
    serial: Serial,
    launchers: Arc<Mutex<HashMap<String, String>>>,
    /// Before Android 13 no app may open another one on scrcpy's display, so the trampoline can't: the
    /// phone drops its start without a word (seen on Android 11).
    by_shell: Arc<AtomicBool>,
}

impl TaskClient {
    pub fn new(adb: Adb, serial: Serial) -> TaskClient {
        TaskClient { adb, serial, launchers: Arc::default(), by_shell: Arc::default() }
    }

    async fn run(&self, cmd: &shell::ShellCommand, timeout: Duration) -> Result<String, PhoneError> {
        phone::run(&self.adb, &self.serial, cmd, timeout, RefusalCheck::On).await
    }

    /// Stack list plus windowing modes in one round trip. A half answer is an error (R-30), never
    /// "no windows".
    pub async fn snapshot(&self) -> Result<Vec<PhoneTask>, PhoneError> {
        let out = phone::run(&self.adb, &self.serial, &shell::task_snapshot(), Duration::from_secs(4), RefusalCheck::Off)
            .await?;
        snapshot::parse_checked(&out).map_err(|e| PhoneError::Failed(format!("Task snapshot: {e}")))
    }

    /// Display setup right after scrcpy reports it: locked-orientation apps letterbox, the display
    /// defaults to freeform, and Conduit's desktop starts as its home, in `colors` if it can.
    pub async fn prepare_desktop(&self, display: u32, colors: Option<[u32; 5]>) -> Result<DesktopSetup, PhoneError> {
        match self.run(&shell::ignore_orientation_requests(display)?, phone::DEFAULT_TIMEOUT).await {
            Ok(_) => {}
            // Older than Android 12: such an app turns the display, and the desktop still works.
            Err(PhoneError::Refused(line)) if line.starts_with("Unknown command") => {}
            Err(e) => return Err(e),
        }
        let freeform = match self
            .run(&shell::set_display_windowing_mode(display, DisplayWindowingMode::Freeform)?, phone::DEFAULT_TIMEOUT)
            .await
        {
            Ok(_) => true,
            Err(PhoneError::Refused(line)) if line.starts_with("Unknown command") => false,
            Err(e) => return Err(e),
        };
        self.by_shell.store(!freeform, Ordering::Relaxed);
        // A desktop in other colours is no reason to do without one.
        let styled = self.style_desktop(display, colors).await.unwrap_or(false);
        self.run(&shell::start_desktop(display)?, phone::DEFAULT_TIMEOUT).await?;
        Ok(DesktopSetup { freeform, styled })
    }

    /// Tells the desktop to draw only its picture, in these colours, or its own one with the clock. `Ok(false)`: the app on the phone is
    /// older and draws its first picture, with a clock.
    pub async fn style_desktop(&self, display: u32, colors: Option<[u32; 5]>) -> Result<bool, PhoneError> {
        let find = shell::find_desktop_style();
        let found = phone::run(&self.adb, &self.serial, &find, phone::DEFAULT_TIMEOUT, RefusalCheck::Off).await?;
        if !found.lines().any(|l| l.trim() == shell::DESKTOP_STYLE_FOUND) {
            return Ok(false);
        }
        self.run(&shell::style_desktop(display, colors)?, phone::DEFAULT_TIMEOUT).await.map(|_| true)
    }

    /// Closes Conduit desktop tasks on `display` (every display when `None`).
    pub async fn remove_desktops(&self, display: Option<u32>) -> Result<(), PhoneError> {
        let mut roots: Vec<u32> = self
            .snapshot()
            .await?
            .into_iter()
            .filter(|t| t.component == pc_mode_tasks::DESKTOP_COMPONENT && display.is_none_or(|d| t.display_id == d))
            .map(|t| t.root_task_id)
            .collect();
        roots.sort_unstable();
        roots.dedup();
        for root in roots {
            self.run(&shell::close(root)?, phone::DEFAULT_TIMEOUT).await?;
        }
        Ok(())
    }

    /// Show desktop: strays closed, the desktop started as home. The repair of a vanished desktop
    /// also puts the windows that were visible back above it (`keep_windows`), in their order.
    pub async fn restore_desktop(&self, display: u32, keep_windows: bool, frames: &Frames) -> Result<(), PhoneError> {
        let all = self.snapshot().await?;
        let mut strays: Vec<u32> = all
            .iter()
            .filter(|t| {
                t.component == pc_mode_tasks::DESKTOP_COMPONENT
                    && t.display_id == display
                    && t.root_activity_type.is_some_and(|a| a != TaskActivityType::Home)
            })
            .map(|t| t.root_task_id)
            .collect();
        strays.sort_unstable();
        strays.dedup();
        for root in strays {
            self.run(&shell::close(root)?, phone::DEFAULT_TIMEOUT).await?;
        }
        let raising = if keep_windows { visible_windows(&all, display, None) } else { Vec::new() };
        self.desktop_to_front(display, &raising, frames).await
    }

    /// Minimize: the desktop comes to the front, then the other visible windows come back above
    /// it. Read from the phone right before, so nothing returns to where it was a second ago.
    pub async fn minimize(&self, task_id: u32, display: u32, frames: &Frames) -> Result<(), PhoneError> {
        let all = self.snapshot().await?;
        self.desktop_to_front(display, &visible_windows(&all, display, Some(task_id)), frames).await
    }

    async fn desktop_to_front(&self, display: u32, raising: &[PhoneTask], frames: &Frames) -> Result<(), PhoneError> {
        let mut targets = Vec::new();
        for w in raising.iter().take(shell::MAX_RAISE).rev() {
            targets.push(self.raise_target(w, frames).await?);
        }
        self.run(&shell::desktop_to_front(display, &targets)?, Duration::from_secs(8)).await.map(|_| ())
    }

    /// Brings one window to the front with its launcher intent (so Android reuses the task) and
    /// re-sends its bounds, because OriginOS shifts a window it brings forward. The bounds are
    /// read right before (the user may have moved it since the last poll); a window on top
    /// already is left alone.
    pub async fn focus(&self, window: &PhoneTask, display: u32, frames: &Frames) -> Result<(), PhoneError> {
        let (all, _) = tokio::join!(self.snapshot(), self.warm(window.package()));
        let mut window = window.clone();
        if let Ok(all) = all {
            if pc_mode_tasks::is_on_top(&all, display, window.task_id) {
                return Ok(());
            }
            match all.into_iter().find(|t| t.task_id == window.task_id) {
                Some(now) => window = now,
                None => return Err(PhoneError::Failed("The window is closed".into())),
            }
        }
        let target = self.raise_target(&window, frames).await?;
        self.run(&shell::raise(&target, display)?, phone::DEFAULT_TIMEOUT).await.map(|_| ())
    }

    /// Looks up the launcher of `package` ahead of the first focus, which then saves a round trip.
    pub async fn warm(&self, package: &str) {
        if conduit_scrcpy::names::is_valid_package(package) {
            let _ = self.launcher(package).await;
        }
    }

    pub async fn close(&self, root_task_id: u32) -> Result<(), PhoneError> {
        self.run(&shell::close(root_task_id)?, phone::DEFAULT_TIMEOUT).await.map(|_| ())
    }

    pub async fn key(&self, key: NavigationKey, display: u32) -> Result<(), PhoneError> {
        self.run(&shell::key(key, display)?, Duration::from_secs(3)).await.map(|_| ())
    }

    /// Opens `package` as a freeform window at `bounds` or cascaded: through Conduit's trampoline, or by
    /// the shell itself on a phone that refuses the trampoline.
    pub async fn launch(&self, package: &str, display: u32, bounds: Option<PixelRect>) -> Result<(), PhoneError> {
        if self.by_shell.load(Ordering::Relaxed) {
            return self.launch_by_shell(package, display, bounds).await;
        }
        self.run(&shell::launch_with_bounds(package, display, bounds.as_ref())?, phone::DEFAULT_TIMEOUT)
            .await
            .map(|_| ())
    }

    async fn launch_by_shell(&self, package: &str, display: u32, bounds: Option<PixelRect>) -> Result<(), PhoneError> {
        let Some(component) = self.launcher(package).await? else {
            return Err(PhoneError::Failed("The app has no window to open".into()));
        };
        self.run(&shell::launch_window(&component, display)?, phone::DEFAULT_TIMEOUT).await?;
        for wait in [0, 150, 400, 900] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let all = self.snapshot().await?;
            let windows = pc_mode_tasks::windows(&all, display);
            let Some(w) = windows.iter().find(|w| w.package() == package) else { continue };
            // An app that stays full screen has no place to go to.
            let place = bounds.or_else(|| pc_mode_tasks::cascade(&all, display, windows.len() - 1));
            return match place.filter(|b| w.windowing_mode != Some(TaskWindowingMode::Fullscreen) && *b != w.bounds) {
                Some(b) => self.resize(&[(w.task_id, b)]).await,
                None => Ok(()),
            };
        }
        Err(PhoneError::Failed("The phone did not open it on this display".into()))
    }

    /// One batched `task resize`.
    pub async fn resize(&self, entries: &[(u32, PixelRect)]) -> Result<(), PhoneError> {
        if entries.is_empty() {
            return Ok(());
        }
        self.run(&shell::resize(entries)?, phone::DEFAULT_TIMEOUT).await.map(|_| ())
    }

    /// Fallback for a task that ignored `task resize`.
    pub async fn make_resizeable(&self, task_id: u32) -> Result<(), PhoneError> {
        self.run(&shell::make_resizeable(task_id)?, phone::DEFAULT_TIMEOUT).await.map(|_| ())
    }

    async fn raise_target(&self, window: &PhoneTask, frames: &Frames) -> Result<RaiseTarget, PhoneError> {
        let bounds = Some(frames.get(&window.task_id).copied().unwrap_or(window.bounds));
        let package = window.package().to_owned();
        if conduit_scrcpy::names::is_valid_package(&package) {
            if let Some(component) = self.launcher(&package).await? {
                return Ok(RaiseTarget { component, task_id: window.task_id, bounds });
            }
        }
        if !conduit_scrcpy::names::is_valid_component(&window.component) {
            return Err(PhoneError::Failed("This window can't be brought to the front".into()));
        }
        Ok(RaiseTarget { component: window.component.clone(), task_id: window.task_id, bounds })
    }

    /// The launcher activity of `package`, cached; `None` when it has none.
    async fn launcher(&self, package: &str) -> Result<Option<String>, PhoneError> {
        if let Some(c) = self.launchers.lock().unwrap_or_else(|p| p.into_inner()).get(package) {
            return Ok(Some(c.clone()));
        }
        let out = self.run(&shell::resolve_launcher(package)?, phone::DEFAULT_TIMEOUT).await?;
        let Some(component) = parse_launcher_component(&out, package) else { return Ok(None) };
        self.launchers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(package.to_owned(), component.clone());
        Ok(Some(component))
    }
}

/// Frames windows are on their way to (a resize that was sent but not read back yet). A raise
/// must send these instead of the bounds it reads.
pub type Frames = HashMap<u32, PixelRect>;

/// The visible app windows on `display`, top first, without `except`.
fn visible_windows(all: &[PhoneTask], display: u32, except: Option<u32>) -> Vec<PhoneTask> {
    let mut w = pc_mode_tasks::windows(all, display);
    w.retain(|w| w.is_visible && Some(w.task_id) != except);
    w
}

/// Whether apps are windows on a display that can't be told to open them so; `None` without one to look at.
pub fn windows_float(windows: &[PhoneTask]) -> Option<bool> {
    let has = |m| windows.iter().any(|w| w.windowing_mode == Some(m));
    if has(TaskWindowingMode::Freeform) {
        return Some(true);
    }
    has(TaskWindowingMode::Fullscreen).then_some(false)
}

/// The packages in `now` that `before` had no window of.
pub fn new_packages(before: &[PhoneTask], now: &[PhoneTask]) -> Vec<String> {
    let known: BTreeSet<&str> = before.iter().map(PhoneTask::package).collect();
    let new: BTreeSet<&str> = now.iter().map(PhoneTask::package).filter(|p| !known.contains(p)).collect();
    new.into_iter().map(str::to_owned).collect()
}

/// How a resize batch went, for the tiler.
pub fn batch_result(r: Option<&Result<(), PhoneError>>) -> BatchResult {
    match r {
        Some(Ok(())) => BatchResult::Done,
        Some(Err(PhoneError::Refused(_) | PhoneError::Status(_))) => BatchResult::Refused,
        Some(Err(_)) | None => BatchResult::NotSent,
    }
}

/// Short user-facing text for a phone error (statuses and refusal lines only, never content).
pub fn error_text(e: &PhoneError) -> String {
    match e {
        PhoneError::Adb(conduit_adb::AdbError::Timeout) => "the phone did not answer in time".into(),
        PhoneError::Adb(conduit_adb::AdbError::NotFound) => "adb was not found".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: u32 = 7;

    /// An adb with one phone that answers from files and logs what it is asked.
    struct Phone {
        dir: std::path::PathBuf,
        client: TaskClient,
    }

    impl Phone {
        fn new(name: &str) -> Phone {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("conduit-tasks-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("dir");
            let script = dir.join("adb");
            let d = dir.display();
            let body = format!(
                r#"#!/bin/sh
[ "$1" = probe ] && exit 0
[ "$1 $2 $3" = "-s PHONE1 shell" ] || exit 9
case "$4" in
"cmd activity stack list"*) echo snapshot >> {d}/log; cat {d}/tasks; echo @@CONDUIT-TASK-MODES@@ ;;
*resolve-activity*) echo resolve >> {d}/log; echo "com.example.app${{4##*app}}/.Main" ;;
*set-display-windowing-mode*) if [ -f {d}/old ]; then echo "Unknown command: set-display-windowing-mode"; fi ;;
*start-activity*) echo "$4" >> {d}/log; if [ -f {d}/next ]; then mv {d}/next {d}/tasks; fi ;;
*) echo "$4" >> {d}/log ;;
esac
"#
            );
            std::fs::write(&script, body).expect("script");
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
            // Another test may fork while the script is still open for writing (ETXTBSY).
            for _ in 0..200 {
                match std::process::Command::new(&script).arg("probe").status() {
                    Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(Duration::from_millis(5)),
                    _ => break,
                }
            }
            let adb = Adb::new(conduit_adb::AdbPath::from_path(&script).expect("adb"));
            Phone { dir, client: TaskClient::new(adb, Serial::parse("PHONE1").expect("serial")) }
        }

        /// Windows top first: id, bounds, visible.
        fn show(&self, windows: &[(u32, &str, bool)]) {
            std::fs::write(self.dir.join("tasks"), Phone::list(windows)).expect("tasks");
        }

        /// What the phone shows once something was started; the desktop is below.
        fn after_start(&self, windows: &[(u32, &str, bool)]) {
            let desktop = format!(
                "RootTask id=99 bounds=[0,0][1280,768] displayId={D} userId=0\n  taskId=99: {} bounds=[0,0][1280,768] userId=0 visible=true\n",
                pc_mode_tasks::DESKTOP_COMPONENT
            );
            std::fs::write(self.dir.join("next"), Phone::list(windows) + &desktop).expect("next");
        }

        fn list(windows: &[(u32, &str, bool)]) -> String {
            let mut out = String::new();
            for (id, bounds, visible) in windows {
                out += &format!(
                    "RootTask id={id} bounds={bounds} displayId={D} userId=0\n  taskId={id}: com.example.app{id}/com.example.app{id}.Main bounds={bounds} userId=0 visible={visible}\n"
                );
            }
            out
        }

        fn log(&self) -> Vec<String> {
            let text = std::fs::read_to_string(self.dir.join("log")).unwrap_or_default();
            let _ = std::fs::remove_file(self.dir.join("log"));
            text.lines().map(str::to_owned).collect()
        }

        async fn window(&self, id: u32) -> PhoneTask {
            let all = self.client.snapshot().await.expect("snapshot");
            all.into_iter().find(|t| t.task_id == id).expect("window")
        }
    }

    impl Drop for Phone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn focus_uses_the_bounds_of_now_and_leaves_the_top_window_alone() {
        let p = Phone::new("focus");
        p.show(&[(1, "[0,0][500,500]", true), (2, "[100,100][700,700]", true)]);
        let (top, below) = (p.window(1).await, p.window(2).await);
        p.log();
        p.client.focus(&top, D, &Frames::new()).await.expect("focus");
        assert!(p.log().iter().all(|l| l == "snapshot" || l == "resolve"), "nothing is raised");

        // The user dragged it after the poll the taskbar shows.
        p.show(&[(1, "[0,0][500,500]", true), (2, "[300,200][900,800]", true)]);
        p.client.focus(&below, D, &Frames::new()).await.expect("focus");
        let log = p.log();
        let raise = log.last().expect("raise");
        assert!(raise.contains("task resize 2 300 200 900 800"), "{raise}");

        // A resize on its way wins over what the phone still shows; the launcher is known by now.
        let frames = Frames::from([(2, PixelRect::new(0, 0, 640, 640).expect("rect"))]);
        p.client.focus(&below, D, &frames).await.expect("focus");
        let log = p.log();
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[1].contains("task resize 2 0 0 640 640"));

        p.show(&[(1, "[0,0][500,500]", true)]);
        assert!(p.client.focus(&below, D, &Frames::new()).await.is_err(), "closed meanwhile");
    }

    #[tokio::test]
    async fn an_old_phone_opens_apps_by_shell_and_puts_the_window_in_its_place() {
        let p = Phone::new("old");
        p.show(&[]);
        std::fs::write(p.dir.join("old"), "").expect("old");
        assert!(!p.client.prepare_desktop(D, None).await.expect("desktop").freeform);
        p.log();

        p.after_start(&[(1, "[0,0][1280,768]", true)]);
        p.client.launch("com.example.app1", D, None).await.expect("open");
        let log = p.log();
        let start = log.iter().find(|l| l.contains("start-activity")).expect("start");
        assert!(start.contains("com.example.app1/.Main --windowingMode 5"), "{start}");
        assert!(!log.iter().any(|l| l.contains("DesktopLaunchActivity")), "{log:?}");
        assert!(log.last().expect("place").contains("task resize 1 154 46 794 599"), "{log:?}");

        // The place of the layout wins, and a window that is there already is left alone.
        p.after_start(&[(2, "[0,0][1280,768]", true), (1, "[154,46][794,599]", true)]);
        let half = PixelRect::new(0, 0, 640, 768);
        p.client.launch("com.example.app2", D, half).await.expect("open");
        assert!(p.log().last().expect("place").contains("task resize 2 0 0 640 768"));
        p.after_start(&[(3, "[0,0][640,768]", true)]);
        p.client.launch("com.example.app3", D, half).await.expect("open");
        assert_eq!(p.log().last().map(String::as_str), Some("snapshot"));

        // The phone said yes and opened nothing here.
        p.after_start(&[]);
        assert!(p.client.launch("com.example.app4", D, None).await.is_err());

        // A phone that opens windows by itself keeps the way through its own app.
        std::fs::remove_file(p.dir.join("old")).expect("new");
        assert!(p.client.prepare_desktop(D, None).await.expect("desktop").freeform);
        p.client.launch("com.example.app1", D, None).await.expect("open");
        assert!(p.log().last().expect("start").contains("DesktopLaunchActivity"));
    }

    #[tokio::test]
    async fn minimize_brings_the_others_back_where_they_are() {
        let p = Phone::new("minimize");
        p.show(&[(1, "[0,0][500,500]", true), (2, "[10,10][600,600]", true), (3, "[5,5][90,90]", false)]);
        p.client.minimize(1, D, &Frames::new()).await.expect("minimize");
        let log = p.log();
        let cmd = log.last().expect("command");
        assert!(cmd.contains("task resize 2 10 10 600 600"), "{cmd}");
        assert!(!cmd.contains("resize 1 ") && !cmd.contains("resize 3 "), "{cmd}");
        p.client.restore_desktop(D, false, &Frames::new()).await.expect("desktop");
        assert!(!p.log().last().expect("command").contains("resize"));
    }

    #[tokio::test]
    async fn one_window_proves_that_windows_float() {
        let p = Phone::new("float");
        p.show(&[(1, "[0,0][1280,768]", true), (2, "[0,0][1280,768]", true)]);
        let mut w = [p.window(1).await, p.window(2).await];
        assert_eq!(windows_float(&w), None, "the modes were not read");
        w[0].windowing_mode = Some(TaskWindowingMode::Fullscreen);
        assert_eq!(windows_float(&w), Some(false));
        w[1].windowing_mode = Some(TaskWindowingMode::Freeform);
        assert_eq!(windows_float(&w), Some(true));
        assert_eq!(windows_float(&[]), None);
    }

    #[test]
    fn batch_results_and_new_packages() {
        assert_eq!(batch_result(Some(&Ok(()))), BatchResult::Done);
        assert_eq!(batch_result(Some(&Err(PhoneError::Refused("x".into())))), BatchResult::Refused);
        assert_eq!(batch_result(Some(&Err(PhoneError::Adb(conduit_adb::AdbError::Timeout)))), BatchResult::NotSent);
        assert_eq!(batch_result(None), BatchResult::NotSent);
    }
}
