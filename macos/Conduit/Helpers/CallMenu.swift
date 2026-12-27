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

/// The panel that comes up while a call rings, also with the window closed (the Linux app's `plan_call`).
public struct CallPopup: Equatable, Sendable {
    public let title = "Incoming call"
    public let detail: String
    /// Answer and Decline work from here.
    public let canControl: Bool

    /// Nil: nothing to show. `phone` is the phone's name, never the caller's.
    public init?(phase: CallMenu.Phase, isIncoming: Bool, canControl: Bool, isShared: Bool, phone: String?) {
        guard isShared, phase == .ringing, isIncoming else { return nil }
        let name = phone.flatMap { $0.isEmpty ? nil : $0 } ?? "your phone"
        detail = canControl ? "Ringing on \(name)" : "Ringing on \(name). Answer it on the phone."
        self.canControl = canControl
    }

    /// The phone's own app for calls: its alert says the same as the panel.
    public static func isCallApp(_ package: String) -> Bool {
        let name = package.lowercased()
        return ["dialer", "incallui", "telecom"].contains(where: name.contains) || name == "com.android.phone"
    }
}

/// Shows a ringing call once, whatever else changes on the phone meanwhile.
public struct CallPopupKeeper: Sendable {
    public enum Step: Equatable, Sendable {
        case none
        case show(CallPopup)
        case hide
    }

    private var shown: CallPopup?
    private var isClosed = false

    public init() {}

    /// `isLive`: the phone is connected. A call the user closed stays closed when the connection blinks.
    public mutating func update(_ popup: CallPopup?, isLive: Bool) -> Step {
        guard isLive, let popup else {
            if isLive { isClosed = false }
            defer { shown = nil }
            return shown == nil ? .none : .hide
        }
        guard !isClosed, popup != shown else { return .none }
        shown = popup
        return .show(popup)
    }

    /// The user closed the panel: it does not come back for this call.
    public mutating func close() {
        shown = nil
        isClosed = true
    }
}
