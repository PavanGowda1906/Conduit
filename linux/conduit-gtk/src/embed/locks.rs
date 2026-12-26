//! Keeps Caps Lock and Num Lock of the attached keyboard in step with this computer. Pure rules.
//!
//! The phone reports its keyboard's lights; where they differ, the lock key is tapped there. A phone that
//! reports nothing is taken to start with both off (Android does) and to follow every tap.

use conduit_mirror::keys::{Lights, CAPS_LOCK_USAGE, NUM_LOCK_USAGE};

/// Taps without the phone's lights following, before it is left alone.
const TRIES: u8 = 2;

#[derive(Debug, Default)]
pub struct Locks {
    phone: Lights,
    here: Option<Lights>,
    /// Taps since the last agreement: Caps, Num.
    tries: [u8; 2],
}

impl Locks {
    /// A new keyboard was attached.
    pub fn attached(&mut self) {
        self.phone = Lights::default();
        self.tries = [0; 2];
    }

    /// What the phone's keyboard shows.
    pub fn reported(&mut self, l: Lights) {
        self.phone = l;
    }

    /// A key went down on the phone, pressed by the user or by [`Locks::taps`].
    pub fn sent(&mut self, usage: u8) {
        match usage {
            CAPS_LOCK_USAGE => self.phone.caps = !self.phone.caps,
            NUM_LOCK_USAGE => self.phone.num = !self.phone.num,
            _ => {}
        }
    }

    /// The lock keys to tap so that the phone matches `here`.
    pub fn taps(&mut self, here: Lights) -> Vec<u8> {
        if self.here.replace(here) != Some(here) {
            self.tries = [0; 2];
        }
        let mut out = Vec::new();
        for (i, usage, differs) in [
            (0, CAPS_LOCK_USAGE, here.caps != self.phone.caps),
            (1, NUM_LOCK_USAGE, here.num != self.phone.num),
        ] {
            if !differs {
                self.tries[i] = 0;
            } else if self.tries[i] < TRIES {
                self.tries[i] += 1;
                self.sent(usage);
                out.push(usage);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn l(caps: bool, num: bool) -> Lights {
        Lights { num, caps }
    }

    #[test]
    fn a_new_keyboard_takes_the_state_of_this_computer() {
        let mut k = Locks::default();
        k.attached();
        assert_eq!(k.taps(l(false, false)), [0u8; 0]);
        assert_eq!(k.taps(l(true, true)), [CAPS_LOCK_USAGE, NUM_LOCK_USAGE]);
        assert!(k.taps(l(true, true)).is_empty(), "once");
        // The phone confirms it; the user turns Caps Lock off: both sides change by the same key.
        k.reported(l(true, true));
        k.sent(CAPS_LOCK_USAGE);
        assert!(k.taps(l(false, true)).is_empty());
        // Another connection starts from nothing.
        k.attached();
        assert_eq!(k.taps(l(false, true)), [NUM_LOCK_USAGE]);
    }

    #[test]
    fn what_the_phone_says_wins() {
        let mut k = Locks::default();
        // Num Lock was on there already.
        k.reported(l(false, true));
        assert_eq!(k.taps(l(false, false)), [NUM_LOCK_USAGE]);
        k.reported(l(false, false));
        assert!(k.taps(l(false, false)).is_empty());
    }

    #[test]
    fn a_phone_that_does_not_follow_is_left_alone() {
        let mut k = Locks::default();
        let mut taps = 0;
        for _ in 0..10 {
            taps += k.taps(l(true, false)).len();
            k.reported(l(false, false));
        }
        assert_eq!(taps, 2);
        // A change here is a new reason to try.
        assert!(k.taps(l(false, false)).is_empty());
        assert_eq!(k.taps(l(true, false)), [CAPS_LOCK_USAGE]);
    }
}
