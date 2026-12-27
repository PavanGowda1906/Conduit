//! The level bar that the volume and brightness keys show, as on any laptop. It moves with the key; the
//! phone follows.

use super::keys::stepped;
use super::model::Level;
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
/// How long a key's level counts. Older answers of the phone don't pull the bar back while the keys are in use,
/// and an answer older than this is asked for again.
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

/// The levels as the keys set them, next to what the phone last said (port of the Mac's `LevelKeys`).
#[derive(Default)]
struct Levels {
    phone: [Option<(Level, Instant)>; 2],
    mine: [Option<(u32, Instant)>; 2],
    /// Before the sound was turned off.
    loud: Option<u32>,
    /// Pressed before the phone told its level.
    waiting: Vec<(Kind, Step)>,
}

impl Levels {
    /// The level to show; `None` when the phone has to be asked first.
    fn level(&self, k: Kind, now: Instant) -> Option<Level> {
        let recent = |at: Instant| now.duration_since(at) < OWN;
        let (answer, at) = self.phone[k as usize]?;
        match self.mine[k as usize].filter(|m| recent(m.1)) {
            Some((own, _)) => Some(Level { value: own.clamp(answer.min, answer.max.max(answer.min)), ..answer }),
            None => recent(at).then_some(answer),
        }
    }

    /// The new level, to show and to send, or `None`: ask the phone, [`Levels::answered`] goes on from there.
    fn press(&mut self, k: Kind, step: Step, now: Instant) -> Option<Level> {
        let Some(mut l) = self.level(k, now) else {
            self.waiting.push((k, step));
            return None;
        };
        l.value = match step {
            Step::By { up } => stepped(l, up),
            Step::Mute if l.value > l.min => {
                self.loud = Some(l.value);
                l.min
            }
            Step::Mute => self.loud.take().unwrap_or(l.max / 3).clamp(l.min, l.max.max(l.min)),
        };
        self.mine[k as usize] = Some((l.value, now));
        Some(l)
    }

    /// A slider was moved there. It counts like a key's level, and the keys go on from it.
    fn slid(&mut self, k: Kind, l: Level, now: Instant) {
        self.phone[k as usize].get_or_insert((l, now));
        self.mine[k as usize] = Some((l.value, now));
        self.waiting.retain(|w| w.0 != k);
        if k == Kind::Volume && l.value > l.min {
            self.loud = None;
        }
    }

    /// The phone told its level. The keys pressed before that count now: the level to show and to send.
    fn answered(&mut self, k: Kind, l: Level, now: Instant) -> Option<Level> {
        self.phone[k as usize] = Some((l, now));
        let steps: Vec<Step> = self.waiting.iter().filter(|w| w.0 == k).map(|w| w.1).collect();
        self.waiting.retain(|w| w.0 != k);
        steps.into_iter().fold(None, |_, s| self.press(k, s, now))
    }

    /// The phone's answer to the last level sent. It may have kept its own (a volume limit), so the keys' level no
    /// longer counts.
    fn settled(&mut self, k: Kind, l: Level, now: Instant) -> Option<Level> {
        self.mine[k as usize] = None;
        self.answered(k, l, now)
    }

    /// The phone did not answer or refused the level: nothing is known about it any more.
    fn failed(&mut self, k: Kind) {
        self.phone[k as usize] = None;
        self.mine[k as usize] = None;
        self.waiting.retain(|w| w.0 != k);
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
    pub fn press(&self, k: Kind, step: Step) -> Option<u32> {
        let l = self.levels.borrow_mut().press(k, step, Instant::now())?;
        self.show(k, l);
        Some(l.value)
    }

    /// A slider of Quick Settings was moved there.
    pub fn slid(&self, k: Kind, l: Level) {
        self.levels.borrow_mut().slid(k, l, Instant::now());
    }

    /// The phone told its level (`settled`: after it was asked to change it). The level to set when keys were
    /// pressed meanwhile.
    pub fn answered(&self, k: Kind, l: Level, settled: bool) -> Option<u32> {
        let next = {
            let mut levels = self.levels.borrow_mut();
            let now = Instant::now();
            if settled { levels.settled(k, l, now) } else { levels.answered(k, l, now) }
        };
        match next {
            Some(l) => self.show(k, l),
            // It took another level than the keys asked for: a bar that is still there says so.
            None if settled && self.is_on(k) => self.draw(k, l),
            None => {}
        }
        next.map(|l| l.value)
    }

    /// The level that counts now, the keys' own before the phone's.
    pub fn level(&self, k: Kind) -> Option<Level> {
        self.levels.borrow().level(k, Instant::now())
    }

    /// The phone did not tell its level or did not take the new one: a bar would be a guess.
    pub fn failed(&self, k: Kind) {
        self.levels.borrow_mut().failed(k);
        if self.is_on(k) {
            self.root.set_visible(false);
        }
    }

    fn is_on(&self, k: Kind) -> bool {
        self.root.is_visible() && self.kind.get() == Some(k)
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

    const UP: Step = Step::By { up: true };
    const DOWN: Step = Step::By { up: false };

    fn volume(value: u32) -> Level {
        Level { value, min: 0, max: 15 }
    }

    fn after(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn keys_move_the_level_before_the_phone_answers() {
        let t = Instant::now();
        let mut l = Levels::default();
        assert_eq!(l.press(Kind::Volume, UP, t), None);
        assert_eq!(l.press(Kind::Volume, UP, t), None);
        assert_eq!(l.answered(Kind::Volume, volume(5), t), Some(volume(7)), "both presses count");
        assert_eq!(l.press(Kind::Volume, UP, t), Some(volume(8)), "from where the key left it");
        // An answer from before does not pull it back.
        assert_eq!(l.answered(Kind::Volume, volume(6), after(t, 300)), None);
        assert_eq!(l.level(Kind::Volume, after(t, 300)), Some(volume(8)));
        assert_eq!(l.press(Kind::Volume, Step::Mute, t), Some(volume(0)));
        assert_eq!(l.press(Kind::Volume, Step::Mute, t), Some(volume(8)), "and back");
        assert_eq!(l.press(Kind::Brightness, UP, t), None, "each on its own");
    }

    #[test]
    fn an_old_answer_is_asked_for_again() {
        let t = Instant::now();
        let mut l = Levels::default();
        l.answered(Kind::Volume, volume(5), t);
        assert_eq!(l.level(Kind::Volume, after(t, 2_499)), Some(volume(5)));
        assert_eq!(l.press(Kind::Volume, UP, after(t, 2_500)), None, "somebody may have changed it on the phone");
        assert_eq!(l.answered(Kind::Volume, volume(9), after(t, 2_600)), Some(volume(10)));
        assert_eq!(l.press(Kind::Volume, UP, after(t, 5_099)), Some(volume(11)), "the key's own is recent");
    }

    #[test]
    fn the_phone_may_keep_its_own_level() {
        let t = Instant::now();
        let mut l = Levels::default();
        l.answered(Kind::Volume, volume(9), t);
        for _ in 0..3 {
            l.press(Kind::Volume, UP, t);
        }
        assert_eq!(l.level(Kind::Volume, t), Some(volume(12)));
        assert_eq!(l.settled(Kind::Volume, volume(9), t), None);
        assert_eq!(l.press(Kind::Volume, UP, t), Some(volume(10)), "on from what the phone has");
    }

    #[test]
    fn nothing_is_known_after_a_failure() {
        let t = Instant::now();
        let mut l = Levels::default();
        l.press(Kind::Volume, UP, t);
        l.press(Kind::Brightness, UP, t);
        l.failed(Kind::Volume);
        assert_eq!(l.answered(Kind::Volume, volume(5), t), None, "the press is not made up for later");
        assert_eq!(l.waiting, [(Kind::Brightness, UP)]);
        l.press(Kind::Volume, UP, t);
        l.failed(Kind::Volume);
        assert_eq!(l.level(Kind::Volume, t), None);
    }

    #[test]
    fn slider_and_keys_agree() {
        let t = Instant::now();
        let mut l = Levels::default();
        l.answered(Kind::Volume, volume(5), t);
        l.press(Kind::Volume, Step::Mute, t);
        l.slid(Kind::Volume, volume(11), after(t, 100));
        assert_eq!(l.press(Kind::Volume, DOWN, after(t, 200)), Some(volume(10)));
        l.slid(Kind::Volume, volume(0), after(t, 300));
        assert_eq!(l.press(Kind::Volume, Step::Mute, after(t, 400)), Some(volume(5)), "a third: the old level went with the slider");
        let mut l = Levels::default();
        l.slid(Kind::Brightness, Level { value: 40, min: 1, max: 255 }, t);
        assert_eq!(l.press(Kind::Brightness, UP, t).map(|l| l.value), Some(57), "also before the phone told it");
    }
}
