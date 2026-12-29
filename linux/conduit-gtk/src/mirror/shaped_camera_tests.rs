//! The rules, and whole runs against the engine's fake phone.

use super::*;
use crate::embed::testing::{host, run, until, TestHost};
use conduit_mirror::testing::FakeConfig;
use conduit_mirror::ControlMessage;
use conduit_scrcpy::config::CameraAspectRatio;

struct App {
    wish: RefCell<Wish>,
    held: Cell<u16>,
    refused: RefCell<Vec<String>>,
    notices: RefCell<Vec<String>>,
    last: RefCell<Option<LastTake>>,
    dir: PathBuf,
    mic: Cell<bool>,
    took: Cell<u32>,
}

impl Around for App {
    fn wish(&self) -> Wish {
        self.wish.borrow().clone()
    }
    fn prepare(&self, _: bool) -> LocalFuture<'static, ()> {
        Box::pin(async {})
    }
    fn at_launch(&self) -> u16 {
        self.held.get()
    }
    fn held(&self) -> u16 {
        self.held.get()
    }
    fn sensors(&self) -> Option<(u16, u16)> {
        None
    }
    fn recording_place(&self) -> (PathBuf, RecordFormat) {
        (self.dir.clone(), RecordFormat::Mkv)
    }
    fn microphone(&self) -> bool {
        self.mic.get()
    }
    fn took(&self) {
        self.took.set(self.took.get() + 1);
    }
    fn notice(&self, text: &str) {
        self.notices.borrow_mut().push(text.to_owned());
    }
    fn keep_last(&self, take: LastTake) {
        *self.last.borrow_mut() = Some(take);
    }
    fn refused(&self, why: String) {
        self.refused.borrow_mut().push(why);
    }
    fn changed(&self) {}
}

impl App {
    fn new(name: &str) -> Rc<App> {
        let options = CameraOptions {
            facing: CameraFacing::Back,
            aspect_ratio: Some(CameraAspectRatio::SIXTEEN_BY_NINE),
            ..CameraOptions::default()
        };
        Rc::new(App {
            wish: RefCell::new(Wish { options, orientation: None }),
            held: Cell::new(0),
            refused: RefCell::default(),
            notices: RefCell::default(),
            last: RefCell::default(),
            dir: std::env::temp_dir().join(format!("conduit-shaped-{name}-{}", std::process::id())),
            mic: Cell::new(false),
            took: Cell::new(0),
        })
    }

    fn camera(self: &Rc<App>, h: &Rc<TestHost>) -> Rc<ShapedCamera> {
        let me: Weak<App> = Rc::downgrade(self);
        ShapedCamera::new(me, Session::with_host(h.clone()))
    }
}

/// The server's arguments of every start, as adb was given them.
fn starts(h: &TestHost) -> Vec<String> {
    h.phones.borrow()[0].adb_calls().into_iter().filter(|c| c.contains("video_source=camera")).collect()
}

async fn live(c: &ShapedCamera) {
    until("live", || c.phase() == TunnelPhase::Live && c.session.state() == State::Live).await;
}

#[test]
fn the_shape_is_left_out_only_with_a_reason() {
    let good = Reach { adb: true, sdk: Some(36), ..Reach::default() };
    assert_eq!(keeps_its_shape(&good), None);
    assert_eq!(keeps_its_shape(&Reach { sdk: None, ..good.clone() }), None, "an unknown phone is tried");
    assert_eq!(keeps_its_shape(&Reach { sdk: Some(31), ..good.clone() }), None);
    let why = |r: Reach| keeps_its_shape(&r).unwrap_or_default();
    assert!(why(Reach { sdk: Some(30), ..good.clone() }).contains("Android 12"));
    assert!(why(Reach { adb: false, ..good.clone() }).contains("cable"));
    assert!(why(Reach { webcam: true, ..good.clone() }).contains("webcam"));
    assert!(why(Reach { refused: Some("In use.".into()), ..good }).ends_with("In use."));
}

#[test]
fn it_starts_in_the_shape_and_upright() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let app = App::new("start");
        let c = app.camera(&h);
        assert_eq!(c.phase(), TunnelPhase::Off);
        c.start(Duration::ZERO);
        assert_eq!(c.phase(), TunnelPhase::Starting);
        live(&c).await;
        let first = starts(&h);
        assert_eq!(first.len(), 1);
        for word in ["camera_facing=back", "camera_ar=16:9", "capture_orientation=90", "clipboard_autosync=false", "audio=false"] {
            assert!(first[0].contains(word), "{word}");
        }
        // The phone is turned: the picture is turned here, the camera stays open.
        assert_eq!(c.turn(), 0);
        app.held.set(90);
        assert_eq!((c.turn(), starts(&h).len()), (90, 1));
        assert_eq!(c.quarter_further(), 270);
        c.stop().await;
        assert_eq!((c.phase(), c.turn(), c.ended()), (TunnelPhase::Off, 0, None));
        assert!(h.phones.borrow()[0].leftovers().is_empty());
    });
}

#[test]
fn the_light_is_live_and_a_lens_starts_it_again() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let app = App::new("light");
        let c = app.camera(&h);
        c.start(Duration::ZERO);
        live(&c).await;
        app.wish.borrow_mut().options.torch = true;
        c.follow();
        until("the light", || h.phones.borrow()[0].received().contains(&ControlMessage::CameraTorch(true))).await;
        assert_eq!(starts(&h).len(), 1);

        // Two changes in a row, one start; the light stays on in it and the last picture up.
        app.held.set(180);
        app.wish.borrow_mut().options.zoom = Some(1.5);
        c.follow();
        app.wish.borrow_mut().options.zoom = Some(2.0);
        c.follow();
        until("the second start", || starts(&h).len() == 2).await;
        assert_eq!(c.phase(), TunnelPhase::Live);
        live(&c).await;
        let again = &starts(&h)[1];
        assert!(again.contains("camera_zoom=2.00") && again.contains("camera_torch=true"));
        assert!(again.contains("capture_orientation=270"), "upright as the phone is held now");
        assert_eq!(c.turn(), 0);

        // A locked angle is the server's, however the phone is held.
        app.wish.borrow_mut().orientation = Some(90);
        c.follow();
        until("the third start", || starts(&h).len() == 3).await;
        live(&c).await;
        app.held.set(0);
        assert!(starts(&h)[2].contains("capture_orientation=90"));
        assert_eq!((c.turn(), c.quarter_further()), (0, 180));
        c.stop().await;
    });
}

#[test]
fn a_camera_that_never_showed_is_given_back() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        h.routes.borrow_mut().clear();
        let app = App::new("refused");
        let c = app.camera(&h);
        c.start(Duration::ZERO);
        until("refused", || !app.refused.borrow().is_empty()).await;
        assert_eq!(*app.refused.borrow(), ["No phone"]);
        assert_eq!((c.phase(), c.ended()), (TunnelPhase::Off, None));
        // Stopped before it began: nothing starts late.
        h.routes.borrow_mut().push(0);
        c.start(Duration::from_millis(50));
        drop(c.stop());
        glib::timeout_future(Duration::from_millis(150)).await;
        assert!(starts(&h).is_empty());
    });
}

#[cfg(feature = "wireless-video")]
#[test]
fn a_recording_keeps_its_picture() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let app = App::new("take");
        let c = app.camera(&h);
        c.start(Duration::ZERO);
        c.toggle_recording();
        assert!(c.recording_busy(), "from its first picture on");
        until("the recording", || c.is_recording()).await;
        app.wish.borrow_mut().options.facing = CameraFacing::Front;
        c.follow();
        glib::timeout_future(REST * 2).await;
        assert_eq!(starts(&h).len(), 1, "locked while recording");
        assert!(c.recording().is_some());
        c.toggle_recording();
        until("the file", || app.last.borrow().is_some() || !app.notices.borrow().is_empty()).await;
        // Now the other lens.
        until("the second start", || starts(&h).len() == 2).await;
        assert!(starts(&h)[1].contains("camera_facing=front"));
        c.stop().await;
        let _ = std::fs::remove_dir_all(&app.dir);
    });
}

#[test]
fn a_recording_is_silent_only_with_a_reason() {
    let good = Reach { adb: true, sdk: Some(36), ..Reach::default() };
    assert_eq!(stays_silent(&good), None);
    let why = |r: Reach| stays_silent(&r).unwrap_or_default();
    assert!(why(Reach { adb: false, ..good.clone() }).contains("cable"));
    assert!(why(Reach { sdk: Some(30), ..good.clone() }).contains("Android 12"));
    assert!(why(Reach { webcam: true, ..good.clone() }).contains("webcam"));
    assert!(why(Reach { refused: Some("In use.".into()), ..good }).ends_with("In use."));
    // The picture keeps the shape it has.
    let (wide, classic) = (CameraAspectRatio::SIXTEEN_BY_NINE, CameraAspectRatio::FOUR_BY_THREE);
    assert_eq!(shape_with_sound(Some(CameraAspectRatio::Sensor), Some((4.0, 3.0))), CameraAspectRatio::Sensor);
    assert_eq!(shape_with_sound(None, Some((1440.0, 1080.0))), classic);
    assert_eq!(shape_with_sound(None, Some((1080.0, 1440.0))), classic);
    for shown in [None, Some((1920.0, 1080.0)), Some((0.0, 0.0))] {
        assert_eq!(shape_with_sound(None, shown), wide);
    }
}

#[cfg(feature = "wireless-video")]
#[test]
fn the_microphone_is_open_only_for_a_recording() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig::default()]).await;
        let app = App::new("mic");
        app.mic.set(true);
        let c = app.camera(&h);
        c.start(Duration::ZERO);
        live(&c).await;
        assert!(starts(&h)[0].contains("audio=false"), "looking takes no microphone");
        c.toggle_recording();
        assert!(c.recording_busy() && !c.is_recording());
        until("the recording", || c.is_recording()).await;
        assert!(starts(&h).len() == 2 && starts(&h)[1].contains("audio_source=mic"));
        assert_eq!(c.session.recording_format().and_then(|f| f.1), Some(crate::wireless_video::recorder::Sound::S16));
        assert!(app.notices.borrow().is_empty(), "it has its sound");
        glib::timeout_future(Duration::from_millis(200)).await;
        assert!(h.sounds.lock().is_ok_and(|s| s.is_empty()), "it is not played here");
        assert_eq!(c.session.sound_use(), crate::features::phone_sound::SoundUse::None);
        c.toggle_recording();
        until("closed again", || starts(&h).len() == 3).await;
        assert!(starts(&h)[2].contains("audio=false"));
        assert_eq!(app.took.get(), 1);
        live(&c).await;
        // From the first picture on, with one start.
        c.stop().await;
        c.start(Duration::ZERO);
        c.record_when_live();
        until("the second recording", || c.is_recording()).await;
        assert!(starts(&h).len() == 4 && starts(&h)[3].contains("audio_source=mic"));
        c.stop().await;
        until("the end", || app.took.get() == 2).await;
        let _ = std::fs::remove_dir_all(&app.dir);
    });
}

#[cfg(feature = "wireless-video")]
#[test]
fn a_phone_that_keeps_its_microphone_is_recorded_without() {
    run(|rt| async move {
        let h = host(&rt, vec![FakeConfig { audio: false, ..FakeConfig::default() }]).await;
        let app = App::new("no-mic");
        app.mic.set(true);
        let c = app.camera(&h);
        c.start(Duration::ZERO);
        live(&c).await;
        c.toggle_recording();
        until("the recording", || c.is_recording()).await;
        assert!(app.notices.borrow().iter().any(|n| n.contains("without sound")));
        c.stop().await;
        until("the end", || app.took.get() == 1).await;
        let _ = std::fs::remove_dir_all(&app.dir);
    });
}

#[test]
fn a_picture_is_turned_clockwise() {
    // Two wide, one high, with a gap after the row.
    let src = [1, 1, 1, 1, 2, 2, 2, 2, 9, 9];
    let turn = |deg| turn_pixels(&src, 2, 1, 10, deg);
    assert_eq!(turn(0), (vec![1, 1, 1, 1, 2, 2, 2, 2], 2, 1));
    assert_eq!(turn(90), (vec![1, 1, 1, 1, 2, 2, 2, 2], 1, 2));
    assert_eq!(turn(180), (vec![2, 2, 2, 2, 1, 1, 1, 1], 2, 1));
    assert_eq!(turn(270), (vec![2, 2, 2, 2, 1, 1, 1, 1], 1, 2));
}
