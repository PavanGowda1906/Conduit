//! Pure value types describing one scrcpy session (port of macos/Conduit/Scrcpy/ScrcpyConfig.swift).
//!
//! No I/O: [`crate::command::arguments`] turns a [`ScrcpyConfig`] into an argument vector and
//! [`crate::session::SessionManager`] runs it. Preset values, flag defaults and the Wi-Fi bridge
//! tuning are the macOS app's exact numbers.
//!
//! Linux differences: the render driver is optional (SDL picks OpenGL / GLES on Wayland and X11;
//! macOS always pins Metal), and the camera can feed a v4l2loopback device (`--v4l2-sink`) with or
//! without a preview window.

use std::path::PathBuf;

/// `--video-codec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum VideoCodec {
    #[default]
    H264,
    H265,
}

impl VideoCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            VideoCodec::H264 => "h264",
            VideoCodec::H265 => "h265",
        }
    }
}

/// SDL render driver hint (`--render-driver`). `None` in the options lets SDL choose, which is
/// the right default on Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderDriver {
    OpenGl,
    OpenGles2,
    OpenGles,
    Software,
}

impl RenderDriver {
    pub fn as_str(self) -> &'static str {
        match self {
            RenderDriver::OpenGl => "opengl",
            RenderDriver::OpenGles2 => "opengles2",
            RenderDriver::OpenGles => "opengles",
            RenderDriver::Software => "software",
        }
    }
}

/// `--capture-orientation` lock for screen mirroring.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RotationLock {
    /// Follows the phone's display rotation (scrcpy default).
    #[default]
    Unlocked,
    /// Locked to the display orientation at launch (`@`).
    Initial,
    /// Locked relative to the natural orientation (`@0`, `@90`, `@180`, `@270`).
    Locked(u16),
}

/// Mirror quality presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    /// Small picture, 30 fps, 2 Mbit/s: a weak Wi-Fi or a metered link.
    DataSaver,
    Balanced,
    /// Native resolution, H.265, 16 Mbit/s.
    Sharp,
    /// A smaller picture, 60 fps, 4 Mbit/s.
    LowLatency,
    /// Native resolution, 120 fps, 32 Mbit/s (USB; the bridge still caps it).
    Max,
    /// Least delay: a small picture that is quick to encode and send, up to 120 fps (60 on the bridge).
    Game,
    /// Applied automatically on the Wi-Fi bridge when the user is on untouched Balanced. The
    /// quality chips list their presets explicitly and do not offer this one.
    Wifi,
}

impl Preset {
    /// The presets the quality chips offer, in order: the Mac's three, then the ones only Linux has.
    pub const USER_CHOICES: [Preset; 6] =
        [Preset::Balanced, Preset::Sharp, Preset::LowLatency, Preset::DataSaver, Preset::Max, Preset::Game];

    pub fn title(self) -> &'static str {
        match self {
            Preset::DataSaver => "Data saver",
            Preset::Balanced => "Balanced",
            Preset::Sharp => "Sharp",
            Preset::LowLatency => "Low latency",
            Preset::Max => "Max",
            Preset::Game => "Game",
            Preset::Wifi => "Wi-Fi",
        }
    }
}

/// Screen mirroring (the phone's own display, or a flex virtual display).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorOptions {
    /// Longest side in pixels (`--max-size`); `None` keeps the native resolution.
    pub max_size: Option<u32>,
    pub max_fps: Option<u32>,
    /// Video bit rate in bits per second.
    pub bit_rate: Option<u32>,
    pub codec: VideoCodec,
    pub render_driver: Option<RenderDriver>,
    pub rotation_lock: RotationLock,
    pub flex_display: bool,
    pub audio_enabled: bool,
    pub stay_awake: bool,
    pub screen_off: bool,
    pub always_on_top: bool,
    pub borderless: bool,
    /// Absolute `.mp4` / `.mkv` path for `--record`.
    pub record_path: Option<PathBuf>,
    /// `--window-width` / `--window-height` (logical px): the phone's true aspect, scaled to the
    /// monitor, instead of whatever size the compositor picks.
    pub window_size: Option<(i32, i32)>,
}

impl Default for MirrorOptions {
    fn default() -> Self {
        MirrorOptions {
            max_size: None,
            max_fps: None,
            bit_rate: None,
            codec: VideoCodec::H264,
            render_driver: None,
            rotation_lock: RotationLock::Unlocked,
            flex_display: false,
            audio_enabled: true,
            stay_awake: false,
            screen_off: false,
            always_on_top: false,
            borderless: false,
            record_path: None,
            window_size: None,
        }
    }
}

impl MirrorOptions {
    pub fn preset(preset: Preset) -> MirrorOptions {
        MirrorOptions::default().applying(preset)
    }

    /// Replaces only the quality knobs (size, fps, bit rate, codec); render driver, rotation lock
    /// and every window / power option are kept.
    pub fn applying(&self, preset: Preset) -> MirrorOptions {
        let mut o = self.clone();
        let (max_size, fps, bit_rate, codec) = match preset {
            Preset::DataSaver => (Some(1024), 30, 2_000_000, VideoCodec::H264),
            Preset::Balanced => (Some(1920), 60, 8_000_000, VideoCodec::H264),
            Preset::Sharp => (None, 60, 16_000_000, VideoCodec::H265),
            Preset::LowLatency => (Some(1280), 60, 4_000_000, VideoCodec::H264),
            Preset::Max => (None, 120, 32_000_000, VideoCodec::H265),
            Preset::Game => (Some(1280), 120, 8_000_000, VideoCodec::H264),
            Preset::Wifi => (Some(1600), 60, 6_000_000, VideoCodec::H264),
        };
        o.max_size = max_size;
        o.max_fps = Some(fps);
        o.bit_rate = Some(bit_rate);
        o.codec = codec;
        o
    }

    /// The quality knobs are exactly Balanced's: the user has not chosen anything else.
    pub fn is_untouched_balanced(&self) -> bool {
        self.applying(Preset::Balanced) == *self
    }
}

/// `--window-x/-y/-width/-height`: content rect, origin at the top-left of the primary screen.
/// Wayland compositors ignore client positions; the size still applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFrame {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// `--mouse`: `sdk` keeps the desktop pointer free; `uhid` captures it inside the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseMode {
    Sdk,
    Uhid,
}

impl MouseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            MouseMode::Sdk => "sdk",
            MouseMode::Uhid => "uhid",
        }
    }
}

/// `--keyboard`: `uhid` simulates a real HID keyboard; `sdk` injects Android key events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardMode {
    Sdk,
    Uhid,
}

impl KeyboardMode {
    pub fn as_str(self) -> &'static str {
        match self {
            KeyboardMode::Sdk => "sdk",
            KeyboardMode::Uhid => "uhid",
        }
    }
}

/// `--display-ime-policy` for scrcpy's virtual display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImePolicy {
    Local,
    Fallback,
    Hide,
}

impl ImePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            ImePolicy::Local => "local",
            ImePolicy::Fallback => "fallback",
            ImePolicy::Hide => "hide",
        }
    }
}

/// `--mouse-bind` that forwards every click and keeps the shortcuts on Shift.
pub const MOUSE_BIND_FORWARD_ALL: &str = "++++:bhsn";
/// `--mouse-bind` for touch-first use: right-click is Back, Shift+click goes to Android.
pub const MOUSE_BIND_BACK: &str = "bhsn:++++";

/// 1-Click PC Mode: a separate virtual display sized like a desktop monitor. Optional fields add
/// their flag only when set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopOptions {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub render_driver: Option<RenderDriver>,
    pub audio_enabled: bool,
    pub start_app: Option<String>,
    pub codec: Option<VideoCodec>,
    /// Video bit rate in bits per second.
    pub bit_rate: Option<u32>,
    pub max_fps: Option<u32>,
    pub window_frame: Option<WindowFrame>,
    pub borderless: bool,
    pub keyboard: Option<KeyboardMode>,
    pub mouse: Option<MouseMode>,
    /// `--mouse-bind`, e.g. [`MOUSE_BIND_FORWARD_ALL`].
    pub mouse_bind: Option<String>,
    pub ime_policy: Option<ImePolicy>,
    /// `--no-vd-destroy-content`: apps move to the phone screen when PC Mode closes.
    pub move_apps_to_phone_on_close: bool,
    /// `false` adds `--no-vd-system-decorations`: no system bars and no OEM home on the display.
    pub system_decorations: bool,
}

impl Default for DesktopOptions {
    fn default() -> Self {
        DesktopOptions {
            width: 1920,
            height: 1080,
            dpi: 160,
            render_driver: None,
            audio_enabled: true,
            start_app: None,
            codec: None,
            bit_rate: None,
            max_fps: None,
            window_frame: None,
            borderless: false,
            keyboard: None,
            mouse: None,
            mouse_bind: None,
            ime_policy: None,
            move_apps_to_phone_on_close: false,
            system_decorations: true,
        }
    }
}

/// `--camera-facing`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CameraFacing {
    #[default]
    Back,
    Front,
}

impl CameraFacing {
    pub fn as_str(self) -> &'static str {
        match self {
            CameraFacing::Back => "back",
            CameraFacing::Front => "front",
        }
    }

    pub fn toggled(self) -> CameraFacing {
        match self {
            CameraFacing::Back => CameraFacing::Front,
            CameraFacing::Front => CameraFacing::Back,
        }
    }
}

/// `--camera-ar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraAspectRatio {
    Sensor,
    Ratio { width: u32, height: u32 },
}

impl CameraAspectRatio {
    pub const FOUR_BY_THREE: CameraAspectRatio = CameraAspectRatio::Ratio {
        width: 4,
        height: 3,
    };
    pub const SIXTEEN_BY_NINE: CameraAspectRatio = CameraAspectRatio::Ratio {
        width: 16,
        height: 9,
    };
}

/// `--record-format`. MKV stays playable if the recording is cut off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordFormat {
    Mp4,
    Mkv,
}

impl RecordFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            RecordFormat::Mp4 => "mp4",
            RecordFormat::Mkv => "mkv",
        }
    }

    /// The format a `.mp4` / `.mkv` extension implies (case-insensitive).
    pub fn from_extension(ext: &str) -> Option<RecordFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "mp4" => Some(RecordFormat::Mp4),
            "mkv" => Some(RecordFormat::Mkv),
            _ => None,
        }
    }
}

/// A camera recording: the file, its container and whether the phone mic is recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordOptions {
    /// Absolute `.mp4` / `.mkv` path for `--record`.
    pub path: PathBuf,
    /// `--record-format`; `None` lets scrcpy pick from the extension. Must match the extension.
    pub format: Option<RecordFormat>,
    /// Records the phone microphone with the video (`--audio-source=mic`).
    pub audio: bool,
}

/// Phone camera through scrcpy (`--video-source=camera`).
#[derive(Clone, Debug, PartialEq)]
pub struct CameraOptions {
    pub facing: CameraFacing,
    pub aspect_ratio: Option<CameraAspectRatio>,
    /// Longest side cap (`--max-size`); keeps high-MP cameras within hardware encoder limits.
    pub max_size: Option<u32>,
    /// Initial zoom (1.0 = no zoom); `None` leaves the camera default.
    pub zoom: Option<f64>,
    /// `--camera-fps`; `None` leaves the camera default (usually 30).
    pub fps: Option<u32>,
    /// `--video-bit-rate` in bits per second; `None` keeps scrcpy's default (8 Mbit/s).
    pub bit_rate: Option<u32>,
    /// Back lens only; ignored for the front camera.
    pub torch: bool,
    /// `--capture-orientation`: 0, 90, 180 or 270.
    pub capture_orientation: u16,
    pub render_driver: Option<RenderDriver>,
    /// Plays the phone microphone on this computer. Off by default.
    pub audio_enabled: bool,
    /// `Some` records to a file.
    pub record: Option<RecordOptions>,
    /// `/dev/videoN` of a v4l2loopback device (`--v4l2-sink`): the phone camera becomes a webcam.
    pub v4l2_sink: Option<PathBuf>,
    /// `false` adds `--no-window` (webcam-only or record-only, no preview window). Needs a sink
    /// or a recording.
    pub show_window: bool,
}

impl Default for CameraOptions {
    fn default() -> Self {
        CameraOptions {
            facing: CameraFacing::Back,
            aspect_ratio: None,
            max_size: None,
            zoom: None,
            fps: None,
            bit_rate: None,
            torch: false,
            capture_orientation: 0,
            render_driver: None,
            audio_enabled: false,
            record: None,
            v4l2_sink: None,
            show_window: true,
        }
    }
}

impl CameraOptions {
    pub fn is_recording(&self) -> bool {
        self.record.is_some()
    }

    /// The microphone is captured: for the recording while one runs, else for playback.
    pub fn captures_audio(&self) -> bool {
        match &self.record {
            Some(r) => r.audio,
            None => self.audio_enabled,
        }
    }

    /// The captured microphone is also played on this computer.
    pub fn plays_audio(&self) -> bool {
        self.captures_audio() && self.audio_enabled
    }

    /// The same camera settings without the recording.
    pub fn preview_only(&self) -> CameraOptions {
        CameraOptions {
            record: None,
            ..self.clone()
        }
    }
}

/// One phone app in its own virtual display window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppWindowOptions {
    pub package: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub dpi: Option<u32>,
    pub render_driver: Option<RenderDriver>,
    pub keyboard: Option<KeyboardMode>,
    pub mouse: Option<MouseMode>,
    pub mouse_bind: Option<String>,
    pub ime_policy: Option<ImePolicy>,
    pub audio_enabled: bool,
    /// `package` runs already and moves into the window by itself; closing the window sends it back ([`crate::continue_here`]).
    pub takes_running_app: bool,
}

impl AppWindowOptions {
    pub fn new(package: impl Into<String>) -> AppWindowOptions {
        AppWindowOptions {
            package: package.into(),
            width: None,
            height: None,
            dpi: None,
            render_driver: None,
            keyboard: None,
            mouse: None,
            mouse_bind: None,
            ime_policy: None,
            audio_enabled: true,
            takes_running_app: false,
        }
    }

    /// "Continue here". Without a size the display is exactly as large and as dense as the phone's own, and it gets no
    /// made-up keyboard: either would make Android build the app's page anew.
    pub fn continued(package: impl Into<String>) -> AppWindowOptions {
        AppWindowOptions { takes_running_app: true, keyboard: Some(KeyboardMode::Sdk), ..AppWindowOptions::conduit_default(package) }
    }

    /// The App Window opened from the Apps tab: a phone-sized display with a real HID keyboard
    /// whose soft keyboard shows in the window, and an SDK mouse that forwards every button.
    pub fn conduit_default(package: impl Into<String>) -> AppWindowOptions {
        AppWindowOptions {
            keyboard: Some(KeyboardMode::Uhid),
            mouse: Some(MouseMode::Sdk),
            mouse_bind: Some(MOUSE_BIND_FORWARD_ALL.to_string()),
            ime_policy: Some(ImePolicy::Local),
            ..AppWindowOptions::new(package)
        }
    }
}

/// Window titles of Conduit's own scrcpy windows. PC Mode and App Windows share the `Conduit · `
/// prefix, so a compositor rule (Hyprland `windowrulev2 = float, title:^Conduit · `) can float them.
pub mod window_title {
    pub const PREFIX: &str = "Conduit · ";
    pub const PC_MODE: &str = "Conduit · PC Mode";
    pub const MIRROR: &str = "Conduit · Mirror";
    pub const CAMERA: &str = "Conduit · Camera";
    /// Longest app name kept, in user-visible characters; longer names end with `…`.
    pub const MAX_NAME_CHARACTERS: usize = 64;
    /// Unicode scalars kept in the name, so the title stays within scrcpy's 128-scalar cap.
    pub const MAX_NAME_SCALARS: usize = 100;

    /// `Conduit · <name>`: control characters, bidi controls and invisible separators removed,
    /// whitespace runs collapsed, trimmed and capped. Empty falls back to `fallback`, then `App`.
    pub fn app_window(name: &str, fallback: &str) -> String {
        let clean = clean_name(name)
            .or_else(|| clean_name(fallback))
            .unwrap_or_else(|| "App".to_string());
        format!("{PREFIX}{clean}")
    }

    fn is_private_use(c: char) -> bool {
        matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD)
    }

    /// Bidi embeddings, overrides and isolates, directional marks, invisible separators, control
    /// and private-use characters. Joiners (ZWJ, ZWNJ) are kept.
    fn is_dropped(c: char) -> bool {
        matches!(c as u32, 0x061C | 0x200B | 0x200E | 0x200F | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 | 0xFEFF)
            || c.is_control()
            || is_private_use(c)
    }

    /// Characters that extend the previous user-visible character (an approximation of grapheme
    /// clustering without a Unicode segmentation table): combining marks, variation selectors,
    /// joiners, emoji modifiers and tags.
    fn extends_previous(c: char) -> bool {
        matches!(c as u32,
            0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
            | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF | 0x200C | 0x200D | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
    }

    pub(crate) fn clean_name(raw: &str) -> Option<String> {
        let mut cleaned = String::new();
        let mut pending_space = false;
        for c in raw.chars() {
            if c.is_whitespace() {
                pending_space = !cleaned.is_empty();
                continue;
            }
            if is_dropped(c) {
                continue;
            }
            if pending_space {
                cleaned.push(' ');
                pending_space = false;
            }
            cleaned.push(c);
        }
        if cleaned.is_empty() {
            return None;
        }
        // Group into user-visible characters.
        let mut clusters: Vec<String> = Vec::new();
        let mut after_zwj = false;
        for c in cleaned.chars() {
            let extend = (extends_previous(c) || after_zwj) && !clusters.is_empty();
            if extend {
                if let Some(last) = clusters.last_mut() {
                    last.push(c);
                }
            } else {
                clusters.push(c.to_string());
            }
            after_zwj = c == '\u{200D}';
        }
        let mut out = String::new();
        let mut scalars = 0usize;
        for (count, cluster) in clusters.iter().enumerate() {
            let n = cluster.chars().count();
            if count >= MAX_NAME_CHARACTERS || scalars + n > MAX_NAME_SCALARS {
                return Some(format!("{}…", out.trim_end()));
            }
            out.push_str(cluster);
            scalars += n;
        }
        Some(out)
    }
}

/// Which session a config describes.
#[derive(Clone, Debug, PartialEq)]
pub enum ScrcpyMode {
    Screen(MirrorOptions),
    Desktop(DesktopOptions),
    Camera(CameraOptions),
    AppWindow(AppWindowOptions),
}

/// Extra flags for a session over Wi-Fi through the encrypted ADB bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WifiTuning {
    pub keyboard: Option<KeyboardMode>,
    /// `--video-buffer` in ms.
    pub video_buffer_ms: Option<u32>,
    /// `--audio-buffer` in ms (scrcpy's default is 50).
    pub audio_buffer_ms: Option<u32>,
    /// `--video-bit-rate` for the modes that set none of their own (Camera, App Windows).
    pub max_bit_rate: Option<u32>,
}

impl WifiTuning {
    /// Defaults for the encrypted Wi-Fi bridge.
    pub const BRIDGE: WifiTuning = WifiTuning {
        keyboard: Some(KeyboardMode::Uhid),
        video_buffer_ms: Some(route::BRIDGE_MIN_VIDEO_BUFFER_MS),
        audio_buffer_ms: Some(80),
        max_bit_rate: Some(route::BRIDGE_MAX_BIT_RATE),
    };
}

/// How a session's picture is tuned for the route it runs on (HANDOFF A3 / 10.3).
///
/// USB: nothing changes. Encrypted Wi-Fi bridge: at most 8 Mbit/s, plus the HID keyboard. Mirror
/// and Camera get no buffer (delay matters more than an even pace), PC Mode and App Windows at least
/// 50 ms of video; Mirror also at most 1600 px (untouched Balanced takes
/// the Wi-Fi preset). PC Mode geometry and Camera resolution are never changed.
pub mod route {
    use super::{Preset, ScrcpyConfig, ScrcpyMode, WifiTuning};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Route {
        Usb,
        Bridge,
    }

    pub const BRIDGE_MAX_BIT_RATE: u32 = 8_000_000;
    pub const BRIDGE_MIN_VIDEO_BUFFER_MS: u32 = 50;
    pub const MIRROR_BRIDGE_MAX_SIZE: u32 = 1600;

    pub fn for_serial(serial: Option<&str>, is_bridge_serial: impl Fn(&str) -> bool) -> Route {
        match serial {
            Some(s) if is_bridge_serial(s) => Route::Bridge,
            _ => Route::Usb,
        }
    }

    fn capped(bit_rate: Option<u32>) -> u32 {
        bit_rate
            .unwrap_or(BRIDGE_MAX_BIT_RATE)
            .min(BRIDGE_MAX_BIT_RATE)
    }

    pub fn apply(config: &ScrcpyConfig, route: Route) -> ScrcpyConfig {
        let mut c = config.clone();
        if route != Route::Bridge {
            return c;
        }
        let mut tuning = c.wifi_tuning.unwrap_or(WifiTuning::BRIDGE);
        if matches!(c.mode, ScrcpyMode::Screen(_) | ScrcpyMode::Camera(_)) {
            // Live: every picture and sound as soon as it is there (scrcpy's own defaults).
            tuning.video_buffer_ms = None;
            tuning.audio_buffer_ms = None;
        } else {
            tuning.video_buffer_ms = Some(
                tuning
                    .video_buffer_ms
                    .unwrap_or(0)
                    .max(BRIDGE_MIN_VIDEO_BUFFER_MS),
            );
        }
        tuning.max_bit_rate = Some(capped(tuning.max_bit_rate));
        c.wifi_tuning = Some(tuning);
        match &mut c.mode {
            ScrcpyMode::Screen(o) => {
                if o.is_untouched_balanced() {
                    *o = o.applying(Preset::Wifi);
                }
                o.bit_rate = Some(capped(o.bit_rate));
                o.max_size = Some(
                    o.max_size
                        .unwrap_or(MIRROR_BRIDGE_MAX_SIZE)
                        .min(MIRROR_BRIDGE_MAX_SIZE),
                );
            }
            ScrcpyMode::Desktop(o) => o.bit_rate = Some(capped(o.bit_rate)),
            ScrcpyMode::Camera(o) => {
                if o.bit_rate.is_some() {
                    o.bit_rate = Some(capped(o.bit_rate));
                }
            }
            ScrcpyMode::AppWindow(_) => {}
        }
        c
    }
}

/// One scrcpy session, ready for [`crate::command::arguments`].
#[derive(Clone, Debug, PartialEq)]
pub struct ScrcpyConfig {
    pub mode: ScrcpyMode,
    /// adb serial (`--serial=`). The session manager fills it in when absent; scrcpy never picks.
    pub serial: Option<String>,
    pub window_title: Option<String>,
    /// Set for Wi-Fi bridge sessions; `None` on USB keeps the exact USB flags.
    pub wifi_tuning: Option<WifiTuning>,
}

impl ScrcpyConfig {
    pub fn new(mode: ScrcpyMode) -> ScrcpyConfig {
        ScrcpyConfig {
            mode,
            serial: None,
            window_title: None,
            wifi_tuning: None,
        }
    }

    pub fn with_serial(mut self, serial: impl Into<String>) -> ScrcpyConfig {
        self.serial = Some(serial.into());
        self
    }

    pub fn with_title(mut self, title: impl Into<String>) -> ScrcpyConfig {
        self.window_title = Some(title.into());
        self
    }

    /// The `--record` file of a screen or camera session.
    pub fn record_path(&self) -> Option<&std::path::Path> {
        match &self.mode {
            ScrcpyMode::Screen(o) => o.record_path.as_deref(),
            ScrcpyMode::Camera(o) => o.record.as_ref().map(|r| r.path.as_path()),
            ScrcpyMode::Desktop(_) | ScrcpyMode::AppWindow(_) => None,
        }
    }

    /// Plays the phone's own sound here, which silences the phone meanwhile. The microphone of a camera
    /// session is something else.
    pub fn forwards_phone_sound(&self) -> bool {
        match &self.mode {
            ScrcpyMode::Screen(o) => o.audio_enabled,
            ScrcpyMode::Desktop(o) => o.audio_enabled,
            ScrcpyMode::AppWindow(o) => o.audio_enabled,
            ScrcpyMode::Camera(_) => false,
        }
    }

    /// For a window beside the sound's own stream: two are heard twice. A recording keeps its sound.
    pub fn without_phone_sound(mut self) -> ScrcpyConfig {
        if self.record_path().is_some() {
            return self;
        }
        match &mut self.mode {
            ScrcpyMode::Screen(o) => o.audio_enabled = false,
            ScrcpyMode::Desktop(o) => o.audio_enabled = false,
            ScrcpyMode::AppWindow(o) => o.audio_enabled = false,
            ScrcpyMode::Camera(_) => {}
        }
        self
    }

    /// Bridge tuning, see [`route`].
    pub fn tuned_for_bridge(&self) -> ScrcpyConfig {
        route::apply(self, route::Route::Bridge)
    }
}

/// Why a config cannot become scrcpy arguments.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid package name")]
    InvalidPackage,
    #[error("invalid adb serial")]
    InvalidSerial,
    #[error("invalid capture orientation")]
    InvalidOrientation,
    #[error("invalid value: {0}")]
    InvalidValue(&'static str),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_values_match_macos() {
        let b = MirrorOptions::preset(Preset::Balanced);
        assert_eq!(
            (b.max_size, b.max_fps, b.bit_rate, b.codec),
            (Some(1920), Some(60), Some(8_000_000), VideoCodec::H264)
        );
        let s = MirrorOptions::preset(Preset::Sharp);
        assert_eq!(
            (s.max_size, s.max_fps, s.bit_rate, s.codec),
            (None, Some(60), Some(16_000_000), VideoCodec::H265)
        );
        let l = MirrorOptions::preset(Preset::Game);
        assert_eq!(
            (l.max_size, l.max_fps, l.bit_rate, l.codec),
            (Some(1280), Some(120), Some(8_000_000), VideoCodec::H264)
        );
        let d = MirrorOptions::preset(Preset::DataSaver);
        assert_eq!((d.max_size, d.max_fps, d.bit_rate), (Some(1024), Some(30), Some(2_000_000)));
        let m = MirrorOptions::preset(Preset::Max);
        assert_eq!((m.max_size, m.max_fps, m.bit_rate), (None, Some(120), Some(32_000_000)));
        let l = MirrorOptions::preset(Preset::LowLatency);
        assert_eq!(
            (l.max_size, l.max_fps, l.bit_rate, l.codec),
            (Some(1280), Some(60), Some(4_000_000), VideoCodec::H264)
        );
        assert_eq!(
            Preset::USER_CHOICES.map(Preset::title),
            ["Balanced", "Sharp", "Low latency", "Data saver", "Max", "Game"]
        );
        let w = MirrorOptions::preset(Preset::Wifi);
        assert_eq!(
            (w.max_size, w.max_fps, w.bit_rate, w.codec),
            (Some(1600), Some(60), Some(6_000_000), VideoCodec::H264)
        );
    }

    #[test]
    fn applying_keeps_window_options() {
        let mut o = MirrorOptions {
            always_on_top: true,
            render_driver: Some(RenderDriver::OpenGl),
            ..Default::default()
        };
        o.rotation_lock = RotationLock::Locked(90);
        let p = o.applying(Preset::Sharp);
        assert!(p.always_on_top);
        assert_eq!(p.render_driver, Some(RenderDriver::OpenGl));
        assert_eq!(p.rotation_lock, RotationLock::Locked(90));
        assert!(MirrorOptions::preset(Preset::Balanced).is_untouched_balanced());
        assert!(!MirrorOptions::preset(Preset::Sharp).is_untouched_balanced());
    }

    #[test]
    fn bridge_tuning() {
        let c = ScrcpyConfig::new(ScrcpyMode::Screen(MirrorOptions::preset(Preset::Balanced)))
            .tuned_for_bridge();
        let ScrcpyMode::Screen(o) = &c.mode else {
            panic!("screen")
        };
        assert_eq!(o.max_size, Some(1600));
        assert_eq!(o.bit_rate, Some(6_000_000));
        let live = WifiTuning { video_buffer_ms: None, audio_buffer_ms: None, ..WifiTuning::BRIDGE };
        assert_eq!(c.wifi_tuning, Some(live));

        let c = ScrcpyConfig::new(ScrcpyMode::Screen(MirrorOptions::preset(Preset::Sharp)))
            .tuned_for_bridge();
        let ScrcpyMode::Screen(o) = &c.mode else {
            panic!("screen")
        };
        assert_eq!(o.max_size, Some(1600));
        assert_eq!(o.bit_rate, Some(8_000_000));
        assert_eq!(o.codec, VideoCodec::H265);

        let d =
            ScrcpyConfig::new(ScrcpyMode::Desktop(DesktopOptions::default())).tuned_for_bridge();
        let ScrcpyMode::Desktop(o) = &d.mode else {
            panic!("desktop")
        };
        assert_eq!(
            (o.width, o.height, o.bit_rate),
            (1920, 1080, Some(8_000_000))
        );

        let mut custom = ScrcpyConfig::new(ScrcpyMode::Camera(CameraOptions::default()));
        custom.wifi_tuning = Some(WifiTuning {
            video_buffer_ms: Some(10),
            max_bit_rate: Some(20_000_000),
            ..Default::default()
        });
        let t = route::apply(&custom, route::Route::Bridge)
            .wifi_tuning
            .unwrap_or_default();
        assert_eq!(t.video_buffer_ms, None, "the camera is live");
        assert_eq!(t.max_bit_rate, Some(8_000_000));

        let usb = route::apply(&custom, route::Route::Usb);
        assert_eq!(usb, custom);
        assert_eq!(
            route::for_serial(Some("127.0.0.1:50000"), |s| s.starts_with("127.")),
            route::Route::Bridge
        );
        assert_eq!(route::for_serial(None, |_| true), route::Route::Usb);
    }

    #[test]
    fn camera_audio_rules() {
        let mut o = CameraOptions::default();
        assert!(!o.captures_audio());
        o.audio_enabled = true;
        assert!(o.captures_audio() && o.plays_audio());
        o.record = Some(RecordOptions {
            path: "/tmp/a.mp4".into(),
            format: None,
            audio: false,
        });
        assert!(!o.captures_audio());
        o.record = Some(RecordOptions {
            path: "/tmp/a.mp4".into(),
            format: None,
            audio: true,
        });
        o.audio_enabled = false;
        assert!(o.captures_audio() && !o.plays_audio());
        assert!(o.preview_only().record.is_none());
    }

    #[test]
    fn window_titles() {
        assert_eq!(
            window_title::app_window("YouTube", "com.google.android.youtube"),
            "Conduit · YouTube"
        );
        assert_eq!(
            window_title::app_window("  My\n\tApp  ", "x.y"),
            "Conduit · My App"
        );
        assert_eq!(
            window_title::app_window("\u{202E}\u{200B}", "com.a.b"),
            "Conduit · com.a.b"
        );
        assert_eq!(window_title::app_window("", ""), "Conduit · App");
        let long = "a".repeat(80);
        let t = window_title::app_window(&long, "x.y");
        assert_eq!(t, format!("Conduit · {}…", "a".repeat(64)));
        // A ZWJ family emoji counts as one character but several scalars.
        let family = "👨\u{200D}👩\u{200D}👧";
        let name = family.repeat(30);
        let cleaned = window_title::clean_name(&name).unwrap_or_default();
        assert!(cleaned.ends_with('…'));
        assert!(cleaned.chars().count() <= window_title::MAX_NAME_SCALARS + 1);
    }
}
