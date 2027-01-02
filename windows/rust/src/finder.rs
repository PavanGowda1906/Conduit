//! What the search for the phone knows and is asked to do, kept over a change of client. Not exposed to Dart.

use conduit_host::discovery::{Endpoint, HostPort};
use std::sync::OnceLock;
use tokio::sync::watch;

/// How the last Bluetooth search went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BleEnd {
    Found,
    Silent,
    NoRadio,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// What is dialled, best first. Addresses the user gave are not in here.
    pub endpoints: Vec<Endpoint>,
    pub ble_finding: bool,
    pub ble_end: Option<BleEnd>,
}

pub(crate) struct Finder {
    pub found: watch::Sender<Found>,
    /// Counts up with each "Find"; an even number means "stop".
    pub ble_wanted: watch::Sender<u64>,
    /// Addresses the user gave, until the app quits.
    pub manual: watch::Sender<Vec<HostPort>>,
}

pub(crate) fn finder() -> &'static Finder {
    static FINDER: OnceLock<Finder> = OnceLock::new();
    FINDER.get_or_init(|| Finder { found: watch::Sender::default(), ble_wanted: watch::Sender::default(), manual: watch::Sender::default() })
}

impl Finder {
    pub fn want_ble(&self, on: bool) {
        self.ble_wanted.send_if_modified(|n| {
            let searching = *n % 2 == 1;
            let step = match (on, searching) {
                (true, true) => 2,
                (false, false) => 0,
                _ => 1,
            };
            *n += step;
            step != 0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_again_is_a_new_search_and_stop_stays_stopped() {
        let f = Finder { found: watch::Sender::default(), ble_wanted: watch::Sender::default(), manual: watch::Sender::default() };
        let mut seen = Vec::new();
        for on in [false, true, true, false, false, true] {
            f.want_ble(on);
            seen.push(*f.ble_wanted.borrow());
        }
        assert_eq!(seen, [0, 1, 3, 4, 4, 5]);
    }
}
