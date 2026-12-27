//! Whole PC Mode sessions against fakes: the engine's fake phone for the display, and an adb that keeps
//! the phone's settings in files. Never a real phone.
//!
//! The tests with [`Desk`] need no display. `pc_whole` runs the real window, the real decoder and
//! [`PcMode`] on the private Broadway display of `design-shots.sh`.

use super::controller::EmbeddedDisplay;
use super::model::{Asked, ShellAction, ShellModel, SystemToggle};
use crate::embed::testing::{host, run, until, TestHost};
use crate::embed::{Session, State};
use conduit_adb::{Adb, AdbPath, Serial};
use conduit_mirror::testing::{Behaviour, Clip, FakeConfig, FakePhone};
use conduit_scrcpy::guard::FreeformSettingsGuard;
use conduit_scrcpy::pcmode::{DesktopDisplayPlan, PcModeEvent, PcModePhase, SettingsRestoreOutcome};
use conduit_scrcpy::pcmode_session::{self, DisplayStart, LocalFuture, SessionHandle, SessionHost};
use conduit_scrcpy::{output::VirtualDisplayInfo, DesktopOptions};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FREEFORM: &str = "enable_freeform_support";
const FORCED: &str = "force_desktop_mode_on_external_displays";

/// The phone's settings behind an adb of their own. What it does not know goes to `next`, the adb of the
/// engine's fake phone.
pub struct Settings {
    dir: PathBuf,
    pub adb: Adb,
}

impl Settings {
    pub fn new(next: Option<&Path>) -> Settings {
        use std::os::unix::fs::PermissionsExt;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("conduit-pc-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        let script = dir.join("adb");
        let d = dir.display();
        let next = next.map_or_else(|| "exit 0".to_owned(), |p| format!("exec '{}' \"$@\"", p.display()));
        let text = format!(
            r#"#!/bin/sh
[ "$1" = probe ] && exit 0
if [ "$1" = -s ]; then
  [ "$2" = FAKE0001 ] || exit 9
  [ -e '{d}/unplugged' ] && {{ echo "error: device 'FAKE0001' not found" >&2; exit 1; }}
fi
if [ "$3" = shell ]; then
  # The display's own server keeps running.
  case "$4" in CLASSPATH=*) ;; *) [ -e '{d}/silent' ] && exec sleep 30 ;; esac
  case "$4" in
    "getprop ro.serialno"*) echo HW1; exit ;;
    "settings get global "*) cat "{d}/${{4##* }}" 2>/dev/null || echo null; exit ;;
    "settings put global "*) set -- $4; echo "$5" > "{d}/$4"; exit ;;
    "settings delete global "*) rm -f "{d}/${{4##* }}"; exit ;;
    CLASSPATH=*|rm*|pm*|pkill*) ;;
    *"stack list"*) echo "$4" >> '{d}/shell'; cat '{d}/windows' 2>/dev/null; exit ;;
    *) echo "$4" >> '{d}/shell'; exit ;;
  esac
fi
{next}
"#
        );
        std::fs::write(&script, text).expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("mode");
        // Another test may fork while the script is still open for writing.
        while matches!(std::process::Command::new(&script).arg("probe").status(), Err(e) if e.raw_os_error() == Some(26)) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let s = Settings { adb: Adb::new(AdbPath::from_path(&script).expect("adb")), dir };
        s.set(FREEFORM, "0");
        s
    }

    fn set(&self, key: &str, value: &str) {
        std::fs::write(self.dir.join(key), value).expect("a setting");
    }

    fn get(&self, key: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(key)).ok().map(|v| v.trim().to_owned())
    }

    pub fn unplug(&self, gone: bool) {
        if gone {
            self.set("unplugged", "");
        } else {
            let _ = std::fs::remove_file(self.dir.join("unplugged"));
        }
    }

    /// The phone takes commands and never answers.
    pub fn silent(&self, on: bool) {
        if on {
            self.set("silent", "");
        } else {
            let _ = std::fs::remove_file(self.dir.join("silent"));
        }
    }

    pub fn is_prepared(&self) -> bool {
        self.get(FREEFORM).as_deref() == Some("1") && self.get(FORCED).as_deref() == Some("0")
    }

    pub fn is_untouched(&self) -> bool {
        self.get(FREEFORM).as_deref() == Some("0") && self.get(FORCED).is_none()
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The parts of `PcMode` a session needs.
struct Desk {
    rt: tokio::runtime::Handle,
    phone: Rc<TestHost>,
    settings: Settings,
    guard: Arc<FreeformSettingsGuard>,
    phase: Cell<PcModePhase>,
    log: RefCell<Vec<String>>,
    messages: RefCell<Vec<String>>,
}

impl SessionHost for Desk {
    fn phase(&self, event: PcModeEvent) {
        self.phase.set(self.phase.get().handling(event));
    }
    fn message(&self, text: String) {
        self.messages.borrow_mut().push(text);
    }
    fn prepare(&self) -> LocalFuture<'_, Result<(), String>> {
        Box::pin(async {
            let guard = Arc::clone(&self.guard);
            let done = self.rt.spawn(async move { guard.prepare(&serial()).await }).await;
            done.expect("prepare").map_err(|e| e.to_string())
        })
    }
    fn running(&self, d: VirtualDisplayInfo) {
        self.log.borrow_mut().push(format!("running {}x{}", d.width, d.height));
    }
    fn resized(&self, d: VirtualDisplayInfo) {
        self.log.borrow_mut().push(format!("resized {}x{}", d.width, d.height));
    }
    fn leaving(&self) -> LocalFuture<'_, ()> {
        Box::pin(async {})
    }
    fn close_desktop(&self, _: u32) -> LocalFuture<'_, ()> {
        let up = self.phone.phones.borrow()[0].leftovers().contains(&"server");
        self.log.borrow_mut().push(format!("close desktop, display up: {up}"));
        Box::pin(async {})
    }
    fn restore(&self) -> LocalFuture<'_, SettingsRestoreOutcome> {
        // Nothing of the engine is left on the phone when its settings go back.
        let left = self.phone.phones.borrow()[0].leftovers();
        self.log.borrow_mut().push(format!("restore, left over: {left:?}"));
        let guard = Arc::clone(&self.guard);
        let done = self.rt.spawn(async move { guard.restore(&serial()).await });
        Box::pin(async { done.await.expect("restore") })
    }
    fn sweep_phone(&self) -> LocalFuture<'_, ()> {
        Box::pin(async {})
    }
    fn sleep(&self, time: Duration) -> LocalFuture<'_, ()> {
        Box::pin(glib::timeout_future(time))
    }
}

fn serial() -> Serial {
    Serial::parse("FAKE0001").expect("serial")
}

/// A phone whose new display is as large as [`PLAN`].
fn desktop() -> FakeConfig {
    FakeConfig { clips: vec![Clip::synthetic(1280, 720)], ..FakeConfig::default() }
}

const PLAN: DesktopDisplayPlan = DesktopDisplayPlan {
    width: 1280,
    height: 720,
    dpi: 160,
    is_pixel_exact: true,
    window_x: 0,
    window_y: 0,
    window_width: 1280,
    window_height: 720,
    borderless: true,
    taskbar_frame: conduit_scrcpy::pcmode::LogicalRect { x: 0.0, y: 720.0, width: 1280.0, height: 48.0 },
};

/// A running `pcmode_session::run` over the real engine session.
struct Pc {
    desk: Rc<Desk>,
    session: Rc<Session>,
    handle: SessionHandle,
    task: glib::JoinHandle<SettingsRestoreOutcome>,
}

impl Pc {
    async fn begin(rt: &tokio::runtime::Handle, config: FakeConfig) -> Pc {
        let phone = host(rt, vec![config]).await;
        let settings = Settings::new(None);
        let guard = Arc::new(FreeformSettingsGuard::new(settings.adb.clone(), settings.dir.join("journal.json")));
        let desk = Rc::new(Desk {
            rt: rt.clone(),
            phone,
            settings,
            guard,
            phase: Cell::new(PcModePhase::Idle),
            log: RefCell::default(),
            messages: RefCell::default(),
        });
        let session = Session::with_host(desk.phone.clone());
        let engine = EmbeddedDisplay::new(&session, true);
        let (handle, inbox) = pcmode_session::channel();
        let options = DesktopOptions { width: 1280, height: 720, dpi: 160, ..DesktopOptions::default() };
        let start = DisplayStart { serial: serial(), plan: PLAN, options };
        let d = Rc::clone(&desk);
        let task = glib::spawn_future_local(async move { pcmode_session::run(&*d, &*engine, start, inbox).await });
        Pc { desk, session, handle, task }
    }

    async fn running(&self) {
        until("running", || matches!(self.desk.phase.get(), PcModePhase::Running(_))).await;
        assert!(self.desk.settings.is_prepared());
        until("a picture", || self.session.state() == State::Live).await;
    }

    fn with_phone<R>(&self, f: impl FnOnce(&FakePhone) -> R) -> R {
        f(&self.desk.phone.phones.borrow()[0])
    }

    /// Waits for the end: the phone is as it was before, and nothing of the engine is left on it.
    async fn ends_clean(self) -> (Vec<String>, Vec<String>) {
        assert!(self.task.await.expect("no panic").is_clean());
        assert_eq!(self.desk.phase.get(), PcModePhase::Idle);
        assert!(self.desk.settings.is_untouched() && !self.desk.guard.has_pending_restore());
        assert!(self.handle.is_over());
        let log = self.desk.log.take();
        assert!(log.contains(&"restore, left over: []".to_owned()), "{log:?}");
        (log, self.desk.messages.take())
    }
}

#[test]
fn the_user_ends_it() {
    run(|rt| async move {
        let pc = Pc::begin(&rt, desktop()).await;
        pc.running().await;
        pc.handle.stop(None);
        let (log, messages) = pc.ends_clean().await;
        // The desktop closes while its display is still there.
        assert!(log.contains(&"close desktop, display up: true".to_owned()), "{log:?}");
        assert!(messages.is_empty());
    });
}

#[test]
fn the_display_follows_the_window() {
    run(|rt| async move {
        let pc = Pc::begin(&rt, desktop()).await;
        pc.running().await;
        // What the shell's Resized action does.
        pc.session.resize_display(1500, 902);
        until("resized", || {
            matches!(pc.desk.phase.get(), PcModePhase::Running(d) if (d.width, d.height) == (1500, 902))
        })
        .await;
        assert_eq!(pc.desk.log.borrow().last().map(String::as_str), Some("resized 1500x902"));
        pc.handle.stop(None);
        pc.ends_clean().await;
    });
}

#[test]
fn the_engine_crashes() {
    run(|rt| async move {
        // Started again a few times by the engine, then given up.
        let pc = Pc::begin(&rt, desktop()).await;
        pc.running().await;
        pc.desk.phone.routes.borrow_mut().clear();
        pc.with_phone(|p| p.crash(1));
        until("trying again", || matches!(pc.session.state(), State::Reconnecting(_))).await;
        assert!(pc.desk.settings.is_prepared(), "nothing is put back while it may go on");
        let (_, messages) = pc.ends_clean().await;
        assert_eq!(messages.len(), 1, "{messages:?}");
    });
}

#[test]
fn the_connection_comes_back() {
    run(|rt| async move {
        let pc = Pc::begin(&rt, desktop()).await;
        pc.running().await;
        pc.with_phone(FakePhone::unplug);
        until("trying again", || matches!(pc.session.state(), State::Reconnecting(_))).await;
        pc.running().await;
        assert_eq!(pc.desk.log.borrow().len(), 2, "the new display was prepared as well");
        pc.handle.stop(None);
        let (_, messages) = pc.ends_clean().await;
        assert!(messages.is_empty());
    });
}

#[test]
fn unplugged_for_good_the_journal_waits() {
    run(|rt| async move {
        let pc = Pc::begin(&rt, desktop()).await;
        pc.running().await;
        pc.desk.phone.routes.borrow_mut().clear();
        pc.desk.settings.unplug(true);
        pc.with_phone(FakePhone::unplug);
        let Pc { desk, task, .. } = pc;
        assert_eq!(task.await.expect("no panic"), SettingsRestoreOutcome::Unreachable);
        assert!(desk.settings.is_prepared() && desk.guard.has_pending_restore());
        desk.settings.unplug(false);
        let guard = Arc::clone(&desk.guard);
        let again = rt.spawn(async move { guard.recover(&serial()).await }).await.expect("recover");
        assert_eq!(again, Some(SettingsRestoreOutcome::Clean));
        assert!(desk.settings.is_untouched());
    });
}

#[test]
fn the_display_cannot_start() {
    run(|rt| async move {
        let behaviour = Behaviour::ExitsAtStart { status: 1, stderr: "[server] ERROR: no".into() };
        let pc = Pc::begin(&rt, FakeConfig { behaviour, ..desktop() }).await;
        let (_, messages) = pc.ends_clean().await;
        assert_eq!(messages.len(), 1, "{messages:?}");
    });
}

#[test]
fn an_unknown_scrcpy_leaves_the_phone_alone() {
    run(|rt| async move {
        let pc = Pc::begin(&rt, FakeConfig { scrcpy_version: "9.9".into(), ..desktop() }).await;
        let session = Rc::clone(&pc.session);
        let (_, messages) = pc.ends_clean().await;
        // `PcMode` starts again with a scrcpy window for exactly this end.
        assert!(matches!(session.state(), State::Ended(e) if e.use_scrcpy_window()), "{messages:?}");
    });
}

#[test]
fn another_phone_becomes_the_active_one() {
    run(|rt| async move {
        // PC Mode is told to stop, and closes its desktop while the display still waits for it.
        let pc = Pc::begin(&rt, desktop()).await;
        crate::embed::register(&pc.session);
        pc.running().await;
        let left = crate::embed::leave_phone().expect("something runs");
        pc.handle.stop(Some("Conduit switched to another phone.".into()));
        crate::embed::phone_changed();
        let (log, messages) = pc.ends_clean().await;
        assert!(log.contains(&"close desktop, display up: true".to_owned()), "{log:?}");
        assert_eq!(messages, ["Conduit switched to another phone."]);
        left.await;

        // Nobody tells it: the end of the display does.
        let pc = Pc::begin(&rt, desktop()).await;
        crate::embed::register(&pc.session);
        pc.running().await;
        let left = crate::embed::leave_phone().expect("something runs");
        crate::embed::phone_changed();
        pc.ends_clean().await;
        left.await;
    });
}

/// What the phone would list: two windows on display 7, and two minimized ones.
fn windows() -> String {
    let list = [
        (11, "sample.browser", "[300,90][930,740]", "true"),
        (13, "sample.chat", "[980,140][1480,640]", "true"),
        (12, "sample.notes", "[900,60][1480,360]", "false"),
        (14, "sample.music", "[200,200][800,600]", "false"),
    ];
    let mut roots = String::new();
    let mut modes = String::from("Display #7 (activities from top to bottom):\n");
    let home = (10, "com.conduit.companion", "[0,0][1536,816]", "true");
    for (i, (id, package, bounds, visible)) in list.into_iter().chain([home]).enumerate() {
        let kind = if i == list.len() { "home" } else { "standard" };
        let mode = if i == list.len() { "fullscreen" } else { "freeform" };
        roots += &format!("RootTask id={id} bounds={bounds} displayId=7 userId=0\n");
        let class = if i == list.len() { "com.conduit.companion.DesktopActivity" } else { ".Main" };
        roots += &format!("  taskId={id}: {package}/{class} bounds={bounds} userId=0 visible={visible}\n");
        modes += &format!("  * Task{{a{i} #{id} type={kind} A=1000:{package} U=0 visible={visible} mode={mode} translucent=false sz=1}}\n");
    }
    format!("{roots}{}\n{modes}", conduit_scrcpy::tasks::snapshot::MARKER)
}

/// The live picture's widget below `w`.
fn display(w: &gtk::Widget) -> Option<super::display::DisplayArea> {
    use gtk::prelude::*;
    if let Some(d) = w.downcast_ref::<super::display::DisplayArea>() {
        return Some(d.clone());
    }
    std::iter::successors(w.first_child(), |c| c.next_sibling()).find_map(|c| display(&c))
}

/// PC Mode as the user has it, but for the phone: window, shell, decoder, session, settings. Pictures go
/// to `$CONDUIT_SNAPSHOT_DIR`; `$CONDUIT_PC_CLIP` is the phone's screen (1536 x 816, H.264).
#[test]
#[ignore = "needs the private Broadway display of design-shots.sh and a clip"]
fn pc_whole() {
    use crate::state::{AppState, Changes};
    use crate::ui::Ctx;
    use conduit_ffi::{UsbPhonePresence, UsbPhoneState};
    use conduit_scrcpy::pcmode::{DesktopWindowStyle, PcModeSettings};
    use gtk::prelude::*;

    assert_eq!(std::env::var("GDK_BACKEND").as_deref(), Ok("broadway"), "never on the user's desktop");
    let dir = crate::design::snapshot::dir().expect("CONDUIT_SNAPSHOT_DIR");
    std::fs::create_dir_all(&dir).expect("folder");
    let app = super::shots::setup();
    let hub = crate::client::ClientHub::new().expect("hub");
    let clip = std::env::var_os("CONDUIT_PC_CLIP").expect("CONDUIT_PC_CLIP");
    let clip = Clip::file(clip, conduit_mirror::VideoCodec::H264, 1536, 816).expect("clip");
    let start = |config: FakeConfig| hub.runtime().block_on(FakePhone::start(config)).expect("fake phone");
    let phone = start(FakeConfig { clips: vec![clip], audio: false, ..FakeConfig::default() });
    let settings = Settings::new(Some(&phone.scrcpy().with_file_name("adb")));
    settings.set("windows", &windows());
    let prefs = Rc::new(RefCell::new(conduit_platform::settings::Settings::default()));
    prefs.borrow_mut().scrcpy_path = Some(phone.scrcpy().display().to_string());
    let toasts = crate::toasts::Toasts::new(&app, Rc::clone(&hub), Rc::clone(&prefs));
    let ctx = Ctx::new(&app, Rc::clone(&hub), AppState::new(), prefs, toasts);
    *ctx.adb.borrow_mut() = Some(settings.adb.clone());
    let plug = |on: bool| {
        settings.unplug(!on);
        let state = if on { UsbPhoneState::Present } else { UsbPhoneState::Absent };
        ctx.state.update(Changes::ALL, move |d| {
            let demo = crate::state::PairedSummary { peer_id: "a".into(), name: "Demo Phone".into(), last_lan_host: None };
            d.paired = Some(Some(demo));
            d.usb = UsbPhonePresence { state, serial: on.then(|| "FAKE0001".to_owned()) };
        });
    };
    plug(true);
    let s = crate::scrcpy_ui::get(&ctx);
    let pc = Rc::clone(&s.pcmode);
    pc.set_settings(PcModeSettings { style: DesktopWindowStyle::Windowed, audio_enabled: false, ..pc.settings() });

    let window = || {
        let list = gtk::Window::list_toplevels();
        list.into_iter().filter_map(|w| w.downcast::<adw::ApplicationWindow>().ok()).find(|w| w.is_mapped())
    };
    let shot = |name: &'static str| {
        let path = dir.join(format!("whole-{name}.png"));
        async move {
            for _ in 0..12 {
                // It may have closed by now.
                if window().is_none_or(|w| super::shots::try_save(w.upcast_ref(), &path)) {
                    return;
                }
                glib::timeout_future(Duration::from_millis(400)).await;
            }
            eprintln!("{name}: empty");
        }
    };
    let look = |when: &str| {
        let shown = window().and_then(|w| display(w.upcast_ref()));
        let p = shown.and_then(|d| d.paintable());
        println!("{when}: {:?} {}", p.as_ref().map(|p| (p.type_(), p.intrinsic_width(), p.current_image().type_())), pc.picture_stats());
    };
    let up = || matches!(pc.phase(), PcModePhase::Running(_)) && pc.windows().len() == 4;
    // The window list only comes once the desktop is up; a picture follows the start screen.
    let begin = || async {
        pc.start();
        assert!(pc.is_starting(), "the click shows at once");
        until("the window", || window().is_some()).await;
        let w = window().expect("window");
        w.set_size_request(1536, 900);
        until("running", up).await;
        glib::timeout_future(Duration::from_millis(4_000)).await;
        until("a drawn picture", || window().is_some_and(|w| w.is_mapped())).await;
    };
    let gone = || async {
        until("put back", || !pc.is_busy() && settings.is_untouched()).await;
    };

    glib::MainContext::default().block_on(async {
        // Start, use, leave.
        begin().await;
        assert!(settings.is_prepared() && pc.fallback().is_none());
        until("a picture", || pc.shell().is_some_and(|s| s.model().splash.is_none())).await;
        // What the companion would answer: an app list, and no window in the icons' way.
        pc.show_sample_apps();
        pc.set_hint_seen();
        glib::timeout_future(Duration::from_millis(1_200)).await;
        look("live");
        shot("1-live").await;
        let shell = pc.shell().expect("a shell");
        shell.show_panel(super::Panel::Launcher);
        glib::timeout_future(Duration::from_millis(400)).await;
        shot("1b-drawer").await;
        shell.close_panels();
        drop(shell);
        // What the shell's buttons do reaches the phone, on PC Mode's display.
        let told = |what: &str| settings.get("shell").is_some_and(|l| l.lines().any(|l| l.contains(what)));
        pc.launch_app("sample.mail");
        until("the launch", || told("sample.mail") && told("--display 7")).await;
        let w = pc.windows();
        let notes = w.iter().find(|w| w.package() == "sample.notes").expect("a window");
        pc.snap(notes, conduit_scrcpy::tile::TileSnap::Left);
        until("the snap", || told("task resize 12 ")).await;
        pc.close(notes);
        until("the close", || told("remove 12")).await;
        glib::timeout_future(Duration::from_millis(1_500)).await;

        // The phone stops answering. Buttons show what was asked at once, the window stays quick, and
        // nothing waits longer than one time limit.
        let shell = pc.shell().expect("a shell");
        let send = |a: ShellAction| shell.cx().send(a);
        let slowest = Rc::new(Cell::new(Duration::ZERO));
        let (max, last) = (Rc::clone(&slowest), Cell::new(Instant::now()));
        let beat = glib::timeout_add_local(Duration::from_millis(5), move || {
            max.set(max.get().max(last.replace(Instant::now()).elapsed()));
            glib::ControlFlow::Continue
        });
        settings.silent(true);
        let begun = Instant::now();
        send(ShellAction::Minimize(11));
        shell.cx().launch("sample.maps");
        for _ in 0..10 {
            send(ShellAction::SetVolume(3));
            send(ShellAction::Close(13));
            send(ShellAction::Toggle(SystemToggle::Bluetooth));
        }
        glib::timeout_future(Duration::from_millis(50)).await;
        let m = shell.model();
        let shown = |m: &ShellModel, id: u32| m.windows.iter().find(|w| w.id == id).map(|w| w.minimized);
        assert_eq!((shown(&m, 11), shown(&m, 13)), (Some(true), None), "shown at once");
        assert!(m.quick.busy.contains(&SystemToggle::Bluetooth));
        until("it says so", || shell.model().message.is_some_and(|m| m.text.contains("did not answer"))).await;
        println!("silent phone: told after {:?}, slowest turn {:?}", begun.elapsed(), slowest.get());
        until("the truth again", || {
            let m = shell.model();
            (shown(&m, 11), shown(&m, 13)) == (Some(false), Some(false)) && m.quick.busy.is_empty()
        })
        .await;
        // A switch is shown as asked for a little longer: radios take their time.
        assert!(begun.elapsed() < Asked::KEEP + Duration::from_secs(2), "{:?}", begun.elapsed());
        settings.silent(false);
        beat.remove();
        assert!(slowest.get() < Duration::from_millis(250), "{:?}", slowest.get());
        // It is back: the next click works, and nothing old is played back.
        let old = settings.get("shell").unwrap_or_default().lines().count();
        send(ShellAction::Focus(13));
        until("the next one", || settings.get("shell").unwrap_or_default().lines().skip(old).any(|l| l.contains("sample.chat"))).await;
        let late = settings.get("shell").unwrap_or_default();
        assert!(!late.lines().skip(old).any(|l| l.contains("sample.maps") || l.contains("remove")), "played back");
        // A slider that did not reach the phone asks it where it really stands.
        glib::timeout_future(Duration::from_millis(1_000)).await;
        settings.silent(true);
        let old = settings.get("shell").unwrap_or_default().lines().count();
        send(ShellAction::SetVolume(5));
        glib::timeout_future(Duration::from_millis(4_000)).await;
        settings.silent(false);
        until("the volume is read", || settings.get("shell").unwrap_or_default().lines().skip(old).any(|l| l.contains("volume"))).await;
        // Back does not need adb.
        let before = phone.received().len();
        send(ShellAction::Back);
        until("Back", || {
            let back = |m: &conduit_mirror::ControlMessage| matches!(m, conduit_mirror::ControlMessage::Key { keycode: 4, .. });
            phone.received()[before..].iter().any(back)
        })
        .await;
        drop(shell);
        let before = phone.received().len();
        window().expect("window").set_size_request(1280, 800);
        window().expect("window").set_default_size(1280, 800);
        until("the display follows", || {
            phone.received()[before..].iter().any(|m| matches!(m, conduit_mirror::ControlMessage::ResizeDisplay { .. }))
        })
        .await;
        pc.stop();
        glib::timeout_future(Duration::from_millis(60)).await;
        shot("2-leaving").await;
        gone().await;
        until("closed", || window().is_none()).await;
        assert!(pc.last_error().is_none() && phone.leftovers().is_empty(), "{:?} {:?}", pc.last_error(), phone.leftovers());

        // The cable moves for a moment.
        begin().await;
        let before = phone.sessions();
        plug(false);
        phone.unplug();
        until("the last picture stays", || {
            // The engine asks again in a moment; the window says so over the picture.
            window().is_some() && phone.leftovers().is_empty()
        })
        .await;
        glib::timeout_future(Duration::from_millis(700)).await;
        shot("3-reconnecting").await;
        plug(true);
        until("a new display", || phone.sessions() > before).await;
        glib::timeout_future(Duration::from_millis(1_800)).await;
        assert!(matches!(pc.phase(), PcModePhase::Running(_)), "{:?}", pc.phase());
        until("the windows of the new display", up).await;
        glib::timeout_future(Duration::from_millis(1_500)).await;
        settings.set("windows", &windows().replace("sample.music", "sample.video"));
        until("they are still watched", || pc.windows().iter().any(|w| w.package() == "sample.video")).await;
        settings.set("windows", &windows());
        shot("4-back").await;

        // Pulled out for good: it says why, and the phone gets its settings when it is back.
        plug(false);
        phone.unplug();
        for _ in 0..60 {
            if !pc.is_busy() {
                break;
            }
            glib::timeout_future(Duration::from_millis(500)).await;
        }
        assert!(!pc.is_busy() && settings.is_prepared());
        glib::timeout_future(Duration::from_millis(300)).await;
        shot("5-lost").await;
        assert!(pc.pending_restore().is_some() && pc.last_error().is_some());
        plug(true);
        until("put back later", || settings.is_untouched() && pc.pending_restore().is_none()).await;
        pc.stop();
        assert!(window().is_none(), "Close on the start screen");

        // Another phone becomes the active one.
        begin().await;
        let left = s.leave_phone().expect("something runs");
        crate::embed::phone_changed();
        left.await;
        assert!(settings.is_untouched() && phone.leftovers().is_empty());
        gone().await;
        assert!(window().is_none());

        // Conduit quits, because the session ends.
        begin().await;
        let done = Rc::new(Cell::new(false));
        let d = Rc::clone(&done);
        let quit = gtk::gio::SimpleAction::new("quit", None);
        quit.connect_activate(move |_, _| {
            let d = Rc::clone(&d);
            crate::scrcpy_ui::leave_pc_mode_then(move || d.set(true));
        });
        app.add_action(&quit);
        crate::app::quit_on_signals(&app);
        let kill = std::process::Command::new("kill").args(["-TERM", &std::process::id().to_string()]).status();
        assert!(kill.is_ok_and(|k| k.success()));
        until("quit", || done.get()).await;
        assert!(settings.is_untouched() && phone.leftovers().is_empty());

        // A scrcpy the engine does not know: its own window, and the reason.
        let old = hub.run(FakePhone::start(FakeConfig { scrcpy_version: "9.9".into(), ..FakeConfig::default() }));
        let old = old.await.expect("runtime").expect("fake phone");
        ctx.settings.borrow_mut().scrcpy_path = Some(old.scrcpy().display().to_string());
        pc.start();
        until("the other window was tried", || !pc.is_busy() && pc.fallback().is_some()).await;
        gone().await;
        assert!(pc.fallback().is_some_and(|w| w.contains("9.9")) && window().is_none());
    });
}

/// Many size changes with the real decoder, off screen: the window is dragged larger and smaller, and
/// the stream starts anew in between. `$CONDUIT_PC_CLIP`'s folder has the clips `r-WxH.h264`.
#[test]
#[ignore = "needs the private Broadway display of design-shots.sh and clips"]
fn pc_resizes() {
    use crate::embed::SessionOptions;
    const SIZES: [(u32, u32); 5] = [(1536, 816), (1280, 720), (1920, 1016), (1000, 640), (1104, 616)];
    assert_eq!(std::env::var("GDK_BACKEND").as_deref(), Ok("broadway"), "never on the user's desktop");
    let _app = super::shots::setup();
    let dir = PathBuf::from(std::env::var_os("CONDUIT_PC_CLIP").expect("CONDUIT_PC_CLIP"));
    let clip = |(w, h): (u32, u32)| {
        let path = dir.with_file_name(format!("r-{w}x{h}.h264"));
        Clip::file(path, conduit_mirror::VideoCodec::H264, w, h).expect("clip")
    };
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let config = FakeConfig { clips: SIZES.into_iter().map(clip).collect(), audio: false, ..FakeConfig::default() };
    glib::MainContext::default().block_on(async {
        let phone = host(rt.handle(), vec![config]).await;
        phone.real_view.set(true);
        let session = Session::with_host(phone.clone());
        let options = DesktopOptions { width: 1536, height: 816, dpi: 160, ..DesktopOptions::default() };
        session.start(SessionOptions::desktop(&options, true));
        until("live", || session.state() == State::Live).await;
        let mut seen = std::collections::BTreeSet::new();
        for round in 0..6 {
            for i in 0..40_u32 {
                // Fast as a drag, then slow enough to see each size.
                session.resize_display(900 + 8 * (i * 13 % 90), 600 + 8 * (i * 7 % 40));
                // A recorded picture has one size: the next clip stands for the resized display.
                phone.phones.borrow()[0].rotate();
                glib::timeout_future(Duration::from_millis(if round % 2 == 0 { 40 } else { 260 })).await;
                if let Some(f) = session.format() {
                    seen.insert((f.width, f.height));
                }
            }
            let s = session.stats();
            println!("round {round}: {:?} {} hw {} sizes {seen:?} interruptions {}", session.state(), s.video.decoder, s.video.hardware, s.video.interruptions);
            session.restart();
            until("live again", || session.state() == State::Live).await;
        }
        assert!(seen.len() >= 3, "{seen:?}");
        session.stop().await;
    });
}
