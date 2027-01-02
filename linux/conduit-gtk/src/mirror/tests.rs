//! The controller with the engine's fake phone behind the full view and a scripted basic view.

use super::*;
use crate::embed::host::{Host, OnVideo, PushVideo, Route as AdbRoute, View};
use crate::video;
use conduit_mirror::testing::{FakeConfig, FakePhone};
use conduit_mirror::{AudioChoice, NewDisplay, VideoCodec, VideoSource};
use conduit_scrcpy::config::RotationLock;
use conduit_scrcpy::front::PhoneFront;
use conduit_scrcpy::shell::{self, ShellCommand};
use crate::mirror::double_tap::{self, DoubleTap, Phone as _};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

const FORMAT: video::VideoFormat = video::VideoFormat { width: 1080, height: 2400, rotation: 0 };

/// Has a picture as soon as a key frame came.
#[derive(Default)]
struct Screen {
    fresh: AtomicBool,
    shown: AtomicBool,
}

struct FakeView(Arc<Screen>);

impl View for FakeView {
    fn begin(&self, _: video::Codec, keep: bool) {
        self.0.fresh.store(true, Ordering::Relaxed);
        if !keep {
            self.0.shown.store(false, Ordering::Relaxed);
        }
    }
    fn input(&self) -> PushVideo {
        let s = Arc::clone(&self.0);
        Box::new(move |u| {
            if u.keyframe {
                s.shown.store(true, Ordering::Relaxed);
            }
        })
    }
    fn paintable(&self) -> Option<gdk::Paintable> {
        None
    }
    fn format(&self) -> Option<video::VideoFormat> {
        self.0.shown.load(Ordering::Relaxed).then_some(FORMAT)
    }
    fn snapshot(&self) -> Option<gdk::Texture> {
        None
    }
    fn stats(&self) -> video::Stats {
        video::Stats::default()
    }
}

/// The app: adb routes, the paired link, settings, scrcpy windows. Every fact is set by the test.
struct World {
    runtime: tokio::runtime::Handle,
    phones: RefCell<Vec<FakePhone>>,
    /// The phone adb reaches, if any.
    route: Cell<Option<usize>>,
    active: RefCell<String>,
    linked: Cell<bool>,
    paused: Cell<bool>,
    external: Cell<bool>,
    prefers_external: Cell<bool>,
    /// The camera is open in a scrcpy window.
    camera_window: Cell<bool>,
    keep: Cell<bool>,
    h265: Cell<bool>,
    fps: Cell<u32>,
    source: RefCell<Option<VideoSource>>,
    notices: RefCell<Vec<String>>,
    panel: Glass,
}

/// The phone's own panel, as the app remembers and lights it.
#[derive(Default)]
struct Glass {
    dark: Cell<bool>,
    /// Serial and "wake it if it sleeps" of every relight.
    lights: RefCell<Vec<(String, bool)>>,
    /// The phone does not light up.
    broken: Cell<bool>,
    outcomes: RefCell<Vec<Outcome>>,
    /// What PC Mode and the shortcut were told.
    shared: Cell<bool>,
    /// Powered off by command.
    by_command: Cell<bool>,
    /// "Turn Screen Off" as it is saved.
    saved: Cell<bool>,
}

impl Host for World {
    fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }
    fn scrcpy(&self) -> Option<PathBuf> {
        self.phones.borrow().get(self.route.get().unwrap_or(0)).map(FakePhone::scrcpy)
    }
    fn routes(&self) -> Vec<AdbRoute> {
        let p = self.phones.borrow();
        self.route.get().map(|i| AdbRoute { adb: p[i].adb(), serial: p[i].serial() }).into_iter().collect()
    }
    fn blocker(&self) -> Option<String> {
        Env::blocker(self)
    }
    fn view(&self, _: video::Codec, on_event: OnVideo) -> Rc<dyn View> {
        let s = Arc::new(Screen::default());
        let weak = Arc::downgrade(&s);
        glib::spawn_future_local(async move {
            while let Some(s) = weak.upgrade() {
                if s.shown.load(Ordering::Relaxed) && s.fresh.swap(false, Ordering::Relaxed) {
                    on_event(video::Event::Format(FORMAT));
                }
                drop(s);
                glib::timeout_future(Duration::from_millis(5)).await;
            }
        });
        Rc::new(FakeView(s))
    }
}

impl Env for World {
    fn phone(&self) -> Option<(String, String)> {
        let k = self.active.borrow().clone();
        Some((k.clone(), k))
    }
    fn tunnel_up(&self) -> bool {
        self.linked.get()
    }
    fn paused_on_phone(&self) -> bool {
        self.paused.get()
    }
    fn direct(&self) -> Option<StreamRoute> {
        self.route.get().map(|i| StreamRoute::of(&self.phones.borrow()[i].serial()))
    }
    fn blocker(&self) -> Option<String> {
        self.route.get().is_none().then(|| "Plug the phone in.".to_owned())
    }
    fn built_in(&self) -> bool {
        true
    }
    fn options(&self) -> SessionOptions {
        SessionOptions {
            audio: AudioChoice::Off,
            video_codec: if self.h265.get() { VideoCodec::H265 } else { VideoCodec::H264 },
            max_fps: Some(self.fps.get()),
            source: self.source.borrow().clone().unwrap_or(SessionOptions::default().source),
            ..SessionOptions::default()
        }
    }
    fn prefers_external(&self) -> bool {
        self.prefers_external.get()
    }
    fn external_running(&self) -> bool {
        self.external.get()
    }
    fn start_external(&self) {
        self.external.set(true);
    }
    fn stop_external(&self) {
        self.external.set(false);
    }
    fn external_error(&self, _: bool) -> Option<String> {
        None
    }
    fn camera_in_app(&self) -> bool {
        self.linked.get()
    }
    fn external_camera(&self) -> ExternalCamera {
        if self.camera_window.get() { ExternalCamera::On("The camera is your webcam.".into()) } else { ExternalCamera::Off }
    }
    fn start_external_camera(&self) {}
    fn stop_external_camera(&self) {
        self.camera_window.set(false);
    }
    fn camera_recording(&self) -> Option<Recording> {
        None
    }
    fn toggle_camera_recording(&self) {}
    fn switch(&self, s: MirrorSwitch) -> bool {
        s == MirrorSwitch::StartOnOpen && self.keep.get()
    }
    fn set_switch(&self, _: MirrorSwitch, _: bool) {}
    fn stay_awake(&self) -> bool {
        true
    }
    fn set_stay_awake(&self, _: bool) {}
    fn starts_dark(&self) -> bool {
        self.panel.saved.get()
    }
    fn set_starts_dark(&self, on: bool) {
        self.panel.saved.set(on);
    }
    fn edit_quality(&self, e: QualityEdit) {
        if let QualityEdit::Fps(f) = e {
            self.fps.set(f);
        }
    }
    fn recording_place(&self) -> (PathBuf, RecordFormat) {
        (std::env::temp_dir(), RecordFormat::Mkv)
    }
    fn keep_picture(&self, _: gdk::Texture, _: bool) {}
    fn decorate(&self, _: &mut StageModel) {}
    fn notice(&self, text: &str) {
        self.notices.borrow_mut().push(text.to_owned());
    }
    fn remember_dark(&self, _: &Serial, dark: bool) {
        self.panel.dark.set(dark);
    }
    fn left_dark(&self) -> Option<Serial> {
        self.panel.dark.get().then(|| self.route.get().map(|i| self.phones.borrow()[i].serial())).flatten()
    }
    fn light(&self, phone: Serial, wake: bool) -> LocalFuture<'static, bool> {
        self.panel.lights.borrow_mut().push((phone.as_str().to_owned(), wake));
        let ok = !self.panel.broken.get();
        Box::pin(async move {
            pause(10).await;
            ok
        })
    }
    fn panel_changed(&self, off: bool) {
        self.panel.shared.set(off);
    }
    fn panel_outcome(&self, o: Outcome) {
        self.panel.outcomes.borrow_mut().push(o);
    }
    fn power_on_by_command(&self, panel_off: bool) -> bool {
        !panel_off && self.panel.by_command.take()
    }
}

/// vivo's home screen, whose double-tap setting the view takes over.
#[derive(Default)]
struct Home {
    /// What the watcher's lines go to, while one runs.
    hear: RefCell<Option<double_tap::Hear>>,
    /// The same for the one that tells what the phone shows.
    front: RefCell<Option<double_tap::Hear>>,
    /// It has vivo's setting.
    vivo: Cell<bool>,
    /// It asks for a PIN once it is locked.
    pin: Cell<bool>,
    dismissed: Cell<u32>,
    record: RefCell<Vec<String>>,
    /// An app is in front.
    in_app: Cell<bool>,
    checks: Cell<u32>,
    off_by_command: Cell<bool>,
}

struct HomeWatcher(double_tap::Hear);

impl double_tap::Watcher for HomeWatcher {
    fn close(&self) {
        let hear = Rc::clone(&self.0);
        after(Duration::ZERO, move || hear(None));
    }
}

impl double_tap::Phone for Home {
    fn run(&self, _: &Serial, c: ShellCommand) -> LocalFuture<'static, Option<String>> {
        let answer = if c == shell::home_in_front() {
            self.checks.set(self.checks.get() + 1);
            if self.in_app.get() { "" } else { "HOME" }
        } else if c == shell::undo_home_lock() {
            if self.pin.get() { "" } else { "OPEN\n" }
        } else if c == shell::dismiss_lock_screen() {
            self.dismissed.set(self.dismissed.get() + 1);
            ""
        } else if self.vivo.get() {
            "ABC123\n1\n"
        } else {
            "ABC123\nnull\n"
        };
        Box::pin(async move {
            pause(20).await;
            Some(answer.to_owned())
        })
    }
    fn open(
        &self,
        _: &Serial,
        c: ShellCommand,
        hear: double_tap::Hear,
    ) -> LocalFuture<'static, Option<Rc<dyn double_tap::Watcher>>> {
        if c == shell::watch_front() {
            *self.front.borrow_mut() = Some(Rc::clone(&hear));
            return Box::pin(async move { Some(Rc::new(HomeWatcher(hear)) as Rc<dyn double_tap::Watcher>) });
        }
        *self.hear.borrow_mut() = Some(Rc::clone(&hear));
        let first = Rc::clone(&hear);
        after(Duration::ZERO, move || first(Some("HELD".into())));
        Box::pin(async move { Some(Rc::new(HomeWatcher(hear)) as Rc<dyn double_tap::Watcher>) })
    }
    fn current(&self) -> Option<Serial> {
        None
    }
    fn load(&self) -> Vec<String> {
        self.record.borrow().clone()
    }
    fn save(&self, held: Vec<String>) {
        *self.record.borrow_mut() = held;
    }
    fn off_by_command(&self) -> bool {
        self.off_by_command.get()
    }
}

impl Home {
    fn shows(&self, line: &str) {
        let front = self.front.borrow().clone().expect("a watcher runs");
        front(Some(line.to_owned()));
    }
    fn says(&self, line: &str) {
        let hear = self.hear.borrow().clone().expect("a watcher runs");
        hear(Some(line.to_owned()));
    }
}

/// The basic view: goes live a moment after it was started.
#[derive(Default)]
struct FakeTunnel {
    me: RefCell<Weak<FakeTunnel>>,
    phase: Cell<TunnelPhase>,
    mode: Cell<Option<StageMode>>,
    log: RefCell<Vec<&'static str>>,
    follow: RefCell<Option<Weak<Controller>>>,
    why: Cell<Option<&'static str>>,
    /// Its recording: none, asked for, running.
    record: Cell<u8>,
}

impl FakeTunnel {
    fn set(&self, p: TunnelPhase) {
        self.phase.set(p);
        let weak = self.follow.borrow().clone();
        after(Duration::ZERO, move || {
            if let Some(c) = weak.and_then(|w| w.upgrade()) {
                c.follow();
            }
        });
    }
    fn did(&self, what: &str) -> usize {
        self.log.borrow().iter().filter(|l| **l == what).count()
    }
}

impl Tunnel for FakeTunnel {
    fn phase(&self) -> TunnelPhase {
        self.phase.get()
    }
    fn mode(&self) -> Option<StageMode> {
        self.mode.get()
    }
    fn note(&self) -> Option<String> {
        Some("Allow screen sharing on your phone".into())
    }
    fn ended(&self) -> Option<String> {
        self.why.get().map(str::to_owned)
    }
    fn picture(&self) -> Option<gdk::Paintable> {
        None
    }
    fn has_picture(&self) -> bool {
        matches!(self.phase.get(), TunnelPhase::Live | TunnelPhase::Lost)
    }
    fn snapshot(&self) -> Option<gdk::Texture> {
        None
    }
    fn stats(&self) -> Stats {
        Stats::default()
    }
    fn start(&self, mode: StageMode) {
        self.log.borrow_mut().push("start");
        self.mode.set(Some(mode));
        self.set(TunnelPhase::Starting);
        let me = self.me.borrow().clone();
        after(Duration::from_millis(30), move || {
            if let Some(t) = me.upgrade().filter(|t| t.phase.get() == TunnelPhase::Starting) {
                t.set(TunnelPhase::Live);
            }
        });
    }
    fn apply_quality(&self) {
        self.log.borrow_mut().push("quality");
    }
    fn stop(&self) {
        self.log.borrow_mut().push("stop");
        self.set(TunnelPhase::Off);
    }
    fn set_paused(&self, on: bool) {
        self.log.borrow_mut().push(if on { "pause" } else { "go on" });
    }
    fn blocked(&self, _: Control) -> Option<String> {
        None
    }
    fn press(&self, _: Control) {
        self.log.borrow_mut().push("press");
    }
    fn touch(&self, _: Touch) {}
    fn scroll(&self, _: Scroll) {}
    fn key(&self, _: KeyInput) {}
    fn torch(&self) -> bool {
        false
    }
    fn camera(&self) -> Camera {
        Camera::default()
    }
    fn zoom(&self, _: f64) {}
    fn lens(&self, _: usize) {}
    fn recording(&self) -> Option<Recording> {
        (self.record.get() == 2).then_some(Recording { seconds: 1.0, bytes: 1 })
    }
    fn toggle_recording(&self) {
        self.record.set(if self.record.get() == 2 { 0 } else { 2 });
    }
    fn recording_soon(&self) -> bool {
        self.record.get() == 1
    }
}

struct Setup {
    world: Rc<World>,
    tunnel: Rc<FakeTunnel>,
    c: Rc<Controller>,
}

impl Setup {
    /// adb reaches phone `i`, or none, from now on.
    fn route(&self, i: Option<usize>) {
        self.world.route.set(i);
        self.c.session().routes_changed();
        self.c.follow();
    }
    fn link(&self, on: bool) {
        self.world.linked.set(on);
        self.c.follow();
    }
    async fn phase(&self, what: &str, f: impl Fn(&Phase) -> bool) {
        until(what, || f(&self.c.phase())).await;
    }
    async fn live_over(&self, kind: RouteKind) {
        until("live on the expected route", || {
            let m = self.c.model();
            m.phase == Phase::Live && m.route.is_some_and(|r| r.kind == kind)
        })
        .await;
    }
    /// adb calls that started a server on phone `i`.
    fn servers(&self, i: usize) -> Vec<String> {
        self.world.phones.borrow()[i].adb_calls().into_iter().filter(|c| c.contains("CLASSPATH")).collect()
    }
}

async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..2_000 {
        if f() {
            return;
        }
        glib::timeout_future(Duration::from_millis(5)).await;
    }
    panic!("never: {what}");
}

async fn pause(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

fn run<F: Future<Output = ()>>(phones: Vec<FakeConfig>, f: impl FnOnce(Setup) -> F) {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
    // Stays for good, like the app's own: engine threads may still hold wakers of its futures.
    let context: &'static glib::MainContext = Box::leak(Box::new(glib::MainContext::new()));
    let handle = rt.handle().clone();
    let test = async move {
        let mut list = Vec::new();
        for c in phones {
            list.push(handle.spawn(FakePhone::start(c)).await.expect("task").expect("fake phone"));
        }
        let world = Rc::new(World {
            runtime: handle,
            route: Cell::new((!list.is_empty()).then_some(0)),
            phones: RefCell::new(list),
            active: RefCell::new("A".into()),
            linked: Cell::new(false),
            paused: Cell::new(false),
            external: Cell::new(false),
            prefers_external: Cell::new(false),
            camera_window: Cell::new(false),
            keep: Cell::new(false),
            h265: Cell::new(false),
            fps: Cell::new(60),
            source: RefCell::default(),
            notices: RefCell::default(),
            panel: Glass::default(),
        });
        let tunnel = Rc::new(FakeTunnel::default());
        *tunnel.me.borrow_mut() = Rc::downgrade(&tunnel);
        let c = Controller::new(world.clone(), tunnel.clone(), Session::with_host(world.clone()));
        *tunnel.follow.borrow_mut() = Some(Rc::downgrade(&c));
        c.set_shown(true);
        let session = Rc::clone(c.session());
        f(Setup { world, tunnel, c }).await;
        session.stop().await;
    };
    context
        .with_thread_default(|| {
            context.block_on(async {
                let limit = glib::timeout_future(Duration::from_secs(60));
                let test = std::pin::pin!(test);
                let done = futures_util::future::select(test, limit).await;
                assert!(matches!(done, futures_util::future::Either::Left(_)), "the test hangs");
            })
        })
        .expect("main context");
}

fn one() -> Vec<FakeConfig> {
    vec![FakeConfig::default()]
}

#[test]
fn starts_on_the_cable_and_stops_cleanly() {
    run(one(), |s| async move {
        assert_eq!(s.c.phase(), Phase::Idle);
        s.c.start(StageMode::Screen);
        assert_eq!(s.c.phase(), Phase::Starting);
        s.live_over(RouteKind::Usb).await;
        assert!(s.c.takes_input() && s.c.screen_running() && s.tunnel.log.borrow().iter().all(|l| *l == "go on"));
        s.c.stop();
        assert_eq!(s.c.phase(), Phase::Idle);
        s.c.session().stop().await;
        assert!(s.world.phones.borrow()[0].leftovers().is_empty());
        assert!(!s.c.screen_running());
    });
}

#[test]
fn without_adb_the_basic_view_runs_and_says_so() {
    run(vec![], |s| async move {
        assert_eq!(s.c.phase(), Phase::NoPhone);
        s.link(true);
        assert_eq!(s.c.phase(), Phase::Idle);
        s.c.start(StageMode::Screen);
        assert_eq!(s.c.model().note.as_deref(), Some("Allow screen sharing on your phone"));
        s.live_over(RouteKind::Companion).await;
        let r = s.c.model().route.expect("route");
        assert!(r.limit.is_some() && r.step.is_some() && !s.c.takes_input());
        // Ended on the phone: the reason is shown, and nothing starts by itself.
        s.tunnel.why.set(Some("Stopped on the phone"));
        s.tunnel.set(TunnelPhase::Off);
        s.phase("ended", |p| *p == Phase::Ended("Stopped on the phone".into())).await;
        pause(100).await;
        assert_eq!(s.tunnel.did("start"), 1);
    });
}

#[test]
fn a_cable_under_the_basic_view_takes_over_without_a_gap() {
    run(one(), |s| async move {
        s.world.route.set(None);
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Companion).await;
        let gaps = Rc::new(Cell::new(0));
        let (weak, g) = (Rc::downgrade(&s.c), Rc::clone(&gaps));
        s.c.connect_changed(move || {
            if weak.upgrade().is_some_and(|c| c.phase() != Phase::Live) {
                g.set(g.get() + 1);
            }
        });
        s.route(Some(0));
        s.live_over(RouteKind::Usb).await;
        assert_eq!(gaps.get(), 0, "one source is always up");
        assert_eq!(s.tunnel.did("stop"), 1);
    });
}

#[test]
fn the_basic_view_started_by_hand_stays_until_the_full_one_is_asked_for() {
    run(one(), |s| async move {
        // Without the link there is nothing to try.
        s.c.start_basic();
        assert_eq!(s.c.phase(), Phase::Idle);
        s.link(true);
        s.world.prefers_external.set(true);
        s.c.start_basic();
        s.live_over(RouteKind::Companion).await;
        s.world.prefers_external.set(false);
        s.c.follow();
        pause(100).await;
        assert!(s.servers(0).is_empty() && !s.world.external.get(), "adb is there, and not used");
        s.c.start_basic();
        assert_eq!(s.tunnel.did("start"), 1, "it runs already");
        assert_eq!(s.c.model().route.and_then(|r| r.step).as_deref(), Some("Use the full view"));
        assert!(s.c.improve_route());
        s.live_over(RouteKind::Usb).await;
        // From a running full view, and gone with the next ordinary start.
        s.c.start_basic();
        s.live_over(RouteKind::Companion).await;
        s.c.stop();
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
    });
}

#[test]
fn an_unplugged_phone_goes_on_in_the_basic_view() {
    run(one(), |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.world.route.set(None);
        s.world.phones.borrow()[0].unplug();
        s.phase("reconnecting", |p| *p == Phase::Reconnecting).await;
        s.live_over(RouteKind::Companion).await;
        assert_eq!(s.tunnel.did("start"), 1);
    });
}

#[test]
fn a_lost_link_is_waited_for() {
    run(vec![], |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Companion).await;
        s.tunnel.set(TunnelPhase::Lost);
        s.link(false);
        s.phase("reconnecting", |p| *p == Phase::Reconnecting).await;
        // `wireless_video` resumes by itself: no stop, so the phone does not ask again.
        s.link(true);
        s.tunnel.set(TunnelPhase::Live);
        s.phase("live", |p| *p == Phase::Live).await;
        assert_eq!((s.tunnel.did("start"), s.tunnel.did("stop")), (1, 0));
    });
}

#[test]
fn a_disconnect_on_the_phone_is_waited_out() {
    run(vec![], |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Companion).await;
        s.world.paused.set(true);
        s.link(false);
        // The stream gives up on the lost link; the mirror does not, however long it takes.
        s.tunnel.set(TunnelPhase::Lost);
        s.tunnel.set(TunnelPhase::Off);
        pause(1_900).await;
        assert!(s.c.phase().is_running(), "{:?}", s.c.phase());
        assert_eq!(s.c.model().note.as_deref(), Some(PAUSED));
        // Reconnect was tapped: it goes on without another click here.
        s.world.paused.set(false);
        s.link(true);
        s.live_over(RouteKind::Companion).await;
        assert_eq!(s.c.model().note, None);
        // After an ordinary loss the wait still ends.
        s.world.paused.set(true);
        s.link(false);
        s.tunnel.set(TunnelPhase::Off);
        pause(1_700).await;
        s.world.paused.set(false);
        s.c.follow();
        assert!(s.c.phase().is_running(), "the full wait starts when the pause ends");
        s.phase("ended", |p| matches!(p, Phase::Ended(_))).await;
    });
}

#[test]
fn quality_changes_restart_in_place() {
    run(one(), |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        for f in [90, 120, 30] {
            s.c.edit_quality(QualityEdit::Fps(f));
        }
        until("restarted", || s.servers(0).len() == 2).await;
        s.phase("live", |p| *p == Phase::Live).await;
        assert!(s.servers(0)[1].contains("max_fps=30"), "several edits, one restart");
        // The same again changes nothing.
        s.c.edit_quality(QualityEdit::Fps(30));
        pause(150).await;
        assert_eq!(s.servers(0).len(), 2);
    });
}

#[test]
fn another_phone_in_the_middle_of_a_start() {
    let slow = FakeConfig { start_delay: Duration::from_millis(300), ..FakeConfig::default() };
    run(vec![slow, FakeConfig::default()], |s| async move {
        s.c.start(StageMode::Screen);
        until("the server is started", || !s.servers(0).is_empty()).await;
        // As the app does it: the sessions end first, the next phone is known a little later.
        s.c.session().phone_changed();
        assert_eq!(s.c.phase(), Phase::Starting);
        assert_eq!(s.c.model().note.as_deref(), Some("Waiting for the phone"));
        pause(50).await;
        assert_eq!(s.servers(0).len(), 1, "not on the old phone again");
        s.world.route.set(None);
        *s.world.active.borrow_mut() = "B".into();
        s.c.follow();
        s.route(Some(1));
        s.live_over(RouteKind::Usb).await;
        assert_eq!((s.servers(0).len(), s.servers(1).len()), (1, 1));
        assert_eq!(s.c.model().phone.as_deref(), Some("B"));
    });
}

#[test]
fn the_other_phone_does_not_come() {
    run(one(), |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.world.route.set(None);
        *s.world.active.borrow_mut() = "B".into();
        s.c.follow();
        assert_eq!(s.c.phase(), Phase::Starting);
        s.phase("given up", |p| matches!(p, Phase::Ended(_))).await;
    });
}

#[test]
fn an_unknown_scrcpy_opens_its_own_window_and_says_why() {
    let odd = FakeConfig { scrcpy_version: "9.9".into(), ..FakeConfig::default() };
    run(vec![odd], |s| async move {
        s.c.start(StageMode::Screen);
        s.phase("elsewhere", |p| matches!(p, Phase::Elsewhere(_))).await;
        let Phase::Elsewhere(text) = s.c.phase() else { return };
        assert!(text.contains("separate window") && text.len() > "The phone is open in a separate window.".len());
        assert!(s.c.screen_running());
        // The user closes that window.
        s.world.external.set(false);
        s.c.follow();
        assert_eq!(s.c.phase(), Phase::Idle);
        s.world.prefers_external.set(true);
        s.c.start(StageMode::Screen);
        assert_eq!(s.c.phase(), Phase::Elsewhere("The phone is open in a separate window.".into()));
        s.c.stop();
        assert!(!s.world.external.get());
    });
}

#[test]
fn a_hidden_window_costs_nothing_and_comes_back() {
    run(one(), |s| async move {
        assert!(!s.c.wants_pane());
        s.c.start(StageMode::Screen);
        assert!(s.c.wants_pane());
        s.live_over(RouteKind::Usb).await;
        // Hidden for a moment, e.g. on its way into a window of its own.
        s.c.set_shown(false);
        s.c.set_shown(true);
        pause(150).await;
        assert_eq!((s.c.phase(), s.servers(0).len()), (Phase::Live, 1));
        // In the tray.
        s.c.set_shown(false);
        until("stopped", || !s.c.session().state().is_active()).await;
        s.c.session().stop().await;
        assert!(s.world.phones.borrow()[0].leftovers().is_empty() && !s.c.screen_running());
        assert!(s.c.wants_pane(), "the pane is there when the window comes back");
        s.c.set_shown(true);
        s.live_over(RouteKind::Usb).await;
        s.c.stop();
        assert!(!s.c.wants_pane());
    });
}

#[test]
fn the_basic_view_rests_in_the_tray() {
    run(vec![], |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Companion).await;
        s.c.set_shown(false);
        until("paused", || s.tunnel.did("pause") == 1).await;
        assert_eq!(s.tunnel.did("stop"), 0, "the consent is kept for a while");
        s.c.set_shown(true);
        assert!(s.tunnel.did("go on") >= 1);
        assert_eq!(s.c.phase(), Phase::Live);
    });
}

#[test]
fn a_recording_that_is_about_to_begin_keeps_the_basic_view_in_the_tray() {
    run(vec![], |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        until("live", || s.tunnel.phase() == TunnelPhase::Live).await;
        // Record was pressed just before the window went away.
        s.tunnel.record.set(1);
        s.c.set_shown(false);
        until("paused", || s.tunnel.did("pause") == 1).await;
        s.tunnel.record.set(2);
        pause(900).await;
        assert_eq!(s.tunnel.did("stop"), 0, "it is not cut off");
        s.tunnel.record.set(0);
        until("ended", || s.tunnel.did("stop") == 1).await;
    });
}

#[test]
fn a_screen_recording_begins_although_the_window_was_closed_meanwhile() {
    run(vec![], |s| async move {
        s.link(true);
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        s.tunnel.phase.set(TunnelPhase::Starting);
        s.c.set_shown(false);
        until("recording", || s.tunnel.record.get() == 2).await;
        assert!(!s.c.record_first.get());
        until("paused", || s.tunnel.log.borrow().last() == Some(&"pause")).await;
        assert_eq!(s.tunnel.did("stop"), 0);
    });
}

#[test]
fn a_mirror_that_waits_for_the_phone_waits_for_the_window_too() {
    run(vec![], |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Companion).await;
        s.c.set_shown(false);
        until("paused", || s.tunnel.did("pause") == 1).await;
        // Disconnect on the phone.
        s.world.linked.set(false);
        s.world.paused.set(true);
        s.tunnel.set(TunnelPhase::Off);
        pause(700).await;
        s.world.paused.set(false);
        s.link(true);
        pause(300).await;
        assert_eq!(s.tunnel.did("start"), 1, "nothing starts while nobody can see it");
        s.c.set_shown(true);
        s.live_over(RouteKind::Companion).await;
    });
}

#[test]
fn a_recording_of_the_basic_view_is_not_cut_by_a_better_way() {
    run(one(), |s| async move {
        s.route(None);
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Companion).await;
        s.tunnel.record.set(2);
        s.route(Some(0));
        pause(400).await;
        assert_eq!((s.tunnel.did("stop"), s.servers(0).len()), (0, 0));
        s.tunnel.record.set(0);
        s.c.follow();
        s.live_over(RouteKind::Usb).await;
    });
}

#[test]
fn a_wish_to_record_is_for_one_phone() {
    run(vec![], |s| async move {
        s.link(true);
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        *s.world.active.borrow_mut() = "B".into();
        s.c.follow();
        pause(200).await;
        assert!(!s.c.record_first.get());
        assert_eq!(s.tunnel.record.get(), 0, "the other phone is not recorded");
    });
}

#[test]
fn opening_the_page_starts_only_when_asked_to() {
    run(one(), |s| async move {
        s.c.opened();
        assert!(!s.c.screen_running());
        s.world.keep.set(true);
        s.c.opened();
        s.live_over(RouteKind::Usb).await;
    });
}

#[test]
fn the_reason_for_the_end_stays_until_it_is_closed() {
    run(vec![], |s| async move {
        s.link(true);
        s.c.start(StageMode::Camera);
        until("camera", || s.c.phase() == Phase::Live).await;
        s.tunnel.why.set(Some("Stopped on the phone"));
        s.tunnel.stop();
        s.c.follow();
        assert_eq!(s.c.phase(), Phase::Ended("Stopped on the phone".into()));
        assert!(s.c.wants_pane());
        s.c.stop();
        assert!(!s.c.wants_pane() && s.c.phase() == Phase::Idle);
        s.c.start(StageMode::Camera);
        until("camera again", || s.c.phase() == Phase::Live).await;
    });
}

#[test]
fn the_camera_takes_the_place_of_the_screen() {
    run(one(), |s| async move {
        s.link(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.set_mode(StageMode::Camera);
        until("camera", || s.c.phase() == Phase::Live && s.tunnel.mode() == Some(StageMode::Camera)).await;
        assert!(!s.c.screen_running() && !s.c.session().state().is_active());
        s.c.set_mode(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        assert_eq!(s.tunnel.phase(), TunnelPhase::Off);
        // Idle modes just switch.
        s.c.stop();
        s.c.set_mode(StageMode::Camera);
        assert_eq!(s.c.phase(), Phase::Idle);
    });
}

#[test]
fn the_page_knows_both_modes_at_once() {
    run(one(), |s| async move {
        s.link(true);
        s.world.camera_window.set(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        assert_eq!(s.c.phase_of(StageMode::Screen), Phase::Live);
        assert_eq!(s.c.phase_of(StageMode::Camera), Phase::Elsewhere("The camera is your webcam.".into()));
        s.c.stop_of(StageMode::Camera);
        assert_eq!(s.c.phase_of(StageMode::Camera), Phase::Idle);
        assert_eq!(s.c.phase_of(StageMode::Screen), Phase::Live, "the screen goes on");
        // Why the camera ended is no news about the screen.
        s.c.stop_of(StageMode::Screen);
        s.c.set_mode(StageMode::Camera);
        s.c.inner.borrow_mut().ended = Some("Stopped on the phone".into());
        assert!(matches!(s.c.phase_of(StageMode::Camera), Phase::Ended(_)));
        assert_eq!(s.c.phase_of(StageMode::Screen), Phase::Idle);
    });
}

#[test]
fn a_slow_link_gets_a_smaller_picture_of_the_same_kind() {
    let max = SessionOptions { max_size: None, max_fps: Some(120), video_bit_rate: Some(32_000_000), ..Default::default() };
    assert_eq!(lighter(max.clone(), 0), max);
    let one = lighter(max.clone(), 1);
    assert_eq!((one.max_size, one.max_fps, one.video_bit_rate), (Some(1920), Some(60), Some(19_200_000)));
    let two = lighter(max.clone(), 2);
    assert_eq!((two.max_size, two.video_bit_rate), (Some(1280), Some(11_200_000)));
    assert_eq!((&two.video_codec, &two.audio), (&max.video_codec, &max.audio));
    // Never more than was chosen.
    let saver = SessionOptions { max_size: Some(1024), max_fps: Some(30), video_bit_rate: Some(1_500_000), ..max };
    assert_eq!(lighter(saver.clone(), 2), saver);
}

#[test]
fn a_phone_switched_from_the_tray_waits_until_it_is_seen() {
    run(vec![FakeConfig::default(), FakeConfig::default()], |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.set_shown(false);
        until("stopped", || !s.c.session().state().is_active()).await;
        // As the app does it for "Switch to ..." in the tray.
        s.c.session().phone_changed();
        *s.world.active.borrow_mut() = "B".into();
        s.route(Some(1));
        s.c.follow();
        pause(200).await;
        assert!(s.servers(1).is_empty() && !s.c.screen_running(), "nobody looks");
        s.c.set_shown(true);
        s.live_over(RouteKind::Usb).await;
        assert_eq!(s.servers(1).len(), 1);
    });
}

#[cfg(feature = "wireless-video")]
#[test]
fn a_recording_goes_on_in_a_new_file_with_a_new_codec() {
    run(one(), |s| async move {
        let codec = |s: &Setup| s.c.take.borrow().as_ref().map(|t| t.codec);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.toggle_recording();
        until("recording", || codec(&s) == Some(video::Codec::H264)).await;
        s.world.h265.set(true);
        s.c.apply_settings();
        until("the new file", || codec(&s) == Some(video::Codec::H265)).await;
        assert_eq!(s.world.notices.borrow().len(), 1, "it says where the first part is");
        s.c.toggle_recording();
        assert!(s.c.take.borrow().is_none());
        until("saved", || s.world.notices.borrow().len() == 2).await;
        pause(100).await;
        assert!(s.c.take.borrow().is_none(), "stopped is stopped");
    });
}

#[cfg(feature = "wireless-video")]
#[test]
fn a_recording_from_outside_the_page_opens_the_screen_first() {
    run(one(), |s| async move {
        let taking = || s.c.take.borrow().is_some();
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        assert!(s.c.screen_running() && !s.c.records_screen() && !taking(), "asked for, with no picture yet");
        s.live_over(RouteKind::Usb).await;
        until("recording", taking).await;
        assert!(s.c.records_screen());
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        assert!(!taking() && !s.c.records_screen() && s.c.screen_running(), "the mirror stays");
        assert!(s.c.toggle_screen_recording().is_err(), "the file is still being written");
        until("saved", || !s.c.take_busy.get()).await;
        // It runs already: at once.
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        until("recording again", taking).await;
        s.c.stop_screen();
        until("saved with the mirror", || !taking() && !s.c.take_busy.get()).await;
        assert!(!s.c.records_screen());

        // Changed their mind before the picture came, or the mirror was closed.
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        s.live_over(RouteKind::Usb).await;
        pause(100).await;
        assert!(!taking() && !s.c.records_screen());
        s.c.stop_screen();
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        s.c.stop_screen();
        assert!(!s.c.record_first.get(), "closed before the picture came");
        // scrcpy's own window can't be recorded by Conduit.
        s.world.prefers_external.set(true);
        assert!(s.c.toggle_screen_recording().is_err() && !s.c.screen_running());
    });
}

#[test]
fn nothing_waits_to_record_a_phone_that_is_not_there() {
    run(vec![], |s| async move {
        assert!(s.c.toggle_screen_recording().is_err());
        assert!(!s.c.screen_running() && !s.c.record_first.get());
        // The basic view: it waits for the phone's own question, and a no there ends the wait.
        s.link(true);
        assert_eq!(s.c.toggle_screen_recording(), Ok(()));
        assert_eq!(s.c.model().note.as_deref(), Some("Allow screen sharing on your phone"));
        assert!(!s.c.records_screen() && s.c.record_first.get());
        s.c.stop_screen();
        assert!(!s.c.record_first.get());
    });
}

#[cfg(feature = "wireless-video")]
#[test]
fn quitting_gets_the_recording_that_runs_or_is_being_finished() {
    run(one(), |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        assert!(s.c.recording_for_quit().is_none());
        s.c.toggle_recording();
        until("recording", || s.c.take.borrow().is_some()).await;
        let r = s.c.recording_for_quit().expect("the running one");
        assert!(s.c.take.borrow().is_none());
        r.finish();
        // Finished already: no second wait for an end that has passed.
        let t = Instant::now();
        r.finish();
        assert!(t.elapsed() < Duration::from_secs(1));
        s.c.toggle_recording();
        until("recording again", || s.c.take.borrow().is_some()).await;
        s.c.toggle_recording();
        assert!(s.c.recording_for_quit().is_some(), "it is still being written");
        until("saved", || !s.c.take_busy.get()).await;
        assert!(s.c.recording_for_quit().is_none());
    });
}

#[test]
fn a_rotation_lock_and_a_flex_display_reach_the_running_view() {
    run(one(), |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.world.source.replace(Some(VideoSource::MainDisplay { rotation: RotationLock::Locked(90) }));
        s.c.apply_settings();
        until("locked", || s.servers(0).last().is_some_and(|c| c.contains("capture_orientation=@90"))).await;
        s.live_over(RouteKind::Usb).await;
        assert!(!s.c.model().flexible);
        // The view told its size before anybody asked for a display of that size.
        s.c.session().resize_display(900, 1600);
        let flexible = NewDisplay { flexible: true, ..NewDisplay::default() };
        s.world.source.replace(Some(VideoSource::NewDisplay(flexible)));
        s.c.apply_settings();
        let made = |c: &String| c.contains("new_display=900x1600") && c.contains("flex_display=true");
        until("a display of its own", || s.servers(0).last().is_some_and(made)).await;
        s.live_over(RouteKind::Usb).await;
        assert!(s.c.model().flexible);
        // Another size is no new start, and neither is an edit that changes nothing.
        s.c.session().resize_display(1000, 1600);
        s.c.apply_settings();
        pause(100).await;
        assert_eq!(s.servers(0).len(), 3);
    });
}

// ---- The phone's own panel ----------------------------------------------------------------------------

impl Setup {
    /// Every display power message phone `i` got.
    fn panel_orders(&self, i: usize) -> Vec<bool> {
        let all = self.world.phones.borrow()[i].received();
        all.iter().filter_map(|m| if let ControlMessage::DisplayPower(on) = m { Some(*on) } else { None }).collect()
    }
    fn outcomes(&self) -> Vec<Outcome> {
        self.world.panel.outcomes.borrow().clone()
    }
}

#[test]
fn off_counts_when_the_phone_confirms_it_and_on_when_it_is_lit() {
    run(one(), |s| async move {
        let glass = &s.world.panel;
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.press(Control::ScreenOff);
        assert!(s.c.model().toggles.screen_off && glass.shared.get(), "where it is heading");
        assert!(glass.dark.get(), "remembered before the phone is asked");
        until("confirmed", || s.outcomes() == [Outcome::TurnedOff]).await;
        assert_eq!(s.panel_orders(0), [false]);
        assert!(s.c.toggle_screen_off());
        assert!(!s.c.model().toggles.screen_off);
        until("lit", || s.outcomes() == [Outcome::TurnedOff, Outcome::TurnedOn]).await;
        assert_eq!(s.panel_orders(0), [false, true]);
        assert!(!glass.dark.get() && !glass.shared.get());
        assert_eq!(*glass.lights.borrow(), [("FAKE0001".to_owned(), true)]);
    });
}

#[test]
fn turn_screen_off_acts_on_a_running_mirror_and_is_saved() {
    run(one(), |s| async move {
        // Nothing runs: only the next start hears of it.
        s.c.set_screen_off(true);
        assert!(s.c.screen_off() && s.world.panel.saved.get());
        s.c.set_screen_off(false);
        assert!(!s.c.screen_off() && !s.world.panel.saved.get());
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        assert!(s.panel_orders(0).is_empty());
        s.c.set_screen_off(true);
        assert!(s.c.screen_off() && s.world.panel.saved.get());
        until("dark", || s.outcomes() == [Outcome::TurnedOff]).await;
        assert_eq!(s.panel_orders(0), [false]);
        assert_eq!(s.servers(0).len(), 1, "the same view goes on");
        // The switch shows the real panel, whatever switched it, and a repeat changes nothing.
        s.c.set_screen_off(true);
        s.c.press(Control::ScreenOff);
        assert!(!s.c.screen_off() && s.world.panel.saved.get());
        until("lit", || s.outcomes() == [Outcome::TurnedOff, Outcome::TurnedOn]).await;
        assert_eq!(s.panel_orders(0), [false, true]);
    });
}

#[test]
fn a_view_that_ends_leaves_the_phone_lit() {
    run(one(), |s| async move {
        let glass = &s.world.panel;
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.press(Control::ScreenOff);
        until("confirmed", || !s.outcomes().is_empty()).await;
        let world = Rc::clone(&s.world);
        s.c.stop();
        assert!(glass.lights.borrow().is_empty(), "the server first leaves the phone");
        until("lit", || !glass.dark.get()).await;
        assert!(world.phones.borrow()[0].leftovers().is_empty());
        assert_eq!(*glass.lights.borrow(), [("FAKE0001".to_owned(), true)]);
        // Lit as far as Conduit knows; the phone may still be asleep.
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.stop();
        until("looked after", || glass.lights.borrow().len() == 2).await;
    });
}

#[test]
fn a_phone_that_does_not_confirm_is_asked_twice_then_lit() {
    run(vec![FakeConfig { reports_panel: false, ..FakeConfig::default() }], |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.press(Control::ScreenOff);
        until("given up", || s.outcomes() == [Outcome::OffFailed]).await;
        until("asked", || s.panel_orders(0) == [false, false, true]).await;
        until("lit", || !s.world.panel.dark.get()).await;
        assert!(!s.c.model().toggles.screen_off);
    });
}

#[test]
fn a_view_that_connects_again_keeps_the_panel_dark() {
    run(one(), |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.press(Control::ScreenOff);
        until("dark", || s.outcomes().len() == 1).await;
        s.c.edit_quality(QualityEdit::Fps(30));
        until("dark again", || s.servers(0).len() == 2 && s.outcomes().len() == 2).await;
        assert!(s.c.model().toggles.screen_off && s.world.panel.dark.get());
        assert_eq!(s.panel_orders(0), [false, false]);
        // A new view starts lit.
        s.c.stop();
        until("lit", || !s.world.panel.dark.get()).await;
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        pause(150).await;
        assert!(!s.c.model().toggles.screen_off);
    });
}

#[test]
fn a_lost_phone_is_lit_when_it_is_back() {
    run(one(), |s| async move {
        let glass = &s.world.panel;
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.press(Control::ScreenOff);
        until("dark", || s.outcomes().len() == 1).await;
        glass.broken.set(true);
        s.world.route.set(None);
        s.world.phones.borrow()[0].unplug();
        s.phase("over", |p| matches!(p, Phase::Ended(_))).await;
        until("tried", || !glass.lights.borrow().is_empty()).await;
        pause(50).await;
        assert!(glass.dark.get() && s.c.panel().lit().is_some());
        s.c.panel().recover_if_needed();
        assert_eq!(glass.lights.borrow().len(), 1, "it is not in reach");
        glass.broken.set(false);
        s.route(Some(0));
        s.c.panel().recover_if_needed();
        // A sleeping phone lights by itself when it is next woken.
        assert_eq!(glass.lights.borrow().last().map(|l| l.1), Some(false));
        until("lit", || !glass.dark.get()).await;
        assert!(s.c.panel().lit().is_none());
        s.c.panel().recover_if_needed();
        assert_eq!(glass.lights.borrow().len(), 2);
    });
}

#[test]
fn a_display_that_was_off_by_command_comes_back_that_way() {
    run(one(), |s| async move {
        s.world.panel.by_command.set(true);
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        assert!(s.c.toggle_screen_off());
        assert!(!s.world.panel.by_command.get());
        pause(50).await;
        assert!(s.panel_orders(0).is_empty());
        s.c.toggle_screen_off();
        until("then the panel", || s.panel_orders(0) == [false]).await;
    });
}

#[test]
fn closing_the_app_lights_a_dark_panel_first() {
    run(one(), |s| async move {
        assert!(s.c.panel().close().is_none(), "nothing runs");
    });
    run(one(), |s| async move {
        s.c.start(StageMode::Screen);
        s.live_over(RouteKind::Usb).await;
        s.c.press(Control::ScreenOff);
        until("dark", || s.outcomes().len() == 1).await;
        assert_eq!(s.c.panel().close().map(|p| p.as_str().to_owned()).as_deref(), Some("FAKE0001"));
        until("told", || s.panel_orders(0) == [false, true]).await;
        s.c.session().stop().await;
        pause(100).await;
        assert!(s.world.panel.lights.borrow().is_empty(), "the caller lights it");
    });
}

// ---- The double-tap on the phone's home screen --------------------------------------------------------

async fn at_home(s: &Setup) -> (Rc<Home>, Rc<DoubleTap>) {
    let home = Rc::new(Home::default());
    home.vivo.set(true);
    let d = DoubleTap::new(Rc::clone(s.c.panel()), Rc::clone(s.c.session()), home.clone());
    s.c.start(StageMode::Screen);
    s.live_over(RouteKind::Usb).await;
    until("held", || home.hear.borrow().is_some() && !home.load().is_empty()).await;
    pause(50).await;
    (home, d)
}

#[test]
fn a_double_tap_at_home_switches_only_the_panel() {
    run(one(), |s| async move {
        let (home, d) = at_home(&s).await;
        // On the glass: the phone has checked already that home is in front.
        home.says("TAP2");
        assert!(s.c.panel().is_off());
        until("dark", || s.outcomes() == [Outcome::TurnedOff]).await;
        home.says("WAKE");
        until("lit", || !s.world.panel.dark.get()).await;
        assert_eq!(home.checks.get(), 0);
        // In the mirror: only at home, asked once for one gesture.
        home.in_app.set(true);
        d.double_clicked();
        d.double_clicked();
        pause(80).await;
        assert!(!s.c.panel().is_off() && home.checks.get() == 1);
        home.in_app.set(false);
        d.double_clicked();
        until("dark by a click", || s.c.panel().is_off()).await;
        until("confirmed", || s.outcomes().len() == 3).await;
        d.double_clicked();
        until("lit by a click", || !s.c.panel().is_off()).await;
        until("told", || s.panel_orders(0) == [false, true, false, true]).await;
        // The view ends: vivo's own gesture is back.
        s.c.stop();
        until("given back", || home.load().is_empty()).await;
    });
}

#[test]
fn a_display_that_is_off_by_command_is_not_touched() {
    run(one(), |s| async move {
        let (home, d) = at_home(&s).await;
        home.off_by_command.set(true);
        home.says("TAP2");
        d.double_clicked();
        pause(80).await;
        assert!(!s.c.panel().is_off() && home.checks.get() == 0 && s.panel_orders(0).is_empty());
        // Quitting: this computer makes sure of the setting itself.
        assert_eq!(d.close().map(|p| p.as_str().to_owned()).as_deref(), Some("FAKE0001"));
        home.says("TAP2");
        assert!(!s.c.panel().is_off() && d.close().is_none());
    });
}

/// Every other brand: nothing to hold, but the phone says when its home screen is in front.
async fn at_any_home(s: &Setup) -> (Rc<Home>, Rc<DoubleTap>, Rc<RefCell<Vec<String>>>) {
    let home = Rc::new(Home::default());
    let d = DoubleTap::new(Rc::clone(s.c.panel()), Rc::clone(s.c.session()), home.clone());
    let told = Rc::new(RefCell::new(Vec::new()));
    let t = Rc::clone(&told);
    d.set_say(move |text| t.borrow_mut().push(text.to_owned()));
    s.c.start(StageMode::Screen);
    s.live_over(RouteKind::Usb).await;
    until("watched", || home.front.borrow().is_some()).await;
    pause(50).await;
    (home, d, told)
}

#[test]
fn a_double_click_at_home_switches_the_panel_of_every_phone() {
    run(one(), |s| async move {
        let (home, d, told) = at_any_home(&s).await;
        // Not known yet: the launcher got both clicks and may be locking the phone.
        assert_eq!(d.front(), None);
        d.double_clicked();
        pause(80).await;
        assert!(!s.c.panel().is_off() && home.checks.get() == 0);
        home.shows("HOME");
        assert_eq!(d.front(), Some(PhoneFront::Home));
        d.double_clicked();
        until("dark", || s.outcomes() == [Outcome::TurnedOff]).await;
        d.double_clicked();
        until("lit", || !s.world.panel.dark.get()).await;
        assert!(home.load().is_empty() && told.borrow().is_empty());
        // The view ends: what the phone shows is not known any more.
        s.c.stop();
        until("over", || d.front().is_none()).await;
    });
}

#[test]
fn a_lock_by_the_home_screen_is_undone_or_explained_once() {
    run(one(), |s| async move {
        let (home, d, told) = at_any_home(&s).await;
        home.shows("HOME");
        home.shows("SLEPT");
        until("dark instead", || s.outcomes() == [Outcome::TurnedOff]).await;
        home.shows("HOME");
        // Again on the dark glass: it is to be lit, and waking did that.
        home.shows("SLEPT");
        until("lit", || !s.c.panel().is_off()).await;
        assert!(told.borrow().is_empty());
        home.pin.set(true);
        for _ in 0..2 {
            home.shows("HOME");
            home.shows("SLEPT");
            let n = told.borrow().len();
            until("told", || told.borrow().len() > n).await;
        }
        assert!(!s.c.panel().is_off());
        assert_eq!(*told.borrow(), [conduit_scrcpy::front::LOCKED_AND_WHY, conduit_scrcpy::front::LOCKED]);
        assert!(d.front().is_some_and(PhoneFront::is_asleep));
    });
}

#[test]
fn a_page_that_hides_itself_is_explained_once() {
    run(one(), |s| async move {
        let (home, d, told) = at_any_home(&s).await;
        for _ in 0..2 {
            home.shows("HIDDEN");
            home.shows("AWAY");
        }
        assert_eq!(*told.borrow(), [conduit_scrcpy::front::HIDDEN]);
        assert_eq!((d.front(), home.dismissed.get()), (Some(PhoneFront::Other), 0));
    });
}

#[test]
fn a_sleeping_phone_is_told_and_woken_by_a_click() {
    run(one(), |s| async move {
        let (home, d, told) = at_any_home(&s).await;
        home.shows("HOME");
        d.double_clicked();
        until("dark", || s.outcomes() == [Outcome::TurnedOff]).await;
        home.shows("ASLEEP");
        assert_eq!(*told.borrow(), [conduit_scrcpy::front::ASLEEP]);
        d.woke_phone();
        assert_eq!(home.dismissed.get(), 1);
        until("lit", || !s.c.panel().is_off()).await;
        // It wants its PIN: said once, and again after the next click that wakes it.
        for _ in 0..2 {
            home.shows("LOCKED");
            home.shows("AWAY");
        }
        assert_eq!((told.borrow().len(), home.dismissed.get()), (2, 2));
        d.woke_phone();
        home.shows("LOCKED");
        use conduit_scrcpy::front::{ASLEEP, PIN};
        assert_eq!(*told.borrow(), [ASLEEP, PIN, PIN]);
    });
}
