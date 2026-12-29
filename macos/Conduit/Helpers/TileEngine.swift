import Foundation

// Pure PC Mode tiling: layout frames in Android display pixels and the bookkeeping that tells an
// applied resize from an ignored one or a user drag. No I/O; `PcModeTilingController` sends the
// frames as one batched `cmd activity task resize` call (G4).

/// The taskbar's tiling layouts, in switcher order. `nil` (no layout) is Floating.
public enum TileLayout: String, CaseIterable, Codable, Sendable {
    case split50
    case split60
    case masterStack
    case grid2x2
    case monocle

    public var title: String {
        switch self {
        case .split50: return "Two, half and half"
        case .split60: return "Two, the left one larger"
        case .masterStack: return "One large, the rest beside it"
        case .grid2x2: return "Four in a square"
        case .monocle: return "One window"
        }
    }

    /// Most windows the layout places. Windows past it are left where they are.
    public var capacity: Int {
        switch self {
        case .split50, .split60: return 2
        case .masterStack: return 1 + TileEngine.maxStack
        case .grid2x2: return 4
        case .monocle: return PhoneShellCommand.maxResizeBatch
        }
    }
}

/// Half-screen snaps from the taskbar's context menu and hotkeys.
public enum TileSnap: Sendable {
    case left
    case right
}

public enum TileEngine {
    /// Windows stacked beside the large one.
    public static let maxStack = 15

    /// 6 dp between tiles: `round(6 * dpi / 160)` px.
    public static func gap(dpi: Int) -> Int {
        Int((6.0 * Double(max(dpi, 0)) / 160.0).rounded())
    }

    /// Frames for the first `count` windows in focus order (master first). Edges are integers that
    /// cover `area` exactly: tiles touch the area's borders and are `gap` px apart, with no seams.
    /// Returns fewer frames than `count` when the layout holds fewer windows (at most
    /// `PhoneShellCommand.maxResizeBatch`), and none for an area too small to split.
    public static func frames(layout: TileLayout, count: Int, area: PixelRect, gap: Int) -> [PixelRect] {
        let n = min(max(count, 0), layout.capacity, PhoneShellCommand.maxResizeBatch)
        guard n > 0 else { return [] }
        let g = max(gap, 0)
        if layout == .monocle { return Array(repeating: area, count: n) }
        if n == 1 { return [area] }
        switch layout {
        case .split50:
            return columns(area, weights: [1, 1], gap: g)
        case .split60:
            return columns(area, weights: [3, 2], gap: g)
        case .masterStack:
            let halves = columns(area, weights: [1, 1], gap: g)
            guard halves.count == 2 else { return [] }
            let stack = rows(halves[1], count: n - 1, gap: g)
            guard stack.count == n - 1 else { return [] }
            return [halves[0]] + stack
        case .grid2x2:
            let halves = columns(area, weights: [1, 1], gap: g)
            guard halves.count == 2 else { return [] }
            if n == 2 { return halves }
            let right = rows(halves[1], count: 2, gap: g)
            guard right.count == 2 else { return [] }
            if n == 3 { return [halves[0]] + right }
            let left = rows(halves[0], count: 2, gap: g)
            guard left.count == 2 else { return [] }
            return [left[0], right[0], left[1], right[1]]
        case .monocle:
            return Array(repeating: area, count: n)
        }
    }

    /// Left or right half of `area`, the same frames as 50/50.
    public static func snap(_ side: TileSnap, area: PixelRect, gap: Int) -> PixelRect? {
        let halves = columns(area, weights: [1, 1], gap: max(gap, 0))
        guard halves.count == 2 else { return nil }
        return side == .left ? halves[0] : halves[1]
    }

    /// A window filling `area` (every edge within `TileTracker.dragThreshold`) counts as maximized.
    public static func isMaximized(_ bounds: PixelRect, area: PixelRect) -> Bool {
        TileTracker.isWithin(bounds, area)
    }

    /// Where Restore Size puts a maximized window with no earlier frame: half the area's width and
    /// 72% of its height, centred (the phone's own default window size).
    public static func restoredFrame(area: PixelRect) -> PixelRect? {
        let w = max(area.width / 2, min(area.width, 480))
        let h = max(area.height * 72 / 100, min(area.height, 480))
        let left = area.left + (area.width - w) / 2
        let top = area.top + (area.height - h) / 2
        return PixelRect(left: left, top: top, right: left + w, bottom: top + h)
    }

    // MARK: Splitting

    private static func columns(_ area: PixelRect, weights: [Int], gap: Int) -> [PixelRect] {
        segments(area.left, area.right, weights: weights, gap: gap).compactMap {
            PixelRect(left: $0.lo, top: area.top, right: $0.hi, bottom: area.bottom)
        }
    }

    private static func rows(_ area: PixelRect, count: Int, gap: Int) -> [PixelRect] {
        segments(area.top, area.bottom, weights: Array(repeating: 1, count: count), gap: gap).compactMap {
            PixelRect(left: area.left, top: $0.lo, right: area.right, bottom: $0.hi)
        }
    }

    /// Splits `[lo, hi)` into `weights.count` non-empty parts `gap` apart. The last part ends at
    /// `hi`. The gap is dropped when the span is too short to keep every part at least 1 px.
    private static func segments(_ lo: Int, _ hi: Int, weights: [Int], gap: Int) -> [(lo: Int, hi: Int)] {
        let k = weights.count
        let total = weights.reduce(0, +)
        guard k > 0, total > 0, weights.allSatisfy({ $0 > 0 }) else { return [] }
        let span = hi - lo
        var g = gap
        if span - g * (k - 1) < total { g = 0 }
        let avail = span - g * (k - 1)
        guard avail >= total else { return [] }
        var out: [(lo: Int, hi: Int)] = []
        var cumulative = 0
        for (i, w) in weights.enumerated() {
            let start = lo + avail * cumulative / total + g * i
            cumulative += w
            let end = lo + avail * cumulative / total + g * i
            out.append((start, end))
        }
        return out
    }
}

/// What `TileTracker.evaluate` found in a poll.
public enum TileTrackerAction: Equatable, Sendable {
    /// The task kept its old bounds: mark it resizeable (`task resizeable <id> 2`) and resend once.
    case makeResizeableAndRetry(Int)
    /// The retry was ignored too: leave the window floating.
    case giveUp(Int)
    /// The window took the target's size but not its position (OriginOS offsets an
    /// orientation-locked app's first resize out of its portrait shape by ~120 px): send the same
    /// frame once more.
    case resend(Int)
    /// A settled window moved or resized by more than `TileTracker.dragThreshold`: the user
    /// dragged it, so tiling switches to Floating.
    case userMovedWindow(Int)
}

/// Resize bookkeeping per task. A batch is recorded once its shell call has completed; only polls
/// that started after that are evaluated, so a poll already in flight never reads as "ignored".
public struct TileTracker: Equatable, Sendable {
    /// px per edge.
    public static let dragThreshold = 8

    public enum State: Equatable, Sendable {
        /// Sent; waiting for a poll that started after `sentAt`.
        case awaiting(target: PixelRect, before: PixelRect, sentAt: Date)
        /// A retry was requested; waits for the resend to be recorded.
        case retryPending(target: PixelRect)
        /// In place (or app-adjusted). Moving it more than the threshold from `baseline` is a drag.
        case settled(baseline: PixelRect)
    }

    private var entries: [Int: State] = [:]
    private var retried: Set<Int> = []
    /// Tasks whose current batch was already resent for landing at the wrong position.
    private var repositioned: Set<Int> = []
    /// Tasks whose resize was ignored twice; tiling leaves them floating.
    public private(set) var givenUp: Set<Int> = []

    public init() {}

    public func state(of taskId: Int) -> State? { entries[taskId] }

    /// `window` with the bounds the tiler last sent for it, when it tracks one (R-38): a raise
    /// that lands between a tile resize and the next poll must not put the old bounds back.
    public func raising(_ window: PhoneTask) -> PhoneTask {
        target(of: window.taskId).map(window.withBounds) ?? window
    }

    /// Where the last batch put `taskId`, while it is tracked.
    public func target(of taskId: Int) -> PixelRect? {
        switch entries[taskId] {
        case .awaiting(let target, _, _), .retryPending(let target): return target
        case .settled(let baseline): return baseline
        case nil: return nil
        }
    }

    /// `sentAt` is when the batch's shell call completed. `before` is the task's bounds in the
    /// poll the batch was built from. `isResend` marks the one resend after `.resend`, so a
    /// second misplacement settles instead of looping.
    public mutating func recordSent(taskId: Int, target: PixelRect, before: PixelRect, sentAt: Date, isResend: Bool = false) {
        entries[taskId] = .awaiting(target: target, before: before, sentAt: sentAt)
        if !isResend { repositioned.remove(taskId) }
    }

    /// Stops tracking `taskId` (a new batch for it is about to be sent). Retry history is kept.
    public mutating func forget(taskId: Int) {
        entries[taskId] = nil
    }

    /// Stops tracking every task (Floating). Retry history is kept for the session.
    public mutating func forgetAll() {
        entries = [:]
    }

    /// The `task resizeable` retry could not be sent (or never completed): leave the window
    /// floating, as if the retry had been ignored, so later layouts skip it.
    public mutating func giveUp(taskId: Int) {
        entries[taskId] = nil
        retried.insert(taskId)
        givenUp.insert(taskId)
    }

    public mutating func evaluate(polled: [PhoneTask], pollStartedAt: Date) -> [TileTrackerAction] {
        var byId: [Int: PhoneTask] = [:]
        for task in polled where byId[task.taskId] == nil { byId[task.taskId] = task }
        var actions: [TileTrackerAction] = []
        for id in entries.keys.sorted() {
            guard let state = entries[id] else { continue }
            guard let task = byId[id] else {
                // The window closed.
                entries[id] = nil
                continue
            }
            switch state {
            case .awaiting(let target, let before, let sentAt):
                guard pollStartedAt >= sentAt else { continue }
                if Self.isWithin(task.bounds, target) {
                    entries[id] = .settled(baseline: task.bounds)
                } else if Self.isWithin(task.bounds, before) {
                    if retried.contains(id) {
                        entries[id] = nil
                        givenUp.insert(id)
                        actions.append(.giveUp(id))
                    } else {
                        retried.insert(id)
                        entries[id] = .retryPending(target: target)
                        actions.append(.makeResizeableAndRetry(id))
                    }
                } else if Self.hasSameSize(task.bounds, target) && !repositioned.contains(id) {
                    repositioned.insert(id)
                    entries[id] = .retryPending(target: target)
                    actions.append(.resend(id))
                } else {
                    // The app enforced its own size (for example a minimum width): not a drag.
                    entries[id] = .settled(baseline: task.bounds)
                }
            case .retryPending:
                continue
            case .settled(let baseline):
                if !Self.isWithin(task.bounds, baseline) {
                    entries[id] = nil
                    actions.append(.userMovedWindow(id))
                }
            }
        }
        return actions
    }

    /// Every edge within `threshold` px.
    public static func isWithin(_ a: PixelRect, _ b: PixelRect, threshold: Int = dragThreshold) -> Bool {
        abs(a.left - b.left) <= threshold && abs(a.top - b.top) <= threshold
            && abs(a.right - b.right) <= threshold && abs(a.bottom - b.bottom) <= threshold
    }

    /// Width and height each within `threshold` px.
    public static func hasSameSize(_ a: PixelRect, _ b: PixelRect, threshold: Int = dragThreshold) -> Bool {
        abs(a.width - b.width) <= threshold && abs(a.height - b.height) <= threshold
    }
}
