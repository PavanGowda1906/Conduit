import Foundation

/// Sessions being started; `true`: called off, which the start notices when it gets there.
extension Dictionary where Value == Bool {
    /// False when there is nothing new to tell: whoever hears of the change may call it off again, and telling
    /// that as well would never end.
    public mutating func callOff(_ key: Key) -> Bool {
        guard self[key] == false else { return false }
        self[key] = true
        return true
    }
}

/// A session closed before its server ran leaves the server's file (0.7 MB) on the phone.
public enum LeftoverServerFiles {
    /// By when a file arrived: adb gives it the date it had on the Mac. Five minutes, because another computer
    /// may be starting a session of its own.
    public static let sweep = "find /data/local/tmp -maxdepth 1 -name 'conduit-scrcpy-*.jar' -cmin +5 -delete; "
        + "find /data/local/tmp -maxdepth 1 -name 'conduit-mouse-*.jar' -cmin +5 -delete"
}

/// Keeps starts apart, in the order they were asked for.
public struct LaunchSpacing: Sendable {
    private let gap: TimeInterval
    private var next = -TimeInterval.infinity

    public init(gap: TimeInterval) {
        self.gap = gap
    }

    /// Seconds to wait before a start asked for at `uptime`.
    public mutating func wait(at uptime: TimeInterval) -> TimeInterval {
        let turn = max(uptime, next)
        next = turn + gap
        return turn - uptime
    }
}
