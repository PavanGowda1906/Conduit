//! The phone has an older Conduit than this computer: what Home says about it, and what its button does
//! (`Helpers/PhoneAppUpdate.swift` on the Mac). Every package brings the phone app of the same release. Only [`update`]
//! and [`uninstall`] act, on the user's click and on the paired phone.

use crate::first_steps::{install_outcome, was_refused, SWITCH_STAYED_OFF};
use crate::phone_maker::{refused_install, Kind};
use crate::shell::install_args;
use conduit_adb::{Adb, AdbError, Serial};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Update {
    /// Nothing to say: the phone has the same one or a newer one, or one of them is no release.
    #[default]
    None,
    Offer,
    Updating,
    Failed(String),
    /// The app there was signed with another key, and Android lets no other app take its place. True of every release up
    /// to 2026.12.27 and of every build made at home.
    OtherKey,
    /// Takes the old app off, puts the new one on and pairs it.
    Replacing,
    ReplaceFailed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Update,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub button: Option<(&'static str, Action)>,
}

/// Releases are named after their day, `2026.12.27`, a second one of that day `2026.12.27.2`. Any other name says nothing
/// about what is older.
fn release(name: &str) -> Option<[u32; 4]> {
    let parts: Vec<&str> = name.split('.').collect();
    let digits = |p: &&str| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    if !(3..=4).contains(&parts.len()) || !parts.iter().all(digits) || [4, 2, 2] != [parts[0].len(), parts[1].len(), parts[2].len()] {
        return None;
    }
    let mut out = [0, 0, 0, 1];
    for (to, part) in out.iter_mut().zip(parts) {
        *to = part.parse().ok()?;
    }
    Some(out)
}

pub fn is_older(phone: &str, computer: &str) -> bool {
    matches!((release(phone), release(computer)), (Some(p), Some(c)) if p < c)
}

impl Update {
    pub fn is_busy(&self) -> bool {
        matches!(self, Update::Updating | Update::Replacing)
    }

    /// `can_reach`: adb gets to the phone, over the cable or through Screen over Wi-Fi. Replacing takes the cable: the way
    /// over Wi-Fi goes through the very app that is taken off.
    pub fn line(&self, can_reach: bool, on_cable: bool) -> Option<Line> {
        let line = |text: &str, button| Some(Line { text: text.to_owned(), button });
        match self {
            Update::None => None,
            Update::Offer if can_reach => line(
                "Conduit on the phone is older than on this computer, so some things don't work yet.",
                Some(("Update", Action::Update)),
            ),
            Update::Offer => line(
                "Conduit on the phone is older than on this computer, so some things don't work yet. Plug the phone in to \
                 update it.",
                None,
            ),
            Update::Updating => line("Updating Conduit on the phone. The connection drops for a moment…", None),
            Update::Failed(why) => line(why, can_reach.then_some(("Try again", Action::Update))),
            Update::OtherKey => line(
                &format!(
                    "Android can't update this older Conduit, only replace it. That is needed just this once. What you changed \
                     in the phone's Conduit app goes back to its start, and other computers have to be paired again.{}",
                    if on_cable { "" } else { " Plug the phone in for it." }
                ),
                on_cable.then_some(("Replace", Action::Replace)),
            ),
            Update::Replacing => line("Replacing Conduit on the phone. Leave the cable in…", None),
            // Without the old app the phone no longer counts as plugged in, so this one always has its button.
            Update::ReplaceFailed(why) => line(why, Some(("Try again", Action::Replace))),
        }
    }
}

pub const HAS_NOT_COME_BACK: &str = "The new Conduit is on the phone, but it hasn't connected yet. Open it on the phone once.";
pub const STILL_THERE: &str =
    "The old Conduit is still on the phone, maybe for a second user. Uninstall it there, then try again.";
pub const NOT_PAIRED_YET: &str =
    "The new Conduit is on the phone, but it isn't paired yet. Open it on the phone, then try again.";
pub const NO_PHONE_APP: &str = "This copy of Conduit came without the phone app.";

/// What adb's answer to the install means. `None`: the new app is on the phone, and it only has to come back.
/// `over_wifi`: adb's own way went through the old app, which ends in the middle of its answer.
fn after_install(said: &str, succeeded: bool, over_wifi: bool) -> Option<Update> {
    if said.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        return Some(Update::OtherKey);
    }
    // Nothing of Android's in it: the connection broke off.
    if !succeeded && !said.contains("INSTALL_") && !said.contains("Failure") {
        return (!over_wifi).then(|| Update::Failed("The phone went away. Check the cable, then try again.".into()));
    }
    install_outcome(said).err().map(Update::Failed)
}

/// Puts the phone app over the one on the paired phone. `None`: done.
pub async fn update(adb: &Adb, serial: &Serial, apk: &Path, over_wifi: bool) -> Option<Update> {
    let failed = |why: &str| Some(Update::Failed(why.to_owned()));
    let Ok(args) = install_args(&apk.to_string_lossy()) else { return failed("The phone app can't be read from this computer.") };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = match adb.run(Some(serial), &args, Duration::from_secs(300)).await {
        Ok(o) => o,
        Err(AdbError::Timeout) => return failed("The phone did not answer in time. Look at its screen, then try again."),
        Err(_) => return failed("The phone went away. Check the cable, then try again."),
    };
    let said = format!("{}\n{}", out.stdout_text(), String::from_utf8_lossy(&out.stderr));
    if !was_refused(&said) {
        return after_install(&said, out.success(), over_wifi);
    }
    let asked = adb.shell(serial, &Kind::read().to_shell_line(), Duration::from_secs(10)).await.ok().filter(|o| o.success());
    let kind = asked.and_then(|o| Kind::parse(&o.stdout_text()));
    failed(if kind.is_some_and(Kind::keeps_apps_out) { SWITCH_STAYED_OFF } else { refused_install(kind.and_then(|k| k.maker)) })
}

/// The old app, before [`update`] puts the new one in its place. It may be gone already, after a try that broke off;
/// whether it is still in the way, the install tells.
pub async fn uninstall(adb: &Adb, serial: &Serial) {
    let _ = adb.run(Some(serial), &["uninstall", "com.conduit.companion"], Duration::from_secs(60)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_only_between_releases() {
        assert!(is_older("2026.12.27", "2027.01.03"));
        assert!(is_older("2027.01.03", "2027.01.03.2"), "the second one of a day");
        assert!(is_older("2027.01.03.9", "2027.01.03.10"), "numbers, not letters");
        assert!(!is_older("2027.01.03", "2027.01.03"));
        assert!(!is_older("2027.01.03", "2026.12.27"), "the phone has the newer one");
        assert!(!is_older("0.1.0", "2027.01.03"), "a build made at home");
        assert!(!is_older("2026.12.27", "0.1.0"));
        assert!(!is_older("", "2027.01.03"));
        assert!(!is_older("2026.12.27-beta", "2027.01.03"));
    }

    #[test]
    fn a_button_only_where_it_can_work() {
        let action = |u: &Update, reach, cable| u.line(reach, cable).and_then(|l| l.button).map(|b| b.1);
        assert_eq!(Update::None.line(true, true), None);
        assert_eq!(action(&Update::Offer, true, false), Some(Action::Update));
        assert_eq!(action(&Update::Offer, false, false), None);
        assert!(Update::Offer.line(false, false).is_some_and(|l| l.text.ends_with("Plug the phone in to update it.")));
        assert_eq!(action(&Update::OtherKey, true, true), Some(Action::Replace));
        assert_eq!(action(&Update::OtherKey, true, false), None, "Wi-Fi goes through the app that is taken off");
        assert_eq!(action(&Update::ReplaceFailed("x".into()), false, false), Some(Action::Replace));
        for busy in [Update::Updating, Update::Replacing] {
            assert!(busy.is_busy() && busy.line(true, true).is_some_and(|l| l.button.is_none()));
        }
    }

    #[test]
    fn what_adb_said() {
        assert_eq!(after_install("Performing Streamed Install\nSuccess\n", true, false), None);
        let other = "Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package com.conduit.companion signatures do not match]";
        assert_eq!(after_install(other, false, false), Some(Update::OtherKey));
        assert!(matches!(after_install("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]", false, true), Some(Update::Failed(_))));
        assert_eq!(after_install("error: closed", false, true), None, "the old app ended, and adb's way with it");
        assert!(matches!(after_install("error: closed", false, false), Some(Update::Failed(_))));
    }
}
