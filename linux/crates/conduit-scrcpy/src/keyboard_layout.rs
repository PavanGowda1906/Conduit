//! Which layout Android uses for an attached keyboard, read from `dumpsys input`. Only the language tag
//! and the layout type of the one device asked for leave this module.

/// Android's own words, for example `de` and `qwertz`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PhoneLayout {
    /// A language tag; empty when the phone has no layout chosen for the device (it then uses US QWERTY).
    pub language: String,
    /// `qwerty`, `qwertz`, `azerty`, `dvorak`, `colemak`, ...; may be empty.
    pub kind: String,
}

/// The layout of `device`; `None` when the phone doesn't list it, or doesn't say (before Android 14).
pub fn parse(dump: &str, device: &str) -> Option<PhoneLayout> {
    let mut inside = false;
    for line in dump.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Device ") {
            // "Device 7: Conduit Keyboard"
            inside = rest.split_once(": ").is_some_and(|(id, name)| id.parse::<i32>().is_ok() && name == device);
        } else if let Some(v) = t.strip_prefix("KeyboardLayoutInfo:").filter(|_| inside) {
            let (language, kind) = v.trim().split_once(',').unwrap_or_default();
            let clean = |s: &str| s.trim().chars().filter(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).take(24).collect();
            return Some(PhoneLayout { language: clean(language), kind: clean(kind) });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape `InputReader::dump` and `KeyboardInputMapper::dump` print (AOSP, Android 16).
    fn dump(info: &str) -> String {
        format!(
            "Event Hub State:\n  Devices:\n    7: Conduit Keyboard\nInput Reader State (Nums of device: 3):\n  \
             Device 2: gpio-keys\n    Generation: 5\n    Keyboard Input Mapper:\n      KeyboardLayoutInfo: fr, azerty\n  \
             Device 7: Conduit Keyboard\n    EventHub Devices: [ 7 ]\n    Keyboard Input Mapper:\n      \
             KeyDowns: 0 keys currently down\n      KeyboardLayoutInfo: {info}\n  Device 8: Conduit Mouse\n"
        )
    }

    #[test]
    fn finds_the_layout_of_one_device() {
        let is = |l: &str, k: &str| Some(PhoneLayout { language: l.into(), kind: k.into() });
        assert_eq!(parse(&dump("en-US, qwerty"), "Conduit Keyboard"), is("en-US", "qwerty"));
        assert_eq!(parse(&dump("de, qwertz"), "Conduit Keyboard"), is("de", "qwertz"));
        assert_eq!(parse(&dump("<not set>"), "Conduit Keyboard"), is("", ""));
        assert_eq!(parse(&dump("en-US, qwerty"), "Another"), None);
        assert_eq!(parse(&dump("en-US, qwerty").replace("KeyboardLayoutInfo", "Old"), "Conduit Keyboard"), None);
        assert_eq!(parse("", "Conduit Keyboard"), None);
    }
}
