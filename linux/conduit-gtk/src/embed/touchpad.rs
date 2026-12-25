//! Touchpad gestures. Pure rules, tested without a touchpad; [`super::Input`] and the PC Mode shell feed
//! them GTK's events.

use gtk::prelude::*;
use gtk::gdk;
use std::cell::Cell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// One step of a swipe with three fingers or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swiped {
    /// The fingers went this far. Sideways it comes again for every further [`Swipe::STEP`], also back.
    Go { fingers: u32, to: Direction },
    /// The fingers left the touchpad, or (`false`) the desktop took the gesture over.
    End { done: bool },
}

/// Follows one swipe. The direction is fixed by its first step.
#[derive(Debug, Default)]
pub struct Swipe {
    fingers: u32,
    x: f64,
    y: f64,
    axis: Option<bool>,
}

impl Swipe {
    /// Touchpad pixels to the first step.
    const FIRST: f64 = 60.0;
    pub const STEP: f64 = 110.0;

    pub fn begin(&mut self, fingers: u32) {
        *self = Swipe { fingers, ..Swipe::default() };
    }

    pub fn update(&mut self, dx: f64, dy: f64) -> Option<Swiped> {
        if self.fingers < 3 || !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        self.x += dx;
        self.y += dy;
        let sideways = match self.axis {
            Some(true) => true,
            // Up and down happen once.
            Some(false) => return None,
            None if self.x.hypot(self.y) < Self::FIRST => return None,
            // Diagonal: wait until it is clear.
            None if self.x.abs() < 1.4 * self.y.abs() && self.y.abs() < 1.4 * self.x.abs() => return None,
            None => self.x.abs() > self.y.abs(),
        };
        let first = self.axis.replace(sideways).is_none();
        let along = if sideways { self.x } else { self.y };
        if !first && along.abs() < Self::STEP {
            return None;
        }
        (self.x, self.y) = (0.0, 0.0);
        let to = match (sideways, along > 0.0) {
            (true, true) => Direction::Right,
            (true, false) => Direction::Left,
            (false, true) => Direction::Down,
            (false, false) => Direction::Up,
        };
        Some(Swiped::Go { fingers: self.fingers, to })
    }

    /// `None` when nothing had happened.
    pub fn end(&mut self, cancelled: bool) -> Option<Swiped> {
        let went = self.axis.is_some();
        *self = Swipe::default();
        went.then_some(Swiped::End { done: !cancelled })
    }

    pub fn event(&mut self, e: &gdk::Event) -> Option<Swiped> {
        let t = e.downcast_ref::<gdk::TouchpadEvent>().filter(|_| e.event_type() == gdk::EventType::TouchpadSwipe)?;
        let (dx, dy) = t.deltas();
        match t.gesture_phase() {
            gdk::TouchpadGesturePhase::Begin => {
                self.begin(t.n_fingers());
                None
            }
            gdk::TouchpadGesturePhase::Update => self.update(dx, dy),
            phase => self.end(phase == gdk::TouchpadGesturePhase::Cancel),
        }
    }
}

/// Whether swipes with three fingers are for the window right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Window,
    /// The desktop acts on them, and may still send them here as well: acting too would do two things.
    Desktop,
}

/// Hyprland runs its own swipes and passes them on, except while a window holds its shortcuts (then only
/// the window gets them). The others either keep a swipe for themselves or leave it alone.
pub fn owner(hyprland: bool, shortcuts_held: bool) -> Owner {
    if hyprland && !shortcuts_held {
        Owner::Desktop
    } else {
        Owner::Window
    }
}

pub fn owner_for(widget: &impl IsA<gtk::Widget>) -> Owner {
    let top = widget.native().and_then(|n| n.surface()).and_downcast::<gdk::Toplevel>();
    owner(crate::scrcpy_ui::floating::is_hyprland(), top.is_some_and(|t| t.is_shortcuts_inhibited()))
}

thread_local! {
    static SEEN: Cell<bool> = const { Cell::new(false) };
}

/// A swipe with three fingers arrived, so this desktop delivers them.
pub fn note_swipe() {
    SEEN.with(|s| s.set(true));
}

/// Why a swipe may do nothing here, for the list of shortcuts; `None` when they work.
pub fn why_no_swipes(owner: Owner) -> Option<&'static str> {
    match owner {
        Owner::Desktop => Some("Your desktop uses these swipes itself until shortcuts go to PC Mode."),
        Owner::Window if SEEN.with(Cell::get) => None,
        Owner::Window => Some("No such swipe has arrived here yet. If one does nothing, your desktop keeps it: use the keys."),
    }
}

/// What the start of a two-finger movement turned out to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeStep {
    /// Scroll by this much (what was held back comes with it).
    Scroll(f64, f64),
    /// Held back: it may become Back.
    Wait,
    Back,
}

/// Two fingers to the side with the pointer at the picture's left edge: Back, as from the edge of a phone.
/// Everything else there stays scrolling; at most a few pixels of it arrive one event later.
#[derive(Debug, Default, Clone, Copy)]
pub struct EdgeSwipe(Edge);

#[derive(Debug, Default, Clone, Copy)]
enum Edge {
    #[default]
    Off,
    Maybe(f64, f64),
    Done,
}

impl EdgeSwipe {
    /// How near the edge (view pixels) the pointer must be.
    pub const ZONE: f64 = 24.0;
    const FAR: f64 = 45.0;
    const SLACK: f64 = 6.0;

    pub fn begin(&mut self, from_edge: Option<f64>) {
        self.0 = match from_edge {
            Some(d) if (0.0..=Self::ZONE).contains(&d) => Edge::Maybe(0.0, 0.0),
            _ => Edge::Off,
        };
    }

    /// `dx` in GTK's sense: negative scrolls to the left, where a browser goes back too.
    pub fn moved(&mut self, dx: f64, dy: f64) -> EdgeStep {
        match self.0 {
            Edge::Off => EdgeStep::Scroll(dx, dy),
            Edge::Done => EdgeStep::Wait,
            Edge::Maybe(x, y) => {
                let (x, y) = (x + dx, y + dy);
                if y.abs() > Self::SLACK.max(x.abs() * 0.6) || x > Self::SLACK {
                    self.0 = Edge::Off;
                    EdgeStep::Scroll(x, y)
                } else if x < -Self::FAR {
                    self.0 = Edge::Done;
                    EdgeStep::Back
                } else {
                    self.0 = Edge::Maybe(x, y);
                    EdgeStep::Wait
                }
            }
        }
    }

    /// The fingers left. The second value: scrolling may roll on.
    pub fn end(&mut self) -> (Option<(f64, f64)>, bool) {
        match std::mem::take(&mut self.0) {
            Edge::Off => (None, true),
            Edge::Maybe(x, y) => (Some((x, y)).filter(|d| *d != (0.0, 0.0)), true),
            Edge::Done => (None, false),
        }
    }
}

/// Collects touchpad movement into whole pixels of the phone: Android cuts a scroll down to whole pixels
/// for each event, so slow movement sent as fractions would not move at all.
#[derive(Debug, Default, Clone, Copy)]
pub struct Steps {
    h: f64,
    v: f64,
}

impl Steps {
    /// Notches in, notches out; `px` is what one notch scrolls on the phone.
    pub fn take(&mut self, h: f64, v: f64, px: f64) -> Option<(f64, f64)> {
        if !(px.is_finite() && px >= 1.0) {
            return Some((h, v));
        }
        let axis = |sum: &mut f64, d: f64| {
            // Turning round starts afresh.
            if *sum * d < 0.0 {
                *sum = 0.0;
            }
            *sum += if d.is_finite() { d * px } else { 0.0 };
            let whole = (*sum + sum.signum() * 1e-6).trunc();
            *sum -= whole;
            // A little more than whole, so that nothing is cut off on the way.
            if whole == 0.0 { 0.0 } else { (whole + whole.signum() * 0.1) / px }
        };
        let out = (axis(&mut self.h, h), axis(&mut self.v, v));
        (out != (0.0, 0.0)).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swipe(fingers: u32, steps: &[(f64, f64)]) -> Vec<Swiped> {
        let mut s = Swipe::default();
        s.begin(fingers);
        let mut out: Vec<Swiped> = steps.iter().filter_map(|(x, y)| s.update(*x, *y)).collect();
        out.extend(s.end(false));
        out
    }

    #[test]
    fn swipes_go_one_way() {
        use Direction::*;
        let go = |fingers, to| Swiped::Go { fingers, to };
        let end = Swiped::End { done: true };
        assert_eq!(swipe(3, &[(2.0, -20.0); 20]), [go(3, Up), end], "once, however long");
        assert_eq!(swipe(3, &[(-3.0, 25.0); 4]), [go(3, Down), end]);
        assert_eq!(swipe(4, &[(1.0, -30.0); 3]), [go(4, Up), end]);
        // Sideways it steps on, and back again.
        let there = [(40.0, 3.0); 5];
        let back = [(-60.0, 0.0); 2];
        assert_eq!(swipe(3, &[&there[..], &back[..]].concat()), [go(3, Right), go(3, Right), go(3, Left), end]);
        assert!(swipe(3, &[(10.0, 0.0); 3]).is_empty(), "a twitch is nothing");
        assert!(swipe(2, &[(0.0, -50.0); 9]).is_empty());
        assert!(swipe(3, &[(20.0, 20.0); 9]).is_empty(), "neither way");
        let mut s = Swipe::default();
        s.begin(3);
        s.update(80.0, 0.0);
        assert_eq!(s.end(true), Some(Swiped::End { done: false }));
        assert_eq!(s.end(false), None);
        assert_eq!(s.update(500.0, 0.0), None, "no begin");
    }

    #[test]
    fn a_swipe_never_does_two_things() {
        assert_eq!(owner(true, false), Owner::Desktop);
        assert_eq!(owner(true, true), Owner::Window);
        assert_eq!(owner(false, false), Owner::Window);
        assert!(why_no_swipes(Owner::Desktop).is_some() && why_no_swipes(Owner::Window).is_some());
        note_swipe();
        assert!(why_no_swipes(Owner::Desktop).is_some() && why_no_swipes(Owner::Window).is_none());
    }

    #[test]
    fn back_from_the_edge_leaves_scrolling_alone() {
        let run = |from: Option<f64>, d: (f64, f64), n: usize| {
            let mut e = EdgeSwipe::default();
            e.begin(from);
            let steps: Vec<EdgeStep> = (0..n).map(|_| e.moved(d.0, d.1)).collect();
            (steps, e.end())
        };
        let (s, end) = run(Some(5.0), (-10.0, 1.0), 8);
        assert_eq!(s.iter().filter(|s| **s == EdgeStep::Back).count(), 1);
        assert!(!s.iter().any(|s| matches!(s, EdgeStep::Scroll(..))));
        assert_eq!(end, (None, false), "nothing rolls on after Back");
        // Up and down at the edge: everything arrives.
        let (s, _) = run(Some(5.0), (0.0, 4.0), 5);
        let way: f64 = s.iter().map(|s| if let EdgeStep::Scroll(_, y) = s { *y } else { 0.0 }).sum();
        assert_eq!((way, s[0]), (20.0, EdgeStep::Wait));
        // To the other side, and away from the edge.
        assert!(run(Some(5.0), (10.0, 0.0), 3).0.contains(&EdgeStep::Scroll(10.0, 0.0)));
        assert_eq!(run(Some(80.0), (-10.0, 0.0), 1).0, [EdgeStep::Scroll(-10.0, 0.0)]);
        assert_eq!(run(None, (-10.0, 0.0), 1).0, [EdgeStep::Scroll(-10.0, 0.0)]);
        // Too short for Back: a short scroll after all.
        assert_eq!(run(Some(0.0), (-10.0, 0.0), 2).1, (Some((-20.0, 0.0)), true));
    }

    #[test]
    fn slow_scrolling_moves_whole_pixels() {
        // 64 phone pixels a notch, moved a third of a pixel at a time.
        let mut s = Steps::default();
        let step = 1.0 / 3.0 / 64.0;
        let sent: Vec<(f64, f64)> = (0..30).filter_map(|_| s.take(0.0, step, 64.0)).collect();
        // What Android makes of each: `(int) (axis * 64)`, on a wire with 1/2048 notch.
        let px: i64 = sent.iter().map(|(_, v)| ((v * 2048.0).trunc() / 2048.0 * 64.0) as i64).sum();
        assert_eq!(px, 10);
        assert_eq!(sent.len(), 10);
        // Fast movement passes at once, in both axes.
        let (h, v) = Steps::default().take(0.5, -2.0, 64.0).expect("moved");
        assert!((h - 0.5).abs() < 0.01 && (v + 2.0).abs() < 0.01);
        // Turning round is felt at once.
        let mut s = Steps::default();
        s.take(0.0, 0.9 / 64.0, 64.0);
        assert!(s.take(0.0, -1.0 / 64.0, 64.0).is_some_and(|(_, v)| v < 0.0));
        assert_eq!(s.take(0.0, 0.25, f64::NAN), Some((0.0, 0.25)));
    }
}
