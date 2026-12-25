//! The controller with the engine's fake phone behind the full view and a scripted basic view.

use super::*;
use crate::embed::host::{Host, OnVideo, PushVideo, Route as AdbRoute, View};
use crate::video;
use conduit_mirror::testing::{FakeConfig, FakePhone};
use conduit_mirror::{AudioChoice, VideoCodec};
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
    notices: RefCell<Vec<String>>,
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
        None
    }
    fn toggle_recording(&self) {}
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
            notices: RefCell::default(),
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
        s.c.press(Control::ScreenOff);
        assert!(s.c.model().toggles.screen_off);
        until("the panel goes off", || {
            s.world.phones.borrow()[0].received().contains(&ControlMessage::DisplayPower(false))
        })
        .await;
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
        assert!(text.contains("scrcpy window") && text.len() > "The phone is open in a scrcpy window.".len());
        assert!(s.c.screen_running());
        // The user closes that window.
        s.world.external.set(false);
        s.c.follow();
        assert_eq!(s.c.phase(), Phase::Idle);
        s.world.prefers_external.set(true);
        s.c.start(StageMode::Screen);
        assert_eq!(s.c.phase(), Phase::Elsewhere("The phone is open in a scrcpy window.".into()));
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
