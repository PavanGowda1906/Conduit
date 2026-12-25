//! The level bar that the volume and brightness keys show, as on any laptop. It moves with the key; the
//! phone follows.

use super::keys::stepped;
use super::model::{Level, QuickState};
use super::style::{self, row};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const CSS: &str = r#"
.pc-osd { background-color: $panel$; color: $strong$; border-radius: 999px; padding: 10px 20px 10px 16px; box-shadow: 0 0 0 1px $w12$, 0 10px 28px rgba(0, 0, 0, 0.42); animation: pc-rise 120ms ease-out; }
.pc-osd progressbar { min-width: 200px; }
.pc-osd progressbar > trough { min-width: 200px; min-height: 6px; background-color: $w16$; border: none; border-radius: 3px; }
.pc-osd progressbar > trough > progress { min-height: 6px; background-color: $accent$; background-image: none; border: none; border-radius: 3px; }
"#;

const STAYS: Duration = Duration::from_millis(1400);
/// Older answers of the phone don't pull the bar back while the keys are in use.
const OWN: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Volume,
    Brightness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    By { up: bool },
    Mute,
}

/// The levels as the keys set them.
#[derive(Default)]
struct Levels {
    own: [Option<(u32, Instant)>; 2],
    /// Before the sound was turned off.
    loud: Option<u32>,
    /// Pressed before the phone told its level.
    waiting: Option<(Kind, Step)>,
}

impl Levels {
    fn level(&self, k: Kind, q: &QuickState, now: Instant) -> Option<Level> {
        let l = if k == Kind::Volume { q.volume } else { q.brightness }?;
        let own = self.own[k as usize].filter(|(_, at)| now.duration_since(*at) < OWN);
        Some(Level { value: own.map_or(l.value, |(v, _)| v).clamp(l.min, l.max.max(l.min)), ..l })
    }

    /// The new level, or `None` when the phone has to be asked first.
    fn press(&mut self, k: Kind, step: Step, q: &QuickState, now: Instant) -> Option<Level> {
        let Some(mut l) = self.level(k, q, now) else {
            self.waiting = Some((k, step));
            return None;
        };
        l.value = match step {
            Step::By { up } => stepped(l, up),
            Step::Mute if l.value > l.min => {
                self.loud = Some(l.value);
                l.min
            }
            Step::Mute => self.loud.take().unwrap_or(l.max / 3).clamp(l.min, l.max),
        };
        self.own[k as usize] = Some((l.value, now));
        Some(l)
    }

    fn settled(&mut self, k: Kind) {
        self.own[k as usize] = None;
    }
}

pub struct Osd {
    pub root: gtk::Box,
    symbol: gtk::Box,
    bar: gtk::ProgressBar,
    levels: RefCell<Levels>,
    /// Counts presses, so that only the last one hides the bar.
    shown: Rc<Cell<u32>>,
    kind: Cell<Option<Kind>>,
}

impl Osd {
    pub fn new() -> Osd {
        let root = row(14);
        root.add_css_class("pc-osd");
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::End);
        root.set_margin_bottom(72);
        root.set_can_target(false);
        root.set_visible(false);
        let symbol = row(0);
        let bar = gtk::ProgressBar::new();
        bar.set_valign(gtk::Align::Center);
        root.append(&symbol);
        root.append(&bar);
        Osd { root, symbol, bar, levels: RefCell::default(), shown: Rc::default(), kind: Cell::default() }
    }

    /// The level to set on the phone, or `None`: ask the phone, [`Osd::answered`] goes on.
    pub fn press(&self, k: Kind, step: Step, q: &QuickState) -> Option<u32> {
        let l = self.levels.borrow_mut().press(k, step, q, Instant::now())?;
        self.show(k, l);
        Some(l.value)
    }

    /// The phone's levels came; the key pressed before that counts now.
    pub fn answered(&self, q: &QuickState) -> Option<(Kind, u32)> {
        let (k, step) = {
            let mut l = self.levels.borrow_mut();
            let (k, step) = l.waiting?;
            l.level(k, q, Instant::now())?;
            l.waiting = None;
            (k, step)
        };
        self.press(k, step, q).map(|v| (k, v))
    }

    /// The phone took another level than the keys asked for: theirs no longer counts, and a bar that is
    /// still there shows the phone's.
    pub fn settled(&self, k: Kind, l: Level) {
        self.levels.borrow_mut().settled(k);
        if self.root.is_visible() && self.kind.get() == Some(k) {
            self.draw(k, l);
        }
    }

    fn show(&self, k: Kind, l: Level) {
        self.kind.set(Some(k));
        self.draw(k, l);
        self.root.set_visible(true);
        let n = self.shown.get().wrapping_add(1);
        self.shown.set(n);
        let (root, shown) = (self.root.downgrade(), Rc::clone(&self.shown));
        glib::timeout_add_local_once(STAYS, move || {
            if let Some(r) = root.upgrade().filter(|_| shown.get() == n) {
                r.set_visible(false);
            }
        });
    }

    fn draw(&self, k: Kind, l: Level) {
        style::clear(&self.symbol);
        let off = l.value <= l.min;
        let (name, title) = match k {
            Kind::Volume if off => ("volume_off", "Media volume"),
            Kind::Volume => ("volume_up", "Media volume"),
            Kind::Brightness => ("brightness_6", "Phone brightness"),
        };
        self.symbol.append(&style::glyph(name, 20));
        style::name_for_a11y(&self.bar, title);
        self.bar.set_fraction(f64::from(l.value - l.min) / f64::from((l.max - l.min).max(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_the_level_before_the_phone_answers() {
        let t = Instant::now();
        let mut l = Levels::default();
        let up = Step::By { up: true };
        assert_eq!(l.press(Kind::Volume, up, &QuickState::default(), t), None);
        assert_eq!(l.waiting, Some((Kind::Volume, up)));
        let q = QuickState { volume: Some(Level { value: 5, min: 0, max: 15 }), ..QuickState::default() };
        let value = |l: Option<Level>| l.map(|l| l.value);
        assert_eq!(value(l.press(Kind::Volume, up, &q, t)), Some(6));
        assert_eq!(value(l.press(Kind::Volume, up, &q, t)), Some(7), "from where the key left it");
        assert_eq!(value(l.press(Kind::Volume, Step::Mute, &q, t)), Some(0));
        assert_eq!(value(l.press(Kind::Volume, Step::Mute, &q, t)), Some(7), "and back");
        // Later the phone's own level counts again.
        assert_eq!(value(l.press(Kind::Volume, Step::By { up: false }, &q, t + OWN)), Some(4));
        assert_eq!(l.press(Kind::Brightness, up, &q, t), None);
    }

    #[test]
    fn a_volume_limit_of_the_phone_counts() {
        let t = Instant::now();
        let mut l = Levels::default();
        let up = Step::By { up: true };
        let q = QuickState { volume: Some(Level { value: 9, min: 0, max: 15 }), ..QuickState::default() };
        for _ in 0..3 {
            l.press(Kind::Volume, up, &q, t);
        }
        assert_eq!(l.level(Kind::Volume, &q, t).map(|l| l.value), Some(12));
        l.settled(Kind::Volume);
        assert_eq!(l.press(Kind::Volume, up, &q, t).map(|l| l.value), Some(10), "on from what the phone has");
    }
}
