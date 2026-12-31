/// The menu bar menu: what most people open it for, and everything that is switched once under Options.
public enum StatusMenu: String, CaseIterable, Sendable {
    /// Which phone, how it is connected, its battery; then what is in the way, and what runs right now.
    case state, localNetworkBlocked, wirelessOff, live
    /// Only while there is no connection.
    case connect
    case open
    /// Only with several phones.
    case phones
    case screen, continueHere, pcMode, camera, send, ring
    case options, settings, quit
    case sharedClipboard, screenshots, copyScreenshots, floatingAlerts, hideSensitive
    case finder, screenOverWifi, recordCamera
    case disconnect

    /// From top to bottom, with a line between the groups.
    public static let main: [[StatusMenu]] = [
        [.state, .localNetworkBlocked, .wirelessOff, .live, .connect, .open, .phones],
        [.screen, .continueHere, .pcMode, .camera, .send, .ring],
        [.options, .settings],
        [.quit],
    ]
    public static let submenu: [[StatusMenu]] = [
        [.sharedClipboard, .screenshots, .copyScreenshots, .floatingAlerts, .hideSensitive],
        [.finder, .screenOverWifi, .recordCamera],
        [.disconnect],
    ]

    /// `isOn`: it runs, so a click ends it.
    public func title(isOn: Bool = false) -> String {
        switch self {
        case .state, .live: return ""
        case .localNetworkBlocked: return "macOS blocks the way to your phone (Local Network)"
        case .wirelessOff: return "Wireless is off on the phone: cable only"
        case .connect: return "Connect"
        case .open: return "Open Conduit"
        case .phones: return "Switch phone"
        case .screen: return isOn ? "Close phone screen" : "Phone screen"
        case .continueHere: return ContinueHere.title
        case .pcMode: return isOn ? "Close PC Mode" : "PC Mode"
        case .camera: return isOn ? "Close phone camera" : "Phone camera"
        case .send: return "Send to phone…"
        case .ring: return isOn ? "Stop ringing" : "Ring phone"
        case .options: return "Options"
        case .settings: return "Settings…"
        case .quit: return "Quit Conduit"
        case .sharedClipboard: return "Shared clipboard"
        case .screenshots: return "Photos and screenshots"
        case .copyScreenshots: return "Copy photos and screenshots by itself"
        case .floatingAlerts: return "Floating alerts"
        case .hideSensitive: return "Hide sensitive apps"
        case .finder: return isOn ? "Hide from Finder" : "Show in Finder"
        case .screenOverWifi: return isOn ? "Pause screen over Wi-Fi" : "Turn on screen over Wi-Fi"
        case .recordCamera: return "Record the phone camera"
        case .disconnect: return "Disconnect"
        }
    }
}
