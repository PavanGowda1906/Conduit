/// The groups of the Settings window, in their order.
public enum SettingsGroup: String, CaseIterable, Sendable {
    case phone, alerts, files, mirror, look, shortcuts, thisMac, about

    public var title: String {
        switch self {
        case .phone: return "Phone"
        case .alerts: return "Alerts and calls"
        case .files: return "Clipboard and files"
        case .mirror: return "Mirror and PC Mode"
        case .look: return "Look"
        case .shortcuts: return "Shortcuts"
        case .thisMac: return "This Mac"
        case .about: return "About"
        }
    }

    public var icon: String {
        switch self {
        case .phone: return "smartphone"
        case .alerts: return "notifications"
        case .files: return "folder"
        case .mirror: return "screen_share"
        case .look: return "palette"
        case .shortcuts: return "keyboard"
        case .thisMac: return "laptop_mac"
        case .about: return "info"
        }
    }

    /// The group at the top of the page; `tops`: where each one starts, from the page's upper edge.
    /// `isAtEnd`: the page goes no further, so the last ones never reach the top.
    public static func current(tops: [SettingsGroup: Double], isAtEnd: Bool = false) -> SettingsGroup {
        if isAtEnd, let last = allCases.last { return last }
        return allCases.last { tops[$0].map { $0 <= 80 } ?? false } ?? .phone
    }
}

/// What stays closed until somebody opens it, or comes for something in it.
public enum SettingsFold: CaseIterable, Sendable {
    /// Permissions the phone already gave.
    case allowed
    /// Rare network options, the phone's id and addresses.
    case details
    /// Where adb and scrcpy are.
    case programs
    case shortcuts
}

extension SettingsPart {
    /// Where the command search and "How to fix" land.
    public var group: SettingsGroup {
        switch self {
        case .phones, .phoneSetup, .permissions: return .phone
        // What was one long list: alerts, and right below it clipboard and files.
        case .preferences: return .alerts
        case .wirelessMirroring, .mirror, .pcMode: return .mirror
        case .look: return .look
        case .shortcuts: return .shortcuts
        case .controlPc, .tools: return .thisMac
        case .about: return .about
        }
    }

    public var fold: SettingsFold? {
        switch self {
        case .permissions: return .allowed
        case .shortcuts: return .shortcuts
        default: return nil
        }
    }
}
