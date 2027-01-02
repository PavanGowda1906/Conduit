import Foundation

/// Android 11 and newer forget a computer that was not connected for seven days, and then ask on the phone again. That
/// ends it for a phone whose screen is broken. Android has a switch for it, "Disable adb authorization timeout" in the
/// Developer options; Conduit offers the same one. It lowers the phone's protection for every computer it ever allowed,
/// so it is no `PhoneSetup.Grant`: nothing sets it along with something else, only its own click does.
/// (`shell/stays_allowed.rs` says the same on Linux.)
public enum StaysAllowed {
    /// The Android version, and the time in milliseconds: 0 means for good, nothing means Android's seven days.
    public static func readArguments(serial: String, allowBridge: Bool = false) -> [String]? {
        guard PhoneSetup.usable(serial, allowBridge: allowBridge) else { return nil }
        // Constants only; `adb shell` hands the phone's sh one line.
        return ["-s", serial, "shell", "getprop ro.build.version.sdk; settings get global adb_allowed_connection_time"]
    }

    /// The two values Android's own switch writes (seen on 16 and 17).
    public static func setArguments(_ on: Bool, serial: String, allowBridge: Bool = false) -> [String]? {
        guard PhoneSetup.usable(serial, allowBridge: allowBridge) else { return nil }
        return ["-s", serial, "shell", "settings", "put", "global", "adb_allowed_connection_time", on ? "0" : "604800000"]
    }

    /// Whether the phone keeps its computers for good. nil: it did not say, or this Android forgets none.
    public static func isOn(_ output: String) -> Bool? {
        let said = output.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
        guard said.count == 2, let sdk = Int(said[0]), sdk >= 30 else { return nil }
        if said[1] == "null" { return false }
        return Int64(said[1]).map { $0 == 0 }
    }

    public static let title = "Keep this Mac allowed"
    public static let button = "Keep allowed"
    public static let whenOff = "After 7 days without this Mac, the phone asks on its own screen again before it lets it in. "
        + "If that screen is broken, or the phone lies in a drawer for weeks, keep this Mac allowed for good. "
        + "That then counts for every computer this phone has allowed."
    public static let whenOn = "The phone no longer asks again after 7 days. That counts for every computer it has allowed."
    public static let undo = " To undo it: Settings › Set up your phone."
    /// What came of a click that did not do it.
    public enum Trouble: Equatable, Sendable { case refused, noAnswer }

    static let noAnswer = "The phone did not answer, so nothing is known to have changed. Is it still connected?"
    /// Android's name for it, where the phone does not let a computer change it.
    static let byHand = "The phone did not let this Mac change it. You find it in the phone's Developer options: "
        + "Disable adb authorization timeout."

    public static func words(_ trouble: Trouble, _ kind: PhoneKind?) -> String {
        trouble == .refused ? refused(kind) : noAnswer
    }

    public static func refused(_ kind: PhoneKind?) -> String {
        byHand + (kind?.switchInTheWay.map { " A switch on the phone may be in the way: \($0)" } ?? "")
    }
}
