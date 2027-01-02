//! What Home's quick controls say, and what one that can't be used yet is waiting for. No GTK.

use crate::scrcpy_ui::wireless::{Op, StatusInputs};
use crate::wireless_video::controller::Phase as Stream;

pub const ON: &str = "On, click to close";
pub const OPENING: &str = "Opening…";

/// The line under Phone screen and Phone camera. `wireless` is what the stream over the encrypted link does, while
/// there is one; `opening`: asked for, and there is no window yet.
pub fn stream_line(wireless: Option<Stream>, running: bool, opening: bool, idle: &'static str) -> &'static str {
    match wireless {
        Some(Stream::AwaitingConsent) => "Allow it on the phone",
        Some(Stream::Starting) => OPENING,
        Some(Stream::Reconnecting) => "Reconnecting…",
        Some(Stream::Streaming) => ON,
        Some(Stream::Idle) | None if opening => OPENING,
        Some(Stream::Idle) | None if running => ON,
        Some(Stream::Idle) | None => idle,
    }
}

/// What a control that goes through adb waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// On its way by itself.
    Soon,
    Cable,
    /// Screen over Wi-Fi is switched off here.
    TurnOn,
    /// Conduit on the phone is too old to do it over Wi-Fi.
    Update,
    /// This computer lacks something: what, and how to get it.
    Missing(String),
}

impl Need {
    /// What brings back adb, while neither the cable nor the bridge is there.
    pub fn of(s: &StatusInputs) -> Need {
        let working = matches!(s.busy, Some(Op::Enabling | Op::Arming | Op::Connecting));
        if working || (s.enabled && s.is_armed()) || (!s.supported && !s.peer_known) {
            Need::Soon
        } else if !s.supported {
            Need::Update
        } else if !s.enabled {
            if s.switched_off || s.arms_over_wifi() { Need::TurnOn } else { Need::Cable }
        } else if s.arms_over_wifi() {
            if s.user_disarmed && !s.needs_rearm() { Need::TurnOn } else { Need::Soon }
        } else {
            Need::Cable
        }
    }

    /// The next step, on the tile.
    pub fn line(&self) -> &'static str {
        match self {
            Need::Soon => "Almost ready…",
            Need::Cable => "Plug in the cable once",
            Need::TurnOn => "Screen over Wi-Fi is off",
            Need::Update => "Update Conduit on the phone",
            Need::Missing(_) => "Something is missing here",
        }
    }

    /// The whole of it, for a click on the tile: title and text.
    pub fn explain(&self, what: &str) -> (String, String) {
        let (title, text) = match self {
            Need::Soon => (
                format!("{what} is almost ready"),
                "Conduit is setting this up over Wi-Fi. If it takes longer than a minute, plug in the cable once.",
            ),
            Need::Cable => (
                format!("{what} needs the cable once"),
                "Plug the phone in and allow USB debugging if it asks. After that this also works over Wi-Fi.",
            ),
            Need::TurnOn => {
                (format!("{what} needs Screen over Wi-Fi"), "Turn on Screen over Wi-Fi in Settings, or plug in the cable.")
            }
            Need::Update => (
                "Conduit on the phone is too old".to_owned(),
                "Update Conduit on the phone to use this over Wi-Fi. With the cable it works as it is.",
            ),
            Need::Missing(why) => (format!("{what} can't start yet"), why.as_str()),
        };
        (title, text.to_owned())
    }

    /// One sentence above the tiles when `what` ("PC Mode, Screenshot and Ringer") all wait for this. `None`: it passes.
    pub fn notice(&self, what: &str) -> Option<String> {
        Some(match self {
            Need::Soon => return None,
            Need::Cable => format!(
                "{what} need the cable once. Plug the phone in and allow USB debugging if it asks; after that they also \
                 work over Wi-Fi."
            ),
            Need::TurnOn => format!("{what} need Screen over Wi-Fi, which is off, or the cable."),
            Need::Update => format!("{what} need a newer Conduit on the phone, or the cable."),
            Need::Missing(why) => format!("{what} can't be used yet. {why}"),
        })
    }

    /// Whether the next step is in Settings.
    pub fn in_settings(&self) -> bool {
        *self == Need::TurnOn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_is_said_only_when_the_window_is_there() {
        let line = |w, running, opening| stream_line(w, running, opening, "See and use it here");
        assert_eq!(line(None, false, false), "See and use it here");
        assert_eq!(line(None, true, true), OPENING);
        assert_eq!(line(None, true, false), ON);
        assert_eq!(line(Some(Stream::Starting), true, false), OPENING);
        assert_eq!(line(Some(Stream::AwaitingConsent), true, false), "Allow it on the phone");
        assert_eq!(line(Some(Stream::Streaming), true, false), ON);
    }

    fn wifi() -> StatusInputs {
        StatusInputs { tunnel_active: true, supported: true, peer_known: true, on_wifi: true, ..Default::default() }
    }

    #[test]
    fn a_waiting_tile_names_the_step_that_helps() {
        assert_eq!(Need::of(&wifi()), Need::Cable, "a phone that was never on the cable");
        let restarted = StatusInputs { enabled: true, remembered_port: true, ..wifi() };
        assert_eq!(Need::of(&restarted), Need::Cable);
        // Found over Wireless debugging: it comes back by itself.
        assert_eq!(Need::of(&StatusInputs { known_phone: true, ..restarted.clone() }), Need::Soon);
        assert_eq!(Need::of(&StatusInputs { cable_only: true, known_phone: true, ..restarted }), Need::Cable, "Android 9 and 10");
        assert_eq!(Need::of(&StatusInputs { switched_off: true, ..wifi() }), Need::TurnOn);
        assert_eq!(Need::of(&StatusInputs { enabled: true, known_phone: true, user_disarmed: true, ..wifi() }), Need::TurnOn);
        assert_eq!(Need::of(&StatusInputs { supported: false, ..wifi() }), Need::Update);
        for on_its_way in [
            StatusInputs { busy: Some(Op::Arming), ..wifi() },
            StatusInputs { enabled: true, armed_port: Some(5555), ..wifi() },
            StatusInputs { supported: false, peer_known: false, ..wifi() },
        ] {
            assert_eq!(Need::of(&on_its_way), Need::Soon);
        }
    }

    #[test]
    fn a_waiting_tile_says_it_in_five_words() {
        for n in [Need::Soon, Need::Cable, Need::TurnOn, Need::Update, Need::Missing("Install adb.".into())] {
            assert!(n.line().split_whitespace().count() <= 5, "{}", n.line());
            assert!(!n.explain("PC Mode").1.is_empty());
            assert_eq!(n.notice("PC Mode and Ringer").is_none(), n == Need::Soon);
        }
    }
}
