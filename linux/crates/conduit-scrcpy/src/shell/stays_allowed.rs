//! Android 11 and newer forget a computer that was not connected for seven days, and then ask on the phone again. That
//! ends it for a phone whose screen is broken. Android has a switch for it, "Disable adb authorization timeout" in the
//! Developer options; Conduit offers the same one. It lowers the phone's protection for every computer it ever allowed,
//! so it is no [`Grant`](super::phone_setup::Grant): nothing sets it along with something else, only its own click does.
//! Port of `Helpers/StaysAllowed.swift`.

use super::phone_setup::Phone;
use super::ShellCommand;
use crate::phone_maker::Kind;

const SETTING: &str = "adb_allowed_connection_time";

/// The Android version, and the time in milliseconds: 0 means for good, nothing means Android's seven days.
pub fn read() -> ShellCommand {
    ShellCommand::raw("getprop ro.build.version.sdk; settings get global adb_allowed_connection_time")
}

/// The two values Android's own switch writes (seen on 16 and 17).
pub fn set(on: bool) -> ShellCommand {
    ShellCommand::words(["settings", "put", "global", SETTING, if on { "0" } else { "604800000" }])
}

/// Whether the phone keeps its computers for good. `None`: it did not say, or this Android forgets none.
pub fn is_on(output: &str) -> Option<bool> {
    let said: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let [sdk, time] = said[..] else { return None };
    if sdk.parse::<u32>().ok()? < 30 {
        return None;
    }
    if time == "null" {
        return Some(false);
    }
    time.parse::<i64>().ok().map(|t| t == 0)
}

pub async fn ask(phone: &(impl Phone + Sync)) -> Option<bool> {
    phone.run(read()).await.filter(|a| a.succeeded).and_then(|a| is_on(&a.output))
}

/// Switches it and says what the phone has then. `None`: it did not say.
pub async fn switch(phone: &(impl Phone + Sync), on: bool) -> Option<bool> {
    phone.run(set(on)).await;
    ask(phone).await
}

pub const TITLE: &str = "Keep this computer allowed";
pub const BUTTON: &str = "Keep allowed";
pub const WHEN_OFF: &str = "After 7 days without this computer, the phone asks on its own screen again before it lets it in. If that \
                            screen is broken, or the phone lies in a drawer for weeks, keep this computer allowed for \
                            good. That then counts for every computer this phone has allowed.";
pub const WHEN_ON: &str = "The phone no longer asks again after 7 days. That counts for every computer it has allowed.";
pub(super) const UNDO: &str = " To undo it: Settings › Set up your phone.";
/// Android's name for it, where the phone does not let a computer change it.
const BY_HAND: &str = "The phone did not let this computer change it. There, open Developer options and switch on Disable adb \
                       authorization timeout.";

pub fn refused(kind: Option<Kind>) -> String {
    let hint = kind.and_then(Kind::switch_in_the_way).map(|s| format!(" A switch on the phone may be in the way: {s}"));
    format!("{BY_HAND}{}", hint.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::phone_setup::{grant, Grant};

    #[test]
    fn what_the_phone_says() {
        assert_eq!(is_on("36\nnull\n"), Some(false), "never touched: seven days");
        assert_eq!(is_on("30\r\n604800000\r\n"), Some(false));
        assert_eq!(is_on("36\n0\n"), Some(true));
        // 9 and 10 take the setting and do nothing with it.
        assert_eq!((is_on("29\n0\n"), is_on("28\nnull\n")), (None, None));
        assert_eq!((is_on(""), is_on("36\n")), (None, None));
        assert_eq!(is_on("36\ncmd: Can't find service: settings\n"), None);
    }

    #[test]
    fn the_commands() {
        assert_eq!(set(true).to_shell_line().as_str(), "settings put global adb_allowed_connection_time 0");
        assert_eq!(set(false).to_shell_line().as_str(), "settings put global adb_allowed_connection_time 604800000");
        assert!(read().to_shell_line().as_str().ends_with("settings get global adb_allowed_connection_time"));
    }

    /// Nothing else that is allowed on the phone brings it along.
    #[test]
    fn no_grant_touches_it() {
        for g in Grant::ALL {
            assert!(!grant(g, "").is_some_and(|c| c.to_shell_line().as_str().contains(SETTING)), "{g:?}");
        }
    }
}
