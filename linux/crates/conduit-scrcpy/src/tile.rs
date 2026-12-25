//! Pure PC Mode tiling (port of Helpers/TileEngine.swift): layout frames in Android display pixels
//! and the bookkeeping that tells an applied resize from an ignored one or a user drag. No I/O;
//! the caller sends the frames as one batched [`crate::shell::resize`] call.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use crate::shell::MAX_RESIZE_BATCH;
use crate::tasks::{PhoneTask, PixelRect};

/// The taskbar's tiling layouts, in switcher order. `None` (no layout) is Floating.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TileLayout {
    Split50,
    Split60,
    MasterStack,
    Grid2x2,
    Monocle,
}

impl TileLayout {
    pub const ALL: [TileLayout; 5] = [
        TileLayout::Split50,
        TileLayout::Split60,
        TileLayout::MasterStack,
        TileLayout::Grid2x2,
        TileLayout::Monocle,
    ];

    pub fn short_label(self) -> &'static str {
        match self {
            TileLayout::Split50 => "50/50",
            TileLayout::Split60 => "60/40",
            TileLayout::MasterStack => "Master+Stack",
            TileLayout::Grid2x2 => "2×2",
            TileLayout::Monocle => "Monocle",
        }
    }

    /// Stable key for settings files (the Swift raw values).
    pub fn key(self) -> &'static str {
        match self {
            TileLayout::Split50 => "split50",
            TileLayout::Split60 => "split60",
            TileLayout::MasterStack => "masterStack",
            TileLayout::Grid2x2 => "grid2x2",
            TileLayout::Monocle => "monocle",
        }
    }

    pub fn from_key(key: &str) -> Option<TileLayout> {
        TileLayout::ALL.into_iter().find(|l| l.key() == key)
    }

    /// Most windows the layout places. Windows past it are left where they are.
    pub fn capacity(self) -> usize {
        match self {
            TileLayout::Split50 | TileLayout::Split60 => 2,
            TileLayout::MasterStack => 1 + MAX_STACK,
            TileLayout::Grid2x2 => 4,
            TileLayout::Monocle => MAX_RESIZE_BATCH,
        }
    }
}

/// Half-screen snaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileSnap {
    Left,
    Right,
}

/// Windows stacked on the right of Master+Stack.
pub const MAX_STACK: usize = 15;

/// 6 dp between tiles: `round(6 * dpi / 160)` px.
pub fn gap(dpi: i32) -> i32 {
    (6.0 * f64::from(dpi.max(0)) / 160.0).round() as i32
}

/// Frames for the first `count` windows in focus order (master first). Tiles cover `area`
/// exactly, `gap` px apart. Fewer frames than `count` when the layout holds fewer windows; none
/// for an area too small to split.
pub fn frames(layout: TileLayout, count: usize, area: PixelRect, gap: i32) -> Vec<PixelRect> {
    let n = count.min(layout.capacity()).min(MAX_RESIZE_BATCH);
    if n == 0 {
        return Vec::new();
    }
    let g = gap.max(0);
    if layout == TileLayout::Monocle {
        return vec![area; n];
    }
    if n == 1 {
        return vec![area];
    }
    match layout {
        TileLayout::Split50 => columns(area, &[1, 1], g),
        TileLayout::Split60 => columns(area, &[3, 2], g),
        TileLayout::MasterStack => {
            let halves = columns(area, &[1, 1], g);
            if halves.len() != 2 {
                return Vec::new();
            }
            let stack = rows(halves[1], n - 1, g);
            if stack.len() != n - 1 {
                return Vec::new();
            }
            std::iter::once(halves[0]).chain(stack).collect()
        }
        TileLayout::Grid2x2 => {
            let halves = columns(area, &[1, 1], g);
            if halves.len() != 2 {
                return Vec::new();
            }
            if n == 2 {
                return halves;
            }
            let right = rows(halves[1], 2, g);
            if right.len() != 2 {
                return Vec::new();
            }
            if n == 3 {
                return vec![halves[0], right[0], right[1]];
            }
            let left = rows(halves[0], 2, g);
            if left.len() != 2 {
                return Vec::new();
            }
            vec![left[0], right[0], left[1], right[1]]
        }
        TileLayout::Monocle => vec![area; n],
    }
}

/// Left or right half of `area`, the same frames as 50/50.
pub fn snap(side: TileSnap, area: PixelRect, gap: i32) -> Option<PixelRect> {
    let halves = columns(area, &[1, 1], gap.max(0));
    if halves.len() != 2 {
        return None;
    }
    Some(match side {
        TileSnap::Left => halves[0],
        TileSnap::Right => halves[1],
    })
}

/// A window filling `area` (every edge within the drag threshold) counts as maximized.
pub fn is_maximized(bounds: &PixelRect, area: &PixelRect) -> bool {
    TileTracker::is_within(bounds, area, TileTracker::DRAG_THRESHOLD)
}

/// Where Restore Size puts a maximized window with no earlier frame: half the width and 72% of
/// the height, centred.
pub fn restored_frame(area: &PixelRect) -> Option<PixelRect> {
    let w = (area.width() / 2).max(area.width().min(480));
    let h = (area.height() * 72 / 100).max(area.height().min(480));
    let left = area.left + (area.width() - w) / 2;
    let top = area.top + (area.height() - h) / 2;
    PixelRect::new(left, top, left + w, top + h)
}

fn columns(area: PixelRect, weights: &[i32], gap: i32) -> Vec<PixelRect> {
    segments(area.left, area.right, weights, gap)
        .into_iter()
        .filter_map(|(lo, hi)| PixelRect::new(lo, area.top, hi, area.bottom))
        .collect()
}

fn rows(area: PixelRect, count: usize, gap: i32) -> Vec<PixelRect> {
    segments(area.top, area.bottom, &vec![1; count], gap)
        .into_iter()
        .filter_map(|(lo, hi)| PixelRect::new(area.left, lo, area.right, hi))
        .collect()
}

/// Splits `[lo, hi)` into `weights.len()` non-empty parts `gap` apart; the last ends at `hi`.
/// The gap is dropped when the span is too short to keep every part at least 1 px.
fn segments(lo: i32, hi: i32, weights: &[i32], gap: i32) -> Vec<(i32, i32)> {
    let k = weights.len() as i64;
    let total: i64 = weights.iter().map(|w| i64::from(*w)).sum();
    if k == 0 || total <= 0 || weights.iter().any(|w| *w <= 0) {
        return Vec::new();
    }
    let span = i64::from(hi) - i64::from(lo);
    let mut g = i64::from(gap);
    if span - g * (k - 1) < total {
        g = 0;
    }
    let avail = span - g * (k - 1);
    if avail < total {
        return Vec::new();
    }
    let lo = i64::from(lo);
    let mut out = Vec::with_capacity(weights.len());
    let mut cumulative = 0i64;
    for (i, w) in weights.iter().enumerate() {
        let i = i as i64;
        let start = lo + avail * cumulative / total + g * i;
        cumulative += i64::from(*w);
        let end = lo + avail * cumulative / total + g * i;
        out.push((start as i32, end as i32));
    }
    out
}

/// What [`TileTracker::evaluate`] found in a poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileTrackerAction {
    /// The task kept its old bounds: mark it resizeable and resend once.
    MakeResizeableAndRetry(u32),
    /// The retry was ignored too: leave the window floating.
    GiveUp(u32),
    /// The window took the target's size but not its position: send the same frame once more.
    Resend(u32),
    /// A settled window moved or resized by more than the threshold: the user dragged it.
    UserMovedWindow(u32),
}

/// Per-task resize state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileState {
    /// Sent; waiting for a poll that started after `sent_at`.
    Awaiting {
        target: PixelRect,
        before: PixelRect,
        sent_at: Instant,
    },
    /// A retry was requested; waits for the resend to be recorded.
    RetryPending { target: PixelRect },
    /// In place (or app-adjusted). Moving it more than the threshold from `baseline` is a drag.
    Settled { baseline: PixelRect },
}

/// Resize bookkeeping per task. A batch is recorded once its shell call has completed; only polls
/// that started after that are evaluated, so a poll already in flight never reads as "ignored".
#[derive(Clone, Debug, Default)]
pub struct TileTracker {
    entries: BTreeMap<u32, TileState>,
    retried: HashSet<u32>,
    repositioned: HashSet<u32>,
    given_up: HashSet<u32>,
    /// Where a window of the right size was seen at the wrong position. Still there in the next
    /// poll: the phone put it there. Elsewhere: the user is dragging it.
    drifted: HashMap<u32, PixelRect>,
    /// The frame last asked for, per tracked task. An app that enforced its own size is not asked
    /// again for a frame it already refused.
    requested: HashMap<u32, PixelRect>,
}

impl TileTracker {
    /// px per edge.
    pub const DRAG_THRESHOLD: i32 = 8;

    pub fn new() -> TileTracker {
        TileTracker::default()
    }

    pub fn state(&self, task_id: u32) -> Option<TileState> {
        self.entries.get(&task_id).copied()
    }

    /// Tasks whose resize was ignored twice; tiling leaves them floating.
    pub fn given_up(&self) -> &HashSet<u32> {
        &self.given_up
    }

    /// `window` with the bounds the tiler last sent for it, so a raise between a resize and the
    /// next poll does not put the old bounds back.
    pub fn raising(&self, window: &PhoneTask) -> PhoneTask {
        match self.target(window.task_id) {
            Some(t) => window.with_bounds(t),
            None => window.clone(),
        }
    }

    /// Where the last batch put `task_id`, while it is tracked.
    pub fn target(&self, task_id: u32) -> Option<PixelRect> {
        match self.entries.get(&task_id)? {
            TileState::Awaiting { target, .. } | TileState::RetryPending { target } => {
                Some(*target)
            }
            TileState::Settled { baseline } => Some(*baseline),
        }
    }

    /// `target` was asked for already and the window is where that request put it.
    pub fn is_placed(&self, task_id: u32, target: &PixelRect) -> bool {
        matches!(
            self.entries.get(&task_id),
            Some(TileState::Settled { .. } | TileState::Awaiting { .. })
        ) && self.requested.get(&task_id) == Some(target)
    }

    /// The window already is at `target` (the bounds it was launched with, or an earlier layout):
    /// it is watched for drags without sending anything.
    pub fn settle(&mut self, task_id: u32, target: PixelRect, bounds: PixelRect) {
        self.drifted.remove(&task_id);
        self.requested.insert(task_id, target);
        self.entries
            .insert(task_id, TileState::Settled { baseline: bounds });
    }

    /// The phone refused to resize the task: mark it resizeable and resend, once per task.
    /// `false` when that was tried before; the window is then left floating.
    pub fn refused(&mut self, task_id: u32, target: PixelRect) -> bool {
        if self.retried.insert(task_id) {
            self.entries
                .insert(task_id, TileState::RetryPending { target });
            return true;
        }
        self.give_up(task_id);
        false
    }

    /// `sent_at` is when the batch's shell call completed; `before` the bounds in the poll the batch
    /// was built from. `is_resend` marks the one resend after [`TileTrackerAction::Resend`].
    pub fn record_sent(
        &mut self,
        task_id: u32,
        target: PixelRect,
        before: PixelRect,
        sent_at: Instant,
        is_resend: bool,
    ) {
        self.drifted.remove(&task_id);
        self.requested.insert(task_id, target);
        self.entries.insert(
            task_id,
            TileState::Awaiting {
                target,
                before,
                sent_at,
            },
        );
        if !is_resend {
            self.repositioned.remove(&task_id);
        }
    }

    /// Stops tracking `task_id`. Retry history is kept.
    pub fn forget(&mut self, task_id: u32) {
        self.entries.remove(&task_id);
        self.requested.remove(&task_id);
        self.drifted.remove(&task_id);
    }

    /// Stops tracking every task (Floating). Retry history is kept for the session.
    pub fn forget_all(&mut self) {
        self.entries.clear();
        self.requested.clear();
        self.drifted.clear();
    }

    /// The `task resizeable` retry could not be sent: leave the window floating.
    pub fn give_up(&mut self, task_id: u32) {
        self.entries.remove(&task_id);
        self.retried.insert(task_id);
        self.given_up.insert(task_id);
    }

    pub fn evaluate(
        &mut self,
        polled: &[PhoneTask],
        poll_started_at: Instant,
    ) -> Vec<TileTrackerAction> {
        let mut by_id: HashMap<u32, &PhoneTask> = HashMap::new();
        for t in polled {
            by_id.entry(t.task_id).or_insert(t);
        }
        let mut actions = Vec::new();
        let ids: Vec<u32> = self.entries.keys().copied().collect();
        for id in ids {
            let Some(state) = self.entries.get(&id).copied() else {
                continue;
            };
            let Some(task) = by_id.get(&id) else {
                // The window closed.
                self.forget(id);
                continue;
            };
            let th = Self::DRAG_THRESHOLD;
            match state {
                TileState::Awaiting {
                    target,
                    before,
                    sent_at,
                } => {
                    if poll_started_at < sent_at {
                        continue;
                    }
                    if Self::is_within(&task.bounds, &target, th) {
                        self.entries.insert(
                            id,
                            TileState::Settled {
                                baseline: task.bounds,
                            },
                        );
                    } else if Self::is_within(&task.bounds, &before, th) {
                        if self.retried.contains(&id) {
                            self.entries.remove(&id);
                            self.given_up.insert(id);
                            actions.push(TileTrackerAction::GiveUp(id));
                        } else {
                            self.retried.insert(id);
                            self.entries.insert(id, TileState::RetryPending { target });
                            actions.push(TileTrackerAction::MakeResizeableAndRetry(id));
                        }
                    } else if Self::has_same_size(&task.bounds, &target, th)
                        && !self.repositioned.contains(&id)
                    {
                        match self.drifted.insert(id, task.bounds) {
                            // Seen here once: a drag looks the same until the next poll.
                            None => {}
                            Some(seen) if Self::is_within(&task.bounds, &seen, th) => {
                                self.drifted.remove(&id);
                                self.repositioned.insert(id);
                                self.entries.insert(id, TileState::RetryPending { target });
                                actions.push(TileTrackerAction::Resend(id));
                            }
                            Some(_) => {
                                self.forget(id);
                                actions.push(TileTrackerAction::UserMovedWindow(id));
                            }
                        }
                    } else {
                        // The app enforced its own size (a minimum width): not a drag.
                        self.entries.insert(
                            id,
                            TileState::Settled {
                                baseline: task.bounds,
                            },
                        );
                    }
                }
                TileState::RetryPending { .. } => {}
                TileState::Settled { baseline } => {
                    if !Self::is_within(&task.bounds, &baseline, th) {
                        self.forget(id);
                        actions.push(TileTrackerAction::UserMovedWindow(id));
                    }
                }
            }
        }
        actions
    }

    /// Every edge within `threshold` px.
    pub fn is_within(a: &PixelRect, b: &PixelRect, threshold: i32) -> bool {
        (a.left - b.left).abs() <= threshold
            && (a.top - b.top).abs() <= threshold
            && (a.right - b.right).abs() <= threshold
            && (a.bottom - b.bottom).abs() <= threshold
    }

    /// Width and height each within `threshold` px.
    pub fn has_same_size(a: &PixelRect, b: &PixelRect, threshold: i32) -> bool {
        (a.width() - b.width()).abs() <= threshold && (a.height() - b.height()).abs() <= threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn r(l: i32, t: i32, rt: i32, b: i32) -> PixelRect {
        PixelRect::new(l, t, rt, b).unwrap_or(PixelRect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        })
    }

    fn task(id: u32, bounds: PixelRect) -> PhoneTask {
        PhoneTask {
            task_id: id,
            root_task_id: id,
            display_id: 5,
            component: "a.b/.C".into(),
            bounds,
            is_visible: true,
            z_order: 0,
            windowing_mode: None,
            root_activity_type: None,
        }
    }

    #[test]
    fn gaps() {
        assert_eq!(gap(160), 6);
        assert_eq!(gap(240), 9);
        assert_eq!(gap(-5), 0);
    }

    #[test]
    fn layouts_cover_area() {
        let area = r(0, 0, 1920, 1080);
        assert_eq!(
            frames(TileLayout::Split50, 2, area, 10),
            [r(0, 0, 955, 1080), r(965, 0, 1920, 1080)]
        );
        assert_eq!(
            frames(TileLayout::Split60, 2, area, 0),
            [r(0, 0, 1152, 1080), r(1152, 0, 1920, 1080)]
        );
        assert_eq!(frames(TileLayout::Split50, 1, area, 10), [area]);
        assert_eq!(frames(TileLayout::Split50, 5, area, 10).len(), 2);
        assert!(frames(TileLayout::Split50, 0, area, 10).is_empty());
        let ms = frames(TileLayout::MasterStack, 3, area, 10);
        assert_eq!(
            ms,
            [
                r(0, 0, 955, 1080),
                r(965, 0, 1920, 535),
                r(965, 545, 1920, 1080)
            ]
        );
        let grid = frames(TileLayout::Grid2x2, 4, area, 10);
        assert_eq!(
            grid,
            [
                r(0, 0, 955, 535),
                r(965, 0, 1920, 535),
                r(0, 545, 955, 1080),
                r(965, 545, 1920, 1080)
            ]
        );
        assert_eq!(
            frames(TileLayout::Grid2x2, 3, area, 10)[0],
            r(0, 0, 955, 1080)
        );
        assert_eq!(frames(TileLayout::Monocle, 3, area, 10), [area; 3]);
        assert_eq!(frames(TileLayout::MasterStack, 40, area, 10).len(), 16);
        // Too small to keep the gap: dropped.
        assert_eq!(
            frames(TileLayout::Split50, 2, r(0, 0, 3, 10), 10),
            [r(0, 0, 1, 10), r(1, 0, 3, 10)]
        );
        assert_eq!(snap(TileSnap::Right, area, 10), Some(r(965, 0, 1920, 1080)));
        assert_eq!(restored_frame(&area), Some(r(480, 151, 1440, 928)));
        assert!(is_maximized(&r(3, 0, 1920, 1075), &area));
        assert_eq!(TileLayout::from_key("grid2x2"), Some(TileLayout::Grid2x2));
    }

    #[test]
    fn tracker_settles_retries_and_detects_drags() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_millis(500);
        let before = r(100, 100, 600, 600);
        let target = r(0, 0, 955, 1080);
        let mut tr = TileTracker::new();

        tr.record_sent(1, target, before, t0, false);
        // A poll that started before the batch completed is ignored.
        assert!(tr
            .evaluate(&[task(1, before)], t0 - Duration::from_millis(1))
            .is_empty());
        assert_eq!(
            tr.evaluate(&[task(1, before)], later),
            [TileTrackerAction::MakeResizeableAndRetry(1)]
        );
        assert_eq!(tr.state(1), Some(TileState::RetryPending { target }));
        tr.record_sent(1, target, before, later, false);
        assert_eq!(
            tr.evaluate(&[task(1, before)], later),
            [TileTrackerAction::GiveUp(1)]
        );
        assert!(tr.given_up().contains(&1));

        tr.record_sent(2, target, before, t0, false);
        assert!(tr
            .evaluate(&[task(2, r(2, 0, 957, 1080))], later)
            .is_empty());
        assert!(matches!(tr.state(2), Some(TileState::Settled { .. })));
        assert_eq!(
            tr.evaluate(&[task(2, r(200, 0, 1155, 1080))], later),
            [TileTrackerAction::UserMovedWindow(2)]
        );

        tr.record_sent(3, target, before, t0, false);
        // Right size, wrong place: only a second poll tells the phone's offset from a drag.
        assert!(tr
            .evaluate(&[task(3, r(120, 120, 1075, 1200))], later)
            .is_empty());
        assert_eq!(
            tr.evaluate(&[task(3, r(120, 120, 1075, 1200))], later),
            [TileTrackerAction::Resend(3)]
        );
        tr.record_sent(3, target, before, later, true);
        assert!(tr
            .evaluate(&[task(3, r(120, 120, 1075, 1200))], later)
            .is_empty());
        assert!(matches!(tr.state(3), Some(TileState::Settled { .. })));

        assert_eq!(tr.raising(&task(3, before)).bounds, r(120, 120, 1075, 1200));
        assert_eq!(tr.raising(&task(99, before)).bounds, before);

        // A window missing from the poll closed: no longer tracked.
        tr.record_sent(4, target, before, t0, false);
        assert!(tr.evaluate(&[], later).is_empty());
        assert_eq!(tr.state(4), None);
        assert_eq!(tr.state(3), None);
    }

    #[test]
    fn a_window_dragged_before_it_settled_is_left_alone() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_millis(300);
        let target = r(0, 0, 955, 1080);
        let mut tr = TileTracker::new();
        tr.record_sent(1, target, r(100, 100, 600, 600), t0, false);
        assert!(tr
            .evaluate(&[task(1, r(40, 30, 995, 1110))], later)
            .is_empty());
        assert_eq!(
            tr.evaluate(&[task(1, r(140, 90, 1095, 1170))], later),
            [TileTrackerAction::UserMovedWindow(1)]
        );
        assert_eq!(tr.state(1), None);
    }

    #[test]
    fn placed_windows_are_known_by_the_frame_asked_for() {
        let t0 = Instant::now();
        let (target, minimum) = (r(0, 0, 500, 1080), r(0, 0, 640, 1080));
        let mut tr = TileTracker::new();
        tr.record_sent(1, target, r(9, 9, 200, 200), t0, false);
        assert!(tr.is_placed(1, &target));
        // The app insists on 640 px: settled there, and the refused frame is not asked for again.
        assert!(tr.evaluate(&[task(1, minimum)], t0).is_empty());
        assert!(tr.is_placed(1, &target));
        assert!(!tr.is_placed(1, &minimum));
        assert!(tr.refused(2, target));
        assert!(!tr.refused(2, target));
        assert!(tr.given_up().contains(&2));
        tr.settle(3, target, target);
        assert!(tr.is_placed(3, &target));
        tr.forget_all();
        assert!(!tr.is_placed(3, &target));
    }
}
