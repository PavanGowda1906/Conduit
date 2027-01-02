//! What can be done with a running call besides answering and ending it: mute, hold, keypad and where its sound goes.
//! `telemetry.call` and `call.control` (`device`) stay as they are; a phone from before this answers `404` and never
//! sends the push.
//!
//! ```text
//! CallControls   can u8 (1 mute, 2 hold, 4 keypad, 8 route) | needs_allowing bool | is_muted bool | is_on_hold bool |
//!                route u8 (one bit; 0: unknown) | routes u8 (1 earpiece, 2 Bluetooth, 4 headset, 8 speaker)
//! CallCommand    code u8 | value u8:  0 mute (0/1) | 1 hold (0/1) | 2 key (ASCII 0-9 * #) | 3 route (one bit)
//!
//! call.controls  (empty)      -> CallControls   (nothing in `can` while there is no call)
//! call.command   CallCommand                    (409: no call, or it can't do that; 403: calls are off on the phone)
//!
//! PUSH telemetry.call_controls CallControls     (while a call is up, on a change)
//! ```
//!
//! Never a number or a name.

use crate::error::ProtocolError;
use crate::wire::Reader;

pub const METHOD_CALL_CONTROLS: &str = "call.controls";
pub const METHOD_CALL_COMMAND: &str = "call.command";
pub const TOPIC_TELEMETRY_CALL_CONTROLS: &str = "telemetry.call_controls";

const CAN_MUTE: u8 = 1;
const CAN_HOLD: u8 = 2;
const CAN_KEYPAD: u8 = 4;
const CAN_ROUTE: u8 = 8;

/// Where the call is heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallRoute {
    /// Held to the ear.
    Earpiece,
    Bluetooth,
    /// With a wire.
    Headset,
    Speaker,
}

impl CallRoute {
    pub const ALL: [Self; 4] = [Self::Earpiece, Self::Bluetooth, Self::Headset, Self::Speaker];

    fn bit(self) -> u8 {
        match self {
            Self::Earpiece => 1,
            Self::Bluetooth => 2,
            Self::Headset => 4,
            Self::Speaker => 8,
        }
    }

    fn from_bit(bit: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.bit() == bit)
    }
}

/// What the phone lets the computer do with the call right now, and how it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallControls {
    pub can_mute: bool,
    pub can_hold: bool,
    pub can_keypad: bool,
    pub can_route: bool,
    /// This Android has more to offer once the computer has allowed it over adb (Android 12 and newer).
    pub needs_allowing: bool,
    pub is_muted: bool,
    pub is_on_hold: bool,
    pub route: Option<CallRoute>,
    /// The places there are now.
    pub routes: Vec<CallRoute>,
}

impl CallControls {
    pub fn encode(&self) -> Vec<u8> {
        let can = [(self.can_mute, CAN_MUTE), (self.can_hold, CAN_HOLD), (self.can_keypad, CAN_KEYPAD), (self.can_route, CAN_ROUTE)];
        let mut out = vec![can.iter().filter(|(on, _)| *on).fold(0, |all, (_, bit)| all | bit)];
        out.extend([self.needs_allowing, self.is_muted, self.is_on_hold].map(u8::from));
        out.push(self.route.map_or(0, CallRoute::bit));
        out.push(self.routes.iter().fold(0, |all, r| all | r.bit()));
        out
    }

    /// Bits and places a newer phone may add are left out.
    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let can = r.u8()?;
        let (needs_allowing, is_muted, is_on_hold) = (r.bool()?, r.bool()?, r.bool()?);
        let (route, routes) = (r.u8()?, r.u8()?);
        r.finish_lenient();
        Ok(Self {
            can_mute: can & CAN_MUTE != 0,
            can_hold: can & CAN_HOLD != 0,
            can_keypad: can & CAN_KEYPAD != 0,
            can_route: can & CAN_ROUTE != 0,
            needs_allowing,
            is_muted,
            is_on_hold,
            route: CallRoute::from_bit(route),
            routes: CallRoute::ALL.into_iter().filter(|r| routes & r.bit() != 0).collect(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCommand {
    Mute(bool),
    Hold(bool),
    Key(char),
    Route(CallRoute),
}

impl CallCommand {
    pub fn encode(self) -> Result<Vec<u8>, ProtocolError> {
        Ok(match self {
            Self::Mute(on) => vec![0, on.into()],
            Self::Hold(on) => vec![1, on.into()],
            Self::Key(key) => vec![2, Self::key_code(key).ok_or(ProtocolError::Malformed("not a key of a phone"))?],
            Self::Route(to) => vec![3, to.bit()],
        })
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let (code, value) = (r.u8()?, r.u8()?);
        r.finish()?;
        let flag = || match value {
            0 | 1 => Ok(value == 1),
            _ => Err(ProtocolError::Malformed("bool")),
        };
        match code {
            0 => flag().map(Self::Mute),
            1 => flag().map(Self::Hold),
            2 => Some(char::from(value)).filter(|k| Self::key_code(*k).is_some()).map(Self::Key).ok_or(ProtocolError::Malformed("key")),
            3 => CallRoute::from_bit(value).map(Self::Route).ok_or(ProtocolError::Malformed("route")),
            _ => Err(ProtocolError::Malformed("call command")),
        }
    }

    fn key_code(key: char) -> Option<u8> {
        matches!(key, '0'..='9' | '*' | '#').then_some(key as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `testdata/calls.hex`: one `name hex` per line, the same file the Kotlin codec test reads.
    fn golden(name: &str) -> String {
        include_str!("../testdata/calls.hex")
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(' '))
            .unwrap_or_else(|| panic!("no {name}"))
            .to_owned()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn sample() -> CallControls {
        CallControls {
            can_mute: true,
            can_hold: true,
            can_keypad: true,
            can_route: true,
            needs_allowing: false,
            is_muted: true,
            is_on_hold: false,
            route: Some(CallRoute::Speaker),
            routes: vec![CallRoute::Earpiece, CallRoute::Bluetooth, CallRoute::Speaker],
        }
    }

    #[test]
    fn golden_bytes_match_the_phone() {
        assert_eq!(hex(&sample().encode()), golden("controls"));
        let bare = CallControls { can_mute: true, needs_allowing: true, ..CallControls::default() };
        assert_eq!(hex(&bare.encode()), golden("bare"));
        for (name, command) in [
            ("mute", CallCommand::Mute(true)),
            ("unhold", CallCommand::Hold(false)),
            ("key", CallCommand::Key('#')),
            ("route", CallCommand::Route(CallRoute::Bluetooth)),
        ] {
            let bytes = command.encode().unwrap();
            assert_eq!(hex(&bytes), golden(name), "{name}");
            assert_eq!(CallCommand::decode(&bytes).unwrap(), command);
        }
    }

    #[test]
    fn a_newer_phone_may_say_more() {
        let mut bytes = sample().encode();
        bytes[0] |= 0x40;
        bytes[5] |= 0x10;
        bytes.push(7);
        assert_eq!(CallControls::decode(&bytes).unwrap(), sample());
        // Sound that goes somewhere this version doesn't know.
        bytes[4] = 0x10;
        assert_eq!(CallControls::decode(&bytes).unwrap().route, None);
        assert!(CallControls::decode(&bytes[..5]).is_err());
    }

    #[test]
    fn only_what_a_phone_knows_is_sent() {
        for key in ['a', '+', ' ', '٣', '\0'] {
            assert!(CallCommand::Key(key).encode().is_err(), "{key:?}");
        }
        for bad in [&[2, b'a'][..], &[0, 2], &[3, 0], &[3, 3], &[4, 0], &[0], &[0, 1, 0]] {
            assert!(CallCommand::decode(bad).is_err(), "{bad:?}");
        }
    }
}
