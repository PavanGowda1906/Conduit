//! What the phone's own screen shows while the full view runs (port of the pure part of
//! Helpers/PhoneFront.swift).
//!
//! Many home screens lock the phone when they are double-tapped: ArrowOS' and MIUI's do, and most have a
//! switch for it that only they can read. They act as soon as the second tap lands, so Conduit has to know
//! before it that the home screen is in front. [`crate::shell::watch_front`] says so, on every brand.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneFront {
    /// The home screen, with nothing over it.
    Home,
    /// An app or the shade.
    Other,
    /// An app that keeps its page off every other screen, as banks do. Android up to 11 shows it to the view anyway.
    Hidden,
    /// The lock screen, and it wants the PIN, password or pattern.
    AsksForPin,
    Asleep,
    /// Its home screen app put it to sleep, which Android tells from version 10 on.
    LockedByHome,
}

impl PhoneFront {
    /// A line from [`crate::shell::watch_front`]; `None` for every other line.
    pub fn parse(line: &str) -> Option<PhoneFront> {
        match line {
            "HOME" => Some(PhoneFront::Home),
            "AWAY" => Some(PhoneFront::Other),
            "HIDDEN" => Some(PhoneFront::Hidden),
            "LOCKED" => Some(PhoneFront::AsksForPin),
            "ASLEEP" => Some(PhoneFront::Asleep),
            "SLEPT" => Some(PhoneFront::LockedByHome),
            _ => None,
        }
    }

    pub fn is_asleep(self) -> bool {
        matches!(self, PhoneFront::Asleep | PhoneFront::LockedByHome)
    }
}

/// The answer of [`crate::shell::undo_home_lock`]: awake and open again.
pub fn is_open_again(answer: &str) -> bool {
    answer.trim() == "OPEN"
}

pub const ASLEEP: &str = "Your phone is asleep. Click its picture to wake it.";
pub const PIN: &str = "The phone wants its PIN or password. Type it here and press Enter. The picture may stay black meanwhile: newer \
                       phones hide that page.";
pub const HIDDEN: &str = "This app hides its page. Its picture stays black here, as the app wants it. Clicks and typing still arrive. To \
                          read the page, look at the phone.";
pub const LOCKED: &str = "The phone's home screen locked it. Click the picture to wake it.";
/// The first time.
pub const LOCKED_AND_WHY: &str = "The phone's home screen locked it. Click the picture to wake it. To darken only the screen, switch off \
                                  double-tap to lock in the home screen's settings.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_phone_says() {
        let all = ["HOME", "AWAY", "HIDDEN", "LOCKED", "ASLEEP", "SLEPT", "HOMER", ""].map(PhoneFront::parse);
        use PhoneFront::{Asleep, AsksForPin, Hidden, Home, LockedByHome, Other};
        assert_eq!(all, [Some(Home), Some(Other), Some(Hidden), Some(AsksForPin), Some(Asleep), Some(LockedByHome), None, None]);
        assert!(Asleep.is_asleep() && LockedByHome.is_asleep() && ![Home, Other, Hidden, AsksForPin].iter().any(|f| f.is_asleep()));
        assert!(is_open_again("OPEN\n") && !is_open_again(""));
    }
}
