import Foundation

// Pure bookkeeping for the Files tab (F-57), unit-tested by `swift test`.

/// Pages through one directory listing with a hard ceiling, so a phone that keeps answering
/// `hasMore` (or a folder of millions of entries) cannot grow the Mac's memory without bound.
public struct DirectoryPaging: Sendable {
    /// The Rust VFS refuses listings above this as well (`MAX_DIR_ENTRIES`).
    public static let maxEntries = 100_000

    public private(set) var offset: UInt32 = 0
    public private(set) var total = 0
    /// The listing stopped at `maxEntries` with more on the phone.
    public private(set) var truncated = false

    public init() {}

    /// Records one page; `true` when another page should be fetched.
    public mutating func accept(pageCount: Int, hasMore: Bool) -> Bool {
        total += pageCount
        offset = UInt32(clamping: total)
        guard hasMore, pageCount > 0 else { return false }
        if total >= Self.maxEntries {
            truncated = true
            return false
        }
        return true
    }
}

/// Transfers that overlap (a download while an upload runs) each hold one count; the busy
/// indicator stays on until the last one ends instead of the first.
public struct TransferCounter: Sendable, Equatable {
    public private(set) var active = 0

    public init() {}

    public var isBusy: Bool { active > 0 }

    public mutating func begin() {
        active += 1
    }

    public mutating func end() {
        active = max(0, active - 1)
    }
}

/// A token per started load; only the newest may publish its result (a refresh of the same path
/// must not be overwritten by the slower, older load).
public struct LoadGeneration: Sendable {
    public private(set) var current: UInt64 = 0

    public init() {}

    public mutating func next() -> UInt64 {
        current &+= 1
        return current
    }

    public func isCurrent(_ token: UInt64) -> Bool { token == current }
}

/// How a folder is sorted: folders first, then by the key, equal ones by name (the Linux app's `sort_items`).
public enum FileSort {
    public enum Key: String, CaseIterable, Sendable {
        case name = "Name", size = "Size", date = "Modified"

        /// Of a first click: the newest and the largest are what one looks for.
        public var firstOrder: Order { self == .name ? .ascending : .descending }
    }

    public enum Order: String, Sendable {
        case ascending, descending

        public var reversed: Order { self == .ascending ? .descending : .ascending }
    }

    public static func sorted<Item>(_ items: [Item], by key: Key, _ order: Order, isDir: (Item) -> Bool, name: (Item) -> String,
                                    size: (Item) -> UInt64, date: (Item) -> Int64) -> [Item] {
        func before<Value: Comparable>(_ a: Value, _ b: Value) -> Bool? {
            a == b ? nil : (order == .ascending ? a < b : a > b)
        }
        return items.sorted { a, b in
            if isDir(a) != isDir(b) { return isDir(a) }
            switch key {
            case .name:
                return name(a).localizedStandardCompare(name(b)) == (order == .ascending ? .orderedAscending : .orderedDescending)
            case .size:
                if let answer = before(size(a), size(b)) { return answer }
            case .date:
                if let answer = before(date(a), date(b)) { return answer }
            }
            return name(a).localizedStandardCompare(name(b)) == .orderedAscending
        }
    }
}

/// The pages of a media tab, read as the list is scrolled (the Linux app's `load_more`).
public struct MediaPaging: Sendable {
    public static let pageSize: UInt32 = 200
    public static let maxEntries = 20_000

    public private(set) var isLoading = false
    /// A page brought nothing new: the phone's count is not to be believed.
    private var isExhausted = false

    public init() {}

    /// Where the next page starts; nil when there is none, or one is on its way.
    public mutating func begin(shown: Int, total: UInt32) -> UInt32? {
        guard !isLoading, !isExhausted, shown > 0, shown < Int(total), shown < Self.maxEntries else { return nil }
        isLoading = true
        return UInt32(clamping: shown)
    }

    /// What a page adds. Something new on the phone shifts the pages: no file is listed twice.
    public mutating func accept<Item>(_ page: [Item], shown: [Item], path: (Item) -> String) -> [Item] {
        isLoading = false
        var seen = Set(shown.map(path))
        let new = page.filter { seen.insert(path($0)).inserted }
        if new.isEmpty { isExhausted = true }
        return new
    }

    /// What is listed stays; scrolling asks again.
    public mutating func failed() { isLoading = false }
}

/// What a change of the connection means for the phone's volume in Finder (the Linux app's `on_session`).
public enum MountStep: Equatable, Sendable {
    case none
    /// Eject it unless the phone is back soon: Finder would hang on a server that is gone.
    case ejectSoon
    case keep
    /// A drop had ejected it.
    case mountAgain

    /// `resume`: it was ejected by a drop, not by the user.
    public static func next(isActive: Bool, isMounted: Bool, isEjectPending: Bool, resume: Bool) -> MountStep {
        switch (isActive, isMounted) {
        case (false, true) where !isEjectPending: return .ejectSoon
        case (true, _) where isEjectPending: return .keep
        case (true, false) where resume: return .mountAgain
        default: return .none
        }
    }
}
