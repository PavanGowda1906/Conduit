//! Clicks on the picture that mean something to Conduit (the rules of `scripts/scrcpy-double-click.patch` and
//! `scripts/scrcpy-home-click.patch`).
//!
//! - A plain double click, told once its second click is over: a press that lasts or moves is a long press or
//!   a drag.
//! - Many home screens lock the phone as soon as the second of two quick taps lands, so there it stays here.
//!   Everywhere else every click goes to the phone.

/// Two presses this close, in milliseconds and view pixels, are one double click (as in SDL).
const APART: u32 = 500;
const NEAR: f64 = 32.0;
/// The second click lasts less than this and moves less than that.
const LASTS: u32 = 300;
const MOVES: f64 = 8.0;
/// Android takes two taps within 300 ms and 100 dp for a double tap.
const TAPS_APART: u32 = 350;
const TAPS_NEAR: f64 = 100.0;

#[derive(Debug, Clone, Copy)]
struct Press {
    time: u32,
    x: f64,
    y: f64,
    /// 1 for a click of its own, 2 for the second of a pair.
    count: u32,
    /// When it was let go, if it was short and did not move.
    tapped: Option<u32>,
}

impl Press {
    fn moved(&self, x: f64, y: f64) -> f64 {
        (x - self.x).abs().max((y - self.y).abs())
    }
}

#[derive(Debug, Default)]
pub(super) struct DoubleClick {
    last: Option<Press>,
}

impl DoubleClick {
    /// The left button went down on the picture. `time` is the event's, in milliseconds. True: the second of
    /// two quick taps, which the home screen must not get.
    pub fn press(&mut self, time: u32, x: f64, y: f64) -> bool {
        let follows = |p: &Press| time.wrapping_sub(p.time) < APART && p.moved(x, y) < NEAR;
        let second = |p: Press| p.tapped.is_some_and(|t| time.wrapping_sub(t) < TAPS_APART) && p.moved(x, y) < TAPS_NEAR;
        let stays = self.last.is_some_and(second);
        let count = self.last.filter(follows).map_or(1, |p| p.count + 1);
        self.last = Some(Press { time, x, y, count, tapped: None });
        stays
    }

    /// Another button, a pinch or a locked mouse: no pair goes on across it.
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// The left button went up; true for the end of a double click.
    pub fn release(&mut self, time: u32, x: f64, y: f64) -> bool {
        let Some(p) = &mut self.last else { return false };
        let short = time.wrapping_sub(p.time) < LASTS && p.moved(x, y) < MOVES;
        p.tapped = short.then_some(time);
        short && p.count == 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clicks at (time, x), each 60 ms long: which of them the home screen must not get, and which ended a
    /// double click.
    fn clicks(list: &[(u32, f64)]) -> (Vec<bool>, Vec<bool>) {
        let mut d = DoubleClick::default();
        list.iter().map(|(t, x)| (d.press(*t, *x, 100.0), d.release(t.wrapping_add(60), *x, 100.0))).unzip()
    }

    #[test]
    fn the_second_of_two_quick_clicks_in_one_place() {
        let ends = |list: &[(u32, f64)]| clicks(list).1;
        assert_eq!(ends(&[(1000, 50.0), (1200, 52.0)]), [false, true]);
        assert_eq!(ends(&[(1000, 50.0), (1200, 50.0), (1400, 50.0)]), [false, true, false], "a third is none");
        assert_eq!(ends(&[(1000, 50.0), (1600, 50.0)]), [false, false], "too slow");
        assert_eq!(ends(&[(1000, 50.0), (1200, 90.0)]), [false, false], "two places");
        // The time of an event starts over after 49 days.
        assert_eq!(ends(&[(u32::MAX - 100, 50.0), (100, 50.0)]), [false, true]);
    }

    /// A launcher that locks the phone does so when the second tap lands, whatever follows.
    #[test]
    fn what_a_home_screen_takes_for_a_double_tap_stays_here() {
        let stay = |list: &[(u32, f64)]| clicks(list).0;
        assert_eq!(stay(&[(1000, 50.0), (1200, 50.0), (1400, 50.0)]), [false, true, true]);
        assert_eq!(stay(&[(1000, 50.0), (1200, 140.0)]), [false, true], "a little apart");
        assert_eq!(stay(&[(1000, 50.0), (1200, 160.0)]), [false, false], "two icons");
        assert_eq!(stay(&[(1000, 50.0), (1409, 50.0), (1900, 50.0)]), [false, true, false]);
        assert_eq!(stay(&[(u32::MAX - 100, 50.0), (100, 50.0)]), [false, true]);
        let mut d = DoubleClick::default();
        d.press(1000, 50.0, 50.0);
        d.release(1100, 90.0, 50.0);
        assert!(!d.press(1200, 50.0, 50.0), "two swipes");
        d.release(1250, 50.0, 50.0);
        d.reset();
        assert!(!d.press(1300, 50.0, 50.0), "another button in between");
    }

    #[test]
    fn a_long_press_or_a_drag_is_none() {
        let mut d = DoubleClick::default();
        d.press(1000, 50.0, 50.0);
        assert!(!d.release(1050, 50.0, 50.0));
        d.press(1200, 50.0, 50.0);
        assert!(!d.release(1600, 50.0, 50.0), "it lasts");
        assert!(!d.release(1250, 50.0, 70.0), "it moves");
        assert!(d.release(1250, 51.0, 50.0));
        d.reset();
        assert!(!d.release(1250, 51.0, 50.0));
    }
}
