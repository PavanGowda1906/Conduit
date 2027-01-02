//! The pairing block on this PC: a finished pairing is held here, in memory only, until the user
//! clicks "Codes match". Nothing is saved and nothing connects before that; cancelling, a newer
//! attempt, or two minutes without an answer wipe the key ([`Credentials`] zeroizes it on drop).
//!
//! One attempt at a time. Its id is chosen by the caller before pairing starts, so a cancel that
//! arrives while the phone is still answering is not lost.

use crate::creds::Credentials;
use std::time::{Duration, Instant};

/// How long the user has to compare the codes. The phone keeps its side a little longer.
pub const CONFIRM_WINDOW: Duration = Duration::from_secs(120);

/// What a held pairing needs besides its credentials (for example how to tell the phone).
pub struct Held<T> {
    pub credentials: Credentials,
    pub extra: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HoldError {
    /// Cancelled, replaced by a newer attempt, already answered, or never started.
    #[error("this pairing has ended")]
    Ended,
    #[error("the codes were not confirmed in time")]
    Expired,
    /// "Codes match" before there were codes.
    #[error("the phone has not answered yet")]
    NotReady,
}

enum Stage<T> {
    Pairing,
    Waiting { held: Held<T>, until: Instant },
}

pub struct Desk<T> {
    attempt: Option<(String, Stage<T>)>,
}

impl<T> Default for Desk<T> {
    fn default() -> Self {
        Self { attempt: None }
    }
}

impl<T> Desk<T> {
    /// Starts attempt `id`. What an earlier attempt held is returned, to be refused and dropped.
    #[must_use]
    pub fn begin(&mut self, id: &str) -> Option<Held<T>> {
        let old = self.attempt.replace((id.to_string(), Stage::Pairing));
        old.and_then(|(_, stage)| stage.into_held())
    }

    pub fn is_current(&self, id: &str) -> bool {
        self.attempt.as_ref().is_some_and(|(i, _)| i == id)
    }

    /// The phone finished pairing. `Err` gives the pairing back when `id` ended meanwhile.
    pub fn hold(&mut self, id: &str, held: Held<T>, now: Instant) -> Result<(), Held<T>> {
        match &mut self.attempt {
            Some((i, stage @ Stage::Pairing)) if i == id => {
                *stage = Stage::Waiting { held, until: now + CONFIRM_WINDOW };
                Ok(())
            }
            _ => Err(held),
        }
    }

    /// "Codes match": the only way out with the credentials, and only once. An expired pairing
    /// comes back next to the error, so the phone can be told.
    pub fn confirm(&mut self, id: &str, now: Instant) -> Result<Held<T>, (HoldError, Option<Held<T>>)> {
        match self.attempt.take() {
            Some((i, Stage::Waiting { held, until })) if i == id => {
                if now < until { Ok(held) } else { Err((HoldError::Expired, Some(held))) }
            }
            Some((i, Stage::Pairing)) if i == id => {
                self.attempt = Some((i, Stage::Pairing));
                Err((HoldError::NotReady, None))
            }
            other => {
                self.attempt = other;
                Err((HoldError::Ended, None))
            }
        }
    }

    /// "Cancel", or time is up. Returns what was held, to be refused and dropped.
    #[must_use]
    pub fn cancel(&mut self, id: &str) -> Option<Held<T>> {
        if !self.is_current(id) {
            return None;
        }
        self.attempt.take().and_then(|(_, stage)| stage.into_held())
    }
}

impl<T> Stage<T> {
    fn into_held(self) -> Option<Held<T>> {
        match self {
            Self::Pairing => None,
            Self::Waiting { held, .. } => Some(held),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;

    fn held(peer: &str) -> Held<()> {
        let credentials = Credentials {
            session_key: Zeroizing::new(vec![7; 32]),
            peer_id: peer.into(),
            device_name: "Phone".into(),
            last_lan_host: None,
            usb_serial: None,
        };
        Held { credentials, extra: () }
    }

    fn err(r: Result<Held<()>, (HoldError, Option<Held<()>>)>) -> HoldError {
        r.map(|_| ()).map_err(|(e, _)| e).expect_err("must not be handed out")
    }

    #[test]
    fn credentials_come_out_once_and_only_after_the_click() {
        let (mut d, now) = (Desk::default(), Instant::now());
        assert!(d.begin("a").is_none());
        assert_eq!(err(d.confirm("a", now)), HoldError::NotReady);
        assert!(d.hold("a", held("p1"), now).is_ok());
        assert_eq!(err(d.confirm("b", now)), HoldError::Ended);
        assert_eq!(d.confirm("a", now).map(|h| h.credentials.peer_id).ok().as_deref(), Some("p1"));
        assert_eq!(err(d.confirm("a", now)), HoldError::Ended);
    }

    #[test]
    fn cancel_ends_it_for_good() {
        let (mut d, now) = (Desk::default(), Instant::now());
        let _ = d.begin("a");
        assert!(d.hold("a", held("p1"), now).is_ok());
        assert!(d.cancel("b").is_none());
        assert!(d.cancel("a").is_some());
        assert!(d.cancel("a").is_none());
        assert_eq!(err(d.confirm("a", now)), HoldError::Ended);
    }

    /// The user cancelled while the phone was still answering.
    #[test]
    fn a_late_answer_to_a_cancelled_attempt_is_not_held() {
        let (mut d, now) = (Desk::default(), Instant::now());
        let _ = d.begin("a");
        assert!(d.cancel("a").is_none());
        assert!(d.hold("a", held("p1"), now).is_err());
        assert_eq!(err(d.confirm("a", now)), HoldError::Ended);
    }

    #[test]
    fn a_newer_attempt_ends_the_older() {
        let (mut d, now) = (Desk::default(), Instant::now());
        let _ = d.begin("a");
        assert!(d.hold("a", held("p1"), now).is_ok());
        assert_eq!(d.begin("b").map(|h| h.credentials.peer_id).as_deref(), Some("p1"));
        assert_eq!(err(d.confirm("a", now)), HoldError::Ended);
        assert!(d.hold("a", held("p1"), now).is_err());
        // One answer per attempt: a second one never replaces what the user is looking at.
        assert!(d.hold("b", held("p2"), now).is_ok());
        assert!(d.hold("b", held("p3"), now).is_err());
    }

    #[test]
    fn too_late_is_no() {
        let (mut d, now) = (Desk::default(), Instant::now());
        let _ = d.begin("a");
        assert!(d.hold("a", held("p1"), now).is_ok());
        let (e, back) = d.confirm("a", now + CONFIRM_WINDOW).map(|_| ()).expect_err("expired");
        assert_eq!(e, HoldError::Expired);
        assert!(back.is_some(), "the phone is told");
        assert_eq!(err(d.confirm("a", now)), HoldError::Ended);
    }
}
