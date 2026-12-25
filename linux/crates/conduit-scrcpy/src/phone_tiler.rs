//! Tiles the windows on the PC Mode display (port of PcModeTilingController.swift). Pure: the
//! caller feeds it window list reads and runs the [`TileCommand`]s it returns.
//!
//! It is built to stay out of the way:
//! - Nothing is sent for a window that already is where the layout wants it, or that already
//!   refused that frame.
//! - A layout is applied when the set of windows changes, never because of a read alone. The
//!   windows that stay keep their places.
//! - A window hidden for a single read, and a read that suddenly lists nothing, change nothing.
//! - A window the user moves or resizes switches tiling off ([`TileStep::floating`]). While a
//!   pointer button is held ([`PhoneTiler::set_held`]) or a window is in motion nothing is sent.
//! - A new window is launched at its place ([`PhoneTiler::launch_bounds`]) instead of being moved
//!   there afterwards.
//!
//! One resize batch is on its way at a time. The caller answers each command with
//! [`PhoneTiler::resized`] or [`PhoneTiler::made_resizeable`]; answers to commands of an earlier
//! session are ignored.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use crate::output::VirtualDisplayInfo;
use crate::shell::MAX_RESIZE_BATCH;
use crate::tasks::{PhoneTask, PixelRect};
use crate::tile::{self, TileLayout, TileSnap, TileState, TileTracker, TileTrackerAction};

/// How long a focus asked for on the taskbar counts before a read confirms it.
const FOCUS_LIFETIME: Duration = Duration::from_secs(3);
/// A `task resizeable` that was not answered by then gives the window up.
const RETRY_LIFETIME: Duration = Duration::from_secs(6);
/// Frames of closed windows kept for the next launch (memory only).
const MAX_REMEMBERED: usize = 32;

/// Something to run on the phone. `ticket` goes back with the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileCommand {
    /// One batched `task resize` ([`crate::shell::resize`]); answer with [`PhoneTiler::resized`].
    Resize {
        ticket: u64,
        entries: Vec<(u32, PixelRect)>,
    },
    /// `task resizeable` ([`crate::shell::make_resizeable`]); answer with
    /// [`PhoneTiler::made_resizeable`].
    MakeResizeable { ticket: u64, task_id: u32 },
}

/// How a resize batch ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchResult {
    Done,
    /// The phone answered and refused at least one window.
    Refused,
    /// The phone did not answer, or the session's queue was closed.
    NotSent,
}

/// What a read or a user action asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TileStep {
    pub commands: Vec<TileCommand>,
    /// The layout was switched off (a drag, a snap, maximize or restore).
    pub floating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    task_id: u32,
    target: PixelRect,
    before: PixelRect,
    is_resend: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PhoneTiler {
    area: Option<PixelRect>,
    gap: i32,
    /// The display shows apps as windows (freeform mode took effect).
    freeform: bool,
    layout: Option<TileLayout>,
    /// Auto-Tile is off: a layout is applied when it is chosen, not when windows come and go.
    manual: bool,
    tracker: TileTracker,
    /// The latest read, top first.
    windows: Vec<PhoneTask>,
    /// Windows the layout placed, master first.
    tiled: Vec<u32>,
    /// Tiled windows that were not visible in the latest read, once.
    hidden: BTreeSet<u32>,
    emptied: bool,
    /// The layout has to be applied to the windows of a later read.
    stale: bool,
    held: bool,
    /// A window that opened (or came back) and has no place yet.
    newcomer: Option<u32>,
    focus: Option<(u32, Instant)>,
    retries: BTreeMap<u32, Instant>,
    restore: HashMap<u32, PixelRect>,
    remembered: Vec<(String, PixelRect)>,
    in_flight: Option<(u64, Vec<Entry>)>,
    queued: Vec<Entry>,
    ticket: u64,
}

impl PhoneTiler {
    pub fn new(layout: Option<TileLayout>) -> PhoneTiler {
        PhoneTiler {
            layout,
            ..PhoneTiler::default()
        }
    }

    /// The active layout; `None` is Floating.
    pub fn layout(&self) -> Option<TileLayout> {
        self.layout
    }

    /// Auto-Tile: re-tile when a window opens, closes or is minimized. On unless switched off.
    pub fn set_auto_tile(&mut self, on: bool) {
        self.manual = !on;
    }

    // ---- Session ----------------------------------------------------------------------------

    /// A display came up with `layout`. Everything of an earlier session is forgotten.
    pub fn start(&mut self, display: &VirtualDisplayInfo, layout: Option<TileLayout>) {
        self.end();
        self.layout = layout;
        self.set_display(display);
    }

    /// The display took another size; the layout is applied again with the next read.
    pub fn set_display(&mut self, d: &VirtualDisplayInfo) {
        let side = |v| i32::try_from(v).ok();
        let area = side(d.width)
            .zip(side(d.height))
            .and_then(|(w, h)| PixelRect::new(0, 0, w, h));
        if area == self.area {
            return;
        }
        self.area = area;
        self.gap = tile::gap(i32::try_from(d.dpi).unwrap_or(160));
        self.tracker.forget_all();
        self.restore.clear();
        self.stale = true;
    }

    /// Apps open as windows on this display. Without that, layouts and launch bounds do nothing.
    pub fn set_freeform(&mut self, on: bool) {
        self.freeform = on;
        self.stale |= on;
    }

    /// The session ended. The layout is kept for the next one.
    pub fn end(&mut self) {
        *self = PhoneTiler {
            layout: self.layout,
            manual: self.manual,
            // Answers still on their way carry an older ticket.
            ticket: self.ticket,
            ..PhoneTiler::default()
        };
    }

    /// A pointer button went down on (or up from) the display, for engines that see the input.
    /// While it is down nothing is sent; what is due waits for the next read, which also tells
    /// whether the user moved a window.
    pub fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    /// `task_id` was brought to the front from here; it is the master of the next layout until
    /// the phone reports its own focus.
    pub fn note_focused(&mut self, task_id: u32, now: Instant) {
        self.focus = Some((task_id, now + FOCUS_LIFETIME));
    }

    // ---- User actions -----------------------------------------------------------------------

    /// Applies `layout` to the visible windows, the focused one first; `None` is Floating.
    pub fn set_layout(&mut self, layout: Option<TileLayout>, now: Instant) -> TileStep {
        self.expire_focus(now);
        self.layout = layout;
        self.queued.clear();
        self.stale = false;
        self.newcomer = None;
        let Some(layout) = layout else {
            self.tracker.forget_all();
            self.tiled.clear();
            self.hidden.clear();
            return TileStep::default();
        };
        let master = self.focus.map(|f| f.0);
        self.tiled.clear();
        self.commands(|t| t.apply(layout, master))
    }

    pub fn snap(&mut self, window: &PhoneTask, side: TileSnap) -> TileStep {
        let frame = self.area.and_then(|a| tile::snap(side, a, self.gap));
        self.place(window, frame)
    }

    pub fn is_maximized(&self, window: &PhoneTask) -> bool {
        self.area
            .is_some_and(|a| tile::is_maximized(&window.bounds, &a))
    }

    pub fn maximize(&mut self, window: &PhoneTask) -> TileStep {
        if self.area.is_none() || self.is_maximized(window) {
            return TileStep::default();
        }
        self.restore.insert(window.task_id, window.bounds);
        self.place(window, self.area)
    }

    /// Back to the frame from before [`maximize`](Self::maximize), or a centred default.
    pub fn restore_size(&mut self, window: &PhoneTask) -> TileStep {
        let Some(area) = self.area else {
            return TileStep::default();
        };
        let saved = self
            .restore
            .remove(&window.task_id)
            .filter(|f| !tile::is_maximized(f, &area));
        self.place(window, saved.or_else(|| tile::restored_frame(&area)))
    }

    /// One window at `frame`, everything floating.
    fn place(&mut self, window: &PhoneTask, frame: Option<PixelRect>) -> TileStep {
        let Some(frame) = frame.filter(|_| self.freeform) else {
            return TileStep::default();
        };
        let floating = self.float();
        let entry = Entry {
            task_id: window.task_id,
            target: frame,
            before: self.known_bounds(window),
            is_resend: false,
        };
        let mut step = self.commands(|t| t.send(vec![entry], false));
        step.floating = floating;
        step
    }

    /// Where a window of `package` should open: the master's place in the active layout, where
    /// its last window was, or `None` for the phone's own cascade.
    pub fn launch_bounds(&self, package: &str) -> Option<PixelRect> {
        let area = self.area.filter(|_| self.freeform)?;
        if let Some(layout) = self.layout {
            // Nothing would move the window that has the master's place now.
            if self.manual {
                return None;
            }
            let count = self.windows.iter().filter(|w| self.is_eligible(w)).count() + 1;
            return tile::frames(layout, count, area, self.gap).first().copied();
        }
        self.remembered
            .iter()
            .find(|(p, _)| p == package)
            .map(|(_, b)| *b)
            .filter(|b| {
                b.left >= area.left
                    && b.top >= area.top
                    && b.right <= area.right
                    && b.bottom <= area.bottom
            })
    }

    /// The frame `window` is on its way to, if any: a raise must send that one, not the bounds of
    /// a read from before the resize (R-38).
    pub fn pending_frame(&self, task_id: u32) -> Option<PixelRect> {
        let entry = |list: &[Entry]| list.iter().find(|e| e.task_id == task_id).map(|e| e.target);
        entry(&self.queued)
            .or_else(|| self.in_flight.as_ref().and_then(|(_, l)| entry(l)))
            .or_else(|| match self.tracker.state(task_id)? {
                TileState::Awaiting { target, .. } | TileState::RetryPending { target } => {
                    Some(target)
                }
                TileState::Settled { .. } => None,
            })
    }

    // ---- Reads ------------------------------------------------------------------------------

    /// Takes the app windows of one read (from [`crate::tasks::pc_mode_tasks::windows`]).
    /// `started` is when the read was asked for: older ones than a resize say nothing about it.
    pub fn observe(&mut self, polled: &[PhoneTask], started: Instant, now: Instant) -> TileStep {
        if self.area.is_none() {
            return TileStep::default();
        }
        // R-30: a list that is suddenly empty has to be seen twice.
        if polled.is_empty()
            && !self.windows.is_empty()
            && !std::mem::replace(&mut self.emptied, true)
        {
            return TileStep::default();
        }
        self.emptied = false;
        let previous = std::mem::replace(&mut self.windows, polled.to_vec());
        self.remember_closed(&previous);
        if !self.freeform {
            return TileStep::default();
        }
        let closed = |id: &u32| !polled.iter().any(|w| w.task_id == *id);
        self.restore.retain(|id, _| !closed(id));
        self.expire_focus(now);
        if self.focus.is_some_and(|(id, _)| {
            closed(&id) || polled.iter().find(|w| w.is_visible).map(|w| w.task_id) == Some(id)
        }) {
            self.focus = None;
        }
        self.note_newcomer(&previous);
        if self.held {
            // What a window looks like in the middle of a drag decides nothing.
            return TileStep::default();
        }

        let mut commands = Vec::new();
        for action in self.tracker.evaluate(polled, started) {
            match action {
                TileTrackerAction::MakeResizeableAndRetry(id) => {
                    commands.push(self.make_resizeable(id, now));
                }
                TileTrackerAction::Resend(id) => commands.extend(self.resend(id, true)),
                // Stays floating; later layouts skip it.
                TileTrackerAction::GiveUp(_) => {}
                TileTrackerAction::UserMovedWindow(_) => {
                    return TileStep {
                        commands: Vec::new(),
                        floating: self.float(),
                    };
                }
            }
        }
        self.expire_retries(now, &closed);
        if let Some(layout) = self.layout {
            commands.extend(self.follow_windows(layout, &previous));
        }
        TileStep {
            commands,
            floating: false,
        }
    }

    /// The topmost window that was not visible in the previous read and has no place.
    fn note_newcomer(&mut self, previous: &[PhoneTask]) {
        let is_new = |w: &&PhoneTask| {
            self.is_eligible(w)
                && !self.tiled.contains(&w.task_id)
                && !previous
                    .iter()
                    .any(|p| p.task_id == w.task_id && p.is_visible)
        };
        let new = self.windows.iter().find(is_new).map(|w| w.task_id);
        self.newcomer = new.or(self.newcomer).filter(|id| {
            self.windows
                .iter()
                .any(|w| w.task_id == *id && w.is_visible)
        });
    }

    /// Applies the layout again when a window opened, came back, closed or was minimized.
    fn follow_windows(&mut self, layout: TileLayout, previous: &[PhoneTask]) -> Vec<TileCommand> {
        let hidden: BTreeSet<u32> = self
            .tiled
            .iter()
            .copied()
            .filter(|id| {
                self.windows
                    .iter()
                    .any(|w| w.task_id == *id && !w.is_visible)
            })
            .collect();
        let gone = self
            .tiled
            .iter()
            .any(|id| !self.windows.iter().any(|w| w.task_id == *id));
        let minimized: BTreeSet<u32> = hidden.intersection(&self.hidden).copied().collect();
        self.hidden = hidden;
        if self.manual {
            // A window from now is not placed later, when Auto-Tile is on again.
            self.newcomer = None;
            if !self.stale {
                return Vec::new();
            }
        }
        if !(gone || self.newcomer.is_some() || !minimized.is_empty() || self.stale) {
            return Vec::new();
        }
        // A window that moves on its own right now (dragged, or still opening) is let finish.
        let moving = self.windows.iter().any(|w| {
            self.pending_frame(w.task_id).is_none()
                && previous.iter().any(|p| {
                    p.task_id == w.task_id
                        && !TileTracker::is_within(
                            &p.bounds,
                            &w.bounds,
                            TileTracker::DRAG_THRESHOLD,
                        )
                })
        });
        if moving {
            self.stale = true;
            return Vec::new();
        }
        self.stale = false;
        self.tiled.retain(|id| !minimized.contains(id));
        let master = self.newcomer.take();
        self.apply(layout, master)
    }

    // ---- Answers ----------------------------------------------------------------------------

    /// A resize batch ended at `at`. May start the next one.
    pub fn resized(&mut self, ticket: u64, result: BatchResult, at: Instant) -> Vec<TileCommand> {
        if self.in_flight.as_ref().map(|f| f.0) != Some(ticket) {
            return Vec::new();
        }
        let entries = self.in_flight.take().map(|f| f.1).unwrap_or_default();
        let mut commands = Vec::new();
        for e in entries {
            // A newer frame for this window waits already.
            if self.queued.iter().any(|q| q.task_id == e.task_id) {
                continue;
            }
            match result {
                BatchResult::Done => {
                    self.tracker
                        .record_sent(e.task_id, e.target, e.before, at, e.is_resend);
                }
                BatchResult::Refused => {
                    if self.tracker.refused(e.task_id, e.target) {
                        commands.push(self.make_resizeable(e.task_id, at));
                    }
                }
                BatchResult::NotSent => self.stale = self.layout.is_some(),
            }
        }
        let next = std::mem::take(&mut self.queued);
        commands.extend(self.send(next, true));
        commands
    }

    /// A `task resizeable` ended. The window's frame is sent once more, unless it was moved, given
    /// a new frame or floated meanwhile.
    pub fn made_resizeable(&mut self, ticket: u64, task_id: u32, ok: bool) -> Vec<TileCommand> {
        if ticket > self.ticket || self.retries.remove(&task_id).is_none() {
            return Vec::new();
        }
        if !matches!(
            self.tracker.state(task_id),
            Some(TileState::RetryPending { .. })
        ) {
            return Vec::new();
        }
        if !ok {
            self.tracker.give_up(task_id);
            return Vec::new();
        }
        self.resend(task_id, false)
    }

    // ---- Inside -----------------------------------------------------------------------------

    fn commands(&mut self, f: impl FnOnce(&mut Self) -> Vec<TileCommand>) -> TileStep {
        TileStep {
            commands: f(self),
            floating: false,
        }
    }

    fn is_eligible(&self, w: &PhoneTask) -> bool {
        w.is_visible && !self.tracker.given_up().contains(&w.task_id)
    }

    /// Switches tiling off; `true` when a layout was active.
    fn float(&mut self) -> bool {
        self.queued.clear();
        self.tracker.forget_all();
        self.tiled.clear();
        self.hidden.clear();
        self.stale = false;
        self.newcomer = None;
        self.layout.take().is_some()
    }

    fn expire_focus(&mut self, now: Instant) {
        self.focus = self.focus.filter(|(_, until)| *until > now);
    }

    fn known_bounds(&self, window: &PhoneTask) -> PixelRect {
        self.windows
            .iter()
            .find(|w| w.task_id == window.task_id)
            .map_or(window.bounds, |w| w.bounds)
    }

    /// The windows a layout places: `master` first, then the ones that have a place already in
    /// their order, then the others, topmost first.
    fn ordered(&self, master: Option<u32>) -> Vec<PhoneTask> {
        let mut list: Vec<PhoneTask> = self
            .windows
            .iter()
            // A window being brought back counts: the phone has not reported it visible yet.
            .filter(|w| {
                self.is_eligible(w)
                    || self.tiled.contains(&w.task_id)
                    || (Some(w.task_id) == master && !self.tracker.given_up().contains(&w.task_id))
            })
            .cloned()
            .collect();
        list.sort_by_key(|w| {
            if Some(w.task_id) == master {
                return 0;
            }
            let place = self.tiled.iter().position(|id| *id == w.task_id);
            1 + place.unwrap_or(self.tiled.len())
        });
        list
    }

    fn apply(&mut self, layout: TileLayout, master: Option<u32>) -> Vec<TileCommand> {
        let Some(area) = self.area.filter(|_| self.freeform) else {
            self.stale = true;
            return Vec::new();
        };
        let ordered = self.ordered(master);
        let frames = tile::frames(layout, ordered.len(), area, self.gap);
        let placed: Vec<(PhoneTask, PixelRect)> = ordered.into_iter().zip(frames).collect();
        self.tiled = placed.iter().map(|(w, _)| w.task_id).collect();
        // Windows without a place are not watched for drags.
        for w in &self.windows {
            if !self.tiled.contains(&w.task_id) {
                self.tracker.forget(w.task_id);
            }
        }
        let mut entries = Vec::new();
        for (w, target) in placed {
            let on_its_way = self.sending(w.task_id);
            if on_its_way.map_or_else(
                || self.tracker.is_placed(w.task_id, &target),
                |t| t == target,
            ) {
                continue;
            }
            if on_its_way.is_none() && TileTracker::is_within(&w.bounds, &target, 1) {
                self.tracker.settle(w.task_id, target, w.bounds);
                continue;
            }
            entries.push(Entry {
                task_id: w.task_id,
                target,
                before: w.bounds,
                is_resend: false,
            });
        }
        self.send(entries, true)
    }

    /// The target of `task_id` in the batch that is on its way.
    fn sending(&self, task_id: u32) -> Option<PixelRect> {
        let (_, list) = self.in_flight.as_ref()?;
        list.iter().find(|e| e.task_id == task_id).map(|e| e.target)
    }

    /// One batch at a time. A layout replaces what waits, a single window joins it.
    fn send(&mut self, entries: Vec<Entry>, replace: bool) -> Vec<TileCommand> {
        if self.in_flight.is_some() {
            if replace {
                self.queued = entries;
            } else {
                self.queued
                    .retain(|q| !entries.iter().any(|e| e.task_id == q.task_id));
                self.queued.extend(entries);
            }
            return Vec::new();
        }
        if entries.is_empty() {
            return Vec::new();
        }
        let mut entries = entries;
        entries.truncate(MAX_RESIZE_BATCH);
        for e in &entries {
            self.tracker.forget(e.task_id);
        }
        self.ticket += 1;
        let batch = entries.iter().map(|e| (e.task_id, e.target)).collect();
        self.in_flight = Some((self.ticket, entries));
        vec![TileCommand::Resize {
            ticket: self.ticket,
            entries: batch,
        }]
    }

    fn make_resizeable(&mut self, task_id: u32, now: Instant) -> TileCommand {
        self.retries.insert(task_id, now + RETRY_LIFETIME);
        self.ticket += 1;
        TileCommand::MakeResizeable {
            ticket: self.ticket,
            task_id,
        }
    }

    fn resend(&mut self, task_id: u32, is_resend: bool) -> Vec<TileCommand> {
        let Some(TileState::RetryPending { target }) = self.tracker.state(task_id) else {
            return Vec::new();
        };
        let Some(before) = self
            .windows
            .iter()
            .find(|w| w.task_id == task_id)
            .map(|w| w.bounds)
        else {
            return Vec::new();
        };
        let entry = Entry {
            task_id,
            target,
            before,
            is_resend,
        };
        self.send(vec![entry], false)
    }

    fn expire_retries(&mut self, now: Instant, closed: &dyn Fn(&u32) -> bool) {
        let late: Vec<u32> = self
            .retries
            .iter()
            .filter(|(id, until)| **until < now || closed(id))
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            self.retries.remove(&id);
            if matches!(self.tracker.state(id), Some(TileState::RetryPending { .. })) {
                self.tracker.give_up(id);
            }
        }
    }

    /// While floating, an app opens again where its last window was.
    fn remember_closed(&mut self, previous: &[PhoneTask]) {
        if self.layout.is_some() || !self.freeform {
            return;
        }
        for w in previous {
            if self.windows.iter().any(|n| n.task_id == w.task_id) || self.is_maximized(w) {
                continue;
            }
            let package = w.package();
            self.remembered.retain(|(p, _)| p != package);
            self.remembered.insert(0, (package.to_owned(), w.bounds));
            self.remembered.truncate(MAX_REMEMBERED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: VirtualDisplayInfo = VirtualDisplayInfo {
        width: 1920,
        height: 968,
        dpi: 160,
        display_id: 7,
    };

    fn r(l: i32, t: i32, rt: i32, b: i32) -> PixelRect {
        PixelRect {
            left: l,
            top: t,
            right: rt,
            bottom: b,
        }
    }

    fn left() -> PixelRect {
        r(0, 0, 957, 968)
    }

    fn right() -> PixelRect {
        r(963, 0, 1920, 968)
    }

    fn cascade() -> PixelRect {
        r(200, 100, 1000, 700)
    }

    fn win(id: u32, bounds: PixelRect) -> PhoneTask {
        PhoneTask {
            task_id: id,
            root_task_id: id,
            display_id: D.display_id,
            component: format!("com.example.app{id}/.Main"),
            bounds,
            is_visible: true,
            z_order: id,
            windowing_mode: None,
            root_activity_type: None,
        }
    }

    fn hidden(id: u32, bounds: PixelRect) -> PhoneTask {
        PhoneTask {
            is_visible: false,
            ..win(id, bounds)
        }
    }

    /// A phone that does what it is told, unless a test moves its windows.
    struct Phone {
        tiler: PhoneTiler,
        windows: Vec<PhoneTask>,
        now: Instant,
        batches: Vec<Vec<(u32, PixelRect)>>,
    }

    impl Phone {
        fn new(layout: Option<TileLayout>, windows: Vec<PhoneTask>) -> Phone {
            let mut tiler = PhoneTiler::new(None);
            tiler.start(&D, layout);
            tiler.set_freeform(true);
            Phone {
                tiler,
                windows,
                now: Instant::now(),
                batches: Vec::new(),
            }
        }

        fn run(&mut self, commands: Vec<TileCommand>) {
            let mut todo = commands;
            while !todo.is_empty() {
                let c = todo.remove(0);
                self.now += Duration::from_millis(50);
                match c {
                    TileCommand::Resize { ticket, entries } => {
                        for (id, b) in &entries {
                            for w in self.windows.iter_mut().filter(|w| w.task_id == *id) {
                                w.bounds = *b;
                            }
                        }
                        self.batches.push(entries);
                        todo.extend(self.tiler.resized(ticket, BatchResult::Done, self.now));
                    }
                    TileCommand::MakeResizeable { ticket, task_id } => {
                        todo.extend(self.tiler.made_resizeable(ticket, task_id, true));
                    }
                }
            }
        }

        /// One read a second later. `true` when the layout was switched off.
        fn read(&mut self) -> bool {
            self.now += Duration::from_secs(1);
            let step = self.tiler.observe(&self.windows, self.now, self.now);
            let floating = step.floating;
            self.run(step.commands);
            floating
        }

        fn reads(&mut self, n: usize) {
            for _ in 0..n {
                assert!(!self.read());
            }
        }

        fn sent(&mut self) -> Vec<Vec<(u32, PixelRect)>> {
            std::mem::take(&mut self.batches)
        }
    }

    #[test]
    fn unchanged_windows_are_never_resized_again() {
        let mut p = Phone::new(
            Some(TileLayout::Split50),
            vec![win(1, cascade()), win(2, cascade())],
        );
        p.reads(1);
        assert_eq!(p.sent(), [vec![(1, left()), (2, right())]]);
        p.reads(30);
        assert!(p.sent().is_empty());
        // Another focus order is not another set of windows.
        p.windows.swap(0, 1);
        p.reads(5);
        // Neither is choosing the active layout for windows in place.
        p.windows.swap(0, 1);
        p.reads(1);
        let step = p.tiler.set_layout(Some(TileLayout::Split50), p.now);
        assert_eq!(step, TileStep::default());
        assert!(p.sent().is_empty());
    }

    #[test]
    fn a_new_window_opens_in_its_place_and_only_the_others_move() {
        let mut p = Phone::new(Some(TileLayout::Split50), vec![win(1, cascade())]);
        p.reads(2);
        assert_eq!(p.sent(), [vec![(1, r(0, 0, 1920, 968))]]);
        let at = p.tiler.launch_bounds("com.example.app2");
        assert_eq!(at, Some(left()));
        p.windows.insert(0, win(2, left()));
        p.reads(3);
        assert_eq!(p.sent(), [vec![(1, right())]]);
    }

    #[test]
    fn without_auto_tile_only_a_chosen_layout_places_windows() {
        let mut p = Phone::new(Some(TileLayout::Split50), vec![win(1, cascade()), win(2, cascade())]);
        p.reads(2);
        p.sent();
        p.tiler.set_auto_tile(false);
        // Opens in the phone's cascade and stays there; closing one moves nobody.
        assert_eq!(p.tiler.launch_bounds("app3"), None);
        p.windows.insert(0, win(3, cascade()));
        p.reads(3);
        p.windows.retain(|w| w.task_id != 1);
        p.reads(3);
        assert!(p.sent().is_empty());
        assert_eq!(p.tiler.layout(), Some(TileLayout::Split50), "still the layout");
        // Choosing a layout places all of them, also without Auto-Tile.
        let step = p.tiler.set_layout(Some(TileLayout::Split50), p.now);
        p.run(step.commands);
        p.reads(2);
        assert_eq!(p.sent().len(), 1);
        // On again: the next window that opens is placed.
        p.tiler.set_auto_tile(true);
        assert!(p.tiler.launch_bounds("app4").is_some());
        p.windows.insert(0, win(4, cascade()));
        p.reads(2);
        assert_eq!(p.sent().len(), 1);
    }

    #[test]
    fn auto_tile_off_outlives_the_session() {
        let mut t = PhoneTiler::new(Some(TileLayout::Split50));
        t.set_auto_tile(false);
        t.start(&D, Some(TileLayout::Split50));
        t.set_freeform(true);
        assert_eq!(t.launch_bounds("app"), None);
    }

    #[test]
    fn closing_a_window_keeps_the_others_in_order() {
        let mut p = Phone::new(
            Some(TileLayout::MasterStack),
            vec![win(1, cascade()), win(2, cascade()), win(3, cascade())],
        );
        p.reads(2);
        p.sent();
        // The user works in the last window, then closes the middle one.
        p.windows = vec![p.windows[2].clone(), p.windows[0].clone()];
        p.reads(3);
        assert_eq!(p.sent(), [vec![(3, right())]], "the master stays");
    }

    #[test]
    fn a_window_hidden_for_one_read_and_an_empty_read_change_nothing() {
        let mut p = Phone::new(
            Some(TileLayout::Split50),
            vec![win(1, cascade()), win(2, cascade())],
        );
        p.reads(2);
        p.sent();
        p.windows[1] = hidden(2, right());
        p.reads(1);
        p.windows[1] = win(2, right());
        p.reads(3);
        assert!(p.sent().is_empty());
        let all = std::mem::take(&mut p.windows);
        p.reads(1);
        p.windows = all;
        p.reads(3);
        assert!(p.sent().is_empty());
        // Minimized for good: its place is given away, once.
        p.windows[1] = hidden(2, right());
        p.reads(5);
        assert_eq!(p.sent(), [vec![(1, r(0, 0, 1920, 968))]]);
    }

    #[test]
    fn dragging_a_window_switches_tiling_off_and_sends_nothing() {
        let mut p = Phone::new(
            Some(TileLayout::Split50),
            vec![win(1, cascade()), win(2, cascade())],
        );
        p.reads(2);
        p.sent();
        p.windows[0].bounds = r(80, 40, 1037, 1008);
        assert!(p.read());
        assert_eq!(p.tiler.layout(), None);
        // Whatever happens now, the user's windows stay where they are.
        p.windows[0].bounds = r(300, 90, 1257, 1058);
        p.windows.push(win(3, cascade()));
        p.reads(5);
        assert!(p.sent().is_empty());
    }

    #[test]
    fn nothing_is_sent_while_a_button_is_held() {
        let mut p = Phone::new(
            Some(TileLayout::Split50),
            vec![win(1, cascade()), win(2, cascade())],
        );
        p.reads(2);
        p.sent();
        p.tiler.set_held(true);
        p.windows.insert(0, win(3, cascade()));
        p.windows[1].bounds = r(20, 20, 977, 988);
        p.reads(3);
        assert!(p.sent().is_empty());
        // Released after a drag: Floating, not a fight for the old place.
        p.tiler.set_held(false);
        assert!(p.read());
        assert!(p.sent().is_empty());
    }

    #[test]
    fn a_window_in_motion_delays_the_layout() {
        let mut p = Phone::new(Some(TileLayout::Split50), vec![win(1, cascade())]);
        p.reads(2);
        p.sent();
        // The third window appears while the untiled second one is being moved.
        p.windows.push(win(2, cascade()));
        p.tiler.tracker.give_up(2);
        p.reads(1);
        p.windows[1].bounds = r(260, 160, 1060, 760);
        p.windows.push(win(3, cascade()));
        p.reads(1);
        assert!(p.sent().is_empty());
        p.reads(1);
        assert_eq!(p.sent(), [vec![(3, left()), (1, right())]]);
    }

    #[test]
    fn an_app_with_a_minimum_size_is_asked_once() {
        let mut p = Phone::new(
            Some(TileLayout::Split50),
            vec![win(1, cascade()), win(2, cascade())],
        );
        p.reads(1);
        let wide = r(963, 0, 2163, 968);
        p.windows[1].bounds = wide;
        p.sent();
        p.reads(4);
        assert!(p.sent().is_empty());
        let step = p.tiler.set_layout(Some(TileLayout::Split50), p.now);
        assert!(step.commands.is_empty(), "{step:?}");
    }

    #[test]
    fn a_stubborn_window_is_retried_once_then_left_floating() {
        let mut t = PhoneTiler::new(None);
        t.start(&D, Some(TileLayout::Split50));
        t.set_freeform(true);
        let mut now = Instant::now();
        let windows = [win(1, cascade()), win(2, cascade())];
        let mut log = Vec::new();
        for _ in 0..12 {
            now += Duration::from_secs(1);
            let mut todo = t.observe(&windows, now, now).commands;
            while let Some(c) = todo.pop() {
                now += Duration::from_millis(20);
                todo.extend(match &c {
                    TileCommand::Resize { ticket, .. } => {
                        t.resized(*ticket, BatchResult::Done, now)
                    }
                    TileCommand::MakeResizeable { ticket, task_id } => {
                        t.made_resizeable(*ticket, *task_id, true)
                    }
                });
                log.push(c);
            }
        }
        let resizes = log
            .iter()
            .filter(|c| matches!(c, TileCommand::Resize { .. }))
            .count();
        assert!(resizes <= 3, "{log:?}");
        assert_eq!(t.tracker.given_up().len(), 2);
        assert_eq!(t.layout(), Some(TileLayout::Split50));
    }

    #[test]
    fn a_refused_batch_makes_windows_resizeable_and_a_lost_one_is_sent_again() {
        let mut t = PhoneTiler::new(None);
        t.start(&D, Some(TileLayout::Split50));
        t.set_freeform(true);
        let now = Instant::now();
        let windows = [win(1, cascade())];
        let step = t.observe(&windows, now, now);
        let [TileCommand::Resize { ticket, .. }] = step.commands[..] else {
            panic!("{step:?}")
        };
        let next = t.resized(ticket, BatchResult::Refused, now);
        let [TileCommand::MakeResizeable { ticket, task_id: 1 }] = next[..] else {
            panic!("{next:?}")
        };
        let again = t.made_resizeable(ticket, 1, true);
        let [TileCommand::Resize { ticket, .. }] = again[..] else {
            panic!("{again:?}")
        };
        assert!(t.resized(ticket, BatchResult::NotSent, now).is_empty());
        assert_eq!(t.observe(&windows, now, now).commands.len(), 1);
    }

    #[test]
    fn answers_of_an_earlier_session_are_ignored() {
        let mut t = PhoneTiler::new(None);
        t.start(&D, Some(TileLayout::Split50));
        t.set_freeform(true);
        let now = Instant::now();
        let step = t.observe(&[win(1, cascade())], now, now);
        let [TileCommand::Resize { ticket: old, .. }] = step.commands[..] else {
            panic!("{step:?}")
        };
        t.end();
        assert_eq!(t.layout(), Some(TileLayout::Split50));
        t.start(&D, Some(TileLayout::Split50));
        t.set_freeform(true);
        let step = t.observe(&[win(1, cascade())], now, now);
        assert_eq!(step.commands.len(), 1, "a fresh batch");
        assert!(t.resized(old, BatchResult::Done, now).is_empty());
        assert!(t.in_flight.is_some(), "still waiting for its own answer");
    }

    #[test]
    fn a_newer_layout_replaces_the_one_that_waits() {
        let mut t = PhoneTiler::new(None);
        t.start(&D, None);
        t.set_freeform(true);
        let now = Instant::now();
        let windows = [win(1, cascade()), win(2, cascade())];
        assert!(t.observe(&windows, now, now).commands.is_empty());
        let step = t.set_layout(Some(TileLayout::Split50), now);
        let [TileCommand::Resize { ticket, .. }] = step.commands[..] else {
            panic!("{step:?}")
        };
        assert_eq!(t.pending_frame(1), Some(left()));
        for l in [
            TileLayout::Grid2x2,
            TileLayout::Split60,
            TileLayout::Monocle,
        ] {
            assert!(t.set_layout(Some(l), now).commands.is_empty());
        }
        let next = t.resized(ticket, BatchResult::Done, now);
        let full = r(0, 0, 1920, 968);
        assert_eq!(t.pending_frame(1), Some(full));
        let [TileCommand::Resize { entries, .. }] = &next[..] else {
            panic!("{next:?}")
        };
        assert_eq!(entries[..], [(1, full), (2, full)]);
    }

    #[test]
    fn maximize_restore_and_snap() {
        let mut p = Phone::new(None, vec![win(1, cascade()), win(2, cascade())]);
        p.reads(1);
        let w = p.windows[0].clone();
        let step = p.tiler.maximize(&w);
        assert!(!step.floating);
        p.run(step.commands);
        p.reads(3);
        let w = p.windows[0].clone();
        assert!(p.tiler.is_maximized(&w));
        assert_eq!(p.tiler.maximize(&w), TileStep::default());
        let step = p.tiler.restore_size(&w);
        p.run(step.commands);
        assert_eq!(p.windows[0].bounds, cascade());
        let step = p.tiler.set_layout(Some(TileLayout::Split50), p.now);
        p.run(step.commands);
        p.reads(1);
        let w = p.windows[1].clone();
        let step = p.tiler.snap(&w, TileSnap::Left);
        assert!(step.floating);
        p.run(step.commands);
        p.reads(3);
        assert_eq!(p.windows[1].bounds, left());
    }

    #[test]
    fn floating_apps_open_again_where_they_were() {
        let mut p = Phone::new(None, vec![win(1, cascade()), win(2, r(0, 0, 1920, 968))]);
        p.reads(1);
        assert_eq!(p.tiler.launch_bounds("com.example.app1"), None);
        p.windows.clear();
        p.reads(3);
        assert_eq!(p.tiler.launch_bounds("com.example.app1"), Some(cascade()));
        assert_eq!(p.tiler.launch_bounds("com.example.app2"), None, "maximized");
        assert!(p.sent().is_empty());
    }

    #[test]
    fn a_phone_without_app_windows_is_left_alone() {
        let mut t = PhoneTiler::new(None);
        t.start(&D, Some(TileLayout::Split50));
        let now = Instant::now();
        let w = win(1, cascade());
        assert_eq!(
            t.observe(std::slice::from_ref(&w), now, now),
            TileStep::default()
        );
        assert_eq!(t.launch_bounds("com.example.app1"), None);
        assert_eq!(t.snap(&w, TileSnap::Left), TileStep::default());
        // Freeform turns out to work after all: the layout is applied with the next read.
        t.set_freeform(true);
        assert_eq!(t.observe(&[w], now, now).commands.len(), 1);
    }

    #[test]
    fn another_display_size_lays_the_windows_out_again() {
        let mut p = Phone::new(
            Some(TileLayout::Split50),
            vec![win(1, cascade()), win(2, cascade())],
        );
        p.reads(2);
        p.sent();
        p.tiler.set_display(&D);
        p.reads(2);
        assert!(p.sent().is_empty(), "the same size");
        p.tiler
            .set_display(&VirtualDisplayInfo { width: 1600, ..D });
        p.reads(2);
        assert_eq!(
            p.sent(),
            [vec![(1, r(0, 0, 797, 968)), (2, r(803, 0, 1600, 968))]]
        );
    }
}
