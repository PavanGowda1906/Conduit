import Foundation

/// The phone's own panel while a mirror runs: what was asked for, what the phone confirmed, and
/// what to do next. Pure; `MirrorPanelController` carries out the effects.
///
/// Measured on the V2437 (Android 16): after scrcpy turns the panel off, its "on" and its exit
/// cleanup report success but the glass stays black, and nothing readable over adb tells the two
/// apart. Only `PhoneShellCommand.lightScreen` lights it. So "off" counts once scrcpy's server
/// reports it, and "on" only once the relight has run.
public struct PanelPower: Equatable, Sendable {
    public enum Phase: Equatable, Sendable { case on, turningOff, off, turningOn }

    public enum Event: Equatable, Sendable {
        /// The shortcut, the Mirror tab's switch or a menu item.
        case request(off: Bool)
        /// scrcpy's server said it switched the panel, whoever asked: Conduit, the launch option or
        /// scrcpy's own keys.
        case reported(on: Bool)
        /// The phone's glass was double-tapped, which only lit glass reports. The phone may have lit
        /// it by itself (its power button), which scrcpy does not say.
        case doubleTapped
        case confirmationTimedOut(token: Int)
        case relit(Bool)
        case sessionStarted
        case sessionEnded
    }

    public enum Effect: Equatable, Sendable {
        /// Record that the panel is dark, so a crash or a lost link still gets it lit later.
        case rememberDark
        case signal(on: Bool)
        case awaitConfirmation(token: Int)
        /// Light the panel (or wake the phone), forget the record, then answer with `.relit`.
        case relight
        case announce(Outcome)
    }

    public enum Outcome: Equatable, Sendable { case turnedOff, turnedOn, offFailed, onFailed }

    public private(set) var phase: Phase = .on
    /// Asked for while a change was still running; acted on when it settles.
    private var queuedOff: Bool?
    private var token = 0
    private var retried = false
    /// The user asked for this "on", so its result is shown.
    private var announcesOn = false
    private var ended = false

    public init() {}

    /// Where the panel is heading, which is what a toggle flips and the UI shows.
    public var isOff: Bool { queuedOff ?? (phase == .off || phase == .turningOff) }

    public mutating func handle(_ event: Event) -> [Effect] {
        switch event {
        case .request(let off): return request(off: off)
        case .doubleTapped:
            if phase == .off { phase = .on }
            return request(off: true)
        case .reported(let on): return reported(on: on)
        case .confirmationTimedOut(let expired): return timedOut(expired)
        case .relit(let ok): return relit(ok)
        case .sessionStarted:
            ended = false
            return []
        case .sessionEnded:
            ended = true
            queuedOff = nil
            announcesOn = false
            // Even when it should be lit: the phone may be asleep, or darkened without a report.
            guard phase != .turningOn else { return [] }
            phase = .turningOn
            return [.relight]
        }
    }

    private mutating func request(off: Bool) -> [Effect] {
        switch phase {
        case .on: return off ? turnOff() : []
        case .off: return off ? [] : turnOn()
        case .turningOff: queuedOff = off ? nil : false
        case .turningOn: queuedOff = off ? true : nil
        }
        return []
    }

    private mutating func reported(on: Bool) -> [Effect] {
        switch (phase, on) {
        case (.on, false):
            phase = .off
            return [.rememberDark]
        case (.turningOff, false):
            phase = .off
            if queuedOff == false {
                queuedOff = nil
                return turnOn()
            }
            return [.announce(.turnedOff)]
        case (.turningOn, false):
            if !ended { queuedOff = true }
            return []
        case (.off, true):
            phase = .turningOn
            announcesOn = false
            return [.relight]
        default:
            return []
        }
    }

    private mutating func timedOut(_ expired: Int) -> [Effect] {
        guard phase == .turningOff, expired == token else { return [] }
        if !retried {
            retried = true
            token += 1
            return [.signal(on: false), .awaitConfirmation(token: token)]
        }
        // It may or may not be dark: light it, so the state shown is true either way.
        queuedOff = nil
        announcesOn = false
        phase = .turningOn
        return [.announce(.offFailed), .signal(on: true), .relight]
    }

    private mutating func relit(_ ok: Bool) -> [Effect] {
        guard phase == .turningOn else { return [] }
        let announce = announcesOn
        announcesOn = false
        let wantsOff = queuedOff == true
        queuedOff = nil
        guard ok || ended else {
            phase = .off
            return wantsOff ? [] : [.announce(.onFailed)]
        }
        // After the session ended a failed relight is finished on reconnect.
        phase = .on
        if wantsOff { return turnOff() }
        return ok && announce ? [.announce(.turnedOn)] : []
    }

    private mutating func turnOff() -> [Effect] {
        phase = .turningOff
        retried = false
        token += 1
        return [.rememberDark, .signal(on: false), .awaitConfirmation(token: token)]
    }

    private mutating func turnOn() -> [Effect] {
        phase = .turningOn
        announcesOn = true
        // scrcpy must know too, or it darkens the panel again after its next POWER key.
        return [.signal(on: true), .relight]
    }
}

public enum PanelPowerLog {
    /// scrcpy server's `Device display turned on|off` line; nil for every other line.
    public static func parse(line: String) -> Bool? {
        switch line {
        case "[server] INFO: Device display turned on": return true
        case "[server] INFO: Device display turned off": return false
        default: return nil
        }
    }
}

/// Phones whose panel a mirror left dark and nobody has lit since, by their own serial numbers: over Wi-Fi every
/// phone has the same kind of adb serial.
public struct DarkPanels: Equatable, Sendable {
    /// A phone that has not told its number (yet), or one noted before numbers were: whichever phone comes next.
    static let unknown = "?"
    public private(set) var phones: [String]

    /// `stored`: what `UserDefaults` has. Versions before this one stored a yes or no.
    public init(stored: Any?) {
        phones = stored as? [String] ?? (stored as? Bool == true ? [Self.unknown] : [])
    }

    public var isEmpty: Bool { phones.isEmpty }

    public func concerns(_ serialNo: String?) -> Bool {
        phones.contains(serialNo ?? Self.unknown) || phones.contains(Self.unknown)
    }

    public mutating func add(_ serialNo: String?) {
        // Known by now: its number replaces the note without one.
        if serialNo != nil { phones.removeAll { $0 == Self.unknown } }
        let phone = serialNo ?? Self.unknown
        if !phones.contains(phone) { phones.append(phone) }
    }

    public mutating func remove(_ serialNo: String?) {
        phones.removeAll { $0 == serialNo ?? Self.unknown || $0 == Self.unknown }
    }
}
