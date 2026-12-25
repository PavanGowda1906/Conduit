//! Virtual USB HID devices the server creates on the phone through `/dev/uhid`: a boot-style keyboard, a
//! wheel mouse and gamepads. Pure report building; the layouts follow the HID 1.11 specification's own
//! examples, and the gamepad's the one scrcpy uses, which Android knows as an Xbox 360 controller.
//!
//! The wheel counts whole notches; parts of one add up here. A finer wheel needs a HID Resolution
//! Multiplier, which Linux switches on with a request that the scrcpy server never answers.

use zeroize::Zeroizing;

use crate::control::ControlMessage;

pub(crate) const KEYBOARD_ID: u16 = 1;
pub(crate) const MOUSE_ID: u16 = 2;
/// The first of [`MAX_GAMEPADS`] ids.
pub(crate) const GAMEPAD_ID: u16 = 3;
/// Controllers one phone gets at most.
pub const MAX_GAMEPADS: u8 = 4;
/// What the phone lists the attached keyboard as.
pub const KEYBOARD_NAME: &str = "Conduit Keyboard";

/// Highest key usage the keyboard declares: up to and including the international keys and Ex Sel.
pub(crate) const MAX_KEY_USAGE: u8 = 0xa4;
/// Left Control to Right GUI are bits in the modifier byte.
const MODIFIERS: std::ops::RangeInclusive<u8> = 0xe0..=0xe7;
const KEY_SLOTS: usize = 6;
/// Reported in every slot while more keys are down than fit.
const ROLL_OVER: u8 = 0x01;

#[rustfmt::skip]
static KEYBOARD_DESCRIPTOR: [u8; 62] = [
    0x05, 0x01,                   // Usage Page (Generic Desktop)
    0x09, 0x06,                   // Usage (Keyboard)
    0xa1, 0x01,                   // Collection (Application)
    0x05, 0x07,                   //   Usage Page (Keyboard)
    0x19, 0xe0, 0x29, 0xe7,       //   Usages: Left Control .. Right GUI
    0x15, 0x00, 0x25, 0x01,       //   Logical 0 .. 1
    0x75, 0x01, 0x95, 0x08,       //   8 fields of 1 bit
    0x81, 0x02,                   //   Input (variable): modifiers
    0x75, 0x08, 0x95, 0x01,       //   1 field of 8 bits
    0x81, 0x01,                   //   Input (constant): reserved
    0x05, 0x08,                   //   Usage Page (LEDs)
    0x19, 0x01, 0x29, 0x05,       //   Usages: Num Lock .. Kana
    0x75, 0x01, 0x95, 0x05,       //   5 fields of 1 bit
    0x91, 0x02,                   //   Output (variable): lights
    0x75, 0x03, 0x95, 0x01,       //   1 field of 3 bits
    0x91, 0x01,                   //   Output (constant): padding
    0x05, 0x07,                   //   Usage Page (Keyboard)
    0x19, 0x00, 0x29, MAX_KEY_USAGE,
    0x26, MAX_KEY_USAGE, 0x00,    //   Logical maximum, 2 bytes: one byte would read as negative
    0x75, 0x08, 0x95, 0x06,       //   6 fields of 8 bits
    0x81, 0x00,                   //   Input (array): keys
    0xc0,                         // End Collection
];

#[rustfmt::skip]
static MOUSE_DESCRIPTOR: [u8; 61] = [
    0x05, 0x01,                   // Usage Page (Generic Desktop)
    0x09, 0x02,                   // Usage (Mouse)
    0xa1, 0x01,                   // Collection (Application)
    0x09, 0x01,                   //   Usage (Pointer)
    0xa1, 0x00,                   //   Collection (Physical)
    0x05, 0x09,                   //     Usage Page (Button)
    0x19, 0x01, 0x29, 0x05,       //     Usages: button 1 .. 5
    0x15, 0x00, 0x25, 0x01,       //     Logical 0 .. 1
    0x75, 0x01, 0x95, 0x05,       //     5 fields of 1 bit
    0x81, 0x02,                   //     Input (variable): buttons
    0x75, 0x03, 0x95, 0x01,       //     1 field of 3 bits
    0x81, 0x01,                   //     Input (constant): padding
    0x05, 0x01,                   //     Usage Page (Generic Desktop)
    0x09, 0x30, 0x09, 0x31, 0x09, 0x38, // Usages: X, Y, Wheel
    0x15, 0x81, 0x25, 0x7f,       //     Logical -127 .. 127
    0x75, 0x08, 0x95, 0x03,       //     3 fields of 8 bits
    0x81, 0x06,                   //     Input (variable, relative): motion and wheel
    0x05, 0x0c,                   //     Usage Page (Consumer)
    0x0a, 0x38, 0x02,             //     Usage (AC Pan)
    0x95, 0x01,                   //     1 field of 8 bits
    0x81, 0x06,                   //     Input (variable, relative): horizontal wheel
    0xc0,                         //   End Collection
    0xc0,                         // End Collection
];

#[rustfmt::skip]
static GAMEPAD_DESCRIPTOR: [u8; 80] = [
    0x05, 0x01,                   // Usage Page (Generic Desktop)
    0x09, 0x05,                   // Usage (Gamepad)
    0xa1, 0x01,                   // Collection (Application)
    0xa1, 0x00,                   //   Collection (Physical)
    0x05, 0x01,                   //     Usage Page (Generic Desktop)
    0x09, 0x30, 0x09, 0x31,       //     Usages: X, Y (left stick)
    0x09, 0x33, 0x09, 0x34,       //     Usages: Rx, Ry (right stick)
    0x15, 0x00,                   //     Logical 0 ..
    0x27, 0xff, 0xff, 0x00, 0x00, //     .. 65535, 4 bytes: two would read as negative
    0x75, 0x10, 0x95, 0x04,       //     4 fields of 16 bits
    0x81, 0x02,                   //     Input (variable): sticks
    0x05, 0x01,                   //     Usage Page (Generic Desktop)
    0x09, 0x32, 0x09, 0x35,       //     Usages: Z, Rz (triggers)
    0x15, 0x00, 0x26, 0xff, 0x7f, //     Logical 0 .. 32767
    0x75, 0x10, 0x95, 0x02,       //     2 fields of 16 bits
    0x81, 0x02,                   //     Input (variable): triggers
    0x05, 0x09,                   //     Usage Page (Button)
    0x19, 0x01, 0x29, 0x10,       //     Usages: button 1 .. 16
    0x15, 0x00, 0x25, 0x01,       //     Logical 0 .. 1
    0x95, 0x10, 0x75, 0x01,       //     16 fields of 1 bit
    0x81, 0x02,                   //     Input (variable): buttons
    0x05, 0x01,                   //     Usage Page (Generic Desktop)
    0x09, 0x39,                   //     Usage (Hat switch)
    0x15, 0x01, 0x25, 0x08,       //     Logical 1 .. 8, clockwise from up
    0x75, 0x04, 0x95, 0x01,       //     1 field of 4 bits
    0x81, 0x42,                   //     Input (variable, null state): direction pad
    0xc0,                         //   End Collection
    0xc0,                         // End Collection
];

pub(crate) fn keyboard_create() -> ControlMessage {
    ControlMessage::UhidCreate {
        id: KEYBOARD_ID,
        vendor: 0,
        product: 0,
        name: KEYBOARD_NAME.into(),
        descriptor: KEYBOARD_DESCRIPTOR.as_slice().into(),
    }
}

pub(crate) fn mouse_create() -> ControlMessage {
    ControlMessage::UhidCreate {
        id: MOUSE_ID,
        vendor: 0,
        product: 0,
        name: "Conduit Mouse".into(),
        descriptor: MOUSE_DESCRIPTOR.as_slice().into(),
    }
}

pub(crate) fn keyboard_input(report: [u8; 8]) -> ControlMessage {
    ControlMessage::UhidInput { id: KEYBOARD_ID, report: Zeroizing::new(report.to_vec()) }
}

pub(crate) fn mouse_input(report: [u8; 5]) -> ControlMessage {
    ControlMessage::UhidInput { id: MOUSE_ID, report: Zeroizing::new(report.to_vec()) }
}

pub(crate) fn gamepad_create(slot: u8) -> ControlMessage {
    ControlMessage::UhidCreate {
        id: GAMEPAD_ID + u16::from(slot),
        // Android has a key layout for this one, and every game knows it.
        vendor: 0x045e,
        product: 0x028e,
        name: "Microsoft X-Box 360 Pad".into(),
        descriptor: GAMEPAD_DESCRIPTOR.as_slice().into(),
    }
}

pub(crate) fn gamepad_input(slot: u8, state: &GamepadState) -> ControlMessage {
    ControlMessage::UhidInput { id: GAMEPAD_ID + u16::from(slot), report: Zeroizing::new(state.report().to_vec()) }
}

/// Bits of [`GamepadState::buttons`], named by where the button sits.
pub mod gamepad {
    pub const SOUTH: u16 = 1;
    pub const EAST: u16 = 1 << 1;
    pub const WEST: u16 = 1 << 3;
    pub const NORTH: u16 = 1 << 4;
    pub const LEFT_SHOULDER: u16 = 1 << 6;
    pub const RIGHT_SHOULDER: u16 = 1 << 7;
    pub const SELECT: u16 = 1 << 10;
    pub const START: u16 = 1 << 11;
    pub const GUIDE: u16 = 1 << 12;
    pub const LEFT_STICK: u16 = 1 << 13;
    pub const RIGHT_STICK: u16 = 1 << 14;
}

/// Everything a controller reports. The default is one nobody touches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GamepadState {
    /// Sticks: right and down are positive.
    pub left: (i16, i16),
    pub right: (i16, i16),
    /// 0 to 32767.
    pub left_trigger: u16,
    pub right_trigger: u16,
    /// [`gamepad`] bits.
    pub buttons: u16,
    /// Direction pad: -1, 0 or 1 to the right and down.
    pub dpad: (i8, i8),
}

/// Report bytes that hold sticks and triggers; what follows are buttons.
pub(crate) const GAMEPAD_AXIS_BYTES: usize = 12;

impl GamepadState {
    fn report(&self) -> [u8; 15] {
        // In range: -32768..=32767 moved to 0..=65535.
        let stick = |v: i16| (i32::from(v) + 0x8000) as u16;
        let values = [
            stick(self.left.0),
            stick(self.left.1),
            stick(self.right.0),
            stick(self.right.1),
            self.left_trigger.min(0x7fff),
            self.right_trigger.min(0x7fff),
            self.buttons,
        ];
        let mut r = [0u8; 15];
        for (i, v) in values.into_iter().enumerate() {
            r[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
        r[14] = match (self.dpad.0.signum(), self.dpad.1.signum()) {
            (0, -1) => 1,
            (1, -1) => 2,
            (1, 0) => 3,
            (1, 1) => 4,
            (0, 1) => 5,
            (-1, 1) => 6,
            (-1, 0) => 7,
            (-1, -1) => 8,
            _ => 0,
        };
        r
    }
}

/// Which keys are down, and the 8-byte report for them: modifiers, reserved, six key slots.
#[derive(Default)]
pub(crate) struct HidKeyboard {
    modifiers: u8,
    /// In the order they went down.
    pressed: Vec<u8>,
}

impl HidKeyboard {
    pub fn new() -> HidKeyboard {
        HidKeyboard::default()
    }

    /// The report after a change; `None` for a usage the keyboard doesn't have and for a repeat.
    pub fn key(&mut self, usage: u8, down: bool) -> Option<[u8; 8]> {
        if MODIFIERS.contains(&usage) {
            let bit = 1u8 << (usage - MODIFIERS.start());
            let before = self.modifiers;
            self.modifiers = if down { before | bit } else { before & !bit };
            return (self.modifiers != before).then(|| self.report());
        }
        // 1 to 3 are error codes, not keys.
        if !(4..=MAX_KEY_USAGE).contains(&usage) || self.pressed.contains(&usage) == down {
            return None;
        }
        if down {
            self.pressed.push(usage);
        } else {
            self.pressed.retain(|k| *k != usage);
        }
        Some(self.report())
    }

    /// The all-up report, or `None` when nothing is down.
    pub fn release_all(&mut self) -> Option<[u8; 8]> {
        if self.modifiers == 0 && self.pressed.is_empty() {
            return None;
        }
        self.modifiers = 0;
        self.pressed.clear();
        Some(self.report())
    }

    pub fn report(&self) -> [u8; 8] {
        let mut r = [0u8; 8];
        r[0] = self.modifiers;
        if self.pressed.len() > KEY_SLOTS {
            r[2..].fill(ROLL_OVER);
        } else {
            r[2..2 + self.pressed.len()].copy_from_slice(&self.pressed);
        }
        r
    }
}

/// Fractions of pixels and notches not sent yet, and the buttons held.
#[derive(Default)]
pub(crate) struct HidMouse {
    buttons: u8,
    x: f32,
    y: f32,
    h: f32,
    v: f32,
    /// The last report also changed a button.
    changed: bool,
}

impl HidMouse {
    pub fn new() -> HidMouse {
        HidMouse::default()
    }

    /// 5-byte reports (buttons, x, y, wheel, pan) for one event. A fast flick takes several, because one
    /// report moves at most 127 pixels; motion below one pixel is kept for the next event.
    pub fn event(&mut self, dx: f32, dy: f32, held: u32, scroll_h: f32, scroll_v: f32) -> Vec<[u8; 5]> {
        let add = |sum: &mut f32, v: f32| *sum = (*sum + if v.is_finite() { v } else { 0.0 }).clamp(-4096.0, 4096.0);
        add(&mut self.x, dx);
        add(&mut self.y, dy);
        add(&mut self.h, scroll_h);
        add(&mut self.v, scroll_v);
        // Android's button bits are the HID ones: primary, secondary, tertiary, back, forward.
        let buttons = (held & 0x1f) as u8;
        let mut changed = buttons != self.buttons;
        self.buttons = buttons;
        let mut out = Vec::new();
        self.changed = false;
        loop {
            let step = [take(&mut self.x), take(&mut self.y), take(&mut self.v), take(&mut self.h)];
            if step == [0; 4] && !changed {
                return out;
            }
            self.changed = std::mem::take(&mut changed);
            let [x, y, v, h] = step.map(|s| s as u8);
            out.push([buttons, x, y, v, h]);
        }
    }

    pub fn holds(&self, held: u32) -> bool {
        u32::from(self.buttons) == held & 0x1f
    }

    /// Takes the movement of the last report back, so the next one carries both. For a report that has not
    /// left yet; false when it also pressed or released a button, which must not get lost.
    pub fn take_back(&mut self, report: &[u8]) -> bool {
        let &[buttons, x, y, v, h] = report else { return false };
        if self.changed || buttons != self.buttons {
            return false;
        }
        for (sum, step) in [(&mut self.x, x), (&mut self.y, y), (&mut self.v, v), (&mut self.h, h)] {
            *sum += f32::from(step as i8);
        }
        true
    }

    pub fn release_all(&mut self) -> Option<[u8; 5]> {
        self.changed = true;
        (self.buttons != 0).then(|| {
            self.buttons = 0;
            [0; 5]
        })
    }
}

/// The whole part of `sum` that fits a report, leaving the rest.
fn take(sum: &mut f32) -> i8 {
    let step = sum.clamp(-127.0, 127.0).trunc();
    *sum -= step;
    step as i8
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walks a descriptor's items and returns (input bits, output bits, open collections at the end).
    fn report_bits(d: &[u8]) -> (u32, u32, i32) {
        let (mut i, mut size, mut count) = (0, 0u32, 0u32);
        let (mut input, mut output, mut depth) = (0, 0, 0);
        while i < d.len() {
            let len = [0, 1, 2, 4][usize::from(d[i] & 3)];
            let value = (0..len).fold(0u32, |v, n| v | u32::from(d[i + 1 + n]) << (8 * n));
            match d[i] & 0xfc {
                0x74 => size = value,
                0x94 => count = value,
                0x80 => input += size * count,
                0x90 => output += size * count,
                0xa0 => depth += 1,
                0xc0 => depth -= 1,
                _ => {}
            }
            i += 1 + len;
        }
        assert_eq!(i, d.len());
        (input, output, depth)
    }

    #[test]
    fn descriptors_match_the_reports() {
        assert_eq!(report_bits(&KEYBOARD_DESCRIPTOR), (64, 8, 0));
        assert_eq!(report_bits(&MOUSE_DESCRIPTOR), (40, 0, 0));
        // The last 4 bits of the 15 bytes are padding.
        assert_eq!(report_bits(&GAMEPAD_DESCRIPTOR), (15 * 8 - 4, 0, 0));
    }

    #[test]
    fn keyboard_reports() {
        let mut k = HidKeyboard::new();
        assert_eq!(k.key(0xe1, true), Some([2, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(k.key(0x04, true), Some([2, 0, 4, 0, 0, 0, 0, 0]));
        assert_eq!(k.key(0x04, true), None, "a repeat changes nothing");
        assert_eq!(k.key(0x1a, true), Some([2, 0, 4, 0x1a, 0, 0, 0, 0]));
        assert_eq!(k.key(0xe1, false), Some([0, 0, 4, 0x1a, 0, 0, 0, 0]));
        assert_eq!(k.key(0x04, false), Some([0, 0, 0x1a, 0, 0, 0, 0, 0]));
        assert_eq!(k.key(0x04, false), None);
        assert_eq!(k.key(0x03, true), None);
        assert_eq!(k.key(0xf0, true), None);
        assert_eq!(k.release_all(), Some([0; 8]));
        assert_eq!(k.release_all(), None);
    }

    #[test]
    fn too_many_keys_roll_over() {
        let mut k = HidKeyboard::new();
        for u in 4..10 {
            k.key(u, true);
        }
        assert_eq!(k.key(10, true), Some([0, 0, 1, 1, 1, 1, 1, 1]));
        assert_eq!(k.key(4, false), Some([0, 0, 5, 6, 7, 8, 9, 10]));
    }

    #[test]
    fn mouse_reports() {
        let mut m = HidMouse::new();
        assert_eq!(m.event(5.0, -4.0, 1, 0.0, 0.0), [[1, 5, 0xfc, 0, 0]]);
        assert_eq!(m.event(0.0, 0.0, 0, 0.0, 0.0), [[0, 0, 0, 0, 0]]);
        assert!(m.event(0.4, 0.0, 0, 0.0, 0.5).is_empty());
        assert_eq!(m.event(0.6, 0.0, 0, 0.0, 0.5), [[0, 1, 0, 1, 0]]);
        assert_eq!(m.event(300.0, 0.0, 0, -1.0, 0.0), [[0, 127, 0, 0, 0xff], [0, 127, 0, 0, 0], [0, 46, 0, 0, 0]]);
        assert_eq!(m.release_all(), None);
        m.event(0.0, 0.0, 2, 0.0, 0.0);
        assert_eq!(m.release_all(), Some([0; 5]));
    }

    #[test]
    fn walking_jumping_and_sprinting_at_once() {
        let mut k = HidKeyboard::new();
        // Shift, W, A, Space, then D instead of A: every key keeps its own state.
        for u in [0xe1, 0x1a, 0x04, 0x2c] {
            assert!(k.key(u, true).is_some());
        }
        assert_eq!(k.key(0x07, true), Some([2, 0, 0x1a, 0x04, 0x2c, 0x07, 0, 0]));
        assert_eq!(k.key(0x04, false), Some([2, 0, 0x1a, 0x2c, 0x07, 0, 0, 0]));
        assert_eq!(k.key(0x2c, false), Some([2, 0, 0x1a, 0x07, 0, 0, 0, 0]));
    }

    #[test]
    fn waiting_motion_is_taken_back_but_a_click_is_not() {
        let mut m = HidMouse::new();
        let r = m.event(5.0, -4.0, 0, 0.0, 1.0);
        assert!(m.take_back(&r[0]));
        assert_eq!(m.event(1.0, 1.0, 0, 0.0, 0.0), [[0, 6, 0xfd, 1, 0]]);
        let click = m.event(0.0, 0.0, 1, 0.0, 0.0);
        assert!(!m.take_back(&click[0]));
        let r = m.event(3.0, 0.0, 1, 0.0, 0.0);
        assert!(m.take_back(&r[0]));
        assert!(m.event(-3.0, 0.0, 1, 0.0, 0.0).is_empty(), "back where it was");
    }

    #[test]
    fn gamepad_reports() {
        let rest = GamepadState::default().report();
        assert_eq!(rest, [0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0, 0, 0, 0, 0, 0]);
        let s = GamepadState {
            left: (i16::MIN, i16::MAX),
            right: (1, -1),
            left_trigger: u16::MAX,
            right_trigger: 0x0102,
            buttons: gamepad::SOUTH | gamepad::START,
            dpad: (-1, 1),
        };
        assert_eq!(s.report(), [0, 0, 0xff, 0xff, 1, 0x80, 0xff, 0x7f, 0xff, 0x7f, 2, 1, 1, 8, 6]);
        let hat = |x, y| GamepadState { dpad: (x, y), ..GamepadState::default() }.report()[14];
        assert_eq!([hat(0, -1), hat(1, 0), hat(0, 1), hat(-1, 0), hat(-1, -1)], [1, 3, 5, 7, 8]);
    }
}
