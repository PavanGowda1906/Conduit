//! Rotation lock, Turn Screen Off, Always on Top, Borderless Window, Game Mode and Flex Display on the
//! screen's card, with what each can do on this desktop.

use super::cards::Links;
use super::controller::Env;
use super::env::AppEnv;
use super::game_row::GameRow;
use super::parts::{hint, section, ChipList, SwitchRow};
use crate::scrcpy_ui::floating;
use crate::scrcpy_ui::mirror_prefs::ROTATIONS;
use crate::scrcpy_ui::prefs::MirrorSwitch;
use gtk::prelude::*;
use std::rc::Rc;

pub(super) const NEEDS_FULL: &str = "Needs the full view (USB, or full Wi-Fi)";

/// Who can keep a window above the others here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnTop {
    /// Hyprland is asked for it, for the phone's own window and for scrcpy's.
    Both,
    /// On X11 a window can ask by itself; GTK has no way to, scrcpy does.
    ScrcpyWindow,
    /// Wayland leaves it to the desktop.
    Nobody,
}

impl OnTop {
    fn here() -> OnTop {
        let x11 = || gtk::gdk::Display::default().is_some_and(|d| d.type_().name() == "GdkX11Display");
        if floating::is_hyprland() {
            OnTop::Both
        } else if x11() {
            OnTop::ScrcpyWindow
        } else {
            OnTop::Nobody
        }
    }

    fn words(self) -> &'static str {
        match self {
            OnTop::Both => "Float mirror window above other apps",
            OnTop::ScrcpyWindow => "Float mirror window above other apps. Here only a scrcpy window can do that",
            OnTop::Nobody => "This desktop lets no app do that. The window's own menu (Alt+Space) may have it",
        }
    }
}

const SCREEN_OFF: &str = "Phone screen dark while mirroring; it stays unlocked. Applies now if a mirror runs";
/// Conduit cannot reach the panel through scrcpy's own window.
const SCREEN_OFF_LATER: &str = "Phone screen dark while mirroring; it stays unlocked. A scrcpy window takes it from its next start";

pub(super) struct WindowRows {
    pub rotation_box: gtk::Box,
    rotation: ChipList,
    rotation_note: gtk::Label,
    screen_off: SwitchRow,
    rows: [(MirrorSwitch, SwitchRow, &'static str); 3],
    game: GameRow,
    links: Links,
    can_float: bool,
}

impl WindowRows {
    pub fn new(links: &Links) -> WindowRows {
        let l = links.clone();
        let rotation = ChipList::new("Rotation lock", move |i| {
            if let Some((r, _)) = ROTATIONS.get(i) {
                l.env.set_rotation_lock(*r);
                l.controller.follow();
                l.controller.apply_settings();
            }
        });
        let rotation_box = section("Rotation lock", &rotation.root);
        let rotation_note = hint(NEEDS_FULL);
        rotation_box.append(&rotation_note);
        let on_top = OnTop::here();
        let row = |s: MirrorSwitch, symbol: &str, title: &str, detail: &'static str| {
            let l = links.clone();
            let flip = move |on| {
                l.env.set_switch(s, on);
                l.controller.follow();
                l.controller.apply_settings();
            };
            (s, SwitchRow::new(symbol, title, detail, flip), detail)
        };
        let rows = [
            row(MirrorSwitch::AlwaysOnTop, "select_window", "Always on Top", on_top.words()),
            row(
                MirrorSwitch::Borderless,
                "crop_square",
                "Borderless Window",
                "Hide window title bar chrome of a scrcpy window. Conduit's own phone window never has one",
            ),
            row(MirrorSwitch::FlexDisplay, "fullscreen", "Flex Display", "Resizable virtual display mirror"),
        ];
        let c = Rc::clone(&links.controller);
        let screen_off = SwitchRow::new("mobile_off", "Turn Screen Off", SCREEN_OFF, move |off| c.set_screen_off(off));
        let (game, links) = (GameRow::new(links), links.clone());
        WindowRows {
            rotation_box, rotation, rotation_note, screen_off, rows, game, links, can_float: on_top != OnTop::Nobody,
        }
    }

    /// In the Mac's order.
    pub fn append_to(&self, group: &gtk::Box) {
        let [top, borderless, flex] = &self.rows;
        for r in [&self.screen_off, &top.1, &borderless.1, &self.game.row, &flex.1] {
            group.append(&r.root);
        }
    }

    /// `basic`: the view through the paired link, which shows the phone's own screen as it is.
    pub fn update(&self, env: &Rc<AppEnv>, basic: bool) {
        let external = env.external_running() || env.prefers_external();
        self.screen_off.set(self.links.controller.screen_off());
        self.screen_off.root.set_sensitive(!basic);
        self.screen_off.set_detail(if basic {
            NEEDS_FULL
        } else if external {
            SCREEN_OFF_LATER
        } else {
            SCREEN_OFF
        });
        self.game.update(&self.links, basic, external);
        let lock = env.rotation_lock();
        self.rotation.set(&ROTATIONS.map(|r| r.1), ROTATIONS.iter().position(|r| r.0 == lock));
        self.rotation.root.set_sensitive(!basic);
        self.rotation_note.set_visible(basic);
        for (s, row, detail) in &self.rows {
            row.set(env.switch(*s));
            row.root.set_sensitive(can_use(*s, self.can_float, basic));
            row.set_detail(if basic && *s == MirrorSwitch::FlexDisplay { NEEDS_FULL } else { detail });
        }
    }
}

/// The basic view has no virtual display; the windows' own switches count for the next window anyway.
fn can_use(s: MirrorSwitch, can_float: bool, basic: bool) -> bool {
    match s {
        MirrorSwitch::AlwaysOnTop => can_float,
        MirrorSwitch::FlexDisplay => !basic,
        _ => true,
    }
}

/// What a flexible display's view needs to know: the pane beside the pages keeps the phone's shape, a
/// window or a screen of its own is filled.
pub(super) fn flex_aspect(bare: bool, phone: f64, w: f64, h: f64) -> f64 {
    if bare && w >= 1.0 && h >= 1.0 { w / h } else { phone }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flex_display_fills_a_window_of_its_own() {
        assert_eq!(flex_aspect(true, 0.45, 1600.0, 800.0), 2.0);
        assert_eq!(flex_aspect(false, 0.45, 1600.0, 800.0), 0.45);
        assert_eq!(flex_aspect(true, 0.45, 0.0, 0.0), 0.45);
    }

    #[test]
    fn a_switch_can_be_used_only_where_it_does_something() {
        use MirrorSwitch::*;
        let can = |can_float, basic| [AlwaysOnTop, Borderless, FlexDisplay].map(|s| can_use(s, can_float, basic));
        assert_eq!(can(true, false), [true, true, true]);
        assert_eq!(can(false, false), [false, true, true]);
        assert_eq!(can(true, true), [true, true, false]);
    }

    #[test]
    fn a_desktop_that_cannot_float_windows_says_so() {
        assert!(OnTop::Nobody.words().contains("lets no app"));
        assert!(OnTop::Both.words() == "Float mirror window above other apps");
    }
}
