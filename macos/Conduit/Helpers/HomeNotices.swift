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
        case .none, .endsOnThePhone, .blockedByMacos: return .wait
        case .keyRefused, .other: return .tryNow
        }
    }

    /// The button in the notice; Pair and Connect are in Home's header already.
    public var button: String? {
        switch self {
        case .pairAgain: return "Pair again"
        case .tryNow: return "Try now"
        case .wait, .pair, .connect: return nil
        }
    }
}

/// What the connected phone doesn't let Conduit do.
public enum HomeNotice: String, Identifiable, Sendable {
    case alertsOff, filesOff
    public var id: String { rawValue }

    public var text: String {
        switch self {
        case .alertsOff: return "Notification access is off on the phone, so alerts and codes don't arrive."
        case .filesOff: return "All files access is off on the phone, so its storage can't be opened here."
        }
    }

    public var icon: String { self == .alertsOff ? "notifications_off" : "folder" }

    /// `allFilesAccess`: nil before the phone reported it.
    public static func all(isConnected: Bool, alertsBlocked: Bool, allFilesAccess: Bool?) -> [HomeNotice] {
        guard isConnected else { return [] }
        return (alertsBlocked ? [.alertsOff] : []) + (allFilesAccess == false ? [.filesOff] : [])
    }
}
