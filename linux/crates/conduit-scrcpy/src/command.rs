//! Turns a [`ScrcpyConfig`] into scrcpy 5.x arguments (port of Scrcpy/ScrcpyCommandBuilder.swift).
//!
//! The result is an argument vector for `Command::args`; no shell is ever involved. Every value is
//! validated or generated from typed fields, and package names must match the Android package
//! grammar before they reach `--start-app`. The flag order is the macOS builder's, so the two ports
//! stay comparable line by line.
//!
//! Linux additions: `--render-driver` only when one is pinned, `--v4l2-sink=/dev/videoN` and
//! `--no-window` for the camera.

use std::path::Path;

use crate::config::{
    AppWindowOptions, CameraAspectRatio, CameraOptions, ConfigError, DesktopOptions, MirrorOptions,
    RecordFormat, RecordOptions, RenderDriver, RotationLock, ScrcpyConfig, ScrcpyMode, VideoCodec,
    WifiTuning, WindowFrame,
};
use crate::names;

/// Valid `--capture-orientation` angles.
pub const CAPTURE_ORIENTATIONS: [u16; 4] = [0, 90, 180, 270];

const BUFFER_MAX_MS: u32 = 1000;
const BIT_RATE_RANGE: std::ops::RangeInclusive<u32> = 100_000..=200_000_000;
const FPS_RANGE: std::ops::RangeInclusive<u32> = 1..=240;
const MAX_SIZE_RANGE: std::ops::RangeInclusive<u32> = 64..=8192;
const DISPLAY_SIDE_RANGE: std::ops::RangeInclusive<u32> = 320..=7680;
const DPI_RANGE: std::ops::RangeInclusive<u32> = 72..=640;
const WINDOW_ORIGIN_RANGE: std::ops::RangeInclusive<i32> = -32_768..=32_768;
const WINDOW_SIZE_RANGE: std::ops::RangeInclusive<i32> = 160..=16_384;
/// PC Mode's own `--video-buffer`.
const DESKTOP_VIDEO_BUFFER_MS: u32 = 100;

/// scrcpy arguments for `config` (without the program name).
pub fn arguments(config: &ScrcpyConfig) -> Result<Vec<String>, ConfigError> {
    let mut args = Vec::new();
    if let Some(serial) = &config.serial {
        if !names::is_valid_serial(serial) {
            return Err(ConfigError::InvalidSerial);
        }
        args.push(format!("--serial={serial}"));
    }
    match &config.mode {
        ScrcpyMode::Screen(o) => append_screen(o, &mut args)?,
        ScrcpyMode::Desktop(o) => append_desktop(o, config.wifi_tuning.as_ref(), &mut args)?,
        ScrcpyMode::Camera(o) => append_camera(o, &mut args)?,
        ScrcpyMode::AppWindow(o) => append_app_window(o, &mut args)?,
    }
    if let Some(tuning) = &config.wifi_tuning {
        append_wifi_tuning(tuning, &config.mode, &mut args)?;
    }
    if let Some(title) = config.window_title.as_deref().map(sanitized_title) {
        if !title.is_empty() {
            args.push(format!("--window-title={title}"));
        }
    }
    Ok(args)
}

// MARK: Wi-Fi bridge tuning

fn append_wifi_tuning(
    t: &WifiTuning,
    mode: &ScrcpyMode,
    args: &mut Vec<String>,
) -> Result<(), ConfigError> {
    // The camera has no input to control; PC Mode and App Windows may set their own keyboard.
    if let Some(keyboard) = t.keyboard {
        if !matches!(mode, ScrcpyMode::Camera(_)) && own_keyboard(mode).is_none() {
            args.push(format!("--keyboard={}", keyboard.as_str()));
        }
    }
    // PC Mode already sets its own (larger) video buffer.
    if let Some(ms) = t.video_buffer_ms {
        if !matches!(mode, ScrcpyMode::Desktop(_)) {
            if ms > BUFFER_MAX_MS {
                return Err(ConfigError::InvalidValue("videoBuffer"));
            }
            args.push(format!("--video-buffer={ms}"));
        }
    }
    if let Some(ms) = t.audio_buffer_ms {
        if audio_enabled(mode) {
            if ms > BUFFER_MAX_MS {
                return Err(ConfigError::InvalidValue("audioBuffer"));
            }
            args.push(format!("--audio-buffer={ms}"));
        }
    }
    // Camera and App Windows carry no bit rate of their own.
    if let Some(b) = t.max_bit_rate {
        if !sets_own_bit_rate(mode) {
            if !BIT_RATE_RANGE.contains(&b) {
                return Err(ConfigError::InvalidValue("bitRate"));
            }
            args.push(format!("--video-bit-rate={b}"));
        }
    }
    Ok(())
}

fn sets_own_bit_rate(mode: &ScrcpyMode) -> bool {
    match mode {
        ScrcpyMode::Screen(o) => o.bit_rate.is_some(),
        ScrcpyMode::Desktop(o) => o.bit_rate.is_some(),
        ScrcpyMode::Camera(o) => o.bit_rate.is_some(),
        ScrcpyMode::AppWindow(_) => false,
    }
}

fn own_keyboard(mode: &ScrcpyMode) -> Option<crate::config::KeyboardMode> {
    match mode {
        ScrcpyMode::Desktop(o) => o.keyboard,
        ScrcpyMode::AppWindow(o) => o.keyboard,
        ScrcpyMode::Screen(_) | ScrcpyMode::Camera(_) => None,
    }
}

/// Only add an audio buffer when the session forwards audio.
fn audio_enabled(mode: &ScrcpyMode) -> bool {
    match mode {
        ScrcpyMode::Screen(o) => o.audio_enabled,
        ScrcpyMode::Desktop(o) => o.audio_enabled,
        ScrcpyMode::Camera(o) => o.plays_audio(),
        ScrcpyMode::AppWindow(_) => false,
    }
}

// MARK: Modes

fn push_render_driver(driver: Option<RenderDriver>, args: &mut Vec<String>) {
    if let Some(d) = driver {
        args.push(format!("--render-driver={}", d.as_str()));
    }
}

fn append_screen(o: &MirrorOptions, args: &mut Vec<String>) -> Result<(), ConfigError> {
    if o.flex_display {
        // scrcpy only resizes displays it created: mirror on a virtual display that follows the window.
        args.push("--new-display".into());
        args.push("--flex-display".into());
    }
    append_quality(o.max_size, o.max_fps, o.bit_rate, o.codec, args)?;
    push_render_driver(o.render_driver, args);
    match o.rotation_lock {
        RotationLock::Unlocked => {}
        RotationLock::Initial => args.push("--capture-orientation=@".into()),
        RotationLock::Locked(deg) => {
            if !CAPTURE_ORIENTATIONS.contains(&deg) {
                return Err(ConfigError::InvalidOrientation);
            }
            args.push(format!("--capture-orientation=@{deg}"));
        }
    }
    if !o.audio_enabled {
        args.push("--no-audio".into());
    }
    if o.stay_awake {
        args.push("--stay-awake".into());
    }
    if o.screen_off {
        args.push("--turn-screen-off".into());
    }
    if o.always_on_top {
        args.push("--always-on-top".into());
    }
    if o.borderless {
        args.push("--window-borderless".into());
    }
    if let Some(path) = &o.record_path {
        let path = valid_record_path(path).ok_or(ConfigError::InvalidValue("recordPath"))?;
        args.push(format!("--record={path}"));
    }
    if let Some((w, h)) = o.window_size {
        if !WINDOW_SIZE_RANGE.contains(&w) || !WINDOW_SIZE_RANGE.contains(&h) {
            return Err(ConfigError::InvalidValue("windowSize"));
        }
        args.push(format!("--window-width={w}"));
        args.push(format!("--window-height={h}"));
    }
    Ok(())
}

fn append_desktop(
    o: &DesktopOptions,
    tuning: Option<&WifiTuning>,
    args: &mut Vec<String>,
) -> Result<(), ConfigError> {
    args.push(format!(
        "--new-display={}",
        display_spec(o.width, o.height, Some(o.dpi))?
    ));
    if let Some(pkg) = &o.start_app {
        if !names::is_valid_package(pkg) {
            return Err(ConfigError::InvalidPackage);
        }
        args.push(format!("--start-app={pkg}"));
    }
    // One --video-buffer only: the larger of PC Mode's 100 ms and any Wi-Fi tuning.
    let buffer = DESKTOP_VIDEO_BUFFER_MS.max(tuning.and_then(|t| t.video_buffer_ms).unwrap_or(0));
    if buffer > BUFFER_MAX_MS {
        return Err(ConfigError::InvalidValue("videoBuffer"));
    }
    args.push("--keep-active".into());
    args.push(format!("--video-buffer={buffer}"));
    push_render_driver(o.render_driver, args);
    if let Some(f) = o.max_fps {
        if !FPS_RANGE.contains(&f) {
            return Err(ConfigError::InvalidValue("maxFPS"));
        }
        args.push(format!("--max-fps={f}"));
    }
    if let Some(b) = o.bit_rate {
        if !BIT_RATE_RANGE.contains(&b) {
            return Err(ConfigError::InvalidValue("bitRate"));
        }
        args.push(format!("--video-bit-rate={b}"));
    }
    if let Some(codec) = o.codec {
        args.push(format!("--video-codec={}", codec.as_str()));
    }
    if let Some(k) = o.keyboard {
        args.push(format!("--keyboard={}", k.as_str()));
    }
    if let Some(m) = o.mouse {
        args.push(format!("--mouse={}", m.as_str()));
    }
    if let Some(bind) = &o.mouse_bind {
        if !is_valid_mouse_bind(bind) {
            return Err(ConfigError::InvalidValue("mouseBind"));
        }
        args.push(format!("--mouse-bind={bind}"));
    }
    if let Some(ime) = o.ime_policy {
        args.push(format!("--display-ime-policy={}", ime.as_str()));
    }
    if o.move_apps_to_phone_on_close {
        args.push("--no-vd-destroy-content".into());
    }
    if !o.system_decorations {
        args.push("--no-vd-system-decorations".into());
    }
    if let Some(frame) = &o.window_frame {
        append_window_frame(frame, args)?;
    }
    if o.borderless {
        args.push("--window-borderless".into());
    }
    if !o.audio_enabled {
        args.push("--no-audio".into());
    }
    Ok(())
}

fn append_window_frame(f: &WindowFrame, args: &mut Vec<String>) -> Result<(), ConfigError> {
    if !WINDOW_ORIGIN_RANGE.contains(&f.x)
        || !WINDOW_ORIGIN_RANGE.contains(&f.y)
        || !WINDOW_SIZE_RANGE.contains(&f.width)
        || !WINDOW_SIZE_RANGE.contains(&f.height)
    {
        return Err(ConfigError::InvalidValue("windowFrame"));
    }
    args.push(format!("--window-x={}", f.x));
    args.push(format!("--window-y={}", f.y));
    args.push(format!("--window-width={}", f.width));
    args.push(format!("--window-height={}", f.height));
    Ok(())
}

/// One or two groups of exactly four of `+ - b h s n`, separated by `:`.
pub fn is_valid_mouse_bind(s: &str) -> bool {
    let groups: Vec<&str> = s.split(':').collect();
    (1..=2).contains(&groups.len())
        && groups
            .iter()
            .all(|g| g.chars().count() == 4 && g.chars().all(|c| "+-bhsn".contains(c)))
}

fn append_camera(o: &CameraOptions, args: &mut Vec<String>) -> Result<(), ConfigError> {
    if !CAPTURE_ORIENTATIONS.contains(&o.capture_orientation) {
        return Err(ConfigError::InvalidOrientation);
    }
    args.push("--video-source=camera".into());
    args.push(format!("--camera-facing={}", o.facing.as_str()));
    match o.aspect_ratio {
        None => {}
        Some(CameraAspectRatio::Sensor) => args.push("--camera-ar=sensor".into()),
        Some(CameraAspectRatio::Ratio { width, height }) => {
            if !(1..=100).contains(&width) || !(1..=100).contains(&height) {
                return Err(ConfigError::InvalidValue("aspectRatio"));
            }
            args.push(format!("--camera-ar={width}:{height}"));
        }
    }
    if let Some(m) = o.max_size {
        if !MAX_SIZE_RANGE.contains(&m) {
            return Err(ConfigError::InvalidValue("maxSize"));
        }
        args.push(format!("--max-size={m}"));
    }
    if let Some(zoom) = o.zoom {
        if !zoom.is_finite() || !(0.1..=100.0).contains(&zoom) {
            return Err(ConfigError::InvalidValue("zoom"));
        }
        args.push(format!("--camera-zoom={}", format_decimal(zoom)));
    }
    if let Some(f) = o.fps {
        if !FPS_RANGE.contains(&f) {
            return Err(ConfigError::InvalidValue("cameraFps"));
        }
        args.push(format!("--camera-fps={f}"));
    }
    if let Some(b) = o.bit_rate {
        if !BIT_RATE_RANGE.contains(&b) {
            return Err(ConfigError::InvalidValue("bitRate"));
        }
        args.push(format!("--video-bit-rate={b}"));
    }
    if o.torch && o.facing == crate::config::CameraFacing::Back {
        args.push("--camera-torch".into());
    }
    args.push(format!("--capture-orientation={}", o.capture_orientation));
    push_render_driver(o.render_driver, args);
    let format = append_recording(o.record.as_ref(), args)?;
    if o.captures_audio() {
        // Explicit, although scrcpy picks the microphone for a camera source by itself.
        args.push("--audio-source=mic".into());
        // Recording without listening: no playback, so no echo through the speakers.
        if !o.plays_audio() {
            args.push("--no-audio-playback".into());
        }
        // Opus in MP4 is not supported by every player; AAC is. MKV keeps Opus.
        if format == Some(RecordFormat::Mp4) {
            args.push("--audio-codec=aac".into());
        }
    } else {
        args.push("--no-audio".into());
    }
    if let Some(sink) = &o.v4l2_sink {
        let sink = valid_v4l2_sink(sink).ok_or(ConfigError::InvalidValue("v4l2Sink"))?;
        args.push(format!("--v4l2-sink={sink}"));
    }
    if !o.show_window {
        // Without a window the stream must go somewhere.
        if o.v4l2_sink.is_none() && o.record.is_none() {
            return Err(ConfigError::InvalidValue("noWindow"));
        }
        args.push("--no-window".into());
    }
    Ok(())
}

/// `--record` / `--record-format`. Returns the container in use, `None` when not recording.
fn append_recording(
    record: Option<&RecordOptions>,
    args: &mut Vec<String>,
) -> Result<Option<RecordFormat>, ConfigError> {
    let Some(r) = record else { return Ok(None) };
    let path = valid_record_path(&r.path).ok_or(ConfigError::InvalidValue("recordPath"))?;
    let implied = r
        .path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(RecordFormat::from_extension)
        .ok_or(ConfigError::InvalidValue("recordPath"))?;
    if let Some(f) = r.format {
        if f != implied {
            return Err(ConfigError::InvalidValue("recordFormat"));
        }
    }
    args.push(format!("--record={path}"));
    if let Some(f) = r.format {
        args.push(format!("--record-format={}", f.as_str()));
    }
    Ok(Some(r.format.unwrap_or(implied)))
}

fn append_app_window(o: &AppWindowOptions, args: &mut Vec<String>) -> Result<(), ConfigError> {
    if !names::is_valid_package(&o.package) {
        return Err(ConfigError::InvalidPackage);
    }
    match (o.width, o.height) {
        (Some(w), Some(h)) => args.push(format!("--new-display={}", display_spec(w, h, o.dpi)?)),
        (None, None) => match o.dpi {
            Some(dpi) => {
                if !DPI_RANGE.contains(&dpi) {
                    return Err(ConfigError::InvalidValue("dpi"));
                }
                args.push(format!("--new-display=/{dpi}"));
            }
            None => args.push("--new-display".into()),
        },
        _ => {
            return Err(ConfigError::InvalidValue(
                "width and height must be set together",
            ))
        }
    }
    if o.takes_running_app {
        // Else Android closes what is on the display with it.
        args.push("--no-vd-destroy-content".into());
    } else {
        args.push(format!("--start-app={}", o.package));
    }
    if !o.audio_enabled {
        args.push("--no-audio".into());
    }
    push_render_driver(o.render_driver, args);
    if let Some(k) = o.keyboard {
        args.push(format!("--keyboard={}", k.as_str()));
    }
    if let Some(m) = o.mouse {
        args.push(format!("--mouse={}", m.as_str()));
    }
    if let Some(bind) = &o.mouse_bind {
        if !is_valid_mouse_bind(bind) {
            return Err(ConfigError::InvalidValue("mouseBind"));
        }
        args.push(format!("--mouse-bind={bind}"));
    }
    if let Some(ime) = o.ime_policy {
        args.push(format!("--display-ime-policy={}", ime.as_str()));
    }
    Ok(())
}

// MARK: Helpers

fn append_quality(
    max_size: Option<u32>,
    max_fps: Option<u32>,
    bit_rate: Option<u32>,
    codec: VideoCodec,
    args: &mut Vec<String>,
) -> Result<(), ConfigError> {
    if let Some(m) = max_size {
        if !MAX_SIZE_RANGE.contains(&m) {
            return Err(ConfigError::InvalidValue("maxSize"));
        }
        args.push(format!("--max-size={m}"));
    }
    if let Some(f) = max_fps {
        if !FPS_RANGE.contains(&f) {
            return Err(ConfigError::InvalidValue("maxFPS"));
        }
        args.push(format!("--max-fps={f}"));
    }
    if let Some(b) = bit_rate {
        if !BIT_RATE_RANGE.contains(&b) {
            return Err(ConfigError::InvalidValue("bitRate"));
        }
        args.push(format!("--video-bit-rate={b}"));
    }
    args.push(format!("--video-codec={}", codec.as_str()));
    Ok(())
}

fn display_spec(width: u32, height: u32, dpi: Option<u32>) -> Result<String, ConfigError> {
    if !DISPLAY_SIDE_RANGE.contains(&width) || !DISPLAY_SIDE_RANGE.contains(&height) {
        return Err(ConfigError::InvalidValue("display size"));
    }
    match dpi {
        None => Ok(format!("{width}x{height}")),
        Some(d) if DPI_RANGE.contains(&d) => Ok(format!("{width}x{height}/{d}")),
        Some(_) => Err(ConfigError::InvalidValue("dpi")),
    }
}

/// "1.5", "2", "0.25": locale-independent, no exponent, trailing zeros dropped.
pub fn format_decimal(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0');
    s.trim_end_matches('.').to_string()
}

/// An absolute local `.mp4` / `.mkv` path: UTF-8, at most 1024 bytes, no control characters,
/// no `.` / `..` / empty components, not a folder, and a file name before the extension.
pub fn is_valid_record_path(path: &Path) -> bool {
    valid_record_path(path).is_some()
}

fn valid_record_path(path: &Path) -> Option<&str> {
    let s = path.to_str()?;
    if !s.starts_with('/') || s.ends_with('/') || s.len() > 1024 || s.chars().any(char::is_control)
    {
        return None;
    }
    if s[1..]
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let ext = path.extension()?.to_str()?;
    if stem.is_empty() || RecordFormat::from_extension(ext).is_none() {
        return None;
    }
    Some(s)
}

/// `/dev/videoN` with 1 to 4 digits.
pub fn is_valid_v4l2_sink(path: &Path) -> bool {
    valid_v4l2_sink(path).is_some()
}

fn valid_v4l2_sink(path: &Path) -> Option<&str> {
    let s = path.to_str()?;
    let n = s.strip_prefix("/dev/video")?;
    (!n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit())).then_some(s)
}

/// Control characters removed, at most 128 characters.
fn sanitized_title(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).take(128).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::*;
    use std::path::PathBuf;

    fn args(mode: ScrcpyMode) -> Vec<String> {
        arguments(&ScrcpyConfig::new(mode)).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn balanced_mirror() {
        assert_eq!(
            args(ScrcpyMode::Screen(MirrorOptions::preset(Preset::Balanced))),
            [
                "--max-size=1920",
                "--max-fps=60",
                "--video-bit-rate=8000000",
                "--video-codec=h264"
            ]
        );
    }

    #[test]
    fn mirror_with_everything() {
        let o = MirrorOptions {
            flex_display: true,
            render_driver: Some(RenderDriver::OpenGl),
            rotation_lock: RotationLock::Locked(90),
            audio_enabled: false,
            stay_awake: true,
            screen_off: true,
            always_on_top: true,
            borderless: true,
            record_path: Some(PathBuf::from("/home/u/Videos/a.mkv")),
            ..MirrorOptions::preset(Preset::Sharp)
        };
        let c = ScrcpyConfig::new(ScrcpyMode::Screen(o))
            .with_serial("ABC123")
            .with_title("Conduit · Mirror");
        assert_eq!(
            arguments(&c).unwrap_or_default(),
            [
                "--serial=ABC123",
                "--new-display",
                "--flex-display",
                "--max-fps=60",
                "--video-bit-rate=16000000",
                "--video-codec=h265",
                "--render-driver=opengl",
                "--capture-orientation=@90",
                "--no-audio",
                "--stay-awake",
                "--turn-screen-off",
                "--always-on-top",
                "--window-borderless",
                "--record=/home/u/Videos/a.mkv",
                "--window-title=Conduit · Mirror",
            ]
        );
        let initial = MirrorOptions {
            rotation_lock: RotationLock::Initial,
            ..Default::default()
        };
        assert!(args(ScrcpyMode::Screen(initial)).contains(&"--capture-orientation=@".to_string()));
        let bad = MirrorOptions {
            rotation_lock: RotationLock::Locked(45),
            ..Default::default()
        };
        assert_eq!(
            arguments(&ScrcpyConfig::new(ScrcpyMode::Screen(bad))),
            Err(ConfigError::InvalidOrientation)
        );
    }

    #[test]
    fn pc_mode() {
        let o = DesktopOptions {
            width: 2560,
            height: 1408,
            dpi: 240,
            start_app: Some("com.conduit.companion".into()),
            codec: Some(VideoCodec::H265),
            bit_rate: Some(20_000_000),
            max_fps: Some(60),
            window_frame: Some(WindowFrame {
                x: 0,
                y: 0,
                width: 1280,
                height: 704,
            }),
            borderless: true,
            keyboard: Some(KeyboardMode::Uhid),
            mouse: Some(MouseMode::Sdk),
            mouse_bind: Some(MOUSE_BIND_FORWARD_ALL.into()),
            ime_policy: Some(ImePolicy::Local),
            move_apps_to_phone_on_close: true,
            system_decorations: false,
            ..Default::default()
        };
        let c = ScrcpyConfig::new(ScrcpyMode::Desktop(o))
            .with_title(crate::config::window_title::PC_MODE);
        assert_eq!(
            arguments(&c).unwrap_or_default(),
            [
                "--new-display=2560x1408/240",
                "--start-app=com.conduit.companion",
                "--keep-active",
                "--video-buffer=100",
                "--max-fps=60",
                "--video-bit-rate=20000000",
                "--video-codec=h265",
                "--keyboard=uhid",
                "--mouse=sdk",
                "--mouse-bind=++++:bhsn",
                "--display-ime-policy=local",
                "--no-vd-destroy-content",
                "--no-vd-system-decorations",
                "--window-x=0",
                "--window-y=0",
                "--window-width=1280",
                "--window-height=704",
                "--window-borderless",
                "--window-title=Conduit · PC Mode",
            ]
        );
    }

    #[test]
    fn pc_mode_over_bridge_keeps_one_buffer_and_own_keyboard() {
        let o = DesktopOptions {
            keyboard: Some(KeyboardMode::Sdk),
            audio_enabled: false,
            ..Default::default()
        };
        let c = ScrcpyConfig::new(ScrcpyMode::Desktop(o)).tuned_for_bridge();
        let a = arguments(&c).unwrap_or_default();
        assert_eq!(
            a.iter()
                .filter(|s| s.starts_with("--video-buffer="))
                .count(),
            1
        );
        assert!(a.contains(&"--video-buffer=100".to_string()));
        assert!(a.contains(&"--keyboard=sdk".to_string()));
        assert!(!a.contains(&"--keyboard=uhid".to_string()));
        assert!(a.contains(&"--video-bit-rate=8000000".to_string()));
        assert!(!a.iter().any(|s| s.starts_with("--audio-buffer")));
        assert!(a.contains(&"--no-audio".to_string()));
    }

    #[test]
    fn mirror_over_bridge() {
        let c = ScrcpyConfig::new(ScrcpyMode::Screen(MirrorOptions::preset(Preset::Balanced)))
            .with_serial("127.0.0.1:50001")
            .tuned_for_bridge();
        assert_eq!(
            arguments(&c).unwrap_or_default(),
            [
                "--serial=127.0.0.1:50001",
                "--max-size=1600",
                "--max-fps=60",
                "--video-bit-rate=6000000",
                "--video-codec=h264",
                "--keyboard=uhid",
            ]
        );
    }

    #[test]
    fn what_forwards_the_phones_sound() {
        let forwards = |m: ScrcpyMode| ScrcpyConfig::new(m).forwards_phone_sound();
        assert!(forwards(ScrcpyMode::Screen(MirrorOptions::default())));
        assert!(forwards(ScrcpyMode::Desktop(DesktopOptions::default())));
        assert!(forwards(ScrcpyMode::AppWindow(AppWindowOptions::conduit_default("com.a.b"))));
        // The microphone, which leaves the phone's own sound alone.
        assert!(!forwards(ScrcpyMode::Camera(CameraOptions { audio_enabled: true, ..CameraOptions::default() })));
    }

    /// Two windows that both play it are heard twice.
    #[test]
    fn a_window_without_the_phones_sound() {
        for mode in [
            ScrcpyMode::Screen(MirrorOptions::default()),
            ScrcpyMode::Desktop(DesktopOptions::default()),
            ScrcpyMode::AppWindow(AppWindowOptions::conduit_default("com.a.b")),
        ] {
            let config = ScrcpyConfig::new(mode);
            assert!(!arguments(&config).unwrap_or_default().contains(&"--no-audio".to_string()));
            let quiet = config.without_phone_sound();
            assert!(!quiet.forwards_phone_sound());
            let a = arguments(&quiet.tuned_for_bridge()).unwrap_or_default();
            assert!(a.contains(&"--no-audio".to_string()));
            assert!(!a.iter().any(|s| s.starts_with("--audio-buffer")));
        }
        // A recording keeps its sound.
        let take = MirrorOptions { record_path: Some("/tmp/take.mkv".into()), ..MirrorOptions::default() };
        let take = ScrcpyConfig::new(ScrcpyMode::Screen(take));
        assert_eq!(take.clone().without_phone_sound(), take);
    }

    #[test]
    fn app_window_default() {
        let o = AppWindowOptions::conduit_default("com.google.android.youtube");
        let c = ScrcpyConfig::new(ScrcpyMode::AppWindow(o)).with_title(
            crate::config::window_title::app_window("YouTube", "com.google.android.youtube"),
        );
        assert_eq!(
            arguments(&c).unwrap_or_default(),
            [
                "--new-display",
                "--start-app=com.google.android.youtube",
                "--keyboard=uhid",
                "--mouse=sdk",
                "--mouse-bind=++++:bhsn",
                "--display-ime-policy=local",
                "--window-title=Conduit · YouTube",
            ]
        );
        // "Continue here": nothing is started, and the app outlives its window. Always the phone's own size.
        let running = args(ScrcpyMode::AppWindow(AppWindowOptions::continued("org.a.b")));
        assert_eq!(running[..2], ["--new-display", "--no-vd-destroy-content"]);
        assert!(!running.iter().any(|a| a.starts_with("--start-app") || a.contains("org.a.b")));
        // A keyboard the phone's screen does not have would start the app's page over.
        assert!(running.iter().any(|a| a == "--keyboard=sdk"));
        let sized = AppWindowOptions {
            width: Some(1080),
            height: Some(2400),
            dpi: Some(440),
            ..AppWindowOptions::new("a.b")
        };
        assert_eq!(
            args(ScrcpyMode::AppWindow(sized))[0],
            "--new-display=1080x2400/440"
        );
        let dpi_only = AppWindowOptions {
            dpi: Some(320),
            ..AppWindowOptions::new("a.b")
        };
        assert_eq!(
            args(ScrcpyMode::AppWindow(dpi_only))[0],
            "--new-display=/320"
        );
        let half = AppWindowOptions {
            width: Some(1080),
            ..AppWindowOptions::new("a.b")
        };
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::AppWindow(half))).is_err());
        let evil = AppWindowOptions::new("com.x;reboot");
        assert_eq!(
            arguments(&ScrcpyConfig::new(ScrcpyMode::AppWindow(evil))),
            Err(ConfigError::InvalidPackage)
        );
        let app_bridge = ScrcpyConfig::new(ScrcpyMode::AppWindow(AppWindowOptions::new("a.b")))
            .tuned_for_bridge();
        let a = arguments(&app_bridge).unwrap_or_default();
        assert!(a.contains(&"--keyboard=uhid".to_string()));
        assert!(a.contains(&"--video-bit-rate=8000000".to_string()));
    }

    #[test]
    fn camera_preview() {
        let o = CameraOptions {
            aspect_ratio: Some(CameraAspectRatio::SIXTEEN_BY_NINE),
            max_size: Some(1920),
            zoom: Some(1.5),
            torch: true,
            capture_orientation: 90,
            ..Default::default()
        };
        assert_eq!(
            args(ScrcpyMode::Camera(o)),
            [
                "--video-source=camera",
                "--camera-facing=back",
                "--camera-ar=16:9",
                "--max-size=1920",
                "--camera-zoom=1.5",
                "--camera-torch",
                "--capture-orientation=90",
                "--no-audio",
            ]
        );
        let front = CameraOptions {
            facing: CameraFacing::Front,
            torch: true,
            audio_enabled: true,
            ..Default::default()
        };
        let a = args(ScrcpyMode::Camera(front));
        assert!(!a.contains(&"--camera-torch".to_string()));
        assert!(a.contains(&"--audio-source=mic".to_string()));
        assert!(!a.contains(&"--no-audio-playback".to_string()));
    }

    #[test]
    fn camera_recording_and_sink() {
        let o = CameraOptions {
            record: Some(RecordOptions {
                path: "/home/u/Videos/Conduit/Conduit-Camera-2026-12-18-101500.mp4".into(),
                format: Some(RecordFormat::Mp4),
                audio: true,
            }),
            v4l2_sink: Some("/dev/video10".into()),
            show_window: false,
            ..Default::default()
        };
        assert_eq!(
            args(ScrcpyMode::Camera(o)),
            [
                "--video-source=camera",
                "--camera-facing=back",
                "--capture-orientation=0",
                "--record=/home/u/Videos/Conduit/Conduit-Camera-2026-12-18-101500.mp4",
                "--record-format=mp4",
                "--audio-source=mic",
                "--no-audio-playback",
                "--audio-codec=aac",
                "--v4l2-sink=/dev/video10",
                "--no-window",
            ]
        );
        let mkv = CameraOptions {
            record: Some(RecordOptions {
                path: "/a/b.mkv".into(),
                format: None,
                audio: true,
            }),
            ..Default::default()
        };
        let a = args(ScrcpyMode::Camera(mkv));
        assert!(!a.iter().any(|s| s.starts_with("--audio-codec")));
        let mismatch = CameraOptions {
            record: Some(RecordOptions {
                path: "/a/b.mkv".into(),
                format: Some(RecordFormat::Mp4),
                audio: false,
            }),
            ..Default::default()
        };
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::Camera(mismatch))).is_err());
        let headless = CameraOptions {
            show_window: false,
            ..Default::default()
        };
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::Camera(headless))).is_err());
        let bad_sink = CameraOptions {
            v4l2_sink: Some("/dev/sda".into()),
            ..Default::default()
        };
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::Camera(bad_sink))).is_err());
        let bad_zoom = CameraOptions {
            zoom: Some(f64::NAN),
            ..Default::default()
        };
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::Camera(bad_zoom))).is_err());
    }

    #[test]
    fn camera_quality_and_mirror_window_size() {
        let o = CameraOptions { fps: Some(60), bit_rate: Some(12_000_000), ..Default::default() };
        let a = args(ScrcpyMode::Camera(o.clone()));
        assert!(a.contains(&"--camera-fps=60".to_string()));
        assert!(a.contains(&"--video-bit-rate=12000000".to_string()));
        // Over the bridge the camera's own bit rate is capped and not repeated by the tuning.
        let c = ScrcpyConfig::new(ScrcpyMode::Camera(o)).tuned_for_bridge();
        let a = arguments(&c).unwrap_or_default();
        assert_eq!(a.iter().filter(|s| s.starts_with("--video-bit-rate")).count(), 1);
        assert!(a.contains(&"--video-bit-rate=8000000".to_string()));
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::Camera(CameraOptions { fps: Some(0), ..Default::default() }))).is_err());

        let m = MirrorOptions { window_size: Some((405, 900)), ..MirrorOptions::preset(Preset::DataSaver) };
        let a = args(ScrcpyMode::Screen(m));
        assert!(a.contains(&"--window-width=405".to_string()));
        assert!(a.contains(&"--window-height=900".to_string()));
        assert!(a.contains(&"--max-size=1024".to_string()));
        assert!(a.contains(&"--max-fps=30".to_string()));
        let bad = MirrorOptions { window_size: Some((10, 900)), ..Default::default() };
        assert!(arguments(&ScrcpyConfig::new(ScrcpyMode::Screen(bad))).is_err());
    }

    #[test]
    fn validators() {
        assert!(is_valid_mouse_bind("++++:bhsn"));
        assert!(is_valid_mouse_bind("bhsn"));
        assert!(!is_valid_mouse_bind("bhs"));
        assert!(!is_valid_mouse_bind("++++:bhsn:++++"));
        assert!(!is_valid_mouse_bind("++x+"));
        assert!(is_valid_record_path(Path::new("/a/b.MP4")));
        assert!(!is_valid_record_path(Path::new("a/b.mp4")));
        assert!(!is_valid_record_path(Path::new("/a/../b.mp4")));
        assert!(!is_valid_record_path(Path::new("/a//b.mp4")));
        assert!(!is_valid_record_path(Path::new("/a/.mp4")));
        assert!(!is_valid_record_path(Path::new("/a/b.mov")));
        assert!(!is_valid_record_path(Path::new("/a/b\n.mp4")));
        assert!(is_valid_v4l2_sink(Path::new("/dev/video0")));
        assert!(!is_valid_v4l2_sink(Path::new("/dev/video")));
        assert!(!is_valid_v4l2_sink(Path::new("/dev/video1;x")));
        assert_eq!(format_decimal(1.5), "1.5");
        assert_eq!(format_decimal(2.0), "2");
        assert_eq!(format_decimal(0.25), "0.25");
        assert_eq!(sanitized_title("a\u{7}b"), "ab");
        let bad_serial =
            ScrcpyConfig::new(ScrcpyMode::Screen(MirrorOptions::default())).with_serial("a b");
        assert_eq!(arguments(&bad_serial), Err(ConfigError::InvalidSerial));
    }
}
