//! Several paired phones on one Mac: whose phone is on the USB cable (`usb_gate`), for Swift.
//!
//! One client serves one phone. The host tells it which USB serials are its own and which belong
//! to the other paired phones, and hears back what the tunnel proved.

use crate::{ConduitClient, ConduitError, StateSubscription};
use conduit_transport::{UsbCable, UsbPolicy};
use std::sync::Arc;

/// What the host knows about USB serials.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct UsbPhonePolicy {
    /// This phone's serial, proven by an earlier session over USB.
    pub known: Option<String>,
    /// Serials of the other paired phones: never addressed by this client.
    pub foreign: Vec<String>,
    /// Several phones are paired: an unproven phone may only be asked to authenticate.
    pub strict: bool,
}

impl From<UsbPhonePolicy> for UsbPolicy {
    fn from(p: UsbPhonePolicy) -> Self {
        Self { known: p.known, foreign: p.foreign.into_iter().collect(), strict: p.strict }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UsbCableOwner {
    /// adb is starting, restarting or missing.
    Unknown,
    Absent,
    /// Several phones with the companion: USB is off for all of them.
    Several,
    /// Proven to be this client's phone.
    Mine,
    /// Neither accepted nor rejected this client's key yet.
    Unproven,
    /// Proven to be another phone.
    Other,
    /// Rejected this client's key over the cable.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsbCableInfo {
    pub owner: UsbCableOwner,
    /// The adb serial of the phone on the cable. Only for `Mine` is it certainly this phone.
    pub serial: Option<String>,
}

impl From<&UsbCable> for UsbCableInfo {
    fn from(c: &UsbCable) -> Self {
        let owner = match c {
            UsbCable::Unknown => UsbCableOwner::Unknown,
            UsbCable::Absent => UsbCableOwner::Absent,
            UsbCable::Several(_) => UsbCableOwner::Several,
            UsbCable::Mine(_) => UsbCableOwner::Mine,
            UsbCable::Unproven(_) => UsbCableOwner::Unproven,
            UsbCable::Other(_) => UsbCableOwner::Other,
            UsbCable::Refused(_) => UsbCableOwner::Refused,
        };
        Self { owner, serial: c.serial().map(str::to_owned) }
    }
}

/// Receives the current answer on subscribe, then every change.
#[uniffi::export(with_foreign)]
pub trait UsbCableListener: Send + Sync {
    fn on_usb_cable(&self, cable: UsbCableInfo);
}

#[uniffi::export]
impl ConduitClient {
    /// Like `new`, for a host that may have several paired phones.
    #[uniffi::constructor]
    pub fn for_paired_phone(
        secret: Vec<u8>,
        port: u16,
        adb_path: Option<String>,
        policy: UsbPhonePolicy,
    ) -> Result<Arc<Self>, ConduitError> {
        Self::for_phone(zeroize::Zeroizing::new(secret), port, adb_path, policy.into())
    }

    /// A phone was paired, unpaired, or its serial was proven.
    pub fn set_usb_phone_policy(&self, policy: UsbPhonePolicy) {
        self.set_usb_policy(policy.into());
    }

    /// Streams whose phone is on the cable (current answer first) until cancelled.
    pub fn watch_usb_cable(&self, listener: Arc<dyn UsbCableListener>) -> Arc<StateSubscription> {
        self.subscribe_usb_cable(move |c| listener.on_usb_cable(UsbCableInfo::from(&c)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn every_answer_reaches_the_host_with_its_serial() {
        let s = || "10AD0B1C2D".to_owned();
        for (cable, owner, serial) in [
            (UsbCable::Unknown, UsbCableOwner::Unknown, None),
            (UsbCable::Absent, UsbCableOwner::Absent, None),
            (UsbCable::Several(2), UsbCableOwner::Several, None),
            (UsbCable::Mine(s()), UsbCableOwner::Mine, Some(s())),
            (UsbCable::Unproven(s()), UsbCableOwner::Unproven, Some(s())),
            (UsbCable::Other(s()), UsbCableOwner::Other, Some(s())),
            (UsbCable::Refused(s()), UsbCableOwner::Refused, Some(s())),
        ] {
            assert_eq!(UsbCableInfo::from(&cable), UsbCableInfo { owner, serial });
        }
    }

    #[test]
    fn the_policy_arrives_unchanged() {
        let p: UsbPolicy = UsbPhonePolicy {
            known: Some("A".into()),
            foreign: vec!["B".into(), "C".into(), "B".into()],
            strict: true,
        }
        .into();
        assert_eq!(p.known.as_deref(), Some("A"));
        assert_eq!(p.foreign, ["B".to_owned(), "C".to_owned()].into());
        assert!(p.strict);
        assert_eq!(UsbPolicy::from(UsbPhonePolicy::default()), UsbPolicy::default());
    }

    struct Tell(mpsc::Sender<UsbCableInfo>);
    impl UsbCableListener for Tell {
        fn on_usb_cable(&self, cable: UsbCableInfo) {
            let _ = self.0.send(cable);
        }
    }

    #[test]
    fn a_client_without_adb_says_unknown_at_once() {
        let c = ConduitClient::for_paired_phone(vec![7; 32], 1, None, UsbPhonePolicy::default()).unwrap();
        let (tx, rx) = mpsc::channel();
        let sub = c.watch_usb_cable(Arc::new(Tell(tx)));
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(first, UsbCableInfo { owner: UsbCableOwner::Unknown, serial: None });
        c.set_usb_phone_policy(UsbPhonePolicy { strict: true, ..Default::default() });
        sub.cancel();
        c.shutdown();
        assert!(ConduitClient::for_paired_phone(vec![7; 8], 1, None, UsbPhonePolicy::default()).is_err());
    }
}
