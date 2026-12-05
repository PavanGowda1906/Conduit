import Foundation

/// Whether the Mac's copy of the phone's notifications is live. Pure state, unit-tested.
///
/// The list goes stale when the session drops, the phone's listener disconnects, or the phone's
/// list cannot be read. It is shown as stale only after `grace`, so a USB <-> Wi-Fi failover that
/// re-syncs within a second or two never flashes a banner or dismisses live alerts. The next
/// successful, bound sync makes it live again.
public struct NotificationFeedHealth: Equatable, Sendable {
    public enum Reason: Equatable, Sendable {
        case disconnected
        case listenerOff
        case syncFailed
    }

    public static let grace: TimeInterval = 5

    /// When the list first stopped being live (kept across repeated stale signals).
    public private(set) var staleSince: Date?
    public private(set) var reason: Reason?

    public init() {}

    /// A `notif.list` re-sync landed. Only a bound listener's list is authoritative.
    public mutating func didSync(listenerBound: Bool, at now: Date) {
        if listenerBound {
            staleSince = nil
            reason = nil
        } else {
            markStale(.listenerOff, at: now)
        }
    }

    public mutating func markStale(_ reason: Reason, at now: Date) {
        if staleSince == nil { staleSince = now }
        self.reason = reason
    }

    /// Live, or stale for less than `grace`.
    public func isLive(at now: Date) -> Bool {
        guard let since = staleSince else { return true }
        return now.timeIntervalSince(since) < Self.grace
    }

    /// When a stale list must be shown as stale (re-check the UI then), or nil while live.
    public var graceDeadline: Date? {
        staleSince.map { $0.addingTimeInterval(Self.grace) }
    }

    /// Short line for status text, or nil while live.
    public func statusLine(at now: Date) -> String? {
        guard !isLive(at: now), let reason else { return nil }
        switch reason {
        case .disconnected: return "Phone notifications: not live (phone disconnected)"
        case .listenerOff: return "Phone notifications: not live (listener not connected on phone)"
        case .syncFailed: return "Phone notifications: not live (retrying)"
        }
    }

    /// Banner above a stale list, or nil while live. `time` formats the moment it went stale.
    public func banner(at now: Date, time: (Date) -> String) -> String? {
        guard !isLive(at: now), let since = staleSince, let reason else { return nil }
        let asOf = "Showing notifications as of \(time(since))."
        switch reason {
        case .disconnected:
            return "Not live: the phone is disconnected. \(asOf)"
        case .listenerOff:
            return "Not live: Conduit's notification access is not connected on the phone. \(asOf)"
        case .syncFailed:
            return "Not live: couldn't read the phone's notifications; retrying. \(asOf)"
        }
    }
}

/// Splits notifications into alerts and the quiet rows (ongoing or silent) the Mac lists apart and
/// never counts as unread. Both halves are newest first; ties break on key for a stable order.
public enum NotificationSections {
    public static func split<T>(
        _ items: some Sequence<T>,
        isQuiet: (T) -> Bool,
        postTimeMs: (T) -> Int64,
        key: (T) -> String
    ) -> (alerts: [T], quiet: [T]) {
        let sorted = items.sorted {
            let (a, b) = (postTimeMs($0), postTimeMs($1))
            return a != b ? a > b : key($0) < key($1)
        }
        var alerts: [T] = []
        var quiet: [T] = []
        for item in sorted {
            if isQuiet(item) { quiet.append(item) } else { alerts.append(item) }
        }
        return (alerts, quiet)
    }
}
