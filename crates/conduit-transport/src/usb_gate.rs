//! Whose phone is on the USB cable?
//!
//! The adb watcher ([`crate::usb_watch`]) only knows that *a* phone with the companion is
//! attached. With several phones in use (one paired client per phone on the host) that is not
//! enough: the cable may carry another phone than the one this client is paired with. adb has no
//! identity to offer, but the tunnel does: a session authenticated with this client's key over
//! `adb -s <serial> forward` proves that `<serial>` is this phone, and a rejected key proves it is
//! not.
//!
//! [`UsbGate`] combines the raw watcher answer, what the host already knows ([`UsbPolicy`]) and
//! the tunnel's verdicts into one [`UsbCable`], and derives from it
//! - the presence the tunnel acts on (never `Present` for another phone, so no `adb forward`, no
//!   service start and no key is ever sent to it twice), and
//! - the presence side features may use (the clipboard agent's `adb exec-out`), which in
//!   [`UsbPolicy::strict`] mode also excludes a phone nobody has proven yet.
//!
//! What cannot be proven: with no session over USB (Wi-Fi Only mode) and no serial remembered
//! from an earlier one, the phone on the cable stays [`UsbCable::Unproven`]. The companion offers
//! no shell-readable identity, and a model name is not one.

use crate::usb_watch::UsbPresence;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// What the host knows about USB serials before this client ever connected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsbPolicy {
    /// This phone's serial, proven by an earlier session over USB.
    pub known: Option<String>,
    /// Serials proven to belong to other paired phones: never addressed by this client.
    pub foreign: HashSet<String>,
    /// Several phones are paired on this host: an unproven phone on the cable may only be asked
    /// to authenticate, nothing else.
    pub strict: bool,
}

/// The phone on the USB cable, as far as this client can tell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UsbCable {
    /// No watcher, adb missing or restarting.
    #[default]
    Unknown,
    /// No phone with the companion.
    Absent,
    /// Several phones with the companion: adb selects none, so USB is off for all of them.
    Several(usize),
    /// Proven to be this client's phone.
    Mine(String),
    /// A phone that has neither accepted nor rejected this client's key yet.
    Unproven(String),
    /// Proven to be another phone.
    Other(String),
    /// The phone rejected this client's key over the cable.
    Refused(String),
}

impl UsbCable {
    pub fn serial(&self) -> Option<&str> {
        match self {
            Self::Mine(s) | Self::Unproven(s) | Self::Other(s) | Self::Refused(s) => Some(s),
            Self::Unknown | Self::Absent | Self::Several(_) => None,
        }
    }
}

/// The pure decision (unit-tested).
fn classify(raw: &UsbPresence, policy: &UsbPolicy, proven: Option<&str>, refused: Option<&str>) -> UsbCable {
    let s = match raw {
        UsbPresence::Unknown => return UsbCable::Unknown,
        UsbPresence::Absent => return UsbCable::Absent,
        UsbPresence::Several(n) => return UsbCable::Several(*n),
        UsbPresence::Present(s) => s,
    };
    if refused == Some(s.as_str()) {
        return UsbCable::Refused(s.clone());
    }
    if proven == Some(s.as_str()) {
        return UsbCable::Mine(s.clone());
    }
    if policy.foreign.contains(s) {
        return UsbCable::Other(s.clone());
    }
    match policy.known.as_deref() {
        Some(k) if k == s => UsbCable::Mine(s.clone()),
        // A phone's serial is its hardware's: another serial is another phone.
        Some(_) => UsbCable::Other(s.clone()),
        None => UsbCable::Unproven(s.clone()),
    }
}

/// What the tunnel may dial. `pinned`: the hooks address one known serial, so an unknown
/// presence cannot reach another phone.
fn tunnel_view(cable: &UsbCable, strict: bool, pinned: bool) -> UsbPresence {
    match cable {
        UsbCable::Unknown if strict && !pinned => UsbPresence::Absent,
        UsbCable::Unknown => UsbPresence::Unknown,
        UsbCable::Mine(s) | UsbCable::Unproven(s) => UsbPresence::Present(s.clone()),
        UsbCable::Absent | UsbCable::Several(_) | UsbCable::Other(_) | UsbCable::Refused(_) => UsbPresence::Absent,
    }
}

/// What adb features outside the tunnel may address.
fn feature_view(cable: &UsbCable, strict: bool) -> UsbPresence {
    match cable {
        UsbCable::Unknown if !strict => UsbPresence::Unknown,
        UsbCable::Mine(s) => UsbPresence::Present(s.clone()),
        UsbCable::Unproven(s) if !strict => UsbPresence::Present(s.clone()),
        _ => UsbPresence::Absent,
    }
}

struct State {
    raw: UsbPresence,
    policy: UsbPolicy,
    pinned: bool,
    proven: Option<String>,
    refused: Option<String>,
    /// An authenticated session runs over the cable right now.
    on_usb: bool,
}

pub(crate) struct UsbGate {
    state: Mutex<State>,
    cable: watch::Sender<UsbCable>,
    tunnel: watch::Sender<UsbPresence>,
    feature: watch::Sender<UsbPresence>,
}

fn publish<T: PartialEq>(tx: &watch::Sender<T>, next: T) {
    tx.send_if_modified(|cur| {
        if *cur == next {
            false
        } else {
            *cur = next;
            true
        }
    });
}

impl UsbGate {
    /// `feature` receives the presence adb features may use (see [`feature_view`]).
    pub(crate) fn new(
        raw: UsbPresence,
        policy: UsbPolicy,
        pinned: bool,
        feature: Option<watch::Sender<UsbPresence>>,
    ) -> Arc<Self> {
        let gate = Arc::new(Self {
            state: Mutex::new(State { raw, policy, pinned, proven: None, refused: None, on_usb: false }),
            cable: watch::channel(UsbCable::Unknown).0,
            tunnel: watch::channel(UsbPresence::Unknown).0,
            feature: feature.unwrap_or_else(|| watch::channel(UsbPresence::Unknown).0),
        });
        gate.update(|_| {});
        gate
    }

    fn update(&self, f: impl FnOnce(&mut State)) {
        // Published under the lock, so two updates never leave the channels out of order.
        let mut s = crate::lock(&self.state);
        f(&mut s);
        if s.on_usb {
            // The forward behind a live session targets the attached phone, and pulling the
            // cable ends the session before another phone can be reported.
            if let UsbPresence::Present(serial) = &s.raw {
                s.proven = Some(serial.clone());
            }
        }
        let cable = classify(&s.raw, &s.policy, s.proven.as_deref(), s.refused.as_deref());
        publish(&self.tunnel, tunnel_view(&cable, s.policy.strict, s.pinned));
        publish(&self.feature, feature_view(&cable, s.policy.strict));
        publish(&self.cable, cable);
    }

    pub(crate) fn raw_changed(&self, raw: UsbPresence) {
        self.update(|s| {
            // Unplugged or swapped: a fresh plug-in gets one fresh try.
            if !matches!(&raw, UsbPresence::Present(p) if s.refused.as_deref() == Some(p)) && raw != UsbPresence::Unknown {
                s.refused = None;
            }
            s.raw = raw;
        });
    }

    /// An authenticated session started or ended on the USB route.
    pub(crate) fn set_session_on_usb(&self, on: bool) {
        self.update(|s| s.on_usb = on);
    }

    /// The phone on the cable rejected this client's key.
    pub(crate) fn key_refused(&self) {
        self.update(|s| {
            if let UsbPresence::Present(serial) = &s.raw {
                s.refused = Some(serial.clone());
            }
        });
    }

    /// The user asked to connect again: ask the phone once more.
    pub(crate) fn forget_refusal(&self) {
        self.update(|s| s.refused = None);
    }

    pub(crate) fn set_policy(&self, policy: UsbPolicy) {
        self.update(|s| s.policy = policy);
    }

    pub(crate) fn is_refused(&self) -> bool {
        matches!(*self.cable.borrow(), UsbCable::Refused(_))
    }

    /// What the phone on the cable says about itself need not be about this client's phone.
    pub(crate) fn may_be_another_phone(&self) -> bool {
        let s = crate::lock(&self.state);
        s.policy.strict
            && match &*self.cable.borrow() {
                UsbCable::Mine(_) => false,
                // The hooks only ever address this phone's serial.
                UsbCable::Unknown => !s.pinned,
                _ => true,
            }
    }

    pub(crate) fn cable(&self) -> watch::Receiver<UsbCable> {
        self.cable.subscribe()
    }

    pub(crate) fn tunnel(&self) -> watch::Receiver<UsbPresence> {
        self.tunnel.subscribe()
    }

    pub(crate) fn feature(&self) -> watch::Receiver<UsbPresence> {
        self.feature.subscribe()
    }

    /// Follows the watcher until it (or the gate's last user) is gone.
    pub(crate) async fn follow(gate: std::sync::Weak<Self>, mut raw: watch::Receiver<UsbPresence>) {
        loop {
            let now = raw.borrow_and_update().clone();
            match gate.upgrade() {
                Some(g) => g.raw_changed(now),
                None => return,
            }
            if raw.changed().await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn present(s: &str) -> UsbPresence {
        UsbPresence::Present(s.into())
    }

    fn policy(known: Option<&str>, foreign: &[&str], strict: bool) -> UsbPolicy {
        UsbPolicy { known: known.map(Into::into), foreign: foreign.iter().map(|s| (*s).to_owned()).collect(), strict }
    }

    #[test]
    fn a_single_phone_host_behaves_as_before() {
        let g = UsbGate::new(UsbPresence::Unknown, UsbPolicy::default(), false, None);
        assert_eq!(*g.tunnel().borrow(), UsbPresence::Unknown);
        assert_eq!(*g.feature().borrow(), UsbPresence::Unknown);
        g.raw_changed(present("A"));
        assert_eq!(*g.tunnel().borrow(), present("A"));
        assert_eq!(*g.feature().borrow(), present("A"));
        assert_eq!(*g.cable().borrow(), UsbCable::Unproven("A".into()));
        g.raw_changed(UsbPresence::Several(2));
        assert_eq!(*g.cable().borrow(), UsbCable::Several(2));
        assert_eq!(*g.tunnel().borrow(), UsbPresence::Absent);
        assert_eq!(*g.feature().borrow(), UsbPresence::Absent);
        g.raw_changed(UsbPresence::Absent);
        assert_eq!(*g.tunnel().borrow(), UsbPresence::Absent);
    }

    #[test]
    fn another_phones_cable_is_never_addressed() {
        let g = UsbGate::new(UsbPresence::Unknown, policy(Some("A"), &["B"], true), false, None);
        assert_eq!(*g.tunnel().borrow(), UsbPresence::Absent, "unknown is not tried with several phones");
        for other in ["B", "C"] {
            g.raw_changed(present(other));
            assert_eq!(*g.cable().borrow(), UsbCable::Other(other.into()));
            assert_eq!(*g.tunnel().borrow(), UsbPresence::Absent);
            assert_eq!(*g.feature().borrow(), UsbPresence::Absent);
        }
        g.raw_changed(present("A"));
        assert_eq!(*g.cable().borrow(), UsbCable::Mine("A".into()));
        assert_eq!(*g.feature().borrow(), present("A"));
        // Hooks pinned to this phone's serial may run before the watcher answered.
        let g = UsbGate::new(UsbPresence::Unknown, policy(Some("A"), &["B"], true), true, None);
        assert_eq!(*g.tunnel().borrow(), UsbPresence::Unknown);
        assert_eq!(*g.feature().borrow(), UsbPresence::Absent);
    }

    #[test]
    fn an_unproven_phone_may_only_authenticate() {
        let g = UsbGate::new(present("X"), policy(None, &["B"], true), false, None);
        assert_eq!(*g.cable().borrow(), UsbCable::Unproven("X".into()));
        assert_eq!(*g.tunnel().borrow(), present("X"));
        assert_eq!(*g.feature().borrow(), UsbPresence::Absent);
        assert!(g.may_be_another_phone());
        g.set_session_on_usb(true);
        assert!(!g.may_be_another_phone());
        assert_eq!(*g.feature().borrow(), present("X"));
        g.set_session_on_usb(false);
        assert_eq!(*g.cable().borrow(), UsbCable::Mine("X".into()), "proof outlives the session");
        g.raw_changed(UsbPresence::Absent);
        g.raw_changed(present("Y"));
        assert_eq!(*g.cable().borrow(), UsbCable::Unproven("Y".into()));
    }

    #[test]
    fn a_refused_key_closes_the_cable_until_it_is_replugged() {
        let g = UsbGate::new(present("X"), UsbPolicy::default(), false, None);
        g.key_refused();
        assert!(g.is_refused());
        assert_eq!(*g.tunnel().borrow(), UsbPresence::Absent);
        assert_eq!(*g.feature().borrow(), UsbPresence::Absent);
        // An adb restart is not a replug.
        g.raw_changed(UsbPresence::Unknown);
        g.raw_changed(present("X"));
        assert!(g.is_refused());
        g.raw_changed(UsbPresence::Absent);
        g.raw_changed(present("X"));
        assert_eq!(*g.tunnel().borrow(), present("X"));
        g.key_refused();
        g.forget_refusal();
        assert_eq!(*g.tunnel().borrow(), present("X"));
    }
}
