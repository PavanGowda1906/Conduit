import Foundation

/// Only one Conduit at a time. Two copies (one in Applications, one from elsewhere) share the pairing, and the phone keeps
/// one computer connection: each would end the other's every few seconds, for as long as both run.
public enum OneCopy {
    public struct Copy: Equatable, Sendable {
        public var pid: Int32
        public var startedAt: Date

        public init(pid: Int32, startedAt: Date) {
            self.pid = pid
            self.startedAt = startedAt
        }
    }

    /// The copy this one makes way for: the one that runs longest. Nil when that is this one. Both sides decide alike, so
    /// two that start at once never both quit.
    public static func elder(than mine: Copy, among others: [Copy]) -> Copy? {
        let first = others.filter { $0.pid != mine.pid }.min(by: isOlder)
        return first.flatMap { isOlder($0, mine) ? $0 : nil }
    }

    private static func isOlder(_ a: Copy, _ b: Copy) -> Bool {
        a.startedAt == b.startedAt ? a.pid < b.pid : a.startedAt < b.startedAt
    }

    /// When the system started process `pid`; nil when it is gone.
    public static func started(_ pid: Int32) -> Date? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&name, UInt32(name.count), &info, &size, nil, 0) == 0, size > 0 else { return nil }
        let time = info.kp_proc.p_starttime
        return Date(timeIntervalSince1970: Double(time.tv_sec) + Double(time.tv_usec) / 1_000_000)
    }
}
