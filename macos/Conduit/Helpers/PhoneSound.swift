import Foundation

/// Where the phone's sound plays: the choice, and what it takes to follow it.
public struct PhoneSound: Sendable {
    public enum Output: Sendable { case phone, mac }

    public enum Step: Sendable { case none, start, stop }

    /// What goes on at the moment.
    public struct Now: Sendable {
        /// The sound stream runs or is starting.
        public var isStreaming: Bool
        /// A phone window was opened with its own sound, which has it on the Mac anyway.
        public var isCarried: Bool
        /// A phone window is open that leaves its sound to the stream.
        public var isWanted: Bool
        /// adb reaches the phone.
        public var isReachable: Bool

        public init(isStreaming: Bool, isCarried: Bool, isWanted: Bool, isReachable: Bool) {
            self.isStreaming = isStreaming
            self.isCarried = isCarried
            self.isWanted = isWanted
            self.isReachable = isReachable
        }
    }

    /// Seconds until the next try, after each end in a row.
    private static let pauses: [TimeInterval] = [1, 3, 6]
    /// A stream that ran this long was a good one.
    private static let goodRun: TimeInterval = 10
    /// After a longer absence the sound stays on the phone: it may be somewhere else by then.
    private static let longestAbsence: TimeInterval = 120

    private var choice = Output.phone
    /// The phone was chosen beside open windows: holds until they are closed.
    private var isDeclined = false
    private var endsInARow = 0
    private var notBefore = Date.distantPast
    private var goneSince: Date?

    public init() {}

    public mutating func choose(_ output: Output) {
        self = PhoneSound()
        choice = output
        isDeclined = output == .phone
    }

    public func output(_ now: Now) -> Output {
        now.isCarried || hasItsOwnStream(now) ? .mac : .phone
    }

    /// The Mac plays the sound with the stream, or will once no window carries it.
    public func hasItsOwnStream(_ now: Now) -> Bool {
        choice == .mac || (now.isWanted && !isDeclined)
    }

    public mutating func step(_ now: Now, at date: Date) -> Step {
        if !now.isWanted { isDeclined = false }
        guard output(now) == .mac, !now.isCarried else { return now.isStreaming ? .stop : .none }
        if now.isStreaming {
            goneSince = nil
            return .none
        }
        guard now.isReachable else {
            goneSince = goneSince ?? date
            return .none
        }
        if let gone = goneSince, date.timeIntervalSince(gone) > Self.longestAbsence {
            choose(.phone)
            return .none
        }
        goneSince = nil
        return date >= notBefore ? .start : .none
    }

    /// The stream ended by itself. Seconds until the next try; nil when that makes no sense any more.
    public mutating func ended(after ran: TimeInterval, at date: Date) -> TimeInterval? {
        if ran >= Self.goodRun { endsInARow = 0 }
        guard endsInARow < Self.pauses.count else {
            choose(.phone)
            return nil
        }
        let pause = Self.pauses[endsInARow]
        endsInARow += 1
        notBefore = date + pause
        return pause
    }
}
