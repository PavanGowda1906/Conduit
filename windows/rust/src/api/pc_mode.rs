//! PC Mode (a desktop on a second display of the phone, in a window here) and the phone's levels, over adb
//! (see `conduit_host::pcmode`).

use super::mirror::{start_error, usable_bundle, MirrorEnd};
use super::types::{BridgeError, ErrorKind};
use crate::core::runtime;
use crate::frb_generated::StreamSink;
use crate::mirrors;
use crate::wireless::{adb_path, phone_serial};
use conduit_host::pcmode::{self, AppWindow, Phone};
use conduit_host::{adb::AdbError, scrcpy, winmgmt};
use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcModeSpec {
    /// 0 is the main one, then from left to right.
    pub monitor: u32,
    /// Instead of the monitor's own size.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub dpi: Option<u32>,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneWindow {
    pub id: u32,
    pub package: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub in_front: bool,
}

/// `display` once it runs, `windows` at every change, then one last event with `end` or `error`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PcModeEvent {
    pub display: Option<u32>,
    pub windows: Option<Vec<PhoneWindow>>,
    pub end: Option<MirrorEnd>,
    pub error: Option<BridgeError>,
}

// Kept as plain values: a struct here would be handed to Dart.
type Live = (String, Phone, u32, Vec<AppWindow>);

fn live() -> MutexGuard<'static, Option<Live>> {
    static LIVE: Mutex<Option<Live>> = Mutex::new(None);
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn adb_error(e: AdbError) -> BridgeError {
    match e {
        AdbError::NoPhone | AdbError::InvalidSerial => BridgeError::new(ErrorKind::NeedsUsb, "the phone did not answer over adb"),
        AdbError::Timeout => BridgeError::new(ErrorKind::Timeout, "the phone did not answer in time"),
        AdbError::InvalidArgument => BridgeError::new(ErrorKind::InvalidArgument, "the phone has no such thing"),
        AdbError::NotFound => BridgeError::new(ErrorKind::AdbMissing, "adb was not found"),
        other => BridgeError::platform(other.to_string()),
    }
}

async fn on_rt<T: Send + 'static>(f: impl Future<Output = Result<T, BridgeError>> + Send + 'static) -> Result<T, BridgeError> {
    runtime()?.spawn(f).await.map_err(|_| BridgeError::platform("task failed"))?
}

async fn phone() -> Result<Phone, BridgeError> {
    let adb = adb_path()?;
    let serial = phone_serial(&adb).await?;
    Phone::new(&adb, &serial).map_err(adb_error)
}

/// How many monitors this PC has.
pub async fn monitor_count() -> u32 {
    u32::try_from(winmgmt::monitors().len()).unwrap_or(1).max(1)
}

/// Opens the desktop; the stream tells how it goes. One at a time.
pub fn pc_mode_start(id: String, spec: PcModeSpec, sink: StreamSink<PcModeEvent>) -> Result<(), BridgeError> {
    if !mirrors::add(&id, false) {
        return Err(BridgeError::new(ErrorKind::Conflict, "already running"));
    }
    runtime()?.spawn(async move {
        let send = |e| drop(sink.add(e));
        let (end, error) = match run(&id, spec, &send).await {
            Ok(end) => (Some(end), None),
            Err(e) => (None, Some(e)),
        };
        *live() = None;
        mirrors::remove(&id);
        send(PcModeEvent { end, error, ..PcModeEvent::default() });
    });
    Ok(())
}

async fn run(id: &str, spec: PcModeSpec, send: &(impl Fn(PcModeEvent) + Sync)) -> Result<MirrorEnd, BridgeError> {
    let bundle = usable_bundle().await?;
    let adb = adb_path()?;
    let serial = phone_serial(&adb).await?;
    let phone = Phone::new(&adb, &serial).map_err(adb_error)?;
    let monitors = pcmode::in_order(winmgmt::monitors());
    // A monitor that was unplugged since: the main one.
    let monitor = monitors.get(spec.monitor as usize).or(monitors.first()).ok_or_else(|| BridgeError::platform("no monitor"))?;
    let plan = pcmode::plan(monitor, spec.width.zip(spec.height), spec.dpi).ok_or_else(|| BridgeError::new(ErrorKind::InvalidArgument, "no room for this size"))?;
    let result = async {
        phone.prepare().await.map_err(adb_error)?;
        if mirrors::stopped(id) {
            return Ok(MirrorEnd::Closed);
        }
        let run = scrcpy::start(
            &bundle,
            &adb,
            &scrcpy::Spec {
                serial,
                source: scrcpy::Source::Desktop(plan),
                max_size: None,
                bit_rate: None,
                max_fps: None,
                rotation: None,
                screen_off: false,
                stay_awake: false,
                show_touches: false,
                record: None,
                title: spec.title,
            },
        )
        .map_err(start_error)?;
        mirrors::has_started(id, run.pid);
        let display = run.display();
        let follow = async {
            // Ended before it named a display: `finish` says why.
            let Some(display) = display.await else { return std::future::pending::<()>().await };
            *live() = Some((id.to_owned(), phone.clone(), display, Vec::new()));
            let _ = phone.show_desktop(display).await;
            send(PcModeEvent { display: Some(display), ..PcModeEvent::default() });
            loop {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                look(&phone, display, send).await;
            }
        };
        let end = tokio::select! {
            end = run.finish(|| ()) => end.into(),
            () = follow => MirrorEnd::Failed,
        };
        Ok(end)
    }
    .await;
    // Also after a failed start: part of it may be set.
    phone.remove_desktop(0).await;
    let _ = phone.restore().await;
    result
}

/// Reads the apps' windows and tells about a change. An unreadable list changes nothing.
async fn look(phone: &Phone, display: u32, send: &(impl Fn(PcModeEvent) + Sync)) {
    let Some(now) = phone.windows(display).await else { return };
    {
        let mut live = live();
        let Some(l) = live.as_mut() else { return };
        if l.3 == now {
            return;
        }
        l.3.clone_from(&now);
    }
    let windows = now
        .into_iter()
        .map(|w| {
            let (left, top, right, bottom) = w.bounds;
            PhoneWindow { id: w.task, package: w.package, left, top, width: right - left, height: bottom - top, in_front: w.front }
        })
        .collect();
    send(PcModeEvent { windows: Some(windows), ..PcModeEvent::default() });
}

fn now_live() -> Result<Live, BridgeError> {
    live().clone().ok_or_else(|| BridgeError::new(ErrorKind::NotFound, "PC Mode is not running"))
}

/// Asks it to close; its stream tells when the phone has its own settings back.
pub async fn pc_mode_stop(id: String) -> Result<(), BridgeError> {
    on_rt(async move {
        let running = live().clone().filter(|l| l.0 == id);
        if let Some((_, phone, display, _)) = running {
            // A phone that is gone must not hold the window open.
            let _ = tokio::time::timeout(Duration::from_secs(3), phone.remove_desktop(display)).await;
        }
        mirrors::stop(&id);
        Ok(())
    })
    .await
}

/// Opens an app as a window on the desktop.
pub async fn pc_mode_open(package: String) -> Result<(), BridgeError> {
    on_rt(async move {
        let (_, phone, display, _) = now_live()?;
        phone.open(&package, display).await.map_err(adb_error)
    })
    .await
}

fn window(l: &Live, id: u32) -> Result<AppWindow, BridgeError> {
    l.3.iter().find(|w| w.task == id).cloned().ok_or_else(|| BridgeError::new(ErrorKind::NotFound, "no such window"))
}

pub async fn pc_mode_focus(window_id: u32) -> Result<(), BridgeError> {
    on_rt(async move {
        let l = now_live()?;
        l.1.focus(&window(&l, window_id)?, l.2).await.map_err(adb_error)?;
        // The desktop's own window too.
        mirrors::focus(&l.0);
        Ok(())
    })
    .await
}

pub async fn pc_mode_close(window_id: u32) -> Result<(), BridgeError> {
    on_rt(async move {
        let l = now_live()?;
        l.1.close(&window(&l, window_id)?).await.map_err(adb_error)
    })
    .await
}

/// 0 to 100; `None` where the phone does not tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneLevels {
    pub volume: Option<u32>,
    pub volume_steps: Option<u32>,
    pub brightness: Option<u32>,
}

fn levels(l: pcmode::Levels) -> PhoneLevels {
    PhoneLevels { volume: l.volume.map(pcmode::percent), volume_steps: l.volume.map(|v| v.1), brightness: l.brightness.map(pcmode::percent) }
}

pub async fn phone_levels() -> Result<PhoneLevels, BridgeError> {
    on_rt(async { phone().await?.levels().await.map(levels).map_err(adb_error) }).await
}

pub async fn set_phone_volume(percent: u32) -> Result<PhoneLevels, BridgeError> {
    on_rt(async move { phone().await?.set_volume(percent).await.map(levels).map_err(adb_error) }).await
}

/// Adaptive brightness goes off for it, and on again with [`restore_phone_settings`].
pub async fn set_phone_brightness(percent: u32) -> Result<PhoneLevels, BridgeError> {
    on_rt(async move { phone().await?.set_brightness(percent).await.map(levels).map_err(adb_error) }).await
}

/// Gives the phone its own settings back if an earlier run could not: after a crash, or a phone that went away.
/// Does nothing while PC Mode runs.
pub async fn restore_phone_settings() -> Result<(), BridgeError> {
    on_rt(async {
        if live().is_some() || !pcmode::has_notes() {
            return Ok(());
        }
        phone().await?.restore().await.map_err(adb_error)
    })
    .await
}
