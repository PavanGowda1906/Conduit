import Foundation

/// What scrcpy can only do from a certain Android version on. Conduit itself runs from Android 9, so this says why
/// before scrcpy starts and fails. (`needs.rs` on Linux.)
public enum ScrcpyNeeds {
    public static let ownDisplay = 29
    public static let sound = 30
    public static let camera = 31

    /// Whether a running app can move to another screen of the phone and go on where it was (`ContinueHere`). Android 9 has no
    /// other screen. All but 11 build the app's page anew there, unless that screen gets a touch panel too, and only from 14
    /// on may adb's shell give it one. Those phones say it themselves (`ScreenTwin`).
    public static func canMoveRunningApps(sdk: Int?) -> Bool {
        sdk.map { $0 == 30 || $0 >= 34 } ?? true
    }

    /// Why this can't run on a phone with that API level; nil: it can, or the level is not known.
    public static func problem(_ mode: ScrcpyMode, arguments: [String], sdk: Int?) -> String? {
        guard let sdk else { return nil }
        switch mode {
        case .camera where sdk < camera:
            return "This way to the phone's camera needs Android 12 or later on the phone."
        case .sound where sdk < sound:
            return "The phone's sound needs Android 11 or later on the phone."
        case .screen, .desktop, .appWindow:
            guard sdk < ownDisplay, arguments.contains(where: { $0.hasPrefix("--new-display") }) else { return nil }
            return (mode.hasFlexDisplay ? "Flex Display needs" : mode.isDesktop ? "PC Mode needs" : "App windows need")
                + " Android 10 or later on the phone. Mirror works."
        default: return nil
        }
    }
}

extension ScrcpyMode {
    var isDesktop: Bool { if case .desktop = self { true } else { false } }
    var hasFlexDisplay: Bool { if case .screen = self { true } else { false } }
}
