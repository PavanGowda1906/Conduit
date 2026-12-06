//! App catalog, launcher icon and camera orientation RPCs, plus the `camera.orientation` feed.

use crate::error::TransportError;
use crate::manager::TransportHandle;
use crate::state::ConnectionState;
use conduit_protocol::apps_camera::{
    decode_app_list, decode_icons, decode_watch_response, encode_icons_request, METHOD_APPS_ICONS,
    METHOD_APPS_LIST, METHOD_CAMERA_SENSORS, METHOD_CAMERA_TORCH, METHOD_CAMERA_WATCH_ORIENTATION,
};
use conduit_protocol::rpc::STATUS_OK;
use conduit_protocol::{AppEntry, AppIcon, CameraSensorInfo, OrientationEvent, TorchAction, TorchState};
use tokio::sync::broadcast::error::RecvError;

impl TransportHandle {
    async fn call_ok_body(&self, method: &str, body: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        let resp = self.call(method, body).await?;
        if resp.status == STATUS_OK {
            Ok(resp.body)
        } else {
            Err(TransportError::Remote(resp.status))
        }
    }

    /// Launchable apps on the phone, sorted by label (at most 1024).
    pub async fn list_apps(&self, include_system: bool) -> Result<Vec<AppEntry>, TransportError> {
        let body = self.call_ok_body(METHOD_APPS_LIST, vec![u8::from(include_system)]).await?;
        Ok(decode_app_list(&body)?)
    }

    /// 96x96 PNG launcher icons for up to 64 validated package names. Packages the phone cannot
    /// resolve are left out of the answer instead of failing the batch.
    pub async fn fetch_app_icons(&self, packages: &[String]) -> Result<Vec<AppIcon>, TransportError> {
        let req = encode_icons_request(packages)?;
        let body = self.call_ok_body(METHOD_APPS_ICONS, req).await?;
        let mut icons = decode_icons(&body)?;
        // Never hand out icons for packages that were not asked for.
        icons.retain(|i| packages.iter().any(|p| p == &i.package));
        Ok(icons)
    }

    /// Back / front camera sensor mounting, read from Android `CameraManager`.
    pub async fn get_camera_sensors(&self) -> Result<CameraSensorInfo, TransportError> {
        let body = self.call_ok_body(METHOD_CAMERA_SENSORS, Vec::new()).await?;
        Ok(CameraSensorInfo::decode(&body)?)
    }

    /// Switches the phone's flashlight (no camera session) or reads it. Fails with
    /// `Remote(409)` while a camera app holds the back lens, `Remote(503)` without a flash unit,
    /// `Remote(404)` on a phone app that predates `camera.torch`.
    pub async fn camera_torch(&self, action: TorchAction) -> Result<TorchState, TransportError> {
        let body = self.call_ok_body(METHOD_CAMERA_TORCH, action.encode()).await?;
        Ok(TorchState::decode(&body)?)
    }

    /// Turns the phone's orientation listener on (returns the current orientation) or off
    /// (returns `None`). The phone also stops it on its own when this session closes.
    pub async fn set_camera_orientation_watch(
        &self,
        enabled: bool,
    ) -> Result<Option<OrientationEvent>, TransportError> {
        let body = self.call_ok_body(METHOD_CAMERA_WATCH_ORIENTATION, vec![u8::from(enabled)]).await?;
        Ok(decode_watch_response(enabled, &body)?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrientationUpdate {
    /// The phone's snapped physical quadrant changed while watched.
    Changed(OrientationEvent),
    /// The tunnel left `Active`; the phone has stopped watching.
    Offline,
}

/// Forwards `camera.orientation` pushes and reports when the tunnel drops.
pub struct CameraOrientationFeed;

impl CameraOrientationFeed {
    /// Runs until the transport is gone. `sink` is called on the feed task, in event order.
    pub async fn run<F>(handle: TransportHandle, mut sink: F)
    where
        F: FnMut(OrientationUpdate) + Send,
    {
        let mut state = handle.subscribe_state();
        let mut push = handle.subscribe_push();
        let mut was_active = *state.borrow_and_update() == ConnectionState::Active;
        let mut session = handle.session_epoch();
        loop {
            tokio::select! {
                changed = state.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let active = *state.borrow_and_update() == ConnectionState::Active;
                    let now = handle.session_epoch();
                    // A replaced session (Wi-Fi -> USB) stays Active, but the phone dropped the
                    // old session's watch all the same.
                    if was_active && (!active || now != session) {
                        sink(OrientationUpdate::Offline);
                    }
                    was_active = active;
                    session = now;
                }
                msg = push.recv() => match msg {
                    Ok(p) => {
                        if let Ok(Some(ev)) = OrientationEvent::from_push(&p) {
                            sink(OrientationUpdate::Changed(ev));
                        }
                    }
                    // Only the latest quadrant matters; the next push or a re-watch catches up.
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }
}
