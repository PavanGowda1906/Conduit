import Foundation

/// Whole-phone file search (`vfs.search`) rules shared by the Files tab and its tests. No I/O.
///
/// The phone walks its storage breadth-first and returns name matches (case-insensitive), so a
/// reply is already "shallow first". The Mac re-orders it by how well the name matches, so typing
/// `invoice` lists `invoice.pdf` before `old-invoices-2019.zip` before deep `…/invoice-cache`.
public enum FileSearch {
    /// Shorter queries filter the open folder only: one character matches most of the phone.
    public static let minimumQueryLength = 2
    /// Matches the phone's cap (`MAX_SEARCH_RESULTS`).
    public static let resultLimit: UInt32 = 500
    /// Typing pause before the phone is asked.
    public static let debounce: Duration = .milliseconds(300)

    /// The query as sent: trimmed, nil when blank.
    public static func normalizedQuery(_ raw: String) -> String? {
        let q = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return q.isEmpty ? nil : q
    }

    /// True when `raw` is long enough to search the whole phone.
    public static func isPhoneQuery(_ raw: String) -> Bool {
        (normalizedQuery(raw)?.count ?? 0) >= minimumQueryLength
    }

    /// 0 exact name, 1 exact name without extension, 2 name prefix, 3 word start (after a space or
    /// one of `-_.()[]`), 4 anywhere; nil when the name does not contain `query`. Case-insensitive.
    public static func matchRank(name: String, query: String) -> Int? {
        let n = name.lowercased()
        let q = query.lowercased()
        guard !q.isEmpty, let first = n.range(of: q) else { return nil }
        if n == q { return 0 }
        let stem = (n as NSString).deletingPathExtension
        if stem == q { return 1 }
        if first.lowerBound == n.startIndex { return 2 }
        var search = n.startIndex..<n.endIndex
        while let r = n.range(of: q, range: search) {
            let before = n[n.index(before: r.lowerBound)]
            if " -_.()[]".contains(before) { return 3 }
            search = r.upperBound..<n.endIndex
            if search.isEmpty { break }
        }
        return 4
    }

    /// Items whose name contains `query`, best match first, then shallower, then by name.
    /// Items that do not match (e.g. results of a previous, longer query) are dropped.
    public static func ranked<T>(_ items: [T], query: String, name: (T) -> String, path: (T) -> String) -> [T] {
        guard let q = normalizedQuery(query) else { return [] }
        let scored: [(item: T, rank: Int, depth: Int, name: String)] = items.compactMap { item in
            let n = name(item)
            guard let rank = matchRank(name: n, query: q) else { return nil }
            return (item, rank, path(item).reduce(0) { $1 == "/" ? $0 + 1 : $0 }, n)
        }
        return scored.sorted { a, b in
            if a.rank != b.rank { return a.rank < b.rank }
            if a.depth != b.depth { return a.depth < b.depth }
            return a.name.localizedStandardCompare(b.name) == .orderedAscending
        }.map(\.item)
    }

    /// Where a result lives, for its row: `Phone storage › DCIM › Camera`.
    public static func locationLabel(forPath path: String) -> String {
        let parts = path.split(separator: "/").dropLast().map(String.init)
        return (["Phone storage"] + parts).joined(separator: " › ")
    }
}

/// Which control the Mirror tab's Torch tile drives.
public enum PhoneTorchRoute: Equatable, Sendable {
    /// The encrypted Wi-Fi H.264 camera holds the lens: its own torch flag.
    case wirelessCamera
    /// The scrcpy camera holds the lens: relaunch with `--camera-torch`.
    case scrcpyCamera
    /// No camera running: the phone's flashlight (`camera.torch`).
    case flashlight
    /// Nothing can drive it right now.
    case unavailable

    public static func choose(wirelessCameraActive: Bool, scrcpyCameraRunning: Bool, tunnelActive: Bool) -> PhoneTorchRoute {
        if wirelessCameraActive { return .wirelessCamera }
        if scrcpyCameraRunning { return .scrcpyCamera }
        return tunnelActive ? .flashlight : .unavailable
    }
}

/// Keeps a lit phone flashlight lit across a brief disconnect (cable pulled, Wi-Fi blip). The
/// phone switches a session's flashlight off when that session ends, which is right when the
/// Mac is gone for good, so the Mac relights it only if it reconnects within `window`.
public struct FlashlightRestore: Sendable {
    public static let window: TimeInterval = 20
    private var until: Date?

    public init() {}

    /// The tunnel dropped; `wasOn` is whether the light was on.
    public mutating func disconnected(wasOn: Bool, at now: Date = Date()) {
        until = wasOn ? now.addingTimeInterval(Self.window) : nil
    }

    /// The tunnel is back: true when the light should be switched on again. One-shot.
    public mutating func reconnected(at now: Date = Date()) -> Bool {
        defer { until = nil }
        guard let until else { return false }
        return now < until
    }

    /// The user switched it themselves (or a camera took the lens): forget the old wish.
    public mutating func cancel() { until = nil }
}
