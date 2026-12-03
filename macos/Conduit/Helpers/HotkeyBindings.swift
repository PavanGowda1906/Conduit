import Foundation

// Pure PC Mode keyboard shortcuts: the ⌃⌥ bindings `HotkeyCenter` registers with Carbon (virtual
// key codes and modifier masks as plain constants, so this module needs no Carbon import), and
// the window cycle behind ⌃⌥J / ⌃⌥K. No I/O.

/// What a PC Mode shortcut does.
public enum PcModeHotkeyAction: Equatable, Sendable {
    case snapLeft
    case snapRight
    case monocle
    case layout(TileLayout)
    case focusNext
    case focusPrevious
    case closeFocused
    case toggleAppDrawer
}

/// One shortcut: Carbon hot key id, virtual key code, modifier mask and action.
public struct PcModeHotkeyBinding: Equatable, Sendable {
    public let id: UInt32
    public let keyCode: UInt32
    public let modifiers: UInt32
    public let action: PcModeHotkeyAction
    /// The key as macOS menus show it: `←`, `1`, `J`, `Space`.
    public let keyName: String

    /// `⌃⌥Space`, for tooltips and the App Drawer's key chip.
    public var displayString: String { PcModeHotkeys.modifierSymbols + keyName }
}

public enum PcModeHotkeys {
    /// Carbon `controlKey` (1 << controlKeyBit 12) and `optionKey` (1 << optionKeyBit 11).
    public static let controlKey: UInt32 = 0x1000
    public static let optionKey: UInt32 = 0x0800
    /// Every PC Mode shortcut uses ⌃⌥.
    public static let modifiers: UInt32 = controlKey | optionKey
    public static let modifierSymbols = "⌃⌥"
    /// `EventHotKeyID.signature` of every PC Mode hot key: the four characters `CdPM`.
    public static let signature: UInt32 = 0x4364_504D

    /// Carbon virtual key codes (HIToolbox Events.h, ANSI layout positions).
    public enum KeyCode {
        public static let leftArrow: UInt32 = 0x7B
        public static let rightArrow: UInt32 = 0x7C
        public static let upArrow: UInt32 = 0x7E
        /// `1` to `5` (kVK_ANSI_5 is 0x17, after kVK_ANSI_6 0x16).
        public static let digits: [UInt32] = [0x12, 0x13, 0x14, 0x15, 0x17]
        public static let j: UInt32 = 0x26
        public static let k: UInt32 = 0x28
        public static let w: UInt32 = 0x0D
        public static let space: UInt32 = 0x31
    }

    /// ⌃⌥← / → snap the focused window, ⌃⌥↑ Monocle, ⌃⌥1-5 the switcher's layouts in order,
    /// ⌃⌥J / K focus the next / previous window, ⌃⌥W closes the focused window, ⌃⌥Space toggles
    /// the App Drawer. Ids start at 1.
    public static let bindings: [PcModeHotkeyBinding] = {
        var list: [PcModeHotkeyBinding] = []
        func add(_ keyCode: UInt32, _ keyName: String, _ action: PcModeHotkeyAction) {
            list.append(PcModeHotkeyBinding(id: UInt32(list.count + 1), keyCode: keyCode, modifiers: modifiers,
                                            action: action, keyName: keyName))
        }
        add(KeyCode.leftArrow, "←", .snapLeft)
        add(KeyCode.rightArrow, "→", .snapRight)
        add(KeyCode.upArrow, "↑", .monocle)
        for (index, (keyCode, layout)) in zip(KeyCode.digits, TileLayout.allCases).enumerated() {
            add(keyCode, "\(index + 1)", .layout(layout))
        }
        add(KeyCode.j, "J", .focusNext)
        add(KeyCode.k, "K", .focusPrevious)
        add(KeyCode.w, "W", .closeFocused)
        add(KeyCode.space, "Space", .toggleAppDrawer)
        return list
    }()

    public static func binding(forId id: UInt32) -> PcModeHotkeyBinding? {
        bindings.first { $0.id == id }
    }

    public static func action(forId id: UInt32) -> PcModeHotkeyAction? {
        binding(forId: id)?.action
    }

    public static func binding(for action: PcModeHotkeyAction) -> PcModeHotkeyBinding? {
        bindings.first { $0.action == action }
    }

    /// `⌃⌥Space` for `.toggleAppDrawer`.
    public static func displayString(for action: PcModeHotkeyAction) -> String? {
        binding(for: action)?.displayString
    }
}

/// ⌃⌥J / ⌃⌥K: the window after or before the focused one, wrapping around. With no focused
/// window (the desktop is showing) `next` starts at the first window and `previous` at the last.
///
/// The cycle follows the windows' creation order (task id), not the z-order: focusing a window
/// moves it to the top of the z-order, so stepping through the z-order would bounce between the
/// two top windows and J and K would not undo each other.
public enum WindowCycle {
    public static func next(windows: [PhoneTask], focused: Int?) -> PhoneTask? {
        step(windows, focused: focused, by: 1)
    }

    public static func previous(windows: [PhoneTask], focused: Int?) -> PhoneTask? {
        step(windows, focused: focused, by: -1)
    }

    private static func step(_ windows: [PhoneTask], focused: Int?, by delta: Int) -> PhoneTask? {
        let ordered = windows.sorted { $0.taskId < $1.taskId }
        guard !ordered.isEmpty else { return nil }
        guard let focused, let index = ordered.firstIndex(where: { $0.taskId == focused }) else {
            return delta > 0 ? ordered.first : ordered.last
        }
        let n = ordered.count
        return ordered[((index + delta) % n + n) % n]
    }
}
