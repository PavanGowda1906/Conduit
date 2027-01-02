//! Speeds, time left and the graph's series from successive looks at the running transfers. Port of the Mac's
//! `Helpers/TransferRateMeter.swift`: no timers, no I/O.

use crate::features::policy;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// One transfer as the core lists it. Its name only, no content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub id: u64,
    pub name: String,
    /// From the phone to this computer.
    pub incoming: bool,
    pub total: u64,
    pub done: u64,
    /// The link is away; it goes on when the phone is back.
    pub waiting: bool,
}

impl Snapshot {
    /// 0 to 1; an empty file is complete. One that waits may not have told its size yet.
    pub fn fraction(&self) -> f64 {
        if self.total == 0 { f64::from(u8::from(!self.waiting)) } else { (self.done as f64 / self.total as f64).min(1.0) }
    }

    pub fn left(&self) -> u64 {
        self.total.saturating_sub(self.done)
    }
}

#[derive(Debug, Clone)]
pub struct RateMeter {
    /// Bytes per second of all together, oldest first, at most `capacity`.
    series: VecDeque<f64>,
    capacity: usize,
    /// Weight of the newest sample in each transfer's smoothed speed.
    alpha: f64,
    last_time: Option<f64>,
    last_done: HashMap<u64, u64>,
    smoothed: BTreeMap<u64, f64>,
}

impl Default for RateMeter {
    fn default() -> Self {
        RateMeter::new(120, 0.35)
    }
}

impl RateMeter {
    pub fn new(capacity: usize, alpha: f64) -> RateMeter {
        RateMeter {
            series: VecDeque::new(),
            capacity: capacity.max(2),
            alpha: alpha.clamp(0.05, 1.0),
            last_time: None,
            last_done: HashMap::new(),
            smoothed: BTreeMap::new(),
        }
    }

    /// Takes in one look at `time` (seconds, monotonic) and returns the speed of all together.
    pub fn record(&mut self, transfers: &[Snapshot], time: f64) -> f64 {
        let previous = self.last_time.replace(time);
        let Some(dt) = previous.map(|p| time - p).filter(|dt| *dt > 0.0) else {
            self.last_done.extend(transfers.iter().map(|t| (t.id, t.done)));
            return self.series.back().copied().unwrap_or(0.0);
        };
        let mut total = 0.0;
        for t in transfers {
            let before = self.last_done.insert(t.id, t.done).unwrap_or(0);
            let rate = t.done.saturating_sub(before) as f64 / dt;
            total += rate;
            self.smoothed.entry(t.id).and_modify(|s| *s += self.alpha * (rate - *s)).or_insert(rate);
        }
        let seen: HashSet<u64> = transfers.iter().map(|t| t.id).collect();
        self.last_done.retain(|id, _| seen.contains(id));
        self.smoothed.retain(|id, _| seen.contains(id));
        self.series.push_back(total);
        while self.series.len() > self.capacity {
            self.series.pop_front();
        }
        total
    }

    /// Smoothed bytes per second of one transfer, `None` before its second look.
    pub fn speed(&self, id: u64) -> Option<f64> {
        self.smoothed.get(&id).copied()
    }

    pub fn current_speed(&self) -> f64 {
        self.smoothed.values().sum()
    }

    /// Seconds left at its smoothed speed; `None` while that is unknown or zero.
    pub fn seconds_left(&self, t: &Snapshot) -> Option<f64> {
        self.speed(t.id).filter(|s| *s > 1.0).map(|s| t.left() as f64 / s)
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// The series as it is drawn: looks land between chunks, so single samples jitter.
    pub fn smooth_series(&self) -> Vec<f64> {
        let v: Vec<f64> = self.series.iter().copied().collect();
        (0..v.len())
            .map(|i| {
                let window = &v[i.saturating_sub(2)..=i];
                window.iter().sum::<f64>() / window.len() as f64
            })
            .collect()
    }

    pub fn reset(&mut self) {
        *self = RateMeter::new(self.capacity, self.alpha);
    }
}

pub fn highest(series: &[f64]) -> f64 {
    series.iter().copied().fold(0.0, f64::max)
}

pub fn rate_text(per_second: f64) -> String {
    format!("{}/s", policy::format_bytes(per_second.max(0.0).round() as u64))
}

/// "8 s left", "3 min left", "1 h 5 min left".
pub fn left_text(seconds: f64) -> String {
    let s = seconds.max(0.0).ceil() as u64;
    if s < 60 {
        return format!("{} s left", s.max(1));
    }
    match s.div_ceil(60) {
        m @ 0..=59 => format!("{m} min left"),
        m => format!("{} h {} min left", m / 60, m % 60),
    }
}

/// The Mac's `TransferRateMeterTests`.
#[cfg(test)]
mod tests {
    use super::*;

    fn snap(id: u64, done: u64, total: u64) -> Snapshot {
        Snapshot { id, name: format!("f{id}.bin"), incoming: true, total, done, waiting: false }
    }

    #[test]
    fn the_first_look_only_sets_the_baseline() {
        let mut m = RateMeter::default();
        assert_eq!(m.record(&[snap(1, 500, 1_000_000)], 10.0), 0.0);
        assert!(m.smooth_series().is_empty());
        assert_eq!(m.speed(1), None);
    }

    #[test]
    fn speeds_add_up_across_transfers() {
        let mut m = RateMeter::default();
        m.record(&[snap(1, 0, 9_999), snap(2, 0, 9_999)], 0.0);
        assert_eq!(m.record(&[snap(1, 1000, 9_999), snap(2, 500, 9_999)], 0.5), 3000.0);
        assert_eq!(m.series, [3000.0]);
        assert_eq!((m.speed(1), m.current_speed()), (Some(2000.0), 3000.0));
    }

    #[test]
    fn a_new_transfer_counts_from_zero_and_a_finished_one_is_dropped() {
        let mut m = RateMeter::default();
        m.record(&[snap(1, 0, 9_999)], 0.0);
        m.record(&[snap(1, 100, 9_999), snap(2, 300, 9_999)], 1.0);
        assert_eq!(m.series.back(), Some(&400.0));
        m.record(&[snap(2, 300, 9_999)], 2.0);
        assert_eq!(m.series.back(), Some(&0.0));
        assert_eq!(m.speed(1), None);
    }

    #[test]
    fn the_series_is_bounded_and_time_must_advance() {
        let mut m = RateMeter::new(3, 0.35);
        for i in 0..=6 {
            m.record(&[snap(1, i * 10, 9_999)], i as f64);
        }
        assert_eq!(m.series.len(), 3);
        assert_eq!(m.record(&[snap(1, 999, 9_999)], 6.0), 10.0, "the same time is ignored");
        assert_eq!(highest(&m.smooth_series()), 10.0);
    }

    #[test]
    fn time_left_uses_the_smoothed_speed() {
        let mut m = RateMeter::new(120, 1.0);
        m.record(&[snap(1, 0, 10_000)], 0.0);
        m.record(&[snap(1, 2_000, 10_000)], 1.0);
        assert_eq!(m.seconds_left(&snap(1, 2_000, 10_000)), Some(4.0));
        assert_eq!(m.seconds_left(&snap(9, 0, 10_000)), None);
    }

    #[test]
    fn words() {
        for (s, t) in [(0.2, "1 s left"), (59.0, "59 s left"), (61.0, "2 min left"), (3_900.0, "1 h 5 min left")] {
            assert_eq!(left_text(s), t);
        }
        assert_eq!(rate_text(2_000_000.4), "2.0 MB/s");
        assert_eq!(snap(1, 0, 0).fraction(), 1.0);
    }

    #[test]
    fn the_drawn_series_is_an_average_of_three() {
        let mut m = RateMeter::default();
        for (i, done) in [0, 30, 30, 90].into_iter().enumerate() {
            m.record(&[snap(1, done, 9_999)], i as f64);
        }
        assert_eq!(m.smooth_series(), [30.0, 15.0, 30.0]);
    }
}
