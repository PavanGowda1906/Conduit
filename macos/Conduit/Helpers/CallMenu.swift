import Foundation

/// What the menu bar menu offers for a phone call.
public struct CallMenu: Equatable, Sendable {
    public enum Phase: Sendable { case idle, ringing, talking }

    /// The line above the actions; nil: no call.
    public let title: String?
    public let answer: String?
    public let mute: String?
    public let end: String?

    /// `isShared`: the phone's own switch for sharing calls is on, and the app may read them. `caller`: from the
    /// phone's own alert; nil when it doesn't say or may not be shown.
    public init(phase: Phase, isIncoming: Bool, canControl: Bool, isShared: Bool, caller: String? = nil,
                buttons: CallButtons? = nil) {
        guard isShared, phase != .idle else { (title, answer, mute, end) = (nil, nil, nil, nil); return }
        let who = caller.map { " · \($0)" }
        if phase == .ringing {
            title = isIncoming ? "Incoming call" + (who ?? "") : "Calling" + (who ?? "…")
            answer = isIncoming && canControl ? "Answer Call" : nil
            mute = nil
            end = canControl ? (isIncoming ? "Decline Call" : "End Call") : nil
        } else {
            title = "On a call" + (who ?? "")
            answer = nil
            mute = buttons?.canMute == true ? (buttons?.isMuted == true ? "Unmute Microphone" : "Mute Microphone") : nil
            end = canControl ? "End Call" : nil
        }
    }
}

extension CallMenu {
    /// "Call Alerts" in Settings: on until the user turns it off.
    public static func isWanted(in defaults: UserDefaults = .standard) -> Bool {
        defaults.object(forKey: DefaultsKey.callAlerts.rawValue) as? Bool ?? true
    }
}

/// The panel of a call that rang here, also with the window closed (the Linux app's `plan_call`).
public struct CallPopup: Equatable, Sendable {
    /// Who is calling, or just that somebody is.
    public let title: String
    /// While talking it stands behind the clock.
    public let detail: String
    /// Answer, Decline and End work from here.
    public let canControl: Bool
    public let isTalking: Bool
    /// Nil: the phone doesn't say.
    public let caller: String?

    /// Nil: nothing to show. `phone` is the phone's name, `caller` who is calling, if the phone's alert says so.
    /// `isOurs`: started on this Mac, or this Mac records it or has its sound. Then it shows although nobody called.
    public init?(phase: CallMenu.Phase, isIncoming: Bool, canControl: Bool, isShared: Bool, phone: String?, caller: String? = nil,
                 isOurs: Bool = false) {
        guard isShared, phase != .idle, isIncoming || isOurs else { return nil }
        let name = phone.flatMap { $0.isEmpty ? nil : $0 } ?? "your phone"
        isTalking = phase == .talking
        self.caller = caller
        self.canControl = canControl
        if isTalking {
            title = caller ?? "On a call"
            detail = canControl ? name : "\(name). End it on the phone."
            return
        }
        guard isIncoming else {
            title = caller ?? "Calling…"
            detail = name + (canControl ? "" : ". End it on the phone.")
            return
        }
        title = caller ?? "Incoming call"
        detail = (caller == nil ? "Ringing on \(name)" : "Incoming call on \(name)") + (canControl ? "" : ". Answer it on the phone.")
    }
}

extension CallPopup {
    /// "Ana Torres" → "AT". Nil for a number, and for words that are no name.
    public static func initials(of caller: String?) -> String? {
        let words = (caller ?? "").split(whereSeparator: { $0.isWhitespace || $0 == "-" }).filter { $0.first?.isLetter == true }
        guard let first = words.first?.first else { return nil }
        let last = words.count > 1 ? words.last?.first : nil
        return (String(first) + (last.map(String.init) ?? "")).uppercased()
    }
}

/// Shows a call once, whatever else changes on the phone meanwhile.
public struct CallPopupKeeper: Sendable {
    public enum Step: Equatable, Sendable {
        case none
        case show(CallPopup)
        /// It is on screen: the phone said meanwhile who is calling, or the call was answered.
        case change(CallPopup)
        case hide
    }

    private var shown: CallPopup?
    private var isClosed = false

    public init() {}

    /// `isLive`: the phone is connected. A call the user closed stays closed when the connection blinks. `isHeardHere`:
    /// then it shows whatever happens.
    public mutating func update(_ popup: CallPopup?, isLive: Bool, isHeardHere: Bool = false) -> Step {
        if isHeardHere {
            isClosed = false
            if popup == nil { return .none }
        }
        guard isLive || isHeardHere, let popup else {
            if isLive { isClosed = false }
            defer { shown = nil }
            return shown == nil ? .none : .hide
        }
        guard !isClosed, popup != shown else { return .none }
        defer { shown = popup }
        return shown == nil ? .show(popup) : .change(popup)
    }

    /// The user closed the panel: it does not come back for this call.
    public mutating func close() {
        shown = nil
        isClosed = true
    }
}
