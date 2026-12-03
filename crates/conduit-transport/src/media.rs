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
    METHOD_MEDIA_REQUEST_KEYFRAME,
};
use conduit_protocol::{CameraConfig, CameraUpdate, InputEvent, MediaChunk, MirrorConfig, StartReply};
use std::collections::VecDeque;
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
    /// Bumped by [`MediaQueue::reset`] so a blocked consumer can tell sessions apart.
    generation: u64,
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
                generation: 0,
            }),
            ready: Condvar::new(),
            max_frames: max_frames.max(2),
            max_bytes: max_bytes.max(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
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
            return;
        }
        g.bytes += len;
        g.frames.push_back(chunk);
        drop(g);
        self.ready.notify_one();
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
        g.generation = g.generation.wrapping_add(1);
        drop(g);
        self.ready.notify_all();
    }

    pub fn generation(&self) -> u64 {
        self.lock().generation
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
        let gen = q.generation();
        q.reset();
        assert_eq!(q.stats().queued, 0);
        assert_eq!(q.generation(), gen + 1);
    }
}
