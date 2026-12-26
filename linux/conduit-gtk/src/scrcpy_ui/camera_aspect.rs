//! The shape of the camera's picture (`UI/MirrorCameraView.swift` on the Mac). Only scrcpy's server can be
//! asked for one (its window, or `mirror/shaped_camera.rs`): the phone app's own stream has no such field.

use conduit_scrcpy::config::CameraAspectRatio;
use serde_json::{Map, Value};

pub const ASPECTS: [(Option<CameraAspectRatio>, &str); 4] = [
    (None, "Default"),
    (Some(CameraAspectRatio::Sensor), "Sensor"),
    (Some(CameraAspectRatio::FOUR_BY_THREE), "4:3"),
    (Some(CameraAspectRatio::SIXTEEN_BY_NINE), "16:9"),
];

const KEY: &str = "conduit.camera.aspectRatio";

pub fn read(extra: &Map<String, Value>) -> Option<CameraAspectRatio> {
    let name = extra.get(KEY).and_then(Value::as_str)?;
    ASPECTS.iter().find(|a| a.1 == name).and_then(|a| a.0)
}

pub fn write(extra: &mut Map<String, Value>, aspect: Option<CameraAspectRatio>) {
    match ASPECTS.iter().find(|a| a.0 == aspect && a.0.is_some()) {
        Some(a) => extra.insert(KEY.into(), a.1.into()),
        None => extra.remove(KEY),
    };
}

/// Width / height of the preview's window. Sensors are 4:3.
pub fn window_aspect(aspect: Option<CameraAspectRatio>) -> f64 {
    match aspect {
        Some(CameraAspectRatio::Ratio { width, height }) if width > 0 && height > 0 => f64::from(width) / f64::from(height),
        _ => 4.0 / 3.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_is_remembered() {
        let mut extra = Map::new();
        assert_eq!(read(&extra), None);
        for (aspect, _) in ASPECTS {
            write(&mut extra, aspect);
            assert_eq!(read(&extra), aspect);
        }
        write(&mut extra, None);
        assert!(extra.is_empty(), "the default leaves nothing behind");
        extra.insert(KEY.into(), "21:9".into());
        assert_eq!(read(&extra), None);
    }

    #[test]
    fn the_window_has_the_pictures_shape() {
        assert_eq!(window_aspect(None), 4.0 / 3.0);
        assert_eq!(window_aspect(Some(CameraAspectRatio::Sensor)), 4.0 / 3.0);
        assert_eq!(window_aspect(Some(CameraAspectRatio::SIXTEEN_BY_NINE)), 16.0 / 9.0);
    }
}
