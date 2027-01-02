//! The Game mode switch among the Mirror's switches (the Mac's `GameModeRow` and the rules of its
//! `ScrcpyInput.swift`). Conduit's own phone window locks the pointer while it runs, so unlike on the Mac a
//! running mirror goes on.

use super::cards::Links;
use super::controller::Env;
use super::page;
use super::parts::SwitchRow;
use crate::embed::game::{self, Game};
use crate::scrcpy_ui::prefs::MirrorSwitch;
use gtk::prelude::*;
use std::rc::Rc;

/// Android ties a mouse and keyboard of this kind to a separate display from this version on (Android 15).
const SEPARATE_DISPLAY_SDK: u32 = 35;
const FOR_GAMES: &str =
    "For games that take a mouse and keyboard; many take only touch or a controller. Both act as if plugged into the phone, and the pointer is locked in the window";
const HOW_TO_LEAVE: &str = "Press the Super key to free the pointer. Click the picture to go on.";

/// What the row depends on.
#[derive(Debug, Clone, Default, PartialEq)]
struct Facts {
    on: bool,
    /// Why this desktop cannot lock the pointer.
    missing: Option<String>,
    /// Flex display is on: the mirror shows a display of its own.
    flex: bool,
    phone_sdk: Option<u32>,
    basic: bool,
    /// The mirror is or will be a window of scrcpy's own.
    external: bool,
}

/// Why a mirror with these options would open without it.
fn problem(flex: bool, phone_sdk: Option<u32>) -> Option<&'static str> {
    (flex && phone_sdk.is_some_and(|v| v < SEPARATE_DISPLAY_SDK))
        .then_some("Game mode with Flex display needs Android 15 or newer.")
}

/// The line under the name, and whether the switch does anything here.
fn words(f: &Facts) -> (String, bool) {
    if let Some(why) = &f.missing {
        return (why.clone(), f.on);
    }
    if f.basic {
        return (super::window_rows::NEEDS_FULL.into(), f.on);
    }
    if f.external {
        return ("Works in Conduit's own phone window, not in a separate window".into(), f.on);
    }
    if !f.on {
        return (FOR_GAMES.into(), true);
    }
    let line = match problem(f.flex, f.phone_sdk) {
        Some(why) => why.to_owned(),
        None => format!("{HOW_TO_LEAVE} {} ends Game mode.", game::shortcut_text()),
    };
    (line, true)
}

fn current() -> Option<Rc<Game>> {
    page::existing().map(|p| Rc::clone(p.game()))
}

pub(super) struct GameRow {
    pub row: SwitchRow,
}

impl GameRow {
    pub fn new(links: &Links) -> GameRow {
        let l = links.clone();
        let flip = move |on: bool| {
            let Some(g) = current() else { return };
            let why = problem(l.env.switch(MirrorSwitch::FlexDisplay), g.phone_sdk()).filter(|_| on);
            match why {
                Some(why) => l.env.notice(&format!("Game mode is unavailable. {why}")),
                None => g.switch(on),
            }
            l.controller.follow();
        };
        GameRow { row: SwitchRow::new("sports_esports", "Game mode", FOR_GAMES, flip) }
    }

    /// `external`: the mirror is or will be a window of scrcpy's own.
    pub fn update(&self, links: &Links, basic: bool, external: bool) {
        let Some(g) = current() else { return };
        let (line, can) = words(&Facts {
            on: g.is_wished(),
            missing: g.missing(),
            flex: links.env.switch(MirrorSwitch::FlexDisplay),
            phone_sdk: g.phone_sdk(),
            basic,
            external,
        });
        self.row.set(g.is_wished());
        self.row.set_detail(&line);
        self.row.root.set_sensitive(can);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `separateDisplaySdk` cases of the Mac's ScrcpyInputTests.
    #[test]
    fn a_display_of_its_own_needs_android_15() {
        assert_eq!(problem(true, Some(34)), Some("Game mode with Flex display needs Android 15 or newer."));
        assert_eq!(problem(true, Some(35)), None);
        assert_eq!(problem(true, None), None, "not known yet");
        assert_eq!(problem(false, Some(30)), None, "the phone's own screen");
    }

    #[test]
    fn the_row_explains_what_is_on() {
        let off = Facts::default();
        assert_eq!(words(&off), (FOR_GAMES.to_owned(), true));
        let on = Facts { on: true, ..Facts::default() };
        assert_eq!(
            words(&on).0,
            "Press the Super key to free the pointer. Click the picture to go on. Ctrl+Alt+G ends Game mode."
        );
        let old = Facts { flex: true, phone_sdk: Some(33), ..on.clone() };
        assert!(words(&old).0.contains("needs Android 15"));
    }

    #[test]
    fn where_it_cannot_work_it_can_only_be_switched_off() {
        for f in [
            Facts { missing: Some("This desktop can't lock the mouse pointer for an app.".into()), ..Facts::default() },
            Facts { basic: true, ..Facts::default() },
            Facts { external: true, ..Facts::default() },
        ] {
            assert!(!words(&f).1, "{f:?}");
            assert!(words(&Facts { on: true, ..f }).1);
        }
    }
}
