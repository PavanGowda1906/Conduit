import Foundation

/// Who made a phone, and what that maker calls the things Conduit needs. `phone_maker.rs` has the same words for Linux;
/// `scripts/tests/test_phone_makers.py` compares them.
public enum PhoneMaker: CaseIterable, Sendable {
    case google, samsung, xiaomi, vivo, oppo, oneplus, motorola, huawei, honor, sony, nothing, fairphone
    case nokia, zte, tcl, lg, tecno, asus, amazon

    /// From what is plugged in, which the computer knows before the phone lets adb in. Some also make drives and
    /// monitors, so this is only ever a hint. `names`: what the device calls its maker and itself.
    public init?(usbVendor: Int, names: [String] = []) {
        // These numbers are on phones of many makers (Google's own, and those of the chips): the names decide.
        let shared: Set<Int> = [0x18d1, 0x05c6, 0x0e8d, 0x1782, 0x22d9, 0x2a70]
        if shared.contains(usbVendor), let named = names.lazy.compactMap({ PhoneMaker(name: $0) }).first {
            self = named
            return
        }
        switch usbVendor {
        case 0x04e8: self = .samsung
        case 0x2717: self = .xiaomi
        case 0x2d95: self = .vivo
        case 0x22d9: self = .oppo
        case 0x2a70: self = .oneplus
        case 0x22b8: self = .motorola
        case 0x12d1: self = .huawei
        case 0x339b: self = .honor
        case 0x0fce: self = .sony
        case 0x2ae5: self = .fairphone
        case 0x2e04: self = .nokia
        case 0x19d2: self = .zte
        case 0x1bbb: self = .tcl
        case 0x1004: self = .lg
        case 0x1949: self = .amazon
        default: return nil
        }
    }

    /// From a name the phone gives, like `ro.product.manufacturer`: its first word decides.
    public init?(name: String) {
        switch name.lowercased().split(whereSeparator: { !$0.isLetter && !$0.isNumber }).first ?? "" {
        case "google", "pixel": self = .google
        case "samsung": self = .samsung
        case "xiaomi", "redmi", "poco": self = .xiaomi
        case "vivo", "iqoo": self = .vivo
        case "oppo", "realme": self = .oppo
        case "oneplus": self = .oneplus
        case "motorola", "moto": self = .motorola
        case "huawei": self = .huawei
        case "honor": self = .honor
        case "sony": self = .sony
        case "nothing", "cmf": self = .nothing
        case "fairphone": self = .fairphone
        case "hmd", "nokia": self = .nokia
        case "zte", "nubia": self = .zte
        case "tcl", "tct", "alcatel": self = .tcl
        case "lge", "lg": self = .lg
        case "tecno", "infinix", "itel", "transsion": self = .tecno
        case "asus": self = .asus // not by its USB number, which is also in the keyboards of its laptops
        case "amazon": self = .amazon
        default: return nil
        }
    }

    /// Sister brands share the settings, and mostly the USB number.
    public var name: String {
        switch self {
        case .google: return "Google"
        case .samsung: return "Samsung"
        case .xiaomi: return "Xiaomi, Redmi or POCO"
        case .vivo: return "vivo or iQOO"
        case .oppo: return "OPPO, realme or OnePlus"
        case .oneplus: return "OnePlus"
        case .motorola: return "Motorola"
        case .huawei: return "Huawei"
        case .honor: return "Honor"
        case .sony: return "Sony"
        case .nothing: return "Nothing"
        case .fairphone: return "Fairphone"
        case .nokia: return "Nokia or HMD"
        case .zte: return "ZTE or nubia"
        case .tcl: return "TCL or Alcatel"
        case .lg: return "LG"
        case .tecno: return "Tecno, Infinix or itel"
        case .asus: return "ASUS"
        case .amazon: return "Amazon"
        }
    }

    // MARK: The maker's words

    /// What to do on the phone until adb gets in, in order.
    public static func usbDebugging(on maker: PhoneMaker?) -> [String] {
        var number = "Settings › About phone: tap Build number seven times. On some phones it is under Software information."
        var options = "Settings › System › Developer options: switch on USB debugging."
        switch maker {
        case .samsung:
            number = "Settings › About phone › Software information: tap Build number seven times."
            options = "Settings › Developer options: switch on USB debugging. Greyed out? Switch off Auto Blocker under Settings › Security and privacy first."
        case .xiaomi:
            number = "Settings › About phone: tap the OS version (the MIUI version on older phones) seven times."
            options = "Settings › Additional settings › Developer options: switch on USB debugging, Install via USB and USB debugging (Security settings). The phone may ask for a Xiaomi account."
        case .vivo:
            number = "Settings › About phone › Version information or Software information: tap the software version seven times."
            options = "Settings › System or System management › Developer options: switch on USB debugging."
        case .oppo, .oneplus:
            number = "Settings › About device › Version: tap Version number or Build number seven times."
            options = "Settings › System & update or Additional settings › Developer options: switch on USB debugging and, if it is there, Disable permission monitoring."
        case .huawei, .honor:
            number = "Settings › About phone: tap Build number or HarmonyOS version seven times."
            options = "Settings › System & updates › Developer options: switch on USB debugging and Allow ADB debugging in charge only mode."
        case .nothing:
            number = "Settings › About phone › Software info: tap Build number seven times."
        case .tecno:
            number = "Settings › My phone or About phone: tap Build number seven times."
        case .tcl:
            number = "Settings › System › About phone: tap Build number seven times."
        case .amazon:
            number = "Settings › Device Options › About Fire Tablet: tap Serial Number seven times."
            options = "Settings › Device Options › Developer Options: switch on USB debugging."
        default: break
        }
        return [number, options, "Unlock the phone and tap Allow when it asks about this computer."]
    }

    /// The phone did not let the computer install the app, and no switch that Conduit can read is off.
    public static func refusedInstall(by maker: PhoneMaker?) -> String {
        switch maker {
        case .xiaomi:
            return "The phone did not allow it. Try again and tap Install on its screen within ten seconds."
        case .vivo, .oppo, .oneplus:
            return "The phone did not allow it. Try again and confirm on its screen. It may ask for the password of the account you use there."
        case .huawei, .honor:
            return "The phone did not allow it. Try again and confirm on its screen. If it goes on refusing, look in its Developer options for a switch that monitors installs over ADB, and switch it off."
        default:
            return "The phone did not allow it. Try again and confirm on its screen. No question there? Look for Install via USB in its Developer options."
        }
    }

    /// Where its own battery saver is kept from closing Conduit: no command reaches that. nil: nothing known.
    public var keepsOpen: String? {
        switch self {
        case .samsung: return "Settings › Battery › Background usage limits: add Conduit to Never sleeping apps."
        case .vivo: return "Settings › Battery › Background power consumption management: allow Conduit."
        case .oppo, .oneplus: return "Settings › Battery › App battery management › Conduit: allow auto launch and background activity."
        case .huawei, .honor: return "Settings › Battery › App launch: set Conduit to Manage manually and leave all three switches on."
        case .tecno: return "Phone Master › Toolbox › Auto-start management: allow Conduit."
        case .asus: return "Mobile Manager › PowerMaster › Auto-start manager: allow Conduit."
        default: return nil
        }
    }
}

/// What a phone says about itself over adb: asked when it refused something, and once it is set up.
public struct PhoneKind: Equatable, Sendable {
    public let maker: PhoneMaker?
    /// MIUI or HyperOS. A Xiaomi phone with another Android on it has none of their switches.
    public let isMiui: Bool
    /// MIUI's switches "Install via USB" and "USB debugging (Security settings)".
    private let mayInstall: Bool, mayGrant: Bool

    public static func arguments(serial: String, allowBridge: Bool = false) -> [String]? {
        guard PhoneSetup.usable(serial, allowBridge: allowBridge) else { return nil }
        // Constants only; `adb shell` hands the phone's sh one line.
        return ["-s", serial, "shell",
                "getprop ro.product.manufacturer; getprop ro.miui.ui.version.name; getprop ro.mi.os.version.name;"
                    + " getprop persist.security.adbinstall; getprop persist.security.adbinput"]
    }

    /// One line for each question, empty when the phone has no answer.
    public init?(_ output: String) {
        let said = output.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        guard said.count >= 5 else { return nil }
        maker = PhoneMaker(name: said[0])
        isMiui = !said[1].isEmpty || !said[2].isEmpty
        mayInstall = said[3] == "1"
        mayGrant = said[4] == "1"
    }

    /// "Install via USB" is off.
    public var keepsAppsOut: Bool { isMiui && !mayInstall }

    /// The switch that may be in the way when the phone refuses to be set up; nil: none is known.
    public var switchInTheWay: String? {
        if isMiui {
            return mayGrant ? nil : "USB debugging (Security settings) is off in its Developer options. Switch it on, then try again here."
        }
        switch maker {
        case .oppo, .oneplus:
            return "Look in its Developer options for Disable permission monitoring (on some phones Disable system optimization). Switch it on, then try again here."
        default: return nil
        }
    }
}
