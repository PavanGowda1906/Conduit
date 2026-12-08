import Foundation

/// Bounded, append-only history of things that happened between the Mac and the phone (file
/// transfers, screenshots, handoffs). Oldest first, so the newest entry is last. Memory only:
/// the app never writes it to disk, because entries can carry shared text and links.
public struct ActivityLog<Payload> {
    public struct Entry: Identifiable {
        public let id: UInt64
        public let date: Date
        public var payload: Payload
    }

    public private(set) var entries: [Entry] = []
    public let capacity: Int
    private var nextId: UInt64 = 1

    public init(capacity: Int = 200) {
        self.capacity = max(1, capacity)
    }

    /// Adds `payload` as the newest entry, dropping the oldest past `capacity`. Returns its id.
    @discardableResult
    public mutating func append(_ payload: Payload, at date: Date = Date()) -> UInt64 {
        let id = nextId
        nextId += 1
        entries.append(Entry(id: id, date: date, payload: payload))
        if entries.count > capacity { entries.removeFirst(entries.count - capacity) }
        return id
    }

    /// Changes an entry in place (a transfer that progressed, a copy that finished). Returns
    /// false when the entry has already rolled off.
    @discardableResult
    public mutating func update(_ id: UInt64, _ change: (inout Payload) -> Void) -> Bool {
        // Recent entries change most: search from the end.
        guard let index = entries.lastIndex(where: { $0.id == id }) else { return false }
        change(&entries[index].payload)
        return true
    }

    public func entry(_ id: UInt64) -> Entry? {
        entries.last { $0.id == id }
    }

    public mutating func clear() {
        entries.removeAll()
    }

    /// "Just now", "5 min ago", "2 h ago", then "Yesterday" or a short date.
    public static func ago(_ date: Date, now: Date = Date(), calendar: Calendar = .current) -> String {
        let seconds = max(0, now.timeIntervalSince(date))
        if seconds < 60 { return "Just now" }
        if seconds < 3600 { return "\(Int(seconds / 60)) min ago" }
        if calendar.isDate(date, inSameDayAs: now) { return "\(Int(seconds / 3600)) h ago" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
           calendar.isDate(date, inSameDayAs: yesterday) {
            return "Yesterday"
        }
        let f = DateFormatter()
        f.calendar = calendar
        f.timeZone = calendar.timeZone
        f.setLocalizedDateFormatFromTemplate("MMMd")
        return f.string(from: date)
    }
}
