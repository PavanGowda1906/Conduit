import AppKit
import ConduitHelpers
import SwiftUI

/// Result of a phone -> Mac file share, shown in the transfer pill with its actions (instead of
/// a separate toast). File names only, never contents.
struct TransferReceipt: Equatable {
    let files: [URL]
    let total: Int
    let failure: String?
    let canOpen: Bool

    var failed: Bool { files.isEmpty }

    var title: String {
        if files.isEmpty { return "Couldn't receive from phone" }
        return (failure == nil ? "Saved to " : "Partly saved to ") + place
    }

    var place: String { files.first.map(HandoffDestination.place(of:)) ?? "" }

    var detail: String {
        if files.isEmpty { return failure ?? "Transfer failed" }
        if let failure { return "\(files.count) of \(total) saved. \(failure)" }
        return files.count == 1 ? files[0].lastPathComponent : "\(files.count) files"
    }

    /// The detail line is a file name (blurred under Privacy Blur).
    var detailIsName: Bool { files.count == 1 && failure == nil }

    /// Two shares that landed in the same batch: one result covering both.
    func merged(with next: TransferReceipt) -> TransferReceipt {
        TransferReceipt(files: files + next.files, total: total + next.total,
                        failure: next.failure ?? failure, canOpen: canOpen && next.canOpen)
    }
}

/// Polls the Rust core's transfer registry (running transfers plus ones that ended in the last
/// few seconds, with how they ended) and turns it into progress rows and a rolling throughput
/// series. Polls 4x a second while anything is listed, once a second while idle and connected,
/// and not at all while idle and disconnected. Names and byte counts only.
@MainActor
final class TransferMonitor: ObservableObject {
    struct Row: Identifiable, Equatable {
        enum State: Equatable { case running, done, failed }
        let snapshot: TransferSnapshot
        let state: State
        var id: UInt64 { snapshot.id }
    }

    @Published private(set) var rows: [Row] = []
    @Published private(set) var meter = TransferRateMeter(capacity: 120)
    /// The user closed the panel: stay hidden until the current batch ends.
    @Published var dismissed = false { didSet { publishVisibility() } }
    /// Mirrors the Files view's Privacy Blur: blur file names in the floating panel too.
    @Published var privacyBlur = false
    /// The last phone share's outcome, with Open / Show in Finder / Copy; expires on its own.
    @Published private(set) var receipt: TransferReceipt?
    /// The pointer rests on the panel: keep the receipt until it leaves.
    var holdReceipt = false

    /// Fires when the panel should appear (`true`) or go away (`false`).
    var onVisibleChange: ((Bool) -> Void)?
    /// The Activity tab's feed: each batch (rows up until they all end) is one entry there.
    weak var activity: ActivityStore?
    /// The Files page's copies: these can be cancelled here too.
    weak var jobs: FileJobs?
    private var batch: TransferActivity?
    private var batchId: UInt64?
    /// A share's result that arrived before its rows were polled (small files finish between
    /// idle polls): the batch that opens next adopts it, so the share stays one entry.
    private var pendingReceipt: TransferReceipt?
    private var pendingReceiptTimeout: Task<Void, Never>?
    private static let pendingReceiptWait: UInt64 = 2_000_000_000

    private var client: ConduitClient?
    private var connected = false
    private var loop: Task<Void, Never>?
    private var shownVisible = false
    private var receiptExpiry: Task<Void, Never>?
    private static let receiptSeconds: UInt64 = 12

    private static let fastPoll: UInt64 = 250_000_000
    private static let idlePoll: UInt64 = 1_000_000_000

    var running: [TransferSnapshot] { rows.filter { $0.state == .running }.map(\.snapshot) }

    func attach(_ client: ConduitClient) {
        self.client = client
        // A new client numbers its transfers from 1 again: never merge them into an old batch.
        endBatch()
        restart()
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        loop?.cancel()
        loop = nil
        client = nil
        clearReceipt()
        // Nothing polls any more: clear the rows so the panel doesn't stick on screen.
        apply([], now: ProcessInfo.processInfo.systemUptime)
    }

    /// Shows how a phone share ended. Shown even if the user hid the progress: it is the result.
    func showReceipt(_ r: TransferReceipt) {
        attachToBatch(r)
        receiptExpiry?.cancel()
        // A second share finishing while the first result is still up: show both.
        receipt = receipt.map { $0.merged(with: r) } ?? r
        if dismissed { dismissed = false }
        publishVisibility()
        receiptExpiry = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.receiptSeconds * 1_000_000_000)
            while !Task.isCancelled, self?.holdReceipt == true {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
            guard !Task.isCancelled else { return }
            self?.clearReceipt()
        }
    }

    func clearReceipt() {
        receiptExpiry?.cancel()
        receiptExpiry = nil
        guard receipt != nil else { return }
        receipt = nil
        if rows.isEmpty && dismissed { dismissed = false }
        publishVisibility()
    }

    /// The ✕: hide now, and drop the receipt.
    func close() {
        dismissed = true
        clearReceipt()
    }

    func connectionChanged(active: Bool) {
        guard active != connected else { return }
        connected = active
        restart()
    }

    private func restart() {
        loop?.cancel()
        guard client != nil else { return }
        loop = Task { [weak self] in await self?.run() }
    }

    private func run() async {
        while !Task.isCancelled {
            guard let client else { return }
            let items = await Task.detached(priority: .utility) { client.vfsActiveTransfers() }.value
            if Task.isCancelled { return }
            apply(items, now: ProcessInfo.processInfo.systemUptime)
            let busy = !rows.isEmpty
            if !busy && !connected { return }
            try? await Task.sleep(nanoseconds: busy ? Self.fastPoll : Self.idlePoll)
        }
    }

    private func apply(_ items: [ActiveTransferItem], now: TimeInterval) {
        // Idle: touch nothing, so the hidden panel never re-renders.
        guard !(items.isEmpty && rows.isEmpty) else { return }
        let newRows = items.map { item in
            Row(
                snapshot: TransferSnapshot(id: item.id, name: item.name, toMac: item.direction == .toMac,
                                           totalBytes: item.totalBytes, doneBytes: item.doneBytes, isWaiting: item.waiting),
                state: Self.state(item.state)
            )
        }
        if rows.isEmpty && !newRows.isEmpty { meter.reset() }
        // Ended rows still count: a file that finished between two polls adds its last bytes.
        meter.record(newRows.map(\.snapshot), at: now)
        // Running first, then the ones that just ended.
        let ordered = newRows.filter { $0.state == .running } + newRows.filter { $0.state != .running }
        if ordered != rows { rows = ordered }
        if rows.isEmpty && receipt == nil && dismissed { dismissed = false }
        publishVisibility()
        trackBatch(ordered)
    }

    // MARK: Activity feed

    private func trackBatch(_ current: [Row]) {
        guard let activity else { return }
        guard !current.isEmpty else { return endBatch() }
        var b = batch ?? TransferActivity(files: [], series: [], peak: 0, startedAt: Date())
        if batch == nil, let parked = pendingReceipt {
            b.receipt = parked
            pendingReceipt = nil
            pendingReceiptTimeout?.cancel()
        }
        for row in current {
            let s = row.snapshot
            let file = TransferActivity.File(id: s.id, name: s.name, toMac: s.toMac, totalBytes: s.totalBytes,
                                             doneBytes: s.doneBytes, state: row.state, isWaiting: s.isWaiting)
            if let i = b.files.firstIndex(where: { $0.id == s.id }) { b.files[i] = file } else { b.files.append(file) }
        }
        let smooth = TransferSpeedGraph.smoothed(meter.series)
        b.series = Array(smooth.suffix(60))
        b.peak = max(b.peak, smooth.max() ?? 0)
        guard b != batch else { return }
        batch = b
        if let batchId {
            activity.update(batchId) { $0 = .transfer(b) }
        } else {
            batchId = activity.record(.transfer(b))
        }
    }

    private func endBatch() {
        defer { batch = nil; batchId = nil }
        guard var b = batch, let batchId else { return }
        b.endedAt = Date()
        // Rows that vanished mid-way (the client went away) did not make it.
        for i in b.files.indices where b.files[i].state == .running { b.files[i].state = .failed }
        activity?.update(batchId) { $0 = .transfer(b) }
    }

    /// A phone share's result belongs to the batch that carried its files; one entry, not two.
    private func attachToBatch(_ r: TransferReceipt) {
        guard let activity else { return }
        if var b = batch, let batchId {
            b.receipt = b.receipt.map { $0.merged(with: r) } ?? r
            batch = b
            activity.update(batchId) { $0 = .transfer(b) }
            return
        }
        // Its rows are still to be polled (they linger 4 s, the idle poll is 1 s): poll now, and
        // let the batch that opens adopt the result. Only if none does is it recorded alone.
        pendingReceipt = pendingReceipt.map { $0.merged(with: r) } ?? r
        pendingReceiptTimeout?.cancel()
        pendingReceiptTimeout = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.pendingReceiptWait)
            guard !Task.isCancelled, let self, let parked = self.pendingReceipt else { return }
            self.pendingReceipt = nil
            self.recordAlone(parked)
        }
        if client != nil { restart() }
    }

    private func recordAlone(_ r: TransferReceipt) {
        guard let activity else { return }
        let files = r.files.enumerated().map { i, url in
            TransferActivity.File(id: UInt64(i), name: url.lastPathComponent, toMac: true, totalBytes: 0,
                                  doneBytes: 0, state: .done)
        }
        activity.record(.transfer(TransferActivity(files: files, series: [], peak: 0, startedAt: Date(),
                                                   endedAt: Date(), receipt: r)))
    }

    private static func state(_ s: TransferState) -> Row.State {
        switch s {
        case .running: return .running
        case .done: return .done
        case .failed: return .failed
        }
    }

    private func publishVisibility() {
        let visible = (!rows.isEmpty || receipt != nil) && !dismissed
        guard visible != shownVisible else { return }
        shownVisible = visible
        onVisibleChange?(visible)
    }
}

// MARK: - View

struct TransferActivityView: View {
    @ObservedObject var monitor: TransferMonitor
    @ObservedObject private var theme = PixelThemeStore.shared
    @ObservedObject private var look = LookStore.shared
    var onClose: () -> Void

    private static let maxRows = 4

    var body: some View {
        let palette = look.panelPalette(theme.currentAppKitPalette)
        let running = monitor.running
        let receipt = running.isEmpty ? monitor.receipt : nil
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                PixelIcon(running.isEmpty ? (receipt?.failed == true ? "error" : "check_circle") : "sync_alt",
                          size: 18, isFilled: true)
                    .foregroundStyle(receipt?.failed == true ? palette.error : palette.primary)
                    .frame(width: 30, height: 30)
                    .background(Circle().fill(palette.surfaceContainerLow))
                VStack(alignment: .leading, spacing: 1) {
                    Text(receipt?.title ?? title(running: running.count))
                        .font(PixelTypography.labelLarge)
                        .foregroundStyle(palette.onSurface)
                    Text(subtitle(running))
                        .font(PixelTypography.numeric(11, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                }
                Spacer(minLength: 8)
                Button(action: onClose) {
                    PixelIcon("close", size: 16)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(width: 26, height: 26)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .help("Hide until these transfers finish")
                .accessibilityLabel("Hide until these transfers finish")
            }

            if !running.isEmpty || (monitor.meter.series.max() ?? 0) > 1 {
                TransferSpeedGraph(series: monitor.meter.series, capacity: monitor.meter.capacity, palette: palette)
                    .frame(height: 64)
            }

            VStack(spacing: 10) {
                ForEach(monitor.rows.prefix(Self.maxRows)) { row in
                    TransferRowView(row: row, meter: monitor.meter, palette: palette, blurName: monitor.privacyBlur, jobs: monitor.jobs)
                }
                if monitor.rows.count > Self.maxRows {
                    Text("+\(monitor.rows.count - Self.maxRows) more")
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            if let receipt, !receipt.files.isEmpty {
                TransferReceiptActions(receipt: receipt, palette: palette) { monitor.close() }
            }
        }
        .padding(16)
        .frame(width: 380)
        .environment(\.pixelPalette, palette)
    }

    private func title(running: Int) -> String {
        switch running {
        case 0: return "Transfer finished"
        case 1: return "Transferring 1 file"
        default: return "Transferring \(running) files"
        }
    }

    private func subtitle(_ running: [TransferSnapshot]) -> String {
        if running.isEmpty, let receipt = monitor.receipt, !receipt.detailIsName { return receipt.detail }
        guard !running.isEmpty else {
            let peak = TransferSpeedGraph.smoothed(monitor.meter.series).max() ?? 0
            let n = monitor.rows.count
            return peak > 1 ? "Peak \(TransferRateMeter.formatRate(peak))" : (n == 1 ? "1 file" : "\(n) files")
        }
        if running.allSatisfy(\.isWaiting) { return "Waiting for the phone…" }
        let done = running.reduce(UInt64(0)) { $0 + $1.doneBytes }
        let total = running.reduce(UInt64(0)) { $0 + $1.totalBytes }
        return "\(TransferRateMeter.formatRate(monitor.meter.currentSpeed)) · "
            + "\(FormatHelpers.formatBytes(done)) of \(FormatHelpers.formatBytes(total))"
    }
}

/// Rolling throughput graph: newest sample at the right edge, scaled to the window's peak.
struct TransferSpeedGraph: View {
    let series: [Double]
    let capacity: Int
    let palette: PixelPalette

    var body: some View {
        Canvas { context, size in
            let rect = CGRect(origin: .zero, size: size)
            context.fill(Path(roundedRect: rect, cornerRadius: 14), with: .color(palette.surfaceContainerLow))
            // Quarter grid lines.
            for i in 1...3 {
                let y = size.height * CGFloat(i) / 4
                var line = Path()
                line.move(to: CGPoint(x: 10, y: y))
                line.addLine(to: CGPoint(x: size.width - 10, y: y))
                context.stroke(line, with: .color(palette.outlineVariant.opacity(0.5)), lineWidth: 0.5)
            }
            // Polls land on chunk boundaries, so single samples jitter; draw a 3-sample average.
            let series = Self.smoothed(series)
            guard series.count >= 2 else { return }
            let peak = max(series.max() ?? 0, 1)
            let inset: CGFloat = 6
            let plotHeight = size.height - inset * 2
            let step = size.width / CGFloat(max(capacity - 1, 1))
            let startX = size.width - step * CGFloat(series.count - 1)
            let points = series.enumerated().map { i, v in
                CGPoint(x: startX + step * CGFloat(i), y: inset + plotHeight * (1 - CGFloat(v / peak)))
            }
            var line = Path()
            line.addLines(points)
            var area = line
            area.addLine(to: CGPoint(x: points[points.count - 1].x, y: size.height))
            area.addLine(to: CGPoint(x: points[0].x, y: size.height))
            area.closeSubpath()
            context.clip(to: Path(roundedRect: rect, cornerRadius: 14))
            context.fill(area, with: .linearGradient(
                Gradient(colors: [palette.primary.opacity(0.35), palette.primary.opacity(0.02)]),
                startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)
            ))
            context.stroke(line, with: .color(palette.primary),
                           style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
        }
        .overlay(alignment: .topLeading) {
            if series.count >= 2 {
                Text(TransferRateMeter.formatRate(Self.smoothed(series).max() ?? 0))
                    .font(PixelTypography.numeric(10, weight: .medium))
                    .foregroundStyle(palette.onSurfaceVariant)
                    .padding(.horizontal, 10)
                    .padding(.top, 6)
            }
        }
        .accessibilityLabel("Transfer speed graph")
        .accessibilityValue(TransferRateMeter.formatRate(series.last ?? 0))
    }
}

extension TransferSpeedGraph {
    static func smoothed(_ values: [Double]) -> [Double] {
        values.indices.map { i in
            let window = values[max(0, i - 2)...i]
            return window.reduce(0, +) / Double(window.count)
        }
    }
}

struct TransferRowView: View {
    let row: TransferMonitor.Row
    let meter: TransferRateMeter
    let palette: PixelPalette
    let blurName: Bool
    var jobs: FileJobs?

    private var wasCancelled: Bool {
        row.state == .failed && jobs?.wasCancelled(row.snapshot.name, toPhone: !row.snapshot.toMac) == true
    }

    var body: some View {
        let s = row.snapshot
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                PixelIcon(s.toMac ? "arrow_downward" : "arrow_upward", size: 14)
                    .foregroundStyle(palette.primary)
                Text(s.name.isEmpty ? "File" : s.name)
                    .font(PixelTypography.labelMedium)
                    .foregroundStyle(palette.onSurface)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .blur(radius: blurName ? 6 : 0)
                Spacer(minLength: 6)
                Text(trailing)
                    .font(PixelTypography.numeric(11, weight: .semibold))
                    .foregroundStyle(row.state == .failed && !wasCancelled ? palette.error : palette.onSurfaceVariant)
            }
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule().fill(palette.surfaceContainerHighest)
                    Capsule()
                        .fill(wasCancelled ? palette.outline : row.state == .failed ? palette.error : palette.primary)
                        .frame(width: max(6, geo.size.width * CGFloat(row.state == .done ? 1 : s.fraction)))
                        .animation(.linear(duration: 0.25), value: s.doneBytes)
                }
            }
            .frame(height: 6)
            HStack(spacing: 8) {
                Text(caption)
                    .font(PixelTypography.numeric(10, weight: .regular))
                    .foregroundStyle(palette.onSurfaceVariant)
                if row.state == .running, let job = jobs?.job(copying: s.name, toPhone: !s.toMac) {
                    Spacer(minLength: 0)
                    Button("Cancel") { jobs?.cancel(job) }
                        .buttonStyle(.plain)
                        .font(PixelTypography.labelSmall)
                        .foregroundStyle(palette.primary)
                        .help("Stop this copy, with everything that belongs to it")
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var trailing: String {
        switch row.state {
        case .done: return "Done"
        case .failed: return wasCancelled ? "Cancelled" : "Failed"
        case .running: return "\(Int((row.snapshot.fraction * 100).rounded(.down)))%"
        }
    }

    private var caption: String {
        let s = row.snapshot
        let direction = s.toMac ? "To Mac" : "To phone"
        let sizes = "\(FormatHelpers.formatBytes(s.doneBytes)) of \(FormatHelpers.formatBytes(s.totalBytes))"
        guard row.state == .running else { return "\(direction) · \(sizes)" }
        if s.isWaiting { return "\(direction) · \(sizes) · waiting for the phone" }
        var parts = [direction, sizes]
        if let speed = meter.speed(of: s.id) { parts.append(TransferRateMeter.formatRate(speed)) }
        if let left = meter.secondsRemaining(s) { parts.append(TransferRateMeter.formatRemaining(left)) }
        return parts.joined(separator: " · ")
    }
}

// MARK: - Compact pill

/// Hover and drag state of the floating panel; owned by the panel, read by its views.
@MainActor
final class TransferPanelState: ObservableObject {
    /// The pointer is over the panel: show the full view with the graph and per-file rows.
    @Published var expanded = false
}

/// Root of the panel: a compact pill that expands to the full activity view on hover. Dragging
/// anywhere outside the close button moves the panel.
struct TransferPanelView: View {
    @ObservedObject var monitor: TransferMonitor
    @ObservedObject var state: TransferPanelState
    @ObservedObject private var theme = PixelThemeStore.shared
    var onClose: () -> Void
    /// `true` while the pointer drags the panel, `false` once on release.
    var onDrag: (Bool) -> Void

    var body: some View {
        Group {
            if state.expanded {
                TransferActivityView(monitor: monitor, onClose: onClose)
            } else {
                TransferPillView(monitor: monitor, onClose: onClose)
            }
        }
        .background { PanelGlassTint(theme: theme.currentAppKitPalette) }
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 3, coordinateSpace: .global)
                .onChanged { _ in onDrag(true) }
                .onEnded { _ in onDrag(false) }
        )
    }
}

/// One line plus a thin bar: what is moving, how fast, how long is left.
struct TransferPillView: View {
    @ObservedObject var monitor: TransferMonitor
    @ObservedObject private var theme = PixelThemeStore.shared
    @ObservedObject private var look = LookStore.shared
    var onClose: () -> Void

    var body: some View {
        let palette = look.panelPalette(theme.currentAppKitPalette)
        let running = monitor.running
        let receipt = running.isEmpty ? monitor.receipt : nil
        let failed = running.isEmpty && (receipt?.failed ?? monitor.rows.contains { $0.state == .failed })
        let accent = failed ? palette.error : palette.primary
        VStack(spacing: 7) {
            HStack(spacing: 9) {
                PixelIcon(running.isEmpty ? (failed ? "error" : "check_circle") : "sync_alt", size: 15, isFilled: true)
                    .foregroundStyle(accent)
                    .frame(width: 26, height: 26)
                    .background(Circle().fill(palette.surfaceContainerLow))
                VStack(alignment: .leading, spacing: 0) {
                    Text(receipt?.title ?? title(running, failed: failed))
                        .font(PixelTypography.labelMedium)
                        .foregroundStyle(palette.onSurface)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .blur(radius: receipt == nil && running.count == 1 && monitor.privacyBlur ? 6 : 0)
                    Text(receipt?.detail ?? detail(running))
                        .font(PixelTypography.numeric(10, weight: .regular))
                        .foregroundStyle(palette.onSurfaceVariant)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .blur(radius: receipt?.detailIsName == true && monitor.privacyBlur ? 6 : 0)
                }
                Spacer(minLength: 6)
                if receipt == nil {
                    Text(trailing(running, failed: failed))
                        .font(PixelTypography.numeric(12, weight: .semibold))
                        .foregroundStyle(failed ? palette.error : palette.onSurface)
                }
                Button(action: onClose) {
                    PixelIcon("close", size: 14)
                        .foregroundStyle(palette.onSurfaceVariant)
                        .frame(width: 22, height: 22)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .help("Hide until these transfers finish")
                .accessibilityLabel("Hide until these transfers finish")
            }
            if let receipt {
                if !receipt.files.isEmpty {
                    TransferReceiptActions(receipt: receipt, palette: palette) { monitor.close() }
                }
            } else {
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(palette.surfaceContainerHighest)
                        Capsule()
                            .fill(accent)
                            .frame(width: max(4, geo.size.width * CGFloat(Self.fraction(running))))
                            .animation(.linear(duration: 0.25), value: Self.fraction(running))
                    }
                }
                .frame(height: 4)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(width: 320)
        .environment(\.pixelPalette, palette)
        .help("Hover for details, drag to move")
        .accessibilityElement(children: receipt == nil ? .combine : .contain)
    }

    /// Bytes done over bytes total across the running transfers; 1 once all have ended.
    static func fraction(_ running: [TransferSnapshot]) -> Double {
        let total = running.reduce(UInt64(0)) { $0 + $1.totalBytes }
        guard total > 0 else { return running.contains(where: \.isWaiting) ? 0 : 1 }
        return min(1, Double(running.reduce(UInt64(0)) { $0 + $1.doneBytes }) / Double(total))
    }

    private func title(_ running: [TransferSnapshot], failed: Bool) -> String {
        switch running.count {
        case 0: return failed ? "Transfer failed" : "Transfer finished"
        case 1: return running[0].name.isEmpty ? "File" : running[0].name
        default: return "\(running.count) files"
        }
    }

    private func detail(_ running: [TransferSnapshot]) -> String {
        guard !running.isEmpty else {
            let n = monitor.rows.count
            return n == 1 ? "1 file" : "\(n) files"
        }
        if running.allSatisfy(\.isWaiting) { return "Waiting for the phone…" }
        let speed = monitor.meter.currentSpeed
        guard speed > 1 else { return "Starting" }
        let left = running.reduce(UInt64(0)) { $0 + ($1.totalBytes >= $1.doneBytes ? $1.totalBytes - $1.doneBytes : 0) }
        return TransferRateMeter.formatRate(speed) + " · " + TransferRateMeter.formatRemaining(Double(left) / speed)
    }

    private func trailing(_ running: [TransferSnapshot], failed: Bool) -> String {
        guard !running.isEmpty else { return failed ? "Failed" : "Done" }
        return "\(Int((Self.fraction(running) * 100).rounded(.down)))%"
    }
}

/// Open / Show in Finder / Copy for files the phone sent (the pill and the Activity tab).
struct TransferReceiptActions: View {
    let receipt: TransferReceipt
    let palette: PixelPalette
    /// After Open (the pill hides itself then).
    var onOpened: () -> Void = {}
    @State private var note: String?

    var body: some View {
        HStack(spacing: 6) {
            if receipt.canOpen {
                action("Open", primary: true) {
                    guard let files = present() else { return }
                    files.forEach { NSWorkspace.shared.open($0) }
                    onOpened()
                }
            }
            action("Show in Finder", primary: !receipt.canOpen) {
                guard let files = present() else { return }
                NSWorkspace.shared.activateFileViewerSelecting(files)
            }
            action(note == "Copied" ? "Copied" : "Copy", primary: false) {
                guard let files = present() else { return }
                let pb = NSPasteboard.general
                pb.clearContents()
                pb.writeObjects(files.map { $0 as NSURL })
                note = "Copied"
            }
            if let note, note != "Copied" {
                Text(note)
                    .font(PixelTypography.labelSmall)
                    .foregroundStyle(palette.onSurfaceVariant)
            }
            Spacer(minLength: 0)
        }
    }

    /// The received files still where they were saved; `nil` (with a note) once all are gone.
    private func present() -> [URL]? {
        let files = receipt.files.filter { FileManager.default.fileExists(atPath: $0.path) }
        guard !files.isEmpty else {
            note = "Moved or deleted"
            return nil
        }
        return files
    }

    private func action(_ title: String, primary: Bool, run: @escaping () -> Void) -> some View {
        Button(action: run) {
            Text(title)
                .font(PixelTypography.labelMedium)
                .lineLimit(1)
                .foregroundStyle(primary ? palette.onPrimary : palette.onSurface)
                .padding(.horizontal, 12)
                .frame(height: 26)
                .background(Capsule().fill(primary ? palette.primary : palette.surfaceContainerHighest))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Panel

/// Non-activating floating panel shown while files move between the Mac and the phone. It
/// starts as a compact pill in the bottom-right corner of the main screen (bottom-left is the
/// handoff toast, top-right the alert toasts; the screenshot preview shares this corner only
/// briefly), expands while the
/// pointer is over it, and can be dragged anywhere; the spot it was dropped is remembered.
@MainActor
final class TransferProgressPanel: NSPanel {
    private let monitor: TransferMonitor
    private let state: TransferPanelState
    private let hosting: SizeReportingHostingView<TransferPanelView>
    private let content: HoverTrackingView
    private let surface: PanelSurface

    /// Saved drop spot; `nil` means the default bottom-right corner.
    private var anchor: PanelAnchor?
    private var dragStart: (mouse: NSPoint, origin: NSPoint)?
    private var hovering = false
    private var collapseTask: Task<Void, Never>?
    /// Another floating panel to keep clear of (the screenshot preview), and its move/resize watch.
    private weak var obstacle: NSWindow?
    private var obstacleObservers: [NSObjectProtocol] = []

    private static let margin: CGFloat = 14
    private static let radius: CGFloat = 24
    private static let anchorKey = DefaultsKey.transferPanelAnchor.rawValue
    private static let collapseDelay: UInt64 = 350_000_000

    init(monitor: TransferMonitor) {
        self.monitor = monitor
        let state = TransferPanelState()
        self.state = state
        weak var weakMonitor = monitor
        weak var weakSelf: TransferProgressPanel?
        hosting = SizeReportingHostingView(rootView: TransferPanelView(
            monitor: monitor,
            state: state,
            onClose: { weakMonitor?.close() },
            onDrag: { moving in weakSelf?.drag(moving: moving) }
        ))
        let content = HoverTrackingView()
        self.content = content
        surface = PanelSurface(content: content, cornerRadius: Self.radius, mask: Self.roundedMask(radius: Self.radius))
        PixelFonts.registerIfNeeded()
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 60),
            styleMask: [.nonactivatingPanel, .borderless],
            backing: .buffered,
            defer: false
        )
        weakSelf = self
        isFloatingPanel = true
        level = .statusBar
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        animationBehavior = .utilityWindow

        content.onHover = { [weak self] inside in self?.hoverChanged(inside) }
        surface.attach(to: self)
        hosting.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: content.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: content.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: content.bottomAnchor),
        ])
        hosting.onSizeChange = { [weak self] in self?.refit() }
        anchor = Self.loadAnchor()
        // Auto Layout resizes a window by its top-left corner, which would make a bottom-anchored
        // panel grow downward; whatever resized it, put it back on its anchor.
        NotificationCenter.default.addObserver(forName: NSWindow.didResizeNotification, object: self, queue: .main) {
            [weak self] _ in MainActor.assumeIsolated { self?.reanchor() }
        }
    }

    required init?(coder: NSCoder) { nil }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    /// Every resize keeps the anchored edge fixed (except mid-drag, when the pointer leads).
    override func setFrame(_ frameRect: NSRect, display flag: Bool) {
        super.setFrame(placed(size: frameRect.size) ?? frameRect, display: flag)
    }

    func update(visible: Bool) {
        if visible {
            appearance = PixelThemeStore.shared.nsAppearance
            collapseTask?.cancel()
            // A new batch starts compact; tracking reports the pointer if it is already there.
            if state.expanded { state.expanded = false }
            refit()
            orderFrontRegardless()
        } else {
            orderOut(nil)
            dragStart = nil
            // A hidden window gets no mouseExited: forget the hover so it can't leak into the
            // next batch (the panel would open expanded with the pointer far away).
            collapseTask?.cancel()
            content.resetHover()
            hovering = false
            monitor.holdReceipt = false
            if state.expanded { state.expanded = false }
        }
    }

    // MARK: Hover

    private func hoverChanged(_ inside: Bool) {
        hovering = inside
        monitor.holdReceipt = inside
        collapseTask?.cancel()
        if inside {
            if !state.expanded { state.expanded = true }
            return
        }
        // While dragging the pointer can briefly outrun the window; the drop decides instead.
        guard dragStart == nil else { return }
        collapseTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.collapseDelay)
            guard let self, !Task.isCancelled, !self.hovering, self.dragStart == nil else { return }
            self.state.expanded = false
        }
    }

    // MARK: Drag

    private func drag(moving: Bool) {
        let mouse = NSEvent.mouseLocation
        if moving {
            if dragStart == nil { dragStart = (mouse, frame.origin) }
            guard let start = dragStart else { return }
            setFrameOrigin(NSPoint(x: start.origin.x + mouse.x - start.mouse.x,
                                   y: start.origin.y + mouse.y - start.mouse.y))
            return
        }
        guard dragStart != nil else { return }
        dragStart = nil
        let bounds = Self.usableArea(containing: NSPoint(x: frame.midX, y: frame.midY))
        let dropped = FloatingPanelPlacement.anchor(for: frame, in: bounds)
        anchor = dropped
        Self.saveAnchor(dropped)
        refit()
        if !hovering { hoverChanged(false) }
    }

    // MARK: Placement

    private func refit() {
        let size = hosting.fittingSize
        guard size.width > 0, size.height > 0 else { return }
        // Mid-drag the window follows the pointer; only adopt the new size.
        if dragStart != nil {
            setContentSize(size)
            return
        }
        if let next = placed(size: size), next != frame { setFrame(next, display: true) }
    }

    /// Where a panel of `size` belongs, stepping clear of the obstacle; `nil` mid-drag.
    private func placed(size: NSSize) -> NSRect? {
        guard dragStart == nil else { return nil }
        let base: NSRect
        let bounds: NSRect
        if let target = anchor {
            bounds = Self.usableArea(containing: target.point)
            base = FloatingPanelPlacement.frame(size: size, anchor: target, in: bounds)
        } else {
            base = Self.defaultFrame(size: size)
            bounds = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame ?? base
        }
        let blocker = obstacle.flatMap { $0.isVisible ? $0.frame : nil }
        return FloatingPanelPlacement.avoiding(base, obstacle: blocker, gap: 10,
                                               preferAbove: !(anchor?.fromTop ?? false), in: bounds)
    }

    /// Keeps the pill clear of `window` (the screenshot preview) while it is on screen; `nil` when
    /// it goes away, and the pill drops back to its own spot.
    func avoid(_ window: NSWindow?) {
        obstacleObservers.forEach(NotificationCenter.default.removeObserver)
        obstacleObservers = []
        obstacle = window
        if let window {
            obstacleObservers = [NSWindow.didMoveNotification, NSWindow.didResizeNotification].map { name in
                NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                    MainActor.assumeIsolated { self?.reanchor() }
                }
            }
        }
        // The preview orders itself in after this call; place again once it is up.
        reanchor()
        DispatchQueue.main.async { [weak self] in self?.reanchor() }
    }

    private func reanchor() {
        if let next = placed(size: frame.size), next != frame { super.setFrame(next, display: true) }
    }

    /// Default spot: bottom-right corner of the main screen, clear of the Dock, right edges of the
    /// pill and the expanded view lined up `margin` from the screen edge (both grow up and left).
    private static func defaultFrame(size: NSSize) -> NSRect {
        let visible = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame ?? .zero
        return FloatingPanelPlacement.clamp(
            NSRect(x: visible.maxX - margin - size.width, y: visible.minY + margin, width: size.width, height: size.height),
            to: visible
        )
    }

    /// Visible frame (minus menu bar and Dock) of the screen under `point`, else the main one.
    private static func usableArea(containing point: NSPoint) -> NSRect {
        let screen = NSScreen.screens.first { $0.frame.insetBy(dx: -1, dy: -1).contains(point) }
            ?? NSScreen.main ?? NSScreen.screens.first
        return screen?.visibleFrame ?? NSRect(x: point.x - 500, y: point.y - 500, width: 1000, height: 1000)
    }

    private static func loadAnchor() -> PanelAnchor? {
        guard let data = UserDefaults.standard.data(forKey: anchorKey),
              let saved = try? JSONDecoder().decode(PanelAnchor.self, from: data),
              FloatingPanelPlacement.isOnScreen(saved, screens: NSScreen.screens.map(\.frame))
        else { return nil }
        return saved
    }

    private static func saveAnchor(_ anchor: PanelAnchor) {
        guard let data = try? JSONEncoder().encode(anchor) else { return }
        UserDefaults.standard.set(data, forKey: anchorKey)
    }

    private static func roundedMask(radius: CGFloat) -> NSImage {
        let edge = radius * 2 + 1
        let image = NSImage(size: NSSize(width: edge, height: edge), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

/// Reports the pointer entering and leaving even while Conduit is not the active app
/// (`.activeAlways`), which SwiftUI's `onHover` does not guarantee.
final class HoverTrackingView: NSView {
    var onHover: ((Bool) -> Void)?
    private var area: NSTrackingArea?

    private var reported = false

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let area { removeTrackingArea(area) }
        let next = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
                                  owner: self, userInfo: nil)
        addTrackingArea(next)
        area = next
        // A resize rebuilds the area and can send a stray exit (or no entry): re-check for real.
        report(pointerInside)
    }

    override func mouseEntered(with event: NSEvent) { report(true) }
    override func mouseExited(with event: NSEvent) { report(pointerInside) }

    private var pointerInside: Bool {
        guard let window, window.isVisible else { return false }
        return window.frame.contains(NSEvent.mouseLocation)
    }

    private func report(_ inside: Bool) {
        guard inside != reported else { return }
        reported = inside
        onHover?(inside)
    }

    /// The panel was hidden: no exit will come, so start the next showing from "outside".
    func resetHover() { reported = false }
}

/// Reports content size changes so the panel can refit as rows come and go.
final class SizeReportingHostingView<Content: View>: NSHostingView<Content> {
    var onSizeChange: (() -> Void)?

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        onSizeChange?()
    }
}
