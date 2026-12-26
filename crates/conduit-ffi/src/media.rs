//! Wireless camera / screen mirror exports (Slice 7.6).
//!
//! Video arrives on a dedicated pump thread that drains the transport's bounded drop-oldest
//! queue and calls [`VideoFrameListener::on_video_frame`] in order. The Annex-B bytes are moved
//! (never copied) from the decrypted frame into [`VideoFrame::data`]; UniFFI then makes the one
//! copy into Swift `Data`. Stream state changes arrive from the `media.state` push feed, plus a
//! synthetic `Stopped/Disconnected` when the tunnel drops. Video bytes are never logged.

use crate::{ConduitClient, ConduitError};
use conduit_protocol::{
    CameraConfig, CameraLens, CameraUpdate, InputEvent, InputKind, MediaChunk, MediaKind, MediaPhase,
    EditAction, KeyPress, MediaStopReason, MirrorConfig, ScrollEvent, StreamState, TouchAction, TouchEvent,
    TouchPoint, ROTATION_FOLLOW_GRAVITY,
};
use conduit_transport::{run_session_feed, MediaQueue, MediaWake, SessionDown, SessionFeed, TransportHandle};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use conduit_transport::Push;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessLens {
    Back,
    Front,
}

impl From<WirelessLens> for CameraLens {
    fn from(l: WirelessLens) -> Self {
        match l {
            WirelessLens::Back => Self::Back,
            WirelessLens::Front => Self::Front,
        }
    }
}

impl From<CameraLens> for WirelessLens {
    fn from(l: CameraLens) -> Self {
        match l {
            CameraLens::Back => Self::Back,
            CameraLens::Front => Self::Front,
        }
    }
}

/// `rotation_lock`: `None` follows the phone's gravity sensor, else 0 / 90 / 180 / 270.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WirelessCameraConfig {
    pub lens: WirelessLens,
    pub max_edge: u16,
    pub fps: u8,
    pub bitrate_bps: u32,
    /// 1.0 = no zoom.
    pub zoom: f32,
    pub torch: bool,
    pub rotation_lock: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WirelessCameraUpdate {
    pub lens: WirelessLens,
    pub zoom: f32,
    pub torch: bool,
    pub bitrate_bps: u32,
    pub rotation_lock: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct WirelessMirrorConfig {
    pub max_edge: u16,
    pub fps: u8,
    pub bitrate_bps: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessStreamKind {
    Camera,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessStreamPhase {
    Starting,
    AwaitingConsent,
    Streaming,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessStopReason {
    None,
    StoppedByMac,
    StoppedOnPhone,
    ConsentDenied,
    PermissionMissing,
    EncoderFailed,
    CaptureFailed,
    Replaced,
    Disconnected,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct WirelessStreamInfo {
    pub stream_id: u32,
    pub phase: WirelessStreamPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WirelessStreamState {
    pub stream_id: u32,
    pub kind: WirelessStreamKind,
    pub phase: WirelessStreamPhase,
    pub reason: WirelessStopReason,
    /// The phone's opt-in Conduit Input accessibility service is on (mirror control works).
    pub input_available: bool,
    pub torch_available: bool,
    pub max_zoom: f32,
    pub lens: WirelessLens,
    /// Mirror only: the phone shows its lock screen (captured as black): ask the user to unlock.
    pub phone_locked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessInputKind {
    Tap,
    LongPress,
    Swipe,
    Back,
    Home,
    Recents,
}

/// Coordinates are normalized to 0.0...1.0 across the phone screen (top-left origin).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WirelessInputEvent {
    pub kind: WirelessInputKind,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub duration_ms: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessTouchAction {
    Down,
    Move,
    Up,
    Cancel,
}

/// One live pointer point, normalized to 0.0...1.0 (top-left origin); `dt_ms` is the time since
/// the previous point.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WirelessTouchPoint {
    pub x: f32,
    pub y: f32,
    pub dt_ms: u16,
}

/// A live pointer step: Down and Up carry one point, Move 1...32, Cancel none.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WirelessTouchEvent {
    pub action: WirelessTouchAction,
    pub points: Vec<WirelessTouchPoint>,
}

/// A mouse-wheel step at a normalized point; `dx`/`dy` move the content by that fraction of the
/// screen (-1.0...1.0).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WirelessScrollEvent {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WirelessEditAction {
    SelectAll,
    Cut,
    Copy,
    Paste,
}

/// One H.264 access unit in Annex-B byte stream format.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct VideoFrame {
    pub stream_id: u32,
    /// Carries SPS/PPS.
    pub is_config: bool,
    /// IDR picture.
    pub is_keyframe: bool,
    pub is_end_of_stream: bool,
    pub pts_us: u64,
    pub width: u16,
    pub height: u16,
    /// Clockwise degrees to rotate the decoded picture for upright display.
    pub rotation: u16,
    pub data: Vec<u8>,
}

impl fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoFrame")
            .field("stream_id", &self.stream_id)
            .field("key", &self.is_keyframe)
            .field("config", &self.is_config)
            .field("pts_us", &self.pts_us)
            .field("len", &self.data.len())
            .finish_non_exhaustive()
    }
}

impl From<MediaChunk> for VideoFrame {
    fn from(c: MediaChunk) -> Self {
        Self {
            stream_id: c.stream_id,
            is_config: c.is_config(),
            is_keyframe: c.is_key(),
            is_end_of_stream: c.is_eos(),
            pts_us: c.pts_us,
            width: c.width,
            height: c.height,
            rotation: c.rotation,
            data: c.data,
        }
    }
}

fn phase(p: MediaPhase) -> WirelessStreamPhase {
    match p {
        MediaPhase::Starting => WirelessStreamPhase::Starting,
        MediaPhase::AwaitingConsent => WirelessStreamPhase::AwaitingConsent,
        MediaPhase::Streaming => WirelessStreamPhase::Streaming,
        MediaPhase::Stopped => WirelessStreamPhase::Stopped,
    }
}

fn reason(r: MediaStopReason) -> WirelessStopReason {
    match r {
        MediaStopReason::None => WirelessStopReason::None,
        MediaStopReason::StoppedByMac => WirelessStopReason::StoppedByMac,
        MediaStopReason::StoppedOnPhone => WirelessStopReason::StoppedOnPhone,
        MediaStopReason::ConsentDenied => WirelessStopReason::ConsentDenied,
        MediaStopReason::PermissionMissing => WirelessStopReason::PermissionMissing,
        MediaStopReason::EncoderFailed => WirelessStopReason::EncoderFailed,
        MediaStopReason::CaptureFailed => WirelessStopReason::CaptureFailed,
        MediaStopReason::Replaced => WirelessStopReason::Replaced,
        MediaStopReason::Disconnected => WirelessStopReason::Disconnected,
        MediaStopReason::Busy => WirelessStopReason::Busy,
    }
}

impl From<StreamState> for WirelessStreamState {
    fn from(s: StreamState) -> Self {
        Self {
            stream_id: s.stream_id,
            kind: match s.kind {
                MediaKind::Camera => WirelessStreamKind::Camera,
                MediaKind::Mirror => WirelessStreamKind::Mirror,
            },
            phase: phase(s.phase),
            reason: reason(s.reason),
            input_available: s.input_available,
            torch_available: s.torch_available,
            max_zoom: f32::from(s.max_zoom_x100) / 100.0,
            lens: s.lens.into(),
            phone_locked: s.phone_locked,
        }
    }
}

fn zoom_x100(zoom: f32) -> Result<u16, ConduitError> {
    if !zoom.is_finite() {
        return Err(ConduitError::InvalidArgument { reason: "zoom".into() });
    }
    let v = (zoom * 100.0).round().clamp(
        f32::from(conduit_protocol::media::MIN_ZOOM_X100),
        f32::from(conduit_protocol::media::MAX_ZOOM_X100),
    );
    // The clamp keeps `v` inside u16.
    Ok(v as u16)
}

fn rotation_lock(r: Option<u16>) -> u16 {
    r.unwrap_or(ROTATION_FOLLOW_GRAVITY)
}

fn norm(v: f32) -> Result<u16, ConduitError> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(ConduitError::InvalidArgument { reason: "input coordinate outside 0...1".into() });
    }
    Ok((v * 65_535.0).round() as u16)
}

impl TryFrom<WirelessInputEvent> for InputEvent {
    type Error = ConduitError;
    fn try_from(e: WirelessInputEvent) -> Result<Self, ConduitError> {
        Ok(Self {
            kind: match e.kind {
                WirelessInputKind::Tap => InputKind::Tap,
                WirelessInputKind::LongPress => InputKind::LongPress,
                WirelessInputKind::Swipe => InputKind::Swipe,
                WirelessInputKind::Back => InputKind::Back,
                WirelessInputKind::Home => InputKind::Home,
                WirelessInputKind::Recents => InputKind::Recents,
            },
            x0: norm(e.x0)?,
            y0: norm(e.y0)?,
            x1: norm(e.x1)?,
            y1: norm(e.y1)?,
            duration_ms: e.duration_ms,
        })
    }
}

impl TryFrom<WirelessTouchEvent> for TouchEvent {
    type Error = ConduitError;
    fn try_from(e: WirelessTouchEvent) -> Result<Self, ConduitError> {
        let points = e
            .points
            .iter()
            .map(|p| Ok(TouchPoint { x: norm(p.x)?, y: norm(p.y)?, dt_ms: p.dt_ms }))
            .collect::<Result<Vec<_>, ConduitError>>()?;
        Ok(Self {
            action: match e.action {
                WirelessTouchAction::Down => TouchAction::Down,
                WirelessTouchAction::Move => TouchAction::Move,
                WirelessTouchAction::Up => TouchAction::Up,
                WirelessTouchAction::Cancel => TouchAction::Cancel,
            },
            pointer_id: 0,
            points,
        })
    }
}

/// -1.0...1.0 of the screen to the wire's signed fraction (32767 = one screen).
fn signed_fraction(v: f32) -> Result<i16, ConduitError> {
    if !v.is_finite() || !(-1.0..=1.0).contains(&v) {
        return Err(ConduitError::InvalidArgument { reason: "scroll delta outside -1...1".into() });
    }
    Ok((v * 32_767.0).round() as i16)
}

impl TryFrom<WirelessScrollEvent> for ScrollEvent {
    type Error = ConduitError;
    fn try_from(e: WirelessScrollEvent) -> Result<Self, ConduitError> {
        Ok(Self { x: norm(e.x)?, y: norm(e.y)?, dx: signed_fraction(e.dx)?, dy: signed_fraction(e.dy)? })
    }
}

fn invalid(e: conduit_protocol::ProtocolError) -> ConduitError {
    ConduitError::InvalidArgument { reason: e.to_string() }
}

/// Receives video and stream state on background threads. Return quickly: frames that arrive
/// while a call is still running wait in (or are dropped from) the bounded queue.
#[uniffi::export(with_foreign)]
pub trait VideoFrameListener: Send + Sync {
    fn on_video_frame(&self, frame: VideoFrame);
    fn on_stream_state(&self, state: WirelessStreamState);
}

#[derive(uniffi::Object)]
pub struct VideoSubscription {
    stop: Arc<AtomicBool>,
    /// Woken on cancel so the pump thread, blocked with no timer, ends at once (R-26).
    queue: Arc<MediaQueue>,
    task: Option<tokio::task::AbortHandle>,
}

#[uniffi::export]
impl VideoSubscription {
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Release);
        self.queue.wake();
        if let Some(t) = &self.task {
            t.abort();
        }
    }
}

impl Drop for VideoSubscription {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Drains the queue on a dedicated thread so a slow listener never blocks the tokio runtime.
/// The thread sleeps on the queue's condition variable: no periodic wake-ups while no video
/// flows, and it ends as soon as the subscription is cancelled or dropped (R-26).
fn run_pump(
    queue: Arc<MediaQueue>,
    handle: TransportHandle,
    rt: Option<tokio::runtime::Handle>,
    listener: Arc<dyn VideoFrameListener>,
    stop: Arc<AtomicBool>,
    current: Arc<AtomicU32>,
) {
    loop {
        match queue.wait_next(&stop) {
            MediaWake::Stopped => return,
            MediaWake::Frame(chunk) => {
                current.store(chunk.stream_id, Ordering::Relaxed);
                listener.on_video_frame(chunk.into());
            }
            MediaWake::KeyframeDue => {}
        }
        if queue.take_keyframe_request() {
            let id = current.load(Ordering::Relaxed);
            if let (Some(rt), true) = (&rt, id != 0) {
                let h = handle.clone();
                rt.spawn(async move {
                    let _ = h.wireless_request_keyframe(id).await;
                });
            }
        }
    }
}

async fn run_state_feed(handle: TransportHandle, listener: Arc<dyn VideoFrameListener>, current: Arc<AtomicU32>) {
    run_session_feed(handle, StreamStates { listener, current, last: None }).await;
}

/// Forwards `media.state` pushes and reports a running stream as stopped when its session ends.
struct StreamStates {
    listener: Arc<dyn VideoFrameListener>,
    current: Arc<AtomicU32>,
    last: Option<WirelessStreamState>,
}

impl SessionFeed for StreamStates {
    async fn up(&mut self, _handle: &TransportHandle) {}

    /// Left or replaced (Wi-Fi -> USB stays Active): the phone ended the session's streams.
    fn down(&mut self, _handle: &TransportHandle, _why: SessionDown) {
        if let Some(prev) = self.last.take() {
            if prev.phase != WirelessStreamPhase::Stopped {
                self.listener.on_stream_state(WirelessStreamState {
                    phase: WirelessStreamPhase::Stopped,
                    reason: WirelessStopReason::Disconnected,
                    ..prev
                });
            }
        }
    }

    async fn push(&mut self, _handle: &TransportHandle, p: &Push) {
        if let Ok(Some(s)) = StreamState::from_push(p) {
            let s = WirelessStreamState::from(s);
            self.current.store(s.stream_id, Ordering::Relaxed);
            self.last = Some(s);
            self.listener.on_stream_state(s);
        }
    }

    /// The next state push (or the next keyframe) brings the view up to date.
    async fn lagged(&mut self, _handle: &TransportHandle) {}
}

#[uniffi::export]
impl ConduitClient {
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn start_wireless_camera(&self, config: WirelessCameraConfig) -> Result<WirelessStreamInfo, ConduitError> {
        let cfg = CameraConfig {
            lens: config.lens.into(),
            max_edge: config.max_edge,
            fps: config.fps,
            bitrate_bps: config.bitrate_bps,
            zoom_x100: zoom_x100(config.zoom)?,
            torch: config.torch,
            rotation_lock: rotation_lock(config.rotation_lock),
        };
        cfg.encode().map_err(invalid)?;
        let r = self.handle().wireless_camera_start(&cfg).await?;
        Ok(WirelessStreamInfo { stream_id: r.stream_id, phase: phase(r.phase) })
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn update_wireless_camera(&self, update: WirelessCameraUpdate) -> Result<(), ConduitError> {
        let u = CameraUpdate {
            lens: update.lens.into(),
            zoom_x100: zoom_x100(update.zoom)?,
            torch: update.torch,
            bitrate_bps: update.bitrate_bps,
            rotation_lock: rotation_lock(update.rotation_lock),
        };
        u.encode().map_err(invalid)?;
        Ok(self.handle().wireless_camera_update(&u).await?)
    }

    /// The phone's monotonic clock in µs, the time base of video timestamps (latency harness).
    /// `Remote { status: 404 }` from an older phone.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn phone_media_clock_us(&self) -> Result<u64, ConduitError> {
        Ok(self.handle().wireless_media_clock().await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn stop_wireless_camera(&self) -> Result<(), ConduitError> {
        Ok(self.handle().wireless_camera_stop().await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn start_wireless_mirror(&self, config: WirelessMirrorConfig) -> Result<WirelessStreamInfo, ConduitError> {
        let cfg = MirrorConfig { max_edge: config.max_edge, fps: config.fps, bitrate_bps: config.bitrate_bps };
        cfg.encode().map_err(invalid)?;
        let r = self.handle().wireless_mirror_start(&cfg).await?;
        Ok(WirelessStreamInfo { stream_id: r.stream_id, phase: phase(r.phase) })
    }

    /// `Remote { status: 503 }` means the phone's Conduit Input accessibility service is off.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_wireless_input(&self, event: WirelessInputEvent) -> Result<(), ConduitError> {
        let e = InputEvent::try_from(event)?;
        e.encode().map_err(invalid)?;
        Ok(self.handle().wireless_input(&e).await?)
    }

    /// One live pointer step. Await each call before the next so the phone sees them in order.
    /// `Remote { status: 503 }`: input is off on the phone; `404`: the phone predates live input
    /// (`peer_supports_live_input` is false).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_wireless_touch(&self, event: WirelessTouchEvent) -> Result<(), ConduitError> {
        let e = TouchEvent::try_from(event)?;
        e.encode().map_err(invalid)?;
        Ok(self.handle().wireless_touch(&e).await?)
    }

    /// One mouse-wheel step (same replies as `send_wireless_touch`).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_wireless_scroll(&self, event: WirelessScrollEvent) -> Result<(), ConduitError> {
        let e = ScrollEvent::try_from(event)?;
        Ok(self.handle().wireless_scroll(&e).await?)
    }

    /// One key press (Android `KEYCODE_*` and `META_*_ON` bits) into the phone's focused text
    /// field. `Remote { status: 503 }`: input is off; `404`: the phone predates typing.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_wireless_key(&self, keycode: u16, meta: u32) -> Result<(), ConduitError> {
        let k = KeyPress { keycode, meta };
        k.encode().map_err(invalid)?;
        Ok(self.handle().wireless_key(&k).await?)
    }

    /// Typed text for the phone's focused text field (1...1024 bytes of UTF-8). Never logged.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_wireless_text(&self, text: String) -> Result<(), ConduitError> {
        conduit_protocol::encode_text_input(&text).map_err(invalid)?;
        Ok(self.handle().wireless_text(&text).await?)
    }

    /// Select all / cut / copy / paste in the phone's focused text field.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_wireless_edit(&self, action: WirelessEditAction) -> Result<(), ConduitError> {
        let a = match action {
            WirelessEditAction::SelectAll => EditAction::SelectAll,
            WirelessEditAction::Cut => EditAction::Cut,
            WirelessEditAction::Copy => EditAction::Copy,
            WirelessEditAction::Paste => EditAction::Paste,
        };
        Ok(self.handle().wireless_edit(a).await?)
    }

    /// The connected phone accepts typing (`send_wireless_key` / `_text` / `_edit`).
    pub fn peer_supports_keyboard(&self) -> bool {
        self.handle().peer_supports_keyboard()
    }

    /// The connected phone replays live pointer input (`send_wireless_touch` / `_scroll`).
    pub fn peer_supports_live_input(&self) -> bool {
        self.handle().peer_supports_live_input()
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn stop_wireless_mirror(&self) -> Result<(), ConduitError> {
        Ok(self.handle().wireless_mirror_stop().await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn request_wireless_keyframe(&self, stream_id: u32) -> Result<(), ConduitError> {
        Ok(self.handle().wireless_request_keyframe(stream_id).await?)
    }

    /// Delivers video frames and stream state until cancelled. Use one subscription per client:
    /// the video queue has a single consumer.
    pub fn subscribe_video_frames(&self, listener: Arc<dyn VideoFrameListener>) -> Arc<VideoSubscription> {
        let stop = Arc::new(AtomicBool::new(false));
        let current = Arc::new(AtomicU32::new(0));
        let handle = self.handle().clone();
        let rt = self.runtime().map(|r| r.handle().clone());
        let task = rt.as_ref().map(|rt| {
            rt.spawn(run_state_feed(handle.clone(), Arc::clone(&listener), Arc::clone(&current))).abort_handle()
        });
        let queue = Arc::clone(handle.media_queue());
        let pump_queue = Arc::clone(&queue);
        let (s, c) = (Arc::clone(&stop), Arc::clone(&current));
        let spawned = std::thread::Builder::new()
            .name("conduit-video".into())
            .spawn(move || run_pump(pump_queue, handle, rt, listener, s, c));
        if spawned.is_err() {
            stop.store(true, Ordering::Release);
        }
        Arc::new(VideoSubscription { stop, queue, task })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe_and_redacted() {
        assert_send_sync::<VideoSubscription>();
        assert_send_sync::<VideoFrame>();
        assert_send_sync::<WirelessStreamState>();
        let f = VideoFrame {
            stream_id: 1,
            is_config: false,
            is_keyframe: true,
            is_end_of_stream: false,
            pts_us: 1,
            width: 2,
            height: 2,
            rotation: 0,
            data: vec![0, 0, 1, 0xAB, 0xCD],
        };
        let dbg = format!("{f:?}");
        assert!(dbg.contains("len: 5") && !dbg.contains("171"), "{dbg}");
    }

    #[test]
    fn converts_controls_and_rejects_bad_input() {
        assert_eq!(zoom_x100(1.0).expect("z"), 100);
        assert_eq!(zoom_x100(250.0).expect("clamped"), 10_000);
        assert!(zoom_x100(f32::NAN).is_err());
        assert_eq!(rotation_lock(None), ROTATION_FOLLOW_GRAVITY);
        let tap = WirelessInputEvent { kind: WirelessInputKind::Tap, x0: 0.5, y0: 1.0, x1: 0.5, y1: 1.0, duration_ms: 40 };
        let e = InputEvent::try_from(tap).expect("tap");
        assert_eq!((e.x0, e.y0), (32_768, 65_535));
        assert!(InputEvent::try_from(WirelessInputEvent { x0: 1.5, ..tap }).is_err());
        assert!(InputEvent::try_from(WirelessInputEvent { y0: f32::INFINITY, ..tap }).is_err());
    }

    #[test]
    fn converts_touch_and_scroll_and_rejects_bad_input() {
        let pt = |x: f32, y: f32| WirelessTouchPoint { x, y, dt_ms: 8 };
        let down = WirelessTouchEvent { action: WirelessTouchAction::Down, points: vec![pt(0.0, 1.0)] };
        let e = TouchEvent::try_from(down.clone()).expect("down");
        assert_eq!(e.action, TouchAction::Down);
        assert_eq!((e.points[0].x, e.points[0].y, e.points[0].dt_ms), (0, 65_535, 8));
        assert!(TouchEvent::try_from(WirelessTouchEvent { points: vec![pt(1.2, 0.5)], ..down.clone() }).is_err());
        assert!(TouchEvent::try_from(WirelessTouchEvent { points: vec![pt(f32::NAN, 0.5)], ..down.clone() }).is_err());
        // Counts are checked when encoding, before anything is sent.
        let up_empty = TouchEvent::try_from(WirelessTouchEvent { action: WirelessTouchAction::Up, points: vec![] });
        assert!(up_empty.expect("converts").encode().is_err());

        let wheel = WirelessScrollEvent { x: 0.5, y: 0.5, dx: -1.0, dy: 0.25 };
        let s = ScrollEvent::try_from(wheel).expect("scroll");
        assert_eq!((s.x, s.dx, s.dy), (32_768, -32_767, 8_192));
        assert!(ScrollEvent::try_from(WirelessScrollEvent { dy: 1.5, ..wheel }).is_err());
        assert!(ScrollEvent::try_from(WirelessScrollEvent { dx: f32::INFINITY, ..wheel }).is_err());
    }

    #[test]
    fn chunk_conversion_moves_bytes() {
        let chunk = MediaChunk {
            stream_id: 3,
            flags: conduit_protocol::MEDIA_FLAG_KEY | conduit_protocol::MEDIA_FLAG_CONFIG,
            pts_us: 9,
            width: 4,
            height: 4,
            rotation: 270,
            data: vec![0, 0, 0, 1, 0x67],
        };
        let ptr = chunk.data.as_ptr();
        let frame = VideoFrame::from(chunk);
        assert_eq!(frame.data.as_ptr(), ptr, "no copy between the queue and the FFI record");
        assert!(frame.is_keyframe && frame.is_config && !frame.is_end_of_stream);
        assert_eq!(frame.rotation, 270);
    }

    #[test]
    fn calls_fail_offline_and_validate_first() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            let cfg = WirelessCameraConfig {
                lens: WirelessLens::Back,
                max_edge: 1280,
                fps: 30,
                bitrate_bps: 6_000_000,
                zoom: 1.0,
                torch: false,
                rotation_lock: None,
            };
            assert!(matches!(c.start_wireless_camera(cfg).await, Err(ConduitError::NotConnected)));
            assert!(matches!(
                c.start_wireless_camera(WirelessCameraConfig { fps: 0, ..cfg }).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
            assert!(matches!(
                c.start_wireless_mirror(WirelessMirrorConfig { max_edge: 1, fps: 30, bitrate_bps: 1 }).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
        });
        struct Sink;
        impl VideoFrameListener for Sink {
            fn on_video_frame(&self, _frame: VideoFrame) {}
            fn on_stream_state(&self, _state: WirelessStreamState) {}
        }
        let sub = c.subscribe_video_frames(Arc::new(Sink));
        sub.cancel();
    }
}
