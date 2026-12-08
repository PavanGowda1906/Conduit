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
