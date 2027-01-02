import Foundation

// Pure keyboard shortcut model: scopes, every bindable action with its default, key combos as
// Carbon virtual key codes plus modifier bits (plain constants, so this module needs no Carbon or
// AppKit import), glyph display (`⌃⌥←`), and validation / conflict rules. No I/O.

// MARK: - Modifiers

/// Carbon modifier bits (HIToolbox Events.h): `cmdKey` 1 << 8, `shiftKey` 1 << 9, `optionKey`
/// 1 << 11, `controlKey` 1 << 12. Other bits (Caps Lock, Fn) are dropped.
public struct ShortcutModifiers: OptionSet, Hashable, Codable, Sendable {
    public let rawValue: UInt32

    public init(rawValue: UInt32) {
        self.rawValue = rawValue & Self.knownBits
    }

    public static let command = ShortcutModifiers(rawValue: 0x0100)
    public static let shift = ShortcutModifiers(rawValue: 0x0200)
    public static let option = ShortcutModifiers(rawValue: 0x0800)
    public static let control = ShortcutModifiers(rawValue: 0x1000)

    private static let knownBits: UInt32 = 0x0100 | 0x0200 | 0x0800 | 0x1000

    /// ⌘, ⌃ or ⌥: what turns a typing key into a shortcut. Shift alone does not.
    public var hasChordModifier: Bool { !intersection([.command, .control, .option]).isEmpty }

    /// macOS menu order: `⌃⌥⇧⌘`.
    public var symbols: String {
        var s = ""
        if contains(.control) { s += "⌃" }
        if contains(.option) { s += "⌥" }
        if contains(.shift) { s += "⇧" }
        if contains(.command) { s += "⌘" }
        return s
    }
}

// MARK: - Key combo

/// One key plus modifiers. `keyCode` is the Carbon virtual key code (a physical ANSI position).
public struct KeyCombo: Hashable, Codable, Sendable {
    public let keyCode: UInt32
    public let modifiers: ShortcutModifiers

    public init(keyCode: UInt32, modifiers: ShortcutModifiers) {
        self.keyCode = keyCode
        self.modifiers = modifiers
    }

    public init(_ keyCode: UInt32, _ modifiers: ShortcutModifiers) {
        self.init(keyCode: keyCode, modifiers: modifiers)
    }

    private enum CodingKeys: String, CodingKey { case keyCode, modifiers }

    /// Rejects key codes outside Carbon's 0...127 range, so a damaged store can never register junk.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let code = try c.decode(UInt32.self, forKey: .keyCode)
        guard code <= KeyCode.maxKeyCode else {
            throw DecodingError.dataCorruptedError(forKey: .keyCode, in: c, debugDescription: "key code out of range")
        }
        keyCode = code
        modifiers = try c.decode(ShortcutModifiers.self, forKey: .modifiers)
    }

    /// Carbon modifier mask for `RegisterEventHotKey`.
    public var carbonModifiers: UInt32 { modifiers.rawValue }

    /// The key as macOS menus show it: `←`, `1`, `J`, `Space`, `F5`, `⌫`.
    public var keyName: String { KeyCode.name(for: keyCode) }

    /// `⌃⌥←`, `⇧⌘M`.
    public var displayString: String { modifiers.symbols + keyName }

    public var isFunctionKey: Bool { KeyCode.functionKeys.contains(keyCode) }

    /// `NSMenuItem.keyEquivalent` for the key (lowercase letters, AppKit function-key characters
    /// for arrows and F-keys), or nil for keys a menu can't tell apart (keypad, media keys).
    public var menuKeyEquivalent: String? { KeyCode.menuKeyEquivalent(for: keyCode) }
}

/// Carbon virtual key codes (HIToolbox Events.h, `kVK_*`) and their display names.
public enum KeyCode {
    public static let maxKeyCode: UInt32 = 0x7F

    public static let a: UInt32 = 0x00, s: UInt32 = 0x01, d: UInt32 = 0x02, f: UInt32 = 0x03
    public static let h: UInt32 = 0x04, g: UInt32 = 0x05, z: UInt32 = 0x06, x: UInt32 = 0x07
    public static let c: UInt32 = 0x08, v: UInt32 = 0x09, b: UInt32 = 0x0B, q: UInt32 = 0x0C
    public static let w: UInt32 = 0x0D, e: UInt32 = 0x0E, r: UInt32 = 0x0F, y: UInt32 = 0x10
    public static let t: UInt32 = 0x11, o: UInt32 = 0x1F, u: UInt32 = 0x20, i: UInt32 = 0x22
    public static let p: UInt32 = 0x23, l: UInt32 = 0x25, j: UInt32 = 0x26, k: UInt32 = 0x28
    public static let n: UInt32 = 0x2D, m: UInt32 = 0x2E
    /// `1` to `9`, then `0` (kVK_ANSI_5 is 0x17, after kVK_ANSI_6 0x16).
    public static let digits: [UInt32] = [0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19, 0x1D]
    public static let comma: UInt32 = 0x2B, slash: UInt32 = 0x2C
    public static let equal: UInt32 = 0x18, minus: UInt32 = 0x1B
    public static let leftBracket: UInt32 = 0x21, rightBracket: UInt32 = 0x1E
    public static let returnKey: UInt32 = 0x24
    public static let tab: UInt32 = 0x30
    public static let space: UInt32 = 0x31
    public static let delete: UInt32 = 0x33
    public static let escape: UInt32 = 0x35
    public static let forwardDelete: UInt32 = 0x75
    public static let leftArrow: UInt32 = 0x7B
    public static let rightArrow: UInt32 = 0x7C
    public static let downArrow: UInt32 = 0x7D
    public static let upArrow: UInt32 = 0x7E

    /// F1 ... F20 in order.
    public static let functionKeyList: [UInt32] = [
        0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D,
        0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F, 0x50, 0x5A,
    ]
    public static let functionKeys = Set(functionKeyList)

    /// Command, Shift, Caps Lock, Option, Control (both sides) and Fn: never a shortcut's key.
    public static func isModifierKey(_ code: UInt32) -> Bool {
        (0x36...0x3F).contains(code)
    }

    /// Letters, digits and punctuation: keys that type a character.
    public static func isPrintable(_ code: UInt32) -> Bool {
        printable[code] != nil
    }

    private static let printable: [UInt32: String] = [
        0x00: "A", 0x01: "S", 0x02: "D", 0x03: "F", 0x04: "H", 0x05: "G", 0x06: "Z", 0x07: "X",
        0x08: "C", 0x09: "V", 0x0A: "§", 0x0B: "B", 0x0C: "Q", 0x0D: "W", 0x0E: "E", 0x0F: "R",
        0x10: "Y", 0x11: "T", 0x12: "1", 0x13: "2", 0x14: "3", 0x15: "4", 0x16: "6", 0x17: "5",
        0x18: "=", 0x19: "9", 0x1A: "7", 0x1B: "-", 0x1C: "8", 0x1D: "0", 0x1E: "]", 0x1F: "O",
        0x20: "U", 0x21: "[", 0x22: "I", 0x23: "P", 0x25: "L", 0x26: "J", 0x27: "'", 0x28: "K",
        0x29: ";", 0x2A: "\\", 0x2B: ",", 0x2C: "/", 0x2D: "N", 0x2E: "M", 0x2F: ".", 0x32: "`",
    ]

    private static let special: [UInt32: String] = [
        0x24: "↩", 0x30: "⇥", 0x31: "Space", 0x33: "⌫", 0x35: "⎋", 0x75: "⌦",
        0x73: "↖", 0x77: "↘", 0x74: "⇞", 0x79: "⇟", 0x72: "Help",
        0x7B: "←", 0x7C: "→", 0x7D: "↓", 0x7E: "↑",
        0x41: "Num .", 0x43: "Num *", 0x45: "Num +", 0x47: "Num Clear", 0x4B: "Num /", 0x4C: "⌤",
        0x4E: "Num -", 0x51: "Num =", 0x52: "Num 0", 0x53: "Num 1", 0x54: "Num 2", 0x55: "Num 3",
        0x56: "Num 4", 0x57: "Num 5", 0x58: "Num 6", 0x59: "Num 7", 0x5B: "Num 8", 0x5C: "Num 9",
        0x48: "Volume Up", 0x49: "Volume Down", 0x4A: "Mute",
    ]

    public static func name(for code: UInt32) -> String {
        if let p = printable[code] { return p }
        if let s = special[code] { return s }
        if let index = functionKeyList.firstIndex(of: code) { return "F\(index + 1)" }
        return String(format: "Key %02X", code)
    }

    /// AppKit's `NSUpArrowFunctionKey` (U+F700) ... `NSF20FunctionKey`, `NSHomeFunctionKey` etc.
    public static func menuKeyEquivalent(for code: UInt32) -> String? {
        if let p = printable[code] { return p.lowercased() }
        if let index = functionKeyList.firstIndex(of: code) {
            return scalar(0xF704 + UInt32(index))
        }
        switch code {
        case 0x24: return "\r"
        case 0x30: return "\t"
        case 0x31: return " "
        case 0x33: return "\u{8}"
        case 0x35: return "\u{1B}"
        case 0x75: return scalar(0xF728)
        case 0x73: return scalar(0xF729)
        case 0x77: return scalar(0xF72B)
        case 0x74: return scalar(0xF72C)
        case 0x79: return scalar(0xF72D)
        case 0x72: return scalar(0xF746)
        case 0x7E: return scalar(0xF700)
        case 0x7D: return scalar(0xF701)
        case 0x7B: return scalar(0xF702)
        case 0x7C: return scalar(0xF703)
        default: return nil
        }
    }

    private static func scalar(_ value: UInt32) -> String? {
        Unicode.Scalar(value).map { String(Character($0)) }
    }
}

// MARK: - Scopes

/// Where a shortcut is live. App scopes are Conduit menu key equivalents (Conduit must be the
/// active app); Mirror Mode and PC Mode are Carbon hot keys registered only while their scrcpy
/// window (or, for PC Mode, its taskbar and popovers) is frontmost.
public enum ShortcutScope: String, CaseIterable, Codable, Sendable {
    case appNavigation
    case appActions
    case mirrorMode
    case pcMode

    public var title: String {
        switch self {
        case .appNavigation: return "Getting around"
        case .appActions: return "Actions and switches"
        case .mirrorMode: return "Phone screen"
        case .pcMode: return "PC Mode"
        }
    }

    /// What it was called before.
    fileprivate var searchKeyword: String {
        switch self {
        case .appNavigation: return "navigation"
        case .appActions: return "toggles"
        case .mirrorMode: return "mirror"
        case .pcMode: return ""
        }
    }

    public var subtitle: String {
        switch self {
        case .appNavigation: return "While Conduit is in front"
        case .appActions: return "While Conduit is in front; also in the menu at the top"
        case .mirrorMode: return "Only while the window of the phone's screen is in front"
        case .pcMode: return "Only while PC Mode is in front"
        }
    }

    /// Registered as Carbon hot keys, which take the key before the frontmost app (scrcpy) sees it.
    public var usesSystemHotkeys: Bool {
        self == .mirrorMode || self == .pcMode
    }

    /// Whether a key pressed in one scope can also reach the other. Both app scopes share the menu
    /// bar; PC Mode hot keys stay registered while one of its panels (part of Conduit) is key, so
    /// they shadow the menu then. The Mirror window is another app, so nothing else is live there.
    public func overlaps(_ other: ShortcutScope) -> Bool {
        if self == other { return true }
        switch (self, other) {
        case (.appNavigation, .appActions), (.appActions, .appNavigation): return true
        case (.pcMode, .appNavigation), (.pcMode, .appActions),
             (.appNavigation, .pcMode), (.appActions, .pcMode): return true
        default: return false
        }
    }
}

// MARK: - Actions

/// Every bindable action. Raw values are the persisted ids: never rename one.
public enum ShortcutAction: String, CaseIterable, Codable, Sendable {
    // App Navigation
    case showHome = "nav.home"
    case showFiles = "nav.files"
    case showApps = "nav.apps"
    case showAlerts = "nav.alerts"
    case showActivity = "nav.activity"
    case showMirror = "nav.mirror"
    // "nav.settings" was Go to Settings, until Settings got its own window. Do not use the id again.
    case openSettings = "nav.preferences"
    case focusSearch = "nav.search"
    case openCommands = "nav.commands"
    case toggleWorkspace = "nav.workspace"
    case refreshView = "nav.refresh"
    case showPhones = "nav.phones"

    // Actions & Toggles
    case toggleMirror = "action.mirror"
    case toggleCamera = "action.camera"
    case toggleCameraRecording = "action.cameraRecording"
    case toggleScreenRecording = "action.screenRecording"
    case togglePcMode = "action.pcMode"
    case toggleClipboardSync = "action.clipboardSync"
    case toggleMount = "action.mount"
    case takeScreenshot = "action.screenshot"
    case togglePhoneScreenOff = "action.screenOff"
    case toggleWifi = "action.qs.wifi"
    case toggleMobileData = "action.qs.mobileData"
    case toggleBluetooth = "action.qs.bluetooth"
    case toggleDoNotDisturb = "action.qs.dnd"
    case cycleRinger = "action.qs.ringer"
    case toggleLocation = "action.qs.location"

    // Mirror Mode
    case mirrorBack = "mirror.back"
    case mirrorHome = "mirror.home"
    case mirrorRecents = "mirror.recents"
    case mirrorVolumeUp = "mirror.volumeUp"
    case mirrorVolumeDown = "mirror.volumeDown"
    case mirrorScreenOff = "mirror.screenOff"
    case mirrorScreenshot = "mirror.screenshot"
    case mirrorRotate = "mirror.rotate"
    case mirrorGameMode = "mirror.gameMode"
    case mirrorStop = "mirror.stop"

    // PC Mode: the original twelve ⌃⌥ shortcuts first, in their old order.
    case pcSnapLeft = "pc.snapLeft"
    case pcSnapRight = "pc.snapRight"
    case pcMonocle = "pc.monocle"
    case pcLayout1 = "pc.layout1"
    case pcLayout2 = "pc.layout2"
    case pcLayout3 = "pc.layout3"
    case pcLayout4 = "pc.layout4"
    case pcLayout5 = "pc.layout5"
    case pcFocusNext = "pc.focusNext"
    case pcFocusPrevious = "pc.focusPrevious"
    case pcCloseWindow = "pc.closeWindow"
    case pcToggleAppDrawer = "pc.appDrawer"
    case pcMinimizeWindow = "pc.minimize"
    case pcBack = "pc.back"
    case pcHome = "pc.home"
    case pcOverview = "pc.overview"
    case pcQuickSettings = "pc.quickSettings"
    case pcNotifications = "pc.notifications"
    case pcScreenshot = "pc.screenshot"
    case pcScreenOff = "pc.screenOff"
    case pcStop = "pc.stop"
    case pcSwitchWindows = "pc.switchWindows"
    case pcShortcutList = "pc.shortcutList"
    case pcVolumeUp = "pc.volumeUp"
    case pcVolumeDown = "pc.volumeDown"
    case pcMute = "pc.mute"
    case pcBrightnessUp = "pc.brightnessUp"
    case pcBrightnessDown = "pc.brightnessDown"
    case pcGameMode = "pc.gameMode"

    public var scope: ShortcutScope {
        switch self {
        case .showHome, .showFiles, .showApps, .showAlerts, .showActivity, .showMirror, .openSettings,
             .focusSearch, .openCommands, .toggleWorkspace, .refreshView, .showPhones:
            return .appNavigation
        case .toggleMirror, .toggleCamera, .toggleCameraRecording, .toggleScreenRecording, .togglePcMode, .toggleClipboardSync, .toggleMount,
             .takeScreenshot, .togglePhoneScreenOff, .toggleWifi, .toggleMobileData, .toggleBluetooth,
             .toggleDoNotDisturb, .cycleRinger, .toggleLocation:
            return .appActions
        case .mirrorBack, .mirrorHome, .mirrorRecents, .mirrorVolumeUp, .mirrorVolumeDown, .mirrorScreenOff,
             .mirrorScreenshot, .mirrorRotate, .mirrorGameMode, .mirrorStop:
            return .mirrorMode
        case .pcSnapLeft, .pcSnapRight, .pcMonocle, .pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5,
             .pcFocusNext, .pcFocusPrevious, .pcCloseWindow, .pcToggleAppDrawer, .pcMinimizeWindow, .pcBack,
             .pcHome, .pcOverview, .pcQuickSettings, .pcNotifications, .pcScreenshot, .pcScreenOff, .pcStop,
             .pcSwitchWindows, .pcShortcutList, .pcVolumeUp, .pcVolumeDown, .pcMute, .pcBrightnessUp, .pcBrightnessDown,
             .pcGameMode:
            return .pcMode
        }
    }

    public var title: String {
        switch self {
        case .showHome: return "Go to Home"
        case .showFiles: return "Go to Files"
        case .showApps: return "Go to Apps"
        case .showAlerts: return "Go to Alerts"
        case .showActivity: return "Go to Activity"
        case .showMirror: return "Go to Mirror"
        case .openSettings: return "Open Settings"
        case .focusSearch: return "Search on this page"
        case .openCommands: return "Search everything…"
        case .toggleWorkspace: return "Show or hide Conduit"
        case .refreshView: return "Refresh this page"
        case .showPhones: return "Switch phone…"
        case .toggleMirror: return "Phone screen"
        case .toggleCamera: return "Phone camera"
        case .toggleCameraRecording: return "Record the phone camera"
        case .toggleScreenRecording: return "Record the phone screen"
        case .togglePcMode: return "PC Mode"
        case .toggleClipboardSync: return "Shared clipboard"
        case .toggleMount: return "Show in Finder"
        case .takeScreenshot: return "Take a phone screenshot"
        case .togglePhoneScreenOff: return "Phone's own screen on or off"
        case .toggleWifi: return "Phone's Wi-Fi on or off"
        case .toggleMobileData: return "Phone's mobile data on or off"
        case .toggleBluetooth: return "Phone's Bluetooth on or off"
        case .toggleDoNotDisturb: return "Do Not Disturb on or off"
        case .cycleRinger: return "Ring, vibrate or mute"
        case .toggleLocation: return "Phone's location on or off"
        case .mirrorBack: return "Back"
        case .mirrorHome: return "Home"
        case .mirrorRecents: return "Recents"
        case .mirrorVolumeUp: return "Volume up"
        case .mirrorVolumeDown: return "Volume down"
        case .mirrorScreenOff: return "Phone's own screen on or off"
        case .mirrorScreenshot: return "Copy a screenshot"
        case .mirrorRotate: return "Rotate the picture"
        case .mirrorGameMode, .pcGameMode: return "Game mode"
        case .mirrorStop: return "Close phone screen"
        case .pcSnapLeft: return "Window to the left half"
        case .pcSnapRight: return "Window to the right half"
        case .pcMonocle: return "Only this window"
        case .pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5:
            return tileLayout?.title ?? ""
        case .pcFocusNext: return "Next window"
        case .pcFocusPrevious: return "Previous window"
        case .pcCloseWindow: return "Close this window"
        case .pcToggleAppDrawer: return "All apps"
        case .pcMinimizeWindow: return "Minimize this window"
        case .pcBack: return "Back"
        case .pcHome: return "Home (shows the desktop)"
        case .pcOverview: return "Overview"
        case .pcQuickSettings: return "Quick settings"
        case .pcNotifications: return "Notifications"
        case .pcScreenshot: return "Copy a screenshot"
        case .pcScreenOff: return "Phone's own screen on or off"
        case .pcStop: return "Close PC Mode"
        case .pcSwitchWindows: return "Switch windows (hold to choose)"
        case .pcShortcutList: return "List of shortcuts"
        case .pcVolumeUp: return "Volume up"
        case .pcVolumeDown: return "Volume down"
        case .pcMute: return "Sound off or on"
        case .pcBrightnessUp: return "Phone screen brighter"
        case .pcBrightnessDown: return "Phone screen darker"
        }
    }

    /// Material Symbols name.
    public var icon: String {
        switch self {
        case .showHome: return "home"
        case .showFiles: return "folder"
        case .showApps: return "apps"
        case .showAlerts: return "notifications"
        case .showActivity: return "history"
        case .showMirror: return "smartphone"
        case .openSettings: return "settings"
        case .focusSearch: return "search"
        case .openCommands: return "manage_search"
        case .toggleWorkspace: return "laptop_mac"
        case .refreshView: return "refresh"
        case .showPhones: return "smartphone"
        case .toggleMirror: return "smartphone"
        case .toggleCamera: return "videocam"
        case .toggleCameraRecording: return "fiber_manual_record"
        case .toggleScreenRecording: return "fiber_manual_record"
        case .togglePcMode: return "desktop_windows"
        case .toggleClipboardSync: return "content_paste"
        case .toggleMount: return "folder_shared"
        case .takeScreenshot, .mirrorScreenshot: return "screenshot"
        case .togglePhoneScreenOff, .mirrorScreenOff, .pcScreenOff: return "mobile_off"
        case .toggleWifi: return "wifi"
        case .toggleMobileData: return "signal_cellular_alt"
        case .toggleBluetooth: return "bluetooth"
        case .toggleDoNotDisturb: return "do_not_disturb_on"
        case .cycleRinger: return "ring_volume"
        case .toggleLocation: return "location_on"
        case .mirrorBack, .pcBack: return "arrow_back"
        case .mirrorHome: return "circle"
        case .mirrorRecents, .pcOverview, .pcSwitchWindows: return "filter_none"
        case .pcShortcutList: return "keyboard"
        case .mirrorVolumeUp, .pcVolumeUp: return "volume_up"
        case .mirrorVolumeDown, .pcVolumeDown: return "volume_down"
        case .pcMute: return "volume_off"
        case .pcBrightnessUp: return "light_mode"
        case .pcBrightnessDown: return "dark_mode"
        case .mirrorRotate: return "screen_rotation"
        case .mirrorGameMode, .pcGameMode: return "sports_esports"
        case .mirrorStop, .pcStop: return "stop_circle"
        case .pcSnapLeft: return "chevron_left"
        case .pcSnapRight: return "chevron_right"
        case .pcMonocle: return "open_in_full"
        case .pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5: return "auto_awesome_mosaic"
        case .pcFocusNext, .pcFocusPrevious: return "swap_vert"
        case .pcCloseWindow: return "close"
        case .pcToggleAppDrawer: return "apps"
        case .pcMinimizeWindow: return "minimize"
        case .pcHome: return "home"
        case .pcQuickSettings: return "tune"
        case .pcNotifications: return "notifications"
        case .pcScreenshot: return "screenshot_monitor"
        }
    }

    /// Extra words the Settings search matches besides the title and scope.
    public var searchKeywords: [String] {
        switch self {
        case .showFiles: return ["storage", "tab"]
        case .showAlerts: return ["notifications", "tab"]
        case .showActivity: return ["history", "transfers", "handoff", "screenshots", "tab"]
        case .showMirror: return ["tab", "camera"]
        case .showHome, .showApps: return ["tab"]
        case .openSettings: return ["preferences"]
        case .openCommands: return ["command", "palette", "find"]
        case .focusSearch: return ["focus", "find"]
        case .toggleWorkspace: return ["window", "open", "workspace"]
        case .showPhones: return ["rename", "pair again", "device", "list"]
        case .toggleMirror: return ["mirror", "scrcpy"]
        case .toggleCameraRecording: return ["recording", "video", "capture", "webcam"]
        case .toggleScreenRecording: return ["recording", "video", "capture", "mirror"]
        case .toggleMount: return ["mount", "unmount", "eject", "webdav", "storage", "folder"]
        case .toggleClipboardSync: return ["copy", "paste", "sync"]
        case .togglePhoneScreenOff, .mirrorScreenOff, .pcScreenOff: return ["phone screen off", "display", "dark"]
        case .mirrorRecents, .pcOverview: return ["app switch", "recent apps"]
        case .mirrorRotate: return ["orientation"]
        case .mirrorStop: return ["stop"]
        case .mirrorScreenshot, .pcScreenshot: return ["clipboard"]
        case .pcSnapLeft, .pcSnapRight: return ["snap", "tile"]
        case .pcMonocle: return ["monocle", "tile"]
        case .pcFocusNext, .pcFocusPrevious, .pcCloseWindow, .pcMinimizeWindow: return ["focused"]
        case .pcToggleAppDrawer: return ["drawer"]
        case .mirrorGameMode, .pcGameMode: return ["games", "mouse", "pointer", "keyboard"]
        case .toggleDoNotDisturb: return ["dnd", "quick settings"]
        case .toggleWifi, .toggleMobileData, .toggleBluetooth, .cycleRinger, .toggleLocation:
            return ["quick settings"]
        case .pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5: return ["layout", "tile", "tiling", "split", "stack", "grid", "monocle"]
        case .pcSwitchWindows: return ["tab", "switcher"]
        case .pcShortcutList: return ["keyboard", "help"]
        case .pcVolumeUp, .pcVolumeDown, .pcMute: return ["sound", "mute", "level"]
        case .pcBrightnessUp, .pcBrightnessDown: return ["brightness", "display", "level"]
        default: return []
        }
    }

    /// The PC Mode layout behind `pcLayout1` ... `pcLayout5` (the switcher's order).
    public var tileLayout: TileLayout? {
        let layouts: [ShortcutAction] = [.pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5]
        guard let index = layouts.firstIndex(of: self), index < TileLayout.allCases.count else { return nil }
        return TileLayout.allCases[index]
    }

    /// Seconds between two steps while the keys are held; `nil` for what happens once a press.
    public var repeatInterval: TimeInterval? {
        switch self {
        case .pcSwitchWindows: return 0.16
        case .pcVolumeUp, .pcVolumeDown, .pcBrightnessUp, .pcBrightnessDown: return 0.08
        default: return nil
        }
    }

    public static func pcLayout(_ layout: TileLayout) -> ShortcutAction? {
        let layouts: [ShortcutAction] = [.pcLayout1, .pcLayout2, .pcLayout3, .pcLayout4, .pcLayout5]
        guard let index = TileLayout.allCases.firstIndex(of: layout), index < layouts.count else { return nil }
        return layouts[index]
    }

    public static func actions(in scope: ShortcutScope) -> [ShortcutAction] {
        allCases.filter { $0.scope == scope }
    }

    /// Carbon `EventHotKeyID.id`: the action's position, from 1. Stable within one build.
    public var hotkeyId: UInt32 {
        UInt32((Self.allCases.firstIndex(of: self) ?? 0) + 1)
    }

    public init?(hotkeyId: UInt32) {
        let index = Int(hotkeyId) - 1
        guard Self.allCases.indices.contains(index) else { return nil }
        self = Self.allCases[index]
    }

    /// Case-insensitive match of every whitespace-separated term against the title, scope and
    /// keywords, plus the current shortcut's glyphs (`⌘M`).
    public func matches(query: String, combo: KeyCombo?) -> Bool {
        let terms = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard !terms.isEmpty else { return true }
        let haystack = ([title, scope.title, scope.searchKeyword] + searchKeywords).joined(separator: " ").lowercased()
            + " " + (combo?.displayString.lowercased() ?? "unassigned")
        return terms.allSatisfy { haystack.contains($0) }
    }
}

// MARK: - Defaults

public enum ShortcutDefaults {
    /// Carbon `EventHotKeyID.signature` of every Conduit hot key: the four characters `CdKS`.
    public static let hotkeySignature: UInt32 = 0x4364_4B53

    private static let cmd: ShortcutModifiers = .command
    private static let ctrlOpt: ShortcutModifiers = [.control, .option]

    /// Shipped bindings. Actions missing here start unassigned.
    public static let combos: [ShortcutAction: KeyCombo] = [
        // ⌘1–⌘6 follow the navigation pill, left to right.
        .showHome: KeyCombo(KeyCode.digits[0], cmd),
        .showFiles: KeyCombo(KeyCode.digits[1], cmd),
        .showApps: KeyCombo(KeyCode.digits[2], cmd),
        .showAlerts: KeyCombo(KeyCode.digits[3], cmd),
        .showMirror: KeyCombo(KeyCode.digits[4], cmd),
        .showActivity: KeyCombo(KeyCode.digits[5], cmd),
        .openSettings: KeyCombo(KeyCode.comma, cmd),
        .focusSearch: KeyCombo(KeyCode.f, cmd),
        .openCommands: KeyCombo(KeyCode.k, cmd),
        .refreshView: KeyCombo(KeyCode.r, cmd),
        .showPhones: KeyCombo(KeyCode.p, cmd),
        .toggleMirror: KeyCombo(KeyCode.m, cmd),
        // Mirror Mode: ⌃⌥ letters scrcpy's own ⌘ / ⌥ shortcuts and common window managers leave free.
        .mirrorBack: KeyCombo(KeyCode.b, ctrlOpt),
        .mirrorHome: KeyCombo(KeyCode.h, ctrlOpt),
        .mirrorRecents: KeyCombo(KeyCode.r, ctrlOpt),
        .mirrorGameMode: KeyCombo(KeyCode.g, ctrlOpt),
        .mirrorStop: KeyCombo(KeyCode.q, ctrlOpt),
        // PC Mode: the original twelve.
        .pcSnapLeft: KeyCombo(KeyCode.leftArrow, ctrlOpt),
        .pcSnapRight: KeyCombo(KeyCode.rightArrow, ctrlOpt),
        .pcMonocle: KeyCombo(KeyCode.upArrow, ctrlOpt),
        .pcLayout1: KeyCombo(KeyCode.digits[0], ctrlOpt),
        .pcLayout2: KeyCombo(KeyCode.digits[1], ctrlOpt),
        .pcLayout3: KeyCombo(KeyCode.digits[2], ctrlOpt),
        .pcLayout4: KeyCombo(KeyCode.digits[3], ctrlOpt),
        .pcLayout5: KeyCombo(KeyCode.digits[4], ctrlOpt),
        .pcFocusNext: KeyCombo(KeyCode.j, ctrlOpt),
        .pcFocusPrevious: KeyCombo(KeyCode.k, ctrlOpt),
        .pcCloseWindow: KeyCombo(KeyCode.w, ctrlOpt),
        .pcToggleAppDrawer: KeyCombo(KeyCode.space, ctrlOpt),
        .pcSwitchWindows: KeyCombo(KeyCode.tab, ctrlOpt),
        .pcShortcutList: KeyCombo(KeyCode.slash, ctrlOpt),
        .pcVolumeUp: KeyCombo(KeyCode.equal, ctrlOpt),
        .pcVolumeDown: KeyCombo(KeyCode.minus, ctrlOpt),
        .pcMute: KeyCombo(KeyCode.digits[9], ctrlOpt),
        .pcBrightnessUp: KeyCombo(KeyCode.rightBracket, ctrlOpt),
        .pcBrightnessDown: KeyCombo(KeyCode.leftBracket, ctrlOpt),
        .pcGameMode: KeyCombo(KeyCode.g, ctrlOpt),
    ]

    public static func combo(for action: ShortcutAction) -> KeyCombo? {
        combos[action]
    }
}

// MARK: - Validation and conflicts

public enum ShortcutValidationError: Error, Equatable, Sendable {
    /// Only a modifier key was pressed.
    case modifierOnly
    /// A typing or navigation key without ⌘, ⌃ or ⌥ (function keys are fine on their own).
    case needsModifier
    /// The key has no menu key equivalent (keypad, media keys), so app shortcuts can't use it.
    case unsupportedKey
    /// macOS or Conduit's own menus already own the combination.
    case reserved(String)

    public var message: String {
        switch self {
        case .modifierOnly: return "Press a key together with the modifiers"
        case .needsModifier: return "Add ⌘, ⌃ or ⌥ to this key (F-keys work on their own)"
        case .unsupportedKey: return "Conduit's menus can't use this key; pick another"
        case .reserved(let owner): return "Reserved for \(owner)"
        }
    }
}

public enum ShortcutConflictChecker {
    /// Owned by macOS in every app; Carbon refuses most of them anyway.
    static let systemReserved: [KeyCombo: String] = [
        KeyCombo(KeyCode.tab, .command): "the macOS app switcher",
        KeyCombo(KeyCode.tab, [.command, .shift]): "the macOS app switcher",
        KeyCombo(KeyCode.space, .command): "Spotlight",
        KeyCombo(KeyCode.q, [.control, .command]): "Lock Screen",
        KeyCombo(KeyCode.escape, [.option, .command]): "Force Quit",
        KeyCombo(KeyCode.digits[2], [.shift, .command]): "macOS screenshots",
        KeyCombo(KeyCode.digits[3], [.shift, .command]): "macOS screenshots",
        KeyCombo(KeyCode.digits[4], [.shift, .command]): "macOS screenshots",
    ]

    /// Conduit's fixed menu items (App and Edit menus), which take these keys while Conduit is active.
    static let menuReserved: [KeyCombo: String] = [
        KeyCombo(KeyCode.q, .command): "Quit Conduit",
        KeyCombo(KeyCode.h, .command): "Hide Conduit",
        KeyCombo(KeyCode.h, [.option, .command]): "Hide Others",
        KeyCombo(KeyCode.w, .command): "Close Window",
        KeyCombo(KeyCode.z, .command): "Undo",
        KeyCombo(KeyCode.z, [.shift, .command]): "Redo",
        KeyCombo(KeyCode.x, .command): "Cut",
        KeyCombo(KeyCode.c, .command): "Copy",
        KeyCombo(KeyCode.v, .command): "Paste",
        KeyCombo(KeyCode.a, .command): "Select All",
    ]

    /// nil when `combo` may be bound in `scope`.
    public static func validate(_ combo: KeyCombo, for scope: ShortcutScope) -> ShortcutValidationError? {
        if KeyCode.isModifierKey(combo.keyCode) { return .modifierOnly }
        if !combo.isFunctionKey && !combo.modifiers.hasChordModifier { return .needsModifier }
        if let owner = systemReserved[combo] { return .reserved(owner) }
        if !scope.usesSystemHotkeys {
            if combo.menuKeyEquivalent == nil { return .unsupportedKey }
            if let owner = menuReserved[combo] { return .reserved(owner) }
        }
        return nil
    }

    /// Actions other than `action` bound to `combo` in a scope that overlaps `action`'s, in
    /// `ShortcutAction.allCases` order.
    public static func conflicts(for action: ShortcutAction, combo: KeyCombo,
                                 in bindings: [ShortcutAction: KeyCombo]) -> [ShortcutAction] {
        ShortcutAction.allCases.filter { other in
            other != action && bindings[other] == combo && other.scope.overlaps(action.scope)
        }
    }

    /// Every bound action that shares its combo with another in an overlapping scope, mapped to
    /// the actions it collides with.
    public static func allConflicts(in bindings: [ShortcutAction: KeyCombo]) -> [ShortcutAction: [ShortcutAction]] {
        var byCombo: [KeyCombo: [ShortcutAction]] = [:]
        for action in ShortcutAction.allCases {
            if let combo = bindings[action] { byCombo[combo, default: []].append(action) }
        }
        var out: [ShortcutAction: [ShortcutAction]] = [:]
        for actions in byCombo.values where actions.count > 1 {
            for action in actions {
                let others = actions.filter { $0 != action && $0.scope.overlaps(action.scope) }
                if !others.isEmpty { out[action] = others }
            }
        }
        return out
    }
}
