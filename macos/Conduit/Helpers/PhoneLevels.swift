import Foundation

// Pure rules of the level bars PC Mode shows for its volume and brightness shortcuts, and of the sliders
// in Quick Settings. The bar moves with the key and the phone follows (the Linux app's `pcmode/osd.rs`). No I/O.

public enum LevelKind: Sendable, CaseIterable {
    case volume
    case brightness

    public var title: String { self == .volume ? "Media volume" : "Phone brightness" }

    /// Material Symbols name.
    public func icon(off: Bool) -> String {
        switch self {
        case .volume: return off ? "volume_off" : "volume_up"
        case .brightness: return "light_mode"
        }
    }
}

public enum LevelStep: Equatable, Sendable {
    case by(up: Bool)
    /// Sound off, or back to where it was.
    case mute
}

/// A level of the phone and its range.
public struct PhoneLevel: Equatable, Sendable {
    public let value: Int
    public let min: Int
    public let max: Int

    public init(value: Int, min: Int, max: Int) {
        self.min = min
        self.max = Swift.max(min, max)
        self.value = Swift.max(min, Swift.min(value, self.max))
    }

    public init(_ volume: MediaVolume) {
        self.init(value: volume.level, min: volume.min, max: volume.max)
    }

    /// How full the bar is, 0...1.
    public var fraction: Double { max > min ? Double(value - min) / Double(max - min) : 0 }
    public var isOff: Bool { value <= min }

    public func at(_ value: Int) -> PhoneLevel { PhoneLevel(value: value, min: min, max: max) }

    /// Where a slider dragged to `fraction` stands.
    public func at(fraction: Double) -> PhoneLevel {
        at(min + Int((Swift.min(Swift.max(fraction, 0), 1) * Double(max - min)).rounded()))
    }

    /// The next level: fifteen steps from end to end, as on a phone.
    public func stepped(up: Bool) -> PhoneLevel {
        let step = Swift.max((max - min + 14) / 15, 1)
        return at(value + (up ? step : -step))
    }
}

/// The levels as the keys set them, next to what the phone last said.
public struct LevelKeys: Sendable {
    /// How long a key's level counts. Older answers of the phone don't pull the bar back while the keys
    /// are in use, and an answer older than this is asked for again.
    public static let own: TimeInterval = 2.5
    /// How long the bar stays after the last key.
    public static let stays: TimeInterval = 1.4

    public struct Press: Equatable, Sendable {
        public let kind: LevelKind
        public let step: LevelStep

        public init(kind: LevelKind, step: LevelStep) {
            self.kind = kind
            self.step = step
        }
    }

    private struct Known {
        var level: PhoneLevel
        var at: Date
    }

    private var phone: [LevelKind: Known] = [:]
    private var mine: [LevelKind: Known] = [:]
    /// The volume before the sound was turned off.
    private var loud: Int?
    /// Pressed before the phone told its level.
    public private(set) var waiting: [Press] = []

    public init() {}

    /// The level to show; `nil` when the phone has to be asked first.
    public func level(_ kind: LevelKind, now: Date) -> PhoneLevel? {
        func recent(_ k: Known) -> Bool { now.timeIntervalSince(k.at) < Self.own }
        guard let answer = phone[kind] else { return nil }
        if let own = mine[kind], recent(own) { return answer.level.at(own.level.value) }
        return recent(answer) ? answer.level : nil
    }

    /// The new level, to show and to send, or `nil`: ask the phone, `answered` goes on from there.
    public mutating func press(_ kind: LevelKind, _ step: LevelStep, now: Date) -> PhoneLevel? {
        guard let level = level(kind, now: now) else {
            waiting.append(Press(kind: kind, step: step))
            return nil
        }
        let next: PhoneLevel
        switch step {
        case .by(let up):
            next = level.stepped(up: up)
        case .mute where !level.isOff:
            loud = level.value
            next = level.at(level.min)
        case .mute:
            next = level.at(loud ?? level.max / 3)
            loud = nil
        }
        mine[kind] = Known(level: next, at: now)
        return next
    }

    /// A slider was moved there. It counts like a key's level, and the keys go on from it.
    public mutating func slid(_ kind: LevelKind, _ level: PhoneLevel, now: Date) {
        if phone[kind] == nil { phone[kind] = Known(level: level, at: now) }
        mine[kind] = Known(level: level, at: now)
        waiting.removeAll { $0.kind == kind }
        if kind == .volume, !level.isOff { loud = nil }
    }

    /// The phone told its level. The keys pressed before that count now: the level to show and to send.
    public mutating func answered(_ kind: LevelKind, _ level: PhoneLevel, now: Date) -> PhoneLevel? {
        phone[kind] = Known(level: level, at: now)
        let steps = waiting.filter { $0.kind == kind }
        waiting.removeAll { $0.kind == kind }
        return steps.reduce(nil) { _, p in press(p.kind, p.step, now: now) }
    }

    /// The phone's answer to the last level sent. It may have kept its own (a volume limit, for one), so
    /// the keys' level no longer counts. The level to show and to send when keys were pressed meanwhile.
    public mutating func settled(_ kind: LevelKind, _ level: PhoneLevel, now: Date) -> PhoneLevel? {
        mine[kind] = nil
        return answered(kind, level, now: now)
    }

    /// The phone did not answer or refused the level: nothing is known about it any more.
    public mutating func failed(_ kind: LevelKind) {
        phone[kind] = nil
        mine[kind] = nil
        waiting.removeAll { $0.kind == kind }
    }
}

/// The phone's screen brightness as `settings system screen_brightness` stores it.
public enum PhoneBrightness {
    /// 0 can blank some panels.
    public static let lowest = 1

    /// The tops phones use; 255 is the one of stock Android.
    static let tops = [255, 1023, 2047, 4095, 8191, 16_383, PhoneShellCommand.maxBrightness]

    /// The level, then the phone's own top. A phone that does not tell it has the next usual one.
    public static func parse(_ output: String) -> PhoneLevel? {
        let lines = output.split(whereSeparator: \.isNewline).map { Int($0.trimmingCharacters(in: .whitespaces)) }
        guard let first = lines.first, let v = first, (0...PhoneShellCommand.maxBrightness).contains(v) else { return nil }
        let told = lines.dropFirst().first.flatMap { $0 }.flatMap { (max(v, 2)...PhoneShellCommand.maxBrightness).contains($0) ? $0 : nil }
        return PhoneLevel(value: v, min: lowest, max: told ?? tops.first { $0 >= v } ?? v)
    }
}

extension PhoneShellCommand {
    static let maxBrightness = 65_535

    /// The level, then the top of the phone's range where it tells it.
    public static let brightnessGet: [String] = [
        "settings get system screen_brightness;",
        "M=$(cmd overlay lookup android android:integer/config_screenBrightnessSettingMaximum 2>/dev/null);",
        "case $M in ''|*[!0-9]*) ;; *) echo $M;; esac",
    ]

    /// Brightness set by hand: adaptive brightness goes off first, or it would take the level back. The
    /// answer says when it was on (`adaptiveWasOn`). OriginOS 7 ignores `settings put`, see `insertGlobal`.
    public static func setBrightness(_ level: Int) throws -> [String] {
        guard (PhoneBrightness.lowest...maxBrightness).contains(level) else { throw Failure.invalidArgument("brightness") }
        return [
            "set -- \(level);",
            "[ \"$(settings get system screen_brightness_mode)\" = 1 ] && echo adaptive;",
            "settings put system screen_brightness_mode 0; settings put system screen_brightness $1;",
            "if [ \"$(settings get system screen_brightness)\" != $1 ]; then",
            "content insert --uri content://settings/system --bind name:s:screen_brightness_mode --bind value:s:0;",
            "content insert --uri content://settings/system --bind name:s:screen_brightness --bind value:s:$1;",
            "[ \"$(settings get system screen_brightness)\" = $1 ] || echo 'Error: the phone kept its own brightness'; fi",
        ]
    }

    public static func adaptiveWasOn(_ output: String) -> Bool {
        output.split(whereSeparator: \.isNewline).contains { $0.trimmingCharacters(in: .whitespaces) == "adaptive" }
    }

    /// Adaptive brightness on again.
    public static let adaptiveBrightnessOn: [String] = [
        "settings put system screen_brightness_mode 1;",
        "[ \"$(settings get system screen_brightness_mode)\" = 1 ] ||",
        "content insert --uri content://settings/system --bind name:s:screen_brightness_mode --bind value:s:1;",
        "[ \"$(settings get system screen_brightness_mode)\" = 1 ] || echo 'Error: adaptive brightness stayed off'",
    ]

    /// 1 while adaptive brightness is on.
    public static let adaptiveBrightnessGet = ["settings", "get", "system", "screen_brightness_mode"]

    /// For Android versions whose `cmd audio` has no `set-volume`.
    public static func setMediaVolumeLegacy(_ level: Int) throws -> [String] {
        guard (0...1_000).contains(level) else { throw Failure.invalidArgument("volume") }
        return ["cmd", "media_session", "volume", "--stream", "3", "--set", String(level)]
    }
}
