import Foundation

extension WorkspaceSection {
    /// Its name on screen.
    public var title: String { self == .mirror ? "Mirror" : rawValue }
}

/// The parts of the Settings window, in order. The command search jumps to one.
public enum SettingsPart: String, CaseIterable, Sendable {
    case phones, phoneSetup, controlPc, wirelessMirroring, look, permissions, preferences, mirror, pcMode, shortcuts, tools, about

    public var title: String {
        switch self {
        case .phones: return "Phones and connection"
        case .phoneSetup: return "Set up your phone"
        case .controlPc: return "Let this phone control this Mac"
        case .wirelessMirroring: return "Screen over Wi-Fi"
        case .look: return "Wallpaper and style"
        case .permissions: return "Phone permissions"
        case .preferences: return "Alerts, clipboard and files"
        case .mirror: return "Mirror settings"
        case .pcMode: return "PC Mode settings"
        case .shortcuts: return "Keyboard shortcuts"
        case .tools: return "This Mac"
        case .about: return "About Conduit"
        }
    }

    public var subtitle: String {
        switch self {
        case .phones: return "Pair, switch, unpair, connection mode"
        case .phoneSetup: return "Everything the phone needs, in one go"
        case .controlPc: return "Use the phone as touchpad and keyboard"
        case .wirelessMirroring: return "The phone's screen without the cable"
        case .look: return "Pixel or Liquid Glass, colours, light and dark"
        case .permissions: return "What Conduit may do on the phone"
        case .preferences: return "Clipboard, alerts, screenshots, sound, open at login"
        case .mirror: return "Game controllers, frame rate and data rate"
        case .pcMode: return "Desktop size, mouse buttons, what happens at the end"
        case .shortcuts: return "See and change every shortcut"
        case .tools: return "What is missing on this Mac, adb and scrcpy"
        case .about: return "Version and what's new"
        }
    }

    public var icon: String {
        switch self {
        case .phones: return "smartphone"
        case .phoneSetup: return "check"
        case .controlPc: return "mouse"
        case .wirelessMirroring: return "wifi"
        case .look: return "palette"
        case .permissions: return "verified_user"
        case .preferences: return "tune"
        case .mirror: return "sports_esports"
        case .pcMode: return "desktop_windows"
        case .shortcuts: return "keyboard"
        case .tools: return "terminal"
        case .about: return "info"
        }
    }

    public var keywords: String {
        switch self {
        case .phones: return "device pairing unpair usb wifi bluetooth router lan auto connect"
        case .phoneSetup: return "permissions grant automatic accessibility notification access"
        case .controlPc: return "remote pc touchpad trackpad keyboard media screen"
        case .wirelessMirroring: return "wireless scrcpy mirroring adb 5555 arm disarm re-arm wireless debugging"
        case .look: return "theme appearance dark light accent monet wallpaper dark mode night now playing glass transparency tint seed dynamic"
        case .permissions: return "notification access all files access battery restricted settings"
        case .preferences: return "auto sync clipboard toast sensitive privacy screenshot handoff login startup double tap volume preferences"
        case .mirror: return "game mode controller gamepad fps frame rate bit rate stream numbers"
        case .pcMode: return "samsung dex desktop resolution density text and window size monocle master stack tile layout right click keep apps running"
        case .shortcuts: return "hotkey keys rebind help"
        case .tools: return "path homebrew version health check this mac missing local network"
        case .about: return "version update licence privacy"
        }
    }
}

/// One line of the command search (⌘K).
public struct SearchCommand: Identifiable, Equatable, Sendable {
    public enum Act: Equatable, Sendable {
        case shortcut(ShortcutAction)
        case settings(SettingsPart)
        /// Another paired phone becomes the one in use.
        case phone(peerId: String)
        case connect, pairQr, pairCode, ring, sendToPhone, recentClips, whatsNew, quit
        /// Moves the app that is open on the phone to this computer.
        case continueHere
        /// Asks for the number.
        case callNumber
        /// The same, with the number that was typed filled in.
        case call(PhoneNumber)
    }

    public let act: Act
    public let title: String
    public let subtitle: String
    public let icon: String
    /// The current shortcut (`⌘M`).
    public let keys: String?
    /// What it does can't be done now (no phone, …). Listed all the same, so nobody searches in vain.
    public let isEnabled: Bool
    /// Listed only once something is typed.
    public let isQuiet: Bool
    let haystack: String

    public var id: String {
        switch act {
        case .shortcut(let a): return a.rawValue
        case .settings(let p): return "settings." + p.rawValue
        case .phone(let id): return "phone." + id
        case .call: return "call"
        default: return "\(act)"
        }
    }

    public init(_ act: Act, title: String, subtitle: String, icon: String, keywords: String = "", keys: String? = nil,
                isEnabled: Bool = true, isQuiet: Bool = false) {
        self.act = act
        self.title = title
        self.subtitle = subtitle
        self.icon = icon
        self.keys = keys
        self.isEnabled = isEnabled
        self.isQuiet = isQuiet
        haystack = [title, subtitle, keywords, keys ?? ""].joined(separator: " ").lowercased()
    }
}

/// What the app looks like right now, as far as the command list needs it.
public struct CommandSituation: Equatable, Sendable {
    public var isConnected = false
    public var isMirroring = false
    public var isCameraRunning = false
    public var isPcModeActive = false
    public var isMounted = false
    public var isClipboardSyncOn = false
    public var isRinging = false
    public var hasPairedPhone = false
    public var isPairing = false
    /// adb reaches the phone, so a running app can be moved.
    public var canContinueHere = false
    /// False: its Android is too old for that.
    public var movesApps = true
    /// Paired phones that are not in use: peer id and name.
    public var otherPhones: [OtherPhone] = []

    public struct OtherPhone: Equatable, Sendable {
        public let peerId: String
        public let name: String

        public init(peerId: String, name: String) {
            self.peerId = peerId
            self.name = name
        }
    }

    public init() {}
}

public enum CommandSearch {
    /// Every command, in the order they show before anything is typed.
    public static func commands(_ now: CommandSituation, canPerform: (ShortcutAction) -> Bool,
                                keys: (ShortcutAction) -> String?) -> [SearchCommand] {
        func shortcut(_ a: ShortcutAction, _ title: String? = nil, _ subtitle: String, keywords: String = "", quiet: Bool = false) -> SearchCommand {
            SearchCommand(.shortcut(a), title: title ?? a.title, subtitle: subtitle, icon: a.icon,
                          keywords: ([a.title, keywords] + a.searchKeywords).joined(separator: " "), keys: keys(a),
                          isEnabled: canPerform(a), isQuiet: quiet)
        }
        var list: [SearchCommand] = WorkspaceSection.allCases.map {
            shortcut($0.shortcutAction, $0.title, pageSubtitle($0), keywords: pageKeywords($0))
        }
        list += [
            shortcut(.toggleMirror, now.isMirroring ? "Close phone screen" : "Phone screen", "See and use it here",
                     keywords: "mirroring screen share cast control"),
            SearchCommand(.continueHere, title: ContinueHere.title, subtitle: now.movesApps ? ContinueHere.detail : ContinueHere.wholeScreenLine,
                          icon: "open_in_new", keywords: "handoff hand off take over resume move open app window phone",
                          isEnabled: now.canContinueHere),
            shortcut(.togglePcMode, now.isPcModeActive ? "Close PC Mode" : "PC Mode", "Phone apps on a desktop",
                     keywords: "samsung dex start stop monitor"),
            shortcut(.toggleCamera, now.isCameraRunning ? "Close phone camera" : "Phone camera", "See its picture here, or record it",
                     keywords: "preview video call webcam"),
            SearchCommand(.connect, title: now.isConnected ? "Disconnect" : "Connect",
                          subtitle: now.isConnected ? "End the link to the phone" : "Start the link to the paired phone", icon: "link",
                          keywords: "connect disconnect link tunnel", isEnabled: now.isConnected || now.hasPairedPhone),
        ]
        list += now.otherPhones.map {
            SearchCommand(.phone(peerId: $0.peerId), title: "Switch to \($0.name)", subtitle: "Make it the phone in use",
                          icon: "smartphone", keywords: "change device")
        }
        list += [
            SearchCommand(.ring, title: now.isRinging ? "Stop ringing" : "Ring phone",
                          subtitle: now.isRinging ? "The phone is ringing: silence it" : "Find it by its sound",
                          icon: "ring_volume", keywords: "find my phone the lost sound silence", isEnabled: now.isConnected),
            SearchCommand(.sendToPhone, title: "Send to phone", subtitle: "A link or a file",
                          icon: "upload_file", keywords: "share url upload push photo picture", isEnabled: now.isConnected),
            SearchCommand(.callNumber, title: OwnCall.title, subtitle: "By name or number", icon: "call",
                          keywords: "dial telephone phone ring up contacts people", isEnabled: now.isConnected),
            SearchCommand(.recentClips, title: "Recent clips", subtitle: "What went over the clipboard in the last hour",
                          icon: "content_paste_search", keywords: "clipboard history copy paste push pull send get"),
            shortcut(.toggleClipboardSync, now.isClipboardSyncOn ? "Turn the shared clipboard off" : "Turn the shared clipboard on",
                     "Copies travel between this Mac and the phone"),
            shortcut(.toggleMount, now.isMounted ? "Hide from Finder" : "Show in Finder", "The phone as a folder",
                     keywords: "mount unmount eject disk drive photos pictures"),
            shortcut(.takeScreenshot, "Take a screenshot of the phone", "Goes to this Mac's clipboard"),
            shortcut(.togglePhoneScreenOff, "Phone's own screen on or off", "What you see here goes on"),
            SearchCommand(.pairQr, title: "Pair a phone", subtitle: "Show a QR code for it to scan", icon: "qr_code",
                          keywords: "add new another", isEnabled: !now.isPairing),
            SearchCommand(.pairCode, title: "Pair with a code", subtitle: "Paste the code the phone shows", icon: "password",
                          keywords: "add new phone", isEnabled: !now.isPairing),
        ]
        list += [
            shortcut(.showPhones, "Phones", "Switch, rename or pair again", quiet: true),
            shortcut(.toggleCameraRecording, nil, "Records the camera window", quiet: true),
            shortcut(.toggleScreenRecording, nil, "Records the phone's screen", quiet: true),
            shortcut(.toggleWifi, nil, "On the phone", quiet: true),
            shortcut(.toggleMobileData, nil, "On the phone", quiet: true),
            shortcut(.toggleBluetooth, nil, "On the phone", quiet: true),
            shortcut(.toggleDoNotDisturb, nil, "On the phone", quiet: true),
            shortcut(.cycleRinger, nil, "On the phone", quiet: true),
            shortcut(.toggleLocation, nil, "On the phone", quiet: true),
            shortcut(.refreshView, nil, "Load this page again", quiet: true),
        ]
        list.append(shortcut(.openSettings, "Settings", "Everything that can be changed"))
        list += SettingsPart.allCases.map {
            SearchCommand(.settings($0), title: $0.title, subtitle: "Settings · " + $0.subtitle, icon: $0.icon,
                          keywords: "settings preferences " + $0.keywords, isQuiet: true)
        }
        list.append(SearchCommand(.whatsNew, title: "What's new", subtitle: "What the last update brought", icon: "auto_awesome",
                                  keywords: "changelog changes release notes version help", isQuiet: true))
        list.append(SearchCommand(.quit, title: "Quit Conduit", subtitle: "Disconnect and close the app", icon: "close",
                                  keywords: "exit", isQuiet: true))
        return list
    }

    private static func pageSubtitle(_ page: WorkspaceSection) -> String {
        switch page {
        case .home: return "The phone at a glance, what plays, quick controls"
        case .files: return "Browse, search, upload and download"
        case .apps: return "Open, install and remove the phone's apps"
        case .alerts: return "The phone's notifications"
        case .mirror: return "Phone screen, PC Mode and camera"
        case .activity: return "What was sent, received and captured"
        }
    }

    /// What people type for something that is on that page, old names included.
    private static func pageKeywords(_ page: WorkspaceSection) -> String {
        switch page {
        case .home: return "music song player media volume sound quick settings"
        case .files: return "photos pictures images videos gallery documents downloads folder push pull"
        case .apps: return "install an app file apk uninstall store games"
        case .alerts: return "sms text message messages chat code otp"
        case .mirror: return "& camera scrcpy mirroring torch flashlight record"
        case .activity: return "history sent received"
        }
    }

    /// Why a command that is off can't be used.
    public static func reason(_ command: SearchCommand, isConnected: Bool) -> String {
        switch command.act {
        case .connect: return "Pair a phone first"
        case .pairQr, .pairCode: return "Pairing is already open"
        default: return isConnected ? "Not possible right now" : "Connect the phone first"
        }
    }

    /// Commands that contain every word of `query`: titles that start with it first, then titles with a
    /// word that does, then the rest. Without a query, everything but the quiet ones.
    public static func results(_ query: String, in commands: [SearchCommand]) -> [SearchCommand] {
        let words = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard !words.isEmpty else { return commands.filter { !$0.isQuiet } }
        // Last: "5555" may be meant for something else.
        let call = PhoneNumber(query).map { number in
            SearchCommand(.call(number), title: "Call \(number.shown)", subtitle: OwnCall.detail, icon: "call",
                          isEnabled: commands.contains { $0.act == .callNumber && $0.isEnabled })
        }
        let whole = words.joined(separator: " ")
        func rank(_ c: SearchCommand) -> Int {
            let title = c.title.lowercased()
            if title.hasPrefix(whole) { return 0 }
            let parts = title.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
            if words.allSatisfy({ w in parts.contains { $0.hasPrefix(w) } }) { return 1 }
            return words.allSatisfy(title.contains) ? 2 : 3
        }
        return commands.enumerated()
            .filter { item in words.allSatisfy(item.element.haystack.contains) }
            .map { (rank($0.element), $0.offset, $0.element) }
            .sorted { ($0.0, $0.1) < ($1.0, $1.1) }
            .map(\.2) + [call].compactMap { $0 }
    }

    /// The selection after an arrow key; it stops at both ends.
    public static func moved(_ selected: Int, by step: Int, count: Int) -> Int {
        guard count > 0 else { return 0 }
        return min(max(selected + step, 0), count - 1)
    }
}
