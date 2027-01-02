//! Who made a phone, and what that maker calls the things Conduit needs. `Helpers/PhoneMaker.swift` has the same words
//! for the Mac; `scripts/tests/test_phone_makers.py` compares them.

use crate::shell::ShellCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneMaker {
    Google,
    Samsung,
    Xiaomi,
    Vivo,
    Oppo,
    OnePlus,
    Motorola,
    Huawei,
    Honor,
    Sony,
    Nothing,
    Fairphone,
    Nokia,
    Zte,
    Tcl,
    Lg,
    Tecno,
    Asus,
    Amazon,
}

impl PhoneMaker {
    pub const ALL: [PhoneMaker; 19] = [
        Self::Google,
        Self::Samsung,
        Self::Xiaomi,
        Self::Vivo,
        Self::Oppo,
        Self::OnePlus,
        Self::Motorola,
        Self::Huawei,
        Self::Honor,
        Self::Sony,
        Self::Nothing,
        Self::Fairphone,
        Self::Nokia,
        Self::Zte,
        Self::Tcl,
        Self::Lg,
        Self::Tecno,
        Self::Asus,
        Self::Amazon,
    ];

    /// From what is plugged in, which the kernel knows before the phone lets adb in. Some also make drives and
    /// monitors, so this is only ever a hint. `names`: what the device calls its maker and itself.
    pub fn from_usb(vendor: u16, names: &[String]) -> Option<PhoneMaker> {
        // These numbers are on phones of many makers (Google's own, and those of the chips): the names decide.
        if matches!(vendor, 0x18d1 | 0x05c6 | 0x0e8d | 0x1782 | 0x22d9 | 0x2a70) {
            if let Some(named) = names.iter().find_map(|n| PhoneMaker::from_name(n)) {
                return Some(named);
            }
        }
        Some(match vendor {
            0x04e8 => Self::Samsung,
            0x2717 => Self::Xiaomi,
            0x2d95 => Self::Vivo,
            0x22d9 => Self::Oppo,
            0x2a70 => Self::OnePlus,
            0x22b8 => Self::Motorola,
            0x12d1 => Self::Huawei,
            0x339b => Self::Honor,
            0x0fce => Self::Sony,
            0x2ae5 => Self::Fairphone,
            0x2e04 => Self::Nokia,
            0x19d2 => Self::Zte,
            0x1bbb => Self::Tcl,
            0x1004 => Self::Lg,
            0x1949 => Self::Amazon,
            _ => return None,
        })
    }

    /// From a name the phone gives, like `ro.product.manufacturer`: its first word decides.
    pub fn from_name(name: &str) -> Option<PhoneMaker> {
        let name = name.to_lowercase();
        Some(match name.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty())? {
            "google" | "pixel" => Self::Google,
            "samsung" => Self::Samsung,
            "xiaomi" | "redmi" | "poco" => Self::Xiaomi,
            "vivo" | "iqoo" => Self::Vivo,
            "oppo" | "realme" => Self::Oppo,
            "oneplus" => Self::OnePlus,
            "motorola" | "moto" => Self::Motorola,
            "huawei" => Self::Huawei,
            "honor" => Self::Honor,
            "sony" => Self::Sony,
            "nothing" | "cmf" => Self::Nothing,
            "fairphone" => Self::Fairphone,
            "hmd" | "nokia" => Self::Nokia,
            "zte" | "nubia" => Self::Zte,
            "tcl" | "tct" | "alcatel" => Self::Tcl,
            "lge" | "lg" => Self::Lg,
            "tecno" | "infinix" | "itel" | "transsion" => Self::Tecno,
            "asus" => Self::Asus, // not by its USB number, which is also in the keyboards of its laptops
            "amazon" => Self::Amazon,
            _ => return None,
        })
    }

    /// Sister brands share the settings, and mostly the USB number.
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Samsung => "Samsung",
            Self::Xiaomi => "Xiaomi, Redmi or POCO",
            Self::Vivo => "vivo or iQOO",
            Self::Oppo => "OPPO, realme or OnePlus",
            Self::OnePlus => "OnePlus",
            Self::Motorola => "Motorola",
            Self::Huawei => "Huawei",
            Self::Honor => "Honor",
            Self::Sony => "Sony",
            Self::Nothing => "Nothing",
            Self::Fairphone => "Fairphone",
            Self::Nokia => "Nokia or HMD",
            Self::Zte => "ZTE or nubia",
            Self::Tcl => "TCL or Alcatel",
            Self::Lg => "LG",
            Self::Tecno => "Tecno, Infinix or itel",
            Self::Asus => "ASUS",
            Self::Amazon => "Amazon",
        }
    }

    /// Where its own battery saver is kept from closing Conduit: no command reaches that. `None`: nothing known.
    pub fn keeps_open(self) -> Option<&'static str> {
        Some(match self {
            Self::Samsung => {
                "Settings › Battery › Background usage limits: add Conduit to Never sleeping apps."
            }
            Self::Vivo => {
                "Settings › Battery › Background power consumption management: allow Conduit."
            }
            Self::Oppo | Self::OnePlus => {
                "Settings › Battery › App battery management › Conduit: allow auto launch and background \
                 activity."
            }
            Self::Huawei | Self::Honor => {
                "Settings › Battery › App launch: set Conduit to Manage manually and leave all three switches \
                 on."
            }
            Self::Tecno => {
                "Phone Master › Toolbox › Auto-start management: allow Conduit."
            }
            Self::Asus => {
                "Mobile Manager › PowerMaster › Auto-start manager: allow Conduit."
            }
            _ => return None,
        })
    }
}

/// What to do on the phone until adb gets in, in order.
pub fn usb_debugging(on: Option<PhoneMaker>) -> [&'static str; 3] {
    use PhoneMaker as M;
    let number = match on {
        Some(M::Samsung) => {
            "Settings › About phone › Software information: tap Build number seven times."
        }
        Some(M::Xiaomi) => {
            "Settings › About phone: tap the OS version (the MIUI version on older phones) seven times."
        }
        Some(M::Vivo) => {
            "Settings › About phone › Version information or Software information: tap the software version \
             seven times."
        }
        Some(M::Oppo | M::OnePlus) => {
            "Settings › About device › Version: tap Version number or Build number seven times."
        }
        Some(M::Huawei | M::Honor) => {
            "Settings › About phone: tap Build number or HarmonyOS version seven times."
        }
        Some(M::Nothing) => {
            "Settings › About phone › Software info: tap Build number seven times."
        }
        Some(M::Tecno) => {
            "Settings › My phone or About phone: tap Build number seven times."
        }
        Some(M::Tcl) => {
            "Settings › System › About phone: tap Build number seven times."
        }
        Some(M::Amazon) => {
            "Settings › Device Options › About Fire Tablet: tap Serial Number seven times."
        }
        _ => {
            "Settings › About phone: tap Build number seven times. On some phones it is under Software \
             information."
        }
    };
    let options = match on {
        Some(M::Samsung) => {
            "Settings › Developer options: switch on USB debugging. Greyed out? Switch off Auto Blocker under \
             Settings › Security and privacy first."
        }
        Some(M::Xiaomi) => {
            "Settings › Additional settings › Developer options: switch on USB debugging, Install via USB and \
             USB debugging (Security settings). The phone may ask for a Xiaomi account."
        }
        Some(M::Vivo) => {
            "Settings › System or System management › Developer options: switch on USB debugging."
        }
        Some(M::Oppo | M::OnePlus) => {
            "Settings › System & update or Additional settings › Developer options: switch on USB debugging and, \
             if it is there, Disable permission monitoring."
        }
        Some(M::Huawei | M::Honor) => {
            "Settings › System & updates › Developer options: switch on USB debugging and Allow ADB debugging in \
             charge only mode."
        }
        Some(M::Amazon) => {
            "Settings › Device Options › Developer Options: switch on USB debugging."
        }
        _ => {
            "Settings › System › Developer options: switch on USB debugging."
        }
    };
    [number, options, "Unlock the phone and tap Allow when it asks about this computer."]
}

/// The phone did not let the computer install the app, and no switch that Conduit can read is off.
pub fn refused_install(by: Option<PhoneMaker>) -> &'static str {
    use PhoneMaker as M;
    match by {
        Some(M::Xiaomi) => {
            "The phone did not allow it. Try again and tap Install on its screen within ten seconds."
        }
        Some(M::Vivo | M::Oppo | M::OnePlus) => {
            "The phone did not allow it. Try again and confirm on its screen. It may ask for the password of the \
             account you use there."
        }
        Some(M::Huawei | M::Honor) => {
            "The phone did not allow it. Try again and confirm on its screen. If it goes on refusing, look in \
             its Developer options for a switch that monitors installs over ADB, and switch it off."
        }
        _ => {
            "The phone did not allow it. Try again and confirm on its screen. No question there? Look for \
             Install via USB in its Developer options."
        }
    }
}

/// What a phone says about itself over adb: asked when it refused something, and once it is set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub maker: Option<PhoneMaker>,
    /// MIUI or HyperOS. A Xiaomi phone with another Android on it has none of their switches.
    pub miui: bool,
    /// MIUI's switches "Install via USB" and "USB debugging (Security settings)".
    may_install: bool,
    may_grant: bool,
}

impl Kind {
    pub fn read() -> ShellCommand {
        ShellCommand::raw(
            "getprop ro.product.manufacturer; getprop ro.miui.ui.version.name; getprop ro.mi.os.version.name; \
             getprop persist.security.adbinstall; getprop persist.security.adbinput",
        )
    }

    /// One line for each question, empty when the phone has no answer.
    pub fn parse(output: &str) -> Option<Kind> {
        let said: Vec<&str> = output.split('\n').map(str::trim).collect();
        let [maker, miui, hyper, install, grant, ..] = said[..] else { return None };
        Some(Kind {
            maker: PhoneMaker::from_name(maker),
            miui: !miui.is_empty() || !hyper.is_empty(),
            may_install: install == "1",
            may_grant: grant == "1",
        })
    }

    /// "Install via USB" is off.
    pub fn keeps_apps_out(self) -> bool {
        self.miui && !self.may_install
    }

    /// The switch that may be in the way when the phone refuses to be set up; `None`: none is known.
    pub fn switch_in_the_way(self) -> Option<&'static str> {
        if self.miui {
            return (!self.may_grant).then_some(
                "USB debugging (Security settings) is off in its Developer options. Switch it on, then try again \
                 here.",
            );
        }
        match self.maker {
            Some(PhoneMaker::Oppo | PhoneMaker::OnePlus) => Some(
                "Look in its Developer options for Disable permission monitoring (on some phones Disable system \
                 optimization). Switch it on, then try again here.",
            ),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_decide_where_many_makers_share_a_number() {
        let from = |id, names: &[&str]| PhoneMaker::from_usb(id, &names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
        assert_eq!(from(0x18d1, &["Google", "Pixel 9"]), Some(PhoneMaker::Google));
        assert_eq!(from(0x18d1, &["Nothing", "A065"]), Some(PhoneMaker::Nothing));
        assert_eq!(from(0x18d1, &["Android", "POCO M3"]), Some(PhoneMaker::Xiaomi), "the model tells it too");
        assert_eq!(from(0x0e8d, &["INFINIX MOBILITY LIMITED", ""]), Some(PhoneMaker::Tecno));
        assert_eq!(from(0x22d9, &["OnePlus", "CPH2581"]), Some(PhoneMaker::OnePlus));
        assert_eq!((from(0x22d9, &[]), from(0x18d1, &[])), (Some(PhoneMaker::Oppo), None));
        // A maker's own number is not talked over, and a computer's own parts are no phone.
        assert_eq!(from(0x04e8, &["Google"]), Some(PhoneMaker::Samsung));
        assert_eq!((from(0x0bda, &["Realtek"]), from(0x0b05, &["AsusTek Computer Inc."])), (None, None));
    }

    #[test]
    fn every_maker_is_known_by_its_name_and_has_three_steps() {
        for maker in PhoneMaker::ALL {
            assert_eq!(PhoneMaker::from_name(maker.name()), Some(maker));
            assert!(usb_debugging(Some(maker)).iter().all(|step| step.ends_with('.')));
        }
        let names = [("Xiaomi", PhoneMaker::Xiaomi), ("realme", PhoneMaker::Oppo), ("HMD Global", PhoneMaker::Nokia)];
        for (name, maker) in names {
            assert_eq!(PhoneMaker::from_name(name), Some(maker));
        }
        assert_eq!((PhoneMaker::from_name(""), PhoneMaker::from_name("SHARP")), (None, None));
    }

    #[test]
    fn a_phone_says_what_is_in_the_way() {
        let off = Kind::parse("Xiaomi\nV140\n\n\n\n").unwrap();
        assert!(off.keeps_apps_out() && off.switch_in_the_way().unwrap().contains("Security settings"));
        let on = Kind::parse("Xiaomi\n\nOS2.0\n1\n1\n").unwrap();
        assert!(on.miui && !on.keeps_apps_out() && on.switch_in_the_way().is_none());
        // The same phone with another Android on it has no such switches.
        let lineage = Kind::parse("Xiaomi\n\n\n\n\n").unwrap();
        assert!(!lineage.keeps_apps_out() && lineage.switch_in_the_way().is_none());
        let oppo = Kind::parse("realme\r\n\r\n\r\n\r\n\r\n").unwrap();
        assert!(!oppo.keeps_apps_out() && oppo.switch_in_the_way().unwrap().contains("permission monitoring"));
        assert_eq!((Kind::parse(""), Kind::parse("Xiaomi\n")), (None, None), "half an answer is none");
    }
}
