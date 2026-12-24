//! App catalog, launcher icons and camera orientation exports (Slice 5).

use crate::{ConduitClient, ConduitError};
use conduit_protocol::apps_camera::compute_capture_orientation;
use conduit_protocol::{TorchAction, TorchState};
use conduit_transport::{
    AppEntry, AppIcon, CameraOrientationFeed, CameraSensorInfo, OrientationEvent, OrientationUpdate, TransportError,
};
use std::fmt;
use std::sync::Arc;

fn map_err(e: TransportError) -> ConduitError {
    match e {
        TransportError::Protocol(p) => ConduitError::InvalidArgument { reason: p.to_string() },
        other => other.into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppInfo {
    pub package: String,
    pub label: String,
    pub version_name: String,
    pub is_system: bool,
    pub last_update_ms: i64,
    /// Android lists it as a game. False from companions that don't tell.
    #[uniffi(default = false)]
    pub is_game: bool,
}

impl From<AppEntry> for AppInfo {
    fn from(a: AppEntry) -> Self {
        Self {
            package: a.package,
            label: a.label,
            version_name: a.version_name,
            is_system: a.is_system,
            last_update_ms: a.last_update_ms,
            is_game: a.category == Some(0),
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppIconData {
    pub package: String,
    /// 96x96 PNG, at most 128 KiB, signature already validated.
    pub png_bytes: Vec<u8>,
}

impl fmt::Debug for AppIconData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppIconData").field("package", &self.package).field("len", &self.png_bytes.len()).finish()
    }
}

impl From<AppIcon> for AppIconData {
    fn from(i: AppIcon) -> Self {
        Self { package: i.package, png_bytes: i.png_bytes }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CameraSensors {
    pub back_orientation: u16,
    pub front_orientation: u16,
    pub has_back: bool,
    pub has_front: bool,
}

impl From<CameraSensorInfo> for CameraSensors {
    fn from(s: CameraSensorInfo) -> Self {
        Self {
            back_orientation: s.back_orientation,
            front_orientation: s.front_orientation,
            has_back: s.has_back,
            has_front: s.has_front,
        }
    }
}

/// The phone's flashlight as `camera.torch` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PhoneTorchState {
    /// The back lens has a flash unit.
    pub available: bool,
    pub on: bool,
}

impl From<TorchState> for PhoneTorchState {
    fn from(s: TorchState) -> Self {
        Self { available: s.available, on: s.on }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CameraOrientation {
    /// Physical rotation clockwise from natural: 0, 90, 180 or 270.
    pub physical_deg: u16,
    /// `Display.getRotation()` (0..=3).
    pub display_rotation: u8,
}

impl From<OrientationEvent> for CameraOrientation {
    fn from(e: OrientationEvent) -> Self {
        Self { physical_deg: e.physical_deg, display_rotation: e.display_rotation }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CameraOrientationUpdate {
    Changed { orientation: CameraOrientation },
    /// The tunnel dropped; the phone has stopped watching. Re-enable once reconnected.
    Offline,
}

impl From<OrientationUpdate> for CameraOrientationUpdate {
    fn from(u: OrientationUpdate) -> Self {
        match u {
            OrientationUpdate::Changed(e) => Self::Changed { orientation: e.into() },
            OrientationUpdate::Offline => Self::Offline,
        }
    }
}

/// Receives orientation updates in order on a background thread.
#[uniffi::export(with_foreign)]
pub trait CameraOrientationListener: Send + Sync {
    fn on_orientation(&self, update: CameraOrientationUpdate);
}

#[derive(uniffi::Object)]
pub struct CameraOrientationSubscription {
    task: crate::FeedTask,
}

#[uniffi::export]
impl CameraOrientationSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

/// `scrcpy --capture-orientation=` value ("0", "90", "180" or "270") that shows the camera upright.
#[uniffi::export]
pub fn compute_camera_capture_orientation(is_front: bool, sensor_deg: u16, physical_deg: u16) -> String {
    compute_capture_orientation(is_front, sensor_deg, physical_deg)
}

#[uniffi::export]
impl ConduitClient {
    /// Launchable phone apps sorted by label (at most 1024).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn list_apps(&self, include_system: bool) -> Result<Vec<AppInfo>, ConduitError> {
        let apps = self.handle().list_apps(include_system).await.map_err(map_err)?;
        Ok(apps.into_iter().map(Into::into).collect())
    }

    /// Launcher icons for up to 64 packages; unresolvable packages are omitted.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn fetch_app_icons(&self, packages: Vec<String>) -> Result<Vec<AppIconData>, ConduitError> {
        let icons = self.handle().fetch_app_icons(&packages).await.map_err(map_err)?;
        Ok(icons.into_iter().map(Into::into).collect())
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn get_camera_sensors(&self) -> Result<CameraSensors, ConduitError> {
        Ok(self.handle().get_camera_sensors().await.map_err(map_err)?.into())
    }

    /// Turns the phone's flashlight on or off without opening a camera session. Errors with
    /// `Remote(409)` while a camera app (scrcpy, the wireless camera) holds the back lens,
    /// `Remote(503)` without a flash unit and `Remote(404)` on an older phone app. The phone
    /// turns it off again when this Mac session ends.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn set_phone_torch(&self, on: bool) -> Result<PhoneTorchState, ConduitError> {
        let action = if on { TorchAction::On } else { TorchAction::Off };
        Ok(self.handle().camera_torch(action).await.map_err(map_err)?.into())
    }

    /// Reads the phone's flashlight state (also changed from the phone's own Quick Settings).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn get_phone_torch(&self) -> Result<PhoneTorchState, ConduitError> {
        Ok(self.handle().camera_torch(TorchAction::Query).await.map_err(map_err)?.into())
    }

    /// Starts (returns the current orientation) or stops the phone orientation listener.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn set_camera_orientation_watch(&self, enabled: bool) -> Result<Option<CameraOrientation>, ConduitError> {
        Ok(self.handle().set_camera_orientation_watch(enabled).await.map_err(map_err)?.map(Into::into))
    }

    /// Streams `camera.orientation` pushes (only sent while watching) and tunnel drops.
    pub fn subscribe_camera_orientation(
        &self,
        listener: Arc<dyn CameraOrientationListener>,
    ) -> Arc<CameraOrientationSubscription> {
        let feed = CameraOrientationFeed::run(self.handle().clone(), move |u| listener.on_orientation(u.into()));
        let task = self.spawn_feed(feed);
        Arc::new(CameraOrientationSubscription { task })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe() {
        assert_send_sync::<CameraOrientationSubscription>();
        assert_send_sync::<CameraOrientationUpdate>();
        assert_send_sync::<AppInfo>();
        assert_send_sync::<AppIconData>();
        assert_send_sync::<CameraSensors>();
        assert_send_sync::<PhoneTorchState>();
    }

    #[test]
    fn capture_orientation_export() {
        assert_eq!(compute_camera_capture_orientation(false, 90, 0), "90");
        assert_eq!(compute_camera_capture_orientation(true, 270, 90), "180");
    }

    #[test]
    fn calls_validate_offline_and_surface_not_connected() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(
                c.fetch_app_icons(vec!["not a package".into()]).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
            assert!(matches!(c.list_apps(false).await, Err(ConduitError::NotConnected)));
            assert!(matches!(c.set_camera_orientation_watch(false).await, Err(ConduitError::NotConnected)));
        });
    }
}
