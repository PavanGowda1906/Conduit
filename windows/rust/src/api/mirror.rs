//! Mirror and camera windows: the bundled scrcpy, always on the paired phone (see `conduit_host::scrcpy`).

use super::types::{BridgeError, ErrorKind};
use crate::core::{self, on_runtime, runtime};
use crate::frb_generated::StreamSink;
use crate::mirrors;
use crate::wireless::{adb_path, phone_serial};
use conduit_host::{adb::AdbError, received, scrcpy};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrcpyInfo {
    pub available: bool,
    pub version: String,
    /// The files are the ones this build was made for.
    pub genuine: bool,
}

/// Looked at once: the files are read whole.
async fn bundle() -> Option<scrcpy::Bundle> {
    static FOUND: OnceLock<scrcpy::Bundle> = OnceLock::new();
    if let Some(b) = FOUND.get() {
        return Some(b.clone());
    }
    let b = runtime().ok()?.spawn_blocking(scrcpy::locate).await.ok()??;
    Some(FOUND.get_or_init(|| b).clone())
}

pub(crate) fn start_error(e: scrcpy::StartError) -> BridgeError {
    match e {
        scrcpy::StartError::Spec(e) => BridgeError::new(ErrorKind::InvalidArgument, e.to_string()),
        scrcpy::StartError::Spawn => BridgeError::platform(e.to_string()),
    }
}

pub(crate) async fn usable_bundle() -> Result<scrcpy::Bundle, BridgeError> {
    bundle().await.filter(|b| b.genuine).ok_or_else(|| BridgeError::platform("scrcpy is missing or damaged"))
}

pub async fn scrcpy_info() -> ScrcpyInfo {
    let b = bundle().await;
    ScrcpyInfo { available: b.is_some(), version: scrcpy::VERSION.into(), genuine: b.is_some_and(|b| b.genuine) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraFace {
    Front,
    Back,
    External,
}

fn face(f: CameraFace) -> scrcpy::Facing {
    match f {
        CameraFace::Front => scrcpy::Facing::Front,
        CameraFace::Back => scrcpy::Facing::Back,
        CameraFace::External => scrcpy::Facing::External,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneCamera {
    pub id: String,
    pub face: CameraFace,
}

pub async fn phone_cameras() -> Result<Vec<PhoneCamera>, BridgeError> {
    let b = usable_bundle().await?;
    runtime()?
        .spawn(async move {
            let adb = adb_path()?;
            let serial = phone_serial(&adb).await?;
            let found = scrcpy::cameras(&b, &adb, &serial).await.map_err(|e| match e {
                AdbError::NoPhone => BridgeError::new(ErrorKind::NeedsUsb, "the phone did not answer over adb"),
                AdbError::Timeout => BridgeError::new(ErrorKind::Timeout, "the phone did not answer in time"),
                other => BridgeError::platform(other.to_string()),
            })?;
            Ok(found
                .into_iter()
                .map(|c| PhoneCamera {
                    id: c.id,
                    face: match c.facing {
                        scrcpy::Facing::Front => CameraFace::Front,
                        scrcpy::Facing::Back => CameraFace::Back,
                        scrcpy::Facing::External => CameraFace::External,
                    },
                })
                .collect())
        })
        .await
        .map_err(|_| BridgeError::platform("task failed"))?
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorSpec {
    /// This app on a display of its own, instead of the phone's screen.
    pub app: Option<String>,
    pub camera: bool,
    pub camera_id: Option<String>,
    pub camera_face: Option<CameraFace>,
    pub max_size: Option<u32>,
    pub bit_rate: Option<u32>,
    pub max_fps: Option<u32>,
    /// Degrees; `None` turns with the phone.
    pub rotation: Option<u32>,
    pub screen_off: bool,
    pub stay_awake: bool,
    pub show_touches: bool,
    /// The file's name without its ending, for a recording in `Videos\Conduit`.
    pub record_as: Option<String>,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorEnd {
    Closed,
    PhoneGone,
    NotAllowed,
    CameraBusy,
    NotSupported,
    Failed,
}

impl From<scrcpy::End> for MirrorEnd {
    fn from(e: scrcpy::End) -> Self {
        match e {
            scrcpy::End::Closed => Self::Closed,
            scrcpy::End::PhoneGone => Self::PhoneGone,
            scrcpy::End::NotAllowed => Self::NotAllowed,
            scrcpy::End::CameraBusy => Self::CameraBusy,
            scrcpy::End::NotSupported => Self::NotSupported,
            scrcpy::End::Failed => Self::Failed,
        }
    }
}

/// Each run sends `shown` once (not when it failed before), then one last event with `end` or `error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorEvent {
    pub shown: bool,
    pub end: Option<MirrorEnd>,
    pub error: Option<BridgeError>,
    /// The finished recording, with the last event.
    pub recording: Option<String>,
}

/// Opens the window; the stream tells how it goes. `id` is the caller's.
pub fn mirror_start(id: String, spec: MirrorSpec, sink: StreamSink<MirrorEvent>) -> Result<(), BridgeError> {
    if !mirrors::add(&id, spec.record_as.is_some()) {
        return Err(BridgeError::new(ErrorKind::Conflict, "already running"));
    }
    runtime()?.spawn(async move {
        let mut last = MirrorEvent { shown: false, end: None, error: None, recording: None };
        match run(&id, spec, || drop(sink.add(MirrorEvent { shown: true, end: None, error: None, recording: None }))).await {
            Ok((end, recording)) => (last.end, last.recording) = (Some(end), recording),
            Err(e) => last.error = Some(e),
        }
        mirrors::remove(&id);
        let _ = sink.add(last);
    });
    Ok(())
}

async fn run(id: &str, spec: MirrorSpec, shown: impl FnOnce()) -> Result<(MirrorEnd, Option<String>), BridgeError> {
    let b = usable_bundle().await?;
    let adb = adb_path()?;
    let serial = phone_serial(&adb).await?;
    let record = spec.record_as.as_deref().map(recording_path).transpose()?;
    let rotation = if spec.camera && spec.rotation.is_none() { upright(spec.camera_face).await } else { spec.rotation };
    if mirrors::stopped(id) {
        return Ok((MirrorEnd::Closed, None));
    }
    let run = scrcpy::start(
        &b,
        &adb,
        &scrcpy::Spec {
            serial,
            source: if let Some(app) = spec.app {
                scrcpy::Source::App(app)
            } else if spec.camera { scrcpy::Source::Camera { id: spec.camera_id, facing: spec.camera_face.map(face) } } else { scrcpy::Source::Screen },
            max_size: spec.max_size,
            bit_rate: spec.bit_rate,
            max_fps: spec.max_fps,
            rotation,
            screen_off: spec.screen_off,
            stay_awake: spec.stay_awake,
            show_touches: spec.show_touches,
            record: record.clone(),
            title: spec.title,
        },
    )
    .map_err(start_error)?;
    mirrors::has_started(id, run.pid);
    let end = run.finish(shown).await.into();
    Ok((end, record.and_then(|p| finished(&p))))
}

/// A recording that holds something; an empty file is removed.
fn finished(path: &Path) -> Option<String> {
    let size = std::fs::metadata(path).ok()?.len();
    if size == 0 {
        let _ = std::fs::remove_file(path);
        return None;
    }
    Some(path.to_string_lossy().into_owned())
}

fn recording_path(name: &str) -> Result<PathBuf, BridgeError> {
    received::free_recording(name).map_err(|e| BridgeError::new(ErrorKind::FileSystem, e.to_string()))
}

/// The turn that shows the camera's picture upright for how the phone is held now. `None`: as the camera gives it.
async fn upright(facing: Option<CameraFace>) -> Option<u32> {
    let front = match facing? {
        CameraFace::Front => true,
        CameraFace::Back => false,
        CameraFace::External => return None,
    };
    let c = core::client().ok()?;
    let ask = on_runtime(async move {
        let sensors = c.get_camera_sensors().await?;
        let held = c.set_camera_orientation_watch(true).await?;
        let _ = c.set_camera_orientation_watch(false).await;
        let sensor = if front { sensors.front_orientation } else { sensors.back_orientation };
        Ok(held.map(|h| conduit_ffi::compute_camera_capture_orientation(front, sensor, h.physical_deg)))
    });
    tokio::time::timeout(Duration::from_secs(3), ask).await.ok()?.ok()??.parse().ok()
}

/// Asks it to close; its stream tells when it has.
pub fn mirror_stop(id: String) {
    mirrors::stop(&id);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWindow {
    pub id: String,
    pub in_front: bool,
}

/// The windows that are open now.
pub async fn mirror_windows() -> Vec<OpenWindow> {
    mirrors::windows().into_iter().map(|(id, in_front)| OpenWindow { id, in_front }).collect()
}

/// Brings its window to the front.
pub async fn mirror_focus(id: String) -> Result<(), BridgeError> {
    if mirrors::focus(&id) { Ok(()) } else { Err(BridgeError::new(ErrorKind::NotFound, "no such window")) }
}

/// Closes all of them and waits, so that recordings are complete.
pub async fn mirror_stop_all() -> Result<(), BridgeError> {
    runtime()?.spawn(mirrors::stop_all()).await.map_err(|_| BridgeError::platform("task failed"))
}
