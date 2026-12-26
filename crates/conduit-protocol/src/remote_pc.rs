//! Remote control of the computer from the phone ("Remote PC").
//!
//! The phone stays the server of the control tunnel, so the two directions use the frames each
//! side already sends:
//!
//! ```text
//! phone -> computer (PUSH, stream 0)
//!   remotepc.input    version u8 (=1) | count u8 (1..=64) | event * count
//!     event = kind u8 | fields
//!       1 Move     dx i16 | dy i16                 relative pointer motion, desktop pixels
//!       2 MoveTo   x u16 | y u16                   absolute, fraction of the shared screen (0..=65535)
//!       3 Button   button u8 | action u8           button 1 left, 2 right, 3 middle; action 0 up, 1 down, 2 click
//!       4 Scroll   dx i16 | dy i16                 1/120 of a wheel notch; +dy scrolls down, +dx right
//!       5 Key      code u16 | action u8 | mods u8  Linux evdev KEY_* code; action 0 up, 1 down, 2 tap;
//!                                                  mods (held around a tap) 1 Ctrl, 2 Shift, 4 Alt, 8 Super
//!       6 Text     text str (<= 1024 bytes)        printable text, '\n' and '\t' allowed
//!       7 Media    action u8                       1 play/pause, 2 next, 3 previous, 4 volume up,
//!                                                  5 volume down, 6 mute, 7 stop
//!       8 Power    action u8                       1 lock the screen
//!   remotepc.control  action u8 [| max_edge u16 | fps u8 | quality u8 when action = 3]
//!                     1 Open (phone opened the remote screen; the computer answers with a status)
//!                     2 Close, 3 ViewStart, 4 ViewStop
//!
//! computer -> phone (RPC)
//!   remotepc.status   enabled bool | controlling bool | caps u16 | backend str(64) | detail str(256) -> (empty)
//!   remotepc.frame    seq u32 | width u16 | height u16 | jpeg blob (<= 4 MiB)               -> (empty)
//!                     410 Gone: the phone is no longer showing the screen (stop sending)
//! ```
//!
//! The computer applies input only while its user turned on "Allow this phone to control this
//! computer". Typed text and key codes are keystrokes, so `Debug` output never shows them.

use crate::error::ProtocolError;
use crate::wire::{put_bytes, put_string, Reader};
use std::fmt;

pub const TOPIC_REMOTE_PC_INPUT: &str = "remotepc.input";
pub const TOPIC_REMOTE_PC_CONTROL: &str = "remotepc.control";
pub const METHOD_REMOTE_PC_STATUS: &str = "remotepc.status";
pub const METHOD_REMOTE_PC_FRAME: &str = "remotepc.frame";

/// The phone stopped showing the screen; the computer stops its frame loop.
pub const STATUS_GONE: u16 = 410;

pub const INPUT_VERSION: u8 = 1;
pub const MAX_EVENTS_PER_BATCH: usize = 64;
pub const MAX_TEXT_BYTES: usize = 1024;
pub const MAX_BACKEND_LEN: usize = 64;
pub const MAX_DETAIL_LEN: usize = 256;
pub const MAX_FRAME_JPEG_BYTES: usize = 4 * 1024 * 1024;
/// Bounds for the shared screen the phone may ask for.
pub const MIN_VIEW_EDGE: u16 = 240;
pub const MAX_VIEW_EDGE: u16 = 2560;
pub const MAX_VIEW_FPS: u8 = 15;

/// Capability bits in [`RemotePcStatus::caps`].
pub mod caps {
    pub const POINTER: u16 = 1;
    pub const KEYBOARD: u16 = 2;
    /// Any Unicode text (not just what the US layout can type).
    pub const UNICODE_TEXT: u16 = 4;
    pub const ABSOLUTE_POINTER: u16 = 8;
    pub const SCREEN_VIEW: u16 = 16;
    pub const MEDIA: u16 = 32;
    pub const LOCK: u16 = 64;
    /// The computer is a Mac. It reads Ctrl as Command and Super as Control, so the usual shortcuts work;
    /// the phone only has to label its keys accordingly.
    pub const MAC_KEYS: u16 = 128;
}

/// Modifier bits for [`RemoteInput::Key`].
pub mod mods {
    pub const CTRL: u8 = 1;
    pub const SHIFT: u8 = 2;
    pub const ALT: u8 = 4;
    pub const SUPER: u8 = 8;
    pub const ALL: u8 = CTRL | SHIFT | ALT | SUPER;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

impl PointerButton {
    fn code(self) -> u8 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Middle => 3,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        match c {
            1 => Ok(Self::Left),
            2 => Ok(Self::Right),
            3 => Ok(Self::Middle),
            _ => Err(ProtocolError::Malformed("unknown pointer button")),
        }
    }
}

/// Press, release, or both (a click / a key tap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressAction {
    Up,
    Down,
    Tap,
}

impl PressAction {
    fn code(self) -> u8 {
        match self {
            Self::Up => 0,
            Self::Down => 1,
            Self::Tap => 2,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        match c {
            0 => Ok(Self::Up),
            1 => Ok(Self::Down),
            2 => Ok(Self::Tap),
            _ => Err(ProtocolError::Malformed("unknown press action")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
    Stop,
}

impl MediaAction {
    fn code(self) -> u8 {
        match self {
            Self::PlayPause => 1,
            Self::Next => 2,
            Self::Previous => 3,
            Self::VolumeUp => 4,
            Self::VolumeDown => 5,
            Self::Mute => 6,
            Self::Stop => 7,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        Ok(match c {
            1 => Self::PlayPause,
            2 => Self::Next,
            3 => Self::Previous,
            4 => Self::VolumeUp,
            5 => Self::VolumeDown,
            6 => Self::Mute,
            7 => Self::Stop,
            _ => return Err(ProtocolError::Malformed("unknown media action")),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
}

impl PowerAction {
    fn code(self) -> u8 {
        match self {
            Self::Lock => 1,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        match c {
            1 => Ok(Self::Lock),
            _ => Err(ProtocolError::Malformed("unknown power action")),
        }
    }
}

/// One input event from the phone.
#[derive(Clone, PartialEq, Eq)]
pub enum RemoteInput {
    Move { dx: i16, dy: i16 },
    MoveTo { x: u16, y: u16 },
    Button { button: PointerButton, action: PressAction },
    Scroll { dx: i16, dy: i16 },
    Key { code: u16, action: PressAction, mods: u8 },
    Text(String),
    Media(MediaAction),
    Power(PowerAction),
}

impl fmt::Debug for RemoteInput {
    // Keystrokes and text can be passwords: only the event kind and sizes are shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Move { dx, dy } => write!(f, "Move({dx}, {dy})"),
            Self::MoveTo { x, y } => write!(f, "MoveTo({x}, {y})"),
            Self::Button { button, action } => write!(f, "Button({button:?}, {action:?})"),
            Self::Scroll { dx, dy } => write!(f, "Scroll({dx}, {dy})"),
            Self::Key { action, .. } => write!(f, "Key(<redacted>, {action:?})"),
            Self::Text(t) => write!(f, "Text(<{} bytes>)", t.len()),
            Self::Media(a) => write!(f, "Media({a:?})"),
            Self::Power(a) => write!(f, "Power({a:?})"),
        }
    }
}

/// Text the computer will type: printable characters plus newline and tab.
pub fn is_typeable_text(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_TEXT_BYTES && s.chars().all(|c| c == '\n' || c == '\t' || !c.is_control())
}

/// Encodes a `remotepc.input` body.
pub fn encode_input_batch(events: &[RemoteInput]) -> Result<Vec<u8>, ProtocolError> {
    if events.is_empty() || events.len() > MAX_EVENTS_PER_BATCH {
        return Err(ProtocolError::Malformed("event count out of range"));
    }
    let mut out = Vec::with_capacity(2 + events.len() * 6);
    out.push(INPUT_VERSION);
    out.push(events.len() as u8);
    for e in events {
        match e {
            RemoteInput::Move { dx, dy } => {
                out.push(1);
                out.extend_from_slice(&dx.to_le_bytes());
                out.extend_from_slice(&dy.to_le_bytes());
            }
            RemoteInput::MoveTo { x, y } => {
                out.push(2);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            RemoteInput::Button { button, action } => {
                out.extend_from_slice(&[3, button.code(), action.code()]);
            }
            RemoteInput::Scroll { dx, dy } => {
                out.push(4);
                out.extend_from_slice(&dx.to_le_bytes());
                out.extend_from_slice(&dy.to_le_bytes());
            }
            RemoteInput::Key { code, action, mods } => {
                if mods & !mods::ALL != 0 {
                    return Err(ProtocolError::Malformed("unknown modifier bits"));
                }
                out.push(5);
                out.extend_from_slice(&code.to_le_bytes());
                out.extend_from_slice(&[action.code(), *mods]);
            }
            RemoteInput::Text(t) => {
                if !is_typeable_text(t) {
                    return Err(ProtocolError::Malformed("text not typeable"));
                }
                out.push(6);
                put_string(&mut out, t, MAX_TEXT_BYTES)?;
            }
            RemoteInput::Media(a) => out.extend_from_slice(&[7, a.code()]),
            RemoteInput::Power(a) => out.extend_from_slice(&[8, a.code()]),
        }
    }
    Ok(out)
}

/// Decodes a `remotepc.input` body. One malformed event rejects the whole batch.
pub fn decode_input_batch(body: &[u8]) -> Result<Vec<RemoteInput>, ProtocolError> {
    let mut r = Reader::new(body);
    let version = r.u8()?;
    if version != INPUT_VERSION {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    let count = usize::from(r.u8()?);
    if count == 0 || count > MAX_EVENTS_PER_BATCH {
        return Err(ProtocolError::Malformed("event count out of range"));
    }
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let e = match r.u8()? {
            1 => RemoteInput::Move { dx: r.i16()?, dy: r.i16()? },
            2 => RemoteInput::MoveTo { x: r.u16()?, y: r.u16()? },
            3 => RemoteInput::Button {
                button: PointerButton::from_code(r.u8()?)?,
                action: PressAction::from_code(r.u8()?)?,
            },
            4 => RemoteInput::Scroll { dx: r.i16()?, dy: r.i16()? },
            5 => {
                let code = r.u16()?;
                let action = PressAction::from_code(r.u8()?)?;
                let m = r.u8()?;
                if m & !mods::ALL != 0 {
                    return Err(ProtocolError::Malformed("unknown modifier bits"));
                }
                RemoteInput::Key { code, action, mods: m }
            }
            6 => {
                let t = r.string(MAX_TEXT_BYTES)?;
                if !is_typeable_text(&t) {
                    return Err(ProtocolError::Malformed("text not typeable"));
                }
                RemoteInput::Text(t)
            }
            7 => RemoteInput::Media(MediaAction::from_code(r.u8()?)?),
            8 => RemoteInput::Power(PowerAction::from_code(r.u8()?)?),
            _ => return Err(ProtocolError::Malformed("unknown input event")),
        };
        events.push(e);
    }
    r.finish_lenient();
    Ok(events)
}

/// What the phone asks for with `remotepc.control`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteControl {
    Open,
    Close,
    /// Share the screen: longest edge in pixels, frames per second, JPEG quality (1..=100).
    ViewStart { max_edge: u16, fps: u8, quality: u8 },
    ViewStop,
}

impl RemoteControl {
    pub fn encode(&self) -> Vec<u8> {
        match *self {
            Self::Open => vec![1],
            Self::Close => vec![2],
            Self::ViewStart { max_edge, fps, quality } => {
                let mut v = vec![3];
                v.extend_from_slice(&max_edge.to_le_bytes());
                v.extend_from_slice(&[fps, quality]);
                v
            }
            Self::ViewStop => vec![4],
        }
    }

    /// Decodes and clamps the view request into the supported range.
    pub fn decode(body: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(body);
        let c = match r.u8()? {
            1 => Self::Open,
            2 => Self::Close,
            3 => {
                let max_edge = r.u16()?.clamp(MIN_VIEW_EDGE, MAX_VIEW_EDGE);
                let fps = r.u8()?.clamp(1, MAX_VIEW_FPS);
                let quality = r.u8()?.clamp(1, 100);
                Self::ViewStart { max_edge, fps, quality }
            }
            4 => Self::ViewStop,
            _ => return Err(ProtocolError::Malformed("unknown remote control action")),
        };
        r.finish_lenient();
        Ok(c)
    }
}

/// The computer's side of the session, sent with `remotepc.status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePcStatus {
    /// The user allowed this phone to control the computer.
    pub enabled: bool,
    /// The phone is controlling it right now (the computer shows an indicator).
    pub controlling: bool,
    pub caps: u16,
    /// Short name of the input backend, for example "Wayland virtual input".
    pub backend: String,
    /// Honest one-line guidance when something is missing; empty otherwise.
    pub detail: String,
}

impl RemotePcStatus {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(8 + self.backend.len() + self.detail.len());
        out.push(u8::from(self.enabled));
        out.push(u8::from(self.controlling));
        out.extend_from_slice(&self.caps.to_le_bytes());
        put_string(&mut out, &self.backend, MAX_BACKEND_LEN)?;
        put_string(&mut out, &self.detail, MAX_DETAIL_LEN)?;
        Ok(out)
    }

    pub fn decode(body: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(body);
        let s = Self {
            enabled: r.bool()?,
            controlling: r.bool()?,
            caps: r.u16()?,
            backend: r.string(MAX_BACKEND_LEN)?,
            detail: r.string(MAX_DETAIL_LEN)?,
        };
        r.finish_lenient();
        Ok(s)
    }
}

/// One shared-screen frame (`remotepc.frame`).
#[derive(Clone, PartialEq, Eq)]
pub struct ScreenFrame {
    pub seq: u32,
    pub width: u16,
    pub height: u16,
    pub jpeg: Vec<u8>,
}

impl fmt::Debug for ScreenFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenFrame")
            .field("seq", &self.seq)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("jpeg_len", &self.jpeg.len())
            .finish()
    }
}

impl ScreenFrame {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if !crate::handoff::is_jpeg(&self.jpeg) {
            return Err(ProtocolError::Malformed("frame is not a JPEG"));
        }
        let mut out = Vec::with_capacity(12 + self.jpeg.len());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        put_bytes(&mut out, &self.jpeg, MAX_FRAME_JPEG_BYTES)?;
        Ok(out)
    }

    pub fn decode(body: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(body);
        let seq = r.u32()?;
        let width = r.u16()?;
        let height = r.u16()?;
        let jpeg = r.bytes(MAX_FRAME_JPEG_BYTES)?.to_vec();
        if width == 0 || height == 0 || !crate::handoff::is_jpeg(&jpeg) {
            return Err(ProtocolError::Malformed("bad screen frame"));
        }
        r.finish_lenient();
        Ok(Self { seq, width, height, jpeg })
    }
}

/// Reads the pixel size from a baseline or progressive JPEG's SOF marker.
pub fn jpeg_dimensions(jpeg: &[u8]) -> Option<(u16, u16)> {
    if !crate::handoff::is_jpeg(jpeg) {
        return None;
    }
    let mut i = 2;
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xFF {
            return None;
        }
        let marker = jpeg[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        let is_sof = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            if i + 9 > jpeg.len() {
                return None;
            }
            let h = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]);
            let w = u16::from_be_bytes([jpeg[i + 7], jpeg[i + 8]]);
            return (w > 0 && h > 0).then_some((w, h));
        }
        if len < 2 {
            return None;
        }
        i += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Shared with `RemotePcWireTest.kt`.
    fn sample() -> Vec<RemoteInput> {
        vec![
            RemoteInput::Move { dx: -3, dy: 7 },
            RemoteInput::MoveTo { x: 32768, y: 65535 },
            RemoteInput::Button { button: PointerButton::Right, action: PressAction::Tap },
            RemoteInput::Scroll { dx: 0, dy: -120 },
            RemoteInput::Key { code: 46, action: PressAction::Tap, mods: mods::CTRL },
            RemoteInput::Text("hé\n".into()),
            RemoteInput::Media(MediaAction::PlayPause),
            RemoteInput::Power(PowerAction::Lock),
        ]
    }

    #[test]
    fn input_batch_matches_golden_and_round_trips() {
        let enc = encode_input_batch(&sample()).expect("encode");
        let golden = include_str!("../testdata/remote_pc_input.hex").trim();
        assert_eq!(hex(&enc), golden);
        assert_eq!(decode_input_batch(&enc).expect("decode"), sample());
    }

    #[test]
    fn input_batch_rejects_bad_input() {
        assert!(encode_input_batch(&[]).is_err());
        assert!(encode_input_batch(&vec![RemoteInput::Move { dx: 1, dy: 1 }; 65]).is_err());
        assert!(encode_input_batch(&[RemoteInput::Text("\u{7}".into())]).is_err());
        assert!(encode_input_batch(&[RemoteInput::Key { code: 1, action: PressAction::Tap, mods: 0x10 }]).is_err());
        assert_eq!(decode_input_batch(&[2, 1, 7, 1]), Err(ProtocolError::UnsupportedVersion(2)));
        assert!(decode_input_batch(&[1, 0]).is_err());
        assert!(decode_input_batch(&[1, 1, 9]).is_err());
        assert!(decode_input_batch(&[1, 1, 3, 4, 2]).is_err());
        assert!(decode_input_batch(&[1, 2, 7, 1]).is_err(), "truncated batch");
        // Control characters inside text are rejected on decode too.
        assert!(decode_input_batch(&[1, 1, 6, 1, 0, 0x1b]).is_err());
        // A newer peer's trailing bytes are ignored.
        assert_eq!(decode_input_batch(&[1, 1, 7, 2, 0xAA]).expect("lenient"), vec![RemoteInput::Media(MediaAction::Next)]);
    }

    #[test]
    fn debug_never_shows_keystrokes() {
        let d = format!("{:?}", sample());
        assert!(!d.contains("hé") && !d.contains("46"));
        assert!(d.contains("Text(<4 bytes>)"));
    }

    #[test]
    fn control_round_trips_and_clamps() {
        for c in [RemoteControl::Open, RemoteControl::Close, RemoteControl::ViewStop] {
            assert_eq!(RemoteControl::decode(&c.encode()), Ok(c));
        }
        let v = RemoteControl::ViewStart { max_edge: 1280, fps: 5, quality: 70 };
        assert_eq!(hex(&v.encode()), "0300050546");
        assert_eq!(RemoteControl::decode(&v.encode()), Ok(v));
        let wild = RemoteControl::ViewStart { max_edge: 10, fps: 200, quality: 0 }.encode();
        assert_eq!(
            RemoteControl::decode(&wild),
            Ok(RemoteControl::ViewStart { max_edge: MIN_VIEW_EDGE, fps: MAX_VIEW_FPS, quality: 1 })
        );
        assert!(RemoteControl::decode(&[9]).is_err());
        assert!(RemoteControl::decode(&[3, 0]).is_err());
    }

    #[test]
    fn status_round_trips() {
        let s = RemotePcStatus {
            enabled: true,
            controlling: false,
            caps: caps::POINTER | caps::KEYBOARD,
            backend: "Wayland virtual input".into(),
            detail: String::new(),
        };
        let enc = s.encode().expect("encode");
        assert_eq!(&enc[..4], &[1, 0, 3, 0]);
        assert_eq!(RemotePcStatus::decode(&enc), Ok(s));
        assert!(RemotePcStatus::decode(&[2, 0, 0, 0, 0, 0, 0, 0]).is_err());
        let long = RemotePcStatus { detail: "x".repeat(MAX_DETAIL_LEN + 1), ..RemotePcStatus::decode(&enc).expect("ok") };
        assert!(long.encode().is_err());
    }

    fn tiny_jpeg(w: u16, h: u16) -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46];
        j.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        j.extend_from_slice(&h.to_be_bytes());
        j.extend_from_slice(&w.to_be_bytes());
        j.extend_from_slice(&[0x01, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
        j
    }

    #[test]
    fn frame_round_trips_and_needs_a_jpeg() {
        let f = ScreenFrame { seq: 9, width: 640, height: 360, jpeg: tiny_jpeg(640, 360) };
        let enc = f.encode().expect("encode");
        assert_eq!(ScreenFrame::decode(&enc), Ok(f.clone()));
        assert!(!format!("{f:?}").contains("216"), "no bytes in Debug");
        let bad = ScreenFrame { jpeg: vec![1, 2, 3], ..f.clone() };
        assert!(bad.encode().is_err());
        let zero = ScreenFrame { width: 0, ..f };
        assert!(ScreenFrame::decode(&zero.encode().expect("encode")).is_err());
    }

    #[test]
    fn jpeg_dimensions_reads_sof() {
        assert_eq!(jpeg_dimensions(&tiny_jpeg(1920, 1080)), Some((1920, 1080)));
        assert_eq!(jpeg_dimensions(&[0xFF, 0xD8, 0xFF]), None);
        assert_eq!(jpeg_dimensions(b"not a jpeg"), None);
    }

    #[test]
    fn typeable_text() {
        assert!(is_typeable_text("Hello, wörld!\tok\n"));
        assert!(!is_typeable_text(""));
        assert!(!is_typeable_text("a\u{8}"));
        assert!(!is_typeable_text(&"a".repeat(MAX_TEXT_BYTES + 1)));
    }
}
