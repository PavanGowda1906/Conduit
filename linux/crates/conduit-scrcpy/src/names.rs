//! Name grammars for everything that reaches a scrcpy argument or the phone's `sh`.
//!
//! Ports `AndroidName` (Helpers/PhoneTasks.swift), `ScrcpyCommandBuilder.isValidPackage/isValidSerial`
//! and `FreeformSettingsPlan.isValidSerialNo`. Only `[A-Za-z0-9_.]` plus one `/` survive the package
//! and component checks, so a validated name can never carry shell syntax.

/// Longest package name, in bytes.
pub const MAX_PACKAGE_BYTES: usize = 255;
/// Longest component name, in bytes.
pub const MAX_COMPONENT_BYTES: usize = 511;

fn is_identifier(seg: &str) -> bool {
    let mut chars = seg.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Android package grammar: at least two dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`, at
/// most 255 bytes.
pub fn is_valid_package(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_PACKAGE_BYTES {
        return false;
    }
    let segments: Vec<&str> = name.split('.').collect();
    segments.len() >= 2 && segments.iter().all(|s| is_identifier(s))
}

/// `pkg/fully.qualified.Class` or the short form `pkg/.Class`, also of an inner class
/// (`Settings$WifiSettingsActivity`): `ShellCommand` quotes that, or the phone's shell would expand it.
pub fn is_valid_component(component: &str) -> bool {
    if component.len() > MAX_COMPONENT_BYTES {
        return false;
    }
    let parts: Vec<&str> = component.split('/').collect();
    if parts.len() != 2 || !is_valid_package(parts[0]) {
        return false;
    }
    let cls = parts[1].strip_prefix('.').unwrap_or(parts[1]);
    !cls.is_empty() && cls.split(['.', '$']).all(is_identifier)
}

/// The package part of a valid component.
pub fn package_of_component(component: &str) -> Option<&str> {
    if !is_valid_component(component) {
        return None;
    }
    component.split_once('/').map(|(pkg, _)| pkg)
}

/// adb serials as scrcpy's `--serial=` takes them: USB serials and `host:port`, 1 to 64 bytes of
/// `[A-Za-z0-9._:-]`. This is a format check only; which serial may be used is `conduit-adb`'s call.
pub fn is_valid_serial(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

/// `ro.serialno`: `[A-Za-z0-9._-]`, 1 to 64 characters.
pub fn is_valid_serial_no(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages() {
        assert!(is_valid_package("com.conduit.companion"));
        assert!(is_valid_package("a.b"));
        assert!(is_valid_package("com.Foo_1.bar"));
        assert!(!is_valid_package("com"));
        assert!(!is_valid_package(""));
        assert!(!is_valid_package("com..foo"));
        assert!(!is_valid_package(".com.foo"));
        assert!(!is_valid_package("com.1foo"));
        assert!(!is_valid_package("com.foo;reboot"));
        assert!(!is_valid_package("com.foo bar"));
        assert!(!is_valid_package("com.f$oo"));
        assert!(!is_valid_package("com.föo"));
        assert!(!is_valid_package(&format!("a.{}", "b".repeat(254))));
    }

    #[test]
    fn components() {
        assert!(is_valid_component("com.android.settings/.Settings"));
        assert!(is_valid_component("com.a.b/com.a.b.Main"));
        assert!(!is_valid_component("com.a.b/"));
        assert!(!is_valid_component("com.a.b/."));
        assert!(is_valid_component("com.a.b/.Outer$Inner"));
        for bad in ["com.a.b/.Outer$", "com.a.b/$Inner", "com.a.b/.A$$B", "com.a$b.c/.A", "com.a.b/.A$(reboot)", "com.a.b/.A${IFS}"] {
            assert!(!is_valid_component(bad), "{bad}");
        }
        assert!(!is_valid_component("com.a.b/.A/.B"));
        assert!(!is_valid_component("bad/.A"));
        assert_eq!(package_of_component("com.a.b/.Main"), Some("com.a.b"));
        assert_eq!(package_of_component("nope"), None);
    }

    #[test]
    fn serials() {
        assert!(is_valid_serial("10AE1Z0ABC"));
        assert!(is_valid_serial("127.0.0.1:50123"));
        assert!(!is_valid_serial(""));
        assert!(!is_valid_serial("a b"));
        assert!(!is_valid_serial("x;y"));
        assert!(!is_valid_serial(&"a".repeat(65)));
        assert!(is_valid_serial_no("V2437_ab-1.2"));
        assert!(!is_valid_serial_no("a:b"));
        assert!(!is_valid_serial_no(""));
    }
}
