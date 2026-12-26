//! Whole sessions against the fake phone: the real adb wrapper runs a fake `adb` program, and the real
//! sockets talk to a server in this process.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use conduit_mirror::testing::{Behaviour, Clip, FakeConfig, FakePhone};
use conduit_mirror::find_software_encoder;
use conduit_mirror::{
    AudioChoice, AudioCodec, AudioPacket, ControlMessage, EndReason, KeyAction, MirrorError, MirrorSession,
    MirrorSink, NewDisplay, ServerInstall, SessionOptions, VideoCodec, VideoPacket, VideoSize, VideoSource,
    VirtualDisplayInfo,
};
use zeroize::Zeroizing;

#[derive(Clone, Debug, PartialEq)]
enum Seen {
    VideoCodec(VideoCodec),
    Size(VideoSize),
    Video { config: bool, keyframe: bool, discontinuity: bool },
    AudioCodec(AudioCodec),
    Audio(usize),
    NoAudio,
    Display(VirtualDisplayInfo),
    Panel(bool),
    Clipboard(usize),
    Ack(u64),
    Ended(EndReason),
}

#[derive(Default)]
struct Recorder {
    seen: Mutex<Vec<Seen>>,
    /// While true, `video_packet` blocks like a decoder that hangs.
    blocked: Mutex<bool>,
    unblock: Condvar,
    panic_on_video: bool,
}

impl Recorder {
    fn push(&self, s: Seen) {
        self.seen.lock().unwrap().push(s);
    }

    fn all(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn block(&self, on: bool) {
        *self.blocked.lock().unwrap() = on;
        self.unblock.notify_all();
    }

    fn ended(&self) -> Vec<EndReason> {
        self.all().into_iter().filter_map(|s| if let Seen::Ended(r) = s { Some(r) } else { None }).collect()
    }
}

impl MirrorSink for Recorder {
    fn video_codec(&self, codec: VideoCodec) {
        self.push(Seen::VideoCodec(codec));
    }
    fn video_size(&self, size: VideoSize) {
        self.push(Seen::Size(size));
    }
    fn video_packet(&self, p: VideoPacket) {
        assert!(!self.panic_on_video, "deliberate test panic");
        let mut blocked = self.blocked.lock().unwrap();
        while *blocked {
            blocked = self.unblock.wait(blocked).unwrap();
        }
        drop(blocked);
        self.push(Seen::Video { config: p.config, keyframe: p.keyframe, discontinuity: p.discontinuity });
    }
    fn audio_codec(&self, codec: AudioCodec) {
        self.push(Seen::AudioCodec(codec));
    }
    fn audio_packet(&self, p: AudioPacket) {
        self.push(Seen::Audio(p.data.len()));
    }
    fn audio_unavailable(&self) {
        self.push(Seen::NoAudio);
    }
    fn display(&self, info: VirtualDisplayInfo) {
        self.push(Seen::Display(info));
    }
    fn panel(&self, on: bool) {
        self.push(Seen::Panel(on));
    }
    fn clipboard(&self, text: Zeroizing<String>) {
        self.push(Seen::Clipboard(text.len()));
    }
    fn clipboard_ack(&self, sequence: u64) {
        self.push(Seen::Ack(sequence));
    }
    fn uhid_output(&self, _id: u16, _data: &[u8]) {}
    fn ended(&self, reason: EndReason) {
        self.push(Seen::Ended(reason));
    }
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn connect(
    phone: &FakePhone,
    options: SessionOptions,
    sink: &Arc<Recorder>,
) -> Result<MirrorSession, MirrorError> {
    MirrorSession::connect(&phone.adb(), &phone.serial(), &phone.install()?, options, sink.clone()).await
}

fn size(width: u32, height: u32) -> VideoSize {
    VideoSize { width, height, client_resized: false }
}

fn frames(sink: &Recorder) -> usize {
    sink.all().iter().filter(|s| matches!(s, Seen::Video { config: false, .. })).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn connects_streams_and_cleans_up() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    assert_eq!(session.device_name(), "Demo Phone");
    until("pictures", || frames(&sink) >= 10).await;
    until("sound", || sink.all().iter().any(|s| matches!(s, Seen::Audio(_)))).await;

    let seen = sink.all();
    let video: Vec<_> = seen
        .iter()
        .filter(|s| matches!(s, Seen::VideoCodec(_) | Seen::Size(_) | Seen::Video { .. }))
        .take(4)
        .cloned()
        .collect();
    assert_eq!(
        video,
        [
            Seen::VideoCodec(VideoCodec::H264),
            Seen::Size(size(1080, 2400)),
            Seen::Video { config: true, keyframe: false, discontinuity: false },
            Seen::Video { config: false, keyframe: true, discontinuity: false },
        ]
    );
    // Uncompressed on the cable: 1024 frames of 16-bit stereo.
    assert!(seen.contains(&Seen::AudioCodec(AudioCodec::RawS16Le)) && seen.contains(&Seen::Audio(4096)));

    let control = session.control();
    let centre = control.position(0.5, 0.5).unwrap();
    assert_eq!((centre.x, centre.y, centre.width, centre.height), (540, 1200, 1080, 2400));
    control.tap_key(4, 0);
    let sequence = control.set_clipboard(Zeroizing::new("hello".into()), true).unwrap();
    until("the clipboard answer", || sink.all().contains(&Seen::Ack(sequence))).await;
    phone.copy_text("from the phone");
    until("the phone's clipboard", || sink.all().contains(&Seen::Clipboard(14))).await;
    let stats = session.stats();
    assert!(stats.video_frames >= 10 && stats.audio_packets > 0 && stats.dropped_frames == 0);

    // The forward goes as soon as the sockets are connected.
    until("the forward to go", || !phone.leftovers().contains(&"forward")).await;
    session.stop().await;
    assert_eq!(phone.leftovers(), [""; 0]);
    assert_eq!(sink.ended(), [EndReason::Stopped]);
    assert_eq!(sink.all().last(), Some(&Seen::Ended(EndReason::Stopped)));
    let received = phone.received();
    assert!(received.contains(&ControlMessage::Key { action: KeyAction::Down, keycode: 4, repeat: 0, meta: 0 }));
    // Controls of an ended session are harmless.
    control.tap_key(4, 0);

    // Hard rule 2: every device command names the phone; nothing else was called.
    let calls = phone.adb_calls();
    assert!(calls.len() >= 4, "{}", calls.len());
    assert!(calls.iter().all(|c| c.starts_with("-s FAKE0001 ")));
}

#[tokio::test(flavor = "multi_thread")]
async fn held_input_is_lifted_when_the_session_stops() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("a picture", || frames(&sink) > 0).await;
    let control = session.control();
    control.key(KeyAction::Down, 59, 0, 0);
    session.stop().await;
    let up = ControlMessage::Key { action: KeyAction::Up, keycode: 59, repeat: 0, meta: 0 };
    until("the release", || phone.received().contains(&up)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rotation_reaches_sink_and_input() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("a picture", || frames(&sink) > 0).await;
    phone.rotate();
    until("the new size", || sink.all().contains(&Seen::Size(size(2400, 1080)))).await;
    let p = session.control().position(1.0, 1.0).unwrap();
    assert_eq!((p.x, p.y, p.width, p.height), (2399, 1079, 2400, 1080));
    // The new stream starts with its configuration and a key frame.
    until("pictures after it", || {
        let seen = sink.all();
        let at = seen.iter().position(|s| *s == Seen::Size(size(2400, 1080))).unwrap();
        let after: Vec<_> = seen[at + 1..].iter().filter(|s| matches!(s, Seen::Video { .. })).take(2).collect();
        matches!(after[..], [Seen::Video { config: true, .. }, Seen::Video { keyframe: true, .. }])
    })
    .await;
    session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_viewer_drops_to_a_key_frame_and_never_stalls_the_phone() {
    let phone = FakePhone::start(FakeConfig { fps: 240, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("a picture", || frames(&sink) > 0).await;
    sink.block(true);
    until("the engine to give up on old pictures", || session.stats().dropped_frames > 0).await;
    // The socket is still read at full speed.
    let before = session.stats().video_frames;
    until("more pictures", || session.stats().video_frames > before + 100).await;
    // Other traffic doesn't wait for the video.
    let sequence = session.control().set_clipboard(Zeroizing::new("x".into()), false).unwrap();
    until("the clipboard answer", || sink.all().contains(&Seen::Ack(sequence))).await;
    let at = sink.all().len();
    sink.block(false);
    until("the picture to come back", || {
        sink.all()[at..].iter().any(|s| matches!(s, Seen::Video { keyframe: true, discontinuity: true, .. }))
    })
    .await;
    assert!(session.stats().video_resets > 0);
    assert!(phone.received().contains(&ControlMessage::ResetVideo));
    session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unplugging_is_told_apart_from_a_crash() {
    for (crash, status) in [(false, 0), (true, 1)] {
        let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
        let sink = Arc::new(Recorder::default());
        let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
        until("a picture", || frames(&sink) > 0).await;
        if crash {
            phone.crash(status);
        } else {
            phone.unplug();
        }
        until("the end", || !sink.ended().is_empty()).await;
        let expected = if crash { EndReason::ServerFailed(None) } else { EndReason::Disconnected };
        assert_eq!(sink.ended(), [expected]);
        assert!(session.control().set_clipboard(Zeroizing::new("x".into()), false).is_none());
        session.stop().await;
        assert_eq!(phone.leftovers(), [""; 0]);
        assert_eq!(sink.ended().len(), 1);
    }
}

/// "Off" and "on" count when the server says so, also when it was not asked.
#[tokio::test(flavor = "multi_thread")]
async fn the_server_tells_when_it_switched_the_panel() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let panel = |sink: &Recorder| -> Vec<bool> {
        sink.all().iter().filter_map(|s| if let Seen::Panel(on) = s { Some(*on) } else { None }).collect()
    };
    let session = connect(&phone, SessionOptions { screen_off: true, ..SessionOptions::default() }, &sink).await.unwrap();
    until("off at the start", || panel(&sink) == [false]).await;
    session.control().send(ControlMessage::DisplayPower(true));
    until("on again", || panel(&sink) == [false, true]).await;
    phone.panel_switched(false);
    until("by itself", || panel(&sink) == [false, true, false]).await;
    session.stop().await;
    assert_eq!((sink.ended(), phone.leftovers()), (vec![EndReason::Stopped], vec![]));
}

/// Over Wi-Fi the sound is compressed. A phone that can't do that says so, and gets uncompressed sound.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_sound_encoder_is_told_and_done_without() {
    let config = FakeConfig { behaviour: Behaviour::NoOpus, bridge: true, ..FakeConfig::default() };
    let phone = FakePhone::start(config).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("the end", || !sink.ended().is_empty()).await;
    assert_eq!(sink.ended(), [EndReason::SoundEncoderMissing]);
    session.stop().await;

    let sink = Arc::new(Recorder::default());
    let raw = SessionOptions { audio: AudioChoice::Codec(AudioCodec::RawS16Le), ..SessionOptions::default() };
    let session = connect(&phone, raw, &sink).await.unwrap();
    until("a picture", || frames(&sink) > 3).await;
    session.stop().await;
    assert_eq!(sink.ended(), [EndReason::Stopped]);
}

/// The video chip of the phone does not work: the session says so at once, and Android's own encoder does it.
#[tokio::test(flavor = "multi_thread")]
async fn a_broken_encoder_is_told_and_replaced() {
    let phone = FakePhone::start(FakeConfig { behaviour: Behaviour::BrokenEncoder, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("the end", || !sink.ended().is_empty()).await;
    assert_eq!(sink.ended(), [EndReason::EncoderFailed]);
    assert_eq!(frames(&sink), 0);
    session.stop().await;
    assert_eq!(phone.leftovers(), Vec::<&str>::new());

    let name = find_software_encoder(&phone.adb(), &phone.serial(), &phone.install().unwrap()).await.unwrap();
    assert_eq!(name.as_deref(), Some("OMX.google.h264.encoder"));
    assert_eq!(phone.leftovers(), Vec::<&str>::new());
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions { software_encoder: name, ..SessionOptions::default() }, &sink).await.unwrap();
    until("a picture", || frames(&sink) > 3).await;
    session.stop().await;
    assert_eq!(sink.ended(), [EndReason::Stopped]);
}

#[tokio::test(flavor = "multi_thread")]
async fn virtual_display_is_reported_and_resizable() {
    let phone = FakePhone::start(FakeConfig {
        clips: vec![Clip::synthetic(1920, 1080)],
        bridge: true,
        ..FakeConfig::default()
    })
    .await
    .unwrap();
    let sink = Arc::new(Recorder::default());
    let options = SessionOptions {
        source: VideoSource::NewDisplay(NewDisplay {
            size: Some((1920, 1080)),
            dpi: Some(160),
            flexible: true,
            start_app: Some("com.example.app".into()),
            ..NewDisplay::default()
        }),
        screen_off: true,
        ..SessionOptions::default()
    };
    let session = connect(&phone, options, &sink).await.unwrap();
    let display = session.wait_display(Duration::from_secs(5)).await.unwrap();
    assert_eq!(session.display(), Some(display));
    until("the display", || sink.all().contains(&Seen::Display(display))).await;
    until("Opus over Wi-Fi", || sink.all().contains(&Seen::AudioCodec(AudioCodec::Opus))).await;
    until("a picture", || frames(&sink) > 0).await;
    session.control().resize_display(1280, 720);
    let resized = VideoSize { width: 1280, height: 720, client_resized: true };
    until("the new size", || sink.all().contains(&Seen::Size(resized))).await;
    let received = phone.received();
    assert!(received.contains(&ControlMessage::StartApp("com.example.app".into())));
    assert!(received.contains(&ControlMessage::DisplayPower(false)));
    session.stop().await;
    assert_eq!(phone.leftovers(), [""; 0]);
    assert!(phone.adb_calls().iter().all(|c| c.starts_with("-s 127.0.0.1:40001 ")));
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_is_optional() {
    // The phone can't capture sound: the picture goes on.
    let phone = FakePhone::start(FakeConfig { audio: false, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("the news", || sink.all().contains(&Seen::NoAudio)).await;
    let n = frames(&sink);
    until("more pictures", || frames(&sink) > n + 5).await;
    session.stop().await;

    // Not asked for: no third socket and no callbacks.
    let sink = Arc::new(Recorder::default());
    let options = SessionOptions { audio: AudioChoice::Off, ..SessionOptions::default() };
    let session = connect(&phone, options, &sink).await.unwrap();
    until("pictures", || frames(&sink) > 5).await;
    assert!(!sink.all().iter().any(|s| matches!(s, Seen::NoAudio | Seen::Audio(_) | Seen::AudioCodec(_))));
    session.stop().await;
    assert_eq!(phone.sessions(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_alone_needs_one_socket_and_cleans_up() {
    for bridge in [false, true] {
        let phone = FakePhone::start(FakeConfig { bridge, ..FakeConfig::default() }).await.unwrap();
        let sink = Arc::new(Recorder::default());
        let session = connect(&phone, SessionOptions::sound_alone(), &sink).await.unwrap();
        assert_eq!(session.device_name(), "Demo Phone");
        until("sound", || sink.all().iter().filter(|s| matches!(s, Seen::Audio(_))).count() > 5).await;
        assert!(sink.all().iter().all(|s| matches!(s, Seen::AudioCodec(AudioCodec::RawS16Le) | Seen::Audio(4096))));
        session.stop().await;
        assert_eq!(sink.ended(), [EndReason::Stopped]);
        assert_eq!(phone.leftovers(), [""; 0]);
        assert_eq!(phone.received(), []);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_alone_ends_with_the_sound() {
    // The phone can't capture sound: nothing is left to go on with.
    let phone = FakePhone::start(FakeConfig { audio: false, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let _session = connect(&phone, SessionOptions::sound_alone(), &sink).await.unwrap();
    until("the end", || !sink.ended().is_empty()).await;
    assert_eq!(sink.all(), [Seen::NoAudio, Seen::Ended(EndReason::ServerFailed(None))]);
    until("a clean phone", || phone.leftovers().is_empty()).await;

    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    for (pulled, reason) in [(true, EndReason::Disconnected), (false, EndReason::ServerFailed(None))] {
        let sink = Arc::new(Recorder::default());
        let _session = connect(&phone, SessionOptions::sound_alone(), &sink).await.unwrap();
        until("sound", || sink.all().iter().any(|s| matches!(s, Seen::Audio(_)))).await;
        if pulled {
            phone.unplug();
        } else {
            phone.crash(1);
        }
        until("the end", || !sink.ended().is_empty()).await;
        assert_eq!(sink.ended(), [reason]);
        until("a clean phone", || phone.leftovers().is_empty()).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_for_a_slow_server() {
    let delay = Duration::from_millis(600);
    let phone = FakePhone::start(FakeConfig { start_delay: delay, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let started = Instant::now();
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    assert!(started.elapsed() >= delay);
    session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn gives_up_and_cleans_up_when_the_server_never_answers() {
    let phone =
        FakePhone::start(FakeConfig { behaviour: Behaviour::NeverListens, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let options = SessionOptions { connect_timeout: Duration::from_millis(500), ..SessionOptions::default() };
    let e = connect(&phone, options, &sink).await.unwrap_err();
    assert!(matches!(e, MirrorError::Timeout), "{e:?}");
    // `server` stays: the fake script can't be reached by the fake pkill; the call must have been made.
    assert!(!phone.leftovers().contains(&"jar") && !phone.leftovers().contains(&"forward"));
    assert!(phone.adb_calls().iter().any(|c| c.contains("pkill")));
    assert!(sink.all().is_empty(), "a failed start is reported by its error only");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_the_start_cleans_up() {
    let phone =
        FakePhone::start(FakeConfig { behaviour: Behaviour::NeverListens, ..FakeConfig::default() }).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let start = connect(&phone, SessionOptions::default(), &sink);
    assert!(tokio::time::timeout(Duration::from_millis(300), start).await.is_err());
    until("cleanup", || phone.adb_calls().iter().any(|c| c.contains("pkill"))).await;
    until("no leftovers", || !phone.leftovers().contains(&"jar") && !phone.leftovers().contains(&"forward")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_session_cleans_up() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    drop(session);
    until("the end", || sink.ended() == [EndReason::Stopped]).await;
    until("no leftovers", || phone.leftovers().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hung_server_is_ended_by_force() {
    let phone = FakePhone::start(FakeConfig { behaviour: Behaviour::IgnoresDisconnect, ..FakeConfig::default() })
        .await
        .unwrap();
    let sink = Arc::new(Recorder::default());
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    session.stop().await;
    assert!(phone.adb_calls().iter().any(|c| c.contains("pkill")));
}

#[tokio::test(flavor = "multi_thread")]
async fn version_problems_are_typed() {
    // The program is newer than the engine: refused before anything touches the phone.
    let phone = FakePhone::start(FakeConfig { scrcpy_version: "9.9".into(), ..FakeConfig::default() }).await.unwrap();
    let e = ServerInstall::discover(phone.scrcpy()).await.unwrap_err();
    assert!(matches!(&e, MirrorError::Unsupported { version } if version == "9.9"), "{e:?}");
    assert!(e.should_use_external_window());
    assert!(phone.adb_calls().is_empty());

    // The server file belongs to another release than the program.
    let phone = FakePhone::start(FakeConfig {
        behaviour: Behaviour::ExitsAtStart {
            status: 1,
            stderr: "[server] ERROR: The server version (5.0) does not match the client (5.1)".into(),
        },
        ..FakeConfig::default()
    })
    .await
    .unwrap();
    let sink = Arc::new(Recorder::default());
    let e = connect(&phone, SessionOptions::default(), &sink).await.unwrap_err();
    assert!(matches!(e, MirrorError::VersionMismatch), "{e:?}");
    // The scrcpy window would push the same file and fail the same way.
    assert!(!e.should_use_external_window());
    assert_eq!(phone.leftovers(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panicking_viewer_ends_only_its_session() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let sink = Arc::new(Recorder { panic_on_video: true, ..Recorder::default() });
    let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
    until("the end", || sink.ended() == [EndReason::SinkFailed]).await;
    session.stop().await;
    assert_eq!(phone.leftovers(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_can_follow_each_other_at_once() {
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    for n in 1..=4 {
        let sink = Arc::new(Recorder::default());
        let session = connect(&phone, SessionOptions::default(), &sink).await.unwrap();
        until("a picture", || frames(&sink) > 0).await;
        session.stop().await;
        assert_eq!(phone.sessions(), n);
        assert_eq!(phone.leftovers(), [""; 0]);
    }
}

/// (type, button, Android meta state) of what the mouse helper got.
fn mouse(phone: &FakePhone) -> Vec<(u8, u8, u32)> {
    let meta = |r: &[u8; 24]| u32::from_be_bytes([r[12], r[13], r[14], r[15]]);
    phone.mouse_records().iter().map(|r| (r[0], r[1], meta(r))).collect()
}

fn injected(phone: &FakePhone) -> usize {
    phone.received().iter().filter(|m| matches!(m, ControlMessage::Touch { .. } | ControlMessage::Scroll { .. })).count()
}

async fn soon(what: &str, f: impl Fn() -> bool) {
    for _ in 0..1000 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("never: {what}");
}

fn with_true_mouse() -> SessionOptions {
    let d = NewDisplay { size: Some((1280, 720)), dpi: Some(160), ..NewDisplay::default() };
    SessionOptions { source: VideoSource::NewDisplay(d), audio: AudioChoice::Off, true_mouse: true, ..SessionOptions::default() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_true_mouse_takes_one_way_only() {
    if !conduit_mirror::true_mouse::is_built_in() {
        return;
    }
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let install = ServerInstall::discover(phone.scrcpy()).await.unwrap();
    let s = MirrorSession::connect(&phone.adb(), &phone.serial(), &install, with_true_mouse(), Arc::new(Recorder::default()))
        .await
        .unwrap();
    let c = s.control();
    soon("a picture and the helper", || c.is_true_mouse() && c.video_size().is_some()).await;
    let at = |x| c.position(x, 0.5).unwrap();
    c.set_mouse_meta(0x3000);
    c.mouse_button(true, at(0.1), 1, 1);
    soon("the press", || mouse(&phone).len() == 1).await;
    c.mouse_move(at(0.2), 1);
    c.mouse_button(false, at(0.2), 1, 0);
    c.set_mouse_meta(0);
    c.scroll(at(0.2), 0.0, 1.0, 0);
    soon("all of it", || mouse(&phone).len() == 4).await;
    assert_eq!(mouse(&phone), [(1, 1, 0x3000), (3, 0, 0x3000), (2, 1, 0x3000), (4, 0, 0)]);
    c.mouse_button(true, at(0.2), 1, 1);
    s.stop().await;
    assert_eq!(mouse(&phone)[4..], [(1, 1, 0), (6, 0, 0)], "a held button is let go");
    assert_eq!(injected(&phone), 0, "nothing went through scrcpy as well");
    assert_eq!(phone.leftovers(), Vec::<&str>::new());
    // For this display, by its serial, and without any socket of its own.
    let calls = phone.adb_calls();
    let started = calls.iter().find(|c| c.contains("io.conduit.mouse.Main")).unwrap();
    assert!(started.starts_with("-s ") && started.ends_with("display=7"), "{started}");
    assert_eq!(calls.iter().filter(|c| c.contains("forward tcp:0")).count(), 1, "scrcpy's");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_helper_the_mouse_goes_through_scrcpy() {
    let phone = FakePhone::start(FakeConfig { mouse_helper: false, ..FakeConfig::default() }).await.unwrap();
    let install = ServerInstall::discover(phone.scrcpy()).await.unwrap();
    let s = MirrorSession::connect(&phone.adb(), &phone.serial(), &install, with_true_mouse(), Arc::new(Recorder::default()))
        .await
        .unwrap();
    let c = s.control();
    soon("a picture", || c.video_size().is_some()).await;
    if conduit_mirror::true_mouse::is_built_in() {
        soon("the file is gone", || phone.adb_calls().iter().any(|c| c.contains("pkill -f 'conduit[.]mouse.Main"))).await;
    }
    let at = c.position(0.5, 0.5).unwrap();
    c.mouse_button(true, at, 1, 1);
    c.mouse_button(false, at, 1, 0);
    soon("a click", || injected(&phone) == 2).await;
    assert!(!c.is_true_mouse());
    s.stop().await;
    // Off: the phone never hears of it.
    let phone = FakePhone::start(FakeConfig::default()).await.unwrap();
    let options = SessionOptions { true_mouse: false, ..with_true_mouse() };
    let s = MirrorSession::connect(&phone.adb(), &phone.serial(), &install, options, Arc::new(Recorder::default())).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.stop().await;
    assert!(!phone.adb_calls().iter().any(|c| c.contains("conduit-mouse") || c.contains("conduit.mouse")));
}
