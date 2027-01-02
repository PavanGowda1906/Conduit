import Foundation

/// What a phone that was just paired can do by now, by feature: what this Mac has set up, what needs a yes here,
/// and what only its owner can do, with the place to tap. (`shell/phone_ready.rs` says the same on Linux.)
public struct PhoneReady: Equatable, Sendable {
    /// In the order the card lists them: what is left to do comes first.
    public enum Mark: Int, CaseIterable, Equatable, Sendable {
        case onPhone
        /// A click in the card is enough.
        case yourYes
        case ready
        /// Off until somebody wants it.
        case optional
    }

    public struct Line: Equatable, Sendable, Identifiable {
        public let title: String
        public let detail: String
        public let mark: Mark
        /// An offer with a click of its own; `PhoneReady.button` leaves it alone.
        public var button: String?
        /// In the line that sums up what works.
        var short = ""
        public var id: String { title }
    }

    public let title: String
    public let detail: String
    /// In this order, before anything else can happen.
    public let toDo: [String]
    public let lines: [Line]
    /// Those of them that need an answer: the card shows only these until somebody asks for all.
    public let open: [Line]
    /// "Works already: alerts, files, calls".
    public let works: String?
    /// Sets up whatever is missing, those that need a yes included.
    public let button: String?
    /// Nothing is left.
    public let isDone: Bool

    typealias Grant = PhoneSetup.Grant

    private struct Feature {
        let title: String
        let short: String
        /// What it is good for, once it works.
        let gives: String
        let needs: [Grant]
        /// The question, when some of that needs a yes.
        var asks = ""
    }

    private static let features = [
        Feature(title: "Phone alerts", short: "alerts", gives: "Notifications and verification codes show up on this Mac.",
                needs: [.notificationAccess]),
        Feature(title: "Files and photos", short: "files", gives: "Browse the phone's storage and send files both ways.",
                needs: [.allFilesAccess, .storage]),
        Feature(title: "Stays connected", short: "reconnecting", gives: "The phone comes back by itself, over the cable or the same Wi-Fi.",
                needs: [.batteryUnrestricted, .autostart, .postNotifications]),
        Feature(title: "Screen and control", short: "screen", gives: "See the phone's screen here, click and type on it.",
                needs: [.screenCaptureNoPrompt, .conduitInput, .screenWake],
                asks: "May this Mac show the phone's screen without asking there each time, and click and type on it?"),
        Feature(title: "Phone camera", short: "camera", gives: "Use the phone's camera on this Mac: Phone camera on Home.",
                needs: [.camera], asks: "May this Mac use the phone's camera when you open Phone camera here?"),
        Feature(title: "Without the cable", short: "Wi-Fi", gives: "The phone's screen and its apps open over Wi-Fi too.",
                needs: [.wirelessDebuggingKeeper]),
        Feature(title: "Phone nearby", short: "Bluetooth", gives: "Finds the phone over Bluetooth when the network hides it.",
                needs: [.nearbyDevices]),
    ]

    private static let later = "Later is fine too: Settings › Set up your phone."

    /// - Parameters:
    ///   - granted: what it said last; empty until adb has reached it.
    ///   - isAway: adb cannot reach it now.
    ///   - kind: what it says about itself; nil until it was asked.
    ///   - asked: the user has said yes to the grants that need one.
    ///   - calls: its own switch for calls; nil while the phone app has not said.
    ///   - staysAllowed: `StaysAllowed.isOn`; nil leaves the offer out.
    ///   - staysTrouble: the user asked for that, and it did not work.
    public init(phone: String, granted: [PhoneSetup.Grant: Bool], isAway: Bool = false, isBusy: Bool = false,
                kind: PhoneKind? = nil, asked: Bool = false, calls: Bool? = nil,
                staysAllowed: Bool? = nil, staysTrouble: StaysAllowed.Trouble? = nil) {
        let phone = phone.isEmpty ? "Your phone" : phone
        guard !granted.isEmpty else {
            lines = isBusy ? [] : [Line(title: "No cable?", detail: "On the phone, open Conduit › Setup and allow what is listed there.",
                                        mark: .optional)]
            open = lines
            works = nil
            button = nil
            isDone = false
            if isBusy {
                title = "Setting up \(phone)…"
                detail = "This Mac allows what Conduit needs on the phone. Leave the cable in for a moment."
                toDo = []
            } else {
                title = "\(phone) is paired"
                detail = "Plug it in once with a USB cable and this Mac sets up the rest for you. The phone needs USB debugging for that:"
                toDo = PhoneMaker.usbDebugging(on: nil)
            }
            return
        }
        var lines = Self.features.compactMap { Self.line($0, granted, asked: asked) }
        if let calls { lines.append(Self.calls(calls)) }
        if let maker = kind?.maker, let path = maker.keepsOpen {
            lines.append(Line(title: "If the phone closes Conduit", detail: "Phones by \(maker.name) may do that to save power. There: \(path)",
                              mark: .optional))
        }
        let refused = lines.count { $0.mark == .onPhone }, yes = lines.count { $0.mark == .yourYes }
        // Above all that is fine, or nobody would see it; and it stays there, to show what came of the click.
        let offer = staysAllowed.map { on in
            Line(title: StaysAllowed.title,
                 detail: on ? StaysAllowed.whenOn + StaysAllowed.undo : staysTrouble.map { StaysAllowed.words($0, kind) } ?? StaysAllowed.whenOff,
                 mark: on ? .ready : .optional, button: on || isAway ? nil : staysTrouble != nil ? "Try again" : StaysAllowed.button)
        }
        self.lines = Mark.allCases.flatMap { mark in
            lines.filter { $0.mark == mark } + (mark == .yourYes ? [offer].compactMap { $0 } : [])
        }
        toDo = []
        let isDone = refused + yes == 0
        self.isDone = isDone
        let working = self.lines.filter { $0.mark == .ready && !$0.short.isEmpty }.map(\.short)
        works = working.isEmpty ? nil : "Works already: \(working.joined(separator: ", "))"
        // An offer stays in sight until it is taken, or the card is closed.
        open = self.lines.filter { $0.mark == .onPhone || $0.mark == .yourYes || $0.button != nil || $0.title == StaysAllowed.title && staysTrouble != nil }
        switch refused {
        case 0 where isDone: title = "Everything is set up"
        case 0: title = "\(phone) is ready"
        case 1: title = "\(phone) is paired. One thing is left"
        default: title = "\(phone) is paired. \(refused) things are left"
        }
        if isDone {
            detail = "You can unplug it: Conduit goes on over Wi-Fi while both are on the same network."
        } else if isAway {
            detail = "Plug the phone in again to go on. \(Self.later)"
        } else if refused > 0 {
            detail = "The phone did not let this Mac do everything: see below. \(Self.later)"
                + (kind?.switchInTheWay.map { " A switch on the phone may be in the way: \($0)" } ?? "")
        } else {
            detail = "\(yes == 1 ? "One more yes from" : "Two questions for") you, then everything here works. \(Self.later)"
        }
        button = isDone || isAway ? nil : yes == 0 ? "Try again" : yes == 1 ? "Allow" : "Allow both"
    }

    private static func line(_ feature: Feature, _ granted: [Grant: Bool], asked: Bool) -> Line? {
        // One this phone's Android does not have is no part of it.
        let known = feature.needs.filter { granted[$0] != nil }
        guard !known.isEmpty else { return nil }
        let missing = known.filter { granted[$0] != true }
        let refused = missing.filter { asked || !$0.needsExplicitConsent }
        if !refused.isEmpty { return Line(title: feature.title, detail: byHand(refused), mark: .onPhone) }
        guard missing.isEmpty else {
            return Line(title: feature.title, detail: feature.asks, mark: .yourYes)
        }
        return Line(title: feature.title, detail: feature.gives, mark: .ready, short: feature.short)
    }

    private static func calls(_ on: Bool) -> Line {
        Line(title: "Calls", detail: on ? "See that the phone rings, and answer or decline from here."
            : "If you want them here: on the phone, open Conduit › Settings and switch on Calls.", mark: on ? .ready : .optional, short: "calls")
    }

    /// What to do about grants the phone refused.
    private static func byHand(_ missing: [Grant]) -> String {
        let there = missing.compactMap(onAccessPage)
        return ((there.isEmpty ? [] : ["On the phone, open Conduit › Setup and allow \(there.joined(separator: " and "))."])
            + missing.compactMap(elsewhere)).joined(separator: " ")
    }

    /// The feature that needs it, for the list in Settings.
    public static func feature(of grant: PhoneSetup.Grant) -> String {
        features.first { $0.needs.contains(grant) }?.title ?? ""
    }

    /// What the phone app calls it on its Setup page. nil: it is not there.
    static func onAccessPage(_ grant: PhoneSetup.Grant) -> String? {
        switch grant {
        case .notificationAccess: return "Notification access"
        case .allFilesAccess, .storage: return "All files access"
        case .postNotifications: return "Show notifications"
        case .batteryUnrestricted: return "Unrestricted battery"
        case .nearbyDevices: return "Nearby devices"
        case .conduitInput: return "Control from the computer"
        case .camera: return "Camera"
        case .autostart, .screenWake, .wirelessDebuggingKeeper, .screenCaptureNoPrompt: return nil
        }
    }

    /// Where the others are.
    static func elsewhere(_ grant: PhoneSetup.Grant) -> String? {
        switch grant {
        case .autostart: return "On the phone, open Settings › Apps › Manage apps › Conduit and switch on Autostart."
        case .screenWake: return "On the phone, open Settings › Apps › Special app access › Turn screen on and allow Conduit."
        case .wirelessDebuggingKeeper: return "Only this Mac can allow it: plug the phone in and press Try again."
        case .screenCaptureNoPrompt: return "Until then the phone asks each time you open its screen here."
        default: return nil
        }
    }
}
