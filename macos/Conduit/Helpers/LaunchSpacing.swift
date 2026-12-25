import Foundation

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
