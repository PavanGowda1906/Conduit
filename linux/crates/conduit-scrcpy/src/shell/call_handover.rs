//! Android 12 and newer hand a running call only to an app that a computer has allowed. Hold, the keypad and the speaker
//! need it. With it Android also hands over the number, which Conduit doesn't read; so it is no
//! [`Grant`](super::phone_setup::Grant): nothing allows it along with something else, only its own click does.
//! Port of `CallHandover` in `Helpers/CallButtons.swift`.

use super::phone_setup::{Answer, Phone};
use super::stays_allowed::{self, Trouble};
use super::ShellCommand;
use crate::phone_maker::Kind;

const PACKAGE: &str = "com.conduit.companion";
const OP: &str = "MANAGE_ONGOING_CALLS";

pub fn read() -> ShellCommand {
    ShellCommand::words(["appops", "get", PACKAGE, OP])
}

pub fn set(on: bool) -> ShellCommand {
    ShellCommand::words(["appops", "set", PACKAGE, OP, if on { "allow" } else { "default" }])
}

/// `None`: it did not say, or this Android has no such thing.
pub fn is_on(a: &Answer) -> Option<bool> {
    let unknown = [&a.output, &a.error].iter().any(|s| s.contains("Unknown operation"));
    (a.succeeded && !a.output.is_empty() && !unknown).then(|| a.output.contains("MANAGE_ONGOING_CALLS: allow"))
}

pub async fn ask(phone: &(impl Phone + Sync)) -> Option<bool> {
    phone.run(read()).await.as_ref().and_then(is_on)
}

/// Switches it and says what the phone has then. `None`: it did not say.
pub async fn switch(phone: &(impl Phone + Sync), on: bool) -> Option<bool> {
    phone.run(set(on)).await;
    ask(phone).await
}

pub const TITLE: &str = "More call buttons";
pub const WHEN_OFF: &str = "Hold, keypad and speaker on this computer, from your next call on. For that Android hands Conduit your \
                            calls, with their numbers. Conduit works the call and doesn't read the number.";
/// Before the click that allows it, on the call itself.
pub const TAKE_BACK: &str = "You can take it back in Settings › Set up your phone.";
pub const WHEN_ON: &str = "Hold, keypad and speaker are there while you are in a call.";
pub const DONE: &str = "Allowed. Hold, keypad and speaker come with your next call.";
pub const NO_WAY: &str = "Connect the phone with a cable once, or turn on Screen over Wi-Fi. Then: Settings › Set up your phone.";

pub fn words(trouble: Trouble, kind: Option<Kind>) -> String {
    if trouble == Trouble::NoAnswer {
        return stays_allowed::words(trouble, kind);
    }
    let hint = kind.and_then(Kind::switch_in_the_way).map(|s| format!(" A switch on the phone may be in the way: {s}"));
    format!("The phone did not let this computer change it.{}", hint.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::phone_setup::{grant, Grant};

    #[test]
    fn what_the_phone_says() {
        let said = |succeeded, output: &str, error: &str| is_on(&Answer { succeeded, output: output.into(), error: error.into() });
        assert_eq!(said(true, "MANAGE_ONGOING_CALLS: allow\n", ""), Some(true));
        assert_eq!(said(true, "No operations.\nDefault mode: default\n", ""), Some(false));
        assert_eq!(said(true, "MANAGE_ONGOING_CALLS: ignore\n", ""), Some(false));
        let old = "Error: Unknown operation string: MANAGE_ONGOING_CALLS";
        assert_eq!((said(false, "", old), said(true, old, ""), said(true, "", "")), (None, None, None), "Android 9 to 11");
    }

    #[test]
    fn only_its_own_click_allows_it() {
        assert_eq!(set(true).to_shell_line().as_str(), "appops set com.conduit.companion MANAGE_ONGOING_CALLS allow");
        assert_eq!(set(false).to_shell_line().as_str(), "appops set com.conduit.companion MANAGE_ONGOING_CALLS default");
        for g in Grant::ALL {
            assert!(!grant(g, "").is_some_and(|c| c.to_shell_line().as_str().contains(OP)), "{g:?}");
        }
        assert!(words(Trouble::NoAnswer, None).contains("did not answer") && words(Trouble::Refused, None).contains("did not let"));
    }
}
