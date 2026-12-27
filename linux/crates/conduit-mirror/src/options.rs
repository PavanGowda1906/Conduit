//! What to mirror and how, and the server parameters for it. Pure.

use std::time::Duration;

use conduit_adb::Serial;
use conduit_scrcpy::config::route::{BRIDGE_MAX_BIT_RATE, MIRROR_BRIDGE_MAX_SIZE};
use conduit_scrcpy::config::{CameraAspectRatio, CameraFacing, CameraOptions, ImePolicy, Preset, RotationLock};
use conduit_scrcpy::{names, DesktopOptions, MirrorOptions};

use crate::encoder;
use crate::demux::{AudioCodec, VideoCodec};
use crate::error::MirrorError;

const BIT_RATE: std::ops::RangeInclusive<u32> = 100_000..=200_000_000;
const FPS: std::ops::RangeInclusive<u32> = 1..=120;
const MAX_SIZE: std::ops::RangeInclusive<u32> = 64..=8192;
const DISPLAY_SIDE: std::ops::RangeInclusive<u32> = 320..=7680;
const DPI: std::ops::RangeInclusive<u32> = 72..=640;
/// Either side of a camera shape such as 16:9.
const RATIO: std::ops::RangeInclusive<u32> = 1..=100;
/// In hundredths; the phone keeps it within what the lens can do.
const ZOOM: std::ops::RangeInclusive<u32> = 10..=10_000;

/// The picture's source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoSource {
    /// The phone's own screen.
    MainDisplay { rotation: RotationLock },
    /// A new virtual display that exists as long as the session (PC Mode, app windows).
    NewDisplay(NewDisplay),
    /// A lens of the phone. There is no input, only its light ([`crate::MirrorControl::camera_torch`]). Needs
    /// Android 12.
    Camera(CameraSource),
    /// No picture and no input, only sound ([`SessionOptions::sound_alone`]). The session ends with the sound.
    Off,
}

/// A virtual display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDisplay {
    /// `None` takes the phone's size, or 1280x960 for a flexible display.
    pub size: Option<(u32, u32)>,
    /// `None` takes the phone's density scaled to the size, or 160 for a flexible display.
    pub dpi: Option<u32>,
    /// The display can be resized while it runs with [`crate::MirrorControl::resize_display`].
    pub flexible: bool,
    /// Android's own system bars and home screen on the display.
    pub system_decorations: bool,
    /// Close the display's apps with it; `false` moves them to the phone's screen.
    pub destroy_content: bool,
    /// Where the on-screen keyboard shows. `None` keeps Android's default (the phone's screen).
    pub ime: Option<ImePolicy>,
    /// Package to open once the display exists.
    pub start_app: Option<String>,
}

impl Default for NewDisplay {
    fn default() -> NewDisplay {
        NewDisplay {
            size: None,
            dpi: None,
            flexible: false,
            system_decorations: true,
            destroy_content: true,
            ime: None,
            start_app: None,
        }
    }
}

/// A lens and its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraSource {
    pub facing: CameraFacing,
    /// `None` leaves the shape to the phone.
    pub aspect: Option<CameraAspectRatio>,
    /// 250 is 2.5x.
    pub zoom_percent: u32,
    /// Only the back lens has a light.
    pub torch: bool,
    /// Clockwise turn of the picture: 0, 90, 180 or 270.
    pub orientation: u16,
}

/// Sound from the phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AudioChoice {
    Off,
    /// Uncompressed over the cable (1.5 Mbit/s, least delay), Opus over Wi-Fi.
    #[default]
    Auto,
    Codec(AudioCodec),
}

/// Everything about one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOptions {
    pub source: VideoSource,
    /// Longest side of the picture in pixels; `None` keeps the display's size.
    pub max_size: Option<u32>,
    /// 1 to 120. The phone sends fewer frames when less changes.
    pub max_fps: Option<u32>,
    /// Bits per second.
    pub video_bit_rate: Option<u32>,
    pub video_codec: VideoCodec,
    /// Android's own H.264 encoder ([`crate::find_software_encoder`]), for a phone whose video chip does not
    /// work. It gets H.264 and a smaller picture whatever else is asked for.
    pub software_encoder: Option<String>,
    pub audio: AudioChoice,
    /// Keep the sound on the phone's speaker too. Needs Android 13.
    pub audio_on_phone_too: bool,
    /// Keep the phone awake while it is plugged in. The old setting comes back when the session ends.
    pub stay_awake: bool,
    /// Count as user activity, so the display doesn't dim or lock.
    pub keep_active: bool,
    /// Turn the phone's panel off right after connecting; it keeps running. Restored at the end.
    pub screen_off: bool,
    /// Wake the phone if its screen is off when the session starts.
    pub power_on: bool,
    /// Report every change of the phone's clipboard to [`crate::MirrorSink::clipboard`].
    pub clipboard_sync: bool,
    /// Send the mouse as a true one through Conduit's helper on the phone ([`crate::true_mouse`]).
    pub true_mouse: bool,
    /// Longest wait from the start until the phone's picture stream is connected.
    pub connect_timeout: Duration,
}

impl Default for SessionOptions {
    fn default() -> SessionOptions {
        SessionOptions {
            source: VideoSource::MainDisplay { rotation: RotationLock::Unlocked },
            max_size: None,
            max_fps: Some(60),
            video_bit_rate: Some(8_000_000),
            video_codec: VideoCodec::H264,
            software_encoder: None,
            audio: AudioChoice::Auto,
            audio_on_phone_too: false,
            stay_awake: false,
            keep_active: false,
            screen_off: false,
            power_on: true,
            clipboard_sync: true,
            true_mouse: false,
            connect_timeout: Duration::from_secs(15),
        }
    }
}

fn codec(c: conduit_scrcpy::config::VideoCodec) -> VideoCodec {
    match c {
        conduit_scrcpy::config::VideoCodec::H264 => VideoCodec::H264,
        conduit_scrcpy::config::VideoCodec::H265 => VideoCodec::H265,
    }
}

impl SessionOptions {
    /// Mirror with the user's saved options. Window and recording options don't apply here.
    pub fn mirror(o: &MirrorOptions) -> SessionOptions {
        SessionOptions {
            source: if o.flex_display {
                VideoSource::NewDisplay(NewDisplay { flexible: true, ..NewDisplay::default() })
            } else {
                VideoSource::MainDisplay { rotation: o.rotation_lock }
            },
            max_size: o.max_size,
            max_fps: o.max_fps,
            video_bit_rate: o.bit_rate,
            video_codec: codec(o.codec),
            audio: if o.audio_enabled { AudioChoice::Auto } else { AudioChoice::Off },
            stay_awake: o.stay_awake,
            screen_off: o.screen_off,
            ..SessionOptions::default()
        }
    }

    /// PC Mode with the plan and settings the scrcpy window would get. `flexible` lets the display follow the
    /// window's size.
    pub fn desktop(o: &DesktopOptions, flexible: bool) -> SessionOptions {
        SessionOptions {
            source: VideoSource::NewDisplay(NewDisplay {
                size: Some((o.width, o.height)),
                dpi: Some(o.dpi),
                flexible,
                system_decorations: o.system_decorations,
                destroy_content: !o.move_apps_to_phone_on_close,
                ime: o.ime_policy,
                start_app: o.start_app.clone(),
            }),
            max_fps: o.max_fps,
            video_bit_rate: o.bit_rate,
            video_codec: o.codec.map_or(VideoCodec::H264, codec),
            audio: if o.audio_enabled { AudioChoice::Auto } else { AudioChoice::Off },
            keep_active: true,
            ..SessionOptions::default()
        }
    }

    /// The phone's camera with the options the scrcpy window would get. Its sound is the phone's microphone, for a
    /// recording. Window, webcam and recording options don't apply here.
    pub fn camera(o: &CameraOptions) -> SessionOptions {
        let zoom = o.zoom.filter(|z| z.is_finite()).unwrap_or(1.0) * 100.0;
        SessionOptions {
            source: VideoSource::Camera(CameraSource {
                facing: o.facing,
                aspect: o.aspect_ratio,
                // Far outside every lens at both ends; `server_params` refuses what is left.
                zoom_percent: zoom.round().clamp(0.0, 1e6) as u32,
                torch: o.torch && o.facing == CameraFacing::Back,
                orientation: o.capture_orientation,
            }),
            max_size: o.max_size,
            max_fps: None,
            video_bit_rate: o.bit_rate,
            audio: if o.audio_enabled { AudioChoice::Auto } else { AudioChoice::Off },
            power_on: false,
            clipboard_sync: false,
            ..SessionOptions::default()
        }
    }

    /// Nothing but the phone's sound, uncompressed on every route. The phone's own speaker is silent
    /// meanwhile and its screen stays as it is.
    pub fn sound_alone() -> SessionOptions {
        SessionOptions {
            source: VideoSource::Off,
            audio: AudioChoice::Codec(AudioCodec::RawS16Le),
            power_on: false,
            clipboard_sync: false,
            ..SessionOptions::default()
        }
    }

    /// The limits Conduit puts on every stream over its Wi-Fi bridge: at most 8 Mbit/s, and at most 1600 px
    /// for the phone's screen (a virtual display keeps its size). Unchanged for a USB serial.
    pub fn tuned_for(mut self, serial: &Serial) -> SessionOptions {
        if !serial.is_bridge() {
            return self;
        }
        let main = matches!(self.source, VideoSource::MainDisplay { .. });
        let balanced = SessionOptions::mirror(&MirrorOptions::preset(Preset::Balanced));
        let quality = |o: &SessionOptions| (o.max_size, o.max_fps, o.video_bit_rate, o.video_codec);
        if main && quality(&self) == quality(&SessionOptions::mirror(&MirrorOptions::preset(Preset::Game))) {
            // Twice the pictures would halve what each one gets of the bridge's bit rate.
            self.max_fps = Some(60);
        }
        if main && quality(&self) == quality(&balanced) {
            let wifi = SessionOptions::mirror(&MirrorOptions::preset(Preset::Wifi));
            (self.max_size, self.max_fps, self.video_bit_rate, self.video_codec) = quality(&wifi);
        }
        self.video_bit_rate = Some(self.video_bit_rate.unwrap_or(BRIDGE_MAX_BIT_RATE).min(BRIDGE_MAX_BIT_RATE));
        if main {
            self.max_size = Some(self.max_size.unwrap_or(MIRROR_BRIDGE_MAX_SIZE).min(MIRROR_BRIDGE_MAX_SIZE));
        }
        self
    }

    pub(crate) fn is_flexible(&self) -> bool {
        matches!(&self.source, VideoSource::NewDisplay(d) if d.flexible)
    }

    pub fn is_camera(&self) -> bool {
        matches!(self.source, VideoSource::Camera(_))
    }

    pub(crate) fn has_audio(&self) -> bool {
        self.audio != AudioChoice::Off
    }

    /// Without a picture there is no input either.
    pub(crate) fn has_picture(&self) -> bool {
        self.source != VideoSource::Off
    }

    /// The picture is the display as it is, so a place in one is the same place in the other: what the mouse
    /// helper depends on. A locked picture stays as it is when the phone's screen turns.
    pub(crate) fn pictures_the_whole_display(&self) -> bool {
        match &self.source {
            VideoSource::MainDisplay { rotation } => *rotation == RotationLock::Unlocked,
            VideoSource::NewDisplay(_) => true,
            VideoSource::Camera(_) | VideoSource::Off => false,
        }
    }

    /// Parameters after the version and `scid`. Names and values are the ones `Options.java` parses; only
    /// what differs from the server's default is sent.
    pub(crate) fn server_params(&self, serial: &Serial) -> Result<Vec<String>, MirrorError> {
        let in_range = |v: Option<u32>, range: std::ops::RangeInclusive<u32>, name| match v {
            Some(v) if !range.contains(&v) => Err(MirrorError::InvalidOption(name)),
            v => Ok(v),
        };
        let mut p = vec!["tunnel_forward=true".to_owned(), "log_level=info".to_owned()];
        if !self.has_picture() {
            if !self.has_audio() {
                return Err(MirrorError::InvalidOption("neither picture nor sound"));
            }
            p.push("video=false".into());
            p.push("control=false".into());
            self.push_audio(serial, &mut p);
            p.push("power_on=false".into());
            return Ok(p);
        }
        let software = self.software_encoder.as_deref();
        if software.is_some_and(|n| !encoder::is_valid_encoder(n)) {
            return Err(MirrorError::InvalidOption("video encoder"));
        }
        let (side, rate) = encoder::limits(matches!(self.source, VideoSource::NewDisplay(_)));
        let capped = |v: Option<u32>, limit: u32| if software.is_some() { Some(v.unwrap_or(limit).min(limit)) } else { v };
        if let Some(v) = capped(in_range(self.max_size, MAX_SIZE, "picture size")?, side) {
            p.push(format!("max_size={v}"));
        }
        if let Some(v) = capped(in_range(self.max_fps, FPS, "frame rate")?, rate) {
            p.push(format!("max_fps={v}"));
        }
        if let Some(v) = in_range(self.video_bit_rate, BIT_RATE, "bit rate")? {
            p.push(format!("video_bit_rate={v}"));
        }
        if let Some(name) = software {
            p.push(format!("video_encoder={name}"));
        } else if self.video_codec == VideoCodec::H265 {
            p.push("video_codec=h265".into());
        }
        self.push_audio(serial, &mut p);
        if self.stay_awake {
            p.push("stay_awake=true".into());
        }
        if self.keep_active {
            p.push("keep_active=true".into());
        }
        if !self.power_on {
            p.push("power_on=false".into());
        }
        if !self.clipboard_sync {
            p.push("clipboard_autosync=false".into());
        }
        match &self.source {
            VideoSource::MainDisplay { rotation } => match rotation {
                RotationLock::Unlocked => {}
                RotationLock::Initial => p.push("capture_orientation=@".into()),
                RotationLock::Locked(deg @ (0 | 90 | 180 | 270)) => p.push(format!("capture_orientation=@{deg}")),
                RotationLock::Locked(_) => return Err(MirrorError::InvalidOption("rotation")),
            },
            VideoSource::NewDisplay(d) => d.push_params(&mut p)?,
            VideoSource::Camera(c) => c.push_params(&mut p)?,
            VideoSource::Off => {}
        }
        Ok(p)
    }

    fn push_audio(&self, serial: &Serial, p: &mut Vec<String>) {
        match (self.audio, serial.is_bridge()) {
            (AudioChoice::Off, _) => p.push("audio=false".into()),
            (AudioChoice::Codec(AudioCodec::RawS16Le), _) | (AudioChoice::Auto, false) => {
                p.push("audio_codec=raw".into());
            }
            // Opus is the server's default.
            (AudioChoice::Codec(AudioCodec::Opus), _) | (AudioChoice::Auto, true) => {}
        }
        if self.has_audio() && self.is_camera() {
            // What the phone plays has nothing to do with the picture.
            p.push("audio_source=mic".into());
        } else if self.has_audio() && self.audio_on_phone_too {
            p.push("audio_source=playback".into());
            p.push("audio_dup=true".into());
        }
    }
}

impl CameraSource {
    fn push_params(&self, p: &mut Vec<String>) -> Result<(), MirrorError> {
        p.push("video_source=camera".into());
        p.push(format!("camera_facing={}", self.facing.as_str()));
        match self.aspect {
            None => {}
            Some(CameraAspectRatio::Sensor) => p.push("camera_ar=sensor".into()),
            Some(CameraAspectRatio::Ratio { width, height }) => {
                if !RATIO.contains(&width) || !RATIO.contains(&height) {
                    return Err(MirrorError::InvalidOption("camera shape"));
                }
                p.push(format!("camera_ar={width}:{height}"));
            }
        }
        if !ZOOM.contains(&self.zoom_percent) {
            return Err(MirrorError::InvalidOption("camera zoom"));
        }
        if self.zoom_percent != 100 {
            p.push(format!("camera_zoom={}.{:02}", self.zoom_percent / 100, self.zoom_percent % 100));
        }
        if self.torch && self.facing == CameraFacing::Back {
            p.push("camera_torch=true".into());
        }
        match self.orientation {
            0 => {}
            deg @ (90 | 180 | 270) => p.push(format!("capture_orientation={deg}")),
            _ => return Err(MirrorError::InvalidOption("rotation")),
        }
        Ok(())
    }
}

impl NewDisplay {
    fn push_params(&self, p: &mut Vec<String>) -> Result<(), MirrorError> {
        if let Some((w, h)) = self.size {
            if !DISPLAY_SIDE.contains(&w) || !DISPLAY_SIDE.contains(&h) {
                return Err(MirrorError::InvalidOption("display size"));
            }
        }
        if self.dpi.is_some_and(|d| !DPI.contains(&d)) {
            return Err(MirrorError::InvalidOption("display density"));
        }
        if self.start_app.as_deref().is_some_and(|a| !names::is_valid_package(a)) {
            return Err(MirrorError::InvalidOption("package name"));
        }
        let size = self.size.map(|(w, h)| format!("{w}x{h}")).unwrap_or_default();
        let dpi = self.dpi.map(|d| format!("/{d}")).unwrap_or_default();
        p.push(format!("new_display={size}{dpi}"));
        if self.flexible {
            p.push("flex_display=true".into());
        }
        if !self.system_decorations {
            p.push("vd_system_decorations=false".into());
        }
        if !self.destroy_content {
            p.push("vd_destroy_content=false".into());
        }
        if let Some(ime) = self.ime {
            p.push(format!("display_ime_policy={}", ime.as_str()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_software_encoder_gets_h264_and_a_smaller_picture() {
        let mut o = SessionOptions {
            max_size: Some(1920),
            video_codec: VideoCodec::H265,
            software_encoder: Some("OMX.google.h264.encoder".into()),
            ..SessionOptions::default()
        };
        let p = o.server_params(&usb()).unwrap();
        for wanted in ["max_size=1024", "max_fps=60", "video_encoder=OMX.google.h264.encoder"] {
            assert!(p.iter().any(|w| w == wanted), "{wanted} in {p:?}");
        }
        assert!(!p.iter().any(|w| w.starts_with("video_codec=")));
        (o.max_size, o.max_fps) = (Some(800), Some(24));
        let p = o.server_params(&usb()).unwrap();
        assert!(p.contains(&"max_size=800".to_owned()) && p.contains(&"max_fps=24".to_owned()));
        // PC Mode's small text needs the size more than the rate.
        (o.max_size, o.max_fps) = (Some(1920), Some(60));
        o.source = VideoSource::NewDisplay(NewDisplay::default());
        let p = o.server_params(&usb()).unwrap();
        assert!(p.contains(&"max_size=1280".to_owned()) && p.contains(&"max_fps=30".to_owned()));
        o.software_encoder = Some("x y=1".into());
        assert!(matches!(o.server_params(&usb()), Err(MirrorError::InvalidOption(_))));
    }

    fn usb() -> Serial {
        Serial::parse("10AD0B1C2D").unwrap()
    }

    fn bridge() -> Serial {
        Serial::bridge(51234).unwrap()
    }

    #[test]
    fn default_mirror_on_the_cable() {
        assert_eq!(
            SessionOptions::default().server_params(&usb()).unwrap(),
            ["tunnel_forward=true", "log_level=info", "max_fps=60", "video_bit_rate=8000000", "audio_codec=raw"]
        );
    }

    // What scrcpy sends for the Mac's `--no-video --no-window --no-control --audio-codec=raw`.
    #[test]
    fn sound_alone_is_uncompressed_on_every_route() {
        let o = SessionOptions::sound_alone();
        for serial in [usb(), bridge()] {
            assert_eq!(
                o.clone().tuned_for(&serial).server_params(&serial).unwrap(),
                ["tunnel_forward=true", "log_level=info", "video=false", "control=false", "audio_codec=raw", "power_on=false"]
            );
        }
        let nothing = SessionOptions { audio: AudioChoice::Off, ..o };
        assert!(matches!(nothing.server_params(&usb()), Err(MirrorError::InvalidOption(_))));
    }

    // The same camera the scrcpy window shows (`append_camera` of conduit-scrcpy).
    #[test]
    fn a_camera_in_a_shape() {
        let camera = CameraOptions {
            facing: CameraFacing::Back,
            aspect_ratio: Some(CameraAspectRatio::SIXTEEN_BY_NINE),
            max_size: Some(1280),
            zoom: Some(2.5),
            bit_rate: Some(6_000_000),
            torch: true,
            capture_orientation: 90,
            ..CameraOptions::default()
        };
        assert_eq!(
            SessionOptions::camera(&camera).server_params(&usb()).unwrap(),
            [
                "tunnel_forward=true",
                "log_level=info",
                "max_size=1280",
                "video_bit_rate=6000000",
                "audio=false",
                "power_on=false",
                "clipboard_autosync=false",
                "video_source=camera",
                "camera_facing=back",
                "camera_ar=16:9",
                "camera_zoom=2.50",
                "camera_torch=true",
                "capture_orientation=90"
            ]
        );
        // The front lens has no light; what is the server's default is not sent.
        let front = CameraOptions { facing: CameraFacing::Front, zoom: None, capture_orientation: 0, ..camera };
        let p = |o: &CameraOptions| SessionOptions::camera(o).server_params(&usb()).unwrap()[7..].to_vec();
        assert_eq!(p(&front), ["video_source=camera", "camera_facing=front", "camera_ar=16:9"]);
        let sensor = CameraOptions { aspect_ratio: Some(CameraAspectRatio::Sensor), ..front.clone() };
        assert_eq!(p(&sensor)[2], "camera_ar=sensor");
        assert_eq!(p(&CameraOptions { aspect_ratio: None, ..front }).len(), 2);
        // With the microphone, for a recording; never what the phone plays.
        let spoken = CameraOptions { audio_enabled: true, ..sensor.clone() };
        let sound = |s: &Serial| {
            let all = SessionOptions::camera(&spoken).server_params(s).unwrap();
            all.into_iter().filter(|p| p.starts_with("audio")).collect::<Vec<_>>()
        };
        assert_eq!(sound(&usb()), ["audio_codec=raw", "audio_source=mic"]);
        assert_eq!(sound(&bridge()), ["audio_source=mic"], "Opus is the default");
        // Over Wi-Fi the bit rate is capped like every other stream's.
        let fast = CameraOptions { bit_rate: Some(16_000_000), ..sensor };
        let wifi = SessionOptions::camera(&fast).tuned_for(&bridge()).server_params(&bridge()).unwrap();
        assert!(wifi.contains(&"video_bit_rate=8000000".to_owned()) && wifi.contains(&"max_size=1280".to_owned()));
    }

    #[test]
    fn a_camera_the_phone_would_refuse_is_not_asked_for() {
        let good = CameraOptions::default();
        assert!(SessionOptions::camera(&good).server_params(&usb()).is_ok());
        for bad in [
            CameraOptions { aspect_ratio: Some(CameraAspectRatio::Ratio { width: 0, height: 9 }), ..good.clone() },
            CameraOptions { aspect_ratio: Some(CameraAspectRatio::Ratio { width: 16, height: 101 }), ..good.clone() },
            CameraOptions { zoom: Some(0.01), ..good.clone() },
            CameraOptions { zoom: Some(1e9), ..good.clone() },
            CameraOptions { capture_orientation: 45, ..good.clone() },
        ] {
            assert!(SessionOptions::camera(&bad).server_params(&usb()).is_err(), "{bad:?}");
        }
        assert!(SessionOptions::camera(&CameraOptions { zoom: Some(f64::NAN), ..good }).server_params(&usb()).is_ok());
    }

    #[test]
    fn saved_mirror_options() {
        let o = MirrorOptions {
            audio_enabled: false,
            stay_awake: true,
            screen_off: true,
            rotation_lock: RotationLock::Locked(90),
            ..MirrorOptions::preset(Preset::Max)
        };
        let s = SessionOptions::mirror(&o);
        assert!(s.screen_off);
        assert!(!s.pictures_the_whole_display(), "a click would land elsewhere once the phone turns");
        assert!(SessionOptions::mirror(&MirrorOptions::preset(Preset::Max)).pictures_the_whole_display());
        assert_eq!(
            s.server_params(&usb()).unwrap()[2..],
            [
                "max_fps=120",
                "video_bit_rate=32000000",
                "video_codec=h265",
                "audio=false",
                "stay_awake=true",
                "capture_orientation=@90"
            ]
        );
    }

    #[test]
    fn pc_mode_matches_the_window_version() {
        // What scrcpy_ui/pcmode.rs asks for today.
        let o = DesktopOptions {
            width: 2560,
            height: 1440,
            dpi: 213,
            codec: Some(conduit_scrcpy::config::VideoCodec::H264),
            bit_rate: Some(16_000_000),
            max_fps: Some(60),
            ime_policy: Some(ImePolicy::Local),
            move_apps_to_phone_on_close: true,
            system_decorations: false,
            ..DesktopOptions::default()
        };
        assert_eq!(
            SessionOptions::desktop(&o, true).server_params(&usb()).unwrap(),
            [
                "tunnel_forward=true",
                "log_level=info",
                "max_fps=60",
                "video_bit_rate=16000000",
                "audio_codec=raw",
                "keep_active=true",
                "new_display=2560x1440/213",
                "flex_display=true",
                "vd_system_decorations=false",
                "vd_destroy_content=false",
                "display_ime_policy=local"
            ]
        );
        assert!(!SessionOptions::desktop(&o, false).server_params(&usb()).unwrap().iter().any(|p| p.contains("flex")));
    }

    #[test]
    fn bridge_limits() {
        let params = |o: SessionOptions| o.tuned_for(&bridge()).server_params(&bridge()).unwrap();
        let sharp = params(SessionOptions::mirror(&MirrorOptions::preset(Preset::Sharp)));
        assert!(sharp.contains(&"max_size=1600".to_owned()) && sharp.contains(&"video_bit_rate=8000000".to_owned()));
        assert!(!sharp.iter().any(|p| p.starts_with("audio")), "Opus is the default");
        let balanced = params(SessionOptions::mirror(&MirrorOptions::preset(Preset::Balanced)));
        assert!(balanced.contains(&"video_bit_rate=6000000".to_owned()));
        let game = params(SessionOptions::mirror(&MirrorOptions::preset(Preset::Game)));
        assert!(game.contains(&"max_size=1280".to_owned()) && game.contains(&"max_fps=60".to_owned()));
        let desktop = params(SessionOptions::desktop(&DesktopOptions::default(), false));
        assert!(!desktop.iter().any(|p| p.starts_with("max_size")));
        let same = SessionOptions::mirror(&MirrorOptions::preset(Preset::Sharp));
        assert_eq!(same.clone().tuned_for(&usb()), same);
    }

    #[test]
    fn bad_values_never_reach_the_phone() {
        let base = SessionOptions::default;
        let display = |d: NewDisplay| SessionOptions { source: VideoSource::NewDisplay(d), ..base() };
        for o in [
            SessionOptions { max_fps: Some(0), ..base() },
            SessionOptions { max_fps: Some(121), ..base() },
            SessionOptions { max_size: Some(10), ..base() },
            SessionOptions { video_bit_rate: Some(1), ..base() },
            SessionOptions { source: VideoSource::MainDisplay { rotation: RotationLock::Locked(45) }, ..base() },
            display(NewDisplay { size: Some((10, 10)), ..NewDisplay::default() }),
            display(NewDisplay { dpi: Some(1), ..NewDisplay::default() }),
            display(NewDisplay { start_app: Some("x; reboot".into()), ..NewDisplay::default() }),
        ] {
            assert!(matches!(o.server_params(&usb()), Err(MirrorError::InvalidOption(_))), "{o:?}");
        }
    }
}
