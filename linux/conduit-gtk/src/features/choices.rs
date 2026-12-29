//! The on/off choices that can be changed outside Settings too: the tray menu and PC Mode's Quick
//! Settings. Titles are the ones in Settings.

use crate::ui::Ctx;
use conduit_platform::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    ClipboardSync,
    PhotoPopups,
    AutoCopy,
    FloatingAlerts,
    HideSensitive,
}

impl Choice {
    /// In the order of the menu.
    pub const ALL: [Choice; 5] =
        [Choice::ClipboardSync, Choice::PhotoPopups, Choice::AutoCopy, Choice::FloatingAlerts, Choice::HideSensitive];

    pub fn title(self) -> &'static str {
        match self {
            Choice::ClipboardSync => "Shared clipboard",
            Choice::PhotoPopups => "Photos and screenshots",
            Choice::AutoCopy => "Copy photos and screenshots by itself",
            Choice::FloatingAlerts => "Floating alerts",
            Choice::HideSensitive => "Hide sensitive apps",
        }
    }

    pub fn is_on(self, s: &Settings) -> bool {
        match self {
            Choice::ClipboardSync => s.clipboard_autosync,
            Choice::PhotoPopups => s.screenshot_popups,
            Choice::AutoCopy => s.auto_copy_screenshots,
            Choice::FloatingAlerts => s.floating_alerts,
            Choice::HideSensitive => s.hide_sensitive_apps,
        }
    }

    fn set(self, s: &mut Settings, on: bool) {
        *match self {
            Choice::ClipboardSync => &mut s.clipboard_autosync,
            Choice::PhotoPopups => &mut s.screenshot_popups,
            Choice::AutoCopy => &mut s.auto_copy_screenshots,
            Choice::FloatingAlerts => &mut s.floating_alerts,
            Choice::HideSensitive => &mut s.hide_sensitive_apps,
        } = on;
    }
}

/// Turns `c` the other way. The running client follows the saved settings (`session`).
pub fn toggle(ctx: &Ctx, c: Choice) {
    let on = !c.is_on(&ctx.settings.borrow());
    if c == Choice::ClipboardSync {
        return crate::session::set_clipboard_autosync(ctx, on);
    }
    ctx.update_settings(move |s| c.set(s, on));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_choice_is_its_own_setting() {
        for c in Choice::ALL {
            let before = Settings::default();
            let mut s = before.clone();
            c.set(&mut s, !c.is_on(&before));
            for other in Choice::ALL {
                assert_eq!(other.is_on(&s) != other.is_on(&before), other == c, "{c:?} and {other:?}");
            }
        }
    }
}
