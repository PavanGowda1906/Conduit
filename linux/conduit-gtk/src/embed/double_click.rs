//! A plain double click on the picture, told once its second click is over: a press that lasts or moves
//! is a long press or a drag (the rules of `scripts/scrcpy-double-click.patch`). Nothing is held back:
//! every click goes to the phone as usual.

/// Two presses this close, in milliseconds and view pixels, are one double click (as in SDL).
const APART: u32 = 500;
const NEAR: f64 = 32.0;
/// The second click lasts less than this and moves less than that.
const LASTS: u32 = 300;
const MOVES: f64 = 8.0;

#[derive(Debug, Clone, Copy)]
struct Press {
    time: u32,
    x: f64,
    y: f64,
    /// 1 for a click of its own, 2 for the second of a pair.
    count: u32,
}

#[derive(Debug, Default)]
pub(super) struct DoubleClick {
    last: Option<Press>,
}

impl DoubleClick {
    /// The left button went down on the picture. `time` is the event's, in milliseconds.
    pub fn press(&mut self, time: u32, x: f64, y: f64) {
        let follows = |p: &Press| {
            time.wrapping_sub(p.time) < APART && (x - p.x).abs() < NEAR && (y - p.y).abs() < NEAR
        };
        let count = self.last.filter(follows).map_or(1, |p| p.count + 1);
        self.last = Some(Press { time, x, y, count });
    }

    /// Another button, a pinch or a locked mouse: no pair goes on across it.
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// The left button went up; true for the end of a double click.
    pub fn release(&self, time: u32, x: f64, y: f64) -> bool {
        self.last.is_some_and(|p| {
            p.count == 2 && time.wrapping_sub(p.time) < LASTS && (x - p.x).abs() < MOVES && (y - p.y).abs() < MOVES
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clicks at (time, x), each 60 ms long: which of them ended a double click.
    fn clicks(list: &[(u32, f64)]) -> Vec<bool> {
        let mut d = DoubleClick::default();
        list.iter()
            .map(|(t, x)| {
                d.press(*t, *x, 100.0);
                d.release(t.wrapping_add(60), *x, 100.0)
            })
            .collect()
    }

    #[test]
    fn the_second_of_two_quick_clicks_in_one_place() {
        assert_eq!(clicks(&[(1000, 50.0), (1200, 52.0)]), [false, true]);
        assert_eq!(clicks(&[(1000, 50.0), (1200, 50.0), (1400, 50.0)]), [false, true, false], "a third is none");
        assert_eq!(clicks(&[(1000, 50.0), (1600, 50.0)]), [false, false], "too slow");
        assert_eq!(clicks(&[(1000, 50.0), (1200, 90.0)]), [false, false], "two places");
        // The time of an event starts over after 49 days.
        assert_eq!(clicks(&[(u32::MAX - 100, 50.0), (100, 50.0)]), [false, true]);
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
