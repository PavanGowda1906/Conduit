//! The alert of a phone call: which one it is, and whose name it carries. The call state itself never says who
//! is calling; the phone's own alert does, under the same rules as every other alert.

use conduit_protocol::NotificationRecord;

/// Longest name shown, in characters.
const MAX_NAME: usize = 64;

/// The apps that show a call on most phones. For phone apps from before the alert was marked there.
fn is_call_app(package: &str) -> bool {
    let p = package.to_ascii_lowercase();
    p == "com.android.phone" || ["dialer", "incallui", "telecom"].iter().any(|f| p.contains(f))
}

/// A call that rings or goes on. A missed one or a voicemail comes from the same app, but it can be swiped away
/// or has no buttons.
pub fn is_call(r: &NotificationRecord) -> bool {
    r.is_call || (r.is_ongoing && !r.actions.is_empty() && is_call_app(&r.package))
}

/// The name or number in a call alert's title, in one line. `None` when the title says neither.
pub fn caller(title: &str, app_label: &str) -> Option<String> {
    let name = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.eq_ignore_ascii_case("incoming call") || name == app_label.trim() {
        return None;
    }
    if name.chars().count() <= MAX_NAME {
        return Some(name);
    }
    let short: String = name.chars().take(MAX_NAME - 1).collect();
    Some(format!("{}…", short.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::NotificationAction;

    fn alert(package: &str) -> NotificationRecord {
        NotificationRecord {
            key: "k".into(),
            package: package.into(),
            app_label: "Phone".into(),
            id: 1,
            tag: None,
            post_time_ms: 5,
            is_ongoing: true,
            is_sensitive: false,
            is_media: false,
            is_silent: false,
            is_alerting: true,
            is_call: false,
            live: None,
            title: "Ana".into(),
            text: "Incoming call".into(),
            actions: vec![NotificationAction { index: 0, title: "Answer".into(), has_reply: false }],
        }
    }

    #[test]
    fn the_phone_says_which_alert_is_its_call() {
        let marked = NotificationRecord { is_call: true, ..alert("com.truecaller") };
        assert!(is_call(&marked), "whatever app the user makes calls with");
        assert!(!is_call(&alert("com.whatsapp")), "a call in a chat app is not the phone's");
    }

    #[test]
    fn an_older_phone_app_is_guessed_by_the_makers_call_apps() {
        for package in [
            "com.android.dialer",
            "com.google.android.dialer",
            "com.samsung.android.dialer",
            "com.samsung.android.incallui",
            "com.android.incallui",
            "com.android.server.telecom",
            "com.android.phone",
        ] {
            assert!(is_call(&alert(package)), "{package}");
            assert!(!is_call(&NotificationRecord { is_ongoing: false, ..alert(package) }), "a missed call: {package}");
            assert!(!is_call(&NotificationRecord { actions: vec![], ..alert(package) }), "a voicemail: {package}");
        }
        assert!(!is_call(&alert("com.example.phonebook")));
    }

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(caller(" Ana\n Torres ", "Phone").as_deref(), Some("Ana Torres"));
        assert_eq!(caller("+49 30 5550142", "Phone").as_deref(), Some("+49 30 5550142"));
        for nobody in ["", "  ", "Incoming call", "INCOMING CALL", "Phone"] {
            assert_eq!(caller(nobody, "Phone"), None, "{nobody:?}");
        }
        let long = caller(&"é".repeat(300), "Phone").unwrap_or_default();
        assert_eq!(long.chars().count(), MAX_NAME);
        assert!(long.ends_with('…'));
    }
}
