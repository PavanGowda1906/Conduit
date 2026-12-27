//! When Wireless scrcpy arms itself (the rules of Helpers/WirelessScrcpyHelpers.swift): on the
//! cable once per plug-in, and with no cable after the phone restarted. Only decisions; the app's
//! wireless controller carries them out.

use std::time::Duration;

use super::SHARED_PORT;

/// The bridge is armed but failed this many connects in a row: adbd moved off the port.
pub const BRIDGE_BROKEN_AFTER: u32 = 2;

/// What the decisions look at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Situation {
    /// The user wants Wireless scrcpy: true until its switch is turned off.
    pub wanted: bool,
    pub tunnel_active: bool,
    pub on_wifi: bool,
    pub usb: bool,
    pub supported: bool,
    /// The phone's own switch.
    pub enabled: bool,
    pub armed_port: Option<u16>,
    /// This computer armed the phone before, so it knows its serial number.
    pub known_phone: bool,
}

impl Situation {
    /// The phone was plugged in: arm, once per plug-in, unless it is armed on the shared port. The
    /// phone's own kill switch still refuses, and that is reported, not retried.
    pub fn arms_on_the_cable(&self, tried_this_plug: bool) -> bool {
        self.wanted
            && self.tunnel_active
            && self.supported
            && self.usb
            && !tried_this_plug
            && !(self.enabled && self.armed_port == Some(SHARED_PORT))
    }

    /// The phone restarted and this computer saw the shared port made persistent, so adbd listens
    /// on it again: telling the phone is enough. One try per connection.
    pub fn rearms_on_the_kept_port(&self, port_persistent: bool, tried_this_connection: bool) -> bool {
        self.away_from_the_cable()
            && self.armed_port.is_none()
            && self.known_phone
            && port_persistent
            && !tried_this_connection
    }

    /// The phone lost its port by restarting, or still names one adbd no longer serves
    /// (`bridge_broken`): go through its Wireless debugging. `holds_port`: this computer still has
    /// its armed port, so the phone lost it. After the user's own Disarm nothing arms behind their
    /// back. `reachable`: `adb devices` lists the phone's Wireless debugging already, which also
    /// arms a phone that never was on the cable here.
    pub fn arms_over_wireless_debugging(
        &self,
        bridge_broken: bool,
        holds_port: bool,
        user_disarmed: bool,
        reachable: bool,
    ) -> bool {
        self.away_from_the_cable()
            && (self.armed_port.is_none() || bridge_broken)
            && (self.known_phone || reachable)
            && (holds_port || !user_disarmed)
    }

    fn away_from_the_cable(&self) -> bool {
        self.wanted && self.tunnel_active && self.on_wifi && !self.usb && self.supported && self.enabled
    }
}

/// The once-per-plug guard after a USB change. Arming restarts adbd, which reads as an unplug for a
/// moment: while an operation runs the guard is kept, so a failure after the restart can never
/// start a loop. A real unplug (nothing running) clears it.
pub fn plug_guard<T>(tried: Option<T>, usb: bool, busy: bool) -> Option<T> {
    tried.filter(|_| usb || busy)
}

/// How long to wait after the n-th search in a row that found no Wireless debugging. The first wait
/// is short: the phone turns it on only once the session is up, so the first search often misses.
pub fn search_backoff(misses: u32) -> Duration {
    const STEPS: [u64; 5] = [10, 30, 120, 300, 600];
    let i = (misses.max(1) as usize).min(STEPS.len()) - 1;
    Duration::from_secs(STEPS[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUGGED: Situation = Situation {
        wanted: true,
        tunnel_active: true,
        on_wifi: false,
        usb: true,
        supported: true,
        enabled: false,
        armed_port: None,
        known_phone: false,
    };
    const AWAY: Situation = Situation {
        on_wifi: true,
        usb: false,
        enabled: true,
        known_phone: true,
        ..PLUGGED
    };

    #[test]
    fn plugging_in_arms_once_unless_armed_already() {
        assert!(PLUGGED.arms_on_the_cable(false), "switched off by a new pairing: arm");
        let restarted = Situation { enabled: true, ..PLUGGED };
        assert!(restarted.arms_on_the_cable(false));
        let old_port = Situation { armed_port: Some(64946), ..restarted };
        assert!(old_port.arms_on_the_cable(false), "an older build's port moves to 5555");
        let armed = Situation { armed_port: Some(SHARED_PORT), ..restarted };
        assert!(!armed.arms_on_the_cable(false));
        assert!(!PLUGGED.arms_on_the_cable(true), "once per plug-in");
        for not in [
            Situation { wanted: false, ..PLUGGED },
            Situation { usb: false, ..PLUGGED },
            Situation { tunnel_active: false, ..PLUGGED },
            Situation { supported: false, ..PLUGGED },
        ] {
            assert!(!not.arms_on_the_cable(false), "{not:?}");
        }
    }

    #[test]
    fn the_adbd_restart_while_arming_is_no_new_plug_in() {
        assert_eq!(plug_guard(Some("S1"), false, true), Some("S1"));
        // The arm failed after the restart; the phone is back: still tried.
        assert_eq!(plug_guard(Some("S1"), true, false), Some("S1"));
        assert_eq!(plug_guard(Some("S1"), false, false), None, "a real unplug");
    }

    #[test]
    fn after_a_restart_the_kept_port_is_tried_once_per_connection() {
        assert!(AWAY.rearms_on_the_kept_port(true, false));
        assert!(!AWAY.rearms_on_the_kept_port(false, false), "adbd won't listen after the restart");
        assert!(!AWAY.rearms_on_the_kept_port(true, true));
        for not in [
            Situation { on_wifi: false, ..AWAY },
            Situation { armed_port: Some(SHARED_PORT), ..AWAY },
            Situation { known_phone: false, ..AWAY },
            Situation { enabled: false, ..AWAY },
            Situation { wanted: false, ..AWAY },
        ] {
            assert!(!not.rearms_on_the_kept_port(true, false), "{not:?}");
        }
    }

    #[test]
    fn wireless_debugging_repairs_what_the_user_did_not_switch_off() {
        let go = |s: Situation, broken, holds, disarmed| s.arms_over_wireless_debugging(broken, holds, disarmed, false);
        assert!(go(AWAY, false, true, false));
        assert!(go(AWAY, false, false, false), "the switch was turned off and on away from the cable");
        assert!(!go(AWAY, false, false, true), "after the user's own Disarm");
        let armed = Situation { armed_port: Some(SHARED_PORT), ..AWAY };
        assert!(!go(armed, false, true, false));
        assert!(go(armed, true, true, false), "armed, but adbd no longer serves the port");
        for not in [
            Situation { usb: true, ..AWAY },
            Situation { on_wifi: false, ..AWAY },
            Situation { enabled: false, ..AWAY },
            Situation { known_phone: false, ..AWAY },
        ] {
            assert!(!go(not, false, true, false), "{not:?}");
        }
        let new_phone = Situation { known_phone: false, ..AWAY };
        assert!(new_phone.arms_over_wireless_debugging(false, false, false, true), "adb reaches it already");
    }

    #[test]
    fn a_phone_without_wireless_debugging_costs_one_search_every_ten_minutes() {
        let secs = |n| search_backoff(n).as_secs();
        assert_eq!([0, 1, 2, 3, 4, 5, 9].map(secs), [10, 10, 30, 120, 300, 600, 600]);
    }
}
