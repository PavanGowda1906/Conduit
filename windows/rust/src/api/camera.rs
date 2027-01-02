//! Phone camera sensors and live orientation (for the camera preview's rotation).

use super::types::BridgeError;
use crate::core::{self, on_runtime};
use crate::frb_generated::StreamSink;
use conduit_ffi::CameraOrientationListener;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraSensorInfo {
    pub back_orientation: u16,
    pub front_orientation: u16,
    pub has_back: bool,
    pub has_front: bool,
}

/// `physical_deg` 0/90/180/270; `display_rotation` 0..3. `offline` when the tunnel dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrientationEvent {
    pub offline: bool,
    pub physical_deg: u16,
    pub display_rotation: u8,
}

pub async fn get_camera_sensors() -> Result<CameraSensorInfo, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.get_camera_sensors().await }).await.map(|s| CameraSensorInfo {
        back_orientation: s.back_orientation,
        front_orientation: s.front_orientation,
        has_back: s.has_back,
        has_front: s.has_front,
    })
}

/// Turns the phone's orientation watch on/off; returns the current orientation when on.
pub async fn set_camera_orientation_watch(enabled: bool) -> Result<Option<OrientationEvent>, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.set_camera_orientation_watch(enabled).await }).await.map(|o| {
        o.map(|o| OrientationEvent { offline: false, physical_deg: o.physical_deg, display_rotation: o.display_rotation })
    })
}

struct Forwarder(StreamSink<OrientationEvent>);

impl CameraOrientationListener for Forwarder {
    fn on_orientation(&self, update: conduit_ffi::CameraOrientationUpdate) {
        let ev = match update {
            conduit_ffi::CameraOrientationUpdate::Changed { orientation } => {
                OrientationEvent { offline: false, physical_deg: orientation.physical_deg, display_rotation: orientation.display_rotation }
            }
            conduit_ffi::CameraOrientationUpdate::Offline => OrientationEvent { offline: true, physical_deg: 0, display_rotation: 0 },
        };
        let _ = self.0.add(ev);
    }
}

pub fn watch_camera_orientation(sink: StreamSink<OrientationEvent>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_camera_orientation(Arc::new(Forwarder(sink)));
    core::lock()?.replace_sub("camera_orientation", sub);
    Ok(())
}

/// The capture orientation string scrcpy expects (`--capture-orientation`).
#[flutter_rust_bridge::frb(sync)]
pub fn camera_capture_orientation(is_front: bool, sensor_deg: u16, physical_deg: u16) -> String {
    conduit_ffi::compute_camera_capture_orientation(is_front, sensor_deg, physical_deg)
}
