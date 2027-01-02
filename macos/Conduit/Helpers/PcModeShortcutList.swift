import Foundation

/// PC Mode's list of shortcuts: every action of the scope with the user's own keys.
public enum PcModeShortcutList {
    public enum Group: CaseIterable, Sendable {
        case go
        case windows
        case layouts
        case phone

        public var title: String {
            switch self {
            case .go: return "Open and switch"
            case .windows: return "Windows"
            case .layouts: return "Layouts"
            case .phone: return "Phone"
            }
        }

        public var actions: [ShortcutAction] {
            switch self {
            case .go:
                return [.pcSwitchWindows, .pcOverview, .pcToggleAppDrawer, .pcHome, .pcNotifications, .pcQuickSettings,
                        .pcShortcutList, .pcStop]
            case .windows:
                return [.pcFocusNext, .pcFocusPrevious, .pcSnapLeft, .pcSnapRight, .pcMonocle, .pcMinimizeWindow, .pcCloseWindow]
            case .layouts:
                return [.pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5]
            case .phone:
                return [.pcBack, .pcVolumeUp, .pcVolumeDown, .pcMute, .pcBrightnessUp, .pcBrightnessDown, .pcScreenshot, .pcScreenOff,
                        .pcGameMode]
            }
        }
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public let action: ShortcutAction
        /// One entry per key; empty when the user has set none.
        public let keys: [String]
        /// macOS or another app already uses the combination.
        public let isUnavailable: Bool

        public var id: String { action.rawValue }
    }

    public static func rows(_ group: Group, bindings: [ShortcutAction: KeyCombo], unavailable: Set<ShortcutAction>) -> [Row] {
        group.actions.map {
            Row(action: $0, keys: bindings[$0].map(keys) ?? [], isUnavailable: unavailable.contains($0))
        }
    }

    public static func keys(_ combo: KeyCombo) -> [String] {
        combo.modifiers.symbols.map(String.init) + [combo.keyName]
    }

    /// Mouse and trackpad. The swipes are those of `TaskbarSwipe`.
    public static let pointer: [(how: String, what: String)] = [
        ("Two fingers up on the taskbar", "Overview"),
        ("Two fingers down on the taskbar", "Show the desktop"),
        ("Two fingers sideways on the taskbar", "Switch windows"),
        ("⌥-click an app or window", "Close the window"),
        ("Right-click an app or the taskbar", "More actions"),
        ("Drop files on a window, or ⌘V", "Hand files or a picture to that app"),
    ]
}
