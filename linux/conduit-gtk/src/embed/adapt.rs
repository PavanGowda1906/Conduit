//! When a running stream should get a smaller picture because the link can't carry it, and when the bigger
//! one is worth another try. Shared by the phone's screen, PC Mode and the camera; pure, no clock reads.
//!
//! The measure is [`crate::wireless_video::policy::LinkMonitor`]: how much later than the best ones pictures
//! come. Every step restarts the stream, so down waits a few seconds and up waits for a long good spell and,
//! if it can, for a moment in which nothing moves. The owner decides what a step is, never goes above the
//! user's choice, and doesn't ask while it records.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Down,
    Up,
}

#[derive(Debug, Clone, Default)]
pub struct Adapt {
    /// Steps taken down and not up again.
    steps: u8,
    late: u32,
    changed: Option<Instant>,
    good_since: Option<Instant>,
    went_up: Option<Instant>,
    /// How often going up did not last.
    failed: u32,
}

impl Adapt {
    /// A person notices this much on top of the usual delay.
    pub const LATE_MS: u32 = 150;
    const FINE_MS: u32 = 40;
    /// Late seconds until a step down; a good second takes one back.
    const SECONDS: u32 = 3;
    /// A stream that just started gets this long to settle.
    const SETTLE: Duration = Duration::from_secs(6);
    const UP_WAIT: Duration = Duration::from_secs(60);
    const MAX_FAILED: u32 = 4;

    /// Once a second with how late pictures came (`None`: none came, a still screen sends nothing).
    /// `lighter`: there is something lighter to go to.
    pub fn tick(&mut self, now: Instant, late_ms: Option<u32>, lighter: bool) -> Option<Step> {
        let since = |t: Instant| now.saturating_duration_since(t);
        if since(*self.changed.get_or_insert(now)) < Self::SETTLE {
            return None;
        }
        if late_ms.is_some_and(|l| l > Self::LATE_MS) {
            self.late += 1;
            self.good_since = None;
            if self.late < Self::SECONDS || !lighter {
                return None;
            }
            if self.went_up.take().is_some_and(|t| since(t) < Self::UP_WAIT) {
                self.failed = (self.failed + 1).min(Self::MAX_FAILED);
            }
            self.steps = self.steps.saturating_add(1);
            return self.change(now, Step::Down);
        }
        self.late = self.late.min(Self::SECONDS).saturating_sub(1);
        if late_ms.is_some_and(|l| l > Self::FINE_MS) {
            self.good_since = None;
            return None;
        }
        let good_for = since(*self.good_since.get_or_insert(now));
        let wait = Self::UP_WAIT * 2u32.pow(self.failed);
        // The restart shows less while nothing moves.
        if self.steps == 0 || good_for < wait || (late_ms.is_some() && good_for < wait * 3) {
            return None;
        }
        self.steps -= 1;
        self.went_up = Some(now);
        self.change(now, Step::Up)
    }

    fn change(&mut self, now: Instant, step: Step) -> Option<Step> {
        self.late = 0;
        self.good_since = None;
        self.changed = Some(now);
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &mut Adapt, t0: Instant, secs: std::ops::Range<u64>, late: impl Fn(u64) -> Option<u32>) -> Vec<(u64, Step)> {
        secs.filter_map(|s| a.tick(t0 + Duration::from_secs(s), late(s), true).map(|x| (s, x))).collect()
    }

    #[test]
    fn down_after_lasting_delay_only() {
        let (mut a, t0) = (Adapt::default(), Instant::now());
        // Slow only while it starts, or now and then: nothing happens.
        assert!(run(&mut a, t0, 0..6, |_| Some(900)).is_empty());
        assert!(run(&mut a, t0, 6..60, |s| Some(if s % 3 == 0 { 400 } else { 20 })).is_empty());
        assert!(run(&mut a, t0, 60..70, |_| None).is_empty());
        // Late for good: one step after three seconds, the next one not before it settled.
        assert_eq!(run(&mut a, t0, 70..90, |_| Some(400)), [(72, Step::Down), (80, Step::Down), (88, Step::Down)]);
        // Nothing lighter left.
        assert!((100..130).all(|s| a.tick(t0 + Duration::from_secs(s), Some(400), false).is_none()));
    }

    #[test]
    fn up_slowly_and_slower_when_it_did_not_last() {
        let (mut a, t0) = (Adapt::default(), Instant::now());
        assert!(run(&mut a, t0, 0..400, |_| Some(5)).is_empty(), "never above the choice");
        assert_eq!(run(&mut a, t0, 400..404, |_| Some(300)), [(402, Step::Down)]);
        // Good, and the screen goes still at 500.
        let up = run(&mut a, t0, 404..510, |s| (s < 500).then_some(5));
        assert_eq!(up, [(500, Step::Up)]);
        assert_eq!(run(&mut a, t0, 510..514, |_| Some(300)), [(512, Step::Down)]);
        // It failed at once: twice the wait, even while nothing moves.
        assert_eq!(run(&mut a, t0, 514..700, |_| None), [(638, Step::Up)]);
        // A screen that never rests waits three times as long.
        let mut b = Adapt::default();
        assert_eq!(run(&mut b, t0, 0..9, |_| Some(300)), [(8, Step::Down)]);
        assert_eq!(run(&mut b, t0, 9..300, |_| Some(5)), [(194, Step::Up)]);
    }
}
