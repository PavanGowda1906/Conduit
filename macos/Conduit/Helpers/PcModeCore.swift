import Foundation

// Pure PC Mode state: lifecycle phases, the reversible phone-settings journal and the saved
// user options. No I/O; `PcModeController` and `FreeformSettingsGuard` drive them.

/// PC Mode lifecycle. `handling(_:)` ignores events that do not apply to the current phase.
public enum PcModePhase: Equatable, Sendable {
    case idle
    /// Making sure the phone allows freeform windows, before scrcpy starts.
    case preparing
    /// scrcpy is starting; waiting for its virtual display id.
    case launching
    case running(VirtualDisplayInfo)
    case stopping

    public enum Event: Equatable, Sendable {
        case start
        case prepared
        case displayReady(VirtualDisplayInfo)
        /// scrcpy starts again with another encoder; its display will be a new one.
        case restarting
        case stop
        /// The launch failed before the display came up.
        case failed
        /// scrcpy is gone and the phone settings were handed back.
        case ended
    }

    public func handling(_ event: Event) -> PcModePhase {
        switch (self, event) {
        case (.idle, .start): return .preparing
        case (.preparing, .prepared): return .launching
        case (.launching, .displayReady(let d)): return .running(d)
        case (.running, .restarting): return .launching
        case (.preparing, .stop), (.launching, .stop), (.running, .stop): return .stopping
        case (.preparing, .failed), (.launching, .failed): return .idle
        case (_, .ended): return .idle
        default: return self
        }
    }

    public var isActive: Bool { self != .idle }

    public var display: VirtualDisplayInfo? {
        if case .running(let d) = self { return d }
        return nil
    }
}

/// A global setting's value as `settings get` prints it.
public enum SettingValue: Equatable, Sendable, Codable {
    case unset
    case int(Int)

    /// `null` is unset, digits are a value; anything else is refused (nothing gets written).
    public static func parse(_ output: String) -> SettingValue? {
        let s = output.trimmingCharacters(in: .whitespacesAndNewlines)
        if s == "null" { return .unset }
        guard !s.isEmpty, s.count <= 9, s.allSatisfy(\.isASCII), s.allSatisfy(\.isNumber), let v = Int(s) else { return nil }
        return .int(v)
    }
}

/// The phone's global settings before PC Mode changed them, so they can be put back after PC Mode
/// ends, or on the next launch after a crash.
public struct FreeformSettingsJournal: Equatable, Sendable, Codable {
    /// `ro.serialno`, so a journal is only ever replayed on the phone it came from.
    public var phoneSerialNo: String
    /// Original value of each setting PC Mode changed.
    public var originals: [PhoneShellCommand.GlobalSetting: SettingValue]
    /// Quick Settings' Screen Off turned the phone's own display off (`cmd display power-off 0`);
    /// it must be powered back on (`power-reset 0`) even if Conduit crashes.
    public var displayPoweredOff: Bool
    /// The brightness was set by hand from here, which turned adaptive brightness off.
    public var adaptiveBrightnessOff: Bool

    public init(phoneSerialNo: String, originals: [PhoneShellCommand.GlobalSetting: SettingValue],
                displayPoweredOff: Bool = false, adaptiveBrightnessOff: Bool = false) {
        self.phoneSerialNo = phoneSerialNo
        self.originals = originals
        self.displayPoweredOff = displayPoweredOff
        self.adaptiveBrightnessOff = adaptiveBrightnessOff
    }

    /// Nothing left to undo on that phone.
    public var isEmpty: Bool { originals.isEmpty && !displayPoweredOff && !adaptiveBrightnessOff }

    private enum CodingKeys: String, CodingKey {
        case phoneSerialNo, originals, displayPoweredOff, adaptiveBrightnessOff
        /// Written by the first version, which journaled only the freeform switch.
        case enableFreeformSupport
    }

    /// Only settings Conduit knows are kept, so a tampered journal cannot name other settings.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        phoneSerialNo = try c.decode(String.self, forKey: .phoneSerialNo)
        var out: [PhoneShellCommand.GlobalSetting: SettingValue] = [:]
        let raw = (try? c.decodeIfPresent([String: SettingValue].self, forKey: .originals)) ?? nil
        for (key, value) in raw ?? [:] {
            if let setting = PhoneShellCommand.GlobalSetting(rawValue: key) { out[setting] = value }
        }
        if let legacy = try? c.decodeIfPresent(SettingValue.self, forKey: .enableFreeformSupport), out[.enableFreeformSupport] == nil {
            out[.enableFreeformSupport] = legacy
        }
        originals = out
        // Journals written before Screen Off existed have no flag.
        displayPoweredOff = (try? c.decodeIfPresent(Bool.self, forKey: .displayPoweredOff)) ?? false
        adaptiveBrightnessOff = (try? c.decodeIfPresent(Bool.self, forKey: .adaptiveBrightnessOff)) ?? false
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(phoneSerialNo, forKey: .phoneSerialNo)
        try c.encode(Dictionary(uniqueKeysWithValues: originals.map { ($0.key.rawValue, $0.value) }), forKey: .originals)
        try c.encode(displayPoweredOff, forKey: .displayPoweredOff)
        try c.encode(adaptiveBrightnessOff, forKey: .adaptiveBrightnessOff)
    }
}

public enum FreeformSettingsPlan {
    /// What PC Mode needs while it runs, so nobody has to open Developer options: freeform windows
    /// on, every app resizable, and no forced desktop decorations
    /// (which put vivo's crash-looping launcher on the PC Mode display).
    public static let targets: [(setting: PhoneShellCommand.GlobalSetting, value: Int)] = [
        (.enableFreeformSupport, 1),
        (.forceDesktopModeOnExternalDisplays, 0),
        (.forceResizableActivities, 1),
    ]

    public static func needsChange(_ current: SettingValue, target: Int) -> Bool { current != .int(target) }

    /// `ro.serialno`: `[A-Za-z0-9._-]`, 1 to 64 characters.
    public static func isValidSerialNo(_ s: String) -> Bool {
        !s.isEmpty && s.utf8.count <= 64
            && s.unicodeScalars.allSatisfy { $0.isASCII && ($0.properties.isAlphabetic || ("0"..."9").contains($0) || "._-".unicodeScalars.contains($0)) }
    }

    public static func decodeJournals(_ data: Data?) -> [FreeformSettingsJournal] {
        guard let data, let list = try? JSONDecoder().decode([FreeformSettingsJournal].self, from: data) else { return [] }
        // A journal holding only the Screen Off flag still has something to undo.
        return list.filter { isValidSerialNo($0.phoneSerialNo) && !$0.isEmpty }
    }

    public static func encodeJournals(_ list: [FreeformSettingsJournal]) -> Data? {
        try? JSONEncoder().encode(list)
    }

    /// Adds `journal`'s originals for settings that phone has no record of yet: the oldest record
    /// holds the true original. A Screen Off flag already on record is kept.
    public static func adding(_ journal: FreeformSettingsJournal, to list: [FreeformSettingsJournal]) -> [FreeformSettingsJournal] {
        guard let i = list.firstIndex(where: { $0.phoneSerialNo == journal.phoneSerialNo }) else { return list + [journal] }
        var out = list
        out[i].originals.merge(journal.originals) { old, _ in old }
        out[i].displayPoweredOff = out[i].displayPoweredOff || journal.displayPoweredOff
        out[i].adaptiveBrightnessOff = out[i].adaptiveBrightnessOff || journal.adaptiveBrightnessOff
        return out
    }

    /// Records that the phone's display was powered off, creating that phone's journal (with no
    /// originals) when it has none.
    public static func markingDisplayPoweredOff(phoneSerialNo: String, in list: [FreeformSettingsJournal]) -> [FreeformSettingsJournal] {
        adding(FreeformSettingsJournal(phoneSerialNo: phoneSerialNo, originals: [:], displayPoweredOff: true), to: list)
    }

    /// The phone's display is on again. A journal with nothing else to undo is removed.
    public static func clearingDisplayPoweredOff(phoneSerialNo: String, in list: [FreeformSettingsJournal]) -> [FreeformSettingsJournal] {
        updating(phoneSerialNo, in: list) { $0.displayPoweredOff = false }
    }

    /// Records that adaptive brightness is about to go off.
    public static func markingAdaptiveBrightnessOff(phoneSerialNo: String, in list: [FreeformSettingsJournal]) -> [FreeformSettingsJournal] {
        adding(FreeformSettingsJournal(phoneSerialNo: phoneSerialNo, originals: [:], adaptiveBrightnessOff: true), to: list)
    }

    /// Adaptive brightness is on again. A journal with nothing else to undo is removed.
    public static func clearingAdaptiveBrightnessOff(phoneSerialNo: String, in list: [FreeformSettingsJournal]) -> [FreeformSettingsJournal] {
        updating(phoneSerialNo, in: list) { $0.adaptiveBrightnessOff = false }
    }

    /// The phone's settings were put back. A journal with nothing else to undo is removed; a
    /// pending Screen Off flag keeps it.
    public static func removingOriginals(phoneSerialNo: String, in list: [FreeformSettingsJournal]) -> [FreeformSettingsJournal] {
        updating(phoneSerialNo, in: list) { $0.originals = [:] }
    }

    private static func updating(_ phoneSerialNo: String, in list: [FreeformSettingsJournal],
                                 _ change: (inout FreeformSettingsJournal) -> Void) -> [FreeformSettingsJournal] {
        var out = list
        for i in out.indices where out[i].phoneSerialNo == phoneSerialNo { change(&out[i]) }
        return out.filter { !($0.phoneSerialNo == phoneSerialNo && $0.isEmpty) }
    }
}

public enum DesktopDensity: String, Sendable, Codable, CaseIterable {
    case compact
    case standard
    case large

    /// Multiplies the pixel-per-point DPI (160 x Mac pixels per point). At 1.0 Android UI matches
    /// Mac point sizes, which renders apps oversized; 0.75 gives desktop-sized UI and tablet layouts
    /// in ordinary windows (240 dpi on Retina: a 1175 px tall window is sw783dp).
    public var factor: Double {
        switch self {
        case .compact: return 0.65
        case .standard: return 0.75
        case .large: return 0.9
        }
    }
}

public enum DesktopWindowStyle: String, Sendable, Codable, CaseIterable {
    /// Borderless, filling the screen above the taskbar strip.
    case fullScreen
    /// A normal titled window of the same size.
    case windowed
}

/// What the Mac's right mouse button does on the PC Mode display (scrcpy `--mouse-bind`: four
/// primary bindings for the secondary, middle, 4th and 5th buttons, then four for Shift+click).
public enum PcModeRightClick: String, Sendable, Codable, CaseIterable {
    /// Every button reaches Android, so right-click is BUTTON_SECONDARY and opens context menus
    /// in desktop-aware apps (Brave, Firefox). Shift+click keeps Back / Home / Recents /
    /// Notifications.
    case contextMenu
    /// Touch-first: right-click is Back, middle-click Home, 4th / 5th App Switch and
    /// Notifications. Shift+click sends the button to Android instead.
    case back

    public var mouseBind: String {
        switch self {
        case .contextMenu: return "++++:bhsn"
        case .back: return "bhsn:++++"
        }
    }

    public var title: String {
        switch self {
        case .contextMenu: return "Context Menu"
        case .back: return "Back"
        }
    }
}

/// PC Mode options the user picks, saved as JSON in UserDefaults.
public struct PcModeSettings: Equatable, Sendable, Codable {
    public enum Resolution: Equatable, Sendable {
        /// Sized from the chosen Mac screen, one Android pixel per Mac pixel.
        case matchScreen
        case fixed(width: Int, height: Int, dpi: Int)
    }

    public static let widthRange = 320...7680
    public static let dpiRange = 72...640

    public var resolution: Resolution
    public var density: DesktopDensity
    public var style: DesktopWindowStyle
    /// `NSScreenNumber` of the chosen screen; `nil` uses the main screen.
    public var screenID: UInt32?
    public var audioEnabled: Bool
    /// `--no-vd-destroy-content`: apps move to the phone screen instead of closing.
    public var moveAppsToPhoneOnClose: Bool
    /// Right-click on the PC Mode display: Android context menus (default) or Back.
    public var rightClick: PcModeRightClick

    public init(resolution: Resolution = .matchScreen, density: DesktopDensity = .standard,
                style: DesktopWindowStyle = .fullScreen, screenID: UInt32? = nil, audioEnabled: Bool = true,
                moveAppsToPhoneOnClose: Bool = false, rightClick: PcModeRightClick = .contextMenu) {
        self.resolution = resolution
        self.density = density
        self.style = style
        self.screenID = screenID
        self.audioEnabled = audioEnabled
        self.moveAppsToPhoneOnClose = moveAppsToPhoneOnClose
        self.rightClick = rightClick
    }

    private enum CodingKeys: String, CodingKey {
        case fixedWidth, fixedHeight, fixedDpi, density, style, screenID, audioEnabled, moveAppsToPhoneOnClose, rightClick
    }

    /// Unknown or invalid values fall back to the defaults instead of failing the whole decode.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let d = PcModeSettings()
        if let w = try? c.decodeIfPresent(Int.self, forKey: .fixedWidth),
           let h = try? c.decodeIfPresent(Int.self, forKey: .fixedHeight),
           let dpi = try? c.decodeIfPresent(Int.self, forKey: .fixedDpi),
           Self.widthRange.contains(w), Self.widthRange.contains(h), Self.dpiRange.contains(dpi) {
            resolution = .fixed(width: w, height: h, dpi: dpi)
        } else {
            resolution = .matchScreen
        }
        density = (try? c.decodeIfPresent(DesktopDensity.self, forKey: .density)) ?? d.density
        style = (try? c.decodeIfPresent(DesktopWindowStyle.self, forKey: .style)) ?? d.style
        screenID = (try? c.decodeIfPresent(UInt32.self, forKey: .screenID)) ?? nil
        audioEnabled = (try? c.decodeIfPresent(Bool.self, forKey: .audioEnabled)) ?? d.audioEnabled
        moveAppsToPhoneOnClose = (try? c.decodeIfPresent(Bool.self, forKey: .moveAppsToPhoneOnClose)) ?? d.moveAppsToPhoneOnClose
        rightClick = (try? c.decodeIfPresent(PcModeRightClick.self, forKey: .rightClick)) ?? d.rightClick
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        if case .fixed(let w, let h, let dpi) = resolution {
            try c.encode(w, forKey: .fixedWidth)
            try c.encode(h, forKey: .fixedHeight)
            try c.encode(dpi, forKey: .fixedDpi)
        }
        try c.encode(density, forKey: .density)
        try c.encode(style, forKey: .style)
        try c.encodeIfPresent(screenID, forKey: .screenID)
        try c.encode(audioEnabled, forKey: .audioEnabled)
        try c.encode(moveAppsToPhoneOnClose, forKey: .moveAppsToPhoneOnClose)
        try c.encode(rightClick, forKey: .rightClick)
    }
}

/// What the PC Mode card says about settings that still have to go back, and when to look again.
///
/// The journal can hold another phone's settings. Those wait for that phone and are never shown or
/// asked for while a different one is in use.
public struct RestoreNotice: Equatable, Sendable {
    /// Shown until it is done; never `.clean`.
    public private(set) var pending: SettingsRestoreOutcome?
    /// The adb serial of a phone that owes nothing: not asked again.
    private var cleanSerial: String?

    public init() {}

    /// A PC Mode session put its phone's settings back, or tried.
    public mutating func sessionEnded(_ outcome: SettingsRestoreOutcome) {
        cleanSerial = nil
        pending = outcome.isClean ? nil : outcome
    }

    /// A phone was asked what an earlier session left behind.
    public mutating func checked(_ outcome: SettingsRestoreOutcome, on serial: String) {
        switch outcome {
        case .clean:
            cleanSerial = serial
            pending = nil
        // It did not say which phone it is, so it may owe nothing. What is shown already stays.
        case .unreachable: break
        case .partial: pending = outcome
        }
    }

    public func shouldCheck(_ serial: String) -> Bool { serial != cleanSerial }
}

/// What putting the phone's PC Mode settings back achieved (R-31). Published by the PC Mode
/// controller instead of being discarded, so the user sees when the phone kept PC Mode's settings.
public enum SettingsRestoreOutcome: Equatable, Sendable {
    /// Nothing is left to undo for that phone.
    case clean
    /// The phone could not be reached or identified (usually unplugged); the journal is kept.
    case unreachable
    /// Some of it is still pending: the display may still be off, or settings were not written back.
    case partial(displayStillOff: Bool, settingsLeft: Int)

    public var isClean: Bool { self == .clean }

    /// The PC Mode card's message, or nil when nothing is pending.
    public var message: String? {
        switch self {
        case .clean:
            return nil
        case .unreachable:
            return "Your phone's window settings were not put back yet. Reconnect the phone; Conduit will retry, or use Restore Now."
        case .partial(let displayStillOff, let settingsLeft):
            var parts: [String] = []
            if displayStillOff { parts.append("the phone's screen may still be off") }
            if settingsLeft > 0 { parts.append("\(settingsLeft) setting\(settingsLeft == 1 ? " was" : "s were") not put back") }
            return "PC Mode could not fully restore your phone: " + parts.joined(separator: " and ") + ". Use Restore Now to try again."
        }
    }

    /// Outcome of one restore pass from what it observed.
    public static func make(phoneReached: Bool, displayStillOff: Bool, settingsLeft: Int) -> SettingsRestoreOutcome {
        guard phoneReached else { return .unreachable }
        if !displayStillOff && settingsLeft == 0 { return .clean }
        return .partial(displayStillOff: displayStillOff, settingsLeft: settingsLeft)
    }
}
