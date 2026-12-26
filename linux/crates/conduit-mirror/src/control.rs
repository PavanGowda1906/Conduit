//! Control messages (computer to phone), byte for byte what the server's `ControlMessageReader` expects.
//! All integers are big-endian. Pure: no I/O.

use std::borrow::Cow;

use zeroize::Zeroizing;

/// Longest text one [`ControlMessage::Text`] carries, in UTF-8 bytes.
pub const TEXT_MAX_BYTES: usize = 300;
/// Longest clipboard text, in UTF-8 bytes; longer text is cut on a character boundary.
pub const CLIPBOARD_MAX_BYTES: usize = (1 << 18) - 14;
/// Longest [`ControlMessage::StartApp`] name and UHID report limits.
const TINY_MAX_BYTES: usize = 255;
const UHID_NAME_MAX_BYTES: usize = 127;

/// `KeyEvent.ACTION_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyAction {
    Down = 0,
    Up = 1,
}

/// `MotionEvent.ACTION_*`. The server turns Down and Up into the pointer variants for further fingers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TouchAction {
    Down = 0,
    Up = 1,
    Move = 2,
    Cancel = 3,
    /// The mouse moved with no button held.
    HoverMove = 7,
    HoverEnter = 9,
    HoverExit = 10,
}

/// `MotionEvent.BUTTON_*` bits, for both the button that changed and the buttons held.
pub mod button {
    pub const NONE: u32 = 0;
    pub const PRIMARY: u32 = 1;
    pub const SECONDARY: u32 = 1 << 1;
    pub const TERTIARY: u32 = 1 << 2;
    pub const BACK: u32 = 1 << 3;
    pub const FORWARD: u32 = 1 << 4;
}

/// Which pointer a touch belongs to. The server treats [`PointerId::MOUSE`] as a real mouse while hovering or
/// when a button other than the primary one is involved, and as a finger otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PointerId(pub u64);

impl PointerId {
    pub const MOUSE: PointerId = PointerId(u64::MAX);
    /// A mouse that should always act as a finger.
    pub const GENERIC_FINGER: PointerId = PointerId(u64::MAX - 1);
    /// The second finger of a pinch made with one mouse.
    pub const VIRTUAL_FINGER: PointerId = PointerId(u64::MAX - 2);

    /// A finger on a touch screen. `n` is any stable number for the touch sequence.
    pub fn finger(n: u32) -> PointerId {
        PointerId(u64::from(n))
    }
}

/// A point in the current picture. `width` and `height` must be the picture's size as last reported by
/// [`crate::MirrorSink::video_size`]: the server drops events made for another size (the phone just rotated).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub x: i32,
    pub y: i32,
    pub width: u16,
    pub height: u16,
}

/// What [`ControlMessage::GetClipboard`] presses first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKey {
    None = 0,
    Copy = 1,
    Cut = 2,
}

/// One message to the phone. `Debug` never prints text, key codes or reports.
#[derive(Clone, PartialEq)]
pub enum ControlMessage {
    Key { action: KeyAction, keycode: u32, repeat: u32, meta: u32 },
    /// Typed text. Only characters on Android's virtual keyboard (with dead-key accents) arrive; use
    /// [`ControlMessage::SetClipboard`] with `paste` for anything else.
    Text(Zeroizing<String>),
    Touch {
        action: TouchAction,
        pointer: PointerId,
        position: Position,
        /// 0.0 to 1.0.
        pressure: f32,
        /// The [`button`] that changed, for mouse Down and Up.
        action_button: u32,
        /// The [`button`]s held after this event.
        buttons: u32,
    },
    /// Wheel or touchpad scrolling in wheel notches, fractions included, clamped to -16.0..=16.0.
    /// Positive `h` scrolls right and positive `v` scrolls up.
    Scroll { position: Position, h: f32, v: f32, buttons: u32 },
    /// Back while the screen is on; the power key while it is off.
    BackOrScreenOn(KeyAction),
    ExpandNotifications,
    ExpandSettings,
    CollapsePanels,
    GetClipboard(CopyKey),
    /// Sets the phone clipboard and optionally presses Paste. A non-zero `sequence` is acknowledged through
    /// [`crate::MirrorSink::clipboard_ack`].
    SetClipboard { sequence: u64, text: Zeroizing<String>, paste: bool },
    /// Panel power only: with `false` the phone keeps running and mirroring with a dark screen.
    DisplayPower(bool),
    Rotate,
    /// Android picks a key layout by `vendor` and `product`; 0 is any device.
    UhidCreate { id: u16, vendor: u16, product: u16, name: Cow<'static, str>, descriptor: Cow<'static, [u8]> },
    UhidInput { id: u16, report: Zeroizing<Vec<u8>> },
    UhidDestroy { id: u16 },
    KeyboardSettings,
    /// A package name, `+package` to restart it, or `?name` to search by label.
    StartApp(String),
    /// Asks for a fresh stream that starts with a key frame.
    ResetVideo,
    /// The camera's light. Only for a camera; the server stops on it for any other source.
    CameraTorch(bool),
    /// Flexible virtual displays only; the server stops on it for any other source.
    ResizeDisplay { width: u16, height: u16 },
}

impl ControlMessage {
    /// Type byte on the wire.
    fn kind(&self) -> u8 {
        match self {
            ControlMessage::Key { .. } => 0,
            ControlMessage::Text(_) => 1,
            ControlMessage::Touch { .. } => 2,
            ControlMessage::Scroll { .. } => 3,
            ControlMessage::BackOrScreenOn(_) => 4,
            ControlMessage::ExpandNotifications => 5,
            ControlMessage::ExpandSettings => 6,
            ControlMessage::CollapsePanels => 7,
            ControlMessage::GetClipboard(_) => 8,
            ControlMessage::SetClipboard { .. } => 9,
            ControlMessage::DisplayPower(_) => 10,
            ControlMessage::Rotate => 11,
            ControlMessage::UhidCreate { .. } => 12,
            ControlMessage::UhidInput { .. } => 13,
            ControlMessage::UhidDestroy { .. } => 14,
            ControlMessage::KeyboardSettings => 15,
            ControlMessage::StartApp(_) => 16,
            ControlMessage::ResetVideo => 17,
            ControlMessage::CameraTorch(_) => 18,
            ControlMessage::ResizeDisplay { .. } => 21,
        }
    }

    /// Pointer motion: only the newest one matters while the link is busy.
    pub fn is_motion(&self) -> bool {
        matches!(self, ControlMessage::Touch { action: TouchAction::Move | TouchAction::HoverMove, .. })
    }

    /// Appends the message's wire form to `out`.
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.push(self.kind());
        match self {
            ControlMessage::Key { action, keycode, repeat, meta } => {
                out.push(*action as u8);
                out.extend_from_slice(&keycode.to_be_bytes());
                out.extend_from_slice(&repeat.to_be_bytes());
                out.extend_from_slice(&meta.to_be_bytes());
            }
            ControlMessage::Text(text) => put_string(out, truncated(text, TEXT_MAX_BYTES)),
            ControlMessage::Touch { action, pointer, position, pressure, action_button, buttons } => {
                out.push(*action as u8);
                out.extend_from_slice(&pointer.0.to_be_bytes());
                put_position(out, position);
                out.extend_from_slice(&unsigned_fixed(*pressure).to_be_bytes());
                out.extend_from_slice(&action_button.to_be_bytes());
                out.extend_from_slice(&buttons.to_be_bytes());
            }
            ControlMessage::Scroll { position, h, v, buttons } => {
                put_position(out, position);
                out.extend_from_slice(&signed_fixed(h / SCROLL_RANGE).to_be_bytes());
                out.extend_from_slice(&signed_fixed(v / SCROLL_RANGE).to_be_bytes());
                out.extend_from_slice(&buttons.to_be_bytes());
            }
            ControlMessage::BackOrScreenOn(action) => out.push(*action as u8),
            ControlMessage::GetClipboard(key) => out.push(*key as u8),
            ControlMessage::SetClipboard { sequence, text, paste } => {
                out.extend_from_slice(&sequence.to_be_bytes());
                out.push(u8::from(*paste));
                put_string(out, truncated(text, CLIPBOARD_MAX_BYTES));
            }
            ControlMessage::DisplayPower(on) | ControlMessage::CameraTorch(on) => out.push(u8::from(*on)),
            ControlMessage::UhidCreate { id, vendor, product, name, descriptor } => {
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&vendor.to_be_bytes());
                out.extend_from_slice(&product.to_be_bytes());
                put_tiny(out, truncated(name, UHID_NAME_MAX_BYTES));
                put_bytes16(out, descriptor);
            }
            ControlMessage::UhidInput { id, report } => {
                out.extend_from_slice(&id.to_be_bytes());
                put_bytes16(out, report);
            }
            ControlMessage::UhidDestroy { id } => out.extend_from_slice(&id.to_be_bytes()),
            ControlMessage::StartApp(name) => put_tiny(out, truncated(name, TINY_MAX_BYTES)),
            ControlMessage::ResizeDisplay { width, height } => {
                out.extend_from_slice(&width.to_be_bytes());
                out.extend_from_slice(&height.to_be_bytes());
            }
            ControlMessage::ExpandNotifications
            | ControlMessage::ExpandSettings
            | ControlMessage::CollapsePanels
            | ControlMessage::Rotate
            | ControlMessage::KeyboardSettings
            | ControlMessage::ResetVideo => {}
        }
    }

    /// Bytes [`ControlMessage::encode_into`] appends at most (exact for everything but cut text).
    pub(crate) fn size_hint(&self) -> usize {
        match self {
            ControlMessage::Text(t) => 5 + t.len(),
            ControlMessage::SetClipboard { text, .. } => 14 + text.len(),
            ControlMessage::UhidCreate { name, descriptor, .. } => 10 + name.len() + descriptor.len(),
            ControlMessage::UhidInput { report, .. } => 5 + report.len(),
            ControlMessage::StartApp(n) => 2 + n.len(),
            _ => 32,
        }
    }

    pub fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(self.size_hint()));
        self.encode_into(&mut out);
        out
    }
}

impl std::fmt::Debug for ControlMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ControlMessage(type {}, about {} bytes)", self.kind(), self.size_hint())
    }
}

/// Scroll values are sent as a fraction of this many notches.
const SCROLL_RANGE: f32 = 16.0;

/// 0.0..=1.0 as 16-bit fixed point, with 0xffff meaning exactly 1.
fn unsigned_fixed(v: f32) -> u16 {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    // In range after the clamp and `min`; the cast truncates like the reference encoder.
    (v * 65_536.0).min(65_535.0) as u16
}

/// -1.0..=1.0 as signed 16-bit fixed point, with 0x7fff meaning exactly 1.
fn signed_fixed(v: f32) -> i16 {
    let v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
    (v * 32_768.0).min(32_767.0) as i16
}

fn put_position(out: &mut Vec<u8>, p: &Position) {
    out.extend_from_slice(&p.x.to_be_bytes());
    out.extend_from_slice(&p.y.to_be_bytes());
    out.extend_from_slice(&p.width.to_be_bytes());
    out.extend_from_slice(&p.height.to_be_bytes());
}

fn put_string(out: &mut Vec<u8>, s: &str) {
    // The callers cut `s` far below u32::MAX.
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn put_tiny(out: &mut Vec<u8>, s: &str) {
    out.push(s.len() as u8);
    out.extend_from_slice(s.as_bytes());
}

fn put_bytes16(out: &mut Vec<u8>, b: &[u8]) {
    let b = &b[..b.len().min(usize::from(u16::MAX))];
    out.extend_from_slice(&(b.len() as u16).to_be_bytes());
    out.extend_from_slice(b);
}

/// The longest prefix of `s` that fits in `max` bytes without splitting a character.
pub(crate) fn truncated(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(m: ControlMessage) -> Vec<u8> {
        m.encode().to_vec()
    }

    fn text(s: &str) -> Zeroizing<String> {
        Zeroizing::new(s.to_owned())
    }

    const POS: Position = Position { x: 260, y: 1026, width: 1080, height: 1920 };
    const POS_BYTES: [u8; 12] = [0, 0, 1, 4, 0, 0, 4, 2, 4, 0x38, 7, 0x80];

    #[test]
    fn keycode() {
        // action u8, keycode i32, repeat i32, metaState i32
        let m = ControlMessage::Key { action: KeyAction::Up, keycode: 66, repeat: 5, meta: 0x41 };
        assert_eq!(enc(m), [0, 1, 0, 0, 0, 0x42, 0, 0, 0, 5, 0, 0, 0, 0x41]);
    }

    #[test]
    fn text_is_length_prefixed_and_cut_on_a_character() {
        assert_eq!(enc(ControlMessage::Text(text("hé"))), [1, 0, 0, 0, 3, b'h', 0xc3, 0xa9]);
        let long = format!("{}é", "a".repeat(299));
        let b = enc(ControlMessage::Text(text(&long)));
        assert_eq!(b[..5], [1, 0, 0, 1, 0x2b]);
        assert_eq!(b.len(), 5 + 299);
    }

    #[test]
    fn touch() {
        // action u8, pointerId i64, position (i32 i32 u16 u16), pressure u16, actionButton i32, buttons i32
        let m = ControlMessage::Touch {
            action: TouchAction::Down,
            pointer: PointerId(0x1234_5678_8765_4321),
            position: Position { x: 100, y: 200, width: 1080, height: 1920 },
            pressure: 1.0,
            action_button: button::PRIMARY,
            buttons: button::PRIMARY,
        };
        let want = [
            2, 0, 0x12, 0x34, 0x56, 0x78, 0x87, 0x65, 0x43, 0x21, 0, 0, 0, 0x64, 0, 0, 0, 0xc8, 4, 0x38, 7, 0x80, 0xff,
            0xff, 0, 0, 0, 1, 0, 0, 0, 1,
        ];
        assert_eq!(enc(m), want);
    }

    #[test]
    fn mouse_pointer_actions_and_buttons() {
        let m = ControlMessage::Touch {
            action: TouchAction::HoverMove,
            pointer: PointerId::MOUSE,
            position: POS,
            pressure: 0.5,
            action_button: button::SECONDARY,
            buttons: button::SECONDARY | button::FORWARD,
        };
        let b = enc(m);
        assert_eq!(b[..2], [2, 7]);
        assert_eq!(b[2..10], [0xff; 8]);
        assert_eq!(b[10..22], POS_BYTES);
        assert_eq!(b[22..24], [0x80, 0]);
        assert_eq!(b[24..], [0, 0, 0, 2, 0, 0, 0, 0x12]);
        assert_eq!(PointerId::GENERIC_FINGER.0 as i64, -2);
        assert_eq!(PointerId::VIRTUAL_FINGER.0 as i64, -3);
        let actions = [TouchAction::Move, TouchAction::Cancel, TouchAction::HoverEnter, TouchAction::HoverExit];
        assert_eq!(actions.map(|a| a as u8), [2, 3, 9, 10]);
    }

    #[test]
    fn negative_coordinates_survive() {
        let mut p = POS;
        p.x = -1;
        let m = ControlMessage::Scroll { position: p, h: 0.0, v: 0.0, buttons: 0 };
        assert_eq!(enc(m)[1..5], [0xff; 4]);
    }

    #[test]
    fn scroll_is_precise_and_clamped() {
        let scroll = |h, v| enc(ControlMessage::Scroll { position: POS, h, v, buttons: 1 });
        let b = scroll(16.0, -16.0);
        assert_eq!(b[0], 3);
        assert_eq!(b[1..13], POS_BYTES);
        assert_eq!(b[13..], [0x7f, 0xff, 0x80, 0, 0, 0, 0, 1]);
        assert_eq!(scroll(99.0, -99.0)[13..17], [0x7f, 0xff, 0x80, 0]);
        // One notch is 1/16 of the range; a touchpad's twentieth of a notch is still non-zero.
        assert_eq!(scroll(1.0, 0.05)[13..17], [0x08, 0x00, 0x00, 0x66]);
        assert_eq!(scroll(f32::NAN, f32::INFINITY)[13..17], [0, 0, 0, 0]);
    }

    #[test]
    fn clipboard() {
        // sequence i64, paste i8, text (i32 length)
        let m = ControlMessage::SetClipboard { sequence: 0x0102_0304_0506_0708, text: text("hi"), paste: true };
        assert_eq!(enc(m), [9, 1, 2, 3, 4, 5, 6, 7, 8, 1, 0, 0, 0, 2, b'h', b'i']);
        let big = ControlMessage::SetClipboard { sequence: 0, text: text(&"x".repeat(1 << 19)), paste: false };
        assert_eq!(enc(big).len(), 1 << 18);
        assert_eq!(enc(ControlMessage::GetClipboard(CopyKey::Copy)), [8, 1]);
        assert_eq!(enc(ControlMessage::GetClipboard(CopyKey::Cut)), [8, 2]);
        assert_eq!(enc(ControlMessage::GetClipboard(CopyKey::None)), [8, 0]);
    }

    #[test]
    fn uhid() {
        // id u16, vendor u16, product u16, name (u8 length), descriptor (u16 length)
        let (vendor, product) = (0x045e, 0x028e);
        let m = ControlMessage::UhidCreate { id: 1, vendor, product, name: "K".into(), descriptor: vec![5, 1].into() };
        assert_eq!(enc(m), [12, 0, 1, 0x04, 0x5e, 0x02, 0x8e, 1, b'K', 0, 2, 5, 1]);
        let m = ControlMessage::UhidInput { id: 2, report: Zeroizing::new(vec![9, 8]) };
        assert_eq!(enc(m), [13, 0, 2, 0, 2, 9, 8]);
        assert_eq!(enc(ControlMessage::UhidDestroy { id: 0x0102 }), [14, 1, 2]);
    }

    #[test]
    fn short_messages() {
        assert_eq!(enc(ControlMessage::BackOrScreenOn(KeyAction::Down)), [4, 0]);
        assert_eq!(enc(ControlMessage::ExpandNotifications), [5]);
        assert_eq!(enc(ControlMessage::ExpandSettings), [6]);
        assert_eq!(enc(ControlMessage::CollapsePanels), [7]);
        assert_eq!(enc(ControlMessage::DisplayPower(false)), [10, 0]);
        assert_eq!(enc(ControlMessage::DisplayPower(true)), [10, 1]);
        assert_eq!(enc(ControlMessage::Rotate), [11]);
        assert_eq!(enc(ControlMessage::KeyboardSettings), [15]);
        assert_eq!(enc(ControlMessage::StartApp("a.b".into())), [16, 3, b'a', b'.', b'b']);
        assert_eq!(enc(ControlMessage::ResetVideo), [17]);
        assert_eq!(enc(ControlMessage::CameraTorch(true)), [18, 1]);
        assert_eq!(enc(ControlMessage::ResizeDisplay { width: 1920, height: 1080 }), [21, 7, 0x80, 4, 0x38]);
    }

    #[test]
    fn debug_hides_what_was_typed() {
        let s = format!("{:?}", ControlMessage::Text(text("secret")));
        assert!(!s.contains("secret"));
        let k = format!("{:?}", ControlMessage::Key { action: KeyAction::Down, keycode: 4242, repeat: 0, meta: 0 });
        assert!(!k.contains("4242"));
    }
}
