//! Live numbers of a running stream. Everything here is counted, never configured or guessed.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What a stream is really doing. Rates cover the last full second or so.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stats {
    /// GStreamer element that decodes, e.g. `vah264dec`; empty until one runs.
    pub decoder: String,
    pub hardware: bool,
    /// Pictures stay in GPU memory from the decoder to the window.
    pub zero_copy: bool,
    /// Access units received per second (what the phone sends).
    pub received_fps: f32,
    pub decoded_fps: f32,
    /// Pictures GTK really drew per second (0 while the view is hidden).
    pub presented_fps: f32,
    /// Access units that were never decoded since the stream began (decoder behind, or no keyframe).
    pub dropped: u64,
    /// How often the picture stopped for want of a keyframe since the stream began. One wait
    /// counts once, however long it takes and however often a keyframe is asked for.
    pub interruptions: u64,
    /// Mean time from receiving an access unit to handing its picture to the display, ms.
    pub decode_ms: f32,
    /// Mean and longest time from receiving a picture to drawing it, ms. What the link and the phone
    /// need before that is not in it.
    pub shown_ms: f32,
    pub shown_worst_ms: f32,
    /// Received bit rate, kbit/s.
    pub kbps: u32,
    /// Decoded size and rotation of the newest picture.
    pub format: Option<super::VideoFormat>,
}

/// When a picture came in, and the sender's own time stamp on it.
#[derive(Debug, Clone, Copy)]
pub struct Received {
    pub at: Instant,
    #[cfg_attr(not(test), allow(dead_code))]
    pub stamp_us: u64,
}

/// One drawn picture, for the measurements in `live.rs`.
#[cfg(test)]
pub struct Trace {
    pub stamp_us: u64,
    pub received: Instant,
    pub decoded: Instant,
    pub drawn: Instant,
}

#[cfg(test)]
pub static TRACE: Mutex<Vec<Trace>> = Mutex::new(Vec::new());

#[derive(Default)]
struct Rates {
    received: f32,
    decoded: f32,
    presented: f32,
    decode_ms: f32,
    shown_ms: f32,
    shown_worst_ms: f32,
    kbps: u32,
}

/// Counters written from any thread, turned into rates by [`Meter::rates`].
pub struct Meter {
    received: AtomicU32,
    bytes: AtomicU64,
    decoded: AtomicU32,
    decode_us: AtomicU64,
    presented: AtomicU32,
    dropped: AtomicU64,
    interruptions: AtomicU64,
    /// The newest picture out of the decoder, and the newest one the main thread took.
    newest: Mutex<Option<(Received, Instant)>>,
    taken: Mutex<Option<(Received, Instant)>>,
    shown_us: AtomicU64,
    shown_worst_us: AtomicU64,
    window: Mutex<(Instant, Rates)>,
}

/// Rates are recomputed once the window is this old, so several readers do not disturb each other.
const WINDOW: Duration = Duration::from_millis(900);

impl Default for Meter {
    fn default() -> Meter {
        Meter {
            received: AtomicU32::new(0),
            bytes: AtomicU64::new(0),
            decoded: AtomicU32::new(0),
            decode_us: AtomicU64::new(0),
            presented: AtomicU32::new(0),
            dropped: AtomicU64::new(0),
            interruptions: AtomicU64::new(0),
            newest: Mutex::new(None),
            taken: Mutex::new(None),
            shown_us: AtomicU64::new(0),
            shown_worst_us: AtomicU64::new(0),
            window: Mutex::new((Instant::now(), Rates::default())),
        }
    }
}

fn micros(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(0)
}

impl Meter {
    pub fn received(&self, bytes: usize) {
        self.received.fetch_add(1, Relaxed);
        self.bytes.fetch_add(bytes as u64, Relaxed);
    }

    pub fn decoded(&self, unit: Received) {
        self.decoded.fetch_add(1, Relaxed);
        self.decode_us.fetch_add(micros(unit.at.elapsed()), Relaxed);
        *super::lock(&self.newest) = Some((unit, Instant::now()));
    }

    /// The main thread has the newest picture now.
    pub fn taken(&self) {
        let newest = super::lock(&self.newest).take();
        if newest.is_some() {
            *super::lock(&self.taken) = newest;
        }
    }

    pub fn presented(&self) {
        self.presented.fetch_add(1, Relaxed);
        let Some((unit, _decoded)) = super::lock(&self.taken).take() else { return };
        let us = micros(unit.at.elapsed());
        self.shown_us.fetch_add(us, Relaxed);
        self.shown_worst_us.fetch_max(us, Relaxed);
        #[cfg(test)]
        super::lock(&TRACE).push(Trace {
            stamp_us: unit.stamp_us,
            received: unit.at,
            decoded: _decoded,
            drawn: Instant::now(),
        });
    }

    pub fn dropped(&self, n: u64) {
        self.dropped.fetch_add(n, Relaxed);
    }

    pub fn interrupted(&self) {
        self.interruptions.fetch_add(1, Relaxed);
    }

    /// A new stream: counts start over.
    pub fn restart(&self) {
        self.dropped.store(0, Relaxed);
        self.interruptions.store(0, Relaxed);
        let mut w = super::lock(&self.window);
        self.take(1.0);
        *w = (Instant::now(), Rates::default());
    }

    fn take(&self, secs: f32) -> Rates {
        let rate = |n: u32| n as f32 / secs;
        let decoded = self.decoded.swap(0, Relaxed);
        let us = self.decode_us.swap(0, Relaxed);
        let presented = self.presented.swap(0, Relaxed);
        let shown = self.shown_us.swap(0, Relaxed);
        let bits = self.bytes.swap(0, Relaxed) as f32 * 8.0;
        Rates {
            received: rate(self.received.swap(0, Relaxed)),
            decoded: rate(decoded),
            presented: rate(presented),
            shown_ms: if presented == 0 { 0.0 } else { shown as f32 / presented as f32 / 1000.0 },
            shown_worst_ms: self.shown_worst_us.swap(0, Relaxed) as f32 / 1000.0,
            decode_ms: if decoded == 0 { 0.0 } else { us as f32 / decoded as f32 / 1000.0 },
            kbps: (bits / secs / 1000.0) as u32,
        }
    }

    /// Fills in the measured fields.
    pub fn fill(&self, now: Instant, s: &mut Stats) {
        let mut w = super::lock(&self.window);
        let age = now.saturating_duration_since(w.0);
        if age >= WINDOW {
            *w = (now, self.take(age.as_secs_f32()));
        }
        s.received_fps = w.1.received;
        s.decoded_fps = w.1.decoded;
        s.presented_fps = w.1.presented;
        s.decode_ms = w.1.decode_ms;
        s.shown_ms = w.1.shown_ms;
        s.shown_worst_ms = w.1.shown_worst_ms;
        s.kbps = w.1.kbps;
        s.dropped = self.dropped.load(Relaxed);
        s.interruptions = self.interruptions.load(Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_cover_the_elapsed_window() {
        let m = Meter::default();
        let t0 = Instant::now();
        for i in 0..120 {
            m.received(10_000);
            let at = Instant::now() - Duration::from_millis(if i % 2 == 0 { 2 } else { 4 });
            m.decoded(Received { at, stamp_us: 0 });
        }
        for _ in 0..60 {
            m.presented();
        }
        m.dropped(3);
        let mut s = Stats::default();
        m.fill(t0 + Duration::from_millis(100), &mut s);
        assert_eq!(s.decoded_fps, 0.0, "no full window yet");
        m.fill(t0 + Duration::from_secs(2), &mut s);
        assert!((s.decoded_fps - 60.0).abs() < 0.5 && (s.presented_fps - 30.0).abs() < 0.5, "{s:?}");
        assert!((s.decode_ms - 3.0).abs() < 0.1);
        assert!((4_700..=4_900).contains(&s.kbps), "{}", s.kbps);
        assert_eq!(s.dropped, 3);
        // A second reader in the same window sees the same numbers.
        let mut again = Stats::default();
        m.fill(t0 + Duration::from_millis(2_100), &mut again);
        assert_eq!(again.decoded_fps, s.decoded_fps);
        m.restart();
        m.fill(Instant::now(), &mut s);
        assert_eq!((s.decoded_fps, s.dropped, s.kbps), (0.0, 0, 0));
    }
}
