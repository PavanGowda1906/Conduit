//! Pure model of the phone system controls Quick Settings drives over `adb shell` (UID 2000):
//! toggles, ringer and the read-back parser. Port of Helpers/PhoneSystemControls.swift; the
//! commands themselves live in [`crate::shell`]. Verified on V2437 / Android 16 (OriginOS 6).
//! Hotspot is left out: `cmd tethering` has no shell implementation on user builds.

/// The phone's ringer, `settings get global mode_ringer` (AudioManager.RINGER_MODE_*).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RingerMode {
    Silent = 0,
    Vibrate = 1,
    Normal = 2,
}

impl RingerMode {
    pub fn from_value(v: i64) -> Option<RingerMode> {
        match v {
            0 => Some(RingerMode::Silent),
            1 => Some(RingerMode::Vibrate),
            2 => Some(RingerMode::Normal),
            _ => None,
        }
    }

    /// Quick Settings cycles Ring -> Vibrate -> Mute -> Ring.
    pub fn next(self) -> RingerMode {
        match self {
            RingerMode::Normal => RingerMode::Vibrate,
            RingerMode::Vibrate => RingerMode::Silent,
            RingerMode::Silent => RingerMode::Normal,
        }
    }

    /// `cmd audio set-ringer-mode` argument.
    pub fn shell_name(self) -> &'static str {
        match self {
            RingerMode::Normal => "NORMAL",
            RingerMode::Vibrate => "VIBRATE",
            RingerMode::Silent => "SILENT",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            RingerMode::Normal => "Ring",
            RingerMode::Vibrate => "Vibrate",
            RingerMode::Silent => "Mute",
        }
    }
}

/// On/off phone controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemToggle {
    Wifi,
    MobileData,
    Bluetooth,
    Airplane,
    DoNotDisturb,
    Location,
}

impl SystemToggle {
    pub const ALL: [SystemToggle; 6] = [
        SystemToggle::Wifi,
        SystemToggle::MobileData,
        SystemToggle::Bluetooth,
        SystemToggle::Airplane,
        SystemToggle::DoNotDisturb,
        SystemToggle::Location,
    ];

    pub fn title(self) -> &'static str {
        match self {
            SystemToggle::Wifi => "Wi-Fi",
            SystemToggle::MobileData => "Mobile Data",
            SystemToggle::Bluetooth => "Bluetooth",
            SystemToggle::Airplane => "Airplane",
            SystemToggle::DoNotDisturb => "Do Not Disturb",
            SystemToggle::Location => "Location",
        }
    }

    /// Whether turning this control `on` / off can cut a Conduit link that runs over Wi-Fi. On the
    /// phone's own hotspot, Wi-Fi changes in either direction count.
    pub fn cuts_wireless_link(self, turning_on: bool, phone_hotspot: bool) -> bool {
        match self {
            SystemToggle::Wifi => !turning_on || phone_hotspot,
            SystemToggle::Airplane => turning_on,
            _ => false,
        }
    }

    /// The change must be confirmed (or refused) first: it can cut the link Conduit uses, or the
    /// computer's own link through the phone's hotspot (which counts even over USB).
    pub fn needs_link_confirmation(
        self,
        turning_on: bool,
        phone_hotspot: bool,
        wireless_session: bool,
    ) -> bool {
        self.cuts_wireless_link(turning_on, phone_hotspot) && (wireless_session || phone_hotspot)
    }
}

/// What the phone reported. `None` fields were missing or unreadable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SystemState {
    pub wifi: Option<bool>,
    pub mobile_data: Option<bool>,
    pub bluetooth: Option<bool>,
    pub airplane: Option<bool>,
    pub ringer: Option<RingerMode>,
    pub do_not_disturb: Option<bool>,
    pub location: Option<bool>,
}

impl SystemState {
    pub fn get(&self, toggle: SystemToggle) -> Option<bool> {
        match toggle {
            SystemToggle::Wifi => self.wifi,
            SystemToggle::MobileData => self.mobile_data,
            SystemToggle::Bluetooth => self.bluetooth,
            SystemToggle::Airplane => self.airplane,
            SystemToggle::DoNotDisturb => self.do_not_disturb,
            SystemToggle::Location => self.location,
        }
    }

    pub fn set(&mut self, toggle: SystemToggle, value: Option<bool>) {
        match toggle {
            SystemToggle::Wifi => self.wifi = value,
            SystemToggle::MobileData => self.mobile_data = value,
            SystemToggle::Bluetooth => self.bluetooth = value,
            SystemToggle::Airplane => self.airplane = value,
            SystemToggle::DoNotDisturb => self.do_not_disturb = value,
            SystemToggle::Location => self.location = value,
        }
    }

    /// Parses [`crate::shell::system_state_read`]: `key=value` lines from `settings list global`,
    /// then `location=true|false`. Unknown keys and junk lines are ignored.
    pub fn parse(output: &str) -> SystemState {
        let mut s = SystemState::default();
        for raw in output.lines() {
            let line = raw.trim();
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let number: Option<i64> = value.parse().ok();
            match key {
                // WIFI_ON: 0 off, 1 on, 2 on (kept on in airplane mode), 3 off (airplane mode).
                "wifi_on" => s.wifi = number.map(|n| n == 1 || n == 2),
                "mobile_data" => s.mobile_data = number.map(|n| n != 0),
                "bluetooth_on" => s.bluetooth = number.map(|n| n == 1 || n == 2),
                "airplane_mode_on" => s.airplane = number.map(|n| n != 0),
                "mode_ringer" => s.ringer = number.and_then(RingerMode::from_value),
                // ZEN_MODE: 0 off, 1 priority, 2 total silence, 3 alarms only.
                "zen_mode" => s.do_not_disturb = number.map(|n| n != 0),
                "location" => match value {
                    "true" => s.location = Some(true),
                    "false" => s.location = Some(false),
                    _ => {}
                },
                _ => {}
            }
        }
        s
    }
}

/// Phone apps the QR Scanner tile opens, best first. Only packages the phone lists are used.
pub const QR_SCANNER_CANDIDATES: [&str; 7] = [
    "com.google.ar.lens",
    "com.google.android.GoogleCamera",
    "com.android.camera",
    "com.sec.android.app.camera",
    "com.oplus.camera",
    "com.motorola.camera3",
    "com.android.camera2",
];

pub fn pick_qr_scanner(installed: impl Fn(&str) -> bool) -> Option<&'static str> {
    QR_SCANNER_CANDIDATES.into_iter().find(|p| installed(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_state() {
        let out = "wifi_on=2\nmobile_data=0\nbluetooth_on=1\nairplane_mode_on=0\nmode_ringer=1\nzen_mode=3\nlocation=true\njunk\nfoo=1\n";
        let s = SystemState::parse(out);
        assert_eq!(s.wifi, Some(true));
        assert_eq!(s.mobile_data, Some(false));
        assert_eq!(s.bluetooth, Some(true));
        assert_eq!(s.airplane, Some(false));
        assert_eq!(s.ringer, Some(RingerMode::Vibrate));
        assert_eq!(s.do_not_disturb, Some(true));
        assert_eq!(s.location, Some(true));
        let s = SystemState::parse("wifi_on=3\nmode_ringer=9\nlocation=maybe\n");
        assert_eq!(s.wifi, Some(false));
        assert_eq!(s.ringer, None);
        assert_eq!(s.location, None);
    }

    #[test]
    fn ringer_cycle_and_link_rules() {
        assert_eq!(RingerMode::Normal.next(), RingerMode::Vibrate);
        assert_eq!(RingerMode::Vibrate.next(), RingerMode::Silent);
        assert_eq!(RingerMode::Silent.next(), RingerMode::Normal);
        assert!(SystemToggle::Wifi.needs_link_confirmation(false, false, true));
        assert!(!SystemToggle::Wifi.needs_link_confirmation(false, false, false));
        assert!(SystemToggle::Wifi.needs_link_confirmation(true, true, false));
        assert!(SystemToggle::Airplane.needs_link_confirmation(true, false, true));
        assert!(!SystemToggle::Airplane.needs_link_confirmation(false, true, true));
        assert!(!SystemToggle::Bluetooth.needs_link_confirmation(false, true, true));
        assert_eq!(
            pick_qr_scanner(|p| p == "com.android.camera" || p == "com.oplus.camera"),
            Some("com.android.camera")
        );
        assert_eq!(pick_qr_scanner(|_| false), None);
    }
}
