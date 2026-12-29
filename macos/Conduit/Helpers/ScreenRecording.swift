import Foundation

/// Recording the phone's screen: scrcpy writes the file while the Mirror runs, so a running Mirror opens again
/// when a recording begins and once more when it ends.
public enum ScreenRecordingStart: Equatable, Sendable {
    /// The Mirror opens and records.
    case open
    /// The running Mirror closes and opens again at the same place, recording.
    case reopen
    case refused(String)

    public enum Mirror: Equatable, Sendable {
        case closed
        /// It is opening, closing or switching Game Mode.
        case busy
        /// `ownDisplay`: Flex Display, whose apps end with it.
        case open(ownDisplay: Bool)
        /// The encrypted H.264 picture: it has no recorder.
        case withoutScrcpy
    }

    public static func decide(_ mirror: Mirror, scrcpyReachesPhone: Bool) -> ScreenRecordingStart {
        switch mirror {
        case .withoutScrcpy: return .refused(needsScrcpy)
        case .busy: return .refused("The Mirror is just opening or closing. Try again in a moment.")
        case .open(ownDisplay: true):
            return .refused("Flex Display closes its apps when it starts again. Stop the Mirror first, then record.")
        case .open(ownDisplay: false): return .reopen
        case .closed: return scrcpyReachesPhone ? .open : .refused(needsScrcpy)
        }
    }

    public static let needsScrcpy = "Recording needs the cable, or Screen over Wi-Fi turned on in Settings."
    public static let filePrefix = "Conduit-Screen-"
}

/// What became of a finished recording.
public struct RecordingVerdict: Equatable, Sendable {
    public let isKept: Bool
    /// For the user; nil: all is well.
    public let note: String?

    /// `duration`: read from the file (MP4 only). `status`: scrcpy's, or the signal that ended it.
    public init(name: String, bytes: UInt64, duration: TimeInterval?, status: Int32, message: String?) {
        guard bytes > 0 else {
            isKept = false
            note = "Nothing was recorded." + (status == 0 ? "" : " scrcpy stopped: \(message ?? "exit status \(status)")")
            return
        }
        isKept = true
        if status == SIGKILL || (duration == nil && name.lowercased().hasSuffix(".mp4")) {
            note = "\(name) may be incomplete: scrcpy did not finish writing it."
        } else if status != 0 {
            note = "Recording saved, but scrcpy stopped early: \(message ?? "exit status \(status)")"
        } else {
            note = nil
        }
    }
}

/// "Turn on Mirror when app opens": once each time Conduit is opened, as soon as the phone's picture can come.
public struct MirrorWhenAppOpens: Equatable, Sendable {
    /// A phone that connects later than this opens no window any more: by then nobody waits for one.
    public static let patience: TimeInterval = 180

    private var openedAt: Date?

    public init() {}

    public mutating func appOpened(at now: Date) { openedAt = now }

    /// To be asked after every change. `isIdle`: nothing of the phone is on this Mac's screen or on its way there.
    public mutating func shouldStart(isWanted: Bool, isIdle: Bool, scrcpyReachesPhone: Bool, now: Date) -> Bool {
        guard let openedAt else { return false }
        guard isWanted, isIdle, now.timeIntervalSince(openedAt) < Self.patience else {
            // Started by hand, switched off or too late: not for this opening any more.
            self.openedAt = nil
            return false
        }
        guard scrcpyReachesPhone else { return false }
        self.openedAt = nil
        return true
    }
}

/// "Start with the Mirror page". Not over the picture without scrcpy: the phone asks there each time.
public enum MirrorAutostart {
    public static func shouldStart(isWanted: Bool, isIdle: Bool, scrcpyReachesPhone: Bool) -> Bool {
        isWanted && isIdle && scrcpyReachesPhone
    }
}
