//! Whole sessions against the engine's fake phone: real adb wrapper, real sockets, a decoder that only
//! counts. The last test uses the real decoder and widget and needs a private Broadway display.

use super::super::host::ClipboardRules;
use super::*;
use conduit_mirror::testing::{Behaviour, Clip, FakeConfig, FakePhone};
use conduit_mirror::{ControlMessage, NewDisplay};
use std::collections::VecDeque;
use std::path::PathBuf;

/// A decoder that shows a "picture" as soon as a key frame came in.
struct FakeView {
    shared: Arc<FakeShared>,
}

#[derive(Default)]
struct FakeShared {
    /// `keep` of every new stream.
    begins: Mutex<Vec<bool>>,
    fresh: AtomicBool,
    shown: AtomicBool,
    units: AtomicU64,
}

const FORMAT: video::VideoFormat = video::VideoFormat { width: 1080, height: 2400, rotation: 0 };

impl View for FakeView {
    fn begin(&self, _codec: video::Codec, keep: bool) {
        lock(&self.shared.begins).push(keep);
        self.shared.units.store(0, Ordering::Relaxed);
        self.shared.fresh.store(true, Ordering::Relaxed);
        if !keep {
            self.shared.shown.store(false, Ordering::Relaxed);
        }
    }

    fn input(&self) -> super::super::host::PushVideo {
        let s = Arc::clone(&self.shared);
        Box::new(move |u| {
            if u.keyframe {
                s.shown.store(true, Ordering::Relaxed);
            }
            if u.config {
                // A new stream, maybe of another size.
                s.fresh.store(true, Ordering::Relaxed);
            }
            s.units.fetch_add(1, Ordering::Relaxed);
        })
    }

    fn paintable(&self) -> Option<gdk::Paintable> {
        None
    }

    fn format(&self) -> Option<video::VideoFormat> {
        self.shared.shown.load(Ordering::Relaxed).then_some(FORMAT)
    }

    fn snapshot(&self) -> Option<gdk::Texture> {
        None
    }

    fn stats(&self) -> video::Stats {
        video::Stats { dropped: 2, ..video::Stats::default() }
    }
}

pub(crate) struct TestHost {
    runtime: tokio::runtime::Handle,
    pub(crate) phones: RefCell<Vec<FakePhone>>,
    /// Indices into `phones`, best first.
    pub(crate) routes: RefCell<Vec<usize>>,
    view: Arc<FakeShared>,
    /// The real decoder instead of [`FakeView`].
    pub(crate) real_view: Cell<bool>,
    rules: Cell<ClipboardRules>,
    copied: RefCell<Vec<usize>>,
    pub sounds: Arc<Mutex<Vec<String>>>,
    /// The phone's sound plays from a stream of its own.
    sound_stream: Cell<bool>,
    pub(crate) game: GameHost,
    encoder: RefCell<Option<String>>,
}

/// What game mode asks its host.
#[derive(Default)]
pub(crate) struct GameHost {
    pub(crate) sdk: Cell<Option<u32>>,
    pub(crate) true_mouse: Cell<bool>,
    pub(crate) choices: RefCell<std::collections::HashMap<String, bool>>,
}

struct FakeSpeaker(Arc<Mutex<Vec<String>>>);

impl Speaker for FakeSpeaker {
    fn push(&self, data: Vec<u8>) {
        if !data.is_empty() && lock(&self.0).last().map(String::as_str) != Some("sound") {
            lock(&self.0).push("sound".into());
        }
    }
    fn set_muted(&self, muted: bool) {
        lock(&self.0).push(format!("muted {muted}"));
    }
    fn set_volume(&self, _volume: f64) {}
    fn failed(&self) -> bool {
        false
    }
}

impl Host for TestHost {
    fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }

    fn scrcpy(&self) -> Option<PathBuf> {
        self.phones.borrow().first().map(FakePhone::scrcpy)
    }

    fn routes(&self) -> Vec<Route> {
        let p = self.phones.borrow();
        self.routes.borrow().iter().map(|i| Route { adb: p[*i].adb(), serial: p[*i].serial() }).collect()
    }

    fn blocker(&self) -> Option<String> {
        self.routes.borrow().is_empty().then(|| "No phone".to_owned())
    }

    fn view(&self, codec: video::Codec, on_event: super::super::host::OnVideo) -> Rc<dyn View> {
        if self.real_view.get() {
            return Rc::new(video::Pipeline::new(codec, video::Options::from_env(), move |e| on_event(e)));
        }
        let shared = Arc::clone(&self.view);
        let weak = Arc::downgrade(&shared);
        glib::spawn_future_local(async move {
            while let Some(s) = weak.upgrade() {
                // Announce the first picture of each stream, like the pipeline.
                let first = s.units.load(Ordering::Relaxed) > 0 && s.shown.load(Ordering::Relaxed);
                if first && s.fresh.swap(false, Ordering::Relaxed) {
                    on_event(video::Event::Format(FORMAT));
                }
                drop(s);
                glib::timeout_future(Duration::from_millis(5)).await;
            }
        });
        Rc::new(FakeView { shared })
    }

    fn speaker(&self) -> SpeakerFactory {
        let log = Arc::clone(&self.sounds);
        Arc::new(move |f| {
            lock(&log).push(format!("{f:?}"));
            Ok(Box::new(FakeSpeaker(Arc::clone(&log))) as Box<dyn Speaker>)
        })
    }

    fn clipboard(&self) -> ClipboardRules {
        self.rules.get()
    }

    fn sound_has_a_stream(&self) -> bool {
        self.sound_stream.get()
    }

    fn phone_clipboard(&self, text: Zeroizing<String>) {
        self.copied.borrow_mut().push(text.len());
    }

    fn true_mouse(&self, _desktop: bool) -> bool {
        self.game.true_mouse.get()
    }

    fn software_encoder(&self) -> Option<String> {
        self.encoder.borrow().clone()
    }
    fn set_software_encoder(&self, name: Option<&str>) {
        *self.encoder.borrow_mut() = name.map(str::to_owned);
    }

    fn phone_sdk(&self) -> Option<u32> {
        self.game.sdk.get()
    }

    fn game_choice(&self, package: &str) -> Option<bool> {
        self.game.choices.borrow().get(package).copied()
    }

    fn set_game_choice(&self, package: &str, choice: Option<bool>) {
        let mut c = self.game.choices.borrow_mut();
        match choice {
            Some(v) => c.insert(package.to_owned(), v),
            None => c.remove(package),
        };
    }
}

/// A main context that stays for good, like the app's own: engine threads may still hold wakers of
/// its futures when a test is over, and those must not be dropped over there.
fn context() -> &'static glib::MainContext {
    Box::leak(Box::new(glib::MainContext::new()))
}

/// Runs `f` on a main context of its own, with a tokio runtime beside it.
pub(crate) fn run<F: Future<Output = ()>>(f: impl FnOnce(tokio::runtime::Handle) -> F) {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
    let context = context();
    let handle = runtime.handle().clone();
    context
        .with_thread_default(|| {
            context.block_on(async {
                let limit = glib::timeout_future(Duration::from_secs(60));
                let test = std::pin::pin!(f(handle));
                let done = futures_util::future::select(test, limit).await;
                assert!(matches!(done, futures_util::future::Either::Left(_)), "the test hangs");
            })
        })
        .expect("main context");
}

pub(crate) async fn host(runtime: &tokio::runtime::Handle, phones: Vec<FakeConfig>) -> Rc<TestHost> {
    let mut list = Vec::new();
    for c in phones {
        list.push(runtime.spawn(FakePhone::start(c)).await.expect("task").expect("fake phone"));
    }
    Rc::new(TestHost {
        runtime: runtime.clone(),
        routes: RefCell::new((0..list.len()).collect()),
        phones: RefCell::new(list),
        view: Arc::default(),
        real_view: Cell::default(),
        rules: Cell::default(),
        copied: RefCell::default(),
        sounds: Arc::default(),
        sound_stream: Cell::default(),
        game: GameHost::default(),
        encoder: RefCell::default(),
    })
}

/// A session that writes down its states.
fn session(h: &Rc<TestHost>) -> (Rc<Session>, Rc<RefCell<VecDeque<State>>>) {
    let s = Session::with_host(h.clone());
    let log: Rc<RefCell<VecDeque<State>>> = Rc::default();
    let (weak, l) = (Rc::downgrade(&s), Rc::clone(&log));
    s.connect_changed(move || {
        let Some(s) = weak.upgrade() else { return };
        if l.borrow().back() != Some(&s.state()) {
            l.borrow_mut().push_back(s.state());
        }
    });
    (s, log)
}

pub(crate) fn quiet() -> SessionOptions {
    SessionOptions { audio: AudioChoice::Off, ..SessionOptions::default() }
}

pub(crate) fn desktop() -> SessionOptions {
    let d = NewDisplay { size: Some((1280, 720)), dpi: Some(160), flexible: true, ..NewDisplay::default() };
    SessionOptions { source: VideoSource::NewDisplay(d), ..quiet() }
}

pub(crate) async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..2_000 {
        if f() {
            return;
        }
        glib::timeout_future(Duration::from_millis(5)).await;
    }
    panic!("never: {what}");
}

/// A server that never listened is killed. The fake's `pkill` has no effect on its own script, so
/// only the call can be seen.
fn cleaned_by_force(phone: &FakePhone) {
    assert!(phone.adb_calls().iter().any(|c| c.contains("pkill")));
    assert!(!phone.leftovers().contains(&"jar") && !phone.leftovers().contains(&"forward"));
}

async fn live(s: &Session) {
    until("live", || s.state() == State::Live).await;
}

#[test]
fn from_start_to_first_picture_and_clean_stop() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, log) = session(&h);
        assert_eq!(s.state(), State::Idle);
        s.start(quiet());
        assert_eq!(s.state(), State::Starting);
        live(&s).await;
        assert_eq!((s.format(), s.route()), (Some(FORMAT), Some(StreamRoute::Usb)));
        assert_eq!(s.device_name().as_deref(), Some("Demo Phone"));
        until("frames", || s.stats().engine.video_frames > 5).await;
        let stats = s.stats();
        assert_eq!(stats.dropped, stats.engine.dropped_frames + 2, "both counters");
        assert!(stats.live_for.is_some() && stats.restarts == 0);

        s.stop().await;
        // The moment `stop` resolves nothing is left: PC Mode restores the phone's settings now.
        assert_eq!(h.phones.borrow()[0].leftovers(), Vec::<&str>::new());
        assert_eq!(*log.borrow(), [State::Starting, State::Live, State::Ended(Ended::Stopped)]);
        assert!(s.control().is_none() && s.stats().route.is_none());
        s.stop().await;
        until("the decoder is freed", || s.format().is_none()).await;

        // The same session again.
        s.start(quiet());
        live(&s).await;
        assert_eq!(h.phones.borrow()[0].sessions(), 2);
        s.stop().await;
    });
}

#[test]
fn stop_while_starting_waits_for_the_cleanup_too() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig { start_delay: Duration::from_millis(400), ..FakeConfig::default() }]).await;
        let (s, _) = session(&h);
        s.start(quiet());
        until("the server is started", || h.phones.borrow()[0].leftovers().contains(&"server")).await;
        s.stop().await;
        cleaned_by_force(&h.phones.borrow()[0]);
        glib::timeout_future(Duration::from_millis(500)).await;
        assert_eq!(s.state(), State::Ended(Ended::Stopped), "nothing late");
        assert_eq!(h.phones.borrow()[0].sessions(), 0);
    });
}

#[test]
fn a_quality_restart_keeps_the_picture() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, log) = session(&h);
        s.start(quiet());
        live(&s).await;
        let had_picture = Rc::new(Cell::new(true));
        let (weak, had) = (Rc::downgrade(&s), Rc::clone(&had_picture));
        s.connect_changed(move || {
            if let Some(s) = weak.upgrade() {
                had.set(had.get() && s.format().is_some());
            }
        });
        let q = Quality { max_size: Some(1280), max_fps: Some(120), bit_rate: Some(20_000_000), codec: VideoCodec::H264 };
        s.set_quality(q);
        assert_eq!(s.state(), State::Reconnecting(Cause::Restart));
        // A slider: only the last value counts.
        s.set_quality(Quality { max_fps: Some(90), ..q });
        s.set_quality(Quality { max_fps: Some(90), ..q });
        live(&s).await;
        assert!(had_picture.get());
        assert!(lock(&h.view.begins).iter().all(|keep| *keep));
        assert_eq!(log.borrow().iter().filter(|s| **s == State::Live).count(), 2);
        let calls = h.phones.borrow()[0].adb_calls();
        let last = calls.iter().rev().find(|c| c.contains("CLASSPATH")).expect("a server start").clone();
        assert!(last.contains("max_size=1280") && last.contains("max_fps=90") && last.contains("video_bit_rate=20000000"));
        // One server at a time: the old one had left before the new one started.
        assert_eq!(s.stats().restarts, 2);
        s.stop().await;
        assert_eq!(h.phones.borrow()[0].leftovers(), Vec::<&str>::new());
    });
}

/// The phone's video chip does not work: Android's own encoder takes over without a word from the user, and
/// the next start uses it at once.
#[test]
fn a_broken_encoder_is_replaced() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig { behaviour: Behaviour::BrokenEncoder, ..FakeConfig::default() }]).await;
        let (s, _) = session(&h);
        s.start(quiet());
        live(&s).await;
        assert_eq!(h.encoder.borrow().as_deref(), Some("OMX.google.h264.encoder"));
        s.stop().await;
        let before = h.phones.borrow()[0].adb_calls().len();
        s.start(quiet());
        live(&s).await;
        let calls = h.phones.borrow()[0].adb_calls()[before..].join("\n");
        assert!(calls.contains("video_encoder=OMX.google.h264.encoder") && !calls.contains("list_encoders"));
        s.stop().await;
        assert_eq!(h.phones.borrow()[0].leftovers(), Vec::<&str>::new());
    });
}

/// A remembered encoder goes when the phone's side has no use for it, not with any failed start: trying the
/// broken one again costs seconds and restarts the phone's media service.
#[test]
fn a_remembered_encoder_outlives_a_bad_connection() {
    run(|rt| async move {
        let exits = |stderr: &str| FakeConfig {
            behaviour: Behaviour::ExitsAtStart { status: 1, stderr: stderr.into() },
            ..FakeConfig::default()
        };
        let gone = exits("[server] ERROR: Video encoder 'OMX.google.h264.encoder' for h264 not found");
        for (phone, reachable, kept) in
            [(FakeConfig::default(), false, true), (gone, true, false), (exits("Aborted"), true, true)]
        {
            let h = host(&rt, vec![phone]).await;
            h.set_software_encoder(Some("OMX.google.h264.encoder"));
            if !reachable {
                std::fs::remove_file(h.phones.borrow()[0].adb().path().as_path()).expect("the fake adb");
            }
            let (s, _) = session(&h);
            s.start(quiet());
            until("over", || !s.state().is_active()).await;
            assert!(matches!(s.state(), State::Ended(Ended::Failed(_))));
            assert_eq!(h.encoder.borrow().is_some(), kept);
        }
    });
}

#[test]
fn the_phone_turns() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, _) = session(&h);
        s.start(quiet());
        live(&s).await;
        let c = s.control().expect("control");
        assert_eq!(c.video_size().map(|v| (v.width, v.height)), Some((1080, 2400)));
        h.phones.borrow()[0].rotate();
        until("turned", || c.video_size().map(|v| (v.width, v.height)) == Some((2400, 1080))).await;
        assert_eq!(s.state(), State::Live, "no restart");
        // Events carry the new size at once, or Android would drop them.
        c.mouse_move(c.position(0.5, 0.25).expect("position"), 0);
        until("the event arrives", || {
            h.phones.borrow()[0].received().iter().any(|m| {
                matches!(m, ControlMessage::Touch { position, .. }
                    if (position.width, position.height, position.x, position.y) == (2400, 1080, 1200, 270))
            })
        })
        .await;
        s.stop().await;
    });
}

#[test]
fn another_phone_in_the_middle_of_a_start() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig { start_delay: Duration::from_millis(300), ..FakeConfig::default() }]).await;
        let (s, log) = session(&h);
        super::super::register(&s);
        s.start(quiet());
        until("the server is started", || h.phones.borrow()[0].leftovers().contains(&"server")).await;
        let left = super::super::leave_phone().expect("something runs");
        super::super::phone_changed();
        assert_eq!(s.state(), State::Ended(Ended::PhoneChanged));
        assert_eq!(super::super::activity(), (false, false));
        left.await;
        cleaned_by_force(&h.phones.borrow()[0]);
        // New routes don't bring it back.
        super::super::routes_changed();
        glib::timeout_future(Duration::from_millis(400)).await;
        assert_eq!(*log.borrow(), [State::Starting, State::Ended(Ended::PhoneChanged)]);
        assert!(super::super::leave_phone().is_none());
    });
}

#[test]
fn a_pc_mode_display_waits_for_its_owner_after_a_phone_switch() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, _) = session(&h);
        super::super::register(&s);
        s.start(desktop());
        live(&s).await;
        until("the display", || s.display().is_some()).await;
        let left = super::super::leave_phone().expect("something runs");
        super::super::phone_changed();
        assert_eq!(s.state(), State::Ended(Ended::PhoneChanged));
        glib::timeout_future(Duration::from_millis(150)).await;
        assert!(h.phones.borrow()[0].leftovers().contains(&"server"), "PC Mode closes its desktop first");
        s.stop().await;
        assert_eq!(h.phones.borrow()[0].leftovers(), Vec::<&str>::new());
        left.await;
        assert_eq!(s.state(), State::Ended(Ended::PhoneChanged));
    });
}

#[test]
fn cable_out_goes_on_over_the_bridge_and_back() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default(), FakeConfig { bridge: true, ..FakeConfig::default() }]).await;
        let (s, log) = session(&h);
        super::super::register(&s);
        s.start(quiet());
        live(&s).await;
        assert_eq!((s.route(), super::super::activity()), (Some(StreamRoute::Usb), (true, false)));
        // adb still lists the cable for a moment; the session must not wait for that.
        h.phones.borrow()[0].unplug();
        until("on the bridge", || s.state() == State::Live && s.route() == Some(StreamRoute::Bridge)).await;
        assert_eq!(super::super::activity(), (true, true), "the bridge stays armed");
        assert!(lock(&h.view.begins).iter().all(|keep| *keep));
        assert_eq!(
            *log.borrow(),
            [State::Starting, State::Live, State::Reconnecting(Cause::Lost), State::Live]
        );
        // The cable is back: moving is the caller's choice.
        assert!(s.better_route());
        s.restart();
        live(&s).await;
        assert_eq!(s.route(), Some(StreamRoute::Usb));

        // Both gone, then the same cable returns.
        h.routes.borrow_mut().clear();
        h.phones.borrow()[0].unplug();
        until("waiting", || s.state() == State::Reconnecting(Cause::Lost)).await;
        glib::timeout_future(Duration::from_millis(200)).await;
        assert_eq!(s.state(), State::Reconnecting(Cause::Lost));
        h.routes.borrow_mut().push(0);
        super::super::routes_changed();
        live(&s).await;
        // Gone for good.
        h.routes.borrow_mut().clear();
        h.phones.borrow()[0].unplug();
        until("over", || !s.state().is_active()).await;
        assert_eq!(s.state(), State::Ended(Ended::Disconnected));
    });
}

#[test]
fn retries_are_bounded() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default(), FakeConfig {
            behaviour: conduit_mirror::testing::Behaviour::ExitsAtStart { status: 1, stderr: "[server] ERROR: no".into() },
            ..FakeConfig::default()
        }])
        .await;
        *h.routes.borrow_mut() = vec![0];
        let (s, log) = session(&h);
        s.start(quiet());
        live(&s).await;
        *h.routes.borrow_mut() = vec![1];
        h.phones.borrow()[0].crash(1);
        until("over", || !s.state().is_active()).await;
        assert!(matches!(s.state(), State::Ended(Ended::Failed(_))));
        let starts = h.phones.borrow()[1].adb_calls().iter().filter(|c| c.contains("CLASSPATH")).count();
        assert_eq!(starts, RETRY_DELAYS.len());
        assert_eq!(log.borrow().len(), 4, "one Reconnecting, not one per try");
        // A first start that fails says so at once.
        s.start(quiet());
        until("over", || !s.state().is_active()).await;
        let starts = h.phones.borrow()[1].adb_calls().iter().filter(|c| c.contains("CLASSPATH")).count();
        assert_eq!(starts, RETRY_DELAYS.len() + 1);
    });
}

#[test]
fn an_unknown_scrcpy_asks_for_its_own_window() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig { scrcpy_version: "9.9".into(), ..FakeConfig::default() }]).await;
        let (s, _) = session(&h);
        s.start(quiet());
        until("over", || !s.state().is_active()).await;
        let State::Ended(e) = s.state() else { panic!("not ended") };
        assert!(e.use_scrcpy_window() && e.message().contains("9.9"));
        assert!(!h.phones.borrow()[0].adb_calls().iter().any(|c| c.contains("push")), "the phone was left alone");

        h.routes.borrow_mut().clear();
        s.start(quiet());
        assert_eq!(s.state(), State::Ended(Ended::Failed("No phone".into())));
    });
}

#[test]
fn a_flexible_display_takes_the_size_of_its_view() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, _) = session(&h);
        // The view had its layout before the start, and another one while the phone was busy.
        s.resize_display(1600, 900);
        s.start(desktop());
        s.resize_display(1500, 902);
        live(&s).await;
        let calls = h.phones.borrow()[0].adb_calls();
        assert!(calls.iter().any(|c| c.contains("new_display=1600x900/160") && c.contains("flex_display=true")));
        let size = |s: &Session| s.control().and_then(|c| c.video_size()).map(|v| (v.width, v.height));
        until("resized", || size(&s) == Some((1500, 902))).await;
        // A restart starts with the size of now.
        s.restart();
        live(&s).await;
        let calls = h.phones.borrow()[0].adb_calls();
        assert!(calls.iter().any(|c| c.contains("new_display=1500x902/160")));
        // Too small for a display.
        s.resize_display(10, 900);
        until("clamped", || size(&s) == Some((320, 900))).await;
        s.stop().await;
    });
}

// Two streams of the phone's sound are heard twice.
#[test]
fn beside_the_sounds_own_stream_a_picture_starts_without_it() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, _) = session(&h);
        assert_eq!(s.sound_use(), SoundUse::None);
        h.sound_stream.set(true);
        s.start(SessionOptions::default());
        assert_eq!(s.sound_use(), SoundUse::LeavesToStream);
        live(&s).await;
        assert!(lock(&h.sounds).is_empty());
        assert_eq!(s.recording_format_with_sound().await.map(|f| f.1), Some(None));

        // A recording keeps its sound.
        assert!(s.take_sound_back() && !s.take_sound_back());
        assert_eq!(s.sound_use(), SoundUse::Carries);
        live(&s).await;
        assert!(s.recording_format_with_sound().await.is_some_and(|f| f.1.is_some()));
        until("sound", || lock(&h.sounds).iter().any(|l| l == "sound")).await;
        s.stop().await;
        assert_eq!(s.sound_use(), SoundUse::None);

        h.sound_stream.set(false);
        s.start(SessionOptions::default());
        live(&s).await;
        assert_eq!(s.sound_use(), SoundUse::Carries);
        s.stop().await;
        // The user wants no sound: there is nothing to leave to the stream.
        h.sound_stream.set(true);
        s.start(quiet());
        live(&s).await;
        assert_eq!(s.sound_use(), SoundUse::None);
        s.stop().await;
    });
}

#[test]
fn sound_and_clipboard_follow_the_rules() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let (s, _) = session(&h);
        s.set_muted(true);
        h.rules.set(ClipboardRules { autosync: true, linked: true });
        s.start(SessionOptions::default());
        live(&s).await;
        until("sound", || lock(&h.sounds).iter().any(|l| l == "sound")).await;
        assert!(lock(&h.sounds)[0].starts_with("S16") && lock(&h.sounds)[1] == "muted true");
        s.set_muted(false);
        assert!(lock(&h.sounds).iter().any(|l| l == "muted false"));
        let calls = h.phones.borrow()[0].adb_calls();
        assert!(calls.iter().any(|c| c.contains("clipboard_autosync=false")), "Conduit's own link does it");

        h.rules.set(ClipboardRules { autosync: true, linked: false });
        s.restart();
        live(&s).await;
        h.phones.borrow()[0].copy_text("12345");
        until("copied", || !h.copied.borrow().is_empty()).await;
        assert_eq!(*h.copied.borrow(), [5]);
        assert!(!s.is_muted());
        s.stop().await;
    });
}

#[test]
fn quitting_needs_no_main_loop() {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
    let context = context();
    context
        .with_thread_default(|| {
            let (h, s) = context.block_on(async {
                let h = host(runtime.handle(), vec![FakeConfig::default()]).await;
                let (s, _) = session(&h);
                super::super::register(&s);
                s.start(quiet());
                live(&s).await;
                (h, s)
            });
            let all = super::super::stop_for_quit();
            runtime.block_on(all);
            assert_eq!(h.phones.borrow()[0].leftovers(), Vec::<&str>::new());
            drop(s);
        })
        .expect("main context");
}

fn clips() -> Vec<Clip> {
    let dir = PathBuf::from(std::env::var_os("CONDUIT_EMBED_CLIPS").expect("CONDUIT_EMBED_CLIPS: a directory"));
    [("1080x2400.h264", 1080, 2400), ("2400x1080.h264", 2400, 1080)]
        .into_iter()
        .map(|(f, w, h)| Clip::file(dir.join(f), VideoCodec::H264, w, h).expect("clip"))
        .collect()
}

/// The real decoder and the real widget in a window on a private Broadway display:
/// `CONDUIT_EMBED_CLIPS=<dir> GDK_BACKEND=broadway BROADWAY_DISPLAY=:N cargo test ... -- --ignored`.
#[test]
#[ignore = "needs a private Broadway display and clips"]
fn on_a_private_display() {
    use super::super::surface::{Surface, SurfaceOptions};
    use gtk::prelude::*;
    assert_eq!(std::env::var("GDK_BACKEND").as_deref(), Ok("broadway"), "never on the user's desktop");
    gtk::init().expect("display");
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("runtime");
    let rt = runtime.handle().clone();
    glib::MainContext::default().block_on(async move {
        let phone = rt.spawn(FakePhone::start(FakeConfig { clips: clips(), ..FakeConfig::default() }));
        let phone = phone.await.expect("task").expect("phone");
        let h = Rc::new(TestHost {
            runtime: rt,
            routes: RefCell::new(vec![0]),
            phones: RefCell::new(vec![phone]),
            view: Arc::default(),
            real_view: Cell::new(true),
            rules: Cell::default(),
            copied: RefCell::default(),
            sounds: Arc::default(),
        sound_stream: Cell::default(),
        game: GameHost::default(),
        encoder: RefCell::default(),
        });
        let (s, _) = session(&h);
        let view = Surface::new(&s, SurfaceOptions::mirror());
        let window = gtk::Window::builder().default_width(700).default_height(900).child(&view).build();
        window.present();
        until("laid out", || view.pixel_size().0 > 0).await;
        println!("view: {:?} pixels", view.pixel_size());
        let t0 = Instant::now();
        s.start(quiet());
        live(&s).await;
        println!("first picture after {:?}, {:?}", t0.elapsed(), s.stats().video.decoder);
        let p = view.placement();
        assert!((p.width / p.height - 0.45).abs() < 0.01 && p.x > 0.0, "{p:?}");
        let shot = s.snapshot().expect("snapshot");
        assert_eq!((shot.width(), shot.height()), (1080, 2400));
        // Without a browser Broadway paints no frames; draw as the window would.
        let draw = |name: &str| {
            view.allocate(700, 729, -1, None);
            let shot = gtk::Snapshot::new();
            window.snapshot_child(&view, &shot);
            let node = shot.to_node().expect("something is drawn");
            let renderer = gtk::gsk::CairoRenderer::new();
            renderer.realize(None::<&gdk::Surface>).expect("cairo");
            let t = renderer.render_texture(&node, None);
            renderer.unrealize();
            if let Some(dir) = std::env::var_os("CONDUIT_EMBED_OUT") {
                t.save_to_png(PathBuf::from(dir).join(name)).expect("png");
            }
            (t.width(), t.height())
        };
        println!("drawn: {:?}", draw("portrait.png"));
        until("counted", || {
            draw("portrait.png");
            s.stats().video.presented_fps > 1.0
        })
        .await;

        // Turn: the same paintable, another shape.
        let paintable = s.paintable();
        h.phones.borrow()[0].rotate();
        until("turned", || s.format().is_some_and(|f| f.width == 2400)).await;
        let p = view.placement();
        assert!((p.width / p.height - 2400.0 / 1080.0).abs() < 0.02 && p.y > 0.0, "{p:?}");
        assert_eq!(s.paintable(), paintable);
        draw("landscape.png");

        // Another quality: there is a picture all the time.
        s.set_quality(Quality { max_size: Some(1280), max_fps: Some(30), bit_rate: Some(4_000_000), codec: VideoCodec::H264 });
        let mut held = 0;
        while s.state() != State::Live {
            assert!(s.snapshot().is_some(), "the picture went away");
            if held == 1 {
                draw("held.png");
            }
            held += 1;
            glib::timeout_future(Duration::from_millis(5)).await;
        }
        assert!(held > 0);
        println!("restart done, held for {held} looks; {:?}", s.stats());
        s.stop().await;
        assert!(s.paintable().is_some(), "fades out");
        until("freed", || s.paintable().is_none()).await;
        window.destroy();

        // The sample for screenshots.
        let dir = PathBuf::from(std::env::var_os("CONDUIT_EMBED_CLIPS").expect("clips"));
        let clip = super::super::DemoClip {
            path: dir.join("1080x2400.h264"),
            codec: VideoCodec::H264,
            width: 1080,
            height: 2400,
        };
        let demo = Session::demo(h.runtime.clone(), &[clip], SessionOptions::default()).expect("demo");
        live(&demo).await;
        assert!(demo.snapshot().is_some());
        demo.stop().await;
    });
}
