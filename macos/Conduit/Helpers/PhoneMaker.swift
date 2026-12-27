import Foundation

/// Who made what is plugged in, from its USB vendor number: macOS tells it before the phone lets adb in. The
/// way to USB debugging has other names on each of them. Some also make drives and monitors, so this is only
/// ever a hint.
public enum PhoneMaker: String, CaseIterable, Sendable {
    case google = "Google", samsung = "Samsung", xiaomi = "Xiaomi", vivo, oppo = "OPPO", oneplus = "OnePlus"
    case motorola = "Motorola", huawei = "Huawei", honor = "Honor", sony = "Sony", nothing = "Nothing"
    case fairphone = "Fairphone"

    public init?(usbVendor: Int) {
        switch usbVendor {
        case 0x18d1: self = .google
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
        default: return nil
        }
    }

    /// Redmi and POCO are Xiaomi's, realme is OPPO's, and they carry the same number.
    public var name: String {
        switch self {
        case .xiaomi: return "Xiaomi, Redmi or POCO"
        case .oppo: return "OPPO, realme or OnePlus"
        default: return rawValue
        }
    }

    /// What to do on the phone until adb gets in, in order.
    public static func usbDebugging(on maker: PhoneMaker?) -> [String] {
        let number: String, options: String
        switch maker {
        case .samsung:
            number = "Settings › About phone › Software information: tap Build number seven times."
            options = "Settings › Developer options: switch on USB debugging."
        case .xiaomi:
            number = "Settings › About phone: tap the MIUI or HyperOS version seven times."
            options = "Settings › Additional settings › Developer options: switch on USB debugging and Install via USB."
        case .vivo:
            number = "Settings › About phone › Version information: tap Software version seven times."
            options = "Settings › System › Developer options: switch on USB debugging."
        case .oppo, .oneplus:
            number = "Settings › About device › Version: tap Build number seven times."
            options = "Settings › System or Additional settings › Developer options: switch on USB debugging."
        case .huawei, .honor:
            number = "Settings › About phone: tap Build number seven times."
            options = "Settings › System & updates › Developer options: switch on USB debugging."
        default:
            number = "Settings › About phone: tap Build number seven times."
            options = "Settings › System › Developer options: switch on USB debugging."
        }
        return [number, options, "Tap Allow when the phone asks about this computer."]
    }
}
