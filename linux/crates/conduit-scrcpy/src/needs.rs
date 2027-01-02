//! What scrcpy can only do from a certain Android version on. Conduit itself runs from Android 9, so this says why
//! before scrcpy starts and fails. (`ScrcpyNeeds.swift` on the Mac.)

use crate::session::SessionKey;

pub const OWN_DISPLAY: u32 = 29;
pub const CAMERA: u32 = 31;

/// Why `key` can't run on a phone with that API level; `None`: it can, or the level is not known.
/// `own_display`: it asks for a display of its own.
pub fn problem(key: &SessionKey, own_display: bool, sdk: Option<u32>) -> Option<&'static str> {
    let sdk = sdk?;
    match key {
        SessionKey::Camera if sdk < CAMERA => Some("This way to the phone's camera needs Android 12 or later on the phone."),
        SessionKey::Camera => None,
        _ if sdk >= OWN_DISPLAY || !own_display => None,
        SessionKey::Screen => Some("Flex Display needs Android 10 or later on the phone. Mirror works."),
        SessionKey::Desktop => Some("PC Mode needs Android 10 or later on the phone. Mirror works."),
        SessionKey::App(_) => Some("App windows need Android 10 or later on the phone. Mirror works."),
    }
}

/// Whether scrcpy's arguments ask for a display of its own.
pub fn asks_for_display(argv: &[String]) -> bool {
    argv.iter().any(|a| a.starts_with("--new-display"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_phones_are_told_what_is_missing() {
        let app = SessionKey::App("com.example.app".into());
        for (key, own, sdk, says) in [
            (&SessionKey::Screen, false, 28, None),
            (&SessionKey::Screen, true, 28, Some("Flex Display needs Android 10")),
            (&SessionKey::Desktop, true, 28, Some("PC Mode needs Android 10")),
            (&app, true, 28, Some("App windows need Android 10")),
            (&app, true, 29, None),
            (&SessionKey::Camera, false, 30, Some("needs Android 12")),
            (&SessionKey::Camera, false, 31, None),
        ] {
            let why = problem(key, own, Some(sdk));
            assert_eq!(why.is_some(), says.is_some(), "{} on {sdk}", key.kind());
            assert!(why.unwrap_or_default().contains(says.unwrap_or_default()), "{why:?}");
            assert_eq!(problem(key, own, None), None, "an unknown phone is tried");
        }
        assert!(asks_for_display(&["--new-display=/320".into()]) && !asks_for_display(&["--no-audio".into()]));
    }
}
