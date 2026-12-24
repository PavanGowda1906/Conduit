//! When PC Mode reads the phone's window list, and when it repairs Conduit's desktop. Pure state
//! machines: the caller passes the time and does the I/O.

use std::time::{Duration, Instant};

use crate::tasks::{pc_mode_tasks, PhoneTask};

/// What the last read of the window list brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollResult {
    Changed,
    Same,
    Failed,
}

/// The delay between two reads of the window list. Each read makes the phone dump its activity
/// state, so it is quick only for a moment after something happened, and slow while nothing does.
#[derive(Clone, Copy, Debug)]
pub struct PollCadence {
    base: Duration,
    quick_left: u32,
    same: u32,
    failures: u32,
}

impl PollCadence {
    /// Quick reads after an action, for windows that open or close with an animation.
    const QUICK_READS: u32 = 4;
    /// Unchanged reads in a row until the pace is halved.
    const QUIET_AFTER: u32 = 20;
    const MAX_BACKOFF: Duration = Duration::from_secs(10);

    /// `over_wifi`: the encrypted bridge, where a round trip costs more.
    pub fn new(over_wifi: bool) -> PollCadence {
        PollCadence {
            base: Duration::from_millis(if over_wifi { 1500 } else { 1000 }),
            quick_left: 0,
            same: 0,
            failures: 0,
        }
    }

    /// An action reached the phone or the user did something: the next reads come quickly. The
    /// caller also ends the wait it is in.
    pub fn kick(&mut self) {
        self.quick_left = Self::QUICK_READS;
        self.same = 0;
    }

    /// The wait before the next read. Failures back off (R-40), doubling up to 10 s.
    pub fn next(&mut self, last: PollResult) -> Duration {
        if last == PollResult::Failed {
            self.failures += 1;
            let factor = 1u32 << (self.failures - 1).min(4);
            return (self.base * factor).min(Self::MAX_BACKOFF);
        }
        self.failures = 0;
        self.same = match last {
            PollResult::Changed => 0,
            _ => self.same.saturating_add(1),
        };
        if self.quick_left > 0 {
            // 125, 250, 375, 500 ms: together 1.25 s, past the open and close animations.
            let step = Self::QUICK_READS - self.quick_left + 1;
            self.quick_left -= 1;
            return self.base * step / 8;
        }
        if self.same >= Self::QUIET_AFTER {
            return self.base * 2;
        }
        self.base
    }

    /// Reads that failed in a row.
    pub fn failures(&self) -> u32 {
        self.failures
    }
}

/// Decides when Conduit's desktop, the home of the PC Mode display, has to be started again.
///
/// The repair brings the desktop to the front and raises every visible window above it, which the
/// user sees as a flash and which moves the keyboard focus. So it needs two reads in a row that
/// show the desktop missing, never runs while the user or an action is busy, waits longer each
/// time, and stops after [`DesktopWatch::MAX_REPAIRS`] when the phone keeps undoing it.
#[derive(Clone, Copy, Debug, Default)]
pub struct DesktopWatch {
    missing: u32,
    repairs: u32,
    last_repair: Option<Instant>,
    healthy_since: Option<Instant>,
}

impl DesktopWatch {
    pub const MAX_REPAIRS: u32 = 3;
    /// Healthy this long after a repair: the phone kept it, and the count starts over.
    const FORGIVEN_AFTER: Duration = Duration::from_secs(60);

    /// Takes one complete read. `true`: repair now. `busy`: an action is queued or running, a
    /// window just opened, or a pointer button is held on the display.
    pub fn observe(&mut self, all: &[PhoneTask], display: u32, busy: bool, now: Instant) -> bool {
        if pc_mode_tasks::desktop_healthy(all, display) {
            self.missing = 0;
            let since = *self.healthy_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Self::FORGIVEN_AFTER {
                self.repairs = 0;
            }
            return false;
        }
        self.healthy_since = None;
        if busy {
            self.missing = 0;
            return false;
        }
        self.missing += 1;
        if self.missing < 2 || self.repairs >= Self::MAX_REPAIRS {
            return false;
        }
        let wait = Duration::from_secs([0, 10, 30][self.repairs.min(2) as usize]);
        if self
            .last_repair
            .is_some_and(|at| now.saturating_duration_since(at) < wait)
        {
            return false;
        }
        self.missing = 0;
        self.repairs += 1;
        self.last_repair = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::{PixelRect, TaskActivityType};

    fn desktop(kind: TaskActivityType) -> PhoneTask {
        PhoneTask {
            task_id: 9,
            root_task_id: 9,
            display_id: 5,
            component: pc_mode_tasks::DESKTOP_COMPONENT.into(),
            bounds: PixelRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 968,
            },
            is_visible: true,
            z_order: 0,
            windowing_mode: None,
            root_activity_type: Some(kind),
        }
    }

    #[test]
    fn reads_are_quick_after_an_action_and_slow_when_nothing_happens() {
        let ms = Duration::from_millis;
        let mut c = PollCadence::new(false);
        assert_eq!(c.next(PollResult::Changed), ms(1000));
        c.kick();
        let quick: Vec<_> = (0..5).map(|_| c.next(PollResult::Same)).collect();
        assert_eq!(quick, [ms(125), ms(250), ms(375), ms(500), ms(1000)]);
        // Kicked again while quick: no pile-up, the same short series.
        c.kick();
        c.kick();
        c.next(PollResult::Same);
        c.kick();
        assert_eq!(
            (0..5)
                .filter(|_| c.next(PollResult::Same) < ms(1000))
                .count(),
            4
        );
        for _ in 0..20 {
            c.next(PollResult::Same);
        }
        assert_eq!(c.next(PollResult::Same), ms(2000));
        assert_eq!(c.next(PollResult::Changed), ms(1000));
    }

    #[test]
    fn failed_reads_back_off() {
        let s = Duration::from_secs;
        let mut c = PollCadence::new(false);
        let waits: Vec<_> = (0..6).map(|_| c.next(PollResult::Failed)).collect();
        assert_eq!(waits, [s(1), s(2), s(4), s(8), s(10), s(10)]);
        assert_eq!(c.failures(), 6);
        assert_eq!(c.next(PollResult::Same), s(1));
        assert_eq!(c.failures(), 0);
        assert_eq!(
            PollCadence::new(true).next(PollResult::Same),
            Duration::from_millis(1500)
        );
    }

    #[test]
    fn a_missing_desktop_is_repaired_a_few_times_only() {
        let t0 = Instant::now();
        let mut w = DesktopWatch::default();
        assert!(!w.observe(&[], 5, false, t0), "one read proves nothing");
        assert!(w.observe(&[], 5, false, t0 + Duration::from_secs(1)));
        // The phone undoes every repair: the windows must not flash forever.
        let mut repairs = Vec::new();
        for s in 2..600 {
            if w.observe(&[], 5, false, t0 + Duration::from_secs(s)) {
                repairs.push(s);
            }
        }
        assert_eq!(repairs, [11, 41]);
    }

    #[test]
    fn nothing_is_repaired_while_the_user_or_an_action_is_busy() {
        let t0 = Instant::now();
        let mut w = DesktopWatch::default();
        for s in 0..10 {
            assert!(!w.observe(&[], 5, true, t0 + Duration::from_secs(s)));
        }
        assert!(!w.observe(&[], 5, false, t0 + Duration::from_secs(10)));
        assert!(w.observe(&[], 5, false, t0 + Duration::from_secs(11)));
    }

    #[test]
    fn a_repair_that_lasts_is_forgiven() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let home = [desktop(TaskActivityType::Home)];
        let stray = [desktop(TaskActivityType::Standard)];
        let mut w = DesktopWatch::default();
        for round in 0..6 {
            let start = round * 200;
            assert!(!w.observe(&stray, 5, false, at(start)));
            assert!(w.observe(&stray, 5, false, at(start + 1)), "round {round}");
            assert!(!w.observe(&home, 5, false, at(start + 2)));
            assert!(!w.observe(&home, 5, false, at(start + 90)));
        }
    }
}
