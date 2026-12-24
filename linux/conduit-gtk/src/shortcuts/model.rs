//! Pure key combo model (port of the combo half of `Helpers/KeyboardShortcuts.swift`): modifiers,
//! a whitelisted key set named by X keysym (the names GTK accelerators and the GlobalShortcuts
//! portal both use), parsing and formatting. No GTK, no I/O.
//!
//! Three spellings of one combo:
//! - GTK accelerator, for `set_accels_for_action` and the JSON file: `<Control><Alt>Left`
//! - portal trigger (xdg "shortcuts" spec), for `BindShortcuts`: `CTRL+ALT+Left`
//! - display, for people: `Ctrl+Alt+←`

use std::fmt;

/// Ctrl, Alt, Shift and Super. Other bits (Caps Lock, Num Lock, Hyper) are never part of a combo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const CTRL: Modifiers = Modifiers(1);
    pub const ALT: Modifiers = Modifiers(2);
    pub const SHIFT: Modifiers = Modifiers(4);
    pub const SUPER: Modifiers = Modifiers(8);

    /// Display / accelerator order.
    const ORDER: [(Modifiers, &'static str, &'static str, &'static str); 4] = [
        (Modifiers::CTRL, "Ctrl", "<Control>", "CTRL"),
        (Modifiers::ALT, "Alt", "<Alt>", "ALT"),
        (Modifiers::SHIFT, "Shift", "<Shift>", "SHIFT"),
        (Modifiers::SUPER, "Super", "<Super>", "LOGO"),
    ];

    pub fn bits(self) -> u8 {
        self.0
    }

    pub fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Ctrl, Alt or Super: what turns a typing key into a shortcut. Shift alone does not.
    pub fn has_chord_modifier(self) -> bool {
        self.0 & (Self::CTRL.0 | Self::ALT.0 | Self::SUPER.0) != 0
    }

    /// `Ctrl+Alt+` style prefix (empty for none).
    pub fn display_prefix(self) -> String {
        let mut s = String::new();
        for (m, label, _, _) in Self::ORDER {
            if self.contains(m) {
                s.push_str(label);
                s.push('+');
            }
        }
        s
    }

    /// One GTK accelerator token or portal / display word, case-insensitive.
    fn from_token(token: &str) -> Option<Modifiers> {
        let t = token.to_ascii_lowercase();
        Some(match t.as_str() {
            "control" | "ctrl" | "primary" | "ctl" => Modifiers::CTRL,
            "alt" | "mod1" => Modifiers::ALT,
            "shift" | "shft" => Modifiers::SHIFT,
            "super" | "logo" | "meta" | "mod4" | "win" => Modifiers::SUPER,
            _ => return None,
        })
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, rhs: Modifiers) -> Modifiers {
        Modifiers(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, rhs: Modifiers) {
        self.0 |= rhs.0;
    }
}

/// Every key a shortcut may use: (keysym name, display label). Anything else is refused, so a
/// damaged or hand-edited file can never register junk.
const KEYS: &[(&str, &str)] = &[
    ("a", "A"), ("b", "B"), ("c", "C"), ("d", "D"), ("e", "E"), ("f", "F"), ("g", "G"), ("h", "H"),
    ("i", "I"), ("j", "J"), ("k", "K"), ("l", "L"), ("m", "M"), ("n", "N"), ("o", "O"), ("p", "P"),
    ("q", "Q"), ("r", "R"), ("s", "S"), ("t", "T"), ("u", "U"), ("v", "V"), ("w", "W"), ("x", "X"),
    ("y", "Y"), ("z", "Z"),
    ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8"),
    ("9", "9"), ("0", "0"),
    ("comma", ","), ("period", "."), ("slash", "/"), ("semicolon", ";"), ("apostrophe", "'"),
    ("bracketleft", "["), ("bracketright", "]"), ("backslash", "\\"), ("minus", "-"), ("equal", "="),
    ("grave", "`"),
    ("space", "Space"), ("Return", "Enter"), ("Tab", "Tab"), ("Escape", "Esc"), ("BackSpace", "Backspace"),
    ("Delete", "Delete"), ("Insert", "Insert"), ("Home", "Home"), ("End", "End"), ("Page_Up", "Page Up"),
    ("Page_Down", "Page Down"), ("Left", "←"), ("Right", "→"), ("Up", "↑"), ("Down", "↓"),
    ("Print", "Print"), ("Pause", "Pause"), ("Menu", "Menu"),
    ("F1", "F1"), ("F2", "F2"), ("F3", "F3"), ("F4", "F4"), ("F5", "F5"), ("F6", "F6"), ("F7", "F7"),
    ("F8", "F8"), ("F9", "F9"), ("F10", "F10"), ("F11", "F11"), ("F12", "F12"), ("F13", "F13"),
    ("F14", "F14"), ("F15", "F15"), ("F16", "F16"), ("F17", "F17"), ("F18", "F18"), ("F19", "F19"),
    ("F20", "F20"), ("F21", "F21"), ("F22", "F22"), ("F23", "F23"), ("F24", "F24"),
    ("KP_0", "Num 0"), ("KP_1", "Num 1"), ("KP_2", "Num 2"), ("KP_3", "Num 3"), ("KP_4", "Num 4"),
    ("KP_5", "Num 5"), ("KP_6", "Num 6"), ("KP_7", "Num 7"), ("KP_8", "Num 8"), ("KP_9", "Num 9"),
    ("KP_Add", "Num +"), ("KP_Subtract", "Num -"), ("KP_Multiply", "Num *"), ("KP_Divide", "Num /"),
    ("KP_Enter", "Num Enter"), ("KP_Decimal", "Num ."),
    ("XF86AudioRaiseVolume", "Volume Up"), ("XF86AudioLowerVolume", "Volume Down"),
    ("XF86AudioMute", "Mute"), ("XF86AudioPlay", "Play"), ("XF86AudioNext", "Next Track"),
    ("XF86AudioPrev", "Previous Track"),
];

/// Other keysym names for keys in [`KEYS`].
const ALIASES: &[(&str, &str)] = &[
    ("Prior", "Page_Up"),
    ("Next", "Page_Down"),
    ("ISO_Left_Tab", "Tab"),
    ("Enter", "Return"),
    ("Esc", "Escape"),
    ("KP_Page_Up", "Page_Up"),
    ("Space", "space"),
];

/// Modifier keysyms: pressing one alone never completes a shortcut.
const MODIFIER_KEYSYMS: &[&str] = &[
    "Shift_L", "Shift_R", "Control_L", "Control_R", "Alt_L", "Alt_R", "Meta_L", "Meta_R", "Super_L",
    "Super_R", "Hyper_L", "Hyper_R", "ISO_Level3_Shift", "ISO_Level5_Shift", "Caps_Lock", "Shift_Lock",
    "Num_Lock", "Mode_switch",
];

/// One key, by its canonical keysym name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(&'static str);

impl Key {
    /// The canonical key for a keysym name (`Left`, `a`, `A`, `Prior`, `F5`), or `None` for keys
    /// shortcuts can't use.
    pub fn from_name(name: &str) -> Option<Key> {
        let name = ALIASES.iter().find(|(alias, _)| *alias == name).map(|(_, to)| *to).unwrap_or(name);
        KEYS.iter()
            .find(|(n, _)| *n == name)
            .or_else(|| KEYS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)))
            .map(|&(n, _)| Key(n))
    }

    /// Whether `keysym` names a modifier key (`Shift_L`, `Super_R`, ...).
    pub fn is_modifier_keysym(keysym: &str) -> bool {
        MODIFIER_KEYSYMS.contains(&keysym)
    }

    /// Keysym name, as GTK accelerators and portal triggers spell it.
    pub fn name(self) -> &'static str {
        self.0
    }

    /// `←`, `A`, `Space`, `F5`.
    pub fn label(self) -> &'static str {
        KEYS.iter().find(|(n, _)| *n == self.0).map(|(_, l)| *l).unwrap_or(self.0)
    }

    /// F1 ... F24.
    pub fn is_function(self) -> bool {
        let rest = self.0.strip_prefix('F');
        rest.is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
    }

    /// Volume and playback keys.
    pub fn is_media(self) -> bool {
        self.0.starts_with("XF86")
    }

    /// Keys that make sense on their own (no modifier needed).
    pub fn works_alone(self) -> bool {
        self.is_function() || self.is_media()
    }
}

/// Why a combo string did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    UnknownModifier(String),
    UnknownKey(String),
    Malformed,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => f.write_str("empty shortcut"),
            ParseError::UnknownModifier(m) => write!(f, "unknown modifier {m:?}"),
            ParseError::UnknownKey(k) => write!(f, "unsupported key {k:?}"),
            ParseError::Malformed => f.write_str("malformed shortcut"),
        }
    }
}

impl std::error::Error for ParseError {}

/// One key plus modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyCombo {
    pub key: Key,
    pub mods: Modifiers,
}

impl KeyCombo {
    pub const fn new(key: Key, mods: Modifiers) -> KeyCombo {
        KeyCombo { key, mods }
    }

    /// Catalogue helper: `name` must be in the key table (checked by the catalogue tests).
    pub(crate) fn of(name: &'static str, mods: Modifiers) -> KeyCombo {
        KeyCombo { key: Key::from_name(name).unwrap_or(Key("space")), mods }
    }

    /// Parses a GTK accelerator (`<Control><Alt>Left`, `<Primary>m`) or a `+` separated combo
    /// (`CTRL+ALT+Left`, `Ctrl+Shift+m`). Modifier names are case-insensitive.
    pub fn parse(s: &str) -> Result<KeyCombo, ParseError> {
        let s = s.trim();
        if s.is_empty() {
            return Err(ParseError::Empty);
        }
        let mut mods = Modifiers::NONE;
        let key_name = if s.starts_with('<') {
            let mut rest = s;
            while let Some(after) = rest.strip_prefix('<') {
                let end = after.find('>').ok_or(ParseError::Malformed)?;
                let token = &after[..end];
                mods |= Modifiers::from_token(token).ok_or_else(|| ParseError::UnknownModifier(token.to_owned()))?;
                rest = &after[end + 1..];
            }
            rest
        } else {
            let parts: Vec<&str> = s.split('+').map(str::trim).collect();
            let (key, prefix) = parts.split_last().ok_or(ParseError::Malformed)?;
            for token in prefix {
                if token.is_empty() {
                    return Err(ParseError::Malformed);
                }
                mods |= Modifiers::from_token(token).ok_or_else(|| ParseError::UnknownModifier((*token).to_owned()))?;
            }
            *key
        };
        if key_name.is_empty() {
            return Err(ParseError::Empty);
        }
        let key = Key::from_name(key_name).ok_or_else(|| ParseError::UnknownKey(key_name.to_owned()))?;
        Ok(KeyCombo { key, mods })
    }

    /// `<Control><Alt>Left`: for `gtk::Application::set_accels_for_action`, `gtk::ShortcutLabel`
    /// and the JSON file.
    pub fn to_accel(self) -> String {
        let mut s = String::new();
        for (m, _, accel, _) in Modifiers::ORDER {
            if self.mods.contains(m) {
                s.push_str(accel);
            }
        }
        s.push_str(self.key.name());
        s
    }

    /// `CTRL+ALT+Left`: the GlobalShortcuts portal's `preferred_trigger` format.
    pub fn to_portal_trigger(self) -> String {
        let mut s = String::new();
        for (m, _, _, portal) in Modifiers::ORDER {
            if self.mods.contains(m) {
                s.push_str(portal);
                s.push('+');
            }
        }
        s.push_str(self.key.name());
        s
    }

    /// `Ctrl+Alt+←`.
    pub fn display(self) -> String {
        format!("{}{}", self.mods.display_prefix(), self.key.label())
    }

    /// Hyprland `bind = ` modifier list (`CTRL ALT`) and key, for the setup hint.
    pub fn hyprland_bind(self) -> (String, &'static str) {
        let mut parts = Vec::new();
        for (m, _, _, portal) in Modifiers::ORDER {
            if self.mods.contains(m) {
                parts.push(if portal == "LOGO" { "SUPER" } else { portal });
            }
        }
        (parts.join(" "), self.key.name())
    }
}

impl fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_key_round_trips_through_every_spelling() {
        for (name, _) in KEYS {
            let key = Key::from_name(name).expect("table key");
            assert_eq!(key.name(), *name);
            for mods in [Modifiers::NONE, Modifiers::CTRL, Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT | Modifiers::SUPER] {
                let combo = KeyCombo::new(key, mods);
                assert_eq!(KeyCombo::parse(&combo.to_accel()), Ok(combo), "{}", combo.to_accel());
                assert_eq!(KeyCombo::parse(&combo.to_portal_trigger()), Ok(combo), "{}", combo.to_portal_trigger());
            }
        }
    }

    #[test]
    fn table_names_are_unique_ignoring_case() {
        for (i, (a, _)) in KEYS.iter().enumerate() {
            for (b, _) in &KEYS[i + 1..] {
                assert!(!a.eq_ignore_ascii_case(b), "{a} / {b}");
            }
        }
    }

    #[test]
    fn parses_gtk_accelerators() {
        let c = KeyCombo::parse("<Control><Alt>Left").expect("parse");
        assert_eq!(c.mods, Modifiers::CTRL | Modifiers::ALT);
        assert_eq!(c.key.name(), "Left");
        assert_eq!(KeyCombo::parse("<Primary>M"), KeyCombo::parse("<Ctrl>m"));
        assert_eq!(KeyCombo::parse("<Primary>m").map(|c| c.to_accel()), Ok("<Control>m".to_owned()));
        assert_eq!(KeyCombo::parse("<Mod1><Shift>Prior").map(|c| c.to_accel()), Ok("<Alt><Shift>Page_Up".to_owned()));
        assert_eq!(KeyCombo::parse("F5").map(|c| c.mods), Ok(Modifiers::NONE));
    }

    #[test]
    fn parses_portal_and_human_forms() {
        assert_eq!(KeyCombo::parse("CTRL+ALT+b"), KeyCombo::parse("<Control><Alt>b"));
        assert_eq!(KeyCombo::parse("Ctrl + Shift + M"), KeyCombo::parse("<Control><Shift>m"));
        assert_eq!(KeyCombo::parse("LOGO+space").map(|c| c.mods), Ok(Modifiers::SUPER));
    }

    #[test]
    fn refuses_junk() {
        assert_eq!(KeyCombo::parse(""), Err(ParseError::Empty));
        assert_eq!(KeyCombo::parse("<Control>"), Err(ParseError::Empty));
        assert_eq!(KeyCombo::parse("<Control"), Err(ParseError::Malformed));
        assert!(matches!(KeyCombo::parse("<Hyper>a"), Err(ParseError::UnknownModifier(_))));
        assert!(matches!(KeyCombo::parse("<Control>exclam"), Err(ParseError::UnknownKey(_))));
        assert!(matches!(KeyCombo::parse("Ctrl+Shift_L"), Err(ParseError::UnknownKey(_))));
        assert_eq!(KeyCombo::parse("Ctrl++a"), Err(ParseError::Malformed));
        assert!(matches!(KeyCombo::parse("$(rm -rf)"), Err(ParseError::UnknownKey(_))));
    }

    #[test]
    fn formats_for_people_and_portals() {
        let c = KeyCombo::of("Left", Modifiers::CTRL | Modifiers::ALT);
        assert_eq!(c.display(), "Ctrl+Alt+←");
        assert_eq!(c.to_portal_trigger(), "CTRL+ALT+Left");
        assert_eq!(c.to_accel(), "<Control><Alt>Left");
        let s = KeyCombo::of("m", Modifiers::SHIFT | Modifiers::CTRL | Modifiers::SUPER);
        assert_eq!(s.display(), "Ctrl+Shift+Super+M");
        assert_eq!(s.to_portal_trigger(), "CTRL+SHIFT+LOGO+m");
        assert_eq!(s.hyprland_bind(), ("CTRL SHIFT SUPER".to_owned(), "m"));
        assert_eq!(KeyCombo::of("space", Modifiers::CTRL).display(), "Ctrl+Space");
    }

    #[test]
    fn key_classes() {
        assert!(Key::from_name("F12").is_some_and(Key::works_alone));
        assert!(Key::from_name("XF86AudioMute").is_some_and(Key::works_alone));
        assert!(!Key::from_name("a").is_some_and(Key::works_alone));
        assert!(!Key::from_name("Left").is_some_and(Key::is_function));
        assert!(Key::is_modifier_keysym("Super_L"));
        assert!(!Key::is_modifier_keysym("a"));
        assert!(Modifiers::SUPER.has_chord_modifier());
        assert!(!Modifiers::SHIFT.has_chord_modifier());
    }
}
