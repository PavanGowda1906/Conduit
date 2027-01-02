import Foundation

/// One setting the search in the Settings window finds.
public struct SettingsEntry: Identifiable, Equatable, Sendable {
    public let group: SettingsGroup
    /// The closed part it lies in: the search opens it.
    public let fold: SettingsFold?
    /// The row's title as it stands in the window: the search jumps to that row, or to its group while the
    /// row isn't there (nothing connected, one phone).
    public let title: String
    /// What else people call it, and what it was called before.
    let words: String
    public var id: String { SettingsSearch.anchor(title) }
}

public enum SettingsSearch {
    public static func anchor(_ title: String) -> String { "settings.row." + title }

    public static let entries: [SettingsEntry] = [
        entry(.phone, "Pair a phone", "add new another device qr code scan"),
        entry(.phone, "Unpair", "remove forget phone device"),
        entry(.phone, "Rename a phone", "name nickname pair again"),
        entry(.phone, "Switch by itself", "automatically nearby other phone several"),
        entry(.phone, "Connection mode", "usb wifi wi-fi cable only automatic transport route"),
        entry(.phone, "Pair by plugging in", "automatically usb cable zero click"),
        entry(.phone, fold: .details, "Find the phone behind a router", "tether ethernet hop network"),
        entry(.phone, fold: .details, "Use the network cable", "ethernet lan wired adapter wifi wi-fi hotspot access point"),
        entry(.phone, "Phone permissions", "set up everything grant allow access battery restricted fix"),
        entry(.phone, fold: .allowed, PhoneSetup.Grant.notificationAccess.rawValue, "alerts codes otp listener restricted fix"),
        entry(.phone, fold: .allowed, PhoneSetup.Grant.allFilesAccess.rawValue, "storage finder files webdav"),
        entry(.phone, BrokenScreen.title, "cracked dead dark black touch display damaged mirror opens automatically by itself"),
        entry(.phone, StaysAllowed.title, "usb debugging authorization timeout 7 days broken screen forget"),
        entry(.phone, CallHandover.title, "hold keypad dtmf speaker loudspeaker mute call"),
        entry(.phone, fold: .details, "Details", "peer id key address lan ip adb protocol"),
        entry(.alerts, "Floating alerts", "notifications toasts pop-up popup banner"),
        entry(.alerts, "Call alerts", "calls ringing answer decline end phone awareness"),
        entry(.alerts, "Record calls, talk through this Mac", "recording calls voice hands-free folder where saved turn off disable"),
        entry(.alerts, "Sound of calls on this Mac", "microphone speaker headphones earbuds bluetooth input output audio device routing choose"),
        entry(.alerts, "Hide sensitive apps", "privacy bank password authenticator redact"),
        entry(.files, "Shared clipboard", "auto-sync clipboard copy paste clips duplex"),
        entry(.files, "Photos and screenshots", "phone screenshots handoff camera pictures captures preview pop-up popup"),
        entry(.files, "Copy photos and screenshots by itself", "auto-copy photos clipboard captures"),
        entry(.files, "Save new photos and screenshots by itself", "backup folder pictures camera automatic keep import"),
        entry(.files, "Save straight into Downloads", "folder place location conduit received files download where dynamic island notch name"),
        entry(.mirror, "Screen over Wi-Fi", "wireless scrcpy wifi arm disarm adb 5555 shizuku mirror without cable"),
        entry(.mirror, "Turn off when unused", "idle auto-disarm timeout bridge stop"),
        entry(.mirror, "Turn on Mirror when app opens", "automatic start launch login by itself screen phone"),
        entry(.mirror, "Start with the Mirror page", "automatic begin open screen"),
        entry(.mirror, "Game controllers", "gamepad joystick sports"),
        entry(.mirror, "Follow the connection", "quality wifi wi-fi slow lag lighter picture automatic bit rate resolution"),
        entry(.mirror, "Mouse drag selects text", "true mouse instead of touch pointer hover"),
        entry(.mirror, "Show frame rate", "stream numbers fps bit rate speed route"),
        entry(.mirror, "Keep apps open on the phone when PC Mode ends", "move apps desktop dex running close"),
        entry(.mirror, "Mouse drag selects text in PC Mode", "true mouse instead of touch pointer hover ctrl click dex"),
        entry(.mirror, "Right-click in PC Mode", "mouse button back context menu desktop dex"),
        entry(.look, "Wallpaper and style", "theme colour color accent dark mode light glass material you monet"),
        entry(.look, "Now playing on Home", "music player horizontal vertical layout"),
        entry(.look, "Phone's music on this Mac", "song control center centre media keys play pause dynamic island notch now playing"),
        entry(.look, "Interface font", "typeface text letters jakarta san francisco system"),
        entry(.shortcuts, fold: .shortcuts, "Keyboard shortcuts", "hotkey keys rebind combination"),
        entry(.thisMac, "What this Mac needs", "health check missing local network accessibility screen recording permission"),
        entry(.thisMac, "Open at login", "autostart startup boot start background"),
        entry(.thisMac, "Let this phone control this Mac", "allow remote pc touchpad trackpad keyboard media keys"),
        entry(.thisMac, fold: .programs, "adb", "path android platform tools homebrew program"),
        entry(.thisMac, fold: .programs, "scrcpy", "path homebrew program mirror"),
        entry(.about, "About Conduit", "version licence"),
        entry(.about, "What's new", "changelog changes update release notes"),
    ]

    private static func entry(_ group: SettingsGroup, fold: SettingsFold? = nil, _ title: String, _ words: String) -> SettingsEntry {
        SettingsEntry(group: group, fold: fold, title: title, words: words)
    }

    /// Settings that match every word of `query`, in any field (port of the Linux app's `search_in`): titles
    /// that start with it first, then titles that contain it, then the rest. Nothing for an empty query.
    public static func results(_ query: String) -> [SettingsEntry] {
        let words = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard !words.isEmpty else { return [] }
        let whole = words.joined(separator: " ")
        return entries.enumerated().compactMap { offset, e -> (Int, Int, SettingsEntry)? in
            let title = e.title.lowercased()
            let hay = "\(title) \(e.words) \(e.group.title.lowercased())"
            guard words.allSatisfy(hay.contains) else { return nil }
            return (title.hasPrefix(whole) ? 0 : title.contains(whole) ? 1 : 2, offset, e)
        }
        .sorted { ($0.0, $0.1) < ($1.0, $1.1) }
        .map(\.2)
    }
}
