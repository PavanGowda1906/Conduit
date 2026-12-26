//! This computer's keyboard layout next to the phone's. An attached keyboard sends positions, so both must
//! be the same for the right letters to appear. Pure rules, and one reader of the GDK keymap.

use conduit_scrcpy::keyboard_layout::PhoneLayout;
use gtk::gdk;
use gtk::prelude::*;

/// What this computer's keys print without Shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub kind: Kind,
    /// Also the punctuation is where the US layout has it.
    pub us: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Qwerty,
    Qwertz,
    Azerty,
    Dvorak,
    Colemak,
    /// Not Latin, or not known here.
    Other,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Qwerty => "QWERTY",
            Kind::Qwertz => "QWERTZ",
            Kind::Azerty => "AZERTY",
            Kind::Dvorak => "Dvorak",
            Kind::Colemak => "Colemak",
            Kind::Other => "another alphabet",
        }
    }
}

/// evdev codes of the keys that tell layouts apart, and what the US layout prints there.
const ROW: [(u32, char); 6] = [(16, 'q'), (17, 'w'), (18, 'e'), (19, 'r'), (20, 't'), (21, 'y')];
const PUNCTUATION: [(u32, char); 9] =
    [(12, '-'), (13, '='), (26, '['), (27, ']'), (39, ';'), (40, '\''), (41, '`'), (51, ','), (53, '/')];

/// `prints` gives the unshifted character of an evdev key.
pub fn of(prints: impl Fn(u32) -> Option<char>) -> Layout {
    let row: String = ROW.iter().map(|(k, _)| prints(*k).unwrap_or(' ')).collect();
    let kind = match row.as_str() {
        "qwerty" => Kind::Qwerty,
        "qwertz" => Kind::Qwertz,
        "azerty" => Kind::Azerty,
        "',.pyf" => Kind::Dvorak,
        "qwfpgj" | "qwfpbj" => Kind::Colemak,
        _ => Kind::Other,
    };
    Layout { kind, us: kind == Kind::Qwerty && PUNCTUATION.iter().all(|(k, c)| prints(*k) == Some(*c)) }
}

/// The layout number `group` of the desktop's keymap (a key event says which one is in use); `None` when the
/// desktop doesn't tell.
pub fn here(display: &gdk::Display, group: u32) -> Option<Layout> {
    let prints = |evdev: u32| {
        let keys = display.map_keycode(evdev + 8)?;
        let mut plain = keys.iter().filter(|(k, _)| k.level() == 0);
        let group = i32::try_from(group).unwrap_or(0);
        let (_, key) = plain.clone().find(|(k, _)| k.group() == group).or_else(|| plain.next())?;
        key.to_unicode()
    };
    ROW.iter().any(|(k, _)| prints(*k).is_some()).then(|| of(prints))
}

/// One sentence when typing would give other characters on the phone; `None` when it fits, or nobody knows.
pub fn mismatch(here: Layout, phone: &PhoneLayout) -> Option<String> {
    let kind = match phone.kind.as_str() {
        // Nothing chosen: Android's built-in US layout.
        "" if phone.language.is_empty() => Kind::Qwerty,
        "qwerty" | "extended" => Kind::Qwerty,
        "qwertz" => Kind::Qwertz,
        "azerty" => Kind::Azerty,
        "dvorak" => Kind::Dvorak,
        "colemak" => Kind::Colemak,
        _ => return None,
    };
    let us_there = kind == Kind::Qwerty && (phone.language.is_empty() || phone.language == "en-US");
    if here.kind != kind {
        return Some(match here.kind {
            Kind::Other => format!("The phone reads this keyboard as {}; this computer types another alphabet.", kind.title()),
            k => format!("The phone reads this keyboard as {}, this computer as {}.", kind.title(), k.title()),
        });
    }
    (kind == Kind::Qwerty && us_there && !here.us)
        .then(|| "The phone reads this keyboard as US; some signs are on other keys here.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us(k: u32) -> Option<char> {
        ROW.iter().chain(&PUNCTUATION).find(|(e, _)| *e == k).map(|(_, c)| *c)
    }

    fn row(letters: &'static str) -> impl Fn(u32) -> Option<char> {
        move |k| k.checked_sub(16).and_then(|i| letters.chars().nth(i as usize)).or_else(|| us(k))
    }

    fn phone(language: &str, kind: &str) -> PhoneLayout {
        PhoneLayout { language: language.into(), kind: kind.into() }
    }

    #[test]
    fn layouts_are_known_by_their_top_row() {
        assert_eq!(of(us), Layout { kind: Kind::Qwerty, us: true });
        assert_eq!(of(row("qwertz")).kind, Kind::Qwertz);
        assert_eq!(of(row("azerty")).kind, Kind::Azerty);
        assert_eq!(of(row("',.pyf")).kind, Kind::Dvorak);
        assert_eq!(of(row("йцукен")).kind, Kind::Other);
        assert_eq!(of(|_| None).kind, Kind::Other);
        // Spanish: QWERTY with other signs.
        assert_eq!(of(|k| if k == 39 { Some('ñ') } else { us(k) }), Layout { kind: Kind::Qwerty, us: false });
    }

    #[test]
    fn only_a_real_difference_is_told() {
        let english = of(us);
        let german = of(row("qwertz"));
        let spanish = Layout { kind: Kind::Qwerty, us: false };
        assert_eq!(mismatch(english, &phone("en-US", "qwerty")), None);
        assert_eq!(mismatch(english, &phone("", "")), None);
        assert_eq!(mismatch(german, &phone("de", "qwertz")), None);
        assert!(mismatch(german, &phone("", "")).is_some_and(|m| m.contains("QWERTZ") && m.contains("QWERTY")));
        assert!(mismatch(english, &phone("fr", "azerty")).is_some_and(|m| m.contains("AZERTY")));
        assert!(mismatch(spanish, &phone("en-US", "qwerty")).is_some());
        assert_eq!(mismatch(spanish, &phone("es-ES", "qwerty")), None);
        assert_eq!(mismatch(german, &phone("tr", "turkish_f")), None, "nobody knows");
        assert!(mismatch(of(row("йцукен")), &phone("", "")).is_some());
    }
}
