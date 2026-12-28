//! What a double-tap on the phone's home screen means while the full view runs (port of the pure part
//! of Helpers/DoubleTap.swift). [`crate::shell`] has the scripts that run on the phone; the app's
//! `mirror::double_tap` keeps the setting.

use crate::names::is_valid_serial_no;

/// Something the user did to the phone's glass or to its picture in the mirror.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassEvent {
    /// Two quick taps on the home screen, checked by the phone.
    DoubleTap,
    /// The dark glass was double-tapped: the touch screen itself reports that as a wake key.
    Wake,
    MirrorDoubleClick,
    /// The home screen locked the phone, and Conduit opened it again: its panel is lit now.
    HomeLockUndone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    Darken,
    Light,
    /// Only if the phone says its home screen is in front ([`crate::shell::home_in_front`]).
    IfHome { turn_off: bool },
}

impl GlassEvent {
    /// A line from [`crate::shell::hold_double_tap`]; `None` for every other line.
    pub fn parse(line: &str) -> Option<GlassEvent> {
        match line {
            "TAP2" => Some(GlassEvent::DoubleTap),
            "WAKE" => Some(GlassEvent::Wake),
            _ => None,
        }
    }

    pub fn response(self, panel_off: bool) -> Option<Response> {
        match self {
            // Dark glass reports no touches, so it is lit even if Conduit believes otherwise: the power
            // button lights it without a word from scrcpy.
            GlassEvent::DoubleTap => Some(Response::Darken),
            GlassEvent::Wake => panel_off.then_some(Response::Light),
            GlassEvent::MirrorDoubleClick => Some(Response::IfHome { turn_off: !panel_off }),
            GlassEvent::HomeLockUndone => Some(if panel_off { Response::Light } else { Response::Darken }),
        }
    }
}

/// The answer of [`crate::shell::home_in_front`].
pub fn is_home(answer: &str) -> bool {
    answer.trim() == "HOME"
}

/// The answer of [`crate::shell::read_double_tap`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub serial_no: String,
    /// A double-tap on the home screen locks the phone. False too on phones without the setting.
    pub locks: bool,
}

impl Reading {
    pub fn parse(output: &str) -> Option<Reading> {
        let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        match lines[..] {
            [serial_no, setting] if is_valid_serial_no(serial_no) => {
                Some(Reading { serial_no: serial_no.to_owned(), locks: setting == "1" })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_gesture_does() {
        assert_eq!(GlassEvent::parse("TAP2"), Some(GlassEvent::DoubleTap));
        assert_eq!(GlassEvent::parse("WAKE"), Some(GlassEvent::Wake));
        assert_eq!(GlassEvent::parse("Error: no touch screen"), None);
        // On the glass: the phone has checked that home is in front. Dark glass reports no touches, so this
        // one is lit whatever Conduit believes (the power button lights it silently).
        assert_eq!(GlassEvent::DoubleTap.response(false), Some(Response::Darken));
        assert_eq!(GlassEvent::DoubleTap.response(true), Some(Response::Darken));
        assert_eq!(GlassEvent::Wake.response(true), Some(Response::Light));
        assert_eq!(GlassEvent::Wake.response(false), None);
        // In the mirror: both ways, only on the home screen (a double-click in an app is the app's).
        for off in [false, true] {
            let expected = Response::IfHome { turn_off: !off };
            assert_eq!(GlassEvent::MirrorDoubleClick.response(off), Some(expected));
        }
    }

    #[test]
    fn readings() {
        let reading = |locks| Some(Reading { serial_no: "ABC123".into(), locks });
        assert_eq!(Reading::parse("ABC123\n1\n"), reading(true));
        assert_eq!(Reading::parse("ABC123\nnull\n"), reading(false));
        assert_eq!(Reading::parse("ABC123"), None);
        assert_eq!(Reading::parse("error: device offline\n"), None);
    }
}
