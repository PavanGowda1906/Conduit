import Foundation

/// What Home shows instead of its cards until a phone is paired: three steps, and only the one that is next
/// asks for something. Built from what the cable, the installer and the pairing say; nothing here acts.
public struct FirstSteps: Equatable, Sendable {
    public enum Cable: Equatable, Sendable {
        case noAdb
        /// Nothing adb can talk to. macOS may still know who made what is plugged in.
        case nothing(PhoneMaker?)
        case asksForPermission, checking
        case needsApp(model: String)
        case several, ready
    }

    public enum Work: Equatable, Sendable {
        case none, installing, pairing
        /// The app is on the phone; Conduit has not seen it there yet.
        case installed
        /// Why the app did not get onto the phone.
        case installFailed(String)
        /// Xiaomi's "Install via USB" is off. Conduit goes on by itself once it is on. `opened`: the phone shows
        /// its Developer options.
        case needsSwitch(opened: Bool)
        /// Why it is not paired, and that Conduit does not go on by itself.
        case pairingWaits(String)
        /// Restarted and not opened since: Android runs none of its apps, Conduit included, before the PIN.
        case waitsForPin
    }

    public enum Step: Int, CaseIterable, Sendable { case plugIn, app, pair }
    public enum Progress: Equatable, Sendable { case done, now, later }
    public enum Action: Equatable, Sendable { case checkAgain, install, pair, download, showScreen }

    public struct Row: Equatable, Identifiable, Sendable {
        public let step: Step
        public let title: String
        public let detail: String
        /// What to do on the phone, in order.
        public var toDo: [String] = []
        public let progress: Progress
        public var action: Action?
        public var button: String?
        /// Also offers the way without a cable.
        public var hasOtherWay = false
        public var isBusy = false
        public var isProblem = false
        public var id: Int { step.rawValue }
    }

    public let rows: [Row]

    /// `hasApp`: this copy of Conduit brings the phone app.
    public init(cable: Cable, work: Work, hasApp: Bool) {
        let step: Step
        switch cable {
        case .noAdb, .nothing, .asksForPermission, .several: step = .plugIn
        case .checking: step = work == .installed ? .pair : .plugIn
        case .needsApp: step = .app
        case .ready: step = .pair
        }
        rows = Step.allCases.map { row in
            let progress: Progress = row.rawValue < step.rawValue ? .done : row == step ? .now : .later
            guard progress == .now else { return Self.quiet(row, progress) }
            switch row {
            case .plugIn: return Self.plugIn(cable)
            case .app: return Self.app(cable, work, hasApp)
            case .pair: return Self.pair(work)
            }
        }
    }

    private static func quiet(_ step: Step, _ progress: Progress) -> Row {
        let done = progress == .done
        switch step {
        case .plugIn:
            return Row(step: step, title: done ? "Phone plugged in" : "Plug in your phone", detail: "", progress: progress)
        case .app:
            return Row(step: step, title: done ? "Conduit is on the phone" : "Put Conduit on the phone",
                       detail: done ? "" : "One click: this Mac copies the app over the cable.", progress: progress)
        case .pair:
            return Row(step: step, title: "Pair", detail: "By itself, over the cable. After that the cable is optional.",
                       progress: progress)
        }
    }

    private static func plugIn(_ cable: Cable) -> Row {
        switch cable {
        case .noAdb:
            return Row(step: .plugIn, title: "adb is missing",
                       detail: "This copy of Conduit came without Android's adb. Install it in Terminal with "
                           + "“brew install android-platform-tools”, then check again.",
                       progress: .now, action: .checkAgain, button: "Check again", isProblem: true)
        case .asksForPermission:
            return Row(step: .plugIn, title: "Look at the phone",
                       detail: "It asks “Allow USB debugging?”. Tick “Always allow from this computer” and tap Allow. "
                           + "No question there? Unplug the phone and plug it in again.",
                       progress: .now)
        case .several:
            return Row(step: .plugIn, title: "More than one phone is plugged in",
                       detail: "Leave only the one you want to use with this Mac.", progress: .now, isProblem: true)
        case .checking:
            return Row(step: .plugIn, title: "Phone found", detail: "Looking whether Conduit is on it…", progress: .now, isBusy: true)
        case .nothing(let maker?):
            return Row(step: .plugIn, title: "Switch on USB debugging",
                       detail: "Something made by \(maker.name) is plugged in. If that is your phone, this is all it still needs:",
                       toDo: PhoneMaker.usbDebugging(on: maker), progress: .now)
        case .nothing(nil), .needsApp, .ready:
            return Row(step: .plugIn, title: "Plug in your phone",
                       detail: "Use a USB cable that can carry data; some only charge. The first time, the phone also needs "
                           + "USB debugging. Can't find a setting? Search for it in the phone's Settings.",
                       toDo: PhoneMaker.usbDebugging(on: nil), progress: .now)
        }
    }

    private static func app(_ cable: Cable, _ work: Work, _ hasApp: Bool) -> Row {
        var model = "your phone"
        if case .needsApp(let name) = cable, !name.isEmpty { model = name }
        if work == .installing {
            return Row(step: .app, title: "Installing on \(model)…", detail: "Some phones ask first: look at its screen.",
                       progress: .now, isBusy: true)
        }
        // Seen again right after the install: the phone has not caught up yet.
        if work == .installed {
            return Row(step: .app, title: "Installed on \(model)", detail: "Waiting for the phone…", progress: .now, isBusy: true)
        }
        guard hasApp else {
            return Row(step: .app, title: "Put Conduit on \(model)",
                       detail: "This copy of Conduit came without the phone app. Download it on the phone: the file "
                           + "Conduit-Companion of the newest release.",
                       progress: .now, action: .download, button: "Show the code to scan")
        }
        if case .installFailed(let why) = work {
            return Row(step: .app, title: "The app is not on \(model) yet", detail: why, progress: .now, action: .install,
                       button: "Try again", hasOtherWay: true, isProblem: true)
        }
        if case .needsSwitch(let opened) = work {
            return Row(step: .app, title: "\(model) needs your OK first",
                       detail: "It keeps computers from installing apps until you allow that. "
                           + (opened ? "Its Developer options are open on its screen now."
                               : "On the phone, open Settings › Additional settings › Developer options.")
                           + " Conduit goes on by itself as soon as the first switch is on.",
                       toDo: ["Switch on Install via USB. The phone may ask for a Xiaomi account and a SIM card.",
                              "Switch on USB debugging (Security settings) too: it lets this Mac set up the rest."],
                       progress: .now, action: .install, button: "Try again", hasOtherWay: true)
        }
        return Row(step: .app, title: "Put Conduit on \(model)",
                   detail: "This Mac copies the app over the cable and allows it what it needs. Nothing is downloaded.",
                   progress: .now, action: .install, button: "Install on \(model)")
    }

    private static func pair(_ work: Work) -> Row {
        if work == .waitsForPin {
            return Row(step: .pair, title: "The phone wants its PIN",
                       detail: "It was restarted, and Android opens no app before that. Type it on the phone, or show its screen here "
                           + "and type it on this Mac. Conduit then goes on by itself.",
                       progress: .now, action: .showScreen, button: "Show its screen")
        }
        if case .pairingWaits(let why) = work {
            return Row(step: .pair, title: "Pair", detail: why, progress: .now, action: .pair, button: "Pair now")
        }
        return Row(step: .pair, title: "Pairing…", detail: "This takes a few seconds.", progress: .now, isBusy: true)
    }

    /// The answer of `PhoneShellCommand.userState`: nobody has typed the PIN since the phone started.
    public static func waitsForPin(answer: String) -> Bool { answer.contains("RUNNING_LOCKED") }

    // MARK: A phone whose screen is broken

    public static let brokenTitle = "Is the phone's screen broken?"
    public static let brokenIntro = "Once the phone has allowed this Mac, you see its screen here and use it with this Mac's mouse "
        + "and keyboard. Getting there depends on what still works:"
    public static let brokenCases = [
        "It allowed this Mac before: plug it in, there is nothing to do on the phone. If it wants its PIN, open Mirror, type it "
            + "on this Mac and press Return. That page may stay black; a pattern then has to be drawn blind with the mouse.",
        "You see its picture, but touch is dead: connect a USB mouse to the phone with an OTG adapter. With it, pair a Bluetooth "
            + "mouse: that one goes on working while the cable is in this Mac. Then follow the steps above.",
        "It stays dark: some phones with USB-C show their picture on a monitor or TV through a USB-C hub. Connect a mouse to the "
            + "hub too.",
        "None of this works, and it never allowed this Mac: then Conduit can't get in. Android protects what is on the phone.",
    ]
    public static let brokenLater = "Android 11 and newer forget a computer after 7 days without it, and then ask on the broken screen again. "
        + "Once the phone is paired, Conduit can switch that off, and open Mirror by itself: Settings › Set up your phone."

    // MARK: Words for a failed install

    /// The phone or its owner said no: `PhoneKind` tells what to do about it.
    public static func wasRefused(_ output: String) -> Bool {
        output.contains("INSTALL_FAILED_USER_RESTRICTED") || output.contains("INSTALL_FAILED_ABORTED")
    }

    /// After `needsSwitch`, once Conduit has stopped looking.
    public static let switchStayedOff = "Install via USB is still off on the phone. Switch it on in its Developer options, then try again."

    /// `output`: adb's. Nil: it says nothing about a failure.
    public static func installProblem(_ output: String) -> String? {
        if output.contains("INSTALL_FAILED_OLDER_SDK") { return "Conduit needs Android 9 or later, and this phone has an older one." }
        if output.contains("INSTALL_FAILED_VERIFICATION") {
            return "Google Play Protect stopped it. Look at the phone's screen, or switch off Verify apps over USB in its "
                + "Developer options, then try again."
        }
        if output.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
            return "Another build of Conduit is on this phone, maybe for a second user. Uninstall it there, then try again."
        }
        return PhoneAppCommands.failureReason(output).map { "\($0)." }
    }

    /// Why pairing over the cable stopped (`ConduitError` reasons); nil while Conduit tries again by itself.
    public static func pairingProblem(reason: String?, triesAgain: Bool) -> String? {
        switch reason {
        case "phone_off": return "Conduit is turned off on the phone. Open it there and turn it on."
        case "phone_paused": return "The phone keeps this Mac away. Open Conduit there and tap Reconnect."
        case "unsupported": return "The Conduit app on the phone is too old for this. Update it, then pair."
        default: return triesAgain ? nil : "The phone did not answer. Open Conduit on the phone, then pair."
        }
    }
}

extension PhoneShellCommand {
    /// Whether the phone was opened since it started (`FirstSteps.waitsForPin`).
    public static let userState: [String] = ["am", "get-started-user-state", "0"]
}
