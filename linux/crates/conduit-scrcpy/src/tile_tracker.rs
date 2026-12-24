//! Desktop-side PC Mode tiling: Conduit's layouts applied to separate scrcpy windows on the
//! Linux desktop (App Windows on Hyprland), with the macOS `TileTracker` rules for telling an
//! applied placement from an ignored one, a compositor adjustment or a user drag.
//!
//! [`crate::tile::TileTracker`] tracks phone tasks inside one scrcpy display; this tracks host
//! windows, keyed by any id (`K`, normally `conduit_platform::hyprland::WindowAddress`) and fed
//! by window geometry observations (`j/clients` polls). Pure logic: no I/O, no clock reads.
//!
//! Rules (port of `TileEngine.swift` `TileTracker` + `PcModeTilingController`):
//! - A placement is recorded once its dispatch completed; only observations taken after that
//!   are evaluated, so a poll already in flight never reads as "ignored".
//! - Landed within [`DRAG_THRESHOLD`] px of the target on every edge: settled.
//! - Still at the old frame: resend once, then give up (the window stays floating; later
//!   layouts skip it).
//! - Right size, wrong position, twice in a row: resend once. A position that still changes is
//!   the user dragging the window: Floating.
//! - Applying the active layout again sends only what is not in place yet, and the windows that
//!   stay keep their places.
//! - Any other frame: the compositor or app enforced its own size; settled at that frame.
//! - A settled window that moves or resizes by more than [`DRAG_THRESHOLD`] px on any edge was
//!   dragged by the user: the whole tiler drops to Floating (layout `None`), as on macOS.
//! - A tracked window the compositor puts back into its own tiling (Hyprland
//!   `changefloatingmode>>ADDR,0`) is a user override too: Floating.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;
use std::time::Instant;

use crate::tasks::PixelRect;
use crate::tile::{self, TileLayout, TileTracker};

/// px per edge, the same threshold as the phone-side tracker.
pub const DRAG_THRESHOLD: i32 = TileTracker::DRAG_THRESHOLD;

/// `x, y, width, height` (Hyprland `at` / `size`) as a [`PixelRect`]; `None` when empty or out
/// of range.
pub fn rect_from_xywh(x: i32, y: i32, width: i32, height: i32) -> Option<PixelRect> {
    PixelRect::new(x, y, x.checked_add(width)?, y.checked_add(height)?)
}

/// `(x, y, width, height)` of `r`, for move / resize dispatches.
pub fn xywh(r: &PixelRect) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.width(), r.height())
}

/// One window's geometry from a poll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observed<K> {
    pub window: K,
    pub frame: PixelRect,
}

/// A frame to send. After the dispatch completes, call [`DesktopTileTracker::record_sent`] with
/// `before` and the completion time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement<K> {
    pub window: K,
    pub target: PixelRect,
    pub before: PixelRect,
}

/// Per-window state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    /// Sent; waiting for an observation taken after `sent_at`.
    Awaiting {
        target: PixelRect,
        before: PixelRect,
        sent_at: Instant,
    },
    /// A resend was requested; waits for it to be recorded.
    ResendPending { target: PixelRect },
    /// In place (or compositor-adjusted). Moving it past the threshold is a drag.
    Settled { baseline: PixelRect },
}

/// What an observation found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopTileAction<K> {
    /// Send `target` to `window` again (ignored once, or right size at the wrong position),
    /// then [`DesktopTileTracker::record_sent`] with `is_resend = true`.
    Resend { window: K, target: PixelRect },
    /// The resend was ignored too: the window is left floating and skipped by later layouts.
    GiveUp(K),
    /// The user dragged or resized `window` (or re-tiled it in the compositor): the tracker is
    /// now Floating. Nothing to send.
    SwitchedToFloating { moved: K },
}

/// Layout state plus per-window placement bookkeeping for desktop windows.
#[derive(Clone, Debug)]
pub struct DesktopTileTracker<K: Ord + Clone + Hash> {
    layout: Option<TileLayout>,
    entries: BTreeMap<K, WindowState>,
    /// Windows already resent once for an ignored placement (kept across layouts).
    retried: BTreeSet<K>,
    /// Windows whose current placement was already resent for a wrong position.
    repositioned: BTreeSet<K>,
    given_up: BTreeSet<K>,
    /// The frame last asked for, per tracked window.
    placed: BTreeMap<K, PixelRect>,
    /// The windows of the active layout, master first.
    order: Vec<K>,
    /// Where a window of the right size was seen at the wrong position, once.
    drifted: BTreeMap<K, PixelRect>,
}

impl<K: Ord + Clone + Hash> Default for DesktopTileTracker<K> {
    fn default() -> Self {
        DesktopTileTracker {
            layout: None,
            entries: BTreeMap::new(),
            retried: BTreeSet::new(),
            repositioned: BTreeSet::new(),
            given_up: BTreeSet::new(),
            placed: BTreeMap::new(),
            order: Vec::new(),
            drifted: BTreeMap::new(),
        }
    }
}

impl<K: Ord + Clone + Hash> DesktopTileTracker<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The active layout; `None` is Floating.
    pub fn layout(&self) -> Option<TileLayout> {
        self.layout
    }

    pub fn state(&self, window: &K) -> Option<WindowState> {
        self.entries.get(window).copied()
    }

    /// Windows whose placement was ignored twice.
    pub fn given_up(&self) -> &BTreeSet<K> {
        &self.given_up
    }

    /// Where the last placement put `window`, while it is tracked.
    pub fn target(&self, window: &K) -> Option<PixelRect> {
        match self.entries.get(window)? {
            WindowState::Awaiting { target, .. } | WindowState::ResendPending { target } => {
                Some(*target)
            }
            WindowState::Settled { baseline } => Some(*baseline),
        }
    }

    /// Switches to `layout` and returns the frames to send. `windows` is in focus order (master
    /// first) with their current frames; given-up windows are skipped, and windows past the
    /// layout's capacity are left where they are. Tracking of the previous layout is dropped.
    ///
    /// Applying the active layout again (a window opened or closed) keeps the order the windows
    /// have; new ones come right after the master. Windows already in place are not returned.
    pub fn apply(
        &mut self,
        layout: TileLayout,
        windows: &[Observed<K>],
        area: PixelRect,
        gap: i32,
    ) -> Vec<Placement<K>> {
        let same = self.layout.replace(layout) == Some(layout);
        let mut seen = BTreeSet::new();
        let mut eligible: Vec<&Observed<K>> = windows
            .iter()
            .filter(|w| !self.given_up.contains(&w.window) && seen.insert(w.window.clone()))
            .collect();
        if same && eligible.len() > 2 {
            // Stable: new windows (no place yet) stay in focus order in front of the known ones.
            eligible[1..].sort_by_key(|w| self.order.iter().position(|k| *k == w.window));
        }
        let frames = tile::frames(layout, eligible.len(), area, gap);
        let old = std::mem::take(&mut self.entries);
        let old_placed = std::mem::take(&mut self.placed);
        self.drifted.clear();
        self.order = eligible
            .iter()
            .take(frames.len())
            .map(|w| w.window.clone())
            .collect();
        let mut out = Vec::new();
        for (w, target) in eligible.into_iter().zip(frames) {
            let settled = match old.get(&w.window) {
                Some(s @ WindowState::Settled { baseline })
                    if old_placed.get(&w.window) == Some(&target)
                        && TileTracker::is_within(baseline, &w.frame, DRAG_THRESHOLD) =>
                {
                    Some(*s)
                }
                _ => None,
            };
            if let Some(state) = settled {
                self.entries.insert(w.window.clone(), state);
                self.placed.insert(w.window.clone(), target);
                continue;
            }
            out.push(Placement {
                window: w.window.clone(),
                target,
                before: w.frame,
            });
        }
        out
    }

    /// Floating: no layout, nothing tracked. Retry history is kept for the session.
    pub fn set_floating(&mut self) {
        self.layout = None;
        self.entries.clear();
        self.placed.clear();
        self.order.clear();
        self.drifted.clear();
    }

    /// Records a completed placement. `sent_at` is when the dispatch returned. `is_resend`
    /// marks the one resend after [`DesktopTileAction::Resend`].
    pub fn record_sent(
        &mut self,
        window: K,
        target: PixelRect,
        before: PixelRect,
        sent_at: Instant,
        is_resend: bool,
    ) {
        if !is_resend {
            self.repositioned.remove(&window);
        }
        self.drifted.remove(&window);
        self.placed.insert(window.clone(), target);
        self.entries.insert(
            window,
            WindowState::Awaiting {
                target,
                before,
                sent_at,
            },
        );
    }

    /// The placement or resend could not be sent: leave the window floating.
    pub fn give_up(&mut self, window: &K) {
        self.entries.remove(window);
        self.retried.insert(window.clone());
        self.given_up.insert(window.clone());
    }

    /// The window closed (Hyprland `closewindow`). Its retry history is dropped too, since the
    /// compositor may reuse the address for a later window.
    pub fn window_closed(&mut self, window: &K) {
        self.entries.remove(window);
        self.retried.remove(window);
        self.repositioned.remove(window);
        self.given_up.remove(window);
    }

    /// The compositor reported a floating-mode change (Hyprland `changefloatingmode`). A tracked
    /// window leaving floating was re-tiled by the user: switch to Floating.
    pub fn floating_changed(&mut self, window: &K, floating: bool) -> Option<DesktopTileAction<K>> {
        if floating || !self.entries.contains_key(window) {
            return None;
        }
        self.set_floating();
        Some(DesktopTileAction::SwitchedToFloating {
            moved: window.clone(),
        })
    }

    /// Evaluates one geometry poll taken at `observed_at` (when the poll started). Tracked
    /// windows missing from `observed` are treated as closed.
    pub fn observe(
        &mut self,
        observed: &[Observed<K>],
        observed_at: Instant,
    ) -> Vec<DesktopTileAction<K>> {
        let mut by_id: HashMap<&K, PixelRect> = HashMap::new();
        for o in observed {
            by_id.entry(&o.window).or_insert(o.frame);
        }
        let th = DRAG_THRESHOLD;
        let mut actions = Vec::new();
        let ids: Vec<K> = self.entries.keys().cloned().collect();
        for id in ids {
            let Some(state) = self.entries.get(&id).copied() else {
                continue;
            };
            let Some(frame) = by_id.get(&id).copied() else {
                self.entries.remove(&id);
                continue;
            };
            match state {
                WindowState::Awaiting {
                    target,
                    before,
                    sent_at,
                } => {
                    if observed_at < sent_at {
                        continue;
                    }
                    if TileTracker::is_within(&frame, &target, th) {
                        self.entries
                            .insert(id, WindowState::Settled { baseline: frame });
                    } else if TileTracker::is_within(&frame, &before, th) {
                        if self.retried.contains(&id) {
                            self.entries.remove(&id);
                            self.given_up.insert(id.clone());
                            actions.push(DesktopTileAction::GiveUp(id));
                        } else {
                            self.retried.insert(id.clone());
                            self.entries
                                .insert(id.clone(), WindowState::ResendPending { target });
                            actions.push(DesktopTileAction::Resend { window: id, target });
                        }
                    } else if TileTracker::has_same_size(&frame, &target, th)
                        && !self.repositioned.contains(&id)
                    {
                        match self.drifted.insert(id.clone(), frame) {
                            // Seen here once: a drag looks the same until the next poll.
                            None => {}
                            Some(seen) if TileTracker::is_within(&frame, &seen, th) => {
                                self.drifted.remove(&id);
                                self.repositioned.insert(id.clone());
                                self.entries
                                    .insert(id.clone(), WindowState::ResendPending { target });
                                actions.push(DesktopTileAction::Resend { window: id, target });
                            }
                            Some(_) => return self.dragged(id, actions),
                        }
                    } else {
                        // The compositor or app enforced its own size: not a drag.
                        self.entries
                            .insert(id, WindowState::Settled { baseline: frame });
                    }
                }
                WindowState::ResendPending { .. } => {}
                WindowState::Settled { baseline } => {
                    if !TileTracker::is_within(&frame, &baseline, th) {
                        return self.dragged(id, actions);
                    }
                }
            }
        }
        actions
    }

    /// The user dragged `window`: Floating, and nothing else is tracked any more.
    fn dragged(
        &mut self,
        window: K,
        mut actions: Vec<DesktopTileAction<K>>,
    ) -> Vec<DesktopTileAction<K>> {
        self.set_floating();
        actions.retain(|a| matches!(a, DesktopTileAction::GiveUp(_)));
        actions.push(DesktopTileAction::SwitchedToFloating { moved: window });
        actions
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

    fn o(id: &'static str, frame: PixelRect) -> Observed<&'static str> {
        Observed { window: id, frame }
    }

    fn area() -> PixelRect {
        r(0, 30, 1920, 1080)
    }

    fn before() -> PixelRect {
        r(300, 200, 1100, 800)
    }

    /// Applies Split50 to a and b and settles both. Returns the tracker, targets and t0.
    fn settled_pair() -> (DesktopTileTracker<&'static str>, Vec<PixelRect>, Instant) {
        let mut t = DesktopTileTracker::new();
        let t0 = Instant::now();
        let p = t.apply(
            TileLayout::Split50,
            &[o("a", before()), o("b", r(10, 40, 500, 500))],
            area(),
            8,
        );
        for pl in &p {
            t.record_sent(pl.window, pl.target, pl.before, t0, false);
        }
        let targets: Vec<PixelRect> = p.iter().map(|pl| pl.target).collect();
        let acts = t.observe(
            &[o("a", targets[0]), o("b", targets[1])],
            t0 + Duration::from_millis(100),
        );
        assert!(acts.is_empty());
        (t, targets, t0)
    }

    #[test]
    fn xywh_round_trip() {
        let rect = rect_from_xywh(10, 20, 300, 400).unwrap();
        assert_eq!(rect, r(10, 20, 310, 420));
        assert_eq!(xywh(&rect), (10, 20, 300, 400));
        assert_eq!(rect_from_xywh(0, 0, 0, 10), None);
        assert_eq!(rect_from_xywh(i32::MAX, 0, 10, 10), None);
    }

    #[test]
    fn apply_plans_frames_in_focus_order_and_skips_given_up() {
        let mut t = DesktopTileTracker::new();
        t.give_up(&"x");
        let p = t.apply(
            TileLayout::Split50,
            &[
                o("x", before()),
                o("a", before()),
                o("a", before()),
                o("b", before()),
                o("c", before()),
            ],
            area(),
            8,
        );
        assert_eq!(t.layout(), Some(TileLayout::Split50));
        let ids: Vec<&str> = p.iter().map(|pl| pl.window).collect();
        assert_eq!(
            ids,
            ["a", "b"],
            "given-up, duplicate and over-capacity windows skipped"
        );
        assert_eq!(
            p[0].target,
            tile::frames(TileLayout::Split50, 2, area(), 8)[0]
        );
        assert_eq!(p[0].before, before());
        // Nothing is tracked until the dispatch is recorded.
        assert_eq!(t.state(&"a"), None);
    }

    #[test]
    fn applied_placement_settles_and_small_offsets_count() {
        let (t, targets, _) = settled_pair();
        assert_eq!(
            t.state(&"a"),
            Some(WindowState::Settled {
                baseline: targets[0]
            })
        );
        // A few px off (borders, rounding) still settles.
        let mut t2 = DesktopTileTracker::new();
        let t0 = Instant::now();
        let target = r(0, 30, 956, 1080);
        t2.record_sent("a", target, before(), t0, false);
        let nudged = r(2, 32, 954, 1078);
        assert!(t2
            .observe(&[o("a", nudged)], t0 + Duration::from_millis(50))
            .is_empty());
        assert_eq!(
            t2.state(&"a"),
            Some(WindowState::Settled { baseline: nudged })
        );
    }

    #[test]
    fn polls_started_before_the_dispatch_completed_are_ignored() {
        let mut t = DesktopTileTracker::new();
        let t0 = Instant::now() + Duration::from_secs(1);
        let target = r(0, 30, 956, 1080);
        t.record_sent("a", target, before(), t0, false);
        assert!(t
            .observe(&[o("a", before())], t0 - Duration::from_millis(10))
            .is_empty());
        assert!(matches!(t.state(&"a"), Some(WindowState::Awaiting { .. })));
    }

    #[test]
    fn ignored_placement_resends_once_then_gives_up() {
        let mut t = DesktopTileTracker::new();
        let t0 = Instant::now();
        let target = r(0, 30, 956, 1080);
        t.record_sent("a", target, before(), t0, false);
        let t1 = t0 + Duration::from_millis(200);
        assert_eq!(
            t.observe(&[o("a", before())], t1),
            vec![DesktopTileAction::Resend {
                window: "a",
                target
            }]
        );
        // Waiting for the resend to be recorded: further polls do nothing.
        assert!(t
            .observe(&[o("a", before())], t1 + Duration::from_millis(200))
            .is_empty());
        let t2 = t1 + Duration::from_millis(300);
        t.record_sent("a", target, before(), t2, true);
        assert_eq!(
            t.observe(&[o("a", before())], t2 + Duration::from_millis(50)),
            vec![DesktopTileAction::GiveUp("a")]
        );
        assert!(t.given_up().contains("a"));
        // Retry history survives Floating; a new layout skips the window.
        t.set_floating();
        assert!(t
            .apply(TileLayout::Monocle, &[o("a", before())], area(), 0)
            .is_empty());
    }

    #[test]
    fn wrong_position_resends_once_then_settles() {
        let mut t = DesktopTileTracker::new();
        let t0 = Instant::now();
        let target = r(0, 30, 956, 1080);
        t.record_sent("a", target, before(), t0, false);
        let shifted = r(100, 30, 1056, 1080);
        assert!(t
            .observe(&[o("a", shifted)], t0 + Duration::from_millis(20))
            .is_empty());
        assert_eq!(
            t.observe(&[o("a", shifted)], t0 + Duration::from_millis(50)),
            vec![DesktopTileAction::Resend {
                window: "a",
                target
            }]
        );
        let t1 = t0 + Duration::from_millis(100);
        t.record_sent("a", target, before(), t1, true);
        // Still shifted after the one resend: accept it rather than loop.
        assert!(t
            .observe(&[o("a", shifted)], t1 + Duration::from_millis(50))
            .is_empty());
        assert_eq!(
            t.state(&"a"),
            Some(WindowState::Settled { baseline: shifted })
        );
    }

    #[test]
    fn compositor_enforced_size_is_not_a_drag() {
        let mut t = DesktopTileTracker::new();
        let t0 = Instant::now();
        let target = r(0, 30, 956, 1080);
        t.record_sent("a", target, before(), t0, false);
        let min_width = r(0, 30, 1200, 1080);
        assert!(t
            .observe(&[o("a", min_width)], t0 + Duration::from_millis(50))
            .is_empty());
        assert!(t
            .observe(&[o("a", min_width)], t0 + Duration::from_millis(500))
            .is_empty());
        assert_eq!(t.layout(), None, "never applied a layout in this test");
    }

    #[test]
    fn drag_past_eight_px_switches_to_floating() {
        let (mut t, targets, t0) = settled_pair();
        let a = targets[0];
        // 8 px on every edge is within the threshold.
        let small = r(a.left + 8, a.top + 8, a.right + 8, a.bottom + 8);
        assert!(t
            .observe(
                &[o("a", small), o("b", targets[1])],
                t0 + Duration::from_secs(1)
            )
            .is_empty());
        assert_eq!(t.layout(), Some(TileLayout::Split50));
        // 9 px on one edge is a drag.
        let dragged = r(a.left, a.top, a.right + 9, a.bottom);
        assert_eq!(
            t.observe(
                &[o("a", dragged), o("b", targets[1])],
                t0 + Duration::from_secs(2)
            ),
            vec![DesktopTileAction::SwitchedToFloating { moved: "a" }]
        );
        assert_eq!(t.layout(), None);
        assert_eq!(t.state(&"a"), None);
        assert_eq!(t.state(&"b"), None, "Floating drops every window");
        // Later polls do nothing.
        assert!(t
            .observe(
                &[o("a", before()), o("b", before())],
                t0 + Duration::from_secs(3)
            )
            .is_empty());
    }

    #[test]
    fn retiling_in_the_compositor_switches_to_floating() {
        let (mut t, _, _) = settled_pair();
        assert_eq!(t.floating_changed(&"a", true), None);
        assert_eq!(
            t.floating_changed(&"zz", false),
            None,
            "untracked windows are ignored"
        );
        assert_eq!(
            t.floating_changed(&"b", false),
            Some(DesktopTileAction::SwitchedToFloating { moved: "b" })
        );
        assert_eq!(t.layout(), None);
    }

    #[test]
    fn closed_windows_are_dropped() {
        let (mut t, targets, t0) = settled_pair();
        // "b" vanished from the poll.
        assert!(t
            .observe(&[o("a", targets[0])], t0 + Duration::from_secs(1))
            .is_empty());
        assert_eq!(t.state(&"b"), None);
        assert_eq!(t.target(&"a"), Some(targets[0]));
        t.give_up(&"a");
        t.window_closed(&"a");
        assert!(t.given_up().is_empty());
        assert_eq!(t.target(&"a"), None);
        assert_eq!(
            t.layout(),
            Some(TileLayout::Split50),
            "closing is not a drag"
        );
    }

    #[test]
    fn threshold_matches_macos() {
        assert_eq!(DRAG_THRESHOLD, 8);
    }

    #[test]
    fn a_window_dragged_right_after_its_placement_is_not_pulled_back() {
        let mut t = DesktopTileTracker::new();
        let t0 = Instant::now();
        t.record_sent("a", r(0, 30, 956, 1080), before(), t0, false);
        let ms = |n| t0 + Duration::from_millis(n);
        assert!(t
            .observe(&[o("a", r(60, 50, 1016, 1100))], ms(300))
            .is_empty());
        assert_eq!(
            t.observe(&[o("a", r(200, 90, 1156, 1140))], ms(600)),
            vec![DesktopTileAction::SwitchedToFloating { moved: "a" }]
        );
        assert_eq!(t.state(&"a"), None);
    }

    #[test]
    fn applying_the_active_layout_again_moves_only_what_changed() {
        let (mut t, targets, t0) = settled_pair();
        let placed = [o("a", targets[0]), o("b", targets[1])];
        assert!(t.apply(TileLayout::Split50, &placed, area(), 8).is_empty());
        assert!(t.target(&"b").is_some(), "still watched for drags");
        // Two windows take the same halves in this layout too.
        assert!(t
            .apply(TileLayout::MasterStack, &placed, area(), 8)
            .is_empty());
        let now = placed;
        // A third window opens; the first keeps its place.
        let three = [now[0].clone(), o("c", before()), now[1].clone()];
        let p = t.apply(TileLayout::MasterStack, &three, area(), 8);
        let ids: Vec<&str> = p.iter().map(|pl| pl.window).collect();
        assert_eq!(ids, ["c", "b"]);
        for pl in &p {
            t.record_sent(pl.window, pl.target, pl.before, t0, false);
        }
        let now = [now[0].clone(), o("b", p[1].target), o("c", p[0].target)];
        t.observe(&now, t0 + Duration::from_millis(200));
        // Focus moved to the last one: nothing changes places.
        assert!(t.apply(TileLayout::MasterStack, &now, area(), 8).is_empty());
    }
}
