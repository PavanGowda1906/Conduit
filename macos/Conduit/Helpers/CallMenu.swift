import Foundation

/// What the menu bar menu offers for a phone call. The phone never says who is calling, so nothing here does.
public struct CallMenu: Equatable, Sendable {
    public enum Phase: Sendable { case idle, ringing, talking }

    /// The line above the actions; nil: no call.
    public let title: String?
    public let answer: String?
    public let end: String?

    /// `isShared`: the phone's own switch for sharing calls is on, and the app may read them.
    public init(phase: Phase, isIncoming: Bool, canControl: Bool, isShared: Bool) {
        guard isShared, phase != .idle else { (title, answer, end) = (nil, nil, nil); return }
        if phase == .ringing {
            title = isIncoming ? "Incoming call" : "Calling…"
            answer = isIncoming && canControl ? "Answer Call" : nil
            end = canControl ? (isIncoming ? "Decline Call" : "End Call") : nil
        } else {
            (title, answer, end) = ("On a call", nil, canControl ? "End Call" : nil)
        }
    }
}

extension CallMenu {
    /// "Call Alerts" in Settings: on until the user turns it off.
    public static func isWanted(in defaults: UserDefaults = .standard) -> Bool {
        defaults.object(forKey: DefaultsKey.callAlerts.rawValue) as? Bool ?? true
    }
}
