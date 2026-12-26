//! Desktop keys to Android keys. Pure functions over the numbers GTK reports, without depending on GTK:
//! `keyval` is `gdk::Key` as `u32` (an X11 keysym), `keycode` the hardware keycode of the same event (evdev
//! code + 8, on Wayland and X11 alike), `modifiers` the bits of `gdk::ModifierType`.
//!
//! Two ways to forward a key:
//! - with an attached hardware keyboard ([`crate::MirrorControl::attach_keyboard`]) send
//!   [`hid_usage`] by position; the phone applies its own keyboard layout. Best for PC Mode and games.
//! - otherwise ask [`translate`], which keeps the desktop's layout: keys Android knows become key events and
//!   printed characters become text.

pub use crate::hid::KEYBOARD_NAME;

/// Android `KeyEvent.KEYCODE_*` values the UI sends by name.
pub mod keycode {
    pub const HOME: u32 = 3;
    pub const BACK: u32 = 4;
    pub const DPAD_UP: u32 = 19;
    pub const DPAD_DOWN: u32 = 20;
    pub const DPAD_LEFT: u32 = 21;
    pub const DPAD_RIGHT: u32 = 22;
    pub const VOLUME_UP: u32 = 24;
    pub const VOLUME_DOWN: u32 = 25;
    pub const POWER: u32 = 26;
    pub const A: u32 = 29;
    pub const TAB: u32 = 61;
    pub const SPACE: u32 = 62;
    pub const FORWARD: u32 = 125;
    pub const LANGUAGE_SWITCH: u32 = 204;
    pub const ENTER: u32 = 66;
    pub const DEL: u32 = 67;
    pub const MENU: u32 = 82;
    pub const ESCAPE: u32 = 111;
    pub const VOLUME_MUTE: u32 = 164;
    pub const APP_SWITCH: u32 = 187;
    pub const WAKEUP: u32 = 224;
    pub const CUT: u32 = 277;
    pub const COPY: u32 = 278;
    pub const PASTE: u32 = 279;
    pub const ALL_APPS: u32 = 284;
}

/// Android `KeyEvent.META_*` bits.
pub mod meta {
    pub const SHIFT_ON: u32 = 0x1;
    pub const ALT_ON: u32 = 0x2;
    pub const ALT_LEFT_ON: u32 = 0x10;
    pub const SHIFT_LEFT_ON: u32 = 0x40;
    pub const CTRL_ON: u32 = 0x1000;
    pub const CTRL_LEFT_ON: u32 = 0x2000;
    pub const META_ON: u32 = 0x1_0000;
    pub const META_LEFT_ON: u32 = 0x2_0000;
    pub const CAPS_LOCK_ON: u32 = 0x10_0000;
}

/// `gdk::ModifierType` bits.
mod gdk {
    pub const SHIFT: u32 = 1;
    pub const LOCK: u32 = 1 << 1;
    pub const CONTROL: u32 = 1 << 2;
    pub const ALT: u32 = 1 << 3;
    pub const BUTTON1: u32 = 1 << 8;
    pub const SUPER: u32 = 1 << 26;
    pub const META: u32 = 1 << 28;
}

/// The Android meta state for a set of GDK modifiers. GDK doesn't say which side a modifier is on; the left
/// one is reported.
pub fn meta_state(modifiers: u32) -> u32 {
    let mut m = 0;
    if modifiers & gdk::SHIFT != 0 {
        m |= meta::SHIFT_ON | meta::SHIFT_LEFT_ON;
    }
    if modifiers & gdk::CONTROL != 0 {
        m |= meta::CTRL_ON | meta::CTRL_LEFT_ON;
    }
    if modifiers & gdk::ALT != 0 {
        m |= meta::ALT_ON | meta::ALT_LEFT_ON;
    }
    if modifiers & (gdk::SUPER | gdk::META) != 0 {
        m |= meta::META_ON | meta::META_LEFT_ON;
    }
    if modifiers & gdk::LOCK != 0 {
        m |= meta::CAPS_LOCK_ON;
    }
    m
}

/// The [`crate::control::button`] bit for a GDK button number: 1 left, 2 middle, 3 right, 8 back, 9 forward.
pub fn mouse_button(gdk_button: u32) -> Option<u32> {
    use crate::control::button;
    match gdk_button {
        1 => Some(button::PRIMARY),
        2 => Some(button::TERTIARY),
        3 => Some(button::SECONDARY),
        8 => Some(button::BACK),
        9 => Some(button::FORWARD),
        _ => None,
    }
}

/// The main buttons held according to GDK's modifiers (left, middle, right). GDK reports the state before the
/// event, and never the side buttons, so a UI that needs those tracks presses itself.
pub fn held_buttons(modifiers: u32) -> u32 {
    use crate::control::button;
    let bit = |n: u32, b: u32| if modifiers & (gdk::BUTTON1 << n) != 0 { b } else { 0 };
    bit(0, button::PRIMARY) | bit(1, button::TERTIARY) | bit(2, button::SECONDARY)
}

/// What to do with a desktop key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// Send this key, on press and on release.
    Key { keycode: u32, meta: u32 },
    /// Type this character on press; nothing on release.
    Text(char),
    /// A printed character Android's virtual keyboard can't type; only the clipboard carries it.
    NeedsPaste(char),
    Ignore,
}

/// Decides how to forward a key press or release, keeping the desktop's keyboard layout.
pub fn translate(keyval: u32, keycode: u32, modifiers: u32) -> KeyOutcome {
    let meta = meta_state(modifiers);
    if let Some(k) = special_key(keyval).or_else(|| letter_or_space(keyval)) {
        return KeyOutcome::Key { keycode: k, meta };
    }
    // A shortcut: Android matches key codes, not characters. Layouts without Latin letters go by position.
    if modifiers & (gdk::CONTROL | gdk::ALT | gdk::SUPER | gdk::META) != 0 {
        return match digit_or_punctuation(keyval).or_else(|| android_keycode_by_position(keycode)) {
            Some(k) => KeyOutcome::Key { keycode: k, meta },
            None => KeyOutcome::Ignore,
        };
    }
    match keyval_char(keyval) {
        Some(c) if typeable(c) => KeyOutcome::Text(c),
        Some(c) => KeyOutcome::NeedsPaste(c),
        None => KeyOutcome::Ignore,
    }
}

/// The Android key code for a keysym, whatever the modifiers: editing and navigation keys, letters, digits,
/// punctuation, media and system keys.
pub fn android_keycode(keyval: u32) -> Option<u32> {
    special_key(keyval).or_else(|| letter_or_space(keyval)).or_else(|| digit_or_punctuation(keyval))
}

fn letter_or_space(keyval: u32) -> Option<u32> {
    match keyval {
        0x20 => Some(keycode::SPACE),
        0x41..=0x5a => Some(keycode::A + keyval - 0x41),
        0x61..=0x7a => Some(keycode::A + keyval - 0x61),
        _ => None,
    }
}

fn digit_or_punctuation(keyval: u32) -> Option<u32> {
    let c = keyval_char(keyval)?;
    Some(match c {
        '0'..='9' if keyval < 0x100 => 7 + (keyval - 0x30),
        '0'..='9' => 144 + (keyval - 0xffb0),
        '*' if keyval > 0x100 => 155,
        '+' if keyval > 0x100 => 157,
        '-' if keyval > 0x100 => 156,
        '/' if keyval > 0x100 => 154,
        '.' if keyval > 0x100 => 158,
        ',' if keyval > 0x100 => 159,
        '=' if keyval > 0x100 => 161,
        '*' => 17,
        '#' => 18,
        ',' => 55,
        '.' => 56,
        '`' => 68,
        '-' => 69,
        '=' => 70,
        '[' => 71,
        ']' => 72,
        '\\' => 73,
        ';' => 74,
        '\'' => 75,
        '/' => 76,
        '@' => 77,
        '+' => 81,
        _ => return None,
    })
}

/// Keys that are the same key on every layout.
fn special_key(keyval: u32) -> Option<u32> {
    Some(match keyval {
        0xff08 => keycode::DEL,        // BackSpace
        0xff09 | 0xfe20 => keycode::TAB, // Tab, ISO_Left_Tab (Shift+Tab)
        0xff0d => keycode::ENTER,      // Return
        0xff13 => 121,                 // Pause
        0xff14 => 116,                 // Scroll_Lock
        0xff1b => keycode::ESCAPE,
        0xff22 => 213, // Muhenkan
        0xff23 => 214, // Henkan_Mode
        0xff27 => 215, // Hiragana_Katakana
        0xff2a => 211, // Zenkaku_Hankaku
        0xff30 => 212, // Eisu_toggle
        0xff31 => 204, // Hangul: language switch
        0xff50 | 0xff95 => 122, // Home, KP_Home
        0xff51 | 0xff96 => keycode::DPAD_LEFT,
        0xff52 | 0xff97 => keycode::DPAD_UP,
        0xff53 | 0xff98 => keycode::DPAD_RIGHT,
        0xff54 | 0xff99 => keycode::DPAD_DOWN,
        0xff55 | 0xff9a => 92,  // Page_Up
        0xff56 | 0xff9b => 93,  // Page_Down
        0xff57 | 0xff9c => 123, // End
        0xff9d => 23,           // KP_Begin: the 5 without Num Lock
        0xff61 => 120,          // Print
        0xff63 | 0xff9e => 124, // Insert
        0xff67 => keycode::MENU,
        0xff7f => 143, // Num_Lock
        0xff8d => 160, // KP_Enter
        0xffbe..=0xffc9 => 131 + (keyval - 0xffbe), // F1..F12
        0xffe1 => 59,  // Shift_L
        0xffe2 => 60,  // Shift_R
        0xffe3 => 113, // Control_L
        0xffe4 => 114, // Control_R
        0xffe5 => 115, // Caps_Lock
        0xffe9 => 57,  // Alt_L
        0xffea => 58,  // Alt_R
        0xffe7 | 0xffeb => 117, // Meta_L, Super_L
        0xffe8 | 0xffec => 118, // Meta_R, Super_R
        0xffff | 0xff9f => 112, // Delete, KP_Delete
        0x1008_ff02 => 221, // MonBrightnessUp
        0x1008_ff03 => 220,
        0x1008_ff11 => keycode::VOLUME_DOWN,
        0x1008_ff12 => keycode::VOLUME_MUTE,
        0x1008_ff13 => keycode::VOLUME_UP,
        0x1008_ff14 => 85, // AudioPlay: play/pause
        0x1008_ff15 => 86,
        0x1008_ff16 => 88,
        0x1008_ff17 => 87,
        0x1008_ff18 => keycode::HOME,
        0x1008_ff19 => 65,  // Mail
        0x1008_ff1b => 84,  // Search
        0x1008_ff1c => 130, // AudioRecord
        0x1008_ff1d => 210, // Calculator
        0x1008_ff20 => 208, // Calendar
        0x1008_ff26 => keycode::BACK,
        0x1008_ff27 => keycode::FORWARD,
        0x1008_ff29 | 0x1008_ff73 => 285, // Refresh, Reload
        0x1008_ff2c => 129, // Eject
        0x1008_ff2e => 64,  // WWW
        0x1008_ff30 => 174, // Favorites
        0x1008_ff31 => 127, // AudioPause
        0x1008_ff32 => 209, // AudioMedia: the music player
        0x1008_ff3e => 89,
        0x1008_ff57 => keycode::COPY,
        0x1008_ff58 => keycode::CUT,
        0x1008_ff6d => keycode::PASTE,
        0x1008_ff8b => 168, // ZoomIn
        0x1008_ff8c => 169, // ZoomOut
        0x1008_ff97 => 90, // AudioForward
        0x1008_ffb2 => 91, // AudioMicMute
        _ => return None,
    })
}

/// The character a keysym prints: Latin-1 keysyms are their own code point, `0x0100_0000 | code point` covers
/// the rest of Unicode, and the keypad has its own range. Legacy keysyms of other scripts are not covered; a
/// UI that has `gdk::Key::to_unicode` can call [`translate`] with `0x0100_0000 | c as u32` for those.
fn keyval_char(keyval: u32) -> Option<char> {
    match keyval {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(keyval),
        0x0100_0100..=0x0110_ffff => char::from_u32(keyval & 0x00ff_ffff),
        0xff80 => Some(' '),
        0xffbd => Some('='),
        0xffaa..=0xffb9 => char::from_u32(keyval - 0xff80),
        _ => None,
    }
    .filter(|c| !c.is_control())
}

/// Letters the server types as a dead key plus a base letter.
const ACCENTED: &str =
    "ÀÈÌÒÙàèìòùǸǹẀẁỲỳÁÉÍÓÚÝáéíóúýĆćĹĺŃńŔŕŚśŹźǴǵḈḉḰḱḾḿṔṕẂẃÂÊÎÔÛâêîôûĈĉĜĝĤĥĴĵŜŝŴŵŶŷẐẑÃÑÕãñõĨĩŨũẼẽỸỹÄËÏÖÜäëïöüÿŸḦḧẄẅẌẍẗ";

/// Whether [`crate::ControlMessage::Text`] can carry the character: printable ASCII and accented Latin letters.
pub fn typeable(c: char) -> bool {
    matches!(c, ' '..='~') || ACCENTED.contains(c)
}

/// evdev key codes 0..=127 to HID keyboard usages; 0 means none. Rows of ten.
#[rustfmt::skip]
static EVDEV_TO_HID: [u8; 128] = [
    // 0: reserved, Esc, 1..8
    0x00, 0x29, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25,
    // 10: 9, 0, minus, equal, backspace, tab, q w e r
    0x26, 0x27, 0x2d, 0x2e, 0x2a, 0x2b, 0x14, 0x1a, 0x08, 0x15,
    // 20: t y u i o p, brackets, enter, left ctrl
    0x17, 0x1c, 0x18, 0x0c, 0x12, 0x13, 0x2f, 0x30, 0x28, 0xe0,
    // 30: a s d f g h j k l semicolon
    0x04, 0x16, 0x07, 0x09, 0x0a, 0x0b, 0x0d, 0x0e, 0x0f, 0x33,
    // 40: apostrophe, grave, left shift, backslash, z x c v b n
    0x34, 0x35, 0xe1, 0x31, 0x1d, 0x1b, 0x06, 0x19, 0x05, 0x11,
    // 50: m, comma, dot, slash, right shift, keypad *, left alt, space, caps lock, F1
    0x10, 0x36, 0x37, 0x38, 0xe5, 0x55, 0xe2, 0x2c, 0x39, 0x3a,
    // 60: F2..F10, num lock
    0x3b, 0x3c, 0x3d, 0x3e, 0x3f, 0x40, 0x41, 0x42, 0x43, 0x53,
    // 70: scroll lock, keypad 7 8 9 - 4 5 6 + 1
    0x47, 0x5f, 0x60, 0x61, 0x56, 0x5c, 0x5d, 0x5e, 0x57, 0x59,
    // 80: keypad 2 3 0 ., none, zenkaku/hankaku, 102nd, F11, F12, ro
    0x5a, 0x5b, 0x62, 0x63, 0x00, 0x94, 0x64, 0x44, 0x45, 0x87,
    // 90: katakana, hiragana, henkan, katakana/hiragana, muhenkan, keypad jp comma, keypad enter, right ctrl,
    //     keypad /, print screen
    0x92, 0x93, 0x8a, 0x88, 0x8b, 0x8c, 0x58, 0xe4, 0x54, 0x46,
    // 100: right alt, line feed, home, up, page up, left, right, end, down, page down
    0xe6, 0x00, 0x4a, 0x52, 0x4b, 0x50, 0x4f, 0x4d, 0x51, 0x4e,
    // 110: insert, delete, macro, mute, volume down, volume up, power, keypad =, keypad ±, pause
    0x49, 0x4c, 0x00, 0x7f, 0x81, 0x80, 0x00, 0x67, 0x00, 0x48,
    // 120: scale, keypad comma, hangul, hanja, yen, left super, right super, menu
    0x00, 0x85, 0x90, 0x91, 0x89, 0xe3, 0xe7, 0x65,
];

/// The USB HID keyboard usage for a hardware keycode, by position on the keyboard.
pub fn hid_usage(keycode: u32) -> Option<u8> {
    let evdev = usize::try_from(keycode.checked_sub(8)?).ok()?;
    if let Some(u) = EVDEV_TO_HID.get(evdev) {
        return Some(*u).filter(|u| *u != 0);
    }
    match evdev {
        // F13..F24
        183..=194 => u8::try_from(evdev - 183 + 0x68).ok(),
        // Undo, Copy, Paste, Find, Cut keys of old keyboards.
        131 => Some(0x7a),
        133 => Some(0x7c),
        135 => Some(0x7d),
        136 => Some(0x7e),
        137 => Some(0x7b),
        _ => None,
    }
}

/// The HID usage of a key press: by position, but where the desktop's own keyboard options moved a modifier or an
/// editing key (Caps Lock as Ctrl, swapped Alt and Super), the key it is now. `None`: nothing to send by position.
pub fn hid_usage_of(keyval: u32, keycode: u32) -> Option<u8> {
    Some(match keyval {
        0xff08 => 0x2a,          // BackSpace
        0xff09 | 0xfe20 => 0x2b, // Tab, Shift+Tab
        0xff0d => 0x28,          // Return
        0xff1b => 0x29,          // Escape
        0xffff => 0x4c,          // Delete
        0xffe1 => 0xe1,
        0xffe2 => 0xe5,
        0xffe3 => 0xe0,
        0xffe4 => 0xe4,
        0xffe5 => CAPS_LOCK_USAGE,
        0xffe9 => 0xe2,
        // AltGr is the right Alt key of every Android layout.
        0xffea | 0xfe03 => 0xe6,
        0xffeb => 0xe3,
        0xffec => 0xe7,
        // The desktop uses Caps Lock for something of its own (switching layouts, nothing at all).
        _ => return hid_usage(keycode).filter(|u| *u != CAPS_LOCK_USAGE),
    })
}

pub const CAPS_LOCK_USAGE: u8 = 0x39;
pub const NUM_LOCK_USAGE: u8 = 0x53;

/// Which of the attached keyboard's lights are on, from [`crate::MirrorSink::uhid_output`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Lights {
    pub num: bool,
    pub caps: bool,
}

impl Lights {
    /// `None` when this output is not for the keyboard.
    pub fn from_output(id: u16, data: &[u8]) -> Option<Lights> {
        let byte = data.first().filter(|_| id == crate::hid::KEYBOARD_ID)?;
        Some(Lights { num: byte & 1 != 0, caps: byte & 2 != 0 })
    }
}

/// The Android key for a position on a US keyboard, as the phone would read a real keyboard.
pub fn android_keycode_by_position(keycode: u32) -> Option<u32> {
    let usage = hid_usage(keycode)?;
    Some(match usage {
        0x04..=0x1d => keycode::A + u32::from(usage - 0x04),
        0x1e..=0x26 => 8 + u32::from(usage - 0x1e),
        0x27 => 7,
        0x2d => 69,
        0x2e => 70,
        0x2f => 71,
        0x30 => 72,
        0x31 => 73,
        0x33 => 74,
        0x34 => 75,
        0x35 => 68,
        0x36 => 55,
        0x37 => 56,
        0x38 => 76,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: u32 = gdk::SHIFT;
    const CTRL: u32 = gdk::CONTROL;

    fn key(k: u32) -> KeyOutcome {
        KeyOutcome::Key { keycode: k, meta: 0 }
    }

    #[test]
    fn letters_and_editing_keys_are_key_events() {
        assert_eq!(translate('a' as u32, 38, 0), key(29));
        assert_eq!(
            translate('A' as u32, 38, SHIFT),
            KeyOutcome::Key { keycode: 29, meta: meta::SHIFT_ON | meta::SHIFT_LEFT_ON }
        );
        assert_eq!(translate('z' as u32, 52, 0), key(54));
        assert_eq!(translate(0x20, 65, 0), key(62));
        assert_eq!(translate(0xff0d, 36, 0), key(66));
        assert_eq!(translate(0xff1b, 9, 0), key(111));
        assert_eq!(translate(0xffbe, 67, 0), key(131));
        assert_eq!(translate(0xffc9, 96, 0), key(142));
        assert_eq!(translate(0xff97, 80, 0), key(19));
        assert_eq!(translate(0x1008_ff13, 123, 0), key(24));
    }

    #[test]
    fn printed_characters_keep_the_layout() {
        assert_eq!(translate('2' as u32, 11, 0), KeyOutcome::Text('2'));
        // Shift+2 on a German keyboard.
        assert_eq!(translate('"' as u32, 11, SHIFT), KeyOutcome::Text('"'));
        assert_eq!(translate(0xe9, 11, 0), KeyOutcome::Text('é'));
        assert_eq!(translate(0xffb7, 79, 0), KeyOutcome::Text('7'));
        assert_eq!(translate(0xffab, 86, 0), KeyOutcome::Text('+'));
        assert_eq!(translate(0x0100_044f, 52, 0), KeyOutcome::NeedsPaste('я'));
        assert_eq!(translate(0xfe03, 108, 0), KeyOutcome::Ignore);
    }

    #[test]
    fn shortcuts_go_by_key() {
        let ctrl = meta::CTRL_ON | meta::CTRL_LEFT_ON;
        assert_eq!(translate('c' as u32, 54, CTRL), KeyOutcome::Key { keycode: 31, meta: ctrl });
        assert_eq!(translate('=' as u32, 21, CTRL), KeyOutcome::Key { keycode: 70, meta: ctrl });
        // Ctrl+C on a Russian layout: the keysym is Cyrillic, the position is C.
        assert_eq!(translate(0x6d3, 54, CTRL), KeyOutcome::Key { keycode: 31, meta: ctrl });
    }

    #[test]
    fn modifiers_and_buttons() {
        assert_eq!(meta_state(0), 0);
        assert_eq!(meta_state(gdk::LOCK | gdk::ALT), 0x10_0012);
        assert_eq!(meta_state(gdk::SUPER), 0x3_0000);
        assert_eq!(held_buttons(1 << 8 | 1 << 10), 0b11);
        assert_eq!(held_buttons(1 << 9), 0b100);
        assert_eq!([1, 2, 3, 8, 9, 4].map(mouse_button), [Some(1), Some(4), Some(2), Some(8), Some(16), None]);
    }

    #[test]
    fn hid_positions() {
        // (evdev, usage) spot checks from the HID usage tables, section 10.
        for (evdev, usage) in [
            (1, 0x29),
            (30, 0x04),
            (44, 0x1d),
            (11, 0x27),
            (28, 0x28),
            (57, 0x2c),
            (29, 0xe0),
            (54, 0xe5),
            (100, 0xe6),
            (125, 0xe3),
            (88, 0x45),
            (99, 0x46),
            (103, 0x52),
            (111, 0x4c),
            (127, 0x65),
            (183, 0x68),
            (194, 0x73),
            (82, 0x62),
            (96, 0x58),
        ] {
            assert_eq!(hid_usage(evdev + 8), Some(usage), "evdev {evdev}");
        }
        assert_eq!(hid_usage(8), None);
        assert_eq!(hid_usage(3), None);
        assert_eq!(hid_usage(u32::MAX), None);
    }

    #[test]
    fn moved_modifiers_go_by_what_they_are_now() {
        // Position and meaning agree on a plain keyboard.
        for (keyval, evdev) in [(0xffe1, 42), (0xffe2, 54), (0xffe3, 29), (0xffe4, 97), (0xffe9, 56), (0xffea, 100), (0xffe5, 58)]
            .into_iter()
            .chain([(0xff08, 14), (0xff09, 15), (0xff0d, 28), (0xff1b, 1), (0xffff, 111), (0xffeb, 125), (0xffec, 126)])
        {
            assert_eq!(hid_usage_of(keyval, evdev + 8), hid_usage(evdev + 8), "{keyval:#x}");
        }
        assert_eq!(hid_usage_of(0xffe3, 66), Some(0xe0), "Caps Lock as Ctrl");
        assert_eq!(hid_usage_of(0xfe08, 66), None, "Caps Lock switches the layout here");
        assert_eq!(hid_usage_of(0xfe03, 108), Some(0xe6), "AltGr");
        assert_eq!(hid_usage_of('q' as u32, 38), Some(0x04), "letters go by position");
        assert_eq!(hid_usage_of(0xffe7, 64), Some(0xe2), "Shift+Alt prints Meta");
    }

    #[test]
    fn lights() {
        assert_eq!(Lights::from_output(1, &[0b11]), Some(Lights { num: true, caps: true }));
        assert_eq!(Lights::from_output(1, &[0b10, 0]), Some(Lights { num: false, caps: true }));
        assert_eq!(Lights::from_output(1, &[]), None);
        assert_eq!(Lights::from_output(2, &[1]), None);
    }

    /// The keys of a laptop keyboard with a number pad, F13 to F24 and the media row: (name, evdev code, keysym,
    /// HID usage or 0, Android key when it is sent by meaning).
    #[rustfmt::skip]
    const EVERY_KEY: &[(&str, u32, u32, u8, u32)] = &[
        ("Escape", 1, 0xff1b, 0x29, 111), ("1", 2, 0x31, 0x1e, 8), ("0", 11, 0x30, 0x27, 7), ("-", 12, 0x2d, 0x2d, 69),
        ("=", 13, 0x3d, 0x2e, 70), ("BackSpace", 14, 0xff08, 0x2a, 67), ("Tab", 15, 0xff09, 0x2b, 61),
        ("[", 26, 0x5b, 0x2f, 71), ("]", 27, 0x5d, 0x30, 72), ("Return", 28, 0xff0d, 0x28, 66),
        ("Left Ctrl", 29, 0xffe3, 0xe0, 113), (";", 39, 0x3b, 0x33, 74), ("'", 40, 0x27, 0x34, 75), ("`", 41, 0x60, 0x35, 68),
        ("Left Shift", 42, 0xffe1, 0xe1, 59), ("\\", 43, 0x5c, 0x31, 73), (",", 51, 0x2c, 0x36, 55), (".", 52, 0x2e, 0x37, 56),
        ("/", 53, 0x2f, 0x38, 76), ("Right Shift", 54, 0xffe2, 0xe5, 60), ("KP *", 55, 0xffaa, 0x55, 155),
        ("Left Alt", 56, 0xffe9, 0xe2, 57), ("Space", 57, 0x20, 0x2c, 62), ("Caps Lock", 58, 0xffe5, 0x39, 115),
        ("Num Lock", 69, 0xff7f, 0x53, 143), ("Scroll Lock", 70, 0xff14, 0x47, 116), ("KP 7", 71, 0xffb7, 0x5f, 151),
        ("KP 8", 72, 0xffb8, 0x60, 152), ("KP 9", 73, 0xffb9, 0x61, 153), ("KP -", 74, 0xffad, 0x56, 156),
        ("KP 4", 75, 0xffb4, 0x5c, 148), ("KP 5", 76, 0xffb5, 0x5d, 149), ("KP 6", 77, 0xffb6, 0x5e, 150),
        ("KP +", 78, 0xffab, 0x57, 157), ("KP 1", 79, 0xffb1, 0x59, 145), ("KP 2", 80, 0xffb2, 0x5a, 146),
        ("KP 3", 81, 0xffb3, 0x5b, 147), ("KP 0", 82, 0xffb0, 0x62, 144), ("KP .", 83, 0xffae, 0x63, 158),
        ("KP Home", 71, 0xff95, 0x5f, 122), ("KP Up", 72, 0xff97, 0x60, 19), ("KP Page Up", 73, 0xff9a, 0x61, 92),
        ("KP Left", 75, 0xff96, 0x5c, 21), ("KP Begin", 76, 0xff9d, 0x5d, 23), ("KP Right", 77, 0xff98, 0x5e, 22),
        ("KP End", 79, 0xff9c, 0x59, 123), ("KP Down", 80, 0xff99, 0x5a, 20), ("KP Page Down", 81, 0xff9b, 0x5b, 93),
        ("KP Insert", 82, 0xff9e, 0x62, 124), ("KP Delete", 83, 0xff9f, 0x63, 112), ("KP Enter", 96, 0xff8d, 0x58, 160),
        ("Right Ctrl", 97, 0xffe4, 0xe4, 114), ("KP /", 98, 0xffaf, 0x54, 154), ("Print", 99, 0xff61, 0x46, 120),
        ("Right Alt", 100, 0xffea, 0xe6, 58), ("Home", 102, 0xff50, 0x4a, 122), ("Up", 103, 0xff52, 0x52, 19),
        ("Page Up", 104, 0xff55, 0x4b, 92), ("Left", 105, 0xff51, 0x50, 21), ("Right", 106, 0xff53, 0x4f, 22),
        ("End", 107, 0xff57, 0x4d, 123), ("Down", 108, 0xff54, 0x51, 20), ("Page Down", 109, 0xff56, 0x4e, 93),
        ("Insert", 110, 0xff63, 0x49, 124), ("Delete", 111, 0xffff, 0x4c, 112), ("Mute", 113, 0x1008_ff12, 0x7f, 164),
        ("Volume Down", 114, 0x1008_ff11, 0x81, 25), ("Volume Up", 115, 0x1008_ff13, 0x80, 24), ("KP =", 117, 0xffbd, 0x67, 161),
        ("Pause", 119, 0xff13, 0x48, 121), ("Left Super", 125, 0xffeb, 0xe3, 117), ("Right Super", 126, 0xffec, 0xe7, 118),
        ("Menu", 127, 0xff67, 0x65, 82),
        // No place on a USB keyboard: always sent by meaning.
        ("Calculator", 140, 0x1008_ff1d, 0, 210), ("WWW", 150, 0x1008_ff2e, 0, 64), ("Mail", 155, 0x1008_ff19, 0, 65),
        ("Back", 158, 0x1008_ff26, 0, 4), ("Forward", 159, 0x1008_ff27, 0, 125), ("Next", 163, 0x1008_ff17, 0, 87),
        ("Play", 164, 0x1008_ff14, 0, 85), ("Previous", 165, 0x1008_ff16, 0, 88), ("Stop", 166, 0x1008_ff15, 0, 86),
        ("Rewind", 168, 0x1008_ff3e, 0, 89), ("Home Page", 172, 0x1008_ff18, 0, 3), ("Refresh", 173, 0x1008_ff29, 0, 285),
        ("Pause media", 201, 0x1008_ff31, 0, 127), ("Fast forward", 208, 0x1008_ff97, 0, 90), ("Search", 217, 0x1008_ff1b, 0, 84),
        ("Brightness Down", 224, 0x1008_ff03, 0, 220), ("Brightness Up", 225, 0x1008_ff02, 0, 221),
        ("Mic mute", 248, 0x1008_ffb2, 0, 91),
    ];

    #[test]
    fn every_key_of_a_laptop_has_a_meaning() {
        for (name, evdev, keysym, usage, android) in EVERY_KEY {
            assert_eq!(hid_usage_of(*keysym, evdev + 8).unwrap_or(0), *usage, "{name} by position");
            assert_eq!(android_keycode(*keysym), Some(*android), "{name} by meaning");
        }
        // Letters and F keys, in keyboard order.
        for (row, first) in [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)] {
            for (evdev, c) in (first..).zip(row.chars()) {
                let n = c as u32 - 'a' as u32;
                assert_eq!(hid_usage_of(c as u32, evdev + 8).map(u32::from), Some(4 + n), "{c}");
                assert_eq!(android_keycode(c as u32), Some(29 + n));
            }
        }
        for n in 0..24u32 {
            let evdev = match n {
                0..=9 => 59 + n,
                10 | 11 => 87 + n - 10,
                _ => 183 + n - 12,
            };
            let usage = if n < 12 { 0x3a + n } else { 0x68 + n - 12 };
            assert_eq!(hid_usage_of(0xffbe + n, evdev + 8).map(u32::from), Some(usage), "F{}", n + 1);
        }
        // Keys that must stay with this computer: power, sleep, wake, flight mode, touchpad, keyboard light, output.
        for (evdev, keysym) in
            [(116, 0x1008_ff2a), (142, 0x1008_ff2f), (143, 0x1008_ff2b), (247, 0x1008_ffb5), (530, 0x1008_ffa9), (228, 0x1008_ff04), (227, 0x1008_ff59)]
        {
            assert_eq!((hid_usage_of(keysym, evdev + 8), android_keycode(keysym)), (None, None), "{keysym:#x}");
        }
    }

    #[test]
    fn hid_usages_are_unique_and_on_the_keyboard() {
        let mut seen = std::collections::HashSet::new();
        for keycode in 0..512 {
            if let Some(u) = hid_usage(keycode) {
                assert!(seen.insert(u), "usage {u:#x} twice");
                assert!((4..=crate::hid::MAX_KEY_USAGE).contains(&u) || (0xe0..=0xe7).contains(&u));
            }
        }
    }

    #[test]
    fn digits_and_punctuation() {
        assert_eq!(android_keycode('0' as u32), Some(7));
        assert_eq!(android_keycode('9' as u32), Some(16));
        assert_eq!(android_keycode(0xffb0), Some(144));
        assert_eq!(android_keycode(0xffb9), Some(153));
        assert_eq!(android_keycode(0xffaf), Some(154));
        assert_eq!(android_keycode(';' as u32), Some(74));
        assert_eq!(android_keycode('^' as u32), None);
        assert_eq!(android_keycode_by_position(10), Some(8));
        assert_eq!(android_keycode_by_position(19), Some(7));
    }
}
