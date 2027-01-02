import AppKit
import ConduitHelpers

/// One batch of file transfers (everything that moved while the transfer pill was up), as the
/// Activity tab shows it. Names and byte counts only.
struct TransferActivity: Equatable {
    struct File: Equatable, Identifiable {
        let id: UInt64
        let name: String
        let toMac: Bool
        var totalBytes: UInt64
        var doneBytes: UInt64
        var state: TransferMonitor.Row.State
        /// The link is away; it goes on when the phone is back.
        var isWaiting = false
    }

    var files: [File]
    /// Aggregate bytes per second, oldest first (the pill's graph, smoothed, trimmed).
    var series: [Double]
    var peak: Double
    let startedAt: Date
    var endedAt: Date?
    /// Set for phone shares: where the files landed, with Open / Show in Finder / Copy.
    var receipt: TransferReceipt?

    var isRunning: Bool { endedAt == nil }
    var isWaiting: Bool {
        let running = files.filter { $0.state == .running }
        return isRunning && !running.isEmpty && running.allSatisfy(\.isWaiting)
    }
    var totalBytes: UInt64 { files.reduce(0) { $0 + $1.totalBytes } }
    var doneBytes: UInt64 { files.reduce(0) { $0 + ($1.state == .done ? $1.totalBytes : $1.doneBytes) } }
    var failedCount: Int { files.filter { $0.state == .failed }.count }
    var toMac: Bool { files.allSatisfy(\.toMac) }
    var toPhone: Bool { files.allSatisfy { !$0.toMac } }
}

/// What the Activity tab lists. Lives in memory only (see `ActivityLog`).
enum ActivityItem {
    case transfer(TransferActivity)
    /// A phone screenshot; `status` is the last Copy / Save result shown on the row.
    case screenshot(ScreenshotInfo, status: String?)
    /// The phone's screen, copied to the Mac's clipboard from here.
    case screenCopy(width: Int, height: Int, bytes: Int)
    case link(URL, incoming: Bool)
    case text(String, incoming: Bool)
    case clipboard(characters: Int, copied: Bool)
}

/// The session's Activity feed. Only the Activity tab observes it (not forwarded into
/// `AppEnvironment.objectWillChange`), so a running transfer's updates re-render nothing else.
@MainActor
final class ActivityStore: ObservableObject {
    @Published private(set) var log = ActivityLog<ActivityItem>(capacity: 200)

    @discardableResult
    func record(_ item: ActivityItem) -> UInt64 {
        log.append(item)
    }

    func update(_ id: UInt64, _ change: (inout ActivityItem) -> Void) {
        log.update(id, change)
    }

    func clear() {
        log.clear()
    }
}
