//! Wireless camera / mirror control RPCs and the bounded phone -> Mac video queue (Slice 7.6).
//!
//! The session reader hands every `FrameKind::Media` frame straight to [`MediaQueue::push`],
//! which never blocks, so video can never hold up `PING`, RPC responses, notifications or VFS
//! traffic behind a slow consumer. The queue is bounded by frame count and bytes. When it is
//! full it drops the oldest P-frame plus the P-frames that depend on it, drops further P-frames
//! until the next IDR, and asks for a keyframe. SPS/PPS and IDR frames are kept whenever there
//! is anything else to drop. Video bytes are never logged.

use crate::error::TransportError;
use crate::manager::TransportHandle;
use conduit_protocol::media::{
    encode_stream_id, METHOD_MEDIA_CAMERA_START, METHOD_MEDIA_CAMERA_STOP,
    METHOD_MEDIA_CAMERA_UPDATE, METHOD_MEDIA_INPUT, METHOD_MEDIA_MIRROR_START, METHOD_MEDIA_MIRROR_STOP,
    METHOD_MEDIA_EDIT, METHOD_MEDIA_KEY, METHOD_MEDIA_SCROLL, METHOD_MEDIA_TEXT, METHOD_MEDIA_TOUCH,
    METHOD_MEDIA_REQUEST_KEYFRAME, METHOD_MEDIA_CLOCK, decode_media_clock,
};
use conduit_protocol::{
    encode_text_input, CameraConfig, CameraUpdate, EditAction, InputEvent, KeyPress, MediaChunk, MirrorConfig,
    ScrollEvent, StartReply, TouchEvent,
};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Default bound: about half a second of 30 fps video.
pub const MEDIA_QUEUE_FRAMES: usize = 12;
/// Default byte bound across all queued access units.
pub const MEDIA_QUEUE_BYTES: usize = 12 * 1024 * 1024;
/// Minimum spacing between keyframe requests raised by the queue.
const KEYFRAME_REQUEST_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MediaQueueStats {
    pub queued: usize,
    pub queued_bytes: usize,
    pub delivered: u64,
    pub dropped: u64,
    pub awaiting_keyframe: bool,
}

struct Inner {
    frames: VecDeque<MediaChunk>,
    bytes: usize,
    awaiting_key: bool,
    keyframe_wanted: bool,
    last_keyframe_request: Option<Instant>,
    delivered: u64,
    dropped: u64,
}

/// Why [`MediaQueue::wait_next`] returned.
#[derive(Debug)]
pub enum MediaWake {
    Frame(MediaChunk),
    /// Frames were dropped and a keyframe request may be sent now
    /// ([`MediaQueue::take_keyframe_request`] returns `true`).
    KeyframeDue,
    /// The consumer's stop flag is set.
    Stopped,
}

/// Single-consumer, drop-oldest, never-blocking-on-push video queue.
pub struct MediaQueue {
    inner: Mutex<Inner>,
    ready: Condvar,
    max_frames: usize,
    max_bytes: usize,
}

impl Default for MediaQueue {
    fn default() -> Self {
        Self::new(MEDIA_QUEUE_FRAMES, MEDIA_QUEUE_BYTES)
    }
}

impl MediaQueue {
    pub fn new(max_frames: usize, max_bytes: usize) -> Self {
        Self {
            inner: Mutex::new(Inner {
                frames: VecDeque::with_capacity(max_frames.max(1)),
                bytes: 0,
                awaiting_key: false,
                keyframe_wanted: false,
                last_keyframe_request: None,
                delivered: 0,
                dropped: 0,
            }),
            ready: Condvar::new(),
            max_frames: max_frames.max(2),
            max_bytes: max_bytes.max(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        crate::lock(&self.inner)
    }

    /// Enqueues one chunk without ever blocking the caller (the session reader).
    pub fn push(&self, chunk: MediaChunk) {
        let mut g = self.lock();
        let is_delta = !chunk.is_key() && !chunk.is_config() && !chunk.is_eos();
        if chunk.is_key() {
            g.awaiting_key = false;
        } else if is_delta && g.awaiting_key {
            // Its reference picture was dropped: decoding it would only show corruption.
            g.dropped += 1;
            Self::wake_for_keyframe(g, &self.ready);
            return;
        }
        let len = chunk.data.len();
        while !g.frames.is_empty() && (g.frames.len() >= self.max_frames || g.bytes + len > self.max_bytes) {
            Self::drop_one(&mut g);
        }
        if chunk.is_key() {
            // Evicting an older IDR above may have set this; the new IDR resynchronises.
            g.awaiting_key = false;
        } else if is_delta && g.awaiting_key {
            g.dropped += 1;
            Self::wake_for_keyframe(g, &self.ready);
            return;
        }
        g.bytes += len;
        g.frames.push_back(chunk);
        drop(g);
        self.ready.notify_one();
    }

    /// A dropped frame still needs a keyframe request even though nothing was queued: wake a
    /// consumer blocked in [`Self::wait_next`] so it can send one.
    fn wake_for_keyframe(g: std::sync::MutexGuard<'_, Inner>, ready: &Condvar) {
        let wanted = g.keyframe_wanted;
        drop(g);
        if wanted {
            ready.notify_all();
        }
    }

    /// Blocks until there is a frame to deliver, a keyframe request is due, or `stop` is set
    /// (R-26). It never wakes on a timer while idle: only a push, a due keyframe request,
    /// [`Self::wake`] or [`Self::reset`] ends the wait.
    pub fn wait_next(&self, stop: &AtomicBool) -> MediaWake {
        let mut g = self.lock();
        loop {
            // Checked under the lock: `wake` takes it too, so a stop is never missed.
            if stop.load(AtomicOrdering::Acquire) {
                return MediaWake::Stopped;
            }
            if let Some(f) = g.frames.pop_front() {
                g.bytes = g.bytes.saturating_sub(f.data.len());
                g.delivered += 1;
                return MediaWake::Frame(f);
            }
            let wait = if g.keyframe_wanted {
                let now = Instant::now();
                match g.last_keyframe_request.map(|t| t + KEYFRAME_REQUEST_INTERVAL) {
                    Some(due) if due > now => Some(due - now),
                    // Due now: let the caller send it.
                    _ => return MediaWake::KeyframeDue,
                }
            } else {
                None
            };
            g = match wait {
                // Only while a rate-limited keyframe request is pending.
                Some(d) => match self.ready.wait_timeout(g, d) {
                    Ok((guard, _)) => guard,
                    Err(poisoned) => poisoned.into_inner().0,
                },
                None => match self.ready.wait(g) {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                },
            };
        }
    }

    /// Wakes every consumer blocked in [`Self::wait_next`] (call after setting its stop flag).
    pub fn wake(&self) {
        let g = self.lock();
        drop(g);
        self.ready.notify_all();
    }

    /// Drops the oldest P-frame (and every P-frame after it up to the next IDR). Falls back to
    /// the oldest frame of any kind only when the queue holds nothing but config / IDR frames.
    fn drop_one(g: &mut Inner) {
        let idx = g
            .frames
            .iter()
            .position(|f| !f.is_key() && !f.is_config() && !f.is_eos())
            .unwrap_or(0);
        let Some(removed) = g.frames.remove(idx) else { return };
        g.bytes = g.bytes.saturating_sub(removed.data.len());
        g.dropped += 1;
        if removed.is_config() && !removed.is_key() || removed.is_eos() {
            return;
        }
        // Everything that predicted from the removed picture is now undecodable.
        let mut saw_key = false;
        let mut i = idx;
        while i < g.frames.len() {
            let f = &g.frames[i];
            if f.is_key() {
                saw_key = true;
                break;
            }
            if !f.is_config() && !f.is_eos() {
                if let Some(r) = g.frames.remove(i) {
                    g.bytes = g.bytes.saturating_sub(r.data.len());
                    g.dropped += 1;
                }
                continue;
            }
            i += 1;
        }
        if !saw_key {
            g.awaiting_key = true;
        }
        g.keyframe_wanted = true;
    }

    /// Non-blocking pop.
    pub fn try_pop(&self) -> Option<MediaChunk> {
        let mut g = self.lock();
        let f = g.frames.pop_front()?;
        g.bytes = g.bytes.saturating_sub(f.data.len());
        g.delivered += 1;
        Some(f)
    }

    /// Waits up to `timeout` for the next chunk. Used by the FFI pump on its own thread.
    pub fn pop_timeout(&self, timeout: Duration) -> Option<MediaChunk> {
        let deadline = Instant::now() + timeout;
        let mut g = self.lock();
        loop {
            if let Some(f) = g.frames.pop_front() {
                g.bytes = g.bytes.saturating_sub(f.data.len());
                g.delivered += 1;
                return Some(f);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            g = match self.ready.wait_timeout(g, deadline - now) {
                Ok((guard, _)) => guard,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }

    /// Returns `true` (at most every 500 ms) when frames were dropped and the decoder needs a
    /// fresh IDR. The caller sends `media.request_keyframe`.
    pub fn take_keyframe_request(&self) -> bool {
        let mut g = self.lock();
        if !g.keyframe_wanted {
            return false;
        }
        let now = Instant::now();
        if g.last_keyframe_request.is_some_and(|t| now.duration_since(t) < KEYFRAME_REQUEST_INTERVAL) {
            return false;
        }
        g.keyframe_wanted = false;
        g.last_keyframe_request = Some(now);
        true
    }

    /// Clears everything (tunnel dropped or a new session started).
    pub fn reset(&self) {
        let mut g = self.lock();
        g.dropped += g.frames.len() as u64;
        g.frames.clear();
        g.bytes = 0;
        g.awaiting_key = false;
        g.keyframe_wanted = false;
        drop(g);
        self.ready.notify_all();
    }

    pub fn stats(&self) -> MediaQueueStats {
        let g = self.lock();
        MediaQueueStats {
            queued: g.frames.len(),
            queued_bytes: g.bytes,
            delivered: g.delivered,
            dropped: g.dropped,
            awaiting_keyframe: g.awaiting_key,
        }
    }
}

impl TransportHandle {
    async fn media_call(&self, method: &str, body: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        self.call_ok(method, body).await
    }

    /// Starts the phone camera stream. The phone answers right away; progress arrives as
    /// `media.state` pushes and video as media frames.
    pub async fn wireless_camera_start(&self, config: &CameraConfig) -> Result<StartReply, TransportError> {
        self.media_queue().reset();
        let body = self.media_call(METHOD_MEDIA_CAMERA_START, config.encode()?).await?;
        Ok(StartReply::decode(&body)?)
    }

    pub async fn wireless_camera_update(&self, update: &CameraUpdate) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_CAMERA_UPDATE, update.encode()?).await.map(|_| ())
    }

    pub async fn wireless_camera_stop(&self) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_CAMERA_STOP, Vec::new()).await.map(|_| ())
    }

    /// Asks the phone to mirror its screen. The phone must show Android's screen-capture consent
    /// for every session, so the reply is usually `AwaitingConsent`.
    pub async fn wireless_mirror_start(&self, config: &MirrorConfig) -> Result<StartReply, TransportError> {
        self.media_queue().reset();
        let body = self.media_call(METHOD_MEDIA_MIRROR_START, config.encode()?).await?;
        Ok(StartReply::decode(&body)?)
    }

    pub async fn wireless_mirror_stop(&self) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_MIRROR_STOP, Vec::new()).await.map(|_| ())
    }

    /// Sends one tap / swipe / navigation action. `Remote(503)` means input control is off on
    /// the phone (view-only).
    pub async fn wireless_input(&self, event: &InputEvent) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_INPUT, event.encode()?).await.map(|_| ())
    }

    /// Sends one live pointer step. The phone queues it for its input thread and answers at once,
    /// so a caller that awaits each call keeps the steps in order. `Remote(503)`: input is off;
    /// `Remote(404)`: a phone without live input (check [`Self::peer_supports_live_input`]).
    pub async fn wireless_touch(&self, event: &TouchEvent) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_TOUCH, event.encode()?).await.map(|_| ())
    }

    /// Sends one mouse-wheel step (same replies as [`Self::wireless_touch`]).
    pub async fn wireless_scroll(&self, event: &ScrollEvent) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_SCROLL, event.encode()).await.map(|_| ())
    }

    /// One key press into the phone's focused text field (same replies as [`Self::wireless_touch`]).
    pub async fn wireless_key(&self, key: &KeyPress) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_KEY, key.encode()?).await.map(|_| ())
    }

    /// Typed text for the phone's focused text field. Never logged.
    pub async fn wireless_text(&self, text: &str) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_TEXT, encode_text_input(text)?).await.map(|_| ())
    }

    /// Select all / cut / copy / paste in the phone's focused text field.
    pub async fn wireless_edit(&self, action: EditAction) -> Result<(), TransportError> {
        self.media_call(METHOD_MEDIA_EDIT, vec![action as u8]).await.map(|_| ())
    }

    /// True when the connected phone advertised typing in its `sys.hello`.
    pub fn peer_supports_keyboard(&self) -> bool {
        self.peer_info().and_then(|i| i.features).is_some_and(|f| f.supports_keyboard())
    }

    /// True when the connected phone advertised live pointer input in its `sys.hello`.
    pub fn peer_supports_live_input(&self) -> bool {
        self.peer_info().and_then(|i| i.features).is_some_and(|f| f.supports_live_input())
    }

    /// The phone's monotonic clock in µs (the video timestamps' time base).
    pub async fn wireless_media_clock(&self) -> Result<u64, TransportError> {
        let body = self.media_call(METHOD_MEDIA_CLOCK, Vec::new()).await?;
        Ok(decode_media_clock(&body)?)
    }

    pub async fn wireless_request_keyframe(&self, stream_id: u32) -> Result<(), TransportError> {
        if stream_id == 0 {
            return Err(TransportError::Protocol(conduit_protocol::ProtocolError::Malformed(
                "empty media stream id",
            )));
        }
        self.media_call(METHOD_MEDIA_REQUEST_KEYFRAME, encode_stream_id(stream_id)).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::{MEDIA_FLAG_CONFIG, MEDIA_FLAG_KEY};

    fn chunk(flags: u8, n: u8, len: usize) -> MediaChunk {
        let mut data = vec![0, 0, 0, 1, if flags & MEDIA_FLAG_KEY != 0 { 0x65 } else { 0x41 }];
        data.resize(len.max(5), n);
        MediaChunk { stream_id: 1, flags, pts_us: u64::from(n), width: 64, height: 64, rotation: 0, data }
    }

    fn drain(q: &MediaQueue) -> Vec<(u8, u64)> {
        std::iter::from_fn(|| q.try_pop()).map(|c| (c.flags, c.pts_us)).collect()
    }

    #[test]
    fn keeps_config_and_idr_and_drops_dependent_p_frames_on_overflow() {
        let q = MediaQueue::new(4, usize::MAX);
        q.push(chunk(MEDIA_FLAG_CONFIG, 0, 8));
        q.push(chunk(MEDIA_FLAG_KEY, 1, 8));
        q.push(chunk(0, 2, 8));
        q.push(chunk(0, 3, 8));
        // Full: dropping P2 makes P3 undecodable, and P4 must wait for the next IDR.
        q.push(chunk(0, 4, 8));
        let s = q.stats();
        assert!(s.awaiting_keyframe);
        assert_eq!(s.dropped, 3);
        assert!(q.take_keyframe_request());
        assert!(!q.take_keyframe_request(), "rate limited");
        q.push(chunk(0, 5, 8));
        q.push(chunk(MEDIA_FLAG_KEY | MEDIA_FLAG_CONFIG, 6, 8));
        q.push(chunk(0, 7, 8));
        assert_eq!(
            drain(&q),
            vec![(MEDIA_FLAG_CONFIG, 0), (MEDIA_FLAG_KEY, 1), (MEDIA_FLAG_KEY | MEDIA_FLAG_CONFIG, 6), (0, 7)]
        );
        assert!(!q.stats().awaiting_keyframe);
    }

    #[test]
    fn drops_oldest_p_frames_but_keeps_those_after_a_newer_idr() {
        let q = MediaQueue::new(5, usize::MAX);
        q.push(chunk(MEDIA_FLAG_KEY, 1, 8));
        q.push(chunk(0, 2, 8));
        q.push(chunk(MEDIA_FLAG_KEY, 3, 8));
        q.push(chunk(0, 4, 8));
        q.push(chunk(0, 5, 8));
        q.push(chunk(0, 6, 8));
        // P2 is dropped; P4..P6 predict from IDR3 and survive.
        assert_eq!(drain(&q), vec![(MEDIA_FLAG_KEY, 1), (MEDIA_FLAG_KEY, 3), (0, 4), (0, 5), (0, 6)]);
        assert!(!q.stats().awaiting_keyframe);
    }

    #[test]
    fn an_idr_that_evicts_an_older_idr_still_resynchronises() {
        // Making room for IDR3 drops P2 with nothing newer to resync from, which arms
        // "awaiting keyframe"; IDR3 itself must clear it so P4 is kept.
        let q = MediaQueue::new(3, usize::MAX);
        q.push(chunk(MEDIA_FLAG_KEY, 1, 8));
        q.push(chunk(0, 2, 8));
        q.push(chunk(0, 5, 8));
        q.push(chunk(MEDIA_FLAG_KEY, 3, 8));
        q.push(chunk(0, 4, 8));
        assert!(!q.stats().awaiting_keyframe);
        assert_eq!(drain(&q), vec![(MEDIA_FLAG_KEY, 1), (MEDIA_FLAG_KEY, 3), (0, 4)]);
    }

    #[test]
    fn byte_budget_bounds_memory() {
        let q = MediaQueue::new(100, 64);
        q.push(chunk(MEDIA_FLAG_KEY, 1, 30));
        for n in 2..20 {
            q.push(chunk(0, n, 30));
        }
        assert!(q.stats().queued_bytes <= 64);
        // An oversized IDR still gets through by evicting older frames.
        q.push(chunk(MEDIA_FLAG_KEY, 50, 60));
        assert!(q.stats().queued_bytes <= 64);
        assert_eq!(drain(&q).last(), Some(&(MEDIA_FLAG_KEY, 50)));
    }

    #[test]
    fn pop_timeout_wakes_on_push_and_reset_clears() {
        let q = std::sync::Arc::new(MediaQueue::default());
        assert!(q.pop_timeout(Duration::from_millis(5)).is_none());
        let q2 = std::sync::Arc::clone(&q);
        let t = std::thread::spawn(move || q2.pop_timeout(Duration::from_secs(5)).map(|c| c.pts_us));
        std::thread::sleep(Duration::from_millis(20));
        q.push(chunk(MEDIA_FLAG_KEY, 9, 8));
        assert_eq!(t.join().ok().flatten(), Some(9));
        q.push(chunk(0, 10, 8));
        q.reset();
        assert_eq!(q.stats().queued, 0);
    }

    /// R-26: the consumer blocks with no timer while idle, wakes for a frame, and ends as soon
    /// as its stop flag is set and the queue is woken.
    #[test]
    fn wait_next_blocks_until_a_frame_or_stop() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let q = Arc::new(MediaQueue::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (q2, s2) = (Arc::clone(&q), Arc::clone(&stop));
        let t = std::thread::spawn(move || {
            let mut got = Vec::new();
            loop {
                match q2.wait_next(&s2) {
                    MediaWake::Frame(c) => got.push(c.pts_us),
                    MediaWake::KeyframeDue => {
                        q2.take_keyframe_request();
                    }
                    MediaWake::Stopped => return got,
                }
            }
        });
        std::thread::sleep(Duration::from_millis(30));
        q.push(chunk(MEDIA_FLAG_KEY, 1, 8));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!t.is_finished(), "an idle consumer keeps waiting");
        stop.store(true, std::sync::atomic::Ordering::Release);
        q.wake();
        assert_eq!(t.join().expect("pump"), vec![1]);
        // A stopped consumer returns at once even with frames queued for the next one.
        q.push(chunk(MEDIA_FLAG_KEY, 2, 8));
        assert!(matches!(q.wait_next(&stop), MediaWake::Stopped));
        // ... and the queue still serves a new subscription.
        let fresh = AtomicBool::new(false);
        assert!(matches!(q.wait_next(&fresh), MediaWake::Frame(c) if c.pts_us == 2));
    }

    /// A drop that needs a keyframe wakes the consumer even when nothing was queued, and a
    /// rate-limited request is retried once due instead of waiting for the next frame.
    #[test]
    fn wait_next_reports_due_keyframe_requests() {
        use std::sync::atomic::AtomicBool;
        let q = MediaQueue::new(2, usize::MAX);
        let stop = AtomicBool::new(false);
        q.push(chunk(MEDIA_FLAG_KEY, 1, 8));
        q.push(chunk(0, 2, 8));
        q.push(chunk(0, 3, 8)); // overflow: drops a P-frame and wants a keyframe
        let mut saw_due = false;
        for _ in 0..4 {
            match q.wait_next(&stop) {
                MediaWake::KeyframeDue => {
                    saw_due = true;
                    assert!(q.take_keyframe_request());
                    break;
                }
                MediaWake::Frame(_) => {}
                MediaWake::Stopped => unreachable!(),
            }
        }
        assert!(saw_due, "a keyframe request became due");
        // Drop again inside the 500 ms window: the request is pending but rate-limited, so the
        // wait is timed and ends when it is due.
        q.push(chunk(MEDIA_FLAG_KEY, 4, 8));
        q.push(chunk(0, 5, 8));
        q.push(chunk(0, 6, 8));
        let t = Instant::now();
        loop {
            match q.wait_next(&stop) {
                MediaWake::KeyframeDue => break,
                MediaWake::Frame(_) => {}
                MediaWake::Stopped => unreachable!(),
            }
        }
        assert!(t.elapsed() >= Duration::from_millis(300), "rate limit respected");
        assert!(q.take_keyframe_request());
    }
}
