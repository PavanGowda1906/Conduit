import Foundation

// Small, pure pieces of state bookkeeping for the macOS performance batch (HANDOFF Tasks 11-13,
// senior review R-32, R-36, R-41, R-42). Kept here so the decisions are unit-tested.

/// Only the latest of several overlapping loads may report (R-42). Every `begin()` makes the
/// earlier loads stale, so a replaced load's late failure can never overwrite the new load's
/// state, even when it finishes after the new one cleared the error.
public struct LatestRequest: Sendable, Equatable {
    public private(set) var generation: UInt64 = 0

    public init() {}

    public mutating func begin() -> UInt64 {
        generation &+= 1
        return generation
    }

    /// Makes every outstanding load stale (detach, cancel).
    public mutating func invalidate() {
        generation &+= 1
    }

    public func isCurrent(_ token: UInt64) -> Bool { token == generation }
}

/// A value read from the phone, with the last failure kept beside it instead of replacing it
/// (R-41): a timeout during an automatic refresh must not turn a known "not granted" into "no data".
public struct LastKnown<Value: Equatable>: Equatable {
    public private(set) var value: Value?
    /// Why the latest read failed; nil after a successful read.
    public private(set) var error: String?

    public init(value: Value? = nil) {
        self.value = value
    }

    public mutating func succeeded(_ newValue: Value) {
        value = newValue
        error = nil
    }

    /// Keeps the last good value.
    public mutating func failed(_ message: String) {
        error = message
    }

    /// A different phone (or none): nothing known any more.
    public mutating func reset() {
        value = nil
        error = nil
    }
}

extension LastKnown: Sendable where Value: Sendable {}

/// Runs async jobs one after another, in enqueue order, and can drop everything queued (R-32).
///
/// Replaces the hand-rolled `Task { await previous?.value; ... }` chains: those could not be
/// cancelled, so window actions queued behind a slow phone kept firing after PC Mode stopped.
/// `cancelAll()` finishes the queue: the running job sees `Task.isCancelled`, and every job still
/// waiting is handed `false` through its `onDrop` (so busy flags and completions settle) instead
/// of running. A cancelled queue accepts no more work: make a new one for the next session.
@MainActor
public final class SerialTaskQueue {
    public typealias Job = @MainActor () async -> Void

    private struct Entry {
        let run: Job
        let onDrop: (@MainActor () -> Void)?
    }

    private var pending: [Entry] = []
    private var worker: Task<Void, Never>?
    public private(set) var isCancelled = false

    public init() {}

    /// Jobs waiting behind the running one.
    public var queuedCount: Int { pending.count }
    public var isRunning: Bool { worker != nil }

    /// Queues `job`. `onDrop` runs instead of the job when the queue is cancelled first (or was
    /// already cancelled).
    public func enqueue(_ job: @escaping Job, onDrop: (@MainActor () -> Void)? = nil) {
        guard !isCancelled else {
            onDrop?()
            return
        }
        pending.append(Entry(run: job, onDrop: onDrop))
        guard worker == nil else { return }
        worker = Task { [weak self] in
            await self?.drain()
        }
    }

    private func drain() async {
        while !isCancelled, !pending.isEmpty {
            let entry = pending.removeFirst()
            await entry.run()
        }
        worker = nil
    }

    /// Cancels the running job and drops every queued one (their `onDrop` runs, in order).
    public func cancelAll() {
        isCancelled = true
        worker?.cancel()
        worker = nil
        let dropped = pending
        pending.removeAll()
        for entry in dropped { entry.onDrop?() }
    }

    /// Waits until every job queued so far has run (or was dropped).
    public func waitUntilIdle() async {
        while let current = worker {
            await current.value
            if worker == current { break }
        }
    }
}

/// A start that must report back within a deadline (R-36). PC Mode leaves `.launching` only when
/// scrcpy prints the virtual display's line; with no deadline a missing line left "Starting the
/// virtual display…" on screen forever.
public enum LaunchDeadline {
    /// How long PC Mode waits for scrcpy's `New display` line.
    public static let pcModeDisplay: Duration = .seconds(15)

    /// The deadline fired while still waiting for this launch: report and stop.
    public static func hasExpired(stillLaunching: Bool, launchToken: UInt64, currentToken: UInt64) -> Bool {
        stillLaunching && launchToken == currentToken
    }
}

/// Which telemetry pushes still go through the app-wide store change (HANDOFF Task 11). Battery
/// levels and Now Playing have their own small observable models; only call, ring, theme,
/// snapshots, going offline, and the battery appearing or disappearing reach every observer.
public enum TelemetryRouting {
    public enum Kind: Sendable, Equatable {
        case snapshot, battery, media, player, call, callControls, ring, theme, offline
    }

    public static func needsAppWideChange(_ kind: Kind, batteryPresenceChanged: Bool) -> Bool {
        switch kind {
        case .battery: return batteryPresenceChanged
        case .media, .player: return false
        case .snapshot, .call, .callControls, .ring, .theme, .offline: return true
        }
    }
}

/// The status item's title, its icon, and whether a store change must touch the status menu (Task 11):
/// closed, the menu is rebuilt only when it opens (`menuNeedsUpdate`).
public enum StatusMenuPolicy {
    /// Shown when the icon is missing, and used as the item's accessibility label and tooltip.
    public static func title(connected: Bool) -> String {
        connected ? "Conduit ●" : "Conduit"
    }

    /// Template image in the app's asset catalog: the filled hub while connected, outlined otherwise.
    public static func imageName(connected: Bool) -> String {
        connected ? "MenuBarConnected" : "MenuBarDisconnected"
    }

    public static func rebuildOnStoreChange(menuOpen: Bool) -> Bool { menuOpen }
}

/// A value computed once and kept until invalidated, safe from any thread (R-05: the Mac's Wi-Fi
/// interface names, recomputed only when the network path changes).
public final class ComputedOnce<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var cached: Value?
    private let compute: @Sendable () -> Value
    public private(set) var computeCount = 0

    public init(_ compute: @escaping @Sendable () -> Value) {
        self.compute = compute
    }

    public var value: Value {
        lock.lock()
        defer { lock.unlock() }
        if let cached { return cached }
        let v = compute()
        computeCount += 1
        cached = v
        return v
    }

    public func invalidate() {
        lock.lock()
        cached = nil
        lock.unlock()
    }
}

/// A toast's lifetime rules (R-39): the countdown runs only while not hovered and not held, and a
/// dismissal notifies its owner exactly once until the panel is shown again.
public struct ToastLifetime: Sendable, Equatable {
    public private(set) var isDismissed = false

    public init() {}

    public static func timerMayRun(hovering: Bool, held: Bool) -> Bool { !hovering && !held }

    /// True the first time; later calls (a second click, the timer racing a click) do nothing.
    public mutating func dismiss() -> Bool {
        guard !isDismissed else { return false }
        isDismissed = true
        return true
    }

    public mutating func shown() { isDismissed = false }
}

/// The Workspace's navigation state that outlives its view tree (amendment A2): the section on
/// screen (a reopen starts there), a section asked for before the view exists, and a pending
/// Focus Search.
public struct WorkspaceNavigation<Section: Equatable & Sendable>: Sendable {
    public private(set) var currentSection: Section
    private var pendingSection: Section?
    /// The window whose search field ⌘F asked for.
    public private(set) var pendingFocusSearch: OpenWindows.Window?

    public init(initial: Section) {
        currentSection = initial
    }

    public mutating func request(_ section: Section) { pendingSection = section }

    public mutating func takePendingSection() -> Section? {
        defer { pendingSection = nil }
        return pendingSection
    }

    public mutating func didShow(_ section: Section) { currentSection = section }

    public mutating func requestFocusSearch(in window: OpenWindows.Window) { pendingFocusSearch = window }

    /// True once per request, and only for the window it was meant for.
    public mutating func takeFocusSearch(in window: OpenWindows.Window) -> Bool {
        guard pendingFocusSearch == window else { return false }
        pendingFocusSearch = nil
        return true
    }
}

/// R-40: how long a poll loop waits. Normal cadence while it works; after failures it backs off
/// (doubling, capped) instead of spawning `adb` every interval against a phone that does not answer.
public enum PollBackoff {
    public static let maxDelay: Duration = .seconds(8)

    public static func delay(after failures: Int, interval: Duration) -> Duration {
        guard failures > 0 else { return interval }
        let factor = 1 << min(failures, 3)
        return min(interval * factor, maxDelay)
    }
}

/// R-40: two readers of the same phone state (a periodic poll and a read-back after a change)
/// apply their answers in the order the reads started, so an older answer never overwrites a
/// newer one.
public struct OrderedReads: Sendable {
    private var issued: UInt64 = 0
    private var applied: UInt64 = 0

    public init() {}

    /// Call before the read starts.
    public mutating func begin() -> UInt64 {
        issued &+= 1
        return issued
    }

    /// `true` when the read that got `ticket` is newer than every answer applied so far.
    public mutating func accept(_ ticket: UInt64) -> Bool {
        guard ticket > applied else { return false }
        applied = ticket
        return true
    }
}

/// Runs async operations strictly one after another, in the order they were submitted, whoever
/// submits them; a failed one does not stop the next. Do not submit from inside an operation.
public final class SerialLane: @unchecked Sendable {
    private let lock = NSLock()
    private var last: Task<Void, Never>?

    public init() {}

    public func submit<T: Sendable>(_ operation: @escaping @Sendable () async throws -> T) -> Task<T, Error> {
        lock.lock()
        defer { lock.unlock() }
        let previous = last
        let task = Task<T, Error> {
            await previous?.value
            return try await operation()
        }
        last = Task { _ = await task.result }
        return task
    }
}
