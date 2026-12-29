//! What the keyboard and the touchpad do in PC Mode. One table ([`SHORTCUTS`]) drives both the shell
//! ([`combo`]) and the list the user sees (`shortcut_sheet.rs`), so they cannot differ. The user's own
//! keys from Settings ([`of_action`], [`OWN_ONLY`]) count beside them.
//! Everything that is not in it goes to the phone. No widgets, no phone code; unit-tested.

use super::model::{AppEntry, Level, TileSnap, WindowInfo};
use crate::embed::touchpad::Direction;
use crate::shortcuts::{KeyCombo, ShortcutAction, ShortcutScope};
use conduit_mirror::keys::{android_keycode_by_position, keycode};
use gtk::gdk::{Key as K, ModifierType as M};

/// Something the shell does itself; the keys for it never reach the phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combo {
    /// A tap of Super does the same.
    Launcher,
    /// Alt+Tab, held: previews; quick: straight to the other window.
    Switch { forward: bool },
    /// Straight to the next window, without previews.
    Next { forward: bool },
    TaskView,
    Desktop,
    Quick,
    Notifications,
    Shortcuts,
    Snap(TileSnap),
    Maximize,
    /// Back to a normal frame, then minimized.
    Lower,
    /// Like a click on that dock item.
    Dock(usize),
    CloseWindow,
    /// Android's Back.
    Back,
    Files,
    Settings,
    Screenshot,
    /// The next input language of the phone's keyboard.
    Language,
    /// This computer's screen: PC Mode holds the desktop's own shortcut for it.
    Lock,
    Volume(Change),
    Brightness { up: bool },
    /// Give the shortcuts back to this computer.
    Release,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Up,
    Down,
    Mute,
}

impl Combo {
    /// Goes on while the key is held.
    pub fn repeats(self) -> bool {
        matches!(self, Combo::Switch { .. } | Combo::Volume(Change::Up | Change::Down) | Combo::Brightness { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Go,
    Windows,
    Layouts,
    Phone,
    Computer,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Go, Group::Windows, Group::Layouts, Group::Phone, Group::Computer];

    pub fn title(self) -> &'static str {
        match self {
            Group::Go => "Open and switch",
            Group::Windows => "Windows",
            Group::Layouts => "Layouts",
            Group::Phone => "Phone",
            Group::Computer => "This computer",
        }
    }
}

pub type Chord = (M, K);

pub struct Shortcut {
    pub combo: Combo,
    pub group: Group,
    pub text: &'static str,
    /// All of these do it; the first ones are shown.
    pub keys: &'static [Chord],
}

const NONE: M = M::empty();
const SUP: M = M::SUPER_MASK;
const ALT: M = M::ALT_MASK;
const CTRL: M = M::CONTROL_MASK;
const SHIFT: M = M::SHIFT_MASK;
const ALT_SHIFT: M = ALT.union(SHIFT);
const SUP_SHIFT: M = SUP.union(SHIFT);

const fn row(combo: Combo, group: Group, text: &'static str, keys: &'static [Chord]) -> Shortcut {
    Shortcut { combo, group, text, keys }
}

/// [`Combo::Dock`] has one row for all nine numbers.
pub static SHORTCUTS: &[Shortcut] = &[
    row(Combo::Launcher, Group::Go, "All apps", &[(CTRL, K::Escape), (NONE, K::Search)]),
    row(Combo::Switch { forward: true }, Group::Go, "Switch windows; hold Alt to choose", &[(ALT, K::Tab)]),
    row(Combo::Switch { forward: false }, Group::Go, "Switch the other way round", &[(ALT_SHIFT, K::Tab)]),
    row(Combo::Next { forward: true }, Group::Go, "Next window", &[(ALT, K::Escape)]),
    row(Combo::Next { forward: false }, Group::Go, "Previous window", &[(ALT_SHIFT, K::Escape)]),
    row(Combo::Dock(0), Group::Go, "Apps on the taskbar, by place", &[(SUP, K::_1)]),
    row(Combo::Files, Group::Go, "Files on the phone", &[(SUP, K::e), (NONE, K::Explorer)]),
    row(Combo::Settings, Group::Go, "Phone settings", &[(SUP, K::i)]),
    row(Combo::Shortcuts, Group::Go, "This list", &[(SUP, K::slash)]),
    row(Combo::TaskView, Group::Windows, "Overview of all windows", &[(SUP, K::Tab)]),
    row(Combo::Desktop, Group::Windows, "Show the desktop", &[(SUP, K::d), (NONE, K::HomePage)]),
    row(Combo::Maximize, Group::Windows, "Maximize", &[(SUP, K::Up)]),
    row(Combo::Lower, Group::Windows, "Normal size, then minimize", &[(SUP, K::Down)]),
    row(Combo::Snap(TileSnap::Left), Group::Windows, "Left half", &[(SUP, K::Left), (SUP_SHIFT, K::Left)]),
    row(Combo::Snap(TileSnap::Right), Group::Windows, "Right half", &[(SUP, K::Right), (SUP_SHIFT, K::Right)]),
    row(Combo::CloseWindow, Group::Windows, "Close the window", &[(ALT, K::F4)]),
    row(Combo::Fullscreen, Group::Windows, "PC Mode in full screen or a window", &[(NONE, K::F11)]),
    row(Combo::Back, Group::Phone, "Back", &[(ALT, K::Left), (SUP, K::BackSpace), (NONE, K::Back)]),
    row(Combo::Notifications, Group::Phone, "Notifications and calendar", &[(SUP, K::n)]),
    row(Combo::Quick, Group::Phone, "Quick Settings", &[(SUP, K::a)]),
    row(Combo::Language, Group::Phone, "Next input language", &[(SUP, K::space)]),
    row(Combo::Volume(Change::Up), Group::Phone, "Louder", &[(NONE, K::AudioRaiseVolume)]),
    row(Combo::Volume(Change::Down), Group::Phone, "Quieter", &[(NONE, K::AudioLowerVolume)]),
    row(Combo::Volume(Change::Mute), Group::Phone, "Sound off or on", &[(NONE, K::AudioMute)]),
    row(Combo::Brightness { up: true }, Group::Phone, "Phone screen brighter", &[(NONE, K::MonBrightnessUp)]),
    row(Combo::Brightness { up: false }, Group::Phone, "Phone screen darker", &[(NONE, K::MonBrightnessDown)]),
    row(Combo::Screenshot, Group::Computer, "Copy a picture of the desktop", &[(NONE, K::Print), (SUP, K::s), (SUP_SHIFT, K::s)]),
    row(Combo::Lock, Group::Computer, "Lock this computer", &[(SUP, K::l)]),
    row(Combo::Release, Group::Computer, "Give shortcuts back to this computer", &[(SUP, K::Escape)]),
];

/// What only has the keys the user gives it in Settings (the layouts come with some).
pub const OWN_ONLY: [(Group, ShortcutAction, &str); 9] = [
    (Group::Windows, ShortcutAction::PcMonocle, "Maximize, or normal size again"),
    (Group::Windows, ShortcutAction::PcMinimizeWindow, "Minimize"),
    (Group::Layouts, ShortcutAction::PcLayout1, "Two, half and half"),
    (Group::Layouts, ShortcutAction::PcLayout2, "Two, the left one larger"),
    (Group::Layouts, ShortcutAction::PcLayout3, "One large, the others beside it"),
    (Group::Layouts, ShortcutAction::PcLayout4, "Four in a square"),
    (Group::Layouts, ShortcutAction::PcLayout5, "One at a time"),
    (Group::Phone, ShortcutAction::PcScreenOff, "Phone's own screen on or off"),
    (Group::Computer, ShortcutAction::PcStop, "Close PC Mode"),
];

/// Keys worth knowing that the phone handles itself.
pub const ON_THE_PHONE: [(&str, &str); 3] = [
    ("Esc", "Closes dialogs and menus"),
    ("Ctrl + C, V, X, Z, T, W", "Go to the app, as on any computer"),
    ("Play, Next, Previous, Stop", "Music and video on the phone"),
];

/// Pointer and touchpad, after the keys of game mode. The swipes are those of [`swipe`].
pub const POINTER: [(&str, &str); 6] = [
    ("Drop files on a window, or Ctrl + V", "Hand files or a picture to that app"),
    ("Two fingers", "Scroll, in both directions"),
    ("Pinch", "Zoom at the pointer"),
    ("Two fingers right, at the left edge", "Back"),
    ("Shift + right click", "Long press"),
    ("Side buttons", "Back and forward"),
];

pub const SWIPES: [(&str, &str); 4] = [
    ("Three fingers up", "Overview of all windows"),
    ("Three fingers down", "Show the desktop"),
    ("Three fingers sideways", "Switch windows"),
    ("Four fingers up", "All apps"),
];

/// What a swipe with three fingers or more does. Sideways it is Alt+Tab, held until the fingers leave.
pub fn swipe(fingers: u32, to: Direction) -> Option<Combo> {
    Some(match (fingers, to) {
        (..=2, _) => return None,
        (4.., Direction::Up) => Combo::Launcher,
        (_, Direction::Up) => Combo::TaskView,
        (_, Direction::Down) => Combo::Desktop,
        (_, Direction::Right) => Combo::Switch { forward: true },
        (_, Direction::Left) => Combo::Switch { forward: false },
    })
}

/// One name for keys that come under several, and no Shift where a layout only needs it to reach the sign.
fn plain(key: K, mods: M) -> Chord {
    let m = mods & (SHIFT | CTRL | ALT | SUP);
    match key.to_lower() {
        K::ISO_Left_Tab | K::KP_Tab => (m, K::Tab),
        K::slash | K::question | K::KP_Divide => (m - SHIFT, K::slash),
        K::KP_Left => (m, K::Left),
        K::KP_Right => (m, K::Right),
        K::KP_Up => (m, K::Up),
        K::KP_Down => (m, K::Down),
        k => (m, k),
    }
}

/// The shell's meaning of a key press, or `None` when it belongs to the panel or the phone.
pub fn combo(key: K, mods: M) -> Option<Combo> {
    let chord = plain(key, mods);
    if let (SUP, k) = chord {
        if let Some(d) = k.to_unicode().and_then(|c| c.to_digit(10)).filter(|d| *d > 0) {
            return Some(Combo::Dock(d as usize - 1));
        }
    }
    SHORTCUTS.iter().find(|s| s.keys.contains(&chord)).map(|s| s.combo)
}

/// What a key press means with the user's own keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Shell(Combo),
    /// Not the shell's to do: whoever handles the shortcut (`shortcuts::handlers`).
    Action(ShortcutAction),
}

/// What the shell does for a shortcut of Settings.
pub fn of_action(a: ShortcutAction) -> Option<Combo> {
    Some(match a {
        ShortcutAction::PcSnapLeft => Combo::Snap(TileSnap::Left),
        ShortcutAction::PcSnapRight => Combo::Snap(TileSnap::Right),
        ShortcutAction::PcFocusNext => Combo::Next { forward: true },
        ShortcutAction::PcFocusPrevious => Combo::Next { forward: false },
        ShortcutAction::PcCloseWindow => Combo::CloseWindow,
        ShortcutAction::PcToggleAppDrawer => Combo::Launcher,
        ShortcutAction::PcBack => Combo::Back,
        ShortcutAction::PcHome => Combo::Desktop,
        ShortcutAction::PcOverview => Combo::TaskView,
        ShortcutAction::PcQuickSettings => Combo::Quick,
        ShortcutAction::PcNotifications => Combo::Notifications,
        ShortcutAction::PcScreenshot => Combo::Screenshot,
        ShortcutAction::PcShortcutList => Combo::Shortcuts,
        ShortcutAction::PcVolumeUp => Combo::Volume(Change::Up),
        ShortcutAction::PcVolumeDown => Combo::Volume(Change::Down),
        ShortcutAction::PcMute => Combo::Volume(Change::Mute),
        ShortcutAction::PcBrightnessUp => Combo::Brightness { up: true },
        ShortcutAction::PcBrightnessDown => Combo::Brightness { up: false },
        _ => return None,
    })
}

/// The shortcut in Settings that does the same.
pub fn editable(c: Combo) -> Option<ShortcutAction> {
    ShortcutAction::in_scope(ShortcutScope::PcMode).find(|a| of_action(*a) == Some(c))
}

/// These come without keys in Settings: the user's take the place of the fixed ones. All others count beside
/// them.
fn steps_aside(c: Combo) -> bool {
    matches!(c, Combo::Quick | Combo::Notifications)
}

fn own_chord(keys: Option<KeyCombo>) -> Option<Chord> {
    keys.and_then(crate::shortcuts::chord).map(|(k, m)| plain(k, m))
}

/// [`combo`] and the user's own keys, which come first. In this window nobody else looks at them: the
/// desktop's shortcuts are held off while it has the keyboard.
pub fn meaning(key: K, mods: M) -> Option<Press> {
    meaning_with(key, mods, crate::shortcuts::combo)
}

fn meaning_with(key: K, mods: M, own: impl Fn(ShortcutAction) -> Option<KeyCombo>) -> Option<Press> {
    let chord = plain(key, mods);
    if let Some(a) = ShortcutAction::in_scope(ShortcutScope::PcMode).find(|a| own_chord(own(*a)) == Some(chord)) {
        return Some(of_action(a).map_or(Press::Action(a), Press::Shell));
    }
    let replaced = |c: &Combo| steps_aside(*c) && editable(*c).and_then(&own).is_some();
    combo(key, mods).filter(|c| !replaced(c)).map(Press::Shell)
}

/// The key a shortcut means. Letters of another alphabet go by their place on the keyboard, and so do the
/// numbers with Super (a French keyboard needs Shift for them).
pub fn shortcut_key(key: K, code: u32, mods: M) -> K {
    let sup = mods.contains(SUP);
    if !sup && !mods.intersects(CTRL | ALT) {
        return key;
    }
    let is_ascii = |k: K| k.to_unicode().is_none_or(|c| c.is_ascii());
    let digit_row = sup && !mods.contains(SHIFT) && (10..=18).contains(&code);
    if is_ascii(key) && !digit_row {
        return key;
    }
    match android_keycode_by_position(code) {
        Some(n @ 8..=16) if digit_row => char::from_digit(n - 7, 10),
        Some(n) if n.checked_sub(keycode::A).is_some_and(|l| l < 26) => u8::try_from(n - keycode::A).ok().map(|l| char::from(b'a' + l)),
        // KEYCODE_SLASH
        Some(76) => Some('/'),
        _ => None,
    }
    .and_then(|c| K::from_name(if c == '/' { "slash".to_owned() } else { c.to_string() }))
    .unwrap_or(key)
}

/// The names of the keys of a chord, as they are printed on a keyboard.
pub fn key_names(chord: &Chord) -> Vec<String> {
    let mods = [(CTRL, "Ctrl"), (ALT, "Alt"), (SUP, "Super"), (SHIFT, "Shift")];
    let mut out: Vec<String> = mods.iter().filter(|(m, _)| chord.0.contains(*m)).map(|(_, n)| (*n).to_owned()).collect();
    out.push(match chord.1 {
        K::Escape => "Esc".into(),
        K::Left => "←".into(),
        K::Right => "→".into(),
        K::Up => "↑".into(),
        K::Down => "↓".into(),
        K::space => "Space".into(),
        K::BackSpace => "Backspace".into(),
        K::slash => "/".into(),
        K::Print => "Print".into(),
        K::Explorer => "Files key".into(),
        K::HomePage => "Home key".into(),
        K::Search => "Search key".into(),
        K::AudioRaiseVolume => "Volume up".into(),
        K::AudioLowerVolume => "Volume down".into(),
        K::AudioMute => "Mute".into(),
        K::MonBrightnessUp => "Brightness up".into(),
        K::MonBrightnessDown => "Brightness down".into(),
        k => match k.to_unicode() {
            Some(c) if !c.is_control() => c.to_uppercase().collect(),
            _ => k.name().map(|n| n.to_string()).unwrap_or_default(),
        },
    });
    out
}

/// The rows of a group of the list.
pub fn rows(g: Group) -> impl Iterator<Item = &'static Shortcut> {
    SHORTCUTS.iter().filter(move |s| s.group == g)
}

/// What the list shows for a row now: for each chord the names of its keys.
pub fn shown(s: &Shortcut) -> Vec<Vec<String>> {
    let own = editable(s.combo).and_then(own_keys);
    if let (Some(k), true) = (&own, steps_aside(s.combo)) {
        return vec![k.clone()];
    }
    let mut keys: Vec<Vec<String>> = s.keys.iter().take(2).map(key_names).collect();
    match s.combo {
        // The tap is no chord; see `Shell`.
        Combo::Launcher => keys = vec![vec!["Super".to_owned()], keys.swap_remove(0)],
        Combo::Dock(_) => keys = vec![vec!["Super".to_owned(), "1 … 9".to_owned()]],
        // The same keys with Shift.
        Combo::Snap(_) => keys.truncate(1),
        _ => {}
    }
    if let Some(k) = own {
        keys.truncate(1);
        keys.push(k);
    }
    keys
}

/// The names of the user's keys for a shortcut.
pub fn own_keys(a: ShortcutAction) -> Option<Vec<String>> {
    own_chord(crate::shortcuts::combo(a)).map(|c| key_names(&c))
}

/// The window after the focused one. The order is that of their opening, so that pressing the key again and
/// again visits all of them; the phone's own order changes with every step.
pub fn next_window(windows: &[WindowInfo], forward: bool) -> Option<u32> {
    let mut ids: Vec<u32> = windows.iter().map(|w| w.id).collect();
    ids.sort_unstable();
    let n = ids.len();
    let at = windows.iter().find(|w| w.focused).and_then(|w| ids.iter().position(|i| *i == w.id));
    match at {
        Some(_) if n < 2 => None,
        Some(i) => ids.get((i + if forward { 1 } else { n - 1 }) % n).copied(),
        // Nothing in front: the last used one.
        None => windows.first().map(|w| w.id),
    }
}

/// The phone's file manager among its apps: the known ones first, then anything that calls itself one.
pub fn files_app(apps: &[AppEntry]) -> Option<&AppEntry> {
    const KNOWN: [&str; 9] = [
        "com.android.filemanager",
        "com.vivo.filemanager",
        "com.sec.android.app.myfiles",
        "com.mi.android.globalFileexplorer",
        "com.android.fileexplorer",
        "com.coloros.filemanager",
        "com.oneplus.filemanager",
        "com.google.android.apps.nbu.files",
        "com.google.android.documentsui",
    ];
    let known = KNOWN.iter().find_map(|p| apps.iter().find(|a| a.package == *p));
    known.or_else(|| {
        apps.iter().find(|a| {
            let l = a.label.to_lowercase();
            l == "files" || l == "file manager" || l == "my files" || a.package.to_lowercase().contains("filemanager")
        })
    })
}

/// The next level: fifteen steps from end to end, as on a phone.
pub fn stepped(l: Level, up: bool) -> u32 {
    let step = l.max.saturating_sub(l.min).div_ceil(15).max(1);
    let next = if up { l.value.saturating_add(step) } else { l.value.saturating_sub(step) };
    next.clamp(l.min, l.max.max(l.min))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::glib::translate::FromGlib;

    /// Every keysym a keyboard sends, with every set of modifiers.
    fn every_chord() -> impl Iterator<Item = Chord> {
        let keys = (0x20..0x100u32).chain(0xfe00..0x1_0000).chain(0x1008_fe00..0x1009_0000);
        keys.flat_map(|k| {
            (0..16u32).map(move |m| {
                let on = |bit: u32, v: M| if m & bit != 0 { v } else { NONE };
                (on(1, SHIFT) | on(2, CTRL) | on(4, ALT) | on(8, SUP), unsafe { K::from_glib(k) })
            })
        })
    }

    #[test]
    fn the_list_is_what_the_shell_does() {
        // Every chord in the list does what its row says ...
        for s in SHORTCUTS {
            assert!(!s.keys.is_empty() && !s.text.is_empty());
            for (m, k) in s.keys {
                assert_eq!(combo(*k, *m), Some(s.combo), "{}", s.text);
                // ... also with Caps Lock on.
                assert_eq!(combo(k.to_upper(), *m | M::LOCK_MASK), Some(s.combo));
            }
            assert_eq!(SHORTCUTS.iter().filter(|o| o.combo == s.combo).count(), 1, "{}", s.text);
            assert_eq!(SHORTCUTS.iter().filter(|o| o.text == s.text).count(), 1, "{}", s.text);
        }
        // ... and nothing the shell does is missing from it.
        let mut n = 0;
        for (m, k) in every_chord() {
            let Some(c) = combo(k, m) else { continue };
            n += 1;
            let row = if let Combo::Dock(i) = c {
                assert!(i < 9 && m == SUP);
                Combo::Dock(0)
            } else {
                c
            };
            assert!(SHORTCUTS.iter().any(|s| s.combo == row), "{c:?} is not in the list");
        }
        assert!(n > SHORTCUTS.len());
        assert_eq!(Group::ALL.into_iter().map(|g| rows(g).count()).sum::<usize>(), SHORTCUTS.len(), "every row is shown");
        for g in Group::ALL {
            assert!(rows(g).count() + OWN_ONLY.iter().filter(|(o, ..)| *o == g).count() > 0, "{}", g.title());
        }
        // The swipes in the list are the ones there are.
        for (fingers, to, c) in [
            (3, Direction::Up, Combo::TaskView),
            (3, Direction::Down, Combo::Desktop),
            (3, Direction::Right, Combo::Switch { forward: true }),
            (4, Direction::Up, Combo::Launcher),
        ] {
            assert_eq!(swipe(fingers, to), Some(c));
        }
        let text = |c: Combo| SHORTCUTS.iter().find(|s| s.combo == c).map(|s| s.text);
        assert_eq!([text(Combo::TaskView), text(Combo::Desktop), text(Combo::Launcher)], [SWIPES[0], SWIPES[1], SWIPES[3]].map(|s| Some(s.1)));
        assert_eq!(swipe(2, Direction::Up), None);
    }

    #[test]
    fn the_users_own_keys_replace_the_fixed_ones() {
        fn shell(p: Option<Press>) -> Option<Combo> {
            p.map(|p| match p {
                Press::Shell(c) => c,
                Press::Action(a) => panic!("{}", a.id()),
            })
        }
        let q = KeyCombo::parse("<Control><Alt>q").ok();
        let with = |k: K, m: M| shell(meaning_with(k, m, |a| q.filter(|_| a == ShortcutAction::PcQuickSettings)));
        assert_eq!(with(K::q, CTRL | ALT), Some(Combo::Quick));
        assert_eq!(with(K::a, SUP), None, "Super+A steps aside");
        assert_eq!(with(K::n, SUP), Some(Combo::Notifications), "the other one stays");
        assert_eq!(with(K::d, SUP), Some(Combo::Desktop));
        let shifted = KeyCombo::parse("<Control><Shift>q").ok();
        let with = |k: K, m: M| shell(meaning_with(k, m, |a| shifted.filter(|_| a == ShortcutAction::PcNotifications)));
        assert_eq!(with(K::Q, CTRL | SHIFT), Some(Combo::Notifications), "Shift makes it a capital letter");
        assert_eq!(with(K::q, CTRL), None);
        // Unassigned, as shipped: the fixed ones.
        assert_eq!(shell(meaning(K::a, SUP)), Some(Combo::Quick));
        assert_eq!(meaning(K::q, CTRL | ALT), None);
    }

    #[test]
    fn the_shortcuts_of_settings_work_in_the_window() {
        let both = CTRL | ALT;
        for a in ShortcutAction::in_scope(ShortcutScope::PcMode) {
            let Some((k, m)) = a.default_combo().and_then(crate::shortcuts::chord) else { continue };
            assert_eq!(meaning(k, m), Some(of_action(a).map_or(Press::Action(a), Press::Shell)), "{}", a.id());
        }
        assert_eq!(meaning(K::equal, both), Some(Press::Shell(Combo::Volume(Change::Up))));
        assert_eq!(meaning(K::_2, both), Some(Press::Action(ShortcutAction::PcLayout2)));
        // The keys made for it stay, whatever the user chose.
        assert_eq!(meaning(K::AudioRaiseVolume, NONE), Some(Press::Shell(Combo::Volume(Change::Up))));
        assert_eq!(meaning(K::Left, SUP), Some(Press::Shell(Combo::Snap(TileSnap::Left))));
        // The user's come first.
        let own = KeyCombo::parse("<Super>d").ok();
        assert_eq!(meaning_with(K::d, SUP, |a| own.filter(|_| a == ShortcutAction::PcStop)), Some(Press::Action(ShortcutAction::PcStop)));
    }

    #[test]
    fn every_shortcut_of_settings_is_in_the_list_once() {
        for a in ShortcutAction::in_scope(ShortcutScope::PcMode) {
            let fixed = SHORTCUTS.iter().filter(|s| of_action(a) == Some(s.combo)).count();
            let own = OWN_ONLY.iter().filter(|(_, o, text)| *o == a && !text.is_empty()).count();
            assert_eq!(fixed + own, 1, "{}", a.id());
        }
        let keys = |c: Combo| SHORTCUTS.iter().find(|s| s.combo == c).map(shown).unwrap_or_default();
        assert_eq!(keys(Combo::Volume(Change::Mute)), [vec!["Mute"], vec!["Ctrl", "Alt", "0"]]);
        assert_eq!(keys(Combo::Launcher), [vec!["Super"], vec!["Ctrl", "Alt", "Space"]]);
        assert_eq!(keys(Combo::Back).len(), 2);
        assert_eq!(keys(Combo::Quick), [["Super", "A"]]);
    }

    #[test]
    fn keys_of_the_apps_reach_the_phone() {
        for k in [K::a, K::c, K::v, K::x, K::z, K::s, K::t, K::w, K::n, K::f, K::l, K::p, K::r, K::Tab, K::Return, K::space, K::F4, K::F5, K::plus, K::Left] {
            for m in [CTRL, CTRL | SHIFT] {
                assert_eq!(combo(k, m), None, "Ctrl+{k:?}");
            }
        }
        let plain = [K::Escape, K::Tab, K::Return, K::space, K::Home, K::End, K::Page_Up, K::Page_Down, K::Insert, K::Delete, K::Menu, K::Pause];
        let media = [K::AudioPlay, K::AudioPause, K::AudioNext, K::AudioPrev, K::AudioStop, K::Forward, K::Caps_Lock, K::Num_Lock];
        let f = [K::F1, K::F2, K::F3, K::F4, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10, K::F12];
        for k in plain.into_iter().chain(media).chain(f).chain([K::Up, K::Down, K::Left, K::Right, K::KP_5, K::slash]) {
            assert_eq!(combo(k, NONE), None, "{k:?}");
            assert_eq!(combo(k, SHIFT), None, "Shift+{k:?}");
        }
        assert_eq!(combo(K::_0, SUP), None);
        assert_eq!(combo(K::Tab, CTRL), None, "the next tab");
    }

    #[test]
    fn shortcuts_work_on_other_layouts() {
        // Russian: в is on the D key, т on N. AZERTY: & is on 1. German: / is Shift+7.
        let key = |k: K, code, m| combo(shortcut_key(k, code, m), m);
        assert_eq!(key(K::Cyrillic_ve, 40, SUP), Some(Combo::Desktop));
        assert_eq!(key(K::Cyrillic_te, 57, SUP), Some(Combo::Notifications));
        assert_eq!(key(K::period, 61, SUP), None);
        assert_eq!(key(K::ampersand, 10, SUP), Some(Combo::Dock(0)));
        assert_eq!(key(K::_9, 18, SUP), Some(Combo::Dock(8)));
        assert_eq!(key(K::slash, 16, SUP | SHIFT), Some(Combo::Shortcuts));
        assert_eq!(key(K::question, 61, SUP | SHIFT), Some(Combo::Shortcuts));
        // Dvorak: what is printed counts.
        assert_eq!(key(K::d, 43, SUP), Some(Combo::Desktop));
        assert_eq!(shortcut_key(K::Cyrillic_ve, 40, NONE), K::Cyrillic_ve, "typing is left alone");
        assert_eq!(shortcut_key(K::Left, 113, SUP), K::Left);
    }

    #[test]
    fn names_are_what_is_printed_on_the_keys() {
        assert_eq!(key_names(&(ALT_SHIFT, K::Tab)), ["Alt", "Shift", "Tab"]);
        assert_eq!(key_names(&(SUP, K::l)), ["Super", "L"]);
        assert_eq!(key_names(&(SUP, K::BackSpace)), ["Super", "Backspace"]);
        assert_eq!(key_names(&(NONE, K::F11)), ["F11"]);
        for s in SHORTCUTS {
            assert!(key_names(&s.keys[0]).iter().all(|n| !n.is_empty() && !n.contains('_')), "{}", s.text);
        }
    }

    #[test]
    fn the_file_manager_is_found() {
        let app = |p: &str, l: &str| AppEntry::new(p, l, false);
        let apps = [app("x.notes", "Notes"), app("com.google.android.apps.nbu.files", "Files by G"), app("com.android.filemanager", "File Manager")];
        assert_eq!(files_app(&apps).map(|a| a.package.as_str()), Some("com.android.filemanager"));
        assert_eq!(files_app(&apps[..2]).map(|a| a.package.as_str()), Some("com.google.android.apps.nbu.files"));
        assert_eq!(files_app(&[app("a.b", "Files")]).map(|a| a.package.as_str()), Some("a.b"));
        assert!(files_app(&apps[..1]).is_none());
    }

    #[test]
    fn next_goes_round_all_windows() {
        let win = |id, focused| WindowInfo { id, package: "a.b".into(), title: None, focused, minimized: false, maximized: false, bounds: None };
        // The phone puts the focused one first.
        let mut order = vec![7, 3, 5];
        let mut seen = Vec::new();
        for _ in 0..3 {
            let w: Vec<WindowInfo> = order.iter().enumerate().map(|(i, id)| win(*id, i == 0)).collect();
            let next = next_window(&w, true).expect("a window");
            order.retain(|i| *i != next);
            order.insert(0, next);
            seen.push(next);
        }
        assert_eq!(seen, [3, 5, 7]);
        assert_eq!(next_window(&[win(3, true), win(7, false)], false), Some(7));
        assert_eq!(next_window(&[win(3, true)], true), None);
        assert_eq!(next_window(&[win(3, false), win(1, false)], true), Some(3));
        assert_eq!(next_window(&[], true), None);
    }

    #[test]
    fn levels_step_from_end_to_end() {
        let mut l = Level { value: 0, min: 0, max: 15 };
        assert_eq!((stepped(l, true), stepped(l, false)), (1, 0));
        l = Level { value: 250, min: 1, max: 255 };
        assert_eq!((stepped(l, true), stepped(l, false)), (255, 233));
        let mut n = 0;
        l.value = l.min;
        while l.value < l.max {
            l.value = stepped(l, true);
            n += 1;
        }
        assert_eq!(n, 15);
        assert_eq!(stepped(Level { value: 3, min: 3, max: 3 }, true), 3);
    }
}
