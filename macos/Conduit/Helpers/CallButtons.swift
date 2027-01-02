import Foundation

/// What can be done with a running call from here, as the phone says it: only what this phone really offers.
public struct CallButtons: Equatable, Sendable {
    /// Where the call is heard.
    public enum Place: Sendable, CaseIterable {
        case earpiece, bluetooth, headset, speaker

        public var title: String {
            switch self {
            case .earpiece: return "Phone"
            case .bluetooth: return "Bluetooth"
            case .headset: return "Headset"
            case .speaker: return "Speaker"
            }
        }

        public var icon: String {
            switch self {
            case .earpiece: return "smartphone"
            case .bluetooth: return "bluetooth"
            case .headset: return "headphones"
            case .speaker: return "volume_up"
            }
        }
    }

    public var canMute, canHold, canKeypad, isMuted, isOnHold: Bool
    public var place: Place?
    /// Empty when the sound can't be moved from here.
    public var places: [Place]
    /// The phone has more once this computer has allowed it (`CallHandover`).
    public var hasMore: Bool

    public init(canMute: Bool = false, canHold: Bool = false, canKeypad: Bool = false, isMuted: Bool = false, isOnHold: Bool = false,
                place: Place? = nil, places: [Place] = [], hasMore: Bool = false) {
        (self.canMute, self.canHold, self.canKeypad) = (canMute, canHold, canKeypad)
        (self.isMuted, self.isOnHold, self.hasMore) = (isMuted, isOnHold, hasMore)
        (self.place, self.places) = (place, places.count > 1 ? places : [])
    }

    /// Two places need one button only, which goes to the other one; more need a list.
    public var speakerSwitchesTo: Place? {
        guard places.count == 2, places.contains(.speaker) else { return nil }
        return place == .speaker ? places.first { $0 != .speaker } : .speaker
    }

    public static let keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"]
}

/// How long a call has been going on.
public enum CallClock {
    /// The phone's own time for it, unless its clock is far from this one's (`call_started_ms` on Linux).
    public static func start(phoneMs: Int64, seen: Date, now: Date) -> Date {
        let phone = Date(timeIntervalSince1970: Double(phoneMs) / 1000)
        return phoneMs > 0 && abs(now.timeIntervalSince(phone)) < 24 * 60 * 60 ? min(phone, now) : seen
    }

    public static func text(since start: Date, now: Date) -> String {
        let s = max(0, Int(now.timeIntervalSince(start)))
        let (h, m) = (s / 3600, s / 60 % 60)
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, s % 60) : String(format: "%d:%02d", m, s % 60)
    }

    /// `1:42 · Pixel 8`, or what is more to the point: `1:42 · On hold · Muted`, `1:42 · On this Mac`. `ends`: this Mac
    /// can end the call; if not, `phone` says where to, and always stands there.
    public static func line(since start: Date, now: Date, buttons: CallButtons?, phone: String, isOnMac: Bool = false, ends: Bool = true) -> String {
        let place = buttons?.isOnHold == true ? "On hold" : isOnMac ? "On this Mac" : nil
        return [text(since: start, now: now), place, buttons?.isMuted == true ? "Muted" : nil, place == nil || !ends ? phone : nil]
            .compactMap { $0 }.joined(separator: " · ")
    }
}

/// Android 12 and newer hand a running call only to an app that a computer has allowed. Hold, the keypad and the
/// speaker need it. With it Android also hands over the number, which Conduit doesn't read; so it is no
/// `PhoneSetup.Grant`: nothing allows it along with something else, only its own click does.
/// (`shell/call_handover.rs` says the same on Linux.)
public enum CallHandover {
    static let op = "MANAGE_ONGOING_CALLS"

    public static func readArguments(serial: String, allowBridge: Bool = false) -> [String]? {
        guard PhoneSetup.usable(serial, allowBridge: allowBridge) else { return nil }
        return ["-s", serial, "shell", "appops", "get", PhoneSetup.package, op]
    }

    public static func setArguments(_ on: Bool, serial: String, allowBridge: Bool = false) -> [String]? {
        guard PhoneSetup.usable(serial, allowBridge: allowBridge) else { return nil }
        return ["-s", serial, "shell", "appops", "set", PhoneSetup.package, op, on ? "allow" : "default"]
    }

    /// nil: it did not say, or this Android has no such thing.
    public static func isOn(succeeded: Bool, output: String, error: String) -> Bool? {
        guard succeeded, !output.isEmpty, !(output + error).contains("Unknown operation") else { return nil }
        return output.contains("\(op): allow")
    }

    public static let title = "More call buttons"
    public static let whenOff = "Hold, keypad and speaker on this Mac, from your next call on. For that Android hands Conduit your calls, "
        + "with their numbers. Conduit works the call and doesn't read the number"
    /// Before the click that allows it, on the call itself.
    public static let question = whenOff + ". You can take it back in Settings › Set up your phone."
    public static let whenOn = "Hold, keypad and speaker are there while you are in a call"
    public static let done = "Allowed. Hold, keypad and speaker come with your next call."

    public static func words(_ trouble: StaysAllowed.Trouble, _ kind: PhoneKind?) -> String {
        guard trouble == .refused else { return StaysAllowed.noAnswer }
        return "The phone did not let this Mac change it." + (kind?.switchInTheWay.map { " A switch on the phone may be in the way: \($0)" } ?? "")
    }
}
