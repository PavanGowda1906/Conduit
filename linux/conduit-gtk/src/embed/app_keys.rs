//! What apps get for the things people do with a keyboard and a mouse, app by app. Each row is
//! pressed key by key, the way GTK reports it, and must arrive whole: as a hardware keyboard (PC Mode) and
//! as key events (Mirror). What the app makes of it is the app's own business.

use super::*;
use crate::pcmode::{combo, shortcut_key};

/// (kind of app, what it does there, modifiers, keysym with Shift applied, evdev code, HID usage, Android key)
type Case = (&'static str, &'static str, &'static str, u32, u32, u8, u32);

const LEFT: (u32, u32, u8, u32) = (0xff51, 105, 0x50, 21);

const fn case(app: &'static str, does: &'static str, mods: &'static str, k: (u32, u32, u8, u32)) -> Case {
    (app, does, mods, k.0, k.1, k.2, k.3)
}

#[rustfmt::skip]
const CASES: &[Case] = &[
    case("browser", "new tab", "ctrl", (0x74, 20, 0x17, 48)),
    case("browser", "open the closed tab", "ctrl shift", (0x54, 20, 0x17, 48)),
    case("browser", "close the tab", "ctrl", (0x77, 17, 0x1a, 51)),
    case("browser", "address bar", "ctrl", (0x6c, 38, 0x0f, 40)),
    case("browser", "next tab", "ctrl", (0xff09, 15, 0x2b, 61)),
    case("browser", "previous tab", "ctrl shift", (0xfe20, 15, 0x2b, 61)),
    case("browser", "first tab", "ctrl", (0x31, 2, 0x1e, 8)),
    case("browser", "zoom in", "ctrl", (0x3d, 13, 0x2e, 70)),
    case("browser", "zoom out", "ctrl", (0x2d, 12, 0x2d, 69)),
    case("browser", "zoom back", "ctrl", (0x30, 11, 0x27, 7)),
    case("browser", "forward", "alt", (0xff53, 106, 0x4f, 22)),
    case("browser", "find in the page", "ctrl", (0x66, 33, 0x09, 34)),
    case("browser", "load again", "", (0xffc2, 63, 0x3e, 135)),
    case("browser", "load again", "ctrl", (0x72, 19, 0x15, 46)),
    case("browser", "a page down", "", (0x20, 57, 0x2c, 62)),
    case("editor", "select a letter", "shift", LEFT),
    case("editor", "a word to the left", "ctrl", LEFT),
    case("editor", "select a word", "ctrl shift", LEFT),
    case("editor", "select lines", "shift", (0xff54, 108, 0x51, 20)),
    case("editor", "start of the line", "", (0xff50, 102, 0x4a, 122)),
    case("editor", "select to the end", "shift", (0xff57, 107, 0x4d, 123)),
    case("editor", "end of the text", "ctrl", (0xff57, 107, 0x4d, 123)),
    case("editor", "undo", "ctrl", (0x7a, 44, 0x1d, 54)),
    case("editor", "redo", "ctrl shift", (0x5a, 44, 0x1d, 54)),
    case("editor", "redo", "ctrl", (0x79, 21, 0x1c, 53)),
    case("editor", "cut", "ctrl", (0x78, 45, 0x1b, 52)),
    case("editor", "copy", "ctrl", (0x63, 46, 0x06, 31)),
    case("editor", "paste", "ctrl", (0x76, 47, 0x19, 50)),
    case("editor", "paste as text", "ctrl shift", (0x56, 47, 0x19, 50)),
    case("editor", "everything", "ctrl", (0x61, 30, 0x04, 29)),
    case("editor", "save", "ctrl", (0x73, 31, 0x16, 47)),
    case("editor", "bold", "ctrl", (0x62, 48, 0x05, 30)),
    case("editor", "delete a word", "ctrl", (0xff08, 14, 0x2a, 67)),
    case("editor", "indent back", "shift", (0xfe20, 15, 0x2b, 61)),
    case("chat", "send", "", (0xff0d, 28, 0x28, 66)),
    case("chat", "a new line", "shift", (0xff0d, 28, 0x28, 66)),
    case("chat", "send", "ctrl", (0xff0d, 28, 0x28, 66)),
    case("video", "pause", "", (0x20, 57, 0x2c, 62)),
    case("video", "skip back", "", LEFT),
    case("video", "louder", "", (0xff52, 103, 0x52, 19)),
    case("video", "full screen", "", (0x66, 33, 0x09, 34)),
    case("files", "delete", "", (0xffff, 111, 0x4c, 112)),
    case("files", "rename", "", (0xffbf, 60, 0x3b, 132)),
    case("files", "load again", "", (0xffc2, 63, 0x3e, 135)),
    case("files", "select more", "shift", (0xff54, 108, 0x51, 20)),
    case("files", "open", "", (0xff0d, 28, 0x28, 66)),
    case("any", "close a dialog", "", (0xff1b, 1, 0x29, 111)),
    case("any", "the next field", "", (0xff09, 15, 0x2b, 61)),
    case("any", "context menu", "", (0xff67, 127, 0x65, 82)),
    case("any", "print", "ctrl", (0x70, 25, 0x13, 44)),
];

/// (name, keysym, evdev, state bit, HID bit of the first report byte, Android meta)
const MODS: [(&str, u32, u32, u32, u8, u32); 3] = [
    ("ctrl", 0xffe3, 29, CONTROL, 1, 0x1000),
    ("shift", 0xffe1, 42, SHIFT, 2, 0x1),
    ("alt", 0xffe9, 56, ALT, 4, 0x2),
];

fn track(o: &KeyOut, held: &mut Vec<u8>) {
    match o {
        KeyOut::Hid { usage, down } => {
            held.retain(|h| h != usage);
            if *down {
                held.push(*usage);
            }
        }
        KeyOut::DesktopPaste { then } => then.iter().for_each(|o| track(o, held)),
        _ => {}
    }
}

fn event(k: &mut Keys, down: bool, sym: u32, evdev: u32, state: u32, held: &mut Vec<u8>) -> Option<KeyOut> {
    let usage = keys::hid_usage_of(sym, evdev + 8);
    let unicode = char::from_u32(sym).filter(char::is_ascii_graphic);
    let out = if down {
        assert!(k.align(usage, state).is_empty(), "nothing to repair");
        k.press(Press { keyval: sym, hardware: evdev + 8, modifiers: state, unicode }, Im::Passed)
    } else {
        let out = k.lift(usage, evdev + 8, state);
        assert!(k.align(usage, state).is_empty(), "nothing to repair");
        out
    };
    out.iter().for_each(|o| track(o, held));
    out
}

/// Presses the case. The modifiers the phone holds while the key goes down, and what that key sent.
fn press_case(mode: KeyboardMode, c: &Case) -> (u8, Option<KeyOut>) {
    let mut k = Keys { mode, ..Keys::default() };
    let mods: Vec<_> = MODS.iter().filter(|m| c.2.contains(m.0)).collect();
    let (mut state, mut held) = (0, Vec::new());
    for m in &mods {
        event(&mut k, true, m.1, m.2, state, &mut held);
        state |= m.3;
    }
    let out = event(&mut k, true, c.3, c.4, state, &mut held);
    let is_held = |evdev: u32| keys::hid_usage(evdev + 8).is_some_and(|u| held.contains(&u));
    let byte = MODS.iter().filter(|m| is_held(m.2)).fold(0, |b, m| b | m.4);
    event(&mut k, false, c.3, c.4, state, &mut held);
    for m in mods.iter().rev() {
        event(&mut k, false, m.1, m.2, state, &mut held);
        state &= !m.3;
    }
    assert!(held.is_empty() && k.down.is_empty() && k.lent.is_empty(), "{}: {held:?} stays down", c.1);
    (byte, out)
}

#[test]
fn shortcuts_of_apps_arrive_whole() {
    use gtk::glib::translate::FromGlib;
    for c in CASES {
        let (app, does, mods, sym, evdev, usage, android) = *c;
        let name = format!("{app}: {does} ({mods})");
        let sum = |f: fn(&(&str, u32, u32, u32, u8, u32)) -> u32| MODS.iter().filter(|m| mods.contains(m.0)).fold(0, |s, m| s | f(m));
        // PC Mode's shell leaves it alone.
        let (key, state) = (unsafe { gdk::Key::from_glib(sym) }, gdk::ModifierType::from_bits_truncate(sum(|m| m.3)));
        assert_eq!(combo(shortcut_key(key, evdev + 8, state), state), None, "{name}");

        let (byte, out) = press_case(KeyboardMode::Hardware, c);
        let key = KeyOut::Hid { usage, down: true };
        assert_eq!(u32::from(byte), sum(|m| m.4.into()), "{name}: modifiers");
        match out {
            // The computer's clipboard goes first, then the app's own paste.
            Some(KeyOut::DesktopPaste { then }) => assert!(does.starts_with("paste") && then == [key], "{name}"),
            out => assert_eq!(out, Some(key), "{name}"),
        }

        let (_, out) = press_case(KeyboardMode::Text, c);
        match out {
            Some(KeyOut::DesktopPaste { .. }) => assert!(does.starts_with("paste"), "{name}"),
            Some(KeyOut::Key { down: true, keycode, meta, .. }) => {
                assert_eq!((keycode, meta & 0x1003), (android, sum(|m| m.5)), "{name}");
            }
            out => panic!("{name}: {out:?}"),
        }
    }
}

#[test]
fn the_mouse_in_apps() {
    let pc = InputOptions::desktop(PcModeRightClick::ContextMenu);
    let (a, b): (At, At) = ((0.5, 0.5), (0.6, 0.5));
    // Moves there, presses, drags, releases.
    let drag = |bit: u32, ctrl: bool| {
        let mut p = Pointers::default();
        let mut out = Vec::new();
        p.motion(a, true, &pc, &mut |o| out.push(o));
        p.press(bit, Some(a), ctrl, &pc, &mut |o| out.push(o));
        p.motion(b, true, &pc, &mut |o| out.push(o));
        p.release(bit, b, &mut |o| out.push(o));
        assert_eq!(p.held, 0);
        out
    };
    let real = |button: u32| {
        vec![
            Out::Move { at: a, held: 0 },
            Out::Button { down: true, at: a, button, held: button },
            Out::Move { at: b, held: button },
            Out::Button { down: false, at: b, button, held: 0 },
        ]
    };
    for bit in [button::PRIMARY, button::SECONDARY, button::TERTIARY] {
        assert_eq!(drag(bit, false), real(bit));
    }
    // A link opens in a new tab: the phone can't be told of Ctrl, but browsers know the middle button.
    assert_eq!(drag(button::PRIMARY, true), real(button::TERTIARY));
    assert_eq!(drag(button::SECONDARY, true), real(button::SECONDARY));
}
