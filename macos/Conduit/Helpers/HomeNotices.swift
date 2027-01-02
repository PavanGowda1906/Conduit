/// The one step that helps while the phone isn't connected (port of the Linux app's `next_step`). A paired
/// phone that is away never needs pairing.
public enum HomeStep: Equatable, Sendable {
    case wait, pair, pairAgain, connect, tryNow

    public enum Trouble: Equatable, Sendable {
        case none
        /// Paused or turned off there: only the phone ends that, and Conduit sees it soon.
        case endsOnThePhone
        /// macOS's Local Network switch, which has its own button.
        case blockedByMacos
        /// It doesn't answer, or no address of it is known.
        case notThere
        case keyRefused
        case other
    }

    /// `isPaired`: nil while it isn't known yet. With several phones the "no" can come from another one, at
    /// an address this one had.
    public static func next(isConnected: Bool, isPaired: Bool?, pairedPhones: Int, isStopped: Bool, trouble: Trouble) -> HomeStep {
        guard !isConnected, let isPaired else { return .wait }
        guard isPaired else { return .pair }
        if trouble == .keyRefused, pairedPhones < 2 { return .pairAgain }
        if isStopped { return .connect }
        switch trouble {
        case .endsOnThePhone, .blockedByMacos: return .wait
        case .none, .notThere, .keyRefused, .other: return .tryNow
        }
    }

    /// The button on `AwayCard`; the guide has its own ways to pair.
    public var button: String? {
        switch self {
        case .connect: return "Connect"
        case .pairAgain: return "Pair again"
        case .tryNow: return "Try now"
        case .wait, .pair: return nil
        }
    }
}

/// What keeps Conduit from doing its work: the cable, or what the connected phone doesn't let it do.
public enum HomeNotice: Equatable, Identifiable, Sendable {
    case severalPhones, alertsOff, filesOff
    /// The phone's screen, PC Mode and the camera wait for the same thing (`ScreenNeed.sentence`).
    case screen(String, SettingsPart?)

    public var id: String {
        switch self {
        case .severalPhones: return "severalPhones"
        case .alertsOff: return "alertsOff"
        case .filesOff: return "filesOff"
        case .screen: return "screen"
        }
    }

    public var text: String {
        switch self {
        // The core does not say how many there are.
        case .severalPhones: return "More than one phone is plugged in: unplug the others or use Wi-Fi."
        case .alertsOff: return "Notification access is off on the phone, so alerts, codes and music don't show up here."
        case .filesOff: return "All files access is off on the phone, so its storage can't be opened here."
        case .screen(let sentence, _): return sentence
        }
    }

    public var icon: String {
        switch self {
        case .severalPhones: return "usb"
        case .alertsOff: return "notifications_off"
        case .filesOff: return "folder"
        case .screen: return "smartphone"
        }
    }

    /// Where Settings says how to fix it.
    public var explained: SettingsPart? {
        switch self {
        case .severalPhones: return nil
        case .alertsOff, .filesOff: return .permissions
        case .screen(_, let part): return part
        }
    }

    /// `allFilesAccess`: nil before the phone reported it. `screen`: nil when it can be opened.
    public static func all(isConnected: Bool, cable: UsbCableState, alertsBlocked: Bool, allFilesAccess: Bool?,
                           screen: ScreenNeed? = nil) -> [HomeNotice] {
        let several: [HomeNotice] = cable == .several ? [.severalPhones] : []
        guard isConnected else { return several }
        return several + (alertsBlocked ? [.alertsOff] : []) + (allFilesAccess == false ? [.filesOff] : [])
            + (screen.flatMap { need in need.sentence.map { [.screen($0, need.explained)] } } ?? [])
    }
}
