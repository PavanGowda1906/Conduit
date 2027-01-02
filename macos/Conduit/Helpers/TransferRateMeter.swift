import Foundation

/// One live transfer as polled from the Rust core (`vfsActiveTransfers`). Name only, no content.
public struct TransferSnapshot: Equatable, Sendable, Identifiable {
    public let id: UInt64
    public let name: String
    public let toMac: Bool
    public let totalBytes: UInt64
    public let doneBytes: UInt64
    /// The link is away; it goes on when the phone is back.
    public let isWaiting: Bool

    public init(id: UInt64, name: String, toMac: Bool, totalBytes: UInt64, doneBytes: UInt64, isWaiting: Bool = false) {
        self.id = id
        self.name = name
        self.toMac = toMac
        self.totalBytes = totalBytes
        self.doneBytes = doneBytes
        self.isWaiting = isWaiting
    }

    /// 0...1; an empty file counts as complete. One that waits may not have told its size yet.
    public var fraction: Double {
        totalBytes == 0 ? (isWaiting ? 0 : 1) : min(1, Double(doneBytes) / Double(totalBytes))
    }
}

/// Turns successive progress polls into per-transfer speeds, ETAs and a rolling throughput
/// series for the transfer graph. Pure value type: no timers, no I/O.
public struct TransferRateMeter: Sendable {
    /// Aggregate bytes per second, oldest first, at most `capacity` points.
    public private(set) var series: [Double] = []
    public let capacity: Int

    private var lastTime: TimeInterval?
    private var lastDone: [UInt64: UInt64] = [:]
    private var smoothed: [UInt64: Double] = [:]
    /// Weight of the newest sample in each transfer's smoothed speed.
    private let alpha: Double

    public init(capacity: Int = 120, alpha: Double = 0.35) {
        self.capacity = max(2, capacity)
        self.alpha = min(1, max(0.05, alpha))
    }

    /// Records one poll taken at `time` (seconds, monotonic). Returns the aggregate speed.
    @discardableResult
    public mutating func record(_ transfers: [TransferSnapshot], at time: TimeInterval) -> Double {
        defer { lastTime = time }
        guard let previous = lastTime, time > previous else {
            transfers.forEach { lastDone[$0.id] = $0.doneBytes }
            return series.last ?? 0
        }
        let dt = time - previous
        var total: Double = 0
        var seen = Set<UInt64>()
        for t in transfers {
            seen.insert(t.id)
            let before = lastDone[t.id] ?? 0
            let delta = t.doneBytes >= before ? Double(t.doneBytes - before) : 0
            let rate = delta / dt
            total += rate
            smoothed[t.id] = smoothed[t.id].map { $0 + alpha * (rate - $0) } ?? rate
            lastDone[t.id] = t.doneBytes
        }
        for id in lastDone.keys where !seen.contains(id) {
            lastDone[id] = nil
            smoothed[id] = nil
        }
        series.append(total)
        if series.count > capacity { series.removeFirst(series.count - capacity) }
        return total
    }

    /// Smoothed bytes per second for one transfer, `nil` before its second poll.
    public func speed(of id: UInt64) -> Double? { smoothed[id] }

    /// Sum of the smoothed per-transfer speeds.
    public var currentSpeed: Double { smoothed.values.reduce(0, +) }

    public var peak: Double { series.max() ?? 0 }

    /// Seconds left for `transfer` at its smoothed speed; `nil` while the speed is unknown or zero.
    public func secondsRemaining(_ transfer: TransferSnapshot) -> Double? {
        guard let s = smoothed[transfer.id], s > 1 else { return nil }
        let left = transfer.totalBytes >= transfer.doneBytes ? transfer.totalBytes - transfer.doneBytes : 0
        return Double(left) / s
    }

    /// Clears the graph (for example after a long idle gap).
    public mutating func reset() {
        series.removeAll()
        lastTime = nil
        lastDone.removeAll()
        smoothed.removeAll()
    }

    // MARK: Formatting

    public static func formatRate(_ bytesPerSecond: Double) -> String {
        FormatHelpers.formatBytes(UInt64(max(0, bytesPerSecond).rounded())) + "/s"
    }

    /// "8 s left", "3 min left", "1 h 5 min left".
    public static func formatRemaining(_ seconds: Double) -> String {
        let s = Int(max(0, seconds).rounded(.up))
        if s < 60 { return "\(max(1, s)) s left" }
        let minutes = (s + 59) / 60
        if minutes < 60 { return "\(minutes) min left" }
        return "\(minutes / 60) h \(minutes % 60) min left"
    }
}
