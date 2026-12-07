import Foundation

// Caches for values the views used to recompute on every render (HANDOFF Task 12): the sorted
// notification sections, the filtered app list and the 819-theme search.

/// Remembers the last result and recomputes only when its key changes. Not thread-safe: use it
/// from one actor (the main actor in the app).
public final class Memoized<Key: Equatable, Value> {
    private var last: (key: Key, value: Value)?
    /// How often `compute` ran (tests).
    public private(set) var computeCount = 0

    public init() {}

    public func value(for key: Key, compute: () -> Value) -> Value {
        if let last, last.key == key { return last.value }
        let value = compute()
        computeCount += 1
        last = (key, value)
        return value
    }

    public func invalidate() {
        last = nil
    }
}

/// A search field's query, applied after typing pauses, so a fast typist filters once instead of
/// once per keystroke.
public enum SearchDebounce {
    public static let interval: Duration = .milliseconds(180)

    /// An emptied field applies at once (clearing should feel instant).
    public static func delay(for query: String) -> Duration {
        query.isEmpty ? .zero : interval
    }

    /// Case- and diacritic-insensitive words of a query.
    public static func terms(_ query: String) -> [String] {
        AppDrawerSearch.terms(query.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// Every term appears in one of `fields`.
    public static func matches(terms: [String], fields: [String]) -> Bool {
        guard !terms.isEmpty else { return true }
        let key = fields.map(AppDrawerSearch.fold).joined(separator: "\n")
        return AppDrawerSearch.matches(terms: terms, key: key)
    }
}

/// What a section last loaded, so revisiting the tab does not reload it (R-43). The key is the
/// session generation plus whatever else the load depends on (the folder for Files).
public struct LoadStamp<Key: Equatable>: Equatable {
    public private(set) var loaded: Key?

    public init() {}

    public func isStale(for key: Key) -> Bool { loaded != key }

    public mutating func markLoaded(_ key: Key) { loaded = key }

    public mutating func invalidate() { loaded = nil }
}

/// Session generation plus a path: the Files listing's load key.
public struct SessionPathKey: Equatable, Sendable {
    public let generation: UInt64
    public let path: String

    public init(generation: UInt64, path: String) {
        self.generation = generation
        self.path = path
    }
}
