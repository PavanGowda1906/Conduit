//! Bounded hand-over between the socket readers and the consumer's threads.
//!
//! The reader never waits: it pushes and goes on. If the consumer is too slow the video queue throws its
//! frames away, waits for the next key frame and tells the reader to request one, so the picture is late by
//! at most [`Limits::max_age`] instead of ever more. Codec configuration and picture sizes are never lost.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::demux::{AudioCodec, AudioPacket, VideoCodec, VideoPacket, VideoSize};

/// When a consumer counts as behind.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// The oldest waiting packet is older than this and more than `min_waiting` packets wait.
    pub max_age: Duration,
    pub min_waiting: usize,
    /// Hard caps, whatever the age.
    pub max_packets: usize,
    pub max_bytes: usize,
}

impl Limits {
    pub const VIDEO: Limits =
        Limits { max_age: Duration::from_millis(200), min_waiting: 4, max_packets: 120, max_bytes: 48 << 20 };
    pub const AUDIO: Limits =
        Limits { max_age: Duration::from_millis(300), min_waiting: 4, max_packets: 128, max_bytes: 1 << 20 };
}

/// Pause between two requests for a key frame while none arrives.
const RESET_RETRY: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VideoItem {
    Codec(VideoCodec),
    Size(VideoSize),
    Packet(VideoPacket),
}

/// What the reader should do after a push.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Push {
    Done,
    /// Ask the phone for a fresh stream.
    NeedKeyframe,
    /// The consumer is gone.
    Closed,
}

#[derive(Default)]
struct VideoState {
    items: VecDeque<(VideoItem, Instant)>,
    packets: usize,
    bytes: usize,
    config: Option<Vec<u8>>,
    /// Set while everything up to the next key frame is dropped; holds the time of the last request.
    waiting_since: Option<Instant>,
    dropped: u64,
    closed: bool,
}

pub(crate) struct VideoQueue {
    limits: Limits,
    state: Mutex<VideoState>,
    ready: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl VideoQueue {
    pub fn new(limits: Limits) -> VideoQueue {
        VideoQueue { limits, state: Mutex::default(), ready: Condvar::new() }
    }

    pub fn push_codec(&self, codec: VideoCodec, now: Instant) {
        lock(&self.state).items.push_back((VideoItem::Codec(codec), now));
        self.ready.notify_one();
    }

    pub fn push_size(&self, size: VideoSize, now: Instant) {
        lock(&self.state).items.push_back((VideoItem::Size(size), now));
        self.ready.notify_one();
    }

    pub fn push_packet(&self, mut packet: VideoPacket, now: Instant) -> Push {
        let mut st = lock(&self.state);
        if st.closed {
            return Push::Closed;
        }
        if packet.config {
            st.config = Some(packet.data.clone());
        }
        if let Some(asked) = st.waiting_since {
            if !packet.keyframe {
                // A config packet is kept above and goes out again before the key frame.
                st.dropped += u64::from(!packet.config);
                if now.duration_since(asked) >= RESET_RETRY {
                    st.waiting_since = Some(now);
                    return Push::NeedKeyframe;
                }
                return Push::Done;
            }
            st.waiting_since = None;
            packet.discontinuity = true;
            st.requeue_config(now);
        } else if !packet.config && self.behind(&st, now) {
            st.drop_packets();
            if !packet.keyframe {
                st.dropped += 1;
                st.waiting_since = Some(now);
                return Push::NeedKeyframe;
            }
            packet.discontinuity = true;
            st.requeue_config(now);
        }
        st.push(packet, now);
        drop(st);
        self.ready.notify_one();
        Push::Done
    }

    fn behind(&self, st: &VideoState, now: Instant) -> bool {
        let l = &self.limits;
        st.packets >= l.max_packets
            || st.bytes >= l.max_bytes
            || (st.packets > l.min_waiting
                && st
                    .items
                    .iter()
                    .find(|(i, _)| matches!(i, VideoItem::Packet(_)))
                    .is_some_and(|(_, at)| now.duration_since(*at) > l.max_age))
    }

    /// Waits for the next item; `None` once closed.
    pub fn pop(&self) -> Option<VideoItem> {
        let mut st = lock(&self.state);
        loop {
            if st.closed {
                return None;
            }
            if let Some((item, _)) = st.items.pop_front() {
                if let VideoItem::Packet(p) = &item {
                    st.packets -= 1;
                    st.bytes -= p.data.len();
                }
                return Some(item);
            }
            st = self.ready.wait(st).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Frames thrown away so far.
    pub fn dropped(&self) -> u64 {
        lock(&self.state).dropped
    }

    /// Wakes the consumer thread and discards what is left.
    pub fn close(&self) {
        let mut st = lock(&self.state);
        st.closed = true;
        st.items.clear();
        drop(st);
        self.ready.notify_all();
    }
}

impl VideoState {
    fn push(&mut self, packet: VideoPacket, now: Instant) {
        self.packets += 1;
        self.bytes += packet.data.len();
        self.items.push_back((VideoItem::Packet(packet), now));
    }

    fn requeue_config(&mut self, now: Instant) {
        if let Some(data) = self.config.clone() {
            let config =
                VideoPacket { data, pts_us: None, config: true, keyframe: false, discontinuity: false };
            self.push(config, now);
        }
    }

    /// Drops every waiting packet; codec and size items stay, in order.
    fn drop_packets(&mut self) {
        let frames = self.items.iter().filter(|(i, _)| matches!(i, VideoItem::Packet(p) if !p.config)).count();
        self.dropped += frames as u64;
        self.items.retain(|(i, _)| !matches!(i, VideoItem::Packet(_)));
        self.packets = 0;
        self.bytes = 0;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AudioItem {
    Codec(AudioCodec),
    Unavailable,
    Packet(AudioPacket),
}

#[derive(Default)]
struct AudioState {
    items: VecDeque<(AudioItem, Instant)>,
    bytes: usize,
    gap: bool,
    closed: bool,
}

/// Audio packets are independent, so a late consumer simply loses the oldest ones.
pub(crate) struct AudioQueue {
    limits: Limits,
    state: Mutex<AudioState>,
    ready: Condvar,
}

impl AudioQueue {
    pub fn new(limits: Limits) -> AudioQueue {
        AudioQueue { limits, state: Mutex::default(), ready: Condvar::new() }
    }

    /// False once the consumer is gone.
    pub fn push(&self, mut item: AudioItem, now: Instant) -> bool {
        let mut st = lock(&self.state);
        if st.closed {
            return false;
        }
        while self.behind(&st, now) {
            // Codec and config items at the front stay.
            let Some(i) = st.items.iter().position(|(i, _)| matches!(i, AudioItem::Packet(p) if !p.config)) else {
                break;
            };
            if let Some((AudioItem::Packet(p), _)) = st.items.remove(i) {
                st.bytes -= p.data.len();
            }
            st.gap = true;
            // The packet now at the front of the audio is the first one after the hole.
            if let Some(AudioItem::Packet(p)) = st.items.get_mut(i).map(|(i, _)| i) {
                p.discontinuity = true;
                st.gap = false;
            }
        }
        if let AudioItem::Packet(p) = &mut item {
            p.discontinuity |= std::mem::take(&mut st.gap);
            st.bytes += p.data.len();
        }
        st.items.push_back((item, now));
        drop(st);
        self.ready.notify_one();
        true
    }

    fn behind(&self, st: &AudioState, now: Instant) -> bool {
        let l = &self.limits;
        st.items.len() >= l.max_packets
            || st.bytes >= l.max_bytes
            || (st.items.len() > l.min_waiting
                && st
                    .items
                    .iter()
                    .find(|(i, _)| matches!(i, AudioItem::Packet(p) if !p.config))
                    .is_some_and(|(_, at)| now.duration_since(*at) > l.max_age))
    }

    pub fn pop(&self) -> Option<AudioItem> {
        let mut st = lock(&self.state);
        loop {
            if st.closed {
                return None;
            }
            if let Some((item, _)) = st.items.pop_front() {
                if let AudioItem::Packet(p) = &item {
                    st.bytes -= p.data.len();
                }
                return Some(item);
            }
            st = self.ready.wait(st).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    pub fn close(&self) {
        let mut st = lock(&self.state);
        st.closed = true;
        st.items.clear();
        drop(st);
        self.ready.notify_all();
    }
}

/// Glues a codec configuration packet to the key frame after it, for decoders and muxers that want every
/// key frame to be self-contained.
#[derive(Debug, Default)]
pub struct ConfigMerger {
    pending: Option<Vec<u8>>,
}

impl ConfigMerger {
    pub fn new() -> ConfigMerger {
        ConfigMerger::default()
    }

    /// `None` for a config packet (it is kept); otherwise the packet, with the configuration in front if one
    /// was waiting.
    pub fn merge(&mut self, mut packet: VideoPacket) -> Option<VideoPacket> {
        if packet.config {
            self.pending = Some(packet.data);
            return None;
        }
        if let Some(mut config) = self.pending.take() {
            config.extend_from_slice(&packet.data);
            packet.data = config;
        }
        Some(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: u64, keyframe: bool) -> VideoPacket {
        VideoPacket { data: vec![n as u8; 10], pts_us: Some(n), config: false, keyframe, discontinuity: false }
    }

    fn config(tag: u8) -> VideoPacket {
        VideoPacket { data: vec![tag], pts_us: None, config: true, keyframe: false, discontinuity: false }
    }

    const SIZE: VideoSize = VideoSize { width: 10, height: 20, client_resized: false };

    fn drain(q: &VideoQueue) -> Vec<VideoItem> {
        let n = lock(&q.state).items.len();
        (0..n).filter_map(|_| q.pop()).collect()
    }

    #[test]
    fn in_order_while_the_consumer_keeps_up() {
        let q = VideoQueue::new(Limits::VIDEO);
        let t = Instant::now();
        q.push_codec(VideoCodec::H264, t);
        q.push_size(SIZE, t);
        assert_eq!(q.push_packet(config(1), t), Push::Done);
        assert_eq!(q.push_packet(frame(1, true), t), Push::Done);
        assert_eq!(
            drain(&q),
            [
                VideoItem::Codec(VideoCodec::H264),
                VideoItem::Size(SIZE),
                VideoItem::Packet(config(1)),
                VideoItem::Packet(frame(1, true))
            ]
        );
        assert_eq!(q.dropped(), 0);
    }

    #[test]
    fn a_burst_is_not_a_slow_consumer() {
        let q = VideoQueue::new(Limits::VIDEO);
        let t = Instant::now();
        for n in 0..60 {
            assert_eq!(q.push_packet(frame(n, n == 0), t), Push::Done);
        }
        assert_eq!(drain(&q).len(), 60);
    }

    #[test]
    fn falls_back_to_the_next_key_frame() {
        let q = VideoQueue::new(Limits::VIDEO);
        let t = Instant::now();
        q.push_size(SIZE, t);
        q.push_packet(config(1), t);
        for n in 0..6 {
            q.push_packet(frame(n, n == 0), t);
        }
        let late = t + Duration::from_millis(300);
        assert_eq!(q.push_packet(frame(6, false), late), Push::NeedKeyframe);
        // Asked once; repeated only when nothing comes for a second.
        assert_eq!(q.push_packet(frame(7, false), late), Push::Done);
        assert_eq!(q.push_packet(frame(8, false), late + RESET_RETRY), Push::NeedKeyframe);
        let rotated = VideoSize { width: 20, height: 10, client_resized: false };
        q.push_size(rotated, late);
        assert_eq!(q.push_packet(config(2), late), Push::Done);
        assert_eq!(q.push_packet(frame(9, true), late), Push::Done);
        assert_eq!(q.push_packet(frame(10, false), late), Push::Done);
        assert_eq!(
            drain(&q),
            [
                VideoItem::Size(SIZE),
                VideoItem::Size(rotated),
                VideoItem::Packet(config(2)),
                VideoItem::Packet(VideoPacket { discontinuity: true, ..frame(9, true) }),
                VideoItem::Packet(frame(10, false)),
            ]
        );
        assert_eq!(q.dropped(), 9);
    }

    #[test]
    fn a_key_frame_repairs_the_queue_without_asking() {
        let q = VideoQueue::new(Limits { max_packets: 3, ..Limits::VIDEO });
        let t = Instant::now();
        q.push_packet(config(7), t);
        q.push_packet(frame(1, true), t);
        q.push_packet(frame(2, false), t);
        assert_eq!(q.push_packet(frame(3, true), t), Push::Done);
        assert_eq!(
            drain(&q),
            [
                VideoItem::Packet(config(7)),
                VideoItem::Packet(VideoPacket { discontinuity: true, ..frame(3, true) })
            ]
        );
    }

    #[test]
    fn bytes_are_capped() {
        let q = VideoQueue::new(Limits { max_bytes: 25, ..Limits::VIDEO });
        let t = Instant::now();
        for n in 0..3 {
            assert_eq!(q.push_packet(frame(n, n == 0), t), Push::Done);
        }
        assert_eq!(q.push_packet(frame(3, false), t), Push::NeedKeyframe);
    }

    #[test]
    fn closing_wakes_the_consumer() {
        let q = std::sync::Arc::new(VideoQueue::new(Limits::VIDEO));
        let waiter = std::thread::spawn({
            let q = q.clone();
            move || q.pop()
        });
        q.close();
        assert_eq!(waiter.join().unwrap(), None);
        assert_eq!(q.push_packet(frame(1, true), Instant::now()), Push::Closed);
    }

    #[test]
    fn late_audio_loses_the_oldest_packets() {
        let audio = |n: u8, config| AudioPacket { data: vec![n], pts_us: None, config, discontinuity: false };
        let q = AudioQueue::new(Limits { max_packets: 4, ..Limits::AUDIO });
        let t = Instant::now();
        q.push(AudioItem::Codec(AudioCodec::Opus), t);
        q.push(AudioItem::Packet(audio(0, true)), t);
        for n in 1..=5 {
            assert!(q.push(AudioItem::Packet(audio(n, false)), t));
        }
        let got: Vec<_> = (0..4).filter_map(|_| q.pop()).collect();
        assert_eq!(
            got,
            [
                AudioItem::Codec(AudioCodec::Opus),
                AudioItem::Packet(audio(0, true)),
                AudioItem::Packet(AudioPacket { discontinuity: true, ..audio(4, false) }),
                AudioItem::Packet(audio(5, false)),
            ]
        );
        q.close();
        assert!(!q.push(AudioItem::Unavailable, t));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn config_merger() {
        let mut m = ConfigMerger::new();
        assert_eq!(m.merge(config(5)), None);
        let merged = m.merge(frame(1, true)).unwrap();
        assert_eq!(merged.data[..2], [5, 1]);
        assert!(merged.keyframe);
        assert_eq!(m.merge(frame(2, false)), Some(frame(2, false)));
    }
}
