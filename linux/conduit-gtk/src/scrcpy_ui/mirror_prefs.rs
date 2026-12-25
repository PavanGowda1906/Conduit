//! The Mirror card's own size, Auto FPS and rotation lock (`UI/MirrorCameraView.swift` on the Mac), kept
//! in `Settings::extra`. A preset brings its own size and frame rate; what is picked here wins until the
//! next preset is.

use super::prefs;
use conduit_platform::settings::Settings;
use conduit_scrcpy::config::{MirrorOptions, RotationLock};
use serde_json::{Map, Value};

type Extra = Map<String, Value>;

/// The longest side of the picture, as the chips offer it.
pub const MAX_SIZES: [(Option<u32>, &str); 5] =
    [(None, "Native"), (Some(1920), "1920 px"), (Some(1280), "1280 px"), (Some(1024), "1024 px"), (Some(800), "800 px")];

pub const AUTO_FPS: &str = "Auto FPS";

pub const ROTATIONS: [(RotationLock, &str); 6] = [
    (RotationLock::Unlocked, "Unlocked"),
    (RotationLock::Initial, "Initial"),
    (RotationLock::Locked(0), "0°"),
    (RotationLock::Locked(90), "90°"),
    (RotationLock::Locked(180), "180°"),
    (RotationLock::Locked(270), "270°"),
];

/// Pixels; 0 is Native.
const KEY_MAX_SIZE: &str = "conduit.mirror.maxSize";
const KEY_AUTO_FPS: &str = "conduit.mirror.autoFps";
const KEY_ROTATION: &str = "conduit.mirror.rotationLock";

/// The size the user picked instead of the preset's own.
fn own_max_size(extra: &Extra) -> Option<Option<u32>> {
    let px = extra.get(KEY_MAX_SIZE)?.as_u64()?;
    MAX_SIZES.iter().map(|(s, _)| *s).find(|s| u64::from(s.unwrap_or(0)) == px)
}

pub fn write_max_size(extra: &mut Extra, size: Option<u32>) {
    extra.insert(KEY_MAX_SIZE.into(), size.unwrap_or(0).into());
}

/// As many pictures as the phone's screen shows.
pub fn auto_fps(extra: &Extra) -> bool {
    extra.get(KEY_AUTO_FPS).and_then(Value::as_bool).unwrap_or(false)
}

pub fn write_auto_fps(extra: &mut Extra, on: bool) {
    if on {
        extra.insert(KEY_AUTO_FPS.into(), true.into());
    } else {
        extra.remove(KEY_AUTO_FPS);
    }
}

pub fn rotation_lock(extra: &Extra) -> RotationLock {
    let key = extra.get(KEY_ROTATION).and_then(Value::as_str).unwrap_or("");
    ROTATIONS.iter().map(|(r, _)| *r).find(|r| rotation_key(*r) == key).unwrap_or_default()
}

pub fn write_rotation_lock(extra: &mut Extra, r: RotationLock) {
    extra.insert(KEY_ROTATION.into(), rotation_key(r).into());
}

fn rotation_key(r: RotationLock) -> String {
    match r {
        RotationLock::Unlocked => "unlocked".into(),
        RotationLock::Initial => "initial".into(),
        RotationLock::Locked(degrees) => degrees.to_string(),
    }
}

/// A preset was picked: it brings its own size, frame rate and codec.
pub fn forget_own(extra: &mut Extra) {
    extra.remove(KEY_MAX_SIZE);
    write_auto_fps(extra, false);
    prefs::write_mirror_codec(extra, None);
}

/// Puts the choices kept here on `o`.
pub fn apply(extra: &Extra, o: &mut MirrorOptions) {
    if let Some(size) = own_max_size(extra) {
        o.max_size = size;
    }
    if auto_fps(extra) {
        o.max_fps = None;
    }
    o.rotation_lock = rotation_lock(extra);
    o.always_on_top = prefs::MirrorSwitch::AlwaysOnTop.read(extra);
    o.borderless = prefs::MirrorSwitch::Borderless.read(extra);
    o.flex_display = prefs::MirrorSwitch::FlexDisplay.read(extra);
}

/// The basic view has limits of its own: its frame rate for Auto, and at most the picked size.
pub fn basic_fps(s: &Settings) -> u32 {
    if auto_fps(&s.extra) { crate::wireless_video::MAX_FPS } else { s.mirror_fps }
}

pub fn basic_edge(s: &Settings, preset: u16) -> u16 {
    let own = own_max_size(&s.extra).flatten().and_then(|px| u16::try_from(px).ok());
    own.map_or(preset, |px| px.min(preset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_scrcpy::config::{Preset, VideoCodec};

    #[test]
    fn own_choices_win_until_a_preset_is_picked() {
        let mut s = Settings::default();
        assert!(prefs::mirror_options(&s).is_untouched_balanced());
        write_max_size(&mut s.extra, None);
        write_auto_fps(&mut s.extra, true);
        prefs::write_mirror_codec(&mut s.extra, Some(VideoCodec::H265));
        let o = prefs::mirror_options(&s);
        assert_eq!((o.max_size, o.max_fps, o.codec), (None, None, VideoCodec::H265));
        for (size, _) in MAX_SIZES {
            write_max_size(&mut s.extra, size);
            assert_eq!(prefs::mirror_options(&s).max_size, size);
        }
        forget_own(&mut s.extra);
        assert_eq!(prefs::mirror_options(&s), MirrorOptions { ..MirrorOptions::preset(Preset::Balanced) });
        // A size nobody offers is the preset's.
        s.extra.insert(KEY_MAX_SIZE.into(), 7.into());
        assert_eq!(prefs::mirror_options(&s).max_size, Some(1920));
    }

    #[test]
    fn the_rotation_lock_and_the_window_stay_with_every_preset() {
        let mut s = Settings::default();
        assert_eq!(rotation_lock(&s.extra), RotationLock::Unlocked);
        for (r, _) in ROTATIONS {
            write_rotation_lock(&mut s.extra, r);
            assert_eq!(prefs::mirror_options(&s).rotation_lock, r);
        }
        for w in [prefs::MirrorSwitch::AlwaysOnTop, prefs::MirrorSwitch::Borderless, prefs::MirrorSwitch::FlexDisplay] {
            assert!(!w.read(&s.extra), "off until it is asked for");
            w.write(&mut s.extra, true);
        }
        forget_own(&mut s.extra);
        let o = prefs::mirror_options(&s);
        assert!(o.always_on_top && o.borderless && o.flex_display);
        assert_eq!(o.rotation_lock, RotationLock::Locked(270));
    }

    /// The view in the app asks for the same as scrcpy's window.
    #[test]
    fn the_choices_reach_the_view_in_the_app() {
        use conduit_mirror::{SessionOptions, VideoSource};
        let mut s = Settings::default();
        write_rotation_lock(&mut s.extra, RotationLock::Locked(90));
        write_max_size(&mut s.extra, Some(800));
        write_auto_fps(&mut s.extra, true);
        let o = SessionOptions::mirror(&prefs::mirror_options(&s));
        assert_eq!((o.max_size, o.max_fps), (Some(800), None));
        assert_eq!(o.source, VideoSource::MainDisplay { rotation: RotationLock::Locked(90) });
        prefs::MirrorSwitch::FlexDisplay.write(&mut s.extra, true);
        let o = SessionOptions::mirror(&prefs::mirror_options(&s));
        assert!(matches!(o.source, VideoSource::NewDisplay(d) if d.flexible));
    }

    #[test]
    fn the_basic_view_keeps_to_its_own_limits() {
        let mut s = Settings { mirror_fps: 120, ..Settings::default() };
        assert_eq!((basic_fps(&s), basic_edge(&s, 1600)), (120, 1600));
        write_auto_fps(&mut s.extra, true);
        write_max_size(&mut s.extra, Some(1280));
        assert_eq!((basic_fps(&s), basic_edge(&s, 1600), basic_edge(&s, 1024)), (60, 1280, 1024));
        write_max_size(&mut s.extra, None);
        assert_eq!(basic_edge(&s, 1600), 1600, "Native is as large as the preset gets here");
    }
}
