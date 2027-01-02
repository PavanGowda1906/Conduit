//! What the Mirror stage shows ([`StageModel`]) and what the user can ask for ([`StageActions`]).
//! Plain data: the controller builds a model from its own state and hands it to
//! [`super::Stage::set_model`]; the widgets never look anything up themselves.
//!
//! Every value is optional where it can be unknown. An unknown value is left out of the view; it
//! is never replaced by a guess.

use super::input_map::{Scroll, Touch};
use crate::scrcpy_ui::prefs::CameraQuality;
use crate::scrcpy_ui::wireless;
use conduit_scrcpy::config::{MirrorOptions, Preset, VideoCodec};
use std::rc::Rc;

/// What the stage is showing: the phone's screen, or its camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StageMode {
    #[default]
    Screen,
    Camera,
}

/// Where the session of the chosen [`StageMode`] is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Phase {
    /// Nothing can start: no phone is reachable. `StageActions::connect_phone` is the next step.
    #[default]
    NoPhone,
    /// Ready to start.
    Idle,
    /// Asked for; no picture yet.
    Starting,
    /// Pictures arrive.
    Live,
    /// The link dropped and is being restored. The last picture stays, dimmed.
    Reconnecting,
    /// Shown somewhere else (a scrcpy window). The text says where.
    Elsewhere(String),
    /// Stopped by itself. The text is one sentence for the user.
    Ended(String),
}

impl Phase {
    /// A session exists (it can be stopped).
    pub fn is_running(&self) -> bool {
        matches!(self, Phase::Starting | Phase::Live | Phase::Reconnecting)
    }
}

/// How pictures reach this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteKind {
    Usb,
    /// scrcpy through the encrypted bridge.
    Wifi,
    /// The companion app's own H.264 stream through the paired tunnel (no adb needed).
    Companion,
}

/// The route, and when it holds something back: what, and the one step that improves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub kind: RouteKind,
    /// What carries it: "Cable", "Wi-Fi", "Ethernet".
    pub link: &'static str,
    /// One short sentence, e.g. "Taps and swipes only, no sound."
    pub limit: Option<String>,
    /// Label of the improving step (`StageActions::improve_route`), e.g. "Set up full Wi-Fi".
    pub step: Option<String>,
}

impl Route {
    pub fn usb() -> Route {
        Route { kind: RouteKind::Usb, link: "Cable", limit: None, step: None }
    }

    pub fn wifi() -> Route {
        Route { kind: RouteKind::Wifi, link: "Wi-Fi", limit: None, step: None }
    }

    /// The basic stream: what it lacks and how to get the full one.
    pub fn companion() -> Route {
        Route {
            kind: RouteKind::Companion,
            link: "Wi-Fi",
            limit: Some("Basic view: taps and swipes, no sound.".into()),
            step: Some("Set up the full view".into()),
        }
    }

    /// Names what carries the encrypted link; a cable keeps its own name.
    pub fn over(self, air: &'static str) -> Route {
        match self.kind {
            RouteKind::Usb => self,
            _ => Route { link: air, ..self },
        }
    }
}

/// Measured numbers of the running stream. `None` = not measured (not shown).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    /// Upright size of the received picture.
    pub size: Option<(u32, u32)>,
    pub fps: Option<f64>,
    pub mbps: Option<f64>,
    /// From receiving a picture to handing it to the display.
    pub delay_ms: Option<f64>,
}

/// Everything a rail button, a menu entry or a shortcut can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Back,
    Home,
    Recents,
    VolumeDown,
    VolumeUp,
    /// The phone's own panel, off while mirroring continues.
    ScreenOff,
    /// Screen: turn the phone. Camera: turn the picture.
    Rotate,
    /// Screen: screenshot. Camera: photo.
    Screenshot,
    Record,
    /// The keyboard types on the phone.
    Keyboard,
    /// The mouse is locked to the phone and turns the view in a game.
    GameMode,
    PopOut,
    FullScreen,
    Stop,
    /// Camera: next lens.
    Lens,
    Torch,
    /// Phone sound plays here.
    Sound,
    /// The phone stays awake while mirroring.
    StayAwake,
    /// The same picture in a separate scrcpy window.
    External,
}

impl Control {
    pub const ALL: [Control; 19] = [
        Control::Back, Control::Home, Control::Recents, Control::VolumeDown, Control::VolumeUp, Control::ScreenOff,
        Control::Rotate, Control::Screenshot, Control::Record, Control::Keyboard, Control::PopOut, Control::FullScreen,
        Control::Stop, Control::Lens, Control::Torch, Control::Sound, Control::StayAwake, Control::External,
        Control::GameMode,
    ];

    /// The name in `mode`; toggles name what pressing does (`on` = currently on).
    pub fn title(self, mode: StageMode, on: bool) -> &'static str {
        let camera = mode == StageMode::Camera;
        match (self, on) {
            (Control::Back, _) => "Back",
            (Control::Home, _) => "Home",
            (Control::Recents, _) => "Recent apps",
            (Control::VolumeDown, _) => "Volume down",
            (Control::VolumeUp, _) => "Volume up",
            (Control::ScreenOff, false) => "Turn the phone's screen off",
            (Control::ScreenOff, true) => "Turn the phone's screen on",
            (Control::Rotate, _) => if camera { "Turn the picture" } else { "Rotate" },
            (Control::Screenshot, _) => if camera { "Take a photo" } else { "Screenshot" },
            (Control::Record, false) => "Record",
            (Control::Record, true) => "Stop recording",
            (Control::Keyboard, false) => "Type on the phone",
            (Control::Keyboard, true) => "Stop typing on the phone",
            (Control::GameMode, false) => "Game mode: mouse and keyboard play on the phone",
            (Control::GameMode, true) => "Leave game mode",
            (Control::PopOut, false) => "Open in its own window",
            (Control::PopOut, true) => "Bring back into Conduit",
            (Control::FullScreen, false) => "Full screen",
            (Control::FullScreen, true) => "Leave full screen",
            (Control::Stop, _) => if camera { "Close the camera" } else { "Close the phone screen" },
            (Control::Lens, _) => "Switch camera",
            (Control::Torch, false) => "Light on",
            (Control::Torch, true) => "Light off",
            (Control::Sound, _) => "Phone sound here",
            (Control::StayAwake, _) => "Keep the phone awake",
            (Control::External, _) => "Open in a separate window",
        }
    }
}

/// What this route and phone can do. Everything is offered unless listed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Capabilities {
    hidden: Vec<Control>,
    blocked: Vec<(Control, String)>,
}

impl Capabilities {
    /// Leaves `c` out entirely (it makes no sense here).
    pub fn hide(mut self, c: Control) -> Capabilities {
        self.hidden.push(c);
        self
    }

    /// Shows `c` disabled, with the reason as its tooltip.
    pub fn block(mut self, c: Control, why: &str) -> Capabilities {
        self.blocked.push((c, why.to_owned()));
        self
    }

    pub fn offers(&self, c: Control) -> bool {
        !self.hidden.contains(&c)
    }

    pub fn why_blocked(&self, c: Control) -> Option<&str> {
        self.blocked.iter().find(|(b, _)| *b == c).map(|(_, w)| w.as_str())
    }

    pub fn allows(&self, c: Control) -> bool {
        self.offers(c) && self.why_blocked(c).is_none()
    }
}

/// States of the toggling controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Toggles {
    pub screen_off: bool,
    pub keyboard: bool,
    pub game: bool,
    pub popped_out: bool,
    pub full_screen: bool,
    pub torch: bool,
    pub sound: bool,
    pub stay_awake: bool,
    /// The measured numbers lie over the picture.
    pub stats: bool,
    /// Every key goes to the phone, the stage's own shortcuts too.
    pub capture: bool,
}

/// One entry of the options panel: a switch, or a button with its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opt {
    pub id: OptId,
    pub title: &'static str,
    /// The quiet second line; may be empty.
    pub detail: String,
    /// `None`: a button.
    pub on: Option<bool>,
}

/// The options that need no place of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptId {
    StartOnOpen,
    ScreenOffAtStart,
    /// The mouse is a mouse for the phone's apps, not a finger.
    TrueMouse,
    /// Always use scrcpy's own window for this mode.
    PreferExternal,
    Microphone,
    CameraWindow,
    RecordMkv,
    RecordFolder,
    OpenFolder,
}

/// A recording in progress.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Recording {
    pub seconds: f64,
    pub bytes: u64,
}

/// Stream settings (saved ones; the running stream's numbers are [`Stats`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Quality {
    /// `None`: the user changed a value of the preset ("Custom").
    pub preset: Option<Preset>,
    pub fps: u32,
    /// As many pictures as the phone shows, instead of `fps`.
    pub auto_fps: bool,
    /// The longest side; `None` is the phone's own size.
    pub max_size: Option<u32>,
    pub mbps: u32,
    pub codec: VideoCodec,
    /// What the frame-rate choice offers.
    pub fps_choices: Vec<u32>,
    pub mbps_range: (u32, u32),
    /// The codec can be chosen (the phone and this computer do both).
    pub codec_choice: bool,
    pub camera: CameraQuality,
    /// The stored preset, whatever else was changed, and whether the codec was.
    pub saved: Preset,
    pub own_codec: bool,
    /// One sentence about when changes apply or what the route caps, if there is something to say.
    pub note: Option<String>,
}

impl Default for Quality {
    fn default() -> Self {
        Quality {
            preset: Some(Preset::Balanced),
            fps: 60,
            auto_fps: false,
            max_size: Some(1920),
            mbps: 8,
            codec: VideoCodec::H264,
            fps_choices: vec![30, 60, 90, 120],
            mbps_range: (1, 40),
            codec_choice: true,
            camera: CameraQuality::default(),
            saved: Preset::Balanced,
            own_codec: false,
            note: None,
        }
    }
}

impl Quality {
    /// The short name on the chip.
    pub fn title(&self, mode: StageMode) -> &'static str {
        match mode {
            StageMode::Camera => self.camera.title(),
            StageMode::Screen => self.preset.map_or("Custom", |p| p.title()),
        }
    }
}

/// `"1920 px · 60 fps · 8 Mbit/s"`: what a preset asks for.
pub fn preset_detail(p: Preset) -> String {
    let o = MirrorOptions::preset(p);
    let size = o.max_size.map_or("Full size".to_owned(), |s| format!("{s} px"));
    format!("{size} · {} fps · {} Mbit/s", o.max_fps.unwrap_or(60), o.bit_rate.unwrap_or(0) / 1_000_000)
}

/// The same for a camera quality.
pub fn camera_detail(q: CameraQuality) -> String {
    format!("{} px · {} Mbit/s", q.max_edge(), q.bitrate_bps() / 1_000_000)
}

/// What the picture should be best at: the four names of the new look, each a set of real values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Good everywhere; over Wi-Fi the size follows the connection.
    Automatic,
    /// The phone's own size, more data for each picture.
    Sharp,
    /// Up to 120 pictures a second.
    Smooth,
    /// The shortest way from the finger to the picture.
    Game,
}

impl Look {
    pub const ALL: [Look; 4] = [Look::Automatic, Look::Sharp, Look::Smooth, Look::Game];

    pub fn title(self) -> &'static str {
        match self {
            Look::Automatic => "Automatic",
            Look::Sharp => "Sharp",
            Look::Smooth => "Smooth",
            Look::Game => "Game",
        }
    }

    /// Preset (size and codec), frame rate, Mbit/s.
    pub fn values(self) -> (Preset, u32, u32) {
        match self {
            Look::Automatic => (Preset::Balanced, 60, 8),
            Look::Sharp => (Preset::Sharp, 60, 16),
            Look::Smooth => (Preset::Balanced, 120, 16),
            Look::Game => (Preset::Game, 120, 8),
        }
    }

    /// How the settings call its preset. `low_latency` is taken by older settings files.
    pub fn key(self) -> &'static str {
        if self == Look::Game { "game" } else { crate::scrcpy_ui::prefs::preset_key(self.values().0) }
    }

    /// The one these settings are, if any.
    pub fn of(q: &Quality) -> Option<Look> {
        Look::ALL.into_iter().find(|l| (q.saved, q.fps, q.mbps) == l.values() && !q.own_codec)
    }
}

/// One change in the quality popover.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QualityEdit {
    Look(Look),
    Preset(Preset),
    Fps(u32),
    AutoFps,
    MaxSize(Option<u32>),
    Mbps(u32),
    Codec(VideoCodec),
    Camera(CameraQuality),
}

/// The full view over Wi-Fi (scrcpy through the bridge), as the connection popover shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Connection {
    /// Short state, e.g. "Armed · port 51234".
    pub state: String,
    /// One sentence: what it means or what to do.
    pub detail: String,
    /// Up and carrying (or ready to carry) the stream.
    pub ready: bool,
    pub on: bool,
    pub can_toggle: bool,
    pub busy: bool,
    /// `Some`: the arm button, with its label.
    pub arm: Option<String>,
    pub can_arm: bool,
    pub can_disarm: bool,
    /// Turn off when idle: labels and the chosen one. Empty hides it.
    pub idle_labels: Vec<String>,
    pub idle: usize,
    pub error: Option<String>,
}

impl Connection {
    /// From the wireless controller's state.
    pub fn from_wireless(s: &wireless::StatusInputs, idle: usize, error: Option<String>) -> Connection {
        let armed = s.is_armed();
        Connection {
            state: s.label(),
            detail: s.detail().to_owned(),
            ready: s.bridge_ready,
            on: s.enabled,
            can_toggle: s.can_toggle(),
            busy: s.busy.is_some(),
            arm: (s.tunnel_active && s.supported && s.enabled && !armed).then(|| s.arm_label().to_owned()),
            can_arm: s.can_arm(),
            can_disarm: s.can_disarm() && armed,
            idle_labels: wireless::idle_labels().into_iter().map(str::to_owned).collect(),
            idle,
            error,
        }
    }
}

/// One change in the connection popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionEdit {
    Enabled(bool),
    Arm,
    Disarm,
    /// Index into [`Connection::idle_labels`].
    Idle(usize),
}

/// The camera's own settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    /// Lens names in the order [`StageActions::lens`] counts them.
    pub lenses: Vec<String>,
    pub lens: usize,
    pub zoom: f64,
    /// Smallest and largest zoom of the current lens; equal values hide the zoom control.
    pub zoom_range: (f64, f64),
}

impl Default for Camera {
    fn default() -> Self {
        Camera { lenses: vec!["Back".into(), "Front".into()], lens: 0, zoom: 1.0, zoom_range: (1.0, 8.0) }
    }
}

/// The camera as a webcam (v4l2loopback).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Webcam {
    /// Device names and paths; `None` while the first scan runs.
    pub devices: Option<Vec<(String, String)>>,
    pub selected: Option<usize>,
    /// The camera is feeding the selected device right now.
    pub feeding: bool,
}

/// Everything the stage shows. See the module docs of [`super`] for how to drive it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StageModel {
    pub mode: StageMode,
    pub phase: Phase,
    /// The phone's name.
    pub phone: Option<String>,
    pub route: Option<Route>,
    pub stats: Stats,
    pub toggles: Toggles,
    pub recording: Option<Recording>,
    pub caps: Capabilities,
    pub quality: Quality,
    pub connection: Connection,
    pub camera: Camera,
    pub webcam: Webcam,
    pub options: Vec<Opt>,
    /// What the user has to do or know while it starts or reconnects ("Allow screen sharing on your phone").
    pub note: Option<String>,
    /// Width / height of the phone's screen for the outline while there is no picture (0 = 20:9).
    pub aspect: f64,
    /// Clockwise turn the view adds to the picture (0 / 90 / 180 / 270).
    pub turn: u16,
    /// The picture is a virtual display that takes the view's size.
    pub flexible: bool,
    /// Sample data: the status says so.
    pub sample: bool,
}

/// The colour of the status dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Off,
    Busy,
    Live,
    Problem,
}

impl StageModel {
    /// The outline's aspect before a picture says better.
    pub fn outline_aspect(&self) -> f64 {
        let phone = if self.aspect.is_finite() && self.aspect > 0.2 && self.aspect < 5.0 { self.aspect } else { 0.45 };
        match self.mode {
            StageMode::Screen => phone,
            StageMode::Camera => 0.75,
        }
    }

    pub fn is_on(&self, c: Control) -> bool {
        match c {
            Control::ScreenOff => self.toggles.screen_off,
            Control::Record => self.recording.is_some(),
            Control::Keyboard => self.toggles.keyboard,
            Control::GameMode => self.toggles.game,
            Control::PopOut => self.toggles.popped_out,
            Control::FullScreen => self.toggles.full_screen,
            Control::Torch => self.toggles.torch,
            Control::Sound => self.toggles.sound,
            Control::StayAwake => self.toggles.stay_awake,
            _ => false,
        }
    }

    /// The basic view: the stage itself turns the pointer into touches ([`StageActions::touch`]).
    pub fn is_basic(&self) -> bool {
        self.mode == StageMode::Screen && self.route.as_ref().is_some_and(|r| r.kind == RouteKind::Companion)
    }

    /// Nothing but the picture: full screen, or a window of its own.
    pub fn is_bare(&self) -> bool {
        self.toggles.full_screen || self.toggles.popped_out
    }

    /// `c` can be pressed now.
    pub fn enabled(&self, c: Control) -> bool {
        if !self.caps.allows(c) {
            return false;
        }
        match c {
            Control::Stop => self.phase.is_running() || matches!(self.phase, Phase::Elsewhere(_) | Phase::Ended(_)),
            // Window controls and saved toggles work while the link recovers.
            Control::PopOut | Control::FullScreen | Control::Sound | Control::StayAwake | Control::External => true,
            Control::Record => self.phase == Phase::Live || self.recording.is_some(),
            _ => self.phase == Phase::Live,
        }
    }

    /// The status line and its dot.
    pub fn status(&self) -> (Tone, String) {
        let over = |verb: &str| match &self.route {
            Some(r) if r.kind == RouteKind::Usb => format!("{verb}, by cable"),
            Some(r) => format!("{verb} over {}", r.link),
            None => verb.to_owned(),
        };
        match &self.phase {
            Phase::NoPhone => (Tone::Off, "No phone connected".into()),
            Phase::Idle => (Tone::Off, over("Ready")),
            Phase::Starting => (Tone::Busy, "Starting".into()),
            Phase::Live => (Tone::Live, over("Live")),
            Phase::Reconnecting => (Tone::Busy, "Reconnecting".into()),
            Phase::Elsewhere(_) => (Tone::Live, "Open".into()),
            Phase::Ended(_) => (Tone::Problem, "Stopped".into()),
        }
    }

    /// Measured numbers as label and value, in reading order; empty unless live.
    pub fn stat_rows(&self) -> Vec<(&'static str, String)> {
        if self.phase != Phase::Live {
            return Vec::new();
        }
        let s = &self.stats;
        let mut out = Vec::new();
        if let Some((w, h)) = s.size {
            out.push(("Picture", format!("{w} × {h}")));
        }
        if let Some(f) = s.fps.filter(|f| f.is_finite()) {
            out.push(("Frame rate", format!("{} fps", f.round().max(0.0))));
        }
        if let Some(m) = s.mbps.filter(|m| m.is_finite()) {
            out.push(("Bit rate", if m < 10.0 { format!("{:.1} Mbit/s", m.max(0.0)) } else { format!("{} Mbit/s", m.round()) }));
        }
        out
    }
}

/// `01:23`, or `1:02:03` from an hour on.
pub fn clock(seconds: f64) -> String {
    let s = if seconds.is_finite() { seconds.max(0.0) as u64 } else { 0 };
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Zoom factors worth one tap within `range`, always starting at its lower end (or 1x).
pub fn zoom_stops(range: (f64, f64)) -> Vec<f64> {
    let (lo, hi) = range;
    if !(lo.is_finite() && hi.is_finite()) || lo <= 0.0 || hi - lo < 0.05 {
        return Vec::new();
    }
    let mut out: Vec<f64> = Vec::new();
    if lo < 0.95 {
        out.push(lo);
    }
    out.extend([1.0, 2.0, 5.0, 10.0].into_iter().filter(|z| *z >= lo - 1e-6 && *z <= hi + 1e-6));
    if out.is_empty() {
        out.push(lo);
    }
    out.truncate(4);
    out
}

/// The stop the current zoom belongs to (the last one not above it).
pub fn active_stop(stops: &[f64], zoom: f64) -> usize {
    stops.iter().rposition(|s| *s <= zoom + 0.02).unwrap_or(0)
}

/// `1x`, `0.6x`, `2.4x`.
pub fn zoom_label(z: f64) -> String {
    let r = (z * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}×", r.round())
    } else {
        format!("{r:.1}×")
    }
}

/// A pressed desktop key for the phone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    pub key: gtk::gdk::Key,
    pub modifiers: gtk::gdk::ModifierType,
}

/// A callback; clone-cheap.
pub type Cb<T> = Rc<dyn Fn(T)>;

/// What the user asked for. All default to doing nothing, so a controller sets what it handles:
/// `StageActions { start: Rc::new(..), ..Default::default() }`.
#[derive(Clone)]
pub struct StageActions {
    /// Start (or start again) the given mode.
    pub start: Cb<StageMode>,
    /// Show the other mode. Update the model to follow.
    pub mode: Cb<StageMode>,
    /// A rail button, menu entry or shortcut. For toggles, flip the state in the model.
    pub control: Cb<Control>,
    /// Finger events of the basic view ([`StageModel::is_basic`]); the full view has `embed::Input`.
    pub touch: Cb<Touch>,
    pub scroll: Cb<Scroll>,
    /// A key press in the basic view while the picture has the focus and `toggles.keyboard` is on.
    pub key: Cb<KeyInput>,
    pub option: Cb<OptId>,
    pub quality: Cb<QualityEdit>,
    pub connection: Cb<ConnectionEdit>,
    /// The step in [`Route::step`]. Without one, or when it returns false, the stage opens the
    /// connection popover.
    pub improve_route: Option<Rc<dyn Fn() -> bool>>,
    /// No phone: open pairing / connection.
    pub connect_phone: Cb<()>,
    pub zoom: Cb<f64>,
    pub lens: Cb<usize>,
    /// Feed this device (index into [`Webcam::devices`]), or stop feeding.
    pub webcam: Cb<Option<usize>>,
    pub rescan_webcams: Cb<()>,
    /// The picture area changed: its size in device pixels. Streaming at this size gives a 1:1,
    /// perfectly sharp picture and saves bandwidth. Called when the size settles.
    pub picture_px: Cb<(u32, u32)>,
    /// Hide the phone (the pane's own button).
    pub hide: Cb<()>,
}

impl Default for StageActions {
    fn default() -> Self {
        fn no<T: 'static>() -> Cb<T> {
            Rc::new(|_| {})
        }
        StageActions {
            start: no(),
            mode: no(),
            control: no(),
            touch: no(),
            scroll: no(),
            key: no(),
            option: no(),
            quality: no(),
            connection: no(),
            improve_route: None,
            connect_phone: no(),
            zoom: no(),
            lens: no(),
            webcam: no(),
            rescan_webcams: no(),
            picture_px: no(),
            hide: no(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_numbers_are_left_out() {
        let mut m = StageModel { phase: Phase::Live, ..Default::default() };
        assert!(m.stat_rows().is_empty());
        m.stats = Stats { size: Some((1260, 2800)), fps: Some(59.6), mbps: Some(7.94), delay_ms: None };
        let rows = m.stat_rows();
        assert_eq!(rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["1260 × 2800", "60 fps", "7.9 Mbit/s"]);
        m.stats.mbps = Some(31.6);
        m.stats.fps = Some(f64::NAN);
        assert_eq!(m.stat_rows()[1].1, "32 Mbit/s");
        m.phase = Phase::Reconnecting;
        assert!(m.stat_rows().is_empty(), "old numbers are not shown as current");
    }

    #[test]
    fn a_look_is_recognised_by_all_its_values() {
        for l in Look::ALL {
            let (saved, fps, mbps) = l.values();
            let q = Quality { saved, fps, mbps, ..Default::default() };
            assert_eq!(Look::of(&q), Some(l));
            assert_eq!(crate::scrcpy_ui::prefs::preset_from_key(l.key()), saved, "it comes back from the settings");
            assert_eq!(Look::of(&Quality { mbps: mbps + 1, ..q.clone() }), None);
            assert_eq!(Look::of(&Quality { own_codec: true, ..q }), None);
        }
    }

    #[test]
    fn status_names_the_route() {
        let mut m = StageModel { phase: Phase::Idle, route: Some(Route::usb()), ..Default::default() };
        assert_eq!(m.status(), (Tone::Off, "Ready, by cable".into()));
        m.phase = Phase::Live;
        m.route = Some(Route::companion());
        assert_eq!(m.status(), (Tone::Live, "Live over Wi-Fi".into()));
        m.route = Some(Route::wifi().over("Ethernet"));
        assert_eq!(m.status(), (Tone::Live, "Live over Ethernet".into()));
        assert_eq!(Route::usb().over("Ethernet"), Route::usb());
        m.route = None;
        assert_eq!(m.status().1, "Live");
        m.phase = Phase::Ended("The phone was locked.".into());
        assert_eq!(m.status().0, Tone::Problem);
        assert!(!m.phase.is_running());
    }

    #[test]
    fn controls_follow_capabilities_and_phase() {
        let mut m = StageModel {
            phase: Phase::Live,
            caps: Capabilities::default().hide(Control::Torch).block(Control::Rotate, "Not on this route"),
            ..Default::default()
        };
        assert!(m.enabled(Control::Back) && m.enabled(Control::Stop));
        assert!(!m.enabled(Control::Rotate) && !m.enabled(Control::Torch));
        assert_eq!(m.caps.why_blocked(Control::Rotate), Some("Not on this route"));
        assert!(m.caps.offers(Control::Rotate) && !m.caps.offers(Control::Torch));
        m.phase = Phase::Reconnecting;
        assert!(!m.enabled(Control::Back) && m.enabled(Control::Stop) && m.enabled(Control::FullScreen));
        m.recording = Some(Recording::default());
        assert!(m.enabled(Control::Record), "a recording can always be ended");
        m.phase = Phase::Idle;
        assert!(!m.enabled(Control::Stop));
    }

    #[test]
    fn preset_details_come_from_the_options_themselves() {
        assert_eq!(preset_detail(Preset::Balanced), "1920 px · 60 fps · 8 Mbit/s");
        assert_eq!(preset_detail(Preset::Max), "Full size · 120 fps · 32 Mbit/s");
        assert_eq!(camera_detail(CameraQuality::Hd), "1280 px · 6 Mbit/s");
        let q = Quality { preset: None, ..Default::default() };
        assert_eq!(q.title(StageMode::Screen), "Custom");
        assert_eq!(q.title(StageMode::Camera), "1080p");
    }

    #[test]
    fn zoom_stops_fit_the_lens() {
        assert_eq!(zoom_stops((1.0, 8.0)), [1.0, 2.0, 5.0]);
        assert_eq!(zoom_stops((0.6, 20.0)), [0.6, 1.0, 2.0, 5.0]);
        assert!(zoom_stops((1.0, 1.0)).is_empty());
        assert!(zoom_stops((f64::NAN, 1.0)).is_empty());
        let s = zoom_stops((0.6, 10.0));
        assert_eq!(active_stop(&s, 0.6), 0);
        assert_eq!(active_stop(&s, 3.4), 2);
        assert_eq!(active_stop(&s, 0.1), 0);
        assert_eq!(zoom_label(2.44), "2.4×");
        assert_eq!(zoom_label(1.0), "1×");
    }

    #[test]
    fn clocks_and_outlines() {
        assert_eq!(clock(83.9), "01:23");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(f64::NAN), "00:00");
        let m = StageModel::default();
        assert_eq!(m.outline_aspect(), 0.45);
        let m = StageModel { aspect: 0.5, ..Default::default() };
        assert_eq!(m.outline_aspect(), 0.5);
    }

    #[test]
    fn connection_reads_the_wireless_state() {
        let s = wireless::StatusInputs { tunnel_active: true, supported: true, peer_known: true, enabled: true, usb_attached: true, ..Default::default() };
        let c = Connection::from_wireless(&s, 1, None);
        assert_eq!(c.arm.as_deref(), Some("Turn on"));
        assert!(c.on && c.can_toggle && c.can_arm && !c.can_disarm && !c.ready);
        assert!(!c.idle_labels.is_empty());
        let armed = wireless::StatusInputs { armed_port: Some(51_234), ..s };
        let c = Connection::from_wireless(&armed, 0, None);
        assert!(c.arm.is_none() && c.can_disarm);
    }
}
