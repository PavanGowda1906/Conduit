//! "Ctrl+Alt+M" as Windows wants it. The names are the ones the settings page writes (`keyboard_shortcuts.dart`).

pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const SHIFT: u32 = 4;
pub const WIN: u32 = 8;

const NAMES: &[(&str, u32)] = &[
    ("backspace", 0x08), ("tab", 0x09), ("enter", 0x0D), ("pause", 0x13), ("esc", 0x1B), ("escape", 0x1B), ("space", 0x20),
    ("pgup", 0x21), ("pgdn", 0x22), ("end", 0x23), ("home", 0x24), ("left", 0x25), ("up", 0x26), ("right", 0x27),
    ("down", 0x28), ("prtscn", 0x2C), ("insert", 0x2D), ("delete", 0x2E), ("menu", 0x5D), ("num *", 0x6A), ("num -", 0x6D),
    ("num .", 0x6E), ("num /", 0x6F), ("scrlk", 0x91), ("mute", 0xAD), ("volume down", 0xAE), ("volume up", 0xAF),
    ("next track", 0xB0), ("previous track", 0xB1), ("stop media", 0xB2), ("play/pause", 0xB3), (";", 0xBA), ("=", 0xBB),
    (",", 0xBC), ("-", 0xBD), (".", 0xBE), ("/", 0xBF), ("`", 0xC0), ("[", 0xDB), ("\\", 0xDC), ("]", 0xDD), ("'", 0xDE),
];

fn key(name: &str) -> Option<u32> {
    let digits = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u32>().ok()).flatten();
    if let [b] = name.as_bytes() {
        if b.is_ascii_alphanumeric() {
            return Some(u32::from(b.to_ascii_uppercase()));
        }
    }
    if let Some(n) = name.strip_prefix('f').and_then(digits) {
        return (1..=24).contains(&n).then_some(0x6F + n);
    }
    if let Some(n) = name.strip_prefix("num ").and_then(digits) {
        return (n <= 9).then_some(0x60 + n);
    }
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, vk)| *vk)
}

/// Modifiers and virtual key. `None` without a modifier (except for F keys and media keys), with two keys or with a
/// name nobody knows: a lone letter would be taken away from every program.
pub fn parse(chord: &str) -> Option<(u32, u32)> {
    let text = chord.trim().to_lowercase();
    // "Num +" ends in the separator.
    let (text, plus) = match text.strip_suffix("num +") {
        Some(rest) => (rest.trim_end_matches(['+', ' ']).to_owned(), Some(0x6B)),
        None => (text, None),
    };
    let (mut mods, mut vk) = (0, plus);
    for part in text.split('+').map(str::trim) {
        match part {
            "ctrl" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "win" => mods |= WIN,
            "" if plus.is_some() && text.is_empty() => {}
            name if vk.is_none() => vk = Some(key(name)?),
            _ => return None,
        }
    }
    let vk = vk?;
    let alone = (0x70..=0x87).contains(&vk) || (0xAD..=0xB3).contains(&vk);
    (mods & !SHIFT != 0 || alone).then_some((mods, vk))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_settings_page_writes() {
        for (text, want) in [
            ("Ctrl+Alt+Shift+M", (CTRL | ALT | SHIFT, 0x4D)),
            ("Ctrl+Alt+Shift+,", (CTRL | ALT | SHIFT, 0xBC)),
            ("Win+Ctrl+1", (WIN | CTRL, 0x31)),
            ("F13", (0, 0x7C)),
            ("Ctrl+Num +", (CTRL, 0x6B)),
            ("Ctrl+Num 7", (CTRL, 0x67)),
            ("Play/Pause", (0, 0xB3)),
            (" ctrl + alt + pgup ", (CTRL | ALT, 0x21)),
        ] {
            assert_eq!(parse(text), Some(want), "{text}");
        }
    }

    #[test]
    fn refuses_what_would_take_a_plain_key_away() {
        for bad in ["", "M", "Shift+M", "Ctrl", "Ctrl+Alt", "Ctrl+M+N", "Ctrl+Nothing", "Ctrl+F25", "Ctrl++", "Ctrl+Num 10", "Num +"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
