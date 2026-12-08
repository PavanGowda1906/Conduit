import Foundation
import ConduitHelpers

/// PC Mode tiling: turns a layout choice into one batched `task resize` call, re-tiles when windows
/// open or close (Auto-Tile), retries an ignored resize once after `task resizeable <id> 2`, and
/// drops to Floating when the user drags a tiled window. All shell work goes through
/// `PcModeController`, off the main actor.
@MainActor
final class PcModeTilingController {
    static let autoTileKey = DefaultsKey.pcModeAutoTile.rawValue
    /// How long a taskbar focus counts before a poll confirms it.
    private static let pendingFocusLifetime: TimeInterval = 3

    /// `nil` is Floating.
    private(set) var layout: TileLayout?
    /// Re-tile when a window opens or closes while a layout is active.
    var autoTile: Bool {
        didSet {
            guard autoTile != oldValue else { return }
            UserDefaults.standard.set(autoTile, forKey: Self.autoTileKey)
            onChange?()
        }
    }
    var onChange: (() -> Void)?

    private let pcMode: PcModeController
    private var tracker = TileTracker()
    /// Latest polled windows, top first.
    private var windows: [PhoneTask] = []
    private var knownIds: Set<Int> = []
    /// Windows that were visible in the latest poll; minimized ones (and all of them after Home)
    /// are not, and layouts skip them.
    private var visibleIds: Set<Int> = []
    private var hasPolled = false
    /// Windows the active layout placed, master first.
    private var tiledIds: [Int] = []
    /// A focus the taskbar asked for that the phone has not reported yet.
    private var pendingFocus: (taskId: Int, until: Date)?
    /// `task resizeable` retries not yet resent; past the deadline the window is given up.
    private var retryDeadlines: [Int: Date] = [:]
    private static let retryLifetime: TimeInterval = 6
    /// Frames windows had before Maximize, for Restore Size.
    private var restoreFrames: [Int: PixelRect] = [:]

    private struct Entry {
        let taskId: Int
        let target: PixelRect
        let before: PixelRect
        /// The one resend after the window landed at the wrong position.
        var isResend = false
    }

    private var inFlight = false
    private var queued: [Entry] = []
    /// Bumped by `reset()`, so a batch from an ended session is never recorded.
    private var generation = 0

    init(pcMode: PcModeController) {
        self.pcMode = pcMode
        autoTile = UserDefaults.standard.object(forKey: Self.autoTileKey) as? Bool ?? true
    }

    // MARK: Layouts

    /// Tiles the current windows in focus order: `master` (or the focused window) gets the first
    /// slot. Sends one batched resize.
    func apply(_ layout: TileLayout, master: Int? = nil) {
        guard let area = area() else { return }
        self.layout = layout
        let ordered = orderedWindows(master: master)
        let frames = TileEngine.frames(layout: layout, count: ordered.count, area: area, gap: gap())
        let entries = zip(ordered, frames).map { Entry(taskId: $0.taskId, target: $1, before: $0.bounds) }
        tiledIds = entries.map(\.taskId)
        // Windows outside the layout are no longer watched for drags.
        for id in Set(windows.map(\.taskId)).subtracting(tiledIds) { tracker.forget(taskId: id) }
        send(entries, replacingQueue: true)
        onChange?()
    }

    /// Clicking the active layout again turns tiling off.
    func toggle(_ layout: TileLayout) {
        if self.layout == layout { setFloating() } else { apply(layout) }
    }

    func setFloating() {
        queued = []
        tracker.forgetAll()
        guard layout != nil || !tiledIds.isEmpty else { return }
        layout = nil
        tiledIds = []
        onChange?()
    }

    /// Floating, with `window` moved to the left or right half.
    func snap(_ side: TileSnap, window: PhoneTask) {
        guard let area = area(), let frame = TileEngine.snap(side, area: area, gap: gap()) else { return }
        setFloating()
        send([Entry(taskId: window.taskId, target: frame, before: window.bounds)], replacingQueue: false)
    }

    /// `window` fills the display (when it already does, nothing changes).
    func isMaximized(_ window: PhoneTask) -> Bool {
        guard let area = area() else { return false }
        return TileEngine.isMaximized(window.bounds, area: area)
    }

    /// Floating, with `window` filling the display. Restore Size puts it back.
    func maximize(window: PhoneTask) {
        guard let area = area(), !TileEngine.isMaximized(window.bounds, area: area) else { return }
        restoreFrames[window.taskId] = window.bounds
        setFloating()
        send([Entry(taskId: window.taskId, target: area, before: window.bounds)], replacingQueue: false)
    }

    /// Floating, with a maximized `window` back at its frame from before Maximize (or the phone's
    /// default window size, centred).
    func restoreSize(window: PhoneTask) {
        guard let area = area() else { return }
        let saved = restoreFrames.removeValue(forKey: window.taskId)
            .flatMap { TileEngine.isMaximized($0, area: area) ? nil : $0 }
        guard let frame = saved ?? TileEngine.restoredFrame(area: area) else { return }
        setFloating()
        send([Entry(taskId: window.taskId, target: frame, before: window.bounds)], replacingQueue: false)
    }

    func toggleMaximize(window: PhoneTask) {
        if isMaximized(window) { restoreSize(window: window) } else { maximize(window: window) }
    }

    /// Focuses `window` and fills the display with every window, that one on top.
    func monocle(window: PhoneTask) {
        noteFocused(taskId: window.taskId)
        pcMode.focus(window)
        apply(.monocle, master: window.taskId)
    }

    /// Where a window opened from the taskbar should appear: the master slot of the active layout
    /// (Auto-Tile then moves the others), or `nil` for the phone's cascade. Also `nil` with
    /// Auto-Tile off, because nothing would move the window covering the master.
    func slotForNewWindow() -> PixelRect? {
        guard let layout, autoTile, let area = area() else { return nil }
        let count = windows.filter { $0.isVisible && !tracker.givenUp.contains($0.taskId) }.count + 1
        return TileEngine.frames(layout: layout, count: count, area: area, gap: gap()).first
    }

    /// The taskbar focused `taskId`: it takes the master slot of the next layout until a poll
    /// reports the phone's focus.
    /// The window as a raise should send it (R-38): at the pending tile target when there is one.
    func raising(_ window: PhoneTask) -> PhoneTask {
        tracker.raising(window)
    }

    func noteFocused(taskId: Int) {
        pendingFocus = (taskId, Date().addingTimeInterval(Self.pendingFocusLifetime))
    }

    /// The session ended: forget everything.
    func reset() {
        generation += 1
        let hadLayout = layout != nil
        layout = nil
        tracker = TileTracker()
        windows = []
        knownIds = []
        visibleIds = []
        hasPolled = false
        tiledIds = []
        pendingFocus = nil
        retryDeadlines = [:]
        restoreFrames = [:]
        inFlight = false
        queued = []
        if hadLayout { onChange?() }
    }

    // MARK: Polls

    /// Every poll of the PC Mode display (from `PcModeController.onWindowsChanged`).
    func windowsChanged(_ polled: [PhoneTask], pollStartedAt: Date) {
        guard pcMode.display != nil else { return }
        let previousVisible = visibleIds
        let firstPoll = !hasPolled
        hasPolled = true
        windows = polled
        knownIds = Set(polled.map(\.taskId))
        visibleIds = Set(polled.filter(\.isVisible).map(\.taskId))
        restoreFrames = restoreFrames.filter { knownIds.contains($0.key) }
        if let pending = pendingFocus,
           pending.until < Date() || !knownIds.contains(pending.taskId)
            || TaskbarItems.focusedWindow(in: polled)?.taskId == pending.taskId {
            pendingFocus = nil
        }

        for action in tracker.evaluate(polled: polled, pollStartedAt: pollStartedAt) {
            switch action {
            case .makeResizeableAndRetry(let id):
                retry(taskId: id)
            case .resend(let id):
                resend(taskId: id)
            case .giveUp:
                // Stays floating; later layouts skip it.
                break
            case .userMovedWindow:
                setFloating()
            }
        }
        expireRetries()

        guard let layout, autoTile, !firstPoll else { return }
        // A window that opened or came back from minimized takes the master slot; one that closed
        // or was minimized leaves its slot to the others.
        if let appeared = polled.first(where: { $0.isVisible && !previousVisible.contains($0.taskId)
            && !tracker.givenUp.contains($0.taskId) }) {
            apply(layout, master: appeared.taskId)
        } else if tiledIds.contains(where: { !visibleIds.contains($0) }) {
            apply(layout)
        }
    }

    // MARK: Sending

    /// One batch at a time, so each batch's completion time is known. A newer layout replaces a
    /// queued one; a retry or snap joins it.
    private func send(_ entries: [Entry], replacingQueue: Bool) {
        guard !entries.isEmpty else { return }
        if inFlight {
            if replacingQueue {
                queued = entries
            } else {
                let ids = Set(entries.map(\.taskId))
                queued = queued.filter { !ids.contains($0.taskId) } + entries
            }
            return
        }
        inFlight = true
        for e in entries { tracker.forget(taskId: e.taskId) }
        let generation = self.generation
        pcMode.resize(entries.map { (taskId: $0.taskId, bounds: $0.target) }) { [weak self] ok in
            guard let self, self.generation == generation else { return }
            let finishedAt = Date()
            if ok {
                for e in entries {
                    self.tracker.recordSent(taskId: e.taskId, target: e.target, before: e.before, sentAt: finishedAt,
                                            isResend: e.isResend)
                }
            }
            self.inFlight = false
            let next = self.queued
            self.queued = []
            self.send(next, replacingQueue: true)
        }
    }

    /// The task kept its bounds: mark it resizeable, then resend its frame once (unless tiling
    /// was turned off or re-laid out meanwhile). A retry that can't be sent, or isn't resent within
    /// `retryLifetime`, gives the window up (it stays floating) instead of leaving it stuck.
    private func retry(taskId: Int) {
        guard case .retryPending(let target) = tracker.state(of: taskId),
              let window = windows.first(where: { $0.taskId == taskId }) else { return }
        retryDeadlines[taskId] = Date().addingTimeInterval(Self.retryLifetime)
        let generation = self.generation
        pcMode.makeResizeable(taskId: taskId) { [weak self] ok in
            guard let self, self.generation == generation,
                  self.tracker.state(of: taskId) == .retryPending(target: target) else { return }
            self.retryDeadlines[taskId] = nil
            guard ok else {
                self.tracker.giveUp(taskId: taskId)
                return
            }
            self.send([Entry(taskId: taskId, target: target, before: window.bounds)], replacingQueue: false)
        }
    }

    /// The window took the frame's size at another position: send the same frame once more.
    private func resend(taskId: Int) {
        guard case .retryPending(let target) = tracker.state(of: taskId),
              let window = windows.first(where: { $0.taskId == taskId }) else { return }
        send([Entry(taskId: taskId, target: target, before: window.bounds, isResend: true)], replacingQueue: false)
    }

    private func expireRetries() {
        guard !retryDeadlines.isEmpty else { return }
        let now = Date()
        for (id, deadline) in retryDeadlines where deadline < now || !knownIds.contains(id) {
            retryDeadlines[id] = nil
            if case .retryPending = tracker.state(of: id) { tracker.giveUp(taskId: id) }
        }
    }

    // MARK: Geometry

    /// The whole display (G5: tiles use 100% of it).
    private func area() -> PixelRect? {
        guard let d = pcMode.display else { return nil }
        return PixelRect(left: 0, top: 0, right: d.width, bottom: d.height)
    }

    private func gap() -> Int {
        TileEngine.gap(dpi: pcMode.display?.dpi ?? 160)
    }

    /// Visible windows in focus order, without the ones whose resize was ignored twice. Minimized
    /// windows keep no slot.
    private func orderedWindows(master: Int?) -> [PhoneTask] {
        // The window being focused counts as visible: the phone has not reported its restore yet.
        let focusing = master ?? pendingFocus?.taskId
        var list = windows.filter { ($0.isVisible || $0.taskId == focusing) && !tracker.givenUp.contains($0.taskId) }
        let first = master ?? pendingFocus?.taskId ?? TaskbarItems.focusedWindow(in: list)?.taskId
        if let first, let i = list.firstIndex(where: { $0.taskId == first }) {
            list.insert(list.remove(at: i), at: 0)
        }
        return list
    }
}
