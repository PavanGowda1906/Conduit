import Foundation

/// One setting the search in the Settings window finds.
public struct SettingsEntry: Identifiable, Equatable, Sendable {
    public let part: SettingsPart
    /// The row's title as it stands in the window: the search jumps to that row, or to its part while the
    /// row isn't there (nothing connected, one phone).
    public let title: String
    /// What else people call it.
    let words: String
    public var id: String { SettingsSearch.anchor(title) }
}

public enum SettingsSearch {
    public static func anchor(_ title: String) -> String { "settings.row." + title }

    public static let entries: [SettingsEntry] = [
        entry(.phones, "Pair via QR", "add phone new another device code scan"),
        entry(.phones, "Unpair", "remove forget phone device"),
        entry(.phones, "Rename a phone", "name nickname pair again"),
        entry(.phones, "Switch Automatically", "nearby other phone several"),
        entry(.phones, "Connection Mode", "usb wifi wi-fi cable only automatic transport route"),
        entry(.phoneSetup, "Phone permissions", "set up everything grant allow autostart battery accessibility"),
        entry(.controlPc, "Allow this phone to control this Mac", "remote pc touchpad trackpad keyboard media keys"),
        entry(.wirelessMirroring, "Wireless scrcpy", "wifi wi-fi arm disarm adb 5555 shizuku mirror without cable"),
        entry(.wirelessMirroring, "Idle Auto-Disarm", "timeout bridge stop"),
        entry(.look, "Wallpaper & Style", "theme colour color accent dark light glass material you monet"),
        entry(.permissions, "Notification Access", "alerts codes otp listener restricted fix"),
        entry(.permissions, "Notification Listener Bound", "alerts service"),
        entry(.permissions, "Post Notifications", "service background"),
        entry(.permissions, "All Files Access", "storage finder files webdav"),
        entry(.permissions, "Call Awareness", "calls answer decline ring"),
        entry(.preferences, "Now Playing on Home", "music player horizontal vertical layout"),
        entry(.preferences, "Interface Font", "typeface text letters jakarta san francisco system"),
        entry(.preferences, "Open at Login", "autostart startup boot start background"),
        entry(.preferences, "Pair Automatically over USB", "cable plug in zero click"),
        entry(.preferences, "Find Phone Behind a Router", "tether ethernet hop network"),
        entry(.preferences, "Use the Network Cable", "ethernet lan wired adapter wifi wi-fi hotspot access point"),
        entry(.preferences, "Auto-Sync Clipboard", "copy paste clips"),
        entry(.preferences, "Floating Alerts", "notifications toasts pop-up popup banner"),
        entry(.preferences, "Call Alerts", "calls ringing answer decline end phone"),
        entry(.preferences, "Hide Sensitive Apps", "privacy bank password authenticator"),
        entry(.preferences, "Screenshot Handoff", "photos captures preview pop-up popup"),
        entry(.preferences, "Auto-Copy Screenshots", "photos clipboard captures"),
        entry(.mirror, "Start When I Open Mirror", "automatic begin page screen"),
        entry(.mirror, "Game Controllers", "gamepad joystick sports"),
        entry(.mirror, "Follow the Connection", "quality wifi wi-fi slow lag lighter picture automatic bit rate resolution"),
        entry(.mirror, "Mouse Instead of Touch", "true mouse drag select text pointer hover"),
        entry(.mirror, "Show Stream Numbers", "fps frame rate bit rate speed route"),
        entry(.pcMode, "Move Apps to Phone When PC Mode Closes", "desktop keep apps running end"),
        entry(.pcMode, "True Mouse", "mouse instead of touch drag select text pointer hover ctrl click"),
        entry(.pcMode, "Right-Click", "mouse button back context menu desktop"),
        entry(.shortcuts, "Keyboard shortcuts", "hotkey keys rebind combination"),
        entry(.tools, "This Mac", "health check missing local network accessibility screen recording permission"),
        entry(.tools, "adb", "path android platform tools homebrew program"),
        entry(.tools, "scrcpy", "path homebrew program mirror"),
        entry(.about, "About Conduit", "version licence"),
        entry(.about, "What's New", "changelog changes update release notes"),
    ]

    private static func entry(_ part: SettingsPart, _ title: String, _ words: String) -> SettingsEntry {
        SettingsEntry(part: part, title: title, words: words)
    }

    /// Settings that match every word of `query`, in any field (port of the Linux app's `search_in`): titles
    /// that start with it first, then titles that contain it, then the rest. Nothing for an empty query.
    public static func results(_ query: String) -> [SettingsEntry] {
        let words = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard !words.isEmpty else { return [] }
        let whole = words.joined(separator: " ")
        return entries.enumerated().compactMap { offset, e -> (Int, Int, SettingsEntry)? in
            let title = e.title.lowercased()
            let hay = "\(title) \(e.words) \(e.part.title.lowercased())"
            guard words.allSatisfy(hay.contains) else { return nil }
            return (title.hasPrefix(whole) ? 0 : title.contains(whole) ? 1 : 2, offset, e)
        }
        .sorted { ($0.0, $0.1) < ($1.0, $1.1) }
        .map(\.2)
    }
}
