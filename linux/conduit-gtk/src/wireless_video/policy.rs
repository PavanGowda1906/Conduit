//! Pure stream lifecycle and link-quality rules (no GTK, no GStreamer, no clock reads).
//!
//! Ports `StreamStartGate` / `UnwantedStreamPolicy` (`macos/Conduit/Helpers/LifecycleGates.swift`).
//! What a decoder is fed is decided in `crate::video::bitstream`.

use super::adb_input::Cmd;
use std::time::{Duration, Instant};

/// Generation token for stream starts (F-24). Every `begin()` invalidates replies to earlier
/// starts, and `end()` invalidates the outstanding one, so a late failure from an older start can
/// never reset a newer stream.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StartGate {
    generation: u64,
    pending: Option<u64>,
}

impl StartGate {
    pub fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.pending = Some(self.generation);
        self.generation
    }

    /// Stop / local end: the awaited reply (if any) no longer belongs to a wanted stream.
    pub fn end(&mut self) {
        self.pending = None;
    }

    /// A start reply arrived. True when it is the awaited one (consumed); false when stale.
    pub fn settle(&mut self, token: u64) -> bool {
        if self.pending == Some(token) {
            self.pending = None;
            true
        } else {
            false
        }
    }

    pub fn is_current(&self, token: u64) -> bool {
        self.pending == Some(token)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnwantedAction {
    Ignore,
    Stop,
}

/// What to do with a phone stream the desktop did not (or no longer) want (F-24). A stop is per
/// kind on the wire, so a stale stream of the kind that is wanted now is left alone (the new start
/// replaces it), and a stream the phone already reports stopped never gets another stop.
pub fn unwanted_action<K: PartialEq>(kind: K, phase_is_stopped: bool, idle: bool, current: Option<K>) -> UnwantedAction {
    if phase_is_stopped {
        return UnwantedAction::Ignore;
    }
    if idle {
        return UnwantedAction::Stop;
    }
    if current.as_ref() == Some(&kind) {
        UnwantedAction::Ignore
    } else {
        UnwantedAction::Stop
    }
}

/// Keyframe requests go out at most once per `interval` (500 ms in the viewer).
#[derive(Debug, Clone)]
pub struct KeyframeThrottle {
    interval: Duration,
    last: Option<Instant>,
}

impl KeyframeThrottle {
    pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(500);

    pub fn new(interval: Duration) -> Self {
        Self { interval, last: None }
    }

    /// True (and remembers `now`) when a request may be sent.
    pub fn allow(&mut self, now: Instant) -> bool {
        match self.last {
            Some(t) if now.saturating_duration_since(t) < self.interval => false,
            _ => {
                self.last = Some(now);
                true
            }
        }
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

impl Default for KeyframeThrottle {
    fn default() -> Self {
        Self::new(Self::DEFAULT_INTERVAL)
    }
}

/// How late pictures arrive, from their capture times. The phone's clock is unrelated to ours, so
/// only the change counts: the fastest arrival of the last half minute is "on time".
#[derive(Debug, Default, Clone)]
pub struct LinkMonitor {
    origin: Option<Instant>,
    /// Smallest arrival - capture (us) of this and the previous [`LinkMonitor::BUCKET`].
    best: [Option<i64>; 2],
    bucket_since: Option<Instant>,
    last: Option<i64>,
    late_us: i64,
    frames: u32,
}

impl LinkMonitor {
    const BUCKET: Duration = Duration::from_secs(15);
    /// A jump this large is a new capture clock (the phone swapped its encoder), not lateness.
    const NEW_CLOCK_US: i64 = 3_000_000;

    pub fn on_frame(&mut self, now: Instant, pts_us: u64) {
        let origin = *self.origin.get_or_insert(now);
        let us = |d: Duration| i64::try_from(d.as_micros()).unwrap_or(i64::MAX);
        let offset = us(now.saturating_duration_since(origin)).saturating_sub(i64::try_from(pts_us).unwrap_or(i64::MAX));
        if self.last.is_some_and(|l| offset.saturating_sub(l).saturating_abs() > Self::NEW_CLOCK_US) {
            *self = Self { origin: Some(origin), ..Self::default() };
        }
        self.last = Some(offset);
        if self.bucket_since.is_none_or(|t| now.saturating_duration_since(t) >= Self::BUCKET) {
            self.bucket_since = Some(now);
            self.best = [None, self.best[0]];
        }
        self.best[0] = Some(self.best[0].map_or(offset, |b| b.min(offset)));
        let best = self.best.iter().flatten().copied().min().unwrap_or(offset);
        self.late_us = self.late_us.saturating_add(offset.saturating_sub(best));
        self.frames += 1;
    }

    /// Mean lateness (ms) since the last call, or `None` when nothing arrived.
    pub fn take(&mut self) -> Option<u32> {
        let (sum, n) = (std::mem::take(&mut self.late_us), std::mem::take(&mut self.frames));
        (n > 0).then(|| u32::try_from(sum / i64::from(n) / 1000).unwrap_or(0))
    }
}

fn step_down(bps: u32) -> u32 {
    bps - bps / 100 * 35
}

/// Lowers the bit rate while the link cannot keep up and raises it again once it can. Called once
/// a second; the answer is the new rate. Every failed attempt to go up doubles the wait for the
/// next one, so a link at its limit settles instead of swinging.
#[derive(Debug, Clone)]
pub struct RateControl {
    chosen: u32,
    current: u32,
    floor: u32,
    bad: u32,
    good_since: Option<Instant>,
    last_change: Option<Instant>,
    last_up: Option<Instant>,
    up_wait: Duration,
    interruptions: [u32; 5],
}

impl RateControl {
    const LATE_MS: u32 = 80;
    const FINE_MS: u32 = 40;
    const FLOOR_BPS: u32 = 1_500_000;
    const SETTLE: Duration = Duration::from_secs(4);
    const UP_WAIT: Duration = Duration::from_secs(15);
    const MAX_UP_WAIT: Duration = Duration::from_secs(120);

    /// For a stream whose rate can change while it runs. `chosen` is what the user picked: never
    /// exceeded.
    pub fn new(chosen: u32) -> Self {
        Self::with(chosen, chosen, Self::FLOOR_BPS.min(chosen))
    }

    /// For a stream whose rate is fixed when it starts (`applied`): the answers are only what the
    /// next start should use, so they stay within one step of what was really tried.
    pub fn advice(chosen: u32, applied: u32) -> Self {
        let applied = applied.min(chosen);
        Self::with(chosen, applied, step_down(applied).max(Self::FLOOR_BPS).min(applied))
    }

    fn with(chosen: u32, current: u32, floor: u32) -> Self {
        Self {
            chosen,
            current,
            floor,
            bad: 0,
            good_since: None,
            last_change: None,
            last_up: None,
            up_wait: Self::UP_WAIT,
            interruptions: [0; 5],
        }
    }

    pub fn current(&self) -> u32 {
        self.current
    }

    pub fn is_reduced(&self) -> bool {
        self.current < self.chosen
    }

    /// `late_ms`: mean lateness of the last second (`None`: nothing arrived, which says nothing: a
    /// paused phone sends nothing either). `interruptions`: how often the picture stopped since the
    /// last call; one wait for a keyframe is one, not one per request.
    pub fn tick(&mut self, now: Instant, late_ms: Option<u32>, interruptions: u32) -> Option<u32> {
        self.interruptions.rotate_right(1);
        self.interruptions[0] = interruptions;
        let repeated = self.interruptions.iter().fold(0u32, |sum, n| sum.saturating_add(*n)) >= 2;
        let since = |t: Option<Instant>| t.map(|t| now.saturating_duration_since(t));
        let settled = since(self.last_change).is_none_or(|d| d >= Self::SETTLE);
        if late_ms.is_some_and(|l| l > Self::LATE_MS) || repeated {
            self.good_since = None;
            self.bad += 1;
            if self.bad < 2 || !settled || self.current <= self.floor {
                return None;
            }
            if since(self.last_up).is_some_and(|d| d < Self::UP_WAIT) {
                self.up_wait = (self.up_wait * 2).min(Self::MAX_UP_WAIT);
            }
            return self.change(now, step_down(self.current).max(self.floor));
        }
        self.bad = 0;
        if late_ms.is_none_or(|l| l > Self::FINE_MS) {
            return None;
        }
        let good_for = now.saturating_duration_since(*self.good_since.get_or_insert(now));
        if !self.is_reduced() || good_for < self.up_wait {
            return None;
        }
        self.good_since = None;
        self.last_up = Some(now);
        self.change(now, self.current.saturating_add(self.current / 4).min(self.chosen))
    }

    fn change(&mut self, now: Instant, to: u32) -> Option<u32> {
        self.bad = 0;
        self.last_change = Some(now);
        self.interruptions = [0; 5];
        self.current = to;
        Some(self.current)
    }
}

/// The finger the user holds on the phone's screen over adb. Whatever ends the view has to lift it,
/// or the app under it stays in a long press.
#[derive(Debug, Default, Clone)]
pub struct Finger(Option<(i32, i32)>);

impl Finger {
    pub fn down(&mut self, x: i32, y: i32) -> Cmd {
        self.0 = Some((x, y));
        Cmd::Down { x, y }
    }

    pub fn moved(&mut self, x: i32, y: i32) -> Option<Cmd> {
        let at = self.0.as_mut()?;
        *at = (x, y);
        Some(Cmd::Move { x, y })
    }

    pub fn up(&mut self, x: i32, y: i32) -> Option<Cmd> {
        self.0.take().map(|_| Cmd::Up { x, y })
    }

    /// Up where it is, when it is down.
    pub fn lift(&mut self) -> Option<Cmd> {
        self.0.take().map(|(x, y)| Cmd::Up { x, y })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_finger_is_lifted_exactly_once() {
        let mut f = Finger::default();
        assert!(f.lift().is_none() && f.moved(1, 1).is_none() && f.up(1, 1).is_none());
        assert_eq!(f.down(10, 20), Cmd::Down { x: 10, y: 20 });
        assert_eq!(f.moved(30, 40), Some(Cmd::Move { x: 30, y: 40 }));
        // The view ends in the middle of a drag.
        assert_eq!(f.lift(), Some(Cmd::Up { x: 30, y: 40 }));
        assert!(f.lift().is_none() && f.up(30, 40).is_none(), "the late release of the pointer is nothing new");
    }

    use super::*;

    #[test]
    fn start_gate_rejects_stale_replies() {
        let mut g = StartGate::default();
        let a = g.begin();
        let b = g.begin();
        assert!(!g.settle(a));
        assert!(g.is_current(b));
        assert!(g.settle(b));
        assert!(!g.settle(b), "consumed once");
        let c = g.begin();
        g.end();
        assert!(!g.settle(c));
    }

    #[test]
    fn unwanted_policy_matches_macos() {
        assert_eq!(unwanted_action(1, true, true, None), UnwantedAction::Ignore);
        assert_eq!(unwanted_action(1, false, true, None), UnwantedAction::Stop);
        assert_eq!(unwanted_action(1, false, false, Some(1)), UnwantedAction::Ignore);
        assert_eq!(unwanted_action(1, false, false, Some(2)), UnwantedAction::Stop);
        assert_eq!(unwanted_action(1, false, false, None), UnwantedAction::Stop);
    }

    #[test]
    fn keyframe_requests_are_throttled_to_500ms() {
        let mut t = KeyframeThrottle::default();
        let t0 = Instant::now();
        assert!(t.allow(t0));
        assert!(!t.allow(t0 + Duration::from_millis(499)));
        assert!(t.allow(t0 + Duration::from_millis(500)));
        assert!(!t.allow(t0 + Duration::from_millis(600)));
        t.reset();
        assert!(t.allow(t0 + Duration::from_millis(601)));
    }

    /// Feeds one second of 60 fps pictures that arrive `late` ms after their capture time.
    fn second(m: &mut LinkMonitor, t0: Instant, sec: u64, late: impl Fn(u64) -> u64) -> Option<u32> {
        for i in 0..60 {
            let pts = sec * 1_000_000 + i * 16_667;
            m.on_frame(t0 + Duration::from_micros(pts + late(i) * 1000), 77_000_000 + pts);
        }
        m.take()
    }

    #[test]
    fn lateness_is_relative_to_the_fastest_arrival() {
        let mut m = LinkMonitor::default();
        let t0 = Instant::now();
        assert_eq!(m.take(), None);
        assert_eq!(second(&mut m, t0, 0, |_| 30), Some(0), "a constant delay is not lateness");
        assert_eq!(second(&mut m, t0, 1, |_| 230), Some(200));
        assert_eq!(second(&mut m, t0, 2, |_| 30), Some(0));
        // The phone's encoder was replaced and counts from zero again.
        m.on_frame(t0 + Duration::from_secs(4), 0);
        assert_eq!(m.take(), Some(0));
        // A lasting change of route becomes the new normal.
        for s in 5..40 {
            second(&mut m, t0, s, |_| 60);
        }
        assert_eq!(second(&mut m, t0, 40, |_| 60), Some(0));
    }

    #[test]
    fn rate_goes_down_quickly_and_up_carefully() {
        let mut r = RateControl::new(10_000_000);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(r.tick(at(0), Some(5), 0), None);
        assert_eq!(r.tick(at(1), Some(300), 0), None, "one bad second is not a trend");
        assert_eq!(r.tick(at(2), Some(300), 0), Some(6_500_000));
        assert_eq!(r.tick(at(3), Some(300), 0), None, "let the change settle");
        assert_eq!(r.tick(at(4), Some(300), 0), None);
        assert_eq!(r.tick(at(6), Some(300), 0), Some(4_225_000));
        assert!(r.is_reduced());
        // Fine again: up after 15 s, one step at a time, never above the choice.
        let mut changes = Vec::new();
        for s in 7..120 {
            changes.extend(r.tick(at(s), Some(5), 0).map(|b| (s, b)));
        }
        assert_eq!(changes.first(), Some(&(22, 5_281_250)));
        assert_eq!(changes.last().map(|c| c.1), Some(10_000_000));
        assert!(!r.is_reduced());
    }

    #[test]
    fn a_failed_step_up_waits_longer() {
        let mut r = RateControl::new(8_000_000);
        let t0 = Instant::now();
        let mut now = 0;
        let mut ups = Vec::new();
        // A link that carries 6 Mbit/s and no more.
        for _ in 0..400 {
            now += 1;
            let late = if r.current() > 6_000_000 { 400 } else { 5 };
            let before = r.current();
            if r.tick(t0 + Duration::from_secs(now), Some(late), 0).is_some_and(|b| b > before) {
                ups.push(now);
            }
        }
        let gaps: Vec<u64> = ups.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.last() > gaps.first(), "{gaps:?}");
        assert!(gaps.iter().max().is_some_and(|g| *g >= 100), "{gaps:?}");
    }

    #[test]
    fn advice_stays_one_step_from_what_was_tried() {
        let mut r = RateControl::advice(20_000_000, 20_000_000);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let all: Vec<u32> = (0..60).filter_map(|s| r.tick(at(s), Some(500), 0)).collect();
        assert_eq!(all, vec![13_000_000]);
        // The next start really used that and the link is fine: more may be tried after that.
        let mut r = RateControl::advice(20_000_000, 13_000_000);
        let all: Vec<u32> = (0..20).filter_map(|s| r.tick(at(s), Some(5), 0)).collect();
        assert_eq!(all, vec![16_250_000]);
    }

    #[test]
    fn repeated_interruptions_count_and_silence_does_not() {
        let mut r = RateControl::new(8_000_000);
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        for s in 0..60 {
            assert_eq!(r.tick(at(s), None, 0), None);
        }
        assert_eq!(r.tick(at(60), Some(0), 1), None);
        assert_eq!(r.tick(at(61), Some(0), 1), None);
        assert_eq!(r.tick(at(62), Some(0), 0), Some(5_200_000));
        // Never below the floor, and never raised to it.
        let mut low = RateControl::new(1_000_000);
        for s in 0..30 {
            assert_eq!(low.tick(at(s), Some(900), 1), None);
        }
    }
}
